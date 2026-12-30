import {
  BoxGeometry,
  CanvasTexture,
  Group,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  NearestFilter,
} from "three";

export function createPixelChestTexture(isLid: boolean): CanvasTexture {
  const w = 32;
  const h = 16;
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext("2d")!;

  // Dark oak/iron pixel rim
  ctx.fillStyle = "#2b1b0e";
  ctx.fillRect(0, 0, w, h);

  // Inner warm oak plank body
  ctx.fillStyle = isLid ? "#c88838" : "#b5772d";
  ctx.fillRect(2, 2, w - 4, h - 4);

  // Horizontal pixel wood grain bands
  ctx.fillStyle = "#9c6221";
  for (let y = 4; y < h - 2; y += 3) {
    ctx.fillRect(2, y, w - 4, 1);
  }
  ctx.fillStyle = "#d99b4a";
  ctx.fillRect(2, 2, w - 4, 1);

  // Center double-chest vertical wood seam + dark bottom lip shadow
  ctx.fillStyle = "#4a2f16";
  ctx.fillRect(15, 2, 2, h - 4);
  if (isLid) {
    ctx.fillStyle = "#1c1108";
    ctx.fillRect(0, h - 2, w, 2);
  }

  const tex = new CanvasTexture(canvas);
  tex.magFilter = NearestFilter;
  tex.minFilter = NearestFilter;
  tex.generateMipmaps = false;
  tex.needsUpdate = true;
  return tex;
}

export interface CampSkyAtmosphere {
  group: Group;
  update: (timeSec: number, daylight: boolean) => void;
  dispose: () => void;
}

export function buildCampSkyAtmosphere(): CampSkyAtmosphere {
  const group = new Group();
  const nightSkyGroup = new Group();
  const daySkyGroup = new Group();
  group.add(nightSkyGroup, daySkyGroup);

  const starGeo = new BoxGeometry(0.11, 0.11, 0.11);
  const moonGeo = new BoxGeometry(1.15, 1.15, 0.2);
  const cloudGeo = new BoxGeometry(2.6, 0.42, 1.2);

  const starMat = new MeshBasicMaterial({ color: 0xf8fafc });
  const moonMat = new MeshBasicMaterial({ color: 0xfef9c3 });
  const sunMat = new MeshBasicMaterial({ color: 0xfde047 });
  const cloudMat = new MeshLambertMaterial({
    color: 0xffffff,
    transparent: true,
    opacity: 0.88,
  });

  const starMeshes: Mesh[] = [];
  for (let i = 0; i < 22; i++) {
    const st = new Mesh(starGeo, starMat);
    const sx = -9.5 + ((i * 3.7) % 19.5);
    const sy = 3.2 + ((i * 2.3) % 4.6);
    const sz = -9.5 - (i % 3) * 1.4;
    st.position.set(sx, sy, sz);
    nightSkyGroup.add(st);
    starMeshes.push(st);
  }
  const moonMesh = new Mesh(moonGeo, moonMat);
  moonMesh.position.set(3.2, 6.2, -10.5);
  nightSkyGroup.add(moonMesh);

  const sunMesh = new Mesh(moonGeo, sunMat);
  sunMesh.position.set(3.4, 6.3, -10.5);
  daySkyGroup.add(sunMesh);

  const cloudMeshes: Array<{ mesh: Mesh; baseX: number }> = [];
  for (const [cx, cy, cz, sc] of [
    [-6.2, 5.8, -9.2, 1.0],
    [1.8, 6.4, -9.8, 1.2],
    [6.5, 5.4, -8.8, 0.85],
  ] as const) {
    const cl = new Mesh(cloudGeo, cloudMat);
    cl.position.set(cx, cy, cz);
    cl.scale.setScalar(sc);
    daySkyGroup.add(cl);
    cloudMeshes.push({ mesh: cl, baseX: cx });
  }

  const update = (timeSec: number, daylight: boolean) => {
    nightSkyGroup.visible = !daylight;
    daySkyGroup.visible = daylight;
    if (!daylight) {
      for (let i = 0; i < starMeshes.length; i++) {
        const twinkle = 0.65 + Math.sin(timeSec * 2.6 + i * 1.7) * 0.35;
        starMeshes[i]!.scale.setScalar(twinkle);
      }
    } else {
      for (let i = 0; i < cloudMeshes.length; i++) {
        const c = cloudMeshes[i]!;
        c.mesh.position.x =
          c.baseX + Math.sin(timeSec * 0.25 + i * 2.1) * 0.85;
      }
    }
  };

  const dispose = () => {
    starGeo.dispose();
    moonGeo.dispose();
    cloudGeo.dispose();
    starMat.dispose();
    moonMat.dispose();
    sunMat.dispose();
    cloudMat.dispose();
  };

  return { group, update, dispose };
}
