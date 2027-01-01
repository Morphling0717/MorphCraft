import type { UseQueryResult } from "@tanstack/react-query";
import { Loader2, RefreshCw } from "lucide-react";

import type {
  InstanceDto_Serialize,
  InstanceModpackUpdateCheckDto_Serialize,
  LocalModpackInspectionDto_Serialize,
  ModpackUpdatePlanDto_Serialize,
  ModpackUpdateResultDto_Serialize,
} from "../../bindings";
import {
  formatLoaderLabel,
  formatModpackFormatLabel,
} from "../../utils/formatLabels";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  ModpackOptionalModsSelector,
  ModpackWarningsBox,
} from "./ModpackSharedWidgets";

interface Props {
  allInstances: InstanceDto_Serialize[];
  targetInstanceId: string;
  targetInstance: InstanceDto_Serialize | null;
  onSelectTargetInstanceId: (id: string) => void;
  updateSourceTab: "online" | "local";
  onSelectUpdateSourceTab: (tab: "online" | "local") => void;
  updateCheckQuery: UseQueryResult<InstanceModpackUpdateCheckDto_Serialize>;
  selectedUpdateVersionId: string;
  onSelectUpdateVersionId: (id: string) => void;
  localPath: string;
  onChangeLocalPath: (p: string) => void;
  inspecting: boolean;
  onInspectLocal: (p: string) => void;
  inspection: LocalModpackInspectionDto_Serialize | null;
  selectedOptionalPaths: string[] | null;
  onToggleOptionalPath: (path: string, checked: boolean) => void;
  previewing: boolean;
  onPreviewUpdate: () => void;
  previewPlan: ModpackUpdatePlanDto_Serialize | null;
  autoPrepareRuntime: boolean;
  onChangeAutoPrepareRuntime: (v: boolean) => void;
  busy: boolean;
  updateResult: ModpackUpdateResultDto_Serialize | null;
}

