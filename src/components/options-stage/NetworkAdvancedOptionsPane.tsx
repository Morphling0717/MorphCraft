import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { commands, type SystemDiagnosticsDto } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

interface NetworkAdvancedOptionsPaneProps {
  diagnostics: SystemDiagnosticsDto | undefined;
}

export function NetworkAdvancedOptionsPane({
  diagnostics,
}: NetworkAdvancedOptionsPaneProps) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);

  const [cfApiKeyDraft, setCfApiKeyDraft] = useState("");
  const [savingCfKey, setSavingCfKey] = useState(false);
  const [cfKeyFeedback, setCfKeyFeedback] = useState<string | null>(null);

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

  const keySourceLabel =
    diagnostics?.credentialStatus.curseforgeKeySource === "runtimeOverride"
      ? "使用自定义 Key"
      : diagnostics?.credentialStatus.curseforgeKeySource ===
          "buildTimeEmbedded"
        ? "使用内置 Key"
        : "使用默认镜像";

  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-bold">
            <McSpriteIcon name="name_tag" size={17} />
            <span className="mc-opt-shadow">CurseForge API Key</span>
          </div>
          <span className="border border-black bg-[#264c20] px-2 py-0.5 font-mono text-[11px] font-bold text-[#9dff8f]">
            {keySourceLabel}
          </span>
        </div>

        <div className="flex flex-wrap gap-2">
          <input
            type="password"
            value={cfApiKeyDraft}
            onChange={(e) => setCfApiKeyDraft(e.target.value)}
            placeholder="输入 CurseForge API Key（可选）"
            className="mc-opt-input min-w-[240px] flex-1 px-3 py-2 font-mono text-xs"
          />
          <button
            type="button"
            disabled={savingCfKey || cfApiKeyDraft.trim().length === 0}
            onClick={() => void handleSaveCfApiKey(cfApiKeyDraft.trim())}
            className="mc-opt-toggle-btn h-9 px-4 text-xs font-bold"
          >
            <span className="mc-opt-shadow-sm">保存</span>
          </button>
          <button
            type="button"
            disabled={savingCfKey}
            onClick={() => void handleSaveCfApiKey(null)}
            className="mc-opt-toggle-btn h-9 px-3.5 text-xs font-bold"
          >
            <span className="mc-opt-shadow-sm">清除</span>
          </button>
        </div>

        {cfKeyFeedback && (
          <div className="text-xs font-bold text-[#7aff6b]">{cfKeyFeedback}</div>
        )}
      </div>

      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex items-center gap-2 text-xs font-bold">
          <McSpriteIcon name="repeater" size={17} />
          <span className="mc-opt-shadow">下载源状态</span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
          {netHealthQuery.data?.map((pool) => (
            <div
              key={pool.pool}
              className="border-2 border-black bg-black/65 p-3 font-mono text-xs"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 font-bold uppercase text-white">
                  <McSpriteIcon
                    name={pool.coolingDown ? "copper_bulb" : "copper_bulb_lit"}
                    size={15}
                  />
                  <span>{pool.pool}</span>
                </span>
                <span
                  className={
                    pool.coolingDown
                      ? "font-bold text-[#ffcb57]"
                      : "font-bold text-[#7aff6b]"
                  }
                >
                  {pool.coolingDown ? "冷却中" : "正常"}
                </span>
              </div>

              <div className="mt-1.5 text-[11px] text-[#b4b4b4]">
                并发 {pool.softLimit}/{pool.hardLimit} · 成功{" "}
                {pool.successCount} · 失败 {pool.failureCount}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
