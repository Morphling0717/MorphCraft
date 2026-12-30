import {
  BoxGeometry,
  EdgesGeometry,
  Group,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  Object3D,
  PointLight,
  Vector3,
} from "three";

import type { CampStationId } from "../stores/campStore";
import {
  buildCampSkyAtmosphere,
  createPixelChestTexture,
} from "./campAtmosphere";
import type { CampTextureAtlas } from "./campTextures";

export type PedestalArchetype =
  | "vanilla"
  | "fabric"
  | "forge"
  | "neoforge"
  | "optifine";

export function classifyPedestalArchetype(loaderLabel: string): PedestalArchetype {
  const lower = loaderLabel.toLowerCase();
  if (lower.includes("neoforge")) return "neoforge";
  if (lower.includes("forge")) return "forge";
  if (lower.includes("fabric")) return "fabric";
  if (lower.includes("optifine") || lower.includes("quilt")) return "optifine";
  return "vanilla";
}

export interface BuiltCampWorld {
  root: Group;
  islandGroup: Group;
  pedestalGroup: Group;
  stationGroups: Record<CampStationId, Group>;
  stationLabelWorldPos: Record<CampStationId, Vector3>;
  pickableMeshes: Object3D[];
  portalTargetWorldPos: Vector3;
  getPedestalTopWorldPos: () => Vector3;
  setPedestalPosition: (x: number, y: number, z: number) => void;
  setPedestalArchetype: (archetype: PedestalArchetype) => void;
  updateTick: (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      p2pActive: boolean;
      redstoneActive: boolean;
      daylight: boolean;
    },
  ) => void;
  dispose: () => void;
}

interface EmberParticle {
  mesh: Mesh;
  baseX: number;
  baseY: number;
  baseZ: number;
  speed: number;
  phase: number;
  colorKind: "fire" | "portal";
}

