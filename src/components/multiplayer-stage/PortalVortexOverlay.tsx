import { useEffect, useRef } from "react";

import { useCampStore } from "../../stores/campStore";
import { useUiStore } from "../../stores/uiStore";

const ENTER_DIVE_MS = 250;
const ENTER_CLEAR_MS = 220;
const EXIT_PEAK_MS = 110;
const EXIT_TOTAL_MS = 270;
const REDUCED_CLEAR_MS = 120;

/**
 * Authentic Vanilla Minecraft Nether Portal Purple Chaos Curtain (`nether_portal.png`).
 * Renders the official 32-frame Mojang `16x512` `nether_portal.png` sprite sheet at crisp integer
 * pixel resolution with Vanilla's signature horizontal portal sine-wave wobble as you step across
 * dimensions between the Overworld Basecamp and the Nether Multiplayer World.
 */
export function PortalVortexOverlay() {
  const portalTransition = useCampStore((s) => s.portalTransition);
  const portalTexSrc = useCampStore((s) => s.blockTextures.nether_portal);
  const setCampDimension = useCampStore((s) => s.setCampDimension);
  const setPortalTransitionPhase = useCampStore(
    (s) => s.setPortalTransitionPhase,
  );
  const skipPortalTransition = useCampStore((s) => s.skipPortalTransition);
  const reducedMotion = useUiStore((s) => s.reducedMotion);

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const portalImgRef = useRef<HTMLImageElement | null>(null);

  useEffect(() => {
    if (!portalTexSrc) return;
    const img = new Image();
    img.src = portalTexSrc;
    img.onload = () => {
      portalImgRef.current = img;
    };
  }, [portalTexSrc]);

  useEffect(() => {
    const { phase, startedAtMs } = portalTransition;
    if (phase === "idle") return;

    let rafId: number | null = null;
    let exitSwapped = false;

    const tick = (nowMs: number) => {
      const canvas = canvasRef.current;
      const elapsed = Math.max(0, nowMs - startedAtMs);
      let alpha = 0;

      if (phase === "entering-dive") {
        if (elapsed >= ENTER_DIVE_MS) {
          setCampDimension("nether");
          setPortalTransitionPhase("entering-clear");
          useCampStore.setState((s) => ({
            portalTransition: {
              ...s.portalTransition,
              phase: "entering-clear",
              startedAtMs: nowMs,
            },
          }));
          return;
        }
        const t = elapsed / ENTER_DIVE_MS;
        alpha = t * t * (3 - 2 * t);
      } else if (phase === "entering-clear") {
        const dur = reducedMotion ? REDUCED_CLEAR_MS : ENTER_CLEAR_MS;
        if (elapsed >= dur) {
          setPortalTransitionPhase("idle");
          return;
        }
        const t = elapsed / dur;
        alpha = 1 - t * t;
      } else if (phase === "exiting") {
        if (!exitSwapped && elapsed >= EXIT_PEAK_MS) {
          exitSwapped = true;
          setCampDimension("overworld");
        }
        if (elapsed >= EXIT_TOTAL_MS) {
          setCampDimension("overworld");
          setPortalTransitionPhase("idle");
          return;
        }
        alpha =
          elapsed < EXIT_PEAK_MS
            ? (elapsed / EXIT_PEAK_MS) * 0.92
            : (1 - (elapsed - EXIT_PEAK_MS) / (EXIT_TOTAL_MS - EXIT_PEAK_MS)) *
              0.92;
      }

      if (canvas) {
        const ctx = canvas.getContext("2d");
        if (ctx) {
          const bufW = 320;
          const bufH = 200;
          if (canvas.width !== bufW || canvas.height !== bufH) {
            canvas.width = bufW;
            canvas.height = bufH;
          }
          ctx.imageSmoothingEnabled = false;
          ctx.clearRect(0, 0, bufW, bufH);

          ctx.globalAlpha = Math.max(0, Math.min(1, alpha));
          ctx.fillStyle = "#2b0745";
          ctx.fillRect(0, 0, bufW, bufH);

          const img = portalImgRef.current;
          if (img && img.naturalWidth > 0) {
            const fw = img.naturalWidth;
            const frameCount = Math.max(1, Math.floor(img.naturalHeight / fw));
            const frameA = Math.floor(nowMs / 45) % frameCount;
            const frameB = (frameA + Math.floor(frameCount / 2)) % frameCount;
            const tile = 32;

            // Primary crisp pixelated portal tile sheet with Vanilla horizontal sine wobble
            for (let ty = -tile; ty < bufH + tile; ty += tile) {
              const wobble = reducedMotion
                ? 0
                : Math.round(Math.sin(ty * 0.055 + nowMs * 0.011) * 6);
              for (let tx = -tile; tx < bufW + tile; tx += tile) {
                ctx.drawImage(
                  img,
                  0,
                  frameA * fw,
                  fw,
                  fw,
                  tx + wobble,
                  ty,
                  tile,
                  tile,
                );
              }
            }

            // Secondary offset layer for dense swirling purple portal depth
            ctx.globalAlpha = Math.max(0, Math.min(1, alpha * 0.55));
            const driftX = reducedMotion
              ? 8
              : Math.round(Math.cos(nowMs * 0.008) * 10);
            const driftY = reducedMotion
              ? 8
              : Math.round(Math.sin(nowMs * 0.009) * 8);
            for (let ty = -tile; ty < bufH + tile; ty += tile) {
              for (let tx = -tile; tx < bufW + tile; tx += tile) {
                ctx.drawImage(
                  img,
                  0,
                  frameB * fw,
                  fw,
                  fw,
                  tx + driftX,
                  ty + driftY,
                  tile,
                  tile,
                );
              }
            }
          }

          // Deep obsidian-amethyst portal border vignette
          ctx.globalAlpha = Math.max(0, Math.min(1, alpha * 0.62));
          const grad = ctx.createRadialGradient(
            bufW * 0.5,
            bufH * 0.5,
            bufH * 0.16,
            bufW * 0.5,
            bufH * 0.5,
            bufW * 0.62,
          );
          grad.addColorStop(0, "rgba(192, 132, 252, 0.12)");
          grad.addColorStop(1, "rgba(17, 3, 28, 0.88)");
          ctx.fillStyle = grad;
          ctx.fillRect(0, 0, bufW, bufH);
          ctx.globalAlpha = 1;
        }
      }

      rafId = window.requestAnimationFrame(tick);
    };

    rafId = window.requestAnimationFrame(tick);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
    };
  }, [
    portalTransition,
    reducedMotion,
    setCampDimension,
    setPortalTransitionPhase,
  ]);

  if (portalTransition.phase === "idle") return null;

  return (
    <canvas
      ref={canvasRef}
      onClick={() =>
        skipPortalTransition(
          portalTransition.phase === "exiting" ? "overworld" : "nether",
        )
      }
      className="mc-pixelated pointer-events-auto fixed inset-0 z-45 h-full w-full cursor-pointer"
      aria-hidden="true"
    />
  );
}
