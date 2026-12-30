import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  ExternalLink,
  FolderSearch,
  Loader2,
  Minimize2,
  ShieldAlert,
  Upload,
  X,
} from "lucide-react";

import { commands } from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";

interface Props {
  sessionId: string;
  onMinimize: () => void;
  onClose: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

export function BlockedModsModal({ sessionId, onMinimize, onClose }: Props) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [manualPath, setManualPath] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const prevCompletedRef = useRef(0);

  const sessionQuery = useQuery({
    queryKey: ["blocked-session", sessionId],
    queryFn: () => commands.getBlockedDownloadsStateCmd(sessionId),
    refetchInterval: (q) => {
      const data = q.state.data;
      if (!data || data.allCaptured || data.canceled) return false;
      return 800;
    },
  });

  const session = sessionQuery.data ?? null;
  const isActivelyWatching = Boolean(session && !session.allCaptured && !session.canceled);

  // Refresh instance content & marketplace badges incrementally on EVERY captured item!
  useEffect(() => {
    const count = session?.completedCount ?? 0;
    if (count > prevCompletedRef.current) {
      prevCompletedRef.current = count;
      void queryClient.invalidateQueries({ queryKey: ["instances"] });
      void queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
      void queryClient.invalidateQueries({ queryKey: ["modplatform-search"] });
      if (session?.instanceId) {
        void queryClient.invalidateQueries({
          queryKey: ["instance-content", session.instanceId],
        });
      }
    }
  }, [session?.completedCount, session?.instanceId, queryClient]);

  const handleOpenAllPages = async () => {
    if (!session) return;
    const pending = session.items.filter((i) => !i.captured);
    for (const item of pending.slice(0, 8)) {
      try {
        await commands.openExternalUrl(item.downloadPageUrl);
      } catch (err) {
        showError(normalizeCommandError(err));
        break;
      }
    }
  };

  const handleSubmitManualPaths = async () => {
    const paths = manualPath
      .split(/\r?\n/)
      .map((s) => s.trim().replace(/^"(.*)"$/, "$1"))
      .filter((s) => s.length > 0);
    if (paths.length === 0) return;
    setSubmitting(true);
    try {
      await commands.submitBlockedDownloadPathsCmd(sessionId, paths);
      setManualPath("");
      await sessionQuery.refetch();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSubmitting(false);
    }
  };

  const handleCancelAndClose = async () => {
    try {
      if (session && !session.allCaptured && !session.canceled) {
        await commands.cancelBlockedDownloadsCmd(sessionId);
      }
    } catch {
      // Ignore cancel cleanup errors
    }
    onClose();
  };

  // Pressing Escape while watching minimizes into the visible floating pill (never leaks silently!);
  // once captured or expired/errored, Escape closes cleanly.
  useModalEscape("blocked-mods-modal", 70, true, !submitting, () => {
    if (isActivelyWatching) {
      onMinimize();
    } else {
      void handleCancelAndClose();
    }
  });

