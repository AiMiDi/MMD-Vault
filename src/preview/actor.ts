/// <reference types="vite/client" />
import { Engine } from '@babylonjs/core/Engines/engine';
import { Scene } from '@babylonjs/core/scene';
import { FreeCamera } from '@babylonjs/core/Cameras/freeCamera';
import { Vector3 } from '@babylonjs/core/Maths/math.vector';
import { Color4 } from '@babylonjs/core/Maths/math.color';
import { DirectionalLight } from '@babylonjs/core/Lights/directionalLight';
import { HemisphericLight } from '@babylonjs/core/Lights/hemisphericLight';
import type { Mesh } from '@babylonjs/core/Meshes/mesh';
import '@babylonjs/core/Materials/Textures/Loaders/tgaTextureLoader';
import 'babylon-mmd/esm/Loader/registerDxBmpTextureLoader';
import 'babylon-mmd/esm/Loader/sdefMesh';
import 'babylon-mmd/esm/Loader/mmdOutlineRenderer';
import { PmxLoader } from 'babylon-mmd/esm/Loader/pmxLoader.pure';
import { MmdStandardMaterialBuilder } from 'babylon-mmd/esm/Loader/mmdStandardMaterialBuilder';
import { MmdMaterialRenderMethod } from 'babylon-mmd/esm/Loader/materialBuilderBase';
import { GetMmdWasmInstance } from 'babylon-mmd/esm/Runtime/Optimized/mmdWasmInstance';
import { MmdWasmInstanceTypeSPR } from 'babylon-mmd/esm/Runtime/Optimized/InstanceType/singlePhysicsRelease';
import wasmUrl from 'babylon-mmd/esm/Runtime/Optimized/wasm/spr/index_bg.wasm?url';
import { type ActorSource, isModel } from './actorFiles';
import { playbackMesh } from './playbackMesh';
import { fileResolver } from './pmx';
import { ActorRig, readAnimation, type Clip } from './rig';

async function loadSolver() {
  const type = new MmdWasmInstanceTypeSPR();
  await type.getWasmInstanceInner().default({ module_or_path: wasmUrl });
  return GetMmdWasmInstance(type);
}
let solver: ReturnType<typeof loadSolver> | undefined;

async function loadActor(
  scene: Scene,
  source: ActorSource,
  signal: AbortSignal,
  progress: (s: string) => void,
) {
  const { model, files } = source;
  const resolve = fileResolver(
    model.relPath,
    files.filter((f) => !isModel(f)),
  );
  const refs: File[] = [];
  let missing = 0;
  const builder = new MmdStandardMaterialBuilder();
  builder.renderMethod = MmdMaterialRenderMethod.DepthWriteAlphaBlending;
  // Never pass PMX-supplied paths to a network loader. Each material can only
  // reference a file selected here, via a short in-memory alias.
  const loader = new (class extends PmxLoader {
    protected override async _parseFileAsync(bytes: ArrayBufferLike) {
      const pmx = await super._parseFileAsync(bytes);
      signal.throwIfAborted();
      const used = new Set<number>();
      for (const m of pmx.materials) {
        used.add(m.textureIndex);
        used.add(m.sphereTextureIndex);
        if (!m.isSharedToonTexture) used.add(m.toonTextureIndex);
      }
      const pending = [...used].filter((i) => i >= 0 && i < pmx.textures.length);
      const total = pending.length;
      const textures = pmx.textures.map(() => '');
      async function readNext() {
        while (pending.length) {
          signal.throwIfAborted();
          const i = pending.pop()!;
          const file = resolve(pmx.textures[i]);
          if (file) {
            try {
              const buffer = await file.read(signal);
              const ext = file.relPath
                .split('.')
                .pop()!
                .toLowerCase()
                .replace(/^sp[ha]$/, 'bmp');
              const alias = 't' + i + '.' + ext;
              const ref = new File([buffer], alias);
              Object.defineProperty(ref, 'webkitRelativePath', { value: alias });
              refs.push(ref);
              textures[i] = alias;
            } catch {
              signal.throwIfAborted();
            }
          }
          if (!textures[i]) missing++;
          progress('本机加载贴图 · ' + (refs.length + missing) + ' / ' + total);
        }
      }
      await Promise.all(Array.from({ length: 4 }, readNext));
      signal.throwIfAborted();
      progress('正在本机建立骨骼与材质…');
      const valid = (i: number) => (textures[i] ? i : -1);
      const materials = pmx.materials.map((m) => ({
        ...m,
        textureIndex: valid(m.textureIndex),
        sphereTextureIndex: valid(m.sphereTextureIndex),
        toonTextureIndex: m.isSharedToonTexture ? m.toonTextureIndex : valid(m.toonTextureIndex),
      }));
      return { ...pmx, textures, materials };
    }
  })({ referenceFiles: refs, materialBuilder: builder, boundingBoxMargin: 0 });
  const bytes = await model.read(signal);
  signal.throwIfAborted();
  const mesh = await new Promise<Mesh>((ok, no) =>
    loader.loadFile(scene, new Uint8Array(bytes), '', (state) =>
      loader.importMeshAsync(null, scene, state, '').then(
        (r) => {
          // Release raw File/ArrayBuffer texture copies immediately after Babylon uploads them.
          refs.length = 0;
          ok(r.meshes[0] as Mesh);
        },
        (err) => {
          refs.length = 0;
          no(err);
        },
      ),
    ),
  );
  signal.throwIfAborted();
  return { mesh, missing };
}

