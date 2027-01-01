import { useEffect, useMemo, useState } from "react";
import { RefreshCw, RotateCcw, X } from "lucide-react";

import type {
  InstanceDto_Serialize,
  InstanceVisualMediaDto_Serialize,
} from "../bindings";
import { useModalEscape } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";
import type { DownloadEarTabId } from "./download-stage/downloadTypes";
import { McSpriteIcon, type McIconName } from "./mc-icons/McSpriteIcon";
import { ChestCursorOverlay } from "./instance-content/ChestCursorOverlay";
import { ChestLecternInspector } from "./instance-content/ChestLecternInspector";
import {
  type ChestEarTabId,
  type InitialChestTabProp,
  normalizeInitialChestTab,
} from "./instance-content/chestTypes";
import { ContentBanners } from "./instance-content/ContentBanners";
import { DualCompartmentChestGrid } from "./instance-content/DualCompartmentChestGrid";
import { SavesAndSnapshotsChestTab } from "./instance-content/SavesAndSnapshotsChestTab";
import { useChestPointerGrab } from "./instance-content/useChestPointerGrab";
import { useInstanceChestController } from "./instance-content/useInstanceChestController";

interface Props {
  instance: InstanceDto_Serialize;
  initialTab?: InitialChestTabProp;
  visualMedia?: InstanceVisualMediaDto_Serialize;
  onClose: () => void;
  onOpenComponents?: () => void;
  onOpenMarketplace?: (
    instanceId: string,
    preferredTab?: DownloadEarTabId,
  ) => void;
  onOpenModpackUpdate?: (instance: InstanceDto_Serialize) => void;
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return target.isContentEditable;
}

