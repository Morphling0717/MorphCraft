import { useCallback, useEffect, useRef, useState } from "react";

import type { PlatformProjectSummaryDto_Serialize } from "../../bindings";

const DRAG_THRESHOLD_PX = 6;

interface UseEnchantingPointerGrabParams {
  enabled: boolean;
  onSelectProject: (project: PlatformProjectSummaryDto_Serialize) => void;
  onDropIntoTray: (project: PlatformProjectSummaryDto_Serialize) => void;
}

export function useEnchantingPointerGrab({
  enabled,
  onSelectProject,
  onDropIntoTray,
}: UseEnchantingPointerGrabParams) {
  const [grabbedProject, setGrabbedProject] =
    useState<PlatformProjectSummaryDto_Serialize | null>(null);
  const [overDropZone, setOverDropZone] = useState(false);

  const cursorSpriteRef = useRef<HTMLDivElement | null>(null);
  const dragSessionRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    dragging: boolean;
    project: PlatformProjectSummaryDto_Serialize;
  } | null>(null);

  const callbacksRef = useRef({ onSelectProject, onDropIntoTray });
  callbacksRef.current = { onSelectProject, onDropIntoTray };

  const positionFloatingDom = useCallback((x: number, y: number) => {
    const el = cursorSpriteRef.current;
    if (el) {
      el.style.transform = `translate3d(${x - 20}px, ${y - 20}px, 0)`;
    }
  }, []);

  const hitTestEnchantDropZone = useCallback(
    (clientX: number, clientY: number): boolean => {
      const hit = document.elementFromPoint(clientX, clientY);
      if (!hit) return false;
      return Boolean(hit.closest("[data-enchant-drop-zone='tray']"));
    },
    [],
  );

  const cancelGrab = useCallback(() => {
    dragSessionRef.current = null;
    setGrabbedProject(null);
    setOverDropZone(false);
  }, []);

  useEffect(() => {
    const onPointerMove = (e: PointerEvent) => {
      const session = dragSessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;

      const dist = Math.hypot(
        e.clientX - session.startX,
        e.clientY - session.startY,
      );
      if (!session.dragging && dist >= DRAG_THRESHOLD_PX) {
        session.dragging = true;
        setGrabbedProject(session.project);
      }
      if (session.dragging) {
        positionFloatingDom(e.clientX, e.clientY);
        setOverDropZone(hitTestEnchantDropZone(e.clientX, e.clientY));
      }
    };

    const onPointerUp = (e: PointerEvent) => {
      const session = dragSessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;
      dragSessionRef.current = null;

      if (!session.dragging) {
        setGrabbedProject(null);
        setOverDropZone(false);
        callbacksRef.current.onSelectProject(session.project);
        return;
      }

      const droppedInTray = hitTestEnchantDropZone(e.clientX, e.clientY);
      setGrabbedProject(null);
      setOverDropZone(false);

      if (droppedInTray) {
        callbacksRef.current.onDropIntoTray(session.project);
      } else {
        callbacksRef.current.onSelectProject(session.project);
      }
    };

    const onPointerCancel = (e: PointerEvent) => {
      const session = dragSessionRef.current;
      if (!session || e.pointerId !== session.pointerId) return;
      dragSessionRef.current = null;
      setGrabbedProject(null);
      setOverDropZone(false);
    };

    window.addEventListener("pointermove", onPointerMove, { passive: true });
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerCancel);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerCancel);
    };
  }, [hitTestEnchantDropZone, positionFloatingDom]);

  const handleRowPointerDown = useCallback(
    (
      e: React.PointerEvent<HTMLElement>,
      project: PlatformProjectSummaryDto_Serialize,
    ) => {
      if (e.button !== 0) return;
      // Don't hijack clicks on inner action buttons (`+`, `百科`)
      if (
        e.target instanceof HTMLElement &&
        e.target.closest("[data-no-row-grab='true']")
      ) {
        return;
      }
      if (!enabled) {
        callbacksRef.current.onSelectProject(project);
        return;
      }
      positionFloatingDom(e.clientX, e.clientY);
      dragSessionRef.current = {
        pointerId: e.pointerId,
        startX: e.clientX,
        startY: e.clientY,
        dragging: false,
        project,
      };
    },
    [enabled, positionFloatingDom],
  );

  return {
    grabbedProject,
    overDropZone,
    cursorSpriteRef,
    cancelGrab,
    handleRowPointerDown,
  };
}
