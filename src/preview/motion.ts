import { Quaternion, Vector3 } from 'three';

type Key = [number, number[], number[], number[]];
type Tracks = Record<string, Key[]>;
export type Motion = { end: number; k: Tracks };
const supported = new Set([
  '全ての親',
  'センター',
  'グルーブ',
  '上半身',
  '上半身2',
  '下半身',
  '首',
  '頭',
  ...['左', '右'].flatMap((side) =>
    ['肩', '腕', 'ひじ', '手首', '足', 'ひざ', '足首', '足ＩＫ'].map((x) => side + x),
  ),
]);
const boneName = (s: string) => s.trim().replace(/足ik$/i, '足ＩＫ').replace('上半身２', '上半身2');
const sjis = new TextDecoder('shift_jis');
const utf = new TextDecoder('utf-8');

export function parseMotion(bytes: ArrayBuffer, pose = false): Motion {
  const k: Tracks = Object.create(null);
  let end = 0;
  if (pose) {
    const utfText = utf.decode(bytes);
    const text = (utfText.includes('\uFFFD') ? sjis.decode(bytes) : utfText).replace(/\/\/.*/g, '');
    if (!text.includes('Vocaloid Pose Data')) throw new Error('VPD 文件头无效');
    for (const row of text.matchAll(/Bone\d+\s*\{\s*([^\r\n]+)\s+([^;]+);\s*([^;]+);/g)) {
      const name = boneName(row[1]);
      if (!supported.has(name)) continue;
      const p = row[2].split(',').map(Number),
        q = row[3].split(',').map(Number);
      if (p.length !== 3 || q.length !== 4 || !p.concat(q).every(Number.isFinite))
        throw new Error('姿势坐标无效');
      k[name] = [[0, p, q, []]];
    }
  } else {
    const data = new DataView(bytes);
    const header = utf.decode(new Uint8Array(bytes, 0, Math.min(30, bytes.byteLength)));
    if (!header.startsWith('Vocaloid Motion Data')) throw new Error('VMD 文件头无效');
    let at = header.includes('0002') ? 50 : 40;
    if (at + 4 > data.byteLength) throw new Error('VMD 文件头不完整');
    const size = data.getUint32(at, true);
    at += 4;
    if (size > 1_000_000 || size * 111 > data.byteLength - at)
      throw new Error('VMD 关键帧数量无效或文件不完整');
    for (let i = 0; i < size; i++, at += 111) {
      const frame = data.getUint32(at + 15, true);
      end = Math.max(end, frame);
      const raw = new Uint8Array(bytes, at, 15);
      const name = boneName(sjis.decode(raw.subarray(0, raw.includes(0) ? raw.indexOf(0) : 15)));
      if (!supported.has(name)) continue;
      const values = Array.from({ length: 7 }, (_, j) => data.getFloat32(at + 19 + 4 * j, true));
      if (!values.every(Number.isFinite)) throw new Error('动作包含无效坐标');
      (k[name] ??= []).push([
        frame,
        values.slice(0, 3),
        values.slice(3),
        Array.from(new Uint8Array(bytes, at + 47, 16)),
      ]);
    }
    for (const seq of Object.values(k)) seq.sort((a, b) => a[0] - b[0]);
  }
  if (!Object.keys(k).length)
    throw new Error('没有木偶可用的骨骼轨道。镜头、表情或灯光文件不能单独驱动木偶。');
  return { k, end };
}

function bezier(t: number, c: number[], channel: number) {
  const x1 = c[channel] / 127,
    y1 = c[channel + 4] / 127,
    x2 = c[channel + 8] / 127,
    y2 = c[channel + 12] / 127;
  if ((x1 === y1 && x2 === y2) || !Number.isFinite(x1)) return t;
  const cubic = (x: number, a: number, b: number) =>
    x * x * x + 3 * x * (1 - x) * (a * (1 - x) + b * x);
  let l = 0,
    r = 1;
  for (let i = 0; i < 12; i++) {
    const x = (l + r) * 0.5;
    if (cubic(x, x1, x2) < t) l = x;
    else r = x;
  }
  return cubic((l + r) * 0.5, y1, y2);
}
const V = (x = 0, y = 0, z = 0) => new Vector3(x, y, z);
const Q = (q: number[]) => new Quaternion().fromArray(q).normalize();

function sample(seq: Key[] | undefined, t: number, period: number) {
  if (!seq?.length) return { p: V(), q: new Quaternion() };
  let lo = 0,
    hi = seq.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (seq[mid][0] <= t) lo = mid + 1;
    else hi = mid;
  }
  const a = seq[lo - 1] ?? (period ? seq[seq.length - 1] : seq[0]);
  const b = seq[lo] ?? (period ? seq[0] : seq[seq.length - 1]);
  const start = a[0] - (lo === 0 ? period : 0),
    end = b[0] + (lo === seq.length ? period : 0);
  if (a === b || start === t || end <= start) return { p: V().fromArray(a[1]), q: Q(a[2]) };
  const f = Math.min(1, Math.max(0, (t - start) / (end - start)));
  const v = (j: number) => a[1][j] + (b[1][j] - a[1][j]) * bezier(f, b[3], j);
  return { p: V(v(0), v(1), v(2)), q: Q(a[2]).slerp(Q(b[2]), bezier(f, b[3], 3)) };
}

