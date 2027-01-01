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

import type { CampDimension, CampStationId } from "../stores/campStore";
import { buildCampSkyAtmosphere } from "./campAtmosphere";
import { buildCampStations } from "./campStations";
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
  setDimension: (dimension: CampDimension) => void;
  updateTick: (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      enchantingOpen?: boolean;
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

  const logMaterials = [
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log_top"),
    atlas.getMaterial("oak_log_top"),
    atlas.getMaterial("oak_log"),
    atlas.getMaterial("oak_log"),
  ];

  const netherrackTexId = atlas.textures.has("netherrack")
    ? "netherrack"
    : "basalt_side";

  const swappableTerrain: Array<{
    mesh: Mesh;
    overworldMat: MeshLambertMaterial | MeshLambertMaterial[];
    netherMat: MeshLambertMaterial | MeshLambertMaterial[];
  }> = [];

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

  const registerDimensionSwap = (
    mesh: Mesh,
    netherId: string,
  ) => {
    swappableTerrain.push({
      mesh,
      overworldMat: mesh.material as MeshLambertMaterial | MeshLambertMaterial[],
      netherMat: atlas.getMaterial(netherId),
    });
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

      const topBlock = placeBlock(
        islandGroup,
        gx,
        -0.5,
        gz,
        isPath ? "stone_bricks" : isMoss ? "moss_block" : grassMaterials,
      );
      registerDimensionSwap(
        topBlock,
        isPath ? "basalt_side" : isMoss ? "crying_obsidian" : netherrackTexId,
      );

      // Stepped rocky underbelly (`y = -1.5` and `-2.5`)
      const distCenter = Math.hypot(gx + 2.5, gz + 0.5);
      if (distCenter < 3.6) {
        const midBlock = placeBlock(
          islandGroup,
          gx,
          -1.5,
          gz,
          distCenter < 2.2 ? "deepslate_tiles" : "cobblestone",
        );
        registerDimensionSwap(
          midBlock,
          distCenter < 2.2 ? "obsidian" : "basalt_side",
        );
      }
      if (distCenter < 2.0) {
        const deepBlock = placeBlock(islandGroup, gx, -2.5, gz, "deepslate_bricks");
        registerDimensionSwap(deepBlock, "obsidian");
      }
    }
  }

  // Elevated northern stone dais (`z = -3..-2`) for Enchanting Pavilion & Nether Portal
  for (let gx = -5; gx <= 0; gx++) {
    for (let gz = -3; gz <= -2; gz++) {
      const daisBlock = placeBlock(
        islandGroup,
        gx,
        0.5,
        gz,
        gx <= -3 ? "calcite" : "deepslate_bricks",
      );
      registerDimensionSwap(
        daisBlock,
        gx <= -3 ? "basalt_side" : "obsidian",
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

  const stations = buildCampStations({
    atlas,
    islandGroup,
    logMaterials,
    craftingMaterials,
    placeBlock,
    pickableMeshes,
    ownedGeometries,
    ownedMaterials,
  });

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
  let currentDimension: CampDimension = "overworld";
  let pedestalBounce = 0;

  const rebuildPedestalBlocks = (
    archetype: PedestalArchetype,
    dimension: CampDimension,
  ) => {
    while (pedestalBlocksGroup.children.length > 0) {
      pedestalBlocksGroup.remove(pedestalBlocksGroup.children[0]!);
    }

    const palette = (() => {
      if (dimension === "nether") {
        return {
          top: netherrackTexId,
          rim: "basalt_side" as const,
          deep: "crying_obsidian" as const,
          accent: "lava_still" as const,
          tip: "obsidian" as const,
        };
      }
      switch (archetype) {
        case "fabric":
          return {
            top: "moss_block" as const,
            rim: "calcite" as const,
            deep: "deepslate_tiles" as const,
            accent: "chiseled_bookshelf_occupied" as const,
            tip: "deepslate_tiles" as const,
          };
        case "forge":
          return {
            top: "deepslate_bricks" as const,
            rim: "iron_block" as const,
            deep: "basalt_side" as const,
            accent: "lava_still" as const,
            tip: "deepslate_tiles" as const,
          };
        case "neoforge":
          return {
            top: "oxidized_cut_copper" as const,
            rim: "tuff_bricks" as const,
            deep: "chiseled_deepslate" as const,
            accent: "copper_bulb_lit" as const,
            tip: "deepslate_tiles" as const,
          };
        case "optifine":
          return {
            top: "amethyst_block" as const,
            rim: "obsidian" as const,
            deep: "crying_obsidian" as const,
            accent: "emerald_block" as const,
            tip: "deepslate_tiles" as const,
          };
        default:
          return {
            top: grassMaterials,
            rim: grassMaterials,
            deep: "stone_bricks" as const,
            accent: "emerald_block" as const,
            tip: "deepslate_tiles" as const,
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
    placeBlock(pedestalBlocksGroup, 0, -1.5, 0, palette.tip);
  };

  const setPedestalArchetype = (archetype: PedestalArchetype) => {
    if (currentArchetype === archetype) return;
    currentArchetype = archetype;
    rebuildPedestalBlocks(archetype, currentDimension);
    pedestalBounce = 1.0;
  };

  const setDimension = (dimension: CampDimension) => {
    if (currentDimension === dimension) return;
    currentDimension = dimension;
    const isNether = dimension === "nether";
    for (const item of swappableTerrain) {
      item.mesh.material = isNether ? item.netherMat : item.overworldMat;
    }
    flameMat.color.setHex(isNether ? 0xc084fc : 0xff9f2e);
    campfireLight.color.setHex(isNether ? 0xd946ef : 0xff9b3d);
    rebuildPedestalBlocks(currentArchetype ?? "vanilla", dimension);
    pedestalBounce = 0.9;
  };

  setPedestalArchetype("vanilla");

  const stationGroups: Record<CampStationId, Group> = stations.stationGroups;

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

  const updateTick = (
    timeSec: number,
    dt: number,
    opts: {
      hoveredStation: CampStationId | null;
      chestOpen: boolean;
      enchantingOpen?: boolean;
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

    // 2. Interactive 3D stations (Double Chest lid, Enchanting Table book, Redstone lever, Portal)
    stations.updateStations(timeSec, dt, {
      hoveredStation: opts.hoveredStation,
      chestOpen: opts.chestOpen,
      enchantingOpen: Boolean(opts.enchantingOpen),
      p2pActive: opts.p2pActive,
      redstoneActive: opts.redstoneActive,
    });

    // 3. Campfire flicker
    const flicker = 0.88 + Math.sin(timeSec * 13.0) * 0.1 + Math.cos(timeSec * 7.3) * 0.06;
    flameMesh.scale.set(1, flicker, 1);
    campfireLight.intensity = (opts.daylight ? 0.7 : 1.7) * flicker;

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
    sky.update(timeSec, opts.daylight, currentDimension === "nether");
  };

  const dispose = () => {
    sky.dispose();
    stations.dispose();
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
    setDimension,
    updateTick,
    dispose,
  };
}
