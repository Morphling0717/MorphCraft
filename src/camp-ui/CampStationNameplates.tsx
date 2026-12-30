import {
   Archive,
  Compass,
  Hammer,
  SlidersHorizontal,
  Users,
} from "lucide-react";

import { type CampStationId, useCampStore } from "../stores/campStore";

interface CampStationNameplatesProps {
  visible: boolean;
  modCount: number;
  worldCount: number;
  p2pActive: boolean;
  onActivateStation: (station: CampStationId) => void;
}

const STATION_META: Record<
  CampStationId,
  {
    title: string;
    defaultSub: string;
    hotkey?: string;
    icon: typeof Hammer;
  }
> = {
  crafting: {
    title: "工作台",
    defaultSub: "新建版本 · 导入包",
    hotkey: "N",
    icon: Hammer,
  },
  chest: {
    title: "储物箱",
    defaultSub: "Mod · 光影 · 存档",
    hotkey: "E",
    icon: Archive,
  },
  enchanting: {
    title: "附魔书亭",
    defaultSub: "下载 Mod 与整合包",
    icon: Compass,
  },
  portal: {
    title: "下界传送门",
    defaultSub: "免公网联机大厅",
    icon: Users,
  },
  redstone: {
    title: "红石讲台",
    defaultSub: "全局设置与缓存",
    icon: SlidersHorizontal,
  },
};

export function CampStationNameplates({
  visible,
  modCount,
  worldCount,
  p2pActive,
  onActivateStation,
}: CampStationNameplatesProps) {
  const introPlaying = useCampStore((s) => s.introPlaying);
  const hoveredStation = useCampStore((s) => s.hoveredStation);
  const stationAnchors = useCampStore((s) => s.stationAnchors);
  const knockRipples = useCampStore((s) => s.knockRipples);
  const setHoveredStation = useCampStore((s) => s.setHoveredStation);
  const skipIntro = useCampStore((s) => s.skipIntro);

  return (
    <>
      {/* Fourth-Wall Glass-Knock Pixel Shockwave Rings */}
      {knockRipples.map((r) => (
        <div
          key={r.id}
          className="mc-knock-ripple"
          style={{ left: `${r.x}px`, top: `${r.y}px` }}
          aria-hidden="true"
        />
      ))}

      {/* Whisper skip hint during the 1.72s opening animation */}
      {introPlaying && (
        <button
          type="button"
          onClick={skipIntro}
          className="mc-slab pointer-events-auto fixed bottom-5 left-1/2 z-40 -translate-x-1/2 px-3.5 py-1.5 text-[11px] font-bold tracking-wide text-white/80 transition hover:text-white"
        >
          点击任意处或按 空格 跳过登场动画
        </button>
      )}

      {/* 5 Floating Minecraft Entity Nameplates anchored to 3D Camp Stations */}
      {visible &&
        (Object.keys(STATION_META) as CampStationId[]).map((id) => {
          const anchor = stationAnchors[id];
          if (!anchor?.visible || anchor.x <= 0 || anchor.y <= 0) return null;
          const meta = STATION_META[id];
          const Icon = meta.icon;
          const isHovered = hoveredStation === id;

          let subText = meta.defaultSub;
          if (id === "chest") {
            subText =
              modCount > 0 || worldCount > 0
                ? `${modCount} 个 Mod · ${worldCount} 个存档`
                : "Mod · 光影 · 存档";
          } else if (id === "portal" && p2pActive) {
            subText = "联机房间运行中";
          }

          return (
            <button
              key={id}
              type="button"
              tabIndex={introPlaying ? -1 : 0}
              onMouseEnter={() => setHoveredStation(id)}
              onMouseLeave={() =>
                setHoveredStation(hoveredStation === id ? null : hoveredStation)
              }
              onClick={() => onActivateStation(id)}
              className={`mc-nameplate z-20 flex items-center gap-2 text-left transition-opacity duration-400 ${
                introPlaying
                  ? "pointer-events-none opacity-0"
                  : "pointer-events-auto opacity-100"
              } ${isHovered ? "is-hovered" : ""}`}
              style={{
                left: `${Math.max(76, anchor.x)}px`,
                top: `${Math.max(66, anchor.y)}px`,
              }}
            >
              <Icon
                className="h-3.5 w-3.5 shrink-0"
                style={{
                  color:
                    id === "portal" && p2pActive
                      ? "#c084fc"
                      : "var(--mc-accent)",
                }}
              />
              <div className="leading-tight">
                <div className="flex items-center gap-1.5 text-xs font-black text-white">
                  <span>{meta.title}</span>
                  {id === "portal" && p2pActive && (
                    <span className="inline-block h-2 w-2 animate-pulse bg-purple-400" />
                  )}
                  {meta.hotkey && (
                    <span className="border border-white/20 bg-black/50 px-1 font-mono text-[9px] font-bold text-white/70">
                      {meta.hotkey}
                    </span>
                  )}
                </div>
                <div className="text-[10px] font-semibold text-white/65">
                  {subText}
                </div>
              </div>
            </button>
          );
        })}
    </>
  );
}
