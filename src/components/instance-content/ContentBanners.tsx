import {
  AlertTriangle,
  CheckCircle2,
  Clock,
  Loader2,
  ShieldCheck,
  X,
} from "lucide-react";

import type {
  ImportPathsReport_Serialize,
  PendingMutationDto,
  RollbackReportDto_Serialize,
} from "../../bindings";

interface Props {
  showImportBox: boolean;
  onCloseImportBox: () => void;
  importPathDraft: string;
  onChangeImportPathDraft: (v: string) => void;
  onImportPaths: () => void;
  pendingMutations: PendingMutationDto[];
  onCancelPendingMutation: (mutationId: number) => void;
  statusBanner: string | null;
  onDismissStatusBanner: () => void;
  importReport: ImportPathsReport_Serialize | null;
  onDismissImportReport: () => void;
  onOpenComponents?: () => void;
  onCloseModal: () => void;
  rollbackReport: RollbackReportDto_Serialize | null;
  onDismissRollbackReport: () => void;
  busyKey: string | null;
}

export function ContentBanners({
  showImportBox,
  onCloseImportBox,
  importPathDraft,
  onChangeImportPathDraft,
  onImportPaths,
  pendingMutations,
  onCancelPendingMutation,
  statusBanner,
  onDismissStatusBanner,
  importReport,
  onDismissImportReport,
  onOpenComponents,
  onCloseModal,
  rollbackReport,
  onDismissRollbackReport,
  busyKey,
}: Props) {
  return (
    <>
      {showImportBox && (
        <div className="rounded-2xl border border-emerald-500/35 bg-emerald-500/5 p-4">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-emerald-200">
              导入本地文件（Mod、资源包、光影或存档）
            </span>
            <button
              type="button"
              onClick={onCloseImportBox}
              className="text-xs text-slate-400 hover:text-slate-200"
            >
              收起
            </button>
          </div>
          <textarea
            rows={3}
            value={importPathDraft}
            onChange={(e) => onChangeImportPathDraft(e.target.value)}
            placeholder="每行粘贴一个文件或文件夹路径"
            className="mt-2 w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder:text-slate-600 focus:border-emerald-500 focus:outline-none"
          />
          <div className="mt-2.5 flex items-center justify-between gap-2">
            <span className="text-[11px] text-slate-400">也可以直接将文件拖入窗口安装。</span>
            <button
              type="button"
              disabled={busyKey !== null || importPathDraft.trim().length === 0}
              onClick={onImportPaths}
              className="flex shrink-0 items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-1.5 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              {busyKey === "import" && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              导入
            </button>
          </div>
        </div>
      )}

      {pendingMutations.length > 0 && (
        <div className="rounded-2xl border border-amber-500/35 bg-amber-500/10 p-3.5">
          <div className="flex items-center gap-2 text-xs font-semibold text-amber-200">
            <Clock className="h-4 w-4 text-amber-400" />
            以下更改将在退出游戏后生效（{pendingMutations.length} 项）
          </div>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {pendingMutations.map((pm) => (
              <span
                key={pm.id}
                className="inline-flex items-center gap-1.5 rounded-lg border border-amber-500/25 bg-slate-950/70 px-2 py-0.5 font-mono text-[11px] text-amber-100"
              >
                <span>{pm.summary}</span>
                <button
                  type="button"
                  disabled={busyKey !== null}
                  onClick={() => onCancelPendingMutation(pm.id)}
                  className="rounded px-1 text-amber-300 hover:bg-amber-500/25 hover:text-white disabled:opacity-40"
                  title="撤销"
                >
                  ×
                </button>
              </span>
            ))}
          </div>
        </div>
      )}

      {statusBanner && (
        <div className="flex items-center justify-between gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
          <span className="flex items-center gap-2">
            <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
            {statusBanner}
          </span>
          <button
            type="button"
            onClick={onDismissStatusBanner}
            className="text-slate-400 hover:text-slate-100"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {importReport && (
        <div className="space-y-2 rounded-2xl border border-cyan-500/35 bg-cyan-500/10 p-4 text-xs">
          <div className="flex items-center justify-between font-semibold text-cyan-200">
            <span>
              导入完成：成功 {importReport.installedCount}
              {importReport.queuedCount > 0 ? ` · 退出后生效 ${importReport.queuedCount}` : ""}
              {importReport.warningCount > 0 ? ` · 提示 ${importReport.warningCount}` : ""}
              {importReport.skippedCount > 0 ? ` · 跳过 ${importReport.skippedCount}` : ""}
              {importReport.errorCount > 0 ? ` · 失败 ${importReport.errorCount}` : ""}
            </span>
            <button
              type="button"
              onClick={onDismissImportReport}
              className="text-slate-400 hover:text-slate-100"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          {importReport.vanillaModWarning && (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-amber-500/40 bg-amber-500/15 px-3 py-2 text-amber-200">
              <span>当前为原版，请先安装加载器才能使用 Mod。</span>
              {onOpenComponents && (
                <button
                  type="button"
                  onClick={() => {
                    onCloseModal();
                    onOpenComponents();
                  }}
                  className="rounded-lg bg-amber-400 px-2.5 py-1 text-[11px] font-semibold text-slate-950 hover:bg-amber-300"
                >
                  安装加载器
                </button>
              )}
            </div>
          )}
          <div className="max-h-32 space-y-1 overflow-y-auto">
            {importReport.items.map((it, idx) => (
              <div
                key={`${it.sourcePath}-${idx}`}
                className="flex items-center justify-between gap-2 rounded-lg bg-slate-950/60 px-2.5 py-1 text-[11px]"
              >
                <span className="truncate font-mono text-slate-200">{it.targetLabel}</span>
                <span className="truncate text-slate-400">{it.detail}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {rollbackReport && (
        <div className="flex items-start justify-between gap-3 rounded-2xl border border-emerald-500/40 bg-emerald-500/15 p-4 text-xs text-emerald-100">
          <div className="space-y-1">
            <div className="flex items-center gap-1.5 font-semibold text-emerald-300">
              <ShieldCheck className="h-4 w-4" />
              已恢复到所选备份
            </div>
            <div>
              恢复 {rollbackReport.restoredFiles} 项 · 切换状态 {rollbackReport.toggledFiles} 项 ·
              移除 {rollbackReport.removedFiles} 项 ·{" "}
              {rollbackReport.configRestored ? "已恢复配置 · " : ""}
              存档与截图未改动。
            </div>
            {rollbackReport.componentDriftWarning && (
              <div className="mt-1.5 rounded-xl border border-amber-500/35 bg-amber-500/15 px-3 py-1.5 text-[11px] text-amber-200">
                <AlertTriangle className="mr-1 inline h-3.5 w-3.5 text-amber-400" />
                {rollbackReport.componentDriftWarning}
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={onDismissRollbackReport}
            className="text-emerald-300 hover:text-white"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      )}
    </>
  );
}
