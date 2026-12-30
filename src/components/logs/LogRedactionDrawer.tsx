import { CloudUpload, Loader2, ShieldCheck, X } from "lucide-react";

import type { RedactionPreviewDto } from "../../bindings";
import { formatBytes } from "../../utils/formatters";

interface Props {
  uploadPreview: RedactionPreviewDto;
  keepServerIps: boolean;
  previewingUpload: boolean;
  uploadingMclogs: boolean;
  onToggleKeepServerIps: (next: boolean) => void;
  onConfirmUpload: () => void;
  onClose: () => void;
}

export function LogRedactionDrawer({
  uploadPreview,
  keepServerIps,
  previewingUpload,
  uploadingMclogs,
  onToggleKeepServerIps,
  onConfirmUpload,
  onClose,
}: Props) {
  return (
    <div className="border-b border-violet-500/40 bg-slate-900/95 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-semibold text-violet-200">
          <ShieldCheck className="h-4 w-4 text-emerald-400" />
          上传前预览（已自动隐藏账号、令牌和本地路径）
        </div>
        <button
          type="button"
          disabled={previewingUpload || uploadingMclogs}
          onClick={onClose}
          className="text-slate-400 hover:text-white disabled:opacity-40"
        >
          <X className="h-4 w-4" />
        </button>
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-2 font-mono text-[11px] text-slate-300">
        <span className="rounded bg-slate-950 px-2 py-0.5 text-emerald-300">
          已隐藏敏感信息：{uploadPreview.summary.totalRedactions} 处
        </span>
        <span className="text-slate-400">
          {uploadPreview.originalLines} 行 · {formatBytes(uploadPreview.originalBytes)}
        </span>
      </div>
      <pre className="mt-2 max-h-36 overflow-auto rounded-xl border border-slate-800 bg-slate-950 p-2.5 font-mono text-[11px] text-slate-300 whitespace-pre-wrap break-all">
        {uploadPreview.sanitizedText.slice(0, 6000) || "(日志为空)"}
      </pre>
      <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2">
        <label className="flex items-center gap-1.5 text-xs text-slate-400">
          <input
            type="checkbox"
            disabled={previewingUpload || uploadingMclogs}
            checked={keepServerIps}
            onChange={(e) => onToggleKeepServerIps(e.target.checked)}
            className="accent-violet-500 disabled:opacity-40"
          />
          保留服务器 IP 地址
        </label>
        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={previewingUpload || uploadingMclogs}
            onClick={onClose}
            className="rounded-lg border border-slate-700 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            取消
          </button>
          <button
            type="button"
            disabled={uploadingMclogs}
            onClick={onConfirmUpload}
            className="flex items-center gap-1.5 rounded-lg bg-violet-500 px-3.5 py-1.5 text-xs font-bold text-white hover:bg-violet-400 disabled:opacity-40"
          >
            {uploadingMclogs ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <CloudUpload className="h-3.5 w-3.5" />
            )}
            确认上传 (mclo.gs)
          </button>
        </div>
      </div>
    </div>
  );
}
