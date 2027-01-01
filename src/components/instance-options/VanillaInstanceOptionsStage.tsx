import { type CSSProperties, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type CreatedShortcutDto,
  type InstanceDto_Serialize,
  type SystemDiagnosticsDto,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../../stores/uiStore";
import {
  normalizeGcPreset,
  normalizeImeGuardPolicy,
  normalizePostExitPolicy,
} from "../../utils/formatLabels";
import {
  type McIconName,
  McSpriteIcon,
} from "../mc-icons/McSpriteIcon";
import { InstanceFoldersAndShortcutPane } from "./InstanceFoldersAndShortcutPane";
import { InstanceGeekOptionsPane } from "./InstanceGeekOptionsPane";
import { InstanceRuntimeOptionsPane } from "./InstanceRuntimeOptionsPane";

type InstanceOptionsTabId = "runtime" | "folders" | "geek";

interface VanillaInstanceOptionsStageProps {
  instance: InstanceDto_Serialize;
  onClose: () => void;
}

export function VanillaInstanceOptionsStage({
  instance,
  onClose,
}: VanillaInstanceOptionsStageProps) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const dirtDataUrl = useCampStore((s) => s.blockTextures.dirt);

  const [tab, setTab] = useState<InstanceOptionsTabId>("runtime");
  const effectiveTab: InstanceOptionsTabId =
    !geekMode && tab === "geek" ? "runtime" : tab;

  const [memoryMode, setMemoryMode] = useState<"auto" | "manual">(
    instance.jvmMemoryMode === "manual" ? "manual" : "auto",
  );
  const [manualMaxMb, setManualMaxMb] = useState<number>(
    instance.jvmMaxMb ?? 4096,
  );
  const [manualMaxMbDraft, setManualMaxMbDraft] = useState<string>(
    String(instance.jvmMaxMb ?? 4096),
  );
  const [javaOverride, setJavaOverride] = useState<string>(
    instance.javaOverridePath ?? "",
  );
  const [gpuPreference, setGpuPreference] = useState<string>(
    instance.gpuPreference === "system" ? "system" : "high_performance",
  );
  const [extraJvmArgs, setExtraJvmArgs] = useState<string>(
    instance.extraJvmArgs ?? "",
  );

  const [boundAccountId, setBoundAccountId] = useState<string>(
    instance.boundAccountId ?? "",
  );
  const [imeGuardPolicy, setImeGuardPolicy] = useState<string>(
    normalizeImeGuardPolicy(instance.imeGuardPolicy),
  );
  const [jvmGcPreset, setJvmGcPreset] = useState<string>(
    normalizeGcPreset(instance.jvmGcPreset),
  );
  const [preLoadHook, setPreLoadHook] = useState<string>(
    instance.preLoadHook ?? "",
  );
  const [preLaunchHook, setPreLaunchHook] = useState<string>(
    instance.preLaunchHook ?? "",
  );
  const [wrapperCommand, setWrapperCommand] = useState<string>(
    instance.wrapperCommand ?? "",
  );
  const [postExitHook, setPostExitHook] = useState<string>(
    instance.postExitHook ?? "",
  );
  const [postExitPolicy, setPostExitPolicy] = useState<string>(
    normalizePostExitPolicy(instance.postExitPolicy),
  );

  const [shortcutServer, setShortcutServer] = useState<string>("");
  const [shortcutWorld, setShortcutWorld] = useState<string>("");
  const [creatingShortcut, setCreatingShortcut] = useState(false);
  const [createdShortcut, setCreatedShortcut] =
    useState<CreatedShortcutDto | null>(null);
  const [installingImeMod, setInstallingImeMod] = useState(false);
  const [imeNotice, setImeNotice] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const memQuery = useQuery({
    queryKey: ["system-memory"],
    queryFn: () => commands.getSystemMemoryInfo(),
    staleTime: 60_000,
  });
  const javaQuery = useQuery({
    queryKey: ["java-runtimes"],
    queryFn: () => commands.scanLocalJavas(false),
    staleTime: 120_000,
  });
  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
    staleTime: 60_000,
  });
  const inputGuardQuery = useQuery({
    queryKey: ["input-guard-status", instance.id],
    queryFn: () => commands.getInputGuardStatusCmd(instance.id),
    staleTime: 60_000,
  });

  const cliPreviewCommand = useMemo(() => {
    if (!geekMode) return undefined;
    const quoteArg = (arg: string) =>
      /[\s"]/.test(arg) ? `"${arg.replace(/"/g, '\\"')}"` : arg;
    const diag = queryClient.getQueryData<SystemDiagnosticsDto>([
      "system-diagnostics",
    ]);
    const exeBase = diag?.exeDir
      ? `${diag.exeDir.replace(/[\\/]+$/, "")}\\morphcraft.exe`
      : "morphcraft.exe";
    const parts = [quoteArg(exeBase), "--launch", quoteArg(instance.id)];
    const srv = shortcutServer.trim();
    if (srv) parts.push("--server", quoteArg(srv));
    const world = shortcutWorld.trim();
    if (world) parts.push("--world", quoteArg(world));
    return parts.join(" ");
  }, [geekMode, instance.id, queryClient, shortcutServer, shortcutWorld]);

  const isBusy = saving || creatingShortcut || installingImeMod;
  useModalEscape("instance-options-stage", 50, true, !isBusy, onClose);

  const handleSaveAndDone = async () => {
    setSaving(true);
    try {
      const parsedDraft = Number.parseInt(manualMaxMbDraft.trim(), 10);
      const effectiveMb = Number.isFinite(parsedDraft)
        ? parsedDraft
        : manualMaxMb;
      const clampedMb =
        memoryMode === "manual"
          ? Math.max(512, Math.min(65536, Math.round(effectiveMb)))
          : null;
      if (clampedMb !== null) {
        setManualMaxMb(clampedMb);
        setManualMaxMbDraft(String(clampedMb));
      }
      await commands.saveInstanceAllSettingsCmd({
        instanceId: instance.id,
        javaOverridePath: javaOverride.trim() || null,
        jvmMemoryMode: memoryMode,
        jvmMaxMb: clampedMb,
        extraJvmArgs: extraJvmArgs.trim() || null,
        gpuPreference,
        boundAccountId: boundAccountId.trim() || null,
        imeGuardPolicy: normalizeImeGuardPolicy(imeGuardPolicy),
        jvmGcPreset: normalizeGcPreset(jvmGcPreset),
        preLoadHook: preLoadHook.trim() || null,
        preLaunchHook: preLaunchHook.trim() || null,
        wrapperCommand: wrapperCommand.trim() || null,
        postExitHook: postExitHook.trim() || null,
        postExitPolicy: normalizePostExitPolicy(postExitPolicy),
      });
      await queryClient.invalidateQueries({ queryKey: ["instances"] });
      onClose();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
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
        queryClient.invalidateQueries({
          queryKey: ["input-guard-status", instance.id],
        }),
        queryClient.invalidateQueries({
          queryKey: ["instance-content", instance.id],
        }),
      ]);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setInstallingImeMod(false);
    }
  };

  const stageStyle: CSSProperties = dirtDataUrl
    ? ({ "--mc-opt-dirt-url": `url("${dirtDataUrl}")` } as CSSProperties)
    : {};

  const tabs: Array<{
    id: InstanceOptionsTabId;
    label: string;
    icon: McIconName;
    redstone?: boolean;
  }> = [
    { id: "runtime", label: "常规与内存", icon: "comparator" },
    { id: "folders", label: "目录与快捷方式", icon: "chest" },
    ...(geekMode
      ? ([
          {
            id: "geek",
            label: "高级选项",
            icon: "redstone_torch",
            redstone: true,
          },
        ] as const)
      : []),
  ];

  return (
    <section
      className="mc-opt-stage mc-opt-stage-modal mc-pixel-scope pointer-events-auto"
      style={stageStyle}
      role="dialog"
      aria-modal="true"
      aria-label={`版本选项 · ${instance.name}`}
    >
      <header className="mc-opt-dirt-bar shrink-0 px-4 pt-2.5">
        <div className="mb-2 flex flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 items-center gap-2">
            <McSpriteIcon name="comparator" size={18} />
            <h1 className="mc-opt-shadow truncate text-sm font-black tracking-wide text-white">
              版本选项 · {instance.name}
            </h1>
            <span className="border border-black bg-[#383838] px-1.5 py-0.5 font-mono text-[11px] text-[#dedede]">
              MC {instance.mcVersion}
            </span>
          </div>
          <span className="mc-opt-shadow-sm font-mono text-[11px] text-[#c8c8c8]">
            Esc 取消返回
          </span>
        </div>

        <nav className="flex flex-wrap items-end gap-1.5" aria-label="版本选项分类">
          {tabs.map((t) => {
            const active = effectiveTab === t.id;
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => setTab(t.id)}
                className={`mc-opt-tab text-xs font-extrabold ${
                  active ? "is-active" : ""
                } ${t.redstone ? "is-redstone-active" : ""}`}
              >
                <McSpriteIcon name={t.icon} size={15} />
                <span className="mc-opt-shadow-sm">{t.label}</span>
              </button>
            );
          })}
        </nav>
      </header>

      <div className="mc-opt-scroll-well mc-scrollbar px-5 py-5">
        {effectiveTab === "runtime" && (
          <InstanceRuntimeOptionsPane
            primaryLoader={instance.primaryLoader}
            geekMode={geekMode}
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
            boundAccountId={boundAccountId}
            onChangeBoundAccountId={setBoundAccountId}
            accounts={accountsQuery.data}
            gpuPreference={gpuPreference}
            onChangeGpuPreference={setGpuPreference}
            imeGuardPolicy={imeGuardPolicy}
            onChangeImeGuardPolicy={setImeGuardPolicy}
            inputGuard={inputGuardQuery.data}
            installingImeMod={installingImeMod}
            imeNotice={imeNotice}
            onInstallImeMod={() => void handleInstallImeMod()}
            onJumpToGeekTab={() => setTab("geek")}
          />
        )}

        {effectiveTab === "folders" && (
          <InstanceFoldersAndShortcutPane
            shortcutServer={shortcutServer}
            onChangeShortcutServer={setShortcutServer}
            shortcutWorld={shortcutWorld}
            onChangeShortcutWorld={setShortcutWorld}
            creatingShortcut={creatingShortcut}
            createdShortcut={createdShortcut}
            onCreateShortcut={() => void handleCreateShortcut()}
            onOpenFolder={(sub) => void handleOpenFolder(sub)}
          />
        )}

        {effectiveTab === "geek" && geekMode && (
          <InstanceGeekOptionsPane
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
            cliPreviewCommand={cliPreviewCommand}
          />
        )}
      </div>

      <footer className="mc-opt-dirt-bar flex shrink-0 items-center justify-center gap-3 px-4 py-2.5">
        <button
          type="button"
          disabled={isBusy}
          onClick={onClose}
          className="mc-opt-toggle-btn flex h-9 w-40 items-center justify-center px-4 text-xs font-bold"
        >
          <span className="mc-opt-shadow">取消</span>
        </button>

        <button
          type="button"
          disabled={isBusy}
          onClick={() => void handleSaveAndDone()}
          className="mc-opt-toggle-btn flex h-9 w-52 items-center justify-center px-5 text-xs font-black"
        >
          <span className="mc-opt-shadow text-[#7aff6b]">
            {saving ? "保存中..." : "保存并完成"}
          </span>
        </button>
      </footer>
    </section>
  );
}
