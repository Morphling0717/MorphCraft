import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Keyboard, Palette, Sparkles, Wrench } from "lucide-react";

import { commands, type UpdateCheckResultDto_Serialize } from "../../bindings";
import { normalizeCommandError, type ThemePreset, useUiStore } from "../../stores/uiStore";

const THEME_PRESETS: { id: ThemePreset; label: string; swatch: string }[] = [
  { id: "emerald", label: "祖母绿", swatch: "bg-emerald-500" },
  { id: "cyan", label: "天青", swatch: "bg-cyan-500" },
  { id: "amber", label: "琥珀", swatch: "bg-amber-500" },
  { id: "violet", label: "紫晶", swatch: "bg-violet-500" },
];

export function AppearanceAndSystemSection() {
  const queryClient = useQueryClient();
  const themePreset = useUiStore((s) => s.themePreset);
  const geekMode = useUiStore((s) => s.geekMode);
  const reducedMotion = useUiStore((s) => s.reducedMotion);
  const setThemePreset = useUiStore((s) => s.setThemePreset);
  const setGeekMode = useUiStore((s) => s.setGeekMode);
  const setReducedMotion = useUiStore((s) => s.setReducedMotion);
  const showError = useUiStore((s) => s.showError);

  const [togglingStickyKeys, setTogglingStickyKeys] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResultDto_Serialize | null>(null);

  const handleUpdatePrefs = async (nextGeek: boolean, nextReduced: boolean) => {
    const prevGeek = geekMode;
    const prevReduced = reducedMotion;
    setGeekMode(nextGeek);
    setReducedMotion(nextReduced);
    try {
      await commands.setUiPreferences(nextGeek, nextReduced);
      await queryClient.invalidateQueries({ queryKey: ["system-diagnostics"] });
    } catch (err) {
      setGeekMode(prevGeek);
      setReducedMotion(prevReduced);
      showError(normalizeCommandError(err));
    }
  };

  const inputGuardQuery = useQuery({
    queryKey: ["input-guard-status", null],
    queryFn: () => commands.getInputGuardStatusCmd(null),
  });

  const handleSelectThemePreset = async (preset: ThemePreset) => {
    const prev = themePreset;
    setThemePreset(preset);
    try {
      await commands.setUiThemePresetCmd(preset);
    } catch (err) {
      setThemePreset(prev);
      showError(normalizeCommandError(err));
    }
  };

  const handleToggleStickyKeys = async (nextEnabled: boolean) => {
    setTogglingStickyKeys(true);
    try {
      const ok = await commands.setStickyKeysHotkeyCmd(nextEnabled);
      await queryClient.invalidateQueries({ queryKey: ["input-guard-status"] });
      if (!ok) {
        showError({
          code: "E_STICKY_KEYS",
          title: "无法修改粘滞键设置",
          message: "未能修改 Windows 粘滞键快捷键状态，可能被系统权限或组策略限制。",
          suggestion: "可在 Windows「设置 → 辅助功能 → 键盘」中手动调整粘滞键快捷键。",
          technicalDetail: null,
          recoverable: true,
        });
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setTogglingStickyKeys(false);
    }
  };

  const handleCheckUpdate = async () => {
    try {
      const res = await commands.checkAppUpdate();
      setUpdateResult(res);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  return (
    <>
      <section className="rounded-2xl border border-slate-800 bg-slate-900/70 p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="flex items-center gap-2 text-base font-semibold text-slate-100">
            <Palette className="h-5 w-5 text-emerald-400" />
            外观与系统
          </h2>
        </div>

        <div className="mt-4 grid grid-cols-2 gap-2.5 sm:grid-cols-4">
          {THEME_PRESETS.map((p) => {
            const active = themePreset === p.id;
            return (
              <button
                key={p.id}
                type="button"
                onClick={() => void handleSelectThemePreset(p.id)}
                className={`flex items-center gap-2.5 rounded-xl border p-3 text-left transition ${
                  active
                    ? "border-emerald-400/70 bg-slate-800/90 ring-1 ring-emerald-400/35"
                    : "border-slate-800 bg-slate-950/60 hover:border-slate-700"
                }`}
              >
                <span className={`h-4 w-4 shrink-0 rounded-full ${p.swatch}`} />
                <div className="min-w-0 truncate text-xs font-semibold text-slate-100">
                  {p.label}
                </div>
              </button>
            );
          })}
        </div>

        <div className="mt-4 grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <button
            type="button"
            onClick={() => void handleUpdatePrefs(geekMode, !reducedMotion)}
            className="flex items-center justify-between border border-slate-800 bg-slate-950/70 px-4 py-3 text-left text-xs transition hover:border-slate-700"
          >
            <span className="flex items-center gap-2 font-semibold text-slate-200">
              <Sparkles className="h-4 w-4 text-amber-400" />
              <span>开场角色登场与过渡动画</span>
            </span>
            <span
              className={`px-2 py-0.5 font-bold ${
                !reducedMotion
                  ? "bg-emerald-500/20 text-emerald-300"
                  : "bg-slate-800 text-slate-400"
              }`}
            >
              {!reducedMotion ? "已开启" : "已简化"}
            </span>
          </button>

          <button
            type="button"
            onClick={() => void handleUpdatePrefs(!geekMode, reducedMotion)}
            className="flex items-center justify-between border border-slate-800 bg-slate-950/70 px-4 py-3 text-left text-xs transition hover:border-slate-700"
          >
            <span className="flex items-center gap-2 font-semibold text-slate-200">
              <Wrench className="h-4 w-4 text-cyan-400" />
              <span>高级模式（JVM / 节点测速 / 日志）</span>
            </span>
            <span
              className={`px-2 py-0.5 font-bold ${
                geekMode
                  ? "bg-cyan-500/20 text-cyan-300"
                  : "bg-slate-800 text-slate-400"
              }`}
            >
              {geekMode ? "已开启" : "已关闭"}
            </span>
          </button>
        </div>

        {inputGuardQuery.data?.isWindows && (
          <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800 bg-slate-950/70 px-4 py-3 text-xs">
            <div className="flex items-center gap-2 text-slate-300">
              <Keyboard className="h-4 w-4 text-amber-400" />
              <span>
                Windows 粘滞键提示（连按 5 次 Shift）：
                <strong
                  className={
                    inputGuardQuery.data.fiveShiftStickyKeysEnabled
                      ? "ml-1 text-amber-300"
                      : "ml-1 text-emerald-300"
                  }
                >
                  {inputGuardQuery.data.fiveShiftStickyKeysEnabled ? "已开启" : "已关闭"}
                </strong>
              </span>
            </div>
            <button
              type="button"
              disabled={togglingStickyKeys}
              onClick={() =>
                void handleToggleStickyKeys(!inputGuardQuery.data!.fiveShiftStickyKeysEnabled)
              }
              className="rounded-xl border border-amber-500/40 bg-amber-500/15 px-3 py-1.5 text-xs font-medium text-amber-200 hover:bg-amber-500/25 disabled:opacity-40"
            >
              {inputGuardQuery.data.fiveShiftStickyKeysEnabled ? "关闭粘滞键" : "恢复默认"}
            </button>
          </div>
        )}
      </section>

      <section className="rounded-2xl border border-slate-800 bg-slate-900/70 p-6">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-base font-semibold text-slate-100">软件更新</h2>
          <button
            type="button"
            onClick={handleCheckUpdate}
            className="rounded-xl border border-slate-700 bg-slate-950 px-4 py-2 text-xs font-medium text-slate-200 hover:bg-slate-800"
          >
            检查更新
          </button>
        </div>
        {updateResult && (
          <div className="mt-3 rounded-xl border border-slate-800 bg-slate-950 px-4 py-3 text-xs text-slate-300">
            当前版本 <span className="font-mono">{updateResult.currentVersion}</span> ·{" "}
            {updateResult.notes}
          </div>
        )}
      </section>
    </>
  );
}
