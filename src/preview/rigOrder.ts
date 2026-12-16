type Bone = { parentBoneIndex: number; transformOrder: number; flag: number };

// Some exporters append hair chains at layer 0 below a layer 2 parent. The MMD solver
// evaluates by (stage, layer, index). Keep every parent ahead of its descendants
// without reindexing skin weights, IK links, grants or rigid bodies.
export function orderedBones<T extends Bone>(input: readonly T[]): T[] {
  const result = input.map((b) => ({ ...b }));
  const visited = new Set<number>();
  for (let start = 0; start < result.length; start++) {
    const path = new Set<number>();
    let current = start;
    while (current >= 0 && !visited.has(current)) {
      if (path.has(current) || !result[current]) throw new Error('PMX 骨骼父级无效或存在循环');
      path.add(current);
      current = result[current].parentBoneIndex;
    }
    for (const index of [...path].reverse()) {
      const bone = result[index];
      const parent = result[bone.parentBoneIndex];
      if (parent) {
        bone.flag |= parent.flag & 0x1000;
        if ((parent.flag & 0x1000) === (bone.flag & 0x1000))
          bone.transformOrder = Math.max(
            bone.transformOrder,
            parent.transformOrder + Number(bone.parentBoneIndex > index),
          );
      }
      visited.add(index);
    }
  }
  return result;
}
