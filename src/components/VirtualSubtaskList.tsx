import { useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { SubtaskSnapshot } from "../bindings";

interface Props {
  subtasks: SubtaskSnapshot[];
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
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
    estimateSize: () => 32,
    overscan: 10,
  });

  if (subtasks.length === 0) {
    return null;
  }

  return (
    <div className="mt-4 overflow-hidden rounded-xl border border-slate-800 bg-slate-950/90">
      <div className="flex items-center justify-between border-b border-slate-800 px-3 py-2 text-xs text-slate-400">
        <span>任务详情</span>
        <span className="font-mono">共 {subtasks.length} 项</span>
      </div>
      <div ref={parentRef} className="h-64 overflow-y-auto">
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
              sub.totalBytes > 0 ? Math.min(100, (sub.completedBytes / sub.totalBytes) * 100) : 0;
            const badgeClass =
              sub.status === "completed"
                ? "text-emerald-400"
                : sub.status === "running"
                  ? "text-sky-400"
                  : sub.status === "paused" || sub.status === "canceling"
                    ? "text-amber-300"
                    : sub.status === "failed" || sub.status === "canceled"
                      ? "text-rose-400"
                      : "text-slate-500";
            const barClass =
              sub.status === "failed" || sub.status === "canceled"
                ? "bg-rose-500"
                : sub.status === "paused" || sub.status === "canceling"
                  ? "bg-amber-400"
                  : "bg-emerald-400";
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
                className="flex items-center justify-between gap-3 border-b border-slate-900/80 px-3 font-mono text-xs"
              >
                <span className="w-12 shrink-0 text-slate-500">#{sub.id}</span>
                <span className="min-w-0 flex-1 truncate text-slate-300">{sub.label}</span>
                <span className={`w-20 shrink-0 text-right ${badgeClass}`}>
                  {formatSubtaskStatus(sub.status)}
                </span>
                <span className="w-36 shrink-0 text-right text-slate-400">
                  {formatBytes(sub.completedBytes)} / {formatBytes(sub.totalBytes)}
                </span>
                <div className="h-1.5 w-20 shrink-0 overflow-hidden rounded-full bg-slate-800">
                  <div
                    className={`h-full ${barClass}`}
                    style={{ width: `${pct.toFixed(0)}%` }}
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
