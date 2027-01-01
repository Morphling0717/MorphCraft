import { CanvasTexture, NearestFilter } from "three";

function hasTransparency(
  ctx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  w: number,
  h: number,
): boolean {
  const data = ctx.getImageData(x0, y0, w, h).data;
  for (let i = 3; i < data.length; i += 4) {
    if (data[i] !== 0xff) return true;
  }
  return false;
}

function fixOpaqueSkin(
  ctx: CanvasRenderingContext2D,
  width: number,
  format1_8: boolean,
): void {
  const checkH = format1_8 ? width : width / 2;
  if (hasTransparency(ctx, 0, 0, width, checkH)) return;
  const s = width / 64;
  const clear = (x: number, y: number, w: number, h: number) =>
    ctx.clearRect(x * s, y * s, w * s, h * s);
  clear(40, 0, 16, 8);
  clear(32, 8, 32, 8);
  if (format1_8) {
    clear(4, 32, 8, 4);
    clear(0, 36, 16, 12);
    clear(20, 32, 16, 4);
    clear(16, 36, 24, 12);
    clear(44, 32, 8, 4);
    clear(40, 36, 24, 12);
    clear(4, 48, 8, 4);
    clear(0, 52, 16, 12);
    clear(52, 48, 8, 4);
    clear(48, 52, 16, 12);
  }
}

/**
 * Converts both modern 64x64 / HD 1:1 skins AND legacy 64x32 2:1 skins into a normalized square
 * pixel-crisp `CanvasTexture` compatible with `skinview3d`'s `PlayerObject`.
 */
export function createNormalizedSkinTexture(
  img: HTMLImageElement,
): CanvasTexture {
  const w = Math.max(64, img.naturalWidth || 64);
  const h = Math.max(32, img.naturalHeight || 64);
  const size = w;
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  ctx.imageSmoothingEnabled = false;
  ctx.clearRect(0, 0, size, size);

  if (h * 2 === w) {
    const s = size / 64;
    ctx.drawImage(img, 0, 0, w, h, 0, 0, size, size / 2);
    const copyPart = (
      sx: number,
      sy: number,
      pw: number,
      ph: number,
      dx: number,
      dy: number,
    ) => {
      ctx.save();
      ctx.translate((dx + pw) * s, dy * s);
      ctx.scale(-1, 1);
      ctx.drawImage(img, sx * s, sy * s, pw * s, ph * s, 0, 0, pw * s, ph * s);
      ctx.restore();
    };
    copyPart(4, 16, 4, 4, 20, 48);
    copyPart(8, 16, 4, 4, 24, 48);
    copyPart(0, 20, 4, 12, 24, 52);
    copyPart(4, 20, 4, 12, 20, 52);
    copyPart(8, 20, 4, 12, 16, 52);
    copyPart(12, 20, 4, 12, 28, 52);
    copyPart(44, 16, 4, 4, 36, 48);
    copyPart(48, 16, 4, 4, 40, 48);
    copyPart(40, 20, 4, 12, 40, 52);
    copyPart(44, 20, 4, 12, 36, 52);
    copyPart(48, 20, 4, 12, 32, 52);
    copyPart(52, 20, 4, 12, 44, 52);
    fixOpaqueSkin(ctx, size, false);
  } else {
    ctx.drawImage(img, 0, 0, size, size);
    fixOpaqueSkin(ctx, size, true);
  }

  const tex = new CanvasTexture(canvas);
  tex.magFilter = NearestFilter;
  tex.minFilter = NearestFilter;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

export function createCapeTexture(img: HTMLImageElement): CanvasTexture {
  const w = Math.max(64, img.naturalWidth || 64);
  const h = Math.max(32, img.naturalHeight || 32);
  const canvas = document.createElement("canvas");
  canvas.width = 64;
  canvas.height = 32;
  const ctx = canvas.getContext("2d")!;
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(img, 0, 0, Math.min(w, 64), Math.min(h, 32), 0, 0, 64, 32);
  const tex = new CanvasTexture(canvas);
  tex.magFilter = NearestFilter;
  tex.minFilter = NearestFilter;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}
