import {
  type McIconName,
  McSpriteIcon,
} from "../components/mc-icons/McSpriteIcon";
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
    hotkey?: string;
    icon: McIconName;
  }
> = {
  crafting: {
    title: "新建版本",
    hotkey: "N",
    icon: "crafting_table",
  },
  chest: {
    title: "Mod 管理",
    hotkey: "E",
    icon: "chest",
  },
  enchanting: {
    title: "下载",
    icon: "enchanting_table",
  },
  portal: {
    title: "联机",
    icon: "ender_pearl",
  },
  redstone: {
    title: "设置",
    icon: "comparator",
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
      {/* Screen-Glass Knock Pixel Shockwave Rings */}
      {knockRipples.map((r) => (
        <div
          key={r.id}
          className="mc-knock-ripple"
          style={{ left: `${r.x}px`, top: `${r.y}px` }}
          aria-hidden="true"
        />
      ))}

      {/* Skip hint during opening animation */}
      {introPlaying && (
        <button
          type="button"
          onClick={skipIntro}
          className="mc-btn-3d pointer-events-auto fixed bottom-5 left-1/2 z-40 -translate-x-1/2 px-3.5 py-1.5 text-xs font-extrabold"
        >
          跳过动画
        </button>
      )}

      {/* 5 Floating Vanilla Stone Plaques anchored to 3D Camp Stations */}
      {visible &&
        (Object.keys(STATION_META) as CampStationId[]).map((id) => {
          const anchor = stationAnchors[id];
          if (!anchor?.visible || anchor.x <= 0 || anchor.y <= 0) return null;
          const meta = STATION_META[id];
          const isHovered = hoveredStation === id;

          let subText: string | null = null;
          if (id === "chest" && (modCount > 0 || worldCount > 0)) {
            subText =
              worldCount > 0
                ? `${modCount} 个 Mod · ${worldCount} 个存档`
                : `${modCount} 个 Mod`;
          } else if (id === "portal" && p2pActive) {
            subText = "房间运行中";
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
              <McSpriteIcon name={meta.icon} size={18} />
              <div className="leading-tight">
                <div className="flex items-center gap-1.5 text-xs font-black">
                  <span>{meta.title}</span>
                  {id === "portal" && p2pActive && (
                    <span className="inline-block h-2 w-2 animate-pulse bg-[#80ff20]" />
                  )}
                  {meta.hotkey && (
                    <span className="border border-black/60 bg-black/35 px-1 font-mono text-[9px] font-bold text-white/90">
                      {meta.hotkey}
                    </span>
                  )}
                </div>
                {subText && (
                  <div className="text-[10px] font-bold text-white/85">
                    {subText}
                  </div>
                )}
              </div>
            </button>
          );
        })}
    </>
  );
}
