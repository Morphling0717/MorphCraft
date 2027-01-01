import { create } from "zustand";

export type CampStationId =
  | "crafting"
  | "chest"
  | "enchanting"
  | "portal"
  | "redstone";

export type CharacterPoseMode = "walk" | "run" | "idle";

export type CampDimension = "overworld" | "nether";

export type PortalTransitionPhase =
  | "idle"
  | "entering-dive"
  | "entering-clear"
  | "exiting";

export interface PortalTransitionState {
  phase: PortalTransitionPhase;
  startedAtMs: number;
  seq: number;
}

export interface SkinPreviewOverride {
  skinDataUrl: string;
  capeDataUrl: string | null;
  slimArms: boolean;
}

export interface ProjectedStationAnchor {
  id: CampStationId;
  x: number;
  y: number;
  visible: boolean;
}

export interface KnockRippleEvent {
  id: number;
  x: number;
  y: number;
}

const DAYLIGHT_STORAGE_KEY = "morphcraft.camp.daylight";

function loadInitialCampDaylight(): boolean {
  try {
    const raw = window.localStorage.getItem(DAYLIGHT_STORAGE_KEY);
    const on = raw === "1";
    document.body.setAttribute("data-camp-day", on ? "true" : "false");
    return on;
  } catch {
    return false;
  }
}

interface CampState {
  introPlaying: boolean;
  introRunId: number;
  campDaylight: boolean;
  campDimension: CampDimension;
  portalTransition: PortalTransitionState;
  hoveredStation: CampStationId | null;
  stationAnchors: Record<CampStationId, ProjectedStationAnchor>;
  characterPose: CharacterPoseMode;
  vaultOpen: boolean;
  knockRipples: KnockRippleEvent[];
  cartridgeHopSeq: number;
  skinSpinSeq: number;
  launchLeapSeq: number;
  pokeSeq: number;
  chestRummageSeq: number;
  texturesSourceKey: string;
  fallbackItemsSeq: number;
  fallbackItemIcons: Record<string, string>;
  blockTextures: Record<string, string>;
  previewSkinOverride: SkinPreviewOverride | null;

  completeIntro: () => void;
  skipIntro: () => void;
  replayIntro: () => void;
  toggleCampDaylight: () => void;
  setCampDimension: (dim: CampDimension) => void;
  setPortalTransitionPhase: (phase: PortalTransitionPhase) => void;
  beginPortalEnter: (reducedMotion: boolean) => void;
  beginPortalExit: (reducedMotion: boolean) => void;
  skipPortalTransition: (targetDim: CampDimension) => void;
  setHoveredStation: (station: CampStationId | null) => void;
  setStationAnchors: (anchors: Record<CampStationId, ProjectedStationAnchor>) => void;
  setCharacterPose: (pose: CharacterPoseMode) => void;
  setVaultOpen: (open: boolean) => void;
  pushKnockRipple: (x: number, y: number) => void;
  triggerCartridgeHop: () => void;
  triggerSkinSpin: () => void;
  triggerLaunchLeap: () => void;
  triggerPoke: () => void;
  triggerChestRummage: () => void;
  setFallbackItemIcons: (
    items: readonly { id: string; dataUrl: string }[],
  ) => void;
  setBlockTextures: (
    blocks: readonly { id: string; dataUrl: string }[],
    sourceKey?: string,
  ) => void;
  setPreviewSkinOverride: (override: SkinPreviewOverride | null) => void;
}

const INITIAL_ANCHORS: Record<CampStationId, ProjectedStationAnchor> = {
  crafting: { id: "crafting", x: 0, y: 0, visible: false },
  chest: { id: "chest", x: 0, y: 0, visible: false },
  enchanting: { id: "enchanting", x: 0, y: 0, visible: false },
  portal: { id: "portal", x: 0, y: 0, visible: false },
  redstone: { id: "redstone", x: 0, y: 0, visible: false },
};

let rippleCounter = 1;

