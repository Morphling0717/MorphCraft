import { useEffect, useState } from "react";

import { useCampStore } from "../../stores/campStore";

export type McIconName =
  | "chest"
  | "crafting_table"
  | "grass_block"
  | "enchanting_table"
  | "enchanted_book"
  | "painting"
  | "ender_eye"
  | "filled_map"
  | "clock_00"
  | "compass_16"
  | "ender_pearl"
  | "comparator"
  | "knowledge_book"
  | "bundle"
  | "hopper"
  | "emerald"
  | "writable_book"
  | "spyglass"
  | "iron_pickaxe"
  | "barrier"
  | "name_tag"
  | "lapis_lazuli"
  | "book"
  | "flint_and_steel"
  | "armor_stand"
  | "diamond"
  | "cauldron"
  | "experience_bottle"
  | "repeater"
  | "lava_bucket"
  | "copper_bulb"
  | "copper_bulb_lit"
  | "redstone_torch"
  | "redstone_torch_off";

const MAX_ISOMETRIC_CACHE_ENTRIES = 64;
const isometricCache = new Map<string, string>();
const isometricInflight = new Map<string, Promise<string | null>>();

function setIsometricCacheBounded(key: string, dataUrl: string) {
  if (isometricCache.size >= MAX_ISOMETRIC_CACHE_ENTRIES) {
    const oldest = isometricCache.keys().next().value;
    if (oldest !== undefined) isometricCache.delete(oldest);
  }
  isometricCache.set(key, dataUrl);
}

function loadImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("failed to decode sprite"));
    img.src = src;
  });
}

function makeSubCanvas(
  w: number,
  h: number,
  draw: (ctx: CanvasRenderingContext2D) => void,
): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const ctx = c.getContext("2d");
  if (ctx) {
    ctx.imageSmoothingEnabled = false;
    draw(ctx);
  }
  return c;
}

/**
 * Projects three official square Mojang textures (top, left-front, right-side) onto a crisp
 * 32x32 isometric Minecraft inventory block icon with authentic directional shading.
 */
function renderIsometricCube(
  topFace: CanvasImageSource,
  leftFace: CanvasImageSource,
  rightFace: CanvasImageSource,
  facePx: number,
  heightRatio = 1,
): string | null {
  const out = document.createElement("canvas");
  out.width = 32;
  out.height = 32;
  const ctx = out.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = false;

  const h = 14 * heightRatio;
  const cx = 16;
  const cy = 16 + (14 - h) * 0.5;
  const dx = 13;
  const dy = 6.5;

  // 1. Top diamond: (cx, cy-2*dy) -> (cx+dx, cy-dy) -> (cx, cy) -> (cx-dx, cy-dy)
  ctx.save();
  ctx.setTransform(
    dx / facePx,
    dy / facePx,
    -dx / facePx,
    dy / facePx,
    cx,
    cy - 2 * dy,
  );
  ctx.drawImage(topFace, 0, 0, facePx, facePx);
  ctx.restore();

  // 2. Left/front face (slightly shaded like Minecraft GUI item lighting)
  ctx.save();
  ctx.setTransform(
    dx / facePx,
    dy / facePx,
    0,
    h / facePx,
    cx - dx,
    cy - dy,
  );
  ctx.drawImage(leftFace, 0, 0, facePx, facePx);
  ctx.fillStyle = "rgba(0, 0, 0, 0.14)";
  ctx.fillRect(0, 0, facePx, facePx);
  ctx.restore();

  // 3. Right/side face (darker shadow side)
  ctx.save();
  ctx.setTransform(
    dx / facePx,
    -dy / facePx,
    0,
    h / facePx,
    cx,
    cy,
  );
  ctx.drawImage(rightFace, 0, 0, facePx, facePx);
  ctx.fillStyle = "rgba(0, 0, 0, 0.32)";
  ctx.fillRect(0, 0, facePx, facePx);
  ctx.restore();

  return out.toDataURL("image/png");
}

