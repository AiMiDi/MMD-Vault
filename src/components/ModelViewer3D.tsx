import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { TGALoader } from 'three/examples/jsm/loaders/TGALoader.js';
import { fetchBlobArrayBuffer } from '../api/vaultApi';
import type { Preview3dMeshPayload, Preview3dSubmesh, Preview3dVertexDiff } from '../types/models';

export interface CameraSyncPose {
  position: [number, number, number];
  target: [number, number, number];
}

export type ShadingMode = 'mmd' | 'standard' | 'clay';
export type CameraPresetView = 'front' | 'back' | 'left' | 'right' | 'reset';

export interface CameraPresetCommand {
  view: CameraPresetView;
  seq: number;
}

interface ModelViewer3DProps {
  mesh: Preview3dMeshPayload;
  overlayMesh?: Preview3dMeshPayload | null;
  vertexDiff?: Preview3dVertexDiff | null;
  wireframe: boolean;
  showBones: boolean;
  showRigidBodies: boolean;
  showHeatmap: boolean;
  shadingMode?: ShadingMode;
  showOutline?: boolean;
  cameraPreset?: CameraPresetCommand | null;
  hiddenMaterials: Record<string, boolean>;
  externalCamera?: CameraSyncPose | null;
  onCameraChange?: (pose: CameraSyncPose) => void;
  onGlbMaterialsLoaded?: (names: string[]) => void;
  onGlbStatsLoaded?: (stats: { vertexCount: number; faceCount: number }) => void;
  label?: string;
}

const MMD_VERTEX_SHADER = /* glsl */ `
  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewNormal;
  varying vec3 vViewPos;

  void main() {
    vUv = uv;
    vWorldNormal = normalize(mat3(modelMatrix) * normal);
    vViewNormal = normalize(normalMatrix * normal);
    vec4 mvPos = modelViewMatrix * vec4(position, 1.0);
    vViewPos = -mvPos.xyz;
    gl_Position = projectionMatrix * mvPos;
  }
`;

const MMD_FRAGMENT_SHADER = /* glsl */ `
  uniform vec4 uDiffuse;
  uniform vec3 uAmbient;
  uniform vec3 uSpecular;
  uniform float uSpecularPower;
  uniform float uHasMap;
  uniform sampler2D uMap;
  uniform float uHasToonMap;
  uniform sampler2D uToonMap;
  uniform float uHasSphereMap;
  uniform sampler2D uSphereMap;
  uniform int uSphereMode;
  uniform vec3 uLightDir;
  uniform float uAlphaTest;

  varying vec2 vUv;
  varying vec3 vWorldNormal;
  varying vec3 vViewNormal;
  varying vec3 vViewPos;

  void main() {
    vec4 texColor = uHasMap > 0.5 ? texture2D(uMap, vUv) : vec4(1.0);
    float alpha = texColor.a * uDiffuse.a;
    if (alpha < uAlphaTest) discard;

    vec3 N = normalize(vWorldNormal);
    vec3 VN = normalize(vViewNormal);
    if (!gl_FrontFacing) {
      N = -N;
      VN = -VN;
    }

    vec3 L = normalize(uLightDir);
    vec3 V = normalize(vViewPos);

    // Classic MMD luminous diffuse + ambient color mix in sRGB space
    vec3 baseMat = clamp(uAmbient + uDiffuse.rgb * 0.62, 0.0, 1.0);
    vec3 color = baseMat * texColor.rgb;

    // MMD Sphere / MatCap mapping (.sph multiply = 1, .spa add = 2)
    if (uHasSphereMap > 0.5 && (uSphereMode == 1 || uSphereMode == 2)) {
      vec2 spUv = vec2(VN.x * 0.5 + 0.5, 0.5 - VN.y * 0.5);
      vec3 spColor = texture2D(uSphereMap, clamp(spUv, 0.005, 0.995)).rgb;
      if (uSphereMode == 1) {
        color *= spColor;
      } else if (uSphereMode == 2) {
        color += spColor * 0.82;
      }
    }

    // MMD Toon shading ramp (top v=0 is bright, bottom v=1 is shadow)
    float ndotl = dot(N, L);
    vec3 toonColor;
    if (uHasToonMap > 0.5) {
      float toonV = clamp(0.5 - ndotl * 0.5, 0.02, 0.98);
      toonColor = texture2D(uToonMap, vec2(0.5, toonV)).rgb;
    } else {
      float cel = smoothstep(-0.16, 0.14, ndotl);
      toonColor = mix(vec3(0.76, 0.78, 0.85), vec3(1.0), cel);
    }
    color *= toonColor;

    // Blinn-Phong specular highlight
    if (uSpecularPower > 0.5) {
      vec3 viewLightDir = normalize(vec3(0.28, 0.55, 0.78));
      vec3 H = normalize(viewLightDir + V);
      float spec = pow(max(dot(VN, H), 0.0), max(uSpecularPower, 1.0));
      color += uSpecular * spec * 0.42 * step(-0.05, ndotl);
    }

    // Subtle studio rim light so dark hair/outfits separate cleanly from backdrop
    float rim = pow(1.0 - max(dot(VN, V), 0.0), 3.2) * 0.13;
    color += vec3(0.80, 0.89, 1.0) * rim;

    gl_FragColor = vec4(clamp(color, 0.0, 1.0), alpha);
  }
`;

const OUTLINE_VERTEX_SHADER = /* glsl */ `
  uniform float uEdgeThickness;

  void main() {
    vec3 displaced = position + normalize(normal) * uEdgeThickness;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(displaced, 1.0);
  }
`;

const OUTLINE_FRAGMENT_SHADER = /* glsl */ `
  uniform vec4 uEdgeColor;

  void main() {
    if (uEdgeColor.a < 0.01) discard;
    gl_FragColor = uEdgeColor;
  }
`;

function createDummyTexture(): THREE.DataTexture {
  const tex = new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1, THREE.RGBAFormat);
  tex.needsUpdate = true;
  return tex;
}

interface TextureLoadOptions {
  isTga: boolean;
  srgb: boolean;
  clampToEdge: boolean;
}

