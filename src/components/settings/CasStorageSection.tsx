import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { HardDrive, Loader2, RefreshCw, Sparkles, Trash2 } from "lucide-react";

import { commands, type CasGcReport } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatBytes } from "../../utils/formatters";

export function CasStorageSection() {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [runningGc, setRunningGc] = useState(false);
  const [gcReport, setGcReport] = useState<CasGcReport | null>(null);

  const casStatsQuery = useQuery({
    queryKey: ["cas-storage-stats"],
    queryFn: () => commands.getCasStorageStatsCmd(),
  });

  const handleRunCasGc = async () => {
    setRunningGc(true);
    setGcReport(null);
    try {
      const report = await commands.runCasGarbageCollectionCmd(true);
      setGcReport(report);
      await queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] });
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setRunningGc(false);
    }
  };

  return (
    <section className="rounded-2xl border border-slate-800 bg-slate-900/70 p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="flex items-center gap-2 text-base font-semibold text-slate-100">
          <HardDrive className="h-5 w-5 text-emerald-400" />
          缓存与存储
        </h2>
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => casStatsQuery.refetch()}
            className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-200 hover:bg-slate-800"
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${casStatsQuery.isFetching ? "animate-spin" : ""}`}
            />
            刷新
          </button>
          <button
            type="button"
            disabled={runningGc}
            onClick={handleRunCasGc}
            className="flex items-center gap-1.5 rounded-xl border border-emerald-500/40 bg-emerald-500/15 px-3.5 py-1.5 text-xs font-semibold text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
          >
            {runningGc ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Trash2 className="h-3.5 w-3.5" />
            )}
            清理缓存
          </button>
        </div>
      </div>

      {casStatsQuery.data && (
        <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3.5">
            <div className="text-[11px] text-slate-400">缓存文件</div>
            <div className="mt-1 font-mono text-lg font-bold text-slate-100">
              {casStatsQuery.data.uniqueBlobs} 个
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-slate-500">
              占用 {formatBytes(casStatsQuery.data.physicalBytes)}
            </div>
          </div>

          <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3.5">
            <div className="text-[11px] text-slate-400">版本引用</div>
            <div className="mt-1 font-mono text-lg font-bold text-cyan-300">
              {casStatsQuery.data.instanceLinksCount} 处
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-slate-500">
              共享 {casStatsQuery.data.hardlinkedFilesCount} · 独立{" "}
              {casStatsQuery.data.copiedFilesCount}
            </div>
          </div>

          <div className="rounded-xl border border-emerald-500/35 bg-emerald-500/10 p-3.5">
            <div className="flex items-center gap-1 text-[11px] text-emerald-300">
              <Sparkles className="h-3.5 w-3.5" />
              已节省空间
            </div>
            <div className="mt-1 font-mono text-lg font-bold text-emerald-300">
              {formatBytes(casStatsQuery.data.savedBytes)}
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-emerald-200/80">
              总大小 {formatBytes(casStatsQuery.data.logicalInstanceBytes)}
            </div>
          </div>

          <div className="rounded-xl border border-slate-800 bg-slate-950/70 p-3.5">
            <div className="text-[11px] text-slate-400">可清理缓存</div>
            <div className="mt-1 font-mono text-lg font-bold text-amber-300">
              {casStatsQuery.data.unreferencedBlobsCount} 个
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-slate-500">
              可释放 {formatBytes(casStatsQuery.data.unreferencedBytes)}
            </div>
          </div>
        </div>
      )}

      {gcReport && (
        <div className="mt-3 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-xs text-emerald-200">
          已清理 {gcReport.deletedBlobs} 个未使用的缓存文件，释放 {formatBytes(gcReport.freedBytes)}。
        </div>
      )}
    </section>
  );
}
