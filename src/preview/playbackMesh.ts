import type { Mesh } from '@babylonjs/core/Meshes/mesh';
import type { MmdStandardMaterial } from 'babylon-mmd/esm/Loader/mmdStandardMaterial';

// Only swap triangle indices. Vertex IDs, UVs, skin weights, morphs, rigid
// bodies and the actual asset stay intact. Pausing restores the original mesh.
export async function playbackMesh(parts: Mesh[], signal: AbortSignal) {
  const vertexCount = parts.reduce((sum, m) => sum + m.getTotalVertices(), 0);
  if (vertexCount < 120000) return null;
  const { MeshoptSimplifier } = await import('meshoptimizer/simplifier');
  if (!MeshoptSimplifier.supported) return null;
  await MeshoptSimplifier.ready;
  const swaps: ((fast: boolean) => void)[] = [];
  const outlines = new Set<MmdStandardMaterial>();
  for (const part of parts) {
    signal.throwIfAborted();
    const material = part.material as MmdStandardMaterial | null;
    if (material?.renderOutline) outlines.add(material);
    if (
      part.subMeshes.length !== 1 ||
      part.getTotalVertices() < 1600 ||
      (part.morphTargetManager?.numTargets ?? 0) > 6
    )
      continue;
    const positions = part.getVerticesData('position');
    const original = part.getIndices();
    if (!positions || !original?.length || original.length % 3 !== 0) continue;
    const [reduced] = MeshoptSimplifier.simplify(
      Uint32Array.from(original),
      Float32Array.from(positions),
      3,
      Math.floor((original.length * 0.16) / 3) * 3,
      0.003,
      ['LockBorder'],
    );
    if (reduced.length && reduced.length < original.length * 0.9) {
      swaps.push((fast) => part.setIndices(fast ? reduced : original));
    }
  }
  if (!swaps.length && !outlines.size) return null;
  let simple = false;
  return (enabled: boolean) => {
    if (enabled === simple) return;
    for (const swap of swaps) swap(enabled);
    for (const mat of outlines) mat.renderOutline = !enabled;
    simple = enabled;
  };
}
