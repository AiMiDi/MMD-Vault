import { afterEach, describe, expect, it, vi } from 'vitest';
import { libraryFiles, localFiles, modelChoices } from './actorFiles';
import { orderedBones } from './rigOrder';
import { fileResolver } from './pmx';
import type { VariantSummary } from '../types/models';
import { vaultApi } from '../api/vaultApi';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
const bone = (parentBoneIndex: number, transformOrder = 0, flag = 0) => ({
  parentBoneIndex,
  transformOrder,
  flag,
});
describe('PMX motion preview', () => {
  it('evaluates a late parent before an appended hair chain without moving bone indices', () => {
    const data = [bone(3), bone(0), bone(1), bone(-1, 2, 0x1000)];
    const result = orderedBones(data);
    expect(result.map((b) => b.transformOrder)).toEqual([3, 3, 3, 2]);
    expect(result.map((b) => b.parentBoneIndex)).toEqual([3, 0, 1, -1]);
    expect(result.every((b) => b.flag === 0x1000)).toBe(true);
    expect(data[0]).toEqual(bone(3));
    expect(orderedBones([bone(-1, 2), bone(0), bone(1, 5)])).toEqual([
      bone(-1, 2),
      bone(0, 2),
      bone(1, 5),
    ]);
  });
  it('rejects a cycle or dangling parent before starting the solver', () => {
    expect(() => orderedBones([bone(1), bone(0)])).toThrow(/循环/);
    expect(() => orderedBones([bone(42)])).toThrow(/父级/);
  });
  it('uses only the chosen local files, prefers the full model, and resolves texture folders', async () => {
    const fetch = vi.fn();
    vi.stubGlobal('fetch', fetch);
    const local = (path: string) => {
      const file = new File(['abc'], path.split('/').at(-1)!);
      Object.defineProperty(file, 'webkitRelativePath', { value: path });
      return file;
    };
    const files = localFiles(
      ['A/lite.pmx', 'A/c.PMX', 'A/t/x.png', 'B/t/x.png', 'B/x.blend'].map(local),
    );
    expect(files).toHaveLength(4);
    const options = modelChoices(files);
    expect(options.map((m) => m.relPath)).toEqual(['A/c.PMX', 'A/lite.pmx']);
    const resolve = fileResolver(options[0].relPath, files);
    expect(resolve('T\\X.PNG')).toBe(files[2]);
    expect(resolve('x.png')).toBeNull();
    expect(resolve('https://example.invalid/missing.jpg')).toBeNull();
    const ctrl = new AbortController();
    ctrl.abort();
    await expect(options[0].read(ctrl.signal)).rejects.toMatchObject({ name: 'AbortError' });
    expect(fetch).not.toHaveBeenCalled();
  });
  it('lists only available PMX and images in the active snapshot and reads on demand', async () => {
    const entry = (relPath: string, availableInVault = true) => ({
      relPath,
      fileId: relPath,
      rawSize: 2,
      availableInVault,
      role: 'pmx' as const,
      isPrimary: false,
      blake3Hash: 'f'.repeat(64),
    });
    const manifest = vi.spyOn(vaultApi, 'getCommitManifest').mockResolvedValue({
      commitId: 'v1',
      schemaVersion: 1,
      files: [entry('full.pmx'), entry('lite.pmx', false), entry('x.BMP'), entry('x.blend')],
    });
    const request = vi.fn().mockResolvedValue(new Response('ok'));
    vi.stubGlobal('fetch', request);
    const signal = new AbortController().signal;
    const files = await libraryFiles({ activeVersionId: 'v1' } as VariantSummary, signal);
    expect(manifest).toHaveBeenCalledWith('v1');
    expect(files.map((f) => f.relPath)).toEqual(['full.pmx', 'x.BMP']);
    expect(request).not.toHaveBeenCalled();
    await files[0].read(signal);
    expect(request).toHaveBeenCalledTimes(1);
    expect(request.mock.calls[0][0]).toContain('/commits/v1/files/full.pmx/content');
  });
});

describe('motion preview mesh detail', () => {
  it('restores the original indices and outlines on pause without touching skin weights', async () => {
    const { playbackMesh } = await import('./playbackMesh');
    const side = 48;
    const positions: number[] = [],
      faces: number[] = [];
    for (let y = 0; y < side; y++)
      for (let x = 0; x < side; x++) {
        positions.push(x, y, 0);
        const i = y * side + x;
        if (x && y) faces.push(i - side - 1, i - side, i, i - side - 1, i, i - 1);
      }
    const original = Uint32Array.from(faces);
    let current = original;
    const material = { renderOutline: true };
    const grid = {
      material,
      subMeshes: [{}],
      getTotalVertices: () => side * side,
      getVerticesData: () => positions,
      getIndices: () => original,
      setIndices: (ids: Uint32Array<ArrayBuffer>) => {
        current = ids;
      },
    };
    const small = grid as unknown as import('@babylonjs/core/Meshes/mesh').Mesh;
    const large = { ...grid, getTotalVertices: () => 120000 } as unknown as typeof small;
    const token = new AbortController().signal;
    expect(await playbackMesh([small], token)).toBeNull();
    const detail = await playbackMesh([large], token);
    expect(detail).toBeTruthy();
    detail!(true);
    expect(current.length).toBeLessThan(original.length);
    expect(Math.max(...current)).toBeLessThan(side * side);
    expect(material.renderOutline).toBe(false);
    detail!(false);
    expect(current).toBe(original);
    expect(material.renderOutline).toBe(true);
  });
});
