import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import { commands } from "../bindings";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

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
    <div className="mc-slab flex flex-wrap items-center justify-between gap-2.5 px-3.5 py-2.5 text-xs text-[#262626]">
      <div className="flex items-center gap-2 font-extrabold">
        <div className="flex h-6 w-6 shrink-0 items-center justify-center border-2 border-black bg-[#b47b1d]">
          <McSpriteIcon name="redstone_torch" size={14} />
        </div>
        <span>已开启 Windows 粘滞键，连按 5 次 Shift 可能切出游戏。</span>
      </div>
      <div className="flex items-center gap-1.5">
        <button
          type="button"
          disabled={disablingStickyKeys}
          onClick={handleQuickDisableStickyKeys}
          className="mc-chest-btn mc-chest-btn-amber px-2.5 py-1 text-xs font-black"
        >
          {disablingStickyKeys ? "关闭中..." : "关闭粘滞键"}
        </button>
        <button
          type="button"
          onClick={dismissStickyKeysBanner}
          className="mc-chest-btn px-2.5 py-1 text-xs font-extrabold"
        >
          忽略
        </button>
      </div>
    </div>
  );
}
