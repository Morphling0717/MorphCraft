import { AlertTriangle, Loader2 } from "lucide-react";

import type { InstanceDto_Serialize } from "../bindings";
import { useModalEscape } from "../stores/uiStore";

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
  useModalEscape("confirm-delete-instance", 50, Boolean(instance), !deleting, onCancel);

  if (!instance) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/75 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="w-full max-w-md rounded-2xl border border-rose-500/35 bg-slate-900 p-6 shadow-2xl">
        <div className="flex items-start gap-3">
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl bg-rose-500/15 text-rose-400">
            <AlertTriangle className="h-5 w-5" />
          </div>
          <div>
            <h2 className="text-base font-semibold text-slate-100">删除版本</h2>
            <p className="mt-1 text-xs leading-relaxed text-slate-300">
              确定要删除 <strong>{instance.name}</strong>（MC {instance.mcVersion}）吗？
            </p>
          </div>
        </div>
        <div className="mt-4 rounded-xl border border-emerald-500/25 bg-emerald-500/10 p-3 text-xs text-emerald-200">
          删除前会自动备份存档到 <code className="font-mono">rescued_saves/</code>。
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            disabled={deleting}
            onClick={onCancel}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800"
          >
            取消
          </button>
          <button
            type="button"
            disabled={deleting}
            onClick={() => onConfirm(instance)}
            className="flex items-center gap-1.5 rounded-xl bg-rose-500 px-4 py-2 text-xs font-semibold text-white hover:bg-rose-400 disabled:opacity-50"
          >
            {deleting && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
            确认删除
          </button>
        </div>
      </div>
    </div>
  );
}
