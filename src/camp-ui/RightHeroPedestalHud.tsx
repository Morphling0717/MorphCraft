import {
  AlertTriangle,
  Archive,
  ArrowUpCircle,
  Boxes,
  Download,
  FolderOpen,
  Pickaxe,
  Play,
  RotateCcw,
  Settings2,
  Square,
  Stethoscope,
  Terminal,
  User,
  Wifi,
} from "lucide-react";

import type {
  AccountDto_Serialize,
  CrashDiagnosisReport_Serialize,
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  TaskSnapshot_Serialize,
} from "../bindings";
import { type CharacterPoseMode, useCampStore } from "../stores/campStore";
import { formatLoaderLabel } from "../utils/formatLabels";
import { formatBytes, formatPlaytime } from "../utils/formatters";

interface RightHeroPedestalHudProps {
  selectedInstance: InstanceDto_Serialize | null;
  activeAccount: AccountDto_Serialize | null;
  characterName: string;
  activeDownloadTask: TaskSnapshot_Serialize | null;
  activeCrashReport: CrashDiagnosisReport_Serialize | null;
  p2pRoomState: P2pRoomStateDto_Serialize;
  launching: boolean;
  diagnosing: boolean;
  geekMode: boolean;
  taskDrawerOpen: boolean;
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
  { id: "walk", label: "踏步" },
  { id: "run", label: "奔跑" },
  { id: "idle", label: "待机" },
];

