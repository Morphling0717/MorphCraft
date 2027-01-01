import { useEffect, useRef, useState } from "react";
import {
  AmbientLight,
  ColorManagement,
  DirectionalLight,
  PerspectiveCamera,
  Raycaster,
  Scene,
  Vector2,
  Vector3,
  WebGLRenderer,
} from "three";

import type { McBlockTextureDto } from "../bindings";
import { solvePedestalWorldPosition } from "../camp-ui/campLayout";
import type { NavTab } from "../hooks/useAppSubscriptions";
import {
  type CampStationId,
  type ProjectedStationAnchor,
  useCampStore,
} from "../stores/campStore";
import {
  type BuiltCampWorld,
  buildCampWorld,
  classifyPedestalArchetype,
} from "./buildCampIsland";
import { type CampTextureAtlas, buildCampTextureAtlas } from "./campTextures";
import { PlayerChoreographer } from "./playerChoreography";
import {
  type CharacterVoxelProps,
  buildCharacterVoxelProps,
} from "./voxelProps";

interface BasecampSceneCanvasProps {
  texturesKey: string;
  blocks: readonly McBlockTextureDto[];
  selectedLoaderLabel: string;
  skinDataUrl: string | null;
  capeDataUrl: string | null;
  slimArms: boolean;
  nav: NavTab;
  chestModalOpen: boolean;
  newVersionOpen?: boolean;
  instanceOptionsOpen?: boolean;
  isDownloading: boolean;
  isP2pActive: boolean;
  hasActiveCrash: boolean;
  isGameRunning: boolean;
  reducedMotion: boolean;
  onActivateStation: (station: CampStationId) => void;
}

const STATION_IDS: readonly CampStationId[] = [
  "crafting",
  "chest",
  "enchanting",
  "portal",
  "redstone",
];

