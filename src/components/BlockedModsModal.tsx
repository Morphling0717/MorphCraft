import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, Minimize2, X } from "lucide-react";

import {
  commands,
  type BlockedDownloadSessionDto_Serialize,
} from "../bindings";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

interface Props {
  sessionId: string;
  onMinimize: () => void;
  onClose: () => void;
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
  });

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen<BlockedDownloadSessionDto_Serialize>(
      "morphcraft://blocked-session-updated",
      (ev) => {
        if (!active || ev.payload.sessionId !== sessionId) return;
        queryClient.setQueryData(["blocked-session", sessionId], ev.payload);
      },
    ).then((fn) => {
      if (!active) fn();
      else unlisten = fn;
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [queryClient, sessionId]);

  const session = sessionQuery.data ?? null;
  const isActivelyWatching = Boolean(
    session && !session.allCaptured && !session.canceled,
  );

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

  // Pressing Escape while watching minimizes into the visible floating pill;
  // once captured or expired/errored, Escape closes cleanly.
  useModalEscape("blocked-mods-modal", 70, true, !submitting, () => {
    if (isActivelyWatching) {
      onMinimize();
    } else {
      void handleCancelAndClose();
    }
  });

  const progressPct =
    session && session.totalCount > 0
      ? Math.min(100, (session.completedCount / session.totalCount) * 100)
      : 0;

  return (
    <section
      className="mc-chest-stage mc-pixel-scope z-[70]"
      role="dialog"
      aria-modal="true"
      aria-label="手动下载"
    >
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex items-center justify-between gap-3 px-4 py-2.5">
          <div className="flex items-center gap-2.5">
            <div className="mc-face-slot flex h-9 w-9 shrink-0 items-center justify-center">
              <McSpriteIcon name="hopper" size={20} />
            </div>
            <div>
              <h2 className="text-sm font-black text-[#1a1a1a]">手动下载</h2>
              <p className="text-xs font-bold text-[#404040]">
                浏览器下载后将自动导入
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5">
            {isActivelyWatching && (
              <button
                type="button"
                onClick={onMinimize}
                aria-label="后台等待"
                title="后台等待"
                className="mc-chest-btn flex h-7 w-7 items-center justify-center"
              >
                <Minimize2 className="h-3.5 w-3.5" />
              </button>
            )}
            <button
              type="button"
              onClick={handleCancelAndClose}
              aria-label="关闭"
              className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </header>

        <div className="mc-chest-scrollbar flex-1 space-y-3 overflow-y-auto p-4">
          {sessionQuery.isLoading ? (
            <div className="mc-chest-well py-10 text-center text-xs font-bold text-[#404040]">
              <Loader2 className="mx-auto mb-2 h-5 w-5 animate-spin text-[#2a641c]" />
              加载中...
            </div>
          ) : sessionQuery.isError ? (
            <div className="mc-chest-well space-y-2 p-5 text-center text-xs font-bold text-[#7f1d1d]">
              <div className="flex justify-center">
                <McSpriteIcon name="barrier" size={22} />
              </div>
              <p>加载失败：{normalizeCommandError(sessionQuery.error).message}</p>
              <button
                type="button"
                onClick={() => void sessionQuery.refetch()}
                className="mc-chest-btn px-3.5 py-1 text-xs font-extrabold"
              >
                重试
              </button>
            </div>
          ) : !session ? (
            <div className="mc-chest-well p-6 text-center text-xs font-bold text-[#404040]">
              <p>下载任务已结束或取消。</p>
            </div>
          ) : (
            <>
              <div className="mc-chest-well space-y-2 p-3 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="flex items-center gap-2 font-black text-[#1f1f1f]">
                    <McSpriteIcon
                      name={
                        session.allCaptured
                          ? "emerald"
                          : session.canceled
                            ? "redstone_torch"
                            : "spyglass"
                      }
                      size={16}
                    />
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
                      className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1.5 px-3 py-1 text-xs font-black"
                    >
                      <McSpriteIcon name="ender_pearl" size={14} />
                      <span>打开全部下载页</span>
                    </button>
                  )}
                </div>

                <div className="mc-xp-bar">
                  <div
                    className="mc-xp-bar-fill"
                    style={{
                      width: `${progressPct.toFixed(1)}%`,
                      ...(session.canceled ? { background: "#b03a3a" } : {}),
                    }}
                  />
                </div>
              </div>

              {session.watchedDirs.length > 0 && (
                <div className="truncate font-mono text-[11px] font-bold text-[#404040]">
                  监测目录：{session.watchedDirs.join(" · ")}
                </div>
              )}

              <div className="space-y-2">
                {session.items.map((item) => (
                  <div
                    key={item.key}
                    className={`flex items-center justify-between gap-3 border-2 px-3.5 py-2.5 text-xs ${
                      item.captured
                        ? "border-[#2a641c] bg-[#cfe6c8] text-[#194010]"
                        : "mc-chest-well"
                    }`}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        {item.captured ? (
                          <McSpriteIcon name="emerald" size={15} />
                        ) : (
                          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-[#784f0d]" />
                        )}
                        <span className="truncate font-black text-[#1a1a1a]">
                          {item.fileName}
                        </span>
                        <span className="shrink-0 font-mono text-[10px] font-bold text-[#404040]">
                          {formatBytes(item.expectedSize)}
                        </span>
                      </div>
                      <p className="mt-1 truncate text-[11px] font-semibold text-[#373737]">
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
                        className="mc-chest-btn mc-chest-btn-amber inline-flex shrink-0 items-center gap-1 px-2.5 py-1 text-[11px] font-black"
                      >
                        <McSpriteIcon name="ender_pearl" size={13} />
                        <span>下载页</span>
                      </button>
                    )}
                  </div>
                ))}
              </div>

              {isActivelyWatching && (
                <div className="mc-chest-well space-y-2 p-3">
                  <div className="flex items-center gap-1.5 text-xs font-extrabold text-[#1f1f1f]">
                    <McSpriteIcon name="hopper" size={15} />
                    <span>如保存在其他目录，可将文件拖入窗口或输入路径：</span>
                  </div>
                  <div className="flex gap-2">
                    <input
                      type="text"
                      value={manualPath}
                      onChange={(e) => setManualPath(e.target.value)}
                      placeholder="粘贴已下载文件路径"
                      className="mc-chest-input min-w-0 flex-1 px-3 py-1.5 font-mono text-xs outline-none placeholder:text-[#9a9a9a]"
                    />
                    <button
                      type="button"
                      disabled={submitting || manualPath.trim().length === 0}
                      onClick={handleSubmitManualPaths}
                      className="mc-chest-btn mc-chest-btn-primary px-3.5 py-1.5 text-xs font-black"
                    >
                      导入
                    </button>
                  </div>
                </div>
              )}
            </>
          )}
        </div>

        <footer className="flex items-center justify-end gap-2 border-t-2 border-[#555555] bg-[#c6c6c6] px-4 py-2.5 shadow-[inset_0_2px_0_0_#ffffff]">
          {isActivelyWatching && (
            <button
              type="button"
              onClick={onMinimize}
              className="mc-chest-btn inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-extrabold"
            >
              <Minimize2 className="h-3.5 w-3.5" />
              <span>后台等待</span>
            </button>
          )}
          <button
            type="button"
            onClick={handleCancelAndClose}
            className={`mc-chest-btn px-4 py-1.5 text-xs font-black ${
              session?.allCaptured ? "mc-chest-btn-primary" : ""
            }`}
          >
            {session?.allCaptured
              ? "完成"
              : isActivelyWatching
                ? "取消"
                : "关闭"}
          </button>
        </footer>
      </div>
    </section>
  );
}
