import {
  BoxGeometry,
  Group,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  PointLight,
} from "three";

import type { CampTextureAtlas } from "./campTextures";

export interface CharacterVoxelProps {
  pickaxeHandGroup: Group;
  torchHandGroup: Group;
  crashScrollHandGroup: Group;
  pedestalOreGroup: Group;
  dizzySmokeGroup: Group;
  updateEffects: (
    timeSec: number,
    flags: {
      mining: boolean;
      hosting: boolean;
      crashed: boolean;
    },
  ) => void;
  dispose: () => void;
}

/**
 * Builds lightweight 3D pixel props attached to `PlayerObject` arm bones (`1 unit = 1 skin pixel`)
 * and pedestal companion effects (`1 unit = 1 block`).
 */
export function buildCharacterVoxelProps(
  atlas: CampTextureAtlas,
): CharacterVoxelProps {
  const geometries: BoxGeometry[] = [];
  const materials: Array<MeshLambertMaterial | MeshBasicMaterial> = [];

  const mkBox = (w: number, h: number, d: number, hex: number, unlit = false) => {
    const geo = new BoxGeometry(w, h, d);
    geometries.push(geo);
    const mat = unlit
      ? new MeshBasicMaterial({ color: hex })
      : new MeshLambertMaterial({ color: hex });
    materials.push(mat);
    return new Mesh(geo, mat);
  };

  // 1. Voxel Diamond Pickaxe (in skin-pixel units, attached to `player.skin.rightArm`)
  const pickaxeHandGroup = new Group();
  pickaxeHandGroup.position.set(-1, -10.2, 2.2);
  pickaxeHandGroup.rotation.x = Math.PI * 0.35;
  pickaxeHandGroup.visible = false;

  // Diagonal oak handle + diamond pixel head
  for (let i = 0; i < 6; i++) {
    const stick = mkBox(1.15, 1.15, 1.15, i === 0 ? 0x5c3a1e : 0x8b5a2b);
    stick.position.set(0, 0, i * 1.05);
    pickaxeHandGroup.add(stick);
  }
  const headCoords: Array<[number, number, number, number]> = [
    [0, 0, 6.4, 0x38bdf8],
    [0, 1.15, 5.8, 0x22d3ee],
    [0, 2.3, 4.9, 0x67e8f9],
    [0, -1.15, 5.8, 0x22d3ee],
    [0, -2.3, 4.9, 0x0ea5e9],
  ];
  for (const [hx, hy, hz, col] of headCoords) {
    const vox = mkBox(1.25, 1.25, 1.25, col);
    vox.position.set(hx, hy, hz);
    pickaxeHandGroup.add(vox);
  }

  // 2. Voxel Lit Torch (attached to `player.skin.leftArm` during active P2P rooms)
  const torchHandGroup = new Group();
  torchHandGroup.position.set(1, -10, 2.4);
  torchHandGroup.rotation.x = Math.PI * 0.28;
  torchHandGroup.visible = false;

  const torchStick = mkBox(1.5, 6.5, 1.5, 0x854d0e);
  torchStick.position.set(0, 2.4, 0);
  const torchCoal = mkBox(1.7, 1.4, 1.7, 0x1c1917);
  torchCoal.position.set(0, 6.0, 0);
  const torchFlame = mkBox(1.9, 2.1, 1.9, 0xfbbf24, true);
  torchFlame.position.set(0, 7.3, 0);
  const torchLight = new PointLight(0xffa73b, 0, 5.5);
  torchLight.position.set(0, 8.2, 0.5);
  torchHandGroup.add(torchStick, torchCoal, torchFlame, torchLight);

  // 3. Voxel Crash Diagnosis Scroll (extended toward camera during `crashed_dizzy`)
  const crashScrollHandGroup = new Group();
  crashScrollHandGroup.position.set(-1, -10.5, 2.5);
  crashScrollHandGroup.rotation.x = Math.PI * 0.4;
  crashScrollHandGroup.visible = false;

  const scrollPaper = mkBox(5.6, 0.8, 6.8, 0xfef3c7);
  const scrollRollerA = mkBox(6.4, 1.3, 1.3, 0x92400e);
  scrollRollerA.position.set(0, 0.1, -3.4);
  const scrollRollerB = mkBox(6.4, 1.3, 1.3, 0x92400e);
  scrollRollerB.position.set(0, 0.1, 3.4);
  const scrollSeal = mkBox(1.6, 1.1, 1.6, 0xef4444, true);
  scrollSeal.position.set(0, 0.45, 0);
  crashScrollHandGroup.add(scrollPaper, scrollRollerA, scrollRollerB, scrollSeal);

  // 4. Target Ore Block + Chip Sparks on the Pedestal (`1 unit = 1 block`)
  const pedestalOreGroup = new Group();
  pedestalOreGroup.visible = false;
  const oreGeo = new BoxGeometry(0.68, 0.68, 0.68);
  geometries.push(oreGeo);
  const oreMesh = new Mesh(oreGeo, atlas.getMaterial("emerald_block"));
  oreMesh.position.set(-0.72, 0.34, 0.68);
  pedestalOreGroup.add(oreMesh);

  const oreSparks: Mesh[] = [];
  for (let i = 0; i < 5; i++) {
    const sp = mkBox(0.1, 0.1, 0.1, i % 2 === 0 ? 0x34d399 : 0xa7f3d0, true);
    pedestalOreGroup.add(sp);
    oreSparks.push(sp);
  }

  // 5. Dizzy Soot Smoke Puffs above Player Head (`1 unit = 1 block`)
  const dizzySmokeGroup = new Group();
  dizzySmokeGroup.visible = false;
  const smokePuffs: Mesh[] = [];
  for (let i = 0; i < 4; i++) {
    const puff = mkBox(0.14, 0.14, 0.14, i % 2 === 0 ? 0x52525b : 0x71717a);
    dizzySmokeGroup.add(puff);
    smokePuffs.push(puff);
  }

  const updateEffects = (
    timeSec: number,
    flags: { mining: boolean; hosting: boolean; crashed: boolean },
  ) => {
    pickaxeHandGroup.visible = flags.mining;
    pedestalOreGroup.visible = flags.mining;
    torchHandGroup.visible = flags.hosting && !flags.mining;
    torchLight.intensity = torchHandGroup.visible
      ? 1.45 + Math.sin(timeSec * 11) * 0.2
      : 0;
    crashScrollHandGroup.visible = flags.crashed && !flags.mining;
    dizzySmokeGroup.visible = flags.crashed && !flags.mining;

    if (flags.mining) {
      const hitPulse = Math.max(0, Math.sin(timeSec * 9));
      const s = 1 - hitPulse * 0.08;
      oreMesh.scale.set(s, s, s);
      for (let i = 0; i < oreSparks.length; i++) {
        const sp = oreSparks[i]!;
        const t = ((timeSec * 2.4 + i * 0.21) % 1);
        const angle = i * 1.25;
        sp.position.set(
          -0.72 + Math.cos(angle) * t * 0.55,
          0.55 + Math.sin(t * Math.PI) * 0.55,
          0.68 + Math.sin(angle) * t * 0.55,
        );
        sp.scale.setScalar(Math.max(0.01, 1 - t));
      }
    }

    if (dizzySmokeGroup.visible) {
      for (let i = 0; i < smokePuffs.length; i++) {
        const puff = smokePuffs[i]!;
        const t = ((timeSec * 0.9 + i * 0.25) % 1);
        puff.position.set(
          Math.cos(timeSec * 2.5 + i * 1.5) * 0.26,
          2.6 + t * 0.75,
          Math.sin(timeSec * 2.5 + i * 1.5) * 0.26,
        );
        puff.scale.setScalar(0.6 + Math.sin(t * Math.PI) * 0.7);
      }
    }
  };

  const dispose = () => {
    for (const g of geometries) g.dispose();
    for (const m of materials) m.dispose();
  };

  return {
    pickaxeHandGroup,
    torchHandGroup,
    crashScrollHandGroup,
    pedestalOreGroup,
    dizzySmokeGroup,
    updateEffects,
    dispose,
  };
}
