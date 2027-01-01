import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Copy, Loader2, Maximize2, Minimize2, Regex, X } from "lucide-react";

import { commands } from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";
import { LogRedactionDrawer } from "./logs/LogRedactionDrawer";
import { useLiveLogStream } from "./logs/useLiveLogStream";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

interface Props {
  instanceId: string;
  instanceName: string;
  onClose: () => void;
}

export function LiveLogDrawer({ instanceId, instanceName, onClose }: Props) {
  const showError = useUiStore((s) => s.showError);
  const stream = useLiveLogStream(instanceId);

  const [autoScroll, setAutoScroll] = useState(true);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const parentRef = useRef<HTMLDivElement | null>(null);

  // Priority 45/40 stays strictly below top-level modals (50+, e.g. CrashReportModal)
  useModalEscape(
    "log-upload-preview",
    45,
    Boolean(stream.uploadPreview),
    !stream.previewingUpload && !stream.uploadingMclogs,
    () => stream.setUploadPreview(null),
  );
  useModalEscape(
    "log-drawer-fullscreen",
    40,
    isFullscreen && !stream.uploadPreview,
    !stream.previewingUpload && !stream.uploadingMclogs,
    () => setIsFullscreen(false),
  );

  const virtualizer = useVirtualizer({
    count: stream.filtered.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 22,
    overscan: 24,
  });

  useEffect(() => {
    if (stream.selectedSource === "__live__" && autoScroll && stream.filtered.length > 0) {
      virtualizer.scrollToIndex(stream.filtered.length - 1, { align: "end" });
    }
  }, [stream.selectedSource, stream.filtered.length, stream.lineSeq, autoScroll, virtualizer]);

  return (
    <section
      style={{ right: "var(--mc-hero-zone-w)" }}
      className={
        isFullscreen
          ? "mc-slab pointer-events-auto fixed top-11 bottom-4 left-4 z-45 flex flex-col overflow-hidden p-2.5 text-[#262626]"
          : "mc-slab pointer-events-auto fixed bottom-4 left-4 z-35 flex flex-col overflow-hidden p-2.5 text-[#262626]"
      }
      aria-label={`游戏日志 · ${instanceName}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b-2 border-[#555555] pb-2 shadow-[0_2px_0_0_#ffffff]">
        <div className="flex flex-wrap items-center gap-2 text-xs font-black text-[#1a1a1a]">
          <McSpriteIcon name="writable_book" size={16} />
          <span>游戏日志 · {instanceName}</span>
          <select
            value={stream.selectedSource}
            onChange={(e) => stream.setSelectedSource(e.target.value)}
            className="mc-chest-input cursor-pointer px-2 py-1 font-mono text-[11px] font-bold outline-none"
          >
            <option value="__live__">实时日志 ({stream.lines.length} 行)</option>
            {stream.logFilesQuery.data?.map((f) => (
              <option key={f.relativePath} value={f.relativePath}>
                {f.relativePath} ({formatBytes(f.sizeBytes)})
              </option>
            ))}
          </select>
          <span className="border border-[#555555] bg-[#b4b4b4] px-1.5 py-0.5 font-mono text-[11px] font-bold text-[#262626]">
            {stream.filtered.length} / {stream.activeLines.length}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1">
          <button
            type="button"
            disabled={stream.diagnosing}
            onClick={() => void stream.handleDiagnoseNow()}
            className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-2.5 py-1 text-xs font-black"
          >
            {stream.diagnosing ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <McSpriteIcon name="spyglass" size={14} />
            )}
            <span>崩溃分析</span>
          </button>
          <button
            type="button"
            disabled={stream.exportingZip}
            onClick={() => void stream.handleExportZip()}
            className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-xs font-extrabold"
          >
            {stream.exportingZip ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <McSpriteIcon name="hopper" size={14} />
            )}
            <span>导出错误报告</span>
          </button>
          <button
            type="button"
            disabled={stream.previewingUpload}
            onClick={() => void stream.loadRedactionPreview(stream.keepServerIps)}
            className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1 px-2.5 py-1 text-xs font-black"
          >
            {stream.previewingUpload ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <McSpriteIcon name="ender_pearl" size={14} />
            )}
            <span>上传日志</span>
          </button>

          <button
            type="button"
            onClick={() => void stream.handleCopy()}
            className="mc-chest-btn inline-flex items-center gap-1 px-2 py-1 text-xs font-extrabold"
          >
            <Copy className="h-3.5 w-3.5" />
            <span>{stream.copied ? "已复制" : "复制"}</span>
          </button>
          {stream.selectedSource === "__live__" && (
            <button
              type="button"
              onClick={stream.clearLiveLines}
              className="mc-chest-btn flex h-7 w-7 items-center justify-center"
              title="清空"
              aria-label="清空"
            >
              <McSpriteIcon name="cauldron" size={14} />
            </button>
          )}
          <button
            type="button"
            onClick={() => setIsFullscreen((v) => !v)}
            className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            title={isFullscreen ? "还原" : "全屏"}
            aria-label={isFullscreen ? "还原" : "全屏"}
          >
            {isFullscreen ? <Minimize2 className="h-3.5 w-3.5" /> : <Maximize2 className="h-3.5 w-3.5" />}
          </button>
          <button
            type="button"
            onClick={onClose}
            className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            aria-label="关闭"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>

      <div className="mc-chest-well mt-2 flex flex-wrap items-center justify-between gap-2 px-2.5 py-1.5">
        <div className="flex flex-wrap items-center gap-1">
          {(["all", "fatal", "error", "warn", "info", "debug"] as const).map((lvl) => {
            const count = lvl === "all" ? stream.activeLines.length : stream.levelCounts[lvl];
            const active = stream.levelFilter === lvl;
            return (
              <button
                key={lvl}
                type="button"
                onClick={() => stream.setLevelFilter(lvl)}
                className={`mc-chest-chip px-2 py-0.5 font-mono text-[11px] font-extrabold ${
                  active ? "is-active" : ""
                }`}
              >
                {lvl.toUpperCase()} ({count})
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="mc-chest-input flex items-center">
            <input
              type="text"
              value={stream.search}
              onChange={(e) => stream.setSearch(e.target.value)}
              placeholder={
                stream.useRegex ? "正则表达式过滤，如 Caused by:.*" : "搜索日志关键词..."
              }
              className="w-48 bg-transparent px-2.5 py-1 text-xs font-bold text-white outline-none placeholder:text-[#9a9a9a]"
            />
            <button
              type="button"
              onClick={() => stream.setUseRegex((v) => !v)}
              title="切换正则匹配 (RegEx)"
              aria-label="切换正则匹配 (RegEx)"
              className={`mr-1 border px-1.5 py-0.5 font-mono text-[11px] ${
                stream.useRegex
                  ? "border-[#1d4d13] bg-[#3c8527] text-white"
                  : "border-transparent text-[#a0a0a0] hover:text-white"
              }`}
            >
              <Regex className="h-3.5 w-3.5" />
            </button>
          </div>
          {stream.compiledRegex.error && (
            <span className="text-[11px] font-bold text-[#8f1d1d]">
              正则语法错：{stream.compiledRegex.error}
            </span>
          )}
          {stream.selectedSource === "__live__" && (
            <label className="flex cursor-pointer items-center gap-1 text-xs font-extrabold text-[#1f1f1f]">
              <input
                type="checkbox"
                checked={autoScroll}
                onChange={(e) => setAutoScroll(e.target.checked)}
                className="accent-[#3c8527]"
              />
              <span>自动滚动</span>
            </label>
          )}
        </div>
      </div>

      {stream.exportedZip && (
        <div className="mt-2 flex flex-wrap items-center justify-between gap-2 border-2 border-[#2b5b6e] bg-[#cbe1ea] px-3 py-1.5 text-xs font-bold text-[#133340]">
          <span className="truncate font-mono">已导出错误报告：{stream.exportedZip.zipPath}</span>
          <button
            type="button"
            onClick={() => stream.setExportedZip(null)}
            className="text-[#133340] hover:text-black"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {stream.uploadResult && (
        <div className="mt-2 flex flex-wrap items-center justify-between gap-2 border-2 border-[#2a641c] bg-[#cfe6c8] px-3 py-1.5 text-xs font-bold text-[#194010]">
          <div className="flex flex-wrap items-center gap-2">
            <McSpriteIcon name="emerald" size={15} />
            <span>已上传日志：</span>
            <code className="border border-black bg-black px-2 py-0.5 font-mono text-[#80ff20]">
              {stream.uploadResult.url}
            </code>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => void stream.handleCopyUploadUrl(stream.uploadResult!.url)}
              className="mc-chest-btn mc-chest-btn-primary px-2.5 py-0.5 text-[11px] font-black"
            >
              {stream.copiedUrl ? "已复制" : "复制链接"}
            </button>
            <button
              type="button"
              onClick={() =>
                commands
                  .openExternalUrl(stream.uploadResult!.url)
                  .catch((e) => showError(normalizeCommandError(e)))
              }
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-0.5 text-[11px] font-extrabold"
            >
              <McSpriteIcon name="ender_pearl" size={12} />
              <span>打开</span>
            </button>
            <button
              type="button"
              onClick={() => stream.setUploadResult(null)}
              className="text-[#194010] hover:text-black"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {stream.uploadPreview && (
        <LogRedactionDrawer
          uploadPreview={stream.uploadPreview}
          keepServerIps={stream.keepServerIps}
          previewingUpload={stream.previewingUpload}
          uploadingMclogs={stream.uploadingMclogs}
          onToggleKeepServerIps={(next) => {
            stream.setKeepServerIps(next);
            void stream.loadRedactionPreview(next);
          }}
          onConfirmUpload={() => void stream.handleConfirmUploadMclogs()}
          onClose={() => stream.setUploadPreview(null)}
        />
      )}

      <div
        ref={parentRef}
        className={`mc-chest-scrollbar mt-2 ${
          isFullscreen ? "min-h-0 flex-1" : "h-56"
        } overflow-y-auto border-2 border-black bg-black px-3 py-2 font-mono text-[11.5px]`}
      >
        {stream.loadingHistorical ? (
          <div className="flex h-full items-center justify-center gap-2 text-[#aaaaaa]">
            <Loader2 className="h-4 w-4 animate-spin text-[#80ff20]" />
            <span>读取日志中...</span>
          </div>
        ) : stream.filtered.length === 0 ? (
          <div className="flex h-full items-center justify-center text-[#aaaaaa]">
            {stream.activeLines.length === 0 ? "暂无日志输出" : "没有匹配的日志"}
          </div>
        ) : (
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualizer.getVirtualItems().map((vRow) => {
              const item = stream.filtered[vRow.index];
              if (!item) return null;
              const colorClass =
                item.stream === "system"
                  ? "text-[#55ffff]"
                  : item.level === "fatal" || item.level === "error"
                    ? "text-[#ff5555]"
                    : item.level === "warn"
                      ? "text-[#ffaa00]"
                      : item.level === "debug"
                        ? "text-[#aaaaaa]"
                        : "text-[#f0f0f0]";
              return (
                <div
                  key={vRow.key}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    height: `${vRow.size}px`,
                    transform: `translateY(${vRow.start}px)`,
                  }}
                  className={`truncate leading-[22px] ${colorClass}`}
                  title={item.text}
                >
                  {item.text}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}
