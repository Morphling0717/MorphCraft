import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Copy, Link2, Loader2, Lock, Package, Search, Trash2, Unlock } from "lucide-react";

import type { InstanceContentItemDto_Serialize, PendingMutationDto } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { formatBytes } from "../../utils/formatters";

function classMajorToJava(major: number | null): string | null {
  if (major === null || major < 45) return null;
  return `Java ${major - 44}`;
}

interface Props {
  modItems: InstanceContentItemDto_Serialize[];
  pendingByPath: Map<string, PendingMutationDto[]>;
  isLoading: boolean;
  isError: boolean;
  errorObj: unknown;
  onRetry: () => void;
  busyKey: string | null;
  onToggleItem: (item: InstanceContentItemDto_Serialize) => void;
  onDeleteItem: (item: InstanceContentItemDto_Serialize) => void;
  onDecoupleItem: (item: InstanceContentItemDto_Serialize) => void;
  onToggleLock: (item: InstanceContentItemDto_Serialize) => void;
  onCancelPendingMutation: (mutationId: number) => void;
}

export function ModsVirtualTab({
  modItems,
  pendingByPath,
  isLoading,
  isError,
  errorObj,
  onRetry,
  busyKey,
  onToggleItem,
  onDeleteItem,
  onDecoupleItem,
  onToggleLock,
  onCancelPendingMutation,
}: Props) {
  const geekMode = useUiStore((s) => s.geekMode);
  const [search, setSearch] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | "enabled" | "disabled">("all");
  const modListParentRef = useRef<HTMLDivElement | null>(null);

  const filteredMods = useMemo(() => {
    const q = search.trim().toLowerCase();
    return modItems.filter((m) => {
      if (statusFilter === "enabled" && !m.enabled) return false;
      if (statusFilter === "disabled" && m.enabled) return false;
      if (!q) return true;
      return (
        m.displayName.toLowerCase().includes(q) ||
        m.fileName.toLowerCase().includes(q) ||
        (m.modId?.toLowerCase().includes(q) ?? false) ||
        m.loaderFlags.some((f) => f.toLowerCase().includes(q))
      );
    });
  }, [modItems, search, statusFilter]);

  const modVirtualizer = useVirtualizer({
    count: filteredMods.length,
    getScrollElement: () => modListParentRef.current,
    estimateSize: () => 68,
    overscan: 8,
  });

  useEffect(() => {
    modVirtualizer.scrollToOffset(0);
  }, [search, statusFilter, modVirtualizer]);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="relative min-w-[220px] flex-1">
          <Search className="pointer-events-none absolute left-3 top-2.5 h-3.5 w-3.5 text-slate-500" />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="搜索 Mod 名称或文件名..."
            className="w-full rounded-xl border border-slate-800 bg-slate-950 py-2 pl-9 pr-3 text-xs text-slate-100 placeholder:text-slate-500 focus:border-emerald-500/60 focus:outline-none"
          />
        </div>
        <div className="flex items-center gap-1 rounded-xl border border-slate-800 bg-slate-950 p-1 text-[11px]">
          {(
            [
              ["all", "全部"],
              ["enabled", "已启用"],
              ["disabled", "已禁用"],
            ] as const
          ).map(([val, label]) => (
            <button
              key={val}
              type="button"
              onClick={() => setStatusFilter(val)}
              className={`rounded-lg px-2.5 py-1 font-medium transition ${
                statusFilter === val
                  ? "bg-emerald-500/20 text-emerald-300"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {isError ? (
        <div className="rounded-2xl border border-rose-500/35 bg-rose-500/10 py-10 text-center text-xs text-rose-200">
          <p>读取失败：{normalizeCommandError(errorObj).message}</p>
          <button
            type="button"
            onClick={onRetry}
            className="mt-3 rounded-xl border border-rose-400/40 bg-rose-500/20 px-3.5 py-1.5 font-semibold hover:bg-rose-500/30"
          >
            重试
          </button>
        </div>
      ) : isLoading ? (
        <div className="flex flex-col items-center justify-center rounded-2xl border border-slate-800 bg-slate-950/40 py-14 text-xs text-slate-400">
          <Loader2 className="h-6 w-6 animate-spin text-emerald-400" />
          <p className="mt-2">加载中...</p>
        </div>
      ) : filteredMods.length === 0 ? (
        <div className="rounded-2xl border border-dashed border-slate-800 bg-slate-950/40 py-14 text-center">
          <Package className="mx-auto h-9 w-9 text-slate-600" />
          <p className="mt-2 text-sm font-medium text-slate-300">
            {modItems.length === 0 ? "尚未安装 Mod" : "没有匹配的 Mod"}
          </p>
          <p className="mt-1 text-xs text-slate-500">可将 .jar 文件直接拖入窗口安装</p>
        </div>
      ) : (
        <div className="overflow-hidden rounded-2xl border border-slate-800 bg-slate-950/80">
          <div ref={modListParentRef} className="h-[360px] overflow-y-auto">
            <div
              style={{
                height: `${modVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {modVirtualizer.getVirtualItems().map((vRow) => {
                const mod = filteredMods[vRow.index];
                if (!mod) return null;
                const javaTag = classMajorToJava(mod.maxClassMajor);
                const rowPending = pendingByPath.get(mod.relativePath) ?? [];
                const pendingRemove = rowPending.find((pm) => pm.mutation.kind === "removeFile");
                const pendingToggle = rowPending.find((pm) => pm.mutation.kind === "setEnabled");
                const pendingDecouple = rowPending.find(
                  (pm) => pm.mutation.kind === "decoupleToCopy",
                );
                const effectiveEnabled =
                  pendingToggle && pendingToggle.mutation.kind === "setEnabled"
                    ? pendingToggle.mutation.enabled
                    : mod.enabled;
                const rowBusy =
                  busyKey === `toggle:${mod.relativePath}` ||
                  busyKey === `del:${mod.relativePath}` ||
                  busyKey === `decouple:${mod.relativePath}` ||
                  busyKey === `lock:${mod.relativePath}` ||
                  rowPending.some((pm) => busyKey === `cancel-pm:${pm.id}`);

                return (
                  <div
                    key={mod.relativePath}
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${vRow.size}px`,
                      transform: `translateY(${vRow.start}px)`,
                    }}
                    className={`flex items-center justify-between gap-3 border-b border-slate-900/90 px-4 transition ${
                      effectiveEnabled ? "bg-slate-950/40" : "bg-slate-950/90 opacity-65"
                    }`}
                  >
                    <div className="flex min-w-0 flex-1 items-center gap-3">
                      {mod.iconDataUri ? (
                        <img
                          src={mod.iconDataUri}
                          alt={mod.displayName}
                          className="h-10 w-10 shrink-0 rounded-xl border border-slate-800 bg-slate-900 object-contain p-0.5"
                        />
                      ) : (
                        <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-slate-800 bg-slate-900 text-emerald-400/80">
                          <Package className="h-5 w-5" />
                        </div>
                      )}
                      <div className="min-w-0 flex-1 overflow-hidden">
                        <div className="flex flex-nowrap items-center gap-1.5 overflow-hidden">
                          <span className="truncate text-xs font-semibold text-slate-100">
                            {mod.displayName}
                          </span>
                          {mod.modVersion && (
                            <span className="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                              {mod.modVersion}
                            </span>
                          )}
                          {mod.loaderFlags.slice(0, 2).map((flag) => (
                            <span
                              key={flag}
                              className="shrink-0 rounded bg-cyan-500/15 px-1.5 py-0.5 text-[10px] font-medium text-cyan-300"
                            >
                              {formatLoaderLabel(flag)}
                            </span>
                          ))}
                          <span
                            className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${
                              mod.origin === "modpack"
                                ? "bg-violet-500/20 text-violet-200"
                                : "bg-slate-800 text-slate-300"
                            }`}
                            title={
                              mod.origin === "modpack"
                                ? "整合包自带"
                                : "手动添加（更新整合包时保留）"
                            }
                          >
                            {mod.origin === "modpack" ? "随包" : "自装"}
                          </span>
                          {mod.versionLocked && (
                            <span className="inline-flex shrink-0 items-center gap-0.5 rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-200">
                              <Lock className="h-2.5 w-2.5" />
                              已锁定
                            </span>
                          )}
                          {geekMode && (
                            <span
                              className={`inline-flex shrink-0 items-center gap-0.5 rounded px-1.5 py-0.5 font-mono text-[10px] ${
                                mod.linkMode === "hardlink"
                                  ? "bg-emerald-500/15 text-emerald-300"
                                  : "bg-amber-500/15 text-amber-300"
                              }`}
                            >
                              {mod.linkMode === "hardlink" ? (
                                <Link2 className="h-2.5 w-2.5" />
                              ) : (
                                <Copy className="h-2.5 w-2.5" />
                              )}
                              {mod.linkMode === "hardlink" ? "共享" : "独立"}
                            </span>
                          )}
                          {pendingRemove && (
                            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] font-medium text-rose-200">
                              退出后移除
                              <button
                                type="button"
                                disabled={rowBusy}
                                onClick={() => onCancelPendingMutation(pendingRemove.id)}
                                className="underline hover:text-white"
                              >
                                撤销
                              </button>
                            </span>
                          )}
                          {!pendingRemove &&
                            pendingToggle &&
                            pendingToggle.mutation.kind === "setEnabled" && (
                              <span className="inline-flex shrink-0 items-center gap-1 rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] font-medium text-amber-200">
                                {pendingToggle.mutation.enabled ? "退出后启用" : "退出后禁用"}
                                <button
                                  type="button"
                                  disabled={rowBusy}
                                  onClick={() => onCancelPendingMutation(pendingToggle.id)}
                                  className="underline hover:text-white"
                                >
                                  撤销
                                </button>
                              </span>
                            )}
                          {!pendingRemove && pendingDecouple && (
                            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-cyan-500/20 px-1.5 py-0.5 text-[10px] font-medium text-cyan-200">
                              退出后转独立
                              <button
                                type="button"
                                disabled={rowBusy}
                                onClick={() => onCancelPendingMutation(pendingDecouple.id)}
                                className="underline hover:text-white"
                              >
                                撤销
                              </button>
                            </span>
                          )}
                        </div>
                        <div className="mt-0.5 flex flex-nowrap items-center gap-2 overflow-hidden font-mono text-[10px] text-slate-500">
                          <span className="truncate">{mod.fileName}</span>
                          <span className="shrink-0">· {formatBytes(mod.fileSize)}</span>
                          {mod.modId && <span className="shrink-0 truncate">· id:{mod.modId}</span>}
                          {geekMode && javaTag && <span className="shrink-0">· {javaTag}</span>}
                          {geekMode && mod.mixinConfigs.length > 0 && (
                            <span className="shrink-0">· Mixin×{mod.mixinConfigs.length}</span>
                          )}
                        </div>
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-1.5">
                      {mod.origin === "modpack" && (
                        <button
                          type="button"
                          disabled={rowBusy}
                          onClick={() => onToggleLock(mod)}
                          className={`rounded-lg border p-1.5 transition disabled:opacity-40 ${
                            mod.versionLocked
                              ? "border-amber-500/50 bg-amber-500/15 text-amber-300 hover:bg-amber-500/25"
                              : "border-slate-700 bg-slate-900 text-slate-400 hover:border-amber-500/40 hover:text-amber-200"
                          }`}
                          title={
                            mod.versionLocked ? "解锁版本" : "锁定版本（更新整合包时不覆盖）"
                          }
                        >
                          {mod.versionLocked ? (
                            <Lock className="h-3.5 w-3.5" />
                          ) : (
                            <Unlock className="h-3.5 w-3.5" />
                          )}
                        </button>
                      )}
                      {geekMode && mod.linkMode === "hardlink" && !pendingDecouple && (
                        <button
                          type="button"
                          disabled={rowBusy}
                          onClick={() => onDecoupleItem(mod)}
                          className="rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-slate-300 hover:border-amber-500/40 hover:text-amber-200 disabled:opacity-40"
                          title="转为独立文件"
                        >
                          独立副本
                        </button>
                      )}
                      <button
                        type="button"
                        disabled={rowBusy || Boolean(pendingRemove)}
                        onClick={() => onToggleItem(mod)}
                        className={`rounded-lg px-2.5 py-1 text-[11px] font-semibold transition disabled:opacity-40 ${
                          effectiveEnabled
                            ? "bg-emerald-500/20 text-emerald-300 hover:bg-emerald-500/30"
                            : "bg-slate-800 text-slate-400 hover:bg-slate-700 hover:text-slate-200"
                        }`}
                      >
                        {pendingToggle
                          ? effectiveEnabled
                            ? "待启用"
                            : "待禁用"
                          : mod.enabled
                            ? "已启用"
                            : "已禁用"}
                      </button>
                      <button
                        type="button"
                        disabled={rowBusy}
                        onClick={() => onDeleteItem(mod)}
                        className="rounded-lg p-1.5 text-slate-500 hover:bg-rose-500/15 hover:text-rose-400 disabled:opacity-40"
                        title="删除"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
