import { X } from "lucide-react";

import {
  commands,
  type BlockedDownloadSessionDto_Serialize,
  type CrashDiagnosisReport_Serialize,
  type DroppedPathInspection_Serialize,
  type EnvironmentSafetyReport,
  type InstanceDto_Serialize,
  type InstanceVisualMediaDto_Serialize,
  type P2pRoomStateDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
} from "../bindings";
import { BlockedModsModal } from "../components/BlockedModsModal";
import {
  type AccountLoginTab,
  PlayerWardrobeAccountStage,
} from "../components/account-stage/PlayerWardrobeAccountStage";
import { FirstLaunchInitModal } from "../camp-ui/FirstLaunchInitModal";
import { ConfirmDeleteInstanceModal } from "../components/ConfirmDeleteInstanceModal";
import { CrashReportModal } from "../components/CrashReportModal";
import { CraftingNewVersionStage } from "../components/download-stage/CraftingNewVersionStage";
import type { DownloadEarTabId } from "../components/download-stage/downloadTypes";
import { EnchantingDownloadStage } from "../components/download-stage/EnchantingDownloadStage";
import { EnvironmentBanner } from "../components/EnvironmentBanner";
import { ErrorModal } from "../components/ErrorModal";
import { GlobalDropOverlay } from "../components/GlobalDropOverlay";
import { InstanceComponentsModal } from "../components/InstanceComponentsModal";
import { InstanceContentModal } from "../components/InstanceContentModal";
import type { InitialChestTabProp } from "../components/instance-content/chestTypes";
import { VanillaInstanceOptionsStage } from "../components/instance-options/VanillaInstanceOptionsStage";
import { LiveLogDrawer } from "../components/LiveLogDrawer";
import {
  ModpackDeployModal,
  type ModpackDeployModalInit,
} from "../components/ModpackDeployModal";
import { NetherPortalMultiplayerStage } from "../components/multiplayer-stage/NetherPortalMultiplayerStage";
import { PortalVortexOverlay } from "../components/multiplayer-stage/PortalVortexOverlay";
import { VanillaOptionsSettingsStage } from "../components/options-stage/VanillaOptionsSettingsStage";
import { StickyKeysBanner } from "../components/StickyKeysBanner";
import { TaskQueuePanel } from "../components/TaskQueuePanel";
import { McSpriteIcon } from "../components/mc-icons/McSpriteIcon";
import type { NavTab } from "../hooks/useAppSubscriptions";
import type { GlobalImportToastState } from "../hooks/useGlobalFileDrop";

