import { useMemo, useState } from "react";
import { AlertTriangle, Coffee, Cpu } from "lucide-react";

import type { JavaRuntimeInfo, SystemMemoryRecommendation } from "../../bindings";

interface Props {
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
}

export function MemoryAndJavaSection({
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
}: Props) {
  const [isCustomJavaSelected, setIsCustomJavaSelected] = useState(false);

  const totalRamMb = memInfo?.totalRamMb ?? 16384;
  const availableRamMb = memInfo?.availableRamMb ?? 8192;
  const recommendedMaxMb = memInfo?.recommendedMaxMb ?? 4096;
  const sliderMaxMb = Math.max(4096, Math.min(32768, Math.floor((totalRamMb * 0.85) / 256) * 256));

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

  const knownJavaPaths = useMemo(() => {
    const list = javaRuntimes ?? [];
    return new Set(list.map((rt) => rt.executablePath));
  }, [javaRuntimes]);

  const isCustomJavaPath =
    isCustomJavaSelected ||
    (javaOverride.trim() !== "" && !knownJavaPaths.has(javaOverride.trim()));

  return (
    <>
      <section className="space-y-3 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
            <Cpu className="h-4 w-4 text-emerald-400" />
            内存分配
          </div>
          {memInfo && (
            <span className="font-mono text-[11px] text-slate-400">
              总计 {totalRamMb} MiB · 可用 {availableRamMb} MiB
            </span>
          )}
        </div>

        <div className="grid grid-cols-2 gap-2">
          <button
            type="button"
            onClick={() => onChangeMemoryMode("auto")}
            className={`rounded-xl border px-3 py-2 text-left text-xs transition ${
              memoryMode === "auto"
                ? "border-emerald-500 bg-emerald-500/15 text-emerald-100"
                : "border-slate-800 bg-slate-900 text-slate-300 hover:border-slate-700"
            }`}
          >
            <div className="font-semibold">自动（推荐）</div>
            <div className="mt-0.5 font-mono text-[11px] text-emerald-300/90">
              {recommendedMaxMb} MiB
            </div>
          </button>
          <button
            type="button"
            onClick={() => {
              onChangeMemoryMode("manual");
              if (!hasInitialManualMax) {
                onChangeManualMaxMb(recommendedMaxMb, String(recommendedMaxMb));
              }
            }}
            className={`rounded-xl border px-3 py-2 text-left text-xs transition ${
              memoryMode === "manual"
                ? "border-cyan-500 bg-cyan-500/15 text-cyan-100"
                : "border-slate-800 bg-slate-900 text-slate-300 hover:border-slate-700"
            }`}
          >
            <div className="font-semibold">手动设置</div>
            <div className="mt-0.5 font-mono text-[11px] text-slate-400">{manualMaxMb} MiB</div>
          </button>
        </div>

        {memoryMode === "manual" && (
          <div className="space-y-2 pt-1">
            <div className="flex items-center gap-3">
              <input
                type="range"
                min={512}
                max={sliderMaxMb}
                step={256}
                value={Math.min(sliderMaxMb, Math.max(512, manualMaxMb))}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  onChangeManualMaxMb(v, String(v));
                }}
                className="flex-1 accent-cyan-400"
              />
              <div className="flex items-center gap-1">
                <input
                  type="number"
                  min={512}
                  max={65536}
                  step={256}
                  value={manualMaxMbDraft}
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
                  className="w-24 rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-right font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
                />
                <span className="font-mono text-xs text-slate-400">MiB</span>
              </div>
            </div>
            {memoryOvercommitWarning && (
              <div className="flex items-start gap-2 rounded-xl border border-amber-500/35 bg-amber-500/10 p-2.5 text-[11px] text-amber-200">
                <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-400" />
                <span>{memoryOvercommitWarning}</span>
              </div>
            )}
          </div>
        )}
      </section>

      <section className="space-y-2.5 rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
        <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
          <Coffee className="h-4 w-4 text-cyan-400" />
          Java 版本
        </div>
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
          className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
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
            className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
          />
        )}
      </section>
    </>
  );
}
