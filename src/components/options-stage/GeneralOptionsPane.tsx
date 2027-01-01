import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type MirrorPreference,
  type SystemDiagnosticsDto,
  type UpdateCheckResultDto_Serialize,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  VanillaOptionToggleButton,
  VanillaRedstoneCircuitBar,
} from "./VanillaOptionWidgets";

const MIRROR_CYCLE: MirrorPreference[] = [
  "smartDomestic",
  "officialFirst",
  "officialOnly",
];

function formatMirrorLabel(pref: MirrorPreference): string {
  if (pref === "officialFirst") return "官方优先";
  if (pref === "officialOnly") return "仅官方源";
  return "国内镜像优先";
}

interface GeneralOptionsPaneProps {
  diagnostics: SystemDiagnosticsDto | undefined;
  onJumpToAdvanced: () => void;
  onCloseStage: () => void;
}

export function GeneralOptionsPane({
  diagnostics,
  onJumpToAdvanced,
  onCloseStage,
}: GeneralOptionsPaneProps) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const reducedMotion = useUiStore((s) => s.reducedMotion);
  const setGeekMode = useUiStore((s) => s.setGeekMode);
  const setReducedMotion = useUiStore((s) => s.setReducedMotion);
  const showError = useUiStore((s) => s.showError);

  const campDaylight = useCampStore((s) => s.campDaylight);
  const toggleCampDaylight = useCampStore((s) => s.toggleCampDaylight);
  const replayIntro = useCampStore((s) => s.replayIntro);

  const [togglingStickyKeys, setTogglingStickyKeys] = useState(false);
  const [savingMirror, setSavingMirror] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateResult, setUpdateResult] =
    useState<UpdateCheckResultDto_Serialize | null>(null);

  const inputGuardQuery = useQuery({
    queryKey: ["input-guard-status", null],
    queryFn: () => commands.getInputGuardStatusCmd(null),
  });

  const currentMirror: MirrorPreference =
    diagnostics?.mirrorPreference ?? "smartDomestic";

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

  const handleCycleMirror = async () => {
    const idx = MIRROR_CYCLE.indexOf(currentMirror);
    const next = MIRROR_CYCLE[(idx + 1) % MIRROR_CYCLE.length]!;
    setSavingMirror(true);
    try {
      await commands.setMirrorPreferenceCmd(next);
      await queryClient.invalidateQueries({ queryKey: ["system-diagnostics"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSavingMirror(false);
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
          message:
            "未能修改 Windows 粘滞键快捷键状态，可能被系统权限或组策略限制。",
          suggestion:
            "可在 Windows「设置 → 辅助功能 → 键盘」中手动调整粘滞键快捷键。",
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

  const handleOpenAppDir = async (kind: "data" | "logs") => {
    try {
      await commands.openAppDirectoryCmd(kind, null);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      const res = await commands.checkAppUpdate();
      setUpdateResult(res);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleReplayIntro = () => {
    onCloseStage();
    replayIntro();
  };

  const stickyEnabled =
    inputGuardQuery.data?.fiveShiftStickyKeysEnabled === true;

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <VanillaOptionToggleButton
          label="昼夜天空"
          valueText={campDaylight ? "白天" : "夜晚"}
          lit={campDaylight}
          icon="clock_00"
          valueTone={campDaylight ? "green" : "amber"}
          onClick={toggleCampDaylight}
        />

        <VanillaOptionToggleButton
          label="界面动画"
          valueText={!reducedMotion ? "开启" : "关闭"}
          lit={!reducedMotion}
          onClick={() => void handleUpdatePrefs(geekMode, !reducedMotion)}
        />

        <VanillaOptionToggleButton
          label="下载源"
          valueText={formatMirrorLabel(currentMirror)}
          lit={currentMirror === "smartDomestic"}
          icon="compass_16"
          valueTone={
            currentMirror === "smartDomestic"
              ? "green"
              : currentMirror === "officialFirst"
                ? "amber"
                : "neutral"
          }
          disabled={savingMirror}
          onClick={() => void handleCycleMirror()}
        />

        {inputGuardQuery.data?.isWindows ? (
          <VanillaOptionToggleButton
            label="粘滞键快捷键"
            valueText={stickyEnabled ? "已开启" : "已关闭"}
            lit={!stickyEnabled}
            valueTone={stickyEnabled ? "amber" : "green"}
            disabled={togglingStickyKeys}
            onClick={() => void handleToggleStickyKeys(!stickyEnabled)}
          />
        ) : (
          <VanillaOptionToggleButton
            label="开场动画"
            valueText="点击重播"
            lit={false}
            icon="armor_stand"
            onClick={handleReplayIntro}
          />
        )}

        {inputGuardQuery.data?.isWindows && (
          <VanillaOptionToggleButton
            label="开场动画"
            valueText="点击重播"
            lit={false}
            icon="armor_stand"
            onClick={handleReplayIntro}
          />
        )}

        <VanillaOptionToggleButton
          label="高级设置"
          valueText={geekMode ? "开启" : "关闭"}
          lit={geekMode}
          icon={geekMode ? "redstone_torch" : "redstone_torch_off"}
          onClick={() => void handleUpdatePrefs(!geekMode, reducedMotion)}
        />
      </div>

      <VanillaRedstoneCircuitBar
        powered={geekMode}
        actionLabel="网络与高级 →"
        onAction={onJumpToAdvanced}
      />

      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-bold">
            <McSpriteIcon name="grass_block" size={18} />
            <span className="mc-opt-shadow">
              MorphCraft{" "}
              {diagnostics?.appVersion ? `v${diagnostics.appVersion}` : ""}
            </span>
            {diagnostics && (
              <span className="border border-black bg-[#383838] px-1.5 py-0.5 font-mono text-[10px] text-[#dedede]">
                {diagnostics.storageMode === "portable"
                  ? "便携模式"
                  : "标准安装"}
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => void handleOpenAppDir("data")}
              className="mc-opt-toggle-btn inline-flex h-8 items-center gap-1.5 px-3 text-xs font-bold"
            >
              <McSpriteIcon name="chest" size={15} />
              <span className="mc-opt-shadow-sm">打开数据目录</span>
            </button>

            <button
              type="button"
              onClick={() => void handleOpenAppDir("logs")}
              className="mc-opt-toggle-btn inline-flex h-8 items-center gap-1.5 px-3 text-xs font-bold"
            >
              <McSpriteIcon name="writable_book" size={15} />
              <span className="mc-opt-shadow-sm">打开日志目录</span>
            </button>

            <button
              type="button"
              disabled={checkingUpdate}
              onClick={() => void handleCheckUpdate()}
              className="mc-opt-toggle-btn inline-flex h-8 items-center gap-1.5 px-3 text-xs font-bold"
            >
              <McSpriteIcon name="emerald" size={15} />
              <span className="mc-opt-shadow-sm">
                {checkingUpdate ? "正在检查..." : "检查更新"}
              </span>
            </button>
          </div>
        </div>

        {diagnostics && (
          <div className="truncate border border-black/80 bg-black/55 px-2.5 py-1.5 font-mono text-[11px] text-[#bdbdbd]">
            数据目录: {diagnostics.dataDir}
          </div>
        )}

        {updateResult && (
          <div className="border border-black/80 bg-black/65 px-2.5 py-1.5 text-xs text-[#d6f5cf]">
            当前版本{" "}
            <span className="font-mono font-bold">
              {updateResult.currentVersion}
            </span>{" "}
            · {updateResult.notes}
          </div>
        )}
      </div>
    </div>
  );
}
