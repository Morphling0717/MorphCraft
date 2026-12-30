import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  ExternalLink,
  FolderOpen,
  Keyboard,
  Loader2,
  Save,
  SlidersHorizontal,
  Sparkles,
  UserCheck,
  X,
} from "lucide-react";

import { commands, type CreatedShortcutDto, type InstanceDto_Serialize } from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import {
  normalizeGcPreset,
  normalizeImeGuardPolicy,
  normalizePostExitPolicy,
} from "../utils/formatLabels";
import { InstanceGeekOptionsSection } from "./instance-settings/InstanceGeekOptionsSection";
import { MemoryAndJavaSection } from "./instance-settings/MemoryAndJavaSection";

interface Props {
  instance: InstanceDto_Serialize;
  onClose: () => void;
}

const FOLDER_SHORTCUTS: { label: string; subfolder: string | null }[] = [
  { label: "游戏目录", subfolder: null },
  { label: "Mod", subfolder: "mods" },
  { label: "存档", subfolder: "saves" },
  { label: "资源包", subfolder: "resourcepacks" },
  { label: "光影", subfolder: "shaderpacks" },
  { label: "日志", subfolder: "logs" },
  { label: "崩溃报告", subfolder: "crash-reports" },
];

export function InstanceSettingsModal({ instance, onClose }: Props) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);

  const [memoryMode, setMemoryMode] = useState<"auto" | "manual">(
    instance.jvmMemoryMode === "manual" ? "manual" : "auto",
  );
  const [manualMaxMb, setManualMaxMb] = useState<number>(instance.jvmMaxMb ?? 4096);
  const [manualMaxMbDraft, setManualMaxMbDraft] = useState<string>(
    String(instance.jvmMaxMb ?? 4096),
  );
  const [javaOverride, setJavaOverride] = useState<string>(instance.javaOverridePath ?? "");
  const [gpuPreference, setGpuPreference] = useState<string>(
    instance.gpuPreference === "system" ? "system" : "high_performance",
  );
  const [extraJvmArgs, setExtraJvmArgs] = useState<string>(instance.extraJvmArgs ?? "");

  const [boundAccountId, setBoundAccountId] = useState<string>(instance.boundAccountId ?? "");
  const [imeGuardPolicy, setImeGuardPolicy] = useState<string>(
    normalizeImeGuardPolicy(instance.imeGuardPolicy),
  );
  const [jvmGcPreset, setJvmGcPreset] = useState<string>(normalizeGcPreset(instance.jvmGcPreset));
  const [preLoadHook, setPreLoadHook] = useState<string>(instance.preLoadHook ?? "");
  const [preLaunchHook, setPreLaunchHook] = useState<string>(instance.preLaunchHook ?? "");
  const [wrapperCommand, setWrapperCommand] = useState<string>(instance.wrapperCommand ?? "");
  const [postExitHook, setPostExitHook] = useState<string>(instance.postExitHook ?? "");
  const [postExitPolicy, setPostExitPolicy] = useState<string>(
    normalizePostExitPolicy(instance.postExitPolicy),
  );

  const [shortcutServer, setShortcutServer] = useState<string>("");
  const [shortcutWorld, setShortcutWorld] = useState<string>("");
  const [creatingShortcut, setCreatingShortcut] = useState(false);
  const [createdShortcut, setCreatedShortcut] = useState<CreatedShortcutDto | null>(null);
  const [installingImeMod, setInstallingImeMod] = useState(false);
  const [imeNotice, setImeNotice] = useState<string | null>(null);

  const [saving, setSaving] = useState(false);
  const [savedNotice, setSavedNotice] = useState<string | null>(null);

  const memQuery = useQuery({
    queryKey: ["system-memory"],
    queryFn: () => commands.getSystemMemoryInfo(),
  });
  const javaQuery = useQuery({
    queryKey: ["java-runtimes"],
    queryFn: () => commands.scanLocalJavas(),
  });
  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
  });
  const inputGuardQuery = useQuery({
    queryKey: ["input-guard-status", instance.id],
    queryFn: () => commands.getInputGuardStatusCmd(instance.id),
  });
  const cliPreviewQuery = useQuery({
    queryKey: ["cli-preview", instance.id, shortcutServer, shortcutWorld],
    queryFn: () =>
      commands.getCliLaunchCommandPreviewCmd(
        instance.id,
        shortcutServer.trim() || null,
        shortcutWorld.trim() || null,
        false,
      ),
    enabled: geekMode,
  });

  useModalEscape(
    "instance-settings-modal",
    50,
    true,
    !saving && !creatingShortcut && !installingImeMod,
    onClose,
  );

  const handleSave = async () => {
    setSaving(true);
    setSavedNotice(null);
    let anyPersisted = false;
    try {
      const parsedDraft = Number.parseInt(manualMaxMbDraft.trim(), 10);
      const effectiveMb = Number.isFinite(parsedDraft) ? parsedDraft : manualMaxMb;
      const clampedMb =
        memoryMode === "manual" ? Math.max(512, Math.min(65536, Math.round(effectiveMb))) : null;
      if (clampedMb !== null) {
        setManualMaxMb(clampedMb);
        setManualMaxMbDraft(String(clampedMb));
      }
      const normalizedJava = javaOverride.trim() || null;
      const normalizedGc = normalizeGcPreset(jvmGcPreset);
      const normalizedIme = normalizeImeGuardPolicy(imeGuardPolicy);
      const normalizedPostExit = normalizePostExitPolicy(postExitPolicy);
      await commands.updateInstanceSettings(
        instance.id,
        normalizedJava,
        memoryMode,
        clampedMb,
        extraJvmArgs.trim() || null,
        gpuPreference,
      );
      anyPersisted = true;
      await commands.updateInstanceGeekSettingsCmd({
        instanceId: instance.id,
        boundAccountId: boundAccountId.trim() || null,
        imeGuardPolicy: normalizedIme,
        jvmGcPreset: normalizedGc,
        preLoadHook: preLoadHook.trim() || null,
        preLaunchHook: preLaunchHook.trim() || null,
        wrapperCommand: wrapperCommand.trim() || null,
        postExitHook: postExitHook.trim() || null,
        postExitPolicy: normalizedPostExit,
      });
      setSavedNotice("设置已保存。");
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      if (anyPersisted) {
        await queryClient.invalidateQueries({ queryKey: ["instances"] });
      }
      setSaving(false);
    }
  };

  const handleOpenFolder = async (subfolder: string | null) => {
    try {
      await commands.openInstanceFolder(instance.id, subfolder);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  const handleCreateShortcut = async () => {
    setCreatingShortcut(true);
    setCreatedShortcut(null);
    try {
      const res = await commands.createInstanceDesktopShortcutCmd({
        instanceId: instance.id,
        serverAddr: shortcutServer.trim() || null,
        worldName: shortcutWorld.trim() || null,
      });
      setCreatedShortcut(res);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setCreatingShortcut(false);
    }
  };

  const handleInstallImeMod = async () => {
    setInstallingImeMod(true);
    setImeNotice(null);
    try {
      const msg = await commands.installRecommendedImeModCmd(instance.id);
      setImeNotice(msg);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["input-guard-status", instance.id] }),
        queryClient.invalidateQueries({ queryKey: ["instance-content", instance.id] }),
      ]);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setInstallingImeMod(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[90vh] w-full max-w-2xl flex-col rounded-2xl border border-slate-800 bg-slate-900 shadow-2xl">
        <div className="flex items-center justify-between border-b border-slate-800 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <SlidersHorizontal className="h-5 w-5 text-emerald-400" />
            <div>
              <h2 className="text-base font-semibold text-slate-100">
                版本设置 · {instance.name}
              </h2>
              <p className="font-mono text-[11px] text-slate-400">
                Minecraft {instance.mcVersion}
              </p>
            </div>
          </div>
          <button
            type="button"
            disabled={saving || creatingShortcut || installingImeMod}
            onClick={onClose}
            className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
            aria-label="关闭"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-5 overflow-y-auto p-6">
          {savedNotice && (
            <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
              {savedNotice}
            </div>
          )}

          <MemoryAndJavaSection
            memoryMode={memoryMode}
            onChangeMemoryMode={setMemoryMode}
            manualMaxMb={manualMaxMb}
            manualMaxMbDraft={manualMaxMbDraft}
            onChangeManualMaxMb={(mb, draft) => {
              setManualMaxMb(mb);
              setManualMaxMbDraft(draft);
            }}
            hasInitialManualMax={Boolean(instance.jvmMaxMb)}
            memInfo={memQuery.data}
            javaOverride={javaOverride}
            onChangeJavaOverride={setJavaOverride}
            javaRuntimes={javaQuery.data}
          />

          <section className="grid grid-cols-1 gap-3 rounded-2xl border border-slate-800 bg-slate-950/60 p-4 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 flex items-center gap-1.5 text-xs font-semibold text-slate-200">
                <UserCheck className="h-3.5 w-3.5 text-emerald-400" />
                独立账号
              </label>
              <select
                value={boundAccountId}
                onChange={(e) => setBoundAccountId(e.target.value)}
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
              >
                <option value="">跟随当前账号</option>
                {accountsQuery.data?.map((acc) => (
                  <option key={acc.id} value={acc.id}>
                    {acc.username}（
                    {acc.accountType === "microsoft"
                      ? "正版"
                      : acc.accountType === "yggdrasil"
                        ? "外置"
                        : "离线"}
                    ）
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label className="mb-1.5 block text-xs font-semibold text-slate-200">显卡选择</label>
              <select
                value={gpuPreference}
                onChange={(e) => setGpuPreference(e.target.value)}
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
              >
                <option value="high_performance">独立显卡（推荐）</option>
                <option value="system">系统默认</option>
              </select>
            </div>
          </section>

          <section className="space-y-2.5 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
                <Keyboard className="h-4 w-4 text-cyan-400" />
                输入法自动切英文
              </div>
              {inputGuardQuery.data?.instanceHasIngameImeMod ? (
                <span className="flex items-center gap-1 rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-[11px] text-emerald-300">
                  <CheckCircle2 className="h-3 w-3" />
                  已安装 {inputGuardQuery.data.detectedImeModName}
                </span>
              ) : (
                instance.primaryLoader.toLowerCase() !== "vanilla" && (
                  <button
                    type="button"
                    disabled={installingImeMod}
                    onClick={handleInstallImeMod}
                    className="flex items-center gap-1 rounded-lg border border-cyan-500/40 bg-cyan-500/15 px-2.5 py-1 text-[11px] font-medium text-cyan-200 hover:bg-cyan-500/25 disabled:opacity-40"
                  >
                    {installingImeMod ? (
                      <Loader2 className="h-3 w-3 animate-spin" />
                    ) : (
                      <Sparkles className="h-3 w-3" />
                    )}
                    安装 IMBlocker
                  </button>
                )
              )}
            </div>
            <select
              value={imeGuardPolicy}
              onChange={(e) => setImeGuardPolicy(e.target.value)}
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
            >
              <option value="auto">自动（推荐）</option>
              <option value="force_en">始终切换为英文</option>
              <option value="off">关闭</option>
            </select>
            {imeNotice && (
              <div className="rounded-lg border border-emerald-500/35 bg-emerald-500/10 px-3 py-2 text-[11px] text-emerald-200">
                {imeNotice}
              </div>
            )}
          </section>

          <section className="space-y-2.5 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
              <ExternalLink className="h-4 w-4 text-emerald-400" />
              桌面快捷方式
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <input
                type="text"
                value={shortcutServer}
                onChange={(e) => setShortcutServer(e.target.value)}
                placeholder="直连服务器地址（可选）"
                className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
              />
              <input
                type="text"
                value={shortcutWorld}
                onChange={(e) => setShortcutWorld(e.target.value)}
                placeholder="直进存档名称（可选，1.20+）"
                className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-emerald-500 focus:outline-none"
              />
            </div>
            <div className="flex justify-end">
              <button
                type="button"
                disabled={creatingShortcut}
                onClick={handleCreateShortcut}
                className="flex items-center gap-1.5 rounded-xl border border-emerald-500/45 bg-emerald-500/15 px-3.5 py-1.5 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
              >
                {creatingShortcut ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <ExternalLink className="h-3.5 w-3.5" />
                )}
                创建快捷方式
              </button>
            </div>
            {createdShortcut && (
              <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 p-3 font-mono text-[11px] text-emerald-200">
                <div>已创建：{createdShortcut.shortcutPath}</div>
              </div>
            )}
          </section>

          {geekMode && (
            <InstanceGeekOptionsSection
              jvmGcPreset={jvmGcPreset}
              onChangeJvmGcPreset={setJvmGcPreset}
              extraJvmArgs={extraJvmArgs}
              onChangeExtraJvmArgs={setExtraJvmArgs}
              preLoadHook={preLoadHook}
              onChangePreLoadHook={setPreLoadHook}
              preLaunchHook={preLaunchHook}
              onChangePreLaunchHook={setPreLaunchHook}
              wrapperCommand={wrapperCommand}
              onChangeWrapperCommand={setWrapperCommand}
              postExitHook={postExitHook}
              onChangePostExitHook={setPostExitHook}
              postExitPolicy={postExitPolicy}
              onChangePostExitPolicy={setPostExitPolicy}
              cliPreviewCommand={cliPreviewQuery.data}
            />
          )}

          <section className="space-y-2.5 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
              <FolderOpen className="h-4 w-4 text-amber-400" />
              打开文件夹
            </div>
            <div className="flex flex-wrap gap-2">
              {FOLDER_SHORTCUTS.map((item) => (
                <button
                  key={item.label}
                  type="button"
                  onClick={() => handleOpenFolder(item.subfolder)}
                  className="rounded-xl border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs text-slate-200 transition hover:border-amber-500/45 hover:bg-slate-800"
                >
                  {item.label}
                </button>
              ))}
            </div>
          </section>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-800 px-6 py-4">
          <button
            type="button"
            disabled={saving || creatingShortcut || installingImeMod}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            关闭
          </button>
          <button
            type="button"
            disabled={saving || creatingShortcut || installingImeMod}
            onClick={handleSave}
            className="flex items-center gap-1.5 rounded-xl bg-emerald-500 px-4 py-2 text-xs font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
          >
            {saving ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Save className="h-3.5 w-3.5" />
            )}
            保存设置
          </button>
        </div>
      </div>
    </div>
  );
}
