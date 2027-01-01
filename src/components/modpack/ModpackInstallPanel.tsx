import type { UseQueryResult } from "@tanstack/react-query";
import { Loader2, RefreshCw } from "lucide-react";

import type {
  InstallModpackResultDto_Serialize,
  LocalModpackInspectionDto_Serialize,
  PlatformProjectSummaryDto_Serialize,
  PlatformVersionDto_Serialize,
} from "../../bindings";
import {
  formatLoaderLabel,
  formatModpackFormatLabel,
} from "../../utils/formatLabels";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { RemoteIcon } from "../RemoteIcon";
import {
  ModpackOptionalModsSelector,
  ModpackWarningsBox,
} from "./ModpackSharedWidgets";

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
        <div className="mc-chest-well space-y-3 p-3.5 text-[#262626]">
          <div className="flex items-center gap-3">
            <div className="mc-face-slot h-12 w-12 shrink-0 overflow-hidden p-0.5">
              <RemoteIcon
                src={onlineProject.iconUrl}
                alt={onlineProject.title}
                fallbackSprite="chest"
                loading="eager"
                className="h-full w-full object-cover"
                fallbackClassName="flex h-full w-full items-center justify-center"
              />
            </div>
            <div className="min-w-0">
              <div className="truncate text-sm font-black text-[#1a1a1a]">
                {onlineProject.zhTitle
                  ? `${onlineProject.zhTitle} (${onlineProject.title})`
                  : onlineProject.title}
              </div>
              <div className="text-xs font-bold text-[#404040]">
                作者 {onlineProject.author || "社区作者"} · 平台{" "}
                {onlineProject.platform === "modrinth"
                  ? "Modrinth"
                  : "CurseForge"}
              </div>
            </div>
          </div>

          <div>
            <label className="block text-xs font-black text-[#1a1a1a]">
              选择版本
            </label>
            {onlineVersionsQuery.isLoading ? (
              <div className="mt-1.5 flex items-center gap-2 text-xs font-bold text-[#404040]">
                <Loader2 className="h-3.5 w-3.5 animate-spin text-[#2a641c]" />
                <span>加载中...</span>
              </div>
            ) : onlineVersionsQuery.isError ? (
              <div className="mt-1.5 flex items-center justify-between gap-2 border-2 border-[#6e1f1f] bg-[#ebc8c8] px-3 py-2 text-xs font-bold text-[#4a1212]">
                <span>获取版本列表失败</span>
                <button
                  type="button"
                  onClick={() => void onlineVersionsQuery.refetch()}
                  className="mc-chest-btn px-2.5 py-0.5 text-[11px] font-extrabold"
                >
                  重试
                </button>
              </div>
            ) : (
              <select
                value={selectedVersionId}
                disabled={busy}
                onChange={(e) => onSelectVersionId(e.target.value)}
                className="mc-chest-input mt-1.5 w-full cursor-pointer px-3 py-1.5 font-mono text-xs font-bold outline-none"
              >
                {onlineVersionsQuery.data?.map((v) => (
                  <option key={v.versionId} value={v.versionId}>
                    [{v.releaseChannel.toUpperCase()}] {v.versionNumber} — MC{" "}
                    {v.mcVersions.slice(0, 3).join("/")} (
                    {v.loaders.map((l) => formatLoaderLabel(l)).join("/") ||
                      "整合包"}
                    )
                  </option>
                ))}
              </select>
            )}
          </div>
        </div>
      ) : (
        <div className="mc-chest-well space-y-3 p-3.5 text-[#262626]">
          <label className="block text-xs font-black text-[#1a1a1a]">
            整合包文件
          </label>
          <div className="flex gap-2">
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
              className="mc-chest-btn inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-extrabold"
            >
              {inspecting ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
              <span>读取</span>
            </button>
          </div>

          {inspection && (
            <div className="mc-slab-inset space-y-2.5 p-3 text-xs">
              <div className="flex flex-wrap items-center gap-2">
                <span className="border border-[#1d4d13] bg-[#3c8527] px-2 py-0.5 font-mono text-[11px] font-black text-white">
                  {formatModpackFormatLabel(inspection.format)}
                </span>
                <span className="font-black text-[#1a1a1a]">
                  {inspection.name}
                </span>
                <span className="font-mono font-bold text-[#404040]">
                  v{inspection.version}
                </span>
              </div>
              <div className="flex flex-wrap gap-3 font-mono text-[11px] font-bold text-[#262626]">
                <span>MC {inspection.mcVersion}</span>
                <span>
                  {formatLoaderLabel(
                    inspection.primaryLoader,
                    inspection.primaryLoaderVersion,
                  )}
                </span>
                <span>模组 {inspection.remoteFileCount}</span>
                <span>自带文件 {inspection.bundledOverrideCount}</span>
                {inspection.minMemoryMb && (
                  <span className="text-[#1d4e89]">
                    建议内存 {inspection.minMemoryMb} MiB
                  </span>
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

      <div className="mc-chest-well grid grid-cols-1 gap-3 p-3.5 sm:grid-cols-2">
        <div>
          <label className="block text-xs font-black text-[#1a1a1a]">
            版本名称
          </label>
          <input
            type="text"
            disabled={busy}
            value={instanceName}
            onChange={(e) => onChangeInstanceName(e.target.value)}
            placeholder="留空则使用整合包名称"
            className="mc-chest-input mt-1.5 w-full px-3 py-1.5 text-xs font-bold outline-none placeholder:text-[#9a9a9a]"
          />
        </div>
        <div className="flex items-end pb-1.5">
          <label className="flex cursor-pointer items-center gap-2 text-xs font-extrabold text-[#1f1f1f]">
            <input
              type="checkbox"
              disabled={busy}
              checked={autoPrepareRuntime}
              onChange={(e) => onChangeAutoPrepareRuntime(e.target.checked)}
              className="h-4 w-4 accent-[#3c8527]"
            />
            <span>安装后自动下载游戏文件与 Java</span>
          </label>
        </div>
      </div>

      {installResult && (
        <div className="space-y-2 border-2 border-[#2a641c] bg-[#cfe6c8] p-3.5 text-xs text-[#194010]">
          <div className="flex items-center gap-2 font-black">
            <McSpriteIcon name="emerald" size={16} />
            <span>整合包「{installResult.instanceName}」已安装</span>
          </div>
          <p className="font-bold">
            已安装 {installResult.installedCasFiles} 个模组与{" "}
            {installResult.extractedOverrides} 个配置文件。
            {!autoPrepareRuntime
              ? "可在启动页点击「补全文件」下载游戏本体。"
              : ""}
          </p>
          <ModpackWarningsBox warnings={installResult.warnings} />
        </div>
      )}
    </>
  );
}
