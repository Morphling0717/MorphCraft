import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  BookOpen,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Compass,
  Download,
  FileArchive,
  Image as ImageIcon,
  Layers,
  Loader2,
  Package,
  Search,
  Sparkles,
} from "lucide-react";

import {
  commands,
  type InstanceDto_Serialize,
  type PlatformProjectSummaryDto_Serialize,
  type PlatformSource,
  type ResourceKind,
  type SearchSortOrder,
} from "../bindings";
import { ResourceInstallModal } from "../components/ResourceInstallModal";
import { RemoteIcon } from "../components/RemoteIcon";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import { formatLoaderLabel } from "../utils/formatLabels";

interface Props {
  instances: InstanceDto_Serialize[];
  initialTargetInstanceId: string | null;
  onOpenModpackOnline: (project: PlatformProjectSummaryDto_Serialize) => void;
  onOpenModpackLocal: () => void;
  onOpenBlockedSession: (sessionId: string) => void;
}

const HOT_CHINESE_CHIPS: Record<ResourceKind, string[]> = {
  mod: ["机械动力", "钠", "JEI", "光影 Iris", "更多箱子", "农夫乐事"],
  modpack: ["GTNH", "天空工厂", "RLCraft", "机械动力", "All the Mods"],
  resourcePack: ["Faithful", "Bare Bones", "3D", "Stay True"],
  shaderPack: ["Complementary", "BSL", "Solas", "Makeup"],
};

