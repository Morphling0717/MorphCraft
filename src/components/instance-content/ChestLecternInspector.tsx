import {
  Copy,
  Link2,
  Lock,
  Pin,
  Power,
  RotateCcw,
  Unlock,
} from "lucide-react";

import type {
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { useUiStore } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  type ChestDropZoneId,
  classMajorToJava,
  computePixelTomeBadge,
  formatModVersionBadge,
  resolveChestItemIconSrc,
  resolveEffectiveItemState,
} from "./chestTypes";

interface ChestLecternInspectorProps {
  domainLabel: string;
  allowAnvilLock: boolean;
  inspectedItem: InstanceContentItemDto_Serialize | null;
  isPinned: boolean;
  onClearPin: () => void;
  pendingByPath: ReadonlyMap<string, PendingMutationDto[]>;
  busyKey: string | null;
  activeDropZone: ChestDropZoneId | null;
  onToggleItem: (item: InstanceContentItemDto_Serialize) => void;
  onToggleLock: (item: InstanceContentItemDto_Serialize) => void;
  onDecoupleItem: (item: InstanceContentItemDto_Serialize) => void;
  onStageLavaDestroy: (item: InstanceContentItemDto_Serialize) => void;
  onCancelPendingMutation: (mutationId: number) => void;
  onRummageFeedback: () => void;
}

