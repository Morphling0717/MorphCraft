import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Code2,
  FileArchive,
  Layers,
  Loader2,
  Lock,
  Plus,
  RotateCcw,
  Save,
  Trash2,
  X,
} from "lucide-react";

import {
  commands,
  type InstanceComponentDto_Serialize,
  type InstanceDto_Serialize,
  type LoaderKind,
} from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import { formatLoaderLabel } from "../utils/formatLabels";

interface Props {
  instance: InstanceDto_Serialize;
  onClose: () => void;
}

const ATTACHABLE_LOADERS: { id: LoaderKind; label: string }[] = [
  { id: "fabric", label: "Fabric" },
  { id: "neoForge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
  { id: "optiFine", label: "OptiFine" },
  { id: "liteLoader", label: "LiteLoader" },
];

export function InstanceComponentsModal({ instance, onClose }: Props) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);

  const [selectedLoader, setSelectedLoader] = useState<LoaderKind>("fabric");
  const [selectedVersion, setSelectedVersion] = useState<string>("");
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [localJarPath, setLocalJarPath] = useState("");
  const [statusBanner, setStatusBanner] = useState<string | null>(null);

  // Geek mode L3 inline patch editor & LWJGL version switcher state
  const [editingUid, setEditingUid] = useState<string | null>(null);
  const [patchDraft, setPatchDraft] = useState("");
  const [lwjglDraft, setLwjglDraft] = useState("3.3.3");

  useModalEscape("instance-components-modal", 50, true, busyAction === null, onClose);

  const componentsQuery = useQuery({
    queryKey: ["instance-components", instance.id],
    queryFn: () => commands.getInstanceComponents(instance.id),
  });

  const loaderVersionsQuery = useQuery({
    queryKey: ["loader-versions", instance.mcVersion, selectedLoader],
    queryFn: () => commands.fetchLoaderVersions(instance.mcVersion, selectedLoader),
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  useEffect(() => {
    const loadersToWarm: LoaderKind[] = ["fabric", "neoForge", "forge", "optiFine"];
    for (const loader of loadersToWarm) {
      void queryClient.prefetchQuery({
        queryKey: ["loader-versions", instance.mcVersion, loader],
        queryFn: () => commands.fetchLoaderVersions(instance.mcVersion, loader),
        staleTime: 3 * 60 * 1000,
      });
    }
  }, [instance.mcVersion, queryClient]);

  useEffect(() => {
    const list = loaderVersionsQuery.data;
    if (!list || list.length === 0) {
      setSelectedVersion("");
      return;
    }
    const rec = list.find((v) => v.recommended) ?? list[0];
    if (rec) setSelectedVersion(rec.version);
  }, [loaderVersionsQuery.data]);

  const refreshAll = async () => {
    await queryClient.invalidateQueries({ queryKey: ["instance-components", instance.id] });
    await queryClient.invalidateQueries({ queryKey: ["instances"] });
  };

  const handleAttach = async () => {
    if (!selectedVersion) return;
    setBusyAction("attach");
    setStatusBanner(null);
    try {
      await commands.attachOrUpdateComponent({
        instanceId: instance.id,
        loader: selectedLoader,
        version: selectedVersion,
      });
      await refreshAll();
      setStatusBanner(`正在安装 ${formatLoaderLabel(selectedLoader)} ${selectedVersion}...`);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleRemove = async (comp: InstanceComponentDto_Serialize) => {
    setBusyAction(`remove:${comp.componentUid}`);
    setStatusBanner(null);
    try {
      await commands.removeInstanceComponent(instance.id, comp.componentUid);
      await refreshAll();
      setStatusBanner(`已卸载 ${comp.componentName}`);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleInstallLocalJar = async () => {
    if (!localJarPath.trim()) return;
    setBusyAction("local-jar");
    setStatusBanner(null);
    try {
      const detected = await commands.installLocalLoaderJar(instance.id, localJarPath.trim());
      setLocalJarPath("");
      await refreshAll();
      setStatusBanner(
        `已导入 ${formatLoaderLabel(detected.loader)} ${detected.loaderVersion}（MC ${detected.mcVersion}）`,
      );
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleOpenPatchEditor = (comp: InstanceComponentDto_Serialize) => {
    if (editingUid === comp.componentUid) {
      setEditingUid(null);
      return;
    }
    setEditingUid(comp.componentUid);
    const baseline = comp.customPatchJson ?? comp.defaultPatchJson;
    if (baseline) {
      try {
        setPatchDraft(JSON.stringify(JSON.parse(baseline), null, 2));
        return;
      } catch {
        setPatchDraft(baseline);
        return;
      }
    }
    setPatchDraft(
      JSON.stringify(
        {
          uid: comp.componentUid,
          name: comp.componentName,
          version: comp.version,
          priorityOrder: comp.priorityOrder,
          libraries: [],
          removeLibraries: [],
          forceOverrideLibraries: true,
          jvmArgs: [],
          tweakers: [],
        },
        null,
        2,
      ),
    );
  };

  const handleSaveCustomPatch = async (uid: string, jsonOrNull: string | null) => {
    setBusyAction(`patch:${uid}`);
    setStatusBanner(null);
    try {
      await commands.updateComponentCustomPatch(instance.id, uid, jsonOrNull);
      await refreshAll();
      setEditingUid(null);
      setStatusBanner(
        jsonOrNull
          ? `已保存 ${uid} 的自定义配置`
          : `已恢复 ${uid} 为默认配置`,
      );
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  const handleSwitchLwjgl = async (targetVer: string | null) => {
    setBusyAction("lwjgl");
    setStatusBanner(null);
    try {
      await commands.switchInstanceLwjglVersionCmd(instance.id, targetVer);
      await refreshAll();
      setStatusBanner(
        targetVer
          ? `已切换 LWJGL 至 ${targetVer}`
          : "已恢复默认 LWJGL 版本",
      );
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[88vh] w-full max-w-3xl flex-col rounded-2xl border border-slate-800 bg-slate-900 shadow-2xl">
        <div className="flex items-center justify-between border-b border-slate-800 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <Layers className="h-5 w-5 text-cyan-400" />
            <div>
              <h2 className="text-base font-semibold text-slate-100">
                版本组件 · {instance.name}
              </h2>
              <p className="font-mono text-[11px] text-slate-400">
                Minecraft {instance.mcVersion}
              </p>
            </div>
          </div>
          <button
            type="button"
            disabled={busyAction !== null}
            onClick={onClose}
            aria-label="关闭"
            className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-5 overflow-y-auto p-6">
          {statusBanner && (
            <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
              {statusBanner}
            </div>
          )}

          {/* Ordered Component Stack Table */}
          <section className="space-y-2.5">
            <h3 className="text-xs font-semibold text-slate-400">已安装组件</h3>
            {componentsQuery.isLoading ? (
              <div className="flex items-center gap-2 py-6 text-xs text-slate-400">
                <Loader2 className="h-4 w-4 animate-spin text-cyan-400" /> 加载中...
              </div>
            ) : (
              <div className="space-y-2">
                {componentsQuery.data?.map((comp) => (
                  <div
                    key={comp.componentUid}
                    className="rounded-xl border border-slate-800 bg-slate-950/75 p-3"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="font-semibold text-slate-100">{comp.componentName}</span>
                          <span className="rounded bg-slate-800 px-2 py-0.5 font-mono text-[11px] text-emerald-300">
                            {comp.version}
                          </span>
                          {geekMode && (
                            <span className="font-mono text-[10px] text-slate-500">
                              {comp.componentUid}
                            </span>
                          )}
                          {comp.hasCustomPatch && (
                            <span className="rounded bg-cyan-500/20 px-1.5 py-0.5 text-[10px] text-cyan-300">
                              已修改
                            </span>
                          )}
                        </div>
                      </div>

                      <div className="flex items-center gap-2">
                        {geekMode && (
                          <button
                            type="button"
                            onClick={() => handleOpenPatchEditor(comp)}
                            className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-cyan-300 hover:bg-slate-800"
                          >
                            <Code2 className="h-3.5 w-3.5" />
                            {editingUid === comp.componentUid ? "收起" : "编辑配置"}
                          </button>
                        )}
                        {comp.important ? (
                          <span className="flex items-center gap-1 rounded-lg border border-slate-800 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-500">
                            <Lock className="h-3 w-3" /> 核心
                          </span>
                        ) : (
                          <button
                            type="button"
                            disabled={busyAction !== null}
                            onClick={() => handleRemove(comp)}
                            className="flex items-center gap-1 rounded-lg border border-rose-500/35 bg-rose-500/10 px-2.5 py-1 text-[11px] text-rose-300 hover:bg-rose-500/20 disabled:opacity-40"
                          >
                            {busyAction === `remove:${comp.componentUid}` ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <Trash2 className="h-3 w-3" />
                            )}
                            卸载
                          </button>
                        )}
                      </div>
                    </div>

                    {geekMode && editingUid === comp.componentUid && (
                      <div className="mt-3 space-y-2 border-t border-slate-800 pt-3">
                        {!comp.defaultPatchJson && !comp.hasCustomPatch && (
                          <div className="rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-200">
                            请先完成该版本的文件下载后再编辑配置。
                          </div>
                        )}
                        <textarea
                          value={patchDraft}
                          onChange={(e) => setPatchDraft(e.target.value)}
                          rows={8}
                          className="w-full rounded-lg border border-slate-700 bg-slate-950 p-2.5 font-mono text-[11px] text-slate-200 focus:border-cyan-500 focus:outline-none"
                        />
                        <div className="flex justify-end gap-2">
                          {comp.hasCustomPatch && (
                            <button
                              type="button"
                              disabled={busyAction !== null}
                              onClick={() => handleSaveCustomPatch(comp.componentUid, null)}
                              className="flex items-center gap-1 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-1 text-xs text-amber-200 hover:bg-amber-500/20 disabled:opacity-40"
                            >
                              <RotateCcw className="h-3.5 w-3.5" /> 恢复默认
                            </button>
                          )}
                          <button
                            type="button"
                            disabled={
                              busyAction !== null ||
                              (!comp.defaultPatchJson && !comp.hasCustomPatch)
                            }
                            onClick={() => handleSaveCustomPatch(comp.componentUid, patchDraft)}
                            className="flex items-center gap-1 rounded-lg bg-cyan-500 px-3 py-1 text-xs font-semibold text-slate-950 hover:bg-cyan-400 disabled:opacity-40"
                          >
                            <Save className="h-3.5 w-3.5" /> 保存
                          </button>
                        </div>
                      </div>
                    )}
                  </div>
                ))}
              </div>
            )}
          </section>

          {/* Online Add / Upgrade Component */}
          <section className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="text-xs font-semibold text-slate-200">添加或更换加载器</div>
            <div className="flex flex-wrap gap-1.5">
              {ATTACHABLE_LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => setSelectedLoader(l.id)}
                  className={`rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                    selectedLoader === l.id
                      ? "bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-500/40"
                      : "bg-slate-900 text-slate-400 hover:text-slate-100"
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="min-w-[240px] flex-1">
                {loaderVersionsQuery.isLoading ? (
                  <div className="flex items-center gap-2 rounded-lg border border-slate-800 bg-slate-900 px-3 py-2 text-xs text-slate-400">
                    <Loader2 className="h-3.5 w-3.5 animate-spin text-cyan-400" />
                    加载中...
                  </div>
                ) : loaderVersionsQuery.isError ? (
                  <div className="flex items-center justify-between gap-2 rounded-lg border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
                    <span>获取版本列表失败。</span>
                    <button
                      type="button"
                      onClick={() => void loaderVersionsQuery.refetch()}
                      className="rounded-md border border-rose-400/40 bg-rose-500/20 px-2 py-0.5 text-[11px] font-medium hover:bg-rose-500/30"
                    >
                      重试
                    </button>
                  </div>
                ) : loaderVersionsQuery.data && loaderVersionsQuery.data.length > 0 ? (
                  <select
                    value={selectedVersion}
                    onChange={(e) => setSelectedVersion(e.target.value)}
                    className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100"
                  >
                    {loaderVersionsQuery.data.map((v) => (
                      <option key={v.version} value={v.version}>
                        {v.version}
                        {v.recommended ? "  ★ 推荐" : ""}
                      </option>
                    ))}
                  </select>
                ) : (
                  <div className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
                    暂无可用版本
                  </div>
                )}
              </div>

              <button
                type="button"
                disabled={busyAction !== null || !selectedVersion}
                onClick={handleAttach}
                className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
              >
                {busyAction === "attach" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Plus className="h-3.5 w-3.5" />
                )}
                安装
              </button>
            </div>
          </section>

          {/* Advanced Mode LWJGL Version Switcher */}
          {geekMode && (
            <section className="space-y-2.5 rounded-2xl border border-cyan-500/35 bg-cyan-950/15 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-xs font-semibold text-cyan-200">
                  <Code2 className="h-4 w-4 text-cyan-400" />
                  LWJGL 版本
                </div>
                <button
                  type="button"
                  disabled={busyAction !== null}
                  onClick={() => handleSwitchLwjgl(null)}
                  className="flex items-center gap-1 rounded-lg border border-amber-500/40 bg-amber-500/10 px-2.5 py-1 text-[11px] text-amber-200 hover:bg-amber-500/20 disabled:opacity-40"
                >
                  <RotateCcw className="h-3 w-3" /> 恢复默认
                </button>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                {["3.3.3", "3.3.2", "3.3.1", "3.2.2"].map((ver) => (
                  <button
                    key={ver}
                    type="button"
                    disabled={busyAction !== null}
                    onClick={() => {
                      setLwjglDraft(ver);
                      void handleSwitchLwjgl(ver);
                    }}
                    className="rounded-lg border border-cyan-500/35 bg-slate-950 px-2.5 py-1 font-mono text-xs text-cyan-200 hover:bg-cyan-500/20 disabled:opacity-40"
                  >
                    {ver}
                  </button>
                ))}
                <input
                  type="text"
                  value={lwjglDraft}
                  onChange={(e) => setLwjglDraft(e.target.value)}
                  placeholder="版本号"
                  className="w-28 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 font-mono text-xs text-slate-100"
                />
                <button
                  type="button"
                  disabled={busyAction !== null || !lwjglDraft.trim()}
                  onClick={() => handleSwitchLwjgl(lwjglDraft.trim())}
                  className="rounded-lg bg-cyan-500 px-3 py-1 text-xs font-semibold text-slate-950 hover:bg-cyan-400 disabled:opacity-40"
                >
                  应用
                </button>
              </div>
            </section>
          )}

          {/* Local Offline Installer JAR */}
          <section className="space-y-2.5 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
              <FileArchive className="h-4 w-4 text-amber-400" />
              从本地安装包导入（Forge / NeoForge / OptiFine）
            </div>
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={localJarPath}
                onChange={(e) => setLocalJarPath(e.target.value)}
                placeholder="输入本地 .jar 安装包路径"
                className="min-w-[260px] flex-1 rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-amber-500 focus:outline-none"
              />
              <button
                type="button"
                disabled={busyAction !== null || !localJarPath.trim()}
                onClick={handleInstallLocalJar}
                className="flex items-center gap-1.5 rounded-xl border border-amber-500/45 bg-amber-500/15 px-4 py-2 text-xs font-semibold text-amber-200 hover:bg-amber-500/25 disabled:opacity-40"
              >
                {busyAction === "local-jar" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <FileArchive className="h-3.5 w-3.5" />
                )}
                导入
              </button>
            </div>
          </section>
        </div>

        <div className="flex justify-end border-t border-slate-800 px-6 py-3.5">
          <button
            type="button"
            disabled={busyAction !== null}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            关闭
          </button>
        </div>
      </div>
    </div>
  );
}
