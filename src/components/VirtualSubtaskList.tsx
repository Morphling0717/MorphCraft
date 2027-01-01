import { useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

import type { SubtaskSnapshot } from "../bindings";
import { formatBytes } from "../utils/formatters";

interface Props {
  subtasks: SubtaskSnapshot[];
}

function formatSubtaskStatus(status: string): string {
  switch (status) {
    case "completed":
      return "完成";
    case "running":
      return "下载中";
    case "paused":
      return "暂停";
    case "canceling":
      return "取消中";
    case "failed":
      return "失败";
    case "canceled":
      return "取消";
    default:
      return "等待";
  }
}

export function VirtualSubtaskList({ subtasks }: Props) {
  const parentRef = useRef<HTMLDivElement | null>(null);

  const virtualizer = useVirtualizer({
    count: subtasks.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 30,
    overscan: 10,
  });

  if (subtasks.length === 0) {
    return null;
  }

  return (
    <div className="mc-slab-inset mt-2 overflow-hidden">
      <div className="flex items-center justify-between border-b-2 border-[#555555] bg-[#c6c6c6] px-2.5 py-1.5 text-[11px] font-extrabold text-[#262626]">
        <span>任务详情</span>
        <span className="font-mono">共 {subtasks.length} 项</span>
      </div>
      <div
        ref={parentRef}
        className="mc-chest-scrollbar h-56 overflow-y-auto bg-[#b4b4b4]"
      >
        <div
          style={{
            height: `${virtualizer.getTotalSize()}px`,
            width: "100%",
            position: "relative",
          }}
        >
          {virtualizer.getVirtualItems().map((vRow) => {
            const sub = subtasks[vRow.index];
            if (!sub) return null;
            const pct =
              sub.totalBytes > 0
                ? Math.min(100, (sub.completedBytes / sub.totalBytes) * 100)
                : 0;
            const badgeClass =
              sub.status === "completed"
                ? "text-[#1d4d13]"
                : sub.status === "running"
                  ? "text-[#1d4e89]"
                  : sub.status === "paused" || sub.status === "canceling"
                    ? "text-[#784f0d]"
                    : sub.status === "failed" || sub.status === "canceled"
                      ? "text-[#8f1d1d]"
                      : "text-[#555555]";
            const fillOverride =
              sub.status === "failed" || sub.status === "canceled"
                ? "#b03a3a"
                : sub.status === "paused" || sub.status === "canceling"
                  ? "#d99b26"
                  : undefined;

            return (
              <div
                key={sub.id}
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  height: `${vRow.size}px`,
                  transform: `translateY(${vRow.start}px)`,
                }}
                className="flex items-center justify-between gap-2 border-b border-[#9a9a9a] px-2.5 font-mono text-[11px] font-bold"
              >
                <span className="w-10 shrink-0 text-[#555555]">#{sub.id}</span>
                <span className="min-w-0 flex-1 truncate text-[#1f1f1f]">
                  {sub.label}
                </span>
                <span className={`w-14 shrink-0 text-right ${badgeClass}`}>
                  {formatSubtaskStatus(sub.status)}
                </span>
                <span className="w-32 shrink-0 text-right text-[#404040]">
                  {formatBytes(sub.completedBytes)} /{" "}
                  {formatBytes(sub.totalBytes)}
                </span>
                <div className="mc-xp-bar !h-2 w-16 shrink-0">
                  <div
                    className="mc-xp-bar-fill"
                    style={{
                      width: `${pct.toFixed(0)}%`,
                      ...(fillOverride ? { background: fillOverride } : {}),
                    }}
                  />
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
