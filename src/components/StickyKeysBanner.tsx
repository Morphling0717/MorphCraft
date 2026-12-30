import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Keyboard } from "lucide-react";

import { commands } from "../bindings";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";

interface Props {
  visible: boolean;
}

export function StickyKeysBanner({ visible }: Props) {
  const queryClient = useQueryClient();
  const dismissStickyKeysBanner = useUiStore((s) => s.dismissStickyKeysBanner);
  const showError = useUiStore((s) => s.showError);
  const [disablingStickyKeys, setDisablingStickyKeys] = useState(false);

  if (!visible) return null;

  const handleQuickDisableStickyKeys = async () => {
    setDisablingStickyKeys(true);
    try {
      const ok = await commands.setStickyKeysHotkeyCmd(false);
      await queryClient.invalidateQueries({ queryKey: ["input-guard-status"] });
      if (!ok) {
        showError({
          code: "E_STICKY_KEYS",
          title: "无法修改粘滞键设置",
          message: "未能修改 Windows 粘滞键快捷键状态，可能被系统策略限制。",
          suggestion: "可在 Windows「设置 → 辅助功能 → 键盘」中手动关闭。",
          technicalDetail: null,
          recoverable: true,
        });
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setDisablingStickyKeys(false);
    }
  };

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-amber-500/35 bg-amber-500/10 px-4 py-2.5 text-xs text-amber-100">
      <div className="flex items-center gap-2">
        <Keyboard className="h-4 w-4 shrink-0 text-amber-400" />
        <span>已开启 Windows 粘滞键，连按 5 次 Shift 可能切出游戏。</span>
      </div>
      <div className="flex items-center gap-2">
        <button
          type="button"
          disabled={disablingStickyKeys}
          onClick={handleQuickDisableStickyKeys}
          className="rounded-lg bg-amber-400 px-3 py-1 text-xs font-bold text-slate-950 hover:bg-amber-300 disabled:opacity-40"
        >
          {disablingStickyKeys ? "关闭中..." : "关闭粘滞键"}
        </button>
        <button
          type="button"
          onClick={dismissStickyKeysBanner}
          className="rounded-lg border border-amber-500/35 px-2.5 py-1 text-xs text-amber-200 hover:bg-amber-500/20"
        >
          忽略
        </button>
      </div>
    </div>
  );
}
