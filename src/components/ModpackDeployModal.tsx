import { useCallback, useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, Download, FileArchive, Loader2, X } from "lucide-react";

import {
  commands,
  type InstallModpackResultDto_Serialize,
  type InstallModpackSource,
  type InstanceDto_Serialize,
  type LocalModpackInspectionDto_Serialize,
  type ModpackUpdatePlanDto_Serialize,
  type ModpackUpdateResultDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
} from "../bindings";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { ModpackInstallPanel } from "./modpack/ModpackInstallPanel";
import { ModpackActiveTaskBar } from "./modpack/ModpackSharedWidgets";
import { ModpackUpdatePanel } from "./modpack/ModpackUpdatePanel";

export type ModpackDeployModalInit =
  | { kind: "installLocal"; archivePath?: string }
  | { kind: "installOnline"; project: PlatformProjectSummaryDto_Serialize }
  | { kind: "updateInstance"; instance: InstanceDto_Serialize; localArchivePath?: string };

interface Props {
  init: ModpackDeployModalInit;
  allInstances: InstanceDto_Serialize[];
  droppedArchiveEvent?: { seq: number; path: string } | null;
  onClose: () => void;
  onDeployedInstance: (instanceId: string) => void;
  onOpenBlockedSession: (sessionId: string) => void;
}

