import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Coffee, Download, Loader2, RefreshCw, ShieldCheck } from "lucide-react";

import { commands } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";

export function JavaAndMemorySection() {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [provisioningMajor, setProvisioningMajor] = useState<number | null>(null);

  const javaQuery = useQuery({
    queryKey: ["java-runtimes"],
    queryFn: () => commands.scanLocalJavas(),
  });
  const memQuery = useQuery({
    queryKey: ["system-memory"],
    queryFn: () => commands.getSystemMemoryInfo(),
  });

  const handleProvisionJava = async (major: number) => {
    setProvisioningMajor(major);
    try {
      await commands.provisionManagedJava(major);
      await queryClient.invalidateQueries({ queryKey: ["java-runtimes"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setProvisioningMajor(null);
    }
  };

  return (
    <section className="rounded-2xl border border-slate-800 bg-slate-900/70 p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="flex items-center gap-2 text-base font-semibold text-slate-100">
          <Coffee className="h-5 w-5 text-emerald-400" />
          Java 管理
        </h2>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => javaQuery.refetch()}
            className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${javaQuery.isFetching ? "animate-spin" : ""}`} />
            刷新
          </button>
          {[8, 17, 21].map((major) => (
            <button
              key={major}
              type="button"
              disabled={provisioningMajor !== null}
              onClick={() => handleProvisionJava(major)}
              className="flex items-center gap-1 rounded-xl border border-emerald-500/35 bg-emerald-500/10 px-3 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-500/20 disabled:opacity-40"
            >
              {provisioningMajor === major ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Download className="h-3.5 w-3.5" />
              )}
              下载 Java {major}
            </button>
          ))}
        </div>
      </div>

      {memQuery.data && (
        <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800 bg-slate-950/70 px-4 py-3 text-xs">
          <div className="text-slate-300">
            系统内存：<span className="font-mono font-semibold">{memQuery.data.totalRamMb} MiB</span>
            （可用 <span className="font-mono">{memQuery.data.availableRamMb} MiB</span>） · 建议分配：
            <span className="ml-1 font-mono font-semibold text-emerald-300">
              {memQuery.data.recommendedMaxMb} MiB
            </span>
          </div>
          {memQuery.data.pagefileDisabledWarning ? (
            <span className="flex items-center gap-1 text-amber-300">
              <AlertTriangle className="h-4 w-4" />
              虚拟内存已关闭，可能导致游戏闪退
            </span>
          ) : (
            <span className="flex items-center gap-1 text-emerald-400">
              <ShieldCheck className="h-4 w-4" /> 虚拟内存正常
            </span>
          )}
        </div>
      )}

      <div className="mt-4 space-y-2">
        {javaQuery.isLoading ? (
          <div className="flex items-center justify-center gap-2 rounded-xl border border-slate-800 py-6 text-xs text-slate-400">
            <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
            正在扫描 Java...
          </div>
        ) : javaQuery.data?.length ? (
          javaQuery.data.map((rt) => (
            <div
              key={rt.executablePath}
              className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-950/60 px-4 py-2.5 text-xs"
            >
              <div className="flex items-center gap-2">
                <span className="rounded bg-emerald-500/15 px-2 py-0.5 font-mono font-semibold text-emerald-300">
                  Java {rt.majorVersion}
                </span>
                <span className="font-mono text-slate-200">{rt.javaVersion}</span>
                <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] uppercase text-slate-400">
                  {rt.arch}
                </span>
                {rt.isManaged && (
                  <span className="rounded bg-cyan-500/15 px-1.5 py-0.5 text-[10px] text-cyan-300">
                    内置
                  </span>
                )}
                {rt.vendor && <span className="text-slate-500">{rt.vendor}</span>}
              </div>
              <span
                className="max-w-md truncate font-mono text-[11px] text-slate-400"
                title={rt.executablePath}
              >
                {rt.executablePath}
              </span>
            </div>
          ))
        ) : (
          <div className="rounded-xl border border-dashed border-slate-800 py-6 text-center text-xs text-slate-500">
            未检测到本地 Java，启动游戏时会自动下载。
          </div>
        )}
      </div>
    </section>
  );
}
