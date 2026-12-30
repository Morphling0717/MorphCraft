import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  Info,
  Layers,
  Loader2,
  Plus,
  Search,
  Sparkles,
  X,
} from "lucide-react";

import { commands, type LoaderKind, type VersionCategory } from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";

interface Props {
  onClose: () => void;
  onCreated: (instanceId: string) => void;
}

const PRIMARY_LOADERS: { id: LoaderKind; label: string }[] = [
  { id: "vanilla", label: "原版" },
  { id: "fabric", label: "Fabric" },
  { id: "neoForge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
];

function supportsLiteLoader(mcVersion: string): boolean {
  return ["1.7.10", "1.8", "1.8.9", "1.9.4", "1.10.2", "1.11.2", "1.12", "1.12.2"].includes(
    mcVersion,
  );
}

function isForge1201TooNewForOptiFine(version: string): boolean {
  const parts = version.split(".").map((n) => Number.parseInt(n, 10));
  const major = parts[0] ?? 0;
  const minor = parts[1] ?? 0;
  return major > 47 || (major === 47 && minor >= 3);
}

function buildAutoInstanceName(
  mcVersion: string,
  primary: LoaderKind,
  withOptiFine: boolean,
  withLiteLoader: boolean,
): string {
  const parts = [`Minecraft ${mcVersion}`];
  if (primary === "fabric") parts.push("Fabric");
  else if (primary === "neoForge") parts.push("NeoForge");
  else if (primary === "forge") parts.push("Forge");
  else if (primary === "quilt") parts.push("Quilt");

  if (withOptiFine) parts.push("OptiFine");
  if (withLiteLoader) parts.push("LiteLoader");
  return parts.join(" ");
}

export function NewInstanceModal({ onClose, onCreated }: Props) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [selectedVersion, setSelectedVersion] = useState<string>("");
  const [instanceName, setInstanceName] = useState<string>("");
  const [nameEditedManually, setNameEditedManually] = useState(false);
  const [tab, setTab] = useState<"popular" | VersionCategory>("popular");
  const [search, setSearch] = useState("");

  const [primaryLoader, setPrimaryLoader] = useState<LoaderKind>("vanilla");
  const [primaryVersion, setPrimaryVersion] = useState<string>("");
  const [enableOptiFine, setEnableOptiFine] = useState(false);
  const [optiFineVersion, setOptiFineVersion] = useState<string>("");
  const [enableLiteLoader, setEnableLiteLoader] = useState(false);
  const [liteLoaderVersion, setLiteLoaderVersion] = useState<string>("");
  const [creating, setCreating] = useState(false);
  const [autoMatchedForgeHint, setAutoMatchedForgeHint] = useState<string | null>(null);

  useModalEscape("new-instance-modal", 50, true, !creating, onClose);

  const catalogQuery = useQuery({
    queryKey: ["minecraft-version-catalog"],
    queryFn: () => commands.fetchMinecraftVersions(),
    staleTime: 5 * 60 * 1000,
  });

  const primaryLoaderQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, primaryLoader],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, primaryLoader),
    enabled: Boolean(selectedVersion) && primaryLoader !== "vanilla",
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  const canAttachAddons = primaryLoader === "vanilla" || primaryLoader === "forge";
  const showLiteLoaderOption = canAttachAddons && supportsLiteLoader(selectedVersion);

  const optiFineQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, "optiFine"],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, "optiFine"),
    enabled: Boolean(selectedVersion) && canAttachAddons && enableOptiFine,
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  const liteLoaderQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, "liteLoader"],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, "liteLoader"),
    enabled: Boolean(selectedVersion) && showLiteLoaderOption && enableLiteLoader,
    staleTime: 5 * 60 * 1000,
  });

  // PCL-style eager background prefetch: the instant an MC version is picked, warm Fabric / NeoForge /
  // Forge / OptiFine catalogs in parallel so clicking any loader tab populates in 0ms!
  useEffect(() => {
    if (!selectedVersion) return;
    const loadersToWarm: LoaderKind[] = ["fabric", "neoForge", "forge", "optiFine"];
    for (const loader of loadersToWarm) {
      void queryClient.prefetchQuery({
        queryKey: ["loader-versions", selectedVersion, loader],
        queryFn: () => commands.fetchLoaderVersions(selectedVersion, loader),
        staleTime: 3 * 60 * 1000,
      });
    }
  }, [selectedVersion, queryClient]);

  // Auto-select recommended primary loader version when fetched
  // Smart safeguard: on 1.20.1 Forge + OptiFine, auto-pick latest compatible 47.2.x instead of 47.3+/47.4+!
  useEffect(() => {
    if (primaryLoader === "vanilla") {
      setPrimaryVersion("");
      setAutoMatchedForgeHint(null);
      return;
    }
    const list = primaryLoaderQuery.data;
    if (!list || list.length === 0) {
      setPrimaryVersion("");
      return;
    }
    if (selectedVersion === "1.20.1" && primaryLoader === "forge" && enableOptiFine) {
      const compat = list.find((v) => !isForge1201TooNewForOptiFine(v.version));
      if (compat) {
        setPrimaryVersion(compat.version);
        setAutoMatchedForgeHint(
          `已自动选择兼容 OptiFine 的 Forge ${compat.version}。`,
        );
        return;
      }
    }
    setAutoMatchedForgeHint(null);
    const rec = list.find((v) => v.recommended) ?? list[0];
    if (rec) setPrimaryVersion(rec.version);
  }, [selectedVersion, primaryLoader, enableOptiFine, primaryLoaderQuery.data]);

  // Auto-select recommended OptiFine version
  useEffect(() => {
    if (!enableOptiFine || !canAttachAddons) {
      setOptiFineVersion("");
      return;
    }
    const list = optiFineQuery.data;
    if (!list || list.length === 0) {
      setOptiFineVersion("");
      return;
    }
    const rec = list.find((v) => v.recommended) ?? list[0];
    if (rec) setOptiFineVersion(rec.version);
  }, [enableOptiFine, canAttachAddons, optiFineQuery.data]);

  // Auto-select LiteLoader version
  useEffect(() => {
    if (!enableLiteLoader || !showLiteLoaderOption) {
      setLiteLoaderVersion("");
      return;
    }
    const list = liteLoaderQuery.data;
    if (!list || list.length === 0) {
      setLiteLoaderVersion("");
      return;
    }
    const rec = list[0];
    if (rec) setLiteLoaderVersion(rec.version);
  }, [enableLiteLoader, showLiteLoaderOption, liteLoaderQuery.data]);

  // Auto-clear incompatible addons when switching loader/version
  useEffect(() => {
    if (!canAttachAddons) {
      setEnableOptiFine(false);
      setEnableLiteLoader(false);
    }
  }, [canAttachAddons]);

  useEffect(() => {
    if (!supportsLiteLoader(selectedVersion)) {
      setEnableLiteLoader(false);
    }
  }, [selectedVersion]);

  const autoInstanceName = useMemo(
    () =>
      selectedVersion
        ? buildAutoInstanceName(
            selectedVersion,
            primaryLoader,
            enableOptiFine && canAttachAddons,
            enableLiteLoader && showLiteLoaderOption,
          )
        : "例如：1.20.1 Forge + OptiFine",
    [
      selectedVersion,
      primaryLoader,
      enableOptiFine,
      canAttachAddons,
      enableLiteLoader,
      showLiteLoaderOption,
    ],
  );

  // Keep auto-generated instance name synchronized until user edits it manually
  useEffect(() => {
    if (!selectedVersion || nameEditedManually) return;
    setInstanceName(autoInstanceName);
  }, [selectedVersion, autoInstanceName, nameEditedManually]);

  const filteredVersions = useMemo(() => {
    const data = catalogQuery.data;
    if (!data) return [];
    const q = search.trim().toLowerCase();
    if (q) {
      return data.versions.filter((v) => v.id.toLowerCase().includes(q)).slice(0, 80);
    }
    if (tab === "popular") {
      return data.popular;
    }
    return data.versions.filter((v) => v.category === tab).slice(0, 120);
  }, [catalogQuery.data, tab, search]);

  const canSubmit = useMemo(() => {
    if (creating || !selectedVersion) return false;
    if (primaryLoader !== "vanilla" && !primaryVersion) return false;
    if (enableOptiFine && canAttachAddons && !optiFineVersion) return false;
    if (enableLiteLoader && showLiteLoaderOption && !liteLoaderVersion) return false;
    return true;
  }, [
    creating,
    selectedVersion,
    primaryLoader,
    primaryVersion,
    enableOptiFine,
    canAttachAddons,
    optiFineVersion,
    enableLiteLoader,
    showLiteLoaderOption,
    liteLoaderVersion,
  ]);

  const handleCreate = async () => {
    if (!selectedVersion) return;
    const finalName =
      instanceName.trim() ||
      buildAutoInstanceName(
        selectedVersion,
        primaryLoader,
        enableOptiFine && canAttachAddons,
        enableLiteLoader && showLiteLoaderOption,
      );

    setCreating(true);
    try {
      const created = await commands.createModdedInstance({
        name: finalName,
        mcVersion: selectedVersion,
        primaryLoader,
        primaryVersion: primaryLoader === "vanilla" ? null : primaryVersion || null,
        optifineVersion: enableOptiFine && canAttachAddons ? optiFineVersion || null : null,
        liteloaderVersion:
          enableLiteLoader && showLiteLoaderOption ? liteLoaderVersion || null : null,
      });
      onCreated(created.id);
      onClose();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setCreating(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[90vh] w-full max-w-3xl flex-col rounded-2xl border border-slate-800 bg-slate-900 shadow-2xl">
        <div className="flex items-center justify-between border-b border-slate-800 px-6 py-4">
          <div className="flex items-center gap-2">
            <Sparkles className="h-5 w-5 text-emerald-400" />
            <h2 className="text-base font-semibold text-slate-100">新建版本</h2>
          </div>
          <button
            type="button"
            disabled={creating}
            onClick={onClose}
            aria-label="关闭"
            className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-5 overflow-y-auto p-6">
          {/* Name + Version Search */}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-xs text-slate-400">版本名称</label>
              <input
                type="text"
                value={instanceName}
                onChange={(e) => {
                  setInstanceName(e.target.value);
                  setNameEditedManually(true);
                }}
                placeholder={autoInstanceName}
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder:text-slate-500 focus:border-emerald-500 focus:outline-none"
              />
            </div>
            <div>
              <label className="mb-1 block text-xs text-slate-400">搜索版本</label>
              <div className="relative">
                <Search className="pointer-events-none absolute left-3 top-2.5 h-4 w-4 text-slate-500" />
                <input
                  type="text"
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  placeholder="1.7.10 / 1.12.2 / 1.20.1 / 1.21.1..."
                  className="w-full rounded-xl border border-slate-700 bg-slate-950 py-2 pl-9 pr-3 text-sm text-slate-100 focus:border-emerald-500 focus:outline-none"
                />
              </div>
            </div>
          </div>

          {/* Minecraft Version Picker */}
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap gap-1.5">
                {(
                  [
                    ["popular", "常用"],
                    ["release", "正式版"],
                    ["snapshot", "快照版"],
                    ["aprilFools", "愚人节"],
                    ["oldBeta", "远古 Beta"],
                    ["oldAlpha", "远古 Alpha"],
                  ] as const
                ).map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => {
                      setTab(key);
                      setSearch("");
                    }}
                    className={`rounded-lg px-3 py-1 text-xs font-medium transition ${
                      tab === key && !search
                        ? "bg-emerald-500/20 text-emerald-300 ring-1 ring-emerald-500/40"
                        : "bg-slate-950 text-slate-400 hover:text-slate-200"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
              {selectedVersion && (
                <span className="font-mono text-xs text-emerald-300">
                  已选：MC {selectedVersion}
                </span>
              )}
            </div>

            <div className="max-h-48 overflow-y-auto rounded-xl border border-slate-800 bg-slate-950/70 p-2">
              {catalogQuery.isLoading ? (
                <div className="flex items-center justify-center gap-2 py-10 text-sm text-slate-400">
                  <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
                  正在获取版本列表...
                </div>
              ) : catalogQuery.isError ? (
                <div className="space-y-2 py-8 text-center text-sm text-rose-400">
                  <p>获取版本列表失败。</p>
                  <button
                    type="button"
                    onClick={() => void catalogQuery.refetch()}
                    className="rounded-lg border border-rose-500/40 bg-rose-500/15 px-3 py-1 text-xs font-medium text-rose-200 hover:bg-rose-500/25"
                  >
                    重试
                  </button>
                </div>
              ) : (
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                  {filteredVersions.map((ver) => {
                    const active = selectedVersion === ver.id;
                    return (
                      <button
                        key={ver.id}
                        type="button"
                        onClick={() => setSelectedVersion(ver.id)}
                        className={`flex flex-col items-start rounded-xl border px-3 py-2 text-left transition ${
                          active
                            ? "border-emerald-500 bg-emerald-500/15 text-emerald-100"
                            : "border-slate-800 bg-slate-900/80 text-slate-200 hover:border-slate-700"
                        }`}
                      >
                        <div className="flex w-full items-center justify-between gap-1">
                          <span className="font-mono text-xs font-semibold">{ver.id}</span>
                          {ver.isLatestRelease && (
                            <span className="rounded bg-emerald-500/25 px-1 py-0.5 text-[9px] text-emerald-300">
                              最新
                            </span>
                          )}
                        </div>
                        <span className="mt-0.5 text-[10px] text-slate-400">
                          {ver.releaseTime.slice(0, 10)}
                        </span>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>

          {/* Mod Loader Selection */}
          {selectedVersion && (
            <div className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
              <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
                <Layers className="h-4 w-4 text-cyan-400" />
                加载器
              </div>

              <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
                {PRIMARY_LOADERS.map((item) => {
                  const active = primaryLoader === item.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      onClick={() => setPrimaryLoader(item.id)}
                      className={`rounded-xl border p-2.5 text-left transition ${
                        active
                          ? "border-cyan-500 bg-cyan-500/15 text-cyan-100"
                          : "border-slate-800 bg-slate-900/80 text-slate-300 hover:border-slate-700"
                      }`}
                    >
                      <div className="flex items-center justify-between text-xs font-semibold">
                        <span>{item.label}</span>
                        {active && <CheckCircle2 className="h-3.5 w-3.5 text-cyan-400" />}
                      </div>
                    </button>
                  );
                })}
              </div>

              {/* Primary Loader Version Selector */}
              {primaryLoader !== "vanilla" && (
                <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-3">
                  <div className="mb-1.5 flex items-center justify-between text-xs text-slate-300">
                    <span>{PRIMARY_LOADERS.find((l) => l.id === primaryLoader)?.label} 版本</span>
                    {primaryLoaderQuery.isFetching && (
                      <span className="flex items-center gap-1 text-[11px] text-cyan-400">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        加载中...
                      </span>
                    )}
                  </div>
                  {primaryLoaderQuery.isError ? (
                    <div className="flex items-center justify-between gap-2 text-xs text-rose-400">
                      <span>获取版本列表失败。</span>
                      <button
                        type="button"
                        onClick={() => void primaryLoaderQuery.refetch()}
                        className="shrink-0 rounded-md border border-rose-500/40 bg-rose-500/15 px-2.5 py-0.5 text-[11px] font-medium text-rose-200 hover:bg-rose-500/25"
                      >
                        重试
                      </button>
                    </div>
                  ) : primaryLoaderQuery.data && primaryLoaderQuery.data.length === 0 ? (
                    <p className="text-xs text-amber-300">
                      Minecraft {selectedVersion} 暂无可用版本。
                    </p>
                  ) : (
                    <select
                      value={primaryVersion}
                      onChange={(e) => {
                        setPrimaryVersion(e.target.value);
                        setAutoMatchedForgeHint(null);
                      }}
                      disabled={primaryLoaderQuery.isLoading}
                      className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
                    >
                      {primaryLoaderQuery.data?.map((v) => (
                        <option key={v.version} value={v.version}>
                          {v.version}
                          {v.recommended ? "  ★ 推荐" : ""}
                          {v.releaseTime ? ` (${v.releaseTime.slice(0, 10)})` : ""}
                        </option>
                      ))}
                    </select>
                  )}
                  {autoMatchedForgeHint && (
                    <p className="mt-2 rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-1.5 text-[11px] text-emerald-200">
                      {autoMatchedForgeHint}
                    </p>
                  )}
                  {selectedVersion === "1.20.1" &&
                    primaryLoader === "forge" &&
                    enableOptiFine &&
                    primaryVersion &&
                    isForge1201TooNewForOptiFine(primaryVersion) && (
                      <p className="mt-2 rounded-lg border border-amber-500/35 bg-amber-500/10 px-2.5 py-1.5 text-[11px] text-amber-200">
                        Forge {primaryVersion} 与 OptiFine 1.20.1 不兼容，请选择 47.2.x 或取消 OptiFine。
                      </p>
                    )}
                </div>
              )}

              {/* Composite Addons: OptiFine & LiteLoader */}
              <div className="space-y-2 border-t border-slate-800/80 pt-3">
                <div className="text-xs font-medium text-slate-300">附加组件</div>

                {canAttachAddons ? (
                  <div className="space-y-2">
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 px-3 py-2">
                      <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-200">
                        <input
                          type="checkbox"
                          checked={enableOptiFine}
                          onChange={(e) => setEnableOptiFine(e.target.checked)}
                          className="h-4 w-4 rounded border-slate-600 accent-emerald-500"
                        />
                        <span>OptiFine</span>
                      </label>
                      {enableOptiFine && (
                        <div className="min-w-[200px]">
                          {optiFineQuery.isLoading ? (
                            <span className="flex items-center gap-1 text-[11px] text-cyan-400">
                              <Loader2 className="h-3 w-3 animate-spin" /> 加载中...
                            </span>
                          ) : optiFineQuery.isError ? (
                            <div className="flex items-center gap-2 text-[11px] text-rose-400">
                              <span>加载失败</span>
                              <button
                                type="button"
                                onClick={() => void optiFineQuery.refetch()}
                                className="rounded border border-rose-500/40 px-1.5 py-0.5 text-[10px] text-rose-200 hover:bg-rose-500/20"
                              >
                                重试
                              </button>
                            </div>
                          ) : optiFineQuery.data && optiFineQuery.data.length > 0 ? (
                            <select
                              value={optiFineVersion}
                              onChange={(e) => setOptiFineVersion(e.target.value)}
                              className="w-full rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-xs text-slate-100"
                            >
                              {optiFineQuery.data.map((v) => (
                                <option key={v.version} value={v.version}>
                                  {v.version}
                                  {v.recommended ? " ★" : ""}
                                </option>
                              ))}
                            </select>
                          ) : (
                            <span className="text-[11px] text-amber-300">暂无可用版本</span>
                          )}
                        </div>
                      )}
                    </div>

                    {showLiteLoaderOption && (
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/60 px-3 py-2">
                        <label className="flex cursor-pointer items-center gap-2 text-xs text-slate-200">
                          <input
                            type="checkbox"
                            checked={enableLiteLoader}
                            onChange={(e) => setEnableLiteLoader(e.target.checked)}
                            className="h-4 w-4 rounded border-slate-600 accent-emerald-500"
                          />
                          <span>LiteLoader</span>
                        </label>
                        {enableLiteLoader && (
                          <div className="min-w-[180px]">
                            {liteLoaderQuery.isLoading ? (
                              <span className="flex items-center gap-1 text-[11px] text-cyan-400">
                                <Loader2 className="h-3 w-3 animate-spin" /> 加载中...
                              </span>
                            ) : liteLoaderQuery.isError ? (
                              <div className="flex items-center gap-2 text-[11px] text-rose-400">
                                <span>加载失败</span>
                                <button
                                  type="button"
                                  onClick={() => void liteLoaderQuery.refetch()}
                                  className="rounded border border-rose-500/40 px-1.5 py-0.5 text-[10px] text-rose-200 hover:bg-rose-500/20"
                                >
                                  重试
                                </button>
                              </div>
                            ) : liteLoaderQuery.data && liteLoaderQuery.data.length > 0 ? (
                              <select
                                value={liteLoaderVersion}
                                onChange={(e) => setLiteLoaderVersion(e.target.value)}
                                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-xs text-slate-100"
                              >
                                {liteLoaderQuery.data.map((v) => (
                                  <option key={v.version} value={v.version}>
                                    {v.version}
                                  </option>
                                ))}
                              </select>
                            ) : (
                              <span className="text-[11px] text-amber-300">暂无可用版本</span>
                            )}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="flex items-start gap-2 rounded-xl border border-cyan-500/25 bg-cyan-500/10 px-3 py-2 text-xs text-cyan-200">
                    <Info className="mt-0.5 h-4 w-4 shrink-0 text-cyan-400" />
                    <span>
                      当前加载器不兼容 OptiFine，推荐使用 <strong>Sodium + Iris</strong>。
                    </span>
                  </div>
                )}
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-800 px-6 py-4">
          <button
            type="button"
            disabled={creating}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-sm text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            取消
          </button>
          <button
            type="button"
            disabled={!canSubmit}
            onClick={handleCreate}
            className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2 text-sm font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
          >
            {creating ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <Plus className="h-4 w-4" />
            )}
            开始安装
          </button>
        </div>
      </div>
    </div>
  );
}
