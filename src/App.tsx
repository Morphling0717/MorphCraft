import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type InstanceVisualMediaDto_Serialize,
  type TaskSnapshot_Serialize,
} from "./bindings";
import { CampStationNameplates } from "./camp-ui/CampStationNameplates";
import { CampWorkbenchDrawer } from "./camp-ui/CampWorkbenchDrawer";
import { FirstLaunchInitModal } from "./camp-ui/FirstLaunchInitModal";
import { HotbarCartridgeBar } from "./camp-ui/HotbarCartridgeBar";
import { RightHeroPedestalHud } from "./camp-ui/RightHeroPedestalHud";
import { BasecampSceneCanvas } from "./camp3d/BasecampSceneCanvas";
import { EnvironmentBanner } from "./components/EnvironmentBanner";
import type { ModpackDeployModalInit } from "./components/ModpackDeployModal";
import { StickyKeysBanner } from "./components/StickyKeysBanner";
import { TaskQueuePanel } from "./components/TaskQueuePanel";
import { type NavTab, useAppSubscriptions } from "./hooks/useAppSubscriptions";
import { useGlobalFileDrop } from "./hooks/useGlobalFileDrop";
import { useSpatialShortcuts } from "./hooks/useSpatialShortcuts";
import { AppOverlayStack } from "./shell/AppOverlayStack";
import { FramelessWindowChrome } from "./shell/FramelessWindowChrome";
import { type CampStationId, useCampStore } from "./stores/campStore";
import { useTaskStore } from "./stores/taskStore";
import { normalizeCommandError, useUiStore } from "./stores/uiStore";
import { formatLoaderLabel } from "./utils/formatLabels";

