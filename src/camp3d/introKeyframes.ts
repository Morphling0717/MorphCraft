export const INTRO_TOTAL_SEC = 3.98;
export const TAKEOFF_SEC = 2.52;
export const TOUCHDOWN_SEC = 3.52;
export const HERO_SCALE = 1.34;
export const INTRO_PEEK_SCALE = 1.46;
export const DEFAULT_HERO_YAW = -0.42;
/** Normalized camera-frustum parabolic arc height so the jump arches gracefully without top-edge clipping. */
export const SCREEN_SPACE_ARC_HEIGHT = 0.165;
/** Initial WalkingAnimation progress at touchdown so landing stride flows directly into walking step. */
export const TOUCHDOWN_WALK_PROGRESS = 0.085;

/** Quintic C2-continuous smootherstep: 1st and 2nd derivatives are 0 at both u=0 and u=1. */
export function smootherstep(t: number): number {
  const u = Math.max(0, Math.min(1, t));
  return u * u * u * (u * (u * 6 - 15) + 10);
}

export function easeOutCubic(t: number): number {
  const u = 1 - Math.max(0, Math.min(1, t));
  return 1 - u * u * u;
}

export function easeInOutQuad(t: number): number {
  const x = Math.max(0, Math.min(1, t));
  return x < 0.5 ? 2 * x * x : 1 - Math.pow(-2 * x + 2, 2) / 2;
}

export function lerp(a: number, b: number, u: number): number {
  return a + (b - a) * u;
}

export interface PoseJoints {
  headPitch: number;
  headYaw: number;
  headRoll: number;
  bodyPitch: number;
  rightArmPitch: number;
  rightArmRoll: number;
  leftArmPitch: number;
  leftArmRoll: number;
  rightLegPitch: number;
  leftLegPitch: number;
}

export interface ForegroundKeyframe extends PoseJoints {
  t: number;
  dist: number;
  downOffset: number;
  rightOffset: number;
}