export function ModpackUpdatePanel({
  allInstances,
  targetInstanceId,
  targetInstance,
  onSelectTargetInstanceId,
  updateSourceTab,
  onSelectUpdateSourceTab,
  updateCheckQuery,
  selectedUpdateVersionId,
  onSelectUpdateVersionId,
  localPath,
  onChangeLocalPath,
  inspecting,
  onInspectLocal,
  inspection,
  selectedOptionalPaths,
  onToggleOptionalPath,
  previewing,
  onPreviewUpdate,
  previewPlan,
  autoPrepareRuntime,
  onChangeAutoPrepareRuntime,
  busy,
  updateResult,
}: Props) {
  return (
    <>
      <div className="mc-chest-well grid grid-cols-1 gap-3 p-3.5 sm:grid-cols-2">
        <div>
          <label className="block text-xs font-black text-[#1a1a1a]">
            目标版本
          </label>
          <select
            disabled={busy}
            value={targetInstanceId}
            onChange={(e) => onSelectTargetInstanceId(e.target.value)}
            className="mc-chest-input mt-1.5 w-full cursor-pointer px-3 py-1.5 text-xs font-bold outline-none"
          >
            {allInstances.map((inst) => (
              <option key={inst.id} value={inst.id}>
                {inst.name} (MC {inst.mcVersion} ·{" "}
                {formatLoaderLabel(inst.primaryLoader)}
                {inst.modpackMeta ? ` · v${inst.modpackMeta.packVersion}` : ""})
              </option>
            ))}
          </select>
        </div>

        <div>
          <label className="block text-xs font-black text-[#1a1a1a]">
            更新来源
          </label>
          <div className="mt-1.5 flex gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={() => onSelectUpdateSourceTab("online")}
              className={`mc-chest-chip flex-1 px-3 py-1.5 text-xs font-extrabold ${
                updateSourceTab === "online" ? "is-active" : ""
              }`}
            >
              在线更新
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => onSelectUpdateSourceTab("local")}
              className={`mc-chest-chip flex-1 px-3 py-1.5 text-xs font-extrabold ${
                updateSourceTab === "local" ? "is-active" : ""
              }`}
            >
              本地文件
            </button>
          </div>
        </div>
      </div>

      {updateSourceTab === "online" ? (
        <div className="mc-chest-well p-3.5 text-xs text-[#262626]">
          {updateCheckQuery.isLoading ? (
            <div className="flex items-center gap-2 font-bold text-[#404040]">
              <Loader2 className="h-4 w-4 animate-spin text-[#2a641c]" />
              <span>正在检查更新...</span>
            </div>
          ) : updateCheckQuery.isError ? (
            <div className="flex items-center justify-between gap-2 font-bold text-[#7f1d1d]">
              <span>检查更新失败</span>
              <button
                type="button"
                onClick={() => void updateCheckQuery.refetch()}
                className="mc-chest-btn px-2.5 py-1 text-[11px] font-extrabold"
              >
                重试
              </button>
            </div>
          ) : updateCheckQuery.data?.availableVersions.length ? (
            <div className="space-y-2.5">
              <div className="flex items-center justify-between">
                <span className="font-black text-[#1a1a1a]">
                  选择目标版本（当前：v
                  {updateCheckQuery.data.meta?.packVersion ?? "未知"}）
                </span>
                {updateCheckQuery.data.hasNewerVersion && (
                  <span className="border border-[#1d4d13] bg-[#3c8527] px-2 py-0.5 text-[10px] font-black text-white">
                    有新版本
                  </span>
                )}
              </div>
              <div className="flex gap-2">
                <select
                  disabled={busy}
                  value={selectedUpdateVersionId}
                  onChange={(e) => onSelectUpdateVersionId(e.target.value)}
                  className="mc-chest-input min-w-0 flex-1 cursor-pointer px-3 py-1.5 font-mono text-xs font-bold outline-none"
                >
                  {updateCheckQuery.data.availableVersions.map((v) => (
                    <option key={v.versionId} value={v.versionId}>
                      [{v.releaseChannel.toUpperCase()}] {v.versionNumber} — MC{" "}
                      {v.mcVersions.slice(0, 2).join("/")}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  disabled={busy || previewing || !selectedUpdateVersionId}
                  onClick={onPreviewUpdate}
                  className="mc-chest-btn mc-chest-btn-primary inline-flex shrink-0 items-center gap-1.5 px-4 py-1.5 text-xs font-black"
                >
                  {previewing ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <McSpriteIcon name="spyglass" size={14} />
                  )}
                  <span>检查变更</span>
                </button>
              </div>
            </div>
          ) : (
            <div className="font-bold text-[#404040]">
              该版本未绑定在线整合包源，请切换为「本地文件」更新。
            </div>
          )}
        </div>
      ) : (
        <div className="mc-chest-well space-y-2.5 p-3.5 text-xs text-[#262626]">
          <label className="block font-black text-[#1a1a1a]">
            新版整合包文件
          </label>
          <div className="flex flex-wrap gap-2">
            <input
              type="text"
              disabled={busy}
              value={localPath}
              onChange={(e) => onChangeLocalPath(e.target.value)}
              placeholder="输入 .zip / .mrpack 路径，或直接拖入窗口"
              className="mc-chest-input min-w-0 flex-1 px-3 py-1.5 font-mono text-xs outline-none placeholder:text-[#9a9a9a]"
            />
            <button
              type="button"
              disabled={busy || inspecting || !localPath.trim()}
              onClick={() => onInspectLocal(localPath)}
              className="mc-chest-btn inline-flex shrink-0 items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
            >
              {inspecting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              <span>读取</span>
            </button>
            <button
              type="button"
              disabled={
                busy || previewing || !localPath.trim() || !targetInstance
              }
              onClick={onPreviewUpdate}
              className="mc-chest-btn mc-chest-btn-primary inline-flex shrink-0 items-center gap-1.5 px-4 py-1.5 text-xs font-black"
            >
              {previewing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <McSpriteIcon name="spyglass" size={14} />
              )}
              <span>检查变更</span>
            </button>
          </div>
          {inspection && (
            <div className="mc-slab-inset space-y-2 p-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="border border-[#1d4d13] bg-[#3c8527] px-1.5 py-0.5 font-mono text-[10px] font-black text-white">
                  {formatModpackFormatLabel(inspection.format)}
                </span>
                <span className="font-black text-[#1a1a1a]">
                  {inspection.name}
                </span>
                <span className="font-mono font-bold text-[#404040]">
                  v{inspection.version}
                </span>
                <span className="font-mono font-bold text-[#404040]">
                  MC {inspection.mcVersion} ·{" "}
                  {formatLoaderLabel(
                    inspection.primaryLoader,
                    inspection.primaryLoaderVersion,
                  )}
                </span>
              </div>
              <ModpackOptionalModsSelector
                inspection={inspection}
                selectedOptionalPaths={selectedOptionalPaths}
                busy={busy}
                onToggleOptionalPath={onToggleOptionalPath}
              />
            </div>
          )}
        </div>
      )}

      {previewPlan && (
        <div className="mc-chest-well space-y-3 p-3.5 text-xs text-[#262626]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 font-black text-[#1d4d13]">
              <McSpriteIcon name="knowledge_book" size={16} />
              <span>
                变更预览：{previewPlan.currentPackVersion} →{" "}
                {previewPlan.targetPackVersion}
              </span>
            </div>
            <span className="font-mono text-[11px] font-bold text-[#404040]">
              MC {previewPlan.currentMcVersion} → {previewPlan.targetMcVersion}{" "}
              ·{" "}
              {formatLoaderLabel(
                previewPlan.targetLoader,
                previewPlan.targetLoaderVersion,
              )}
            </span>
          </div>

          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
            <div className="mc-slab-inset p-2.5">
              <div className="text-[10px] font-bold text-[#555555]">
                Mod 变更
              </div>
              <div className="mt-1 font-mono text-xs font-black text-[#1d4e89]">
                +{previewPlan.modsToAdd} / ↑{previewPlan.modsToUpdate} / -
                {previewPlan.modsToRemove}
              </div>
            </div>
            <div className="mc-slab-inset p-2.5">
              <div className="text-[10px] font-bold text-[#555555]">
                保留文件
              </div>
              <div className="mt-1 font-mono text-xs font-black text-[#1d4d13]">
                自装 {previewPlan.userFilesPreserved} · 锁定{" "}
                {previewPlan.lockedFilesPreserved}
              </div>
            </div>
            <div className="mc-slab-inset p-2.5">
              <div className="text-[10px] font-bold text-[#555555]">
                配置文件
              </div>
              <div className="mt-1 font-mono text-xs font-black text-[#1d4d13]">
                保留 {previewPlan.overridesKeepUserModified} · 更新{" "}
                {previewPlan.overridesFastForward}
              </div>
            </div>
            <div className="mc-slab-inset p-2.5">
              <div className="text-[10px] font-bold text-[#555555]">
                已禁用状态
              </div>
              <div className="mt-1 font-mono text-xs font-black text-[#1a1a1a]">
                保留 {previewPlan.disabledStatesPreserved} 项
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2 border-2 border-[#2a641c] bg-[#cfe6c8] px-3 py-2 text-[11px] font-bold text-[#194010]">
            <McSpriteIcon name="chest" size={15} />
            <span>更新前会自动备份，不会改动存档和截图。</span>
          </div>

          {previewPlan.overridesConflicts.length > 0 && (
            <div className="space-y-1 border-2 border-[#784f0d] bg-[#e6d5a7] p-2.5 text-[#4a2e04]">
              <div className="flex items-center gap-1.5 font-black">
                <McSpriteIcon name="redstone_torch" size={14} />
                <span>
                  以下 {previewPlan.overridesConflicts.length}{" "}
                  个配置文件有冲突（原文件将自动备份）：
                </span>
              </div>
              <div className="mc-chest-scrollbar max-h-28 space-y-1 overflow-y-auto pt-1 font-mono text-[11px] font-bold">
                {previewPlan.overridesConflicts.map((c) => (
                  <div key={c.relativePath} className="truncate">
                    • {c.relativePath} —{" "}
                    <span className="text-[#784f0d]">{c.reason}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          <ModpackWarningsBox warnings={previewPlan.warnings} />

          <label className="flex cursor-pointer items-center gap-2 text-xs font-extrabold text-[#1f1f1f]">
            <input
              type="checkbox"
              disabled={busy}
              checked={autoPrepareRuntime}
              onChange={(e) => onChangeAutoPrepareRuntime(e.target.checked)}
              className="h-4 w-4 accent-[#3c8527]"
            />
            <span>版本变化时自动下载对应游戏文件与 Java</span>
          </label>
        </div>
      )}

      {updateResult && (
        <div className="space-y-2 border-2 border-[#2a641c] bg-[#cfe6c8] p-3.5 text-xs text-[#194010]">
          <div className="flex items-center gap-2 font-black">
            <McSpriteIcon name="emerald" size={16} />
            <span>已更新到 v{updateResult.appliedVersion}</span>
          </div>
          <p className="font-bold">
            更新 {updateResult.modsUpdated} · 新增 {updateResult.modsAdded} ·
            移除 {updateResult.modsRemoved} · 保留自装{" "}
            {updateResult.userFilesPreserved} 项 · 保留已修改配置{" "}
            {updateResult.overridesPreservedUser} 项，存档未改动。
          </p>
          {updateResult.conflictBackupFiles.length > 0 && (
            <p className="font-mono text-[11px] font-semibold">
              冲突备份：{updateResult.conflictBackupFiles.join(", ")}
            </p>
          )}
          <ModpackWarningsBox warnings={updateResult.warnings} />
        </div>
      )}
    </>
  );
}
