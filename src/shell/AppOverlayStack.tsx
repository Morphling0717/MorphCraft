import { CheckCircle2, FolderSearch } from "lucide-react";

import {
  commands,
  type BlockedDownloadSessionDto_Serialize,
  type CrashDiagnosisReport_Serialize,
  type DroppedPathInspection_Serialize,
  type InstanceDto_Serialize,
} from "../bindings";
import { BlockedModsModal } from "../components/BlockedModsModal";
import { ConfirmDeleteInstanceModal } from "../components/ConfirmDeleteInstanceModal";
import { CrashReportModal } from "../components/CrashReportModal";
import { ErrorModal } from "../components/ErrorModal";
import { GlobalDropOverlay } from "../components/GlobalDropOverlay";
import { InstanceComponentsModal } from "../components/InstanceComponentsModal";
import { InstanceContentModal } from "../components/InstanceContentModal";
import { InstanceSettingsModal } from "../components/InstanceSettingsModal";
import { LiveLogDrawer } from "../components/LiveLogDrawer";
import {
  ModpackDeployModal,
  type ModpackDeployModalInit,
} from "../components/ModpackDeployModal";
import { NewInstanceModal } from "../components/NewInstanceModal";
import type { NavTab } from "../hooks/useAppSubscriptions";
import type { GlobalImportToastState } from "../hooks/useGlobalFileDrop";

interface AppOverlayStackProps {
  nav: NavTab;
  allInstances: InstanceDto_Serialize[];
  targetInstanceName: string | null;
  activeCrashReport: CrashDiagnosisReport_Serialize | null;
  showNewModal: boolean;
  componentsModalInstance: InstanceDto_Serialize | null;
  contentModalInstance: InstanceDto_Serialize | null;
  contentModalInitialTab: "mods" | "packs" | "snapshots" | undefined;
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
  onCloseNewModal: () => void;
  onCreatedInstance: (newInstanceId: string) => Promise<void>;
  onCloseComponentsModal: () => void;
  onOpenComponentsModal: (instanceId: string) => void;
  onCloseContentModal: () => void;
  onOpenModsModal: (instanceId: string) => void;
  onOpenMarketplaceFromContent: (instanceId: string) => void;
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
  allInstances,
  targetInstanceName,
  activeCrashReport,
  showNewModal,
  componentsModalInstance,
  contentModalInstance,
  contentModalInitialTab,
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
  onCloseNewModal,
  onCreatedInstance,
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
      <ErrorModal />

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

      {showNewModal && (
        <NewInstanceModal
          onClose={onCloseNewModal}
          onCreated={onCreatedInstance}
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
          className={`mc-btn-3d fixed right-5 z-[65] flex items-center gap-2 px-4 py-2.5 text-xs font-semibold shadow-2xl ${
            minimizedBlockedData?.allCaptured
              ? "text-emerald-200"
              : "text-amber-200"
          } ${logDrawerInstance ? "bottom-[21rem]" : "bottom-20"}`}
        >
          {minimizedBlockedData?.allCaptured ? (
            <CheckCircle2 className="h-4 w-4 text-emerald-400" />
          ) : (
            <FolderSearch className="h-4 w-4 animate-pulse text-amber-400" />
          )}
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
        <InstanceSettingsModal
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