export const useCampStore = create<CampState>((set) => ({
  introPlaying: true,
  introRunId: 1,
  campDaylight:
    typeof window !== "undefined" ? loadInitialCampDaylight() : false,
  campDimension: "overworld",
  portalTransition: { phase: "idle", startedAtMs: 0, seq: 0 },
  hoveredStation: null,
  stationAnchors: INITIAL_ANCHORS,
  characterPose: "walk",
  vaultOpen: false,
  knockRipples: [],
  cartridgeHopSeq: 0,
  skinSpinSeq: 0,
  launchLeapSeq: 0,
  pokeSeq: 0,
  chestRummageSeq: 0,
  texturesSourceKey: "boot",
  fallbackItemsSeq: 0,
  fallbackItemIcons: {},
  blockTextures: {},
  previewSkinOverride: null,

  completeIntro: () => set({ introPlaying: false }),
  skipIntro: () => set({ introPlaying: false }),
  replayIntro: () =>
    set((s) => ({
      introPlaying: true,
      introRunId: s.introRunId + 1,
      knockRipples: [],
    })),

  toggleCampDaylight: () =>
    set((s) => {
      const next = !s.campDaylight;
      try {
        window.localStorage.setItem(DAYLIGHT_STORAGE_KEY, next ? "1" : "0");
        document.body.setAttribute("data-camp-day", next ? "true" : "false");
      } catch {
        // ignore storage restrictions
      }
      return { campDaylight: next };
    }),

  setCampDimension: (dim) => {
    if (typeof document !== "undefined") {
      document.body.setAttribute("data-camp-dimension", dim);
    }
    set({ campDimension: dim });
  },

  setPortalTransitionPhase: (phase) =>
    set((s) => ({
      portalTransition: { ...s.portalTransition, phase },
    })),

  beginPortalEnter: (reducedMotion) =>
    set((s) => {
      const now = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (reducedMotion) {
        if (typeof document !== "undefined") {
          document.body.setAttribute("data-camp-dimension", "nether");
        }
        return {
          campDimension: "nether",
          portalTransition: {
            phase: "entering-clear",
            startedAtMs: now,
            seq: s.portalTransition.seq + 1,
          },
        };
      }
      return {
        portalTransition: {
          phase: "entering-dive",
          startedAtMs: now,
          seq: s.portalTransition.seq + 1,
        },
      };
    }),

  beginPortalExit: (reducedMotion) =>
    set((s) => {
      if (s.campDimension === "overworld" && s.portalTransition.phase === "idle") {
        return s;
      }
      const now = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (reducedMotion) {
        if (typeof document !== "undefined") {
          document.body.setAttribute("data-camp-dimension", "overworld");
        }
        return {
          campDimension: "overworld",
          portalTransition: {
            phase: "idle",
            startedAtMs: 0,
            seq: s.portalTransition.seq + 1,
          },
        };
      }
      return {
        portalTransition: {
          phase: "exiting",
          startedAtMs: now,
          seq: s.portalTransition.seq + 1,
        },
      };
    }),

  skipPortalTransition: (targetDim) => {
    if (typeof document !== "undefined") {
      document.body.setAttribute("data-camp-dimension", targetDim);
    }
    set((s) => ({
      campDimension: targetDim,
      portalTransition: {
        phase: "idle",
        startedAtMs: 0,
        seq: s.portalTransition.seq + 1,
      },
    }));
  },

  setHoveredStation: (station) => set({ hoveredStation: station }),
  setStationAnchors: (anchors) => set({ stationAnchors: anchors }),
  setCharacterPose: (pose) => set({ characterPose: pose }),
  setVaultOpen: (open) => set({ vaultOpen: open }),

  pushKnockRipple: (x, y) => {
    const id = rippleCounter++;
    set((s) => ({
      knockRipples: [...s.knockRipples.slice(-3), { id, x, y }],
    }));
    window.setTimeout(() => {
      set((s) => ({
        knockRipples: s.knockRipples.filter((r) => r.id !== id),
      }));
    }, 520);
  },

  triggerCartridgeHop: () =>
    set((s) => ({ cartridgeHopSeq: s.cartridgeHopSeq + 1 })),
  triggerSkinSpin: () => set((s) => ({ skinSpinSeq: s.skinSpinSeq + 1 })),
  triggerLaunchLeap: () =>
    set((s) => ({ launchLeapSeq: s.launchLeapSeq + 1 })),
  triggerPoke: () => set((s) => ({ pokeSeq: s.pokeSeq + 1 })),
  triggerChestRummage: () =>
    set((s) => ({ chestRummageSeq: s.chestRummageSeq + 1 })),
  setFallbackItemIcons: (items) =>
    set((s) => {
      if (items.length === 0) return s;
      const next: Record<string, string> = { ...s.fallbackItemIcons };
      let changed = false;
      for (const it of items) {
        if (next[it.id] !== it.dataUrl) {
          next[it.id] = it.dataUrl;
          changed = true;
        }
      }
      return changed
        ? {
            fallbackItemIcons: next,
            fallbackItemsSeq: s.fallbackItemsSeq + 1,
          }
        : s;
    }),
  setBlockTextures: (blocks, sourceKey) =>
    set((s) => {
      const nextSource = sourceKey ?? s.texturesSourceKey;
      if (blocks.length === 0) {
        return nextSource !== s.texturesSourceKey
          ? { texturesSourceKey: nextSource }
          : s;
      }
      const next: Record<string, string> = { ...s.blockTextures };
      let changed = nextSource !== s.texturesSourceKey;
      for (const b of blocks) {
        if (next[b.id] !== b.dataUrl) {
          next[b.id] = b.dataUrl;
          changed = true;
        }
      }
      return changed
        ? { blockTextures: next, texturesSourceKey: nextSource }
        : s;
    }),
  setPreviewSkinOverride: (override) => set({ previewSkinOverride: override }),
}));
