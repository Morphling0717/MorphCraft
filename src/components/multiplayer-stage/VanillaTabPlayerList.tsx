import { useQuery } from "@tanstack/react-query";

import {
  commands,
  type P2pRoomStateDto_Serialize,
} from "../../bindings";
import { PlayerFaceAvatar } from "../mc-icons/PlayerFaceAvatar";
import { formatPeerConnectionText } from "./ActiveRoomServerEntry";
import { VanillaPingIcon } from "./VanillaPingIcon";

interface VanillaTabPlayerListProps {
  players: P2pRoomStateDto_Serialize["players"];
  selfSkinDataUrl: string | null;
}

/**
 * Replicates Vanilla Minecraft's in-game Multiplayer `Tab` key Player List (`PlayerTabOverlay`):
 * dark semi-transparent pixel rows with 2D player skin front-face, player name, host/guest tag,
 * connection mode (`直连 / 中继`), millisecond RTT, and official 5-bar green signal sprite.
 */
export function VanillaTabPlayerList({
  players,
  selfSkinDataUrl,
}: VanillaTabPlayerListProps) {
  const defaultSteveQuery = useQuery({
    queryKey: ["account-skin-avatar", null],
    queryFn: () => commands.getAccountSkinAvatarCmd(null),
    staleTime: 300_000,
  });

  const fallbackSteveSkin = defaultSteveQuery.data?.skinDataUrl ?? null;

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between px-1">
        <span className="mc-mp-shadow text-xs font-black text-[#e5e5e5]">
          房间成员 ({players.length})
        </span>
      </div>

      <div className="grid gap-1.5 md:grid-cols-2">
        {players.map((p) => {
          const conn = formatPeerConnectionText(p.connectionKind);
          const skinUrl = p.isSelf
            ? (selfSkinDataUrl ?? fallbackSteveSkin)
            : fallbackSteveSkin;
          const pingMode =
            p.isSelf || p.connectionKind === "local"
              ? "ready"
              : p.connectionKind === "unknown"
                ? "scanning"
                : "ready";

          return (
            <div
              key={`${p.machineId}-${p.name}`}
              className="mc-mp-tab-row flex items-center justify-between gap-2 px-2.5 py-1.5"
            >
              <div className="flex min-w-0 items-center gap-2">
                <PlayerFaceAvatar skinDataUrl={skinUrl} size={24} />
                <span className="truncate text-xs font-black text-white">
                  {p.name}
                </span>
                <span
                  className="shrink-0 text-[10px] font-extrabold"
                  style={{
                    color: p.role === "host" ? "#ffaa00" : "#aaaaaa",
                  }}
                >
                  [{p.role === "host" ? "房主" : "访客"}]
                </span>
                {p.isSelf && (
                  <span className="shrink-0 text-[10px] font-extrabold text-[#55ffff]">
                    [你]
                  </span>
                )}
                {p.vendor && (
                  <span className="truncate text-[10px] font-bold text-[#888888]">
                    {p.vendor}
                  </span>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-2 font-mono text-[11px] font-bold">
                {p.rttMs !== null && (
                  <span className="text-[#d4d4d4]">{p.rttMs} ms</span>
                )}
                <span
                  className="font-sans text-[11px] font-extrabold"
                  style={{ color: conn.color }}
                >
                  {conn.label}
                </span>
                <VanillaPingIcon
                  mode={pingMode}
                  rttMs={p.isSelf ? 1 : p.rttMs}
                  width={18}
                  height={14}
                />
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
