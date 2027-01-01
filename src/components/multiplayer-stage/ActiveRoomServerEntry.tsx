import { useState } from "react";

import type {
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  PeerConnectionKind,
} from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { MiniNetherPortalFrame } from "./MiniNetherPortalFrame";
import { VanillaPingIcon } from "./VanillaPingIcon";

export function formatPeerConnectionText(kind: PeerConnectionKind): {
  label: string;
  color: string;
} {
  switch (kind) {
    case "direct":
      return { label: "直连", color: "#55ff55" };
    case "relay":
      return { label: "中继", color: "#ffaa00" };
    case "local":
      return { label: "本机", color: "#aaaaaa" };
    default:
      return { label: "连接中", color: "#808080" };
  }
}

interface ActiveRoomServerEntryProps {
  isHost: boolean;
  roomState: P2pRoomStateDto_Serialize;
  hostInstanceObj: InstanceDto_Serialize | null;
  copiedTag: string | null;
  onCopy: (tag: string, text: string) => void;
  launchingGame: boolean;
  canDirectLaunchId: string | null;
  onLaunchIntoRoom: (instanceId: string) => void;
  manualPortDraft: string;
  onChangeManualPortDraft: (v: string) => void;
  savingManualPort: boolean;
  onApplyManualPort: (clear: boolean) => void;
}

