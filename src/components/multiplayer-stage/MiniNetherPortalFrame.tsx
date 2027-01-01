import { forwardRef } from "react";

import { useCampStore } from "../../stores/campStore";

const SPARK_OFFSETS: ReadonlyArray<{ dx: string; dy: string }> = [
  { dx: "-18px", dy: "-20px" },
  { dx: "16px", dy: "-22px" },
  { dx: "-22px", dy: "8px" },
  { dx: "20px", dy: "10px" },
  { dx: "2px", dy: "-26px" },
  { dx: "-8px", dy: "16px" },
];

// Authentic Vanilla minimum 4x5 Nether Portal grid (4 blocks wide x 5 blocks tall, 2x3 interior)
// 1 = obsidian, 2 = crying_obsidian, 0 = 2x3 portal opening
const PORTAL_GRID: ReadonlyArray<ReadonlyArray<0 | 1 | 2>> = [
  [1, 1, 2, 1],
  [1, 0, 0, 1],
  [2, 0, 0, 1],
  [1, 0, 0, 2],
  [1, 2, 1, 1],
];

interface MiniNetherPortalFrameProps {
  lit: boolean;
  highlightDrop?: boolean;
  sparkSeq?: number;
  showJoinOnHover?: boolean;
  title?: string;
  onClick?: () => void;
}

/**
 * Renders an authentic 4x5 Vanilla Minecraft Nether Portal (`18x18` crisp pixels per block =
 * `72x90` voxel grid + `2px` border = `76x94`, strictly 2x3 interior blocks).
 * Shared between the idle Flint-and-Steel creation row and the active room server entry so
 * igniting a room keeps the exact 4x5 portal geometry with zero 1:1 square distortion.
 */
export const MiniNetherPortalFrame = forwardRef<
  HTMLDivElement,
  MiniNetherPortalFrameProps
>(function MiniNetherPortalFrame(
  {
    lit,
    highlightDrop = false,
    sparkSeq = 0,
    showJoinOnHover = false,
    title,
    onClick,
  },
  ref,
) {
  const blocks = useCampStore((s) => s.blockTextures);
  const items = useCampStore((s) => s.fallbackItemIcons);

  const obsidianUrl = blocks.obsidian;
  const cryingUrl = blocks.crying_obsidian ?? obsidianUrl;
  const portalUrl = blocks.nether_portal;
  const joinIconSrc = items.server_join_highlighted ?? items.server_join;
  const interactive = Boolean(onClick);

  return (
    <div
      ref={ref}
      onClick={onClick}
      title={title}
      className={`mc-mp-portal-frame relative grid shrink-0 border-2 border-black bg-[#07040c] transition ${
        interactive ? "cursor-pointer" : ""
      } ${
        highlightDrop
          ? "ring-2 ring-[#fde047]"
          : interactive
            ? "hover:brightness-110"
            : ""
      }`}
      style={{
        width: 76,
        height: 94,
        gridTemplateColumns: "repeat(4, 18px)",
        gridTemplateRows: "repeat(5, 18px)",
      }}
    >
      {PORTAL_GRID.flatMap((row, ry) =>
        row.map((cell, rx) => {
          if (cell === 0) {
            return (
              <div
                key={`${ry}-${rx}`}
                className={`mc-pixelated relative overflow-hidden ${
                  lit && portalUrl ? "mc-mp-portal-cell-lit" : ""
                }`}
                style={
                  lit && portalUrl
                    ? {
                        backgroundImage: `url("${portalUrl}")`,
                        backgroundColor: "#7e22ce",
                        boxShadow: "inset 0 0 5px rgba(233, 213, 255, 0.45)",
                      }
                    : {
                        backgroundColor: highlightDrop
                          ? "rgba(251, 191, 36, 0.26)"
                          : "#090510",
                      }
                }
              />
            );
          }
          const tex = cell === 2 ? cryingUrl : obsidianUrl;
          return (
            <div
              key={`${ry}-${rx}`}
              className="mc-pixelated bg-[#1a1225]"
              style={
                tex
                  ? {
                      backgroundImage: `url("${tex}")`,
                      backgroundSize: "18px 18px",
                    }
                  : undefined
              }
            />
          );
        }),
      )}

      {/* Flint-and-Steel ignition spark particles */}
      {sparkSeq > 0 && (
        <div
          key={sparkSeq}
          className="pointer-events-none absolute top-1/2 left-1/2"
        >
          {SPARK_OFFSETS.map((sp, idx) => (
            <span
              key={idx}
              className="mc-flint-spark"
              style={
                {
                  "--spark-dx": sp.dx,
                  "--spark-dy": sp.dy,
                } as React.CSSProperties
              }
            />
          ))}
        </div>
      )}

      {/* Optional Hover-Only Launch Arrow Overlay when direct game launch is available */}
      {showJoinOnHover && (
        <div className="mc-mp-join-overlay">
          {joinIconSrc ? (
            <img
              src={joinIconSrc}
              alt="启动"
              draggable={false}
              className="mc-pixelated h-8 w-8 object-contain"
            />
          ) : (
            <span className="mc-mp-shadow text-lg font-black text-[#ffffa0]">
              ▶
            </span>
          )}
        </div>
      )}
    </div>
  );
});
