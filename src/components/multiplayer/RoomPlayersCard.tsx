import { Users } from "lucide-react";

import type { P2pRoomStateDto_Serialize, PeerConnectionKind } from "../../bindings";

export function formatConnectionBadge(kind: PeerConnectionKind): {
  label: string;
  className: string;
} {
  switch (kind) {
    case "direct":
      return {
        label: "直连",
        className: "border-emerald-500/35 bg-emerald-500/15 text-emerald-300",
      };
    case "relay":
      return {
        label: "中继",
        className: "border-amber-500/35 bg-amber-500/15 text-amber-300",
      };
    case "local":
      return {
        label: "本机",
        className: "border-slate-700 bg-slate-800/80 text-slate-300",
      };
    default:
      return {
        label: "连接中",
        className: "border-slate-700 bg-slate-800/80 text-slate-400",
      };
  }
}

export function RoomPlayersCard({
  players,
}: {
  players: P2pRoomStateDto_Serialize["players"];
}) {
  return (
    <section className="rounded-3xl border border-slate-800 bg-slate-900/80 p-5 shadow-xl">
      <div className="mb-3 flex items-center justify-between">
        <h4 className="flex items-center gap-2 text-sm font-bold text-slate-100">
          <Users className="h-4 w-4 text-emerald-400" />
          房间成员 ({players.length})
        </h4>
      </div>

      <div className="space-y-2">
        {players.map((p) => {
          const badge = formatConnectionBadge(p.connectionKind);
          return (
            <div
              key={`${p.machineId}-${p.name}`}
              className="flex flex-wrap items-center justify-between gap-2 rounded-2xl border border-slate-800/90 bg-slate-950/75 px-4 py-2.5"
            >
              <div className="flex items-center gap-2.5">
                <span className="text-sm font-semibold text-slate-100">{p.name}</span>
                <span
                  className={`rounded-md px-1.5 py-0.5 text-[10px] font-medium ${
                    p.role === "host"
                      ? "bg-emerald-500/20 text-emerald-300"
                      : "bg-slate-800 text-slate-300"
                  }`}
                >
                  {p.role === "host" ? "房主" : "访客"}
                </span>
                {p.isSelf && (
                  <span className="rounded-md bg-cyan-500/15 px-1.5 py-0.5 text-[10px] text-cyan-300">
                    你
                  </span>
                )}
                <span className="text-[11px] text-slate-500">{p.vendor}</span>
              </div>

              <div className="flex items-center gap-2 font-mono text-xs">
                {p.rttMs !== null && <span className="text-slate-300">{p.rttMs} ms</span>}
                <span
                  className={`rounded-full border px-2 py-0.5 font-sans text-[11px] ${badge.className}`}
                >
                  {badge.label}
                </span>
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
