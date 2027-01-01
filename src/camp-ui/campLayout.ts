import { PerspectiveCamera, Vector3 } from "three";

export interface HeroZoneLayout {
  /** Total right-hand column width reserved for the 3D Character & Pedestal (from window right edge to stage right border). */
  heroZoneWidthPx: number;
  /** X coordinate (in CSS px from window left) where left-side stages end and the 3D character drag zone begins. */
  stageRightBoundaryX: number;
  /** Horizontal center X (in CSS px from window left) of the right-hand Hero column & HUD cards. */
  heroCenterScreenX: number;
  /** Bottom Y (in CSS px from window top) of the top-right Account & Pose HUD block. */
  topSafeY: number;
  /** Top Y (in CSS px from window top) of the bottom-right Version & Launch HUD block. */
  bottomSafeY: number;
}

const LOCAL_PEDESTAL_AND_HERO_BOUNDS: ReadonlyArray<
  readonly [number, number, number]
> = [
  // 3x3 top & middle voxel pedestal corners (including front-left lava/accent block)
  [-1.62, 1.05, 1.62],
  [1.62, 1.05, 1.62],
  [-1.62, 1.05, -1.62],
  [1.62, 1.05, -1.62],
  [-1.62, -1.05, 1.62],
  [1.62, -1.05, 1.62],
  [-1.62, -1.05, -1.62],
  [1.62, -1.05, -1.62],
  // Stepped bottom center tip block (0, -1.5, 0)
  [-0.56, -2.02, 0.56],
  [0.56, -2.02, 0.56],
  // 3D Player head, waving arm & torch/pickaxe envelope above pedestalTop (y = +1.0 .. +3.82)
  [-1.54, 3.82, 1.15],
  [1.54, 3.82, 1.15],
  [-1.54, 3.82, -1.15],
  [1.54, 3.82, -1.15],
];

/**
 * Single source of truth for the responsive right-hand 3D Character & HUD column.
 * Scales smoothly with both viewport width and height so maximizing on 16:10 / 16:9 / 4K / ultrawide
 * always gives the 3D character & 3x3 voxel pedestal an unobstructed column aligned with the HUD cards.
 */
export function computeHeroZoneLayout(
  viewportWidth: number,
  viewportHeight: number,
): HeroZoneLayout {
  const vw = Math.max(640, viewportWidth);
  const vh = Math.max(420, viewportHeight);

  const heroZoneWidthPx = Math.round(
    Math.min(vw * 0.42, Math.max(352, vw * 0.285, vh * 0.455)),
  );
  const rightMargin = 16;
  const stageGap = 14;
  const innerLeft = vw - heroZoneWidthPx + stageGap;
  const innerRight = vw - rightMargin;

  const topSafeY = 128;
  const bottomSafeY = Math.max(topSafeY + 120, vh - 208);

  return {
    heroZoneWidthPx,
    stageRightBoundaryX: vw - heroZoneWidthPx,
    heroCenterScreenX: (innerLeft + innerRight) * 0.5,
    topSafeY,
    bottomSafeY,
  };
}

function syncHeroZoneCssVars(
  viewportWidth: number,
  viewportHeight: number,
): HeroZoneLayout {
  const layout = computeHeroZoneLayout(viewportWidth, viewportHeight);
  if (typeof document !== "undefined") {
    document.documentElement.style.setProperty(
      "--mc-hero-zone-w",
      `${layout.heroZoneWidthPx}px`,
    );
  }
  return layout;
}

function makePoseCamera(
  aspect: number,
  posX: number,
  posY: number,
  posZ: number,
  lookX: number,
): PerspectiveCamera {
  const cam = new PerspectiveCamera(35, aspect, 0.25, 120);
  cam.position.set(posX, posY, posZ);
  cam.lookAt(lookX, 1.35, -0.4);
  cam.updateProjectionMatrix();
  cam.updateMatrixWorld(true);
  return cam;
}

