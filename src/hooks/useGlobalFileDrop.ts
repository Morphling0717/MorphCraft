import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  tauriEvents,
  type DroppedPathInspection_Serialize,
  type ImportPathsReport_Serialize,
  type InstanceDto_Serialize,
} from "../bindings";
import type { ModpackDeployModalInit } from "../components/ModpackDeployModal";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";
import type { NavTab } from "./useAppSubscriptions";

interface Params {
  nav: NavTab;
  targetInstance: InstanceDto_Serialize | null;
  activeAccountId: string | null;
  blockedSessionId: string | null;
  blockedSessionMinimized: boolean;
  modpackModalOpen: boolean;
  onDroppedModpackArchiveIntoOpenModal: (path: string) => void;
  onOpenModpackModal: (init: ModpackDeployModalInit) => void;
  onEquippedDroppedSkin?: () => void;
}

export interface GlobalImportToastState {
  instanceId: string;
  instanceName: string;
  report: ImportPathsReport_Serialize;
}

export function useGlobalFileDrop({
  nav,
  targetInstance,
  activeAccountId,
  blockedSessionId,
  blockedSessionMinimized,
  modpackModalOpen,
  onDroppedModpackArchiveIntoOpenModal,
  onOpenModpackModal,
  onEquippedDroppedSkin,
}: Params) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);

  const [dragHoverPaths, setDragHoverPaths] = useState<string[] | null>(null);
  const [dragPreviews, setDragPreviews] = useState<DroppedPathInspection_Serialize[]>([]);
  const [importingOverlay, setImportingOverlay] = useState<{
    instanceName: string;
    count: number;
  } | null>(null);
  const [globalImportToast, setGlobalImportToast] = useState<GlobalImportToastState | null>(null);

  const navRef = useRef(nav);
  const targetInstanceRef = useRef(targetInstance);
  const activeAccountIdRef = useRef(activeAccountId);
  const blockedSessionIdRef = useRef(blockedSessionId);
  const blockedSessionMinimizedRef = useRef(blockedSessionMinimized);
  const modpackModalOpenRef = useRef(modpackModalOpen);
  const onDroppedIntoOpenRef = useRef(onDroppedModpackArchiveIntoOpenModal);
  const onOpenModpackModalRef = useRef(onOpenModpackModal);
  const onEquippedSkinRef = useRef(onEquippedDroppedSkin);
  const dragSeqRef = useRef(0);

  useEffect(() => {
    navRef.current = nav;
  }, [nav]);
  useEffect(() => {
    targetInstanceRef.current = targetInstance;
  }, [targetInstance]);
  useEffect(() => {
    activeAccountIdRef.current = activeAccountId;
  }, [activeAccountId]);
  useEffect(() => {
    blockedSessionIdRef.current = blockedSessionId;
  }, [blockedSessionId]);
  useEffect(() => {
    blockedSessionMinimizedRef.current = blockedSessionMinimized;
  }, [blockedSessionMinimized]);
  useEffect(() => {
    modpackModalOpenRef.current = modpackModalOpen;
  }, [modpackModalOpen]);
  useEffect(() => {
    onDroppedIntoOpenRef.current = onDroppedModpackArchiveIntoOpenModal;
  }, [onDroppedModpackArchiveIntoOpenModal]);
  useEffect(() => {
    onOpenModpackModalRef.current = onOpenModpackModal;
  }, [onOpenModpackModal]);
  useEffect(() => {
    onEquippedSkinRef.current = onEquippedDroppedSkin;
  }, [onEquippedDroppedSkin]);

  useModalEscape(
    "drag-hover-overlay",
    95,
    Boolean(dragHoverPaths && dragHoverPaths.length > 0),
    true,
    () => {
      dragSeqRef.current += 1;
      setDragHoverPaths(null);
      setDragPreviews([]);
    },
  );

  useEffect(() => {
    let active = true;
    let unlisteners: (() => void)[] = [];

    const clearHover = () => {
      dragSeqRef.current += 1;
      setDragHoverPaths(null);
      setDragPreviews([]);
    };
    const onWindowBlur = () => clearHover();
    window.addEventListener("blur", onWindowBlur);

    void Promise.all([
      tauriEvents.dragEnter.listen((ev) => {
        if (!active) return;
        const paths = ev.payload.paths ?? [];
        if (paths.length === 0) return;
        const seq = ++dragSeqRef.current;
        setDragHoverPaths(paths);
        void commands
          .inspectDroppedPaths(paths.slice(0, 12))
          .then((insp) => {
            if (active && dragSeqRef.current === seq) {
              setDragPreviews(insp);
            }
          })
          .catch(() => {
            if (active && dragSeqRef.current === seq) {
              setDragPreviews([]);
            }
          });
      }),
      tauriEvents.dragLeave.listen(() => {
        if (!active) return;
        clearHover();
      }),
      tauriEvents.dragDrop.listen((ev) => {
        if (!active) return;
        clearHover();
        const paths = ev.payload.paths ?? [];
        if (paths.length === 0) return;

        // Priority 1: If BlockedModsModal is visibly open, route directly to it
        const activeBlockedId = blockedSessionIdRef.current;
        if (activeBlockedId && !blockedSessionMinimizedRef.current) {
          void commands
            .submitBlockedDownloadPathsCmd(activeBlockedId, paths)
            .then(() =>
              queryClient.invalidateQueries({ queryKey: ["blocked-session", activeBlockedId] }),
            )
            .catch((err) => {
              if (active) showError(normalizeCommandError(err));
            });
          return;
        }

        const firstPath = paths[0];
        // Priority 2: If ModpackDeployModal is ALREADY OPEN, ONLY accept a single `.mrpack`/`.zip`
        // archive into the open modal and block non-archive pass-through to background instances!
        if (modpackModalOpenRef.current) {
          if (paths.length === 1 && firstPath && /\.(mrpack|zip)$/i.test(firstPath)) {
            onDroppedIntoOpenRef.current(firstPath);
          } else {
            showError({
              code: "E_VALIDATION",
              title: "请拖入整合包压缩文件",
              message: "整合包窗口打开时，仅支持拖入单个 .mrpack 或 .zip 整合包文件。",
              suggestion: "如需向游戏版本导入普通 Mod 或存档，请先关闭当前整合包窗口。",
              technicalDetail: null,
              recoverable: true,
            });
          }
          return;
        }

        // Priority 2.5: On Multiplayer page, dropping `easytier-*.zip` imports offline P2P runtime
        if (
          navRef.current === "multiplayer" &&
          paths.length === 1 &&
          firstPath &&
          /easytier.*\.zip$/i.test(firstPath)
        ) {
          void commands
            .importLocalP2pRuntimeCmd(firstPath)
            .then(() => queryClient.invalidateQueries({ queryKey: ["p2p-runtime-status"] }))
            .catch((err) => {
              if (active) showError(normalizeCommandError(err));
            });
          return;
        }

        // Priority 2.8: Dropping a single `.png` Minecraft skin file equips it onto the active 3D character!
        if (
          paths.length === 1 &&
          firstPath &&
          /\.png$/i.test(firstPath) &&
          activeAccountIdRef.current
        ) {
          const accId = activeAccountIdRef.current;
          void commands
            .setAccountLocalSkinCmd(accId, firstPath, false)
            .then(async () => {
              if (!active) return;
              await queryClient.invalidateQueries({
                queryKey: ["account-skin-avatar"],
              });
              onEquippedSkinRef.current?.();
            })
            .catch((err) => {
              if (active) showError(normalizeCommandError(err));
            });
          return;
        }

        // Priority 3: Detect dropped 5-format Modpack (.mrpack / MCBBS / CurseForge / MultiMC / HMCL)
        if (paths.length === 1 && firstPath) {
          void commands
            .inspectDroppedPaths([firstPath])
            .then((insp) => {
              if (!active) return;
              const hit = insp[0];
              const isModpackArchive =
                firstPath.toLowerCase().endsWith(".mrpack") || hit?.action === "modpackHint";
              if (isModpackArchive) {
                onOpenModpackModalRef.current({
                  kind: "installLocal",
                  archivePath: firstPath,
                });
                return;
              }
              routeRegularFileDrop(paths);
            })
            .catch(() => {
              if (active) routeRegularFileDrop(paths);
            });
          return;
        }

        routeRegularFileDrop(paths);
      }),
    ]).then((list) => {
      if (!active) {
        for (const un of list) un();
      } else {
        unlisteners = list;
      }
    });

    function routeRegularFileDrop(paths: string[]) {
      const targetInst = targetInstanceRef.current;
      if (!targetInst) {
        showError({
          code: "E_NO_INSTANCE",
          title: "请先新建版本",
          message: "当前还没有可用版本，无法导入文件。",
          suggestion: "点击「新建版本」后再拖入文件即可。",
          technicalDetail: null,
          recoverable: true,
        });
        return;
      }

      setImportingOverlay({ instanceName: targetInst.name, count: paths.length });
      void commands
        .importLocalPathsToInstanceCmd(targetInst.id, paths)
        .then(async (report) => {
          if (!active) return;
          setGlobalImportToast({
            instanceId: targetInst.id,
            instanceName: targetInst.name,
            report,
          });
          await Promise.all([
            queryClient.invalidateQueries({ queryKey: ["instance-content", targetInst.id] }),
            queryClient.invalidateQueries({ queryKey: ["instance-saves", targetInst.id] }),
            queryClient.invalidateQueries({ queryKey: ["instance-snapshots", targetInst.id] }),
            queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
          ]);
        })
        .catch((err) => {
          if (active) showError(normalizeCommandError(err));
        })
        .finally(() => {
          if (active) setImportingOverlay(null);
        });
    }

    return () => {
      active = false;
      window.removeEventListener("blur", onWindowBlur);
      for (const un of unlisteners) un();
    };
  }, [queryClient, showError]);

  return {
    dragHoverPaths,
    dragPreviews,
    importingOverlay,
    globalImportToast,
    setGlobalImportToast,
  };
}
