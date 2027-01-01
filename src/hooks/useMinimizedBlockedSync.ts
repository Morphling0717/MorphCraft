import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type BlockedDownloadSessionDto_Serialize,
} from "../bindings";

export function useMinimizedBlockedSync(
  blockedSessionId: string | null,
  blockedSessionMinimized: boolean,
): BlockedDownloadSessionDto_Serialize | null | undefined {
  const queryClient = useQueryClient();
  const prevCompletedRef = useRef(0);

  const query = useQuery({
    queryKey: ["blocked-session", blockedSessionId],
    queryFn: () => commands.getBlockedDownloadsStateCmd(blockedSessionId!),
    enabled: Boolean(blockedSessionId) && blockedSessionMinimized,
  });

  useEffect(() => {
    if (!blockedSessionId || !blockedSessionMinimized) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen<BlockedDownloadSessionDto_Serialize>(
      "morphcraft://blocked-session-updated",
      (ev) => {
        if (!active || ev.payload.sessionId !== blockedSessionId) return;
        queryClient.setQueryData(
          ["blocked-session", blockedSessionId],
          ev.payload,
        );
      },
    ).then((fn) => {
      if (!active) fn();
      else unlisten = fn;
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [blockedSessionId, blockedSessionMinimized, queryClient]);

  useEffect(() => {
    prevCompletedRef.current = 0;
  }, [blockedSessionId]);

  useEffect(() => {
    const data = query.data;
    if (!blockedSessionMinimized || !data) return;
    if (data.completedCount > prevCompletedRef.current || data.allCaptured) {
      if (
        data.completedCount === prevCompletedRef.current &&
        prevCompletedRef.current > 0
      ) {
        return;
      }
      prevCompletedRef.current = Math.max(
        data.completedCount,
        data.allCaptured ? 1 : 0,
      );
      void queryClient.invalidateQueries({ queryKey: ["instances"] });
      void queryClient.invalidateQueries({
        queryKey: ["instances-visual-media"],
      });
      void queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
      void queryClient.invalidateQueries({ queryKey: ["modplatform-search"] });
      if (data.instanceId) {
        void queryClient.invalidateQueries({
          queryKey: ["instance-content", data.instanceId],
        });
      }
    }
  }, [blockedSessionMinimized, query.data, queryClient]);

  return query.data;
}
