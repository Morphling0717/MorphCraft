import { useEffect } from "react";

import type { InstanceDto_Serialize } from "../bindings";
import type { NavTab } from "./useAppSubscriptions";
import { useCampStore } from "../stores/campStore";

interface UseSpatialShortcutsOptions {
  hasBlockingOverlay: boolean;
  nav: NavTab;
  instances: readonly InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  onSelectInstance: (id: string) => void;
  onOpenNewModal: () => void;
  onOpenLocalModpack: () => void;
  onOpenChestMods: (instanceId: string) => void;
}

function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return target.isContentEditable;
}

export function useSpatialShortcuts({
  hasBlockingOverlay,
  nav,
  instances,
  selectedInstanceId,
  onSelectInstance,
  onOpenNewModal,
  onOpenLocalModpack,
  onOpenChestMods,
}: UseSpatialShortcutsOptions) {
  const introPlaying = useCampStore((s) => s.introPlaying);
  const vaultOpen = useCampStore((s) => s.vaultOpen);
  const skipIntro = useCampStore((s) => s.skipIntro);
  const toggleCampDaylight = useCampStore((s) => s.toggleCampDaylight);
  const setVaultOpen = useCampStore((s) => s.setVaultOpen);
  const triggerCartridgeHop = useCampStore((s) => s.triggerCartridgeHop);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (introPlaying) {
        if (e.key === " " || e.key === "Enter" || e.key === "Escape") {
          e.preventDefault();
          skipIntro();
        }
        return;
      }

      if (
        hasBlockingOverlay ||
        e.ctrlKey ||
        e.metaKey ||
        e.altKey ||
        isEditableElement(e.target)
      ) {
        return;
      }

      // Minecraft Hotbar number keys 1..9 when on the Basecamp stage
      if (nav === "launchpad" && e.key >= "1" && e.key <= "7") {
        const slotIdx = Number(e.key) - 1;
        const picked = instances[slotIdx];
        if (picked) {
          e.preventDefault();
          if (picked.id !== selectedInstanceId) {
            onSelectInstance(picked.id);
            triggerCartridgeHop();
          }
        }
        return;
      }

      if (nav === "launchpad" && e.key === "8") {
        e.preventDefault();
        onOpenNewModal();
        return;
      }

      if (nav === "launchpad" && e.key === "9") {
        e.preventDefault();
        setVaultOpen(!vaultOpen);
        return;
      }

      const key = e.key.toLowerCase();
      if (key === "d") {
        e.preventDefault();
        toggleCampDaylight();
      } else if (key === "n") {
        e.preventDefault();
        onOpenNewModal();
      } else if (key === "i") {
        e.preventDefault();
        onOpenLocalModpack();
      } else if (key === "e" && selectedInstanceId) {
        e.preventDefault();
        onOpenChestMods(selectedInstanceId);
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    hasBlockingOverlay,
    instances,
    introPlaying,
    nav,
    onOpenChestMods,
    onOpenLocalModpack,
    onOpenNewModal,
    onSelectInstance,
    selectedInstanceId,
    setVaultOpen,
    skipIntro,
    toggleCampDaylight,
    triggerCartridgeHop,
    vaultOpen,
  ]);
}
