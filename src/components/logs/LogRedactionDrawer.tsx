import { Loader2, X } from "lucide-react";

import type { RedactionPreviewDto } from "../../bindings";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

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
    <div className="mc-chest-well mt-2 p-3 text-[#262626]">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2 text-xs font-black text-[#1a1a1a]">
          <McSpriteIcon name="knowledge_book" size={15} />
          <span>上传前预览（已自动隐藏账号、令牌和本地路径）</span>
        </div>
        <button
          type="button"
          disabled={previewingUpload || uploadingMclogs}
          onClick={onClose}
          className="mc-chest-btn flex h-6 w-6 items-center justify-center"
          aria-label="关闭预览"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="mt-2 flex flex-wrap items-center gap-2 font-mono text-[11px] font-bold">
        <span className="border border-[#1d4d13] bg-[#3c8527] px-2 py-0.5 text-white">
          已隐藏敏感信息：{uploadPreview.summary.totalRedactions} 处
        </span>
        <span className="text-[#404040]">
          {uploadPreview.originalLines} 行 ·{" "}
          {formatBytes(uploadPreview.originalBytes)}
        </span>
      </div>

      <pre className="mc-chest-scrollbar mt-2 max-h-36 overflow-auto border-2 border-black bg-black p-2.5 font-mono text-[11px] break-all whitespace-pre-wrap text-[#e5e5e5]">
        {uploadPreview.sanitizedText.slice(0, 6000) || "(日志为空)"}
      </pre>

      <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2">
        <label className="flex cursor-pointer items-center gap-1.5 text-xs font-extrabold text-[#1f1f1f]">
          <input
            type="checkbox"
            disabled={previewingUpload || uploadingMclogs}
            checked={keepServerIps}
            onChange={(e) => onToggleKeepServerIps(e.target.checked)}
            className="accent-[#3c8527] disabled:opacity-40"
          />
          <span>保留服务器 IP 地址</span>
        </label>
        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={previewingUpload || uploadingMclogs}
            onClick={onClose}
            className="mc-chest-btn px-3 py-1 text-xs font-extrabold"
          >
            取消
          </button>
          <button
            type="button"
            disabled={uploadingMclogs}
            onClick={onConfirmUpload}
            className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1.5 px-3.5 py-1 text-xs font-black"
          >
            {uploadingMclogs ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <McSpriteIcon name="ender_pearl" size={14} />
            )}
            <span>确认上传 (mclo.gs)</span>
          </button>
        </div>
      </div>
    </div>
  );
}
