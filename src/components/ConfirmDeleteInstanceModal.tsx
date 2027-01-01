import { Loader2 } from "lucide-react";

import type { InstanceDto_Serialize } from "../bindings";
import { useModalEscape } from "../stores/uiStore";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

interface Props {
  instance: InstanceDto_Serialize | null;
  deleting: boolean;
  onCancel: () => void;
  onConfirm: (instance: InstanceDto_Serialize) => void;
}

export function ConfirmDeleteInstanceModal({
  instance,
  deleting,
  onCancel,
  onConfirm,
}: Props) {
  useModalEscape(
    "confirm-delete-instance",
    50,
    Boolean(instance),
    !deleting,
    onCancel,
  );

  if (!instance) return null;

  return (
    <div
      className="pointer-events-auto fixed top-10 bottom-0 left-0 z-[75] flex items-center justify-center bg-black/55 p-4"
      style={{ right: "var(--mc-hero-zone-w)" }}
      role="dialog"
      aria-modal="true"
    >
      <div className="mc-slab w-full max-w-md p-5 text-[#262626]">
        <div className="flex items-start gap-3 border-b-2 border-[#555555] pb-3 shadow-[0_2px_0_0_#ffffff]">
          <div className="mc-face-slot flex h-10 w-10 shrink-0 items-center justify-center">
            <McSpriteIcon name="lava_bucket" size={22} />
          </div>
          <div>
            <h2 className="text-sm font-black text-[#1a1a1a]">删除版本</h2>
            <p className="mt-1 text-xs leading-relaxed font-bold text-[#373737]">
              确定要删除 <strong className="text-[#1a1a1a]">{instance.name}</strong>
              （MC {instance.mcVersion}）吗？
            </p>
          </div>
        </div>

        <div className="mc-chest-well mt-3.5 flex items-center gap-2 p-2.5 text-xs font-bold text-[#1d4d13]">
          <McSpriteIcon name="chest" size={16} />
          <span>
            删除前会自动备份存档到{" "}
            <code className="font-mono font-black">rescued_saves/</code>。
          </span>
        </div>

        <div className="mt-4 flex justify-end gap-2">
          <button
            type="button"
            disabled={deleting}
            onClick={onCancel}
            className="mc-chest-btn px-4 py-1.5 text-xs font-extrabold"
          >
            取消
          </button>
          <button
            type="button"
            disabled={deleting}
            onClick={() => onConfirm(instance)}
            className="mc-chest-btn mc-chest-btn-danger inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black"
          >
            {deleting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <McSpriteIcon name="lava_bucket" size={14} />
            )}
            <span>确认删除</span>
          </button>
        </div>
      </div>
    </div>
  );
}
