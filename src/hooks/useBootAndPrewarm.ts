import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type BootSnapshotDto_Serialize,
  type Tier2PrewarmBundleDto_Serialize,
} from "../bindings";
import { useCampStore } from "../stores/campStore";

interface UseBootAndPrewarmParams {
  selectedInstanceId: string | null;
  onInitialInstance: (instanceId: string) => void;
}

export function useBootAndPrewarm({
  selectedInstanceId,
  onInitialInstance,
}: UseBootAndPrewarmParams): boolean {
  const queryClient = useQueryClient();
  const introPlaying = useCampStore((s) => s.introPlaying);
  const hoveredStation = useCampStore((s) => s.hoveredStation);

  const [bootHydrated, setBootHydrated] = useState(false);
  const introNotifiedRef = useRef(false);
  const onInitialRef = useRef(onInitialInstance);
  onInitialRef.current = onInitialInstance;

  // 1. Single-IPC cold-boot snapshot hydration (replaces 12 discrete startup IPCs & null->id waterfalls)
  useEffect(() => {
    let active = true;
    const applyBootSnapshot = (snap: BootSnapshotDto_Serialize) => {
      const now = Date.now();
      queryClient.setQueryData(["system-diagnostics"], snap.diagnostics, {
        updatedAt: now,
      });
      queryClient.setQueryData(["instances"], snap.instances, {
        updatedAt: now,
      });
      queryClient.setQueryData(["accounts"], snap.accounts, {
        updatedAt: now,
      });
      queryClient.setQueryData(["yggdrasil-servers"], snap.yggdrasilServers, {
        updatedAt: now,
      });
      queryClient.setQueryData(
        ["input-guard-status", null],
        snap.inputGuardGlobal,
        { updatedAt: now },
      );
      queryClient.setQueryData(
        ["visual-bootstrap-status"],
        snap.visualBootstrap,
        { updatedAt: now },
      );
      queryClient.setQueryData(["system-memory"], snap.systemMemory, {
        updatedAt: now,
      });

      queryClient.setQueryData(
        ["mc-native-textures", snap.activeInstanceId],
        snap.activeTextures,
        { updatedAt: now },
      );
      if (snap.activeInstanceId !== null) {
        queryClient.setQueryData(
          ["mc-native-textures", null],
          snap.activeTextures,
          { updatedAt: now },
        );
      }

      const activeAcc =
        snap.accounts.find((a) => a.isDefault) ?? snap.accounts[0] ?? null;
      queryClient.setQueryData(
        ["account-skin-avatar", activeAcc?.id ?? null],
        snap.activeSkinAvatar,
        { updatedAt: now },
      );
      if (snap.activeSkinAvatar.accountId === "default-steve") {
        queryClient.setQueryData(
          ["account-skin-avatar", null],
          snap.activeSkinAvatar,
          { updatedAt: now },
        );
      }

      if (snap.activeInstanceId) {
        onInitialRef.current(snap.activeInstanceId);
      }
    };

    commands
      .getBootSnapshotCmd()
      .then((snap) => {
        if (!active) return;
        applyBootSnapshot(snap);
      })
      .catch(() => {})
      .finally(() => {
        if (active) setBootHydrated(true);
      });

    return () => {
      active = false;
    };
  }, [queryClient]);

  // 2. Notify backend once the 0..1.6s 3D opening choreography lands so staggered Tier 2/3 prewarm begins
  useEffect(() => {
    if (!introPlaying && !introNotifiedRef.current) {
      introNotifiedRef.current = true;
      void commands.notifyIntroCompletedCmd().catch(() => {});
    }
  }, [introPlaying]);

  // 3. Hydrate Tier 2 local prewarm bundle + event-driven instance/save updates (eliminates 3s/6s polling)
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    const applyTier2Bundle = (bundle: Tier2PrewarmBundleDto_Serialize) => {
      const now = Date.now();
      if (bundle.javaRuntimes.length > 0 && !queryClient.getQueryData(["java-runtimes"])) {
        queryClient.setQueryData(["java-runtimes"], bundle.javaRuntimes, {
          updatedAt: now,
        });
      }
      queryClient.setQueryData(["system-memory"], bundle.systemMemory, {
        updatedAt: now,
      });
      if (bundle.casStats && !queryClient.getQueryData(["cas-storage-stats"])) {
        queryClient.setQueryData(["cas-storage-stats"], bundle.casStats, {
          updatedAt: now,
        });
      }
      if (bundle.visualMedia.length > 0) {
        queryClient.setQueryData(
          ["instances-visual-media"],
          bundle.visualMedia,
          { updatedAt: now },
        );
      }
      if (bundle.skinAvatars.length > 0) {
        queryClient.setQueryData(
          ["account-skin-avatars"],
          bundle.skinAvatars,
          { updatedAt: now },
        );
        for (const skin of bundle.skinAvatars) {
          if (!queryClient.getQueryData(["account-skin-avatar", skin.accountId])) {
            queryClient.setQueryData(
              ["account-skin-avatar", skin.accountId],
              skin,
              { updatedAt: now },
            );
          }
        }
      }

      const iid = bundle.activeInstanceId;
      if (iid) {
        if (
          bundle.activeContent &&
          !queryClient.getQueryData(["instance-content", iid])
        ) {
          queryClient.setQueryData(
            ["instance-content", iid],
            bundle.activeContent,
            { updatedAt: now },
          );
        }
        if (
          bundle.activeSaves &&
          !queryClient.getQueryData(["instance-saves", iid])
        ) {
          queryClient.setQueryData(
            ["instance-saves", iid],
            bundle.activeSaves,
            { updatedAt: now },
          );
        }
        if (
          bundle.activeSnapshots &&
          !queryClient.getQueryData(["instance-snapshots", iid])
        ) {
          queryClient.setQueryData(
            ["instance-snapshots", iid],
            bundle.activeSnapshots,
            { updatedAt: now },
          );
        }
        if (
          bundle.activeComponents &&
          !queryClient.getQueryData(["instance-components", iid])
        ) {
          queryClient.setQueryData(
            ["instance-components", iid],
            bundle.activeComponents,
            { updatedAt: now },
          );
        }
        if (
          bundle.activeInputGuard &&
          !queryClient.getQueryData(["input-guard-status", iid])
        ) {
          queryClient.setQueryData(
            ["input-guard-status", iid],
            bundle.activeInputGuard,
            { updatedAt: now },
          );
        }
      }
    };

    void commands
      .peekTier2PrewarmBundleCmd()
      .then((bundle) => {
        if (active && bundle) applyTier2Bundle(bundle);
      })
      .catch(() => {});

    void Promise.all([
      listen<Tier2PrewarmBundleDto_Serialize>(
        "morphcraft://tier2-prewarm-ready",
        (ev) => {
          if (active && ev.payload) applyTier2Bundle(ev.payload);
        },
      ),
      listen<string>("morphcraft://instances-changed", () => {
        if (!active) return;
        void queryClient.invalidateQueries({ queryKey: ["instances"] });
        void queryClient.invalidateQueries({
          queryKey: ["instances-visual-media"],
        });
      }),
      listen<string>("morphcraft://instance-saves-updated", (ev) => {
        if (!active) return;
        if (ev.payload) {
          void queryClient.invalidateQueries({
            queryKey: ["instance-saves", ev.payload],
          });
        } else {
          void queryClient.invalidateQueries({ queryKey: ["instance-saves"] });
        }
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
  }, [queryClient]);

  // 4. Tier 1 80ms hover-intent boost on 3D Basecamp stations
  useEffect(() => {
    if (introPlaying || !hoveredStation) return;
    const timer = window.setTimeout(() => {
      void commands
        .warmStationIntentCmd(hoveredStation, selectedInstanceId)
        .catch(() => {});
    }, 80);
    return () => window.clearTimeout(timer);
  }, [hoveredStation, introPlaying, selectedInstanceId]);

  // 5. Silently warm launch readiness (Java stamp + expiring token refresh) when user switches active cartridge
  useEffect(() => {
    if (introPlaying || !selectedInstanceId) return;
    const timer = window.setTimeout(() => {
      void commands
        .warmStationIntentCmd("launch", selectedInstanceId)
        .catch(() => {});
    }, 350);
    return () => window.clearTimeout(timer);
  }, [introPlaying, selectedInstanceId]);

  return bootHydrated;
}
