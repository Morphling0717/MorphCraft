import type { UseQueryResult } from "@tanstack/react-query";
import { CheckCircle2, Loader2, RefreshCw } from "lucide-react";

import type {
  InstallModpackResultDto_Serialize,
  LocalModpackInspectionDto_Serialize,
  PlatformProjectSummaryDto_Serialize,
  PlatformVersionDto_Serialize,
} from "../../bindings";
import { formatLoaderLabel, formatModpackFormatLabel } from "../../utils/formatLabels";
import { RemoteIcon } from "../RemoteIcon";
import { ModpackOptionalModsSelector, ModpackWarningsBox } from "./ModpackSharedWidgets";

interface Props {
  onlineProject: PlatformProjectSummaryDto_Serialize | null;
  onlineVersionsQuery: UseQueryResult<PlatformVersionDto_Serialize[]>;
  selectedVersionId: string;
  onSelectVersionId: (id: string) => void;
  localPath: string;
  onChangeLocalPath: (p: string) => void;
  inspecting: boolean;
  onInspectLocal: (p: string) => void;
  inspection: LocalModpackInspectionDto_Serialize | null;
  selectedOptionalPaths: string[] | null;
  onToggleOptionalPath: (path: string, checked: boolean) => void;
  instanceName: string;
  onChangeInstanceName: (name: string) => void;
  autoPrepareRuntime: boolean;
  onChangeAutoPrepareRuntime: (v: boolean) => void;
  busy: boolean;
  installResult: InstallModpackResultDto_Serialize | null;
}