  return (
    <div
      className="fixed inset-0 z-[70] flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-3xl border border-amber-500/35 bg-slate-900 shadow-2xl">
        <div className="flex items-center justify-between gap-3 border-b border-slate-800 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-amber-500/15 text-amber-400">
              <ShieldAlert className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-bold text-slate-100">手动下载</h2>
              <p className="text-xs text-slate-400">
                以下 CurseForge 文件需通过浏览器下载，保存到下载目录后会自动导入。
              </p>
            </div>
          </div>
          <div className="flex items-center gap-1">
            {isActivelyWatching && (
              <button
                type="button"
                onClick={onMinimize}
                aria-label="后台等待"
                title="后台等待"
                className="rounded-xl p-1.5 text-slate-400 hover:bg-slate-800 hover:text-cyan-300"
              >
                <Minimize2 className="h-4 w-4" />
              </button>
            )}
            <button
              type="button"
              onClick={handleCancelAndClose}
              aria-label="关闭"
              className="rounded-xl p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            >
              <X className="h-5 w-5" />
            </button>
          </div>
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto px-6 py-4">
          {sessionQuery.isLoading ? (
            <div className="py-10 text-center text-xs text-slate-400">
              <Loader2 className="mx-auto mb-2 h-5 w-5 animate-spin text-emerald-400" />
              加载中...
            </div>
          ) : sessionQuery.isError ? (
            <div className="space-y-2 rounded-2xl border border-rose-500/35 bg-rose-500/10 p-5 text-center text-xs text-rose-200">
              <AlertTriangle className="mx-auto h-5 w-5 text-rose-400" />
              <p>加载失败：{normalizeCommandError(sessionQuery.error).message}</p>
              <button
                type="button"
                onClick={() => void sessionQuery.refetch()}
                className="rounded-lg border border-rose-400/40 bg-rose-500/20 px-3 py-1 font-semibold hover:bg-rose-500/30"
              >
                重试
              </button>
            </div>
          ) : !session ? (
            <div className="space-y-2 rounded-2xl border border-slate-800 bg-slate-950/70 p-6 text-center text-xs text-slate-400">
              <p>下载任务已结束或取消。</p>
            </div>
          ) : (
            <>
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-800 bg-slate-950/80 p-3.5 text-xs">
                <div className="flex items-center gap-2 text-slate-300">
                  {session.allCaptured ? (
                    <CheckCircle2 className="h-4 w-4 text-emerald-400" />
                  ) : session.canceled ? (
                    <AlertTriangle className="h-4 w-4 text-amber-400" />
                  ) : (
                    <FolderSearch className="h-4 w-4 animate-pulse text-cyan-400" />
                  )}
                  <span>
                    {session.allCaptured
                      ? `全部 ${session.totalCount} 个文件已导入完成`
                      : session.canceled
                        ? "已取消"
                        : `已完成 ${session.completedCount} / ${session.totalCount}，正在等待下载...`}
                  </span>
                </div>
                {isActivelyWatching && (
                  <button
                    type="button"
                    onClick={handleOpenAllPages}
                    className="flex items-center gap-1.5 rounded-xl bg-amber-400 px-3 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-300"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                    打开全部下载页
                  </button>
                )}
              </div>

              {session.watchedDirs.length > 0 && (
                <div className="truncate font-mono text-[11px] text-slate-500">
                  监测目录：{session.watchedDirs.join(" · ")}
                </div>
              )}

              <div className="space-y-2">
                {session.items.map((item) => (
                  <div
                    key={item.key}
                    className={`flex items-center justify-between gap-3 rounded-2xl border px-4 py-3 text-xs ${
                      item.captured
                        ? "border-emerald-500/35 bg-emerald-500/10"
                        : "border-slate-800 bg-slate-950/70"
                    }`}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        {item.captured ? (
                          <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
                        ) : (
                          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-amber-400" />
                        )}
                        <span className="truncate font-semibold text-slate-100">
                          {item.fileName}
                        </span>
                        <span className="shrink-0 font-mono text-[10px] text-slate-500">
                          {formatBytes(item.expectedSize)}
                        </span>
                      </div>
                      <p className="mt-1 truncate text-[11px] text-slate-400">
                        {item.statusMessage}
                      </p>
                    </div>
                    {!item.captured && !session.canceled && (
                      <button
                        type="button"
                        onClick={() =>
                          commands
                            .openExternalUrl(item.downloadPageUrl)
                            .catch((e) => showError(normalizeCommandError(e)))
                        }
                        className="flex shrink-0 items-center gap-1 rounded-xl border border-amber-500/40 bg-amber-500/15 px-3 py-1.5 text-[11px] font-medium text-amber-200 hover:bg-amber-500/25"
                      >
                        <ExternalLink className="h-3 w-3" />
                        下载页
                      </button>
                    )}
                  </div>
                ))}
              </div>

              {isActivelyWatching && (
                <div className="rounded-2xl border border-slate-800 bg-slate-950/60 p-3.5">
                  <div className="flex items-center gap-1.5 text-xs font-medium text-slate-300">
                    <Upload className="h-3.5 w-3.5 text-emerald-400" />
                    如保存在其他目录，可将文件拖入窗口或输入路径：
                  </div>
                  <div className="mt-2 flex gap-2">
                    <input
                      type="text"
                      value={manualPath}
                      onChange={(e) => setManualPath(e.target.value)}
                      placeholder="粘贴已下载文件路径"
                      className="min-w-0 flex-1 rounded-xl border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-xs text-slate-100 placeholder:text-slate-600 focus:border-emerald-500 focus:outline-none"
                    />
                    <button
                      type="button"
                      disabled={submitting || manualPath.trim().length === 0}
                      onClick={handleSubmitManualPaths}
                      className="rounded-xl bg-emerald-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
                    >
                      导入
                    </button>
                  </div>
                </div>
              )}
            </>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-800 px-6 py-3.5">
          {isActivelyWatching && (
            <button
              type="button"
              onClick={onMinimize}
              className="flex items-center gap-1.5 rounded-xl border border-cyan-500/40 bg-cyan-500/15 px-4 py-2 text-xs font-semibold text-cyan-200 hover:bg-cyan-500/25"
            >
              <Minimize2 className="h-3.5 w-3.5" />
              后台等待
            </button>
          )}
          <button
            type="button"
            onClick={handleCancelAndClose}
            className={`rounded-xl px-4 py-2 text-xs font-semibold ${
              session?.allCaptured
                ? "bg-emerald-500 text-slate-950 hover:bg-emerald-400"
                : "border border-slate-700 text-slate-300 hover:bg-slate-800"
            }`}
          >
            {session?.allCaptured ? "完成" : isActivelyWatching ? "取消" : "关闭"}
          </button>
        </div>
      </div>
    </div>
  );
}
