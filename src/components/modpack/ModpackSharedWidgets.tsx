import { AlertTriangle, Loader2, Pause, Play, Square } from "lucide-react";

import {
  commands,
  type LocalModpackInspectionDto_Serialize,
  type TaskSnapshot_Serialize,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatBytesOrDash } from "../../utils/formatters";

export function ModpackOptionalModsSelector({
  inspection,
  selectedOptionalPaths,
  busy,
  onToggleOptionalPath,
}: {
  inspection: LocalModpackInspectionDto_Serialize | null;
  selectedOptionalPaths: string[] | null;
  busy: boolean;
  onToggleOptionalPath: (path: string, checked: boolean) => void;
}) {
  if (!inspection || inspection.optionalFiles.length === 0) return null;
  const activeSet = selectedOptionalPaths ?? [];
  return (
    <div className="pt-1">
      <div className="text-[11px] font-semibold text-slate-300">
        可选客户端模组（{activeSet.length} / {inspection.optionalFiles.length} 已选）
      </div>
      <div className="mt-1.5 max-h-32 space-y-1 overflow-y-auto">
        {inspection.optionalFiles.map((opt) => {
          const checked = activeSet.includes(opt.path);
          return (
            <label
              key={opt.path}
              className="flex cursor-pointer items-center justify-between gap-2 rounded-lg bg-slate-950/70 px-2.5 py-1 text-[11px]"
            >
              <span className="flex items-center gap-2 truncate">
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={checked}
                  onChange={(e) => onToggleOptionalPath(opt.path, e.target.checked)}
                  className="accent-emerald-500"
                />
                <span className="truncate text-slate-200">{opt.name}</span>
              </span>
              <span className="shrink-0 font-mono text-slate-500">
                {formatBytesOrDash(opt.sizeBytes)}
              </span>
            </label>
          );
        })}
      </div>
    </div>
  );
}

export function ModpackWarningsBox({ warnings }: { warnings: string[] | undefined }) {
  if (!warnings || warnings.length === 0) return null;
  return (
    <div className="space-y-1 rounded-xl border border-amber-500/35 bg-amber-500/10 p-3 text-[11px] text-amber-200">
      {warnings.map((w, i) => (
        <div key={i} className="flex items-start gap-1.5">
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
          <span>{w}</span>
        </div>
      ))}
    </div>
  );
}

export function ModpackActiveTaskBar({
  activePackTask,
}: {
  activePackTask: TaskSnapshot_Serialize;
}) {
  const showError = useUiStore((s) => s.showError);
  const pct =
    activePackTask.totalBytes > 0
      ? Math.min(100, (activePackTask.completedBytes / activePackTask.totalBytes) * 100)
      : activePackTask.totalUnits > 0
        ? Math.min(100, (activePackTask.completedUnits / activePackTask.totalUnits) * 100)
        : 10;

  return (
    <div className="space-y-2 rounded-2xl border border-cyan-500/35 bg-cyan-500/10 p-3.5 text-xs">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate font-semibold text-cyan-200">
          {activePackTask.message || activePackTask.title}
        </span>
        <div className="flex shrink-0 items-center gap-1.5">
          {activePackTask.status === "running" && (
            <button
              type="button"
              onClick={() =>
                commands
                  .pauseTask(activePackTask.taskId)
                  .catch((e) => showError(normalizeCommandError(e)))
              }
              className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200"
            >
              <Pause className="h-3 w-3" /> 暂停
            </button>
          )}
          {activePackTask.status === "paused" && (
            <button
              type="button"
              onClick={() =>
                commands
                  .resumeTask(activePackTask.taskId)
                  .catch((e) => showError(normalizeCommandError(e)))
              }
              className="flex items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/20 px-2.5 py-1 text-[11px] text-emerald-200"
            >
              <Play className="h-3 w-3" /> 继续
            </button>
          )}
          <button
            type="button"
            disabled={activePackTask.status === "canceling"}
            onClick={() =>
              commands
                .cancelTask(activePackTask.taskId)
                .catch((e) => showError(normalizeCommandError(e)))
            }
            className="flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/20 px-2.5 py-1 text-[11px] text-rose-200 disabled:opacity-45"
          >
            {activePackTask.status === "canceling" ? (
              <Loader2 className="h-3 w-3 animate-spin" />
            ) : (
              <Square className="h-3 w-3" />
            )}
            {activePackTask.status === "canceling" ? "正在取消..." : "取消"}
          </button>
        </div>
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
        <div
          className="h-full bg-gradient-to-r from-emerald-400 to-cyan-400 transition-[width] duration-100"
          style={{ width: `${pct.toFixed(1)}%` }}
        />
      </div>
    </div>
  );
}
