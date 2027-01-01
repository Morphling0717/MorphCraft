import { ArrowLeft } from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type P2pRoomStateDto_Serialize,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { normalizeCommandError, useModalEscape } from "../../stores/uiStore";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { ActiveRoomServerEntry } from "./ActiveRoomServerEntry";
import { GuestSyncSubPanel } from "./GuestSyncSubPanel";
import { PortalIgnitionCreateRow } from "./PortalIgnitionCreateRow";
import { ScannedRoomServerRows } from "./ScannedRoomServerRows";
import { useMultiplayerController } from "./useMultiplayerController";
import { VanillaNodePingPanel } from "./VanillaNodePingPanel";
import { VanillaTabPlayerList } from "./VanillaTabPlayerList";

interface NetherPortalMultiplayerStageProps {
  instances: InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  roomState: P2pRoomStateDto_Serialize;
  activeAccountId: string | null;
  selfSkinDataUrl: string | null;
  onClose: () => void;
  onLaunchedInstance: (instanceId: string) => void;
  onRequireAccount: () => void;
}

export function NetherPortalMultiplayerStage({
  instances,
  selectedInstanceId,
  roomState,
  activeAccountId,
  selfSkinDataUrl,
  onClose,
  onLaunchedInstance,
  onRequireAccount,
}: NetherPortalMultiplayerStageProps) {
  useModalEscape("nether-portal-multiplayer-stage", 45, true, true, onClose);

  const dirtTexSrc = useCampStore((s) => s.blockTextures.dirt);
  const portalTransitionPhase = useCampStore((s) => s.portalTransition.phase);

  const ctl = useMultiplayerController({
    instances,
    selectedInstanceId,
    roomState,
    activeAccountId,
    onLaunchedInstance,
    onRequireAccount,
  });

  const taskPct = ctl.activeP2pTask
    ? ctl.activeP2pTask.totalBytes > 0
      ? Math.min(
          100,
          (ctl.activeP2pTask.completedBytes / ctl.activeP2pTask.totalBytes) *
            100,
        )
      : ctl.activeP2pTask.totalUnits > 0
        ? Math.min(
            100,
            (ctl.activeP2pTask.completedUnits / ctl.activeP2pTask.totalUnits) *
              100,
          )
        : 0
    : 0;

  // Keep stage hidden during the first 250ms camera dive into the 3D Nether Portal
  const hiddenDuringDive = portalTransitionPhase === "entering-dive";
  const footerJoinTarget =
    ctl.joinCodeInput.trim() || ctl.selectedScannedCode || "";

  return (
    <section
      className={`mc-mp-stage mc-pixel-scope pointer-events-auto ${
        hiddenDuringDive ? "pointer-events-none opacity-0" : "opacity-100"
      }`}
      style={
        dirtTexSrc
          ? ({
              "--mc-mp-dirt-url": `url("${dirtTexSrc}")`,
            } as React.CSSProperties)
          : undefined
      }
      role="dialog"
      aria-label="多人游戏"
    >
      {/* Top Darkened Dirt Header Bar (Vanilla GuiMultiplayer Header) */}
      <header className="mc-mp-dirt-bar flex flex-wrap items-center justify-between gap-2 px-4 py-2.5">
        <div className="flex items-center gap-2.5">
          <button
            type="button"
            onClick={onClose}
            className="mc-btn-3d inline-flex items-center gap-1.5 px-3 py-1 text-xs font-black"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            <span>返回</span>
          </button>

          <span className="mc-mp-shadow text-sm font-black tracking-wide text-white">
            多人游戏
          </span>
        </div>

        <div className="flex items-center gap-2">
          {ctl.runtimeData &&
            (ctl.runtimeData.ready ? (
              <span className="mc-mp-shadow-sm border border-[#3c8527] bg-black/65 px-2.5 py-1 text-[11px] font-bold text-[#55ff55]">
                联机组件已就绪 ({ctl.runtimeData.version})
              </span>
            ) : (
              <button
                type="button"
                disabled={ctl.preparingRuntime}
                onClick={() => void ctl.handlePrepareRuntime()}
                className="mc-btn-3d px-3 py-1 text-xs font-extrabold disabled:opacity-50"
              >
                {ctl.preparingRuntime
                  ? "正在下载组件..."
                  : `下载联机组件 (${formatBytes(ctl.runtimeData.expectedSizeBytes)})`}
              </button>
            ))}

          {ctl.geekMode && (
            <button
              type="button"
              onClick={() => ctl.setShowAdvancedPanel((v) => !v)}
              className={`mc-btn-3d inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-extrabold ${
                ctl.showAdvancedPanel ? "!bg-[#3c8527]" : ""
              }`}
            >
              <McSpriteIcon name="comparator" size={14} />
              <span>网络设置</span>
            </button>
          )}
        </div>
      </header>

      {/* Center Recessed Darkened Dirt Server Selection List Well */}
      <div className="mc-mp-list-well mc-mp-scrollbar space-y-3 p-4">
        {ctl.activeP2pTask && (
          <div className="mc-mp-inset-box space-y-2 p-3">
            <div className="flex items-center justify-between gap-2 text-xs">
              <div className="min-w-0">
                <span className="mc-mp-shadow font-black text-[#55ff55]">
                  {ctl.activeP2pTask.title}
                </span>
                <span className="mc-mp-shadow-sm ml-2 text-[#bdbdbd]">
                  {ctl.activeP2pTask.message}
                </span>
              </div>
              <button
                type="button"
                onClick={() =>
                  commands
                    .cancelTask(ctl.activeP2pTask!.taskId)
                    .catch((e) => ctl.showError(normalizeCommandError(e)))
                }
                className="mc-btn-3d mc-btn-danger-3d px-2.5 py-0.5 text-[11px] font-extrabold"
              >
                取消
              </button>
            </div>
            <div className="mc-xp-bar">
              <div
                className="mc-xp-bar-fill"
                style={{ width: `${Math.max(3, taskPct)}%` }}
              />
            </div>
            <div className="flex justify-between font-mono text-[11px] font-bold text-[#aaaaaa]">
              <span>{taskPct.toFixed(1)}%</span>
              <span>
                {ctl.activeP2pTask.totalBytes > 0
                  ? `${formatBytes(ctl.activeP2pTask.completedBytes)} / ${formatBytes(ctl.activeP2pTask.totalBytes)}`
                  : ""}
                {ctl.activeP2pTask.speedBytesPerSec > 0
                  ? ` · ${formatBytes(ctl.activeP2pTask.speedBytesPerSec)}/s`
                  : ""}
              </span>
            </div>
          </div>
        )}

        {roomState.phase === "error" && roomState.errorMessage && (
          <div className="border-2 border-[#c93b3b] bg-[#2a0b0b] p-3 text-xs">
            <div className="mc-mp-shadow font-black text-[#ff7777]">
              联机未成功
            </div>
            <div className="mc-mp-shadow-sm mt-0.5 font-bold text-[#ffd2d2]">
              {roomState.errorMessage}
            </div>
          </div>
        )}

        {ctl.isIdle && (
          <>
            <PortalIgnitionCreateRow
              instances={instances}
              hostInstanceId={ctl.effectiveHostInstanceId}
              onChangeHostInstanceId={(id) => ctl.setHostInstanceChoice(id)}
              shareEnvironment={ctl.shareEnvironment}
              onChangeShareEnvironment={ctl.setShareEnvironment}
              creatingRoom={ctl.creatingRoom}
              joiningRoom={ctl.joiningRoom}
              onCreateRoom={() => void ctl.handleCreateRoom()}
            />

            <ScannedRoomServerRows
              joinCodeInput={ctl.joinCodeInput}
              onChangeJoinCodeInput={ctl.setJoinCodeInput}
              onPasteCode={() => void ctl.handlePasteCode()}
              joiningRoom={ctl.joiningRoom}
              creatingRoom={ctl.creatingRoom}
              onJoinRoomCode={(code) => void ctl.handleJoinRoomCode(code)}
              selectedScannedCode={ctl.selectedScannedCode}
              onSelectScannedCode={ctl.setSelectedScannedCode}
              recentRooms={ctl.recentRooms}
              onClearedRecentRooms={() => ctl.setRecentRooms([])}
            />
          </>
        )}

        {(ctl.isHostRoom || ctl.isGuestRoom) && (
          <>
            <ActiveRoomServerEntry
              isHost={ctl.isHostRoom}
              roomState={roomState}
              hostInstanceObj={ctl.hostInstanceObj}
              copiedTag={ctl.copiedTag}
              onCopy={(tag, text) => void ctl.copyWithFeedback(tag, text)}
              launchingGame={ctl.launchingGame}
              canDirectLaunchId={ctl.canDirectLaunchId}
              onLaunchIntoRoom={(id) => void ctl.handleLaunchIntoRoom(id)}
              manualPortDraft={ctl.manualPortDraft}
              onChangeManualPortDraft={ctl.setManualPortDraft}
              savingManualPort={ctl.savingManualPort}
              onApplyManualPort={(clear) =>
                void ctl.handleApplyManualPort(clear)
              }
            />

            {ctl.isGuestRoom && (
              <GuestSyncSubPanel
                roomState={roomState}
                instances={instances}
                syncPreviewQuery={ctl.syncPreviewQuery}
                syncTargetMode={ctl.syncTargetMode}
                onChangeSyncTargetMode={ctl.setSyncTargetMode}
                syncExistingInstanceId={ctl.effectiveSyncExistingId}
                onChangeSyncExistingInstanceId={(id) =>
                  ctl.setSyncExistingChoice(id)
                }
                trustUnverifiedJars={ctl.trustUnverifiedJars}
                onChangeTrustUnverifiedJars={ctl.setTrustUnverifiedJars}
                syncingEnvironment={ctl.syncingEnvironment}
                onSyncAndMaybeLaunch={(also) =>
                  void ctl.handleSyncAndMaybeLaunch(also)
                }
                guestLaunchInstanceId={ctl.effectiveGuestLaunchId}
                onChangeGuestLaunchInstanceId={(id) =>
                  ctl.setGuestLaunchChoice(id)
                }
                launchingGame={ctl.launchingGame}
                onLaunchIntoRoom={(id) => void ctl.handleLaunchIntoRoom(id)}
              />
            )}

            <VanillaTabPlayerList
              players={roomState.players}
              selfSkinDataUrl={selfSkinDataUrl}
            />
          </>
        )}

        {ctl.geekMode && ctl.showAdvancedPanel && (
          <VanillaNodePingPanel
            roomState={roomState}
            displayedNodes={ctl.displayedNodes}
            probingNodes={ctl.probingNodes}
            onProbeNodes={() => void ctl.handleProbeNodes()}
            customNodesDraft={ctl.customNodesDraft}
            onChangeCustomNodesDraft={ctl.setCustomNodesDraft}
            customPathDraft={ctl.customPathDraft}
            onChangeCustomPathDraft={ctl.setCustomPathDraft}
            savingSettings={ctl.savingSettings}
            onSaveNetworkSettings={() => void ctl.handleSaveNetworkSettings()}
            settingsSavedHint={ctl.settingsSavedHint}
          />
        )}
      </div>

      {/* Bottom Darkened Dirt Footer Button Bar (Classic GuiMultiplayer Action Deck) */}
      <footer className="mc-mp-dirt-bar flex flex-wrap items-center justify-between gap-2 px-4 py-2.5">
        {ctl.isIdle ? (
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={ctl.creatingRoom || ctl.joiningRoom}
              onClick={() => void ctl.handleCreateRoom()}
              className="mc-btn-3d inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-black disabled:opacity-50"
            >
              <McSpriteIcon name="flint_and_steel" size={14} />
              <span>{ctl.creatingRoom ? "正在创建..." : "创建房间"}</span>
            </button>

            <button
              type="button"
              disabled={!footerJoinTarget || ctl.joiningRoom || ctl.creatingRoom}
              onClick={() => void ctl.handleJoinRoomCode(footerJoinTarget)}
              className="mc-btn-3d inline-flex items-center gap-1.5 px-3.5 py-1.5 text-xs font-black disabled:opacity-50"
            >
              <McSpriteIcon name="ender_pearl" size={14} />
              <span>
                {ctl.joiningRoom
                  ? "正在加入..."
                  : ctl.selectedScannedCode && !ctl.joinCodeInput.trim()
                    ? "加入所选房间"
                    : "加入房间"}
              </span>
            </button>

            <button
              type="button"
              onClick={() => void ctl.handlePasteCode()}
              className="mc-btn-3d px-3 py-1.5 text-xs font-extrabold"
            >
              粘贴口令
            </button>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            {ctl.canDirectLaunchId && (
              <button
                type="button"
                disabled={ctl.launchingGame}
                onClick={() =>
                  void ctl.handleLaunchIntoRoom(ctl.canDirectLaunchId!)
                }
                className="mc-btn-launch inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
              >
                <McSpriteIcon name="grass_block" size={14} />
                <span>
                  {ctl.launchingGame
                    ? "正在启动..."
                    : ctl.isHostRoom
                      ? "启动游戏"
                      : "启动并进服"}
                </span>
              </button>
            )}

            {ctl.isHostRoom && roomState.roomCode && (
              <button
                type="button"
                onClick={() =>
                  void ctl.copyWithFeedback("roomCode", roomState.roomCode!)
                }
                className="mc-btn-3d px-3.5 py-1.5 text-xs font-extrabold"
              >
                {ctl.copiedTag === "roomCode" ? "已复制口令" : "复制口令"}
              </button>
            )}

            {ctl.isGuestRoom && roomState.guestLocalAddress && (
              <button
                type="button"
                onClick={() =>
                  void ctl.copyWithFeedback(
                    "localAddr",
                    roomState.guestLocalAddress!,
                  )
                }
                className="mc-btn-3d px-3.5 py-1.5 text-xs font-extrabold"
              >
                {ctl.copiedTag === "localAddr" ? "已复制地址" : "复制地址"}
              </button>
            )}

            <button
              type="button"
              disabled={ctl.leavingRoom}
              onClick={() => void ctl.handleLeaveRoom()}
              className="mc-btn-3d mc-btn-danger-3d px-3.5 py-1.5 text-xs font-black disabled:opacity-50"
            >
              {ctl.leavingRoom
                ? "正在断开..."
                : ctl.isHostRoom
                  ? "关闭房间"
                  : "退出房间"}
            </button>
          </div>
        )}

        <button
          type="button"
          onClick={onClose}
          className="mc-btn-3d px-4 py-1.5 text-xs font-extrabold"
        >
          返回
        </button>
      </footer>
    </section>
  );
}
