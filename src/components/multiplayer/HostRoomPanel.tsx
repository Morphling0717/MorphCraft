import { useState } from "react";
import {
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Copy,
  Loader2,
  LogOut,
  Play,
} from "lucide-react";

import type { InstanceDto_Serialize, P2pRoomStateDto_Serialize } from "../../bindings";
import { RoomPlayersCard } from "./RoomPlayersCard";

interface Props {
  roomState: P2pRoomStateDto_Serialize;
  hostInstanceObj: InstanceDto_Serialize | null;
  copiedTag: string | null;
  onCopy: (tag: string, text: string) => void;
  leavingRoom: boolean;
  onLeaveRoom: () => void;
  launchingGame: boolean;
  onLaunchIntoRoom: (instanceId: string) => void;
  manualPortDraft: string;
  onChangeManualPortDraft: (v: string) => void;
  savingManualPort: boolean;
  onApplyManualPort: (clear: boolean) => void;
}

export function HostRoomPanel({
  roomState,
  hostInstanceObj,
  copiedTag,
  onCopy,
  leavingRoom,
  onLeaveRoom,
  launchingGame,
  onLaunchIntoRoom,
  manualPortDraft,
  onChangeManualPortDraft,
  savingManualPort,
  onApplyManualPort,
}: Props) {
  const [showManualPort, setShowManualPort] = useState(false);

  return (
    <div className="space-y-5">
      <section className="mc-hero-surface rounded-3xl border p-6 shadow-xl">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <div className="flex items-center gap-2 text-xs text-emerald-300">
              <span className="h-2 w-2 animate-pulse rounded-full bg-emerald-400" />
              <span>你是房主</span>
              {roomState.hostInstanceName && (
                <span className="rounded-full bg-slate-800 px-2.5 py-0.5 text-slate-200">
                  {roomState.hostInstanceName}
                </span>
              )}
              {roomState.syncEnabled && (
                <span className="rounded-full bg-cyan-500/15 px-2.5 py-0.5 text-cyan-300">
                  已开启环境同步
                </span>
              )}
            </div>

            <div className="mt-3 flex flex-wrap items-center gap-3">
              <div className="rounded-2xl border border-emerald-500/35 bg-slate-950/90 px-4 py-2.5 font-mono text-xl font-bold tracking-wider text-emerald-300 select-all">
                {roomState.roomCode ?? "..."}
              </div>
              {roomState.roomCode && (
                <button
                  type="button"
                  onClick={() => onCopy("roomCode", roomState.roomCode!)}
                  className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2.5 text-xs font-bold text-slate-950 hover:bg-emerald-400"
                >
                  <Copy className="h-3.5 w-3.5" />
                  {copiedTag === "roomCode" ? "已复制口令" : "复制口令"}
                </button>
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
            关闭房间
          </button>
        </div>

        <div className="mt-5 flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-slate-800 bg-slate-950/70 px-4 py-3">
          {roomState.phase === "hostReady" && roomState.hostLanPort ? (
            <div className="flex items-center gap-2 text-xs text-emerald-300">
              <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-400" />
              <span className="font-semibold">已就绪 · 本地端口 {roomState.hostLanPort}</span>
              {roomState.hostLanMotd && (
                <span className="truncate text-slate-400">（{roomState.hostLanMotd}）</span>
              )}
            </div>
          ) : (
            <div className="flex items-center gap-2 text-xs text-amber-200">
              <Loader2 className="h-4 w-4 shrink-0 animate-spin text-amber-400" />
              <span>等待开启局域网（进入单人存档后按 Esc → 对局域网开放）</span>
            </div>
          )}

          <div className="flex items-center gap-2">
            {hostInstanceObj && !hostInstanceObj.isRunning && (
              <button
                type="button"
                disabled={launchingGame}
                onClick={() => onLaunchIntoRoom(hostInstanceObj.id)}
                className="inline-flex items-center gap-1.5 rounded-xl bg-emerald-500/20 px-3 py-1.5 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/30 disabled:opacity-50"
              >
                {launchingGame ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Play className="h-3.5 w-3.5" />
                )}
                启动游戏
              </button>
            )}
            <button
              type="button"
              onClick={() => setShowManualPort((v) => !v)}
              className="inline-flex items-center gap-1 rounded-xl border border-slate-700 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
            >
              手动填写端口
              {showManualPort ? (
                <ChevronUp className="h-3.5 w-3.5" />
              ) : (
                <ChevronDown className="h-3.5 w-3.5" />
              )}
            </button>
          </div>
        </div>

        {showManualPort && (
          <div className="mt-3 flex flex-wrap items-center gap-2 rounded-2xl border border-slate-800 bg-slate-950/60 p-3 text-xs">
            <span className="text-slate-400">本地端口：</span>
            <input
              type="number"
              min={1}
              max={65535}
              value={manualPortDraft}
              onChange={(e) => onChangeManualPortDraft(e.target.value)}
              className="w-28 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 font-mono text-slate-100 focus:border-emerald-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={savingManualPort}
              onClick={() => onApplyManualPort(false)}
              className="rounded-lg bg-emerald-500 px-3 py-1 font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-50"
            >
              应用
            </button>
            {roomState.hostManualPort && (
              <button
                type="button"
                disabled={savingManualPort}
                onClick={() => onApplyManualPort(true)}
                className="rounded-lg border border-slate-700 px-3 py-1 text-slate-300 hover:bg-slate-800"
              >
                恢复自动检测
              </button>
            )}
          </div>
        )}
      </section>

      <RoomPlayersCard players={roomState.players} />
    </div>
  );
}
