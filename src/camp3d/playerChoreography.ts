import {
  IdleAnimation,
  PlayerObject,
  RunningAnimation,
  WalkingAnimation,
} from "skinview3d";
import {
  BufferGeometry,
  CanvasTexture,
  Euler,
  Group,
  Material,
  Matrix4,
  Mesh,
  PerspectiveCamera,
  Quaternion,
  Vector3,
} from "three";

import type { CharacterPoseMode } from "../stores/campStore";
import {
  DEFAULT_HERO_YAW,
  FLIGHT_APEX_POSE,
  FOREGROUND_KEYS,
  HERO_SCALE,
  INTRO_PEEK_SCALE,
  INTRO_TOTAL_SEC,
  type PoseJoints,
  SCREEN_SPACE_ARC_HEIGHT,
  TAKEOFF_SEC,
  TOUCHDOWN_CONTACT_POSE,
  TOUCHDOWN_SEC,
  TOUCHDOWN_WALK_PROGRESS,
  easeInOutQuad,
  easeOutCubic,
  interpolateJoints,
  lerp,
  sampleForegroundTimeline,
  smootherstep,
} from "./introKeyframes";
import {
  createCapeTexture,
  createNormalizedSkinTexture,
} from "./skinTextureLoader";
import type { CharacterVoxelProps } from "./voxelProps";

export interface ChoreographyContext {
  camera: PerspectiveCamera;
  viewportWidth: number;
  viewportHeight: number;
  pedestalTopWorldPos: Vector3;
  portalTargetWorldPos: Vector3;
  poseMode: CharacterPoseMode;
  chestOpen: boolean;
  isDownloading: boolean;
  isP2pActive: boolean;
  hasActiveCrash: boolean;
  isGameRunning: boolean;
  onGlassKnock: (screenX: number, screenY: number) => void;
  onIntroLandedHud: () => void;
  onIntroFinished: () => void;
}

export class PlayerChoreographer {
  readonly footPivot = new Group();
  readonly player = new PlayerObject();

  private skinTex: CanvasTexture | null = null;
  private capeTex: CanvasTexture | null = null;
  private disposed = false;
  private skinReqSeq = 0;
  private capeReqSeq = 0;

  private readonly walkAnim = new WalkingAnimation();
  private readonly runAnim = new RunningAnimation();
  private readonly idleAnim = new IdleAnimation();

  private introActive = true;
  private introElapsed = 0;
  private knock1Fired = false;
  private knock2Fired = false;
  private hudRevealFired = false;
  private touchdownResetWalk = false;
  private leapStartWorldPos = new Vector3();
  private leapStartCaptured = false;

  private userYaw = DEFAULT_HERO_YAW;
  private userPitch = 0.06;
  private hopTimer = 0;
  private spinTimer = 0;
  private pokeTimer = 0;
  private rummageTimer = 0;
  private chestLookWeight = 0;
  private launchPortalTimer = 0;

  constructor(props: CharacterVoxelProps) {
    this.player.scale.setScalar(1 / 16);
    this.player.position.set(0, 24 / 16, 0);
    this.player.skin.visible = false;
    this.player.backEquipment = null;

    this.player.skin.rightArm.add(
      props.pickaxeHandGroup,
      props.crashScrollHandGroup,
    );
    this.player.skin.leftArm.add(props.torchHandGroup);

    this.footPivot.add(this.player, props.dizzySmokeGroup);
    this.walkAnim.headBobbing = true;
    this.walkAnim.speed = 0.92;
    this.runAnim.speed = 0.95;
  }

  setSkinAndCape(
    skinDataUrl: string | null,
    capeDataUrl: string | null,
    slimArms: boolean,
  ): void {
    if (this.disposed) return;
    this.player.skin.modelType = slimArms ? "slim" : "default";

    const skinSeq = ++this.skinReqSeq;
    if (skinDataUrl) {
      const img = new Image();
      img.onload = () => {
        if (this.disposed || skinSeq !== this.skinReqSeq) return;
        if (this.skinTex) this.skinTex.dispose();
        this.skinTex = createNormalizedSkinTexture(img);
        this.player.skin.map = this.skinTex;
        this.player.skin.visible = true;
      };
      img.src = skinDataUrl;
    }

    const capeSeq = ++this.capeReqSeq;
    if (capeDataUrl) {
      const capeImg = new Image();
      capeImg.onload = () => {
        if (this.disposed || capeSeq !== this.capeReqSeq) return;
        if (this.capeTex) this.capeTex.dispose();
        this.capeTex = createCapeTexture(capeImg);
        this.player.cape.map = this.capeTex;
        this.player.backEquipment = "cape";
      };
      capeImg.src = capeDataUrl;
    } else {
      if (this.capeTex) {
        this.capeTex.dispose();
        this.capeTex = null;
      }
      this.player.backEquipment = null;
    }
  }