export function ModpackInstallPanel({
  onlineProject,
  onlineVersionsQuery,
  selectedVersionId,
  onSelectVersionId,
  localPath,
  onChangeLocalPath,
  inspecting,
  onInspectLocal,
  inspection,
  selectedOptionalPaths,
  onToggleOptionalPath,
  instanceName,
  onChangeInstanceName,
  autoPrepareRuntime,
  onChangeAutoPrepareRuntime,
  busy,
  installResult,
}: Props) {
  return (
    <>
      {onlineProject ? (
        <div className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/70 p-4">
          <div className="flex items-center gap-3">
            <RemoteIcon
              src={onlineProject.iconUrl}
              alt={onlineProject.title}
              loading="eager"
              className="h-12 w-12 shrink-0 rounded-xl border border-slate-800 bg-slate-950 object-cover"
              fallbackClassName="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl bg-slate-900 text-emerald-400"
            />
            <div>
              <div className="font-semibold text-white">
                {onlineProject.zhTitle
                  ? `${onlineProject.zhTitle} (${onlineProject.title})`
                  : onlineProject.title}
              </div>
              <div className="text-xs text-slate-400">
                作者 {onlineProject.author || "社区作者"} · 平台{" "}
                {onlineProject.platform === "modrinth" ? "Modrinth" : "CurseForge"}
              </div>
            </div>
          </div>

          <div>
            <label className="block text-xs font-medium text-slate-300">选择版本</label>
            {onlineVersionsQuery.isLoading ? (
              <div className="mt-1.5 flex items-center gap-2 text-xs text-slate-400">
                <Loader2 className="h-3.5 w-3.5 animate-spin text-emerald-400" />
                加载中...
              </div>
            ) : onlineVersionsQuery.isError ? (
              <div className="mt-1.5 flex items-center justify-between gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
                <span>获取版本列表失败</span>
                <button
                  type="button"
                  onClick={() => void onlineVersionsQuery.refetch()}
                  className="rounded-lg border border-rose-400/40 px-2 py-0.5 text-[11px]"
                >
                  重试
                </button>
              </div>
            ) : (
              <select
                value={selectedVersionId}
                disabled={busy}
                onChange={(e) => onSelectVersionId(e.target.value)}
                className="mt-1.5 w-full rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
              >
                {onlineVersionsQuery.data?.map((v) => (
                  <option key={v.versionId} value={v.versionId}>
                    [{v.releaseChannel.toUpperCase()}] {v.versionNumber} — MC{" "}
                    {v.mcVersions.slice(0, 3).join("/")} (
                    {v.loaders.map((l) => formatLoaderLabel(l)).join("/") || "整合包"})
                  </option>
                ))}
              </select>
            )}
          </div>
        </div>
      ) : (
        <div className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/70 p-4">
          <label className="block text-xs font-semibold text-slate-200">
            整合包文件（.mrpack / .zip，可直接拖入窗口）
          </label>
          <div className="flex gap-2">
            <input
              type="text"
              disabled={busy}
              value={localPath}
              onChange={(e) => onChangeLocalPath(e.target.value)}
              placeholder="输入整合包文件路径"
              className="min-w-0 flex-1 rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 placeholder:text-slate-600 focus:border-emerald-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={busy || inspecting || !localPath.trim()}
              onClick={() => onInspectLocal(localPath)}
              className="flex items-center gap-1.5 rounded-xl border border-emerald-500/40 bg-emerald-500/15 px-3.5 py-2 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
            >
              {inspecting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              读取
            </button>
          </div>

          {inspection && (
            <div className="space-y-2.5 rounded-xl border border-emerald-500/30 bg-emerald-500/5 p-3.5 text-xs">
              <div className="flex flex-wrap items-center gap-2">
                <span className="rounded-lg bg-emerald-500/20 px-2 py-0.5 font-mono text-[11px] font-semibold text-emerald-300">
                  {formatModpackFormatLabel(inspection.format)}
                </span>
                <span className="font-bold text-white">{inspection.name}</span>
                <span className="font-mono text-slate-400">v{inspection.version}</span>
              </div>
              <div className="flex flex-wrap gap-3 font-mono text-[11px] text-slate-300">
                <span>MC {inspection.mcVersion}</span>
                <span>
                  {formatLoaderLabel(
                    inspection.primaryLoader,
                    inspection.primaryLoaderVersion,
                  )}
                </span>
                <span>在线文件 {inspection.remoteFileCount}</span>
                <span>本地文件 {inspection.bundledOverrideCount}</span>
                {inspection.minMemoryMb && (
                  <span className="text-cyan-300">建议内存 {inspection.minMemoryMb} MiB</span>
                )}
              </div>

              <ModpackOptionalModsSelector
                inspection={inspection}
                selectedOptionalPaths={selectedOptionalPaths}
                busy={busy}
                onToggleOptionalPath={onToggleOptionalPath}
              />
              <ModpackWarningsBox warnings={inspection.warnings} />
            </div>
          )}
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div>
          <label className="block text-xs font-medium text-slate-300">版本名称</label>
          <input
            type="text"
            disabled={busy}
            value={instanceName}
            onChange={(e) => onChangeInstanceName(e.target.value)}
            placeholder="留空则使用整合包名称"
            className="mt-1.5 w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-100 placeholder:text-slate-600 focus:border-emerald-500 focus:outline-none"
          />
        </div>
        <div className="flex items-end pb-2">
          <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-300">
            <input
              type="checkbox"
              disabled={busy}
              checked={autoPrepareRuntime}
              onChange={(e) => onChangeAutoPrepareRuntime(e.target.checked)}
              className="h-4 w-4 accent-emerald-500"
            />
            安装后自动下载游戏文件与 Java
          </label>
        </div>
      </div>

      {installResult && (
        <div className="space-y-2 rounded-2xl border border-emerald-500/40 bg-emerald-500/10 p-4 text-xs text-emerald-200">
          <div className="flex items-center gap-2 font-semibold text-emerald-300">
            <CheckCircle2 className="h-4 w-4" />
            整合包「{installResult.instanceName}」已安装
          </div>
          <p>
            已安装 {installResult.installedCasFiles} 个模组与{" "}
            {installResult.extractedOverrides} 个配置文件。
            {!autoPrepareRuntime ? "可在启动页点击「补全文件」下载游戏本体。" : ""}
          </p>
          <ModpackWarningsBox warnings={installResult.warnings} />
        </div>
      )}
    </>
  );
}
