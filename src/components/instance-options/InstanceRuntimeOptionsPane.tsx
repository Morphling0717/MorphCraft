import { useMemo, useState } from "react";

import type {
  AccountDto_Serialize,
  InputGuardStatusDto,
  JavaRuntimeInfo,
  SystemMemoryRecommendation,
} from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  type PixelBarSegment,
  VanillaOptionSlider,
  VanillaOptionToggleButton,
  VanillaPixelSegmentedBar,
  VanillaRedstoneCircuitBar,
} from "../options-stage/VanillaOptionWidgets";

const IME_CYCLE: Array<{ id: string; label: string }> = [
  { id: "auto", label: "自动（推荐）" },
  { id: "force_en", label: "始终英文" },
  { id: "off", label: "关闭" },
];

interface InstanceRuntimeOptionsPaneProps {
  primaryLoader: string;
  geekMode: boolean;
  memoryMode: "auto" | "manual";
  onChangeMemoryMode: (mode: "auto" | "manual") => void;
  manualMaxMb: number;
  manualMaxMbDraft: string;
  onChangeManualMaxMb: (mb: number, draft: string) => void;
  hasInitialManualMax: boolean;
  memInfo: SystemMemoryRecommendation | undefined;
  javaOverride: string;
  onChangeJavaOverride: (path: string) => void;
  javaRuntimes: JavaRuntimeInfo[] | undefined;
  boundAccountId: string;
  onChangeBoundAccountId: (id: string) => void;
  accounts: AccountDto_Serialize[] | undefined;
  gpuPreference: string;
  onChangeGpuPreference: (pref: string) => void;
  imeGuardPolicy: string;
  onChangeImeGuardPolicy: (policy: string) => void;
  inputGuard: InputGuardStatusDto | undefined;
  installingImeMod: boolean;
  imeNotice: string | null;
  onInstallImeMod: () => void;
  onJumpToGeekTab: () => void;
}

