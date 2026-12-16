import { MmdAnimation } from 'babylon-mmd/esm/Loader/Animation/mmdAnimation';
import {
  MmdBoneAnimationTrack,
  MmdMovableBoneAnimationTrack,
  MmdMorphAnimationTrack,
  MmdPropertyAnimationTrack,
} from 'babylon-mmd/esm/Loader/Animation/mmdAnimationTrack';

type Joint = MmdBoneAnimationTrack | MmdMovableBoneAnimationTrack;

// The runtime clamps outside each track's keys. A walk may have keys for one
// foot only at 4..36 in a 40-frame cycle. Sample it between frames 36 and 44,
// including the destination key's original Bézier curve. Frame indices are
// unsigned, so offset the playable interval by one period to fit the lead-in.
function padded<T extends Joint | MmdMorphAnimationTrack>(
  track: T,
  period: number,
  create: (count: number) => T,
): T {
  const n = track.frameNumbers.length;
  if (!n) return track;
  const before = Number(n > 1 && track.startFrame > 0);
  const after = Number(n > 1 && track.endFrame < period);
  const out = create(n + before + after);
  const copy = (a: Float32Array | Uint8Array, b: Float32Array | Uint8Array) => {
    const stride = a.length / n;
    if (before) b.set(a.subarray(-stride));
    b.set(a, before * stride);
    if (after) b.set(a.subarray(0, stride), (n + before) * stride);
  };
  if (before) out.frameNumbers[0] = track.endFrame;
  for (let i = 0; i < n; i++) out.frameNumbers[i + before] = track.frameNumbers[i] + period;
  if (after) out.frameNumbers[n + before] = track.startFrame + 2 * period;
  if ('rotations' in track && 'rotations' in out) {
    copy(track.rotations, out.rotations);
    copy(track.rotationInterpolations, out.rotationInterpolations);
    copy(track.physicsToggles, out.physicsToggles);
  }
  if ('positions' in track && 'positions' in out) {
    copy(track.positions, out.positions);
    copy(track.positionInterpolations, out.positionInterpolations);
  }
  if ('weights' in track && 'weights' in out) copy(track.weights, out.weights);
  return out;
}

export function loopAnimation(clip: MmdAnimation) {
  const period = clip.endFrame;
  if (!period || period > 0x55555555) return null;
  for (const t of [...clip.boneTracks, ...clip.movableBoneTracks]) {
    if (t.startFrame !== 0 || t.endFrame !== period) continue;
    // An explicitly discontinuous pose or travelling root needs a real reset.
    let dot = 0;
    for (let i = 0; i < 4; i++) dot += t.rotations[i] * t.rotations[t.rotations.length - 4 + i];
    if (Math.abs(dot) < 0.999) return null;
    if (
      'positions' in t &&
      t.positions
        .slice(0, 3)
        .some((v, i) => Math.abs(v - t.positions[t.positions.length - 3 + i]) > 0.01)
    )
      return null;
  }
  const p = clip.propertyTrack;
  const props = new MmdPropertyAnimationTrack(p.frameNumbers.length, p.ikBoneNames);
  props.frameNumbers.set(p.frameNumbers.map((f) => f + period));
  props.visibles.set(p.visibles);
  p.ikBoneNames.forEach((_, i) => props.getIkState(i).set(p.getIkState(i)));
  return new MmdAnimation(
    clip.name,
    clip.boneTracks.map((t) => padded(t, period, (n) => new MmdBoneAnimationTrack(t.name, n))),
    clip.movableBoneTracks.map((t) =>
      padded(t, period, (n) => new MmdMovableBoneAnimationTrack(t.name, n)),
    ),
    clip.morphTracks.map((t) => padded(t, period, (n) => new MmdMorphAnimationTrack(t.name, n))),
    props,
    clip.cameraTrack,
  );
}