// Unified continuous foreground timeline (0.00s -> 2.60s): every beat starts from the exact
// end-state of the previous beat, making 1-frame hard cuts mathematically impossible.
export const FOREGROUND_KEYS: readonly ForegroundKeyframe[] = [
  // K0 (0.00s): Hidden cleanly below the bottom window bezel
  {
    t: 0.0,
    dist: 4.25,
    downOffset: -4.45,
    rightOffset: -0.04,
    headPitch: -0.18,
    headYaw: 0,
    headRoll: 0,
    bodyPitch: 0,
    rightArmPitch: -0.85,
    rightArmRoll: 0,
    leftArmPitch: -0.85,
    leftArmRoll: 0,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K1 (0.72s): Hands gripping bottom bezel sill, head & shoulders smoothly peeked up
  {
    t: 0.72,
    dist: 4.22,
    downOffset: -2.92,
    rightOffset: -0.04,
    headPitch: -0.11,
    headYaw: 0,
    headRoll: 0,
    bodyPitch: 0.02,
    rightArmPitch: -1.02,
    rightArmRoll: 0.04,
    leftArmPitch: -1.02,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K2 (1.06s): Curious glance toward the left
  {
    t: 1.06,
    dist: 4.2,
    downOffset: -2.88,
    rightOffset: -0.06,
    headPitch: -0.09,
    headYaw: -0.34,
    headRoll: -0.06,
    bodyPitch: 0.02,
    rightArmPitch: -1.02,
    rightArmRoll: 0.04,
    leftArmPitch: -1.02,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K3 (1.40s): Curious glance toward the right & spotting the user
  {
    t: 1.4,
    dist: 4.16,
    downOffset: -2.84,
    rightOffset: -0.02,
    headPitch: -0.08,
    headYaw: 0.24,
    headRoll: 0.08,
    bodyPitch: 0.02,
    rightArmPitch: -1.04,
    rightArmRoll: 0.02,
    leftArmPitch: -0.98,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K4 (1.66s): Centering gaze, tilting head playfully & smoothly raising right arm to glass
  {
    t: 1.66,
    dist: 4.02,
    downOffset: -2.74,
    rightOffset: -0.03,
    headPitch: -0.08,
    headYaw: 0,
    headRoll: 0.14,
    bodyPitch: -0.02,
    rightArmPitch: -1.5,
    rightArmRoll: -0.16,
    leftArmPitch: -0.9,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K5 (1.80s): Knock #1 tap against the screen glass
  {
    t: 1.8,
    dist: 3.96,
    downOffset: -2.72,
    rightOffset: -0.03,
    headPitch: -0.05,
    headYaw: 0,
    headRoll: 0.15,
    bodyPitch: -0.04,
    rightArmPitch: -1.86,
    rightArmRoll: -0.18,
    leftArmPitch: -0.88,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K6 (1.95s): Smooth rebound between knocks
  {
    t: 1.95,
    dist: 4.0,
    downOffset: -2.73,
    rightOffset: -0.03,
    headPitch: -0.08,
    headYaw: 0,
    headRoll: 0.14,
    bodyPitch: -0.02,
    rightArmPitch: -1.46,
    rightArmRoll: -0.16,
    leftArmPitch: -0.88,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K7 (2.10s): Knock #2 tap against the screen glass
  {
    t: 2.1,
    dist: 3.95,
    downOffset: -2.72,
    rightOffset: -0.03,
    headPitch: -0.04,
    headYaw: 0,
    headRoll: 0.16,
    bodyPitch: -0.04,
    rightArmPitch: -1.88,
    rightArmRoll: -0.18,
    leftArmPitch: -0.88,
    leftArmRoll: -0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K8 (2.28s): Friendly nod & smoothly lowering right arm
  {
    t: 2.28,
    dist: 4.06,
    downOffset: -2.78,
    rightOffset: -0.03,
    headPitch: 0.08,
    headYaw: 0,
    headRoll: 0.04,
    bodyPitch: 0.04,
    rightArmPitch: -0.78,
    rightArmRoll: -0.06,
    leftArmPitch: -0.82,
    leftArmRoll: 0.04,
    rightLegPitch: 0,
    leftLegPitch: 0,
  },
  // K9 (2.52s = TAKEOFF_SEC): Athletic anticipation crouch right before takeoff
  {
    t: TAKEOFF_SEC,
    dist: 4.18,
    downOffset: -3.14,
    rightOffset: -0.03,
    headPitch: -0.14,
    headYaw: 0.06,
    headRoll: 0,
    bodyPitch: 0.28,
    rightArmPitch: 0.62,
    rightArmRoll: 0.08,
    leftArmPitch: 0.62,
    leftArmRoll: -0.08,
    rightLegPitch: 0.22,
    leftLegPitch: 0.22,
  },
];

export const FLIGHT_APEX_POSE: PoseJoints = {
  headPitch: -0.14,
  headYaw: 0.02,
  headRoll: 0,
  bodyPitch: -0.05,
  rightArmPitch: -1.62,
  rightArmRoll: -0.22,
  leftArmPitch: -1.22,
  leftArmRoll: 0.22,
  rightLegPitch: -0.64,
  leftLegPitch: 0.58,
};

/** Phase-matched to WalkingAnimation(progress = 0.085) so touchdown flows straight into walking! */
export const TOUCHDOWN_CONTACT_POSE: PoseJoints = {
  headPitch: 0.05,
  headYaw: 0.04,
  headRoll: 0,
  bodyPitch: 0.11,
  rightArmPitch: 0.314,
  rightArmRoll: -0.086,
  leftArmPitch: -0.314,
  leftArmRoll: 0.086,
  rightLegPitch: -0.314,
  leftLegPitch: 0.314,
};

export function interpolateJoints(
  a: PoseJoints,
  b: PoseJoints,
  u: number,
): PoseJoints {
  return {
    headPitch: lerp(a.headPitch, b.headPitch, u),
    headYaw: lerp(a.headYaw, b.headYaw, u),
    headRoll: lerp(a.headRoll, b.headRoll, u),
    bodyPitch: lerp(a.bodyPitch, b.bodyPitch, u),
    rightArmPitch: lerp(a.rightArmPitch, b.rightArmPitch, u),
    rightArmRoll: lerp(a.rightArmRoll, b.rightArmRoll, u),
    leftArmPitch: lerp(a.leftArmPitch, b.leftArmPitch, u),
    leftArmRoll: lerp(a.leftArmRoll, b.leftArmRoll, u),
    rightLegPitch: lerp(a.rightLegPitch, b.rightLegPitch, u),
    leftLegPitch: lerp(a.leftLegPitch, b.leftLegPitch, u),
  };
}

export function sampleForegroundTimeline(t: number): ForegroundKeyframe {
  const first = FOREGROUND_KEYS[0]!;
  const last = FOREGROUND_KEYS[FOREGROUND_KEYS.length - 1]!;
  if (t <= first.t) return first;
  if (t >= last.t) return last;

  for (let i = 0; i < FOREGROUND_KEYS.length - 1; i++) {
    const k0 = FOREGROUND_KEYS[i]!;
    const k1 = FOREGROUND_KEYS[i + 1]!;
    if (t >= k0.t && t <= k1.t) {
      const u = smootherstep((t - k0.t) / Math.max(0.0001, k1.t - k0.t));
      return {
        t,
        dist: lerp(k0.dist, k1.dist, u),
        downOffset: lerp(k0.downOffset, k1.downOffset, u),
        rightOffset: lerp(k0.rightOffset, k1.rightOffset, u),
        ...interpolateJoints(k0, k1, u),
      };
    }
  }
  return last;
}
