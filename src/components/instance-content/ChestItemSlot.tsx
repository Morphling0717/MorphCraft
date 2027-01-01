import { Lock } from "lucide-react";

import type {
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import {
  computePixelTomeBadge,
  resolveChestItemIconSrc,
  resolveEffectiveItemState,
} from "./chestTypes";

interface ChestItemSlotProps {
  item: InstanceContentItemDto_Serialize | null;
  dormantCompartment: boolean;
  isPinned: boolean;
  isGrabSource: boolean;
  pendingByPath: ReadonlyMap<string, PendingMutationDto[]>;
  busyKey: string | null;
  onInspectHover: (
    item: InstanceContentItemDto_Serialize,
    clientX: number,
    clientY: number,
  ) => void;
  onLeaveTooltip: () => void;
  onSlotPointerDown: (
    e: React.PointerEvent<HTMLButtonElement>,
    item: InstanceContentItemDto_Serialize,
    effectiveEnabled: boolean,
    disabledAction: boolean,
  ) => void;
  onSlotContextMenu: (
    e: React.MouseEvent<HTMLButtonElement>,
    item: InstanceContentItemDto_Serialize,
    disabledAction: boolean,
  ) => void;
}

export function ChestItemSlot({
  item,
  dormantCompartment,
  isPinned,
  isGrabSource,
  pendingByPath,
  busyKey,
  onInspectHover,
  onLeaveTooltip,
  onSlotPointerDown,
  onSlotContextMenu,
}: ChestItemSlotProps) {
  const fallbackItemIcons = useCampStore((s) => s.fallbackItemIcons);

  if (!item) {
    return <div className="mc-chest-slot is-empty" aria-hidden="true" />;
  }

  const state = resolveEffectiveItemState(item, pendingByPath);
  const resolvedIconSrc = resolveChestItemIconSrc(item, fallbackItemIcons);
  const badge = resolvedIconSrc ? null : computePixelTomeBadge(item);
  const isBusy =
    busyKey === `toggle:${item.relativePath}` ||
    busyKey === `del:${item.relativePath}` ||
    busyKey === `decouple:${item.relativePath}` ||
    busyKey === `lock:${item.relativePath}` ||
    state.rowPending.some((pm) => busyKey === `cancel-pm:${pm.id}`);

  const pendingLedColor = state.pendingRemove
    ? "bg-rose-500 animate-pulse"
    : state.pendingToggle || state.pendingDecouple
      ? "bg-amber-400 animate-pulse"
      : null;

  return (
    <button
      type="button"
      aria-label={item.displayName}
      onPointerEnter={(e) => onInspectHover(item, e.clientX, e.clientY)}
      onPointerLeave={onLeaveTooltip}
      onPointerDown={(e) =>
        onSlotPointerDown(
          e,
          item,
          state.effectiveEnabled,
          isBusy || Boolean(state.pendingRemove),
        )
      }
      onContextMenu={(e) =>
        onSlotContextMenu(e, item, isBusy || Boolean(state.pendingRemove))
      }
      className={`mc-chest-slot is-filled ${
        dormantCompartment ? "is-dormant" : ""
      } ${isPinned ? "is-pinned" : ""} ${
        isGrabSource ? "is-grab-source" : ""
      } ${isBusy ? "opacity-55" : ""}`}
    >
      {/* Pure Centered Pixel Item Icon (Zero Text Clutter!) */}
      <div className="mc-slot-visual flex h-[74%] w-[74%] items-center justify-center">
        {resolvedIconSrc ? (
          <img
            src={resolvedIconSrc}
            alt=""
            draggable={false}
            className="mc-pixelated h-full w-full object-contain"
          />
        ) : (
          badge && (
            <span
              className="flex h-full w-full items-center justify-center border font-mono text-[11px] font-black tracking-tighter"
              style={{
                backgroundColor: badge.bg,
                borderColor: badge.border,
                color: badge.fg,
              }}
            >
              {badge.glyph}
            </span>
          )
        )}
      </div>

      {/* Top-Left Corner Pip: Player-Added ("自装") Indicator */}
      {item.origin === "user" && (
        <span className="pointer-events-none absolute top-1 left-1 z-10 h-1.5 w-1.5 border border-black bg-[#38bdf8]" />
      )}

      {/* Top-Right Corner Rivet: Version Lock */}
      {item.versionLocked && (
        <span className="pointer-events-none absolute top-1 right-1 z-10 bg-black/75 p-0.5 text-amber-300">
          <Lock className="h-2.5 w-2.5" />
        </span>
      )}

      {/* Bottom-Right Corner Indicator: Shown ONLY when a pending running-game mutation exists */}
      {pendingLedColor && (
        <span
          className={`pointer-events-none absolute right-1 bottom-1 z-10 h-2 w-2 border border-black ${pendingLedColor}`}
        />
      )}
    </button>
  );
}
