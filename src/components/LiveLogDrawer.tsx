import { useEffect, useMemo, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  CheckCircle2,
  CloudUpload,
  Copy,
  ExternalLink,
  FileArchive,
  Loader2,
  Maximize2,
  Minimize2,
  Regex,
  Stethoscope,
  Terminal,
  Trash2,
  X,
} from "lucide-react";

import {
  commands,
  type DiagnosticExportDto,
  type GameLogBatch,
  type GameLogLine,
  type LogLevel,
  type MclogsUploadResultDto,
  type RedactionPreviewDto,
} from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { createSubscriptionId, formatBytes } from "../utils/formatters";
import { LogRedactionDrawer } from "./logs/LogRedactionDrawer";

interface Props {
  instanceId: string;
  instanceName: string;
  onClose: () => void;
}

const MAX_UI_LOG_LINES = 12000;

function classifyPlainTextLevel(line: string): LogLevel {
  const upper = line.toUpperCase();
  if (upper.includes("FATAL")) return "fatal";
  if (upper.includes("/ERROR") || upper.includes("[ERROR]") || upper.includes("EXCEPTION")) {
    return "error";
  }
  if (upper.includes("/WARN") || upper.includes("[WARN]")) return "warn";
  if (upper.includes("/DEBUG") || upper.includes("[DEBUG]")) return "debug";
  return "info";
}

