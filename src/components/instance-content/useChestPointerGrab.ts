import { useCallback, useEffect, useRef, useState } from "react";

import type { InstanceContentItemDto_Serialize } from "../../bindings";
import type { ChestDropZoneId } from "./chestTypes";

interface PressCandidate {
  item: InstanceContentItemDto_Serialize;
  effectiveEnabled: boolean;
  startX: number;
  startY: number;
}

interface UseChestPointerGrabOptions {
  allowAnvilLock: boolean;
  onSelectPin: (relativePath: string) => void;
  onToggleItem: (item: InstanceContentItemDto_Serialize) => void;
  onToggleLock: (item: InstanceContentItemDto_Serialize) => void;
  onStageLavaDestroy: (item: InstanceContentItemDto_Serialize) => void;
  onRummageFeedback: () => void;
}

const DRAG_THRESHOLD_PX = 6;

export function useChestPointerGrab({
  allowAnvilLock,
  onSelectPin,
  onToggleItem,
  onToggleLock,
  onStageLavaDestroy,
  onRummageFeedback,
}: UseChestPointerGrabOptions) {
  const [grabbedState, setGrabbedState] = useState<{
    item: InstanceContentItemDto_Serialize;
    effectiveEnabled: boolean;
  } | null>(null);
  const [activeDropZone, setActiveDropZone] = useState<ChestDropZoneId | null>(
    null,
  );
  const [tooltipItem, setTooltipItem] =
    useState<InstanceContentItemDto_Serialize | null>(null);

  const cursorSpriteRef = useRef<HTMLDivElement | null>(null);
  const tooltipRef = useRef<HTMLDivElement | null>(null);
  const candidateRef = useRef<PressCandidate | null>(null);
  const grabbedRef = useRef(grabbedState);
  grabbedRef.current = grabbedState;
  const activeZoneRef = useRef<ChestDropZoneId | null>(null);
  activeZoneRef.current = activeDropZone;

  const callbacksRef = useRef({
    allowAnvilLock,
    onSelectPin,
    onToggleItem,
    onToggleLock,
    onStageLavaDestroy,
    onRummageFeedback,
  });
  callbacksRef.current = {
    allowAnvilLock,
    onSelectPin,
    onToggleItem,
    onToggleLock,
    onStageLavaDestroy,
    onRummageFeedback,
  };

  const positionFloatingDom = useCallback((clientX: number, clientY: number) => {
    const sprite = cursorSpriteRef.current;
    if (sprite) {
      sprite.style.transform = `translate3d(${clientX - 22}px, ${clientY - 22}px, 0)`;
    }
    const tip = tooltipRef.current;
    if (tip) {
      const vw = window.innerWidth || 1240;
      const vh = window.innerHeight || 780;
      const tipW = tip.offsetWidth || 220;
      const tipH = tip.offsetHeight || 58;
      const x = Math.min(vw - tipW - 12, Math.max(8, clientX + 16));
      const y = Math.min(vh - tipH - 12, Math.max(8, clientY + 16));
      tip.style.transform = `translate3d(${x}px, ${y}px, 0)`;
    }
  }, []);

  const cancelGrab = useCallback(() => {
    candidateRef.current = null;
    setGrabbedState(null);
    setActiveDropZone(null);
  }, []);

  const handleSlotPointerDown = useCallback(
    (
      e: React.PointerEvent<HTMLButtonElement>,
      item: InstanceContentItemDto_Serialize,
      effectiveEnabled: boolean,
      disabledAction: boolean,
    ) => {
      if (e.button !== 0 || disabledAction) return;
      positionFloatingDom(e.clientX, e.clientY);

      // Authentic Minecraft Chest Muscle Memory: Shift + Left-Click transfers compartment instantly!
      if (e.shiftKey) {
        e.preventDefault();
        callbacksRef.current.onToggleItem(item);
        callbacksRef.current.onRummageFeedback();
        return;
      }

      candidateRef.current = {
        item,
        effectiveEnabled,
        startX: e.clientX,
        startY: e.clientY,
      };
    },
    [positionFloatingDom],
  );

  const handleSlotContextMenu = useCallback(
    (
      e: React.MouseEvent<HTMLButtonElement>,
      item: InstanceContentItemDto_Serialize,
      disabledAction: boolean,
    ) => {
      e.preventDefault();
      if (grabbedRef.current) {
        cancelGrab();
        return;
      }
      if (disabledAction) return;
      // Fast 1-click mouse-only toggle via Right-Click!
      callbacksRef.current.onToggleItem(item);
      callbacksRef.current.onRummageFeedback();
    },
    [cancelGrab],
  );

  useEffect(() => {
    const onPointerMove = (e: PointerEvent) => {
      positionFloatingDom(e.clientX, e.clientY);

      const cand = candidateRef.current;
      if (cand && !grabbedRef.current) {
        const dist = Math.hypot(
          e.clientX - cand.startX,
          e.clientY - cand.startY,
        );
        if (dist >= DRAG_THRESHOLD_PX) {
          setGrabbedState({
            item: cand.item,
            effectiveEnabled: cand.effectiveEnabled,
          });
          setTooltipItem(null);
        }
      }

      if (grabbedRef.current || (cand && Math.hypot(e.clientX - cand.startX, e.clientY - cand.startY) >= DRAG_THRESHOLD_PX)) {
        const hit = document
          .elementFromPoint(e.clientX, e.clientY)
          ?.closest<HTMLElement>("[data-chest-drop-zone]");
        const rawZone = (hit?.dataset.chestDropZone as ChestDropZoneId | undefined) ?? null;
        const validZone =
          rawZone === "anvil-lock" && !callbacksRef.current.allowAnvilLock
            ? null
            : rawZone;
        if (validZone !== activeZoneRef.current) {
          setActiveDropZone(validZone);
        }
      }
    };

    const onPointerUp = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const held = grabbedRef.current;
      const cand = candidateRef.current;
      candidateRef.current = null;

      if (held) {
        const zone = activeZoneRef.current;
        setGrabbedState(null);
        setActiveDropZone(null);

        if (zone === "upper-enable" && !held.effectiveEnabled) {
          callbacksRef.current.onToggleItem(held.item);
          callbacksRef.current.onRummageFeedback();
        } else if (zone === "lower-disable" && held.effectiveEnabled) {
          callbacksRef.current.onToggleItem(held.item);
          callbacksRef.current.onRummageFeedback();
        } else if (zone === "anvil-lock" && callbacksRef.current.allowAnvilLock) {
          callbacksRef.current.onToggleLock(held.item);
          callbacksRef.current.onRummageFeedback();
        } else if (zone === "lava-destroy") {
          callbacksRef.current.onStageLavaDestroy(held.item);
          callbacksRef.current.onRummageFeedback();
        }
        return;
      }

      if (cand) {
        callbacksRef.current.onSelectPin(cand.item.relativePath);
      }
    };

    const onPointerCancel = () => {
      cancelGrab();
    };

    window.addEventListener("pointermove", onPointerMove, { passive: true });
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerCancel);
    window.addEventListener("blur", onPointerCancel);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerCancel);
      window.removeEventListener("blur", onPointerCancel);
    };
  }, [cancelGrab, positionFloatingDom]);

  return {
    grabbedItem: grabbedState?.item ?? null,
    grabbedEffectiveEnabled: grabbedState?.effectiveEnabled ?? true,
    activeDropZone,
    tooltipItem,
    setTooltipItem,
    cursorSpriteRef,
    tooltipRef,
    positionFloatingDom,
    handleSlotPointerDown,
    handleSlotContextMenu,
    cancelGrab,
  };
}
