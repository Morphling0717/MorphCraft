import type {
  P2pNodeEndpointDto_Serialize,
  P2pRoomStateDto_Serialize,
} from "../../bindings";
import { VanillaPingIcon } from "./VanillaPingIcon";

function formatNodeSource(
  source: P2pNodeEndpointDto_Serialize["source"],
): string {
  switch (source) {
    case "custom":
      return "自定义";
    case "terracotta":
      return "陶瓦节点";
    case "publicCommunity":
      return "公共节点";
  }
}

interface VanillaNodePingPanelProps {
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

export function VanillaNodePingPanel({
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
}: VanillaNodePingPanelProps) {
  return (
    <div className="mc-mp-inset-box space-y-3 p-3.5 text-xs">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="mc-mp-shadow font-black text-white">
          节点测速与网络设置
        </span>
        <button
          type="button"
          disabled={probingNodes}
          onClick={onProbeNodes}
          className="mc-btn-3d px-3 py-1 text-xs font-extrabold disabled:opacity-50"
        >
          {probingNodes ? "正在测速..." : "节点测速"}
        </button>
      </div>

      {(roomState.localVirtualIpv4 || roomState.localNatType) && (
        <div className="flex flex-wrap gap-2 font-mono text-[11px] font-bold text-[#d4d4d4]">
          {roomState.localVirtualIpv4 && (
            <span className="border border-[#484848] bg-black/80 px-2 py-1">
              虚拟 IP: {roomState.localVirtualIpv4}
            </span>
          )}
          {roomState.localNatType && (
            <span className="border border-[#484848] bg-black/80 px-2 py-1">
              NAT 类型: {roomState.localNatType}
            </span>
          )}
        </div>
      )}

      <div className="space-y-1.5">
        {displayedNodes.map((node) => {
          const pingMode =
            probingNodes
              ? "scanning"
              : node.reachable === false
                ? "unreachable"
                : node.reachable === true
                  ? "ready"
                  : "scanning";
          return (
            <div
              key={node.url}
              className="mc-mp-tab-row flex items-center justify-between gap-2 px-2.5 py-1.5 font-mono text-[11px]"
            >
              <span className="truncate text-[#e5e5e5]">{node.url}</span>
              <div className="flex shrink-0 items-center gap-2">
                <span className="border border-[#505050] bg-black/65 px-1.5 py-0.5 font-sans text-[10px] font-bold text-[#aaaaaa]">
                  {formatNodeSource(node.source)}
                </span>
                {node.reachable === true && (
                  <span className="font-bold text-[#55ff55]">
                    {node.rttMs !== null ? `${node.rttMs} ms` : "可用"}
                  </span>
                )}
                {node.reachable === false && (
                  <span className="font-bold text-[#ff5555]">超时</span>
                )}
                <VanillaPingIcon
                  mode={pingMode}
                  rttMs={node.rttMs}
                  width={18}
                  height={14}
                />
              </div>
            </div>
          );
        })}
      </div>

      <div className="grid gap-3 md:grid-cols-2">
        <div className="space-y-1">
          <label className="mc-mp-shadow-sm block font-bold text-[#d4d4d4]">
            自定义中继节点（每行一个，如 tcp://...）
          </label>
          <textarea
            rows={3}
            value={customNodesDraft}
            onChange={(e) => onChangeCustomNodesDraft(e.target.value)}
            placeholder="tcp://example.com:11010"
            className="mc-mp-input w-full p-2 font-mono text-xs"
          />
        </div>
        <div className="space-y-1">
          <label className="mc-mp-shadow-sm block font-bold text-[#d4d4d4]">
            自定义 easytier-core 路径（留空使用内置版）
          </label>
          <input
            type="text"
            value={customPathDraft}
            onChange={(e) => onChangeCustomPathDraft(e.target.value)}
            placeholder="D:\Tools\easytier-core.exe"
            className="mc-mp-input w-full px-2.5 py-1.5 font-mono text-xs"
          />
        </div>
      </div>

      <div className="flex items-center gap-2.5">
        <button
          type="button"
          disabled={savingSettings}
          onClick={onSaveNetworkSettings}
          className="mc-btn-3d px-3.5 py-1 text-xs font-extrabold disabled:opacity-50"
        >
          {savingSettings ? "正在保存..." : "保存网络设置"}
        </button>
        {settingsSavedHint && (
          <span className="mc-mp-shadow-sm font-bold text-[#55ff55]">
            {settingsSavedHint}
          </span>
        )}
      </div>
    </div>
  );
}
