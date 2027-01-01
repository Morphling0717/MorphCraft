import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, Check, Loader2, Plus } from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
  type ResourceKind,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { RemoteIcon } from "../RemoteIcon";
import {
  fallbackSpriteForResourceKind,
  formatDownloadsCompact,
} from "./downloadTypes";

interface OpenBookInspectorProps {
  kind: ResourceKind;
  instances: InstanceDto_Serialize[];
  targetInstance: InstanceDto_Serialize | null;
  filterByInstance: boolean;
  project: PlatformProjectSummaryDto_Serialize | null;
  pinnedVersionId: string | null;
  isQueued: boolean;
  isInstallingThis: boolean;
  isInstalledInTarget: boolean;
  activeProgressPct: number | null;
  onChangeTargetInstance: (instanceId: string) => void;
  onToggleFilterByInstance: () => void;
  onOpenNewVersion: () => void;
  onToggleQueueProject: (
    project: PlatformProjectSummaryDto_Serialize,
    versionId: string | null,
    versionLabel: string | null,
  ) => void;
  onPinQueuedVersion: (
    project: PlatformProjectSummaryDto_Serialize,
    versionId: string,
    versionLabel: string,
  ) => void;
  onInstallSingle: (
    project: PlatformProjectSummaryDto_Serialize,
    versionId: string,
    includeDeps: boolean,
  ) => void;
  onInstallModpack: (project: PlatformProjectSummaryDto_Serialize) => void;
}