export function buildCampWorld(atlas: CampTextureAtlas): BuiltCampWorld {
  const root = new Group();
  const islandGroup = new Group();
  const pedestalGroup = new Group();
  root.add(islandGroup, pedestalGroup);

  const unitBox = new BoxGeometry(1, 1, 1);
  const ownedGeometries: BoxGeometry[] = [unitBox];
  const ownedMaterials: Array<MeshLambertMaterial | MeshBasicMaterial | LineBasicMaterial> = [];
  const pickableMeshes: Object3D[] = [];

  const grassMaterials = [
    atlas.getMaterial("grass_block_side"),
    atlas.getMaterial("grass_block_side"),
    atlas.getMaterial("grass_block_top"),
    atlas.getMaterial("dirt"),
    atlas.getMaterial("grass_block_side"),
    atlas.getMaterial("grass_block_side"),
  ];

  const craftingMaterials = [
    atlas.getMaterial("crafting_table_side"),
    atlas.getMaterial("crafting_table_side"),
    atlas.getMaterial("crafting_table_top"),
    atlas.getMaterial("oak_planks"),
    atlas.getMaterial("crafting_table_front"),
    atlas.getMaterial("crafting_table_side"),
  ];

  const cartographyMaterials = [
    atlas.getMaterial("cartography_table_side1"),
    atlas.getMaterial("cartography_table_side1"),
    atlas.getMaterial("cartography_table_top"),
    atlas.getMaterial("oak_planks"),
    atlas.getMaterial("cartography_table_side1"),
    atlas.getMaterial("cartography_table_side1"),
  ];

  const logMaterials = [
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log_top"),
    atlas.getMaterial("oak_log_top"),
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log"),
  ];

  const placeBlock = (
    parent: Group,
    x: number,
    y: number,
    z: number,
    matOrId: string | MeshLambertMaterial[],
    stationTag?: CampStationId,
  ) => {
    const mat =
      typeof matOrId === "string" ? atlas.getMaterial(matOrId) : matOrId;
    const m = new Mesh(unitBox, mat);
    m.position.set(x, y, z);
    if (stationTag) {
      m.userData.stationId = stationTag;
      pickableMeshes.push(m);
    }
    parent.add(m);
    return m;
  };

  // 1. Terraced Floating Skyblock Courtyard (`x: -6..+1`, `z: -3..+2`, top face at `y = 0`)
  for (let gx = -6; gx <= 1; gx++) {
    for (let gz = -3; gz <= 2; gz++) {
      // Trim extreme corners so the floating island has an organic stepped voxel silhouette
      if ((gx === -6 && gz === 2) || (gx === 1 && gz === 2) || (gx === -6 && gz === -3)) {
        continue;
      }
      const isPath =
        (gx >= -4 && gx <= 0 && gz >= 0 && gz <= 1) ||
        (gx === -2 && gz === -1);
      const isMoss = !isPath && ((gx * 7 + gz * 13) & 3) === 0;

      placeBlock(
        islandGroup,
        gx,
        -0.5,
        gz,
        isPath ? "stone_bricks" : isMoss ? "moss_block" : grassMaterials,
      );

      // Stepped rocky underbelly (`y = -1.5` and `-2.5`)
      const distCenter = Math.hypot(gx + 2.5, gz + 0.5);
      if (distCenter < 3.6) {
        placeBlock(
          islandGroup,
          gx,
          -1.5,
          gz,
          distCenter < 2.2 ? "deepslate_tiles" : "cobblestone",
        );
      }
      if (distCenter < 2.0) {
        placeBlock(islandGroup, gx, -2.5, gz, "deepslate_bricks");
      }
    }
  }

  // Elevated northern stone dais (`z = -3..-2`) for Enchanting Pavilion & Nether Portal
  for (let gx = -5; gx <= 0; gx++) {
    for (let gz = -3; gz <= -2; gz++) {
      placeBlock(
        islandGroup,
        gx,
        0.5,
        gz,
        gx <= -3 ? "calcite" : "deepslate_bricks",
      );
    }
  }

  // Cozy central Campfire (`x = -2.6, z = 0.2`)
  const campfireGroup = new Group();
  campfireGroup.position.set(-2.6, 0.05, 0.2);
  islandGroup.add(campfireGroup);

  const logGeo = new BoxGeometry(0.76, 0.2, 0.22);
  ownedGeometries.push(logGeo);
  const logA = new Mesh(logGeo, logMaterials);
  logA.position.set(0, 0.1, 0);
  logA.rotation.y = Math.PI * 0.22;
  const logB = new Mesh(logGeo, logMaterials);
  logB.position.set(0, 0.12, 0);
  logB.rotation.y = -Math.PI * 0.24;
  const flameGeo = new BoxGeometry(0.32, 0.42, 0.32);
  ownedGeometries.push(flameGeo);
  const flameMat = new MeshBasicMaterial({ color: 0xff9f2e });
  ownedMaterials.push(flameMat);
  const flameMesh = new Mesh(flameGeo, flameMat);
  flameMesh.position.set(0, 0.28, 0);
  const campfireLight = new PointLight(0xff9b3d, 1.55, 11, 1.6);
  campfireLight.position.set(0, 0.9, 0.2);
  campfireGroup.add(logA, logB, flameMesh, campfireLight);

  // --- STATION 1: CRAFTING TABLE ("工作台 · 新建/导入") at (-4.9, 0, 1.1) ---
  const craftingGroup = new Group();
  craftingGroup.position.set(-4.9, 0, 1.1);
  islandGroup.add(craftingGroup);
  placeBlock(craftingGroup, 0, 0.5, 0, craftingMaterials, "crafting");
  placeBlock(craftingGroup, -1.0, 0.5, -0.3, logMaterials, "crafting");
  // Mini iron anvil beside workbench (flush base + top, zero air gap)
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

  // --- STATION 2: HINGED DOUBLE CHEST ("储物箱 · Mod/存档") at (-1.5, 0, 1.55) ---
  const chestGroup = new Group();
  chestGroup.position.set(-1.5, 0, 1.55);
  islandGroup.add(chestGroup);

  const chestBodyGeo = new BoxGeometry(1.68, 0.58, 0.88);
  const chestLidGeo = new BoxGeometry(1.68, 0.32, 0.88);
  const chestLatchGeo = new BoxGeometry(0.18, 0.24, 0.08);
  ownedGeometries.push(chestBodyGeo, chestLidGeo, chestLatchGeo);

  const chestBodyTex = createPixelChestTexture(false);
  const chestLidTex = createPixelChestTexture(true);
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

  // Invisible generous hit proxy around chest for effortless clicking
  const chestHitGeo = new BoxGeometry(1.85, 1.25, 1.1);
  ownedGeometries.push(chestHitGeo);
  const hitProxyMat = new MeshBasicMaterial({ visible: false });
  ownedMaterials.push(hitProxyMat);
  const chestHit = new Mesh(chestHitGeo, hitProxyMat);
  chestHit.position.set(0, 0.6, 0);
  chestHit.userData.stationId = "chest";
  pickableMeshes.push(chestHit);
  chestGroup.add(chestHit);

  // --- STATION 3: ENCHANTING PAVILION ("附魔书亭 · 下载") at (-4.4, 1.0, -2.3) ---
  const enchantingGroup = new Group();
  enchantingGroup.position.set(-4.4, 1.0, -2.3);
  islandGroup.add(enchantingGroup);

  placeBlock(enchantingGroup, -0.8, 0.5, -0.4, "chiseled_bookshelf_occupied", "enchanting");
  placeBlock(enchantingGroup, -0.8, 1.5, -0.4, "chiseled_bookshelf_occupied", "enchanting");
  placeBlock(enchantingGroup, 0.2, 0.5, -0.4, "chiseled_bookshelf_occupied", "enchanting");
  placeBlock(enchantingGroup, -0.8, 0.5, 0.6, "amethyst_block", "enchanting");

  const altarGeo = new BoxGeometry(0.92, 0.75, 0.92);
  ownedGeometries.push(altarGeo);
  const altarMesh = new Mesh(altarGeo, cartographyMaterials);
  altarMesh.position.set(0.2, 0.375, 0.6);
  altarMesh.userData.stationId = "enchanting";
  pickableMeshes.push(altarMesh);
  enchantingGroup.add(altarMesh);

  // Levitating 3D Pixel Book above the altar
  const floatingBookGroup = new Group();
  floatingBookGroup.position.set(0.2, 1.15, 0.6);
  const bookCoverGeo = new BoxGeometry(0.28, 0.05, 0.38);
  ownedGeometries.push(bookCoverGeo);
  const bookCoverMat = new MeshLambertMaterial({ color: 0x7c2d12 });
  const bookPageMat = new MeshLambertMaterial({ color: 0xfef3c7 });
  ownedMaterials.push(bookCoverMat, bookPageMat);
  const leftLeaf = new Group();
  const leftPage = new Mesh(bookCoverGeo, bookPageMat);
  leftPage.position.set(-0.14, 0.02, 0);
  leftLeaf.add(leftPage);
  const rightLeaf = new Group();
  const rightPage = new Mesh(bookCoverGeo, bookPageMat);
  rightPage.position.set(0.14, 0.02, 0);
  rightLeaf.add(rightPage);
  floatingBookGroup.add(leftLeaf, rightLeaf);
  enchantingGroup.add(floatingBookGroup);

  // --- STATION 4: NETHER PORTAL RUIN ("下界传送门 · 联机") at (-1.1, 1.0, -2.5) ---
  const portalGroup = new Group();
  portalGroup.position.set(-1.1, 1.0, -2.5);
  islandGroup.add(portalGroup);

  // 4-wide x 5-tall obsidian & crying_obsidian frame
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

  // Animated translucent purple portal panes inside the frame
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

  // --- STATION 5: REDSTONE LECTERN ("红石讲台 · 设置") at (0.85, 0, 0.55) ---
  const redstoneGroup = new Group();
  redstoneGroup.position.set(0.85, 0, 0.55);
  islandGroup.add(redstoneGroup);

  placeBlock(redstoneGroup, 0, 0.5, 0, "oxidized_cut_copper", "redstone");
  placeBlock(redstoneGroup, 0, 1.5, 0, "copper_bulb_lit", "redstone");
  const redstoneLampLight = new PointLight(0xff8c38, 0.45, 4.2, 1.6);
  redstoneLampLight.position.set(0, 1.5, 0.85);
  redstoneGroup.add(redstoneLampLight);

  // Wall-mounted Minecraft Lever flush on the +Z front face (z = 0.50):
  // Protrudes strictly outward (+Z) at +47° (OFF, up-outward) and flips outward-down to +131° (ON)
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

  // Voxel Wireframe Selection Highlight Box (Minecraft block-target outline!)
  const stationBounds: Record<
    CampStationId,
    { pos: Vector3; size: Vector3 }
  > = {
    crafting: {
      pos: new Vector3(-4.6, 0.52, 1.05),
      size: new Vector3(2.45, 1.12, 1.55),
    },
    chest: {
      pos: new Vector3(-1.5, 0.52, 1.55),
      size: new Vector3(1.82, 1.1, 1.04),
    },
    enchanting: {
      pos: new Vector3(-4.55, 2.0, -2.1),
      size: new Vector3(2.3, 2.2, 2.2),
    },
    portal: {
      pos: new Vector3(-1.1, 3.5, -2.5),
      size: new Vector3(4.08, 5.08, 1.08),
    },
    redstone: {
      pos: new Vector3(0.85, 1.0, 0.68),
      size: new Vector3(1.08, 2.06, 1.42),
    },
  };

  const outlineGeo = new EdgesGeometry(unitBox);
  const outlineMat = new LineBasicMaterial({ color: 0xfef08a });
  ownedMaterials.push(outlineMat);
  const selectionOutline = new LineSegments(outlineGeo, outlineMat);
  selectionOutline.visible = false;
  islandGroup.add(selectionOutline);

  // Floating Ember & Portal Spark Particles
  const particles: EmberParticle[] = [];
  const sparkGeo = new BoxGeometry(0.11, 0.11, 0.11);
  ownedGeometries.push(sparkGeo);
  const fireSparkMat = new MeshBasicMaterial({ color: 0xfbbf24 });
  const portalSparkMat = new MeshBasicMaterial({ color: 0xd8b4fe });
  ownedMaterials.push(fireSparkMat, portalSparkMat);

  for (let i = 0; i < 12; i++) {
    const isPortal = i >= 6;
    const m = new Mesh(sparkGeo, isPortal ? portalSparkMat : fireSparkMat);
    const bx = isPortal ? -1.1 + ((i % 3) - 1) * 0.65 : -2.6 + ((i % 3) - 1) * 0.22;
    const by = isPortal ? 2.1 : 0.35;
    const bz = isPortal ? -2.2 : 0.2 + ((i % 2) - 0.5) * 0.2;
    m.position.set(bx, by, bz);
    islandGroup.add(m);
    particles.push({
      mesh: m,
      baseX: bx,
      baseY: by,
      baseZ: bz,
      speed: 0.55 + (i % 4) * 0.18,
      phase: i * 1.13,
      colorKind: isPortal ? "portal" : "fire",
    });
  }

  const sky = buildCampSkyAtmosphere();
  root.add(sky.group);

  // --- RIGHT-SIDE DYNAMIC BIOME PEDESTAL (`3x3` stepped voxel island under the 3D Player!) ---
  pedestalGroup.position.set(5.2, -0.35, 1.2);
  const pedestalBlocksGroup = new Group();
  pedestalGroup.add(pedestalBlocksGroup);

  let currentArchetype: PedestalArchetype | null = null;
  let pedestalBounce = 0;

  const rebuildPedestalBlocks = (archetype: PedestalArchetype) => {
    while (pedestalBlocksGroup.children.length > 0) {
      pedestalBlocksGroup.remove(pedestalBlocksGroup.children[0]!);
    }

    const palette = (() => {
      switch (archetype) {
        case "fabric":
          return {
            top: "moss_block" as const,
            rim: "calcite" as const,
            deep: "deepslate_tiles" as const,
            accent: "chiseled_bookshelf_occupied" as const,
          };
        case "forge":
          return {
            top: "deepslate_bricks" as const,
            rim: "iron_block" as const,
            deep: "basalt_side" as const,
            accent: "lava_still" as const,
          };
        case "neoforge":
          return {
            top: "oxidized_cut_copper" as const,
            rim: "tuff_bricks" as const,
            deep: "chiseled_deepslate" as const,
            accent: "copper_bulb_lit" as const,
          };
        case "optifine":
          return {
            top: "amethyst_block" as const,
            rim: "obsidian" as const,
            deep: "crying_obsidian" as const,
            accent: "emerald_block" as const,
          };
        default:
          return {
            top: grassMaterials,
            rim: grassMaterials,
            deep: "stone_bricks" as const,
            accent: "emerald_block" as const,
          };
      }
    })();

    for (let px = -1; px <= 1; px++) {
      for (let pz = -1; pz <= 1; pz++) {
        const isCorner = Math.abs(px) === 1 && Math.abs(pz) === 1;
        const isCenter = px === 0 && pz === 0;
        const topMat = isCenter
          ? palette.top
          : px === -1 && pz === 1
            ? palette.accent
            : palette.rim;
        placeBlock(pedestalBlocksGroup, px, 0.5, pz, topMat);
        if (!isCorner) {
          placeBlock(pedestalBlocksGroup, px, -0.5, pz, palette.deep);
        }
      }
    }
    placeBlock(pedestalBlocksGroup, 0, -1.5, 0, "deepslate_tiles");
  };

  const setPedestalArchetype = (archetype: PedestalArchetype) => {
    if (currentArchetype === archetype) return;
    currentArchetype = archetype;
    rebuildPedestalBlocks(archetype);
    pedestalBounce = 1.0;
  };
  setPedestalArchetype("vanilla");

  const stationGroups: Record<CampStationId, Group> = {
    crafting: craftingGroup,
    chest: chestGroup,
    enchanting: enchantingGroup,
    portal: portalGroup,
    redstone: redstoneGroup,
  };

  const stationLabelWorldPos: Record<CampStationId, Vector3> = {
    crafting: new Vector3(-4.8, 1.45, 1.1),
    chest: new Vector3(-1.5, 1.45, 1.55),
    enchanting: new Vector3(-4.4, 3.35, -2.1),
    portal: new Vector3(-1.1, 4.45, -2.35),
    redstone: new Vector3(0.85, 2.35, 0.55),
  };

  const portalTargetWorldPos = new Vector3(-1.1, 2.2, -2.35);

  const getPedestalTopWorldPos = () =>
    new Vector3(
      pedestalGroup.position.x,
      pedestalGroup.position.y + 1.0,
      pedestalGroup.position.z,
    );

  const setPedestalPosition = (x: number, y: number, z: number) => {
    pedestalGroup.position.set(x, y, z);
  };

  let chestAngle = 0;
  let leverAngle = 0.82;

  const updateTick = (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      p2pActive: boolean;
      redstoneActive: boolean;
      daylight: boolean;
    },
  ) => {
    // 1. Selection wireframe box around hovered camp station
    if (opts.hoveredStation) {
      const b = stationBounds[opts.hoveredStation];
      selectionOutline.visible = true;
      selectionOutline.position.copy(b.pos);
      selectionOutline.scale.copy(b.size);
    } else {
      selectionOutline.visible = false;
    }

    // 2. Smooth Hinged Double Chest lid (`0` closed -> `-0.68 rad` open)
    const targetChest =
      opts.chestOpen || opts.hoveredStation === "chest" ? -0.68 : 0;
    chestAngle += (targetChest - chestAngle) * Math.min(1, dt * 11);
    chestLidPivot.rotation.x = chestAngle;
    chestGlowLight.intensity = Math.max(0, -chestAngle * 2.2);

    // 3. Levitating Enchanting Book flap & hover lift
    const bookFast = opts.hoveredStation === "enchanting" ? 7.5 : 3.2;
    floatingBookGroup.position.y = 1.16 + Math.sin(timeSec * 2.6) * 0.1;
    floatingBookGroup.rotation.y = timeSec * 0.85;
    const flap = 0.28 + Math.sin(timeSec * bookFast) * 0.22;
    leftLeaf.rotation.z = flap;
    rightLeaf.rotation.z = -flap;

    // 4. Redstone Lever physical outward flip (+0.82 rad up-outward OFF -> +2.28 rad down-outward ON)
    const leverPowered = opts.redstoneActive || opts.hoveredStation === "redstone";
    const targetLever = leverPowered ? 2.28 : 0.82;
    leverAngle += (targetLever - leverAngle) * Math.min(1, dt * 12);
    leverPivot.rotation.x = leverAngle;
    redstoneLampLight.intensity = leverPowered ? 1.65 : 0.45;

    // 5. Campfire flicker & Portal intensity
    const flicker = 0.88 + Math.sin(timeSec * 13.0) * 0.1 + Math.cos(timeSec * 7.3) * 0.06;
    flameMesh.scale.set(1, flicker, 1);
    campfireLight.intensity = (opts.daylight ? 0.7 : 1.7) * flicker;
    portalLight.intensity = opts.p2pActive
      ? 2.6 + Math.sin(timeSec * 5) * 0.35
      : opts.hoveredStation === "portal"
        ? 1.9
        : 1.25;

    // 6. Rising pixel embers & portal sparks
    for (const p of particles) {
      const cycle = ((timeSec * p.speed + p.phase) % 1.8) / 1.8;
      p.mesh.position.y = p.baseY + cycle * (p.colorKind === "portal" ? 1.8 : 1.45);
      p.mesh.position.x = p.baseX + Math.sin(timeSec * 3 + p.phase) * 0.12;
      const s = Math.max(0.01, 1 - cycle * 0.85);
      p.mesh.scale.setScalar(
        p.colorKind === "portal" && opts.p2pActive ? s * 1.35 : s,
      );
    }

    // 7. Pedestal biome-swap spring pop
    if (pedestalBounce > 0.002) {
      pedestalBounce = Math.max(0, pedestalBounce - dt * 4.5);
      const pop = 1 + Math.sin(pedestalBounce * Math.PI) * 0.08;
      pedestalBlocksGroup.scale.set(pop, pop, pop);
    } else {
      pedestalBlocksGroup.scale.set(1, 1, 1);
    }
    sky.update(timeSec, opts.daylight);
  };

  const dispose = () => {
    sky.dispose();
    chestBodyTex.dispose();
    chestLidTex.dispose();
    outlineGeo.dispose();
    for (const g of ownedGeometries) g.dispose();
    for (const m of ownedMaterials) m.dispose();
  };

  return {
    root,
    islandGroup,
    pedestalGroup,
    stationGroups,
    stationLabelWorldPos,
    pickableMeshes,
    portalTargetWorldPos,
    getPedestalTopWorldPos,
    setPedestalPosition,
    setPedestalArchetype,
    updateTick,
    dispose,
  };
}
