import { describe, it, expect } from 'vitest';
import { MmdAnimation } from 'babylon-mmd/esm/Loader/Animation/mmdAnimation';
import {
  MmdCameraAnimationTrack,
  MmdMovableBoneAnimationTrack,
  MmdPropertyAnimationTrack,
} from 'babylon-mmd/esm/Loader/Animation/mmdAnimationTrack';
import { loopAnimation } from './loop';
import { playbackStamp } from './clock';

function motion() {
  const center = new MmdMovableBoneAnimationTrack('センター', 2);
  const left = new MmdMovableBoneAnimationTrack('左足ＩＫ', 2);
  const prop = new MmdPropertyAnimationTrack(2, ['左足ＩＫ']);
  center.frameNumbers.set([0, 40]);
  center.rotations.set([0, 0, 0, 1, 0, 0, 0, -1]);
  left.frameNumbers.set([4, 36]);
  left.rotations.set([0, 0, 0, 1, 0, 0, 0, 1]);
  left.positions.set([1, 2, 3, 4, 5, 6]);
  left.positionInterpolations.set([32, 64, 96, 127]);
  prop.frameNumbers.set([0, 16]);
  prop.getIkState(0).set([1, 0]);
  return new MmdAnimation('walk', [], [center, left], [], prop, new MmdCameraAnimationTrack(0));
}
describe('fixed 60 Hz playback', () => {
  it('samples half VMD frames, keeps duration at any refresh rate, and reports loop crossings', () => {
    const times = Array.from(
      { length: 120 },
      (_, i) => playbackStamp((i * 1000) / 120, 0, 40, 1, true).frame,
    );
    expect(new Set(times).size).toBe(60);
    expect(playbackStamp(16.67, 0, 40, 1, true)).toEqual({ frame: 0.5, lap: 0 });
    expect(playbackStamp(50, 39, 40, 1, true)).toEqual({ frame: 0.5, lap: 1 });
    expect(playbackStamp(1000, 0.5, 40, 0.5, true)).toEqual({ frame: 15.5, lap: 0 });
    expect(playbackStamp(1000, 0, 40, 2, true)).toEqual({ frame: 20, lap: 1 });
    expect(playbackStamp(1350, 0, 40, 1, false)).toEqual({ frame: 40, lap: 0 });
  });
  it('pads a sparse foot track around the 40-frame seam with the matching interpolation and IK', () => {
    const raw = motion();
    const loop = loopAnimation(raw)!;
    const leg = loop.movableBoneTracks[1];
    expect([...leg.frameNumbers]).toEqual([36, 44, 76, 84]);
    expect([...leg.positions]).toEqual([4, 5, 6, 1, 2, 3, 4, 5, 6, 1, 2, 3]);
    expect([...leg.positionInterpolations.slice(36, 40)]).toEqual([32, 64, 96, 127]);
    expect([...loop.propertyTrack.frameNumbers]).toEqual([40, 56]);
    expect([...loop.propertyTrack.getIkState(0)]).toEqual([1, 0]);
    expect([...raw.movableBoneTracks[1].frameNumbers]).toEqual([4, 36]);
    expect(raw.endFrame).toBe(40);
  });
  it('keeps the normal seek/reset path for a travelling center or mismatched rotations', () => {
    const raw = motion();
    raw.movableBoneTracks[0].positions[5] = 20;
    expect(loopAnimation(raw)).toBeNull();
    raw.movableBoneTracks[0].positions[5] = 0;
    raw.movableBoneTracks[0].rotations.set([0, 1, 0, 0], 4);
    expect(loopAnimation(raw)).toBeNull();
  });
});
