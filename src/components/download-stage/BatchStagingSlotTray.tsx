import { Loader2, X } from "lucide-react";

import type { ResourceKind } from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { RemoteIcon } from "../RemoteIcon";
import {
  fallbackSpriteForResourceKind,
  type QueuedEnchantItem,
} from "./downloadTypes";

const MIN_VISIBLE_SLOTS = 7;

interface BatchStagingSlotTrayProps {
  kind: Exclude<ResourceKind, "modpack">;
  queue: readonly QueuedEnchantItem[];
  selectedKey: string | null;
  overDropZone: boolean;
  batchInstalling: boolean;
  batchProgressPct: number | null;
  batchStatusText: string | null;
  hasTargetInstance: boolean;
  onFocusQueuedItem: (item: QueuedEnchantItem) => void;
  onRemoveQueuedKey: (key: string) => void;
  onClearQueue: () => void;
  onInstallAllQueued: () => void;
}

export function BatchStagingSlotTray({
  kind,
  queue,
  selectedKey,
  overDropZone,
  batchInstalling,
  batchProgressPct,
  batchStatusText,
  hasTargetInstance,
  onFocusQueuedItem,
  onRemoveQueuedKey,
  onClearQueue,
  onInstallAllQueued,
}: BatchStagingSlotTrayProps) {
  const slotCount = Math.max(MIN_VISIBLE_SLOTS, queue.length);
  const fallbackSprite = fallbackSpriteForResourceKind(kind);

  return (
    <div
      data-enchant-drop-zone="tray"
      className={`mc-chest-well mc-enchant-dropzone shrink-0 space-y-2 p-2 ${
        overDropZone ? "is-drop-active" : ""
      }`}
    >
      <div className="flex items-center justify-between text-[11px] font-extrabold text-[#262626]">
        <span className="inline-flex items-center gap-1.5">
          <McSpriteIcon name="lapis_lazuli" size={14} />
          <span>待装槽 ({queue.length})</span>
        </span>

        {queue.length > 0 && !batchInstalling ? (
          <button
            type="button"
            onClick={onClearQueue}
            className="text-[10px] font-bold text-[#555555] hover:text-[#9e2626]"
          >
            清空
          </button>
        ) : (
          <span className="text-[10px] font-bold text-[#555555]">
            点 + 或拖入添加
          </span>
        )}
      </div>

      {/* Horizontal Vanilla #8B8B8B Inventory Slots */}
      <div className="mc-chest-scrollbar flex flex-wrap items-center gap-0.5 max-h-[82px] overflow-y-auto">
        {Array.from({ length: slotCount }, (_, idx) => {
          const item = queue[idx] ?? null;
          if (!item) {
            return (
              <div
                key={`empty-tray-${idx}`}
                className="mc-staging-slot"
                aria-hidden="true"
              />
            );
          }

          const focused = selectedKey === item.key;
          const label = item.project.zhTitle ?? item.project.title;
          const titleTip = item.pinnedVersionLabel
            ? `${label} (${item.pinnedVersionLabel}) · 右键移出`
            : `${label} (自动兼容版) · 右键移出`;

          return (
            <div key={item.key} className="group relative">
              <button
                type="button"
                title={titleTip}
                aria-label={label}
                disabled={batchInstalling}
                onClick={() => onFocusQueuedItem(item)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  if (!batchInstalling) onRemoveQueuedKey(item.key);
                }}
                className={`mc-staging-slot is-filled ${
                  focused ? "is-focused" : ""
                }`}
              >
                <RemoteIcon
                  src={item.project.iconUrl}
                  mediaKey={item.project.cachedIconMediaKey}
                  alt={item.project.title}
                  fallbackSprite={fallbackSprite}
                  loading="eager"
                  className="mc-slot-visual h-full w-full object-cover"
                  fallbackClassName="mc-slot-visual flex h-full w-full items-center justify-center"
                />
              </button>

              {!batchInstalling && (
                <button
                  type="button"
                  onClick={() => onRemoveQueuedKey(item.key)}
                  aria-label={`移出 ${label}`}
                  className="absolute -top-1 -right-1 z-10 hidden h-3.5 w-3.5 items-center justify-center border border-black bg-[#b03a3a] text-white group-hover:flex"
                >
                  <X className="h-2.5 w-2.5" />
                </button>
              )}
            </div>
          );
        })}
      </div>

      {batchInstalling && (
        <div className="space-y-1">
          <div className="flex items-center justify-between text-[10px] font-extrabold text-[#2a641c]">
            <span className="truncate">
              {batchStatusText ?? "正在合并前置并批量安装..."}
            </span>
            {batchProgressPct !== null && (
              <span className="shrink-0 font-mono">
                {Math.round(batchProgressPct)}%
              </span>
            )}
          </div>
          <div className="mc-xp-bar">
            <div
              className="mc-xp-bar-fill"
              style={{ width: `${Math.max(8, batchProgressPct ?? 18)}%` }}
            />
          </div>
        </div>
      )}

      {!batchInstalling && batchStatusText && (
        <div className="truncate text-[10px] font-extrabold text-[#2a641c]">
          {batchStatusText}
        </div>
      )}

      {queue.length > 0 && (
        <button
          type="button"
          disabled={batchInstalling || !hasTargetInstance}
          onClick={onInstallAllQueued}
          className="mc-chest-btn mc-chest-btn-primary flex w-full items-center justify-center gap-1.5 py-1.5 text-xs font-black"
        >
          {batchInstalling && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
          <span>
            {batchInstalling
              ? "正在批量安装..."
              : `全部安装 (${queue.length})`}
          </span>
        </button>
      )}
    </div>
  );
}
