import { useEffect, useState } from "react";
import { Channel } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type CrashDiagnosisReport_Serialize,
  type InstanceDto_Serialize,
  type McBlockTextureDto,
  type P2pRoomStateDto_Serialize,
  type PendingCliActionDto,
  type TaskBusFrame_Serialize,
  type UiErrorPayload_Serialize,
} from "../bindings";
import type { ModpackDeployModalInit } from "../components/ModpackDeployModal";
import { useCampStore } from "../stores/campStore";
import { useTaskStore } from "../stores/taskStore";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import { createSubscriptionId } from "../utils/formatters";
import { useDownloadCatalogPrewarm } from "./useDownloadCatalogPrewarm";

export type NavTab = "launchpad" | "marketplace" | "multiplayer" | "accounts" | "settings";

const INITIAL_P2P_ROOM_STATE: P2pRoomStateDto_Serialize = {
  phase: "idle",
  role: "none",
  roomCode: null,
  hostName: null,
  hostInstanceId: null,
  hostInstanceName: null,
  syncEnabled: false,
  peerSupportsSync: false,
  hostLanPort: null,
  hostLanMotd: null,
  hostManualPort: null,
  guestLocalPort: null,
  guestLocalAddress: null,
  localVirtualIpv4: null,
  localNatType: null,
  connectionKind: "unknown",
  hostRttMs: null,
  players: [],
  errorMessage: null,
  updatedAtMs: 0,
};

let pendingCliActionPromise: Promise<PendingCliActionDto | null> | null = null;
let pendingCliActionConsumed = false;

interface Params {
  geekMode: boolean;
  stageVisualsReady: boolean;
  selectedInstance: InstanceDto_Serialize | null;
  texturesSourceLabel?: string;
  blockTextures?: readonly McBlockTextureDto[];
  fallbackItemTextures?: readonly McBlockTextureDto[];
  onSelectInstance: (instanceId: string) => void;
  onNavigate: (tab: NavTab) => void;
  onOpenModpackModal: (init: ModpackDeployModalInit) => void;
}