// A standard-proportion mannequin. Follow horizontal travel; keep vertical displacement.
export function joints(motion: Motion, frame: number, cycle: boolean) {
  const { k, end } = motion;
  const S = (name: string) => sample(k[name], frame, cycle ? end : 0);
  const child = (q: Quaternion, name: string) => q.clone().multiply(S(name).q);
  const point = (p: Vector3, q: Quaternion, x: number, y: number, z: number) =>
    V(x, y, z).applyQuaternion(q).add(p);
  const parent = S('全ての親'),
    center = S('センター'),
    groove = S('グルーブ');
  const base = parent.q.clone().multiply(center.q).multiply(groove.q);
  const offset = groove.p
    .applyQuaternion(center.q)
    .add(center.p)
    .applyQuaternion(parent.q)
    .add(parent.p);
  const root = offset.clone().add(V(0, 9.9, 0));
  const upper = child(base, '上半身'),
    lower = child(base, '下半身');
  const waist = point(root, upper, 0, 1.65, 0);
  const torso = child(upper, '上半身2');
  const chest = point(waist, torso, 0, 2.96, 0);
  const neck = point(chest, torso, 0, 0.62, 0);
  const head = point(neck, child(child(torso, '首'), '頭'), 0, 1.46, -0.12);
  const pts = [root, chest, neck, head];
  for (const [s, side] of [
    [-1, '右'],
    [1, '左'],
  ] as const) {
    const hip = point(root, lower, s * 0.94, 0, 0);
    const thigh = child(lower, side + '足');
    let knee: Vector3, ankle: Vector3, foot: Quaternion;
    if (k[side + '足ＩＫ']) {
      const ik = S(side + '足ＩＫ');
      foot = parent.q.clone().multiply(ik.q);
      ankle = ik.p
        .add(V(s * 0.94, 1, 0))
        .applyQuaternion(parent.q)
        .add(parent.p);
      // Analytic two-link leg IK in the knee's bending plane.
      const delta = ankle.clone().sub(hip);
      const dir = delta.clone().normalize();
      const bend = V(s * 0.05, 0, -1).applyQuaternion(thigh);
      bend.addScaledVector(dir, -bend.dot(dir)).normalize();
      knee = hip
        .clone()
        .lerp(ankle, 0.5)
        .addScaledVector(bend, Math.sqrt(Math.max(0.008, 4.61 ** 2 - delta.lengthSq() / 4)));
    } else {
      knee = point(hip, thigh, 0, -4.45, -0.12);
      const calf = child(thigh, side + 'ひざ');
      ankle = point(knee, calf, 0, -4.45, 0.12);
      foot = child(calf, side + '足首');
    }
    const toe = point(ankle, foot, 0, -0.65, -1.87);
    const clavicle = child(torso, side + '肩');
    const shoulder = point(chest, clavicle, s * 1.77, 0, 0);
    const arm = child(clavicle, side + '腕'),
      forearm = child(arm, side + 'ひじ');
    const elbow = point(shoulder, arm, s * 2.18, -1.78, 0);
    const wrist = point(elbow, forearm, s * 2.06, -1.67, 0);
    pts.push(hip, knee, ankle, toe, shoulder, elbow, wrist);
  }
  for (const p of pts) {
    p.x -= offset.x;
    p.z = offset.z - p.z;
  }
  return pts;
}
