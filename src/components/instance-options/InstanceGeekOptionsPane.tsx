import { useState } from "react";

import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

const HOOK_VARS = [
  "$INST_ID",
  "$INST_NAME",
  "$INST_DIR",
  "$INST_MC_DIR",
  "$INST_JAVA",
  "$INST_EXIT_CODE",
  "$INST_EXIT_REASON",
];

interface InstanceGeekOptionsPaneProps {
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

export function InstanceGeekOptionsPane({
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
}: InstanceGeekOptionsPaneProps) {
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
    <div className="mx-auto max-w-3xl space-y-4">
      <div className="mc-opt-slot-box grid grid-cols-1 gap-3 p-3.5 sm:grid-cols-2">
        <div className="space-y-1.5">
          <label className="mc-opt-shadow block text-xs font-bold">
            垃圾回收器
          </label>
          <select
            value={jvmGcPreset}
            onChange={(e) => onChangeJvmGcPreset(e.target.value)}
            className="mc-opt-input h-9 w-full px-2.5 font-mono text-xs"
          >
            <option value="auto">自动</option>
            <option value="g1gc">G1GC</option>
            <option value="zgc">ZGC（Java 21+）</option>
            <option value="shenandoah">Shenandoah</option>
            <option value="none">不自动添加</option>
          </select>
        </div>

        <div className="space-y-1.5">
          <label className="mc-opt-shadow block text-xs font-bold">
            JVM 参数
          </label>
          <input
            type="text"
            value={extraJvmArgs}
            onChange={(e) => onChangeExtraJvmArgs(e.target.value)}
            placeholder="如 -XX:+UseStringDeduplication"
            className="mc-opt-input h-9 w-full px-3 font-mono text-xs"
          />
        </div>
      </div>

      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex items-center gap-2 text-xs font-bold">
          <McSpriteIcon name="redstone_torch" size={16} />
          <span className="mc-opt-shadow">启动命令</span>
        </div>

        <div className="flex flex-wrap gap-1.5">
          {HOOK_VARS.map((v) => (
            <span
              key={v}
              className="border border-black bg-black/75 px-1.5 py-0.5 font-mono text-[10px] text-[#ff9f9f]"
            >
              {v}
            </span>
          ))}
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <div className="space-y-1">
            <label className="block text-[11px] text-[#c8c8c8]">加载前</label>
            <input
              type="text"
              value={preLoadHook}
              onChange={(e) => onChangePreLoadHook(e.target.value)}
              placeholder="选填"
              className="mc-opt-input h-8 w-full px-2.5 font-mono text-xs"
            />
          </div>

          <div className="space-y-1">
            <label className="block text-[11px] text-[#c8c8c8]">启动前</label>
            <input
              type="text"
              value={preLaunchHook}
              onChange={(e) => onChangePreLaunchHook(e.target.value)}
              placeholder="选填"
              className="mc-opt-input h-8 w-full px-2.5 font-mono text-xs"
            />
          </div>
        </div>

        <div className="space-y-1">
          <label className="block text-[11px] text-[#c8c8c8]">包装命令</label>
          <input
            type="text"
            value={wrapperCommand}
            onChange={(e) => onChangeWrapperCommand(e.target.value)}
            placeholder="如 gamemoderun"
            className="mc-opt-input h-8 w-full px-2.5 font-mono text-xs"
          />
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
          <div className="space-y-1 sm:col-span-2">
            <label className="block text-[11px] text-[#c8c8c8]">退出后</label>
            <input
              type="text"
              value={postExitHook}
              onChange={(e) => onChangePostExitHook(e.target.value)}
              placeholder="选填"
              className="mc-opt-input h-8 w-full px-2.5 font-mono text-xs"
            />
          </div>

          <div className="space-y-1">
            <label className="block text-[11px] text-[#c8c8c8]">触发条件</label>
            <select
              value={postExitPolicy}
              onChange={(e) => onChangePostExitPolicy(e.target.value)}
              className="mc-opt-input h-8 w-full px-2 text-xs"
            >
              <option value="always">始终</option>
              <option value="on_success">仅正常退出</option>
              <option value="on_crash">仅崩溃时</option>
            </select>
          </div>
        </div>
      </div>

      {cliPreviewCommand && (
        <div className="mc-opt-slot-box space-y-2 p-3.5">
          <div className="flex items-center justify-between gap-2 text-xs font-bold">
            <span className="mc-opt-shadow">命令行启动</span>
            <button
              type="button"
              onClick={() => void handleCopyCli()}
              className="mc-opt-toggle-btn h-7 px-3 text-[11px] font-bold"
            >
              <span className="mc-opt-shadow-sm">
                {copiedCli ? "已复制" : "复制"}
              </span>
            </button>
          </div>

          <div className="overflow-x-auto border-2 border-black bg-black/80 px-3 py-2 font-mono text-[11px] text-[#dcdcdc]">
            {cliPreviewCommand}
          </div>
        </div>
      )}
    </div>
  );
}