export function ChestLecternInspector({
  domainLabel,
  allowAnvilLock,
  inspectedItem,
  isPinned,
  onClearPin,
  pendingByPath,
  busyKey,
  activeDropZone,
  onToggleItem,
  onToggleLock,
  onDecoupleItem,
  onStageLavaDestroy,
  onCancelPendingMutation,
  onRummageFeedback,
}: ChestLecternInspectorProps) {
  const geekMode = useUiStore((s) => s.geekMode);
  const fallbackItemIcons = useCampStore((s) => s.fallbackItemIcons);

  const state = inspectedItem
    ? resolveEffectiveItemState(inspectedItem, pendingByPath)
    : null;
  const resolvedIconSrc = inspectedItem
    ? resolveChestItemIconSrc(inspectedItem, fallbackItemIcons)
    : null;
  const badge =
    inspectedItem && !resolvedIconSrc
      ? computePixelTomeBadge(inspectedItem)
      : null;
  const javaTag = inspectedItem
    ? classMajorToJava(inspectedItem.maxClassMajor)
    : null;

  const itemBusy =
    inspectedItem !== null &&
    (busyKey === `toggle:${inspectedItem.relativePath}` ||
      busyKey === `del:${inspectedItem.relativePath}` ||
      busyKey === `decouple:${inspectedItem.relativePath}` ||
      busyKey === `lock:${inspectedItem.relativePath}` ||
      Boolean(
        state?.rowPending.some((pm) => busyKey === `cancel-pm:${pm.id}`),
      ));

  return (
    <aside
      className="mc-lectern-desk flex w-[256px] shrink-0 flex-col justify-between gap-2.5 pl-3 lg:w-[292px]"
      aria-label="详情"
    >
      <div className="flex min-h-0 flex-1 flex-col gap-2.5">
        <div className="flex items-center justify-between border-b-2 border-[#555555] pb-1.5 shadow-[0_2px_0_0_#ffffff]">
          <span className="text-xs font-extrabold text-[#404040]">详情</span>
          {isPinned && inspectedItem && (
            <button
              type="button"
              onClick={onClearPin}
              className="mc-chest-chip is-active inline-flex items-center gap-1 px-1.5 py-0.5 text-[10px] font-bold"
            >
              <Pin className="h-2.5 w-2.5" />
              <span>取消固定</span>
            </button>
          )}
        </div>

        {!inspectedItem || !state ? (
          <div className="mc-chest-well flex flex-1 flex-col items-center justify-center p-4 text-center">
            <p className="text-xs font-bold text-[#404040]">
              暂无{domainLabel}
            </p>
          </div>
        ) : (
          <div className="mc-chest-scrollbar flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto pr-1">
            {/* Hero Icon + Name & Status */}
            <div className="mc-chest-well flex items-start gap-2.5 p-2.5">
              <div className="mc-chest-slot !h-12 !w-12 shrink-0 p-1">
                {resolvedIconSrc ? (
                  <img
                    src={resolvedIconSrc}
                    alt=""
                    className="mc-pixelated h-full w-full object-contain"
                  />
                ) : (
                  badge && (
                    <span
                      className="flex h-full w-full items-center justify-center border font-mono text-sm font-black"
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

              <div className="min-w-0 flex-1">
                <div className="line-clamp-2 text-xs leading-snug font-black break-words text-[#1a1a1a]">
                  {inspectedItem.displayName}
                </div>
                <div className="mt-1 flex flex-wrap items-center gap-1 font-mono text-[10px]">
                  {inspectedItem.modVersion && (
                    <span className="border border-[#555555] bg-[#c6c6c6] px-1.5 py-0.5 font-bold text-[#262626]">
                      {formatModVersionBadge(inspectedItem.modVersion)}
                    </span>
                  )}
                  <span
                    className={`border px-1.5 py-0.5 font-bold ${
                      state.effectiveEnabled
                        ? "border-[#2a641c] bg-[#3c8527] text-white"
                        : "border-[#555555] bg-[#767676] text-white"
                    }`}
                  >
                    {state.effectiveEnabled ? "已启用" : "已禁用"}
                  </span>
                </div>
              </div>
            </div>

            {/* Pending Running-Game Mutation Undo Strip */}
            {(state.pendingRemove ||
              state.pendingToggle ||
              state.pendingDecouple) && (
              <div className="border-2 border-[#784f0d] bg-[#e6d5a7] p-2 text-[11px] text-[#4a2e04]">
                <div className="flex items-center justify-between gap-2">
                  <span className="font-bold">
                    {state.pendingRemove
                      ? "退出游戏后删除"
                      : state.pendingToggle
                        ? state.effectiveEnabled
                          ? "退出游戏后启用"
                          : "退出游戏后禁用"
                        : "退出游戏后转为独立文件"}
                  </span>
                  <button
                    type="button"
                    disabled={itemBusy}
                    onClick={() => {
                      const targetPm =
                        state.pendingRemove ??
                        state.pendingToggle ??
                        state.pendingDecouple;
                      if (targetPm) onCancelPendingMutation(targetPm.id);
                    }}
                    className="mc-chest-btn inline-flex items-center gap-1 px-2 py-0.5 text-[10px] font-bold"
                  >
                    <RotateCcw className="h-2.5 w-2.5" />
                    <span>撤销</span>
                  </button>
                </div>
              </div>
            )}

            {/* Metadata Table */}
            <div className="mc-chest-well space-y-1.5 p-2.5 text-[11px]">
              {inspectedItem.modId && (
                <div className="flex items-center justify-between gap-2">
                  <span className="shrink-0 text-[#555555]">模组 ID</span>
                  <span className="truncate font-mono font-bold text-[#1f1f1f]">
                    {inspectedItem.modId}
                  </span>
                </div>
              )}
              {inspectedItem.loaderFlags.length > 0 && (
                <div className="flex items-center justify-between gap-2">
                  <span className="shrink-0 text-[#555555]">加载器</span>
                  <span className="truncate font-bold text-[#1f1f1f]">
                    {inspectedItem.loaderFlags
                      .map((f) => formatLoaderLabel(f))
                      .join(" / ")}
                  </span>
                </div>
              )}
              <div className="flex items-center justify-between gap-2">
                <span className="shrink-0 text-[#555555]">来源</span>
                <span className="font-bold text-[#1f1f1f]">
                  {inspectedItem.origin === "user" ? "手动安装" : "整合包自带"}
                </span>
              </div>
              {allowAnvilLock && (
                <div className="flex items-center justify-between gap-2">
                  <span className="shrink-0 text-[#555555]">版本锁</span>
                  <span
                    className={`font-bold ${
                      inspectedItem.versionLocked
                        ? "text-[#8a5200]"
                        : "text-[#404040]"
                    }`}
                  >
                    {inspectedItem.versionLocked ? "已锁定" : "未锁定"}
                  </span>
                </div>
              )}
              <div className="flex items-center justify-between gap-2">
                <span className="shrink-0 text-[#555555]">文件大小</span>
                <span className="font-mono font-bold text-[#1f1f1f]">
                  {formatBytes(inspectedItem.fileSize)}
                </span>
              </div>
              <div className="border-t border-[#8b8b8b] pt-1.5">
                <div className="text-[10px] text-[#555555]">文件名</div>
                <div className="mt-0.5 break-all font-mono text-[10px] leading-tight text-[#262626]">
                  {inspectedItem.fileName}
                </div>
              </div>

              {geekMode && (
                <div className="space-y-1.5 border-t border-[#8b8b8b] pt-1.5">
                  {javaTag && (
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[#555555]">Java 要求</span>
                      <span className="font-mono font-bold text-[#1f1f1f]">
                        {javaTag}
                      </span>
                    </div>
                  )}
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[#555555]">存储方式</span>
                    <span className="inline-flex items-center gap-1 font-bold text-[#1f1f1f]">
                      {inspectedItem.linkMode === "hardlink" ? (
                        <>
                          <Link2 className="h-3 w-3" />
                          <span>共享缓存</span>
                        </>
                      ) : (
                        <>
                          <Copy className="h-3 w-3" />
                          <span>独立文件</span>
                        </>
                      )}
                    </span>
                  </div>
                  {inspectedItem.linkMode === "hardlink" && (
                    <button
                      type="button"
                      disabled={itemBusy || Boolean(state.pendingDecouple)}
                      onClick={() => onDecoupleItem(inspectedItem)}
                      className="mc-chest-btn w-full py-1 text-[10px] font-bold"
                    >
                      转为独立文件
                    </button>
                  )}
                </div>
              )}
            </div>

            {/* Enable / Disable Primary Action */}
            <button
              type="button"
              disabled={itemBusy || Boolean(state.pendingRemove)}
              onClick={() => {
                onToggleItem(inspectedItem);
                onRummageFeedback();
              }}
              className={`mc-chest-btn flex w-full items-center justify-center gap-1.5 py-2 text-xs font-black ${
                state.effectiveEnabled ? "" : "mc-chest-btn-primary"
              }`}
            >
              <Power className="h-3.5 w-3.5" />
              <span>{state.effectiveEnabled ? "禁用" : "启用"}</span>
            </button>
          </div>
        )}
      </div>

      {/* Bottom Action Buttons (click or drag-and-drop) */}
      <div className="border-t-2 border-[#555555] pt-2.5 shadow-[inset_0_2px_0_0_#ffffff]">
        <div
          className={`grid gap-2 ${
            allowAnvilLock ? "grid-cols-2" : "grid-cols-1"
          }`}
        >
          {allowAnvilLock && (
            <button
              type="button"
              data-chest-drop-zone="anvil-lock"
              disabled={!inspectedItem || itemBusy}
              onClick={() => {
                if (!inspectedItem) return;
                onToggleLock(inspectedItem);
                onRummageFeedback();
              }}
              className={`mc-chest-btn flex h-10 items-center justify-center gap-1.5 px-2 text-xs font-black ${
                inspectedItem?.versionLocked || activeDropZone === "anvil-lock"
                  ? "mc-chest-btn-amber"
                  : ""
              } ${activeDropZone === "anvil-lock" ? "is-drop-over" : ""}`}
            >
              {inspectedItem?.versionLocked ? (
                <Unlock className="h-3.5 w-3.5" />
              ) : (
                <Lock className="h-3.5 w-3.5" />
              )}
              <span>
                {inspectedItem?.versionLocked ? "取消锁定" : "锁定版本"}
              </span>
            </button>
          )}

          <button
            type="button"
            data-chest-drop-zone="lava-destroy"
            disabled={!inspectedItem || itemBusy}
            onClick={() => {
              if (!inspectedItem) return;
              onStageLavaDestroy(inspectedItem);
              onRummageFeedback();
            }}
            className={`mc-chest-btn mc-chest-btn-danger flex h-10 items-center justify-center gap-1.5 px-2 text-xs font-black ${
              activeDropZone === "lava-destroy" ? "is-drop-over" : ""
            }`}
          >
            <McSpriteIcon name="lava_bucket" size={15} />
            <span>删除</span>
          </button>
        </div>
      </div>
    </aside>
  );
}
