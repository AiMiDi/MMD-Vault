import {
  AmbientLight,
  CanvasTexture,
  DirectionalLight,
  HemisphereLight,
  LatheGeometry,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  OrthographicCamera,
  PlaneGeometry,
  Scene,
  SphereGeometry,
  Vector2,
  Vector3,
  WebGLRenderer,
} from 'three';
import { joints, type Motion } from './motion';

type Point = Vector3;
const Y = new Vector3(0, 1, 0);
const mix = (a: Point, b: Point, t: number) => a.clone().lerp(b, t);

function surface(shadow = false) {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 256;
  const ctx = canvas.getContext('2d')!;
  if (shadow) {
    const fill = ctx.createRadialGradient(128, 128, 0, 128, 128, 128);
    fill.addColorStop(0, 'rgba(0,0,0,.78)');
    fill.addColorStop(1, 'rgba(0,0,0,0)');
    ctx.fillStyle = fill;
    ctx.fillRect(0, 0, 256, 256);
  } else {
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, 0, 256, 256);
    for (let i = 0; i < 170; i++) {
      const x = ((i * 79) % 262) - 3;
      ctx.strokeStyle = 'rgba(85,43,14,' + (0.032 + 0.025 * Math.cos(i * 6.1)) + ')';
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.bezierCurveTo(x + 5 + 3 * Math.sin(i), 85, x - 12 + 3 * Math.sin(i / 10), 175, x, 256);
      ctx.stroke();
    }
  }
  return new CanvasTexture(canvas);
}