interface AppOverlayStackProps {
  nav: NavTab;
  accountStageInitialTab?: AccountLoginTab;
  onNavigate: (tab: NavTab) => void;
  firstLaunchInitOpen: boolean;
  onFirstLaunchInitialized: () => void;
  safetyReport: EnvironmentSafetyReport | null;
  stickyKeysAlertVisible: boolean;
  allInstances: InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  targetInstanceName: string | null;
  activeCrashReport: CrashDiagnosisReport_Serialize | null;
  taskDrawerOpen: boolean;
  onCloseTaskDrawer: () => void;
  newVersionStageOpen: boolean;
  onOpenNewVersionStage: () => void;
  onCloseNewVersionStage: () => void;
  downloadStageOpen: boolean;
  downloadStageTab: DownloadEarTabId;
  multiplayerStageOpen: boolean;
  p2pRoomState: P2pRoomStateDto_Serialize;
  activeAccountId: string | null;
  selfSkinDataUrl: string | null;
  onCloseMultiplayerStage: () => void;
  onLaunchedP2pInstance: (instanceId: string) => void;
  onRequireAccount: () => void;
  componentsModalInstance: InstanceDto_Serialize | null;
  contentModalInstance: InstanceDto_Serialize | null;
  contentModalInitialTab: InitialChestTabProp | undefined;
  contentVisualMedia: InstanceVisualMediaDto_Serialize | undefined;
  modpackModalInit: ModpackDeployModalInit | null;
  droppedModpackArchive: { seq: number; path: string } | null;
  blockedSessionId: string | null;
  blockedSessionMinimized: boolean;
  minimizedBlockedData: BlockedDownloadSessionDto_Serialize | null | undefined;
  settingsModalInstance: InstanceDto_Serialize | null;
  confirmDeleteInstance: InstanceDto_Serialize | null;
  deletingInstance: boolean;
  logDrawerInstance: InstanceDto_Serialize | null;
  dragHoverPaths: string[] | null;
  dragPreviews: DroppedPathInspection_Serialize[];
  importingOverlay: { instanceName: string; count: number } | null;
  globalImportToast: GlobalImportToastState | null;
  onDismissCrashReport: () => void;
  onOpenLogs: (instanceId: string) => void;
  onCloseLogs: () => void;
  onCloseDownloadStage: () => void;
  onCreatedInstance: (newInstanceId: string) => Promise<void>;
  onOpenModpackOnline: (project: PlatformProjectSummaryDto_Serialize) => void;
  onOpenModpackLocal: () => void;
  onCloseComponentsModal: () => void;
  onOpenComponentsModal: (instanceId: string) => void;
  onCloseContentModal: () => void;
  onOpenModsModal: (instanceId: string) => void;
  onOpenMarketplaceFromContent: (
    instanceId: string,
    preferredTab?: DownloadEarTabId,
  ) => void;
  onOpenModpackUpdateFromContent: (inst: InstanceDto_Serialize) => void;
  onCloseModpackModal: () => void;
  onDeployedModpackInstance: (newInstanceId: string) => void;
  onOpenBlockedSession: (sessionId: string) => void;
  onSetBlockedMinimized: (minimized: boolean) => void;
  onCloseBlockedSession: () => void;
  onCloseSettingsModal: () => void;
  onCancelDeleteInstance: () => void;
  onConfirmDeleteInstance: (inst: InstanceDto_Serialize) => void;
  onDismissGlobalImportToast: () => void;
}

