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
// Bullet uses two 1/60 s substeps per MMD frame.
class ClipPhysics extends MmdWasmPhysics {
  override createPhysicsClock() {
    return { getDeltaTime: () => 1 / 30 };
  }
}

export class ActorRig {
  private runtime: MmdWasmRuntime;
  private actor?: MmdWasmModel;
  private animation?: MmdAnimation;
  private enabled = false;
  private last = -1;
  private resetPending = false;
  constructor(
    instance: IMmdWasmInstance,
    scene: Scene,
    private mesh: Mesh,
  ) {
    mesh.metadata.bones = orderedBones(mesh.metadata.bones);
    this.runtime = new MmdWasmRuntime(instance, scene, new ClipPhysics(scene));
    this.runtime.autoPhysicsInitialization = false;
    this.runtime.physics!.fixedTimeStep = 1 / 60;
    this.runtime.physics!.maxSubSteps = 2;
    this.runtime.setManualAnimationDuration(Number.MAX_SAFE_INTEGER);
    void this.runtime.playAnimation();
  }
  get bones() {
    return this.actor?.runtimeBones ?? [];
  }
  get bodyCount() {
    return this.actor?.rigidBodyStates.length ?? 0;
  }
  bind(animation: MmdAnimation, physics: boolean) {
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
    this.animation = animation;
    actor.setRuntimeAnimation(actor.createRuntimeAnimation(animation));
    this.last = -1;
    this.resetPending = true;
    return { end: animation.endFrame, matched: n, tracks: tracks.length, morphs: m };
  }
  setPhysics(enabled: boolean) {
    if (this.animation && enabled !== this.enabled) this.bind(this.animation, enabled);
  }
  reset() {
    this.resetPending = true;
  }
  private step(frame: number) {
    // There is no audio player or registered render callback. Seeking sets the frame
    // synchronously, and exactly one before/after pair evaluates the rig.
    void this.runtime.seekAnimation(frame);
    this.runtime.beforePhysics(0);
    this.runtime.afterPhysics();
  }
  evaluate(frame: number) {
    if (!this.actor || (!this.resetPending && this.last === frame)) return;
    if (!this.enabled) this.step(frame);
    else if (this.resetPending || frame < this.last || frame - this.last > 8) {
      // Never integrate a teleport between the end and the start of a clip. A short,
      // bounded preroll also handles VPD poses and backwards timeline jumps.
      const start = Math.max(0, frame - 8);
      this.runtime.initializeMmdModelPhysics(this.actor);
      const settle = this.animation?.endFrame === 0 ? 20 : 6;
      for (let i = 0; i < settle; i++) this.step(start);
      for (let i = start + 1; i <= frame; i++) this.step(i);
    } else {
      for (let i = this.last + 1; i <= frame; i++) this.step(i);
    }
    this.last = frame;
    this.resetPending = false;
  }
}
