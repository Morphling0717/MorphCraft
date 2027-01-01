import {
  BoxGeometry,
  CanvasTexture,
  ClampToEdgeWrapping,
  Group,
  LineBasicMaterial,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  NearestFilter,
  Object3D,
  PointLight,
  Texture,
} from "three";

import type { CampStationId } from "../stores/campStore";
import { createPixelChestTexture } from "./campAtmosphere";
import type { CampTextureAtlas } from "./campTextures";

export interface BuiltCampStations {
  stationGroups: Record<CampStationId, Group>;
  updateStations: (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      enchantingOpen: boolean;
      p2pActive: boolean;
      redstoneActive: boolean;
    },
  ) => void;
  dispose: () => void;
}

/**
 * Crops the bottom `16x12` non-transparent pixels (`y: 4..16`) of official `enchanting_table_side.png`
 * so the `1.0 x 0.75 x 1.0` (`16x12x16`) Enchanting Table mesh renders flush with zero transparent band.
 */
function buildCroppedEnchantingSideTexture(
  sourceTex: Texture | undefined,
): CanvasTexture | null {
  const srcImg = sourceTex?.image as
    | HTMLCanvasElement
    | HTMLImageElement
    | undefined;
  if (!srcImg) return null;
  const sw = ("width" in srcImg ? srcImg.width : 16) || 16;
  const sh = ("height" in srcImg ? srcImg.height : 16) || 16;
  const cropY = Math.round(sh * 0.25);
  const cropH = Math.max(1, sh - cropY);

  const canvas = document.createElement("canvas");
  canvas.width = sw;
  canvas.height = cropH;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(srcImg, 0, cropY, sw, cropH, 0, 0, sw, cropH);

  const tex = new CanvasTexture(canvas);
  tex.magFilter = NearestFilter;
  tex.minFilter = NearestFilter;
  tex.wrapS = ClampToEdgeWrapping;
  tex.wrapT = ClampToEdgeWrapping;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

export function buildCampStations(params: {
  atlas: CampTextureAtlas;
  islandGroup: Group;
  logMaterials: MeshLambertMaterial[];
  craftingMaterials: MeshLambertMaterial[];
  placeBlock: (
    parent: Group,
    x: number,
    y: number,
    z: number,
    matOrId: string | MeshLambertMaterial[],
    stationTag?: CampStationId,
  ) => Mesh;
  pickableMeshes: Object3D[];
  ownedGeometries: BoxGeometry[];
  ownedMaterials: Array<
    MeshLambertMaterial | MeshBasicMaterial | LineBasicMaterial
  >;
}): BuiltCampStations {
  const {
    atlas,
    islandGroup,
    logMaterials,
    craftingMaterials,
    placeBlock,
    pickableMeshes,
    ownedGeometries,
    ownedMaterials,
  } = params;

  const ownedTextures: Texture[] = [];

  // --- STATION 1: CRAFTING TABLE ("新建版本") at (-4.9, 0, 1.1) ---
  const craftingGroup = new Group();
  craftingGroup.position.set(-4.9, 0, 1.1);
  islandGroup.add(craftingGroup);
  placeBlock(craftingGroup, 0, 0.5, 0, craftingMaterials, "crafting");
  placeBlock(craftingGroup, -1.0, 0.5, -0.3, logMaterials, "crafting");
  const anvilBaseGeo = new BoxGeometry(0.58, 0.3, 0.42);
  const anvilTopGeo = new BoxGeometry(0.74, 0.32, 0.5);
  ownedGeometries.push(anvilBaseGeo, anvilTopGeo);
  const anvilMat = atlas.getMaterial("iron_block");
  const anvilBase = new Mesh(anvilBaseGeo, anvilMat);
  anvilBase.position.set(0.95, 0.15, 0.1);
  anvilBase.userData.stationId = "crafting";
  const anvilTop = new Mesh(anvilTopGeo, anvilMat);
  anvilTop.position.set(0.95, 0.46, 0.1);
  anvilTop.userData.stationId = "crafting";
  pickableMeshes.push(anvilBase, anvilTop);
  craftingGroup.add(anvilBase, anvilTop);

  // --- STATION 2: HINGED DOUBLE CHEST ("Mod 管理") at (-1.5, 0, 1.55) ---
  const chestGroup = new Group();
  chestGroup.position.set(-1.5, 0, 1.55);
  islandGroup.add(chestGroup);

  const chestBodyGeo = new BoxGeometry(1.68, 0.58, 0.88);
  const chestLidGeo = new BoxGeometry(1.68, 0.32, 0.88);
  const chestLatchGeo = new BoxGeometry(0.18, 0.24, 0.08);
  ownedGeometries.push(chestBodyGeo, chestLidGeo, chestLatchGeo);

  const chestBodyTex = createPixelChestTexture(false);
  const chestLidTex = createPixelChestTexture(true);
  ownedTextures.push(chestBodyTex, chestLidTex);
  const chestWoodMat = new MeshLambertMaterial({ map: chestBodyTex });
  const chestLidMat = new MeshLambertMaterial({ map: chestLidTex });
  const chestLatchMat = new MeshLambertMaterial({ color: 0xe5e7eb });
  ownedMaterials.push(chestWoodMat, chestLidMat, chestLatchMat);

  const chestBody = new Mesh(chestBodyGeo, chestWoodMat);
  chestBody.position.set(0, 0.29, 0);
  chestBody.userData.stationId = "chest";

  const chestLidPivot = new Group();
  chestLidPivot.position.set(0, 0.58, -0.44);
  const chestLid = new Mesh(chestLidGeo, chestLidMat);
  chestLid.position.set(0, 0.16, 0.44);
  chestLid.userData.stationId = "chest";
  const chestLatch = new Mesh(chestLatchGeo, chestLatchMat);
  chestLatch.position.set(0, 0.04, 0.9);
  chestLatch.userData.stationId = "chest";
  chestLidPivot.add(chestLid, chestLatch);

  const chestGlowLight = new PointLight(0xfbbf24, 0, 4.5);
  chestGlowLight.position.set(0, 0.65, 0.1);
  pickableMeshes.push(chestBody, chestLid, chestLatch);
  chestGroup.add(chestBody, chestLidPivot, chestGlowLight);

  const chestHitGeo = new BoxGeometry(1.85, 1.25, 1.1);
  ownedGeometries.push(chestHitGeo);
  const hitProxyMat = new MeshBasicMaterial({ visible: false });
  ownedMaterials.push(hitProxyMat);
  const chestHit = new Mesh(chestHitGeo, hitProxyMat);
  chestHit.position.set(0, 0.6, 0);
  chestHit.userData.stationId = "chest";
  pickableMeshes.push(chestHit);
  chestGroup.add(chestHit);

  // --- STATION 3: AUTHENTIC 16x12x16 VANILLA ENCHANTING TABLE ("下载") at (-4.4, 1.0, -2.3) ---
  const enchantingGroup = new Group();
  enchantingGroup.position.set(-4.4, 1.0, -2.3);
  islandGroup.add(enchantingGroup);

  const bookshelfTexId = atlas.textures.has("bookshelf")
    ? "bookshelf"
    : "chiseled_bookshelf_occupied";
  const oakShelfMaterials = [
    atlas.getMaterial(bookshelfTexId),
    atlas.getMaterial(bookshelfTexId),
    atlas.getMaterial("oak_planks"),
    atlas.getMaterial("oak_planks"),
    atlas.getMaterial(bookshelfTexId),
    atlas.getMaterial(bookshelfTexId),
  ];

  placeBlock(enchantingGroup, -0.8, 0.5, -0.4, oakShelfMaterials, "enchanting");
  placeBlock(
    enchantingGroup,
    -0.8,
    1.5,
    -0.4,
    "chiseled_bookshelf_occupied",
    "enchanting",
  );
  placeBlock(enchantingGroup, 0.2, 0.5, -0.4, oakShelfMaterials, "enchanting");
  placeBlock(enchantingGroup, -0.8, 0.5, 0.6, oakShelfMaterials, "enchanting");

  // True 16x12x16 (1.0 x 0.75 x 1.0) Obsidian + Red Velvet + Cyan Diamond Enchanting Table
  const croppedSideTex = buildCroppedEnchantingSideTexture(
    atlas.textures.get("enchanting_table_side"),
  );
  let enchSideMat: MeshLambertMaterial;
  if (croppedSideTex) {
    ownedTextures.push(croppedSideTex);
    enchSideMat = new MeshLambertMaterial({ map: croppedSideTex });
    ownedMaterials.push(enchSideMat);
  } else {
    enchSideMat = atlas.getMaterial("obsidian");
  }
  const enchTopMat = atlas.textures.has("enchanting_table_top")
    ? atlas.getMaterial("enchanting_table_top")
    : atlas.getMaterial("obsidian");
  const enchBottomMat = atlas.textures.has("enchanting_table_bottom")
    ? atlas.getMaterial("enchanting_table_bottom")
    : atlas.getMaterial("obsidian");

  const enchantingTableMaterials = [
    enchSideMat,
    enchSideMat,
    enchTopMat,
    enchBottomMat,
    enchSideMat,
    enchSideMat,
  ];

  const altarGeo = new BoxGeometry(1.0, 0.75, 1.0);
  ownedGeometries.push(altarGeo);
  const altarMesh = new Mesh(altarGeo, enchantingTableMaterials);
  altarMesh.position.set(0.2, 0.375, 0.6);
  altarMesh.userData.stationId = "enchanting";
  pickableMeshes.push(altarMesh);
  enchantingGroup.add(altarMesh);

  // Levitating 3D Leather-Bound Open Book above the Enchanting Table
  const floatingBookGroup = new Group();
  floatingBookGroup.position.set(0.2, 1.08, 0.6);
  const bookCoverGeo = new BoxGeometry(0.3, 0.04, 0.4);
  const bookPageGeo = new BoxGeometry(0.27, 0.05, 0.36);
  ownedGeometries.push(bookCoverGeo, bookPageGeo);
  const bookCoverMat = new MeshLambertMaterial({ color: 0x7a3418 });
  const bookPageMat = new MeshLambertMaterial({ color: 0xf6ebce });
  ownedMaterials.push(bookCoverMat, bookPageMat);

  const leftLeaf = new Group();
  const leftCover = new Mesh(bookCoverGeo, bookCoverMat);
  leftCover.position.set(-0.15, 0, 0);
  const leftPage = new Mesh(bookPageGeo, bookPageMat);
  leftPage.position.set(-0.14, 0.03, 0);
  leftLeaf.add(leftCover, leftPage);

  const rightLeaf = new Group();
  const rightCover = new Mesh(bookCoverGeo, bookCoverMat);
  rightCover.position.set(0.15, 0, 0);
  const rightPage = new Mesh(bookPageGeo, bookPageMat);
  rightPage.position.set(0.14, 0.03, 0);
  rightLeaf.add(rightCover, rightPage);

  const enchantLight = new PointLight(0xc084fc, 0.55, 4.5, 1.6);
  enchantLight.position.set(0.2, 1.25, 0.65);

  floatingBookGroup.add(leftLeaf, rightLeaf);
  enchantingGroup.add(floatingBookGroup, enchantLight);

  // --- STATION 4: NETHER PORTAL RUIN ("联机") at (-1.1, 1.0, -2.5) ---
  const portalGroup = new Group();
  portalGroup.position.set(-1.1, 1.0, -2.5);
  islandGroup.add(portalGroup);

  for (let px = -1.5; px <= 1.5; px += 1) {
    placeBlock(
      portalGroup,
      px,
      0.5,
      0,
      px === -0.5 ? "crying_obsidian" : "obsidian",
      "portal",
    );
    placeBlock(
      portalGroup,
      px,
      4.5,
      0,
      px === 0.5 ? "crying_obsidian" : "obsidian",
      "portal",
    );
  }
  for (let py = 1.5; py <= 3.5; py += 1) {
    placeBlock(
      portalGroup,
      -1.5,
      py,
      0,
      py === 2.5 ? "crying_obsidian" : "obsidian",
      "portal",
    );
    placeBlock(
      portalGroup,
      1.5,
      py,
      0,
      py === 1.5 ? "crying_obsidian" : "obsidian",
      "portal",
    );
  }

  const portalPaneGeo = new BoxGeometry(1, 1, 0.24);
  ownedGeometries.push(portalPaneGeo);
  const portalMat = atlas.getMaterial("nether_portal", {
    transparent: true,
    opacity: 0.84,
    emissiveHex: 0x9333ea,
  });
  for (const px of [-0.5, 0.5]) {
    for (const py of [1.5, 2.5, 3.5]) {
      const pane = new Mesh(portalPaneGeo, portalMat);
      pane.position.set(px, py, 0);
      pane.userData.stationId = "portal";
      pickableMeshes.push(pane);
      portalGroup.add(pane);
    }
  }
  const portalLight = new PointLight(0xa855f7, 1.35, 9, 1.5);
  portalLight.position.set(0, 2.5, 0.9);
  portalGroup.add(portalLight);

  // --- STATION 5: REDSTONE LECTERN ("设置") at (0.85, 0, 0.55) ---
  const redstoneGroup = new Group();
  redstoneGroup.position.set(0.85, 0, 0.55);
  islandGroup.add(redstoneGroup);

  placeBlock(redstoneGroup, 0, 0.5, 0, "oxidized_cut_copper", "redstone");
  placeBlock(redstoneGroup, 0, 1.5, 0, "copper_bulb_lit", "redstone");
  const redstoneLampLight = new PointLight(0xff8c38, 0.45, 4.2, 1.6);
  redstoneLampLight.position.set(0, 1.5, 0.85);
  redstoneGroup.add(redstoneLampLight);

  const leverBaseGeo = new BoxGeometry(0.375, 0.5, 0.1875);
  const leverStickGeo = new BoxGeometry(0.125, 0.58, 0.125);
  const leverTipGeo = new BoxGeometry(0.18, 0.18, 0.18);
  ownedGeometries.push(leverBaseGeo, leverStickGeo, leverTipGeo);
  const cobbleMat = atlas.getMaterial("cobblestone");
  const stickMat = new MeshLambertMaterial({ color: 0x78350f });
  const redstoneTipMat = new MeshBasicMaterial({ color: 0xef4444 });
  ownedMaterials.push(stickMat, redstoneTipMat);

  const leverBase = new Mesh(leverBaseGeo, cobbleMat);
  leverBase.position.set(0, 0.5, 0.59375);
  leverBase.userData.stationId = "redstone";
  const leverPivot = new Group();
  leverPivot.position.set(0, 0.5, 0.65);
  leverPivot.rotation.x = 0.82;
  const leverStick = new Mesh(leverStickGeo, stickMat);
  leverStick.position.set(0, 0.27, 0);
  leverStick.userData.stationId = "redstone";
  const leverTip = new Mesh(leverTipGeo, redstoneTipMat);
  leverTip.position.set(0, 0.55, 0);
  leverTip.userData.stationId = "redstone";
  leverPivot.add(leverStick, leverTip);
  pickableMeshes.push(leverBase, leverStick, leverTip);
  redstoneGroup.add(leverBase, leverPivot);

  let chestAngle = 0;
  let leverAngle = 0.82;

  const updateStations = (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      enchantingOpen: boolean;
      p2pActive: boolean;
      redstoneActive: boolean;
    },
  ) => {
    const targetChest =
      opts.chestOpen || opts.hoveredStation === "chest" ? -0.68 : 0;
    chestAngle += (targetChest - chestAngle) * Math.min(1, dt * 11);
    chestLidPivot.rotation.x = chestAngle;
    chestGlowLight.intensity = Math.max(0, -chestAngle * 2.2);

    const bookEngaged =
      opts.enchantingOpen || opts.hoveredStation === "enchanting";
    const bookFast = bookEngaged ? 7.8 : 3.1;
    const baseBookY = bookEngaged ? 1.24 : 1.1;
    floatingBookGroup.position.y = baseBookY + Math.sin(timeSec * 2.6) * 0.08;
    floatingBookGroup.rotation.y = timeSec * (bookEngaged ? 1.35 : 0.82);
    const flap =
      (bookEngaged ? 0.16 : 0.3) + Math.sin(timeSec * bookFast) * 0.18;
    leftLeaf.rotation.z = flap;
    rightLeaf.rotation.z = -flap;
    enchantLight.intensity = bookEngaged ? 1.65 : 0.55;

    const leverPowered =
      opts.redstoneActive || opts.hoveredStation === "redstone";
    const targetLever = leverPowered ? 2.28 : 0.82;
    leverAngle += (targetLever - leverAngle) * Math.min(1, dt * 12);
    leverPivot.rotation.x = leverAngle;
    redstoneLampLight.intensity = leverPowered ? 1.65 : 0.45;

    portalLight.intensity = opts.p2pActive
      ? 2.6 + Math.sin(timeSec * 5) * 0.35
      : opts.hoveredStation === "portal"
        ? 1.9
        : 1.25;
  };

  const dispose = () => {
    for (const t of ownedTextures) t.dispose();
  };

  return {
    stationGroups: {
      crafting: craftingGroup,
      chest: chestGroup,
      enchanting: enchantingGroup,
      portal: portalGroup,
      redstone: redstoneGroup,
    },
    updateStations,
    dispose,
  };
}
