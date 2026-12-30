import type { UseQueryResult } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  Layers,
  Loader2,
  RefreshCw,
  ShieldCheck,
  Sparkles,
} from "lucide-react";

import type {
  InstanceDto_Serialize,
  InstanceModpackUpdateCheckDto_Serialize,
  LocalModpackInspectionDto_Serialize,
  ModpackUpdatePlanDto_Serialize,
  ModpackUpdateResultDto_Serialize,
} from "../../bindings";
import { formatLoaderLabel, formatModpackFormatLabel } from "../../utils/formatLabels";
import { ModpackOptionalModsSelector, ModpackWarningsBox } from "./ModpackSharedWidgets";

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
      <div className="grid grid-cols-1 gap-3 rounded-2xl border border-slate-800 bg-slate-950/70 p-4 sm:grid-cols-2">
        <div>
          <label className="block text-xs font-medium text-slate-300">目标版本</label>
          <select
            disabled={busy}
            value={targetInstanceId}
            onChange={(e) => onSelectTargetInstanceId(e.target.value)}
            className="mt-1.5 w-full rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
          >
            {allInstances.map((inst) => (
              <option key={inst.id} value={inst.id}>
                {inst.name} (MC {inst.mcVersion} · {formatLoaderLabel(inst.primaryLoader)}
                {inst.modpackMeta ? ` · v${inst.modpackMeta.packVersion}` : ""})
              </option>
            ))}
          </select>
        </div>

        <div>
          <label className="block text-xs font-medium text-slate-300">更新来源</label>
          <div className="mt-1.5 flex gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={() => onSelectUpdateSourceTab("online")}
              className={`flex-1 rounded-xl border px-3 py-2 text-xs font-medium ${
                updateSourceTab === "online"
                  ? "border-cyan-500/50 bg-cyan-500/15 text-cyan-200"
                  : "border-slate-700 bg-slate-900 text-slate-400"
              }`}
            >
              在线更新
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => onSelectUpdateSourceTab("local")}
              className={`flex-1 rounded-xl border px-3 py-2 text-xs font-medium ${
                updateSourceTab === "local"
                  ? "border-cyan-500/50 bg-cyan-500/15 text-cyan-200"
                  : "border-slate-700 bg-slate-900 text-slate-400"
              }`}
            >
              本地文件
            </button>
          </div>
        </div>
      </div>

      {updateSourceTab === "online" ? (
        <div className="rounded-2xl border border-slate-800 bg-slate-950/70 p-4 text-xs">
          {updateCheckQuery.isLoading ? (
            <div className="flex items-center gap-2 text-slate-400">
              <Loader2 className="h-4 w-4 animate-spin text-cyan-400" />
              正在检查更新...
            </div>
          ) : updateCheckQuery.isError ? (
            <div className="flex items-center justify-between gap-2 text-rose-300">
              <span>检查更新失败</span>
              <button
                type="button"
                onClick={() => void updateCheckQuery.refetch()}
                className="rounded-lg border border-rose-400/40 px-2.5 py-1 text-[11px]"
              >
                重试
              </button>
            </div>
          ) : updateCheckQuery.data?.availableVersions.length ? (
            <div className="space-y-2.5">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-slate-200">
                  选择目标版本（当前：v{updateCheckQuery.data.meta?.packVersion ?? "未知"}）
                </span>
                {updateCheckQuery.data.hasNewerVersion && (
                  <span className="rounded-full bg-emerald-500/20 px-2 py-0.5 text-[10px] font-semibold text-emerald-300">
                    有新版本
                  </span>
                )}
              </div>
              <div className="flex gap-2">
                <select
                  disabled={busy}
                  value={selectedUpdateVersionId}
                  onChange={(e) => onSelectUpdateVersionId(e.target.value)}
                  className="min-w-0 flex-1 rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100"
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
                  className="flex shrink-0 items-center gap-1.5 rounded-xl bg-cyan-500 px-4 py-2 text-xs font-bold text-slate-950 hover:bg-cyan-400 disabled:opacity-40"
                >
                  {previewing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  检查变更
                </button>
              </div>
            </div>
          ) : (
            <div className="text-slate-400">
              该版本未绑定在线整合包源，请切换为「本地文件」更新。
            </div>
          )}
        </div>
      ) : (
        <div className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/70 p-4 text-xs">
          <label className="block font-semibold text-slate-200">
            新版整合包文件（.mrpack / .zip，可直接拖入窗口）
          </label>
          <div className="flex flex-wrap gap-2">
            <input
              type="text"
              disabled={busy}
              value={localPath}
              onChange={(e) => onChangeLocalPath(e.target.value)}
              placeholder="输入新版整合包路径"
              className="min-w-0 flex-1 rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 placeholder:text-slate-600 focus:border-cyan-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={busy || inspecting || !localPath.trim()}
              onClick={() => onInspectLocal(localPath)}
              className="flex shrink-0 items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 text-xs font-medium text-slate-200 hover:bg-slate-800 disabled:opacity-40"
            >
              {inspecting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              读取
            </button>
            <button
              type="button"
              disabled={busy || previewing || !localPath.trim() || !targetInstance}
              onClick={onPreviewUpdate}
              className="flex shrink-0 items-center gap-1.5 rounded-xl bg-cyan-500 px-4 py-2 text-xs font-bold text-slate-950 hover:bg-cyan-400 disabled:opacity-40"
            >
              {previewing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Layers className="h-3.5 w-3.5" />
              )}
              检查变更
            </button>
          </div>
          {inspection && (
            <div className="space-y-2 rounded-xl border border-slate-800 bg-slate-900/70 p-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="rounded bg-cyan-500/20 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300">
                  {formatModpackFormatLabel(inspection.format)}
                </span>
                <span className="font-semibold text-white">{inspection.name}</span>
                <span className="font-mono text-slate-400">v{inspection.version}</span>
                <span className="font-mono text-slate-400">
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
        <div className="space-y-3 rounded-2xl border border-emerald-500/35 bg-emerald-500/5 p-4 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 font-bold text-emerald-300">
              <Sparkles className="h-4 w-4" />
              变更预览：{previewPlan.currentPackVersion} → {previewPlan.targetPackVersion}
            </div>
            <span className="font-mono text-[11px] text-slate-300">
              MC {previewPlan.currentMcVersion} → {previewPlan.targetMcVersion} ·{" "}
              {formatLoaderLabel(previewPlan.targetLoader, previewPlan.targetLoaderVersion)}
            </span>
          </div>

          <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-4">
            <div className="rounded-xl border border-slate-800 bg-slate-950/80 p-2.5">
              <div className="text-[10px] text-slate-400">Mod 变更</div>
              <div className="mt-1 font-mono text-xs font-bold text-cyan-300">
                +{previewPlan.modsToAdd} / ↑{previewPlan.modsToUpdate} / -
                {previewPlan.modsToRemove}
              </div>
            </div>
            <div className="rounded-xl border border-emerald-500/30 bg-emerald-500/10 p-2.5">
              <div className="text-[10px] text-emerald-300">保留文件</div>
              <div className="mt-1 font-mono text-xs font-bold text-emerald-200">
                自装 {previewPlan.userFilesPreserved} · 锁定 {previewPlan.lockedFilesPreserved}
              </div>
            </div>
            <div className="rounded-xl border border-emerald-500/30 bg-emerald-500/10 p-2.5">
              <div className="text-[10px] text-emerald-300">配置文件</div>
              <div className="mt-1 font-mono text-xs font-bold text-emerald-200">
                保留 {previewPlan.overridesKeepUserModified} · 更新{" "}
                {previewPlan.overridesFastForward}
              </div>
            </div>
            <div className="rounded-xl border border-slate-800 bg-slate-950/80 p-2.5">
              <div className="text-[10px] text-slate-400">已禁用状态</div>
              <div className="mt-1 font-mono text-xs font-bold text-slate-200">
                保留 {previewPlan.disabledStatesPreserved} 项
              </div>
            </div>
          </div>

          <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-slate-950/80 px-3 py-2 text-[11px] text-emerald-200">
            <ShieldCheck className="h-4 w-4 shrink-0 text-emerald-400" />
            更新前会自动备份，不会改动存档和截图。
          </div>

          {previewPlan.overridesConflicts.length > 0 && (
            <div className="space-y-1 rounded-xl border border-amber-500/35 bg-amber-500/10 p-3">
              <div className="flex items-center gap-1.5 font-semibold text-amber-300">
                <AlertTriangle className="h-3.5 w-3.5" />
                以下 {previewPlan.overridesConflicts.length} 个配置文件有冲突（原文件将自动备份）：
              </div>
              <div className="max-h-28 space-y-1 overflow-y-auto pt-1 font-mono text-[11px] text-amber-100">
                {previewPlan.overridesConflicts.map((c) => (
                  <div key={c.relativePath} className="truncate">
                    • {c.relativePath} — <span className="text-amber-300">{c.reason}</span>
                  </div>
                ))}
              </div>
            </div>
          )}

          <ModpackWarningsBox warnings={previewPlan.warnings} />

          <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-300">
            <input
              type="checkbox"
              disabled={busy}
              checked={autoPrepareRuntime}
              onChange={(e) => onChangeAutoPrepareRuntime(e.target.checked)}
              className="h-4 w-4 accent-emerald-500"
            />
            版本变化时自动下载对应游戏文件与 Java
          </label>
        </div>
      )}

      {updateResult && (
        <div className="space-y-2 rounded-2xl border border-emerald-500/45 bg-emerald-500/15 p-4 text-xs text-emerald-100">
          <div className="flex items-center gap-2 font-bold text-emerald-300">
            <CheckCircle2 className="h-4 w-4" />
            已更新到 v{updateResult.appliedVersion}
          </div>
          <p>
            更新 {updateResult.modsUpdated} · 新增 {updateResult.modsAdded} · 移除{" "}
            {updateResult.modsRemoved} · 保留自装 {updateResult.userFilesPreserved} 项 ·
            保留已修改配置 {updateResult.overridesPreservedUser} 项，存档未改动。
          </p>
          {updateResult.conflictBackupFiles.length > 0 && (
            <p className="font-mono text-[11px] text-emerald-200/80">
              冲突备份：{updateResult.conflictBackupFiles.join(", ")}
            </p>
          )}
          <ModpackWarningsBox warnings={updateResult.warnings} />
        </div>
      )}
    </>
  );
}
