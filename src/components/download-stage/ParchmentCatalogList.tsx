import { useEffect, useRef } from "react";
import { Check, ChevronLeft, ChevronRight, Loader2, Plus, X } from "lucide-react";

import {
  commands,
  type PlatformProjectSummaryDto_Serialize,
  type ResourceKind,
  type SearchSortOrder,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { RemoteIcon } from "../RemoteIcon";
import {
  fallbackSpriteForResourceKind,
  formatDownloadsCompact,
  makeQueuedItemKey,
} from "./downloadTypes";

const HOT_CHINESE_CHIPS: Record<ResourceKind, string[]> = {
  mod: ["机械动力", "钠", "JEI", "光影 Iris", "更多箱子", "农夫乐事"],
  modpack: ["GTNH", "天空工厂", "RLCraft", "机械动力", "All the Mods"],
  resourcePack: ["Faithful", "Bare Bones", "3D", "Stay True"],
  shaderPack: ["Complementary", "BSL", "Solas", "Makeup"],
};

interface ParchmentCatalogListProps {
  kind: ResourceKind;
  searchInput: string;
  submittedQuery: string;
  translatedQuery: string | null;
  sort: SearchSortOrder;
  page: number;
  totalHits: number;
  totalPages: number;
  items: PlatformProjectSummaryDto_Serialize[];
  isLoading: boolean;
  isFetching: boolean;
  isError: boolean;
  errorObj: unknown;
  selectedKey: string | null;
  queuedKeys: ReadonlySet<string>;
  installingKeys: ReadonlySet<string>;
  justInstalledKeys: ReadonlySet<string>;
  onChangeSearchInput: (val: string) => void;
  onSubmitSearch: (overrideQuery?: string) => void;
  onChangeSort: (sort: SearchSortOrder) => void;
  onChangePage: (page: number) => void;
  onRetry: () => void;
  onSelectProject: (project: PlatformProjectSummaryDto_Serialize) => void;
  onHoverProject?: (project: PlatformProjectSummaryDto_Serialize) => void;
  onToggleQueueProject: (project: PlatformProjectSummaryDto_Serialize) => void;
  onInstallModpack: (project: PlatformProjectSummaryDto_Serialize) => void;
  onRowPointerDown: (
    e: React.PointerEvent<HTMLElement>,
    project: PlatformProjectSummaryDto_Serialize,
  ) => void;
}

export function ParchmentCatalogList({
  kind,
  searchInput,
  submittedQuery,
  translatedQuery,
  sort,
  page,
  totalHits,
  totalPages,
  items,
  isLoading,
  isFetching,
  isError,
  errorObj,
  selectedKey,
  queuedKeys,
  installingKeys,
  justInstalledKeys,
  onChangeSearchInput,
  onSubmitSearch,
  onChangeSort,
  onChangePage,
  onRetry,
  onSelectProject,
  onHoverProject,
  onToggleQueueProject,
  onInstallModpack,
  onRowPointerDown,
}: ParchmentCatalogListProps) {
  const showError = useUiStore((s) => s.showError);
  const fallbackSprite = fallbackSpriteForResourceKind(kind);
  const hoverTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (hoverTimerRef.current !== null) {
        window.clearTimeout(hoverTimerRef.current);
      }
    };
  }, []);

  const handleListKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (items.length === 0) return;
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const curIdx = items.findIndex(
      (it) => makeQueuedItemKey(it.platform, it.projectId) === selectedKey,
    );
    const nextIdx =
      e.key === "ArrowDown"
        ? Math.min(items.length - 1, curIdx + 1)
        : Math.max(0, curIdx <= 0 ? 0 : curIdx - 1);
    const next = items[nextIdx];
    if (next) onSelectProject(next);
  };

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
      {/* Search + Sort Bar */}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmitSearch();
        }}
        className="flex flex-wrap items-center gap-1.5"
      >
        <div className="mc-chest-input flex min-w-[180px] flex-1 items-center gap-2 px-2.5 py-1.5">
          <McSpriteIcon name="spyglass" size={14} />
          <input
            type="text"
            value={searchInput}
            onChange={(e) => onChangeSearchInput(e.target.value)}
            placeholder="搜索名称（支持中文、简称、英文）..."
            className="w-full bg-transparent text-xs font-bold text-white outline-none placeholder:text-[#9a9a9a]"
          />
          {translatedQuery && submittedQuery && (
            <span className="shrink-0 border border-[#3c8527] bg-[#214a16] px-1.5 py-0.5 font-mono text-[10px] font-bold text-[#a6f78e]">
              {submittedQuery} → {translatedQuery}
            </span>
          )}
          {searchInput && (
            <button
              type="button"
              onClick={() => onSubmitSearch("")}
              className="text-[#a0a0a0] hover:text-white"
              aria-label="清空"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        <select
          aria-label="排序方式"
          value={sort}
          onChange={(e) => onChangeSort(e.target.value as SearchSortOrder)}
          className="mc-chest-well h-[31px] cursor-pointer px-2 text-xs font-extrabold text-[#1f1f1f] outline-none"
        >
          <option value="relevance">综合排序</option>
          <option value="downloads">下载量</option>
          <option value="updated">最近更新</option>
          <option value="newest">最新发布</option>
        </select>

        <button
          type="submit"
          className="mc-chest-btn mc-chest-btn-primary h-[31px] px-3.5 text-xs font-black"
        >
          搜索
        </button>
      </form>

      {/* Hot Chinese Search Chips */}
      <div className="flex flex-wrap items-center gap-1">
        {HOT_CHINESE_CHIPS[kind].map((chip) => {
          const active = submittedQuery === chip;
          return (
            <button
              key={chip}
              type="button"
              onClick={() => onSubmitSearch(chip)}
              className={`mc-chest-chip px-2 py-0.5 text-[11px] font-extrabold ${
                active ? "is-active" : ""
              }`}
            >
              {chip}
            </button>
          );
        })}
      </div>

      {/* Scrollable Official Enchanting-Table Parchment Strip List */}
      <div
        tabIndex={0}
        onKeyDown={handleListKeyDown}
        className="mc-enchant-well mc-chest-scrollbar flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto p-1.5 outline-none"
      >
        {isError ? (
          <div className="flex flex-1 flex-col items-center justify-center p-6 text-center text-xs text-white">
            <p className="font-bold text-[#ffd2d2]">
              搜索失败：{normalizeCommandError(errorObj).message}
            </p>
            <button
              type="button"
              onClick={onRetry}
              className="mc-chest-btn mt-3 px-4 py-1.5 text-xs font-extrabold"
            >
              重试
            </button>
          </div>
        ) : isLoading ? (
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-xs text-[#e8dec8]">
            <Loader2 className="h-6 w-6 animate-spin" />
            <p className="mt-2 font-bold">加载中...</p>
          </div>
        ) : items.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center p-8 text-center text-xs font-bold text-[#d8cbb0]">
            没有找到相关结果
          </div>
        ) : (
          items.map((item) => {
            const key = makeQueuedItemKey(item.platform, item.projectId);
            const isSelected = selectedKey === key;
            const isQueued = queuedKeys.has(key);
            const isInstalling = installingKeys.has(key);
            const isInstalled =
              item.installedInTarget || justInstalledKeys.has(key);

            const displayTitle = item.zhTitle ?? item.title;
            const showEnSubtitle =
              Boolean(item.zhTitle) &&
              item.zhTitle?.toLowerCase() !== item.title.toLowerCase();

            return (
              <article
                key={key}
                onPointerEnter={() => {
                  if (!onHoverProject) return;
                  if (hoverTimerRef.current !== null) {
                    window.clearTimeout(hoverTimerRef.current);
                  }
                  hoverTimerRef.current = window.setTimeout(() => {
                    onHoverProject(item);
                  }, 80);
                }}
                onPointerLeave={() => {
                  if (hoverTimerRef.current !== null) {
                    window.clearTimeout(hoverTimerRef.current);
                    hoverTimerRef.current = null;
                  }
                }}
                onPointerDown={(e) => onRowPointerDown(e, item)}
                className={`mc-parchment-row flex items-start gap-2.5 p-2 ${
                  isSelected ? "is-selected" : ""
                }`}
              >
                {/* 44x44 Recessed Icon Slot */}
                <div className="mc-parchment-icon-slot h-11 w-11 shrink-0 overflow-hidden p-0.5">
                  <RemoteIcon
                    src={item.iconUrl}
                    mediaKey={item.cachedIconMediaKey}
                    alt={item.title}
                    fallbackSprite={fallbackSprite}
                    loading="eager"
                    className="h-full w-full object-cover"
                    fallbackClassName="flex h-full w-full items-center justify-center"
                  />
                </div>

                {/* Title + Always-Visible 2-Line Summary + Meta */}
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <h3 className="truncate text-xs font-black tracking-tight">
                      {displayTitle}
                    </h3>
                    {item.abbr && (
                      <span className="shrink-0 border border-[#3d3529] bg-[#dcd0b6] px-1 font-mono text-[10px] font-extrabold text-[#261f16]">
                        {item.abbr}
                      </span>
                    )}
                    {showEnSubtitle && (
                      <span className="truncate font-mono text-[10px] font-bold opacity-75">
                        {item.title}
                      </span>
                    )}
                    {isInstalled && (
                      <span className="shrink-0 border border-[#1d4d13] bg-[#3c8527] px-1.5 py-0.5 text-[9px] font-black text-white">
                        已安装
                      </span>
                    )}
                    {isInstalling && (
                      <span className="shrink-0 border border-[#1d4d13] bg-[#4a9d32] px-1.5 py-0.5 text-[9px] font-black text-white">
                        安装中...
                      </span>
                    )}
                    {isQueued && !isInstalling && (
                      <span className="shrink-0 border border-[#142d5e] bg-[#2e5cb8] px-1.5 py-0.5 text-[9px] font-black text-white">
                        待装
                      </span>
                    )}
                  </div>

                  <p className="mc-parchment-summary mt-0.5 line-clamp-2 text-[11px] leading-snug font-semibold">
                    {item.zhSummary ?? item.summary}
                  </p>

                  <div className="mc-parchment-meta mt-1 flex flex-wrap items-center justify-between gap-2 text-[10px] font-extrabold">
                    <div className="flex flex-wrap items-center gap-1.5 font-mono">
                      <span>下载 {formatDownloadsCompact(item.downloads)}</span>
                      {item.loaders.slice(0, 3).map((l) => (
                        <span
                          key={l}
                          className="border border-black/35 bg-black/10 px-1 py-0.2"
                        >
                          {formatLoaderLabel(l)}
                        </span>
                      ))}
                    </div>

                    <div
                      data-no-row-grab="true"
                      className="flex items-center gap-1"
                    >
                      {item.mcmodUrl && (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            commands
                              .openExternalUrl(item.mcmodUrl!)
                              .catch((err) =>
                                showError(normalizeCommandError(err)),
                              );
                          }}
                          className="mc-chest-btn px-1.5 py-0.5 text-[10px] font-extrabold"
                          title="打开 MC 百科"
                        >
                          百科
                        </button>
                      )}

                      {kind === "modpack" ? (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onSelectProject(item);
                            onInstallModpack(item);
                          }}
                          className="mc-chest-btn mc-chest-btn-primary px-2 py-0.5 text-[10px] font-black"
                        >
                          安装
                        </button>
                      ) : (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            onToggleQueueProject(item);
                          }}
                          title={isQueued ? "移出待装槽" : "加入右侧待装槽"}
                          aria-label={isQueued ? "移出待装" : "加入待装"}
                          className={`mc-chest-btn inline-flex h-6 min-w-6 items-center justify-center gap-0.5 px-1.5 text-[10px] font-black ${
                            isQueued ? "mc-chest-btn-primary" : ""
                          }`}
                        >
                          {isQueued ? (
                            <Check className="h-3 w-3" />
                          ) : (
                            <Plus className="h-3 w-3" />
                          )}
                        </button>
                      )}
                    </div>
                  </div>
                </div>
              </article>
            );
          })
        )}
      </div>

      {/* Compact Vanilla Stone Pagination Bar */}
      <div className="mc-chest-well flex items-center justify-between px-2.5 py-1 text-xs font-extrabold text-[#262626]">
        <span>
          共 {totalHits} 项 · 第 {page + 1} / {totalPages} 页
        </span>
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={page === 0 || isFetching}
            onClick={() => onChangePage(Math.max(0, page - 1))}
            className="mc-chest-btn inline-flex items-center gap-0.5 px-2 py-0.5 text-[11px] font-extrabold"
          >
            <ChevronLeft className="h-3.5 w-3.5" />
            <span>上一页</span>
          </button>
          <button
            type="button"
            disabled={page + 1 >= totalPages || isFetching}
            onClick={() => onChangePage(page + 1)}
            className="mc-chest-btn inline-flex items-center gap-0.5 px-2 py-0.5 text-[11px] font-extrabold"
          >
            <span>下一页</span>
            <ChevronRight className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
}
