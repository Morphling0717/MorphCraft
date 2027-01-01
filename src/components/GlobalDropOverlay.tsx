import { Loader2, X } from "lucide-react";

import type { DroppedPathInspection_Serialize } from "../bindings";
import type { NavTab } from "../hooks/useAppSubscriptions";
import type { GlobalImportToastState } from "../hooks/useGlobalFileDrop";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

function formatDropActionLabel(action: string): string {
  switch (action) {
    case "installMod":
      return "Mod";
    case "installResourcePack":
      return "资源包";
    case "installShaderPack":
      return "光影";
    case "installWorldSave":
      return "存档";
    case "modpackHint":
      return "整合包";
    default:
      return "未识别";
  }
}

interface Props {
  nav: NavTab;
  dragHoverPaths: string[] | null;
  dragPreviews: DroppedPathInspection_Serialize[];
  blockedModalVisible: boolean;
  modpackModalOpen: boolean;
  targetInstanceName: string | null;
  importingOverlay: { instanceName: string; count: number } | null;
  globalImportToast: GlobalImportToastState | null;
  onDismissToast: () => void;
  onOpenModsModal: (instanceId: string) => void;
  onOpenComponentsModal: (instanceId: string) => void;
  hasLogDrawer: boolean;
}

export function GlobalDropOverlay({
  nav,
  dragHoverPaths,
  dragPreviews,
  blockedModalVisible,
  modpackModalOpen,
  targetInstanceName,
  importingOverlay,
  globalImportToast,
  onDismissToast,
  onOpenModsModal,
  onOpenComponentsModal,
  hasLogDrawer,
}: Props) {
  const firstHoverPath = dragHoverPaths?.[0] ?? "";
  const isEasyTierDrop =
    !blockedModalVisible &&
    !modpackModalOpen &&
    nav === "multiplayer" &&
    dragHoverPaths?.length === 1 &&
    /easytier.*\.zip$/i.test(firstHoverPath);
  const isModpackDrop =
    !blockedModalVisible &&
    !modpackModalOpen &&
    dragHoverPaths?.length === 1 &&
    (firstHoverPath.toLowerCase().endsWith(".mrpack") ||
      dragPreviews[0]?.action === "modpackHint");

  const hoverTitle = blockedModalVisible
    ? `导入 ${dragHoverPaths?.length ?? 0} 个文件`
    : modpackModalOpen
      ? "选择整合包"
      : isEasyTierDrop
        ? "安装联机组件"
        : isModpackDrop
          ? "导入整合包"
          : `导入 ${dragHoverPaths?.length ?? 0} 个文件`;

  const hoverSubtitle = blockedModalVisible
    ? "手动下载列表"
    : modpackModalOpen || isEasyTierDrop || isModpackDrop
      ? null
      : `目标版本：${targetInstanceName ?? "请先新建版本"}`;

  return (
    <>
      {dragHoverPaths && dragHoverPaths.length > 0 && (
        <div
          className="pointer-events-none fixed top-11 bottom-4 left-4 z-[90] flex items-center justify-center bg-black/55 p-6"
          style={{ right: "var(--mc-hero-zone-w)" }}
        >
          <div className="mc-slab w-full max-w-xl p-6 text-center text-[#262626]">
            <div className="mc-face-slot mx-auto flex h-12 w-12 items-center justify-center">
              <McSpriteIcon name="hopper" size={26} />
            </div>
            <h2 className="mt-3 text-base font-black text-[#1a1a1a]">
              {hoverTitle}
            </h2>
            {hoverSubtitle && (
              <p className="mt-1 text-xs font-extrabold text-[#2a641c]">
                {hoverSubtitle}
              </p>
            )}
            {dragPreviews.length > 0 && !isEasyTierDrop && (
              <div className="mt-3.5 max-h-48 space-y-1.5 overflow-hidden text-left">
                {dragPreviews.slice(0, 5).map((p) => (
                  <div
                    key={p.sourcePath}
                    className="mc-chest-well flex items-center justify-between gap-2 px-3 py-1.5 text-xs"
                  >
                    <span className="truncate font-extrabold text-[#1a1a1a]">
                      {p.displayTitle}
                    </span>
                    <span className="shrink-0 border border-[#2a641c] bg-[#3c8527] px-1.5 py-0.5 text-[10px] font-black text-white">
                      {formatDropActionLabel(p.action)}
                    </span>
                  </div>
                ))}
                {dragHoverPaths.length > 5 && (
                  <div className="text-center text-[11px] font-bold text-[#404040]">
                    还有 {dragHoverPaths.length - 5} 个文件...
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {importingOverlay && (
        <div
          className={`mc-slab pointer-events-auto fixed z-[75] flex items-center gap-2.5 px-3.5 py-2.5 text-xs font-extrabold text-[#262626] ${
            hasLogDrawer ? "bottom-[21rem]" : "bottom-5"
          }`}
          style={{ right: "var(--mc-hero-zone-w)" }}
        >
          <Loader2 className="h-4 w-4 animate-spin text-[#2a641c]" />
          <span>
            正在导入 {importingOverlay.count} 个文件到「
            {importingOverlay.instanceName}」...
          </span>
        </div>
      )}

      {globalImportToast &&
        !importingOverlay &&
        (() => {
          const rep = globalImportToast.report;
          const hasErrors = rep.errorCount > 0;
          const hasWarningsOrSkips =
            rep.warningCount > 0 || rep.skippedCount > 0;
          const problemItems = rep.items.filter(
            (it) => it.status !== "installed" && it.status !== "queued",
          );
          return (
            <div
              className={`mc-slab pointer-events-auto fixed z-[75] w-full max-w-md p-3.5 text-[#262626] ${
                hasLogDrawer ? "bottom-[21rem]" : "bottom-5"
              }`}
              style={{ right: "var(--mc-hero-zone-w)" }}
            >
              <div className="flex items-start justify-between gap-2 border-b-2 border-[#555555] pb-2 shadow-[0_2px_0_0_#ffffff]">
                <div
                  className={`flex items-center gap-2 text-xs font-black ${
                    hasErrors
                      ? "text-[#8f1d1d]"
                      : hasWarningsOrSkips
                        ? "text-[#784f0d]"
                        : "text-[#1d4d13]"
                  }`}
                >
                  <McSpriteIcon
                    name={
                      hasErrors
                        ? "barrier"
                        : hasWarningsOrSkips
                          ? "redstone_torch"
                          : "emerald"
                    }
                    size={16}
                  />
                  <span>已导入到「{globalImportToast.instanceName}」</span>
                </div>
                <button
                  type="button"
                  onClick={onDismissToast}
                  className="mc-chest-btn flex h-6 w-6 items-center justify-center"
                  aria-label="关闭提示"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>

              <p className="mt-2 text-xs font-bold text-[#262626]">
                成功 {rep.installedCount} 项
                {rep.queuedCount > 0
                  ? ` · 退出游戏后生效 ${rep.queuedCount} 项`
                  : ""}
                {rep.warningCount > 0 ? ` · 提示 ${rep.warningCount} 项` : ""}
                {rep.skippedCount > 0 ? ` · 跳过 ${rep.skippedCount} 项` : ""}
                {rep.errorCount > 0 ? ` · 失败 ${rep.errorCount} 项` : ""}
              </p>

              {problemItems.length > 0 && (
                <div className="mc-chest-well mc-chest-scrollbar mt-2 max-h-28 space-y-1 overflow-y-auto p-2 text-[11px]">
                  {problemItems.slice(0, 4).map((it, idx) => (
                    <div
                      key={`${it.sourcePath}-${idx}`}
                      className="truncate font-semibold text-[#1f1f1f]"
                    >
                      <span className="font-mono font-black text-[#784f0d]">
                        {it.targetLabel}
                      </span>
                      ：<span className="text-[#404040]">{it.detail}</span>
                    </div>
                  ))}
                  {problemItems.length > 4 && (
                    <div className="font-bold text-[#555555]">
                      还有 {problemItems.length - 4} 条提示...
                    </div>
                  )}
                </div>
              )}

              {rep.vanillaModWarning && (
                <div className="mt-2 border-2 border-[#784f0d] bg-[#e6d5a7] px-2.5 py-1.5 text-[11px] font-bold text-[#4a2e04]">
                  当前为原版，请先安装加载器才能使用模组。
                </div>
              )}

              <div className="mt-3 flex flex-wrap gap-2">
                <button
                  type="button"
                  onClick={() => {
                    onOpenModsModal(globalImportToast.instanceId);
                    onDismissToast();
                  }}
                  className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-3 py-1 text-xs font-black"
                >
                  <McSpriteIcon name="chest" size={14} />
                  <span>Mod 管理</span>
                </button>
                {rep.vanillaModWarning && (
                  <button
                    type="button"
                    onClick={() => {
                      onOpenComponentsModal(globalImportToast.instanceId);
                      onDismissToast();
                    }}
                    className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1 px-3 py-1 text-xs font-black"
                  >
                    <McSpriteIcon name="knowledge_book" size={14} />
                    <span>安装加载器</span>
                  </button>
                )}
              </div>
            </div>
          );
        })()}
    </>
  );
}
