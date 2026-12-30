import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { KeyRound, Server } from "lucide-react";

import { commands } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";

export function GeekNetworkAndKeysSection() {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);

  const [cfApiKeyDraft, setCfApiKeyDraft] = useState("");
  const [savingCfKey, setSavingCfKey] = useState(false);
  const [cfKeyFeedback, setCfKeyFeedback] = useState<string | null>(null);

  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
  });

  const netHealthQuery = useQuery({
    queryKey: ["net-pool-health"],
    queryFn: () => commands.getNetworkPoolHealth(),
    refetchInterval: 3000,
  });

  const handleSaveCfApiKey = async (nextKey: string | null) => {
    setSavingCfKey(true);
    setCfKeyFeedback(null);
    try {
      const status = await commands.setRuntimeCurseforgeApiKeyCmd(nextKey);
      setCfApiKeyDraft("");
      setCfKeyFeedback(
        status.curseforgeKeySource === "runtimeOverride"
          ? "已保存 CurseForge API Key。"
          : "已清除自定义 Key。",
      );
      await queryClient.invalidateQueries({ queryKey: ["system-diagnostics"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setSavingCfKey(false);
    }
  };

  return (
    <>
      <section className="rounded-2xl border border-cyan-500/25 bg-slate-900/70 p-6">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="flex items-center gap-2 text-base font-semibold text-cyan-200">
            <KeyRound className="h-5 w-5 text-cyan-400" />
            CurseForge API Key
          </h2>
          <span className="rounded-full border border-emerald-500/35 bg-emerald-500/15 px-3 py-1 text-[11px] text-emerald-300">
            {diagQuery.data?.credentialStatus.curseforgeKeySource === "runtimeOverride"
              ? "使用自定义 Key"
              : diagQuery.data?.credentialStatus.curseforgeKeySource === "buildTimeEmbedded"
                ? "使用内置 Key"
                : "使用默认镜像"}
          </span>
        </div>
        <div className="mt-4 flex flex-wrap gap-2">
          <input
            type="password"
            value={cfApiKeyDraft}
            onChange={(e) => setCfApiKeyDraft(e.target.value)}
            placeholder="输入 CurseForge API Key（可选）"
            className="min-w-[260px] flex-1 rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2 font-mono text-xs text-slate-100 placeholder:text-slate-600 focus:border-cyan-500 focus:outline-none"
          />
          <button
            type="button"
            disabled={savingCfKey || cfApiKeyDraft.trim().length === 0}
            onClick={() => handleSaveCfApiKey(cfApiKeyDraft.trim())}
            className="rounded-xl bg-cyan-500 px-4 py-2 text-xs font-bold text-slate-950 hover:bg-cyan-400 disabled:opacity-40"
          >
            保存
          </button>
          <button
            type="button"
            disabled={savingCfKey}
            onClick={() => handleSaveCfApiKey(null)}
            className="rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            清除
          </button>
        </div>
        {cfKeyFeedback && <div className="mt-2.5 text-xs text-emerald-300">{cfKeyFeedback}</div>}
      </section>

      <section className="rounded-2xl border border-cyan-500/25 bg-slate-900/70 p-6">
        <h2 className="flex items-center gap-2 text-base font-semibold text-cyan-200">
          <Server className="h-5 w-5 text-cyan-400" />
          下载源状态
        </h2>
        <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {netHealthQuery.data?.map((pool) => (
            <div
              key={pool.pool}
              className="rounded-xl border border-slate-800 bg-slate-950 p-3 font-mono text-xs"
            >
              <div className="flex items-center justify-between">
                <span className="font-semibold uppercase text-slate-200">{pool.pool}</span>
                <span className={pool.coolingDown ? "text-amber-400" : "text-emerald-400"}>
                  {pool.coolingDown ? "冷却中" : "正常"}
                </span>
              </div>
              <div className="mt-1.5 text-[11px] text-slate-400">
                并发 {pool.softLimit}/{pool.hardLimit} · 成功 {pool.successCount} · 失败{" "}
                {pool.failureCount}
              </div>
            </div>
          ))}
        </div>
      </section>
    </>
  );
}
