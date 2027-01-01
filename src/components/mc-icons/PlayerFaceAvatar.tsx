import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { commands } from "../../bindings";

const faceCache = new Map<string, string>();

function renderPlayerFaceDataUrl(img: HTMLImageElement): string | null {
  const w = img.naturalWidth || img.width;
  const h = img.naturalHeight || img.height;
  if (w < 64 || h < 32) return null;

  const scale = w / 64;
  const headX = Math.round(8 * scale);
  const headY = Math.round(8 * scale);
  const headSize = Math.round(8 * scale);
  const hatX = Math.round(40 * scale);
  const hatY = Math.round(8 * scale);

  // Check if the outer hat/hair overlay contains valid visible pixels
  // (avoids solid opaque black/white artifact blocks from ancient 64x32 skins)
  let drawHat = false;
  if (hatX + headSize <= w && hatY + headSize <= h) {
    const probe = document.createElement("canvas");
    probe.width = headSize;
    probe.height = headSize;
    const pctx = probe.getContext("2d");
    if (pctx) {
      pctx.drawImage(
        img,
        hatX,
        hatY,
        headSize,
        headSize,
        0,
        0,
        headSize,
        headSize,
      );
      const pixels = pctx.getImageData(0, 0, headSize, headSize).data;
      let anyVisible = false;
      let anyTransparent = false;
      let firstR = -1;
      let firstG = -1;
      let firstB = -1;
      let allUniformColor = true;

      for (let i = 0; i < pixels.length; i += 4) {
        const r = pixels[i]!;
        const g = pixels[i + 1]!;
        const b = pixels[i + 2]!;
        const a = pixels[i + 3]!;
        if (a > 10) {
          anyVisible = true;
          if (firstR === -1) {
            firstR = r;
            firstG = g;
            firstB = b;
          } else if (r !== firstR || g !== firstG || b !== firstB) {
            allUniformColor = false;
          }
        }
        if (a < 250) {
          anyTransparent = true;
        }
      }

      const isLegacySolidArtifact =
        w === h * 2 && !anyTransparent && allUniformColor;
      drawHat = anyVisible && !isLegacySolidArtifact;
    }
  }

  // Render crisp 64x64 pixel-art front face (base head slightly inset when hat layer exists,
  // giving the authentic PCL2 / NameMC outer-hair depth!)
  const out = document.createElement("canvas");
  out.width = 64;
  out.height = 64;
  const ctx = out.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = false;

  if (drawHat) {
    ctx.drawImage(img, headX, headY, headSize, headSize, 3, 3, 58, 58);
    ctx.drawImage(img, hatX, hatY, headSize, headSize, 0, 0, 64, 64);
  } else {
    ctx.drawImage(img, headX, headY, headSize, headSize, 0, 0, 64, 64);
  }

  return out.toDataURL("image/png");
}

interface PlayerFaceAvatarProps {
  skinDataUrl: string | null | undefined;
  size?: number;
  className?: string;
}

export function PlayerFaceAvatar({
  skinDataUrl,
  size = 28,
  className = "",
}: PlayerFaceAvatarProps) {
  const [faceUrl, setFaceUrl] = useState<string | null>(() =>
    skinDataUrl ? (faceCache.get(skinDataUrl) ?? null) : null,
  );

  useEffect(() => {
    if (!skinDataUrl) {
      setFaceUrl(null);
      return;
    }
    const cached = faceCache.get(skinDataUrl);
    if (cached) {
      setFaceUrl(cached);
      return;
    }

    let cancelled = false;
    const img = new Image();
    img.onload = () => {
      if (cancelled) return;
      const rendered = renderPlayerFaceDataUrl(img);
      if (rendered) {
        if (faceCache.size > 64) faceCache.clear();
        faceCache.set(skinDataUrl, rendered);
        setFaceUrl(rendered);
      }
    };
    img.src = skinDataUrl;
    return () => {
      cancelled = true;
    };
  }, [skinDataUrl]);

  return (
    <span
      className={`mc-face-slot inline-flex shrink-0 items-center justify-center overflow-hidden ${className}`}
      style={{ width: size, height: size }}
    >
      {faceUrl ? (
        <img
          src={faceUrl}
          alt=""
          draggable={false}
          className="mc-pixelated h-full w-full object-contain"
        />
      ) : (
        <span className="h-full w-full bg-[#8b8b8b]" aria-hidden="true" />
      )}
    </span>
  );
}

export function AccountSkinFaceById({
  accountId,
  size = 32,
  className = "",
}: {
  accountId: string;
  size?: number;
  className?: string;
}) {
  const query = useQuery({
    queryKey: ["account-skin-avatar", accountId],
    queryFn: () => commands.getAccountSkinAvatarCmd(accountId),
    staleTime: 120_000,
  });

  return (
    <PlayerFaceAvatar
      skinDataUrl={query.data?.skinDataUrl}
      size={size}
      className={className}
    />
  );
}