async function buildIsometricBlockDataUrl(
  kind:
    | "chest"
    | "crafting_table"
    | "grass_block"
    | "enchanting_table"
    | "copper_bulb"
    | "copper_bulb_lit",
  items: Readonly<Record<string, string>>,
  blocks: Readonly<Record<string, string>>,
): Promise<string | null> {
  if (kind === "copper_bulb" || kind === "copper_bulb_lit") {
    const src = blocks[kind] ?? items[kind];
    if (!src) return null;
    const img = await loadImage(src);
    return renderIsometricCube(img, img, img, 16);
  }

  if (kind === "enchanting_table") {
    const topSrc = blocks.enchanting_table_top ?? items.enchanting_table_top;
    const sideSrc = blocks.enchanting_table_side ?? items.enchanting_table_side;
    if (!topSrc || !sideSrc) return null;
    const [topImg, sideImg] = await Promise.all([
      loadImage(topSrc),
      loadImage(sideSrc),
    ]);
    const s = (sideImg.naturalWidth || 16) / 16;
    // Vanilla enchanting_table_side.png has 4px transparent top and 12px solid table side (y: 4..16)
    const croppedSide = makeSubCanvas(16, 16, (c) => {
      c.drawImage(sideImg, 0, 4 * s, 16 * s, 12 * s, 0, 0, 16, 16);
    });
    return renderIsometricCube(topImg, croppedSide, croppedSide, 16, 0.75);
  }

  if (kind === "chest") {
    const chestSheet = items.chest_normal;
    if (!chestSheet) return null;
    const img = await loadImage(chestSheet);
    const s = (img.naturalWidth || 64) / 64;

    const topFace = makeSubCanvas(14, 14, (c) => {
      c.drawImage(img, 28 * s, 0, 14 * s, 14 * s, 0, 0, 14, 14);
    });
    const frontFace = makeSubCanvas(14, 14, (c) => {
      // Lid front (top 5px) + base front (bottom 9px) + official silver latch (1,1,2,4)
      c.drawImage(img, 14 * s, 14 * s, 14 * s, 5 * s, 0, 0, 14, 5);
      c.drawImage(img, 14 * s, 33 * s, 14 * s, 9 * s, 0, 5, 14, 9);
      c.drawImage(img, 1 * s, 1 * s, 2 * s, 4 * s, 6, 3, 2, 4);
    });
    const sideFace = makeSubCanvas(14, 14, (c) => {
      c.drawImage(img, 0, 14 * s, 14 * s, 5 * s, 0, 0, 14, 5);
      c.drawImage(img, 0, 33 * s, 14 * s, 9 * s, 0, 5, 14, 9);
    });
    return renderIsometricCube(topFace, frontFace, sideFace, 14);
  }

  if (kind === "crafting_table") {
    const topSrc = blocks.crafting_table_top;
    const frontSrc = blocks.crafting_table_front;
    const sideSrc = blocks.crafting_table_side ?? frontSrc;
    if (!topSrc || !frontSrc || !sideSrc) return null;
    const [topImg, frontImg, sideImg] = await Promise.all([
      loadImage(topSrc),
      loadImage(frontSrc),
      loadImage(sideSrc),
    ]);
    return renderIsometricCube(topImg, frontImg, sideImg, 16);
  }

  const topSrc = blocks.grass_block_top;
  const sideSrc = blocks.grass_block_side;
  if (!topSrc || !sideSrc) return null;
  const [topImg, sideImg] = await Promise.all([
    loadImage(topSrc),
    loadImage(sideSrc),
  ]);
  const tintedTop = makeSubCanvas(16, 16, (c) => {
    c.drawImage(topImg, 0, 0, 16, 16);
    c.globalCompositeOperation = "multiply";
    c.fillStyle = "#79c05a";
    c.fillRect(0, 0, 16, 16);
    c.globalCompositeOperation = "destination-in";
    c.drawImage(topImg, 0, 0, 16, 16);
  });
  return renderIsometricCube(tintedTop, sideImg, sideImg, 16);
}

interface McSpriteIconProps {
  name: McIconName;
  size?: number;
  className?: string;
}

export function McSpriteIcon({
  name,
  size = 16,
  className = "",
}: McSpriteIconProps) {
  const items = useCampStore((s) => s.fallbackItemIcons);
  const blocks = useCampStore((s) => s.blockTextures);
  const texturesSourceKey = useCampStore((s) => s.texturesSourceKey);
  const fallbackItemsSeq = useCampStore((s) => s.fallbackItemsSeq);

  const isIso =
    name === "chest" ||
    name === "crafting_table" ||
    name === "grass_block" ||
    name === "enchanting_table" ||
    name === "copper_bulb" ||
    name === "copper_bulb_lit";
  const directSrc = isIso ? null : (items[name] ?? null);

  const hasIsoSource = !isIso
    ? false
    : name === "chest"
      ? Boolean(items.chest_normal)
      : name === "crafting_table"
        ? Boolean(blocks.crafting_table_top && blocks.crafting_table_front)
        : name === "enchanting_table"
          ? Boolean(
              (blocks.enchanting_table_top ?? items.enchanting_table_top) &&
                (blocks.enchanting_table_side ?? items.enchanting_table_side),
            )
          : name === "copper_bulb"
            ? Boolean(blocks.copper_bulb ?? items.copper_bulb)
            : name === "copper_bulb_lit"
              ? Boolean(blocks.copper_bulb_lit ?? items.copper_bulb_lit)
              : Boolean(blocks.grass_block_top && blocks.grass_block_side);

  // Short bounded key (zero multi-KB base64 concatenation in Map keys!)
  const isoCacheKey =
    isIso && hasIsoSource
      ? `${name}:${texturesSourceKey}:${fallbackItemsSeq}`
      : "";

  const [isoUrl, setIsoUrl] = useState<string | null>(() =>
    isoCacheKey ? (isometricCache.get(isoCacheKey) ?? null) : null,
  );

  useEffect(() => {
    if (!isIso || !isoCacheKey) return;
    const hit = isometricCache.get(isoCacheKey);
    if (hit) {
      setIsoUrl(hit);
      return;
    }
    let cancelled = false;
    let pending = isometricInflight.get(isoCacheKey);
    if (!pending) {
      pending = buildIsometricBlockDataUrl(name, items, blocks)
        .then((url) => {
          if (url) setIsometricCacheBounded(isoCacheKey, url);
          return url;
        })
        .catch(() => null)
        .finally(() => {
          isometricInflight.delete(isoCacheKey);
        });
      isometricInflight.set(isoCacheKey, pending);
    }
    void pending.then((url) => {
      if (!cancelled && url) setIsoUrl(url);
    });
    return () => {
      cancelled = true;
    };
  }, [blocks, isIso, isoCacheKey, items, name]);

  const resolvedSrc = isIso ? isoUrl : directSrc;
  if (!resolvedSrc) {
    return (
      <span
        className={`inline-block shrink-0 ${className}`}
        style={{ width: size, height: size }}
        aria-hidden="true"
      />
    );
  }

  return (
    <img
      src={resolvedSrc}
      alt=""
      draggable={false}
      width={size}
      height={size}
      className={`mc-pixelated inline-block shrink-0 object-contain ${className}`}
      style={{ width: size, height: size }}
    />
  );
}