export function useAppSubscriptions({
  geekMode,
  stageVisualsReady,
  selectedInstance,
  texturesSourceLabel,
  blockTextures,
  fallbackItemTextures,
  onSelectInstance,
  onNavigate,
  onOpenModpackModal,
}: Params): P2pRoomStateDto_Serialize {
  const queryClient = useQueryClient();
  const setFallbackItemIcons = useCampStore((s) => s.setFallbackItemIcons);
  const setBlockTextures = useCampStore((s) => s.setBlockTextures);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);
  const showError = useUiStore((s) => s.showError);
  const applyFrame = useTaskStore((s) => s.applyFrame);

  useDownloadCatalogPrewarm({
    enabled: stageVisualsReady,
    selectedInstance,
  });

  const [p2pRoomState, setP2pRoomState] =
    useState<P2pRoomStateDto_Serialize>(INITIAL_P2P_ROOM_STATE);

  // Sync official Mojang item & block textures into store for 0ms native icon rendering
  useEffect(() => {
    if (fallbackItemTextures && fallbackItemTextures.length > 0) {
      setFallbackItemIcons(fallbackItemTextures);
    }
  }, [fallbackItemTextures, setFallbackItemIcons]);

  useEffect(() => {
    if (blockTextures && blockTextures.length > 0) {
      setBlockTextures(blockTextures, texturesSourceLabel);
    }
  }, [blockTextures, setBlockTextures, texturesSourceLabel]);

  // Listen for background official_items_v6.dat seal completion on upgrade/cold boot
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen("morphcraft://visual-assets-updated", () => {
      if (!active) return;
      void queryClient.invalidateQueries({ queryKey: ["mc-native-textures"] });
    }).then((fn) => {
      if (!active) fn();
      else unlisten = fn;
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [queryClient]);

  // Listen for silent startup/background icon pre-warm completions and refresh open UI seamlessly
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen<string>("morphcraft://instance-icons-updated", (ev) => {
      if (!active) return;
      void queryClient.invalidateQueries({
        queryKey: ["instance-content", ev.payload],
      });
      void queryClient.invalidateQueries({
        queryKey: ["instances-visual-media"],
      });
    }).then((fn) => {
      if (!active) fn();
      else unlisten = fn;
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [queryClient]);

  // Global P2P room state stream keyed by unique subscriptionId
  useEffect(() => {
    let active = true;
    const subscriptionId = createSubscriptionId();
    const channel = new Channel<P2pRoomStateDto_Serialize>();
    channel.onmessage = (snapshot) => {
      if (active) setP2pRoomState(snapshot);
    };
    commands.subscribeP2pRoomStateCmd(subscriptionId, channel).catch(() => {});
    return () => {
      active = false;
      void commands.unsubscribeP2pRoomStateCmd(subscriptionId).catch(() => {});
    };
  }, []);

  // Global real-time crash diagnosis report subscription keyed by unique subscriptionId
  useEffect(() => {
    let active = true;
    const subscriptionId = createSubscriptionId();
    const channel = new Channel<CrashDiagnosisReport_Serialize>();
    channel.onmessage = (report) => {
      if (!active) return;
      setActiveCrashReport(report);
      void queryClient.invalidateQueries({ queryKey: ["instances"] });
    };
    commands.subscribeCrashReportsCmd(subscriptionId, channel).catch((err) => {
      if (active) showError(normalizeCommandError(err));
    });
    return () => {
      active = false;
      void commands.unsubscribeCrashReportsCmd(subscriptionId).catch(() => {});
    };
  }, [setActiveCrashReport, showError, queryClient]);

  // Consume startup & single-instance forwarded CLI actions (`--show`, `--import`, headless launch errors)
  useEffect(() => {
    let active = true;
    const applyCliAction = (action: PendingCliActionDto | null) => {
      if (!active || !action) return;
      if (action.kind === "show_instance") {
        onSelectInstance(action.value);
        onNavigate("launchpad");
      } else if (action.kind === "import_modpack") {
        onOpenModpackModal({ kind: "installLocal", archivePath: action.value });
      } else if (action.kind === "launch_error") {
        showError({
          code: "E_CLI_LAUNCH",
          title: "命令行启动失败",
          message: action.value,
          suggestion: "请检查该版本的运行状态与账号登录情况后重试。",
          technicalDetail: null,
          recoverable: true,
        });
      }
    };

    if (!pendingCliActionPromise) {
      pendingCliActionPromise = commands.takePendingCliActionCmd().catch(() => null);
    }
    void pendingCliActionPromise.then((action) => {
      if (!active || pendingCliActionConsumed || !action) return;
      pendingCliActionConsumed = true;
      applyCliAction(action);
    });

    const unlisteners: (() => void)[] = [];
    void Promise.all([
      listen<PendingCliActionDto>("morphcraft://cli-action", (ev) => {
        // Drain backend slot so a subsequent frontend refresh never replays a handled live event
        void commands.takePendingCliActionCmd().catch(() => {});
        applyCliAction(ev.payload);
      }),
      listen<UiErrorPayload_Serialize>("morphcraft://cli-launch-error", (ev) => {
        void commands.takePendingCliActionCmd().catch(() => {});
        if (active) showError(ev.payload);
      }),
    ]).then((list) => {
      if (!active) {
        for (const u of list) u();
      } else {
        unlisteners.push(...list);
      }
    });
    return () => {
      active = false;
      for (const u of unlisteners) u();
    };
  }, [showError, onSelectInstance, onNavigate, onOpenModpackModal]);

  // 20Hz strongly-typed TaskBus subscription keyed by unique subscriptionId
  useEffect(() => {
    let active = true;
    const subscriptionId = createSubscriptionId();
    const channel = new Channel<TaskBusFrame_Serialize>();
    channel.onmessage = (frame) => {
      if (!active) return;
      applyFrame(frame);
      if (
        frame.kind === "deltaBatch" &&
        frame.updated.some(
          (t) => t.status === "completed" || t.status === "failed" || t.status === "canceled",
        )
      ) {
        void queryClient.invalidateQueries({ queryKey: ["instances"] });
        if (frame.updated.some((t) => t.status === "completed")) {
          void queryClient.invalidateQueries({ queryKey: ["mc-native-textures"] });
          void queryClient.invalidateQueries({ queryKey: ["account-skin-avatar"] });
          void queryClient.invalidateQueries({ queryKey: ["instances-visual-media"] });
        }
      }
    };

    commands.subscribeTaskBus(geekMode, subscriptionId, channel).catch((err) => {
      if (active) showError(normalizeCommandError(err));
    });
    return () => {
      active = false;
      void commands.unsubscribeTaskBus(subscriptionId).catch(() => {});
    };
  }, [geekMode, applyFrame, showError, queryClient]);

  return p2pRoomState;
}
