import { AlertTriangle, CheckCircle2, Loader2, Upload, X } from "lucide-react";

import type { DroppedPathInspection_Serialize } from "../bindings";
import type { NavTab } from "../hooks/useAppSubscriptions";
import type { GlobalImportToastState } from "../hooks/useGlobalFileDrop";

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
    ? `松手导入 ${dragHoverPaths?.length ?? 0} 个文件`
    : modpackModalOpen
      ? "松手选择整合包"
      : isEasyTierDrop
        ? "松手离线安装联机组件 (EasyTier)"
        : isModpackDrop
          ? "松手导入整合包"
          : `松手导入 ${dragHoverPaths?.length ?? 0} 个文件`;

  const hoverSubtitle = blockedModalVisible
    ? "导入到当前手动下载列表"
    : modpackModalOpen
      ? "仅支持单个 .mrpack / .zip 整合包压缩文件"
      : isEasyTierDrop
        ? "将自动校验并部署到本地联机组件目录"
        : isModpackDrop
          ? "将打开整合包导入向导"
          : `目标版本：${targetInstanceName ?? "请先新建游戏版本"}`;

  return (
    <>
      {dragHoverPaths && dragHoverPaths.length > 0 && (
        <div className="pointer-events-none fixed inset-0 z-[90] flex items-center justify-center bg-slate-950/80 p-8 backdrop-blur-sm">
          <div className="w-full max-w-xl rounded-3xl border-2 border-dashed border-emerald-400/75 bg-slate-900/95 p-8 text-center shadow-2xl">
            <div className="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl bg-emerald-500/20 text-emerald-300">
              <Upload className="h-7 w-7" />
            </div>
            <h2 className="mt-4 text-lg font-bold text-white">{hoverTitle}</h2>
            <p className="mt-1 text-xs text-emerald-300">{hoverSubtitle}</p>
            {dragPreviews.length > 0 && !isEasyTierDrop && (
              <div className="mt-4 max-h-48 space-y-1.5 overflow-hidden text-left">
                {dragPreviews.slice(0, 5).map((p) => (
                  <div
                    key={p.sourcePath}
                    className="flex items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-950/90 px-3 py-2 text-xs"
                  >
                    <span className="truncate font-semibold text-slate-100">{p.displayTitle}</span>
                    <span className="shrink-0 text-[10px] text-emerald-400">
                      {formatDropActionLabel(p.action)}
                    </span>
                  </div>
                ))}
                {dragHoverPaths.length > 5 && (
                  <div className="text-center text-[11px] text-slate-400">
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
          className={`fixed right-5 z-[75] flex items-center gap-2.5 rounded-2xl border border-cyan-500/40 bg-slate-900/95 px-4 py-3 text-xs text-cyan-200 shadow-2xl backdrop-blur ${
            hasLogDrawer ? "bottom-[21rem]" : "bottom-5"
          }`}
        >
          <Loader2 className="h-4 w-4 animate-spin text-cyan-400" />
          <span>
            正在导入 {importingOverlay.count} 个文件到「{importingOverlay.instanceName}」...
          </span>
        </div>
      )}

      {globalImportToast &&
        !importingOverlay &&
        (() => {
          const rep = globalImportToast.report;
          const hasErrors = rep.errorCount > 0;
          const hasWarningsOrSkips = rep.warningCount > 0 || rep.skippedCount > 0;
          const problemItems = rep.items.filter(
            (it) => it.status !== "installed" && it.status !== "queued",
          );
          return (
            <div
              className={`fixed right-5 z-[75] w-full max-w-md rounded-2xl border bg-slate-900/95 p-4 shadow-2xl backdrop-blur ${
                hasLogDrawer ? "bottom-[21rem]" : "bottom-5"
              } ${
                hasErrors
                  ? "border-rose-500/45"
                  : hasWarningsOrSkips
                    ? "border-amber-500/45"
                    : "border-emerald-500/40"
              }`}
            >
              <div className="flex items-start justify-between gap-2">
                <div
                  className={`flex items-center gap-2 text-xs font-semibold ${
                    hasErrors
                      ? "text-rose-300"
                      : hasWarningsOrSkips
                        ? "text-amber-300"
                        : "text-emerald-300"
                  }`}
                >
                  {hasErrors || hasWarningsOrSkips ? (
                    <AlertTriangle className="h-4 w-4 shrink-0" />
                  ) : (
                    <CheckCircle2 className="h-4 w-4 shrink-0" />
                  )}
                  已导入到「{globalImportToast.instanceName}」
                </div>
                <button
                  type="button"
                  onClick={onDismissToast}
                  className="text-slate-400 hover:text-slate-100"
                >
                  <X className="h-4 w-4" />
                </button>
              </div>
              <p className="mt-1.5 text-xs text-slate-300">
                成功 {rep.installedCount} 项
                {rep.queuedCount > 0 ? ` · 退出游戏后生效 ${rep.queuedCount} 项` : ""}
                {rep.warningCount > 0 ? ` · 提示 ${rep.warningCount} 项` : ""}
                {rep.skippedCount > 0 ? ` · 跳过 ${rep.skippedCount} 项` : ""}
                {rep.errorCount > 0 ? ` · 失败 ${rep.errorCount} 项` : ""}
              </p>
              {problemItems.length > 0 && (
                <div className="mt-2 max-h-28 space-y-1 overflow-y-auto rounded-xl border border-slate-800 bg-slate-950/80 p-2 text-[11px]">
                  {problemItems.slice(0, 4).map((it, idx) => (
                    <div key={`${it.sourcePath}-${idx}`} className="truncate text-slate-300">
                      <span className="font-mono text-amber-300">{it.targetLabel}</span>：
                      <span className="text-slate-400">{it.detail}</span>
                    </div>
                  ))}
                  {problemItems.length > 4 && (
                    <div className="text-slate-500">还有 {problemItems.length - 4} 条提示...</div>
                  )}
                </div>
              )}
              {rep.vanillaModWarning && (
                <div className="mt-2 rounded-xl border border-amber-500/35 bg-amber-500/15 px-3 py-2 text-[11px] text-amber-200">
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
                  className="rounded-lg bg-emerald-500/20 px-3 py-1 text-xs font-medium text-emerald-200 hover:bg-emerald-500/30"
                >
                  Mod 管理
                </button>
                {rep.vanillaModWarning && (
                  <button
                    type="button"
                    onClick={() => {
                      onOpenComponentsModal(globalImportToast.instanceId);
                      onDismissToast();
                    }}
                    className="rounded-lg bg-amber-400 px-3 py-1 text-xs font-semibold text-slate-950 hover:bg-amber-300"
                  >
                    安装加载器
                  </button>
                )}
              </div>
            </div>
          );
        })()}
    </>
  );
}