function loadCachedTexture(
  cache: Map<string, THREE.Texture>,
  url: string,
  opts: TextureLoadOptions,
  isCancelled: () => boolean,
  onReady: (tex: THREE.Texture) => void,
) {
  const key = `${url}|${opts.srgb ? 'srgb' : 'lin'}|${opts.clampToEdge ? 'clamp' : 'rep'}|${opts.isTga ? 'tga' : 'img'}`;
  const existing = cache.get(key);
  if (existing) {
    if (!isCancelled()) onReady(existing);
    return;
  }

  const configure = (tex: THREE.Texture) => {
    if (isCancelled()) {
      tex.dispose();
      return;
    }
    // PMX uses DirectX top-left UV origin -> flipY must be false!
    tex.flipY = false;
    tex.wrapS = opts.clampToEdge ? THREE.ClampToEdgeWrapping : THREE.RepeatWrapping;
    tex.wrapT = opts.clampToEdge ? THREE.ClampToEdgeWrapping : THREE.RepeatWrapping;
    tex.colorSpace = opts.srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
    tex.needsUpdate = true;
    const prev = cache.get(key);
    if (prev && prev !== tex) {
      tex.dispose();
      onReady(prev);
      return;
    }
    cache.set(key, tex);
    onReady(tex);
  };

  try {
    if (opts.isTga) {
      const tgaLoader = new TGALoader();
      tgaLoader.load(
        url,
        (tex) => configure(tex),
        undefined,
        () => {
          // Graceful fallback on texture error
        },
      );
    } else {
      const loader = new THREE.TextureLoader();
      loader.setCrossOrigin('anonymous');
      loader.load(
        url,
        (tex) => configure(tex),
        undefined,
        () => {
          // Graceful fallback on texture error
        },
      );
    }
  } catch {
    // Graceful fallback in non-browser / restricted environments
  }
}

function isTgaPath(pathOrUrl: string | null | undefined): boolean {
  if (!pathOrUrl) return false;
  return /\.tga(\?.*)?$/i.test(pathOrUrl);
}

/**
 * Converts a PMX submesh from DirectX Left-Handed coordinates (-Z front, clockwise winding)
 * into Three.js Right-Handed coordinates (+Z front, counter-clockwise winding) consistently
 * across positions, normals, and triangle indices.
 */
function buildSubmeshGeometry(
  sub: Preview3dSubmesh,
  convertPmxLhToRh: boolean,
): THREE.BufferGeometry {
  const geometry = new THREE.BufferGeometry();
  const vertCount = Math.floor(sub.positions.length / 3);

  const positions = new Float32Array(sub.positions.length);
  for (let i = 0; i < sub.positions.length; i += 3) {
    positions[i] = sub.positions[i];
    positions[i + 1] = sub.positions[i + 1];
    positions[i + 2] = convertPmxLhToRh ? -sub.positions[i + 2] : sub.positions[i + 2];
  }
  geometry.setAttribute('position', new THREE.BufferAttribute(positions, 3));

  if (sub.indices && sub.indices.length > 0) {
    const indices = new Uint32Array(sub.indices.length);
    if (convertPmxLhToRh) {
      for (let i = 0; i + 2 < sub.indices.length; i += 3) {
        indices[i] = sub.indices[i];
        indices[i + 1] = sub.indices[i + 2];
        indices[i + 2] = sub.indices[i + 1];
      }
    } else {
      for (let i = 0; i < sub.indices.length; i += 1) {
        indices[i] = sub.indices[i];
      }
    }
    geometry.setIndex(new THREE.BufferAttribute(indices, 1));
  }

  if (sub.normals && sub.normals.length === sub.positions.length) {
    const normals = new Float32Array(sub.normals.length);
    for (let i = 0; i < sub.normals.length; i += 3) {
      normals[i] = sub.normals[i];
      normals[i + 1] = sub.normals[i + 1];
      normals[i + 2] = convertPmxLhToRh ? -sub.normals[i + 2] : sub.normals[i + 2];
    }
    geometry.setAttribute('normal', new THREE.BufferAttribute(normals, 3));
  } else {
    geometry.computeVertexNormals();
  }

  if (sub.uvs && sub.uvs.length === vertCount * 2) {
    geometry.setAttribute('uv', new THREE.Float32BufferAttribute(sub.uvs, 2));
  }

  return geometry;
}

interface SubmeshRecord {
  sub: Preview3dSubmesh;
  geometry: THREE.BufferGeometry;
  meshObj: THREE.Mesh;
  outlineMesh: THREE.Mesh | null;
  materialKey: string;
  isSemiTransparent: boolean;
}

interface GlbMeshRecord {
  materialName: string;
  meshObj: THREE.Mesh;
  originalMaterial: THREE.Material | THREE.Material[];
  clayMaterial: THREE.MeshStandardMaterial;
  usingClay: boolean;
}

interface BuiltSceneData {
  entries: SubmeshRecord[];
  glbEntries: GlbMeshRecord[];
  primaryGroup: THREE.Group;
  ghostEntries: Array<{ materialName: string; meshObj: THREE.Mesh }>;
  ghostGroup: THREE.Group | null;
  bonesGroup: THREE.Group | null;
  rigidBodiesGroup: THREE.Group | null;
  cancelTextures: () => void;
}