  isIntroActive(): boolean {
    return this.introActive;
  }

  startIntro(): void {
    this.introActive = true;
    this.introElapsed = 0;
    this.knock1Fired = false;
    this.knock2Fired = false;
    this.hudRevealFired = false;
    this.touchdownResetWalk = false;
    this.leapStartCaptured = false;
  }

  skipToLanded(): void {
    if (!this.introActive) return;
    this.introActive = false;
  }

  addOrbitDrag(deltaX: number, deltaY: number): void {
    if (this.introActive) return;
    this.userYaw += deltaX * 0.012;
    this.userPitch = Math.max(
      -0.32,
      Math.min(0.38, this.userPitch + deltaY * 0.006),
    );
  }

  triggerCartridgeHop(): void {
    if (!this.introActive) this.hopTimer = 0.34;
  }

  triggerSkinSpin(): void {
    if (!this.introActive) this.spinTimer = 0.62;
  }

  triggerPoke(): void {
    if (!this.introActive) this.pokeTimer = 0.78;
  }

  triggerChestRummage(): void {
    if (!this.introActive) this.rummageTimer = 0.44;
  }

  triggerLaunchPortalLeap(): void {
    this.skipToLanded();
    this.launchPortalTimer = 1.05;
  }

  private applyPoseJoints(j: PoseJoints): void {
    this.player.position.set(0, 24 / 16, 0);
    this.player.rotation.set(0, 0, 0);
    this.player.skin.head.rotation.set(j.headPitch, j.headYaw, j.headRoll);
    this.player.skin.body.rotation.set(j.bodyPitch, 0, 0);
    this.player.skin.rightArm.rotation.set(j.rightArmPitch, 0, j.rightArmRoll);
    this.player.skin.leftArm.rotation.set(j.leftArmPitch, 0, j.leftArmRoll);
    this.player.skin.rightLeg.rotation.set(j.rightLegPitch, 0, 0);
    this.player.skin.leftLeg.rotation.set(j.leftLegPitch, 0, 0);
  }

  private stepLocomotionAnimation(
    activeAnim: WalkingAnimation | RunningAnimation | IdleAnimation,
    dt: number,
  ): void {
    this.player.position.set(0, 24 / 16, 0);
    this.player.rotation.set(0, 0, 0);
    activeAnim.update(this.player, dt);
    if (activeAnim === this.runAnim) {
      // skinview3d RunningAnimation writes unscaled skin-pixel offsets to player.position;
      // normalize to 1/16-block units and keep boots on/above the pedestal surface (24/16).
      const runBounce = Math.max(0, this.player.position.y) * (0.45 / 16);
      const runDodge = this.player.position.x * (0.35 / 16);
      this.player.position.set(runDodge, 24 / 16 + runBounce, 0);
    }
  }

