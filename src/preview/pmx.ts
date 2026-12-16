import type {
  CommitManifestFile,
  Preview3dMeshPayload,
  Preview3dResponse,
  Preview3dSubmesh,
  Preview3dVertexDiff,
} from '../types/models';

export interface ModelSource {
  commitId: string;
  file: CommitManifestFile;
  files: CommitManifestFile[];
  bytes: ArrayBuffer;
}
type V3 = [number, number, number];
type V4 = [number, number, number, number];
const invalid = (what: string): never => {
  throw new Error('无法在本机解析 PMX，' + what);
};

function normalize(path: string) {
  const parts: string[] = [];
  for (const part of path.replace(/\\/g, '/').split('/')) {
    if (part === '..') parts.pop();
    else if (part && part !== '.') parts.push(part);
  }
  return parts.join('/');
}

// PMX paths are lookup keys only. A texture must be present in the selected file list.
export function fileResolver<T extends { relPath: string }>(path: string, files: T[]) {
  const entries = files.map((file) => ({ path: normalize(file.relPath), file }));
  const dir = normalize(path).split('/').slice(0, -1).join('/');
  const match = (name: string) =>
    entries.find((e) => e.path === name) ??
    entries.find((e) => e.path.toLowerCase() === name.toLowerCase());
  return (name?: string | null) => {
    if (!name?.trim()) return null;
    const clean = normalize(name.trim());
    let entry = match(normalize(dir + '/' + name.trim())) ?? match(clean);
    if (!entry) {
      for (const part of [clean, clean.split('/').pop()!]) {
        const candidates = entries.filter((e) =>
          ('/' + e.path.toLowerCase()).endsWith('/' + part.toLowerCase()),
        );
        if (candidates.length === 1) {
          entry = candidates[0];
          break;
        }
      }
    }
    return entry?.file ?? null;
  };
}

export function textureResolver(path: string, files: CommitManifestFile[]) {
  const match = fileResolver(
    path,
    files.filter((f) => f.availableInVault && /^[\da-f]{64}$/i.test(f.blake3Hash)),
  );
  return (name?: string | null) => {
    const entry = match(name);
    return entry ? '/api/blobs/' + entry.blake3Hash : null;
  };
}

