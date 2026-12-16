import { describe, expect, it, vi, afterEach } from 'vitest';
import type {
  CommitManifestFile,
  MediaTrackItem,
  VariantSummary,
  CharacterNode,
} from '../types/models';
import { compareCovers, coverPaths, groupCharacters } from '../utils/gallery';
import { loadModel, primaryPmx, downloadBytes } from './load';
import { previewModels, textureResolver } from './pmx';
import { joints, parseMotion } from './motion';
import { localPairings, wavInfo } from './media';

const file = (relPath: string, hash = 'a'): CommitManifestFile => ({
  fileId: relPath,
  relPath,
  role: 'pmx',
  rawSize: 0,
  isPrimary: false,
  availableInVault: true,
  blake3Hash: hash.repeat(64),
});

// A complete one-triangle PMX, with two bones, shared toon and a relative texture.
function triangle(x = 0, bone = 0, third = 2) {
  const buffer = new ArrayBuffer(1024);
  const data = new DataView(buffer);
  let n = 0;
  const u = (...arr: number[]) => {
    for (const num of arr) data.setUint8(n++, num);
  };
  const i = (num: number) => {
    data.setInt32(n, num, true);
    n += 4;
  };
  const f = (...arr: number[]) => {
    for (const num of arr) {
      data.setFloat32(n, num, true);
      n += 4;
    }
  };
  const str = (s: string) => {
    const b = new TextEncoder().encode(s);
    i(b.length);
    u(...b);
  };
  u(80, 77, 88, 32);
  f(2);
  u(8, 1, 0, 1, 1, 1, 1, 1, 1);
  for (let j = 0; j < 4; j++) str('');
  i(3);
  for (let j = 0; j < 3; j++) {
    f(j === 0 ? x : j === 1 ? 1 : 0, j === 2 ? 1 : 0, 0, 0, 0, 1, 0, 0);
    u(0, j === 1 ? bone : 0);
    f(1);
  }
  i(3);
  u(0, 1, third);
  i(1);
  str('TeX\\a.png');
  i(1);
  str('布料');
  str('');
  f(1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 0);
  u(1);
  f(0, 0, 0, 1, 1);
  u(0, 255, 0, 1, 2);
  str('');
  i(3);
  i(2);
  for (const name of ['A', 'B']) {
    str(name);
    str('');
    f(0, 0, 0);
    u(255);
    i(0);
    u(0, 0);
    f(0, 1, 0);
  }
  i(0);
  i(0);
  i(0);
  i(0);
  const model = file('dir/c.pmx');
  return {
    commitId: 'c',
    file: model,
    files: [model, file('dir/tex/A.png', 'b')],
    bytes: buffer.slice(0, n),
  };
}

afterEach(() => vi.unstubAllGlobals());

describe('local model preview', () => {
  it('matches only a texture in the selected snapshot and builds indexed geometry', () => {
    const { primary } = previewModels([triangle()]);
    expect(primary).toMatchObject({ vertexCount: 3, faceCount: 1 });
    expect(primary.submeshes[0]).toMatchObject({
      materialName: '布料',
      textureUrl: '/api/blobs/' + 'b'.repeat(64),
      sharedToonIndex: 2,
    });
    expect(Array.from(primary.submeshes[0].indices)).toEqual([0, 1, 2]);
    const resolve = textureResolver('root.pmx', [
      file('a/f.png'),
      file('b/f.png'),
      file('x.png', '?'),
    ]);
    expect(resolve('f.png')).toBeNull();
    expect(resolve('http://other/evil.png')).toBeNull();
    expect(resolve('x.png')).toBeNull();
  });
  it('distinguishes vertex changes, skin weights, and an incompatible topology', () => {
    expect(previewModels([triangle(), triangle(2, 1)]).vertexDiff).toMatchObject({
      topologyMatched: true,
      vertexMask: [2, 1, 0],
      weightChangedCount: 1,
      positionChangedCount: 1,
    });
    expect(previewModels([triangle(), triangle(0, 0, 1)]).vertexDiff?.topologyMatched).toBe(false);
  });
  it('rejects corrupt PMX bytes before drawing', () => {
    expect(() => previewModels([triangle(0, 0, 4)])).toThrow(/越界/);
    expect(() => previewModels([{ ...triangle(), bytes: new ArrayBuffer(4) }])).toThrow(/文件头/);
    expect(() => previewModels([triangle(NaN)])).toThrow(/浮点数/);
  });
  it('uses only the manifest and the chosen original file, then disposes the worker', async () => {
    const source = triangle();
    const terminate = vi.fn();
    class TestWorker {
      terminate = terminate;
      onmessage!: (event: { data: unknown }) => void;
      postMessage(items: (typeof source)[]) {
        this.onmessage({ data: { result: previewModels(items) } });
      }
    }
    vi.stubGlobal('Worker', TestWorker);
    const fetch = vi.fn().mockResolvedValue(new Response(source.bytes));
    vi.stubGlobal('fetch', fetch);
    const result = await loadModel(
      async (commitId) => ({
        schemaVersion: 1,
        commitId,
        files: [...source.files, file('alt_lite.pmx')],
      }),
      (id, fileId) => id + '/' + fileId,
      (path) => 'vault' + path,
      'v1',
      {},
    );
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls[0][0]).toBe('v1/dir/c.pmx');
    expect(result.primary.submeshes[0].textureUrl).toBe('vault/api/blobs/' + 'b'.repeat(64));
    expect(terminate).toHaveBeenCalledTimes(1);
  });

  it('stops oversized responses even when the server omits the file size', async () => {
    vi.stubGlobal(
      'fetch',
      vi
        .fn()
        .mockResolvedValueOnce(new Response('1234'))
        .mockResolvedValueOnce(new Response('123')),
    );
    await expect(downloadBytes('chunked', 3)).rejects.toThrow(/上限/);
    expect(new TextDecoder().decode(await downloadBytes('normal', 3))).toBe('123');
  });
  it('selects the standard version by default and respects a file override', () => {
    const files = [file('a_lite.pmx'), file('a.PMX')];
    expect(primaryPmx(files)).toBe(files[1]);
    expect(primaryPmx(files, files[0].fileId)).toBe(files[0]);
    expect(() => primaryPmx([file('x.blend')])).toThrow(/PMX/);
  });
  it('enforces the byte cap and aborts a pending manifest without downloading the model', async () => {
    const fetch = vi
      .fn()
      .mockResolvedValue(new Response('1234', { headers: { 'Content-Length': '4' } }));
    vi.stubGlobal('fetch', fetch);
    await expect(downloadBytes('file', 3)).rejects.toThrow(/上限/);
    vi.stubGlobal('Worker', vi.fn());
    const ctrl = new AbortController();
    const promise = loadModel(
      async () => ({ schemaVersion: 1, commitId: 'c', files: [file('a.pmx')] }),
      () => '',
      () => null,
      'c',
      { signal: ctrl.signal },
    );
    ctrl.abort();
    await expect(promise).rejects.toMatchObject({ name: 'AbortError' });
    expect(fetch).toHaveBeenCalledTimes(1);
  });
});