  update(dt: number, timeSec: number, ctx: ChoreographyContext): void {
    if (this.introActive) {
      this.updateOpeningSequence(dt, ctx);
      return;
    }

    if (this.launchPortalTimer > 0) {
      this.updateLaunchPortalLeap(dt, ctx);
      return;
    }

    const ped = ctx.pedestalTopWorldPos;
    let hopY = 0;
    if (this.hopTimer > 0) {
      this.hopTimer = Math.max(0, this.hopTimer - dt);
      const p = 1 - this.hopTimer / 0.34;
      hopY = Math.sin(p * Math.PI) * 0.52;
    }

    let spinOffset = 0;
    if (this.spinTimer > 0) {
      this.spinTimer = Math.max(0, this.spinTimer - dt);
      const p = 1 - this.spinTimer / 0.62;
      spinOffset = easeOutCubic(p) * Math.PI * 2;
      hopY = Math.max(hopY, Math.sin(p * Math.PI) * 0.4);
    }

    const targetChestLook = ctx.chestOpen ? 1 : 0;
    this.chestLookWeight +=
      (targetChestLook - this.chestLookWeight) * Math.min(1, dt * 5.8);
    const chestYawOffset = -0.52 * this.chestLookWeight;

    this.footPivot.position.set(ped.x, ped.y + hopY, ped.z);
    this.footPivot.quaternion.setFromEuler(
      new Euler(
        this.userPitch,
        this.userYaw + chestYawOffset + spinOffset,
        0,
        "XYZ",
      ),
    );
    this.footPivot.scale.setScalar(HERO_SCALE);

    this.player.position.set(0, 24 / 16, 0);
    this.player.rotation.set(0, 0, 0);
    this.player.resetJoints();

    if (ctx.isDownloading) {
      this.footPivot.quaternion.setFromEuler(
        new Euler(
          this.userPitch,
          DEFAULT_HERO_YAW - 0.35 + spinOffset,
          0,
          "XYZ",
        ),
      );
      const swing = Math.sin(timeSec * 9.0);
      this.player.skin.body.rotation.x = 0.18 + Math.max(0, swing) * 0.12;
      this.player.skin.head.rotation.x = 0.22;
      this.player.skin.rightArm.rotation.x = -1.35 + swing * 0.78;
      this.player.skin.leftArm.rotation.x = -0.35 - swing * 0.2;
      this.player.skin.rightLeg.rotation.x = -0.22;
      this.player.skin.leftLeg.rotation.x = 0.24;
      if (this.player.backEquipment === "cape") {
        this.player.cape.rotation.x = 0.32 + Math.abs(swing) * 0.15;
      }
      return;
    }

    if (ctx.hasActiveCrash) {
      this.player.skin.body.rotation.z = 0.08;
      this.player.skin.body.rotation.x = 0.14;
      this.player.skin.head.rotation.x = 0.26;
      this.player.skin.head.rotation.z =
        0.14 + Math.sin(timeSec * 4.5) * 0.08;
      this.player.skin.leftArm.rotation.x = -2.35 + Math.sin(timeSec * 9) * 0.16;
      this.player.skin.leftArm.rotation.z = -0.38;
      this.player.skin.rightArm.rotation.x =
        -1.22 + Math.sin(timeSec * 2.8) * 0.06;
      this.player.skin.rightLeg.rotation.z = -0.06;
      this.player.skin.leftLeg.rotation.z = 0.06;
      return;
    }

    const activeAnim =
      ctx.isGameRunning || ctx.poseMode === "idle"
        ? this.idleAnim
        : ctx.poseMode === "run"
          ? this.runAnim
          : this.walkAnim;
    this.stepLocomotionAnimation(activeAnim, dt);

    if (ctx.isP2pActive) {
      this.player.skin.leftArm.rotation.x = -1.28 + Math.sin(timeSec * 3) * 0.05;
      this.player.skin.leftArm.rotation.z = 0.12;
      const waveWindow = timeSec % 4.2;
      if (waveWindow < 1.3) {
        this.player.skin.rightArm.rotation.z =
          -2.45 + Math.sin(waveWindow * 14) * 0.32;
        this.player.skin.rightArm.rotation.x = -0.2;
      }
    }

    if (this.chestLookWeight > 0.005) {
      this.player.skin.head.rotation.y -= 0.24 * this.chestLookWeight;
      this.player.skin.head.rotation.x += 0.17 * this.chestLookWeight;
      this.player.skin.head.rotation.z -= 0.06 * this.chestLookWeight;
      this.player.skin.body.rotation.x += 0.06 * this.chestLookWeight;
    }

    if (this.rummageTimer > 0) {
      this.rummageTimer = Math.max(0, this.rummageTimer - dt);
      const p = 1 - this.rummageTimer / 0.44;
      const arc = Math.sin(p * Math.PI);
      this.player.skin.head.rotation.x += arc * 0.22;
      this.player.skin.rightArm.rotation.x = -0.95 - arc * 0.48;
      this.player.skin.rightArm.rotation.z = -0.18;
      this.footPivot.position.y += arc * 0.14;
    }

    if (this.pokeTimer > 0) {
      this.pokeTimer = Math.max(0, this.pokeTimer - dt);
      const p = 1 - this.pokeTimer / 0.78;
      this.player.skin.head.rotation.z = Math.sin(p * Math.PI * 2) * 0.22;
      this.player.skin.rightArm.rotation.z =
        -2.5 + Math.sin(p * Math.PI * 5) * 0.38;
      this.player.skin.rightArm.rotation.x = -0.25;
      this.footPivot.position.y += Math.sin(p * Math.PI) * 0.24;
    }
  }

