import { useEffect, useRef } from "react";
import { create } from "zustand";
import type {
  CrashDiagnosisReport_Serialize,
  MicrosoftDeviceCodeChallenge,
  UiErrorPayload_Serialize,
} from "../bindings";

export type ThemePreset = "emerald" | "cyan" | "amber" | "violet";

export function normalizeThemePreset(raw: string | null | undefined): ThemePreset {
  const lower = (raw ?? "").trim().toLowerCase();
  if (lower === "cyan" || lower === "amber" || lower === "violet") {
    return lower;
  }
  return "emerald";
}

interface UiStoreState {
  geekMode: boolean;
  reducedMotion: boolean;
  themePreset: ThemePreset;
  stickyKeysDismissed: boolean;
  activeError: UiErrorPayload_Serialize | null;
  activeCrashReport: CrashDiagnosisReport_Serialize | null;
  msChallenge: MicrosoftDeviceCodeChallenge | null;
  msPolling: boolean;
  setGeekMode: (enabled: boolean) => void;
  setReducedMotion: (enabled: boolean) => void;
  setThemePreset: (preset: ThemePreset) => void;
  dismissStickyKeysBanner: () => void;
  showError: (err: UiErrorPayload_Serialize) => void;
  clearError: () => void;
  setActiveCrashReport: (report: CrashDiagnosisReport_Serialize | null) => void;
  setMsChallenge: (challenge: MicrosoftDeviceCodeChallenge | null) => void;
  setMsPolling: (polling: boolean) => void;
  resetMsLogin: () => void;
}

export const useUiStore = create<UiStoreState>((set) => ({
  geekMode: false,
  reducedMotion: false,
  themePreset: "emerald",
  stickyKeysDismissed: false,
  activeError: null,
  activeCrashReport: null,
  msChallenge: null,
  msPolling: false,

  setGeekMode: (enabled) => set({ geekMode: enabled }),
  setReducedMotion: (enabled) => {
    document.body.classList.toggle("reduced-motion", enabled);
    set({ reducedMotion: enabled });
  },
  setThemePreset: (preset) => {
    document.body.dataset.themePreset = preset;
    set({ themePreset: preset });
  },
  dismissStickyKeysBanner: () => set({ stickyKeysDismissed: true }),
  showError: (err) => set({ activeError: err }),
  clearError: () => set({ activeError: null }),
  setActiveCrashReport: (report) => set({ activeCrashReport: report }),
  setMsChallenge: (challenge) => set({ msChallenge: challenge }),
  setMsPolling: (polling) => set({ msPolling: polling }),
  resetMsLogin: () => set({ msChallenge: null, msPolling: false }),
}));

export function normalizeCommandError(err: unknown): UiErrorPayload_Serialize {
  if (
    typeof err === "object" &&
    err !== null &&
    "code" in err &&
    "title" in err &&
    "message" in err
  ) {
    return err as UiErrorPayload_Serialize;
  }
  const isErrObj = err instanceof Error;
  return {
    code: "E_UNKNOWN_IPC",
    title: "操作失败",
    message: isErrObj ? err.message : String(err),
    suggestion: "请稍后重试，或查看日志。",
    technicalDetail: isErrObj
      ? (err.stack ?? err.message)
      : typeof err === "string"
        ? err
        : JSON.stringify(err),
    recoverable: true,
  };
}

// Central priority-based modal Escape stack: pressing Escape ALWAYS closes ONLY the
// single highest-priority active modal (and blocks propagation when the top modal is busy).
interface EscapeEntry {
  priority: number;
  order: number;
  canClose: boolean;
  onClose: () => void;
}

const escapeRegistry = new Map<string, EscapeEntry>();
let escapeSeq = 0;
let escapeListenerBound = false;

function handleGlobalEscape(e: KeyboardEvent) {
  if (e.key !== "Escape" || escapeRegistry.size === 0) return;
  let top: EscapeEntry | null = null;
  for (const entry of escapeRegistry.values()) {
    if (
      !top ||
      entry.priority > top.priority ||
      (entry.priority === top.priority && entry.order > top.order)
    ) {
      top = entry;
    }
  }
  if (!top) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  if (top.canClose) {
    top.onClose();
  }
}

function ensureEscapeListener() {
  if (escapeListenerBound || typeof window === "undefined") return;
  window.addEventListener("keydown", handleGlobalEscape, true);
  escapeListenerBound = true;
}

export function useModalEscape(
  id: string,
  priority: number,
  active: boolean,
  canClose: boolean,
  onClose: () => void,
) {
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    if (!active) {
      escapeRegistry.delete(id);
      return;
    }
    ensureEscapeListener();
    const existing = escapeRegistry.get(id);
    const order = existing ? existing.order : ++escapeSeq;
    escapeRegistry.set(id, {
      priority,
      order,
      canClose,
      onClose: () => onCloseRef.current(),
    });
    return () => {
      escapeRegistry.delete(id);
    };
  }, [id, priority, active, canClose]);
}
