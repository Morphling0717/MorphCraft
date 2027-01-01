import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, Lock, Plus, X } from "lucide-react";

import {
  commands,
  type InstanceComponentDto_Serialize,
  type InstanceDto_Serialize,
  type LoaderKind,
} from "../bindings";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../stores/uiStore";
import { formatLoaderLabel } from "../utils/formatLabels";
import {
  ComponentGeekPatchPane,
  ComponentLwjglSwitcher,
} from "./components-stage/ComponentGeekPatchPane";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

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

  const [editingUid, setEditingUid] = useState<string | null>(null);
  const [patchDraft, setPatchDraft] = useState("");
  const [lwjglDraft, setLwjglDraft] = useState("3.3.3");

  useModalEscape(
    "instance-components-modal",
    50,
    true,
    busyAction === null,
    onClose,
  );

  const componentsQuery = useQuery({
    queryKey: ["instance-components", instance.id],
    queryFn: () => commands.getInstanceComponents(instance.id),
  });

  const loaderVersionsQuery = useQuery({
    queryKey: ["loader-versions", instance.mcVersion, selectedLoader],
    queryFn: () =>
      commands.fetchLoaderVersions(instance.mcVersion, selectedLoader),
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  useEffect(() => {
    const loadersToWarm: LoaderKind[] = [
      "fabric",
      "neoForge",
      "forge",
      "quilt",
      "optiFine",
    ];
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
    await queryClient.invalidateQueries({
      queryKey: ["instance-components", instance.id],
    });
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
      setStatusBanner(
        `正在安装 ${formatLoaderLabel(selectedLoader)} ${selectedVersion}...`,
      );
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
      const detected = await commands.installLocalLoaderJar(
        instance.id,
        localJarPath.trim(),
      );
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

  const handleOpenPatchEditor = async (
    comp: InstanceComponentDto_Serialize,
  ) => {
    if (editingUid === comp.componentUid) {
      setEditingUid(null);
      return;
    }
    setEditingUid(comp.componentUid);
    const applyFormatted = (rawJson: string) => {
      try {
        setPatchDraft(JSON.stringify(JSON.parse(rawJson), null, 2));
      } catch {
        setPatchDraft(rawJson);
      }
    };

    const baseline = comp.customPatchJson ?? comp.defaultPatchJson;
    if (baseline) {
      applyFormatted(baseline);
      return;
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
    try {
      const lazyDefault = await commands.getComponentDefaultPatchCmd(
        instance.id,
        comp.componentUid,
      );
      if (lazyDefault) {
        applyFormatted(lazyDefault);
      }
    } catch {
      // Keep minimal fallback draft when offline/uncached
    }
  };

  const handleSaveCustomPatch = async (
    uid: string,
    jsonOrNull: string | null,
  ) => {
    setBusyAction(`patch:${uid}`);
    setStatusBanner(null);
    try {
      await commands.updateComponentCustomPatch(instance.id, uid, jsonOrNull);
      await refreshAll();
      setEditingUid(null);
      setStatusBanner(
        jsonOrNull ? `已保存 ${uid} 的自定义配置` : `已恢复 ${uid} 为默认配置`,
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
        targetVer ? `已切换 LWJGL 至 ${targetVer}` : "已恢复默认 LWJGL 版本",
      );
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <section
      className="mc-chest-stage mc-pixel-scope z-50"
      role="dialog"
      aria-modal="true"
      aria-label={`版本组件 · ${instance.name}`}
    >
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex items-center justify-between gap-3 px-4 py-2.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <div className="mc-face-slot flex h-9 w-9 shrink-0 items-center justify-center">
              <McSpriteIcon name="knowledge_book" size={20} />
            </div>
            <div className="min-w-0">
              <h2 className="truncate text-sm font-black text-[#1a1a1a]">
                版本组件 · {instance.name}
              </h2>
              <p className="font-mono text-[11px] font-bold text-[#404040]">
                Minecraft {instance.mcVersion}
              </p>
            </div>
          </div>
          <button
            type="button"
            disabled={busyAction !== null}
            onClick={onClose}
            aria-label="关闭"
            className="mc-chest-btn flex h-7 w-7 items-center justify-center"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="mc-chest-scrollbar flex-1 space-y-3.5 overflow-y-auto p-4">
          {statusBanner && (
            <div className="flex items-center gap-2 border-2 border-[#2a641c] bg-[#cfe6c8] px-3.5 py-2 text-xs font-bold text-[#194010]">
              <McSpriteIcon name="emerald" size={15} />
              <span>{statusBanner}</span>
            </div>
          )}

          {/* Ordered Component Stack Table */}
          <section className="space-y-2">
            <h3 className="text-xs font-black text-[#262626]">已安装组件</h3>
            {componentsQuery.isLoading ? (
              <div className="mc-chest-well flex items-center gap-2 p-4 text-xs font-bold text-[#404040]">
                <Loader2 className="h-4 w-4 animate-spin text-[#2a641c]" />
                <span>加载中...</span>
              </div>
            ) : (
              <div className="space-y-2">
                {componentsQuery.data?.map((comp) => (
                  <div
                    key={comp.componentUid}
                    className="mc-chest-well p-3 text-[#262626]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2.5">
                      <div className="min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-xs font-black text-[#1a1a1a]">
                            {comp.componentName}
                          </span>
                          <span className="border border-[#1d4d13] bg-[#3c8527] px-2 py-0.5 font-mono text-[11px] font-bold text-white">
                            {comp.version}
                          </span>
                          {geekMode && (
                            <span className="font-mono text-[10px] font-bold text-[#555555]">
                              {comp.componentUid}
                            </span>
                          )}
                          {comp.hasCustomPatch && (
                            <span className="border border-[#784f0d] bg-[#b47b1d] px-1.5 py-0.5 text-[10px] font-black text-white">
                              已修改
                            </span>
                          )}
                        </div>
                      </div>

                      <div className="flex items-center gap-1.5">
                        {geekMode && (
                          <button
                            type="button"
                            onClick={() => void handleOpenPatchEditor(comp)}
                            className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
                          >
                            <McSpriteIcon name="writable_book" size={13} />
                            <span>
                              {editingUid === comp.componentUid
                                ? "收起"
                                : "编辑配置"}
                            </span>
                          </button>
                        )}
                        {comp.important ? (
                          <span className="mc-slab-inset inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-bold text-[#555555]">
                            <Lock className="h-3 w-3" />
                            <span>核心</span>
                          </span>
                        ) : (
                          <button
                            type="button"
                            disabled={busyAction !== null}
                            onClick={() => handleRemove(comp)}
                            className="mc-chest-btn mc-chest-btn-danger inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-black"
                          >
                            {busyAction === `remove:${comp.componentUid}` ? (
                              <Loader2 className="h-3 w-3 animate-spin" />
                            ) : (
                              <McSpriteIcon name="lava_bucket" size={13} />
                            )}
                            <span>卸载</span>
                          </button>
                        )}
                      </div>
                    </div>

                    {geekMode && editingUid === comp.componentUid && (
                      <ComponentGeekPatchPane
                        component={comp}
                        patchDraft={patchDraft}
                        busy={busyAction !== null}
                        onChangeDraft={setPatchDraft}
                        onSavePatch={(uid, jsonOrNull) =>
                          void handleSaveCustomPatch(uid, jsonOrNull)
                        }
                      />
                    )}
                  </div>
                ))}
              </div>
            )}
          </section>

          {/* Online Add / Upgrade Component */}
          <section className="mc-chest-well space-y-2.5 p-3.5">
            <div className="flex items-center gap-1.5 text-xs font-black text-[#1a1a1a]">
              <McSpriteIcon name="iron_pickaxe" size={15} />
              <span>添加或更换加载器</span>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {ATTACHABLE_LOADERS.map((l) => (
                <button
                  key={l.id}
                  type="button"
                  onClick={() => setSelectedLoader(l.id)}
                  className={`mc-chest-chip px-3 py-1 text-xs font-extrabold ${
                    selectedLoader === l.id ? "is-active" : ""
                  }`}
                >
                  {l.label}
                </button>
              ))}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <div className="min-w-[220px] flex-1">
                {loaderVersionsQuery.isLoading ? (
                  <div className="mc-slab-inset flex items-center gap-2 px-3 py-1.5 text-xs font-bold text-[#404040]">
                    <Loader2 className="h-3.5 w-3.5 animate-spin text-[#2a641c]" />
                    <span>加载中...</span>
                  </div>
                ) : loaderVersionsQuery.isError ? (
                  <div className="flex items-center justify-between gap-2 border-2 border-[#6e1f1f] bg-[#ebc8c8] px-3 py-1.5 text-xs font-bold text-[#4a1212]">
                    <span>获取版本列表失败。</span>
                    <button
                      type="button"
                      onClick={() => void loaderVersionsQuery.refetch()}
                      className="mc-chest-btn px-2 py-0.5 text-[11px] font-extrabold"
                    >
                      重试
                    </button>
                  </div>
                ) : loaderVersionsQuery.data &&
                  loaderVersionsQuery.data.length > 0 ? (
                  <select
                    value={selectedVersion}
                    onChange={(e) => setSelectedVersion(e.target.value)}
                    className="mc-chest-input w-full cursor-pointer px-3 py-1.5 font-mono text-xs font-bold outline-none"
                  >
                    {loaderVersionsQuery.data.map((v) => (
                      <option key={v.version} value={v.version}>
                        {v.version}
                        {v.recommended ? "  ★ 推荐" : ""}
                      </option>
                    ))}
                  </select>
                ) : (
                  <div className="border-2 border-[#784f0d] bg-[#e6d5a7] px-3 py-1.5 text-xs font-bold text-[#4a2e04]">
                    暂无可用版本
                  </div>
                )}
              </div>

              <button
                type="button"
                disabled={busyAction !== null || !selectedVersion}
                onClick={handleAttach}
                className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black"
              >
                {busyAction === "attach" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Plus className="h-3.5 w-3.5" />
                )}
                <span>安装</span>
              </button>
            </div>
          </section>

          {/* Advanced Mode LWJGL Version Switcher */}
          {geekMode && (
            <ComponentLwjglSwitcher
              lwjglDraft={lwjglDraft}
              busy={busyAction !== null}
              onChangeDraft={setLwjglDraft}
              onSwitchLwjgl={(targetVer) => void handleSwitchLwjgl(targetVer)}
            />
          )}

          {/* Local Offline Installer JAR */}
          <section className="mc-chest-well space-y-2.5 p-3.5">
            <div className="flex items-center gap-1.5 text-xs font-black text-[#1a1a1a]">
              <McSpriteIcon name="hopper" size={15} />
              <span>从本地安装包导入（Forge / NeoForge / OptiFine）</span>
            </div>
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={localJarPath}
                onChange={(e) => setLocalJarPath(e.target.value)}
                placeholder="输入本地 .jar 安装包路径"
                className="mc-chest-input min-w-[240px] flex-1 px-3 py-1.5 font-mono text-xs outline-none placeholder:text-[#9a9a9a]"
              />
              <button
                type="button"
                disabled={busyAction !== null || !localJarPath.trim()}
                onClick={handleInstallLocalJar}
                className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black"
              >
                {busyAction === "local-jar" ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <McSpriteIcon name="hopper" size={14} />
                )}
                <span>导入</span>
              </button>
            </div>
          </section>
        </div>

        <footer className="flex justify-end border-t-2 border-[#555555] bg-[#c6c6c6] px-4 py-2.5 shadow-[inset_0_2px_0_0_#ffffff]">
          <button
            type="button"
            disabled={busyAction !== null}
            onClick={onClose}
            className="mc-chest-btn px-4 py-1.5 text-xs font-extrabold"
          >
            关闭
          </button>
        </footer>
      </div>
    </section>
  );
}
