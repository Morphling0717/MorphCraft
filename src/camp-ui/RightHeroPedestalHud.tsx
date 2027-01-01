import { Loader2, Play, RotateCcw, Square } from "lucide-react";

import type {
  AccountDto_Serialize,
  CrashDiagnosisReport_Serialize,
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  TaskSnapshot_Serialize,
} from "../bindings";
import { McSpriteIcon } from "../components/mc-icons/McSpriteIcon";
import { PlayerFaceAvatar } from "../components/mc-icons/PlayerFaceAvatar";
import { type CharacterPoseMode, useCampStore } from "../stores/campStore";
import { formatLoaderLabel } from "../utils/formatLabels";
import { formatBytes, formatPlaytime } from "../utils/formatters";

interface RightHeroPedestalHudProps {
  selectedInstance: InstanceDto_Serialize | null;
  activeAccount: AccountDto_Serialize | null;
  characterName: string;
  skinDataUrl: string | null;
  activeDownloadTask: TaskSnapshot_Serialize | null;
  activeCrashReport: CrashDiagnosisReport_Serialize | null;
  p2pRoomState: P2pRoomStateDto_Serialize;
  launching: boolean;
  diagnosing: boolean;
  geekMode: boolean;
  onToggleTaskDrawer: () => void;
  onOpenAccounts: () => void;
  onOpenMultiplayer: () => void;
  onOpenCrashReport: () => void;
  onLaunch: (inst: InstanceDto_Serialize) => void;
  onStop: (inst: InstanceDto_Serialize) => void;
  onInstallRuntime: (inst: InstanceDto_Serialize) => void;
  onOpenNewModal: () => void;
  onOpenMods: (instanceId: string) => void;
  onOpenComponents: (instanceId: string) => void;
  onOpenSettings: (instanceId: string) => void;
  onOpenFolder: (inst: InstanceDto_Serialize) => void;
  onOpenLogs: (instanceId: string) => void;
  onDiagnose: (inst: InstanceDto_Serialize) => void;
  onUpdateModpack: (inst: InstanceDto_Serialize) => void;
}

const POSE_OPTIONS: Array<{ id: CharacterPoseMode; label: string }> = [
  { id: "walk", label: "行走" },
  { id: "run", label: "奔跑" },
  { id: "idle", label: "站立" },
];

