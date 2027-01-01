import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
  type PlatformSource,
  type ResourceKind,
  type SearchSortOrder,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { useTaskStore } from "../../stores/taskStore";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../../stores/uiStore";
import { type McIconName, McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { RemoteIcon } from "../RemoteIcon";
import { BatchStagingSlotTray } from "./BatchStagingSlotTray";
import {
  type DownloadEarTabId,
  fallbackSpriteForResourceKind,
  makeQueuedItemKey,
  type QueuedEnchantItem,
} from "./downloadTypes";
import { OpenBookInspector } from "./OpenBookInspector";
import { ParchmentCatalogList } from "./ParchmentCatalogList";
import {
  CATALOG_PAGE_SIZE,
  useCatalogSearchQuery,
} from "./useCatalogSearchQuery";
import { useEnchantingPointerGrab } from "./useEnchantingPointerGrab";

interface EnchantingDownloadStageProps {
  instances: InstanceDto_Serialize[];
  initialTab: DownloadEarTabId;
  initialTargetInstanceId: string | null;
  onClose: () => void;
  onOpenNewVersion: () => void;
  onOpenModpackOnline: (project: PlatformProjectSummaryDto_Serialize) => void;
  onOpenModpackLocal: () => void;
  onOpenBlockedSession: (sessionId: string) => void;
}

const EAR_TABS: ReadonlyArray<{
  id: DownloadEarTabId;
  label: string;
  icon: McIconName;
}> = [
  { id: "mod", label: "Mod", icon: "enchanted_book" },
  { id: "modpack", label: "整合包", icon: "chest" },
  { id: "resourcePack", label: "资源包", icon: "painting" },
  { id: "shaderPack", label: "光影", icon: "ender_eye" },
];

export function EnchantingDownloadStage({
  instances,
  initialTab,
  initialTargetInstanceId,
  onClose,
  onOpenNewVersion,
  onOpenModpackOnline,
  onOpenModpackLocal,
  onOpenBlockedSession,
}: EnchantingDownloadStageProps) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const triggerCartridgeHop = useCampStore((s) => s.triggerCartridgeHop);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [tab, setTab] = useState<DownloadEarTabId>(initialTab);
  const [platform, setPlatform] = useState<PlatformSource>("modrinth");
  const [sort, setSort] = useState<SearchSortOrder>("relevance");
  const [targetInstanceId, setTargetInstanceId] = useState<string>(
    initialTargetInstanceId ?? instances[0]?.id ?? "",
  );
  const [filterByInstance, setFilterByInstance] = useState(true);
  const [searchInput, setSearchInput] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [page, setPage] = useState(0);

  const [selectedProject, setSelectedProject] =
    useState<PlatformProjectSummaryDto_Serialize | null>(null);

  const [queuesByKind, setQueuesByKind] = useState<
    Record<Exclude<ResourceKind, "modpack">, QueuedEnchantItem[]>
  >({
    mod: [],
    resourcePack: [],
    shaderPack: [],
  });
  const [installingKeys, setInstallingKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [justInstalledKeys, setJustInstalledKeys] = useState<Set<string>>(
    () => new Set(),
  );
  const [batchInstalling, setBatchInstalling] = useState(false);
  const [batchStatusText, setBatchStatusText] = useState<string | null>(null);

  const prevInitTabRef = useRef(initialTab);
  useEffect(() => {
    if (prevInitTabRef.current !== initialTab) {
      prevInitTabRef.current = initialTab;
      setTab(initialTab);
    }
  }, [initialTab]);

  const prevInitInstRef = useRef(initialTargetInstanceId);
  useEffect(() => {
    if (
      prevInitInstRef.current !== initialTargetInstanceId &&
      initialTargetInstanceId &&
      instances.some((i) => i.id === initialTargetInstanceId)
    ) {
      prevInitInstRef.current = initialTargetInstanceId;
      setTargetInstanceId(initialTargetInstanceId);
      return;
    }
    if (targetInstanceId && !instances.some((i) => i.id === targetInstanceId)) {
      setTargetInstanceId(instances[0]?.id ?? "");
    } else if (!targetInstanceId && instances.length > 0) {
      setTargetInstanceId(instances[0]!.id);
    }
  }, [initialTargetInstanceId, instances, targetInstanceId]);

  const targetInstance =
    instances.find((i) => i.id === targetInstanceId) ?? instances[0] ?? null;

  const activeResourceKind: ResourceKind = tab;

  const searchQuery = useCatalogSearchQuery({
    platform,
    kind: activeResourceKind,
    submittedQuery,
    sort,
    page,
    filterByInstance,
    targetInstance,
  });

  // Auto-open the first result on the right Book Page when results load or switch
  useEffect(() => {
    if (!activeResourceKind) return;
    const list = searchQuery.data?.items;
    if (!list || list.length === 0) return;
    setSelectedProject((cur) => {
      if (
        cur &&
        list.some(
          (x) =>
            x.platform === cur.platform && x.projectId === cur.projectId,
        )
      ) {
        return cur;
      }
      return list[0] ?? null;
    });
  }, [activeResourceKind, searchQuery.data?.items]);

  const activeQueue = useMemo(() => {
    if (!activeResourceKind || activeResourceKind === "modpack") return [];
    return queuesByKind[activeResourceKind];
  }, [activeResourceKind, queuesByKind]);

  const queuedKeys = useMemo(
    () => new Set(activeQueue.map((q) => q.key)),
    [activeQueue],
  );

  const handlePrefetchProjectInspection = useCallback(
    (project: PlatformProjectSummaryDto_Serialize) => {
      if (!targetInstance || activeResourceKind === "modpack") return;
      const qKey = [
        "project-inspection",
        targetInstance.id,
        project.platform,
        activeResourceKind,
        project.projectId,
      ] as const;
      if (queryClient.getQueryData(qKey)) return;
      void queryClient
        .prefetchQuery({
          queryKey: qKey,
          queryFn: () =>
            commands.inspectProjectForInstanceCmd(
              targetInstance.id,
              project.platform,
              activeResourceKind,
              project.projectId,
              targetInstance.mcVersion,
              activeResourceKind === "mod" &&
                targetInstance.primaryLoader !== "vanilla"
                ? targetInstance.primaryLoader
                : null,
            ),
          staleTime: 120_000,
        })
        .catch(() => {});
    },
    [activeResourceKind, queryClient, targetInstance],
  );

  // Pre-resolve batch staging tray dependency graph in background whenever queue items change
  useEffect(() => {
    if (
      !targetInstance ||
      activeResourceKind === "modpack" ||
      activeQueue.length === 0 ||
      batchInstalling
    ) {
      return;
    }
    const timer = window.setTimeout(() => {
      void commands
        .previewBatchResourceInstallCmd(
          targetInstance.id,
          activeResourceKind,
          activeQueue.map((q) => ({
            platform: q.project.platform,
            projectId: q.project.projectId,
            titleHint: q.project.zhTitle ?? q.project.title,
            versionId: q.pinnedVersionId,
          })),
          activeResourceKind === "mod",
        )
        .catch(() => {});
    }, 250);
    return () => window.clearTimeout(timer);
  }, [activeQueue, activeResourceKind, batchInstalling, targetInstance]);

  const handleToggleQueueProject = useCallback(
    (
      project: PlatformProjectSummaryDto_Serialize,
      pinnedVersionId: string | null = null,
      pinnedVersionLabel: string | null = null,
    ) => {
      if (!activeResourceKind || activeResourceKind === "modpack") return;
      const key = makeQueuedItemKey(project.platform, project.projectId);
      setQueuesByKind((prev) => {
        const cur = prev[activeResourceKind];
        const exists = cur.some((x) => x.key === key);
        const next = exists
          ? cur.filter((x) => x.key !== key)
          : [
              ...cur,
              {
                key,
                project,
                kind: activeResourceKind,
                pinnedVersionId,
                pinnedVersionLabel,
              },
            ];
        return { ...prev, [activeResourceKind]: next };
      });
      setBatchStatusText(null);
    },
    [activeResourceKind],
  );

  const handleDropIntoTray = useCallback(
    (project: PlatformProjectSummaryDto_Serialize) => {
      if (!activeResourceKind || activeResourceKind === "modpack") return;
      const key = makeQueuedItemKey(project.platform, project.projectId);
      setSelectedProject(project);
      setQueuesByKind((prev) => {
        const cur = prev[activeResourceKind];
        if (cur.some((x) => x.key === key)) return prev;
        return {
          ...prev,
          [activeResourceKind]: [
            ...cur,
            {
              key,
              project,
              kind: activeResourceKind,
              pinnedVersionId: null,
              pinnedVersionLabel: null,
            },
          ],
        };
      });
      setBatchStatusText(null);
    },
    [activeResourceKind],
  );

  const handlePinQueuedVersion = useCallback(
    (
      project: PlatformProjectSummaryDto_Serialize,
      versionId: string,
      versionLabel: string,
    ) => {
      if (!activeResourceKind || activeResourceKind === "modpack") return;
      const key = makeQueuedItemKey(project.platform, project.projectId);
      setQueuesByKind((prev) => ({
        ...prev,
        [activeResourceKind]: prev[activeResourceKind].map((it) =>
          it.key === key
            ? { ...it, pinnedVersionId: versionId, pinnedVersionLabel: versionLabel }
            : it,
        ),
      }));
    },
    [activeResourceKind],
  );

  const grab = useEnchantingPointerGrab({
    enabled: Boolean(activeResourceKind && activeResourceKind !== "modpack"),
    onSelectProject: setSelectedProject,
    onDropIntoTray: handleDropIntoTray,
  });

  useModalEscape("enchanting-download-stage", 48, true, true, () => {
    if (grab.grabbedProject) {
      grab.cancelGrab();
      return;
    }
    onClose();
  });

  const handleInstallSingle = async (
    project: PlatformProjectSummaryDto_Serialize,
    versionId: string,
    includeDeps: boolean,
  ) => {
    if (!targetInstance || !activeResourceKind || activeResourceKind === "modpack")
      return;
    const key = makeQueuedItemKey(project.platform, project.projectId);
    setInstallingKeys((prev) => new Set(prev).add(key));
    try {
      const res = await commands.installPlatformResourceCmd({
        instanceId: targetInstance.id,
        platform: project.platform,
        kind: activeResourceKind,
        projectId: project.projectId,
        versionId,
        includeDependencies: includeDeps,
        replaceExistingRelativePath: null,
      });
      setJustInstalledKeys((prev) => new Set(prev).add(key));
      triggerCartridgeHop();
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["instance-content", targetInstance.id],
        }),
        queryClient.invalidateQueries({ queryKey: ["instances-visual-media"] }),
        queryClient.invalidateQueries({ queryKey: ["modplatform-search"] }),
      ]);
      if (res.blockedSessionId) {
        onOpenBlockedSession(res.blockedSessionId);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setInstallingKeys((prev) => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
    }
  };

  const handleInstallAllQueued = async () => {
    if (
      !targetInstance ||
      !activeResourceKind ||
      activeResourceKind === "modpack" ||
      activeQueue.length === 0
    ) {
      return;
    }
    const snapshot = [...activeQueue];
    const kindSnap = activeResourceKind;
    setBatchInstalling(true);
    setBatchStatusText("正在合并共同前置并下载...");
    try {
      const res = await commands.installBatchPlatformResourcesCmd({
        instanceId: targetInstance.id,
        kind: kindSnap,
        items: snapshot.map((q) => ({
          platform: q.project.platform,
          projectId: q.project.projectId,
          titleHint: q.project.zhTitle ?? q.project.title,
          versionId: q.pinnedVersionId,
        })),
        includeDependencies: kindSnap === "mod",
      });
      setJustInstalledKeys((prev) => {
        const next = new Set(prev);
        for (const q of snapshot) next.add(q.key);
        return next;
      });
      setQueuesByKind((prev) => ({ ...prev, [kindSnap]: [] }));
      setBatchStatusText(
        `已完成：安装 ${res.installedCount} 项${
          res.skippedAlreadyInstalled > 0
            ? `，跳过已有 ${res.skippedAlreadyInstalled} 项`
            : ""
        }`,
      );
      triggerCartridgeHop();
      await Promise.all([
        queryClient.invalidateQueries({
          queryKey: ["instance-content", targetInstance.id],
        }),
        queryClient.invalidateQueries({ queryKey: ["instances-visual-media"] }),
        queryClient.invalidateQueries({ queryKey: ["modplatform-search"] }),
      ]);
      if (res.blockedSessionId) {
        onOpenBlockedSession(res.blockedSessionId);
      }
    } catch (err) {
      setBatchStatusText(null);
      showError(normalizeCommandError(err));
    } finally {
      setBatchInstalling(false);
    }
  };

  // Live download percentage from TaskBus for active single/batch task
  const activeTask = useMemo(() => {
    for (const id of taskOrder) {
      const t = tasks[id];
      if (t && t.status === "running") return t;
    }
    return null;
  }, [taskOrder, tasks]);

  const activeTaskPct = activeTask
    ? activeTask.totalBytes > 0
      ? Math.min(100, (activeTask.completedBytes / activeTask.totalBytes) * 100)
      : activeTask.totalUnits > 0
        ? Math.min(
            100,
            (activeTask.completedUnits / activeTask.totalUnits) * 100,
          )
        : null
    : null;

  const selectedKey = selectedProject
    ? makeQueuedItemKey(selectedProject.platform, selectedProject.projectId)
    : null;
  const selectedQueuedObj = selectedKey
    ? activeQueue.find((q) => q.key === selectedKey)
    : undefined;

  const totalHits = searchQuery.data?.totalHits ?? 0;
  const totalPages = Math.max(1, Math.ceil(totalHits / CATALOG_PAGE_SIZE));

  return (
    <section
      className="mc-chest-stage mc-pixel-scope"
      role="dialog"
      aria-label="下载"
    >
      {/* 4 Creative-Mode Protruding Resource Ear-Tabs */}
      <nav className="mc-chest-ear-row" aria-label="下载分类">
        {EAR_TABS.map((t) => {
          const active = tab === t.id;
          const qCount = t.id !== "modpack" ? queuesByKind[t.id].length : 0;
          return (
            <button
              key={t.id}
              type="button"
              onClick={() => {
                grab.cancelGrab();
                setTab(t.id);
                setSelectedProject(null);
                setPage(0);
              }}
              className={`mc-chest-ear-tab ${active ? "is-active" : ""}`}
            >
              <McSpriteIcon name={t.icon} size={15} />
              <span>{t.label}</span>
              {qCount > 0 && (
                <span className="border border-[#142d5e] bg-[#2e5cb8] px-1 font-mono text-[9px] font-black text-white">
                  {qCount}
                </span>
              )}
            </button>
          );
        })}
      </nav>

      {/* Main Vanilla #C6C6C6 Frame */}
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex flex-wrap items-center justify-between gap-2 px-3.5 py-2">
          <div className="flex items-center gap-2">
            <McSpriteIcon name="enchanting_table" size={18} />
            <span className="text-sm font-black tracking-tight text-[#262626]">
              下载
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <div className="flex items-center gap-1">
              {(
                [
                  ["modrinth", "Modrinth"],
                  ["curseForge", "CurseForge"],
                ] as const
              ).map(([p, label]) => (
                <button
                  key={p}
                  type="button"
                  onClick={() => {
                    setPlatform(p);
                    setSubmittedQuery(searchInput.trim());
                    setSelectedProject(null);
                    setPage(0);
                  }}
                  className={`mc-chest-btn px-2.5 py-1 text-[11px] font-black ${
                    platform === p ? "mc-chest-btn-primary" : ""
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>

            <button
              type="button"
              onClick={onOpenModpackLocal}
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
            >
              <McSpriteIcon name="hopper" size={14} />
              <span>导入整合包</span>
            </button>

            <button
              type="button"
              onClick={onClose}
              aria-label="关闭"
              title="关闭 (Esc)"
              className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </header>

        <div className="flex min-h-0 flex-1 flex-col p-3">
          <div className="flex min-h-0 flex-1 gap-3">
            <ParchmentCatalogList
              kind={activeResourceKind}
              searchInput={searchInput}
              submittedQuery={submittedQuery}
              translatedQuery={
                searchQuery.data?.usedMcmodDict
                  ? (searchQuery.data.translatedQuery ?? null)
                  : null
              }
              sort={sort}
              page={page}
              totalHits={totalHits}
              totalPages={totalPages}
              items={searchQuery.data?.items ?? []}
              isLoading={searchQuery.isLoading}
              isFetching={searchQuery.isFetching}
              isError={searchQuery.isError}
              errorObj={searchQuery.error}
              selectedKey={selectedKey}
              queuedKeys={queuedKeys}
              installingKeys={installingKeys}
              justInstalledKeys={justInstalledKeys}
              onChangeSearchInput={setSearchInput}
              onSubmitSearch={(override) => {
                const q = (override ?? searchInput).trim();
                if (override !== undefined) setSearchInput(q);
                setSubmittedQuery(q);
                setPage(0);
              }}
              onChangeSort={(nextSort) => {
                setSort(nextSort);
                setSubmittedQuery(searchInput.trim());
                setPage(0);
              }}
              onChangePage={setPage}
              onRetry={() => void searchQuery.refetch()}
              onSelectProject={setSelectedProject}
              onHoverProject={handlePrefetchProjectInspection}
              onToggleQueueProject={(proj) => handleToggleQueueProject(proj)}
              onInstallModpack={onOpenModpackOnline}
              onRowPointerDown={grab.handleRowPointerDown}
            />

            <aside className="flex w-[288px] shrink-0 flex-col justify-between gap-2 lg:w-[330px]">
              <OpenBookInspector
                kind={activeResourceKind}
                instances={instances}
                targetInstance={targetInstance}
                filterByInstance={filterByInstance}
                project={selectedProject}
                pinnedVersionId={selectedQueuedObj?.pinnedVersionId ?? null}
                isQueued={Boolean(selectedQueuedObj)}
                isInstallingThis={Boolean(
                  selectedKey && installingKeys.has(selectedKey),
                )}
                isInstalledInTarget={Boolean(
                  selectedProject?.installedInTarget ||
                    (selectedKey && justInstalledKeys.has(selectedKey)),
                )}
                activeProgressPct={activeTaskPct}
                onChangeTargetInstance={(id) => {
                  setTargetInstanceId(id);
                  setPage(0);
                }}
                onToggleFilterByInstance={() => {
                  setFilterByInstance((v) => !v);
                  setPage(0);
                }}
                onOpenNewVersion={onOpenNewVersion}
                onToggleQueueProject={handleToggleQueueProject}
                onPinQueuedVersion={handlePinQueuedVersion}
                onInstallSingle={(proj, vid, deps) =>
                  void handleInstallSingle(proj, vid, deps)
                }
                onInstallModpack={onOpenModpackOnline}
              />

              {activeResourceKind !== "modpack" && (
                <BatchStagingSlotTray
                  kind={activeResourceKind}
                  queue={activeQueue}
                  selectedKey={selectedKey}
                  overDropZone={grab.overDropZone}
                  batchInstalling={batchInstalling}
                  batchProgressPct={activeTaskPct}
                  batchStatusText={batchStatusText}
                  hasTargetInstance={Boolean(targetInstance)}
                  onFocusQueuedItem={(item) =>
                    setSelectedProject(item.project)
                  }
                  onRemoveQueuedKey={(k) =>
                    setQueuesByKind((prev) => ({
                      ...prev,
                      [activeResourceKind]: prev[activeResourceKind].filter(
                        (x) => x.key !== k,
                      ),
                    }))
                  }
                  onClearQueue={() => {
                    setQueuesByKind((prev) => ({
                      ...prev,
                      [activeResourceKind]: [],
                    }));
                    setBatchStatusText(null);
                  }}
                  onInstallAllQueued={() => void handleInstallAllQueued()}
                />
              )}
            </aside>
          </div>
        </div>
      </div>

      {/* Floating Held Mod Sprite during Drag-to-Tray */}
      {grab.grabbedProject && (
        <div
          ref={grab.cursorSpriteRef}
          className="pointer-events-none fixed top-0 left-0 z-[95] h-10 w-10 border-2 border-black bg-[#8b8b8b] p-0.5 shadow-xl"
        >
          <RemoteIcon
            src={grab.grabbedProject.iconUrl}
            mediaKey={grab.grabbedProject.cachedIconMediaKey}
            alt={grab.grabbedProject.title}
            fallbackSprite={fallbackSpriteForResourceKind(activeResourceKind)}
            loading="eager"
            className="h-full w-full object-cover"
            fallbackClassName="flex h-full w-full items-center justify-center"
          />
        </div>
      )}
    </section>
  );
}