export function AppOverlayStack({
  nav,
  accountStageInitialTab,
  onNavigate,
  firstLaunchInitOpen,
  onFirstLaunchInitialized,
  safetyReport,
  stickyKeysAlertVisible,
  allInstances,
  selectedInstanceId,
  targetInstanceName,
  activeCrashReport,
  taskDrawerOpen,
  onCloseTaskDrawer,
  newVersionStageOpen,
  onOpenNewVersionStage,
  onCloseNewVersionStage,
  downloadStageOpen,
  downloadStageTab,
  multiplayerStageOpen,
  p2pRoomState,
  activeAccountId,
  selfSkinDataUrl,
  onCloseMultiplayerStage,
  onLaunchedP2pInstance,
  onRequireAccount,
  componentsModalInstance,
  contentModalInstance,
  contentModalInitialTab,
  contentVisualMedia,
  modpackModalInit,
  droppedModpackArchive,
  blockedSessionId,
  blockedSessionMinimized,
  minimizedBlockedData,
  settingsModalInstance,
  confirmDeleteInstance,
  deletingInstance,
  logDrawerInstance,
  dragHoverPaths,
  dragPreviews,
  importingOverlay,
  globalImportToast,
  onDismissCrashReport,
  onOpenLogs,
  onCloseLogs,
  onCloseDownloadStage,
  onCreatedInstance,
  onOpenModpackOnline,
  onOpenModpackLocal,
  onCloseComponentsModal,
  onOpenComponentsModal,
  onCloseContentModal,
  onOpenModsModal,
  onOpenMarketplaceFromContent,
  onOpenModpackUpdateFromContent,
  onCloseModpackModal,
  onDeployedModpackInstance,
  onOpenBlockedSession,
  onSetBlockedMinimized,
  onCloseBlockedSession,
  onCloseSettingsModal,
  onCancelDeleteInstance,
  onConfirmDeleteInstance,
  onDismissGlobalImportToast,
}: AppOverlayStackProps) {
  return (
    <div className="mc-pixel-scope">
      <PortalVortexOverlay />
      {firstLaunchInitOpen && (
        <FirstLaunchInitModal onInitialized={onFirstLaunchInitialized} />
      )}
      {nav === "settings" &&
        !contentModalInstance &&
        !newVersionStageOpen &&
        !settingsModalInstance && (
          <VanillaOptionsSettingsStage
            onClose={() => onNavigate("launchpad")}
          />
        )}
      {nav === "accounts" &&
        !contentModalInstance &&
        !newVersionStageOpen &&
        !settingsModalInstance && (
          <PlayerWardrobeAccountStage
            initialTab={accountStageInitialTab}
            onClose={() => onNavigate("launchpad")}
          />
        )}
      <ErrorModal />

      {(Boolean(safetyReport?.issues.length) || stickyKeysAlertVisible) && (
        <div
          className="pointer-events-auto fixed top-11 left-4 z-25 w-[34rem] space-y-2"
          style={{ maxWidth: "calc(100vw - var(--mc-hero-zone-w) - 24px)" }}
        >
          {safetyReport && safetyReport.issues.length > 0 && (
            <EnvironmentBanner report={safetyReport} />
          )}
          <StickyKeysBanner visible={stickyKeysAlertVisible} />
        </div>
      )}

      {taskDrawerOpen && (
        <div
          className="mc-slab pointer-events-auto fixed bottom-4 z-35 w-full max-w-lg p-3"
          style={{ right: "var(--mc-hero-zone-w)" }}
        >
          <div className="mb-2 flex items-center justify-between border-b-2 border-[#555555] pb-1.5 shadow-[0_2px_0_0_#ffffff]">
            <span className="flex items-center gap-1.5 text-xs font-black text-[#262626]">
              <McSpriteIcon name="hopper" size={14} />
              <span>下载与任务</span>
            </span>
            <button
              type="button"
              onClick={onCloseTaskDrawer}
              className="mc-chest-btn flex h-6 w-6 items-center justify-center"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          <TaskQueuePanel />
        </div>
      )}

      {activeCrashReport && (
        <CrashReportModal
          key={`${activeCrashReport.instanceId}-${activeCrashReport.diagnosedAtMs}`}
          report={activeCrashReport}
          onClose={() => {
            void commands
              .dismissInstanceCrashCmd(activeCrashReport.instanceId)
              .catch(() => {});
            onDismissCrashReport();
          }}
          onOpenLogs={onOpenLogs}
        />
      )}

      {newVersionStageOpen && (
        <CraftingNewVersionStage
          onClose={onCloseNewVersionStage}
          onCreatedInstance={(id) => void onCreatedInstance(id)}
          onOpenModpackLocal={onOpenModpackLocal}
        />
      )}

      {downloadStageOpen && (
        <EnchantingDownloadStage
          instances={allInstances}
          initialTab={downloadStageTab}
          initialTargetInstanceId={selectedInstanceId}
          onClose={onCloseDownloadStage}
          onOpenNewVersion={onOpenNewVersionStage}
          onOpenModpackOnline={onOpenModpackOnline}
          onOpenModpackLocal={onOpenModpackLocal}
          onOpenBlockedSession={onOpenBlockedSession}
        />
      )}

      {multiplayerStageOpen && (
        <NetherPortalMultiplayerStage
          instances={allInstances}
          selectedInstanceId={selectedInstanceId}
          roomState={p2pRoomState}
          activeAccountId={activeAccountId}
          selfSkinDataUrl={selfSkinDataUrl}
          onClose={onCloseMultiplayerStage}
          onLaunchedInstance={onLaunchedP2pInstance}
          onRequireAccount={onRequireAccount}
        />
      )}

      {componentsModalInstance && (
        <InstanceComponentsModal
          key={componentsModalInstance.id}
          instance={componentsModalInstance}
          onClose={onCloseComponentsModal}
        />
      )}

      {contentModalInstance && (
        <InstanceContentModal
          key={contentModalInstance.id}
          instance={contentModalInstance}
          initialTab={contentModalInitialTab}
          visualMedia={contentVisualMedia}
          onClose={onCloseContentModal}
          onOpenComponents={() =>
            onOpenComponentsModal(contentModalInstance.id)
          }
          onOpenMarketplace={onOpenMarketplaceFromContent}
          onOpenModpackUpdate={onOpenModpackUpdateFromContent}
        />
      )}

      {modpackModalInit && (
        <ModpackDeployModal
          key={
            modpackModalInit.kind === "installOnline"
              ? `online:${modpackModalInit.project.platform}:${modpackModalInit.project.projectId}`
              : modpackModalInit.kind === "updateInstance"
                ? `update:${modpackModalInit.instance.id}`
                : `local:${modpackModalInit.archivePath ?? "manual"}`
          }
          init={modpackModalInit}
          allInstances={allInstances}
          droppedArchiveEvent={droppedModpackArchive}
          onClose={onCloseModpackModal}
          onDeployedInstance={onDeployedModpackInstance}
          onOpenBlockedSession={onOpenBlockedSession}
        />
      )}

      {blockedSessionId && !blockedSessionMinimized && (
        <BlockedModsModal
          key={blockedSessionId}
          sessionId={blockedSessionId}
          onMinimize={() => onSetBlockedMinimized(true)}
          onClose={onCloseBlockedSession}
        />
      )}

      {blockedSessionId && blockedSessionMinimized && (
        <button
          type="button"
          onClick={() => onSetBlockedMinimized(false)}
          style={{ right: "var(--mc-hero-zone-w)" }}
          className={`mc-btn-3d fixed z-[65] flex items-center gap-2 px-3.5 py-2 text-xs font-black ${
            minimizedBlockedData?.allCaptured
              ? "mc-chest-btn-primary"
              : "mc-chest-btn-amber"
          } ${logDrawerInstance ? "bottom-[21rem]" : "bottom-20"}`}
        >
          <McSpriteIcon
            name={minimizedBlockedData?.allCaptured ? "emerald" : "hopper"}
            size={15}
          />
          <span>
            {minimizedBlockedData?.allCaptured
              ? `手动下载已完成 (${minimizedBlockedData.totalCount}/${minimizedBlockedData.totalCount})`
              : `等待手动下载${
                  minimizedBlockedData
                    ? ` (${minimizedBlockedData.completedCount}/${minimizedBlockedData.totalCount})`
                    : ""
                }`}
          </span>
        </button>
      )}

      <GlobalDropOverlay
        nav={nav}
        dragHoverPaths={dragHoverPaths}
        dragPreviews={dragPreviews}
        blockedModalVisible={Boolean(
          blockedSessionId && !blockedSessionMinimized,
        )}
        modpackModalOpen={modpackModalInit !== null}
        targetInstanceName={targetInstanceName}
        importingOverlay={importingOverlay}
        globalImportToast={globalImportToast}
        onDismissToast={onDismissGlobalImportToast}
        onOpenModsModal={onOpenModsModal}
        onOpenComponentsModal={(id) => {
          onCloseContentModal();
          onOpenComponentsModal(id);
        }}
        hasLogDrawer={Boolean(logDrawerInstance)}
      />

      {settingsModalInstance && (
        <VanillaInstanceOptionsStage
          key={settingsModalInstance.id}
          instance={settingsModalInstance}
          onClose={onCloseSettingsModal}
        />
      )}

      <ConfirmDeleteInstanceModal
        instance={confirmDeleteInstance}
        deleting={deletingInstance}
        onCancel={onCancelDeleteInstance}
        onConfirm={onConfirmDeleteInstance}
      />

      {logDrawerInstance && (
        <LiveLogDrawer
          instanceId={logDrawerInstance.id}
          instanceName={logDrawerInstance.name}
          onClose={onCloseLogs}
        />
      )}
    </div>
  );
}
