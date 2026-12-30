import {
  CanvasTexture,
  ClampToEdgeWrapping,
  MeshLambertMaterial,
  NearestFilter,
  Texture,
} from "three";

import type { McBlockTextureDto } from "../bindings";

export interface AnimatedStripTexture {
  id: string;
  texture: CanvasTexture;
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  sourceImage: HTMLImageElement;
  frameSize: number;
  frameCount: number;
  frameTicks: number;
  currentFrame: number;
}

export interface CampTextureAtlas {
  key: string;
  textures: Map<string, Texture>;
  materials: Map<string, MeshLambertMaterial>;
  animated: AnimatedStripTexture[];
  getMaterial: (id: string, opts?: { transparent?: boolean; opacity?: number; emissiveHex?: number }) => MeshLambertMaterial;
  stepAnimations: (mcTickCount: number) => void;
  dispose: () => void;
}

function loadHtmlImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => resolve(img);
    img.onerror = (e) => reject(e);
    img.src = src;
  });
}

function configurePixelTexture<T extends Texture>(tex: T): T {
  tex.magFilter = NearestFilter;
  tex.minFilter = NearestFilter;
  tex.wrapS = ClampToEdgeWrapping;
  tex.wrapT = ClampToEdgeWrapping;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

export async function buildCampTextureAtlas(
  key: string,
  blocks: readonly McBlockTextureDto[],
): Promise<CampTextureAtlas> {
  const textures = new Map<string, Texture>();
  const materials = new Map<string, MeshLambertMaterial>();
  const animated: AnimatedStripTexture[] = [];

  await Promise.all(
    blocks.map(async (b) => {
      try {
        const img = await loadHtmlImage(b.dataUrl);
        const w = Math.max(16, img.naturalWidth || 16);
        const h = Math.max(16, img.naturalHeight || 16);
        const frameCount = h > w && h % w === 0 ? Math.floor(h / w) : 1;

        if (frameCount > 1) {
          const canvas = document.createElement("canvas");
          canvas.width = w;
          canvas.height = w;
          const ctx = canvas.getContext("2d")!;
          ctx.imageSmoothingEnabled = false;
          ctx.drawImage(img, 0, 0, w, w, 0, 0, w, w);
          const tex = configurePixelTexture(new CanvasTexture(canvas));
          textures.set(b.id, tex);
          animated.push({
            id: b.id,
            texture: tex,
            canvas,
            ctx,
            sourceImage: img,
            frameSize: w,
            frameCount,
            frameTicks: Math.max(1, b.frameTimeTicks || 2),
            currentFrame: 0,
          });
        } else {
          const canvas = document.createElement("canvas");
          canvas.width = w;
          canvas.height = h;
          const ctx = canvas.getContext("2d")!;
          ctx.imageSmoothingEnabled = false;
          ctx.drawImage(img, 0, 0);
          const tex = configurePixelTexture(new CanvasTexture(canvas));
          textures.set(b.id, tex);
        }
      } catch {
        // Fallback solid canvas if decode fails
        const fallback = document.createElement("canvas");
        fallback.width = 16;
        fallback.height = 16;
        const ctx = fallback.getContext("2d")!;
        ctx.fillStyle = "#525866";
        ctx.fillRect(0, 0, 16, 16);
        textures.set(b.id, configurePixelTexture(new CanvasTexture(fallback)));
      }
    }),
  );

  const getMaterial = (
    id: string,
    opts?: { transparent?: boolean; opacity?: number; emissiveHex?: number },
  ): MeshLambertMaterial => {
    const cacheKey = `${id}|${Boolean(opts?.transparent)}|${opts?.opacity ?? 1}|${opts?.emissiveHex ?? 0}`;
    const hit = materials.get(cacheKey);
    if (hit) return hit;

    const tex =
      textures.get(id) ??
      textures.get("stone_bricks") ??
      textures.values().next().value ??
      null;

    const mat = new MeshLambertMaterial({
      map: tex,
      transparent: Boolean(opts?.transparent),
      opacity: opts?.opacity ?? 1,
      emissive: opts?.emissiveHex ?? 0x000000,
      emissiveIntensity: opts?.emissiveHex ? 0.55 : 0,
    });
    materials.set(cacheKey, mat);
    return mat;
  };

  const stepAnimations = (mcTickCount: number) => {
    for (const anim of animated) {
      const nextFrame =
        Math.floor(mcTickCount / anim.frameTicks) % anim.frameCount;
      if (nextFrame !== anim.currentFrame) {
        anim.currentFrame = nextFrame;
        const s = anim.frameSize;
        anim.ctx.clearRect(0, 0, s, s);
        anim.ctx.drawImage(anim.sourceImage, 0, nextFrame * s, s, s, 0, 0, s, s);
        anim.texture.needsUpdate = true;
      }
    }
  };

  const dispose = () => {
    for (const mat of materials.values()) mat.dispose();
    for (const tex of textures.values()) tex.dispose();
    materials.clear();
    textures.clear();
  };

  return {
    key,
    textures,
    materials,
    animated,
    getMaterial,
    stepAnimations,
    dispose,
  };
}
