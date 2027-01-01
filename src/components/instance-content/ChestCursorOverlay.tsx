import type { RefObject } from "react";

import type {
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import {
  type ChestDropZoneId,
  computePixelTomeBadge,
  formatModVersionBadge,
  resolveChestItemIconSrc,
  resolveEffectiveItemState,
} from "./chestTypes";

interface ChestCursorOverlayProps {
  cursorSpriteRef: RefObject<HTMLDivElement | null>;
  tooltipRef: RefObject<HTMLDivElement | null>;
  grabbedItem: InstanceContentItemDto_Serialize | null;
  grabbedEffectiveEnabled: boolean;
  activeDropZone: ChestDropZoneId | null;
  tooltipItem: InstanceContentItemDto_Serialize | null;
  pendingByPath: ReadonlyMap<string, PendingMutationDto[]>;
}

function resolveDropActionHint(
  zone: ChestDropZoneId | null,
  effectiveEnabled: boolean,
  versionLocked: boolean,
): { text: string; tone: string } | null {
  switch (zone) {
    case "upper-enable":
      return effectiveEnabled
        ? null
        : { text: "启用", tone: "text-emerald-300 border-emerald-400" };
    case "lower-disable":
      return effectiveEnabled
        ? { text: "禁用", tone: "text-amber-300 border-amber-400" }
        : null;
    case "anvil-lock":
      return {
        text: versionLocked ? "取消锁定" : "锁定版本",
        tone: "text-amber-200 border-amber-400",
      };
    case "lava-destroy":
      return {
        text: "删除",
        tone: "text-rose-200 border-rose-500",
      };
    default:
      return null;
  }
}

export function ChestCursorOverlay({
  cursorSpriteRef,
  tooltipRef,
  grabbedItem,
  grabbedEffectiveEnabled,
  activeDropZone,
  tooltipItem,
  pendingByPath,
}: ChestCursorOverlayProps) {
  const fallbackItemIcons = useCampStore((s) => s.fallbackItemIcons);
  const heldIconSrc = grabbedItem
    ? resolveChestItemIconSrc(grabbedItem, fallbackItemIcons)
    : null;
  const heldBadge =
    grabbedItem && !heldIconSrc ? computePixelTomeBadge(grabbedItem) : null;
  const dropHint = grabbedItem
    ? resolveDropActionHint(
        activeDropZone,
        grabbedEffectiveEnabled,
        grabbedItem.versionLocked,
      )
    : null;

  const tipState = tooltipItem
    ? resolveEffectiveItemState(tooltipItem, pendingByPath)
    : null;

  return (
    <>
      {/* Held-in-Hand Cursor Item Sprite (Pure Minecraft Inventory Feel!) */}
      <div
        ref={cursorSpriteRef}
        className={`pointer-events-none fixed top-0 left-0 z-[95] transition-opacity duration-75 ${
          grabbedItem ? "opacity-100" : "opacity-0"
        }`}
        style={{ willChange: "transform" }}
      >
        {grabbedItem && (
          <div className="flex flex-col items-center">
            <div className="mc-chest-slot !h-11 !w-11 p-1 shadow-[0_8px_18px_rgba(0,0,0,0.55)]">
              {heldIconSrc ? (
                <img
                  src={heldIconSrc}
                  alt=""
                  className="mc-pixelated h-full w-full object-contain"
                />
              ) : (
                heldBadge && (
                  <span
                    className="flex h-full w-full items-center justify-center border font-mono text-xs font-black"
                    style={{
                      backgroundColor: heldBadge.bg,
                      borderColor: heldBadge.border,
                      color: heldBadge.fg,
                    }}
                  >
                    {heldBadge.glyph}
                  </span>
                )
              )}
            </div>
            {dropHint && (
              <div
                className={`mt-1.5 border-2 bg-[#100010]/95 px-2 py-0.5 text-[11px] font-black whitespace-nowrap shadow-lg ${dropHint.tone}`}
              >
                {dropHint.text}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Authentic Minecraft #100010 Obsidian-Purple Double-Border Floating Tooltip */}
      <div
        ref={tooltipRef}
        className={`mc-enchanted-tooltip pointer-events-none fixed top-0 left-0 z-[90] max-w-[300px] px-2.5 py-1.5 transition-opacity duration-75 ${
          tooltipItem && !grabbedItem ? "opacity-100" : "opacity-0"
        }`}
        style={{ willChange: "transform" }}
      >
        {tooltipItem && tipState && (
          <div className="space-y-0.5">
            <div className="truncate text-xs font-black text-[#fcfcfc]">
              {tooltipItem.displayName}
            </div>
            <div className="flex flex-wrap items-center gap-1.5 font-mono text-[10px]">
              {tooltipItem.modVersion && (
                <span className="text-[#55ffff]">
                  {formatModVersionBadge(tooltipItem.modVersion)}
                </span>
              )}
              {tooltipItem.loaderFlags[0] && (
                <span className="text-[#aaaaaa]">
                  {formatLoaderLabel(tooltipItem.loaderFlags[0])}
                </span>
              )}
              <span
                className={
                  tooltipItem.origin === "user"
                    ? "text-[#55ff55]"
                    : "text-[#aa88ff]"
                }
              >
                {tooltipItem.origin === "user" ? "自装" : "随包"}
              </span>
              {tooltipItem.versionLocked && (
                <span className="text-[#ffaa00]">已锁定</span>
              )}
              {tipState.pendingRemove ? (
                <span className="text-[#ff5555]">退出后移除</span>
              ) : tipState.pendingToggle ? (
                <span className="text-[#ffaa00]">
                  {tipState.effectiveEnabled ? "退出后启用" : "退出后禁用"}
                </span>
              ) : (
                <span
                  className={
                    tipState.effectiveEnabled
                      ? "text-[#55ff55]"
                      : "text-[#777777]"
                  }
                >
                  {tipState.effectiveEnabled ? "已启用" : "已禁用"}
                </span>
              )}
            </div>
          </div>
        )}
      </div>
    </>
  );
}
