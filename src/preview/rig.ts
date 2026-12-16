import { loopAnimation } from './loop';
import { orderedBones } from './rigOrder';
import type { Mesh } from '@babylonjs/core/Meshes/mesh';
import type { Scene } from '@babylonjs/core/scene';
import type { MmdAnimation } from 'babylon-mmd/esm/Loader/Animation/mmdAnimation';
import { VmdLoader } from 'babylon-mmd/esm/Loader/vmdLoader';
import { VpdLoader } from 'babylon-mmd/esm/Loader/vpdLoader';
import { VpdReader } from 'babylon-mmd/esm/Loader/Parser/vpdReader';
import 'babylon-mmd/esm/Runtime/Animation/mmdRuntimeModelAnimation';
import 'babylon-mmd/esm/Runtime/mmdRuntimeShared';
import { MmdWasmRuntime } from 'babylon-mmd/esm/Runtime/Optimized/mmdWasmRuntime';
import type { IMmdWasmInstance } from 'babylon-mmd/esm/Runtime/Optimized/mmdWasmInstance';
import type { MmdWasmModel } from 'babylon-mmd/esm/Runtime/Optimized/mmdWasmModel';
import { MmdWasmPhysics } from 'babylon-mmd/esm/Runtime/Optimized/Physics/mmdWasmPhysics';

export type Clip = { bytes: ArrayBuffer; pose: boolean; name: string };

export async function readAnimation(scene: Scene, clip: Clip) {
  if (!clip.pose) return new VmdLoader(scene).loadFromBufferAsync(clip.name, clip.bytes);
  const text = new TextDecoder().decode(clip.bytes);
  const loader = new VpdLoader(scene);
  return text.includes('\uFFFD')
    ? loader.loadFromBuffer(clip.name, clip.bytes)
    : loader.loadFromVpdObject(clip.name, VpdReader.Parse(text));
}

// Evaluate at the clip's clock, independent of display refresh, scrubbing, or playback speed.
// Drive the skeleton, IK and colliders every half VMD frame, not just Bullet.
const dt = 1 / 60;
const maxCatchUp = 16;
class ClipPhysics extends MmdWasmPhysics {
  override createPhysicsClock() {
    return { getDeltaTime: () => dt };
  }
}

export class ActorRig {
  private runtime: MmdWasmRuntime;
  private actor?: MmdWasmModel;
  private animation?: MmdAnimation;
  private enabled = false;
  private lastTick = -1;
  private loop?: MmdAnimation | null;
  private resetPending = false;
  constructor(
    instance: IMmdWasmInstance,
    scene: Scene,
    private mesh: Mesh,
  ) {
    mesh.metadata.bones = orderedBones(mesh.metadata.bones);
    this.runtime = new MmdWasmRuntime(instance, scene, new ClipPhysics(scene));
    this.runtime.autoPhysicsInitialization = false;
    this.runtime.physics!.fixedTimeStep = dt;
    this.runtime.physics!.maxSubSteps = 1;
    this.runtime.setManualAnimationDuration(Number.MAX_SAFE_INTEGER);
    void this.runtime.playAnimation();
  }
  get bones() {
    return this.actor?.runtimeBones ?? [];
  }
  get bodyCount() {
    return this.actor?.rigidBodyStates.length ?? 0;
  }
  bind(animation: MmdAnimation, physics: boolean, cycle = false) {
    const tracks = [...animation.boneTracks, ...animation.movableBoneTracks];
    const names = new Set<string>(this.mesh.metadata.bones.map((b: { name: string }) => b.name));
    const morphs = new Set<string>(this.mesh.metadata.morphs.map((m: { name: string }) => m.name));
    const n = tracks.filter((t) => names.has(t.name)).length;
    const m = animation.morphTracks.filter((t) => morphs.has(t.name)).length;
    if (!n && !m) throw new Error('此片段没有匹配的骨骼或表情，请换一个模型或动作。');
    if (this.actor) {
      this.actor.morph.resetMorphWeights();
      this.actor.morph.update();
      this.runtime.destroyMmdModel(this.actor);
      this.actor = undefined;
    }
    const actor = (this.actor = this.runtime.createMmdModel(this.mesh, {
      buildPhysics: physics,
      trimMetadata: false,
    }));
    this.enabled = physics;
    if (!cycle) this.loop = null;
    else if (!this.loop || animation !== this.animation) this.loop = loopAnimation(animation);
    this.animation = animation;
    actor.setRuntimeAnimation(actor.createRuntimeAnimation(this.loop ?? animation));
    this.lastTick = -1;
    this.resetPending = true;
    return {
      end: animation.endFrame,
      matched: n,
      tracks: tracks.length,
      morphs: m,
      seamless: !!this.loop,
    };
  }
  setPhysics(enabled: boolean) {
    if (this.animation && enabled !== this.enabled) this.bind(this.animation, enabled, !!this.loop);
  }
  reset() {
    this.resetPending = true;
  }
  private step(tick: number) {
    // There is no audio player or registered render callback. Seeking sets the frame
    // synchronously, and exactly one before/after pair evaluates the rig.
    const offset = this.loop ? this.animation!.endFrame : 0;
    void this.runtime.seekAnimation(offset + tick / 2);
    this.runtime.beforePhysics(0);
    this.runtime.afterPhysics();
  }
  evaluate(frame: number, wrapped = false) {
    const tick = Math.round(frame * 2);
    if (!this.actor || (!this.resetPending && this.lastTick === tick && !wrapped)) return;
    const period = this.loop ? this.animation!.endFrame * 2 : 0;
    const delta = tick - this.lastTick + (wrapped ? period : 0);
    if (!this.enabled) this.step(tick);
    else if (this.resetPending || delta < 0 || delta > maxCatchUp || (wrapped && !period)) {
      // Only a seek or a discontinuous cut needs a fresh solver state. A short
      // lead-in from the previous cycle gives hair and clothing initial velocity.
      const start = period ? tick - Math.min(period, maxCatchUp) : Math.max(0, tick - maxCatchUp);
      const sample = (t: number) => (period ? (t + period) % period : t);
      this.runtime.initializeMmdModelPhysics(this.actor);
      const settle = this.animation?.endFrame === 0 ? 40 : 12;
      for (let i = 0; i < settle; i++) this.step(sample(start));
      for (let t = start + 1; t <= tick; t++) this.step(sample(t));
    } else {
      for (let t = this.lastTick + 1; t <= this.lastTick + delta; t++)
        this.step(wrapped ? t % period : t);
    }
    this.lastTick = tick;
    this.resetPending = false;
  }
}