function formatDownloads(n: number): string {
  if (n >= 100_000_000) return `${(n / 100_000_000).toFixed(1)} 亿`;
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)} 万`;
  return String(n);
}

export function MarketplacePage({
  instances,
  initialTargetInstanceId,
  onOpenModpackOnline,
  onOpenModpackLocal,
  onOpenBlockedSession,
}: Props) {
  const showError = useUiStore((s) => s.showError);

  const [platform, setPlatform] = useState<PlatformSource>("modrinth");
  const [kind, setKind] = useState<ResourceKind>("mod");
  const [sort, setSort] = useState<SearchSortOrder>("relevance");
  const [targetInstanceId, setTargetInstanceId] = useState<string>(
    initialTargetInstanceId ?? instances[0]?.id ?? "",
  );
  const [searchInput, setSearchInput] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [page, setPage] = useState(0);
  const [installModalProject, setInstallModalProject] =
    useState<PlatformProjectSummaryDto_Serialize | null>(null);

  const prevInitialTargetRef = useRef<string | null>(initialTargetInstanceId);
  const userChoseAnyRef = useRef(false);

  const pageSize = 18;

  // Sync targetInstanceId ONLY on genuine external navigation changes, deleted selection, or
  // first-ever instance creation — NEVER overwrite user's choice during 3s background polls!
  useEffect(() => {
    const initialChanged = prevInitialTargetRef.current !== initialTargetInstanceId;
    prevInitialTargetRef.current = initialTargetInstanceId;

    if (
      initialChanged &&
      initialTargetInstanceId &&
      instances.some((i) => i.id === initialTargetInstanceId)
    ) {
      userChoseAnyRef.current = false;
      setTargetInstanceId(initialTargetInstanceId);
      return;
    }

    if (targetInstanceId && !instances.some((i) => i.id === targetInstanceId)) {
      const fallback =
        (initialTargetInstanceId &&
          instances.some((i) => i.id === initialTargetInstanceId) &&
          initialTargetInstanceId) ||
        instances[0]?.id ||
        "";
      setTargetInstanceId(fallback);
      return;
    }

    if (!targetInstanceId && !userChoseAnyRef.current && instances.length > 0) {
      const firstId =
        (initialTargetInstanceId &&
          instances.some((i) => i.id === initialTargetInstanceId) &&
          initialTargetInstanceId) ||
        instances[0]?.id ||
        "";
      if (firstId) setTargetInstanceId(firstId);
    }
  }, [initialTargetInstanceId, instances, targetInstanceId]);

  const selectedInstance =
    instances.find((i) => i.id === targetInstanceId) ?? null;

  const searchQuery = useQuery({
    queryKey: [
      "modplatform-search",
      platform,
      kind,
      submittedQuery,
      sort,
      page,
      kind === "modpack" ? null : (selectedInstance?.id ?? null),
    ],
    queryFn: () =>
      commands.searchModplatformCmd({
        platform,
        kind,
        query: submittedQuery,
        mcVersion: kind === "modpack" ? null : (selectedInstance?.mcVersion ?? null),
        loader:
          kind === "mod" &&
          selectedInstance &&
          selectedInstance.primaryLoader !== "vanilla"
            ? selectedInstance.primaryLoader
            : null,
        sort,
        offset: page * pageSize,
        limit: pageSize,
        targetInstanceId: kind === "modpack" ? null : (selectedInstance?.id ?? null),
      }),
    // Only keep previous page data within the SAME `(platform, kind)` so switching Mod -> Modpack
    // never briefly renders stale Mod cards that would misroute into ModpackDeployModal!
    placeholderData: (prev, prevQuery) => {
      const prevKey = prevQuery?.queryKey;
      if (prevKey && prevKey[1] === platform && prevKey[2] === kind) {
        return prev;
      }
      return undefined;
    },
  });

  const handleSubmitSearch = (nextQuery?: string) => {
    const q = (nextQuery ?? searchInput).trim();
    if (nextQuery !== undefined) {
      setSearchInput(q);
    }
    setSubmittedQuery(q);
    setPage(0);
  };

  const handleCardInstall = (item: PlatformProjectSummaryDto_Serialize) => {
    if (kind === "modpack") {
      onOpenModpackOnline(item);
      return;
    }
    if (!selectedInstance) {
      showError({
        code: "E_NO_TARGET_INSTANCE",
        title: "请先选择目标版本",
        message: "安装前请先选择一个目标版本。",
        suggestion: "在「启动」页面新建一个版本后再试。",
        technicalDetail: null,
        recoverable: true,
      });
      return;
    }
    setInstallModalProject(item);
  };

  const totalHits = searchQuery.data?.totalHits ?? 0;
  const totalPages = Math.max(1, Math.ceil(totalHits / pageSize));

  return (
    <div className="space-y-5">
      {installModalProject && selectedInstance && (
        <ResourceInstallModal
          project={installModalProject}
          kind={kind}
          instance={selectedInstance}
          onClose={() => setInstallModalProject(null)}
          onOpenBlockedSession={onOpenBlockedSession}
        />
      )}

      {/* Header & Controls */}
      <section className="space-y-4 rounded-3xl border border-slate-800 bg-gradient-to-br from-slate-900 via-slate-900 to-cyan-950/25 p-5 shadow-xl">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-2 text-lg font-bold text-white">
              <Compass className="h-5 w-5 text-emerald-400" />
              下载
            </h2>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {/* Platform Switch */}
            <div className="flex rounded-xl border border-slate-800 bg-slate-950 p-1 text-xs">
              {(
                [
                  ["modrinth", "Modrinth"],
                  ["curseForge", "CurseForge"],
                ] as const
              ).map(([p, label]) => (
                <button
                  key={p}
                  type="button"
                  onClick={() => {
                    setPlatform(p);
                    setSubmittedQuery(searchInput.trim());
                    setPage(0);
                  }}
                  className={`rounded-lg px-3 py-1 font-semibold transition ${
                    platform === p
                      ? "bg-emerald-500 text-slate-950"
                      : "text-slate-400 hover:text-slate-100"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>

            <button
              type="button"
              onClick={onOpenModpackLocal}
              className="flex items-center gap-1.5 rounded-xl border border-cyan-500/40 bg-cyan-500/15 px-3 py-2 text-xs font-semibold text-cyan-200 hover:bg-cyan-500/25"
            >
              <FileArchive className="h-3.5 w-3.5" />
              导入本地整合包
            </button>
          </div>
        </div>

        {/* Category Tabs + Target Instance Filter */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-1.5">
            {(
              [
                ["mod", "Mod", Package],
                ["modpack", "整合包", Layers],
                ["resourcePack", "资源包", ImageIcon],
                ["shaderPack", "光影", Sparkles],
              ] as const
            ).map(([k, label, Icon]) => (
              <button
                key={k}
                type="button"
                onClick={() => {
                  setKind(k);
                  setSubmittedQuery(searchInput.trim());
                  setPage(0);
                }}
                className={`flex items-center gap-1.5 rounded-xl px-3.5 py-1.5 text-xs font-semibold transition ${
                  kind === k
                    ? "bg-emerald-500/20 text-emerald-300 ring-1 ring-emerald-500/40"
                    : "border border-slate-800 bg-slate-950/60 text-slate-400 hover:text-slate-100"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                {label}
              </button>
            ))}
          </div>

          {kind !== "modpack" && (
            <div className="flex items-center gap-2 text-xs">
              <span className="text-slate-400">目标版本：</span>
              <select
                aria-label="选择目标版本"
                value={targetInstanceId}
                onChange={(e) => {
                  const val = e.target.value;
                  userChoseAnyRef.current = val === "";
                  setTargetInstanceId(val);
                  setPage(0);
                }}
                className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
              >
                <option value="">全部版本</option>
                {instances.map((inst) => (
                  <option key={inst.id} value={inst.id}>
                    {inst.name} · MC {inst.mcVersion} ({formatLoaderLabel(inst.primaryLoader)})
                  </option>
                ))}
              </select>
            </div>
          )}
        </div>

        {/* Search Input + Sort */}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            handleSubmitSearch();
          }}
          className="flex flex-wrap gap-2"
        >
          <div className="relative min-w-[240px] flex-1">
            <Search className="pointer-events-none absolute left-3.5 top-2.5 h-4 w-4 text-slate-500" />
            <input
              type="text"
              value={searchInput}
              onChange={(e) => setSearchInput(e.target.value)}
              placeholder="搜索名称（支持中文）..."
              className="w-full rounded-xl border border-slate-700 bg-slate-950 py-2 pl-10 pr-4 text-xs text-slate-100 placeholder:text-slate-500 focus:border-emerald-500 focus:outline-none"
            />
          </div>
          <select
            aria-label="排序方式"
            value={sort}
            onChange={(e) => {
              setSort(e.target.value as SearchSortOrder);
              setSubmittedQuery(searchInput.trim());
              setPage(0);
            }}
            className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-200 focus:border-emerald-500 focus:outline-none"
          >
            <option value="relevance">综合排序</option>
            <option value="downloads">下载量</option>
            <option value="updated">最近更新</option>
            <option value="newest">最新发布</option>
          </select>
          <button
            type="submit"
            className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-5 py-2 text-xs font-bold text-slate-950 hover:bg-emerald-400"
          >
            <Search className="h-3.5 w-3.5" />
            搜索
          </button>
        </form>

        {/* Hot Chinese Quick Chips & Dictionary Translation Indicator */}
        <div className="flex flex-wrap items-center justify-between gap-2 text-[11px]">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-slate-500">热门：</span>
            {HOT_CHINESE_CHIPS[kind].map((chip) => (
              <button
                key={chip}
                type="button"
                onClick={() => handleSubmitSearch(chip)}
                className="rounded-lg border border-slate-800 bg-slate-950/80 px-2.5 py-0.5 text-slate-300 transition hover:border-emerald-500/50 hover:text-emerald-300"
              >
                {chip}
              </button>
            ))}
          </div>

          {searchQuery.data?.usedMcmodDict && searchQuery.data.translatedQuery && (
            <span className="rounded-full bg-emerald-500/15 px-2.5 py-0.5 font-mono text-emerald-300">
              译搜：{submittedQuery} → {searchQuery.data.translatedQuery}
            </span>
          )}
        </div>
      </section>

      {/* Results Grid */}
      {searchQuery.isError ? (
        <div className="rounded-2xl border border-rose-500/35 bg-rose-500/10 p-6 text-center text-xs text-rose-200">
          <p>搜索失败：{normalizeCommandError(searchQuery.error).message}</p>
          <button
            type="button"
            onClick={() => void searchQuery.refetch()}
            className="mt-3 rounded-xl border border-rose-400/40 bg-rose-500/20 px-3.5 py-1.5 font-semibold text-rose-100 hover:bg-rose-500/30"
          >
            重试
          </button>
        </div>
      ) : searchQuery.isLoading ? (
        <div className="flex flex-col items-center justify-center rounded-2xl border border-slate-800 bg-slate-900/60 py-16 text-xs text-slate-400">
          <Loader2 className="h-6 w-6 animate-spin text-emerald-400" />
          <p className="mt-2">搜索中...</p>
        </div>
      ) : searchQuery.data && searchQuery.data.items.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-slate-800 bg-slate-900/40 py-16 text-center text-xs text-slate-400">
          没有找到相关结果。
        </div>
      ) : (
        <div className="space-y-4">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {searchQuery.data?.items.map((item) => (
              <article
                key={`${item.platform}-${item.projectId}`}
                className="flex flex-col justify-between gap-3 rounded-2xl border border-slate-800 bg-slate-900/80 p-4 transition hover:border-emerald-500/40"
              >
                <div className="flex items-start gap-3">
                  <RemoteIcon
                    src={item.iconUrl}
                    alt={item.title}
                    loading="lazy"
                    className="h-12 w-12 shrink-0 rounded-xl border border-slate-800 bg-slate-950 object-cover"
                    fallbackClassName="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl border border-slate-800 bg-slate-950 text-emerald-400/80"
                  />

                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <h3 className="truncate text-sm font-bold text-slate-100">
                        {item.zhTitle ?? item.title}
                      </h3>
                      {item.abbr && (
                        <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-emerald-300">
                          {item.abbr}
                        </span>
                      )}
                      {item.installedInTarget && (
                        <span className="inline-flex items-center gap-0.5 rounded bg-cyan-500/15 px-1.5 py-0.5 text-[10px] font-semibold text-cyan-300">
                          <CheckCircle2 className="h-3 w-3" />
                          已安装
                        </span>
                      )}
                    </div>
                    {item.zhTitle && item.zhTitle !== item.title && (
                      <div className="truncate font-mono text-[11px] text-slate-500">
                        {item.title}
                      </div>
                    )}
                    <p className="mt-1.5 line-clamp-2 text-xs leading-relaxed text-slate-300">
                      {item.zhSummary ?? item.summary}
                    </p>
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-800/80 pt-3">
                  <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-slate-400">
                    <span className="flex items-center gap-1">
                      <Download className="h-3 w-3 text-emerald-400" />
                      {formatDownloads(item.downloads)}
                    </span>
                    {item.loaders.slice(0, 3).map((l) => (
                      <span
                        key={l}
                        className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300"
                      >
                        {formatLoaderLabel(l)}
                      </span>
                    ))}
                  </div>

                  <div className="flex items-center gap-1.5">
                    {item.mcmodUrl && (
                      <button
                        type="button"
                        onClick={() =>
                          commands
                            .openExternalUrl(item.mcmodUrl!)
                            .catch((e) => showError(normalizeCommandError(e)))
                        }
                        className="flex items-center gap-1 rounded-xl border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-[11px] text-slate-300 hover:border-cyan-500/40 hover:text-cyan-200"
                        title="在 MC 百科查看"
                      >
                        <BookOpen className="h-3 w-3" />
                        百科
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => handleCardInstall(item)}
                      className="flex items-center gap-1 rounded-xl bg-emerald-500 px-3 py-1.5 text-[11px] font-bold text-slate-950 hover:bg-emerald-400"
                    >
                      <Download className="h-3 w-3" />
                      {kind === "modpack"
                        ? "安装"
                        : item.installedInTarget
                          ? "更换版本"
                          : "安装"}
                    </button>
                  </div>
                </div>
              </article>
            ))}
          </div>

          {/* Pagination */}
          <div className="flex items-center justify-between rounded-2xl border border-slate-800 bg-slate-900/60 px-4 py-2.5 text-xs text-slate-400">
            <span>
              共 {totalHits} 项 · 第 {page + 1} / {totalPages} 页
            </span>
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={page === 0 || searchQuery.isFetching}
                onClick={() => setPage((p) => Math.max(0, p - 1))}
                className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 hover:bg-slate-800 disabled:opacity-40"
              >
                <ChevronLeft className="h-3.5 w-3.5" />
                上一页
              </button>
              <button
                type="button"
                disabled={page + 1 >= totalPages || searchQuery.isFetching}
                onClick={() => setPage((p) => p + 1)}
                className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 hover:bg-slate-800 disabled:opacity-40"
              >
                下一页
                <ChevronRight className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