export function ActiveRoomServerEntry({
  isHost,
  roomState,
  hostInstanceObj,
  copiedTag,
  onCopy,
  launchingGame,
  canDirectLaunchId,
  onLaunchIntoRoom,
  manualPortDraft,
  onChangeManualPortDraft,
  savingManualPort,
  onApplyManualPort,
}: ActiveRoomServerEntryProps) {
  const [showManualPort, setShowManualPort] = useState(false);

  const conn = formatPeerConnectionText(
    isHost ? "local" : roomState.connectionKind,
  );

  const pingMode = (() => {
    if (isHost) {
      return roomState.phase === "hostReady" ? "ready" : "scanning";
    }
    if (roomState.phase === "guestReady") return "ready";
    if (roomState.phase === "error") return "unreachable";
    return "scanning";
  })();

  return (
    <div className="mc-mp-server-row is-selected p-3.5">
      <div className="flex flex-wrap items-center gap-4 sm:flex-nowrap">
        {/* Left Authentic 4x5 Lit Nether Portal (2x3 animated purple interior) */}
        <MiniNetherPortalFrame
          lit={true}
          showJoinOnHover={Boolean(canDirectLaunchId)}
          title={canDirectLaunchId ? "点击启动游戏" : undefined}
          onClick={
            canDirectLaunchId
              ? () => {
                  if (!launchingGame) onLaunchIntoRoom(canDirectLaunchId);
                }
              : undefined
          }
        />

        {/* Right 3-Line Vanilla Server Entry Details */}
        <div className="min-w-0 flex-1 space-y-2">
          {/* Line 1: Server / Room Title + Online Count & Official 5-Bar Green Signal */}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="mc-mp-shadow text-sm font-black text-white">
                {isHost
                  ? "我的房间"
                  : roomState.hostName
                    ? `${roomState.hostName} 的房间`
                    : "正在连接房间"}
              </span>

              {isHost && (
                <span className="mc-mp-shadow-sm border border-[#555555] bg-black/70 px-1.5 py-0.5 text-[11px] font-bold text-[#e0e0e0]">
                  {roomState.hostInstanceName ?? "仅转发端口"}
                </span>
              )}

              {((isHost && roomState.syncEnabled) ||
                (!isHost && roomState.peerSupportsSync)) && (
                <span className="mc-mp-shadow-sm border border-[#3a6b6b] bg-black/70 px-1.5 py-0.5 text-[11px] font-bold text-[#55ffff]">
                  支持同步 Mod
                </span>
              )}
            </div>

            <div className="flex items-center gap-2 font-mono text-xs font-bold">
              <span className="mc-mp-shadow-sm text-[#aaaaaa]">
                {Math.max(1, roomState.players.length)} 人
              </span>
              {!isHost && (
                <span
                  className="mc-mp-shadow-sm font-sans text-[11px] font-extrabold"
                  style={{ color: conn.color }}
                >
                  {conn.label}
                  {roomState.hostRttMs !== null
                    ? ` · ${roomState.hostRttMs} ms`
                    : ""}
                </span>
              )}
              <VanillaPingIcon
                mode={pingMode}
                rttMs={isHost ? 1 : roomState.hostRttMs}
              />
            </div>
          </div>

          {/* Line 2: Room Code (Host) or Local Forwarded Address (Guest) */}
          {isHost ? (
            <div className="flex flex-wrap items-center gap-2.5">
              <span className="mc-mp-shadow-sm text-xs font-bold text-[#bdbdbd]">
                房间口令：
              </span>
              <span className="mc-mp-input px-2.5 py-1 font-mono text-sm font-black tracking-wider text-[#55ff55] select-all">
                {roomState.roomCode ?? "..."}
              </span>
              {roomState.roomCode && (
                <button
                  type="button"
                  onClick={() => onCopy("roomCode", roomState.roomCode!)}
                  className="mc-btn-3d px-3 py-1 text-xs font-extrabold"
                >
                  {copiedTag === "roomCode" ? "已复制口令" : "复制口令"}
                </button>
              )}
            </div>
          ) : (
            <div className="flex flex-wrap items-center gap-2.5">
              {roomState.phase === "guestReady" &&
              roomState.guestLocalAddress ? (
                <>
                  <span className="mc-mp-shadow-sm text-xs font-bold text-[#bdbdbd]">
                    本地地址：
                  </span>
                  <span className="mc-mp-input px-2.5 py-1 font-mono text-xs font-black text-[#55ff55] select-all">
                    {roomState.guestLocalAddress}
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      onCopy("localAddr", roomState.guestLocalAddress!)
                    }
                    className="mc-btn-3d px-2.5 py-1 text-xs font-extrabold"
                  >
                    {copiedTag === "localAddr" ? "已复制地址" : "复制地址"}
                  </button>
                  <span className="mc-mp-shadow-sm text-xs font-bold text-[#aaaaaa]">
                    已自动显示在游戏「多人游戏」列表
                  </span>
                </>
              ) : roomState.phase === "guestWaitingHostLan" ? (
                <span className="mc-mp-shadow-sm text-xs font-bold text-[#ffaa00]">
                  已连上房主，等待房主对局域网开放...
                </span>
              ) : (
                <span className="mc-mp-shadow-sm text-xs font-bold text-[#55ffff]">
                  正在寻找房主并建立连接...
                </span>
              )}
            </div>
          )}

          {/* Line 3 (Host): LAN Port Status, Launch Game & Manual Port Override */}
          {isHost && (
            <div className="space-y-2 pt-0.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                {roomState.phase === "hostReady" && roomState.hostLanPort ? (
                  <div className="mc-mp-shadow-sm text-xs font-bold text-[#55ff55]">
                    已就绪 · 本地端口 {roomState.hostLanPort}
                    {roomState.hostLanMotd ? (
                      <span className="ml-1.5 text-[#aaaaaa]">
                        （{roomState.hostLanMotd}）
                      </span>
                    ) : null}
                  </div>
                ) : (
                  <div className="mc-mp-shadow-sm text-xs font-bold text-[#ffaa00]">
                    等待开启局域网（进入单人存档后按 Esc → 对局域网开放）
                  </div>
                )}

                <div className="flex items-center gap-2">
                  {hostInstanceObj && !hostInstanceObj.isRunning && (
                    <button
                      type="button"
                      disabled={launchingGame}
                      onClick={() => onLaunchIntoRoom(hostInstanceObj.id)}
                      className="mc-btn-launch inline-flex items-center gap-1.5 px-3 py-1 text-xs font-black disabled:opacity-50"
                    >
                      <McSpriteIcon name="grass_block" size={14} />
                      <span>
                        {launchingGame ? "正在启动..." : "启动游戏"}
                      </span>
                    </button>
                  )}

                  <button
                    type="button"
                    onClick={() => setShowManualPort((v) => !v)}
                    className="mc-btn-3d px-2.5 py-1 text-[11px] font-extrabold"
                  >
                    {showManualPort ? "收起端口" : "手动填写端口"}
                  </button>
                </div>
              </div>

              {showManualPort && (
                <div className="mc-mp-inset-box flex flex-wrap items-center gap-2 p-2 text-xs">
                  <span className="mc-mp-shadow-sm font-bold text-[#d0d0d0]">
                    本地端口：
                  </span>
                  <input
                    type="number"
                    min={1}
                    max={65535}
                    value={manualPortDraft}
                    onChange={(e) => onChangeManualPortDraft(e.target.value)}
                    className="mc-mp-input w-24 px-2 py-1 font-mono text-xs font-bold"
                  />
                  <button
                    type="button"
                    disabled={savingManualPort}
                    onClick={() => onApplyManualPort(false)}
                    className="mc-btn-3d px-2.5 py-1 text-xs font-extrabold"
                  >
                    应用
                  </button>
                  {roomState.hostManualPort && (
                    <button
                      type="button"
                      disabled={savingManualPort}
                      onClick={() => onApplyManualPort(true)}
                      className="mc-btn-3d px-2.5 py-1 text-xs font-extrabold"
                    >
                      恢复自动检测
                    </button>
                  )}
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
