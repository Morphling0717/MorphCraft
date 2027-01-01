import { useEffect, useState } from "react";

import { useCampStore } from "../../stores/campStore";

const PINGING_WAVE = [1, 2, 3, 4, 5, 4, 3, 2] as const;

interface VanillaPingIconProps {
  mode?: "ready" | "scanning" | "unreachable";
  rttMs?: number | null;
  width?: number;
  height?: number;
  title?: string;
}

/**
 * Renders Mojang's official 5-bar green signal indicator (`gui/sprites/server_list/ping_1..5.png`,
 * `pinging_1..5.png`, `unreachable.png`) extracted at runtime from the Minecraft client `.jar`.
 */
export function VanillaPingIcon({
  mode = "ready",
  rttMs = null,
  width = 20,
  height = 16,
  title,
}: VanillaPingIconProps) {
  const items = useCampStore((s) => s.fallbackItemIcons);
  const [waveIdx, setWaveIdx] = useState(0);

  useEffect(() => {
    if (mode !== "scanning") return;
    const timer = window.setInterval(() => {
      setWaveIdx((prev) => (prev + 1) % PINGING_WAVE.length);
    }, 135);
    return () => window.clearInterval(timer);
  }, [mode]);

  const spriteKey = (() => {
    if (mode === "unreachable") return "server_unreachable";
    if (mode === "scanning") {
      return `server_pinging_${PINGING_WAVE[waveIdx] ?? 1}`;
    }
    if (rttMs === null || rttMs < 60) return "server_ping_5";
    if (rttMs < 120) return "server_ping_4";
    if (rttMs < 200) return "server_ping_3";
    if (rttMs < 320) return "server_ping_2";
    return "server_ping_1";
  })();

  const src = items[spriteKey];
  if (!src) {
    return (
      <span
        className="inline-block shrink-0"
        style={{ width, height }}
        aria-hidden="true"
      />
    );
  }

  return (
    <img
      src={src}
      alt=""
      title={title}
      draggable={false}
      width={width}
      height={height}
      className="mc-pixelated inline-block shrink-0 object-contain"
      style={{ width, height }}
    />
  );
}
