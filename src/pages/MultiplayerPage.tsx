import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, CheckCircle2, Download, Loader2, Square } from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type P2pNodeEndpointDto_Serialize,
  type P2pRoomStateDto_Serialize,
} from "../bindings";
import { GuestRoomPanel } from "../components/multiplayer/GuestRoomPanel";
import { HostRoomPanel } from "../components/multiplayer/HostRoomPanel";
import { MultiplayerIdleCards } from "../components/multiplayer/MultiplayerIdleCards";
import { P2pNetworkSettingsPanel } from "../components/multiplayer/P2pNetworkSettingsPanel";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import { formatBytes } from "../utils/formatters";

interface Props {
  instances: InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  roomState: P2pRoomStateDto_Serialize;
  activeAccountId: string | null;
  onLaunchedInstance: (instanceId: string) => void;
  onRequireAccount: () => void;
}

export function MultiplayerPage({
  instances,
  selectedInstanceId,
  roomState,
  activeAccountId,
  onLaunchedInstance,
  onRequireAccount,
}: Props) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const preferredHostInstanceId = useMemo(() => {
    const running = instances.find((i) => i.isRunning);
    if (running) return running.id;
    if (selectedInstanceId && instances.some((i) => i.id === selectedInstanceId)) {
      return selectedInstanceId;
    }
    return instances[0]?.id ?? "";
  }, [instances, selectedInstanceId]);

  // `null` = auto-follow preferred instance; `""` = explicit pure-port-forwarding ("不绑定版本");
  // `<id>` = explicit instance selection (with deleted-instance fallback).
  const [hostInstanceChoice, setHostInstanceChoice] = useState<string | null>(null);
  const effectiveHostInstanceId = useMemo(() => {
    if (hostInstanceChoice === null) return preferredHostInstanceId;
    if (hostInstanceChoice === "") return "";
    return instances.some((i) => i.id === hostInstanceChoice)
      ? hostInstanceChoice
      : preferredHostInstanceId;
  }, [hostInstanceChoice, preferredHostInstanceId, instances]);

  const [shareEnvironment, setShareEnvironment] = useState(true);
  const [joinCodeInput, setJoinCodeInput] = useState("");
  const [creatingRoom, setCreatingRoom] = useState(false);
  const [joiningRoom, setJoiningRoom] = useState(false);
  const [leavingRoom, setLeavingRoom] = useState(false);
  const [preparingRuntime, setPreparingRuntime] = useState(false);
  const [launchingGame, setLaunchingGame] = useState(false);
  const [copiedTag, setCopiedTag] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  const [manualPortDraft, setManualPortDraft] = useState("25565");
  const [savingManualPort, setSavingManualPort] = useState(false);

  const [guestLaunchChoice, setGuestLaunchChoice] = useState<string | null>(null);
  const effectiveGuestLaunchId = useMemo(() => {
    if (guestLaunchChoice && instances.some((i) => i.id === guestLaunchChoice)) {
      return guestLaunchChoice;
    }
    return preferredHostInstanceId;
  }, [guestLaunchChoice, instances, preferredHostInstanceId]);

  const [syncTargetMode, setSyncTargetMode] = useState<"new" | "existing">("new");
  const [syncExistingChoice, setSyncExistingChoice] = useState<string | null>(null);
  const effectiveSyncExistingId = useMemo(() => {
    if (syncExistingChoice && instances.some((i) => i.id === syncExistingChoice)) {
      return syncExistingChoice;
    }
    return preferredHostInstanceId;
  }, [syncExistingChoice, instances, preferredHostInstanceId]);

  const [trustUnverifiedJars, setTrustUnverifiedJars] = useState(false);
  const [syncingEnvironment, setSyncingEnvironment] = useState(false);

  const [showAdvancedPanel, setShowAdvancedPanel] = useState(false);
  const [probingNodes, setProbingNodes] = useState(false);
  const [probedNodes, setProbedNodes] = useState<P2pNodeEndpointDto_Serialize[] | null>(null);
  const [customNodesDraft, setCustomNodesDraft] = useState("");
  const [customPathDraft, setCustomPathDraft] = useState("");
  const [savingSettings, setSavingSettings] = useState(false);
  const [settingsSavedHint, setSettingsSavedHint] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const runtimeQuery = useQuery({
    queryKey: ["p2p-runtime-status"],
    queryFn: () => commands.getP2pRuntimeStatusCmd(),
  });
  const p2pSettingsQuery = useQuery({
    queryKey: ["p2p-settings"],
    queryFn: () => commands.getP2pSettingsCmd(),
    enabled: geekMode,
  });
  const nodesQuery = useQuery({
    queryKey: ["p2p-nodes-status"],
    queryFn: () => commands.getP2pNodesStatusCmd(false),
    enabled: geekMode && showAdvancedPanel,
  });

  useEffect(() => {
    if (p2pSettingsQuery.data) {
      setCustomNodesDraft(p2pSettingsQuery.data.customNodes.join("\n"));
      setCustomPathDraft(p2pSettingsQuery.data.customEasytierPath ?? "");
    }
  }, [p2pSettingsQuery.data]);

  const isHostRoom =
    roomState.role === "host" && roomState.phase !== "idle" && roomState.phase !== "error";
  const isGuestRoom =
    roomState.role === "guest" && roomState.phase !== "idle" && roomState.phase !== "error";
  const isIdle = !isHostRoom && !isGuestRoom;

  const previewTargetId =
    syncTargetMode === "existing" && effectiveSyncExistingId ? effectiveSyncExistingId : null;

  const syncPreviewQuery = useQuery({
    queryKey: [
      "p2p-sync-preview",
      roomState.roomCode,
      roomState.peerSupportsSync,
      previewTargetId,
    ],
    queryFn: () => commands.previewP2pEnvironmentSyncCmd(previewTargetId),
    enabled: isGuestRoom && roomState.peerSupportsSync,
    retry: 1,
  });

  const previewFingerprint = syncPreviewQuery.data?.fingerprintSha256 ?? null;
  useEffect(() => {
    setTrustUnverifiedJars(false);
  }, [previewFingerprint]);

  const activeP2pTask = useMemo(() => {
    for (const id of taskOrder) {
      const t = tasks[id];
      if (t && t.kind === "p2pSync" && (t.status === "running" || t.status === "canceling")) {
        return t;
      }
    }
    return null;
  }, [taskOrder, tasks]);

  const copyWithFeedback = async (tag: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedTag(tag);
      if (copyTimerRef.current !== null) window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = window.setTimeout(() => setCopiedTag(null), 2000);
    } catch {
      showError({
        code: "E_CLIPBOARD",
        title: "复制失败",
        message: "无法访问系统剪贴板，请手动选中复制。",
        suggestion: null,
        technicalDetail: null,
        recoverable: true,
      });
    }
  };

  const handlePasteCode = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text.trim()) setJoinCodeInput(text.trim());
    } catch {
      // Ignore if clipboard read blocked
    }
  };

  const handlePrepareRuntime = async () => {
    setPreparingRuntime(true);
    try {
      await commands.prepareP2pRuntimeCmd();
      await queryClient.invalidateQueries({ queryKey: ["p2p-runtime-status"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setPreparingRuntime(false);
    }
  };

  const handleCreateRoom = async () => {
    setCreatingRoom(true);
    try {
      await commands.createP2pHostRoomCmd({
        instanceId: effectiveHostInstanceId || null,
        shareEnvironment: Boolean(effectiveHostInstanceId) && shareEnvironment,
        hostDisplayName: null,
        manualPort: null,
      });
      await queryClient.invalidateQueries({ queryKey: ["p2p-runtime-status"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setCreatingRoom(false);
    }
  };

  const handleJoinRoom = async () => {
    const trimmed = joinCodeInput.trim();
    if (!trimmed) return;
    setJoiningRoom(true);
    try {
      await commands.joinP2pRoomCmd(trimmed);
      await queryClient.invalidateQueries({ queryKey: ["p2p-runtime-status"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setJoiningRoom(false);
    }
  };

  const handleLeaveRoom = async () => {
    setLeavingRoom(true);
    try {
      await commands.leaveP2pRoomCmd();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setLeavingRoom(false);
    }
  };

  const handleApplyManualPort = async (clear: boolean) => {
    setSavingManualPort(true);
    try {
      if (clear) {
        await commands.setP2pHostManualPortCmd(null);
      } else {
        const parsed = Number.parseInt(manualPortDraft.trim(), 10);
        if (!Number.isInteger(parsed) || parsed < 1 || parsed > 65535) {
          showError({
            code: "E_INVALID_PORT",
            title: "端口号无效",
            message: "请输入 1 到 65535 之间的有效本地端口号。",
            suggestion: "例如本地独立服务端常用 25565。",
            technicalDetail: null,
            recoverable: true,
          });
          return;
        }
        await commands.setP2pHostManualPortCmd(parsed);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSavingManualPort(false);
    }
  };

  const ensureAccountForLaunch = (instanceId: string): string | null => {
    const inst = instances.find((i) => i.id === instanceId);
    const effectiveAcc = inst?.boundAccountId ?? activeAccountId;
    if (!effectiveAcc) {
      onRequireAccount();
      showError({
        code: "E_NO_ACCOUNT",
        title: "请先添加账号",
        message: "当前没有可用账号，已跳转到账号页。",
        suggestion: "添加离线账号或登录正版账号后即可启动游戏进服。",
        technicalDetail: null,
        recoverable: true,
      });
      return null;
    }
    return effectiveAcc;
  };

  const handleLaunchIntoRoom = async (instanceId: string) => {
    if (!instanceId) return;
    const effectiveAcc = ensureAccountForLaunch(instanceId);
    if (!effectiveAcc) return;
    setLaunchingGame(true);
    try {
      await commands.launchInstanceIntoP2pRoomCmd(instanceId, effectiveAcc);
      await queryClient.invalidateQueries({ queryKey: ["instances"] });
      onLaunchedInstance(instanceId);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setLaunchingGame(false);
    }
  };

  const handleSyncAndMaybeLaunch = async (alsoLaunch: boolean) => {
    setSyncingEnvironment(true);
    try {
      const result = await commands.executeP2pEnvironmentSyncCmd({
        targetInstanceId: previewTargetId,
        newInstanceName: null,
        allowUnverifiedJars: trustUnverifiedJars,
        prepareGameRuntime: true,
      });
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["instances"] }),
        queryClient.invalidateQueries({ queryKey: ["p2p-sync-preview"] }),
        queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
      ]);
      if (alsoLaunch && roomState.guestLocalPort) {
        const effectiveAcc = ensureAccountForLaunch(result.instanceId);
        if (!effectiveAcc) return;
        await commands.launchInstanceIntoP2pRoomCmd(result.instanceId, effectiveAcc);
        await queryClient.invalidateQueries({ queryKey: ["instances"] });
        onLaunchedInstance(result.instanceId);
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSyncingEnvironment(false);
    }
  };

  const handleProbeNodes = async () => {
    setProbingNodes(true);
    try {
      setProbedNodes(await commands.getP2pNodesStatusCmd(true));
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setProbingNodes(false);
    }
  };

  const handleSaveNetworkSettings = async () => {
    setSavingSettings(true);
    setSettingsSavedHint(null);
    try {
      const urls = customNodesDraft
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);
      const saved = await commands.setP2pCustomNodesCmd(urls, customPathDraft.trim() || null);
      setCustomNodesDraft(saved.customNodes.join("\n"));
      setCustomPathDraft(saved.customEasytierPath ?? "");
      setProbedNodes(null);
      setSettingsSavedHint("已保存");
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["p2p-runtime-status"] }),
        queryClient.invalidateQueries({ queryKey: ["p2p-nodes-status"] }),
        queryClient.invalidateQueries({ queryKey: ["p2p-settings"] }),
      ]);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSavingSettings(false);
    }
  };

  const hostInstanceObj = roomState.hostInstanceId
    ? (instances.find((i) => i.id === roomState.hostInstanceId) ?? null)
    : null;
  const displayedNodes = probedNodes ?? nodesQuery.data ?? [];

  const taskPct = activeP2pTask
    ? activeP2pTask.totalBytes > 0
      ? Math.min(100, (activeP2pTask.completedBytes / activeP2pTask.totalBytes) * 100)
      : activeP2pTask.totalUnits > 0
        ? Math.min(100, (activeP2pTask.completedUnits / activeP2pTask.totalUnits) * 100)
        : 0
    : 0;

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold text-slate-100">联机</h2>
          <p className="mt-0.5 text-xs text-slate-400">
            免公网 IP、免管理员权限，兼容 HMCL 陶瓦 / PCL2 CE 房间口令
          </p>
        </div>

        {runtimeQuery.data && (
          <div className="flex items-center gap-2">
            {runtimeQuery.data.ready ? (
              <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-3 py-1 text-xs text-emerald-300">
                <CheckCircle2 className="h-3.5 w-3.5" />
                联机组件已就绪 ({runtimeQuery.data.version})
              </span>
            ) : (
              <button
                type="button"
                disabled={preparingRuntime}
                onClick={handlePrepareRuntime}
                className="inline-flex items-center gap-1.5 rounded-xl border border-amber-500/40 bg-amber-500/15 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-500/25 disabled:opacity-50"
              >
                {preparingRuntime ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Download className="h-3.5 w-3.5" />
                )}
                下载联机组件 ({formatBytes(runtimeQuery.data.expectedSizeBytes)})
              </button>
            )}
          </div>
        )}
      </div>

      {activeP2pTask && (
        <div className="rounded-2xl border border-cyan-500/35 bg-slate-900/90 p-4">
          <div className="flex items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold text-cyan-200">
              <Loader2 className="h-4 w-4 animate-spin text-cyan-400" />
              <span>{activeP2pTask.title}</span>
              <span className="font-normal text-slate-400">{activeP2pTask.message}</span>
            </div>
            <button
              type="button"
              onClick={() =>
                commands
                  .cancelTask(activeP2pTask.taskId)
                  .catch((e) => showError(normalizeCommandError(e)))
              }
              className="inline-flex items-center gap-1 rounded-lg border border-rose-500/40 bg-rose-500/15 px-2.5 py-1 text-xs text-rose-200 hover:bg-rose-500/25"
            >
              <Square className="h-3 w-3" /> 取消
            </button>
          </div>
          <div className="mt-2.5 h-2 w-full overflow-hidden rounded-full bg-slate-800">
            <div
              className="h-full bg-gradient-to-r from-emerald-500 to-cyan-400 transition-[width] duration-100"
              style={{ width: `${taskPct.toFixed(1)}%` }}
            />
          </div>
          <div className="mt-1.5 flex justify-between font-mono text-[11px] text-slate-400">
            <span>{taskPct.toFixed(1)}%</span>
            <span>
              {activeP2pTask.totalBytes > 0
                ? `${formatBytes(activeP2pTask.completedBytes)} / ${formatBytes(activeP2pTask.totalBytes)}`
                : ""}
              {activeP2pTask.speedBytesPerSec > 0
                ? ` · ${formatBytes(activeP2pTask.speedBytesPerSec)}/s`
                : ""}
            </span>
          </div>
        </div>
      )}

      {runtimeQuery.data && !runtimeQuery.data.ready && !activeP2pTask && isIdle && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-slate-800 bg-slate-900/70 px-4 py-3 text-xs text-slate-300">
          <span>
            首次点击「创建房间」或「加入房间」会自动下载联机组件；也可直接将{" "}
            <code className="font-mono text-emerald-300">
              {runtimeQuery.data.expectedArchiveName}
            </code>{" "}
            拖入窗口离线安装。
          </span>
        </div>
      )}

      {roomState.phase === "error" && roomState.errorMessage && (
        <div className="flex items-start gap-2.5 rounded-2xl border border-rose-500/40 bg-rose-500/10 p-4 text-xs text-rose-200">
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-rose-400" />
          <div>
            <div className="font-semibold">联机未成功</div>
            <div className="mt-0.5 text-rose-200/90">{roomState.errorMessage}</div>
          </div>
        </div>
      )}

      {isIdle && (
        <MultiplayerIdleCards
          instances={instances}
          hostInstanceId={effectiveHostInstanceId}
          onChangeHostInstanceId={(id) => setHostInstanceChoice(id)}
          shareEnvironment={shareEnvironment}
          onChangeShareEnvironment={setShareEnvironment}
          joinCodeInput={joinCodeInput}
          onChangeJoinCodeInput={setJoinCodeInput}
          onPasteCode={() => void handlePasteCode()}
          creatingRoom={creatingRoom}
          joiningRoom={joiningRoom}
          onCreateRoom={() => void handleCreateRoom()}
          onJoinRoom={() => void handleJoinRoom()}
        />
      )}

      {isHostRoom && (
        <HostRoomPanel
          roomState={roomState}
          hostInstanceObj={hostInstanceObj}
          copiedTag={copiedTag}
          onCopy={(tag, text) => void copyWithFeedback(tag, text)}
          leavingRoom={leavingRoom}
          onLeaveRoom={() => void handleLeaveRoom()}
          launchingGame={launchingGame}
          onLaunchIntoRoom={(id) => void handleLaunchIntoRoom(id)}
          manualPortDraft={manualPortDraft}
          onChangeManualPortDraft={setManualPortDraft}
          savingManualPort={savingManualPort}
          onApplyManualPort={(clear) => void handleApplyManualPort(clear)}
        />
      )}

      {isGuestRoom && (
        <GuestRoomPanel
          roomState={roomState}
          instances={instances}
          copiedTag={copiedTag}
          onCopy={(tag, text) => void copyWithFeedback(tag, text)}
          leavingRoom={leavingRoom}
          onLeaveRoom={() => void handleLeaveRoom()}
          syncPreviewQuery={syncPreviewQuery}
          syncTargetMode={syncTargetMode}
          onChangeSyncTargetMode={setSyncTargetMode}
          syncExistingInstanceId={effectiveSyncExistingId}
          onChangeSyncExistingInstanceId={(id) => setSyncExistingChoice(id)}
          trustUnverifiedJars={trustUnverifiedJars}
          onChangeTrustUnverifiedJars={setTrustUnverifiedJars}
          syncingEnvironment={syncingEnvironment}
          onSyncAndMaybeLaunch={(also) => void handleSyncAndMaybeLaunch(also)}
          guestLaunchInstanceId={effectiveGuestLaunchId}
          onChangeGuestLaunchInstanceId={(id) => setGuestLaunchChoice(id)}
          launchingGame={launchingGame}
          onLaunchIntoRoom={(id) => void handleLaunchIntoRoom(id)}
        />
      )}

      {geekMode && (
        <P2pNetworkSettingsPanel
          showAdvancedPanel={showAdvancedPanel}
          onToggleAdvancedPanel={() => setShowAdvancedPanel((v) => !v)}
          roomState={roomState}
          displayedNodes={displayedNodes}
          probingNodes={probingNodes}
          onProbeNodes={() => void handleProbeNodes()}
          customNodesDraft={customNodesDraft}
          onChangeCustomNodesDraft={setCustomNodesDraft}
          customPathDraft={customPathDraft}
          onChangeCustomPathDraft={setCustomPathDraft}
          savingSettings={savingSettings}
          onSaveNetworkSettings={() => void handleSaveNetworkSettings()}
          settingsSavedHint={settingsSavedHint}
        />
      )}
    </div>
  );
}