function createMaterialForSubmesh(
  sub: Preview3dSubmesh,
  opts: {
    wireframe: boolean;
    useHeatmap: boolean;
    shadingMode: ShadingMode;
    textureCache: Map<string, THREE.Texture>;
    dummyTexture: THREE.DataTexture;
    isCancelled: () => boolean;
    onTextureLoaded: () => void;
  },
): THREE.Material {
  const [r, g, b, a] = sub.diffuse ?? [0.85, 0.85, 0.88, 1];
  const [ar, ag, ab] = sub.ambient ?? [0.45, 0.45, 0.48];
  const [sr, sg, sb] = sub.specular ?? [0.15, 0.15, 0.15];
  const specPower = sub.specularPower ?? 5.0;
  const isSemiTransparent = a < 0.98;
  const side = sub.doubleSided !== false ? THREE.DoubleSide : THREE.FrontSide;

  if (opts.useHeatmap || opts.shadingMode === 'clay') {
    return new THREE.MeshStandardMaterial({
      color: opts.useHeatmap ? new THREE.Color('#FFFFFF') : new THREE.Color(r, g, b),
      vertexColors: opts.useHeatmap,
      roughness: 0.56,
      metalness: 0.08,
      wireframe: opts.wireframe,
      transparent: isSemiTransparent,
      opacity: Math.max(0.15, a),
      depthWrite: !isSemiTransparent,
      side,
    });
  }

  if (opts.shadingMode === 'standard') {
    const stdMat = new THREE.MeshStandardMaterial({
      color: sub.textureUrl ? new THREE.Color('#FFFFFF') : new THREE.Color(r, g, b),
      roughness: Math.max(0.2, Math.min(0.85, 1.0 - Math.min(specPower, 60) / 80)),
      metalness: 0.05,
      wireframe: opts.wireframe,
      transparent: isSemiTransparent,
      opacity: Math.max(0.05, a),
      alphaTest: isSemiTransparent ? 0.01 : 0.15,
      depthWrite: !isSemiTransparent,
      side,
    });
    if (sub.textureUrl) {
      loadCachedTexture(
        opts.textureCache,
        sub.textureUrl,
        { isTga: isTgaPath(sub.texturePath || sub.textureUrl), srgb: true, clampToEdge: false },
        opts.isCancelled,
        (tex) => {
          stdMat.map = tex;
          stdMat.needsUpdate = true;
          opts.onTextureLoaded();
        },
      );
    }
    return stdMat;
  }

  // Genuine MMD Toon + SPA/SPH + Albedo ShaderMaterial
  const mmdMat = new THREE.ShaderMaterial({
    vertexShader: MMD_VERTEX_SHADER,
    fragmentShader: MMD_FRAGMENT_SHADER,
    uniforms: {
      uDiffuse: { value: new THREE.Vector4(r, g, b, a) },
      uAmbient: { value: new THREE.Vector3(ar, ag, ab) },
      uSpecular: { value: new THREE.Vector3(sr, sg, sb) },
      uSpecularPower: { value: specPower },
      uHasMap: { value: 0.0 },
      uMap: { value: opts.dummyTexture },
      uHasToonMap: { value: 0.0 },
      uToonMap: { value: opts.dummyTexture },
      uHasSphereMap: { value: 0.0 },
      uSphereMap: { value: opts.dummyTexture },
      uSphereMode: { value: sub.sphereMode ?? 0 },
      uLightDir: { value: new THREE.Vector3(0.35, 0.62, 0.72).normalize() },
      uAlphaTest: { value: isSemiTransparent ? 0.01 : 0.15 },
    },
    wireframe: opts.wireframe,
    transparent: isSemiTransparent,
    depthWrite: !isSemiTransparent,
    side,
  });

  if (sub.textureUrl) {
    loadCachedTexture(
      opts.textureCache,
      sub.textureUrl,
      { isTga: isTgaPath(sub.texturePath || sub.textureUrl), srgb: false, clampToEdge: false },
      opts.isCancelled,
      (tex) => {
        mmdMat.uniforms.uMap.value = tex;
        mmdMat.uniforms.uHasMap.value = 1.0;
        opts.onTextureLoaded();
      },
    );
  }
  if (sub.toonTextureUrl) {
    loadCachedTexture(
      opts.textureCache,
      sub.toonTextureUrl,
      { isTga: isTgaPath(sub.toonTexturePath || sub.toonTextureUrl), srgb: false, clampToEdge: true },
      opts.isCancelled,
      (tex) => {
        mmdMat.uniforms.uToonMap.value = tex;
        mmdMat.uniforms.uHasToonMap.value = 1.0;
        opts.onTextureLoaded();
      },
    );
  }
  if (sub.sphereTextureUrl && (sub.sphereMode === 1 || sub.sphereMode === 2)) {
    loadCachedTexture(
      opts.textureCache,
      sub.sphereTextureUrl,
      { isTga: isTgaPath(sub.sphereTexturePath || sub.sphereTextureUrl), srgb: false, clampToEdge: true },
      opts.isCancelled,
      (tex) => {
        mmdMat.uniforms.uSphereMap.value = tex;
        mmdMat.uniforms.uHasSphereMap.value = 1.0;
        opts.onTextureLoaded();
      },
    );
  }
  return mmdMat;
}

function buildPrimarySubmeshes(
  payload: Preview3dMeshPayload,
  opts: {
    wireframe: boolean;
    useHeatmap: boolean;
    shadingMode: ShadingMode;
    showOutline: boolean;
    vertexDiff?: Preview3dVertexDiff | null;
    hiddenMaterials: Record<string, boolean>;
    textureCache: Map<string, THREE.Texture>;
    dummyTexture: THREE.DataTexture;
    outlineUnitScale: number;
    isCancelled: () => boolean;
    onTextureLoaded: () => void;
  },
): { group: THREE.Group; entries: SubmeshRecord[] } {
  const group = new THREE.Group();
  const entries: SubmeshRecord[] = [];
  const convertPmx = payload.format === 'pmx';
  const hasVertexDiffMask =
    Boolean(opts.vertexDiff?.topologyMatched) && Array.isArray(opts.vertexDiff?.vertexMask);
  let runningVertexOffset = 0;

  for (const sub of payload.submeshes) {
    const vertCount = Math.floor(sub.positions.length / 3);
    if (vertCount === 0) continue;

    const geometry = buildSubmeshGeometry(sub, convertPmx);

    // Attach vertex-diff colors once when topology matches so heatmap toggles never rebuild geometry.
    if (hasVertexDiffMask && opts.vertexDiff?.vertexMask) {
      const colors = new Float32Array(vertCount * 3);
      for (let i = 0; i < vertCount; i += 1) {
        const maskVal = opts.vertexDiff.vertexMask[runningVertexOffset + i] ?? 0;
        if (maskVal >= 2) {
          colors[i * 3] = 0.96;
          colors[i * 3 + 1] = 0.25;
          colors[i * 3 + 2] = 0.37;
        } else if (maskVal === 1) {
          colors[i * 3] = 0.96;
          colors[i * 3 + 1] = 0.72;
          colors[i * 3 + 2] = 0.26;
        } else {
          colors[i * 3] = 0.38;
          colors[i * 3 + 1] = 0.45;
          colors[i * 3 + 2] = 0.56;
        }
      }
      geometry.setAttribute('color', new THREE.BufferAttribute(colors, 3));
    }

    const a = sub.diffuse?.[3] ?? 1;
    const isSemiTransparent = a < 0.98;
    const useHeatmap = opts.useHeatmap && hasVertexDiffMask;
    const material = createMaterialForSubmesh(sub, {
      wireframe: opts.wireframe,
      useHeatmap,
      shadingMode: opts.shadingMode,
      textureCache: opts.textureCache,
      dummyTexture: opts.dummyTexture,
      isCancelled: opts.isCancelled,
      onTextureLoaded: opts.onTextureLoaded,
    });

    const isHidden = Boolean(opts.hiddenMaterials[sub.materialName]);
    const meshObj = new THREE.Mesh(geometry, material);
    meshObj.name = sub.materialName;
    meshObj.visible = !isHidden;
    if (isSemiTransparent) meshObj.renderOrder = 2;
    group.add(meshObj);

    let outlineMesh: THREE.Mesh | null = null;
    if (
      sub.edgeEnabled &&
      (sub.edgeScale ?? 0) > 0 &&
      (sub.edgeColor?.[3] ?? 1) > 0.01 &&
      !isSemiTransparent
    ) {
      const [er, eg, eb, ea] = sub.edgeColor ?? [0.12, 0.1, 0.14, 1];
      const outlineMat = new THREE.ShaderMaterial({
        vertexShader: OUTLINE_VERTEX_SHADER,
        fragmentShader: OUTLINE_FRAGMENT_SHADER,
        uniforms: {
          uEdgeThickness: {
            value: Math.min(
              opts.outlineUnitScale * 2.5,
              (sub.edgeScale ?? 1) * opts.outlineUnitScale,
            ),
          },
          uEdgeColor: { value: new THREE.Vector4(er, eg, eb, ea) },
        },
        side: THREE.BackSide,
      });
      outlineMesh = new THREE.Mesh(geometry, outlineMat);
      outlineMesh.name = `${sub.materialName}__outline`;
      outlineMesh.visible =
        !isHidden && !useHeatmap && !opts.wireframe && opts.shadingMode === 'mmd' && opts.showOutline;
      group.add(outlineMesh);
    }

    entries.push({
      sub,
      geometry,
      meshObj,
      outlineMesh,
      materialKey: `${useHeatmap ? 'hm' : opts.shadingMode}`,
      isSemiTransparent,
    });
    runningVertexOffset += vertCount;
  }

  return { group, entries };
}

