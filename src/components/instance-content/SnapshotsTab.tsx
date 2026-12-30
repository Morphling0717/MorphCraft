import {
  AlertTriangle,
  Archive,
  Clock,
  History,
  Layers,
  Loader2,
  Plus,
  RotateCcw,
  Trash2,
} from "lucide-react";

import type { InstanceSnapshotDto } from "../../bindings";
import { formatBytes, formatDateTime } from "../../utils/formatters";

interface Props {
  snapshots: InstanceSnapshotDto[] | undefined;
  snapshotLabel: string;
  onChangeSnapshotLabel: (v: string) => void;
  onCreateSnapshot: () => void;
  confirmRollbackSnap: InstanceSnapshotDto | null;
  onRequestRollback: (snap: InstanceSnapshotDto | null) => void;
  onConfirmRollback: (snap: InstanceSnapshotDto) => void;
  onDeleteSnapshot: (snap: InstanceSnapshotDto) => void;
  busyKey: string | null;
  isRunning: boolean;
}

export function SnapshotsTab({
  snapshots,
  snapshotLabel,
  onChangeSnapshotLabel,
  onCreateSnapshot,
  confirmRollbackSnap,
  onRequestRollback,
  onConfirmRollback,
  onDeleteSnapshot,
  busyKey,
  isRunning,
}: Props) {
  return (
    <div className="space-y-4">
      <div className="rounded-2xl border border-emerald-500/30 bg-emerald-500/5 p-4">
        <div className="flex flex-wrap items-center gap-2">
          <input
            type="text"
            value={snapshotLabel}
            onChange={(e) => onChangeSnapshotLabel(e.target.value)}
            placeholder="备份备注（可选）"
            className="min-w-[240px] flex-1 rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:border-emerald-500 focus:outline-none"
          />
          <button
            type="button"
            disabled={busyKey !== null}
            onClick={onCreateSnapshot}
            className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
          >
            {busyKey === "create-snap" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Plus className="h-3.5 w-3.5" />
            )}
            创建备份
          </button>
        </div>
      </div>

      {confirmRollbackSnap && (
        <div className="rounded-2xl border border-amber-500/45 bg-amber-500/10 p-4">
          <div className="flex items-start gap-3">
            <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-400" />
            <div className="flex-1 space-y-2 text-xs">
              <div className="font-semibold text-amber-200">
                确定恢复到备份「{confirmRollbackSnap.triggerReason}」吗？
              </div>
              <p className="leading-relaxed text-amber-100/90">
                恢复前会自动备份当前状态，不会改动存档、截图和游戏设置。
              </p>
              <div className="flex items-center gap-2 pt-1">
                <button
                  type="button"
                  disabled={busyKey !== null}
                  onClick={() => onConfirmRollback(confirmRollbackSnap)}
                  className="flex items-center gap-1.5 rounded-xl bg-amber-400 px-4 py-1.5 text-xs font-bold text-slate-950 hover:bg-amber-300 disabled:opacity-50"
                >
                  {busyKey === `rollback:${confirmRollbackSnap.id}` ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <RotateCcw className="h-3.5 w-3.5" />
                  )}
                  确认恢复
                </button>
                <button
                  type="button"
                  disabled={busyKey !== null}
                  onClick={() => onRequestRollback(null)}
                  className="rounded-xl border border-slate-700 px-3.5 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
                >
                  取消
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {!snapshots || snapshots.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-slate-800 bg-slate-950/40 py-14 text-center">
          <History className="mx-auto h-9 w-9 text-slate-600" />
          <p className="mt-2 text-sm font-medium text-slate-300">暂无备份</p>
        </div>
      ) : (
        <div className="space-y-2.5">
          {snapshots.map((snap) => (
            <div
              key={snap.id}
              className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-800 bg-slate-950/70 px-4 py-3.5"
            >
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span
                    className={`rounded-full px-2 py-0.5 text-[10px] font-semibold ${
                      snap.isAuto
                        ? "bg-slate-800 text-slate-300"
                        : "bg-cyan-500/20 text-cyan-300"
                    }`}
                  >
                    {snap.isAuto ? "自动" : "手动"}
                  </span>
                  <span className="truncate text-sm font-semibold text-slate-100">
                    {snap.triggerReason}
                  </span>
                </div>
                <div className="mt-1.5 flex flex-wrap items-center gap-3 font-mono text-[11px] text-slate-400">
                  <span className="flex items-center gap-1">
                    <Clock className="h-3 w-3" />
                    {formatDateTime(snap.createdAtMs)}
                  </span>
                  <span className="flex items-center gap-1">
                    <Layers className="h-3 w-3 text-emerald-400" />
                    {snap.modCount} Mod · {snap.resourcepackCount} 资源包 · {snap.shaderpackCount}{" "}
                    光影
                  </span>
                  {snap.hasConfigArchive && (
                    <span className="flex items-center gap-1">
                      <Archive className="h-3 w-3 text-cyan-400" />
                      配置 {formatBytes(snap.configArchiveBytes)}
                    </span>
                  )}
                </div>
              </div>

              <div className="flex shrink-0 items-center gap-2">
                <button
                  type="button"
                  disabled={busyKey !== null || isRunning}
                  onClick={() => onRequestRollback(snap)}
                  className="flex items-center gap-1.5 rounded-xl border border-emerald-500/40 bg-emerald-500/15 px-3 py-1.5 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
                  title={isRunning ? "请先关闭游戏" : "恢复到此备份"}
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  恢复
                </button>
                <button
                  type="button"
                  disabled={busyKey !== null}
                  onClick={() => onDeleteSnapshot(snap)}
                  className="rounded-xl p-1.5 text-slate-500 hover:bg-rose-500/15 hover:text-rose-400 disabled:opacity-40"
                  title="删除备份"
                >
                  <Trash2 className="h-4 w-4" />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
