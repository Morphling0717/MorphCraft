import { useCallback, useRef, useState } from "react";

import {
  type McIconName,
  McSpriteIcon,
} from "../mc-icons/McSpriteIcon";

interface VanillaOptionToggleButtonProps {
  label: string;
  valueText: string;
  lit: boolean;
  icon?: McIconName;
  valueTone?: "green" | "amber" | "neutral";
  disabled?: boolean;
  onClick: () => void;
}

export function VanillaOptionToggleButton({
  label,
  valueText,
  lit,
  icon,
  valueTone,
  disabled,
  onClick,
}: VanillaOptionToggleButtonProps) {
  const toneClass =
    valueTone === "amber"
      ? "text-[#ffcb57]"
      : valueTone === "green" || lit
        ? "text-[#7aff6b]"
        : "text-[#dedede]";

  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="mc-opt-toggle-btn flex h-10 w-full items-center justify-between gap-2 px-3 text-xs font-bold"
    >
      <span className="flex min-w-0 items-center gap-2 truncate">
        <McSpriteIcon
          name={icon ?? (lit ? "copper_bulb_lit" : "copper_bulb")}
          size={18}
        />
        <span className="mc-opt-shadow truncate">{label}:</span>
      </span>
      <span className={`mc-opt-shadow shrink-0 font-black ${toneClass}`}>
        {valueText}
      </span>
    </button>
  );
}

interface VanillaOptionSliderProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  unit: string;
  warning?: boolean;
  disabled?: boolean;
  onChange: (next: number) => void;
}

export function VanillaOptionSlider({
  label,
  value,
  min,
  max,
  step,
  unit,
  warning = false,
  disabled = false,
  onChange,
}: VanillaOptionSliderProps) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const [dragging, setDragging] = useState(false);

  const safeSpan = Math.max(1, max - min);
  const clamped = Math.min(max, Math.max(min, value));
  const ratio = (clamped - min) / safeSpan;

  const updateFromClientX = useCallback(
    (clientX: number) => {
      const el = trackRef.current;
      if (!el || disabled) return;
      const rect = el.getBoundingClientRect();
      const pad = 7;
      const usable = Math.max(1, rect.width - pad * 2);
      const rawRatio = Math.min(1, Math.max(0, (clientX - rect.left - pad) / usable));
      const stepped =
        Math.round((min + rawRatio * (max - min)) / step) * step;
      const next = Math.min(max, Math.max(min, stepped));
      onChange(next);
    },
    [disabled, max, min, onChange, step],
  );

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    updateFromClientX(e.clientX);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging || disabled) return;
    updateFromClientX(e.clientX);
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragging(false);
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      e.preventDefault();
      onChange(Math.max(min, clamped - step));
    } else if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      e.preventDefault();
      onChange(Math.min(max, clamped + step));
    } else if (e.key === "Home") {
      e.preventDefault();
      onChange(min);
    } else if (e.key === "End") {
      e.preventDefault();
      onChange(max);
    }
  };

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={clamped}
      aria-disabled={disabled}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerUp}
      onKeyDown={handleKeyDown}
      className={`mc-opt-slider-track ${dragging ? "is-dragging" : ""} ${
        disabled ? "pointer-events-none opacity-50" : ""
      }`}
    >
      <div
        className="mc-opt-slider-fill"
        style={{
          width: `calc(${(ratio * 100).toFixed(2)}% - 4px)`,
          backgroundColor: warning
            ? "rgba(217, 130, 32, 0.42)"
            : "rgba(60, 133, 39, 0.44)",
        }}
      />
      <div
        className="mc-opt-slider-thumb"
        style={{
          left: `calc(${(ratio * 100).toFixed(2)}% - ${(ratio * 14).toFixed(2)}px)`,
        }}
      />
      <div className="pointer-events-none relative z-10 flex h-full items-center justify-center px-4 text-xs font-black">
        <span
          className={`mc-opt-shadow ${warning ? "text-[#ffd36b]" : "text-white"}`}
        >
          {label}: {clamped} {unit}
        </span>
      </div>
    </div>
  );
}

export interface PixelBarSegment {
  key: string;
  label: string;
  detail: string;
  value: number;
  color: string;
}

export function VanillaPixelSegmentedBar({
  total,
  segments,
}: {
  total: number;
  segments: readonly PixelBarSegment[];
}) {
  const safeTotal = Math.max(1, total);

  return (
    <div className="space-y-2">
      <div className="mc-opt-gauge-track">
        {segments.map((seg) => {
          const pct = Math.max(0, Math.min(100, (seg.value / safeTotal) * 100));
          if (pct <= 0) return null;
          return (
            <div
              key={seg.key}
              style={{
                width: `${pct.toFixed(2)}%`,
                backgroundColor: seg.color,
              }}
              title={`${seg.label}: ${seg.detail}`}
            />
          );
        })}
        <div className="mc-opt-gauge-ticks" />
      </div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px] text-[#d6d6d6]">
        {segments.map((seg) => (
          <div key={seg.key} className="flex items-center gap-1.5">
            <span
              className="inline-block h-2.5 w-2.5 shrink-0 border border-black"
              style={{ backgroundColor: seg.color }}
            />
            <span className="mc-opt-shadow-sm font-semibold">{seg.label}</span>
            <span className="mc-opt-shadow-sm font-mono text-[#b8b8b8]">
              {seg.detail}
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function VanillaRedstoneCircuitBar({
  powered,
  actionLabel,
  onAction,
}: {
  powered: boolean;
  actionLabel?: string;
  onAction?: () => void;
}) {
  return (
    <div className="mc-opt-slot-box flex items-center gap-2.5 px-3 py-2">
      <McSpriteIcon
        name={powered ? "redstone_torch" : "redstone_torch_off"}
        size={18}
      />
      <div
        className={`mc-opt-redstone-wire ${powered ? "is-powered" : ""}`}
        aria-hidden="true"
      />
      <span
        className={`mc-opt-shadow-sm shrink-0 text-[11px] font-bold ${
          powered ? "text-[#ff7b7b]" : "text-[#9c9c9c]"
        }`}
      >
        {powered ? "高级设置已启用" : "高级设置已隐藏"}
      </span>
      {powered && actionLabel && onAction && (
        <button
          type="button"
          onClick={onAction}
          className="mc-opt-toggle-btn shrink-0 px-2.5 py-1 text-[11px] font-bold"
        >
          <span className="mc-opt-shadow-sm">{actionLabel}</span>
        </button>
      )}
    </div>
  );
}