// A single small rig per active player. No asset downloads or physics service.
export function createPuppet(canvas: HTMLCanvasElement) {
  const renderer = new WebGLRenderer({ canvas, antialias: true, alpha: true });
  const scene = new Scene(),
    camera = new OrthographicCamera(-12, 12, 12, -12, 0.1, 160);
  const grain = surface(),
    shade = surface(true);
  const wood = new MeshStandardMaterial({ color: 0xecba83, map: grain, roughness: 0.55 });
  const joint = new MeshStandardMaterial({ color: 0x96603c, map: grain, roughness: 0.75 });
  const blue = new MeshBasicMaterial({ color: 0x6dbeff });
  const pale = new MeshBasicMaterial({ color: 0xe4f1ff });
  const shadow = new MeshBasicMaterial({ map: shade, transparent: true, depthWrite: false });
  const ball = new SphereGeometry(1, 24, 16);
  const lathe = (points: number[][]) =>
    new LatheGeometry(
      points.map(([y, x]) => new Vector2(x, y)),
      32,
    );
  const limb = lathe([
    [0, 0],
    [0, 0.65],
    [0.03, 0.82],
    [0.1, 0.97],
    [0.24, 1],
    [0.55, 0.91],
    [0.91, 0.74],
    [0.98, 0.68],
    [1, 0.55],
    [1, 0],
  ]);
  const chest = lathe([
    [0, 0],
    [0, 0.53],
    [0.04, 0.62],
    [0.25, 0.77],
    [0.56, 0.95],
    [0.74, 1],
    [0.88, 0.95],
    [0.99, 0.61],
    [1, 0],
  ]);
  const skull = lathe([
    [0, 0],
    [0.035, 0.37],
    [0.12, 0.65],
    [0.35, 0.9],
    [0.54, 1],
    [0.75, 0.93],
    [0.9, 0.7],
    [0.98, 0.34],
    [1, 0],
  ]);
  const plane = new PlaneGeometry(1, 1);
  const meshes: Mesh[] = [];
  let index = 0;
  function mesh(geo: typeof limb | typeof ball | typeof plane, mat: typeof wood | typeof blue) {
    if (!meshes[index]) {
      meshes[index] = new Mesh(geo, mat);
      scene.add(meshes[index]);
    }
    const o = meshes[index++];
    o.visible = true;
    o.geometry = geo;
    o.material = mat;
    o.quaternion.identity();
    return o;
  }
  const main = new DirectionalLight(0xfff3dd, 2.15);
  main.position.set(-7, 13, 6);
  const rim = new DirectionalLight(0xc4ddff, 2);
  rim.position.set(4, 7, -7);
  scene.add(
    main,
    rim,
    new HemisphereLight(0xfff8ee, 0x786458, 1.65),
    new AmbientLight(0xffffff, 0.22),
  );
  let lastMotion: Motion | null = null;
  let mid = 9.5;
  function draw(motion: Motion, frame: number, angle: number, skeleton: boolean, cycle: boolean) {
    const w = Math.max(1, canvas.clientWidth),
      h = Math.max(1, canvas.clientHeight);
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr))
      renderer.setSize(Math.floor(w * dpr), Math.floor(h * dpr), false);
    const p = joints(motion, frame, cycle);
    const [base, top, neck, head] = p;
    const theta = (angle * Math.PI) / 180;
    if (lastMotion !== motion) {
      // Keep the framing fixed over a jump instead of following each footfall.
      const centers = motion.k['センター'] ?? [];
      let height = 0;
      for (const key of centers) height = Math.max(height, key[1][1]);
      mid = 9.5 + height / 2;
      lastMotion = motion;
    }
    const radius = Math.max(mid + 1.35, (9.5 * h) / w);
    camera.top = radius;
    camera.bottom = -radius;
    camera.left = (-radius * w) / h;
    camera.right = -camera.left;
    camera.position.set(-45 * Math.sin(theta), mid + 5, 45 * Math.cos(theta));
    camera.lookAt(0, mid, 0);
    camera.updateProjectionMatrix();
    index = 0;
    function sphere(at: Point, x: number, y = x, z = x, mat: typeof wood | typeof blue = joint) {
      const o = mesh(ball, mat);
      o.position.copy(at);
      o.scale.set(x, y, z);
      return o;
    }
    function section(
      a: Point,
      b: Point,
      r: number,
      geo = limb,
      mat: typeof wood | typeof blue = wood,
      depth = 1,
    ) {
      const o = mesh(geo, mat),
        dir = b.clone().sub(a);
      o.position.copy(a);
      o.scale.set(r, dir.length(), r * depth);
      o.quaternion.setFromUnitVectors(Y, dir.normalize());
      return o;
    }
    function contact(x: number, z: number, r: number, d: number) {
      const o = mesh(plane, shadow);
      o.position.set(x, -0.03, z);
      o.rotation.x = -Math.PI / 2;
      o.scale.set(r, d, 1);
    }
    contact(0, 0, 7.6, 12);
    for (const h of [4, 11]) if (p[h + 2].y < 2.4) contact(p[h + 2].x, p[h + 2].z + 0.4, 2.6, 4.6);
    if (skeleton) {
      const link = (i: number, j: number, mat = blue) => section(p[i], p[j], 0.16, limb, mat);
      link(0, 1, pale);
      link(1, 2, pale);
      link(2, 3, pale);
      for (const h of [4, 11]) {
        link(0, h);
        link(h, h + 1);
        link(h + 1, h + 2);
        link(h + 2, h + 3);
        link(1, h + 4);
        link(h + 4, h + 5);
        link(h + 5, h + 6);
      }
      p.forEach((pt, i) =>
        sphere(pt, i === 3 ? 0.74 : 0.27, i === 3 ? 0.94 : 0.27, i === 3 ? 0.74 : 0.27, pale),
      );
    } else {
      const pelvis = sphere(base, 1.48, 1.02, 1.12, wood);
      pelvis.quaternion.setFromUnitVectors(
        new Vector3(1, 0, 0),
        p[11].clone().sub(p[4]).normalize(),
      );
      sphere(mix(base, top, 0.225), 0.9, 0.95, 0.87);
      const trunk = section(mix(base, top, 0.32), mix(base, top, 1.07), 1.72, chest, wood, 0.7);
      const shoulders = p[15].clone().sub(p[8]).applyQuaternion(trunk.quaternion.clone().invert());
      trunk.rotateY(-Math.atan2(shoulders.z, shoulders.x));
      sphere(neck, 0.56, 0.65, 0.56);
      section(mix(neck, head, 0.2), mix(neck, head, 1.96), 1.08, skull, wood, 1.07);
      for (const h of [4, 11]) {
        const [hip, knee, ankle, toe, shoulder, elbow, wrist] = p.slice(h, h + 7);
        sphere(hip, 0.65);
        sphere(knee, 0.49);
        sphere(ankle, 0.39);
        section(mix(hip, knee, 0.09), mix(hip, knee, 0.92), 0.728);
        section(mix(knee, ankle, 0.08), mix(knee, ankle, 0.93), 0.575);
        const foot = sphere(mix(ankle, toe, 0.38), 0.53, 1.35, 0.49, wood);
        foot.quaternion.setFromUnitVectors(Y, toe.clone().sub(ankle).normalize());
        sphere(shoulder, 0.55);
        sphere(elbow, 0.36);
        sphere(wrist, 0.275);
        section(mix(shoulder, elbow, 0.13), mix(shoulder, elbow, 0.9), 0.504);
        section(mix(elbow, wrist, 0.115), mix(elbow, wrist, 0.915), 0.43);
        const hand = sphere(mix(elbow, wrist, 1.3), 0.36, 0.7, 0.29, wood);
        hand.quaternion.setFromUnitVectors(Y, wrist.clone().sub(elbow).normalize());
      }
    }
    for (let i = index; i < meshes.length; i++) meshes[i].visible = false;
    renderer.render(scene, camera);
  }
  return {
    draw,
    dispose() {
      for (const item of [
        grain,
        shade,
        wood,
        joint,
        blue,
        pale,
        shadow,
        ball,
        limb,
        chest,
        skull,
        plane,
      ])
        item.dispose();
      renderer.dispose();
    },
  };
}
