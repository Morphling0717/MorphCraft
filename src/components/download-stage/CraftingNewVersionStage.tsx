import { X } from "lucide-react";

import { useModalEscape } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { GameVersionInstallPane } from "./GameVersionInstallPane";

interface CraftingNewVersionStageProps {
  onClose: () => void;
  onCreatedInstance: (newInstanceId: string) => void;
  onOpenModpackLocal: () => void;
}

export function CraftingNewVersionStage({
  onClose,
  onCreatedInstance,
  onOpenModpackLocal,
}: CraftingNewVersionStageProps) {
  useModalEscape("crafting-new-version-stage", 50, true, true, onClose);

  return (
    <section
      className="mc-chest-stage mc-pixel-scope"
      role="dialog"
      aria-label="新建版本"
    >
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex flex-wrap items-center justify-between gap-2 px-3.5 py-2">
          <div className="flex items-center gap-2">
            <McSpriteIcon name="crafting_table" size={18} />
            <span className="text-sm font-black tracking-tight text-[#262626]">
              新建版本
            </span>
          </div>

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={onOpenModpackLocal}
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
            >
              <McSpriteIcon name="hopper" size={14} />
              <span>导入整合包</span>
            </button>

            <button
              type="button"
              onClick={onClose}
              aria-label="关闭"
              title="关闭 (Esc)"
              className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </header>

        <div className="flex min-h-0 flex-1 flex-col p-3">
          <GameVersionInstallPane onCreatedInstance={onCreatedInstance} />
        </div>
      </div>
    </section>
  );
}
