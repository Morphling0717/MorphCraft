import { useEffect, useMemo } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type InstanceDto_Serialize,
  type PlatformSearchReq,
  type PlatformSearchResultDto_Serialize,
  type PlatformSource,
  type ResourceKind,
  type SearchSortOrder,
} from "../../bindings";
import { primeRemoteIconInMemory } from "../RemoteIcon";

export const CATALOG_PAGE_SIZE = 20;
export const CATALOG_SEARCH_STALE_MS = 5 * 60_000;
export const CATALOG_SEARCH_GC_MS = 30 * 60_000;

export function buildCatalogSearchReq(params: {
  platform: PlatformSource;
  kind: ResourceKind;
  query: string;
  sort: SearchSortOrder;
  page: number;
  filterByInstance: boolean;
  targetInstance: InstanceDto_Serialize | null;
}): PlatformSearchReq {
  const {
    platform,
    kind,
    query,
    sort,
    page,
    filterByInstance,
    targetInstance,
  } = params;
  return {
    platform,
    kind,
    query,
    mcVersion:
      kind === "modpack" || !filterByInstance
        ? null
        : (targetInstance?.mcVersion ?? null),
    loader:
      kind === "mod" &&
      filterByInstance &&
      targetInstance &&
      targetInstance.primaryLoader !== "vanilla"
        ? targetInstance.primaryLoader
        : null,
    sort,
    offset: page * CATALOG_PAGE_SIZE,
    limit: CATALOG_PAGE_SIZE,
    targetInstanceId: kind === "modpack" ? null : (targetInstance?.id ?? null),
  };
}

export function buildCatalogSearchQueryKey(params: {
  platform: PlatformSource;
  kind: ResourceKind;
  query: string;
  sort: SearchSortOrder;
  page: number;
  filterByInstance: boolean;
  targetInstance: InstanceDto_Serialize | null;
}) {
  return [
    "modplatform-search",
    params.platform,
    params.kind,
    params.query,
    params.sort,
    params.page,
    params.kind === "modpack" || !params.filterByInstance
      ? null
      : (params.targetInstance?.id ?? null),
  ] as const;
}

export function primeCatalogPageIcons(
  result: PlatformSearchResultDto_Serialize | null | undefined,
) {
  if (!result) return;
  for (const item of result.items) {
    primeRemoteIconInMemory(item.iconUrl, item.cachedIconMediaKey);
  }
}

export function useCatalogSearchQuery(params: {
  platform: PlatformSource;
  kind: ResourceKind;
  submittedQuery: string;
  sort: SearchSortOrder;
  page: number;
  filterByInstance: boolean;
  targetInstance: InstanceDto_Serialize | null;
}) {
  const queryClient = useQueryClient();
  const {
    platform,
    kind,
    submittedQuery,
    sort,
    page,
    filterByInstance,
    targetInstance,
  } = params;

  const req = useMemo(
    () =>
      buildCatalogSearchReq({
        platform,
        kind,
        query: submittedQuery,
        sort,
        page,
        filterByInstance,
        targetInstance,
      }),
    [
      filterByInstance,
      kind,
      page,
      platform,
      sort,
      submittedQuery,
      targetInstance,
    ],
  );

  const queryKey = useMemo(
    () =>
      buildCatalogSearchQueryKey({
        platform,
        kind,
        query: submittedQuery,
        sort,
        page,
        filterByInstance,
        targetInstance,
      }),
    [
      filterByInstance,
      kind,
      page,
      platform,
      sort,
      submittedQuery,
      targetInstance,
    ],
  );

  const searchQuery = useQuery({
    queryKey,
    queryFn: async () => {
      const snap = await commands
        .peekCachedModplatformSearchCmd(req)
        .catch(() => null);
      if (snap) {
        primeCatalogPageIcons(snap.result);
        if (snap.ageMs > 180_000) {
          void commands
            .searchModplatformCmd(req)
            .then((fresh) => {
              primeCatalogPageIcons(fresh);
              queryClient.setQueryData(queryKey, fresh);
            })
            .catch(() => {});
        }
        return snap.result;
      }
      const res = await commands.searchModplatformCmd(req);
      primeCatalogPageIcons(res);
      return res;
    },
    staleTime: CATALOG_SEARCH_STALE_MS,
    gcTime: CATALOG_SEARCH_GC_MS,
    placeholderData: (prev, prevQ) => {
      const pk = prevQ?.queryKey;
      if (pk && pk[1] === platform && pk[2] === kind) return prev;
      return undefined;
    },
  });

  // Silently prefetch `page + 1` once current page is ready so "下一页" is also instant
  useEffect(() => {
    const data = searchQuery.data;
    if (!data) return;
    const totalPages = Math.max(1, Math.ceil(data.totalHits / CATALOG_PAGE_SIZE));
    if (page + 1 >= totalPages) return;

    const nextParams = {
      platform,
      kind,
      query: submittedQuery,
      sort,
      page: page + 1,
      filterByInstance,
      targetInstance,
    };
    const nextKey = buildCatalogSearchQueryKey(nextParams);
    if (queryClient.getQueryData(nextKey)) return;

    const timer = window.setTimeout(() => {
      const nextReq = buildCatalogSearchReq(nextParams);
      void queryClient
        .prefetchQuery({
          queryKey: nextKey,
          queryFn: async () => {
            const res = await commands.searchModplatformCmd(nextReq);
            primeCatalogPageIcons(res);
            return res;
          },
          staleTime: CATALOG_SEARCH_STALE_MS,
          gcTime: CATALOG_SEARCH_GC_MS,
        })
        .catch(() => {});
    }, 350);

    return () => window.clearTimeout(timer);
  }, [
    filterByInstance,
    kind,
    page,
    platform,
    queryClient,
    searchQuery.data,
    sort,
    submittedQuery,
    targetInstance,
  ]);

  return searchQuery;
}