describe('client motion and audio', () => {
  it('decodes Shift-JIS VMD, interpolates the center and follows horizontal movement', () => {
    const bytes = new ArrayBuffer(54 + 2 * 111);
    const d = new DataView(bytes);
    new Uint8Array(bytes).set(new TextEncoder().encode('Vocaloid Motion Data 0002'));
    d.setUint32(50, 2, true);
    for (const j of [0, 1]) {
      const start = 54 + 111 * j;
      new Uint8Array(bytes, start, 8).set([0x83, 0x5a, 0x83, 0x93, 0x83, 0x5e, 0x81, 0x5b]);
      d.setUint32(start + 15, 30 * j, true);
      d.setFloat32(start + 23, 2 * j, true);
      d.setFloat32(start + 27, 20 * j, true);
      d.setFloat32(start + 43, 1, true);
    }
    const m = parseMotion(bytes);
    expect(m.end).toBe(30);
    expect(joints(m, 15, false)[0].y).toBeCloseTo(10.9);
    expect(joints(m, 15, false)[0].z).toBeCloseTo(0);
    expect(() => parseMotion(bytes.slice(0, 80))).toThrow(/关键帧/);
    d.setUint32(50, 0, true);
    expect(() => parseMotion(bytes)).toThrow(/骨骼轨道/);
  });
  it('reads a static VPD and solves the ankle target', () => {
    const m = parseMotion(
      new TextEncoder().encode('Vocaloid Pose Data file\nBone0{左足IK\n0,1,-2;\n0,0,0,1;\n}')
        .buffer,
      true,
    );
    expect(m.end).toBe(0);
    expect(joints(m, 0, false)[13].toArray()).toEqual([0.94, 2, 2]);
    expect(joints(m, 0, false).every((p) => p.toArray().every(Number.isFinite))).toBe(true);
  });
  it('computes PCM duration, peak and same-name matches from selected bytes', () => {
    const bytes = new ArrayBuffer(48);
    const d = new DataView(bytes);
    const label = (at: number, t: string) =>
      new Uint8Array(bytes, at, t.length).set(new TextEncoder().encode(t));
    label(0, 'RIFF');
    label(8, 'WAVEfmt ');
    label(36, 'data');
    d.setUint32(4, 40, true);
    d.setUint32(16, 16, true);
    d.setUint16(20, 1, true);
    d.setUint16(22, 1, true);
    d.setUint32(24, 8000, true);
    d.setUint16(32, 2, true);
    d.setUint16(34, 16, true);
    d.setUint32(40, 4, true);
    d.setInt16(46, -16384, true);
    const wav = { fileId: 'a', trackKind: 'audio', relPath: 'MUSIC.WAV' } as MediaTrackItem;
    const info = wavInfo(bytes, wav, 'c');
    expect(info.durationUs).toBe(250);
    expect(Math.max(...info.waveformPeaks)).toBe(0.5);
    expect(() => wavInfo(bytes.slice(0, 45), wav, 'c')).toThrow(/不完整/);
    expect(
      localPairings([wav, { ...wav, fileId: 'm', relPath: 'music.vmd', trackKind: 'motion' }]),
    ).toHaveLength(1);
  });
});

it('keeps original assets and paths intact when grouping folders or choosing local covers', () => {
  const nodes = [
    { name: 'NIKKE', skins: [{ id: 'a' }] },
    { name: 'Nikke', skins: [{ id: 'b' }] },
  ] as CharacterNode[];
  expect(groupCharacters(nodes)[0].skins.map((s) => s.id)).toEqual(['a', 'b']);
  expect(nodes[0].skins).toHaveLength(1);
  const asset = {
    id: '1',
    previewImages: ['a.png', 'b.png'],
    fileCounts: { pmx: 1 },
    name: 'one',
  } as VariantSummary;
  expect(coverPaths(asset, 1)).toEqual(['b.png', 'a.png']);
  expect(coverPaths(asset, 'missing')).toEqual([]);
  expect(asset.previewImages).toEqual(['a.png', 'b.png']);
  expect(compareCovers(asset, { ...asset, id: '2' }, { '1': 'missing' })).toBeGreaterThan(0);
});
