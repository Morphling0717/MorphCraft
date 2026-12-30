import { Activity, Loader2, Pause, Play, Square } from "lucide-react";

import { commands } from "../bindings";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";
import { VirtualSubtaskList } from "./VirtualSubtaskList";

function formatTaskStatusLabel(status: string): string {
  switch (status) {
    case "running":
      return "进行中";
    case "paused":
      return "已暂停";
    case "canceling":
      return "正在取消...";
    case "completed":
      return "已完成";
    case "failed":
      return "失败";
    case "canceled":
      return "已取消";
    default:
      return "等待中";
  }
}

export function TaskQueuePanel() {
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);
  const markDismissedLocal = useTaskStore((s) => s.markDismissedLocal);

  if (taskOrder.length === 0) return null;

  return (
    <section className="space-y-3 rounded-2xl border border-slate-800 bg-slate-900/80 p-5">
      <div className="flex items-center justify-between text-xs text-slate-400">
        <span className="flex items-center gap-1.5 font-semibold text-slate-200">
          <Activity className="h-4 w-4 text-cyan-400" />
          下载与任务
        </span>
      </div>

      {taskOrder.map((id) => {
        const task = tasks[id];
        if (!task) return null;
        const pct =
          task.status === "completed"
            ? 100
            : task.totalBytes > 0
              ? Math.min(100, (task.completedBytes / task.totalBytes) * 100)
              : task.totalUnits > 0
                ? Math.min(100, (task.completedUnits / task.totalUnits) * 100)
                : 0;
        const isRunning = task.status === "running";
        const isPaused = task.status === "paused";
        const isCanceling = task.status === "canceling";
        const isTerminal =
          task.status === "completed" || task.status === "failed" || task.status === "canceled";

        return (
          <div
            key={task.taskId}
            className="rounded-xl border border-slate-800 bg-slate-950/70 p-4"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <div className="flex items-center gap-2 text-sm font-semibold text-slate-100">
                  <span>{task.title}</span>
                  <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                    {formatTaskStatusLabel(task.status)}
                  </span>
                </div>
                <p className="mt-0.5 text-xs text-slate-400">{task.message}</p>
              </div>

              <div className="flex items-center gap-1.5">
                {isRunning && (
                  <button
                    type="button"
                    onClick={() =>
                      commands
                        .pauseTask(task.taskId)
                        .catch((e) => showError(normalizeCommandError(e)))
                    }
                    className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-xs"
                  >
                    <Pause className="h-3.5 w-3.5" /> 暂停
                  </button>
                )}
                {isPaused && (
                  <button
                    type="button"
                    onClick={() =>
                      commands
                        .resumeTask(task.taskId)
                        .catch((e) => showError(normalizeCommandError(e)))
                    }
                    className="flex items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-2.5 py-1 text-xs text-emerald-200"
                  >
                    <Play className="h-3.5 w-3.5" /> 继续
                  </button>
                )}
                {!isTerminal && (
                  <button
                    type="button"
                    disabled={isCanceling}
                    onClick={() =>
                      commands
                        .cancelTask(task.taskId)
                        .catch((e) => showError(normalizeCommandError(e)))
                    }
                    className="flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/15 px-2.5 py-1 text-xs text-rose-200 disabled:opacity-45"
                  >
                    {isCanceling ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Square className="h-3.5 w-3.5" />
                    )}
                    {isCanceling ? "正在取消..." : "取消"}
                  </button>
                )}
                {isTerminal && (
                  <button
                    type="button"
                    onClick={async () => {
                      markDismissedLocal(task.taskId);
                      try {
                        await commands.dismissTask(task.taskId);
                      } catch (err) {
                        showError(normalizeCommandError(err));
                      }
                    }}
                    className="rounded-lg border border-slate-800 px-2 py-1 text-xs text-slate-400 hover:text-slate-100"
                  >
                    清除
                  </button>
                )}
              </div>
            </div>

            <div className="mt-2.5 h-2 w-full overflow-hidden rounded-full bg-slate-800">
              <div
                className={`h-full transition-[width] duration-75 ${
                  task.status === "failed" || task.status === "canceled"
                    ? "bg-rose-500"
                    : "bg-gradient-to-r from-emerald-500 to-cyan-400"
                }`}
                style={{ width: `${pct.toFixed(1)}%` }}
              />
            </div>

            <div className="mt-2 flex flex-wrap justify-between gap-2 font-mono text-[11px] text-slate-400">
              <span>
                {pct.toFixed(1)}% · {task.completedUnits}/{task.totalUnits}
                {task.totalBytes > 0
                  ? ` · ${formatBytes(task.completedBytes)} / ${formatBytes(task.totalBytes)}`
                  : task.completedBytes > 0
                    ? ` · ${formatBytes(task.completedBytes)}`
                    : ""}
              </span>
              <span>
                速率 {formatBytes(task.speedBytesPerSec)}/s · 并发 {task.activeWorkers}
                {task.etaSeconds !== null ? ` · 剩余 ${task.etaSeconds}s` : ""}
              </span>
            </div>

            {geekMode && task.subtasks.length > 0 && (
              <VirtualSubtaskList subtasks={task.subtasks} />
            )}
          </div>
        );
      })}
    </section>
  );
}