export async function createActor(
  canvas: HTMLCanvasElement,
  source: ActorSource,
  signal: AbortSignal,
  progress: (s: string) => void,
) {
  const instance = await (solver ??= loadSolver().catch((e) => {
    solver = undefined;
    throw e;
  }));
  signal.throwIfAborted();
  const engine = new Engine(
    canvas,
    true,
    { alpha: true, preserveDrawingBuffer: false, powerPreference: 'high-performance' },
    false,
  );
  const scene = new Scene(engine);
  let lastWidth = 0;
  let lastHeight = 0;
  let lastBgImage = '';
  const syncSize = () => {
    const ratio = Math.min(1.5, window.devicePixelRatio || 1);
    const w = Math.max(1, Math.round(canvas.clientWidth * ratio));
    const h = Math.max(1, Math.round(canvas.clientHeight * ratio));
    if (w !== lastWidth || h !== lastHeight) {
      lastWidth = w;
      lastHeight = h;
      engine.setSize(w, h);
    }
    return { w, h };
  };
  syncSize();
  const resizeObserver =
    typeof ResizeObserver !== 'undefined'
      ? new ResizeObserver(() => {
          syncSize();
        })
      : null;
  resizeObserver?.observe(canvas);
  function dispose() {
    resizeObserver?.disconnect();
    scene.dispose();
    engine.dispose();
  }
  try {
    scene.clearColor = new Color4(0, 0, 0, 0);
    scene.skipFrustumClipping = true;
    scene.skipPointerMovePicking = true;
    scene.skipPointerDownPicking = true;
    scene.skipPointerUpPicking = true;
    const camera = new FreeCamera('preview', new Vector3(0, 9, -50), scene);
    camera.fov = 0.42;
    camera.minZ = 0.05;
    new DirectionalLight('key', new Vector3(0.3, -0.8, 0.65), scene).intensity = 0.86;
    new HemisphericLight('fill', Vector3.Up(), scene).intensity = 0.42;
    const { mesh, missing } = await loadActor(scene, source, signal, progress);
    const { bones, rigidBodies, joints } = mesh.metadata;
    const dynamic = rigidBodies.filter((r: { physicsMode: number }) => r.physicsMode !== 0).length;
    const find = (names: string[]) =>
      bones.findIndex((b: { name: string }) => names.includes(b.name));
    const center = find(['センター', 'Center', 'center']);
    const head = find(['頭', 'Head', 'head']);
    const left = find(['左足首', 'Ankle_L', 'ankle.L']);
    const right = find(['右足首', 'Ankle_R', 'ankle.R']);
    const leftHand = find(['左手首', 'Wrist_L', 'wrist.L']);
    const rightHand = find(['右手首', 'Wrist_R', 'wrist.R']);
    const bounds = mesh.getHierarchyBoundingVectors();
    const height =
      head >= 0
        ? Math.max(
            1,
            -mesh.metadata.skeleton.bones[head].getAbsoluteInverseBindMatrix().m[13] * 1.14,
          )
        : Math.max(1, bounds.max.y - bounds.min.y);
    const rig = new ActorRig(instance, scene, mesh);
    const target = new Vector3();
    const point = new Vector3();
    const y = (index: number, fallback: number) =>
      rig.bones[index]?.getWorldTranslationToRef(point).y ?? fallback;
    const restY = (index: number) =>
      index < 0 ? 0 : -mesh.metadata.skeleton.bones[index].getAbsoluteInverseBindMatrix().m[13];
    const leftY = restY(left),
      rightY = restY(right);
    const detail = await playbackMesh(mesh.metadata.meshes, signal).catch(() => null);
    signal.throwIfAborted();
    await scene.whenReadyAsync();
    signal.throwIfAborted();
    return {
      missing,
      detail,
      dynamic,
      bodies: rigidBodies.length as number,
      joints: joints.length as number,
      async loadClip(clip: Clip, physics: boolean, token: AbortSignal, cycle: boolean) {
        const anim = await readAnimation(scene, clip);
        token.throwIfAborted();
        return rig.bind(anim, physics && dynamic > 0, cycle);
      },
      draw(
        frame: number,
        angle: number,
        zoom: number,
        physics: boolean,
        pan: number,
        wrapped = false,
      ) {
        rig.setPhysics(physics && dynamic > 0);
        rig.evaluate(frame, wrapped);
        const { w, h } = lastWidth > 0 && lastHeight > 0 ? { w: lastWidth, h: lastHeight } : syncSize();
        target.setAll(0);
        rig.bones[center]?.getWorldTranslationToRef(target);
        // Keep the horizon still for footsteps, then track jumps. Include
        // raised hands in the envelope and leave room beyond wrists for fingers.
        const top = Math.max(
          y(head, height * 0.88) + height * 0.14,
          Math.max(y(leftHand, 0), y(rightHand, 0)) + height * 0.13,
        );
        const sole = Math.min(y(left, leftY) - leftY, y(right, rightY) - rightY);
        const span = Math.max(height, (top - sole) / 1.04);
        const mid = (top + sole) * 0.5;
        const focus = Math.max(
          top - span * 0.52,
          Math.min(
            sole + span * 0.52,
            Math.max(mid - height * 0.07, Math.min(mid + height * 0.1, height * 0.51)),
          ),
        );
        target.y = focus + height * ((zoom - 1) * 0.18 + pan);
        const scale = Math.max(span / height, (0.7 * h) / w) / zoom;
        const floor = 50 + (100 * target.y) / (height * 1.18 * scale);
        const opacity = 0.56 * Math.max(0, 1 - Math.max(0, sole) / (height * 0.3));
        const radius = Math.round((canvas.clientHeight * 0.29) / scale);
        const shadow = `ellipse ${radius}px ${Math.round(radius * 0.12)}px at 50% ${floor.toFixed(1)}%`;
        const nextBgImage =
          opacity && floor < 108
            ? `radial-gradient(${shadow}, rgba(5,10,20,${opacity.toFixed(2)}), transparent)`
            : 'none';
        if (nextBgImage !== lastBgImage) {
          lastBgImage = nextBgImage;
          canvas.style.backgroundImage = nextBgImage;
        }
        const distance = (height * 0.59 * scale) / Math.tan(camera.fov * 0.5);
        const radians = (angle * Math.PI) / 180;
        camera.position.set(
          target.x + Math.sin(radians) * distance,
          target.y + 0.055 * distance,
          target.z - Math.cos(radians) * distance,
        );
        camera.setTarget(target);
        scene.render();
      },
      reset: () => rig.reset(),
      dispose,
    };
  } catch (e) {
    dispose();
    throw e;
  }
}
export type Actor = Awaited<ReturnType<typeof createActor>>;
export type Binding = Awaited<ReturnType<Actor['loadClip']>>;