export function parsePmx(source: ModelSource, compare = false) {
  const { bytes, file, commitId } = source;
  const data = new DataView(bytes);
  let at = 0;
  function take(n: number) {
    if (n < 0 || n > data.byteLength - at) invalid('文件截断或长度无效');
    const start = at;
    at += n;
    return start;
  }
  const byte = () => data.getUint8(take(1));
  const int = () => data.getInt32(take(4), true);
  const float = () => {
    const x = data.getFloat32(take(4), true);
    return Number.isFinite(x) ? x : invalid('浮点数无效');
  };
  const v3 = (): V3 => [float(), float(), float()];
  const v4 = (): V4 => [float(), float(), float(), float()];
  const count = (stride: number, max = 1_000_000) => {
    const n = int();
    if (n < 0 || n > max || n * stride > bytes.byteLength - at)
      invalid('记录数量异常或超出预览上限');
    return n;
  };
  const index = (n: number) =>
    n === 1 ? data.getInt8(take(1)) : n === 2 ? data.getInt16(take(2), true) : int();
  if (data.getUint32(take(4)) !== 0x504d5820) invalid('缺少 PMX 文件头');
  const version = float();
  const header = byte();
  if (version < 2 || version > 2.101 || header < 8) invalid('只支持 PMX 2.0 / 2.1');
  const encoding = byte(),
    extra = byte();
  const vi = byte(),
    ti = byte(),
    mi = byte(),
    bi = byte(),
    morph = byte(),
    rigid = byte();
  if (
    encoding > 1 ||
    extra > 4 ||
    [vi, ti, mi, bi, morph, rigid].some((n) => ![1, 2, 4].includes(n))
  )
    invalid('索引宽度无效');
  take(header - 8);
  const decoder = new TextDecoder(encoding ? 'utf-8' : 'utf-16le');
  const str = () => {
    const len = count(1, 16 * 1024 * 1024);
    return decoder
      .decode(new Uint8Array(bytes, take(len), len))
      .replace(/\0+$/, '')
      .trim();
  };
  const name = () => {
    const jp = str(),
      en = str();
    return jp || en;
  };
  for (let i = 0; i < 4; i++) take(int());

  const n = count(37 + bi + 16 * extra, 3_000_000);
  const vertices = new Float32Array(n * 8);
  const weights = new Float32Array(compare ? n * 4 : 0);
  const boneIds = new Int32Array(weights.length).fill(-1);
  const kinds = new Uint8Array(compare ? n : 0);
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < 8; j++) vertices[i * 8 + j] = float();
    take(16 * extra);
    const kind = byte();
    if (kind > 4) invalid('不支持的权重类型');
    const slots = [1, 2, 4, 2, 4][kind];
    if (!compare) take(slots * bi + (slots === 1 ? 0 : slots === 2 ? 4 : 16));
    else {
      kinds[i] = kind;
      for (let j = 0; j < slots; j++) boneIds[i * 4 + j] = index(bi);
      if (slots === 1) weights[i * 4] = 1;
      if (slots === 2) {
        const w = float();
        weights[i * 4] = w;
        weights[i * 4 + 1] = 1 - w;
      }
      if (slots === 4) for (let j = 0; j < 4; j++) weights[i * 4 + j] = float();
    }
    if (kind === 3) take(36);
    take(4);
  }
  const faces = new Uint32Array(count(vi, 18_000_000));
  if (faces.length % 3) invalid('面索引数量异常');
  for (let i = 0; i < faces.length; i++) {
    const v =
      vi === 1 ? byte() : vi === 2 ? data.getUint16(take(2), true) : data.getUint32(take(4), true);
    if (v >= n) invalid('三角形引用了越界顶点');
    faces[i] = v;
  }
  const textures = Array.from({ length: count(4, 100_000) }, str);
  const resolve = textureResolver(file.relPath, source.files);
  const submeshes: Preview3dSubmesh[] = [];
  const local = new Int32Array(n).fill(-1);
  const projection: Uint32Array[] = [];
  let start = 0,
    total = 0;
  for (let m = 0, end = count(70, 20_000); m < end; m++) {
    const materialName = name() || 'Material_' + m;
    const diffuse = v4(),
      specular = v3(),
      specularPower = float(),
      ambient = v3();
    const flags = byte(),
      edgeColor = v4(),
      edgeScale = float();
    const texturePath = textures[index(ti)],
      sphereTexturePath = textures[index(ti)];
    const sphereMode = byte(),
      isSharedToon = byte() === 1;
    const sharedToonIndex = isSharedToon ? byte() : -1;
    const toonTexturePath = isSharedToon ? null : textures[index(ti)];
    take(int());
    const len = int();
    if (len < 0 || len % 3 || start + len > faces.length) invalid('材质面数不匹配');
    const indices = new Uint32Array(len);
    let size = 0;
    for (let j = 0; j < len; j++) {
      const ix = faces[start + j];
      if (local[ix] === -1) local[ix] = size++;
      indices[j] = local[ix];
    }
    total += size;
    if (total > 5_000_000) invalid('材质顶点数量过大');
    const positions = new Float32Array(size * 3),
      normals = new Float32Array(size * 3),
      uvs = new Float32Array(size * 2);
    const src = compare ? new Uint32Array(size) : null;
    for (let j = 0; j < len; j++) {
      const ix = faces[start + j],
        k = local[ix];
      if (k < 0) continue;
      local[ix] = -1;
      if (src) src[k] = ix;
      for (let a = 0; a < 3; a++) {
        positions[k * 3 + a] = vertices[ix * 8 + a];
        normals[k * 3 + a] = vertices[ix * 8 + 3 + a];
      }
      uvs[k * 2] = vertices[ix * 8 + 6];
      uvs[k * 2 + 1] = vertices[ix * 8 + 7];
    }
    if (src) projection.push(src);
    start += len;
    submeshes.push({
      materialIndex: m,
      materialName,
      diffuse,
      specular,
      specularPower,
      ambient,
      edgeColor,
      edgeScale,
      doubleSided: !!(flags & 1),
      edgeEnabled: !!(flags & 16),
      texturePath,
      textureUrl: resolve(texturePath),
      sphereMode,
      sphereTexturePath,
      sphereTextureUrl: resolve(sphereTexturePath),
      toonTexturePath,
      toonTextureUrl: resolve(toonTexturePath),
      isSharedToon,
      sharedToonIndex,
      positions,
      normals,
      uvs,
      indices,
    });
  }
  if (start !== faces.length) invalid('材质与面数不一致');
  const boneDefs = Array.from({ length: count(26, 100_000) }, () => {
    const label = name(),
      pos = v3();
    take(bi + 4);
    const flags = data.getUint16(take(2), true);
    const target = flags & 1 ? index(bi) : -1;
    const offset = flags & 1 ? null : v3();
    if (flags & 0x300) take(bi + 4);
    if (flags & 0x400) take(12);
    if (flags & 0x800) take(24);
    if (flags & 0x2000) take(4);
    if (flags & 0x20) {
      take(bi + 8);
      for (let j = count(bi + 1); j > 0; j--) {
        take(bi);
        if (byte()) take(24);
      }
    }
    return { label, pos, target, offset };
  });
  const bones = boneDefs.map((b) => ({
    name: b.label,
    parentPos: b.pos,
    pos: b.offset
      ? (b.pos.map((x, k) => x + b.offset![k]) as V3)
      : (boneDefs[b.target]?.pos ?? b.pos),
  }));
  const strides = [
    morph + 4,
    vi + 12,
    bi + 28,
    vi + 16,
    vi + 16,
    vi + 16,
    vi + 16,
    vi + 16,
    mi + 113,
    morph + 4,
    rigid + 25,
  ];
  for (let j = count(14); j > 0; j--) {
    take(int());
    take(int());
    byte();
    const stride = strides[byte()] ?? invalid('未知表情类型');
    take(count(stride, 5_000_000) * stride);
  }
  for (let j = count(13); j > 0; j--) {
    take(int());
    take(int());
    byte();
    for (let k = count(2); k > 0; k--) take(byte() ? morph : bi);
  }
  const rigidBodies = Array.from({ length: count(61, 100_000) }, () => {
    const label = name();
    take(bi + 3);
    const shape = (['sphere', 'box', 'capsule'] as const)[byte()] ?? invalid('未知刚体类型');
    const size = v3(),
      position = v3(),
      rotation = v3();
    take(20);
    return { name: label, shape, size, position, rotation, physicsMode: byte() };
  });
  const mesh: Preview3dMeshPayload = {
    commitId,
    fileId: file.fileId,
    fileName: normalize(file.relPath).split('/').pop()!,
    format: 'pmx',
    vertexCount: n,
    faceCount: faces.length / 3,
    submeshes,
    bones,
    rigidBodies,
  };
  return { mesh, vertices, faces, projection, weights, boneIds, kinds };
}

