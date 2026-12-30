import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Globe, Shield, UserPlus } from "lucide-react";

import { commands } from "../bindings";
import { MicrosoftLoginPanel } from "../components/accounts/MicrosoftLoginPanel";
import { SavedAccountsList } from "../components/accounts/SavedAccountsList";
import { YggdrasilLoginForm } from "../components/accounts/YggdrasilLoginForm";
import { normalizeCommandError, useUiStore } from "../stores/uiStore";

export function AccountsPage() {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const deviceChallenge = useUiStore((s) => s.msChallenge);

  const [tab, setTab] = useState<"offline" | "yggdrasil" | "microsoft">(
    deviceChallenge ? "microsoft" : "offline",
  );
  const [busy, setBusy] = useState(false);

  const [offlineName, setOfflineName] = useState("");
  const [offlineCustomUuid, setOfflineCustomUuid] = useState("");

  useEffect(() => {
    if (deviceChallenge) {
      setTab("microsoft");
    }
  }, [deviceChallenge]);

  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
  });
  const serversQuery = useQuery({
    queryKey: ["yggdrasil-servers"],
    queryFn: () => commands.listYggdrasilServers(),
  });
  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
  });

  const refreshAll = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ["accounts"] }),
      queryClient.invalidateQueries({ queryKey: ["instances"] }),
      queryClient.invalidateQueries({ queryKey: ["yggdrasil-servers"] }),
      queryClient.invalidateQueries({ queryKey: ["system-diagnostics"] }),
    ]);
  };

  const handleCreateOffline = async () => {
    if (!offlineName.trim()) return;
    setBusy(true);
    try {
      await commands.createOfflineAccountCmd(
        offlineName.trim(),
        geekMode && offlineCustomUuid.trim() ? offlineCustomUuid.trim() : null,
      );
      setOfflineName("");
      setOfflineCustomUuid("");
      await refreshAll();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const msSource = diagQuery.data?.credentialStatus.msClientIdSource ?? "unconfigured";

  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-12">
      <SavedAccountsList
        accounts={accountsQuery.data}
        busy={busy}
        setBusy={setBusy}
        onChanged={refreshAll}
      />

      <section className="rounded-2xl border border-slate-800 bg-slate-900/70 p-6 lg:col-span-7">
        <div className="flex flex-wrap gap-2 border-b border-slate-800 pb-4">
          <button
            type="button"
            onClick={() => setTab("offline")}
            className={`flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-medium ${
              tab === "offline"
                ? "bg-emerald-500 text-slate-950"
                : "bg-slate-950 text-slate-300 hover:bg-slate-800"
            }`}
          >
            <UserPlus className="h-4 w-4" /> 离线登录
          </button>
          <button
            type="button"
            onClick={() => setTab("yggdrasil")}
            className={`flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-medium ${
              tab === "yggdrasil"
                ? "bg-emerald-500 text-slate-950"
                : "bg-slate-950 text-slate-300 hover:bg-slate-800"
            }`}
          >
            <Globe className="h-4 w-4" /> 外置登录
          </button>
          <button
            type="button"
            onClick={() => setTab("microsoft")}
            className={`flex items-center gap-1.5 rounded-xl px-3.5 py-2 text-xs font-medium ${
              tab === "microsoft"
                ? "bg-emerald-500 text-slate-950"
                : "bg-slate-950 text-slate-300 hover:bg-slate-800"
            }`}
          >
            <Shield className="h-4 w-4" /> 微软正版
          </button>
        </div>

        {tab === "offline" && (
          <form
            className="mt-5 space-y-4"
            onSubmit={(e) => {
              e.preventDefault();
              void handleCreateOffline();
            }}
          >
            <div>
              <label className="mb-1 block text-xs text-slate-400">用户名</label>
              <input
                type="text"
                value={offlineName}
                onChange={(e) => setOfflineName(e.target.value)}
                placeholder="输入玩家名"
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 focus:border-emerald-500 focus:outline-none"
              />
            </div>
            {geekMode && (
              <div>
                <label className="mb-1 block text-xs text-slate-400">自定义 UUID（可选）</label>
                <input
                  type="text"
                  value={offlineCustomUuid}
                  onChange={(e) => setOfflineCustomUuid(e.target.value)}
                  placeholder="留空自动生成"
                  className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100"
                />
              </div>
            )}
            <button
              type="submit"
              disabled={busy || !offlineName.trim()}
              className="rounded-xl bg-emerald-500 px-5 py-2 text-sm font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
            >
              添加账号
            </button>
          </form>
        )}

        {tab === "yggdrasil" && (
          <YggdrasilLoginForm
            servers={serversQuery.data}
            serversLoaded={serversQuery.isSuccess}
            busy={busy}
            setBusy={setBusy}
            onChanged={refreshAll}
          />
        )}

        {tab === "microsoft" && (
          <MicrosoftLoginPanel
            msSource={msSource}
            busy={busy}
            setBusy={setBusy}
            onChanged={refreshAll}
          />
        )}
      </section>
    </div>
  );
}
