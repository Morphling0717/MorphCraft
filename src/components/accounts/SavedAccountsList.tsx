import { useState } from "react";
import { CheckCircle2, Trash2 } from "lucide-react";

import { commands, type AccountDto_Serialize } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";

interface Props {
  accounts: AccountDto_Serialize[] | undefined;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onChanged: () => Promise<void>;
}

export function SavedAccountsList({ accounts, busy, setBusy, onChanged }: Props) {
  const showError = useUiStore((s) => s.showError);
  const [confirmDeleteAccountId, setConfirmDeleteAccountId] = useState<string | null>(null);

  return (
    <section className="space-y-3 lg:col-span-5">
      <div className="flex items-center justify-between">
        <h2 className="text-base font-semibold text-slate-100">账号列表</h2>
        <span className="text-xs text-slate-400">共 {accounts?.length ?? 0} 个</span>
      </div>

      <div className="space-y-2.5">
        {accounts?.length ? (
          accounts.map((acc) => (
            <div
              key={acc.id}
              className={`flex items-center justify-between rounded-2xl border p-4 transition ${
                acc.isDefault
                  ? "border-emerald-500/50 bg-emerald-500/10"
                  : "border-slate-800 bg-slate-900/70 hover:border-slate-700"
              }`}
            >
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="truncate font-semibold text-slate-100">{acc.username}</span>
                  <span className="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] text-slate-300">
                    {acc.accountType === "microsoft"
                      ? "微软正版"
                      : acc.accountType === "yggdrasil"
                        ? "外置登录"
                        : "离线"}
                  </span>
                  {acc.isDefault && (
                    <span className="flex items-center gap-1 text-[11px] text-emerald-400">
                      <CheckCircle2 className="h-3.5 w-3.5" /> 当前
                    </span>
                  )}
                </div>
                <p className="mt-1 truncate font-mono text-[11px] text-slate-400">
                  UUID: {acc.uuid}
                </p>
                {acc.yggdrasilApiRoot && (
                  <p className="mt-0.5 truncate text-[11px] text-cyan-300/80">
                    皮肤站：{acc.yggdrasilApiRoot}
                  </p>
                )}
              </div>

              <div className="ml-3 flex items-center gap-1.5">
                {!acc.isDefault && confirmDeleteAccountId !== acc.id && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={async () => {
                      setBusy(true);
                      try {
                        await commands.setDefaultAccount(acc.id);
                        await onChanged();
                      } catch (err) {
                        showError(normalizeCommandError(err));
                      } finally {
                        setBusy(false);
                      }
                    }}
                    className="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1 text-xs text-slate-200 hover:border-emerald-500/40 disabled:opacity-40"
                  >
                    切换
                  </button>
                )}
                {confirmDeleteAccountId === acc.id ? (
                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={async () => {
                        setBusy(true);
                        try {
                          await commands.deleteAccount(acc.id);
                          setConfirmDeleteAccountId(null);
                          await onChanged();
                        } catch (err) {
                          showError(normalizeCommandError(err));
                        } finally {
                          setBusy(false);
                        }
                      }}
                      className="rounded-lg bg-rose-500 px-2 py-1 text-[11px] font-semibold text-white hover:bg-rose-400 disabled:opacity-40"
                    >
                      删除
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => setConfirmDeleteAccountId(null)}
                      className="rounded-lg border border-slate-700 px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800 disabled:opacity-40"
                    >
                      取消
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => setConfirmDeleteAccountId(acc.id)}
                    className="rounded-lg p-1.5 text-slate-500 hover:bg-rose-500/15 hover:text-rose-400 disabled:opacity-40"
                    title="删除账号"
                  >
                    <Trash2 className="h-4 w-4" />
                  </button>
                )}
              </div>
            </div>
          ))
        ) : (
          <div className="rounded-2xl border border-dashed border-slate-800 py-12 text-center text-sm text-slate-500">
            暂无账号，请在右侧添加。
          </div>
        )}
      </div>
    </section>
  );
}
