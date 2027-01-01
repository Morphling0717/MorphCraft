import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type InstanceDto_Serialize,
  type P2pNodeEndpointDto_Serialize,
  type P2pRoomStateDto_Serialize,
} from "../../bindings";
import { useTaskStore } from "../../stores/taskStore";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import {
  loadRecentP2pRooms,
  type RecentP2pRoomEntry,
  parseScaffoldingRoomCode,
  recordRecentP2pRoom,
} from "./roomCodeClient";

interface UseMultiplayerControllerArgs {
  instances: InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  roomState: P2pRoomStateDto_Serialize;
  activeAccountId: string | null;
  onLaunchedInstance: (instanceId: string) => void;
  onRequireAccount: () => void;
}

export function useMultiplayerController({
  instances,
  selectedInstanceId,
  roomState,
  activeAccountId,
  onLaunchedInstance,
  onRequireAccount,
}: UseMultiplayerControllerArgs) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const tasks = useTaskStore((s) => s.tasks);
  const taskOrder = useTaskStore((s) => s.taskOrder);

  const preferredHostInstanceId = useMemo(() => {
    const running = instances.find((i) => i.isRunning);
    if (running) return running.id;
    if (
      selectedInstanceId &&
      instances.some((i) => i.id === selectedInstanceId)
    ) {
      return selectedInstanceId;
    }
    return instances[0]?.id ?? "";
  }, [instances, selectedInstanceId]);

  const [hostInstanceChoice, setHostInstanceChoice] = useState<string | null>(
    null,
  );
  const effectiveHostInstanceId = useMemo(() => {
    if (hostInstanceChoice === null) return preferredHostInstanceId;
    if (hostInstanceChoice === "") return "";
    return instances.some((i) => i.id === hostInstanceChoice)
      ? hostInstanceChoice
      : preferredHostInstanceId;
  }, [hostInstanceChoice, instances, preferredHostInstanceId]);

  const [shareEnvironment, setShareEnvironment] = useState(true);
  const [joinCodeInput, setJoinCodeInput] = useState("");
  const [selectedScannedCode, setSelectedScannedCode] = useState<string | null>(
    null,
  );
  const [recentRooms, setRecentRooms] = useState<RecentP2pRoomEntry[]>(() =>
    loadRecentP2pRooms(),
  );

  const [creatingRoom, setCreatingRoom] = useState(false);
  const [joiningRoom, setJoiningRoom] = useState(false);
  const [leavingRoom, setLeavingRoom] = useState(false);
  const [preparingRuntime, setPreparingRuntime] = useState(false);
  const [launchingGame, setLaunchingGame] = useState(false);
  const [copiedTag, setCopiedTag] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  const [manualPortDraft, setManualPortDraft] = useState("25565");
  const [savingManualPort, setSavingManualPort] = useState(false);

  const [guestLaunchChoice, setGuestLaunchChoice] = useState<string | null>(
    null,
  );
  const effectiveGuestLaunchId = useMemo(() => {
    if (
      guestLaunchChoice &&
      instances.some((i) => i.id === guestLaunchChoice)
    ) {
      return guestLaunchChoice;
    }
    return preferredHostInstanceId;
  }, [guestLaunchChoice, instances, preferredHostInstanceId]);

  const [syncTargetMode, setSyncTargetMode] = useState<"new" | "existing">(
    "new",
  );
  const [syncExistingChoice, setSyncExistingChoice] = useState<string | null>(
    null,
  );
  const effectiveSyncExistingId = useMemo(() => {
    if (
      syncExistingChoice &&
      instances.some((i) => i.id === syncExistingChoice)
    ) {
      return syncExistingChoice;
    }
    return preferredHostInstanceId;
  }, [instances, preferredHostInstanceId, syncExistingChoice]);

  const [trustUnverifiedJars, setTrustUnverifiedJars] = useState(false);
  const [syncingEnvironment, setSyncingEnvironment] = useState(false);

  const [showAdvancedPanel, setShowAdvancedPanel] = useState(false);
  const [probingNodes, setProbingNodes] = useState(false);
  const [probedNodes, setProbedNodes] = useState<
    P2pNodeEndpointDto_Serialize[] | null
  >(null);
  const [customNodesDraft, setCustomNodesDraft] = useState("");
  const [customPathDraft, setCustomPathDraft] = useState("");
  const [savingSettings, setSavingSettings] = useState(false);
  const [settingsSavedHint, setSettingsSavedHint] = useState<string | null>(
    null,
  );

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
    enabled: geekMode && showAdvancedPanel,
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
    roomState.role === "host" &&
    roomState.phase !== "idle" &&
    roomState.phase !== "error";
  const isGuestRoom =
    roomState.role === "guest" &&
    roomState.phase !== "idle" &&
    roomState.phase !== "error";
  const isIdle = !isHostRoom && !isGuestRoom;

  useEffect(() => {
    if (isGuestRoom && roomState.roomCode) {
      setRecentRooms(
        recordRecentP2pRoom(
          roomState.roomCode,
          roomState.hostName ? `${roomState.hostName} 的房间` : "好友房间",
        ),
      );
    }
  }, [isGuestRoom, roomState.hostName, roomState.roomCode]);

  const previewTargetId =
    syncTargetMode === "existing" && effectiveSyncExistingId
      ? effectiveSyncExistingId
      : null;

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
      if (
        t &&
        t.kind === "p2pSync" &&
        (t.status === "running" || t.status === "canceling")
      ) {
        return t;
      }
    }
    return null;
  }, [taskOrder, tasks]);

  const copyWithFeedback = async (tag: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedTag(tag);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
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
      const sniff = await commands.sniffClipboardP2pRoomCodeCmd();
      if (sniff.roomCode) {
        setJoinCodeInput(sniff.roomCode);
        return;
      }
      const text = await navigator.clipboard.readText();
      if (text.trim()) {
        const parsed = parseScaffoldingRoomCode(text);
        setJoinCodeInput(parsed.ok ? parsed.canonical : text.trim());
      }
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
        shareEnvironment:
          Boolean(effectiveHostInstanceId) && shareEnvironment,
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

  const handleJoinRoomCode = async (rawCode: string) => {
    const trimmed = rawCode.trim();
    if (!trimmed) return;
    setJoiningRoom(true);
    try {
      await commands.joinP2pRoomCmd(trimmed);
      setRecentRooms(recordRecentP2pRoom(trimmed, "好友房间"));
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
        await commands.launchInstanceIntoP2pRoomCmd(
          result.instanceId,
          effectiveAcc,
        );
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
      const saved = await commands.setP2pCustomNodesCmd(
        urls,
        customPathDraft.trim() || null,
      );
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

  const canDirectLaunchId = isHostRoom
    ? hostInstanceObj && !hostInstanceObj.isRunning
      ? hostInstanceObj.id
      : null
    : isGuestRoom && roomState.guestLocalPort
      ? roomState.peerSupportsSync
        ? syncPreviewQuery.data?.alreadySynced
          ? (syncPreviewQuery.data.matchedLocalInstanceId ?? null)
          : null
        : effectiveGuestLaunchId || null
      : null;

  return {
    geekMode,
    showError,
    runtimeData: runtimeQuery.data ?? null,
    isHostRoom,
    isGuestRoom,
    isIdle,
    activeP2pTask,
    effectiveHostInstanceId,
    setHostInstanceChoice,
    shareEnvironment,
    setShareEnvironment,
    joinCodeInput,
    setJoinCodeInput,
    selectedScannedCode,
    setSelectedScannedCode,
    recentRooms,
    setRecentRooms,
    creatingRoom,
    joiningRoom,
    leavingRoom,
    preparingRuntime,
    launchingGame,
    copiedTag,
    copyWithFeedback,
    handlePasteCode,
    handlePrepareRuntime,
    handleCreateRoom,
    handleJoinRoomCode,
    handleLeaveRoom,
    manualPortDraft,
    setManualPortDraft,
    savingManualPort,
    handleApplyManualPort,
    effectiveGuestLaunchId,
    setGuestLaunchChoice,
    syncPreviewQuery,
    syncTargetMode,
    setSyncTargetMode,
    effectiveSyncExistingId,
    setSyncExistingChoice,
    trustUnverifiedJars,
    setTrustUnverifiedJars,
    syncingEnvironment,
    handleSyncAndMaybeLaunch,
    handleLaunchIntoRoom,
    hostInstanceObj,
    canDirectLaunchId,
    showAdvancedPanel,
    setShowAdvancedPanel,
    displayedNodes,
    probingNodes,
    handleProbeNodes,
    customNodesDraft,
    setCustomNodesDraft,
    customPathDraft,
    setCustomPathDraft,
    savingSettings,
    handleSaveNetworkSettings,
    settingsSavedHint,
  };
}
