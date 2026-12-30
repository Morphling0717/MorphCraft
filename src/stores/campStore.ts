import { create } from "zustand";

export type CampStationId =
  | "crafting"
  | "chest"
  | "enchanting"
  | "portal"
  | "redstone";

export type CharacterPoseMode = "walk" | "run" | "idle";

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
  chromePinned: boolean;
  hoveredStation: CampStationId | null;
  stationAnchors: Record<CampStationId, ProjectedStationAnchor>;
  characterPose: CharacterPoseMode;
  vaultOpen: boolean;
  knockRipples: KnockRippleEvent[];
  cartridgeHopSeq: number;
  skinSpinSeq: number;
  launchLeapSeq: number;
  pokeSeq: number;

  completeIntro: () => void;
  skipIntro: () => void;
  replayIntro: () => void;
  toggleCampDaylight: () => void;
  toggleChromePinned: () => void;
  setHoveredStation: (station: CampStationId | null) => void;
  setStationAnchors: (anchors: Record<CampStationId, ProjectedStationAnchor>) => void;
  setCharacterPose: (pose: CharacterPoseMode) => void;
  setVaultOpen: (open: boolean) => void;
  pushKnockRipple: (x: number, y: number) => void;
  triggerCartridgeHop: () => void;
  triggerSkinSpin: () => void;
  triggerLaunchLeap: () => void;
  triggerPoke: () => void;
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
  chromePinned: false,
  hoveredStation: null,
  stationAnchors: INITIAL_ANCHORS,
  characterPose: "walk",
  vaultOpen: false,
  knockRipples: [],
  cartridgeHopSeq: 0,
  skinSpinSeq: 0,
  launchLeapSeq: 0,
  pokeSeq: 0,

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

  toggleChromePinned: () => set((s) => ({ chromePinned: !s.chromePinned })),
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
}));
