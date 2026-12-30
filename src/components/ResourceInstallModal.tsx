import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  BookOpen,
  CheckCircle2,
  Download,
  Info,
  Loader2,
  Pause,
  Play,
  ShieldCheck,
  Square,
  X,
} from "lucide-react";

import {
  commands,
  type InstallPlatformResourceReportDto_Serialize,
  type InstanceDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
  type ResourceKind,
} from "../bindings";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { formatLoaderLabel } from "../utils/formatLabels";
import { RemoteIcon } from "./RemoteIcon";

interface Props {
  project: PlatformProjectSummaryDto_Serialize;
  kind: ResourceKind;
  instance: InstanceDto_Serialize;
  onClose: () => void;
  onOpenBlockedSession: (sessionId: string) => void;
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

export function ResourceInstallModal({
  project,
  kind,
  instance,
  onClose,
  onOpenBlockedSession,
}: Props) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [selectedVersionId, setSelectedVersionId] = useState<string>("");
  const [includeDeps, setIncludeDeps] = useState(kind === "mod");
  const [installing, setInstalling] = useState(false);
  const [report, setReport] = useState<InstallPlatformResourceReportDto_Serialize | null>(null);

  useModalEscape("resource-install-modal", 60, true, !installing, onClose);

  const versionsQuery = useQuery({
    queryKey: [
      "platform-versions",
      project.platform,
      project.projectId,
      instance.mcVersion,
      kind === "mod" ? instance.primaryLoader : null,
    ],
    queryFn: () =>
      commands.getPlatformProjectVersionsCmd(
        project.platform,
        project.projectId,
        instance.mcVersion,
        kind === "mod" && instance.primaryLoader !== "vanilla" ? instance.primaryLoader : null,
      ),
  });

  useEffect(() => {
    const list = versionsQuery.data;
    if (!list || list.length === 0) {
      if (selectedVersionId) setSelectedVersionId("");
      return;
    }
    if (!list.some((v) => v.versionId === selectedVersionId)) {
      const first = list[0];
      if (first) setSelectedVersionId(first.versionId);
    }
  }, [versionsQuery.data, selectedVersionId]);

  const planQuery = useQuery({
    queryKey: [
      "resource-install-plan",
      instance.id,
      project.platform,
      project.projectId,
      selectedVersionId,
      includeDeps,
    ],
    queryFn: () =>
      commands.previewResourceInstallCmd(
        instance.id,
        project.platform,
        kind,
        project.projectId,
        selectedVersionId,
        includeDeps,
      ),
    enabled: selectedVersionId.length > 0,
  });

  const expectedTaskTitle = `安装在线资源 -> ${instance.name}`;
  const activeInstallTask = installing
    ? taskOrder
        .map((id) => tasks[id])
        .find(
          (t) =>
            t &&
            (t.status === "running" || t.status === "paused" || t.status === "canceling") &&
            t.title === expectedTaskTitle,
        )
    : null;