function buildGhostOverlay(
  payload: Preview3dMeshPayload,
  hiddenMaterials: Record<string, boolean>,
): { group: THREE.Group; entries: Array<{ materialName: string; meshObj: THREE.Mesh }> } {
  const group = new THREE.Group();
  const entries: Array<{ materialName: string; meshObj: THREE.Mesh }> = [];
  const convertPmx = payload.format === 'pmx';

  for (const sub of payload.submeshes) {
    const vertCount = Math.floor(sub.positions.length / 3);
    if (vertCount === 0) continue;
    const geometry = buildSubmeshGeometry(sub, convertPmx);
    const material = new THREE.MeshStandardMaterial({
      color: new THREE.Color('#38BDF8'),
      transparent: true,
      opacity: 0.32,
      wireframe: true,
      depthWrite: false,
    });
    const meshObj = new THREE.Mesh(geometry, material);
    meshObj.name = sub.materialName;
    meshObj.visible = !hiddenMaterials[sub.materialName];
    group.add(meshObj);
    entries.push({ materialName: sub.materialName, meshObj });
  }

  return { group, entries };
}

function buildSkeletonGroup(payload: Preview3dMeshPayload): THREE.Group {
  const group = new THREE.Group();
  if (payload.bones.length === 0) return group;
  const zSign = payload.format === 'pmx' ? -1 : 1;

  const pts: number[] = [];
  for (const bone of payload.bones) {
    pts.push(
      bone.parentPos[0],
      bone.parentPos[1],
      bone.parentPos[2] * zSign,
      bone.pos[0],
      bone.pos[1],
      bone.pos[2] * zSign,
    );
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
  const mat = new THREE.LineBasicMaterial({
    color: 0x38bdf8,
    depthTest: false,
    transparent: true,
    opacity: 0.88,
  });
  const lines = new THREE.LineSegments(geo, mat);
  lines.renderOrder = 10;
  group.add(lines);
  return group;
}

function buildRigidBodiesGroup(payload: Preview3dMeshPayload): THREE.Group {
  const group = new THREE.Group();
  const convertPmx = payload.format === 'pmx';
  for (const rb of payload.rigidBodies) {
    let geo: THREE.BufferGeometry;
    const [sx, sy, sz] = rb.size;
    if (rb.shape === 'sphere') {
      geo = new THREE.SphereGeometry(Math.max(0.05, sx), 12, 10);
    } else if (rb.shape === 'capsule') {
      geo = new THREE.CapsuleGeometry(Math.max(0.05, sx), Math.max(0.05, sy), 6, 10);
    } else {
      geo = new THREE.BoxGeometry(
        Math.max(0.05, sx * 2),
        Math.max(0.05, sy * 2),
        Math.max(0.05, sz * 2),
      );
    }
    const mat = new THREE.MeshBasicMaterial({
      color: rb.physicsMode === 0 ? 0xf59e0b : 0xc084fc,
      wireframe: true,
      transparent: true,
      opacity: 0.55,
      depthTest: false,
    });
    const m = new THREE.Mesh(geo, mat);
    if (convertPmx) {
      m.position.set(rb.position[0], rb.position[1], -rb.position[2]);
      m.rotation.set(-rb.rotation[0], -rb.rotation[1], rb.rotation[2], 'YXZ');
    } else {
      m.position.set(rb.position[0], rb.position[1], rb.position[2]);
      m.rotation.set(rb.rotation[0], rb.rotation[1], rb.rotation[2]);
    }
    m.renderOrder = 11;
    group.add(m);
  }
  return group;
}

function disposeMaterialTextures(mat: THREE.Material) {
  const std = mat as THREE.MeshStandardMaterial & Record<string, unknown>;
  const texKeys = ['map', 'normalMap', 'roughnessMap', 'metalnessMap', 'emissiveMap', 'aoMap', 'alphaMap'];
  for (const key of texKeys) {
    const val = std[key];
    if (val && typeof val === 'object' && 'isTexture' in (val as object)) {
      (val as THREE.Texture).dispose();
    }
  }
}

function disposeObject3D(root: THREE.Object3D, disposeTextures = false) {
  const disposedGeos = new Set<THREE.BufferGeometry>();
  const disposedMats = new Set<THREE.Material>();
  root.traverse((obj) => {
    const mesh = obj as THREE.Mesh;
    if (mesh.geometry && !disposedGeos.has(mesh.geometry)) {
      disposedGeos.add(mesh.geometry);
      mesh.geometry.dispose();
    }
    const mats = Array.isArray(mesh.material)
      ? mesh.material
      : mesh.material
        ? [mesh.material]
        : [];
    for (const m of mats) {
      if (!disposedMats.has(m)) {
        disposedMats.add(m);
        if (disposeTextures) disposeMaterialTextures(m);
        m.dispose();
      }
    }
  });
}

function computePresetPosition(
  view: CameraPresetView,
  center: THREE.Vector3,
  maxDim: number,
): THREE.Vector3 {
  const dist = maxDim * 1.55;
  switch (view) {
    case 'back':
      return new THREE.Vector3(center.x, center.y + maxDim * 0.08, center.z - dist);
    case 'left':
      return new THREE.Vector3(center.x - dist, center.y + maxDim * 0.08, center.z);
    case 'right':
      return new THREE.Vector3(center.x + dist, center.y + maxDim * 0.08, center.z);
    case 'reset':
      return new THREE.Vector3(center.x + maxDim * 0.14, center.y + maxDim * 0.08, center.z + dist);
    case 'front':
    default:
      return new THREE.Vector3(center.x, center.y + maxDim * 0.08, center.z + dist);
  }
}

export default function ModelViewer3D({
  mesh,
  overlayMesh,
  vertexDiff,
  wireframe,
  showBones,
  showRigidBodies,
  showHeatmap,
  shadingMode = 'mmd',
  showOutline = false,
  cameraPreset = null,
  hiddenMaterials,
  externalCamera,
  onCameraChange,
  onGlbMaterialsLoaded,
  onGlbStatsLoaded,
  label,
}: ModelViewer3DProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const rendererRef = useRef<THREE.WebGLRenderer | null>(null);
  const sceneRef = useRef<THREE.Scene | null>(null);
  const gridRef = useRef<THREE.GridHelper | null>(null);
  const contentRootRef = useRef<THREE.Group | null>(null);
  const dummyTextureRef = useRef<THREE.DataTexture | null>(null);
  const cameraRef = useRef<THREE.PerspectiveCamera | null>(null);
  const controlsRef = useRef<OrbitControls | null>(null);
  const sceneDataRef = useRef<BuiltSceneData | null>(null);
  const requestRenderRef = useRef<() => void>(() => {});
  const onCameraChangeRef = useRef(onCameraChange);
  onCameraChangeRef.current = onCameraChange;
  const onGlbMaterialsLoadedRef = useRef(onGlbMaterialsLoaded);
  onGlbMaterialsLoadedRef.current = onGlbMaterialsLoaded;
  const onGlbStatsLoadedRef = useRef(onGlbStatsLoaded);
  onGlbStatsLoadedRef.current = onGlbStatsLoaded;
  const lastFramedMeshRef = useRef<Preview3dMeshPayload | null>(null);
  const toggleStateRef = useRef({
    wireframe,
    showBones,
    showRigidBodies,
    showHeatmap,
    shadingMode,
    showOutline,
    hiddenMaterials,
    vertexDiff,
  });
  toggleStateRef.current = {
    wireframe,
    showBones,
    showRigidBodies,
    showHeatmap,
    shadingMode,
    showOutline,
    hiddenMaterials,
    vertexDiff,
  };
  const modelBoundsRef = useRef<{ center: THREE.Vector3; maxDim: number }>({
    center: new THREE.Vector3(0, 9, 0),
    maxDim: 16,
  });
  const textureCacheRef = useRef<Map<string, THREE.Texture>>(new Map());
  const applyingExternalRef = useRef(false);
  const [webglError, setWebglError] = useState<string | null>(null);
  const [glbLoading, setGlbLoading] = useState(false);
  const [glbError, setGlbError] = useState<string | null>(null);

  const unavailableText =
    glbError ||
    (mesh.submeshes.length === 0 && !mesh.glbUrl ? mesh.unavailableReason : null) ||
    null;

  // (a) Persistent WebGLRenderer, scene, camera, OrbitControls lifecycle with render-on-demand
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false });
    } catch (err) {
      setWebglError(
        err instanceof Error ? err.message : '当前浏览器环境不支持 WebGL 渲染上下文',
      );
      return;
    }

    setWebglError(null);
    const width = Math.max(container.clientWidth, 320);
    const height = Math.max(container.clientHeight, 260);
    renderer.setSize(width, height, false);
    renderer.domElement.style.width = '100%';
    renderer.domElement.style.height = '100%';
    renderer.domElement.style.display = 'block';
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    renderer.setClearColor(0x0d1016, 1);
    renderer.outputColorSpace = THREE.SRGBColorSpace;

    container.innerHTML = '';
    container.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    scene.add(new THREE.AmbientLight(0xf1f5f9, 0.85));

    const keyLight = new THREE.DirectionalLight(0xffffff, 1.15);
    keyLight.position.set(12, 20, 22);
    scene.add(keyLight);

    const fillLight = new THREE.DirectionalLight(0xc7dcff, 0.45);
    fillLight.position.set(-14, 10, 12);
    scene.add(fillLight);

    const rimLight = new THREE.DirectionalLight(0x60a5fa, 0.55);
    rimLight.position.set(-12, 14, -18);
    scene.add(rimLight);

    const grid = new THREE.GridHelper(32, 32, 0x2c364a, 0x1a202c);
    scene.add(grid);

    const contentRoot = new THREE.Group();
    scene.add(contentRoot);

    const dummyTexture = createDummyTexture();
    const camera = new THREE.PerspectiveCamera(40, width / height, 0.05, 560);
    camera.position.copy(computePresetPosition('front', new THREE.Vector3(0, 9, 0), 16));

    const controls = new OrbitControls(camera, renderer.domElement);
    controls.target.set(0, 9, 0);
    controls.enableDamping = true;
    controls.dampingFactor = 0.08;
    controls.update();

    rendererRef.current = renderer;
    sceneRef.current = scene;
    gridRef.current = grid;
    contentRootRef.current = contentRoot;
    dummyTextureRef.current = dummyTexture;
    cameraRef.current = camera;
    controlsRef.current = controls;

    // Render-on-demand loop: settles to 0 FPS when camera & scene are idle.
    let rafId = 0;
    const prevCamPos = new THREE.Vector3();
    const prevTarget = new THREE.Vector3();
    const renderFrame = () => {
      rafId = 0;
      prevCamPos.copy(camera.position);
      prevTarget.copy(controls.target);
      const changed = controls.update();
      renderer.render(scene, camera);
      const moved =
        changed ||
        prevCamPos.distanceToSquared(camera.position) > 1e-8 ||
        prevTarget.distanceToSquared(controls.target) > 1e-8;
      if (moved) {
        requestRender();
      }
    };
    const requestRender = () => {
      if (rafId === 0) {
        rafId = window.requestAnimationFrame(renderFrame);
      }
    };
    requestRenderRef.current = requestRender;

    const handleControlChange = () => {
      requestRender();
      if (applyingExternalRef.current || !onCameraChangeRef.current) return;
      onCameraChangeRef.current({
        position: [camera.position.x, camera.position.y, camera.position.z],
        target: [controls.target.x, controls.target.y, controls.target.z],
      });
    };
    controls.addEventListener('change', handleControlChange);

    const handleResize = () => {
      if (!container) return;
      const w = Math.max(Math.floor(container.clientWidth), 200);
      const h = Math.max(Math.floor(container.clientHeight), 200);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h, false);
      requestRender();
    };
    window.addEventListener('resize', handleResize);
    let resizeObserver: ResizeObserver | null = null;
    if (typeof ResizeObserver !== 'undefined') {
      resizeObserver = new ResizeObserver(() => handleResize());
      resizeObserver.observe(container);
    }

    const textureCache = textureCacheRef.current;
    requestRender();

    return () => {
      if (rafId !== 0) {
        window.cancelAnimationFrame(rafId);
        rafId = 0;
      }
      requestRenderRef.current = () => {};
      window.removeEventListener('resize', handleResize);
      if (resizeObserver) resizeObserver.disconnect();
      controls.removeEventListener('change', handleControlChange);
      controls.dispose();
      if (sceneDataRef.current) {
        sceneDataRef.current.cancelTextures();
        for (const rec of sceneDataRef.current.glbEntries) {
          const origMats = Array.isArray(rec.originalMaterial)
            ? rec.originalMaterial
            : [rec.originalMaterial];
          origMats.forEach((m) => {
            disposeMaterialTextures(m);
            m.dispose();
          });
          rec.clayMaterial.dispose();
        }
        sceneDataRef.current = null;
      }
      disposeObject3D(contentRoot, false);
      contentRoot.clear();
      dummyTexture.dispose();
      grid.dispose();
      textureCache.forEach((tex) => tex.dispose());
      textureCache.clear();
      renderer.dispose();
      renderer.forceContextLoss();
      rendererRef.current = null;
      sceneRef.current = null;
      gridRef.current = null;
      contentRootRef.current = null;
      dummyTextureRef.current = null;
      cameraRef.current = null;
      controlsRef.current = null;
      lastFramedMeshRef.current = null;
    };
  }, []);

  // (b) Build geometries & scene overlays ONLY when mesh / overlay / vertexDiff payloads change
  useEffect(() => {
    const contentRoot = contentRootRef.current;
    const dummyTexture = dummyTextureRef.current;
    const camera = cameraRef.current;
    const controls = controlsRef.current;
    if (!contentRoot || !dummyTexture || !camera || !controls) return;

    let cancelled = false;
    const isCancelled = () => cancelled;

    // Tear down previous mesh geometries & GLTF textures cleanly
    if (sceneDataRef.current) {
      sceneDataRef.current.cancelTextures();
      for (const rec of sceneDataRef.current.glbEntries) {
        const origMats = Array.isArray(rec.originalMaterial)
          ? rec.originalMaterial
          : [rec.originalMaterial];
        origMats.forEach((m) => {
          disposeMaterialTextures(m);
          m.dispose();
        });
        rec.clayMaterial.dispose();
      }
      sceneDataRef.current = null;
    }
    disposeObject3D(contentRoot, false);
    contentRoot.clear();
    setGlbError(null);

    const frameCameraToGroup = (group: THREE.Object3D, isMeterScale: boolean) => {
      const box = new THREE.Box3().setFromObject(group);
      const center = isMeterScale ? new THREE.Vector3(0, 0.85, 0) : new THREE.Vector3(0, 9, 0);
      const size = isMeterScale ? new THREE.Vector3(0.8, 1.6, 0.8) : new THREE.Vector3(8, 16, 8);
      if (!box.isEmpty()) {
        box.getCenter(center);
        box.getSize(size);
      }
      const minDimFloor = isMeterScale ? 0.25 : 2;
      const maxDim = Math.max(size.x, size.y, size.z, minDimFloor);
      modelBoundsRef.current = { center: center.clone(), maxDim };

      camera.near = Math.max(maxDim * 0.002, isMeterScale ? 0.001 : 0.05);
      camera.far = Math.max(maxDim * 40, isMeterScale ? 50 : 100);
      camera.updateProjectionMatrix();

      if (gridRef.current) {
        const gridScale = isMeterScale ? Math.max(maxDim / 10, 0.08) : Math.max(maxDim / 16, 0.5);
        gridRef.current.scale.setScalar(gridScale);
        gridRef.current.position.y = box.isEmpty() ? 0 : box.min.y;
      }

      const frontPos = computePresetPosition('front', center, maxDim);
      applyingExternalRef.current = true;
      camera.position.copy(frontPos);
      controls.target.copy(center);
      controls.update();
      applyingExternalRef.current = false;
    };

    // GLB sidecar preview path (headless-safe via auth-safe fetch + GLTFLoader.parse)
    if (mesh.format === 'glb' && mesh.glbUrl) {
      const abortController = new AbortController();
      setGlbLoading(true);
      const glbUrl = mesh.glbUrl;

      void (async () => {
        try {
          const buf = await fetchBlobArrayBuffer(glbUrl, { signal: abortController.signal });
          if (cancelled) return;
          const loader = new GLTFLoader();
          loader.parse(
            buf,
            '',
            (gltf) => {
              if (cancelled) {
                disposeObject3D(gltf.scene, true);
                return;
              }
              const toggles = toggleStateRef.current;
              const glbEntries: GlbMeshRecord[] = [];
              const seenNames = new Set<string>();
              let totalVerts = 0;
              let totalFaces = 0;
              let unnamedIdx = 0;

              gltf.scene.traverse((obj) => {
                const m = obj as THREE.Mesh;
                if (!m.isMesh) return;
                const posAttr = m.geometry.getAttribute('position');
                if (posAttr) totalVerts += posAttr.count;
                if (m.geometry.index) totalFaces += Math.floor(m.geometry.index.count / 3);
                else if (posAttr) totalFaces += Math.floor(posAttr.count / 3);

                const firstMat = Array.isArray(m.material) ? m.material[0] : m.material;
                const matName =
                  (firstMat && firstMat.name ? firstMat.name : '') ||
                  m.name ||
                  `Material_${unnamedIdx++}`;
                seenNames.add(matName);

                const clayMat = new THREE.MeshStandardMaterial({
                  color: 0xd9dde6,
                  roughness: 0.6,
                  metalness: 0.05,
                  wireframe: toggles.wireframe,
                  side: THREE.DoubleSide,
                });

                const applyWire = (mat: THREE.Material) => {
                  if ('wireframe' in mat) {
                    (mat as THREE.MeshStandardMaterial).wireframe = toggles.wireframe;
                  }
                };
                if (Array.isArray(m.material)) m.material.forEach(applyWire);
                else if (m.material) applyWire(m.material);

                const useClay = toggles.shadingMode === 'clay';
                const origMat = m.material;
                if (useClay) m.material = clayMat;
                m.visible = !toggles.hiddenMaterials[matName];

                glbEntries.push({
                  materialName: matName,
                  meshObj: m,
                  originalMaterial: origMat,
                  clayMaterial: clayMat,
                  usingClay: useClay,
                });
              });

              contentRoot.add(gltf.scene);
              sceneDataRef.current = {
                entries: [],
                glbEntries,
                primaryGroup: gltf.scene,
                ghostEntries: [],
                ghostGroup: null,
                bonesGroup: null,
                rigidBodiesGroup: null,
                cancelTextures: () => {
                  cancelled = true;
                  abortController.abort();
                },
              };

              if (lastFramedMeshRef.current !== mesh) {
                lastFramedMeshRef.current = mesh;
                frameCameraToGroup(gltf.scene, true);
              }
              onGlbMaterialsLoadedRef.current?.(Array.from(seenNames));
              if (totalVerts > 0 || totalFaces > 0) {
                onGlbStatsLoadedRef.current?.({ vertexCount: totalVerts, faceCount: totalFaces });
              }
              setGlbLoading(false);
              requestRenderRef.current();
            },
            (err) => {
              if (cancelled) return;
              setGlbLoading(false);
              setGlbError(err instanceof Error ? err.message : '解析 GLB 模型失败');
            },
          );
        } catch (err) {
          if (cancelled || abortController.signal.aborted) return;
          setGlbLoading(false);
          setGlbError(err instanceof Error ? err.message : '加载 GLB 预览文件失败');
        }
      })();

      return () => {
        cancelled = true;
        abortController.abort();
      };
    }

    setGlbLoading(false);
    const toggles = toggleStateRef.current;

    // Estimate height before creating outlines so outline thickness scales cleanly
    let minY = Number.POSITIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;
    for (const sub of mesh.submeshes) {
      for (let i = 1; i < sub.positions.length; i += 3) {
        const y = sub.positions[i];
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
    const approxHeight =
      Number.isFinite(minY) && Number.isFinite(maxY) && maxY > minY ? maxY - minY : 16;
    const outlineUnitScale = approxHeight * 0.0014;

    const { group: primaryGroup, entries } = buildPrimarySubmeshes(mesh, {
      wireframe: toggles.wireframe,
      useHeatmap: toggles.showHeatmap,
      shadingMode: toggles.shadingMode,
      showOutline: toggles.showOutline,
      vertexDiff,
      hiddenMaterials: toggles.hiddenMaterials,
      textureCache: textureCacheRef.current,
      dummyTexture,
      outlineUnitScale,
      isCancelled,
      onTextureLoaded: () => requestRenderRef.current(),
    });
    contentRoot.add(primaryGroup);

    let ghostGroup: THREE.Group | null = null;
    let ghostEntries: Array<{ materialName: string; meshObj: THREE.Mesh }> = [];
    if (overlayMesh) {
      const builtGhost = buildGhostOverlay(overlayMesh, toggles.hiddenMaterials);
      ghostGroup = builtGhost.group;
      ghostEntries = builtGhost.entries;
      contentRoot.add(ghostGroup);
    }

    const bonesGroup = mesh.bones.length > 0 ? buildSkeletonGroup(mesh) : null;
    if (bonesGroup) {
      bonesGroup.visible = toggles.showBones;
      contentRoot.add(bonesGroup);
    }
    const rigidBodiesGroup = mesh.rigidBodies.length > 0 ? buildRigidBodiesGroup(mesh) : null;
    if (rigidBodiesGroup) {
      rigidBodiesGroup.visible = toggles.showRigidBodies;
      contentRoot.add(rigidBodiesGroup);
    }

    sceneDataRef.current = {
      entries,
      glbEntries: [],
      primaryGroup,
      ghostEntries,
      ghostGroup,
      bonesGroup,
      rigidBodiesGroup,
      cancelTextures: () => {
        cancelled = true;
      },
    };

    // Frame camera automatically only when the primary mesh asset changes
    if (lastFramedMeshRef.current !== mesh) {
      lastFramedMeshRef.current = mesh;
      frameCameraToGroup(primaryGroup, false);
    }

    requestRenderRef.current();

    return () => {
      cancelled = true;
    };
  }, [mesh, overlayMesh, vertexDiff]);

  // (c) Incremental lightweight toggle updates (no WebGL teardown, no geometry rebuild, no camera reset)
  useEffect(() => {
    const data = sceneDataRef.current;
    const dummyTexture = dummyTextureRef.current;
    if (!data || !dummyTexture) return;

    let cancelled = false;
    const isCancelled = () => cancelled;

    const hasVertexDiffMask =
      Boolean(vertexDiff?.topologyMatched) && Array.isArray(vertexDiff?.vertexMask);
    const effectiveHeatmap = showHeatmap && hasVertexDiffMask;
    const nextMaterialKey = effectiveHeatmap ? 'hm' : shadingMode;

    for (const entry of data.entries) {
      const isHidden = Boolean(hiddenMaterials[entry.sub.materialName]);
      entry.meshObj.visible = !isHidden;

      if (entry.materialKey !== nextMaterialKey) {
        const oldMat = entry.meshObj.material;
        entry.meshObj.material = createMaterialForSubmesh(entry.sub, {
          wireframe,
          useHeatmap: effectiveHeatmap,
          shadingMode,
          textureCache: textureCacheRef.current,
          dummyTexture,
          isCancelled,
          onTextureLoaded: () => requestRenderRef.current(),
        });
        entry.materialKey = nextMaterialKey;
        if (Array.isArray(oldMat)) oldMat.forEach((m) => m.dispose());
        else oldMat.dispose();
      } else {
        const mat = entry.meshObj.material as THREE.MeshStandardMaterial | THREE.ShaderMaterial;
        if ('wireframe' in mat && mat.wireframe !== wireframe) {
          mat.wireframe = wireframe;
          mat.needsUpdate = true;
        }
      }

      if (entry.outlineMesh) {
        entry.outlineMesh.visible =
          !isHidden && !effectiveHeatmap && !wireframe && shadingMode === 'mmd' && showOutline;
      }
    }

    for (const ghost of data.ghostEntries) {
      ghost.meshObj.visible = !hiddenMaterials[ghost.materialName];
    }

    // Apply shading, wireframe & visibility updates on GLB meshes without re-fetching
    const useClayForGlb = shadingMode === 'clay';
    for (const rec of data.glbEntries) {
      rec.meshObj.visible = !hiddenMaterials[rec.materialName];
      if (rec.usingClay !== useClayForGlb) {
        rec.meshObj.material = useClayForGlb ? rec.clayMaterial : rec.originalMaterial;
        rec.usingClay = useClayForGlb;
      }
      const activeMats = Array.isArray(rec.meshObj.material)
        ? rec.meshObj.material
        : [rec.meshObj.material];
      for (const m of activeMats) {
        if ('wireframe' in m) {
          (m as THREE.MeshStandardMaterial).wireframe = wireframe;
        }
      }
    }

    if (data.bonesGroup) data.bonesGroup.visible = showBones;
    if (data.rigidBodiesGroup) data.rigidBodiesGroup.visible = showRigidBodies;

    requestRenderRef.current();

    return () => {
      cancelled = true;
    };
  }, [wireframe, showBones, showRigidBodies, showHeatmap, shadingMode, showOutline, hiddenMaterials, vertexDiff]);

  // Apply quick camera preset views (正面 / 背面 / 左侧 / 右侧 / 重置)
  useEffect(() => {
    if (!cameraPreset || !cameraRef.current || !controlsRef.current) return;
    const { center, maxDim } = modelBoundsRef.current;
    const nextPos = computePresetPosition(cameraPreset.view, center, maxDim);
    cameraRef.current.position.copy(nextPos);
    controlsRef.current.target.copy(center);
    controlsRef.current.update();
    requestRenderRef.current();
    if (onCameraChangeRef.current) {
      onCameraChangeRef.current({
        position: [nextPos.x, nextPos.y, nextPos.z],
        target: [center.x, center.y, center.z],
      });
    }
  }, [cameraPreset?.seq, cameraPreset?.view]);

  // Apply synchronized camera updates from sibling viewport
  useEffect(() => {
    if (!externalCamera || !cameraRef.current || !controlsRef.current) return;
    applyingExternalRef.current = true;
    cameraRef.current.position.set(...externalCamera.position);
    controlsRef.current.target.set(...externalCamera.target);
    controlsRef.current.update();
    applyingExternalRef.current = false;
    requestRenderRef.current();
  }, [externalCamera]);

  return (
    <div className="relative flex-1 min-w-0 min-h-[320px] h-full rounded-xl bg-[#0D1016] border border-[#242B39] overflow-hidden flex flex-col">
      {label && (
        <div className="absolute top-2.5 left-2.5 z-10 px-2.5 py-1 rounded-lg bg-[#0D1016]/85 backdrop-blur-sm border border-white/10 text-[11px] font-mono-num text-[#DCE2EE]">
          {label}
        </div>
      )}

      <div className="relative flex-1 w-full h-full min-h-0">
        <div ref={containerRef} className="w-full h-full min-h-0" />
        {unavailableText && (
          <div
            data-testid="preview3d-unavailable-card"
            className="absolute inset-0 z-20 bg-[#0D1016] flex flex-col items-center justify-center p-6 text-center space-y-2 text-[#9BA5B8]"
          >
            <div className="text-[13px] font-semibold text-[#E8EDF7]">
              暂无法渲染该 3D 预览
            </div>
            <div className="text-[12px] text-[#A2AFC6] max-w-md leading-relaxed">
              {unavailableText}
            </div>
          </div>
        )}
        {!unavailableText && webglError && (
          <div
            data-testid="webgl-fallback-view"
            className="absolute inset-0 z-20 bg-[#0D1016] flex flex-col items-center justify-center p-6 text-center space-y-2 text-[#9BA5B8]"
          >
            <div className="text-[13px] font-semibold text-[#E8EDF7]">
              3D 几何载荷已就绪（无 WebGL 环境降级展示）
            </div>
            <div className="text-[11.5px] font-mono-num text-[#8792A7]">
              {mesh.fileName} · {mesh.vertexCount} 顶点 · {mesh.faceCount} 面 ·{' '}
              {mesh.submeshes.length} 材质组 · {mesh.bones.length} 骨骼 ·{' '}
              {mesh.rigidBodies.length} 刚体
            </div>
            <div className="text-[11px] text-[#6F798D]">{webglError}</div>
          </div>
        )}
        {!unavailableText && !webglError && glbLoading && (
          <div className="absolute inset-0 z-20 bg-[#0D1016]/75 backdrop-blur-xs flex items-center justify-center text-[12.5px] text-[#C8D8F5]">
            正在加载并解析 GLB 3D 预览…
          </div>
        )}
      </div>
    </div>
  );
}
