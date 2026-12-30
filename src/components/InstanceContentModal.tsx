import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowUpCircle,
  Compass,
  FolderOpen,
  HardDrive,
  History,
  Image as ImageIcon,
  Package,
  RefreshCw,
  Upload,
  X,
} from "lucide-react";

import {
  commands,
  type ImportPathsReport_Serialize,
  type InstanceContentItemDto_Serialize,
  type InstanceDto_Serialize,
  type InstanceSnapshotDto,
  type PendingMutationDto,
  type RollbackReportDto_Serialize,
} from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";
import { ContentBanners } from "./instance-content/ContentBanners";
import { ModsVirtualTab } from "./instance-content/ModsVirtualTab";
import { PacksAndSavesTab } from "./instance-content/PacksAndSavesTab";
import { SnapshotsTab } from "./instance-content/SnapshotsTab";

type ModalTab = "mods" | "packs" | "snapshots";

interface Props {
  instance: InstanceDto_Serialize;
  initialTab?: ModalTab;
  onClose: () => void;
  onOpenComponents?: () => void;
  onOpenMarketplace?: (instanceId: string) => void;
  onOpenModpackUpdate?: (instance: InstanceDto_Serialize) => void;
}

export function InstanceContentModal({
  instance,
  initialTab = "mods",
  onClose,
  onOpenComponents,
  onOpenMarketplace,
  onOpenModpackUpdate,
}: Props) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);

  const [tab, setTab] = useState<ModalTab>(initialTab);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [statusBanner, setStatusBanner] = useState<string | null>(null);
  const [importReport, setImportReport] = useState<ImportPathsReport_Serialize | null>(null);
  const [rollbackReport, setRollbackReport] = useState<RollbackReportDto_Serialize | null>(null);

  const [showImportBox, setShowImportBox] = useState(false);
  const [importPathDraft, setImportPathDraft] = useState("");
  const [snapshotLabel, setSnapshotLabel] = useState("");
  const [confirmRollbackSnap, setConfirmRollbackSnap] = useState<InstanceSnapshotDto | null>(null);
  const [initialSyncing, setInitialSyncing] = useState(true);

  useModalEscape("instance-content-modal", 50, true, busyKey === null, onClose);
  useModalEscape(
    "instance-rollback-confirm",
    55,
    Boolean(confirmRollbackSnap),
    busyKey === null,
    () => setConfirmRollbackSnap(null),
  );

  const contentQuery = useQuery({
    queryKey: ["instance-content", instance.id],
    queryFn: () => commands.listInstanceContent(instance.id, null),
  });
  const savesQuery = useQuery({
    queryKey: ["instance-saves", instance.id],
    queryFn: () => commands.listInstanceSavesCmd(instance.id),
  });
  const snapshotsQuery = useQuery({
    queryKey: ["instance-snapshots", instance.id],
    queryFn: () => commands.listInstanceSnapshotsCmd(instance.id),
  });

  const invalidateAll = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ["instance-content", instance.id] }),
      queryClient.invalidateQueries({ queryKey: ["instance-saves", instance.id] }),
      queryClient.invalidateQueries({ queryKey: ["instance-snapshots", instance.id] }),
      queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
    ]);
  };

  useEffect(() => {
    let active = true;
    setInitialSyncing(true);
    commands
      .syncInstanceContentCmd(instance.id)
      .then(() => {
        if (!active) return;
        void queryClient.invalidateQueries({ queryKey: ["instance-content", instance.id] });
        void queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
      })
      .catch(() => {})
      .finally(() => {
        if (active) setInitialSyncing(false);
      });
    return () => {
      active = false;
    };
  }, [instance.id, queryClient]);

  const allItems = useMemo(() => contentQuery.data?.items ?? [], [contentQuery.data]);
  const modItems = useMemo(() => allItems.filter((i) => i.domain === "mods"), [allItems]);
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
      setStatusBanner("已撤销待生效更改");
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
      const rep = await commands.importLocalPathsToInstanceCmd(instance.id, rawPaths);
      setImportReport(rep);
      setImportPathDraft("");
      setShowImportBox(false);
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleItem = async (item: InstanceContentItemDto_Serialize) => {
    setBusyKey(`toggle:${item.relativePath}`);
    setStatusBanner(null);
    try {
      const pendingToggle = (pendingByPath.get(item.relativePath) ?? []).find(
        (pm) => pm.mutation.kind === "setEnabled",
      );
      const effectiveEnabled =
        pendingToggle && pendingToggle.mutation.kind === "setEnabled"
          ? pendingToggle.mutation.enabled
          : item.enabled;
      const nextEnabled = !effectiveEnabled;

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
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleDeleteItem = async (item: InstanceContentItemDto_Serialize) => {
    setBusyKey(`del:${item.relativePath}`);
    setStatusBanner(null);
    try {
      const res = await commands.deleteInstanceContentItem(instance.id, item.relativePath);
      setStatusBanner(res.message);
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleDecoupleItem = async (item: InstanceContentItemDto_Serialize) => {
    setBusyKey(`decouple:${item.relativePath}`);
    setStatusBanner(null);
    try {
      const res = await commands.decoupleInstanceModToCopy(instance.id, item.relativePath);
      setStatusBanner(res.message);
      await invalidateAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleLock = async (item: InstanceContentItemDto_Serialize) => {
    setBusyKey(`lock:${item.relativePath}`);
    setStatusBanner(null);
    try {
      const nextLocked = !item.versionLocked;
      await commands.setInstanceFileLockCmd(instance.id, item.relativePath, nextLocked);
      setStatusBanner(
        nextLocked
          ? `已锁定「${item.displayName}」，更新整合包时将跳过`
          : `已解锁「${item.displayName}」`,
      );
      await invalidateAll();
    } catch (err) {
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
      const label = snapshotLabel.trim() || `手动备份 (${new Date().toLocaleTimeString("zh-CN")})`;
      const snap = await commands.createInstanceSnapshotCmd(instance.id, label);
      setSnapshotLabel("");
      setStatusBanner(`已创建备份「${snap.triggerReason}」`);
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
      const rep = await commands.rollbackInstanceSnapshotCmd(instance.id, snap.id);
      setConfirmRollbackSnap(null);
      setRollbackReport(rep);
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

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[90vh] w-full max-w-4xl flex-col overflow-hidden rounded-3xl border border-slate-800 bg-slate-900 shadow-2xl">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800 px-6 py-4">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <History className="h-5 w-5 text-emerald-400" />
              <h2 className="truncate text-lg font-bold text-slate-100">
                Mod 管理 · {instance.name}
              </h2>
              <span className="rounded-full bg-slate-800 px-2.5 py-0.5 font-mono text-[11px] text-emerald-300">
                MC {instance.mcVersion}
              </span>
              {isRunning && (
                <span className="rounded-full bg-amber-500/20 px-2.5 py-0.5 text-[11px] font-medium text-amber-300">
                  运行中
                </span>
              )}
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {onOpenMarketplace && (
              <button
                type="button"
                disabled={busyKey !== null}
                onClick={() => onOpenMarketplace(instance.id)}
                className="flex items-center gap-1.5 rounded-xl border border-cyan-500/40 bg-cyan-500/15 px-3 py-1.5 text-xs font-semibold text-cyan-200 hover:bg-cyan-500/25 disabled:opacity-50"
              >
                <Compass className="h-3.5 w-3.5" />
                下载 Mod
              </button>
            )}
            {onOpenModpackUpdate && instance.modpackMeta && (
              <button
                type="button"
                disabled={busyKey !== null}
                onClick={() => onOpenModpackUpdate(instance)}
                className="flex items-center gap-1.5 rounded-xl border border-violet-500/40 bg-violet-500/15 px-3 py-1.5 text-xs font-semibold text-violet-200 hover:bg-violet-500/25 disabled:opacity-50"
              >
                <ArrowUpCircle className="h-3.5 w-3.5" />
                更新整合包
              </button>
            )}
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={() => setShowImportBox((v) => !v)}
              className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-3 py-1.5 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
            >
              <Upload className="h-3.5 w-3.5" />
              导入文件
            </button>
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={handleSync}
              className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800 disabled:opacity-50"
              title="刷新列表"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${busyKey === "sync" ? "animate-spin" : ""}`} />
              刷新
            </button>
            <button
              type="button"
              onClick={() =>
                handleOpenFolder(tab === "mods" ? "mods" : tab === "packs" ? "resourcepacks" : null)
              }
              className="rounded-xl border border-slate-700 bg-slate-950 p-1.5 text-slate-300 hover:bg-slate-800"
              title="打开文件夹"
            >
              <FolderOpen className="h-4 w-4" />
            </button>
            <button
              type="button"
              disabled={busyKey !== null}
              onClick={onClose}
              aria-label="关闭"
              className="rounded-xl p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
            >
              <X className="h-5 w-5" />
            </button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800/80 bg-slate-950/60 px-6 py-2.5">
          <div className="flex items-center gap-1.5">
            {(
              [
                ["mods", `Mod (${modItems.length})`, Package],
                [
                  "packs",
                  `资源包 / 光影 / 存档 (${resourcePackItems.length + shaderPackItems.length + (savesQuery.data?.length ?? 0)})`,
                  ImageIcon,
                ],
                ["snapshots", `备份 (${snapshotsQuery.data?.length ?? 0})`, History],
              ] as const
            ).map(([id, label, Icon]) => (
              <button
                key={id}
                type="button"
                onClick={() => setTab(id)}
                className={`flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-xs font-semibold transition ${
                  tab === id
                    ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/35"
                    : "text-slate-400 hover:bg-slate-900 hover:text-slate-200"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                {label}
              </button>
            ))}
          </div>

          <div className="flex items-center gap-3 font-mono text-[11px] text-slate-400">
            <span className="flex items-center gap-1">
              <HardDrive className="h-3.5 w-3.5 text-emerald-400" />
              {formatBytes(contentQuery.data?.totalBytes ?? 0)}
            </span>
          </div>
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-4">
          <ContentBanners
            showImportBox={showImportBox}
            onCloseImportBox={() => setShowImportBox(false)}
            importPathDraft={importPathDraft}
            onChangeImportPathDraft={setImportPathDraft}
            onImportPaths={() => void handleImportPaths()}
            pendingMutations={pendingMutations}
            onCancelPendingMutation={(id) => void handleCancelPendingMutation(id)}
            statusBanner={statusBanner}
            onDismissStatusBanner={() => setStatusBanner(null)}
            importReport={importReport}
            onDismissImportReport={() => setImportReport(null)}
            onOpenComponents={onOpenComponents}
            onCloseModal={onClose}
            rollbackReport={rollbackReport}
            onDismissRollbackReport={() => setRollbackReport(null)}
            busyKey={busyKey}
          />

          {tab === "mods" && (
            <ModsVirtualTab
              modItems={modItems}
              pendingByPath={pendingByPath}
              isLoading={contentQuery.isLoading || (initialSyncing && modItems.length === 0)}
              isError={contentQuery.isError}
              errorObj={contentQuery.error}
              onRetry={() => void contentQuery.refetch()}
              busyKey={busyKey}
              onToggleItem={(it) => void handleToggleItem(it)}
              onDeleteItem={(it) => void handleDeleteItem(it)}
              onDecoupleItem={(it) => void handleDecoupleItem(it)}
              onToggleLock={(it) => void handleToggleLock(it)}
              onCancelPendingMutation={(id) => void handleCancelPendingMutation(id)}
            />
          )}

          {tab === "packs" && (
            <PacksAndSavesTab
              resourcePackItems={resourcePackItems}
              shaderPackItems={shaderPackItems}
              saves={savesQuery.data}
              pendingByPath={pendingByPath}
              busyKey={busyKey}
              onOpenFolder={(sub) => void handleOpenFolder(sub)}
              onToggleItem={(it) => void handleToggleItem(it)}
              onDeleteItem={(it) => void handleDeleteItem(it)}
              onCancelPendingMutation={(id) => void handleCancelPendingMutation(id)}
            />
          )}

          {tab === "snapshots" && (
            <SnapshotsTab
              snapshots={snapshotsQuery.data}
              snapshotLabel={snapshotLabel}
              onChangeSnapshotLabel={setSnapshotLabel}
              onCreateSnapshot={() => void handleCreateSnapshot()}
              confirmRollbackSnap={confirmRollbackSnap}
              onRequestRollback={setConfirmRollbackSnap}
              onConfirmRollback={(snap) => void handleConfirmRollback(snap)}
              onDeleteSnapshot={(snap) => void handleDeleteSnapshot(snap)}
              busyKey={busyKey}
              isRunning={isRunning}
            />
          )}
        </div>
      </div>
    </div>
  );
}