export function App() {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const reducedMotion = useUiStore((s) => s.reducedMotion);
  const activeError = useUiStore((s) => s.activeError);
  const activeCrashReport = useUiStore((s) => s.activeCrashReport);
  const stickyKeysDismissed = useUiStore((s) => s.stickyKeysDismissed);
  const setGeekMode = useUiStore((s) => s.setGeekMode);
  const setReducedMotion = useUiStore((s) => s.setReducedMotion);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);
  const showError = useUiStore((s) => s.showError);

  const triggerSkinSpin = useCampStore((s) => s.triggerSkinSpin);

  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [nav, setNav] = useState<NavTab>("launchpad");
  const [selectedInstanceId, setSelectedInstanceId] = useState<string | null>(
    null,
  );
  const [showNewModal, setShowNewModal] = useState(false);
  const [modpackModalInit, setModpackModalInit] =
    useState<ModpackDeployModalInit | null>(null);
  const [droppedModpackArchive, setDroppedModpackArchive] = useState<{
    seq: number;
    path: string;
  } | null>(null);
  const [blockedSessionId, setBlockedSessionId] = useState<string | null>(null);
  const [blockedSessionMinimized, setBlockedSessionMinimized] = useState(false);
  const [componentsModalInstanceId, setComponentsModalInstanceId] = useState<
    string | null
  >(null);
  const [contentModalState, setContentModalState] = useState<{
    instanceId: string;
    tab?: "mods" | "packs" | "snapshots";
  } | null>(null);
  const [settingsModalInstanceId, setSettingsModalInstanceId] = useState<
    string | null
  >(null);
  const [confirmDeleteInstanceId, setConfirmDeleteInstanceId] = useState<
    string | null
  >(null);
  const [deletingInstance, setDeletingInstance] = useState(false);
  const [logDrawerInstanceId, setLogDrawerInstanceId] = useState<string | null>(
    null,
  );
  const [taskDrawerOpen, setTaskDrawerOpen] = useState(false);
  const [launchingIds, setLaunchingIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [diagnosingInstId, setDiagnosingInstId] = useState<string | null>(null);

  const prefsHydratedRef = useRef(false);
  const prevMinimizedCompletedRef = useRef(0);

  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
    retry: false,
  });
  const instancesQuery = useQuery({
    queryKey: ["instances"],
    queryFn: () => commands.listInstances(),
    refetchInterval: 3000,
  });
  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
  });
  const inputGuardGlobalQuery = useQuery({
    queryKey: ["input-guard-status", null],
    queryFn: () => commands.getInputGuardStatusCmd(null),
  });

  const allInstances = instancesQuery.data ?? [];
  const selectedInstance =
    allInstances.find((i) => i.id === selectedInstanceId) ??
    allInstances[0] ??
    null;
  const activeAccount =
    accountsQuery.data?.find((a) => a.isDefault) ??
    accountsQuery.data?.[0] ??
    null;

  const visualBootstrapQuery = useQuery({
    queryKey: ["visual-bootstrap-status"],
    queryFn: () => commands.getVisualBootstrapStatusCmd(),
    staleTime: Infinity,
  });
  const visualBootstrapReady = visualBootstrapQuery.data?.ready === true;

  const mcTexturesQuery = useQuery({
    queryKey: ["mc-native-textures", selectedInstance?.id ?? null],
    queryFn: () =>
      commands.getMcNativeTexturesCmd(selectedInstance?.id ?? null),
    enabled: visualBootstrapReady,
    staleTime: 60_000,
  });
  const visualMediaQuery = useQuery({
    queryKey: ["instances-visual-media"],
    queryFn: () => commands.listInstancesVisualMediaCmd(),
    refetchInterval: 6000,
  });
  const skinAvatarQuery = useQuery({
    queryKey: ["account-skin-avatar", activeAccount?.id ?? null],
    queryFn: () => commands.getAccountSkinAvatarCmd(activeAccount?.id ?? null),
    enabled: visualBootstrapReady,
    staleTime: 120_000,
  });
  const stageVisualsReady =
    visualBootstrapReady &&
    Boolean(mcTexturesQuery.data) &&
    Boolean(skinAvatarQuery.data);

  const visualMediaById = useMemo(() => {
    const map = new Map<string, InstanceVisualMediaDto_Serialize>();
    for (const item of visualMediaQuery.data ?? []) {
      map.set(item.instanceId, item);
    }
    return map;
  }, [visualMediaQuery.data]);

  const activeDownloadTask = useMemo<TaskSnapshot_Serialize | null>(() => {
    for (const id of taskOrder) {
      const t = tasks[id];
      if (t && (t.status === "running" || t.status === "canceling")) {
        return t;
      }
    }
    return null;
  }, [taskOrder, tasks]);

  const handleOpenModpackModal = useCallback((init: ModpackDeployModalInit) => {
    setModpackModalInit(init);
  }, []);

  const p2pRoomState = useAppSubscriptions({
    geekMode,
    onSelectInstance: setSelectedInstanceId,
    onNavigate: setNav,
    onOpenModpackModal: handleOpenModpackModal,
  });

  useEffect(() => {
    if (diagQuery.data && !prefsHydratedRef.current) {
      prefsHydratedRef.current = true;
      setGeekMode(diagQuery.data.geekMode);
      setReducedMotion(diagQuery.data.reducedMotion);
    }
  }, [diagQuery.data, setGeekMode, setReducedMotion]);

  useEffect(() => {
    const list = instancesQuery.data;
    if (!list || list.length === 0) return;
    if (!selectedInstanceId || !list.some((i) => i.id === selectedInstanceId)) {
      const first = list[0];
      if (first) setSelectedInstanceId(first.id);
    }
  }, [instancesQuery.data, selectedInstanceId]);

  const findInst = (id: string | null) =>
    id ? (allInstances.find((i) => i.id === id) ?? null) : null;
  const componentsModalInstance = findInst(componentsModalInstanceId);
  const contentModalInstance = findInst(contentModalState?.instanceId ?? null);
  const settingsModalInstance = findInst(settingsModalInstanceId);
  const confirmDeleteInstance = findInst(confirmDeleteInstanceId);
  const logDrawerInstance = findInst(logDrawerInstanceId);

  const hasBlockingOverlay = Boolean(
    !stageVisualsReady ||
      activeError ||
      activeCrashReport ||
      showNewModal ||
      modpackModalInit ||
      (blockedSessionId && !blockedSessionMinimized) ||
      componentsModalInstance ||
      contentModalInstance ||
      settingsModalInstance ||
      confirmDeleteInstance ||
      logDrawerInstance,
  );

  useSpatialShortcuts({
    hasBlockingOverlay,
    nav,
    instances: allInstances,
    selectedInstanceId: selectedInstance?.id ?? null,
    onSelectInstance: setSelectedInstanceId,
    onOpenNewModal: () => setShowNewModal(true),
    onOpenLocalModpack: () => setModpackModalInit({ kind: "installLocal" }),
    onOpenChestMods: (instId) =>
      setContentModalState({ instanceId: instId, tab: "mods" }),
  });

  const minimizedBlockedQuery = useQuery({
    queryKey: ["blocked-session", blockedSessionId],
    queryFn: () => commands.getBlockedDownloadsStateCmd(blockedSessionId!),
    enabled: Boolean(blockedSessionId) && blockedSessionMinimized,
    refetchInterval: (q) => {
      const data = q.state.data;
      if (!data || data.allCaptured || data.canceled) return false;
      return 1200;
    },
  });

  useEffect(() => {
    prevMinimizedCompletedRef.current = 0;
  }, [blockedSessionId]);

  useEffect(() => {
    const data = minimizedBlockedQuery.data;
    if (!blockedSessionMinimized || !data) return;
    if (
      data.completedCount > prevMinimizedCompletedRef.current ||
      data.allCaptured
    ) {
      if (
        data.completedCount === prevMinimizedCompletedRef.current &&
        prevMinimizedCompletedRef.current > 0
      ) {
        return;
      }
      prevMinimizedCompletedRef.current = Math.max(
        data.completedCount,
        data.allCaptured ? 1 : 0,
      );
      void queryClient.invalidateQueries({ queryKey: ["instances"] });
      void queryClient.invalidateQueries({
        queryKey: ["instances-visual-media"],
      });
      void queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
      void queryClient.invalidateQueries({ queryKey: ["modplatform-search"] });
      if (data.instanceId) {
        void queryClient.invalidateQueries({
          queryKey: ["instance-content", data.instanceId],
        });
      }
    }
  }, [blockedSessionMinimized, minimizedBlockedQuery.data, queryClient]);

  const {
    dragHoverPaths,
    dragPreviews,
    importingOverlay,
    globalImportToast,
    setGlobalImportToast,
  } = useGlobalFileDrop({
    nav,
    targetInstance: contentModalInstance ?? selectedInstance,
    activeAccountId: activeAccount?.id ?? null,
    blockedSessionId,
    blockedSessionMinimized,
    modpackModalOpen: modpackModalInit !== null,
    onDroppedModpackArchiveIntoOpenModal: (path) =>
      setDroppedModpackArchive({ seq: Date.now(), path }),
    onOpenModpackModal: handleOpenModpackModal,
    onEquippedDroppedSkin: triggerSkinSpin,
  });

  const handleDiscoverYggdrasilUri = async (uriOrUrl: string) => {
    try {
      await commands.discoverYggdrasilServer(uriOrUrl.trim());
      await queryClient.invalidateQueries({ queryKey: ["yggdrasil-servers"] });
      setNav("accounts");
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  const handleWindowDrop = async (e: React.DragEvent<HTMLDivElement>) => {
    const uriText =
      e.dataTransfer.getData("text/uri-list") ||
      e.dataTransfer.getData("text/plain") ||
      "";
    if (uriText.trim().startsWith("authlib-injector:yggdrasil-server:")) {
      e.preventDefault();
      await handleDiscoverYggdrasilUri(uriText);
    }
  };

  const handleActivateCampStation = useCallback(
    (station: CampStationId) => {
      switch (station) {
        case "crafting":
          setShowNewModal(true);
          break;
        case "chest":
          if (selectedInstance) {
            setContentModalState({
              instanceId: selectedInstance.id,
              tab: "mods",
            });
          } else {
            setShowNewModal(true);
          }
          break;
        case "enchanting":
          setNav("marketplace");
          break;
        case "portal":
          setNav("multiplayer");
          break;
        case "redstone":
          setNav("settings");
          break;
      }
    },
    [selectedInstance],
  );

  const handleLaunch = async (inst: InstanceDto_Serialize) => {
    const effectiveAccountId = inst.boundAccountId ?? activeAccount?.id ?? null;
    if (!effectiveAccountId) {
      setNav("accounts");
      showError({
        code: "E_NO_ACCOUNT",
        title: "请先添加账号",
        message: "当前没有可用账号，已跳转到账号页。",
        suggestion: "添加离线账号或登录正版账号后即可启动游戏。",
        technicalDetail: null,
        recoverable: true,
      });
      return;
    }

    setLaunchingIds((prev) => new Set(prev).add(inst.id));
    try {
      await commands.launchInstance(inst.id, effectiveAccountId);
      await queryClient.invalidateQueries({ queryKey: ["instances"] });
      if (geekMode) {
        setLogDrawerInstanceId(inst.id);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setLaunchingIds((prev) => {
        const next = new Set(prev);
        next.delete(inst.id);
        return next;
      });
    }
  };

  const handleDeleteInstance = async (inst: InstanceDto_Serialize) => {
    setDeletingInstance(true);
    try {
      await commands.deleteInstance(inst.id);
      if (logDrawerInstanceId === inst.id) setLogDrawerInstanceId(null);
      if (settingsModalInstanceId === inst.id) setSettingsModalInstanceId(null);
      if (componentsModalInstanceId === inst.id)
        setComponentsModalInstanceId(null);
      if (contentModalState?.instanceId === inst.id) setContentModalState(null);
      if (globalImportToast?.instanceId === inst.id) setGlobalImportToast(null);
      if (minimizedBlockedQuery.data?.instanceId === inst.id) {
        setBlockedSessionId(null);
        setBlockedSessionMinimized(false);
      }
      setConfirmDeleteInstanceId(null);
      await queryClient.invalidateQueries({ queryKey: ["instances"] });
      await queryClient.invalidateQueries({
        queryKey: ["instances-visual-media"],
      });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setDeletingInstance(false);
    }
  };

  const handleDiagnoseInstance = async (inst: InstanceDto_Serialize) => {
    setDiagnosingInstId(inst.id);
    try {
      setActiveCrashReport(await commands.diagnoseInstanceLogsCmd(inst.id));
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setDiagnosingInstId(null);
    }
  };

  const selectedMedia = selectedInstance
    ? visualMediaById.get(selectedInstance.id)
    : undefined;
  const selectedLoaderLabel = selectedInstance
    ? formatLoaderLabel(
        selectedInstance.primaryLoader,
        selectedInstance.primaryLoaderVersion,
      )
    : "Vanilla";
  const isP2pActive = p2pRoomState.role !== "none";
  const hasRunningGame = allInstances.some((i) => i.isRunning);

  return (
    <div
      className="mc-camp-root"
      onDragOver={(e) => {
        if (
          e.dataTransfer.types.includes("text/uri-list") ||
          e.dataTransfer.types.includes("text/plain")
        ) {
          e.preventDefault();
        }
      }}
      onDrop={handleWindowDrop}
    >
      <FramelessWindowChrome />

      {visualBootstrapQuery.data?.ready === false && (
        <FirstLaunchInitModal
          onInitialized={() => {
            void queryClient.invalidateQueries({
              queryKey: ["visual-bootstrap-status"],
            });
          }}
        />
      )}

      {stageVisualsReady && (
        <>
          <BasecampSceneCanvas
            texturesKey={mcTexturesQuery.data?.sourceLabel ?? "boot"}
            blocks={mcTexturesQuery.data?.blocks ?? []}
            selectedLoaderLabel={selectedLoaderLabel}
            skinDataUrl={skinAvatarQuery.data?.skinDataUrl ?? null}
            capeDataUrl={skinAvatarQuery.data?.capeDataUrl ?? null}
            slimArms={skinAvatarQuery.data?.slimArms ?? false}
            nav={nav}
            chestModalOpen={Boolean(contentModalInstance)}
            isDownloading={Boolean(activeDownloadTask)}
            isP2pActive={isP2pActive}
            hasActiveCrash={Boolean(activeCrashReport)}
            isGameRunning={hasRunningGame}
            reducedMotion={reducedMotion}
            onActivateStation={handleActivateCampStation}
          />

          <CampStationNameplates
            visible={nav === "launchpad"}
            modCount={selectedMedia?.modCount ?? 0}
            worldCount={selectedMedia?.worldCount ?? 0}
            p2pActive={isP2pActive}
            onActivateStation={handleActivateCampStation}
          />
        </>
      )}

      {/* Safety & StickyKeys Alerts */}
      {(Boolean(
        diagQuery.data && diagQuery.data.safetyReport.issues.length > 0,
      ) ||
        Boolean(
          inputGuardGlobalQuery.data?.isWindows &&
            inputGuardGlobalQuery.data.fiveShiftStickyKeysEnabled &&
            !stickyKeysDismissed,
        )) && (
        <div className="mc-pixel-scope pointer-events-auto fixed top-11 left-4 z-25 max-w-xl space-y-2">
          {diagQuery.data && diagQuery.data.safetyReport.issues.length > 0 && (
            <EnvironmentBanner report={diagQuery.data.safetyReport} />
          )}
          <StickyKeysBanner
            visible={Boolean(
              inputGuardGlobalQuery.data?.isWindows &&
                inputGuardGlobalQuery.data.fiveShiftStickyKeysEnabled &&
                !stickyKeysDismissed,
            )}
          />
        </div>
      )}

      {/* Left-Sliding Pixel-Mechanical Workbench Drawer (keeps Right 3D Character visible!) */}
      {nav !== "launchpad" && (
        <CampWorkbenchDrawer
          nav={nav}
          instances={allInstances}
          selectedInstanceId={selectedInstance?.id ?? null}
          activeAccountId={activeAccount?.id ?? null}
          p2pRoomState={p2pRoomState}
          onNavigate={setNav}
          onOpenModpackOnline={(project) =>
            setModpackModalInit({ kind: "installOnline", project })
          }
          onOpenModpackLocal={() =>
            setModpackModalInit({ kind: "installLocal" })
          }
          onOpenBlockedSession={(sid) => {
            setBlockedSessionId(sid);
            setBlockedSessionMinimized(false);
          }}
          onLaunchedP2pInstance={(instId) => {
            setSelectedInstanceId(instId);
            if (geekMode) {
              setLogDrawerInstanceId(instId);
            }
          }}
        />
      )}

      {stageVisualsReady && (
        <>
          <HotbarCartridgeBar
            visible={nav === "launchpad"}
            instances={allInstances}
            selectedInstance={selectedInstance}
            visualMediaById={visualMediaById}
            onSelectInstance={setSelectedInstanceId}
            onOpenNewModal={() => setShowNewModal(true)}
            onOpenLocalModpack={() =>
              setModpackModalInit({ kind: "installLocal" })
            }
            onRequestDeleteInstance={setConfirmDeleteInstanceId}
          />

          <RightHeroPedestalHud
            selectedInstance={selectedInstance}
            activeAccount={activeAccount}
            characterName={skinAvatarQuery.data?.characterName ?? "Steve"}
            activeDownloadTask={activeDownloadTask}
            activeCrashReport={activeCrashReport}
            p2pRoomState={p2pRoomState}
            launching={
              selectedInstance ? launchingIds.has(selectedInstance.id) : false
            }
            diagnosing={
              selectedInstance ? diagnosingInstId === selectedInstance.id : false
            }
            geekMode={geekMode}
            taskDrawerOpen={taskDrawerOpen}
            onToggleTaskDrawer={() => setTaskDrawerOpen((v) => !v)}
            onOpenAccounts={() => setNav("accounts")}
            onOpenMultiplayer={() => setNav("multiplayer")}
            onOpenCrashReport={() => {
              if (selectedInstance) void handleDiagnoseInstance(selectedInstance);
            }}
            onLaunch={(inst) => void handleLaunch(inst)}
            onStop={(inst) =>
              void commands
                .stopInstance(inst.id)
                .then(() =>
                  queryClient.invalidateQueries({ queryKey: ["instances"] }),
                )
                .catch((e) => showError(normalizeCommandError(e)))
            }
            onInstallRuntime={(inst) =>
              void commands
                .installVanillaInstance(inst.id)
                .then(() =>
                  queryClient.invalidateQueries({ queryKey: ["instances"] }),
                )
                .catch((e) => showError(normalizeCommandError(e)))
            }
            onOpenNewModal={() => setShowNewModal(true)}
            onOpenMods={(id) =>
              setContentModalState({ instanceId: id, tab: "mods" })
            }
            onOpenComponents={setComponentsModalInstanceId}
            onOpenSettings={setSettingsModalInstanceId}
            onOpenFolder={(inst) =>
              void commands
                .openInstanceFolder(inst.id, null)
                .catch((e) => showError(normalizeCommandError(e)))
            }
            onOpenLogs={setLogDrawerInstanceId}
            onDiagnose={(inst) => void handleDiagnoseInstance(inst)}
            onUpdateModpack={(inst) =>
              setModpackModalInit({ kind: "updateInstance", instance: inst })
            }
          />
        </>
      )}

      {/* Expandable Task Queue Drawer */}
      {taskDrawerOpen && (
        <div className="mc-slab mc-pixel-scope pointer-events-auto fixed right-[336px] bottom-4 z-35 w-full max-w-lg p-3">
          <div className="mb-2 flex items-center justify-between border-b border-white/15 pb-1.5">
            <span className="text-xs font-black">后台任务队列</span>
            <button
              type="button"
              onClick={() => setTaskDrawerOpen(false)}
              className="mc-btn-3d flex h-6 w-6 items-center justify-center"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <TaskQueuePanel />
        </div>
      )}

      {/* Domain Modals, Drag-and-Drop Overlay & Live Log Console */}
      <AppOverlayStack
        nav={nav}
        allInstances={allInstances}
        targetInstanceName={
          (contentModalInstance ?? selectedInstance)?.name ?? null
        }
        activeCrashReport={activeCrashReport}
        showNewModal={showNewModal}
        componentsModalInstance={componentsModalInstance}
        contentModalInstance={contentModalInstance}
        contentModalInitialTab={contentModalState?.tab}
        modpackModalInit={modpackModalInit}
        droppedModpackArchive={droppedModpackArchive}
        blockedSessionId={blockedSessionId}
        blockedSessionMinimized={blockedSessionMinimized}
        minimizedBlockedData={minimizedBlockedQuery.data}
        settingsModalInstance={settingsModalInstance}
        confirmDeleteInstance={confirmDeleteInstance}
        deletingInstance={deletingInstance}
        logDrawerInstance={logDrawerInstance}
        dragHoverPaths={dragHoverPaths}
        dragPreviews={dragPreviews}
        importingOverlay={importingOverlay}
        globalImportToast={globalImportToast}
        onDismissCrashReport={() => setActiveCrashReport(null)}
        onOpenLogs={(instId) => setLogDrawerInstanceId(instId)}
        onCloseLogs={() => setLogDrawerInstanceId(null)}
        onCloseNewModal={() => setShowNewModal(false)}
        onCreatedInstance={async (id) => {
          await queryClient.invalidateQueries({ queryKey: ["instances"] });
          await queryClient.invalidateQueries({
            queryKey: ["instances-visual-media"],
          });
          setSelectedInstanceId(id);
          setNav("launchpad");
        }}
        onCloseComponentsModal={() => setComponentsModalInstanceId(null)}
        onOpenComponentsModal={setComponentsModalInstanceId}
        onCloseContentModal={() => setContentModalState(null)}
        onOpenModsModal={(id) =>
          setContentModalState({ instanceId: id, tab: "mods" })
        }
        onOpenMarketplaceFromContent={(instId) => {
          setSelectedInstanceId(instId);
          setContentModalState(null);
          setNav("marketplace");
        }}
        onOpenModpackUpdateFromContent={(inst) => {
          setContentModalState(null);
          setModpackModalInit({ kind: "updateInstance", instance: inst });
        }}
        onCloseModpackModal={() => setModpackModalInit(null)}
        onDeployedModpackInstance={(newId) => {
          setSelectedInstanceId(newId);
          setNav("launchpad");
        }}
        onOpenBlockedSession={(sid) => {
          setBlockedSessionId(sid);
          setBlockedSessionMinimized(false);
        }}
        onSetBlockedMinimized={setBlockedSessionMinimized}
        onCloseBlockedSession={() => {
          setBlockedSessionId(null);
          setBlockedSessionMinimized(false);
        }}
        onCloseSettingsModal={() => setSettingsModalInstanceId(null)}
        onCancelDeleteInstance={() => setConfirmDeleteInstanceId(null)}
        onConfirmDeleteInstance={(inst) => void handleDeleteInstance(inst)}
        onDismissGlobalImportToast={() => setGlobalImportToast(null)}
      />
    </div>
  );
}

export default App;
