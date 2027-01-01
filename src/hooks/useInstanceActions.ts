import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type AccountDto_Serialize,
  type BlockedDownloadSessionDto_Serialize,
  type InstanceDto_Serialize,
} from "../bindings";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import type { NavTab } from "./useAppSubscriptions";
import type { GlobalImportToastState } from "./useGlobalFileDrop";

interface UseInstanceActionsParams {
  activeAccount: AccountDto_Serialize | null;
  geekMode: boolean;
  logDrawerInstanceId: string | null;
  settingsModalInstanceId: string | null;
  componentsModalInstanceId: string | null;
  contentModalInstanceId: string | null;
  globalImportToast: GlobalImportToastState | null;
  minimizedBlockedData: BlockedDownloadSessionDto_Serialize | null | undefined;
  onNavigate: (tab: NavTab) => void;
  onSetLogDrawerInstanceId: (id: string | null) => void;
  onSetSettingsModalInstanceId: (id: string | null) => void;
  onSetComponentsModalInstanceId: (id: string | null) => void;
  onClearContentModal: () => void;
  onClearGlobalImportToast: () => void;
  onClearBlockedSession: () => void;
  onClearConfirmDelete: () => void;
}

export function useInstanceActions({
  activeAccount,
  geekMode,
  logDrawerInstanceId,
  settingsModalInstanceId,
  componentsModalInstanceId,
  contentModalInstanceId,
  globalImportToast,
  minimizedBlockedData,
  onNavigate,
  onSetLogDrawerInstanceId,
  onSetSettingsModalInstanceId,
  onSetComponentsModalInstanceId,
  onClearContentModal,
  onClearGlobalImportToast,
  onClearBlockedSession,
  onClearConfirmDelete,
}: UseInstanceActionsParams) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);

  const [launchingIds, setLaunchingIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [diagnosingInstId, setDiagnosingInstId] = useState<string | null>(null);
  const [deletingInstance, setDeletingInstance] = useState(false);

  const handleLaunch = async (inst: InstanceDto_Serialize) => {
    const effectiveAccountId = inst.boundAccountId ?? activeAccount?.id ?? null;
    if (!effectiveAccountId) {
      onNavigate("accounts");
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
        onSetLogDrawerInstanceId(inst.id);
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
      if (logDrawerInstanceId === inst.id) onSetLogDrawerInstanceId(null);
      if (settingsModalInstanceId === inst.id)
        onSetSettingsModalInstanceId(null);
      if (componentsModalInstanceId === inst.id)
        onSetComponentsModalInstanceId(null);
      if (contentModalInstanceId === inst.id) onClearContentModal();
      if (globalImportToast?.instanceId === inst.id) onClearGlobalImportToast();
      if (minimizedBlockedData?.instanceId === inst.id) {
        onClearBlockedSession();
      }
      onClearConfirmDelete();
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

  return {
    launchingIds,
    diagnosingInstId,
    deletingInstance,
    handleLaunch,
    handleDeleteInstance,
    handleDiagnoseInstance,
  };
}
