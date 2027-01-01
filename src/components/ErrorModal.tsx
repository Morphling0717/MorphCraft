import { useEffect, useRef } from "react";
import { X } from "lucide-react";

import { useModalEscape, useUiStore } from "../stores/uiStore";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

export function ErrorModal() {
  const activeError = useUiStore((s) => s.activeError);
  const geekMode = useUiStore((s) => s.geekMode);
  const clearError = useUiStore((s) => s.clearError);
  const confirmButtonRef = useRef<HTMLButtonElement | null>(null);

  useModalEscape("error-modal", 100, Boolean(activeError), true, clearError);

  useEffect(() => {
    if (!activeError) return;
    confirmButtonRef.current?.focus();
  }, [activeError]);

  if (!activeError) {
    return null;
  }

  const isFriendlyNotice =
    activeError.code === "E_VALIDATION" ||
    activeError.code === "E_INCOMPATIBLE" ||
    activeError.code === "E_AUTH" ||
    activeError.code === "E_NO_ACCOUNT" ||
    activeError.code === "E_NO_INSTANCE" ||
    activeError.code === "E_NO_TARGET_INSTANCE" ||
    activeError.code === "E_INSTANCE_BUSY" ||
    activeError.code === "E_CANCELED";

  return (
    <div
      className="pointer-events-auto fixed top-10 bottom-0 left-0 z-[90] flex items-center justify-center bg-black/55 p-4"
      style={{ right: "var(--mc-hero-zone-w)" }}
      role="dialog"
      aria-modal="true"
    >
      <div className="mc-slab w-full max-w-lg p-5 text-[#262626]">
        <div className="flex items-start justify-between gap-3 border-b-2 border-[#555555] pb-2.5 shadow-[0_2px_0_0_#ffffff]">
          <div className="flex items-center gap-2.5">
            <div className="mc-face-slot flex h-9 w-9 shrink-0 items-center justify-center">
              <McSpriteIcon
                name={isFriendlyNotice ? "redstone_torch" : "barrier"}
                size={20}
              />
            </div>
            <div>
              <h2 className="text-sm font-black text-[#1a1a1a]">
                {activeError.title}
              </h2>
              {geekMode && activeError.code && (
                <div className="font-mono text-[10px] font-bold text-[#555555]">
                  {activeError.code}
                </div>
              )}
            </div>
          </div>
          <button
            type="button"
            onClick={clearError}
            className="mc-chest-btn flex h-7 w-7 items-center justify-center"
            aria-label="关闭弹窗"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mc-chest-well mt-3.5 p-3 text-xs leading-relaxed font-bold text-[#1f1f1f]">
          {activeError.message}
        </div>

        {activeError.suggestion && (
          <div className="mt-2.5 border-2 border-[#2a641c] bg-[#cfe6c8] p-2.5 text-xs font-bold text-[#194010]">
            <span className="font-black">建议：</span>
            {activeError.suggestion}
          </div>
        )}

        {geekMode && activeError.technicalDetail && (
          <pre className="mc-chest-scrollbar mt-2.5 max-h-32 overflow-auto border-2 border-black bg-black p-2.5 font-mono text-[11px] text-[#e5e5e5]">
            {activeError.technicalDetail}
          </pre>
        )}

        <div className="mt-4 flex justify-end">
          <button
            ref={confirmButtonRef}
            type="button"
            onClick={clearError}
            className="mc-chest-btn mc-chest-btn-primary px-5 py-1.5 text-xs font-black"
          >
            确定
          </button>
        </div>
      </div>
    </div>
  );
}
