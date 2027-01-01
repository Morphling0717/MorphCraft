import { useEffect, useRef, useState } from "react";

import type { InstanceDto_Serialize } from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { MiniNetherPortalFrame } from "./MiniNetherPortalFrame";

interface PortalIgnitionCreateRowProps {
  instances: InstanceDto_Serialize[];
  hostInstanceId: string;
  onChangeHostInstanceId: (id: string) => void;
  shareEnvironment: boolean;
  onChangeShareEnvironment: (v: boolean) => void;
  creatingRoom: boolean;
  joiningRoom: boolean;
  onCreateRoom: () => void;
}

export function PortalIgnitionCreateRow({
  instances,
  hostInstanceId,
  onChangeHostInstanceId,
  shareEnvironment,
  onChangeShareEnvironment,
  creatingRoom,
  joiningRoom,
  onCreateRoom,
}: PortalIgnitionCreateRowProps) {
  const flintSrc = useCampStore((s) => s.fallbackItemIcons.flint_and_steel);

  const portalFrameRef = useRef<HTMLDivElement | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [draggingFlint, setDraggingFlint] = useState<{
    x: number;
    y: number;
    overFrame: boolean;
  } | null>(null);
  const [sparkSeq, setSparkSeq] = useState(0);
  const [ignitedFlash, setIgnitedFlash] = useState(false);

  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
    };
  }, []);

  const triggerIgnitionAndCreate = () => {
    if (creatingRoom || joiningRoom) return;
    setSparkSeq((s) => s + 1);
    setIgnitedFlash(true);
    onCreateRoom();
  };

  useEffect(() => {
    if (!ignitedFlash || creatingRoom) return;
    const t = window.setTimeout(() => setIgnitedFlash(false), 650);
    return () => window.clearTimeout(t);
  }, [creatingRoom, ignitedFlash]);

  const handleFlintPointerDown = (e: React.PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0 || creatingRoom || joiningRoom) return;
    e.preventDefault();
    dragCleanupRef.current?.();

    const startX = e.clientX;
    const startY = e.clientY;
    let movedDist = 0;
    let struckDuringDrag = false;

    setDraggingFlint({ x: startX, y: startY, overFrame: false });

    const checkOverPortal = (cx: number, cy: number) => {
      const rect = portalFrameRef.current?.getBoundingClientRect();
      if (!rect) return false;
      return (
        cx >= rect.left - 10 &&
        cx <= rect.right + 10 &&
        cy >= rect.top - 10 &&
        cy <= rect.bottom + 10
      );
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      dragCleanupRef.current = null;
      setDraggingFlint(null);
    };

    const onMove = (ev: PointerEvent) => {
      movedDist = Math.max(
        movedDist,
        Math.hypot(ev.clientX - startX, ev.clientY - startY),
      );
      const over = checkOverPortal(ev.clientX, ev.clientY);
      setDraggingFlint({ x: ev.clientX, y: ev.clientY, overFrame: over });
      if (over && movedDist > 8 && !struckDuringDrag) {
        struckDuringDrag = true;
        cleanup();
        triggerIgnitionAndCreate();
      }
    };

    const onUp = (ev: PointerEvent) => {
      const over = checkOverPortal(ev.clientX, ev.clientY);
      cleanup();
      if (!struckDuringDrag && (over || movedDist < 6)) {
        triggerIgnitionAndCreate();
      }
    };

    const onCancel = () => {
      cleanup();
    };

    dragCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onCancel);
  };

  return (
    <div className="mc-mp-server-row p-3.5">
      <div className="flex flex-wrap items-center gap-4 sm:flex-nowrap">
        {/* Left Interactive 4x5 Obsidian Portal Frame + Draggable Flint & Steel */}
        <div className="flex shrink-0 items-center gap-2.5">
          <MiniNetherPortalFrame
            ref={portalFrameRef}
            lit={creatingRoom || ignitedFlash}
            highlightDrop={Boolean(draggingFlint?.overFrame)}
            sparkSeq={sparkSeq}
            title="点击或将打火石拖入黑曜石门框即可点火创建房间"
            onClick={triggerIgnitionAndCreate}
          />

          <div className="flex flex-col items-center gap-1">
            <button
              type="button"
              disabled={creatingRoom || joiningRoom}
              onPointerDown={handleFlintPointerDown}
              title="按住打火石划过黑曜石门框点火开房"
              className="mc-face-slot flex h-10 w-10 cursor-grab items-center justify-center transition hover:brightness-110 active:cursor-grabbing disabled:opacity-50"
            >
              <McSpriteIcon name="flint_and_steel" size={24} />
            </button>
            <span className="mc-mp-shadow-sm text-[10px] font-bold text-[#bdbdbd]">
              打火石点火
            </span>
          </div>
        </div>

        {/* Right Plain Room Creation Controls */}
        <div className="min-w-0 flex-1 space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="mc-mp-shadow text-sm font-black text-white">
              创建房间
            </span>

            <button
              type="button"
              disabled={creatingRoom || joiningRoom}
              onClick={triggerIgnitionAndCreate}
              className="mc-btn-launch inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
            >
              <McSpriteIcon name="flint_and_steel" size={16} />
              <span>{creatingRoom ? "正在创建..." : "创建房间"}</span>
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2.5">
            <label className="mc-mp-shadow-sm shrink-0 text-xs font-bold text-[#d4d4d4]">
              游玩版本
            </label>
            <select
              value={hostInstanceId}
              onChange={(e) => onChangeHostInstanceId(e.target.value)}
              className="mc-mp-input min-w-[210px] flex-1 px-2.5 py-1.5 text-xs font-bold"
            >
              {instances.map((inst) => (
                <option key={inst.id} value={inst.id}>
                  {inst.name} (MC {inst.mcVersion} ·{" "}
                  {formatLoaderLabel(
                    inst.primaryLoader,
                    inst.primaryLoaderVersion,
                  )}
                  ){inst.isRunning ? " [运行中]" : ""}
                </option>
              ))}
              <option value="">仅转发本地端口（不绑定版本）</option>
            </select>

            {hostInstanceId && (
              <label className="mc-mp-shadow-sm flex shrink-0 cursor-pointer items-center gap-1.5 text-xs font-bold text-[#e5e5e5]">
                <input
                  type="checkbox"
                  checked={shareEnvironment}
                  onChange={(e) => onChangeShareEnvironment(e.target.checked)}
                  className="h-3.5 w-3.5 accent-[#55ff55]"
                />
                <span>允许好友同步 Mod 与配置</span>
              </label>
            )}
          </div>
        </div>
      </div>

      {/* Floating 60fps Flint & Steel Cursor Ghost during Drag */}
      {draggingFlint && flintSrc && (
        <img
          src={flintSrc}
          alt=""
          draggable={false}
          width={32}
          height={32}
          className="mc-pixelated pointer-events-none fixed top-0 left-0 z-50"
          style={{
            width: 32,
            height: 32,
            transform: `translate3d(${draggingFlint.x - 16}px, ${draggingFlint.y - 16}px, 0)`,
          }}
        />
      )}
    </div>
  );
}
