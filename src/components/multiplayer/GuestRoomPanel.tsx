import type { UseQueryResult } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  Copy,
  Loader2,
  LogOut,
  Play,
  RefreshCw,
  ShieldAlert,
} from "lucide-react";

import type {
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  P2pSyncPreviewDto_Serialize,
} from "../../bindings";
import { normalizeCommandError } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { formatBytes } from "../../utils/formatters";
import { RoomPlayersCard, formatConnectionBadge } from "./RoomPlayersCard";

interface Props {
  roomState: P2pRoomStateDto_Serialize;
  instances: InstanceDto_Serialize[];
  copiedTag: string | null;
  onCopy: (tag: string, text: string) => void;
  leavingRoom: boolean;
  onLeaveRoom: () => void;
  syncPreviewQuery: UseQueryResult<P2pSyncPreviewDto_Serialize>;
  syncTargetMode: "new" | "existing";
  onChangeSyncTargetMode: (mode: "new" | "existing") => void;
  syncExistingInstanceId: string;
  onChangeSyncExistingInstanceId: (id: string) => void;
  trustUnverifiedJars: boolean;
  onChangeTrustUnverifiedJars: (v: boolean) => void;
  syncingEnvironment: boolean;
  onSyncAndMaybeLaunch: (alsoLaunch: boolean) => void;
  guestLaunchInstanceId: string;
  onChangeGuestLaunchInstanceId: (id: string) => void;
  launchingGame: boolean;
  onLaunchIntoRoom: (instanceId: string) => void;
}

