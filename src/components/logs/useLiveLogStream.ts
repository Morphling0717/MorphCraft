import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";

import {
  commands,
  type DiagnosticExportDto,
  type GameLogBatch,
  type GameLogLine,
  type LogLevel,
  type MclogsUploadResultDto,
  type RedactionPreviewDto,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { createSubscriptionId } from "../../utils/formatters";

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

export function useLiveLogStream(instanceId: string) {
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

  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
    };
  }, []);

  const logFilesQuery = useQuery({
    queryKey: ["instance-log-files", instanceId],
    queryFn: () => commands.listInstanceLogFilesCmd(instanceId),
  });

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

    let receivedLiveBatch = false;
    const channel = new Channel<GameLogBatch>();
    channel.onmessage = (batch) => {
      if (!active || batch.instanceId !== instanceId || batch.lines.length === 0) return;
      receivedLiveBatch = true;
      setLines((prev) => {
        const merged = prev.concat(batch.lines);
        return merged.length > MAX_UI_LOG_LINES
          ? merged.slice(merged.length - MAX_UI_LOG_LINES)
          : merged;
      });
      setLineSeq((s) => s + batch.lines.length);
    };

    commands
      .subscribeGameLogs(instanceId, subscriptionId, channel)
      .then(() => {
        if (!active || receivedLiveBatch) return;
        // Stopped/prior-session fallback: if live ring buffer is empty, load tail of latest.log
        return commands.tailInstanceLatestLogCmd(instanceId, 1500).then((tail) => {
          if (!active || receivedLiveBatch || tail.length === 0) return;
          setLines((prev) => (prev.length === 0 ? tail : prev));
          setLineSeq((s) => (s === 0 ? tail.length : s));
        });
      })
      .catch((err) => {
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
    const counts: Record<LogLevel, number> = { debug: 0, info: 0, warn: 0, error: 0, fatal: 0 };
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

  const clearLiveLines = useCallback(() => setLines([]), []);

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

  const handleCopyUploadUrl = async (url: string) => {
    try {
      await navigator.clipboard.writeText(url);
      setCopiedUrl(true);
      window.setTimeout(() => setCopiedUrl(false), 1500);
    } catch {
      // ignore
    }
  };

  return {
    lines,
    lineSeq,
    activeLines,
    filtered,
    levelCounts,
    compiledRegex,
    selectedSource,
    setSelectedSource,
    loadingHistorical,
    logFilesQuery,
    levelFilter,
    setLevelFilter,
    search,
    setSearch,
    useRegex,
    setUseRegex,
    clearLiveLines,
    copied,
    handleCopy,
    diagnosing,
    handleDiagnoseNow,
    exportingZip,
    exportedZip,
    setExportedZip,
    handleExportZip,
    previewingUpload,
    uploadPreview,
    setUploadPreview,
    keepServerIps,
    setKeepServerIps,
    loadRedactionPreview,
    uploadingMclogs,
    handleConfirmUploadMclogs,
    uploadResult,
    setUploadResult,
    copiedUrl,
    handleCopyUploadUrl,
  };
}