export function BasecampSceneCanvas({
  texturesKey,
  blocks,
  selectedLoaderLabel,
  skinDataUrl,
  capeDataUrl,
  slimArms,
  nav,
  chestModalOpen,
  newVersionOpen = false,
  instanceOptionsOpen = false,
  isDownloading,
  isP2pActive,
  hasActiveCrash,
  isGameRunning,
  reducedMotion,
  onActivateStation,
}: BasecampSceneCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [sceneReady, setSceneReady] = useState(false);

  const introPlaying = useCampStore((s) => s.introPlaying);
  const introRunId = useCampStore((s) => s.introRunId);
  const campDaylight = useCampStore((s) => s.campDaylight);
  const campDimension = useCampStore((s) => s.campDimension);
  const portalTransition = useCampStore((s) => s.portalTransition);
  const characterPose = useCampStore((s) => s.characterPose);
  const cartridgeHopSeq = useCampStore((s) => s.cartridgeHopSeq);
  const skinSpinSeq = useCampStore((s) => s.skinSpinSeq);
  const launchLeapSeq = useCampStore((s) => s.launchLeapSeq);
  const pokeSeq = useCampStore((s) => s.pokeSeq);
  const chestRummageSeq = useCampStore((s) => s.chestRummageSeq);

  const completeIntro = useCampStore((s) => s.completeIntro);
  const skipIntro = useCampStore((s) => s.skipIntro);
  const setHoveredStation = useCampStore((s) => s.setHoveredStation);
  const setStationAnchors = useCampStore((s) => s.setStationAnchors);
  const pushKnockRipple = useCampStore((s) => s.pushKnockRipple);
  const triggerPoke = useCampStore((s) => s.triggerPoke);

  const blocksRef = useRef(blocks);
  blocksRef.current = blocks;

  const liveFlagsRef = useRef({
    nav,
    chestModalOpen,
    newVersionOpen,
    instanceOptionsOpen,
    isDownloading,
    isP2pActive,
    hasActiveCrash,
    isGameRunning,
    campDaylight,
    campDimension,
    portalTransition,
    characterPose,
    introPlaying,
    selectedLoaderLabel,
    skinDataUrl,
    capeDataUrl,
    slimArms,
    reducedMotion,
    onActivateStation,
  });
  liveFlagsRef.current = {
    nav,
    chestModalOpen,
    newVersionOpen,
    instanceOptionsOpen,
    isDownloading,
    isP2pActive,
    hasActiveCrash,
    isGameRunning,
    campDaylight,
    campDimension,
    portalTransition,
    characterPose,
    introPlaying,
    selectedLoaderLabel,
    skinDataUrl,
    capeDataUrl,
    slimArms,
    reducedMotion,
    onActivateStation,
  };

  const sceneRefs = useRef<{
    atlas: CampTextureAtlas | null;
    world: BuiltCampWorld | null;
    props: CharacterVoxelProps | null;
    choreo: PlayerChoreographer | null;
  }>({
    atlas: null,
    world: null,
    props: null,
    choreo: null,
  });

  // Skip opening intro automatically if user prefers reduced motion
  useEffect(() => {
    if (reducedMotion) {
      skipIntro();
      sceneRefs.current.choreo?.skipToLanded();
    }
  }, [reducedMotion, skipIntro]);

  // Explicit replay button ALWAYS plays the fourth-wall peek-knock-leap choreography!
  useEffect(() => {
    if (introRunId > 1) {
      sceneRefs.current.choreo?.startIntro();
    }
  }, [introRunId]);

  // Sync skin & cape textures whenever active account or dropped PNG changes
  useEffect(() => {
    sceneRefs.current.choreo?.setSkinAndCape(
      skinDataUrl,
      capeDataUrl,
      slimArms,
    );
  }, [skinDataUrl, capeDataUrl, slimArms]);

  // Sync pedestal biome blocks whenever selected version loader changes
  useEffect(() => {
    const arch = classifyPedestalArchetype(selectedLoaderLabel);
    sceneRefs.current.world?.setPedestalArchetype(arch);
  }, [selectedLoaderLabel]);

  // Sync Overworld <-> Nether 3D island & pedestal dimension
  useEffect(() => {
    sceneRefs.current.world?.setDimension(campDimension);
  }, [campDimension]);

  useEffect(() => {
    if (cartridgeHopSeq > 0) sceneRefs.current.choreo?.triggerCartridgeHop();
  }, [cartridgeHopSeq]);

  useEffect(() => {
    if (skinSpinSeq > 0) sceneRefs.current.choreo?.triggerSkinSpin();
  }, [skinSpinSeq]);

  useEffect(() => {
    if (launchLeapSeq > 0) sceneRefs.current.choreo?.triggerLaunchPortalLeap();
  }, [launchLeapSeq]);

  useEffect(() => {
    if (pokeSeq > 0) sceneRefs.current.choreo?.triggerPoke();
  }, [pokeSeq]);

  useEffect(() => {
    if (chestRummageSeq > 0) sceneRefs.current.choreo?.triggerChestRummage();
  }, [chestRummageSeq]);

  // Core Single-Scene WebGL Lifecycle
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || blocks.length === 0) return;

    let disposed = false;
    ColorManagement.enabled = false;

    const renderer = new WebGLRenderer({
      canvas,
      alpha: true,
      antialias: true,
      powerPreference: "high-performance",
    });
    renderer.setClearColor(0x000000, 0);
    renderer.setPixelRatio(Math.min(2, window.devicePixelRatio || 1));

    const scene = new Scene();
    const camera = new PerspectiveCamera(35, 16 / 10, 0.25, 120);
    camera.position.set(0.35, 7.5, 15.8);
    camera.lookAt(0.35, 1.35, -0.4);

    const ambientLight = new AmbientLight(0xdde7ff, 1.85);
    const sunLight = new DirectionalLight(0xfff4e0, 1.38);
    sunLight.position.set(8, 15, 11);
    scene.add(ambientLight, sunLight);

    const raycaster = new Raycaster();
    const pointerNdc = new Vector2(-99, -99);
    let parallaxX = 0;
    let parallaxY = 0;
    let hoveredId: CampStationId | null = null;
    let orbitDragging = false;
    let orbitDraggedDist = 0;
    let lastPtrX = 0;
    let lastPtrY = 0;

    let rafId: number | null = null;
    let lastAnchorPushMs = 0;
    let heroStageRightBoundaryX = Math.round((window.innerWidth || 1240) * 0.68);

    const syncViewportSize = () => {
      const w = Math.max(320, window.innerWidth);
      const h = Math.max(240, window.innerHeight);
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();

      // Exact camera-ray unprojection + 14-corner anti-occlusion depth guard!
      const solved = solvePedestalWorldPosition(w, h);
      heroStageRightBoundaryX = solved.layout.stageRightBoundaryX;
      sceneRefs.current.world?.setPedestalPosition(
        solved.x,
        solved.y,
        solved.z,
      );
    };

    const isRightCharacterZone = (clientX: number) =>
      clientX >= heroStageRightBoundaryX;

    const updateHoverRaycast = (clientX: number, clientY: number) => {
      const w = window.innerWidth || 1240;
      const h = window.innerHeight || 780;
      pointerNdc.set((clientX / w) * 2 - 1, -(clientY / h) * 2 + 1);
      parallaxX = pointerNdc.x * 0.24;
      parallaxY = pointerNdc.y * 0.14;

      const world = sceneRefs.current.world;
      const flags = liveFlagsRef.current;
      if (
        !world ||
        flags.introPlaying ||
        flags.nav !== "launchpad" ||
        isRightCharacterZone(clientX)
      ) {
        if (hoveredId !== null) {
          hoveredId = null;
          setHoveredStation(null);
        }
        canvas.style.cursor = isRightCharacterZone(clientX) ? "grab" : "default";
        return;
      }

      raycaster.setFromCamera(pointerNdc, camera);
      const hits = raycaster.intersectObjects(world.pickableMeshes, false);
      const nextStation =
        (hits[0]?.object?.userData?.stationId as CampStationId | undefined) ??
        null;
      if (nextStation !== hoveredId) {
        hoveredId = nextStation;
        setHoveredStation(nextStation);
      }
      canvas.style.cursor = nextStation ? "pointer" : "default";
    };

    const onPointerDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      const flags = liveFlagsRef.current;
      if (flags.introPlaying) {
        skipIntro();
        sceneRefs.current.choreo?.skipToLanded();
        return;
      }

      if (isRightCharacterZone(e.clientX)) {
        orbitDragging = true;
        orbitDraggedDist = 0;
        lastPtrX = e.clientX;
        lastPtrY = e.clientY;
        canvas.style.cursor = "grabbing";
        canvas.setPointerCapture(e.pointerId);
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      if (orbitDragging) {
        const dx = e.clientX - lastPtrX;
        const dy = e.clientY - lastPtrY;
        lastPtrX = e.clientX;
        lastPtrY = e.clientY;
        orbitDraggedDist += Math.hypot(dx, dy);
        sceneRefs.current.choreo?.addOrbitDrag(dx, dy);
        return;
      }
      updateHoverRaycast(e.clientX, e.clientY);
    };

    const onPointerUp = (e: PointerEvent) => {
      if (orbitDragging) {
        orbitDragging = false;
        canvas.style.cursor = "grab";
        if (canvas.hasPointerCapture(e.pointerId)) {
          canvas.releasePointerCapture(e.pointerId);
        }
        // Short tap on the 3D character without dragging -> playful poke reaction!
        if (orbitDraggedDist < 6) {
          triggerPoke();
        }
        return;
      }

      updateHoverRaycast(e.clientX, e.clientY);
      if (hoveredId && liveFlagsRef.current.nav === "launchpad") {
        liveFlagsRef.current.onActivateStation(hoveredId);
      }
    };

    const onPointerCancel = (e: PointerEvent) => {
      if (!orbitDragging) return;
      orbitDragging = false;
      canvas.style.cursor = "default";
      if (canvas.hasPointerCapture(e.pointerId)) {
        canvas.releasePointerCapture(e.pointerId);
      }
    };

    canvas.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("pointermove", onPointerMove, { passive: true });
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("pointercancel", onPointerCancel);
    canvas.addEventListener("lostpointercapture", onPointerCancel);
    window.addEventListener("resize", syncViewportSize);

    void buildCampTextureAtlas(texturesKey, blocksRef.current).then((atlas) => {
      if (disposed) {
        atlas.dispose();
        return;
      }

      const cur = liveFlagsRef.current;
      const world = buildCampWorld(atlas);
      world.setPedestalArchetype(
        classifyPedestalArchetype(cur.selectedLoaderLabel),
      );
      world.setDimension(cur.campDimension);
      const props = buildCharacterVoxelProps(atlas);
      world.pedestalGroup.add(props.pedestalOreGroup);

      const choreo = new PlayerChoreographer(props);
      choreo.setSkinAndCape(cur.skinDataUrl, cur.capeDataUrl, cur.slimArms);
      if (!cur.introPlaying || cur.reducedMotion) {
        choreo.skipToLanded();
      } else {
        choreo.startIntro();
      }

      scene.add(world.root, choreo.footPivot);
      sceneRefs.current = { atlas, world, props, choreo };
      syncViewportSize();
      setSceneReady(true);

      let prevMs = performance.now();
      let wasPortalDiving = false;
      const projTemp = new Vector3();

      const animate = (nowMs: number) => {
        if (disposed) return;
        rafId = window.requestAnimationFrame(animate);
        if (document.hidden) {
          prevMs = nowMs;
          return;
        }

        const dt = Math.min(0.05, Math.max(0.001, (nowMs - prevMs) / 1000));
        prevMs = nowMs;
        const timeSec = nowMs * 0.001;
        const flags = liveFlagsRef.current;

        const isDivingIntoPortal =
          flags.portalTransition.phase === "entering-dive";
        const stageModalOpen =
          flags.chestModalOpen ||
          flags.newVersionOpen ||
          flags.instanceOptionsOpen ||
          flags.nav !== "launchpad";

        if (isDivingIntoPortal) {
          wasPortalDiving = true;
          const u = Math.min(
            1,
            Math.max(0, (nowMs - flags.portalTransition.startedAtMs) / 250),
          );
          const ease = u * u * (3 - 2 * u);
          camera.position.set(
            0.35 + (-1.05 - 0.35) * ease,
            7.5 + (3.15 - 7.5) * ease,
            15.8 + (1.85 - 15.8) * ease,
          );
          camera.lookAt(
            0.35 + (-1.1 - 0.35) * ease,
            1.35 + (2.65 - 1.35) * ease,
            -0.4 + (-2.5 - -0.4) * ease,
          );
        } else {
          // Behind the peak purple veil, snap back cleanly to the stage vantage so there is zero backward camera whiplash
          if (wasPortalDiving) {
            wasPortalDiving = false;
            camera.position.set(0.14, 7.22, 15.05);
          }
          const pWeight = choreo.isIntroActive() ? 0 : 1;
          const targetCamX = stageModalOpen ? 0.14 : 0.35;
          const targetCamY = stageModalOpen ? 7.22 : 7.5;
          const targetCamZ = stageModalOpen ? 15.05 : 15.8;
          camera.position.x +=
            (targetCamX + parallaxX * pWeight - camera.position.x) *
            Math.min(1, dt * 4.2);
          camera.position.y +=
            (targetCamY + parallaxY * pWeight - camera.position.y) *
            Math.min(1, dt * 4.2);
          camera.position.z +=
            (targetCamZ - camera.position.z) * Math.min(1, dt * 4.2);
          camera.lookAt(
            stageModalOpen ? 0.16 : 0.35,
            1.35,
            -0.4,
          );
        }

        const isNether = flags.campDimension === "nether";
        ambientLight.color.setHex(isNether ? 0xffc8c8 : 0xdde7ff);
        sunLight.color.setHex(isNether ? 0xff8a65 : 0xfff4e0);
        const targetAmb = isNether ? 2.05 : flags.campDaylight ? 2.35 : 1.82;
        const targetSun = isNether ? 1.45 : flags.campDaylight ? 1.75 : 1.25;
        ambientLight.intensity +=
          (targetAmb - ambientLight.intensity) * Math.min(1, dt * 6);
        sunLight.intensity +=
          (targetSun - sunLight.intensity) * Math.min(1, dt * 6);

        // Keep the Skyblock Island calmly grounded at y = 0 — never shoot or jerk upward!
        world.islandGroup.position.y = 0;

        if (stageModalOpen && hoveredId !== null) {
          hoveredId = null;
          setHoveredStation(null);
        }

        atlas.stepAnimations(Math.floor(timeSec * 20));
        world.updateTick(timeSec, dt, {
          hoveredStation: stageModalOpen ? null : hoveredId,
          chestOpen: flags.chestModalOpen,
          enchantingOpen: flags.nav === "marketplace",
          p2pActive: flags.isP2pActive || flags.nav === "multiplayer",
          redstoneActive: flags.nav === "settings" || flags.instanceOptionsOpen,
          daylight: flags.campDaylight,
        });

        props.updateEffects(timeSec, {
          mining: flags.isDownloading,
          hosting: flags.isP2pActive,
          crashed: flags.hasActiveCrash,
        });

        choreo.update(dt, timeSec, {
          camera,
          viewportWidth: window.innerWidth || 1240,
          viewportHeight: window.innerHeight || 780,
          pedestalTopWorldPos: world.getPedestalTopWorldPos(),
          portalTargetWorldPos: world.portalTargetWorldPos,
          poseMode: flags.characterPose,
          chestOpen: flags.chestModalOpen,
          isDownloading: flags.isDownloading,
          isP2pActive: flags.isP2pActive,
          hasActiveCrash: flags.hasActiveCrash,
          isGameRunning: flags.isGameRunning,
          onGlassKnock: pushKnockRipple,
          onIntroLandedHud: completeIntro,
          onIntroFinished: completeIntro,
        });

        // Self-healing invariant: never leave `introPlaying` true if `choreo` already landed
        if (flags.introPlaying && !choreo.isIntroActive()) {
          completeIntro();
        }

        renderer.render(scene, camera);

        // Project 3D Camp Station nameplate anchors at ~15 Hz (zero React re-render churn!)
        if (nowMs - lastAnchorPushMs > 66) {
          lastAnchorPushMs = nowMs;
          const vw = window.innerWidth || 1240;
          const vh = window.innerHeight || 780;
          const nextAnchors = {} as Record<CampStationId, ProjectedStationAnchor>;
          for (const id of STATION_IDS) {
            projTemp
              .copy(world.stationLabelWorldPos[id])
              .add(world.islandGroup.position)
              .project(camera);
            nextAnchors[id] = {
              id,
              x: Math.round((projTemp.x * 0.5 + 0.5) * vw),
              y: Math.round((-projTemp.y * 0.5 + 0.5) * vh),
              visible: projTemp.z < 1,
            };
          }
          setStationAnchors(nextAnchors);
        }
      };

      rafId = window.requestAnimationFrame(animate);
    });

    return () => {
      disposed = true;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      canvas.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("pointermove", onPointerMove);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("pointercancel", onPointerCancel);
      canvas.removeEventListener("lostpointercapture", onPointerCancel);
      window.removeEventListener("resize", syncViewportSize);

      sceneRefs.current.choreo?.dispose();
      sceneRefs.current.props?.dispose();
      sceneRefs.current.world?.dispose();
      sceneRefs.current.atlas?.dispose();
      sceneRefs.current = {
        atlas: null,
        world: null,
        props: null,
        choreo: null,
      };
      renderer.dispose();
    };
    // Rebuild WebGL atlas ONLY when `texturesKey` (sourceLabel / resourcepack) changes,
    // NEVER on mere Hotbar instance switches sharing the same texture pack!
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [texturesKey]);

  return (
    <canvas
      ref={canvasRef}
      className={`fixed inset-0 z-10 h-full w-full transition-opacity duration-500 ${
        sceneReady ? "opacity-100" : "opacity-0"
      }`}
      aria-label="MorphCraft 主界面场景"
    />
  );
}