export function InstanceContentModal({
  instance,
  initialTab,
  visualMedia,
  onClose,
  onOpenComponents,
  onOpenMarketplace,
  onOpenModpackUpdate,
}: Props) {
  const ctrl = useInstanceChestController(instance);

  const [tab, setTab] = useState<ChestEarTabId>(() =>
    normalizeInitialChestTab(initialTab),
  );
  const [hoveredPath, setHoveredPath] = useState<string | null>(null);
  const [pinnedPath, setPinnedPath] = useState<string | null>(null);

  const isPackDomainTab =
    tab === "mods" || tab === "resourcePacks" || tab === "shaderPacks";
  const allowAnvilLock = tab === "mods";

  const grab = useChestPointerGrab({
    allowAnvilLock,
    onSelectPin: (relPath) =>
      setPinnedPath((cur) => (cur === relPath ? null : relPath)),
    onToggleItem: (it) => void ctrl.handleToggleItem(it),
    onToggleLock: (it) => void ctrl.handleToggleLock(it),
    onStageLavaDestroy: (it) => {
      if (pinnedPath === it.relativePath) setPinnedPath(null);
      if (hoveredPath === it.relativePath) setHoveredPath(null);
      ctrl.stageLavaDestroy(it);
    },
    onRummageFeedback: ctrl.triggerChestRummage,
  });

  useModalEscape(
    "instance-content-modal",
    50,
    true,
    ctrl.busyKey === null,
    () => {
      if (grab.grabbedItem) {
        grab.cancelGrab();
        return;
      }
      if (ctrl.confirmRollbackSnap) {
        ctrl.setConfirmRollbackSnap(null);
        return;
      }
      onClose();
    },
  );

  // Authentic Minecraft Inventory Shortcut: pressing `E` outside inputs closes the Chest!
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        ctrl.busyKey !== null ||
        e.ctrlKey ||
        e.metaKey ||
        e.altKey ||
        isEditableTarget(e.target)
      ) {
        return;
      }
      if (e.key.toLowerCase() === "e") {
        e.preventDefault();
        grab.cancelGrab();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [ctrl.busyKey, grab, onClose]);

  const activeDomainItems = useMemo(() => {
    const raw =
      tab === "mods"
        ? ctrl.modItems
        : tab === "resourcePacks"
          ? ctrl.resourcePackItems
          : tab === "shaderPacks"
            ? ctrl.shaderPackItems
            : [];
    return raw.filter((it) => !ctrl.hiddenLavaPaths.has(it.relativePath));
  }, [
    ctrl.hiddenLavaPaths,
    ctrl.modItems,
    ctrl.resourcePackItems,
    ctrl.shaderPackItems,
    tab,
  ]);

  const activeDomainLabel =
    tab === "mods" ? "模组" : tab === "resourcePacks" ? "资源包" : "光影";

  const inspectedItem = useMemo(() => {
    if (!isPackDomainTab) return null;
    if (grab.grabbedItem) return grab.grabbedItem;
    if (pinnedPath) {
      const pinned = activeDomainItems.find(
        (i) => i.relativePath === pinnedPath,
      );
      if (pinned) return pinned;
    }
    if (hoveredPath) {
      const hovered = activeDomainItems.find(
        (i) => i.relativePath === hoveredPath,
      );
      if (hovered) return hovered;
    }
    return activeDomainItems[0] ?? null;
  }, [
    activeDomainItems,
    grab.grabbedItem,
    hoveredPath,
    isPackDomainTab,
    pinnedPath,
  ]);

  const isPinnedActive = Boolean(
    pinnedPath && inspectedItem?.relativePath === pinnedPath,
  );

  const activeSubfolder =
    tab === "mods"
      ? "mods"
      : tab === "resourcePacks"
        ? "resourcepacks"
        : tab === "shaderPacks"
          ? "shaderpacks"
          : tab === "saves"
            ? "saves"
            : null;

  const visibleModsCount = ctrl.modItems.filter(
    (i) => !ctrl.hiddenLavaPaths.has(i.relativePath),
  ).length;
  const visibleRpCount = ctrl.resourcePackItems.filter(
    (i) => !ctrl.hiddenLavaPaths.has(i.relativePath),
  ).length;
  const visibleSpCount = ctrl.shaderPackItems.filter(
    (i) => !ctrl.hiddenLavaPaths.has(i.relativePath),
  ).length;

  const earTabs: ReadonlyArray<{
    id: ChestEarTabId;
    label: string;
    count: number;
    icon: McIconName;
  }> = [
    { id: "mods", label: "模组", count: visibleModsCount, icon: "enchanted_book" },
    { id: "resourcePacks", label: "资源包", count: visibleRpCount, icon: "painting" },
    { id: "shaderPacks", label: "光影", count: visibleSpCount, icon: "ender_eye" },
    {
      id: "saves",
      label: "存档",
      count: ctrl.savesQuery.data?.length ?? 0,
      icon: "filled_map",
    },
    {
      id: "snapshots",
      label: "备份",
      count: ctrl.snapshotsQuery.data?.length ?? 0,
      icon: "clock_00",
    },
  ];

  const handleSelectTab = (next: ChestEarTabId) => {
    grab.cancelGrab();
    grab.setTooltipItem(null);
    setHoveredPath(null);
    setPinnedPath(null);
    setTab(next);
  };

  return (
    <section
      className="mc-chest-stage mc-pixel-scope"
      role="dialog"
      aria-label={instance.name}
    >
      {/* Top 5 Creative-Mode Protruding Ear-Tabs */}
      <nav className="mc-chest-ear-row" aria-label="内容分类">
        {earTabs.map((t) => {
          const active = tab === t.id;
          return (
            <button
              key={t.id}
              type="button"
              onClick={() => handleSelectTab(t.id)}
              className={`mc-chest-ear-tab ${active ? "is-active" : ""}`}
            >
              <McSpriteIcon name={t.icon} size={15} />
              <span>{t.label}</span>
              <span
                className={`font-mono text-[10px] font-bold ${
                  active ? "text-[#555555]" : "text-[#404040]"
                }`}
              >
                {t.count}
              </span>
            </button>
          );
        })}
      </nav>

      {/* Main Vanilla #C6C6C6 Chest Frame */}
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex flex-wrap items-center justify-between gap-2 px-3.5 py-2">
          <div className="flex min-w-0 items-center gap-2">
            <span className="truncate text-sm font-black tracking-tight text-[#262626]">
              {instance.name}
            </span>
            <span className="shrink-0 border border-[#555555] bg-[#b4b4b4] px-1.5 py-0.5 font-mono text-[10px] font-bold text-[#373737]">
              MC {instance.mcVersion}
            </span>
            {ctrl.isRunning && (
              <span className="shrink-0 border border-[#2a641c] bg-[#3c8527] px-1.5 py-0.5 text-[10px] font-black text-white">
                运行中
              </span>
            )}
            {ctrl.backfillingIcons && (
              <RefreshCw
                className="h-3 w-3 shrink-0 animate-spin text-[#555555]"
                aria-label="加载图标"
              />
            )}
            <span className="hidden items-center gap-1 font-mono text-[10px] font-bold text-[#555555] md:inline-flex">
              <McSpriteIcon name="chest" size={13} />
              {formatBytes(ctrl.contentQuery.data?.totalBytes ?? 0)}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {onOpenMarketplace && (
              <button
                type="button"
                disabled={ctrl.busyKey !== null}
                onClick={() =>
                  onOpenMarketplace(
                    instance.id,
                    tab === "resourcePacks"
                      ? "resourcePack"
                      : tab === "shaderPacks"
                        ? "shaderPack"
                        : "mod",
                  )
                }
                className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-black"
              >
                <McSpriteIcon name="enchanting_table" size={14} />
                <span>下载</span>
              </button>
            )}
            {onOpenModpackUpdate && instance.modpackMeta && (
              <button
                type="button"
                disabled={ctrl.busyKey !== null}
                onClick={() => onOpenModpackUpdate(instance)}
                className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
              >
                <McSpriteIcon name="emerald" size={14} />
                <span>更新整合包</span>
              </button>
            )}
            {onOpenComponents && (
              <button
                type="button"
                disabled={ctrl.busyKey !== null}
                onClick={() => {
                  onClose();
                  onOpenComponents();
                }}
                className="mc-chest-btn inline-flex items-center gap-1 px-2 py-1 text-[11px] font-extrabold"
                title="组件"
              >
                <McSpriteIcon name="knowledge_book" size={14} />
                <span className="hidden xl:inline">组件</span>
              </button>
            )}
            <button
              type="button"
              disabled={ctrl.busyKey !== null}
              onClick={() => ctrl.setShowImportBox((v) => !v)}
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
            >
              <McSpriteIcon name="hopper" size={14} />
              <span>导入</span>
            </button>
            <button
              type="button"
              disabled={ctrl.busyKey !== null}
              onClick={() => void ctrl.handleSync()}
              className="mc-chest-btn inline-flex items-center gap-1 px-2 py-1 text-[11px] font-extrabold"
              title="刷新"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${
                  ctrl.busyKey === "sync" ? "animate-spin" : ""
                }`}
              />
            </button>
            <button
              type="button"
              onClick={() => void ctrl.handleOpenFolder(activeSubfolder)}
              className="mc-chest-btn inline-flex items-center gap-1 px-2 py-1 text-[11px] font-extrabold"
              title="打开文件夹"
            >
              <McSpriteIcon name="bundle" size={15} />
            </button>
            <button
              type="button"
              disabled={ctrl.busyKey !== null}
              onClick={onClose}
              aria-label="关闭"
              title="关闭 (E / Esc)"
              className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </header>

        <div className="flex min-h-0 flex-1 flex-col gap-2.5 p-3">
          <ContentBanners
            showImportBox={ctrl.showImportBox}
            onCloseImportBox={() => ctrl.setShowImportBox(false)}
            importPathDraft={ctrl.importPathDraft}
            onChangeImportPathDraft={ctrl.setImportPathDraft}
            onImportPaths={() => void ctrl.handleImportPaths()}
            pendingMutations={ctrl.pendingMutations}
            onCancelPendingMutation={(id) =>
              void ctrl.handleCancelPendingMutation(id)
            }
            statusBanner={ctrl.statusBanner}
            onDismissStatusBanner={() => ctrl.setStatusBanner(null)}
            importReport={ctrl.importReport}
            onDismissImportReport={() => ctrl.setImportReport(null)}
            onOpenComponents={onOpenComponents}
            onCloseModal={onClose}
            rollbackReport={ctrl.rollbackReport}
            onDismissRollbackReport={() => ctrl.setRollbackReport(null)}
            busyKey={ctrl.busyKey}
          />

          {isPackDomainTab && (
            <div className="flex min-h-0 flex-1 gap-3">
              <DualCompartmentChestGrid
                domainLabel={activeDomainLabel}
                showModFilters={tab === "mods"}
                items={
                  tab === "mods"
                    ? ctrl.modItems
                    : tab === "resourcePacks"
                      ? ctrl.resourcePackItems
                      : ctrl.shaderPackItems
                }
                hiddenLavaPaths={ctrl.hiddenLavaPaths}
                pendingByPath={ctrl.pendingByPath}
                isLoading={
                  ctrl.contentQuery.isLoading ||
                  (ctrl.initialSyncing && ctrl.allItems.length === 0)
                }
                isError={ctrl.contentQuery.isError}
                errorObj={ctrl.contentQuery.error}
                onRetry={() => void ctrl.contentQuery.refetch()}
                busyKey={ctrl.busyKey}
                pinnedPath={pinnedPath}
                grabbedItem={grab.grabbedItem}
                grabbedEffectiveEnabled={grab.grabbedEffectiveEnabled}
                activeDropZone={grab.activeDropZone}
                onInspectHover={(it, cx, cy) => {
                  setHoveredPath(it.relativePath);
                  grab.setTooltipItem(it);
                  grab.positionFloatingDom(cx, cy);
                }}
                onLeaveTooltip={() => grab.setTooltipItem(null)}
                onSlotPointerDown={grab.handleSlotPointerDown}
                onSlotContextMenu={grab.handleSlotContextMenu}
              />

              <ChestLecternInspector
                domainLabel={activeDomainLabel}
                allowAnvilLock={allowAnvilLock}
                inspectedItem={inspectedItem}
                isPinned={isPinnedActive}
                onClearPin={() => setPinnedPath(null)}
                pendingByPath={ctrl.pendingByPath}
                busyKey={ctrl.busyKey}
                activeDropZone={grab.activeDropZone}
                onToggleItem={(it) => void ctrl.handleToggleItem(it)}
                onToggleLock={(it) => void ctrl.handleToggleLock(it)}
                onDecoupleItem={(it) => void ctrl.handleDecoupleItem(it)}
                onStageLavaDestroy={(it) => {
                  if (pinnedPath === it.relativePath) setPinnedPath(null);
                  if (hoveredPath === it.relativePath) setHoveredPath(null);
                  ctrl.stageLavaDestroy(it);
                }}
                onCancelPendingMutation={(id) =>
                  void ctrl.handleCancelPendingMutation(id)
                }
                onRummageFeedback={ctrl.triggerChestRummage}
              />
            </div>
          )}

          {tab === "saves" && (
            <SavesAndSnapshotsChestTab
              mode="saves"
              saves={ctrl.savesQuery.data}
              visualMedia={visualMedia}
              onOpenFolder={(sub) => void ctrl.handleOpenFolder(sub)}
            />
          )}

          {tab === "snapshots" && (
            <SavesAndSnapshotsChestTab
              mode="snapshots"
              snapshots={ctrl.snapshotsQuery.data}
              snapshotLabel={ctrl.snapshotLabel}
              onChangeSnapshotLabel={ctrl.setSnapshotLabel}
              onCreateSnapshot={() => void ctrl.handleCreateSnapshot()}
              confirmRollbackSnap={ctrl.confirmRollbackSnap}
              onRequestRollback={ctrl.setConfirmRollbackSnap}
              onConfirmRollback={(snap) =>
                void ctrl.handleConfirmRollback(snap)
              }
              onDeleteSnapshot={(snap) => void ctrl.handleDeleteSnapshot(snap)}
              busyKey={ctrl.busyKey}
              isRunning={ctrl.isRunning}
            />
          )}
        </div>

        {/* Bottom 5-Second Undo Delete Strip */}
        {ctrl.latestLavaEntry && (
          <footer className="mc-chest-undo-bar flex flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-xs">
            <div className="flex min-w-0 items-center gap-2 font-bold text-[#3a1212]">
              <McSpriteIcon name="lava_bucket" size={16} />
              <span className="truncate">
                已删除「{ctrl.latestLavaEntry.item.displayName}」
                {ctrl.lavaEntries.length > 1
                  ? ` 等 ${ctrl.lavaEntries.length} 项`
                  : ""}
              </span>
              <span className="shrink-0 font-mono text-[11px] text-[#6e1f1f]">
                ({ctrl.latestRemainingSec}s)
              </span>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={ctrl.undoLatestLavaDestroy}
                className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-3 py-1 text-[11px] font-black"
              >
                <RotateCcw className="h-3 w-3" />
                <span>撤销</span>
              </button>
              <button
                type="button"
                onClick={ctrl.flushAllLavaDestroyNow}
                className="mc-chest-btn mc-chest-btn-danger px-2.5 py-1 text-[11px] font-extrabold"
              >
                立即删除
              </button>
            </div>
          </footer>
        )}
      </div>

      <ChestCursorOverlay
        cursorSpriteRef={grab.cursorSpriteRef}
        tooltipRef={grab.tooltipRef}
        grabbedItem={grab.grabbedItem}
        grabbedEffectiveEnabled={grab.grabbedEffectiveEnabled}
        activeDropZone={grab.activeDropZone}
        tooltipItem={grab.tooltipItem}
        pendingByPath={ctrl.pendingByPath}
      />
    </section>
  );
}
