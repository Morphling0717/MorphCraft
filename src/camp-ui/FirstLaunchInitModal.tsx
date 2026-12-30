import { useCallback, useEffect, useMemo, useState } from "react";
import { RefreshCw } from "lucide-react";

import {
  commands,
  type VisualBootstrapStatusDto_Serialize,
} from "../bindings";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";

let inflightBootstrapPromise: Promise<VisualBootstrapStatusDto_Serialize> | null =
  null;

function runSingleflightVisualBootstrap(): Promise<VisualBootstrapStatusDto_Serialize> {
  if (!inflightBootstrapPromise) {
    inflightBootstrapPromise = commands.runVisualBootstrapCmd().finally(() => {
      inflightBootstrapPromise = null;
    });
  }
  return inflightBootstrapPromise;
}

interface FirstLaunchInitModalProps {
  onInitialized: () => void;
}

export function FirstLaunchInitModal({
  onInitialized,
}: FirstLaunchInitModalProps) {
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [running, setRunning] = useState(true);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const activeInitTask = useMemo(() => {
    for (const id of taskOrder) {
      const t = tasks[id];
      if (
        t &&
        t.title === "首次启动初始化" &&
        (t.status === "running" || t.status === "completed")
      ) {
        return t;
      }
    }
    return null;
  }, [tasks, taskOrder]);

  const executeBootstrap = useCallback(() => {
    setRunning(true);
    setErrorMsg(null);
    void runSingleflightVisualBootstrap()
      .then((res) => {
        if (res.ready) {
          onInitialized();
        } else {
          setRunning(false);
          setErrorMsg("未能完成官方基础材质校验，请检查网络连接后重试。");
        }
      })
      .catch((err) => {
        setRunning(false);
        const norm = normalizeCommandError(err);
        setErrorMsg(norm.message || "网络连接失败，无法下载官方界面材质。");
      });
  }, [onInitialized]);

  useEffect(() => {
    executeBootstrap();
  }, [executeBootstrap]);

  const completedBytes = activeInitTask?.completedBytes ?? 0;
  const totalBytes = activeInitTask?.totalBytes ?? 568_949;
  const progressPct =
    totalBytes > 0
      ? Math.max(
          running ? 6 : 0,
          Math.min(100, Math.round((completedBytes / totalBytes) * 100)),
        )
      : 0;

  return (
    <div
      className="mc-pixel-scope pointer-events-auto fixed inset-0 z-30 flex items-center justify-center px-4"
      role="dialog"
      aria-modal="true"
      aria-label="首次启动初始化"
    >
      <div className="mc-slab w-full max-w-md p-5">
        <div className="mb-1 flex items-center justify-between">
          <div className="flex items-center gap-2">
            <span
              className="inline-block h-2.5 w-2.5 shrink-0"
              style={{ backgroundColor: "var(--mc-accent)" }}
            />
            <h1 className="text-base font-black tracking-wide text-[#f5f3ed]">
              首次启动初始化
            </h1>
          </div>
          {running && (
            <span className="font-mono text-xs font-bold text-amber-300">
              {progressPct}%
            </span>
          )}
        </div>

        <p className="mb-4 text-xs leading-relaxed text-white/70">
          正在准备官方界面方块与默认皮肤资源（约 0.5 MB，仅首次启动执行一次）
        </p>

        {errorMsg ? (
          <div className="space-y-3">
            <div className="mc-slab-inset border-rose-500/40 px-3 py-2.5 text-xs leading-relaxed text-rose-300">
              {errorMsg}
            </div>
            <div className="flex justify-end">
              <button
                type="button"
                onClick={executeBootstrap}
                className="mc-btn-3d inline-flex items-center gap-1.5 px-4 py-2 text-xs font-black"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                重试下载
              </button>
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            <div className="mc-slab-inset h-4 w-full overflow-hidden p-0.5">
              <div
                className="h-full transition-[width] duration-150"
                style={{
                  width: `${progressPct}%`,
                  backgroundColor: "var(--mc-accent)",
                }}
              />
            </div>
            <div className="flex items-center justify-between font-mono text-[11px] text-white/55">
              <span>
                {completedBytes > 0
                  ? `${formatBytes(completedBytes)} / ${formatBytes(totalBytes)}`
                  : "正在连接下载源..."}
              </span>
              {activeInitTask && activeInitTask.speedBytesPerSec > 0 && (
                <span>{formatBytes(activeInitTask.speedBytesPerSec)}/s</span>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