export function OpenBookInspector({
  kind,
  instances,
  targetInstance,
  filterByInstance,
  project,
  pinnedVersionId,
  isQueued,
  isInstallingThis,
  isInstalledInTarget,
  activeProgressPct,
  onChangeTargetInstance,
  onToggleFilterByInstance,
  onOpenNewVersion,
  onToggleQueueProject,
  onPinQueuedVersion,
  onInstallSingle,
  onInstallModpack,
}: OpenBookInspectorProps) {
  const showError = useUiStore((s) => s.showError);
  const [selectedVersionId, setSelectedVersionId] = useState<string>("");
  const [includeDeps, setIncludeDeps] = useState(true);

  const projectIdentity = project
    ? `${project.platform}:${project.projectId}:${kind}`
    : "empty";

  const inspectionQuery = useQuery({
    queryKey: [
      "project-inspection",
      targetInstance?.id ?? null,
      project?.platform ?? null,
      kind,
      project?.projectId ?? null,
    ],
    queryFn: () =>
      commands.inspectProjectForInstanceCmd(
        targetInstance!.id,
        project!.platform,
        kind,
        project!.projectId,
        targetInstance?.mcVersion ?? null,
        kind === "mod" &&
          targetInstance &&
          targetInstance.primaryLoader !== "vanilla"
          ? targetInstance.primaryLoader
          : null,
      ),
    enabled: Boolean(project) && kind !== "modpack" && Boolean(targetInstance),
    staleTime: 120_000,
  });

  const versionsList = inspectionQuery.data?.versions;
  const recommendedVersionId =
    inspectionQuery.data?.recommendedVersionId ?? null;

  useEffect(() => {
    if (!versionsList || versionsList.length === 0) {
      setSelectedVersionId("");
      return;
    }
    if (
      pinnedVersionId &&
      versionsList.some((v) => v.versionId === pinnedVersionId)
    ) {
      setSelectedVersionId(pinnedVersionId);
      return;
    }
    setSelectedVersionId((cur) => {
      if (versionsList.some((v) => v.versionId === cur)) return cur;
      if (
        recommendedVersionId &&
        versionsList.some((v) => v.versionId === recommendedVersionId)
      ) {
        return recommendedVersionId;
      }
      return versionsList[0]?.versionId ?? "";
    });
  }, [pinnedVersionId, projectIdentity, recommendedVersionId, versionsList]);

  const canReuseBundledPlan = Boolean(
    inspectionQuery.data?.defaultInstallPlan &&
      selectedVersionId &&
      selectedVersionId === recommendedVersionId &&
      (kind !== "mod" || includeDeps),
  );

  const customPlanQuery = useQuery({
    queryKey: [
      "resource-install-plan",
      targetInstance?.id ?? null,
      project?.platform ?? null,
      project?.projectId ?? null,
      selectedVersionId,
      includeDeps,
    ],
    queryFn: () =>
      commands.previewResourceInstallCmd(
        targetInstance!.id,
        project!.platform,
        kind,
        project!.projectId,
        selectedVersionId,
        includeDeps && kind === "mod",
      ),
    enabled:
      Boolean(project) &&
      kind !== "modpack" &&
      Boolean(targetInstance) &&
      selectedVersionId.length > 0 &&
      !canReuseBundledPlan,
    staleTime: 60_000,
  });

  const resolvedPlan = canReuseBundledPlan
    ? inspectionQuery.data?.defaultInstallPlan
    : customPlanQuery.data;

  const selectedVerObj = versionsList?.find(
    (v) => v.versionId === selectedVersionId,
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      {/* Top Zone: Enchanting Altar Target Version Slot */}
      {kind !== "modpack" && (
        <div className="mc-chest-well flex items-center justify-between gap-2 p-2">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <div className="mc-staging-slot !h-8 !w-8">
              <McSpriteIcon name="grass_block" size={20} />
            </div>
            <div className="min-w-0 flex-1">
              <div className="text-[10px] font-bold text-[#555555]">
                安装到版本
              </div>
              {instances.length > 0 ? (
                <select
                  aria-label="选择目标版本"
                  value={targetInstance?.id ?? ""}
                  onChange={(e) => onChangeTargetInstance(e.target.value)}
                  className="w-full cursor-pointer truncate bg-transparent text-xs font-black text-[#1a1a1a] outline-none"
                >
                  {instances.map((inst) => (
                    <option key={inst.id} value={inst.id}>
                      {inst.name} · MC {inst.mcVersion} (
                      {formatLoaderLabel(inst.primaryLoader)})
                    </option>
                  ))}
                </select>
              ) : (
                <button
                  type="button"
                  onClick={onOpenNewVersion}
                  className="text-xs font-black text-[#2a641c] underline"
                >
                  新建游戏版本 →
                </button>
              )}
            </div>
          </div>

          {targetInstance && (
            <button
              type="button"
              onClick={onToggleFilterByInstance}
              title={
                filterByInstance
                  ? "当前仅显示兼容该版本的资源，点击查看全部版本"
                  : "当前显示全部版本，点击按目标版本过滤"
              }
              className={`mc-chest-chip shrink-0 px-2 py-1 text-[10px] font-extrabold ${
                filterByInstance ? "is-active" : ""
              }`}
            >
              {filterByInstance ? "仅看兼容" : "不限版本"}
            </button>
          )}
        </div>
      )}

      {/* Middle Zone: Official book.png Leather-Bound Open Parchment Book */}
      <div className="mc-open-book flex min-h-0 flex-1 flex-col">
        <div
          key={projectIdentity}
          className="mc-open-book-page flex min-h-0 flex-1 flex-col justify-between gap-2 p-2.5"
        >
          {!project ? (
            <div className="flex flex-1 flex-col items-center justify-center p-4 text-center">
              <McSpriteIcon name="book" size={28} className="mb-2" />
              <p className="text-xs font-extrabold text-[#5a3f28]">
                在左侧选择项目查看详情
              </p>
            </div>
          ) : (
            <>
              <div className="mc-book-scrollbar flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto pr-1">
                {/* Book Header */}
                <div className="flex items-start justify-between gap-2 border-b border-[#cbb68c] pb-2">
                  <div className="flex min-w-0 items-center gap-2">
                    <div className="h-10 w-10 shrink-0 overflow-hidden border-2 border-[#754728] bg-[#d8c49b] p-0.5">
                      <RemoteIcon
                        src={project.iconUrl}
                        mediaKey={project.cachedIconMediaKey}
                        alt={project.title}
                        fallbackSprite={fallbackSpriteForResourceKind(kind)}
                        loading="eager"
                        className="h-full w-full object-cover"
                        fallbackClassName="flex h-full w-full items-center justify-center"
                      />
                    </div>
                    <div className="min-w-0">
                      <div className="line-clamp-2 text-xs leading-snug font-black text-[#26170c]">
                        {project.zhTitle ?? project.title}
                      </div>
                      {project.zhTitle &&
                        project.zhTitle.toLowerCase() !==
                          project.title.toLowerCase() && (
                          <div className="truncate font-mono text-[10px] font-bold text-[#6e543c]">
                            {project.title}
                          </div>
                        )}
                    </div>
                  </div>

                  {project.mcmodUrl && (
                    <button
                      type="button"
                      onClick={() =>
                        commands
                          .openExternalUrl(project.mcmodUrl!)
                          .catch((e) => showError(normalizeCommandError(e)))
                      }
                      className="mc-chest-btn shrink-0 px-2 py-0.5 text-[10px] font-extrabold"
                    >
                      百科
                    </button>
                  )}
                </div>

                {/* Full Unclamped Description */}
                <div className="text-[11px] leading-relaxed font-semibold text-[#3f2b1a]">
                  {project.zhSummary ?? project.summary}
                </div>

                <div className="flex flex-wrap items-center gap-1.5 font-mono text-[10px] font-bold text-[#6e543c]">
                  <span>下载 {formatDownloadsCompact(project.downloads)}</span>
                  {project.loaders.map((l) => (
                    <span
                      key={l}
                      className="border border-[#b39869] bg-[#ead9b5] px-1"
                    >
                      {formatLoaderLabel(l)}
                    </span>
                  ))}
                </div>

                {kind !== "modpack" && !targetInstance && (
                  <div className="mc-book-well p-2.5 text-xs font-bold">
                    <p>当前还没有已安装的游戏版本。</p>
                    <button
                      type="button"
                      onClick={onOpenNewVersion}
                      className="mc-chest-btn mc-chest-btn-primary mt-2 w-full py-1.5 text-xs font-black"
                    >
                      新建游戏版本
                    </button>
                  </div>
                )}

                {kind !== "modpack" && targetInstance && (
                  <div className="space-y-2 border-t border-[#cbb68c] pt-2">
                    {kind === "mod" &&
                      targetInstance.primaryLoader === "vanilla" && (
                        <div className="flex items-start gap-1.5 border border-[#b47b1d] bg-[#f2dfb0] p-1.5 text-[10px] font-bold text-[#5e3a04]">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                          <span>
                            当前为原版，安装后需在主界面「组件」加装加载器。
                          </span>
                        </div>
                      )}

                    {/* Version Picker */}
                    <div>
                      <div className="mb-1 flex items-center justify-between text-[11px] font-extrabold text-[#26170c]">
                        <span>选择版本</span>
                        {inspectionQuery.isFetching && (
                          <Loader2 className="h-3 w-3 animate-spin text-[#6e543c]" />
                        )}
                      </div>

                      {inspectionQuery.isLoading ? (
                        <div className="mc-book-well px-2.5 py-2 text-[11px] font-bold">
                          正在加载兼容版本...
                        </div>
                      ) : inspectionQuery.isError ? (
                        <div className="mc-book-well flex items-center justify-between gap-2 px-2.5 py-1.5 text-[11px] font-bold text-[#8f1d1d]">
                          <span className="truncate">
                            {normalizeCommandError(inspectionQuery.error).message}
                          </span>
                          <button
                            type="button"
                            onClick={() => void inspectionQuery.refetch()}
                            className="mc-chest-btn shrink-0 px-2 py-0.5 text-[10px]"
                          >
                            重试
                          </button>
                        </div>
                      ) : versionsList && versionsList.length > 0 ? (
                        <select
                          aria-label="选择资源版本"
                          value={selectedVersionId}
                          onChange={(e) => {
                            const vid = e.target.value;
                            setSelectedVersionId(vid);
                            const vObj = versionsList.find(
                              (x) => x.versionId === vid,
                            );
                            if (isQueued && vObj) {
                              onPinQueuedVersion(
                                project,
                                vid,
                                vObj.versionNumber,
                              );
                            }
                          }}
                          className="mc-book-field w-full cursor-pointer px-2 py-1.5 font-mono text-[11px] font-bold"
                        >
                          {versionsList.map((v) => {
                            const primary =
                              v.files.find((f) => f.primary) ?? v.files[0];
                            const loaderTag =
                              v.loaders.length > 0
                                ? `[${v.loaders.map((l) => formatLoaderLabel(l)).join("/")}] `
                                : "";
                            return (
                              <option key={v.versionId} value={v.versionId}>
                                {loaderTag}
                                {v.versionNumber} (
                                {formatBytes(primary?.sizeBytes ?? 0)})
                              </option>
                            );
                          })}
                        </select>
                      ) : (
                        <div className="mc-book-well px-2.5 py-2 text-[11px] font-bold text-[#7c3f06]">
                          暂无兼容 MC {targetInstance.mcVersion} 的版本
                        </div>
                      )}
                    </div>

                    {kind === "mod" && (
                      <label className="flex cursor-pointer items-center gap-1.5 text-[11px] font-extrabold text-[#26170c]">
                        <input
                          type="checkbox"
                          checked={includeDeps}
                          onChange={(e) => setIncludeDeps(e.target.checked)}
                          className="h-3.5 w-3.5 accent-[#3c8527]"
                        />
                        <span>自动安装前置</span>
                      </label>
                    )}

                    {/* Compact Dependency Preview on the Book Page */}
                    {selectedVersionId && resolvedPlan && (
                      <div className="space-y-1">
                        <div className="text-[10px] font-extrabold text-[#6e543c]">
                          文件与前置 ({resolvedPlan.items.length})
                        </div>
                        {resolvedPlan.items.map((dep) => (
                          <div
                            key={`${dep.platform}:${dep.projectId}:${dep.versionId}`}
                            className="mc-book-well flex items-center justify-between gap-1.5 px-2 py-1 text-[10px] font-bold"
                          >
                            <span className="truncate">
                              {dep.zhTitle ?? dep.title}
                              {!dep.isRoot ? " (前置)" : ""}
                            </span>
                            <span
                              className={`shrink-0 font-extrabold ${
                                dep.alreadyInstalled
                                  ? "text-[#2a641c]"
                                  : dep.blockedDistribution
                                    ? "text-[#9a5b06]"
                                    : "text-[#1d4e89]"
                              }`}
                            >
                              {dep.alreadyInstalled
                                ? "已安装"
                                : dep.blockedDistribution
                                  ? "手动"
                                  : formatBytes(dep.sizeBytes)}
                            </span>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>

              {/* Inline Green XP Progress Bar when installing */}
              {isInstallingThis && (
                <div className="space-y-1 pt-1">
                  <div className="flex items-center justify-between text-[10px] font-extrabold text-[#2a641c]">
                    <span>正在下载并安装...</span>
                    {activeProgressPct !== null && (
                      <span className="font-mono">
                        {Math.round(activeProgressPct)}%
                      </span>
                    )}
                  </div>
                  <div className="mc-xp-bar">
                    <div
                      className="mc-xp-bar-fill"
                      style={{
                        width: `${Math.max(10, activeProgressPct ?? 25)}%`,
                      }}
                    />
                  </div>
                </div>
              )}

              {/* Bottom Book Page Action Buttons */}
              <div className="flex items-center gap-1.5 border-t border-[#cbb68c] pt-2">
                {kind === "modpack" ? (
                  <button
                    type="button"
                    onClick={() => onInstallModpack(project)}
                    className="mc-chest-btn mc-chest-btn-primary w-full py-2 text-xs font-black"
                  >
                    安装整合包
                  </button>
                ) : (
                  targetInstance && (
                    <>
                      <button
                        type="button"
                        disabled={
                          isInstallingThis ||
                          !selectedVersionId ||
                          inspectionQuery.isLoading
                        }
                        onClick={() =>
                          onInstallSingle(
                            project,
                            selectedVersionId,
                            includeDeps && kind === "mod",
                          )
                        }
                        className="mc-chest-btn mc-chest-btn-primary flex-1 py-1.5 text-xs font-black"
                      >
                        {isInstallingThis
                          ? "安装中..."
                          : isInstalledInTarget
                            ? "更换版本"
                            : "安装"}
                      </button>

                      <button
                        type="button"
                        disabled={
                          versionsList !== undefined &&
                          versionsList.length === 0
                        }
                        onClick={() =>
                          onToggleQueueProject(
                            project,
                            selectedVerObj?.versionId ?? null,
                            selectedVerObj?.versionNumber ?? null,
                          )
                        }
                        className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1.5 text-xs font-extrabold"
                      >
                        {isQueued ? (
                          <>
                            <Check className="h-3.5 w-3.5" />
                            <span>移出</span>
                          </>
                        ) : (
                          <>
                            <Plus className="h-3.5 w-3.5" />
                            <span>加入待装</span>
                          </>
                        )}
                      </button>
                    </>
                  )
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
