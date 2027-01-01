import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { commands, type CasGcReport } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  type PixelBarSegment,
  VanillaPixelSegmentedBar,
} from "./VanillaOptionWidgets";

export function StorageCacheOptionsPane() {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [runningGc, setRunningGc] = useState(false);
  const [gcReport, setGcReport] = useState<CasGcReport | null>(null);

  const casStatsQuery = useQuery({
    queryKey: ["cas-storage-stats"],
    queryFn: () => commands.getCasStorageStatsCmd(),
  });

  const stats = casStatsQuery.data;

  const { barTotal, barSegments } = useMemo<{
    barTotal: number;
    barSegments: PixelBarSegment[];
  }>(() => {
    if (!stats) return { barTotal: 1, barSegments: [] };
    const activeBytes = Math.max(
      0,
      stats.physicalBytes - stats.unreferencedBytes,
    );
    const saved = Math.max(0, stats.savedBytes);
    const reclaimable = Math.max(0, stats.unreferencedBytes);
    const total = Math.max(1, activeBytes + saved + reclaimable);
    return {
      barTotal: total,
      barSegments: [
        {
          key: "active",
          label: "实际占用",
          detail: formatBytes(activeBytes),
          value: activeBytes,
          color: "#3b749c",
        },
        {
          key: "saved",
          label: "多版本共享已省",
          detail: formatBytes(saved),
          value: saved,
          color: "#3c8527",
        },
        {
          key: "reclaimable",
          label: "可清理缓存",
          detail: formatBytes(reclaimable),
          value: reclaimable,
          color: "#d48a1e",
        },
      ],
    };
  }, [stats]);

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

  const handleOpenAppDir = async (kind: "data" | "logs") => {
    try {
      await commands.openAppDirectoryCmd(kind, null);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-bold">
            <McSpriteIcon name="cauldron" size={18} />
            <span className="mc-opt-shadow">存储占用与缓存清理</span>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={casStatsQuery.isFetching}
              onClick={() => void casStatsQuery.refetch()}
              className="mc-opt-toggle-btn h-8 px-3 text-xs font-bold"
            >
              <span className="mc-opt-shadow-sm">
                {casStatsQuery.isFetching ? "刷新中..." : "刷新"}
              </span>
            </button>

            <button
              type="button"
              disabled={runningGc}
              onClick={() => void handleRunCasGc()}
              className="mc-opt-toggle-btn inline-flex h-8 items-center gap-1.5 px-3.5 text-xs font-bold"
            >
              <McSpriteIcon name="lava_bucket" size={15} />
              <span className="mc-opt-shadow-sm">
                {runningGc ? "正在清理..." : "清理缓存"}
              </span>
            </button>
          </div>
        </div>

        {stats && (
          <VanillaPixelSegmentedBar total={barTotal} segments={barSegments} />
        )}

        {gcReport && (
          <div className="border-2 border-black bg-[#1b3a17] px-3 py-2 text-xs font-bold text-[#9dff8f]">
            已清理 {gcReport.deletedBlobs} 个未使用的缓存文件，释放{" "}
            {formatBytes(gcReport.freedBytes)}。
          </div>
        )}
      </div>

      {stats && (
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
          <div className="mc-opt-slot-box p-3">
            <div className="flex items-center gap-1.5 text-[11px] text-[#c0c0c0]">
              <McSpriteIcon name="chest" size={15} />
              <span>缓存文件</span>
            </div>
            <div className="mc-opt-shadow mt-1 font-mono text-base font-black text-white">
              {stats.uniqueBlobs} 个
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-[#a8a8a8]">
              占用 {formatBytes(stats.physicalBytes)}
            </div>
          </div>

          <div className="mc-opt-slot-box p-3">
            <div className="flex items-center gap-1.5 text-[11px] text-[#c0c0c0]">
              <McSpriteIcon name="hopper" size={15} />
              <span>各版本使用</span>
            </div>
            <div className="mc-opt-shadow mt-1 font-mono text-base font-black text-[#8ed8ff]">
              {stats.instanceLinksCount} 处
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-[#a8a8a8]">
              共享 {stats.hardlinkedFilesCount} · 独立 {stats.copiedFilesCount}
            </div>
          </div>

          <div className="mc-opt-slot-box p-3">
            <div className="flex items-center gap-1.5 text-[11px] text-[#c0c0c0]">
              <McSpriteIcon name="emerald" size={15} />
              <span>已省空间</span>
            </div>
            <div className="mc-opt-shadow mt-1 font-mono text-base font-black text-[#7aff6b]">
              {formatBytes(stats.savedBytes)}
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-[#a8a8a8]">
              总大小 {formatBytes(stats.logicalInstanceBytes)}
            </div>
          </div>

          <div className="mc-opt-slot-box p-3">
            <div className="flex items-center gap-1.5 text-[11px] text-[#c0c0c0]">
              <McSpriteIcon name="cauldron" size={15} />
              <span>可清理缓存</span>
            </div>
            <div className="mc-opt-shadow mt-1 font-mono text-base font-black text-[#ffcb57]">
              {stats.unreferencedBlobsCount} 个
            </div>
            <div className="mt-0.5 font-mono text-[11px] text-[#a8a8a8]">
              可释放 {formatBytes(stats.unreferencedBytes)}
            </div>
          </div>
        </div>
      )}

      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <button
          type="button"
          onClick={() => void handleOpenAppDir("data")}
          className="mc-opt-toggle-btn flex h-10 items-center justify-center gap-2 px-4 text-xs font-bold"
        >
          <McSpriteIcon name="chest" size={16} />
          <span className="mc-opt-shadow">打开启动器数据目录</span>
        </button>

        <button
          type="button"
          onClick={() => void handleOpenAppDir("logs")}
          className="mc-opt-toggle-btn flex h-10 items-center justify-center gap-2 px-4 text-xs font-bold"
        >
          <McSpriteIcon name="writable_book" size={16} />
          <span className="mc-opt-shadow">打开启动器日志目录</span>
        </button>
      </div>
    </div>
  );
}
