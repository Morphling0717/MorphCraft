import { Loader2, Pause, Play, Square } from "lucide-react";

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

  if (taskOrder.length === 0) {
    return (
      <div className="mc-chest-well px-3 py-5 text-center text-xs font-bold text-[#404040]">
        当前没有进行中的任务
      </div>
    );
  }

  return (
    <div className="mc-chest-scrollbar max-h-[58vh] space-y-2 overflow-y-auto pr-0.5">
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
          task.status === "completed" ||
          task.status === "failed" ||
          task.status === "canceled";

        const badgeClass =
          task.status === "completed"
            ? "border-[#1d4d13] bg-[#3c8527] text-white"
            : task.status === "failed" || task.status === "canceled"
              ? "border-[#6e1f1f] bg-[#b03a3a] text-white"
              : task.status === "paused" || task.status === "canceling"
                ? "border-[#784f0d] bg-[#b47b1d] text-white"
                : "border-[#555555] bg-[#c6c6c6] text-[#262626]";

        return (
          <div
            key={task.taskId}
            className="mc-chest-well space-y-2 p-2.5 text-[#262626]"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-1.5 text-xs font-black text-[#1a1a1a]">
                  <span className="truncate">{task.title}</span>
                  <span
                    className={`shrink-0 border px-1.5 py-0.5 text-[10px] font-extrabold ${badgeClass}`}
                  >
                    {formatTaskStatusLabel(task.status)}
                  </span>
                </div>
                <p className="mt-0.5 truncate text-[11px] font-semibold text-[#404040]">
                  {task.message}
                </p>
              </div>

              <div className="flex shrink-0 items-center gap-1">
                {isRunning && (
                  <button
                    type="button"
                    onClick={() =>
                      commands
                        .pauseTask(task.taskId)
                        .catch((e) => showError(normalizeCommandError(e)))
                    }
                    className="mc-chest-btn inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-extrabold"
                  >
                    <Pause className="h-3 w-3" /> 暂停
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
                    className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-extrabold"
                  >
                    <Play className="h-3 w-3" /> 继续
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
                    className="mc-chest-btn mc-chest-btn-danger inline-flex items-center gap-1 px-2 py-0.5 text-[11px] font-extrabold"
                  >
                    {isCanceling ? (
                      <Loader2 className="h-3 w-3 animate-spin" />
                    ) : (
                      <Square className="h-3 w-3" />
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
                    className="mc-chest-btn px-2 py-0.5 text-[11px] font-extrabold"
                  >
                    清除
                  </button>
                )}
              </div>
            </div>

            <div className="mc-xp-bar">
              <div
                className="mc-xp-bar-fill"
                style={{
                  width: `${pct.toFixed(1)}%`,
                  ...(task.status === "failed" || task.status === "canceled"
                    ? { background: "#b03a3a" }
                    : task.status === "paused" || task.status === "canceling"
                      ? { background: "#d99b26" }
                      : {}),
                }}
              />
            </div>

            <div className="flex flex-wrap justify-between gap-2 font-mono text-[10px] font-bold text-[#404040]">
              <span>
                {pct.toFixed(1)}% · {task.completedUnits}/{task.totalUnits}
                {task.totalBytes > 0
                  ? ` · ${formatBytes(task.completedBytes)} / ${formatBytes(task.totalBytes)}`
                  : task.completedBytes > 0
                    ? ` · ${formatBytes(task.completedBytes)}`
                    : ""}
              </span>
              <span>
                速率 {formatBytes(task.speedBytesPerSec)}/s · 并发{" "}
                {task.activeWorkers}
                {task.etaSeconds !== null ? ` · 剩余 ${task.etaSeconds}s` : ""}
              </span>
            </div>

            {geekMode && task.subtasks.length > 0 && (
              <VirtualSubtaskList subtasks={task.subtasks} />
            )}
          </div>
        );
      })}
    </div>
  );
}
