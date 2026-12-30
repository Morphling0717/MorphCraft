import {
  ChevronDown,
  ChevronUp,
  HardDrive,
  Loader2,
  RefreshCw,
  Save,
  Server,
} from "lucide-react";

import type { P2pNodeEndpointDto_Serialize, P2pRoomStateDto_Serialize } from "../../bindings";

function formatNodeSource(source: P2pNodeEndpointDto_Serialize["source"]): string {
  switch (source) {
    case "custom":
      return "自定义";
    case "terracotta":
      return "陶瓦节点";
    case "publicCommunity":
      return "公共节点";
  }
}

interface Props {
  showAdvancedPanel: boolean;
  onToggleAdvancedPanel: () => void;
  roomState: P2pRoomStateDto_Serialize;
  displayedNodes: P2pNodeEndpointDto_Serialize[];
  probingNodes: boolean;
  onProbeNodes: () => void;
  customNodesDraft: string;
  onChangeCustomNodesDraft: (v: string) => void;
  customPathDraft: string;
  onChangeCustomPathDraft: (v: string) => void;
  savingSettings: boolean;
  onSaveNetworkSettings: () => void;
  settingsSavedHint: string | null;
}

export function P2pNetworkSettingsPanel({
  showAdvancedPanel,
  onToggleAdvancedPanel,
  roomState,
  displayedNodes,
  probingNodes,
  onProbeNodes,
  customNodesDraft,
  onChangeCustomNodesDraft,
  customPathDraft,
  onChangeCustomPathDraft,
  savingSettings,
  onSaveNetworkSettings,
  settingsSavedHint,
}: Props) {
  return (
    <section className="rounded-2xl border border-slate-800 bg-slate-900/75 p-4">
      <button
        type="button"
        onClick={onToggleAdvancedPanel}
        className="flex w-full items-center justify-between text-left text-xs font-semibold text-cyan-300"
      >
        <span className="flex items-center gap-2">
          <Server className="h-4 w-4" />
          联机网络设置与节点测速（高级模式）
        </span>
        {showAdvancedPanel ? (
          <ChevronUp className="h-4 w-4" />
        ) : (
          <ChevronDown className="h-4 w-4" />
        )}
      </button>

      {showAdvancedPanel && (
        <div className="mt-4 space-y-4 border-t border-slate-800 pt-4 text-xs">
          {(roomState.localVirtualIpv4 || roomState.localNatType) && (
            <div className="flex flex-wrap gap-3 font-mono text-[11px] text-slate-300">
              {roomState.localVirtualIpv4 && (
                <span className="rounded-lg bg-slate-950 px-2.5 py-1">
                  虚拟 IP: {roomState.localVirtualIpv4}
                </span>
              )}
              {roomState.localNatType && (
                <span className="rounded-lg bg-slate-950 px-2.5 py-1">
                  NAT 类型: {roomState.localNatType}
                </span>
              )}
            </div>
          )}

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <span className="font-medium text-slate-200">公共与自定义节点列表</span>
              <button
                type="button"
                disabled={probingNodes}
                onClick={onProbeNodes}
                className="inline-flex items-center gap-1 rounded-lg border border-cyan-500/40 bg-cyan-500/15 px-3 py-1 text-cyan-200 hover:bg-cyan-500/25 disabled:opacity-50"
              >
                {probingNodes ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <RefreshCw className="h-3.5 w-3.5" />
                )}
                测速
              </button>
            </div>

            <div className="space-y-1.5">
              {displayedNodes.map((node) => (
                <div
                  key={node.url}
                  className="flex items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-950/80 px-3 py-2 font-mono text-[11px]"
                >
                  <span className="truncate text-slate-200">{node.url}</span>
                  <div className="flex shrink-0 items-center gap-2">
                    <span className="rounded bg-slate-800 px-1.5 py-0.5 font-sans text-[10px] text-slate-400">
                      {formatNodeSource(node.source)}
                    </span>
                    {node.reachable === true && (
                      <span className="text-emerald-300">
                        {node.rttMs !== null ? `${node.rttMs} ms` : "可用"}
                      </span>
                    )}
                    {node.reachable === false && <span className="text-rose-400">超时</span>}
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div className="grid gap-3 md:grid-cols-2">
            <div className="space-y-1.5">
              <label className="block font-medium text-slate-300">
                自定义中继节点（每行一个，如 tcp://...）
              </label>
              <textarea
                rows={3}
                value={customNodesDraft}
                onChange={(e) => onChangeCustomNodesDraft(e.target.value)}
                placeholder="tcp://example.com:11010"
                className="w-full rounded-xl border border-slate-700 bg-slate-950 p-2.5 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
              />
            </div>
            <div className="space-y-1.5">
              <label className="flex items-center gap-1.5 font-medium text-slate-300">
                <HardDrive className="h-3.5 w-3.5" />
                自定义 easytier-core 路径（留空使用内置托管版）
              </label>
              <input
                type="text"
                value={customPathDraft}
                onChange={(e) => onChangeCustomPathDraft(e.target.value)}
                placeholder="D:\Tools\easytier-core.exe"
                className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-cyan-500 focus:outline-none"
              />
            </div>
          </div>

          <div className="flex items-center gap-3">
            <button
              type="button"
              disabled={savingSettings}
              onClick={onSaveNetworkSettings}
              className="inline-flex items-center gap-1.5 rounded-xl bg-cyan-500 px-4 py-2 text-xs font-bold text-slate-950 hover:bg-cyan-400 disabled:opacity-50"
            >
              {savingSettings ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Save className="h-3.5 w-3.5" />
              )}
              保存设置
            </button>
            {settingsSavedHint && <span className="text-emerald-300">{settingsSavedHint}</span>}
          </div>
        </div>
      )}
    </section>
  );
}