  private updateOpeningSequence(dt: number, ctx: ChoreographyContext): void {
    this.introElapsed += dt;
    const t = this.introElapsed;

    const cam = ctx.camera;
    cam.updateMatrixWorld();
    const camPos = new Vector3();
    const camQuat = new Quaternion();
    const camScale = new Vector3();
    cam.matrixWorld.decompose(camPos, camQuat, camScale);

    const camForward = new Vector3(0, 0, -1).applyQuaternion(camQuat).normalize();
    const camUp = new Vector3(0, 1, 0).applyQuaternion(camQuat).normalize();
    const camRight = new Vector3(1, 0, 0).applyQuaternion(camQuat).normalize();

    const faceScreenMat = new Matrix4().lookAt(
      new Vector3(0, 0, 0),
      camForward,
      camUp,
    );
    const faceScreenQuat = new Quaternion().setFromRotationMatrix(faceScreenMat);
    const targetHeroQuat = new Quaternion().setFromEuler(
      new Euler(this.userPitch, this.userYaw, 0, "XYZ"),
    );

    this.player.position.set(0, 24 / 16, 0);
    this.player.rotation.set(0, 0, 0);
    this.player.resetJoints();

    // PHASE A (0.00s .. 2.60s): Continuous foreground peek -> left/right look -> knock x 2 -> crouch
    if (t < TAKEOFF_SEC) {
      const sample = sampleForegroundTimeline(t);
      const pos = camPos
        .clone()
        .addScaledVector(camForward, sample.dist)
        .addScaledVector(camUp, sample.downOffset)
        .addScaledVector(camRight, sample.rightOffset);

      this.footPivot.position.copy(pos);
      this.footPivot.quaternion.copy(faceScreenQuat);
      this.footPivot.scale.setScalar(INTRO_PEEK_SCALE);
      this.applyPoseJoints(sample);

      const emitProjectedKnock = () => {
        this.footPivot.updateMatrixWorld(true);
        const fistLocal = new Vector3(-1, -10.5, 2.5);
        this.player.skin.rightArm.localToWorld(fistLocal);
        fistLocal.project(cam);
        const sx = (fistLocal.x * 0.5 + 0.5) * ctx.viewportWidth;
        const sy = (-fistLocal.y * 0.5 + 0.5) * ctx.viewportHeight;
        ctx.onGlassKnock(sx, Math.min(ctx.viewportHeight - 48, sy));
      };

      if (!this.knock1Fired && t >= 1.79) {
        this.knock1Fired = true;
        emitProjectedKnock();
      }
      if (!this.knock2Fired && t >= 2.09) {
        this.knock2Fired = true;
        emitProjectedKnock();
      }
      return;
    }

    // Capture exact crouch takeoff position once at t = 2.60s (0.000mm continuity!)
    if (!this.leapStartCaptured) {
      this.leapStartCaptured = true;
      const kTakeoff = FOREGROUND_KEYS[FOREGROUND_KEYS.length - 1]!;
      this.leapStartWorldPos
        .copy(camPos)
        .addScaledVector(camForward, kTakeoff.dist)
        .addScaledVector(camUp, kTakeoff.downOffset)
        .addScaledVector(camRight, kTakeoff.rightOffset);
    }

    // PHASE B (2.52s .. 3.52s): Perspective-Reciprocal (1/d) Screen-Space Parabolic Flight!
    // Interpolating reciprocal depth 1/d linearly in `su` makes apparent on-screen character size
    // shrink at a strictly uniform C2 S-curve pace instead of lingering near the lens and collapsing,
    // while keeping 100% of Steve's head framed inside the upper sky with zero top-edge clipping!
    if (t < TOUCHDOWN_SEC) {
      const u = Math.max(
        0,
        Math.min(1, (t - TAKEOFF_SEC) / (TOUCHDOWN_SEC - TAKEOFF_SEC)),
      );
      const su = smootherstep(u);
      const target = ctx.pedestalTopWorldPos;

      const relStart = this.leapStartWorldPos.clone().sub(camPos);
      const d0 = Math.max(0.5, relStart.dot(camForward));
      const x0 = relStart.dot(camRight) / d0;
      const y0 = relStart.dot(camUp) / d0;

      const relEnd = target.clone().sub(camPos);
      const d1 = Math.max(0.5, relEnd.dot(camForward));
      const x1 = relEnd.dot(camRight) / d1;
      const y1 = relEnd.dot(camUp) / d1;

      const invD = lerp(1 / d0, 1 / d1, su);
      const d = 1 / invD;
      const screenX = lerp(x0, x1, su);
      const screenY =
        lerp(y0, y1, su) + 4 * SCREEN_SPACE_ARC_HEIGHT * su * (1 - su);

      this.footPivot.position
        .copy(camPos)
        .addScaledVector(camForward, d)
        .addScaledVector(camRight, screenX * d)
        .addScaledVector(camUp, screenY * d);

      // Slerp directly to exact `targetHeroQuat` (including userPitch!) so landing has 0° rotation snap
      this.footPivot.quaternion.copy(faceScreenQuat).slerp(targetHeroQuat, su);
      this.footPivot.scale.setScalar(lerp(INTRO_PEEK_SCALE, HERO_SCALE, su));

      // Continuous 3-point limb blend: Crouch (u=0) -> Airborne Stride (u=0.45) -> Stride Contact (u=1)
      const takeoffPose = FOREGROUND_KEYS[FOREGROUND_KEYS.length - 1]!;
      const flightJoints =
        u < 0.45
          ? interpolateJoints(
              takeoffPose,
              FLIGHT_APEX_POSE,
              smootherstep(u / 0.45),
            )
          : interpolateJoints(
              FLIGHT_APEX_POSE,
              TOUCHDOWN_CONTACT_POSE,
              smootherstep((u - 0.45) / 0.55),
            );
      this.applyPoseJoints(flightJoints);

      if (this.player.backEquipment === "cape") {
        this.player.cape.rotation.x = 0.85 * Math.sin(u * Math.PI);
      }
      return;
    }

    // PHASE C (3.52s .. 3.98s): Phase-Matched Stride Touchdown -> Continuous WalkingAnimation!
    if (!this.hudRevealFired) {
      this.hudRevealFired = true;
      ctx.onIntroLandedHud();
    }
    if (!this.touchdownResetWalk) {
      this.touchdownResetWalk = true;
      // Start WalkingAnimation at exact stride phase matching TOUCHDOWN_CONTACT_POSE (0.2° delta!)
      // so the airborne leap stride steps directly into the pedestal walking cycle with zero pause!
      this.walkAnim.progress = TOUCHDOWN_WALK_PROGRESS;
      this.runAnim.progress = 0;
      this.idleAnim.progress = 0;
    }

    if (t < INTRO_TOTAL_SEC) {
      const v = Math.max(
        0,
        Math.min(1, (t - TOUCHDOWN_SEC) / (INTRO_TOTAL_SEC - TOUCHDOWN_SEC)),
      );
      const blendWeight = smootherstep(v);
      const residual = 1 - blendWeight;
      const cushion = Math.sin(v * Math.PI);

      const target = ctx.pedestalTopWorldPos;
      this.footPivot.position.copy(target);
      this.footPivot.quaternion.copy(targetHeroQuat);
      this.footPivot.scale.set(
        HERO_SCALE * (1 + cushion * 0.032),
        HERO_SCALE * (1 - cushion * 0.052),
        HERO_SCALE * (1 + cushion * 0.032),
      );

      const activeAnim =
        ctx.isGameRunning || ctx.poseMode === "idle"
          ? this.idleAnim
          : ctx.poseMode === "run"
            ? this.runAnim
            : this.walkAnim;
      this.stepLocomotionAnimation(activeAnim, dt);

      // Blend residual landing head/torso lean smoothly to 0 while legs & arms continue walking!
      this.player.skin.head.rotation.x =
        TOUCHDOWN_CONTACT_POSE.headPitch * residual +
        this.player.skin.head.rotation.x * blendWeight;
      this.player.skin.head.rotation.y =
        TOUCHDOWN_CONTACT_POSE.headYaw * residual +
        this.player.skin.head.rotation.y * blendWeight;
      this.player.skin.body.rotation.x =
        TOUCHDOWN_CONTACT_POSE.bodyPitch * residual + cushion * 0.08;
      return;
    }

    // At t >= 3.92s: blendWeight === 1.0, cushion === 0.0, pos/quat/scale/walkAnim are 100% identical
    // to `idle_walk` — zero cut, zero pop!
    this.introActive = false;
    ctx.onIntroFinished();
  }

