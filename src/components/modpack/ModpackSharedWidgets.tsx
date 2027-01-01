import { Loader2, Pause, Play, Square } from "lucide-react";

import {
  commands,
  type LocalModpackInspectionDto_Serialize,
  type TaskSnapshot_Serialize,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatBytesOrDash } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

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
      <div className="text-[11px] font-black text-[#1a1a1a]">
        可选客户端模组（{activeSet.length} / {inspection.optionalFiles.length}{" "}
        已选）
      </div>
      <div className="mc-chest-scrollbar mt-1.5 max-h-32 space-y-1 overflow-y-auto pr-1">
        {inspection.optionalFiles.map((opt) => {
          const checked = activeSet.includes(opt.path);
          return (
            <label
              key={opt.path}
              className="flex cursor-pointer items-center justify-between gap-2 border border-[#7a7a7a] bg-[#c6c6c6] px-2.5 py-1 text-[11px]"
            >
              <span className="flex items-center gap-2 truncate">
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={checked}
                  onChange={(e) =>
                    onToggleOptionalPath(opt.path, e.target.checked)
                  }
                  className="accent-[#3c8527]"
                />
                <span className="truncate font-bold text-[#1a1a1a]">
                  {opt.name}
                </span>
              </span>
              <span className="shrink-0 font-mono font-bold text-[#555555]">
                {formatBytesOrDash(opt.sizeBytes)}
              </span>
            </label>
          );
        })}
      </div>
    </div>
  );
}

export function ModpackWarningsBox({
  warnings,
}: {
  warnings: string[] | undefined;
}) {
  if (!warnings || warnings.length === 0) return null;
  return (
    <div className="space-y-1 border-2 border-[#784f0d] bg-[#e6d5a7] p-2.5 text-[11px] font-bold text-[#4a2e04]">
      {warnings.map((w, i) => (
        <div key={i} className="flex items-start gap-1.5">
          <McSpriteIcon
            name="redstone_torch"
            size={14}
            className="mt-0.5 shrink-0"
          />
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
      ? Math.min(
          100,
          (activePackTask.completedBytes / activePackTask.totalBytes) * 100,
        )
      : activePackTask.totalUnits > 0
        ? Math.min(
            100,
            (activePackTask.completedUnits / activePackTask.totalUnits) * 100,
          )
        : 10;

  return (
    <div className="mc-chest-well space-y-2 p-3 text-xs text-[#262626]">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate font-black text-[#1a1a1a]">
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
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-0.5 text-[11px] font-extrabold"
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
              className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-2.5 py-0.5 text-[11px] font-extrabold"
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
            className="mc-chest-btn mc-chest-btn-danger inline-flex items-center gap-1 px-2.5 py-0.5 text-[11px] font-extrabold"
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
      <div className="mc-xp-bar">
        <div
          className="mc-xp-bar-fill"
          style={{ width: `${pct.toFixed(1)}%` }}
        />
      </div>
    </div>
  );
}