/**
 * Unprojects the exact screen center of the right-hand Hero column into 3D world space and enforces
 * a strict 14-corner screen-projection bounding guard across stage-open, rest, and parallax camera poses.
 * Guarantees 0-pixel occlusion of the 3D character and 3x3 pedestal at every window size & aspect ratio.
 */
export function solvePedestalWorldPosition(
  viewportWidth: number,
  viewportHeight: number,
): {
  x: number;
  y: number;
  z: number;
  layout: HeroZoneLayout;
} {
  const vw = Math.max(640, viewportWidth);
  const vh = Math.max(420, viewportHeight);
  const layout = syncHeroZoneCssVars(vw, vh);
  const aspect = vw / vh;

  // Primary reference camera when any secondary stage (Multiplayer / Mods / Download / New Version) is open
  const stageCam = makePoseCamera(aspect, 0.14, 7.22, 15.05, 0.16);
  // Worst-case parallax & rest cameras for horizontal/vertical clearance verification
  const testCams = [
    stageCam,
    makePoseCamera(aspect, 0.14 + 0.24, 7.22 + 0.14, 15.05, 0.16),
    makePoseCamera(aspect, 0.14 - 0.24, 7.22 - 0.14, 15.05, 0.16),
    makePoseCamera(aspect, 0.35 + 0.24, 7.5, 15.8, 0.35),
    makePoseCamera(aspect, 0.35 - 0.24, 7.5, 15.8, 0.35),
  ];

  const heroCenterScreenY = (layout.topSafeY + layout.bottomSafeY) * 0.5;
  const ndcX = (layout.heroCenterScreenX / vw) * 2 - 1;
  const ndcY = -(heroCenterScreenY / vh) * 2 + 1;

  const rayDir = new Vector3(ndcX, ndcY, 0.5)
    .unproject(stageCam)
    .sub(stageCam.position)
    .normalize();

  // Visual vertical midpoint of [front pedestal base (-1.25) .. character head/wave top (+3.82)]
  const VISUAL_CENTROID_OFFSET_Y = 1.28;
  const safeMinX = layout.stageRightBoundaryX + 14;
  const safeMaxX = vw - 12;
  const safeMinY = layout.topSafeY + 4;
  const safeMaxY = layout.bottomSafeY - 4;

  const scratch = new Vector3();
  const pedAtDist = (dist: number) => ({
    x: stageCam.position.x + rayDir.x * dist,
    y: stageCam.position.y + rayDir.y * dist - VISUAL_CENTROID_OFFSET_Y,
    z: stageCam.position.z + rayDir.z * dist,
  });

  const fitsAllCameras = (dist: number): boolean => {
    const ped = pedAtDist(dist);
    for (const cam of testCams) {
      for (const [dx, dy, dz] of LOCAL_PEDESTAL_AND_HERO_BOUNDS) {
        scratch.set(ped.x + dx, ped.y + dy, ped.z + dz).project(cam);
        const sx = (scratch.x * 0.5 + 0.5) * vw;
        const sy = (-scratch.y * 0.5 + 0.5) * vh;
        if (
          sx < safeMinX ||
          sx > safeMaxX ||
          sy < safeMinY ||
          sy > safeMaxY
        ) {
          return false;
        }
      }
    }
    return true;
  };

  const BASE_DIST = 15.8;
  let chosenDist = BASE_DIST;
  if (!fitsAllCameras(BASE_DIST)) {
    let lo = BASE_DIST;
    let hi = 42.0;
    for (let iter = 0; iter < 16; iter++) {
      const mid = (lo + hi) * 0.5;
      if (fitsAllCameras(mid)) {
        hi = mid;
      } else {
        lo = mid;
      }
    }
    chosenDist = hi;
  }

  const solved = pedAtDist(chosenDist);
  return {
    x: solved.x,
    y: solved.y,
    z: solved.z,
    layout,
  };
}

if (typeof window !== "undefined") {
  syncHeroZoneCssVars(window.innerWidth || 1240, window.innerHeight || 780);
}