export function InstanceRuntimeOptionsPane({
  primaryLoader,
  geekMode,
  memoryMode,
  onChangeMemoryMode,
  manualMaxMb,
  manualMaxMbDraft,
  onChangeManualMaxMb,
  hasInitialManualMax,
  memInfo,
  javaOverride,
  onChangeJavaOverride,
  javaRuntimes,
  boundAccountId,
  onChangeBoundAccountId,
  accounts,
  gpuPreference,
  onChangeGpuPreference,
  imeGuardPolicy,
  onChangeImeGuardPolicy,
  inputGuard,
  installingImeMod,
  imeNotice,
  onInstallImeMod,
  onJumpToGeekTab,
}: InstanceRuntimeOptionsPaneProps) {
  const [isCustomJavaSelected, setIsCustomJavaSelected] = useState(false);

  const totalRamMb = memInfo?.totalRamMb ?? 16384;
  const availableRamMb = memInfo?.availableRamMb ?? 8192;
  const recommendedMaxMb = memInfo?.recommendedMaxMb ?? 4096;
  const sliderMaxMb = Math.max(
    4096,
    Math.min(32768, Math.floor((totalRamMb * 0.85) / 256) * 256),
  );

  const effectiveAllocMb =
    memoryMode === "manual" ? manualMaxMb : recommendedMaxMb;

  const memoryOvercommitWarning = useMemo(() => {
    if (memoryMode !== "manual") return null;
    if (manualMaxMb > Math.floor(totalRamMb * 0.75)) {
      return `已超过系统内存 (${totalRamMb} MiB) 的 75%，可能导致卡顿或闪退。`;
    }
    if (manualMaxMb > availableRamMb) {
      return `高于当前可用内存 (${availableRamMb} MiB)，建议调低内存分配。`;
    }
    return null;
  }, [memoryMode, manualMaxMb, totalRamMb, availableRamMb]);

  const memSegments = useMemo<PixelBarSegment[]>(() => {
    const usedMb = Math.max(0, totalRamMb - availableRamMb);
    const allocShown = Math.min(
      Math.max(0, totalRamMb - usedMb),
      effectiveAllocMb,
    );
    const remainMb = Math.max(0, totalRamMb - usedMb - allocShown);
    return [
      {
        key: "used",
        label: "系统已用",
        detail: `${usedMb} MiB`,
        value: usedMb,
        color: "#6d6d6d",
      },
      {
        key: "alloc",
        label: memoryMode === "manual" ? "当前分配" : "自动分配",
        detail: `${effectiveAllocMb} MiB`,
        value: allocShown,
        color: memoryOvercommitWarning ? "#d48a1e" : "#3c8527",
      },
      {
        key: "free",
        label: "剩余空闲",
        detail: `${remainMb} MiB`,
        value: remainMb,
        color: "#2b4d66",
      },
    ];
  }, [
    availableRamMb,
    effectiveAllocMb,
    memoryMode,
    memoryOvercommitWarning,
    totalRamMb,
  ]);

  const knownJavaPaths = useMemo(() => {
    const list = javaRuntimes ?? [];
    return new Set(list.map((rt) => rt.executablePath));
  }, [javaRuntimes]);

  const isCustomJavaPath =
    isCustomJavaSelected ||
    (javaOverride.trim() !== "" && !knownJavaPaths.has(javaOverride.trim()));

  const currentImeLabel =
    IME_CYCLE.find((x) => x.id === imeGuardPolicy)?.label ?? "自动（推荐）";

  const handleToggleMemoryMode = () => {
    if (memoryMode === "auto") {
      onChangeMemoryMode("manual");
      if (!hasInitialManualMax) {
        onChangeManualMaxMb(recommendedMaxMb, String(recommendedMaxMb));
      }
    } else {
      onChangeMemoryMode("auto");
    }
  };

  const handleCycleIme = () => {
    const idx = IME_CYCLE.findIndex((x) => x.id === imeGuardPolicy);
    const next = IME_CYCLE[(idx + 1) % IME_CYCLE.length]!;
    onChangeImeGuardPolicy(next.id);
  };

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      {/* Top Two-Column Vanilla Toggle Bars */}
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <VanillaOptionToggleButton
          label="内存分配"
          valueText={
            memoryMode === "auto"
              ? `自动 (${recommendedMaxMb} MiB)`
              : `手动 (${manualMaxMb} MiB)`
          }
          lit={memoryMode === "auto"}
          icon="experience_bottle"
          valueTone={memoryMode === "auto" ? "green" : "amber"}
          onClick={handleToggleMemoryMode}
        />

        <VanillaOptionToggleButton
          label="显卡选择"
          valueText={
            gpuPreference === "high_performance" ? "独立显卡" : "系统默认"
          }
          lit={gpuPreference === "high_performance"}
          onClick={() =>
            onChangeGpuPreference(
              gpuPreference === "high_performance"
                ? "system"
                : "high_performance",
            )
          }
        />
      </div>

      {/* Vanilla Stone Drag Slider + Live Segmented Memory Gauge */}
      <div className="mc-opt-slot-box space-y-3 p-3.5">
        {memoryMode === "manual" && (
          <div className="flex flex-wrap items-center gap-2.5">
            <div className="min-w-[220px] flex-1">
              <VanillaOptionSlider
                label="最大内存"
                value={Math.min(sliderMaxMb, Math.max(512, manualMaxMb))}
                min={512}
                max={sliderMaxMb}
                step={256}
                unit="MiB"
                warning={Boolean(memoryOvercommitWarning)}
                onChange={(mb) => onChangeManualMaxMb(mb, String(mb))}
              />
            </div>

            <div className="flex items-center gap-1.5">
              <input
                type="number"
                min={512}
                max={65536}
                step={256}
                value={manualMaxMbDraft}
                aria-label="最大内存数值"
                onChange={(e) => {
                  const raw = e.target.value;
                  const parsed = Number.parseInt(raw.trim(), 10);
                  const nextMb =
                    Number.isFinite(parsed) && parsed >= 512
                      ? Math.min(65536, parsed)
                      : manualMaxMb;
                  onChangeManualMaxMb(nextMb, raw);
                }}
                onBlur={() => {
                  const parsed = Number.parseInt(manualMaxMbDraft.trim(), 10);
                  const clamped = Number.isFinite(parsed)
                    ? Math.max(512, Math.min(65536, parsed))
                    : Math.max(512, Math.min(65536, manualMaxMb));
                  onChangeManualMaxMb(clamped, String(clamped));
                }}
                className="mc-opt-input h-10 w-24 px-2.5 text-right font-mono text-xs"
              />
              <span className="mc-opt-shadow-sm font-mono text-xs text-[#cfcfcf]">
                MiB
              </span>
            </div>
          </div>
        )}

        <VanillaPixelSegmentedBar total={totalRamMb} segments={memSegments} />

        {memoryOvercommitWarning && (
          <div className="border-2 border-black bg-[#4d3209] px-3 py-2 text-xs font-bold text-[#ffd36b]">
            {memoryOvercommitWarning}
          </div>
        )}
      </div>

      {/* Java Version & Bound Account Slots */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="mc-opt-slot-box space-y-2 p-3">
          <label className="flex items-center gap-1.5 text-xs font-bold">
            <McSpriteIcon name="experience_bottle" size={16} />
            <span className="mc-opt-shadow">Java 版本</span>
          </label>
          <select
            value={isCustomJavaPath ? "__custom__" : javaOverride.trim()}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "__custom__") {
                setIsCustomJavaSelected(true);
              } else {
                setIsCustomJavaSelected(false);
                onChangeJavaOverride(v);
              }
            }}
            className="mc-opt-input h-9 w-full px-2.5 font-mono text-xs"
          >
            <option value="">自动选择（推荐）</option>
            {javaRuntimes?.map((rt) => (
              <option key={rt.executablePath} value={rt.executablePath}>
                Java {rt.majorVersion} ({rt.javaVersion} · {rt.arch}
                {rt.isManaged ? " · 内置" : ""}) — {rt.executablePath}
              </option>
            ))}
            <option value="__custom__">手动指定路径...</option>
          </select>
          {isCustomJavaPath && (
            <input
              type="text"
              value={javaOverride}
              onChange={(e) => onChangeJavaOverride(e.target.value)}
              placeholder="例如 C:\Program Files\Java\jdk-21\bin\javaw.exe"
              className="mc-opt-input h-9 w-full px-2.5 font-mono text-xs"
            />
          )}
        </div>

        <div className="mc-opt-slot-box space-y-2 p-3">
          <label className="flex items-center gap-1.5 text-xs font-bold">
            <McSpriteIcon name="armor_stand" size={16} />
            <span className="mc-opt-shadow">独立账号</span>
          </label>
          <select
            value={boundAccountId}
            onChange={(e) => onChangeBoundAccountId(e.target.value)}
            className="mc-opt-input h-9 w-full px-2.5 text-xs"
          >
            <option value="">跟随当前账号</option>
            {accounts?.map((acc) => (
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
      </div>

      {/* Input Method Auto-English Row + Optional 1-click IMBlocker Install */}
      <div className="mc-opt-slot-box space-y-2.5 p-3">
        <div className="grid grid-cols-1 items-center gap-2.5 sm:grid-cols-[1fr_auto]">
          <VanillaOptionToggleButton
            label="输入法自动切英文"
            valueText={currentImeLabel}
            lit={imeGuardPolicy !== "off"}
            valueTone={imeGuardPolicy === "off" ? "neutral" : "green"}
            onClick={handleCycleIme}
          />

          {inputGuard?.instanceHasIngameImeMod ? (
            <span className="border-2 border-black bg-[#264c20] px-3 py-2 text-xs font-bold text-[#9dff8f]">
              已安装 {inputGuard.detectedImeModName}
            </span>
          ) : (
            primaryLoader.toLowerCase() !== "vanilla" && (
              <button
                type="button"
                disabled={installingImeMod}
                onClick={onInstallImeMod}
                className="mc-opt-toggle-btn h-10 px-3.5 text-xs font-bold"
              >
                <span className="mc-opt-shadow-sm">
                  {installingImeMod ? "正在安装..." : "安装 IMBlocker"}
                </span>
              </button>
            )
          )}
        </div>

        {imeNotice && (
          <div className="border border-black bg-[#1b3a17] px-2.5 py-1.5 text-xs font-bold text-[#9dff8f]">
            {imeNotice}
          </div>
        )}
      </div>

      {geekMode && (
        <VanillaRedstoneCircuitBar
          powered
          actionLabel="高级选项 →"
          onAction={onJumpToGeekTab}
        />
      )}
    </div>
  );
}