export function RightHeroPedestalHud({
  selectedInstance,
  activeAccount,
  characterName,
  skinDataUrl,
  activeDownloadTask,
  activeCrashReport,
  p2pRoomState,
  launching,
  diagnosing,
  geekMode,
  onToggleTaskDrawer,
  onOpenAccounts,
  onOpenMultiplayer,
  onOpenCrashReport,
  onLaunch,
  onStop,
  onInstallRuntime,
  onOpenNewModal,
  onOpenMods,
  onOpenComponents,
  onOpenSettings,
  onOpenFolder,
  onOpenLogs,
  onDiagnose,
  onUpdateModpack,
}: RightHeroPedestalHudProps) {
  const introPlaying = useCampStore((s) => s.introPlaying);
  const characterPose = useCampStore((s) => s.characterPose);
  const setCharacterPose = useCampStore((s) => s.setCharacterPose);
  const replayIntro = useCampStore((s) => s.replayIntro);
  const triggerLaunchLeap = useCampStore((s) => s.triggerLaunchLeap);

  const accountBadge =
    activeAccount?.accountType === "microsoft"
      ? { text: "正版", bg: "#2b79a8", fg: "#ffffff" }
      : activeAccount?.accountType === "yggdrasil"
        ? { text: "外置", bg: "#6f4ea8", fg: "#ffffff" }
        : activeAccount
          ? { text: "离线", bg: "#3c8527", fg: "#ffffff" }
          : { text: "未登录", bg: "#8b6914", fg: "#ffffff" };

  const p2pActive = p2pRoomState.role !== "none";

  const downloadPct = activeDownloadTask
    ? activeDownloadTask.totalBytes > 0
      ? Math.min(
          100,
          (activeDownloadTask.completedBytes / activeDownloadTask.totalBytes) *
            100,
        )
      : activeDownloadTask.totalUnits > 0
        ? Math.min(
            100,
            (activeDownloadTask.completedUnits /
              activeDownloadTask.totalUnits) *
              100,
          )
        : 15
    : 0;

  return (
    <aside
      className={`pointer-events-none fixed top-11 right-4 bottom-4 z-25 flex flex-col justify-between transition-all duration-450 ${
        introPlaying ? "translate-y-2 opacity-0" : "translate-y-0 opacity-100"
      }`}
      style={{ width: "calc(var(--mc-hero-zone-w) - 30px)" }}
      aria-label="角色皮肤预览与游戏启动台"
    >
      {/* Top Vanilla Stone Account Plaque & Pose Switcher */}
      <div
        className={
          introPlaying
            ? "pointer-events-none mx-auto w-full max-w-[400px] space-y-2"
            : "pointer-events-auto mx-auto w-full max-w-[400px] space-y-2"
        }
      >
        <div className="mc-slab flex items-center justify-between gap-2 px-2.5 py-2">
          <button
            type="button"
            onClick={onOpenAccounts}
            title="账号管理"
            className="flex min-w-0 flex-1 items-center gap-2.5 text-left transition hover:brightness-95"
          >
            <PlayerFaceAvatar skinDataUrl={skinDataUrl} size={30} />
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-xs font-black text-[#1a1a1a]">
                {activeAccount?.username ?? characterName}
              </span>
              <span
                className="shrink-0 border border-black px-1.5 py-0.5 text-[9px] font-extrabold"
                style={{
                  backgroundColor: accountBadge.bg,
                  color: accountBadge.fg,
                }}
              >
                {accountBadge.text}
              </span>
            </div>
          </button>

          <button
            type="button"
            onClick={replayIntro}
            title="重播开场动画"
            aria-label="重播开场动画"
            className="mc-btn-3d flex h-7 w-7 shrink-0 items-center justify-center"
          >
            <RotateCcw className="h-3.5 w-3.5" />
          </button>
        </div>

        {/* Vanilla Stone Pose Switcher */}
        <div className="flex items-center gap-1">
          {POSE_OPTIONS.map((opt) => (
            <button
              key={opt.id}
              type="button"
              onClick={() => setCharacterPose(opt.id)}
              className={`mc-chest-chip px-2.5 py-0.5 text-[11px] font-extrabold ${
                characterPose === opt.id ? "is-active" : ""
              }`}
            >
              {opt.label}
            </button>
          ))}
        </div>
      </div>

      {/* Middle Zone intentionally transparent & pointer-events-none so drags rotate the 3D skin */}
      <div className="pointer-events-none flex-1" />

      {/* Bottom Vanilla Stone Version Deck & Classic Green Launch Lever */}
      <div
        className={
          introPlaying
            ? "pointer-events-none mx-auto w-full max-w-[400px] space-y-2.5"
            : "pointer-events-auto mx-auto w-full max-w-[400px] space-y-2.5"
        }
      >
        {activeDownloadTask && (
          <button
            type="button"
            onClick={onToggleTaskDrawer}
            className="mc-slab block w-full p-2.5 text-left transition hover:brightness-98"
          >
            <div className="mb-1.5 flex items-center justify-between text-[11px] font-extrabold text-[#1f1f1f]">
              <span className="flex min-w-0 items-center gap-1.5">
                <McSpriteIcon name="iron_pickaxe" size={16} />
                <span className="truncate">{activeDownloadTask.title}</span>
              </span>
              <span className="shrink-0 font-mono text-[10px] text-[#404040]">
                {activeDownloadTask.speedBytesPerSec > 0
                  ? `${formatBytes(activeDownloadTask.speedBytesPerSec)}/s`
                  : `${Math.round(downloadPct)}%`}
              </span>
            </div>
            <div className="mc-xp-bar">
              <div
                className="mc-xp-bar-fill"
                style={{ width: `${Math.max(4, downloadPct)}%` }}
              />
            </div>
          </button>
        )}

        {activeCrashReport && (
          <button
            type="button"
            onClick={onOpenCrashReport}
            className="mc-slab flex w-full items-center justify-between gap-2 px-3 py-2 text-left transition hover:brightness-98"
          >
            <div className="flex min-w-0 items-center gap-2">
              <McSpriteIcon name="barrier" size={18} />
              <div className="min-w-0">
                <div className="truncate text-xs font-black text-[#8f1d1d]">
                  游戏崩溃
                </div>
                <div className="truncate text-[10px] font-bold text-[#555555]">
                  查看原因
                </div>
              </div>
            </div>
          </button>
        )}

        {p2pActive && !activeDownloadTask && (
          <button
            type="button"
            onClick={onOpenMultiplayer}
            className="mc-slab flex w-full items-center justify-between gap-2 px-3 py-2 text-left hover:brightness-98"
          >
            <div className="flex min-w-0 items-center gap-2">
              <McSpriteIcon name="ender_pearl" size={16} />
              <span className="truncate text-xs font-extrabold text-[#1f1f1f]">
                联机中 · {p2pRoomState.roomCode ?? "准备中"}
              </span>
            </div>
            <span className="font-mono text-[10px] font-bold text-[#3c8527]">
              {Math.max(1, p2pRoomState.players.length)} 人
            </span>
          </button>
        )}

        {selectedInstance ? (
          <div className="mc-slab space-y-2.5 p-3">
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="truncate text-sm font-black tracking-tight text-[#1a1a1a]">
                  {selectedInstance.name}
                </div>
                <div className="mt-0.5 truncate text-[11px] font-bold text-[#555555]">
                  MC {selectedInstance.mcVersion} ·{" "}
                  {formatLoaderLabel(
                    selectedInstance.primaryLoader,
                    selectedInstance.primaryLoaderVersion,
                  )}{" "}
                  · {formatPlaytime(selectedInstance.totalPlaytimeSec)}
                </div>
              </div>
              {selectedInstance.isRunning && (
                <span className="shrink-0 border border-[#2a641c] bg-[#3c8527] px-1.5 py-0.5 text-[10px] font-black text-white">
                  运行中
                </span>
              )}
            </div>

            {/* Vanilla Stone Quick Action Buttons with Official Minecraft Pixel Icons */}
            <div className="flex flex-wrap items-center gap-1">
              <button
                type="button"
                onClick={() => onOpenMods(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-2 py-1 text-[11px] font-extrabold whitespace-nowrap"
              >
                <McSpriteIcon name="chest" size={15} />
                <span>Mod 管理</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenComponents(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-1.5 py-1 text-[11px] font-extrabold whitespace-nowrap"
              >
                <McSpriteIcon name="knowledge_book" size={14} />
                <span>组件</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenSettings(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-1.5 py-1 text-[11px] font-extrabold whitespace-nowrap"
              >
                <McSpriteIcon name="comparator" size={14} />
                <span>设置</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenFolder(selectedInstance)}
                title="打开版本文件夹"
                aria-label="打开版本文件夹"
                className="mc-btn-3d inline-flex h-[26px] w-[26px] items-center justify-center"
              >
                <McSpriteIcon name="bundle" size={14} />
              </button>
              {selectedInstance.modpackMeta && (
                <button
                  type="button"
                  onClick={() => onUpdateModpack(selectedInstance)}
                  title="检查整合包更新"
                  aria-label="更新整合包"
                  className="mc-btn-3d inline-flex h-[26px] w-[26px] items-center justify-center"
                >
                  <McSpriteIcon name="emerald" size={14} />
                </button>
              )}
              {(geekMode || selectedInstance.isRunning) && (
                <button
                  type="button"
                  onClick={() => onOpenLogs(selectedInstance.id)}
                  title="实时日志"
                  aria-label="实时日志"
                  className="mc-btn-3d inline-flex h-[26px] w-[26px] items-center justify-center"
                >
                  <McSpriteIcon name="writable_book" size={14} />
                </button>
              )}
              <button
                type="button"
                disabled={diagnosing}
                onClick={() => onDiagnose(selectedInstance)}
                title={diagnosing ? "正在诊断崩溃日志..." : "诊断上次崩溃"}
                aria-label="诊断上次崩溃"
                className="mc-btn-3d inline-flex h-[26px] w-[26px] items-center justify-center disabled:opacity-70"
              >
                {diagnosing ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-[#1a1a1a]" />
                ) : (
                  <McSpriteIcon name="spyglass" size={14} />
                )}
              </button>
            </div>

            {/* Official Minecraft Green 3D Launch Button */}
            {selectedInstance.isRunning ? (
              <button
                type="button"
                onClick={() => onStop(selectedInstance)}
                className="mc-btn-launch is-stop mb-1.5 flex h-12 w-full items-center justify-center gap-2 text-sm font-black tracking-wide"
              >
                <Square className="h-4 w-4 fill-current" />
                <span>停止游戏</span>
              </button>
            ) : selectedInstance.installStage === "pending_runtime" ? (
              <button
                type="button"
                disabled={launching}
                onClick={() => onInstallRuntime(selectedInstance)}
                className="mc-btn-launch is-pending mb-1.5 flex h-12 w-full items-center justify-center gap-2 text-sm font-black tracking-wide disabled:opacity-55"
              >
                <McSpriteIcon name="hopper" size={16} />
                <span>{launching ? "下载中..." : "补全文件"}</span>
              </button>
            ) : (
              <button
                type="button"
                disabled={
                  launching || selectedInstance.installStage === "installing"
                }
                onClick={() => {
                  triggerLaunchLeap();
                  onLaunch(selectedInstance);
                }}
                className="mc-btn-launch mb-1.5 flex h-13 w-full items-center justify-center gap-2 text-base font-black tracking-wider disabled:opacity-55"
              >
                <Play className="h-4 w-4 fill-current" />
                <span>
                  {launching || selectedInstance.installStage === "installing"
                    ? "正在启动..."
                    : "启动游戏"}
                </span>
              </button>
            )}
          </div>
        ) : (
          <div className="mc-slab space-y-2.5 p-3.5">
            <div className="text-xs font-extrabold text-[#404040]">
              暂无游戏版本
            </div>
            <button
              type="button"
              onClick={onOpenNewModal}
              className="mc-btn-launch mb-1.5 flex h-12 w-full items-center justify-center gap-2 text-sm font-black"
            >
              <McSpriteIcon name="crafting_table" size={18} />
              <span>新建版本</span>
            </button>
          </div>
        )}
      </div>
    </aside>
  );
}