export function GuestRoomPanel({
  roomState,
  instances,
  copiedTag,
  onCopy,
  leavingRoom,
  onLeaveRoom,
  syncPreviewQuery,
  syncTargetMode,
  onChangeSyncTargetMode,
  syncExistingInstanceId,
  onChangeSyncExistingInstanceId,
  trustUnverifiedJars,
  onChangeTrustUnverifiedJars,
  syncingEnvironment,
  onSyncAndMaybeLaunch,
  guestLaunchInstanceId,
  onChangeGuestLaunchInstanceId,
  launchingGame,
  onLaunchIntoRoom,
}: Props) {
  const badge = formatConnectionBadge(roomState.connectionKind);

  return (
    <div className="space-y-5">
      <section className="mc-hero-surface rounded-3xl border p-6 shadow-xl">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-lg font-bold text-slate-100">
                {roomState.hostName ? `${roomState.hostName} 的房间` : "正在加入房间"}
              </h3>
              {roomState.roomCode && (
                <span className="rounded-lg bg-slate-900 px-2 py-0.5 font-mono text-xs text-slate-300">
                  {roomState.roomCode}
                </span>
              )}
              <span
                className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${badge.className}`}
              >
                {badge.label}
                {roomState.hostRttMs !== null ? ` · ${roomState.hostRttMs} ms` : ""}
              </span>
            </div>

            <div className="mt-3">
              {roomState.phase === "guestReady" && roomState.guestLocalAddress ? (
                <div className="flex flex-wrap items-center gap-2.5">
                  <span className="inline-flex items-center gap-1.5 rounded-xl border border-emerald-500/35 bg-slate-950/90 px-3.5 py-2 font-mono text-sm font-bold text-emerald-300 select-all">
                    <CheckCircle2 className="h-4 w-4 text-emerald-400" />
                    {roomState.guestLocalAddress}
                  </span>
                  <button
                    type="button"
                    onClick={() => onCopy("localAddr", roomState.guestLocalAddress!)}
                    className="inline-flex items-center gap-1 rounded-xl border border-slate-700 bg-slate-900 px-3 py-2 text-xs text-slate-200 hover:bg-slate-800"
                  >
                    <Copy className="h-3.5 w-3.5" />
                    {copiedTag === "localAddr" ? "已复制地址" : "复制地址"}
                  </button>
                  <span className="text-xs text-slate-400">
                    已自动广播到游戏「多人游戏」列表
                  </span>
                </div>
              ) : roomState.phase === "guestWaitingHostLan" ? (
                <div className="inline-flex items-center gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 px-3.5 py-2 text-xs text-amber-200">
                  <Loader2 className="h-4 w-4 animate-spin text-amber-400" />
                  已连上房主，等待房主对局域网开放...
                </div>
              ) : (
                <div className="inline-flex items-center gap-2 rounded-xl border border-cyan-500/35 bg-cyan-500/10 px-3.5 py-2 text-xs text-cyan-200">
                  <Loader2 className="h-4 w-4 animate-spin text-cyan-400" />
                  正在寻找房主并建立连接...
                </div>
              )}
            </div>
          </div>

          <button
            type="button"
            disabled={leavingRoom}
            onClick={onLeaveRoom}
            className="inline-flex items-center gap-1.5 rounded-xl border border-rose-500/40 bg-rose-500/15 px-3.5 py-2 text-xs font-semibold text-rose-200 hover:bg-rose-500/25 disabled:opacity-50"
          >
            {leavingRoom ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <LogOut className="h-3.5 w-3.5" />
            )}
            退出房间
          </button>
        </div>
      </section>

      <section className="rounded-3xl border border-slate-800 bg-slate-900/80 p-6 shadow-xl">
        {roomState.peerSupportsSync ? (
          <div className="space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h4 className="text-sm font-bold text-slate-100">同步房主 Mod 与配置</h4>
                {syncPreviewQuery.data && (
                  <p className="mt-0.5 text-xs text-slate-400">
                    房主版本：{syncPreviewQuery.data.hostInstanceName}（MC{" "}
                    {syncPreviewQuery.data.mcVersion} ·{" "}
                    {formatLoaderLabel(
                      syncPreviewQuery.data.primaryLoader,
                      syncPreviewQuery.data.primaryLoaderVersion,
                    )}
                    ）
                  </p>
                )}
              </div>
              <button
                type="button"
                onClick={() => void syncPreviewQuery.refetch()}
                className="inline-flex items-center gap-1 rounded-lg border border-slate-700 px-2.5 py-1 text-xs text-slate-300 hover:bg-slate-800"
              >
                <RefreshCw className="h-3.5 w-3.5" /> 刷新差异
              </button>
            </div>

            {syncPreviewQuery.isLoading && (
              <div className="flex items-center gap-2 py-4 text-xs text-slate-400">
                <Loader2 className="h-4 w-4 animate-spin text-cyan-400" />
                正在比对本地缓存与房主环境...
              </div>
            )}

            {syncPreviewQuery.isError && (
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-rose-500/40 bg-rose-500/10 p-4 text-xs text-rose-200">
                <div className="flex items-center gap-2">
                  <AlertTriangle className="h-4 w-4 shrink-0 text-rose-400" />
                  <span>
                    获取房主环境清单失败：{normalizeCommandError(syncPreviewQuery.error).message}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => void syncPreviewQuery.refetch()}
                  className="rounded-xl border border-rose-400/40 bg-rose-500/20 px-3 py-1.5 font-semibold hover:bg-rose-500/30"
                >
                  重试
                </button>
              </div>
            )}

            {syncPreviewQuery.data && (
              <>
                {syncPreviewQuery.data.alreadySynced &&
                syncPreviewQuery.data.matchedLocalInstanceId ? (
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-emerald-500/35 bg-emerald-500/10 p-4">
                    <div className="flex items-center gap-2 text-xs text-emerald-200">
                      <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
                      <span>
                        本地已有完全匹配的版本「
                        <strong>{syncPreviewQuery.data.matchedLocalInstanceName}</strong>」
                      </span>
                    </div>
                    <button
                      type="button"
                      disabled={launchingGame || !roomState.guestLocalPort}
                      onClick={() =>
                        onLaunchIntoRoom(syncPreviewQuery.data!.matchedLocalInstanceId!)
                      }
                      className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2 text-xs font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
                    >
                      {launchingGame ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Play className="h-3.5 w-3.5" />
                      )}
                      {roomState.guestLocalPort ? "启动并进服" : "等待房主开放局域网"}
                    </button>
                  </div>
                ) : (
                  <div className="space-y-4">
                    <div className="grid gap-2.5 sm:grid-cols-3">
                      <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3">
                        <div className="text-[11px] text-slate-400">复用本地缓存</div>
                        <div className="mt-1 text-sm font-bold text-emerald-300">
                          {syncPreviewQuery.data.casReusableFiles} 项
                          <span className="ml-1.5 text-xs font-normal text-slate-400">
                            ({formatBytes(syncPreviewQuery.data.casReusableBytes)})
                          </span>
                        </div>
                      </div>
                      <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3">
                        <div className="text-[11px] text-slate-400">在线镜像下载</div>
                        <div className="mt-1 text-sm font-bold text-cyan-300">
                          {syncPreviewQuery.data.publicMirrorFiles} 项
                          <span className="ml-1.5 text-xs font-normal text-slate-400">
                            ({formatBytes(syncPreviewQuery.data.publicMirrorBytes)})
                          </span>
                        </div>
                      </div>
                      <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3">
                        <div className="text-[11px] text-slate-400">同步房主文件</div>
                        <div className="mt-1 text-sm font-bold text-slate-100">
                          {syncPreviewQuery.data.p2pConfigFiles} 项
                          <span className="ml-1.5 text-xs font-normal text-slate-400">
                            ({formatBytes(syncPreviewQuery.data.p2pConfigBytes)})
                          </span>
                        </div>
                      </div>
                    </div>

                    <div className="flex flex-wrap items-center gap-2">
                      <button
                        type="button"
                        onClick={() => onChangeSyncTargetMode("new")}
                        className={`rounded-xl border px-3.5 py-2 text-xs font-medium ${
                          syncTargetMode === "new"
                            ? "border-emerald-500/50 bg-emerald-500/15 text-emerald-200"
                            : "border-slate-800 bg-slate-950 text-slate-400 hover:text-slate-200"
                        }`}
                      >
                        新建联机版本（推荐）
                      </button>
                      {instances.length > 0 && (
                        <button
                          type="button"
                          onClick={() => onChangeSyncTargetMode("existing")}
                          className={`rounded-xl border px-3.5 py-2 text-xs font-medium ${
                            syncTargetMode === "existing"
                              ? "border-cyan-500/50 bg-cyan-500/15 text-cyan-200"
                              : "border-slate-800 bg-slate-950 text-slate-400 hover:text-slate-200"
                          }`}
                        >
                          同步到已有版本（自动备份）
                        </button>
                      )}
                      {syncTargetMode === "existing" && instances.length > 0 && (
                        <select
                          value={syncExistingInstanceId}
                          onChange={(e) => onChangeSyncExistingInstanceId(e.target.value)}
                          className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
                        >
                          {instances.map((inst) => (
                            <option key={inst.id} value={inst.id}>
                              {inst.name} (MC {inst.mcVersion})
                            </option>
                          ))}
                        </select>
                      )}
                    </div>

                    {syncPreviewQuery.data.unverifiedCustomJars.length > 0 && (
                      <div className="rounded-2xl border border-amber-500/45 bg-amber-500/10 p-4">
                        <div className="flex items-start gap-2 text-xs text-amber-200">
                          <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                          <div className="min-w-0 flex-1">
                            <div className="font-semibold">
                              检测到 {syncPreviewQuery.data.unverifiedCustomJars.length}{" "}
                              个未在公网收录的自制 Mod
                            </div>
                            <div className="mt-2 max-h-28 space-y-1 overflow-y-auto rounded-xl border border-amber-500/25 bg-slate-950/70 p-2 font-mono text-[11px]">
                              {syncPreviewQuery.data.unverifiedCustomJars.map((jar) => (
                                <div
                                  key={jar.relativePath}
                                  className="flex items-center justify-between gap-2 text-amber-100"
                                >
                                  <span className="truncate">{jar.fileName}</span>
                                  <span className="shrink-0 text-slate-400">
                                    {formatBytes(jar.fileSize)}
                                  </span>
                                </div>
                              ))}
                            </div>
                            <label className="mt-3 flex cursor-pointer items-center gap-2 text-xs font-medium text-amber-100">
                              <input
                                type="checkbox"
                                checked={trustUnverifiedJars}
                                onChange={(e) => onChangeTrustUnverifiedJars(e.target.checked)}
                                className="h-4 w-4 rounded accent-amber-400"
                              />
                              <span>我确认信任房主提供的以上自制 Mod</span>
                            </label>
                          </div>
                        </div>
                      </div>
                    )}

                    <div className="flex flex-wrap items-center gap-2.5">
                      <button
                        type="button"
                        disabled={
                          syncingEnvironment ||
                          (syncPreviewQuery.data.unverifiedCustomJars.length > 0 &&
                            !trustUnverifiedJars)
                        }
                        onClick={() => onSyncAndMaybeLaunch(Boolean(roomState.guestLocalPort))}
                        className="inline-flex items-center gap-2 rounded-2xl bg-emerald-500 px-5 py-2.5 text-sm font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
                      >
                        {syncingEnvironment ? (
                          <Loader2 className="h-4 w-4 animate-spin" />
                        ) : (
                          <Play className="h-4 w-4" />
                        )}
                        {syncingEnvironment
                          ? "正在同步环境..."
                          : roomState.guestLocalPort
                            ? "同步并进服"
                            : "先同步房主环境"}
                      </button>
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        ) : (
          <div className="space-y-3">
            <h4 className="text-sm font-bold text-slate-100">启动游戏进服</h4>
            <div className="flex flex-wrap items-center gap-3">
              <select
                value={guestLaunchInstanceId}
                onChange={(e) => onChangeGuestLaunchInstanceId(e.target.value)}
                className="min-w-[240px] flex-1 rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2.5 text-sm text-slate-100 focus:border-emerald-500 focus:outline-none"
              >
                {instances.length === 0 && <option value="">请先在「启动」页新建版本</option>}
                {instances.map((inst) => (
                  <option key={inst.id} value={inst.id}>
                    {inst.name} (MC {inst.mcVersion} ·{" "}
                    {formatLoaderLabel(inst.primaryLoader, inst.primaryLoaderVersion)})
                  </option>
                ))}
              </select>
              <button
                type="button"
                disabled={!guestLaunchInstanceId || launchingGame || !roomState.guestLocalPort}
                onClick={() => onLaunchIntoRoom(guestLaunchInstanceId)}
                className="inline-flex items-center gap-2 rounded-2xl bg-emerald-500 px-5 py-2.5 text-sm font-bold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
              >
                {launchingGame ? (
                  <Loader2 className="h-4 w-4 animate-spin" />
                ) : (
                  <Play className="h-4 w-4" />
                )}
                {roomState.guestLocalPort ? "启动并进服" : "等待房主开放局域网"}
              </button>
            </div>
          </div>
        )}
      </section>

      <RoomPlayersCard players={roomState.players} />
    </div>
  );
}
