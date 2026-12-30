import { useState } from "react";
import { Copy, Terminal } from "lucide-react";

const HOOK_VARS = [
  "$INST_ID",
  "$INST_NAME",
  "$INST_DIR",
  "$INST_MC_DIR",
  "$INST_JAVA",
  "$INST_EXIT_CODE",
  "$INST_EXIT_REASON",
];

interface Props {
  jvmGcPreset: string;
  onChangeJvmGcPreset: (v: string) => void;
  extraJvmArgs: string;
  onChangeExtraJvmArgs: (v: string) => void;
  preLoadHook: string;
  onChangePreLoadHook: (v: string) => void;
  preLaunchHook: string;
  onChangePreLaunchHook: (v: string) => void;
  wrapperCommand: string;
  onChangeWrapperCommand: (v: string) => void;
  postExitHook: string;
  onChangePostExitHook: (v: string) => void;
  postExitPolicy: string;
  onChangePostExitPolicy: (v: string) => void;
  cliPreviewCommand: string | undefined;
}

export function InstanceGeekOptionsSection({
  jvmGcPreset,
  onChangeJvmGcPreset,
  extraJvmArgs,
  onChangeExtraJvmArgs,
  preLoadHook,
  onChangePreLoadHook,
  preLaunchHook,
  onChangePreLaunchHook,
  wrapperCommand,
  onChangeWrapperCommand,
  postExitHook,
  onChangePostExitHook,
  postExitPolicy,
  onChangePostExitPolicy,
  cliPreviewCommand,
}: Props) {
  const [copiedCli, setCopiedCli] = useState(false);

  const handleCopyCli = async () => {
    if (!cliPreviewCommand) return;
    try {
      await navigator.clipboard.writeText(cliPreviewCommand);
      setCopiedCli(true);
      window.setTimeout(() => setCopiedCli(false), 1500);
    } catch {
      // ignore
    }
  };

  return (
    <section className="space-y-4 rounded-2xl border border-cyan-500/35 bg-cyan-950/15 p-4">
      <div className="flex items-center gap-2 text-xs font-semibold text-cyan-200">
        <Terminal className="h-4 w-4 text-cyan-400" />
        高级选项
      </div>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div>
          <label className="mb-1 block text-xs font-medium text-slate-300">垃圾回收器</label>
          <select
            value={jvmGcPreset}
            onChange={(e) => onChangeJvmGcPreset(e.target.value)}
            className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100"
          >
            <option value="auto">自动</option>
            <option value="g1gc">G1GC</option>
            <option value="zgc">ZGC（Java 21+）</option>
            <option value="shenandoah">Shenandoah</option>
            <option value="none">不自动添加</option>
          </select>
        </div>
        <div>
          <label className="mb-1 block text-xs font-medium text-slate-300">JVM 参数</label>
          <input
            type="text"
            value={extraJvmArgs}
            onChange={(e) => onChangeExtraJvmArgs(e.target.value)}
            placeholder="如 -XX:+UseStringDeduplication"
            className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
          />
        </div>
      </div>

      <div className="space-y-2.5 border-t border-cyan-500/20 pt-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-medium text-cyan-200">启动命令</span>
        </div>
        <div className="flex flex-wrap gap-1">
          {HOOK_VARS.map((v) => (
            <span
              key={v}
              className="rounded bg-slate-950 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300"
            >
              {v}
            </span>
          ))}
        </div>
        <div className="grid grid-cols-1 gap-2.5">
          <div>
            <label className="mb-1 block text-[11px] text-slate-400">加载前</label>
            <input
              type="text"
              value={preLoadHook}
              onChange={(e) => onChangePreLoadHook(e.target.value)}
              placeholder="选填"
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-slate-100"
            />
          </div>
          <div>
            <label className="mb-1 block text-[11px] text-slate-400">启动前</label>
            <input
              type="text"
              value={preLaunchHook}
              onChange={(e) => onChangePreLaunchHook(e.target.value)}
              placeholder="选填"
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-slate-100"
            />
          </div>
          <div>
            <label className="mb-1 block text-[11px] text-slate-400">包装命令</label>
            <input
              type="text"
              value={wrapperCommand}
              onChange={(e) => onChangeWrapperCommand(e.target.value)}
              placeholder="如 gamemoderun"
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-slate-100"
            />
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
            <div className="sm:col-span-2">
              <label className="mb-1 block text-[11px] text-slate-400">退出后</label>
              <input
                type="text"
                value={postExitHook}
                onChange={(e) => onChangePostExitHook(e.target.value)}
                placeholder="选填"
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 font-mono text-xs text-slate-100"
              />
            </div>
            <div>
              <label className="mb-1 block text-[11px] text-slate-400">触发条件</label>
              <select
                value={postExitPolicy}
                onChange={(e) => onChangePostExitPolicy(e.target.value)}
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-100"
              >
                <option value="always">始终</option>
                <option value="on_success">仅正常退出</option>
                <option value="on_crash">仅崩溃时</option>
              </select>
            </div>
          </div>
        </div>
      </div>

      {cliPreviewCommand && (
        <div className="space-y-1.5 border-t border-cyan-500/20 pt-3">
          <div className="flex items-center justify-between text-[11px] text-cyan-200">
            <span>命令行启动</span>
            <button
              type="button"
              onClick={handleCopyCli}
              className="flex items-center gap-1 rounded-md border border-cyan-500/40 bg-cyan-500/15 px-2 py-0.5 text-[11px] text-cyan-100 hover:bg-cyan-500/25"
            >
              <Copy className="h-3 w-3" />
              {copiedCli ? "已复制" : "复制"}
            </button>
          </div>
          <div className="overflow-x-auto rounded-lg border border-slate-800 bg-slate-950 px-3 py-2 font-mono text-[11px] text-slate-300">
            {cliPreviewCommand}
          </div>
        </div>
      )}
    </section>
  );
}