type Parsed = ReturnType<typeof parsePmx>;
function difference(a: Parsed, b: Parsed): Preview3dVertexDiff {
  const n = a.mesh.vertexCount;
  const mismatch = (reason: string, ratio: number) => ({
    topologyMatched: false,
    reason,
    coveragePct: Math.round(ratio * 1000) / 10,
    weightChangedCount: 0,
    positionChangedCount: 0,
    changedVertexCount: 0,
  });
  if (n !== b.mesh.vertexCount)
    return mismatch(
      '顶点数不同',
      Math.min(n, b.mesh.vertexCount) / Math.max(n, b.mesh.vertexCount),
    );
  let matches = 0;
  for (let i = 0; i < a.faces.length; i++) if (a.faces[i] === b.faces[i]) matches++;
  const length = Math.max(a.faces.length, b.faces.length);
  if (matches !== length) return mismatch('三角面索引不同', matches / length);
  const mask = new Uint8Array(n);
  let positionChangedCount = 0,
    weightChangedCount = 0;
  const delta = new Map<string, number>();
  function accumulate(model: Parsed, i: number, sign: number) {
    for (let j = i * 4; j < i * 4 + 4; j++) {
      const bone = model.boneIds[j],
        weight = model.weights[j];
      if (bone < 0 || Math.abs(weight) <= 1e-5) continue;
      const key = model.mesh.bones[bone]?.name || '#' + bone;
      delta.set(key, (delta.get(key) ?? 0) + weight * sign);
    }
  }
  for (let i = 0; i < n; i++) {
    const p = i * 8;
    if (
      Math.abs(a.vertices[p] - b.vertices[p]) > 1e-4 ||
      Math.abs(a.vertices[p + 1] - b.vertices[p + 1]) > 1e-4 ||
      Math.abs(a.vertices[p + 2] - b.vertices[p + 2]) > 1e-4
    ) {
      mask[i] = 2;
      positionChangedCount++;
      continue;
    }
    delta.clear();
    accumulate(a, i, 1);
    accumulate(b, i, -1);
    let changed = a.kinds[i] !== b.kinds[i];
    for (const d of delta.values()) if (Math.abs(d) > 1e-4) changed = true;
    if (changed) {
      mask[i] = 1;
      weightChangedCount++;
    }
  }
  const vertexMask: number[] = [];
  for (const sub of a.projection) for (const ix of sub) vertexMask.push(mask[ix]);
  return {
    topologyMatched: true,
    coveragePct: 100,
    positionChangedCount,
    weightChangedCount,
    changedVertexCount: positionChangedCount + weightChangedCount,
    vertexMask,
  };
}

export function previewModels(sources: ModelSource[]): Preview3dResponse {
  const first = parsePmx(sources[0], sources.length > 1);
  const second = sources[1] ? parsePmx(sources[1], true) : null;
  return {
    primary: first.mesh,
    compare: second?.mesh,
    vertexDiff: second && difference(first, second),
    disclaimer: '本机解析与绘制 · MMD 材质为近似预览，动态物理与 MME 效果请在播放器中确认。',
  };
}
