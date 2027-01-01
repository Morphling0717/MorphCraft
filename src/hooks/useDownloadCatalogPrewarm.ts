import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type InstanceDto_Serialize,
  type PlatformSearchResultDto_Serialize,
  type PlatformSource,
  type ResourceKind,
} from "../bindings";
import {
  buildCatalogSearchQueryKey,
  buildCatalogSearchReq,
  CATALOG_SEARCH_GC_MS,
  CATALOG_SEARCH_STALE_MS,
  primeCatalogPageIcons,
} from "../components/download-stage/useCatalogSearchQuery";
import { primeRemoteIconInMemory } from "../components/RemoteIcon";
import { useCampStore } from "../stores/campStore";

interface CatalogEnrichedEventPayload {
  platform: PlatformSource;
  zhSummaries: Record<string, string>;
}

interface CatalogIconsWarmedEventPayload {
  mediaKeysByUrl: Record<string, string>;
}

const PREWARM_TABS: ReadonlyArray<{
  platform: PlatformSource;
  kind: ResourceKind;
  delayMs: number;
}> = [
  { platform: "modrinth", kind: "mod", delayMs: 0 },
  { platform: "modrinth", kind: "modpack", delayMs: 220 },
  { platform: "modrinth", kind: "resourcePack", delayMs: 440 },
  { platform: "modrinth", kind: "shaderPack", delayMs: 660 },
  { platform: "curseForge", kind: "mod", delayMs: 920 },
  { platform: "curseForge", kind: "modpack", delayMs: 1180 },
  { platform: "curseForge", kind: "resourcePack", delayMs: 1420 },
  { platform: "curseForge", kind: "shaderPack", delayMs: 1660 },
];

