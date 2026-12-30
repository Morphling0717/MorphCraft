import { useEffect, useRef } from "react";
import { AlertOctagon, AlertTriangle, X } from "lucide-react";
import { useModalEscape, useUiStore } from "../stores/uiStore";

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
      className="fixed inset-0 z-[100] flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div
        className={`w-full max-w-lg rounded-2xl border bg-slate-900 p-6 shadow-2xl ${
          isFriendlyNotice ? "border-amber-500/40" : "border-rose-500/40"
        }`}
      >
        <div className="flex items-start justify-between gap-4">
          <div className="flex items-center gap-3">
            <div
              className={`flex h-10 w-10 shrink-0 items-center justify-center rounded-xl ${
                isFriendlyNotice
                  ? "bg-amber-500/15 text-amber-400"
                  : "bg-rose-500/15 text-rose-400"
              }`}
            >
              {isFriendlyNotice ? (
                <AlertTriangle className="h-5 w-5" />
              ) : (
                <AlertOctagon className="h-5 w-5" />
              )}
            </div>
            <div>
              <div className="flex items-center gap-2">
                <h2 className="text-base font-semibold text-slate-100">{activeError.title}</h2>
              </div>
            </div>
          </div>
          <button
            type="button"
            onClick={clearError}
            className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            aria-label="关闭弹窗"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <p className="mt-4 text-sm leading-relaxed text-slate-200">{activeError.message}</p>

        {activeError.suggestion && (
          <div className="mt-3 rounded-xl border border-emerald-500/25 bg-emerald-500/10 p-3 text-xs text-emerald-200">
            <span className="font-semibold">建议：</span>
            {activeError.suggestion}
          </div>
        )}

        {geekMode && activeError.technicalDetail && (
          <pre className="mt-3 max-h-32 overflow-auto rounded-xl border border-slate-800 bg-slate-950 p-3 font-mono text-[11px] text-slate-400">
            {activeError.technicalDetail}
          </pre>
        )}

        <div className="mt-5 flex justify-end">
          <button
            ref={confirmButtonRef}
            type="button"
            onClick={clearError}
            className="rounded-xl bg-slate-100 px-4 py-2 text-sm font-medium text-slate-950 hover:bg-white focus:outline-none focus:ring-2 focus:ring-emerald-400"
          >
            确定
          </button>
        </div>
      </div>
    </div>
  );
}