  const handleInstall = async () => {
    if (!selectedVersionId) return;
    setInstalling(true);
    setReport(null);
    try {
      const res = await commands.installPlatformResourceCmd({
        instanceId: instance.id,
        platform: project.platform,
        kind,
        projectId: project.projectId,
        versionId: selectedVersionId,
        includeDependencies: includeDeps,
        replaceExistingRelativePath: null,
      });
      setReport(res);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["instance-content", instance.id] }),
        queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
        queryClient.invalidateQueries({ queryKey: ["modplatform-search"] }),
      ]);
      if (res.blockedSessionId) {
        onOpenBlockedSession(res.blockedSessionId);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-3xl border border-slate-800 bg-slate-900 shadow-2xl">
        {/* Header */}
        <div className="flex items-start justify-between gap-3 border-b border-slate-800 px-6 py-4">
          <div className="flex min-w-0 items-center gap-3">
            <RemoteIcon
              src={project.iconUrl}
              alt={project.title}
              loading="eager"
              className="h-12 w-12 shrink-0 rounded-2xl border border-slate-800 bg-slate-950 object-cover"
              fallbackClassName="flex h-12 w-12 shrink-0 items-center justify-center rounded-2xl border border-slate-800 bg-slate-950 text-emerald-400"
            />
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="truncate text-base font-bold text-white">
                  {project.zhTitle &&
                  project.zhTitle.toLowerCase() !== project.title.toLowerCase()
                    ? `${project.zhTitle} (${project.title})`
                    : project.title}
                </h2>
                {project.abbr && (
                  <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-emerald-300">
                    {project.abbr}
                  </span>
                )}
              </div>
              <p className="mt-0.5 text-xs text-slate-400">
                目标版本：<span className="text-slate-200">{instance.name}</span> · MC{" "}
                {instance.mcVersion} ({formatLoaderLabel(instance.primaryLoader)})
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {project.mcmodUrl && (
              <button
                type="button"
                onClick={() =>
                  commands
                    .openExternalUrl(project.mcmodUrl!)
                    .catch((e) => showError(normalizeCommandError(e)))
                }
                className="flex items-center gap-1 rounded-xl border border-cyan-500/35 bg-cyan-500/10 px-2.5 py-1.5 text-xs text-cyan-200 hover:bg-cyan-500/20"
              >
                <BookOpen className="h-3.5 w-3.5" />
                MC 百科
              </button>
            )}
            <button
              type="button"
              disabled={installing}
              onClick={onClose}
              aria-label="关闭"
              className="rounded-xl p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
            >
              <X className="h-5 w-5" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-4">
          {kind === "mod" && instance.primaryLoader === "vanilla" && (
            <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-3.5 py-2.5 text-xs text-amber-200">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
              <span>
                当前为原版，安装后请在「版本组件」中安装加载器。
              </span>
            </div>
          )}

          {project.installedInTarget && (
            <div className="flex items-start gap-2 rounded-xl border border-cyan-500/35 bg-cyan-500/10 px-3.5 py-2.5 text-xs text-cyan-200">
              <Info className="mt-0.5 h-4 w-4 shrink-0 text-cyan-400" />
              <span>
                该版本已安装（{project.installedVersion ?? "已安装"}），安装新版本将自动替换旧文件。
              </span>
            </div>
          )}

          {/* Version Selector */}
          <div>
            <label className="block text-xs font-semibold text-slate-300">选择版本</label>
            {versionsQuery.isLoading ? (
              <div className="mt-2 flex items-center gap-2 rounded-xl border border-slate-800 bg-slate-950 px-4 py-3 text-xs text-slate-400">
                <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
                加载中...
              </div>
            ) : versionsQuery.isError ? (
              <div className="mt-2 flex items-center justify-between gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-4 py-3 text-xs text-rose-200">
                <span>获取版本失败：{normalizeCommandError(versionsQuery.error).message}</span>
                <button
                  type="button"
                  onClick={() => void versionsQuery.refetch()}
                  className="shrink-0 rounded-lg border border-rose-400/40 bg-rose-500/20 px-2.5 py-1 text-[11px] font-semibold hover:bg-rose-500/30"
                >
                  重试
                </button>
              </div>
            ) : versionsQuery.data && versionsQuery.data.length > 0 ? (
              <select
                value={selectedVersionId}
                onChange={(e) => setSelectedVersionId(e.target.value)}
                disabled={installing}
                className="mt-2 w-full rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2.5 font-mono text-xs text-slate-100 focus:border-emerald-500 focus:outline-none disabled:opacity-50"
              >
                {versionsQuery.data.map((v) => {
                  const primary = v.files.find((f) => f.primary) ?? v.files[0];
                  const loaderTag =
                    v.loaders.length > 0
                      ? ` [${v.loaders.map((l) => formatLoaderLabel(l)).join("/")}]`
                      : "";
                  return (
                    <option key={v.versionId} value={v.versionId}>
                      [{v.releaseChannel.toUpperCase()}]{loaderTag} {v.versionNumber} —{" "}
                      {primary?.fileName ?? v.name} ({formatBytes(primary?.sizeBytes ?? 0)})
                    </option>
                  );
                })}
              </select>
            ) : (
              <div className="mt-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3 text-xs text-amber-200">
                暂无适配 MC {instance.mcVersion}
                {kind === "mod" ? ` (${formatLoaderLabel(instance.primaryLoader)})` : ""} 的版本。
              </div>
            )}
          </div>

          {kind === "mod" && (
            <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-300">
              <input
                type="checkbox"
                disabled={installing}
                checked={includeDeps}
                onChange={(e) => setIncludeDeps(e.target.checked)}
                className="h-4 w-4 rounded border-slate-700 bg-slate-950 accent-emerald-500"
              />
              自动安装前置
            </label>
          )}

          {/* Dependency Resolution Preview */}
          {selectedVersionId && (
            <div className="rounded-2xl border border-slate-800 bg-slate-950/70 p-4">
              <div className="flex items-center justify-between text-xs font-semibold text-slate-200">
                <span className="flex items-center gap-1.5">
                  <ShieldCheck className="h-4 w-4 text-emerald-400" />
                  将安装以下文件
                </span>
                {planQuery.isFetching && (
                  <span className="flex items-center gap-1 text-[11px] font-normal text-cyan-300">
                    <Loader2 className="h-3 w-3 animate-spin" />
                    检查前置...
                  </span>
                )}
              </div>

              {planQuery.isError && (
                <div className="mt-3 flex items-center justify-between gap-2 rounded-xl border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
                  <span>检查前置失败：{normalizeCommandError(planQuery.error).message}</span>
                  <button
                    type="button"
                    onClick={() => void planQuery.refetch()}
                    className="shrink-0 rounded-lg border border-rose-400/40 bg-rose-500/20 px-2.5 py-1 text-[11px] font-semibold hover:bg-rose-500/30"
                  >
                    重试
                  </button>
                </div>
              )}

              {planQuery.data && (
                <div className="mt-3 space-y-2">
                  {planQuery.data.items.map((item) => (
                    <div
                      key={`${item.platform}-${item.projectId}-${item.versionId}`}
                      className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 text-xs ${
                        item.alreadyInstalled
                          ? "border-emerald-500/25 bg-emerald-500/5 text-slate-400"
                          : "border-slate-800 bg-slate-900/90 text-slate-100"
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate font-semibold">
                            {item.zhTitle &&
                            item.zhTitle.toLowerCase() !== item.title.toLowerCase()
                              ? `${item.zhTitle} (${item.title})`
                              : item.title}
                          </span>
                          <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                            {item.isRoot ? "目标" : "前置"}
                          </span>
                        </div>
                        <div className="mt-0.5 truncate font-mono text-[10px] text-slate-500">
                          {item.fileName} · {formatBytes(item.sizeBytes)}
                        </div>
                      </div>
                      <div className="shrink-0">
                        {item.alreadyInstalled ? (
                          <span
                            className="rounded-lg bg-emerald-500/15 px-2 py-0.5 text-[11px] font-medium text-emerald-300"
                            title={item.matchedReason ?? "已安装"}
                          >
                            已安装
                          </span>
                        ) : item.blockedDistribution ? (
                          <span className="rounded-lg bg-amber-500/15 px-2 py-0.5 text-[11px] text-amber-300">
                            需手动下载
                          </span>
                        ) : (
                          <span className="rounded-lg bg-cyan-500/15 px-2 py-0.5 text-[11px] text-cyan-300">
                            待下载
                          </span>
                        )}
                      </div>
                    </div>
                  ))}

                  {planQuery.data.warnings.length > 0 && (
                    <div className="space-y-1 rounded-xl border border-amber-500/35 bg-amber-500/10 p-3 text-[11px] text-amber-200">
                      {planQuery.data.warnings.map((w, i) => (
                        <div key={i} className="flex items-start gap-1.5">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
                          <span>{w}</span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          {/* Inline Live Progress & Cancel Controls while installing */}
          {activeInstallTask && (
            <div className="space-y-2 rounded-2xl border border-cyan-500/35 bg-cyan-500/10 p-3.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="truncate font-semibold text-cyan-200">
                  {activeInstallTask.message || activeInstallTask.title}
                </span>
                <div className="flex shrink-0 items-center gap-1.5">
                  {activeInstallTask.status === "running" && (
                    <button
                      type="button"
                      onClick={() =>
                        commands
                          .pauseTask(activeInstallTask.taskId)
                          .catch((e) => showError(normalizeCommandError(e)))
                      }
                      className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-slate-200"
                    >
                      <Pause className="h-3 w-3" /> 暂停
                    </button>
                  )}
                  {activeInstallTask.status === "paused" && (
                    <button
                      type="button"
                      onClick={() =>
                        commands
                          .resumeTask(activeInstallTask.taskId)
                          .catch((e) => showError(normalizeCommandError(e)))
                      }
                      className="flex items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/20 px-2 py-1 text-[11px] text-emerald-200"
                    >
                      <Play className="h-3 w-3" /> 继续
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={activeInstallTask.status === "canceling"}
                    onClick={() =>
                      commands
                        .cancelTask(activeInstallTask.taskId)
                        .catch((e) => showError(normalizeCommandError(e)))
                    }
                    className="flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/20 px-2 py-1 text-[11px] text-rose-200 disabled:opacity-45"
                  >
                    {activeInstallTask.status === "canceling" ? (
                      <Loader2 className="h-3 w-3 animate-spin" />
                    ) : (
                      <Square className="h-3 w-3" />
                    )}
                    {activeInstallTask.status === "canceling" ? "正在取消..." : "取消"}
                  </button>
                </div>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
                <div
                  className="h-full bg-gradient-to-r from-emerald-400 to-cyan-400 transition-[width] duration-100"
                  style={{
                    width: `${(
                      activeInstallTask.totalBytes > 0
                        ? Math.min(
                            100,
                            (activeInstallTask.completedBytes / activeInstallTask.totalBytes) * 100,
                          )
                        : activeInstallTask.totalUnits > 0
                          ? Math.min(
                              100,
                              (activeInstallTask.completedUnits / activeInstallTask.totalUnits) *
                                100,
                            )
                          : 12
                    ).toFixed(1)}%`,
                  }}
                />
              </div>
            </div>
          )}

          {report && (
            <div className="space-y-2 rounded-2xl border border-emerald-500/40 bg-emerald-500/10 p-4 text-xs text-emerald-200">
              <div className="flex items-center gap-2 font-semibold text-emerald-300">
                <CheckCircle2 className="h-4 w-4" />
                安装完成
              </div>
              <p>
                已安装 {report.installedCount} 项
                {report.skippedAlreadyInstalled > 0 ? ` · 跳过已有 ${report.skippedAlreadyInstalled} 项` : ""}
                {report.queuedForExit > 0 ? ` · 退出游戏后生效 ${report.queuedForExit} 项` : ""}
                {report.migratedShaderConfig ? " · 已迁移光影配置" : ""}
              </p>
              {report.warnings.length > 0 && (
                <div className="space-y-1 rounded-xl border border-amber-500/35 bg-amber-500/10 p-2.5 text-[11px] text-amber-200">
                  {report.warnings.map((w, i) => (
                    <div key={i} className="flex items-start gap-1.5">
                      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
                      <span>{w}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex items-center justify-end gap-2 border-t border-slate-800 px-6 py-3.5">
          <button
            type="button"
            disabled={installing}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            {report ? "关闭" : "取消"}
          </button>
          {!report && (
            <button
              type="button"
              disabled={installing || !selectedVersionId || versionsQuery.isLoading}
              onClick={handleInstall}
              className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-5 py-2 text-xs font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              {installing ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {installing ? "安装中..." : "安装"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