export function useDownloadCatalogPrewarm(params: {
  enabled: boolean;
  selectedInstance: InstanceDto_Serialize | null;
}) {
  const { enabled, selectedInstance } = params;
  const queryClient = useQueryClient();
  const introPlaying = useCampStore((s) => s.introPlaying);
  const hoveredStation = useCampStore((s) => s.hoveredStation);
  const warmedSignaturesRef = useRef<Set<string>>(new Set());

  // Live-patch async Chinese summaries & newly sealed local SSD icon keys into React Query cache
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    void listen<CatalogEnrichedEventPayload>(
      "morphcraft://catalog-enriched",
      (ev) => {
        if (!active) return;
        const { platform, zhSummaries } = ev.payload;
        if (!zhSummaries || Object.keys(zhSummaries).length === 0) return;

        queryClient.setQueriesData<PlatformSearchResultDto_Serialize>(
          { queryKey: ["modplatform-search", platform] },
          (old) => {
            if (!old) return old;
            let touched = false;
            const nextItems = old.items.map((it) => {
              const zh = zhSummaries[it.projectId];
              if (zh && !it.zhSummary) {
                touched = true;
                return { ...it, zhSummary: zh };
              }
              return it;
            });
            return touched ? { ...old, items: nextItems } : old;
          },
        );
      },
    ).then((fn) => {
      if (!active) fn();
      else unlisteners.push(fn);
    });

    void listen<CatalogIconsWarmedEventPayload>(
      "morphcraft://catalog-icons-warmed",
      (ev) => {
        if (!active) return;
        const map = ev.payload.mediaKeysByUrl;
        if (!map) return;
        for (const [rawUrl, mediaKey] of Object.entries(map)) {
          primeRemoteIconInMemory(rawUrl, mediaKey);
        }

        queryClient.setQueriesData<PlatformSearchResultDto_Serialize>(
          { queryKey: ["modplatform-search"] },
          (old) => {
            if (!old) return old;
            let touched = false;
            const nextItems = old.items.map((it) => {
              const key = it.iconUrl ? map[it.iconUrl] : undefined;
              if (key && it.cachedIconMediaKey !== key) {
                touched = true;
                return { ...it, cachedIconMediaKey: key };
              }
              return it;
            });
            return touched ? { ...old, items: nextItems } : old;
          },
        );
      },
    ).then((fn) => {
      if (!active) fn();
      else unlisteners.push(fn);
    });

    return () => {
      active = false;
      for (const fn of unlisteners) fn();
    };
  }, [queryClient]);

  // Silent post-intro & instance-switch pre-warm of all 8 default Download tabs + icons + top project inspection
  useEffect(() => {
    if (!enabled || introPlaying) return;
    const instSig = selectedInstance
      ? `${selectedInstance.id}:${selectedInstance.mcVersion}:${selectedInstance.primaryLoader}`
      : "no-instance";
    if (warmedSignaturesRef.current.has(instSig)) return;

    const warmTopInspection = (
      first: PlatformSearchResultDto_Serialize["items"][number] | undefined,
      kind: ResourceKind,
    ) => {
      if (!first || !selectedInstance || kind === "modpack") return;
      void queryClient.prefetchQuery({
        queryKey: [
          "project-inspection",
          selectedInstance.id,
          first.platform,
          kind,
          first.projectId,
        ],
        queryFn: () =>
          commands.inspectProjectForInstanceCmd(
            selectedInstance.id,
            first.platform,
            kind,
            first.projectId,
            selectedInstance.mcVersion,
            kind === "mod" && selectedInstance.primaryLoader !== "vanilla"
              ? selectedInstance.primaryLoader
              : null,
          ),
        staleTime: 120_000,
      });
    };

    const timers: number[] = [];
    const rootTimer = window.setTimeout(() => {
      warmedSignaturesRef.current.add(instSig);

      for (const entry of PREWARM_TABS) {
        const t = window.setTimeout(() => {
          const searchParams = {
            platform: entry.platform,
            kind: entry.kind,
            query: "",
            sort: "relevance" as const,
            page: 0,
            filterByInstance: true,
            targetInstance: selectedInstance,
          };
          const qKey = buildCatalogSearchQueryKey(searchParams);
          if (queryClient.getQueryData(qKey)) return;
          const req = buildCatalogSearchReq(searchParams);

          void (async () => {
            try {
              const cached = await commands.peekCachedModplatformSearchCmd(req);
              if (cached && !queryClient.getQueryData(qKey)) {
                primeCatalogPageIcons(cached.result);
                queryClient.setQueryData(qKey, cached.result);
                if (cached.ageMs <= 180_000) {
                  if (entry.kind === "mod") {
                    warmTopInspection(cached.result.items[0], entry.kind);
                  }
                  return;
                }
              }

              const fresh = await commands.searchModplatformCmd(req);
              primeCatalogPageIcons(fresh);
              queryClient.setQueryData(qKey, fresh);
              if (entry.kind === "mod") {
                warmTopInspection(fresh.items[0], entry.kind);
              }
            } catch {
              // Silent background pre-warm: never interrupt user with errors
            }
          })();
        }, entry.delayMs);
        timers.push(t);
      }
    }, 250);
    timers.push(rootTimer);

    return () => {
      for (const id of timers) window.clearTimeout(id);
    };
  }, [enabled, introPlaying, queryClient, selectedInstance]);

  // Hover-intent boost: if user hovers over 3D Enchanting Table before 600ms timer fires, warm Mod tab immediately!
  useEffect(() => {
    if (!enabled || hoveredStation !== "enchanting") return;
    const searchParams = {
      platform: "modrinth" as const,
      kind: "mod" as const,
      query: "",
      sort: "relevance" as const,
      page: 0,
      filterByInstance: true,
      targetInstance: selectedInstance,
    };
    const qKey = buildCatalogSearchQueryKey(searchParams);
    if (queryClient.getQueryData(qKey)) return;
    const req = buildCatalogSearchReq(searchParams);

    void queryClient
      .prefetchQuery({
        queryKey: qKey,
        queryFn: async () => {
          const res = await commands.searchModplatformCmd(req);
          primeCatalogPageIcons(res);
          return res;
        },
        staleTime: CATALOG_SEARCH_STALE_MS,
        gcTime: CATALOG_SEARCH_GC_MS,
      })
      .catch(() => {});
  }, [enabled, hoveredStation, queryClient, selectedInstance]);
}