export function RightHeroPedestalHud({
  selectedInstance,
  activeAccount,
  characterName,
  activeDownloadTask,
  activeCrashReport,
  p2pRoomState,
  launching,
  diagnosing,
  geekMode,
  taskDrawerOpen,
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
      ? { text: "正版", color: "#38bdf8" }
      : activeAccount?.accountType === "yggdrasil"
        ? { text: "外置", color: "#a78bfa" }
        : activeAccount
          ? { text: "离线", color: "#34d399" }
          : { text: "未登录", color: "#fbbf24" };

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
      className={`pointer-events-none fixed top-11 right-4 bottom-4 z-25 flex w-[312px] flex-col justify-between transition-all duration-450 ${
        introPlaying ? "translate-y-2 opacity-0" : "translate-y-0 opacity-100"
      }`}
      aria-label="角色皮肤预览与游戏启动台"
    >
      {/* Top Floating Account Nameplate & Skin Pose Switcher */}
      <div
        className={
          introPlaying
            ? "pointer-events-none space-y-2"
            : "pointer-events-auto space-y-2"
        }
      >
        <div className="mc-slab flex items-center justify-between gap-2 px-3 py-2">
          <button
            type="button"
            onClick={onOpenAccounts}
            title="点击管理账号或切换外置登录（支持把 .png 皮肤直接拖进窗口换装）"
            className="flex min-w-0 flex-1 items-center gap-2 text-left transition hover:brightness-110"
          >
            <User className="h-4 w-4 shrink-0 text-[var(--mc-accent)]" />
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <span className="truncate text-xs font-black">
                  {activeAccount?.username ?? characterName}
                </span>
                <span
                  className="border border-black px-1 py-0.2 font-mono text-[9px] font-black text-black"
                  style={{ backgroundColor: accountBadge.color }}
                >
                  {accountBadge.text}
                </span>
              </div>
              <div className="truncate text-[10px] text-white/55">
                点击切换账号 · 拖入 .png 现场换肤
              </div>
            </div>
          </button>

          <button
            type="button"
            onClick={replayIntro}
            title="重播第四面墙敲屏跃迁登场动画"
            aria-label="重播登场动画"
            className="mc-btn-3d flex h-7 w-7 shrink-0 items-center justify-center"
          >
            <RotateCcw className="h-3.5 w-3.5 text-amber-300" />
          </button>
        </div>

        {/* LittleSkin-style Pose Switcher + Drag Orbit Whisper */}
        <div className="flex items-center justify-between gap-1.5">
          <div className="flex items-center gap-1">
            {POSE_OPTIONS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                onClick={() => setCharacterPose(opt.id)}
                className={`mc-btn-3d px-2 py-0.5 text-[10px] font-extrabold ${
                  characterPose === opt.id
                    ? "!bg-[var(--mc-accent)] !text-black"
                    : "text-white/75"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>
          <span className="bg-black/45 px-2 py-0.5 text-[10px] font-semibold text-white/60">
            可拖拽 360° 查看皮肤
          </span>
        </div>
      </div>

      {/* Middle Zone intentionally empty & pointer-events-none so mouse drags directly rotate the 3D WebGL PlayerObject! */}
      <div className="pointer-events-none flex-1" />

      {/* Bottom Mechanical Control Deck & Heavy Launch Lever */}
      <div
        className={
          introPlaying
            ? "pointer-events-none space-y-2.5"
            : "pointer-events-auto space-y-2.5"
        }
      >
        {/* Live Actor State Banners (Mining Download / Crash Scroll / Active P2P Beacon) */}
        {activeDownloadTask && (
          <button
            type="button"
            onClick={onToggleTaskDrawer}
            className="mc-slab block w-full p-2.5 text-left transition hover:brightness-105"
          >
            <div className="mb-1.5 flex items-center justify-between text-[11px] font-extrabold">
              <span className="flex items-center gap-1.5 text-emerald-300">
                <Pickaxe className="h-3.5 w-3.5 animate-bounce" />
                <span className="truncate">{activeDownloadTask.title}</span>
              </span>
              <span className="font-mono text-[10px] text-white/75">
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
            <div className="mt-1 text-[10px] text-white/55">
              {taskDrawerOpen ? "点击收起任务详情" : "点击展开后台任务队列"}
            </div>
          </button>
        )}

        {activeCrashReport && (
          <button
            type="button"
            onClick={onOpenCrashReport}
            className="mc-btn-3d flex w-full items-center justify-between gap-2 !bg-amber-500/20 px-3 py-2 text-left text-amber-200"
          >
            <div className="flex min-w-0 items-center gap-2">
              <AlertTriangle className="h-4 w-4 shrink-0 text-amber-400" />
              <div className="min-w-0">
                <div className="truncate text-xs font-black">
                  小人递来一份崩溃诊断单
                </div>
                <div className="truncate text-[10px] text-amber-200/75">
                  点击查看原因与一键自愈修复
                </div>
              </div>
            </div>
          </button>
        )}

        {p2pActive && !activeDownloadTask && (
          <button
            type="button"
            onClick={onOpenMultiplayer}
            className="mc-slab flex w-full items-center justify-between gap-2 px-3 py-2 text-left hover:brightness-110"
          >
            <div className="flex min-w-0 items-center gap-2">
              <Wifi className="h-3.5 w-3.5 shrink-0 text-purple-400" />
              <span className="truncate text-xs font-extrabold text-purple-200">
                联机中 · {p2pRoomState.roomCode ?? "准备中"}
              </span>
            </div>
            <span className="font-mono text-[10px] font-bold text-purple-300">
              {Math.max(1, p2pRoomState.players.length)} 人
            </span>
          </button>
        )}

        {/* Selected Version Cartridge Deck + Heavy Physical Launch Button */}
        {selectedInstance ? (
          <div className="mc-slab space-y-2.5 p-3">
            <div className="flex items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="truncate text-sm font-black tracking-tight text-white">
                  {selectedInstance.name}
                </div>
                <div className="mt-0.5 truncate text-[11px] font-semibold text-white/65">
                  MC {selectedInstance.mcVersion} ·{" "}
                  {formatLoaderLabel(
                    selectedInstance.primaryLoader,
                    selectedInstance.primaryLoaderVersion,
                  )}{" "}
                  · {formatPlaytime(selectedInstance.totalPlaytimeSec)}
                </div>
              </div>
              {selectedInstance.isRunning && (
                <span className="shrink-0 border border-black bg-emerald-400 px-1.5 py-0.5 text-[10px] font-black text-black">
                  运行中
                </span>
              )}
            </div>

            {/* Quick Tactile Pixel Gear Buttons */}
            <div className="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                onClick={() => onOpenMods(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-2 py-1 text-[11px] font-bold"
              >
                <Archive className="h-3 w-3 text-amber-300" />
                <span>Mod 管理</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenComponents(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-2 py-1 text-[11px] font-bold"
              >
                <Boxes className="h-3 w-3 text-cyan-300" />
                <span>组件</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenSettings(selectedInstance.id)}
                className="mc-btn-3d inline-flex items-center gap-1 px-2 py-1 text-[11px] font-bold"
              >
                <Settings2 className="h-3 w-3 text-slate-300" />
                <span>设置</span>
              </button>
              <button
                type="button"
                onClick={() => onOpenFolder(selectedInstance)}
                title="打开版本文件夹"
                aria-label="打开版本文件夹"
                className="mc-btn-3d inline-flex items-center justify-center px-2 py-1 text-[11px] font-bold"
              >
                <FolderOpen className="h-3.5 w-3.5" />
              </button>
              {selectedInstance.modpackMeta && (
                <button
                  type="button"
                  onClick={() => onUpdateModpack(selectedInstance)}
                  title="检查整合包更新"
                  aria-label="更新整合包"
                  className="mc-btn-3d inline-flex items-center justify-center px-2 py-1 text-[11px] font-bold text-emerald-300"
                >
                  <ArrowUpCircle className="h-3.5 w-3.5" />
                </button>
              )}
              {(geekMode || selectedInstance.isRunning) && (
                <button
                  type="button"
                  onClick={() => onOpenLogs(selectedInstance.id)}
                  title="实时日志"
                  aria-label="实时日志"
                  className="mc-btn-3d inline-flex items-center justify-center px-2 py-1 text-[11px] font-bold"
                >
                  <Terminal className="h-3.5 w-3.5" />
                </button>
              )}
              <button
                type="button"
                disabled={diagnosing}
                onClick={() => onDiagnose(selectedInstance)}
                title="诊断上次崩溃"
                aria-label="诊断上次崩溃"
                className="mc-btn-3d inline-flex items-center justify-center px-2 py-1 text-[11px] font-bold"
              >
                <Stethoscope className="h-3.5 w-3.5" />
              </button>
            </div>

            {/* Primary 6px-Lip Physical Ignition Lever */}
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
                <Download className="h-4 w-4" />
                <span>{launching ? "正在补齐..." : "补齐运行环境"}</span>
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
                className="mc-btn-launch mb-1.5 flex h-13 w-full items-center justify-center gap-2.5 text-base font-black tracking-wider disabled:opacity-55"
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
            <div className="text-xs font-bold text-white/75">
              营地尚未安装游戏版本
            </div>
            <button
              type="button"
              onClick={onOpenNewModal}
              className="mc-btn-launch mb-1.5 flex h-12 w-full items-center justify-center gap-2 text-sm font-black"
            >
              <span>+ 新建第一个游戏版本</span>
            </button>
          </div>
        )}
      </div>
    </aside>
  );
}