export function LiveLogDrawer({ instanceId, instanceName, onClose }: Props) {
  const showError = useUiStore((s) => s.showError);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);

  const [lines, setLines] = useState<GameLogLine[]>([]);
  const [lineSeq, setLineSeq] = useState(0);
  const [selectedSource, setSelectedSource] = useState<string>("__live__");
  const [historicalLines, setHistoricalLines] = useState<GameLogLine[]>([]);
  const [loadingHistorical, setLoadingHistorical] = useState(false);

  const [levelFilter, setLevelFilter] = useState<LogLevel | "all">("all");
  const [search, setSearch] = useState("");
  const [useRegex, setUseRegex] = useState(false);
  const [autoScroll, setAutoScroll] = useState(true);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [copied, setCopied] = useState(false);

  const [diagnosing, setDiagnosing] = useState(false);
  const [exportingZip, setExportingZip] = useState(false);
  const [exportedZip, setExportedZip] = useState<DiagnosticExportDto | null>(null);
  const [previewingUpload, setPreviewingUpload] = useState(false);
  const [uploadPreview, setUploadPreview] = useState<RedactionPreviewDto | null>(null);
  const [keepServerIps, setKeepServerIps] = useState(false);
  const [uploadingMclogs, setUploadingMclogs] = useState(false);
  const [uploadResult, setUploadResult] = useState<MclogsUploadResultDto | null>(null);
  const [copiedUrl, setCopiedUrl] = useState(false);

  const parentRef = useRef<HTMLDivElement | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  // Priority 45/40 stays strictly below top-level modals (50+, e.g. CrashReportModal)
  useModalEscape(
    "log-upload-preview",
    45,
    Boolean(uploadPreview),
    !previewingUpload && !uploadingMclogs,
    () => setUploadPreview(null),
  );
  useModalEscape(
    "log-drawer-fullscreen",
    40,
    isFullscreen && !uploadPreview,
    !previewingUpload && !uploadingMclogs,
    () => setIsFullscreen(false),
  );

  const logFilesQuery = useQuery({
    queryKey: ["instance-log-files", instanceId],
    queryFn: () => commands.listInstanceLogFilesCmd(instanceId),
  });

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    let active = true;
    const subscriptionId = createSubscriptionId();
    setLines([]);
    setLineSeq(0);
    setSelectedSource("__live__");
    setHistoricalLines([]);
    setExportedZip(null);
    setUploadPreview(null);
    setUploadResult(null);

    const channel = new Channel<GameLogBatch>();
    channel.onmessage = (batch) => {
      if (!active || batch.instanceId !== instanceId) return;
      if (batch.lines.length === 0) return;
      setLines((prev) => {
        const merged = prev.concat(batch.lines);
        return merged.length > MAX_UI_LOG_LINES
          ? merged.slice(merged.length - MAX_UI_LOG_LINES)
          : merged;
      });
      setLineSeq((s) => s + batch.lines.length);
    };

    commands.subscribeGameLogs(instanceId, subscriptionId, channel).catch((err) => {
      if (active) showError(normalizeCommandError(err));
    });

    return () => {
      active = false;
      void commands.unsubscribeGameLogs(subscriptionId).catch(() => {});
    };
  }, [instanceId, showError]);

  useEffect(() => {
    if (selectedSource === "__live__") {
      setHistoricalLines([]);
      return;
    }
    let active = true;
    setLoadingHistorical(true);
    commands
      .readInstanceHistoricalLogCmd(instanceId, selectedSource)
      .then((raw) => {
        if (!active) return;
        const rawLines = raw.split(/\r?\n/);
        const offset = Math.max(0, rawLines.length - MAX_UI_LOG_LINES);
        const sliced = offset > 0 ? rawLines.slice(offset) : rawLines;
        const parsed: GameLogLine[] = sliced.map((text, idx) => ({
          seqId: offset + idx + 1,
          timestampMs: 0,
          stream: "stdout",
          level: classifyPlainTextLevel(text),
          text,
        }));
        setHistoricalLines(parsed);
      })
      .catch((err) => {
        if (active) showError(normalizeCommandError(err));
      })
      .finally(() => {
        if (active) setLoadingHistorical(false);
      });
    return () => {
      active = false;
    };
  }, [instanceId, selectedSource, showError]);

  const activeLines = selectedSource === "__live__" ? lines : historicalLines;

  const compiledRegex = useMemo(() => {
    if (!useRegex || !search.trim()) {
      return { regex: null as RegExp | null, error: null as string | null };
    }
    try {
      return { regex: new RegExp(search.trim(), "i"), error: null };
    } catch (e) {
      return { regex: null, error: e instanceof Error ? e.message : "无效正则表达式" };
    }
  }, [useRegex, search]);

  const levelCounts = useMemo(() => {
    const counts: Record<LogLevel, number> = {
      debug: 0,
      info: 0,
      warn: 0,
      error: 0,
      fatal: 0,
    };
    for (const line of activeLines) {
      counts[line.level] = (counts[line.level] ?? 0) + 1;
    }
    return counts;
  }, [activeLines]);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    return activeLines.filter((line) => {
      if (levelFilter !== "all" && line.level !== levelFilter) return false;
      if (useRegex) {
        if (compiledRegex.regex && !compiledRegex.regex.test(line.text)) return false;
      } else if (q && !line.text.toLowerCase().includes(q)) {
        return false;
      }
      return true;
    });
  }, [activeLines, levelFilter, search, useRegex, compiledRegex.regex]);

  const virtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 22,
    overscan: 24,
  });

  useEffect(() => {
    if (selectedSource === "__live__" && autoScroll && filtered.length > 0) {
      virtualizer.scrollToIndex(filtered.length - 1, { align: "end" });
    }
  }, [selectedSource, filtered.length, lineSeq, autoScroll, virtualizer]);

  const handleCopy = async () => {
    const text = filtered.map((l) => `[${l.level.toUpperCase()}] ${l.text}`).join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard denied
    }
  };

  const handleDiagnoseNow = async () => {
    setDiagnosing(true);
    try {
      const report = await commands.diagnoseInstanceLogsCmd(instanceId);
      setActiveCrashReport(report);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setDiagnosing(false);
    }
  };

  const handleExportZip = async () => {
    setExportingZip(true);
    setExportedZip(null);
    try {
      const res = await commands.exportDiagnosticBundleCmd(instanceId);
      setExportedZip(res);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setExportingZip(false);
    }
  };

  const loadRedactionPreview = async (keepIps: boolean) => {
    setPreviewingUpload(true);
    setUploadResult(null);
    try {
      const rel = selectedSource === "__live__" ? null : selectedSource;
      const preview = await commands.previewRedactedLogCmd(instanceId, rel, keepIps);
      setUploadPreview(preview);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setPreviewingUpload(false);
    }
  };

  const handleConfirmUploadMclogs = async () => {
    setUploadingMclogs(true);
    try {
      const rel = selectedSource === "__live__" ? null : selectedSource;
      const res = await commands.uploadRedactedLogMclogsCmd(instanceId, rel, keepServerIps);
      setUploadResult(res);
      setUploadPreview(null);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setUploadingMclogs(false);
    }
  };

  return (
    <div
      className={
        isFullscreen
          ? "fixed inset-4 z-40 flex flex-col rounded-2xl border border-slate-700 bg-slate-950/98 shadow-2xl backdrop-blur-md"
          : "fixed inset-x-0 bottom-0 z-30 border-t border-slate-800 bg-slate-950/96 shadow-2xl backdrop-blur-md"
      }
    >
      <div className="flex flex-wrap items-center justify-between gap-2.5 border-b border-slate-800 px-4 py-2.5">
        <div className="flex flex-wrap items-center gap-2 text-xs font-semibold text-slate-200">
          <Terminal className="h-4 w-4 text-emerald-400" />
          <span>游戏日志 · {instanceName}</span>
          <select
            value={selectedSource}
            onChange={(e) => setSelectedSource(e.target.value)}
            className="rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 font-mono text-[11px] font-normal text-slate-200"
          >
            <option value="__live__">实时日志 ({lines.length} 行)</option>
            {logFilesQuery.data?.map((f) => (
              <option key={f.relativePath} value={f.relativePath}>
                {f.relativePath} ({formatBytes(f.sizeBytes)})
              </option>
            ))}
          </select>
          <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[11px] font-normal text-slate-400">
            {filtered.length} / {activeLines.length}
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            disabled={diagnosing}
            onClick={handleDiagnoseNow}
            className="flex items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-2.5 py-1 text-xs font-medium text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
          >
            {diagnosing ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Stethoscope className="h-3.5 w-3.5" />
            )}
            崩溃分析
          </button>
          <button
            type="button"
            disabled={exportingZip}
            onClick={handleExportZip}
            className="flex items-center gap-1 rounded-lg border border-cyan-500/40 bg-cyan-500/10 px-2.5 py-1 text-xs font-medium text-cyan-200 hover:bg-cyan-500/20 disabled:opacity-40"
          >
            {exportingZip ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <FileArchive className="h-3.5 w-3.5" />
            )}
            导出错误报告
          </button>
          <button
            type="button"
            disabled={previewingUpload}
            onClick={() => void loadRedactionPreview(keepServerIps)}
            className="flex items-center gap-1 rounded-lg border border-violet-500/40 bg-violet-500/15 px-2.5 py-1 text-xs font-medium text-violet-200 hover:bg-violet-500/25 disabled:opacity-40"
          >
            {previewingUpload ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <CloudUpload className="h-3.5 w-3.5" />
            )}
            上传日志
          </button>

          <button
            type="button"
            onClick={handleCopy}
            className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 text-xs text-slate-300 hover:bg-slate-800"
          >
            <Copy className="h-3.5 w-3.5" />
            {copied ? "已复制" : "复制"}
          </button>
          {selectedSource === "__live__" && (
            <button
              type="button"
              onClick={() => setLines([])}
              className="rounded-lg border border-slate-700 bg-slate-900 p-1 text-slate-400 hover:text-slate-100"
              title="清空"
              aria-label="清空"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          )}
          <button
            type="button"
            onClick={() => setIsFullscreen((v) => !v)}
            className="rounded-lg border border-slate-700 bg-slate-900 p-1 text-slate-400 hover:text-slate-100"
            title={isFullscreen ? "还原" : "全屏"}
            aria-label={isFullscreen ? "还原" : "全屏"}
          >
            {isFullscreen ? (
              <Minimize2 className="h-3.5 w-3.5" />
            ) : (
              <Maximize2 className="h-3.5 w-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            aria-label="关闭"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800/80 bg-slate-900/60 px-4 py-1.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {(["all", "fatal", "error", "warn", "info", "debug"] as const).map((lvl) => {
            const count = lvl === "all" ? activeLines.length : levelCounts[lvl];
            const active = levelFilter === lvl;
            return (
              <button
                key={lvl}
                type="button"
                onClick={() => setLevelFilter(lvl)}
                className={`rounded-md px-2 py-0.5 font-mono text-[11px] transition ${
                  active
                    ? "bg-emerald-500/20 font-semibold text-emerald-200 ring-1 ring-emerald-500/40"
                    : "bg-slate-900 text-slate-400 hover:text-slate-200"
                }`}
              >
                {lvl.toUpperCase()} ({count})
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="flex items-center rounded-lg border border-slate-700 bg-slate-950 focus-within:border-emerald-500">
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={useRegex ? "正则表达式过滤，如 Caused by:.*" : "搜索日志关键词..."}
              className="w-52 bg-transparent px-2.5 py-1 text-xs text-slate-100 placeholder-slate-500 focus:outline-none"
            />
            <button
              type="button"
              onClick={() => setUseRegex((v) => !v)}
              title="切换正则匹配 (RegEx)"
              aria-label="切换正则匹配 (RegEx)"
              className={`mr-1 rounded px-1.5 py-0.5 text-[11px] font-mono ${
                useRegex
                  ? "bg-cyan-500/25 text-cyan-200"
                  : "text-slate-500 hover:text-slate-300"
              }`}
            >
              <Regex className="h-3.5 w-3.5" />
            </button>
          </div>
          {compiledRegex.error && (
            <span className="text-[11px] text-rose-400">正则语法错：{compiledRegex.error}</span>
          )}
          {selectedSource === "__live__" && (
            <label className="flex items-center gap-1 text-xs text-slate-400">
              <input
                type="checkbox"
                checked={autoScroll}
                onChange={(e) => setAutoScroll(e.target.checked)}
                className="accent-emerald-500"
              />
              自动滚动
            </label>
          )}
        </div>
      </div>

      {exportedZip && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-cyan-500/35 bg-cyan-500/10 px-4 py-2 text-xs text-cyan-100">
          <span className="truncate font-mono">已导出错误报告：{exportedZip.zipPath}</span>
          <button
            type="button"
            onClick={() => setExportedZip(null)}
            className="text-cyan-300 hover:text-white"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {uploadResult && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-emerald-500/40 bg-emerald-500/15 px-4 py-2 text-xs text-emerald-100">
          <div className="flex flex-wrap items-center gap-2">
            <CheckCircle2 className="h-4 w-4 text-emerald-400" />
            <span>已上传日志：</span>
            <code className="rounded bg-slate-950 px-2 py-0.5 font-mono text-emerald-300">
              {uploadResult.url}
            </code>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(uploadResult.url);
                  setCopiedUrl(true);
                  window.setTimeout(() => setCopiedUrl(false), 1500);
                } catch {
                  // ignore
                }
              }}
              className="rounded-lg bg-emerald-500 px-2.5 py-1 text-[11px] font-bold text-slate-950 hover:bg-emerald-400"
            >
              {copiedUrl ? "已复制" : "复制链接"}
            </button>
            <button
              type="button"
              onClick={() =>
                commands
                  .openExternalUrl(uploadResult.url)
                  .catch((e) => showError(normalizeCommandError(e)))
              }
              className="flex items-center gap-1 rounded-lg border border-emerald-400/40 px-2.5 py-1 text-[11px] text-emerald-100 hover:bg-emerald-500/20"
            >
              <ExternalLink className="h-3 w-3" /> 打开
            </button>
            <button
              type="button"
              onClick={() => setUploadResult(null)}
              className="text-emerald-200 hover:text-white"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {uploadPreview && (
        <LogRedactionDrawer
          uploadPreview={uploadPreview}
          keepServerIps={keepServerIps}
          previewingUpload={previewingUpload}
          uploadingMclogs={uploadingMclogs}
          onToggleKeepServerIps={(next) => {
            setKeepServerIps(next);
            void loadRedactionPreview(next);
          }}
          onConfirmUpload={handleConfirmUploadMclogs}
          onClose={() => setUploadPreview(null)}
        />
      )}

      <div
        ref={parentRef}
        className={`${isFullscreen ? "flex-1" : "h-64"} overflow-y-auto px-3 py-2 font-mono text-[11.5px]`}
      >
        {loadingHistorical ? (
          <div className="flex h-full items-center justify-center gap-2 text-slate-400">
            <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
            读取日志中...
          </div>
        ) : filtered.length === 0 ? (
          <div className="flex h-full items-center justify-center text-slate-500">
            {activeLines.length === 0 ? "暂无日志输出" : "没有匹配的日志"}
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
              const item = filtered[vRow.index];
              if (!item) return null;
              const colorClass =
                item.stream === "system"
                  ? "text-cyan-300"
                  : item.level === "fatal" || item.level === "error"
                    ? "text-rose-400"
                    : item.level === "warn"
                      ? "text-amber-300"
                      : item.level === "debug"
                        ? "text-slate-500"
                        : "text-slate-200";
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
    </div>
  );
}
