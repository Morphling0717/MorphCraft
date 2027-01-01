import {
  AlertTriangle,
  CheckCircle2,
  Loader2,
  ShieldCheck,
  X,
} from "lucide-react";

import type {
  ImportPathsReport_Serialize,
  PendingMutationDto,
  RollbackReportDto_Serialize,
} from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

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
  const hasAny =
    showImportBox ||
    pendingMutations.length > 0 ||
    Boolean(statusBanner) ||
    Boolean(importReport) ||
    Boolean(rollbackReport);

  if (!hasAny) return null;

  return (
    <div className="shrink-0 space-y-2">
      {showImportBox && (
        <div className="mc-chest-well p-3">
          <div className="flex items-center justify-between">
            <span className="text-xs font-black text-[#262626]">
              导入本地文件
            </span>
            <button
              type="button"
              onClick={onCloseImportBox}
              className="text-xs font-bold text-[#555555] hover:text-[#1a1a1a]"
            >
              收起
            </button>
          </div>
          <textarea
            rows={2}
            value={importPathDraft}
            onChange={(e) => onChangeImportPathDraft(e.target.value)}
            placeholder="每行输入一个文件或文件夹路径..."
            className="mc-chest-input mt-2 w-full px-2.5 py-1.5 font-mono text-xs outline-none placeholder:text-[#9a9a9a]"
          />
          <div className="mt-2 flex items-center justify-end">
            <button
              type="button"
              disabled={busyKey !== null || importPathDraft.trim().length === 0}
              onClick={onImportPaths}
              className="mc-chest-btn mc-chest-btn-primary inline-flex shrink-0 items-center gap-1.5 px-3.5 py-1 text-xs font-black"
            >
              {busyKey === "import" && (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              )}
              <span>导入</span>
            </button>
          </div>
        </div>
      )}

      {pendingMutations.length > 0 && (
        <div className="border-2 border-[#784f0d] bg-[#e6d5a7] px-3 py-2 text-[#4a2e04]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="flex items-center gap-1.5 text-xs font-black">
              <McSpriteIcon name="clock_00" size={14} />
              <span>
                以下更改将在退出游戏后生效（{pendingMutations.length} 项）
              </span>
            </span>
            <div className="flex flex-wrap gap-1.5">
              {pendingMutations.slice(0, 4).map((pm) => (
                <span
                  key={pm.id}
                  className="inline-flex items-center gap-1 border border-[#784f0d] bg-[#f5ebd0] px-2 py-0.5 font-mono text-[10px] text-[#3a2202]"
                >
                  <span className="max-w-[180px] truncate">{pm.summary}</span>
                  <button
                    type="button"
                    disabled={busyKey !== null}
                    onClick={() => onCancelPendingMutation(pm.id)}
                    className="font-black text-[#8a5200] hover:text-black disabled:opacity-40"
                    title="撤销"
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
          </div>
        </div>
      )}

      {statusBanner && (
        <div className="flex items-center justify-between gap-2 border-2 border-[#2a641c] bg-[#cfe6c8] px-3 py-1.5 text-xs text-[#194010]">
          <span className="flex items-center gap-2 font-bold">
            <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-[#2a641c]" />
            <span>{statusBanner}</span>
          </span>
          <button
            type="button"
            onClick={onDismissStatusBanner}
            className="text-[#2a641c] hover:text-black"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {importReport && (
        <div className="space-y-2 border-2 border-[#2b5b6e] bg-[#cbe1ea] p-2.5 text-xs text-[#133340]">
          <div className="flex items-center justify-between font-black">
            <span>
              导入完成：成功 {importReport.installedCount}
              {importReport.queuedCount > 0
                ? ` · 退出后生效 ${importReport.queuedCount}`
                : ""}
              {importReport.warningCount > 0
                ? ` · 提示 ${importReport.warningCount}`
                : ""}
              {importReport.skippedCount > 0
                ? ` · 跳过 ${importReport.skippedCount}`
                : ""}
              {importReport.errorCount > 0
                ? ` · 失败 ${importReport.errorCount}`
                : ""}
            </span>
            <button
              type="button"
              onClick={onDismissImportReport}
              className="text-[#2b5b6e] hover:text-black"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
          {importReport.vanillaModWarning && (
            <div className="flex flex-wrap items-center justify-between gap-2 border border-[#784f0d] bg-[#e6d5a7] px-2.5 py-1.5 text-[#4a2e04]">
              <span className="font-bold">
                当前版本未安装加载器，模组无法生效。
              </span>
              {onOpenComponents && (
                <button
                  type="button"
                  onClick={() => {
                    onCloseModal();
                    onOpenComponents();
                  }}
                  className="mc-chest-btn mc-chest-btn-amber px-2.5 py-0.5 text-[11px] font-black"
                >
                  安装加载器
                </button>
              )}
            </div>
          )}
        </div>
      )}

      {rollbackReport && (
        <div className="flex items-start justify-between gap-3 border-2 border-[#2a641c] bg-[#cfe6c8] p-2.5 text-xs text-[#194010]">
          <div className="space-y-1">
            <div className="flex items-center gap-1.5 font-black">
              <ShieldCheck className="h-4 w-4 text-[#2a641c]" />
              <span>已恢复到所选备份</span>
            </div>
            <div className="font-semibold">
              恢复 {rollbackReport.restoredFiles} 项 · 切换状态{" "}
              {rollbackReport.toggledFiles} 项 · 删除{" "}
              {rollbackReport.removedFiles} 项 ·{" "}
              {rollbackReport.configRestored ? "已恢复配置 · " : ""}
              存档未改动。
            </div>
            {rollbackReport.componentDriftWarning && (
              <div className="mt-1 border border-[#784f0d] bg-[#e6d5a7] px-2.5 py-1 text-[11px] font-bold text-[#4a2e04]">
                <AlertTriangle className="mr-1 inline h-3.5 w-3.5" />
                {rollbackReport.componentDriftWarning}
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={onDismissRollbackReport}
            className="text-[#2a641c] hover:text-black"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      )}
    </div>
  );
}
