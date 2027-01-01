import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronRight, Loader2, X } from "lucide-react";

import type {
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
} from "../../bindings";
import { normalizeCommandError } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { ChestItemSlot } from "./ChestItemSlot";
import {
  type ChestDropZoneId,
  type ChestOriginFilter,
  resolveEffectiveItemState,
} from "./chestTypes";

const CHEST_COLS = 9;
const GRID_GAP_PX = 0;
const MIN_UPPER_ROWS = 5;

interface DualCompartmentChestGridProps {
  domainLabel: string;
  showModFilters: boolean;
  items: InstanceContentItemDto_Serialize[];
  hiddenLavaPaths: ReadonlySet<string>;
  pendingByPath: ReadonlyMap<string, PendingMutationDto[]>;
  isLoading: boolean;
  isError: boolean;
  errorObj: unknown;
  onRetry: () => void;
  busyKey: string | null;
  pinnedPath: string | null;
  grabbedItem: InstanceContentItemDto_Serialize | null;
  grabbedEffectiveEnabled: boolean;
  activeDropZone: ChestDropZoneId | null;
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

export function DualCompartmentChestGrid({
  domainLabel,
  showModFilters,
  items,
  hiddenLavaPaths,
  pendingByPath,
  isLoading,
  isError,
  errorObj,
  onRetry,
  busyKey,
  pinnedPath,
  grabbedItem,
  grabbedEffectiveEnabled,
  activeDropZone,
  onInspectHover,
  onLeaveTooltip,
  onSlotPointerDown,
  onSlotContextMenu,
}: DualCompartmentChestGridProps) {
  const [search, setSearch] = useState("");
  const [originFilter, setOriginFilter] = useState<ChestOriginFilter>("all");
  const [dormantOpen, setDormantOpen] = useState(true);
  const [rowHeightPx, setRowHeightPx] = useState(54);

  const upperScrollRef = useRef<HTMLDivElement | null>(null);
  const upperMeasureRef = useRef<HTMLDivElement | null>(null);

  const visibleItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    return items.filter((it) => {
      if (hiddenLavaPaths.has(it.relativePath)) return false;
      if (showModFilters) {
        if (originFilter === "user" && it.origin !== "user") return false;
        if (originFilter === "modpack" && it.origin !== "modpack") return false;
        if (originFilter === "locked" && !it.versionLocked) return false;
      }
      if (!q) return true;
      return (
        it.displayName.toLowerCase().includes(q) ||
        it.fileName.toLowerCase().includes(q) ||
        (it.modId?.toLowerCase().includes(q) ?? false) ||
        it.loaderFlags.some((f) => f.toLowerCase().includes(q))
      );
    });
  }, [hiddenLavaPaths, items, originFilter, search, showModFilters]);

  const { enabledItems, disabledItems } = useMemo(() => {
    const enabled: InstanceContentItemDto_Serialize[] = [];
    const disabled: InstanceContentItemDto_Serialize[] = [];
    for (const it of visibleItems) {
      const state = resolveEffectiveItemState(it, pendingByPath);
      if (state.effectiveEnabled) enabled.push(it);
      else disabled.push(it);
    }
    return { enabledItems: enabled, disabledItems: disabled };
  }, [pendingByPath, visibleItems]);

  const upperRowCount = Math.max(
    MIN_UPPER_ROWS,
    Math.ceil(enabledItems.length / CHEST_COLS),
  );
  const lowerRowCount = Math.max(
    1,
    Math.ceil(disabledItems.length / CHEST_COLS),
  );

  // Measure exact 1:1 square slot height from the 9-column container width
  useEffect(() => {
    const target = upperMeasureRef.current;
    if (!target) return;

    const updateSize = () => {
      const w = target.clientWidth;
      if (w > 80) {
        const slotSize = (w - (CHEST_COLS - 1) * GRID_GAP_PX) / CHEST_COLS;
        setRowHeightPx(Math.max(38, Math.round(slotSize + GRID_GAP_PX)));
      }
    };

    updateSize();
    const ro = new ResizeObserver(updateSize);
    ro.observe(target);
    return () => ro.disconnect();
  }, [isLoading, isError]);

  const upperVirtualizer = useVirtualizer({
    count: upperRowCount,
    getScrollElement: () => upperScrollRef.current,
    estimateSize: () => rowHeightPx,
    overscan: 4,
  });

  useEffect(() => {
    upperVirtualizer.measure();
  }, [rowHeightPx, upperVirtualizer]);

  useEffect(() => {
    upperVirtualizer.scrollToOffset(0);
  }, [search, originFilter, upperVirtualizer]);

  const upperDropHighlight =
    activeDropZone === "upper-enable" &&
    Boolean(grabbedItem) &&
    !grabbedEffectiveEnabled;
  const lowerDropHighlight =
    activeDropZone === "lower-disable" &&
    Boolean(grabbedItem) &&
    grabbedEffectiveEnabled;

  if (isError) {
    return (
      <div className="mc-chest-well flex flex-1 flex-col items-center justify-center p-8 text-center text-xs text-[#7f1d1d]">
        <p className="font-bold">
          读取失败：{normalizeCommandError(errorObj).message}
        </p>
        <button
          type="button"
          onClick={onRetry}
          className="mc-chest-btn mt-3 px-4 py-1.5 text-xs font-extrabold"
        >
          重试
        </button>
      </div>
    );
  }

  if (isLoading) {
    return (
      <div className="mc-chest-well flex flex-1 flex-col items-center justify-center p-8 text-xs text-[#404040]">
        <Loader2 className="h-6 w-6 animate-spin text-[#404040]" />
        <p className="mt-2 font-bold">加载中...</p>
      </div>
    );
  }

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
      {/* Search & Origin Filter Strip */}
      <div className="flex flex-wrap items-center gap-2">
        <div className="mc-chest-input flex min-w-[180px] flex-1 items-center gap-2 px-2.5 py-1.5">
          <McSpriteIcon name="spyglass" size={14} />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={`搜索${domainLabel}...`}
            className="w-full bg-transparent text-xs font-bold text-white outline-none placeholder:text-[#9a9a9a]"
          />
          {search && (
            <button
              type="button"
              onClick={() => setSearch("")}
              className="text-[#a0a0a0] hover:text-white"
              aria-label="清空"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        {showModFilters && (
          <div className="flex items-center gap-1">
            {(
              [
                ["all", "全部"],
                ["user", "自装"],
                ["modpack", "随包"],
                ["locked", "已锁定"],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                onClick={() => setOriginFilter(key)}
                className={`mc-chest-chip px-2.5 py-1 text-[11px] font-extrabold ${
                  originFilter === key ? "is-active" : ""
                }`}
              >
                {label}
              </button>
            ))}
          </div>
        )}
      </div>

      {/* UPPER SECTION: Enabled Slots (9 Columns x N Virtualized Rows) */}
      <div
        data-chest-drop-zone="upper-enable"
        className={`mc-chest-compartment flex min-h-[168px] flex-1 flex-col overflow-hidden ${
          upperDropHighlight ? "is-drop-over" : ""
        }`}
      >
        <div className="flex items-center justify-between px-0.5 pb-1 text-xs">
          <span className="font-extrabold text-[#404040]">
            已启用 ({enabledItems.length})
          </span>
        </div>

        <div
          ref={upperScrollRef}
          className="mc-chest-scrollbar min-h-0 flex-1 overflow-y-auto pr-1"
        >
          <div
            ref={upperMeasureRef}
            style={{
              height: `${upperVirtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {upperVirtualizer.getVirtualItems().map((vRow) => {
              const baseIdx = vRow.index * CHEST_COLS;
              return (
                <div
                  key={vRow.index}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    transform: `translateY(${vRow.start}px)`,
                  }}
                  className="grid grid-cols-9 gap-0"
                >
                  {Array.from({ length: CHEST_COLS }, (_, col) => {
                    const slotItem = enabledItems[baseIdx + col] ?? null;
                    return (
                      <ChestItemSlot
                        key={
                          slotItem
                            ? slotItem.relativePath
                            : `empty-up-${vRow.index}-${col}`
                        }
                        item={slotItem}
                        dormantCompartment={false}
                        isPinned={
                          Boolean(slotItem) &&
                          slotItem?.relativePath === pinnedPath
                        }
                        isGrabSource={
                          Boolean(slotItem) &&
                          slotItem?.relativePath === grabbedItem?.relativePath
                        }
                        pendingByPath={pendingByPath}
                        busyKey={busyKey}
                        onInspectHover={onInspectHover}
                        onLeaveTooltip={onLeaveTooltip}
                        onSlotPointerDown={onSlotPointerDown}
                        onSlotContextMenu={onSlotContextMenu}
                      />
                    );
                  })}
                </div>
              );
            })}
          </div>
        </div>
      </div>

      {/* COLLAPSIBLE LOWER SECTION: Disabled Slots */}
      <div
        data-chest-drop-zone="lower-disable"
        className="flex shrink-0 flex-col pt-0.5"
      >
        <button
          type="button"
          onClick={() => setDormantOpen((v) => !v)}
          className={`mc-chest-divider-bar flex w-full items-center justify-between px-2.5 py-1 text-left text-xs font-extrabold ${
            lowerDropHighlight ? "is-drop-over" : ""
          }`}
        >
          <span className="flex items-center gap-1.5">
            {dormantOpen ? (
              <ChevronDown className="h-3.5 w-3.5 text-[#404040]" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5 text-[#404040]" />
            )}
            <span>已禁用 ({disabledItems.length})</span>
          </span>
        </button>

        {dormantOpen && (
          <div
            className={`mc-chest-compartment mc-chest-scrollbar mt-1 max-h-[126px] overflow-y-auto pr-1 ${
              lowerDropHighlight ? "is-drop-over" : ""
            }`}
          >
            <div>
              {Array.from({ length: lowerRowCount }, (_, rIdx) => {
                const baseIdx = rIdx * CHEST_COLS;
                return (
                  <div key={rIdx} className="grid grid-cols-9 gap-0">
                    {Array.from({ length: CHEST_COLS }, (_, col) => {
                      const slotItem = disabledItems[baseIdx + col] ?? null;
                      return (
                        <ChestItemSlot
                          key={
                            slotItem
                              ? slotItem.relativePath
                              : `empty-low-${rIdx}-${col}`
                          }
                          item={slotItem}
                          dormantCompartment={true}
                          isPinned={
                            Boolean(slotItem) &&
                            slotItem?.relativePath === pinnedPath
                          }
                          isGrabSource={
                            Boolean(slotItem) &&
                            slotItem?.relativePath === grabbedItem?.relativePath
                          }
                          pendingByPath={pendingByPath}
                          busyKey={busyKey}
                          onInspectHover={onInspectHover}
                          onLeaveTooltip={onLeaveTooltip}
                          onSlotPointerDown={onSlotPointerDown}
                          onSlotContextMenu={onSlotContextMenu}
                        />
                      );
                    })}
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
