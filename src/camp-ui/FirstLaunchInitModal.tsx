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
            <span className="inline-block h-2.5 w-2.5 shrink-0 border border-black bg-[#3c8527]" />
            <h1 className="text-base font-black tracking-wide text-[#1f1f1f]">
              首次启动准备中
            </h1>
          </div>
          {running && (
            <span className="font-mono text-xs font-bold text-[#3c8527]">
              {progressPct}%
            </span>
          )}
        </div>

        <p className="mb-4 text-xs leading-relaxed text-[#404040]">
          正在下载基础界面材质（约 0.5 MB）
        </p>

        {errorMsg ? (
          <div className="space-y-3">
            <div className="border-2 border-[#7f1d1d] bg-[#e6c4c4] px-3 py-2.5 text-xs leading-relaxed font-bold text-[#5a1414]">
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
            <div className="mc-xp-bar !h-4">
              <div
                className="mc-xp-bar-fill"
                style={{ width: `${progressPct}%` }}
              />
            </div>
            <div className="flex items-center justify-between font-mono text-[11px] font-bold text-[#404040]">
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
