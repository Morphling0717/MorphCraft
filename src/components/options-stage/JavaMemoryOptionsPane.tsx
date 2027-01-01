import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { commands } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  type PixelBarSegment,
  VanillaPixelSegmentedBar,
} from "./VanillaOptionWidgets";

const MANAGED_JAVA_TIERS: Array<{ major: number; mcRange: string }> = [
  { major: 8, mcRange: "MC 1.7 – 1.16.5" },
  { major: 17, mcRange: "MC 1.17 – 1.20.4" },
  { major: 21, mcRange: "MC 1.20.5+" },
];

export function JavaMemoryOptionsPane() {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const [provisioningMajor, setProvisioningMajor] = useState<number | null>(
    null,
  );
  const [rescanning, setRescanning] = useState(false);

  const javaQuery = useQuery({
    queryKey: ["java-runtimes"],
    queryFn: () => commands.scanLocalJavas(false),
    staleTime: 120_000,
  });
  const memQuery = useQuery({
    queryKey: ["system-memory"],
    queryFn: () => commands.getSystemMemoryInfo(),
    staleTime: 60_000,
  });

  const handleForceRescanJavas = async () => {
    setRescanning(true);
    try {
      const fresh = await commands.scanLocalJavas(true);
      queryClient.setQueryData(["java-runtimes"], fresh);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setRescanning(false);
    }
  };

  const installedMajors = useMemo(() => {
    const s = new Set<number>();
    for (const rt of javaQuery.data ?? []) {
      s.add(rt.majorVersion);
    }
    return s;
  }, [javaQuery.data]);

  const memSegments = useMemo<PixelBarSegment[]>(() => {
    const mem = memQuery.data;
    if (!mem) return [];
    const usedMb = Math.max(0, mem.totalRamMb - mem.availableRamMb);
    const recMb = Math.min(mem.availableRamMb, mem.recommendedMaxMb);
    const remainMb = Math.max(0, mem.availableRamMb - recMb);
    return [
      {
        key: "used",
        label: "系统已用",
        detail: `${usedMb} MiB`,
        value: usedMb,
        color: "#6d6d6d",
      },
      {
        key: "recommended",
        label: "建议分配",
        detail: `${mem.recommendedMaxMb} MiB`,
        value: recMb,
        color: "#3c8527",
      },
      {
        key: "free",
        label: "剩余空闲",
        detail: `${remainMb} MiB`,
        value: remainMb,
        color: "#2b4d66",
      },
    ];
  }, [memQuery.data]);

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

  const handleOpenJavaDir = async (executablePath: string) => {
    try {
      await commands.openAppDirectoryCmd("java", executablePath);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      {memQuery.data && (
        <div className="mc-opt-slot-box space-y-2.5 p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <div className="flex items-center gap-2 font-bold">
              <McSpriteIcon name="experience_bottle" size={18} />
              <span className="mc-opt-shadow">
                电脑内存 · 总计 {memQuery.data.totalRamMb} MiB（当前可用{" "}
                {memQuery.data.availableRamMb} MiB）
              </span>
            </div>
            <span
              className={`mc-opt-shadow-sm font-bold ${
                memQuery.data.pagefileDisabledWarning
                  ? "text-[#ffcb57]"
                  : "text-[#7aff6b]"
              }`}
            >
              {memQuery.data.pagefileDisabledWarning
                ? "虚拟内存已关闭，可能导致闪退"
                : "虚拟内存正常"}
            </span>
          </div>

          <VanillaPixelSegmentedBar
            total={memQuery.data.totalRamMb}
            segments={memSegments}
          />
        </div>
      )}

      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
        {MANAGED_JAVA_TIERS.map((tier) => {
          const ready = installedMajors.has(tier.major);
          const busy = provisioningMajor === tier.major;
          return (
            <div
              key={tier.major}
              className="mc-opt-slot-box flex flex-col justify-between gap-2.5 p-3"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-xs font-black">
                  <McSpriteIcon
                    name={ready ? "copper_bulb_lit" : "copper_bulb"}
                    size={17}
                  />
                  <span className="mc-opt-shadow">Java {tier.major}</span>
                </span>
                <span
                  className={`font-mono text-[11px] font-bold ${
                    ready ? "text-[#7aff6b]" : "text-[#b8b8b8]"
                  }`}
                >
                  {ready ? "已安装" : "未安装"}
                </span>
              </div>

              <div className="font-mono text-[11px] text-[#bdbdbd]">
                适用 {tier.mcRange}
              </div>

              <button
                type="button"
                disabled={provisioningMajor !== null}
                onClick={() => void handleProvisionJava(tier.major)}
                className="mc-opt-toggle-btn flex h-8 w-full items-center justify-center px-2 text-xs font-bold"
              >
                <span className="mc-opt-shadow-sm">
                  {busy
                    ? `正在下载 Java ${tier.major}...`
                    : ready
                      ? `重新下载 Java ${tier.major}`
                      : `下载 Java ${tier.major}`}
                </span>
              </button>
            </div>
          );
        })}
      </div>

      <div className="mc-opt-slot-box space-y-2.5 p-3.5">
        <div className="flex items-center justify-between gap-2">
          <span className="mc-opt-shadow text-xs font-bold">
            本地 Java 列表（{javaQuery.data?.length ?? 0}）
          </span>
          <button
            type="button"
            disabled={javaQuery.isFetching || rescanning}
            onClick={() => void handleForceRescanJavas()}
            className="mc-opt-toggle-btn h-7 px-3 text-xs font-bold"
          >
            <span className="mc-opt-shadow-sm">
              {javaQuery.isFetching || rescanning ? "扫描中..." : "刷新"}
            </span>
          </button>
        </div>

        {javaQuery.isLoading ? (
          <div className="border border-black/70 bg-black/45 py-6 text-center text-xs text-[#bdbdbd]">
            正在扫描本地 Java...
          </div>
        ) : javaQuery.data?.length ? (
          <div className="space-y-1.5">
            {javaQuery.data.map((rt) => (
              <div
                key={rt.executablePath}
                className="flex flex-wrap items-center justify-between gap-2 border-2 border-black bg-black/60 px-3 py-2 text-xs"
              >
                <div className="flex min-w-0 flex-wrap items-center gap-2">
                  <span className="border border-black bg-[#3c8527] px-1.5 py-0.5 font-mono text-[11px] font-black text-white">
                    Java {rt.majorVersion}
                  </span>
                  <span className="font-mono text-[#eaeaea]">
                    {rt.javaVersion}
                  </span>
                  <span className="border border-black bg-[#3a3a3a] px-1.5 py-0.5 font-mono text-[10px] uppercase text-[#cccccc]">
                    {rt.arch}
                  </span>
                  {rt.isManaged && (
                    <span className="border border-black bg-[#265c78] px-1.5 py-0.5 text-[10px] font-bold text-white">
                      内置
                    </span>
                  )}
                  {rt.vendor && (
                    <span className="text-[11px] text-[#9e9e9e]">
                      {rt.vendor}
                    </span>
                  )}
                </div>

                <div className="flex min-w-0 items-center gap-2">
                  <span
                    className="max-w-xs truncate font-mono text-[11px] text-[#a8a8a8] sm:max-w-md"
                    title={rt.executablePath}
                  >
                    {rt.executablePath}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleOpenJavaDir(rt.executablePath)}
                    className="mc-opt-toggle-btn shrink-0 px-2.5 py-1 text-[11px] font-bold"
                  >
                    <span className="mc-opt-shadow-sm">打开目录</span>
                  </button>
                </div>
              </div>
            ))}
          </div>
        ) : (
          <div className="border border-black/70 bg-black/45 py-6 text-center text-xs text-[#b0b0b0]">
            未检测到本地 Java，启动游戏时会自动下载。
          </div>
        )}
      </div>
    </div>
  );
}