export function ModpackDeployModal({
  init,
  allInstances,
  droppedArchiveEvent,
  onClose,
  onDeployedInstance,
  onOpenBlockedSession,
}: Props) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [mode, setMode] = useState<"install" | "update">(
    init.kind === "updateInstance" ? "update" : "install",
  );
  const [installSourceMode, setInstallSourceMode] = useState<"online" | "local">(
    init.kind === "installOnline" ? "online" : "local",
  );
  const [localPath, setLocalPath] = useState(
    init.kind === "installLocal"
      ? (init.archivePath ?? "")
      : init.kind === "updateInstance"
        ? (init.localArchivePath ?? "")
        : "",
  );
  const [inspection, setInspection] = useState<LocalModpackInspectionDto_Serialize | null>(null);
  const [inspecting, setInspecting] = useState(false);

  const [instanceName, setInstanceName] = useState(
    init.kind === "installOnline" ? (init.project.zhTitle ?? init.project.title) : "",
  );
  const [selectedVersionId, setSelectedVersionId] = useState("");
  const [selectedOptionalPaths, setSelectedOptionalPaths] = useState<string[] | null>(null);
  const [autoPrepareRuntime, setAutoPrepareRuntime] = useState(true);

  const [targetInstanceId, setTargetInstanceId] = useState(
    init.kind === "updateInstance" ? init.instance.id : (allInstances[0]?.id ?? ""),
  );
  const [updateSourceTab, setUpdateSourceTab] = useState<"online" | "local">(
    init.kind === "updateInstance" && init.localArchivePath
      ? "local"
      : init.kind === "updateInstance" && init.instance.modpackMeta?.platform
        ? "online"
        : "local",
  );
  const [selectedUpdateVersionId, setSelectedUpdateVersionId] = useState("");
  const [previewPlan, setPreviewPlan] = useState<ModpackUpdatePlanDto_Serialize | null>(null);
  const [previewing, setPreviewing] = useState(false);

  const [busy, setBusy] = useState(false);
  const [installResult, setInstallResult] = useState<InstallModpackResultDto_Serialize | null>(
    null,
  );
  const [updateResult, setUpdateResult] = useState<ModpackUpdateResultDto_Serialize | null>(null);

  const targetInstance =
    allInstances.find((i) => i.id === targetInstanceId) ??
    (init.kind === "updateInstance" ? init.instance : null);

  useModalEscape("modpack-deploy-modal", 60, true, !busy, onClose);

  const onlineVersionsQuery = useQuery({
    queryKey: [
      "modpack-online-versions",
      init.kind === "installOnline" ? init.project.platform : null,
      init.kind === "installOnline" ? init.project.projectId : null,
    ],
    queryFn: () => {
      if (init.kind !== "installOnline") return Promise.resolve([]);
      return commands.getPlatformProjectVersionsCmd(
        init.project.platform,
        init.project.projectId,
        null,
        null,
      );
    },
    enabled: init.kind === "installOnline",
  });

  useEffect(() => {
    const list = onlineVersionsQuery.data;
    if (list && list.length > 0 && !selectedVersionId) {
      const first = list[0];
      if (first) setSelectedVersionId(first.versionId);
    }
  }, [onlineVersionsQuery.data, selectedVersionId]);

  const updateCheckQuery = useQuery({
    queryKey: ["instance-modpack-updates", targetInstance?.id],
    queryFn: () => commands.checkInstanceModpackUpdatesCmd(targetInstance!.id),
    enabled: mode === "update" && Boolean(targetInstance?.id) && updateSourceTab === "online",
  });

  useEffect(() => {
    const list = updateCheckQuery.data?.availableVersions;
    if (!list || list.length === 0) {
      setSelectedUpdateVersionId("");
      return;
    }
    if (!list.some((v) => v.versionId === selectedUpdateVersionId)) {
      const preferred = updateCheckQuery.data?.latestVersion ?? list[0];
      if (preferred) setSelectedUpdateVersionId(preferred.versionId);
    }
  }, [updateCheckQuery.data, selectedUpdateVersionId]);

  const handleInspectLocal = useCallback(
    async (rawPath: string) => {
      const clean = rawPath.trim().replace(/^"(.*)"$/, "$1");
      if (!clean) return;
      setInspecting(true);
      setInspection(null);
      setPreviewPlan(null);
      try {
        const info = await commands.inspectLocalModpackCmd(clean);
        setInspection(info);
        setLocalPath(clean);
        setInstanceName((prev) => (prev.trim() ? prev : info.name));
        setSelectedOptionalPaths(
          info.optionalFiles.length > 0
            ? info.optionalFiles.filter((f) => f.defaultSelected).map((f) => f.path)
            : null,
        );
      } catch (err) {
        showError(normalizeCommandError(err));
      } finally {
        setInspecting(false);
      }
    },
    [showError],
  );

  useEffect(() => {
    if (init.kind === "installLocal" && init.archivePath) {
      void handleInspectLocal(init.archivePath);
    } else if (init.kind === "updateInstance" && init.localArchivePath) {
      void handleInspectLocal(init.localArchivePath);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!droppedArchiveEvent || busy) return;
    if (mode === "update") {
      setUpdateSourceTab("local");
    } else {
      setInstallSourceMode("local");
    }
    setInstallResult(null);
    setUpdateResult(null);
    void handleInspectLocal(droppedArchiveEvent.path);
  }, [droppedArchiveEvent, busy, mode, handleInspectLocal]);

  const activePackTask = busy
    ? taskOrder
        .map((id) => tasks[id])
        .find(
          (t) =>
            t &&
            (t.status === "running" || t.status === "paused" || t.status === "canceling") &&
            (t.kind === "installModpack" || t.title.includes("整合包")),
        )
    : null;

  const handleToggleOptionalPath = (optPath: string, checked: boolean) => {
    setPreviewPlan(null);
    setSelectedOptionalPaths((prev) => {
      const base = prev ?? [];
      return checked ? [...base, optPath] : base.filter((p) => p !== optPath);
    });
  };

  const buildUpdateSource = (): InstallModpackSource | null => {
    if (updateSourceTab === "local") {
      const clean = localPath.trim().replace(/^"(.*)"$/, "$1");
      if (!clean) return null;
      return { kind: "localArchive", archivePath: clean };
    }
    const meta = updateCheckQuery.data?.meta ?? targetInstance?.modpackMeta;
    if (meta?.platform && meta.projectId && selectedUpdateVersionId) {
      return {
        kind: "onlinePlatform",
        platform: meta.platform,
        projectId: meta.projectId,
        versionId: selectedUpdateVersionId,
      };
    }
    return null;
  };

  const handlePreviewUpdate = async () => {
    if (!targetInstance) return;
    const source = buildUpdateSource();
    if (!source) return;
    setPreviewing(true);
    setPreviewPlan(null);
    try {
      const plan = await commands.previewModpackUpdateCmd({
        instanceId: targetInstance.id,
        source,
        selectedOptionalPaths:
          updateSourceTab === "local" && inspection?.optionalFiles.length
            ? (selectedOptionalPaths ?? [])
            : null,
      });
      setPreviewPlan(plan);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setPreviewing(false);
    }
  };

  const isOnlineInstall = installSourceMode === "online" && init.kind === "installOnline";

  const handleInstallModpack = async () => {
    let source: InstallModpackSource;
    if (isOnlineInstall) {
      if (!selectedVersionId) return;
      source = {
        kind: "onlinePlatform",
        platform: init.project.platform,
        projectId: init.project.projectId,
        versionId: selectedVersionId,
      };
    } else {
      const clean = localPath.trim().replace(/^"(.*)"$/, "$1");
      if (!clean) return;
      source = { kind: "localArchive", archivePath: clean };
    }

    setBusy(true);
    try {
      const res = await commands.installModpackAsInstanceCmd({
        source,
        instanceName: instanceName.trim() || null,
        selectedOptionalPaths:
          !isOnlineInstall && inspection?.optionalFiles.length
            ? (selectedOptionalPaths ?? [])
            : null,
        autoPrepareRuntime,
      });
      setInstallResult(res);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["instances"] }),
        queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
        queryClient.invalidateQueries({ queryKey: ["java-runtimes"] }),
        queryClient.invalidateQueries({ queryKey: ["modplatform-search"] }),
      ]);
      onDeployedInstance(res.instanceId);
      if (res.blockedSessionId) {
        onOpenBlockedSession(res.blockedSessionId);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleExecuteUpdate = async () => {
    if (!targetInstance) return;
    const source = buildUpdateSource();
    if (!source) return;
    setBusy(true);
    try {
      const res = await commands.executeModpackUpdateCmd({
        instanceId: targetInstance.id,
        source,
        selectedOptionalPaths:
          updateSourceTab === "local" && inspection?.optionalFiles.length
            ? (selectedOptionalPaths ?? [])
            : null,
        autoPrepareRuntime,
      });
      setUpdateResult(res);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["instances"] }),
        queryClient.invalidateQueries({ queryKey: ["instance-content", targetInstance.id] }),
        queryClient.invalidateQueries({ queryKey: ["instance-components", targetInstance.id] }),
        queryClient.invalidateQueries({ queryKey: ["instance-snapshots", targetInstance.id] }),
        queryClient.invalidateQueries({
          queryKey: ["instance-modpack-updates", targetInstance.id],
        }),
        queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
        queryClient.invalidateQueries({ queryKey: ["java-runtimes"] }),
        queryClient.invalidateQueries({ queryKey: ["modplatform-search"] }),
      ]);
      if (res.blockedSessionId) {
        onOpenBlockedSession(res.blockedSessionId);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-[60] flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[90vh] w-full max-w-3xl flex-col overflow-hidden rounded-3xl border border-slate-800 bg-slate-900 shadow-2xl">
        <div className="flex items-center justify-between gap-3 border-b border-slate-800 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-emerald-500/15 text-emerald-400">
              {mode === "install" ? (
                <FileArchive className="h-5 w-5" />
              ) : (
                <ArrowUpCircle className="h-5 w-5" />
              )}
            </div>
            <h2 className="text-base font-bold text-white">
              {mode === "install" ? "导入整合包" : "更新整合包"}
            </h2>
          </div>

          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            aria-label="关闭"
            className="rounded-xl p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        {init.kind === "installLocal" &&
          allInstances.length > 0 &&
          !installResult &&
          !updateResult && (
            <div className="flex items-center gap-2 border-b border-slate-800/80 bg-slate-950/60 px-6 py-2.5 text-xs">
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setMode("install");
                  setPreviewPlan(null);
                }}
                className={`rounded-xl px-3.5 py-1.5 font-semibold transition ${
                  mode === "install"
                    ? "bg-emerald-500/20 text-emerald-300 ring-1 ring-emerald-500/40"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                安装为新版本
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setMode("update");
                  setUpdateSourceTab("local");
                  setPreviewPlan(null);
                }}
                className={`rounded-xl px-3.5 py-1.5 font-semibold transition ${
                  mode === "update"
                    ? "bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-500/40"
                    : "text-slate-400 hover:text-slate-200"
                }`}
              >
                更新已有版本
              </button>
            </div>
          )}

        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-4">
          {mode === "install" ? (
            <ModpackInstallPanel
              onlineProject={isOnlineInstall ? init.project : null}
              onlineVersionsQuery={onlineVersionsQuery}
              selectedVersionId={selectedVersionId}
              onSelectVersionId={setSelectedVersionId}
              localPath={localPath}
              onChangeLocalPath={(p) => {
                setLocalPath(p);
                setInspection(null);
                setSelectedOptionalPaths(null);
              }}
              inspecting={inspecting}
              onInspectLocal={(p) => void handleInspectLocal(p)}
              inspection={inspection}
              selectedOptionalPaths={selectedOptionalPaths}
              onToggleOptionalPath={handleToggleOptionalPath}
              instanceName={instanceName}
              onChangeInstanceName={setInstanceName}
              autoPrepareRuntime={autoPrepareRuntime}
              onChangeAutoPrepareRuntime={setAutoPrepareRuntime}
              busy={busy}
              installResult={installResult}
            />
          ) : (
            <ModpackUpdatePanel
              allInstances={allInstances}
              targetInstanceId={targetInstanceId}
              targetInstance={targetInstance}
              onSelectTargetInstanceId={(id) => {
                setTargetInstanceId(id);
                setSelectedUpdateVersionId("");
                setPreviewPlan(null);
              }}
              updateSourceTab={updateSourceTab}
              onSelectUpdateSourceTab={(tab) => {
                setUpdateSourceTab(tab);
                setPreviewPlan(null);
              }}
              updateCheckQuery={updateCheckQuery}
              selectedUpdateVersionId={selectedUpdateVersionId}
              onSelectUpdateVersionId={(id) => {
                setSelectedUpdateVersionId(id);
                setPreviewPlan(null);
              }}
              localPath={localPath}
              onChangeLocalPath={(p) => {
                setLocalPath(p);
                setInspection(null);
                setSelectedOptionalPaths(null);
                setPreviewPlan(null);
              }}
              inspecting={inspecting}
              onInspectLocal={(p) => void handleInspectLocal(p)}
              inspection={inspection}
              selectedOptionalPaths={selectedOptionalPaths}
              onToggleOptionalPath={handleToggleOptionalPath}
              previewing={previewing}
              onPreviewUpdate={() => void handlePreviewUpdate()}
              previewPlan={previewPlan}
              autoPrepareRuntime={autoPrepareRuntime}
              onChangeAutoPrepareRuntime={setAutoPrepareRuntime}
              busy={busy}
              updateResult={updateResult}
            />
          )}

          {activePackTask && <ModpackActiveTaskBar activePackTask={activePackTask} />}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-800 px-6 py-3.5">
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            {installResult || updateResult ? "完成" : "取消"}
          </button>

          {mode === "install" && !installResult && (
            <button
              type="button"
              disabled={busy || (isOnlineInstall ? !selectedVersionId : !localPath.trim())}
              onClick={handleInstallModpack}
              className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-5 py-2 text-xs font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              {busy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              {busy ? "安装中..." : "安装整合包"}
            </button>
          )}

          {mode === "update" && !updateResult && (
            <button
              type="button"
              disabled={busy || !previewPlan}
              onClick={handleExecuteUpdate}
              className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-5 py-2 text-xs font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              {busy ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <ArrowUpCircle className="h-3.5 w-3.5" />
              )}
              {busy ? "更新中..." : "开始更新"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