  private updateLaunchPortalLeap(dt: number, ctx: ChoreographyContext): void {
    this.launchPortalTimer = Math.max(0, this.launchPortalTimer - dt);
    const p = 1 - this.launchPortalTimer / 1.05;
    const ped = ctx.pedestalTopWorldPos;
    const portal = ctx.portalTargetWorldPos;

    this.player.position.set(0, 24 / 16, 0);
    this.player.rotation.set(0, 0, 0);
    this.player.resetJoints();

    if (p < 0.22) {
      const c = p / 0.22;
      this.footPivot.position.copy(ped);
      this.footPivot.quaternion.setFromEuler(
        new Euler(0, DEFAULT_HERO_YAW, 0, "XYZ"),
      );
      this.footPivot.scale.setScalar(HERO_SCALE);
      this.player.skin.rightArm.rotation.z = -2.6;
      this.player.skin.leftArm.rotation.z = 2.6;
      this.footPivot.position.y += Math.sin(c * Math.PI) * 0.35;
    } else if (p < 0.86) {
      const u = (p - 0.22) / 0.64;
      const su = easeInOutQuad(u);
      const x = ped.x + (portal.x - ped.x) * su;
      const z = ped.z + (portal.z - ped.z) * su;
      const y = ped.y + (portal.y - ped.y) * su + Math.sin(u * Math.PI) * 2.2;
      this.footPivot.position.set(x, y, z);
      this.footPivot.quaternion.setFromEuler(
        new Euler(0, Math.atan2(portal.x - ped.x, portal.z - ped.z), 0, "XYZ"),
      );
      const shrink = u > 0.72 ? Math.max(0.08, 1 - (u - 0.72) / 0.28) : 1;
      this.footPivot.scale.setScalar(HERO_SCALE * shrink);
      this.player.skin.rightArm.rotation.x = -1.8;
      this.player.skin.leftArm.rotation.x = 0.8;
      this.player.skin.rightLeg.rotation.x = 0.75;
      this.player.skin.leftLeg.rotation.x = -0.75;
    } else {
      const u = (p - 0.86) / 0.14;
      this.footPivot.position.copy(ped);
      this.footPivot.quaternion.setFromEuler(
        new Euler(this.userPitch, this.userYaw, 0, "XYZ"),
      );
      this.footPivot.scale.setScalar(HERO_SCALE * easeOutCubic(u));
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (this.skinTex) {
      this.skinTex.dispose();
      this.skinTex = null;
    }
    if (this.capeTex) {
      this.capeTex.dispose();
      this.capeTex = null;
    }

    const disposedGeos = new Set<BufferGeometry>();
    const disposedMats = new Set<Material>();
    this.player.traverse((obj) => {
      if (obj instanceof Mesh) {
        const geo = obj.geometry as BufferGeometry | undefined;
        if (geo && !disposedGeos.has(geo)) {
          disposedGeos.add(geo);
          geo.dispose();
        }
        const mat = obj.material as Material | Material[] | undefined;
        if (Array.isArray(mat)) {
          for (const m of mat) {
            if (m && !disposedMats.has(m)) {
              disposedMats.add(m);
              m.dispose();
            }
          }
        } else if (mat && !disposedMats.has(mat)) {
          disposedMats.add(mat);
          mat.dispose();
        }
      }
    });
  }
}
