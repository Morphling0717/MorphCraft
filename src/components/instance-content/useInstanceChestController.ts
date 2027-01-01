import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type ImportPathsReport_Serialize,
  type InstanceContentItemDto_Serialize,
  type InstanceContentListDto_Serialize,
  type InstanceDto_Serialize,
  type InstanceSnapshotDto,
  type PendingMutationDto,
  type RollbackReportDto_Serialize,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { useLavaBurnQueue } from "./useLavaBurnQueue";

export function useInstanceChestController(instance: InstanceDto_Serialize) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const triggerChestRummage = useCampStore((s) => s.triggerChestRummage);

  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [importReport, setImportReport] =
    useState<ImportPathsReport_Serialize | null>(null);
  const [rollbackReport, setRollbackReport] =
    useState<RollbackReportDto_Serialize | null>(null);

  const [showImportBox, setShowImportBox] = useState(false);
  const [importPathDraft, setImportPathDraft] = useState("");
  const [snapshotLabel, setSnapshotLabel] = useState("");
  const [confirmRollbackSnap, setConfirmRollbackSnap] =
    useState<InstanceSnapshotDto | null>(null);
  const [initialSyncing, setInitialSyncing] = useState(true);
  const [backfillingIcons, setBackfillingIcons] = useState(false);
  const autoBackfillKeyRef = useRef<string | null>(null);

  const contentQuery = useQuery({
    queryKey: ["instance-content", instance.id],
    queryFn: () => commands.listInstanceContent(instance.id, null),
    staleTime: 30_000,
  });
  const savesQuery = useQuery({
    queryKey: ["instance-saves", instance.id],
    queryFn: () => commands.listInstanceSavesCmd(instance.id),
    staleTime: 30_000,
  });
  const snapshotsQuery = useQuery({
    queryKey: ["instance-snapshots", instance.id],
    queryFn: () => commands.listInstanceSnapshotsCmd(instance.id),
    staleTime: 30_000,
  });

  const invalidateContentAndMedia = useCallback(async () => {
    await Promise.all([
      queryClient.invalidateQueries({
        queryKey: ["instance-content", instance.id],
      }),
      queryClient.invalidateQueries({
        queryKey: ["instances-visual-media"],
      }),
      queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
    ]);
  }, [instance.id, queryClient]);

  const invalidateAll = useCallback(async () => {
    await Promise.all([
      invalidateContentAndMedia(),
      queryClient.invalidateQueries({
        queryKey: ["instance-saves", instance.id],
      }),
      queryClient.invalidateQueries({
        queryKey: ["instance-snapshots", instance.id],
      }),
    ]);
  }, [instance.id, invalidateContentAndMedia, queryClient]);

  useEffect(() => {
    let active = true;
    setInitialSyncing(true);
    commands
      .syncInstanceContentCmd(instance.id)
      .then((rep) => {
        if (!active) return;
        if (rep.newlyIngested + rep.removedRecords + rep.updatedRecords > 0) {
          void queryClient.invalidateQueries({
            queryKey: ["instance-content", instance.id],
          });
          void queryClient.invalidateQueries({
            queryKey: ["instances-visual-media"],
          });
          void queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
        }
      })
      .catch(() => {})
      .finally(() => {
        if (active) setInitialSyncing(false);
      });
    return () => {
      active = false;
    };
  }, [instance.id, queryClient]);

  const executeImmediateDelete = useCallback(
    async (item: InstanceContentItemDto_Serialize) => {
      const contentKey = ["instance-content", instance.id] as const;
      const previous =
        queryClient.getQueryData<InstanceContentListDto_Serialize>(contentKey);
      if (previous && !previous.isRunning) {
        queryClient.setQueryData<InstanceContentListDto_Serialize>(contentKey, {
          ...previous,
          items: previous.items.filter(
            (it) => it.relativePath !== item.relativePath,
          ),
        });
      }
      setBusyKey(`del:${item.relativePath}`);
      try {
        const res = await commands.deleteInstanceContentItem(
          instance.id,
          item.relativePath,
        );
        setStatusBanner(res.message);
        await invalidateContentAndMedia();
      } catch (err) {
        if (previous) {
          queryClient.setQueryData(contentKey, previous);
        }
        showError(normalizeCommandError(err));
      } finally {
        setBusyKey(null);
      }
    },
    [instance.id, invalidateContentAndMedia, queryClient, showError],
  );

  const lavaQueue = useLavaBurnQueue({
    delayMs: 5000,
    onExecuteDelete: executeImmediateDelete,
  });

  const allItems = useMemo(
    () => contentQuery.data?.items ?? [],
    [contentQuery.data],
  );

  const runBackgroundIconBackfill = useCallback(
    async (forceRetry: boolean) => {
      setBackfillingIcons(true);
      try {
        const rep = await commands.backfillInstanceIconsCmd(
          instance.id,
          forceRetry,
        );
        if (rep.localExtracted + rep.remoteFetched > 0) {
          await Promise.all([
            queryClient.invalidateQueries({
              queryKey: ["instance-content", instance.id],
            }),
            queryClient.invalidateQueries({
              queryKey: ["instances-visual-media"],
            }),
          ]);
        }
      } catch {
        // Non-blocking enrichment: keep chest functional even when offline
      } finally {
        setBackfillingIcons(false);
      }
    },
    [instance.id, queryClient],
  );

  useEffect(() => {
    if (initialSyncing || !contentQuery.data) return;
    if (autoBackfillKeyRef.current === instance.id) return;
    const hasMissingIcon = contentQuery.data.items.some(
      (it) => !it.iconMediaKey && !it.iconDataUri,
    );
    autoBackfillKeyRef.current = instance.id;
    if (hasMissingIcon) {
      void runBackgroundIconBackfill(false);
    }
  }, [contentQuery.data, initialSyncing, instance.id, runBackgroundIconBackfill]);

  // Progressive live light-up while background icon backfill streams icons into SQLite
  useEffect(() => {
    if (!backfillingIcons) return;
    const timer = window.setInterval(() => {
      void queryClient.invalidateQueries({
        queryKey: ["instance-content", instance.id],
      });
    }, 1800);
    return () => window.clearInterval(timer);
  }, [backfillingIcons, instance.id, queryClient]);
  const modItems = useMemo(
    () => allItems.filter((i) => i.domain === "mods"),
    [allItems],
  );
  const resourcePackItems = useMemo(
    () => allItems.filter((i) => i.domain === "resourcePacks"),
    [allItems],
  );
  const shaderPackItems = useMemo(
    () => allItems.filter((i) => i.domain === "shaderPacks"),
    [allItems],
  );

  const pendingMutations = useMemo(
    () => contentQuery.data?.pendingMutations ?? [],
    [contentQuery.data],
  );
  const isRunning = contentQuery.data?.isRunning ?? instance.isRunning;

  const pendingByPath = useMemo(() => {
    const map = new Map<string, PendingMutationDto[]>();
    for (const pm of pendingMutations) {
      if (pm.mutation.kind === "addBlob") continue;
      const key = pm.mutation.relativePath;
      const existing = map.get(key);
      if (existing) existing.push(pm);
      else map.set(key, [pm]);
    }
    return map;
  }, [pendingMutations]);

  const handleCancelPendingMutation = async (mutationId: number) => {
    setBusyKey(`cancel-pm:${mutationId}`);
    setStatusBanner(null);
    try {
      await commands.cancelPendingMutationCmd(instance.id, mutationId);
      setStatusBanner("已撤销");
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleSync = async () => {
    setBusyKey("sync");
    setStatusBanner(null);
    try {
      const rep = await commands.syncInstanceContentCmd(instance.id);
      await invalidateAll();
      setStatusBanner(`已刷新，共扫描 ${rep.scannedFiles} 项`);
      void runBackgroundIconBackfill(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleImportPaths = async () => {
    const rawPaths = importPathDraft
      .split(/\r?\n/)
      .map((s) => s.trim().replace(/^"(.*)"$/, "$1"))
      .filter((s) => s.length > 0);
    if (rawPaths.length === 0) return;

    setBusyKey("import");
    setStatusBanner(null);
    setImportReport(null);
    try {
      const rep = await commands.importLocalPathsToInstanceCmd(
        instance.id,
        rawPaths,
      );
      setImportReport(rep);
      setImportPathDraft("");
      setShowImportBox(false);
      triggerChestRummage();
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleItem = async (item: InstanceContentItemDto_Serialize) => {
    const pendingToggle = (pendingByPath.get(item.relativePath) ?? []).find(
      (pm) => pm.mutation.kind === "setEnabled",
    );
    const effectiveEnabled =
      pendingToggle && pendingToggle.mutation.kind === "setEnabled"
        ? pendingToggle.mutation.enabled
        : item.enabled;
    const nextEnabled = !effectiveEnabled;

    const contentKey = ["instance-content", instance.id] as const;
    const previous =
      queryClient.getQueryData<InstanceContentListDto_Serialize>(contentKey);
    if (previous && !previous.isRunning && !pendingToggle) {
      queryClient.setQueryData<InstanceContentListDto_Serialize>(contentKey, {
        ...previous,
        items: previous.items.map((it) =>
          it.relativePath === item.relativePath
            ? { ...it, enabled: nextEnabled }
            : it,
        ),
      });
    }

    setBusyKey(`toggle:${item.relativePath}`);
    setStatusBanner(null);
    try {
      if (pendingToggle && nextEnabled === item.enabled) {
        await commands.cancelPendingMutationCmd(instance.id, pendingToggle.id);
        setStatusBanner("已撤销更改");
      } else {
        const res = await commands.toggleInstanceContentItem(
          instance.id,
          item.relativePath,
          nextEnabled,
        );
        setStatusBanner(res.message);
      }
      await invalidateContentAndMedia();
    } catch (err) {
      if (previous) queryClient.setQueryData(contentKey, previous);
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleDecoupleItem = async (item: InstanceContentItemDto_Serialize) => {
    setBusyKey(`decouple:${item.relativePath}`);
    setStatusBanner(null);
    try {
      const res = await commands.decoupleInstanceModToCopy(
        instance.id,
        item.relativePath,
      );
      setStatusBanner(res.message);
      await invalidateContentAndMedia();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleLock = async (item: InstanceContentItemDto_Serialize) => {
    const nextLocked = !item.versionLocked;
    const contentKey = ["instance-content", instance.id] as const;
    const previous =
      queryClient.getQueryData<InstanceContentListDto_Serialize>(contentKey);
    if (previous) {
      queryClient.setQueryData<InstanceContentListDto_Serialize>(contentKey, {
        ...previous,
        items: previous.items.map((it) =>
          it.relativePath === item.relativePath
            ? { ...it, versionLocked: nextLocked }
            : it,
        ),
      });
    }

    setBusyKey(`lock:${item.relativePath}`);
    setStatusBanner(null);
    try {
      await commands.setInstanceFileLockCmd(
        instance.id,
        item.relativePath,
        nextLocked,
      );
      setStatusBanner(
        nextLocked
          ? `已锁定「${item.displayName}」`
          : `已取消锁定「${item.displayName}」`,
      );
      void queryClient.invalidateQueries({ queryKey: contentKey });
    } catch (err) {
      if (previous) queryClient.setQueryData(contentKey, previous);
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleCreateSnapshot = async () => {
    setBusyKey("create-snap");
    setStatusBanner(null);
    setRollbackReport(null);
    try {
      const label =
        snapshotLabel.trim() ||
        `手动备份 (${new Date().toLocaleTimeString("zh-CN")})`;
      const snap = await commands.createInstanceSnapshotCmd(instance.id, label);
      setSnapshotLabel("");
      setStatusBanner(`已创建备份「${snap.triggerReason}」`);
      triggerChestRummage();
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleConfirmRollback = async (snap: InstanceSnapshotDto) => {
    setBusyKey(`rollback:${snap.id}`);
    setStatusBanner(null);
    setRollbackReport(null);
    try {
      const rep = await commands.rollbackInstanceSnapshotCmd(
        instance.id,
        snap.id,
      );
      setConfirmRollbackSnap(null);
      setRollbackReport(rep);
      triggerChestRummage();
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleDeleteSnapshot = async (snap: InstanceSnapshotDto) => {
    setBusyKey(`delsnap:${snap.id}`);
    setStatusBanner(null);
    try {
      await commands.deleteInstanceSnapshotCmd(instance.id, snap.id);
      setStatusBanner(`已删除备份「${snap.triggerReason}」`);
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleOpenFolder = async (subfolder: string | null) => {
    try {
      await commands.openInstanceFolder(instance.id, subfolder);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  return {
    busyKey,
    statusBanner,
    setStatusBanner,
    importReport,
    setImportReport,
    rollbackReport,
    setRollbackReport,
    showImportBox,
    setShowImportBox,
    importPathDraft,
    setImportPathDraft,
    snapshotLabel,
    setSnapshotLabel,
    confirmRollbackSnap,
    setConfirmRollbackSnap,
    initialSyncing,
    backfillingIcons,
    contentQuery,
    savesQuery,
    snapshotsQuery,
    allItems,
    modItems,
    resourcePackItems,
    shaderPackItems,
    pendingMutations,
    pendingByPath,
    isRunning,
    triggerChestRummage,
    ...lavaQueue,
    handleCancelPendingMutation,
    handleSync,
    handleImportPaths,
    handleToggleItem,
    handleDecoupleItem,
    handleToggleLock,
    handleCreateSnapshot,
    handleConfirmRollback,
    handleDeleteSnapshot,
    handleOpenFolder,
  };
}
