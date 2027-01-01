import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type InstanceVisualMediaDto_Serialize,
  type TaskSnapshot_Serialize,
} from "./bindings";
import { CampStationNameplates } from "./camp-ui/CampStationNameplates";
import { HotbarCartridgeBar } from "./camp-ui/HotbarCartridgeBar";
import { RightHeroPedestalHud } from "./camp-ui/RightHeroPedestalHud";
import { BasecampSceneCanvas } from "./camp3d/BasecampSceneCanvas";
import type { AccountLoginTab } from "./components/account-stage/PlayerWardrobeAccountStage";
import type { DownloadEarTabId } from "./components/download-stage/downloadTypes";
import type { InitialChestTabProp } from "./components/instance-content/chestTypes";
import type { ModpackDeployModalInit } from "./components/ModpackDeployModal";
import { type NavTab, useAppSubscriptions } from "./hooks/useAppSubscriptions";
import { useBootAndPrewarm } from "./hooks/useBootAndPrewarm";
import { useGlobalFileDrop } from "./hooks/useGlobalFileDrop";
import { useInstanceActions } from "./hooks/useInstanceActions";
import { useMinimizedBlockedSync } from "./hooks/useMinimizedBlockedSync";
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
  const previewSkinOverride = useCampStore((s) => s.previewSkinOverride);

  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const [nav, setNav] = useState<NavTab>("launchpad");
  const [accountStageTab, setAccountStageTab] = useState<
    AccountLoginTab | undefined
  >(undefined);
  const [selectedInstanceId, setSelectedInstanceId] = useState<string | null>(null);
  const [newVersionStageOpen, setNewVersionStageOpen] = useState(false);
  const [downloadStageTab, setDownloadStageTab] = useState<DownloadEarTabId>("mod");
  const [modpackModalInit, setModpackModalInit] =
    useState<ModpackDeployModalInit | null>(null);
  const [droppedModpackArchive, setDroppedModpackArchive] = useState<{
    seq: number;
    path: string;
  } | null>(null);
  const [blockedSessionId, setBlockedSessionId] = useState<string | null>(null);
  const [blockedSessionMinimized, setBlockedSessionMinimized] = useState(false);
  const [componentsModalInstanceId, setComponentsModalInstanceId] = useState<string | null>(null);
  const [contentModalState, setContentModalState] = useState<{
    instanceId: string;
    tab?: InitialChestTabProp;
  } | null>(null);
  const [settingsModalInstanceId, setSettingsModalInstanceId] = useState<string | null>(null);
  const [confirmDeleteInstanceId, setConfirmDeleteInstanceId] = useState<string | null>(null);
  const [logDrawerInstanceId, setLogDrawerInstanceId] = useState<string | null>(null);
  const [taskDrawerOpen, setTaskDrawerOpen] = useState(false);

  const prefsHydratedRef = useRef(false);
  const prevNavRef = useRef<NavTab>("launchpad");

  const handleInitialBootInstance = useCallback((initialId: string) => {
    setSelectedInstanceId((cur) => cur ?? initialId);
  }, []);
  const bootReady = useBootAndPrewarm({
    selectedInstanceId,
    onInitialInstance: handleInitialBootInstance,
  });

  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
    enabled: bootReady,
    staleTime: 60_000,
    retry: false,
  });
  const instancesQuery = useQuery({
    queryKey: ["instances"],
    queryFn: () => commands.listInstances(),
    enabled: bootReady,
    staleTime: 30_000,
  });
  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
    enabled: bootReady,
    staleTime: 60_000,
  });
  const inputGuardGlobalQuery = useQuery({
    queryKey: ["input-guard-status", null],
    queryFn: () => commands.getInputGuardStatusCmd(null),
    enabled: bootReady,
    staleTime: 120_000,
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
    enabled: bootReady,
    staleTime: Infinity,
  });
  const visualBootstrapReady = visualBootstrapQuery.data?.ready === true;

  const mcTexturesQuery = useQuery({
    queryKey: ["mc-native-textures", selectedInstance?.id ?? null],
    queryFn: () =>
      commands.getMcNativeTexturesCmd(selectedInstance?.id ?? null),
    enabled: bootReady && visualBootstrapReady,
    staleTime: 60_000,
  });
  const visualMediaQuery = useQuery({
    queryKey: ["instances-visual-media"],
    queryFn: () => commands.listInstancesVisualMediaCmd(),
    enabled: bootReady,
    staleTime: 30_000,
  });
  const skinAvatarQuery = useQuery({
    queryKey: ["account-skin-avatar", activeAccount?.id ?? null],
    queryFn: () => commands.getAccountSkinAvatarCmd(activeAccount?.id ?? null),
    enabled: bootReady && visualBootstrapReady,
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
  const openChestModal = useCallback(
    (instanceId: string, tab: InitialChestTabProp = "mods") => {
      setNav("launchpad");
      setContentModalState({ instanceId, tab });
    },
    [],
  );

  const p2pRoomState = useAppSubscriptions({
    geekMode,
    stageVisualsReady,
    selectedInstance,
    texturesSourceLabel: mcTexturesQuery.data?.sourceLabel,
    blockTextures: mcTexturesQuery.data?.blocks,
    fallbackItemTextures: mcTexturesQuery.data?.fallbackItems,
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

  const openNewVersionStage = useCallback(() => {
    setContentModalState(null);
    setNav("launchpad");
    setNewVersionStageOpen(true);
  }, []);

  const openDownloadStage = useCallback((tab: DownloadEarTabId) => {
    setNewVersionStageOpen(false);
    setContentModalState(null);
    setDownloadStageTab(tab);
    setNav("marketplace");
  }, []);

  const handleNavigate = useCallback((next: NavTab) => {
    setNewVersionStageOpen(false);
    if (
      next === "marketplace" ||
      next === "multiplayer" ||
      next === "accounts"
    ) {
      setContentModalState(null);
      if (next === "marketplace") setDownloadStageTab("mod");
    }
    setNav(next);
  }, []);

  useEffect(() => {
    const prev = prevNavRef.current;
    if (prev === nav) return;
    prevNavRef.current = nav;
    if (nav === "multiplayer") {
      useCampStore.getState().beginPortalEnter(reducedMotion);
    } else if (prev === "multiplayer") {
      useCampStore.getState().beginPortalExit(reducedMotion);
    }
  }, [nav, reducedMotion]);

  const hasBlockingOverlay = Boolean(
    !stageVisualsReady ||
      activeError ||
      activeCrashReport ||
      newVersionStageOpen ||
      taskDrawerOpen ||
      nav === "marketplace" ||
      nav === "multiplayer" ||
      nav === "accounts" ||
      nav === "settings" ||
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
    onOpenNewModal: openNewVersionStage,
    onOpenLocalModpack: () => setModpackModalInit({ kind: "installLocal" }),
    onOpenChestMods: (instId) => openChestModal(instId, "mods"),
  });

  const minimizedBlockedData = useMinimizedBlockedSync(
    blockedSessionId,
    blockedSessionMinimized,
  );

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
      setAccountStageTab("yggdrasil");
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
          openNewVersionStage();
          break;
        case "chest":
          if (selectedInstance) openChestModal(selectedInstance.id, "mods");
          else openNewVersionStage();
          break;
        case "enchanting":
          openDownloadStage("mod");
          break;
        case "portal":
          handleNavigate("multiplayer");
          break;
        case "redstone":
          handleNavigate("settings");
          break;
      }
    },
    [handleNavigate, openChestModal, openDownloadStage, openNewVersionStage, selectedInstance],
  );

  const {
    launchingIds,
    diagnosingInstId,
    deletingInstance,
    handleLaunch,
    handleDeleteInstance,
    handleDiagnoseInstance,
  } = useInstanceActions({
    activeAccount,
    geekMode,
    logDrawerInstanceId,
    settingsModalInstanceId,
    componentsModalInstanceId,
    contentModalInstanceId: contentModalState?.instanceId ?? null,
    globalImportToast,
    minimizedBlockedData,
    onNavigate: setNav,
    onSetLogDrawerInstanceId: setLogDrawerInstanceId,
    onSetSettingsModalInstanceId: setSettingsModalInstanceId,
    onSetComponentsModalInstanceId: setComponentsModalInstanceId,
    onClearContentModal: () => setContentModalState(null),
    onClearGlobalImportToast: () => setGlobalImportToast(null),
    onClearBlockedSession: () => {
      setBlockedSessionId(null);
      setBlockedSessionMinimized(false);
    },
    onClearConfirmDelete: () => setConfirmDeleteInstanceId(null),
  });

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

      {stageVisualsReady && (
        <>
          <BasecampSceneCanvas
            texturesKey={`${mcTexturesQuery.data?.sourceLabel ?? "boot"}:${mcTexturesQuery.data?.blocks.length ?? 0}`}
            blocks={mcTexturesQuery.data?.blocks ?? []}
            selectedLoaderLabel={selectedLoaderLabel}
            skinDataUrl={
              previewSkinOverride?.skinDataUrl ??
              skinAvatarQuery.data?.skinDataUrl ??
              null
            }
            capeDataUrl={
              previewSkinOverride
                ? previewSkinOverride.capeDataUrl
                : (skinAvatarQuery.data?.capeDataUrl ?? null)
            }
            slimArms={
              previewSkinOverride
                ? previewSkinOverride.slimArms
                : (skinAvatarQuery.data?.slimArms ?? false)
            }
            nav={nav}
            chestModalOpen={Boolean(contentModalInstance)}
            newVersionOpen={newVersionStageOpen}
            instanceOptionsOpen={Boolean(settingsModalInstance)}
            isDownloading={Boolean(activeDownloadTask)}
            isP2pActive={isP2pActive}
            hasActiveCrash={Boolean(activeCrashReport)}
            isGameRunning={hasRunningGame}
            reducedMotion={reducedMotion}
            onActivateStation={handleActivateCampStation}
          />

          <CampStationNameplates
            visible={
              nav === "launchpad" &&
              !contentModalInstance &&
              !newVersionStageOpen &&
              !settingsModalInstance
            }
            modCount={selectedMedia?.modCount ?? 0}
            worldCount={selectedMedia?.worldCount ?? 0}
            p2pActive={isP2pActive}
            onActivateStation={handleActivateCampStation}
          />

          <HotbarCartridgeBar
            visible={
              nav === "launchpad" &&
              !contentModalInstance &&
              !newVersionStageOpen &&
              !settingsModalInstance
            }
            instances={allInstances}
            selectedInstance={selectedInstance}
            visualMediaById={visualMediaById}
            onSelectInstance={setSelectedInstanceId}
            onOpenNewModal={openNewVersionStage}
            onOpenLocalModpack={() =>
              setModpackModalInit({ kind: "installLocal" })
            }
            onRequestDeleteInstance={setConfirmDeleteInstanceId}
          />

          <RightHeroPedestalHud
            selectedInstance={selectedInstance}
            activeAccount={activeAccount}
            characterName={skinAvatarQuery.data?.characterName ?? "Steve"}
            skinDataUrl={skinAvatarQuery.data?.skinDataUrl ?? null}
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
            onToggleTaskDrawer={() => setTaskDrawerOpen((v) => !v)}
            onOpenAccounts={() => handleNavigate("accounts")}
            onOpenMultiplayer={() => handleNavigate("multiplayer")}
            onOpenCrashReport={() => {
              if (selectedInstance) void handleDiagnoseInstance(selectedInstance);
            }}
            onLaunch={(inst) => void handleLaunch(inst)}
            onStop={(inst) =>
              void commands
                .stopInstance(inst.id)
                .then(() => queryClient.invalidateQueries({ queryKey: ["instances"] }))
                .catch((e) => showError(normalizeCommandError(e)))
            }
            onInstallRuntime={(inst) =>
              void commands
                .installVanillaInstance(inst.id)
                .then(() => queryClient.invalidateQueries({ queryKey: ["instances"] }))
                .catch((e) => showError(normalizeCommandError(e)))
            }
            onOpenNewModal={openNewVersionStage}
            onOpenMods={(id) => {
              setNewVersionStageOpen(false);
              openChestModal(id, "mods");
            }}
            onOpenComponents={setComponentsModalInstanceId}
            onOpenSettings={(id) => {
              setNewVersionStageOpen(false);
              setContentModalState(null);
              setSettingsModalInstanceId(id);
            }}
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

      {/* Domain Modals, Drag-and-Drop Overlay & Live Log Console */}
      <AppOverlayStack
        nav={nav}
        accountStageInitialTab={accountStageTab}
        onNavigate={handleNavigate}
        firstLaunchInitOpen={visualBootstrapQuery.data?.ready === false}
        onFirstLaunchInitialized={() => {
          void queryClient.invalidateQueries({
            queryKey: ["visual-bootstrap-status"],
          });
        }}
        safetyReport={diagQuery.data?.safetyReport ?? null}
        stickyKeysAlertVisible={Boolean(
          inputGuardGlobalQuery.data?.isWindows &&
            inputGuardGlobalQuery.data.fiveShiftStickyKeysEnabled &&
            !stickyKeysDismissed,
        )}
        allInstances={allInstances}
        selectedInstanceId={selectedInstance?.id ?? null}
        targetInstanceName={
          (contentModalInstance ?? selectedInstance)?.name ?? null
        }
        activeCrashReport={activeCrashReport}
        taskDrawerOpen={taskDrawerOpen}
        onCloseTaskDrawer={() => setTaskDrawerOpen(false)}
        newVersionStageOpen={newVersionStageOpen && !contentModalInstance}
        onOpenNewVersionStage={openNewVersionStage}
        onCloseNewVersionStage={() => setNewVersionStageOpen(false)}
        downloadStageOpen={
          nav === "marketplace" &&
          !contentModalInstance &&
          !newVersionStageOpen &&
          !settingsModalInstance
        }
        downloadStageTab={downloadStageTab}
        multiplayerStageOpen={
          nav === "multiplayer" &&
          !contentModalInstance &&
          !newVersionStageOpen &&
          !settingsModalInstance
        }
        p2pRoomState={p2pRoomState}
        activeAccountId={activeAccount?.id ?? null}
        selfSkinDataUrl={skinAvatarQuery.data?.skinDataUrl ?? null}
        onCloseMultiplayerStage={() => setNav("launchpad")}
        onLaunchedP2pInstance={(instId) => {
          setSelectedInstanceId(instId);
          if (geekMode) {
            setLogDrawerInstanceId(instId);
          }
        }}
        onRequireAccount={() => handleNavigate("accounts")}
        componentsModalInstance={componentsModalInstance}
        contentModalInstance={contentModalInstance}
        contentModalInitialTab={contentModalState?.tab}
        contentVisualMedia={
          contentModalInstance ? visualMediaById.get(contentModalInstance.id) : undefined
        }
        modpackModalInit={modpackModalInit}
        droppedModpackArchive={droppedModpackArchive}
        blockedSessionId={blockedSessionId}
        blockedSessionMinimized={blockedSessionMinimized}
        minimizedBlockedData={minimizedBlockedData}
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
        onCloseDownloadStage={() => setNav("launchpad")}
        onCreatedInstance={async (id) => {
          await queryClient.invalidateQueries({ queryKey: ["instances"] });
          await queryClient.invalidateQueries({
            queryKey: ["instances-visual-media"],
          });
          setSelectedInstanceId(id);
          setNewVersionStageOpen(false);
          setNav("launchpad");
        }}
        onOpenModpackOnline={(project) =>
          setModpackModalInit({ kind: "installOnline", project })
        }
        onOpenModpackLocal={() =>
          setModpackModalInit({ kind: "installLocal" })
        }
        onCloseComponentsModal={() => setComponentsModalInstanceId(null)}
        onOpenComponentsModal={setComponentsModalInstanceId}
        onCloseContentModal={() => setContentModalState(null)}
        onOpenModsModal={(id) => openChestModal(id, "mods")}
        onOpenMarketplaceFromContent={(instId, preferredTab) => {
          setSelectedInstanceId(instId);
          openDownloadStage(preferredTab ?? "mod");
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
