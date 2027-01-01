import { useEffect, useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Plus, X } from "lucide-react";

import type {
  InstanceDto_Serialize,
  InstanceVisualMediaDto_Serialize,
} from "../bindings";
import { McSpriteIcon } from "../components/mc-icons/McSpriteIcon";
import { useCampStore } from "../stores/campStore";
import { useModalEscape } from "../stores/uiStore";
import { formatLoaderLabel } from "../utils/formatLabels";

interface HotbarCartridgeBarProps {
  visible: boolean;
  instances: readonly InstanceDto_Serialize[];
  selectedInstance: InstanceDto_Serialize | null;
  visualMediaById: ReadonlyMap<string, InstanceVisualMediaDto_Serialize>;
  onSelectInstance: (instanceId: string) => void;
  onOpenNewModal: () => void;
  onOpenLocalModpack: () => void;
  onRequestDeleteInstance: (instanceId: string) => void;
}

function resolveLoaderBadge(loader: string): { tag: string; bg: string } {
  const lower = loader.toLowerCase();
  if (lower.includes("neoforge")) return { tag: "NF", bg: "#c97a16" };
  if (lower.includes("forge")) return { tag: "FG", bg: "#c95b1e" };
  if (lower.includes("fabric")) return { tag: "FB", bg: "#3c8527" };
  if (lower.includes("optifine") || lower.includes("quilt"))
    return { tag: "OF", bg: "#7c4eb8" };
  return { tag: "MC", bg: "#3c8527" };
}

export function HotbarCartridgeBar({
  visible,
  instances,
  selectedInstance,
  visualMediaById,
  onSelectInstance,
  onOpenNewModal,
  onOpenLocalModpack,
  onRequestDeleteInstance,
}: HotbarCartridgeBarProps) {
  const introPlaying = useCampStore((s) => s.introPlaying);
  const vaultOpen = useCampStore((s) => s.vaultOpen);
  const setVaultOpen = useCampStore((s) => s.setVaultOpen);
  const triggerCartridgeHop = useCampStore((s) => s.triggerCartridgeHop);

  const [vaultQuery, setVaultQuery] = useState("");
  const [bannerKey, setBannerKey] = useState(0);

  useModalEscape("hotbar-vault", 72, vaultOpen, true, () =>
    setVaultOpen(false),
  );

  // Ensure the currently selected instance is always visible inside the 7 primary hotbar slots
  const hotbarSlots = useMemo(() => {
    const slots: Array<InstanceDto_Serialize | null> = new Array(7).fill(null);
    const list = [...instances];
    if (selectedInstance) {
      const idx = list.findIndex((i) => i.id === selectedInstance.id);
      if (idx >= 7) {
        const [picked] = list.splice(idx, 1);
        if (picked) list.splice(6, 0, picked);
      }
    }
    for (let i = 0; i < 7 && i < list.length; i++) {
      slots[i] = list[i] ?? null;
    }
    return slots;
  }, [instances, selectedInstance]);

  const filteredVault = useMemo(() => {
    const q = vaultQuery.trim().toLowerCase();
    if (!q) return instances;
    return instances.filter(
      (i) =>
        i.name.toLowerCase().includes(q) ||
        i.mcVersion.toLowerCase().includes(q) ||
        i.primaryLoader.toLowerCase().includes(q),
    );
  }, [instances, vaultQuery]);

  const selectedId = selectedInstance?.id ?? null;
  useEffect(() => {
    if (selectedId) {
      setBannerKey((k) => k + 1);
    }
  }, [selectedId]);

  if (!visible) return null;

  const handlePickCartridge = (id: string) => {
    if (id !== selectedInstance?.id) {
      onSelectInstance(id);
      triggerCartridgeHop();
    }
  };

  const handleWheelCycle = (e: React.WheelEvent<HTMLDivElement>) => {
    if (instances.length <= 1) return;
    e.preventDefault();
    const curIdx = selectedInstance
      ? instances.findIndex((i) => i.id === selectedInstance.id)
      : 0;
    const step = e.deltaY > 0 ? 1 : -1;
    const nextIdx = (curIdx + step + instances.length) % instances.length;
    const next = instances[nextIdx];
    if (next) handlePickCartridge(next.id);
  };

  const selectedLoaderText = selectedInstance
    ? formatLoaderLabel(
        selectedInstance.primaryLoader,
        selectedInstance.primaryLoaderVersion,
      )
    : "";

  return (
    <div
      className={`fixed bottom-4 z-30 flex flex-col items-center transition-all duration-450 ${
        introPlaying
          ? "pointer-events-none opacity-0"
          : "pointer-events-auto opacity-100"
      }`}
      style={{
        left: "calc((100vw - var(--mc-hero-zone-w) + 16px) / 2)",
        transform: introPlaying
          ? "translate(-50%, 14px)"
          : "translate(-50%, 0px)",
      }}
    >
      {/* Vanilla #C6C6C6 All-Versions Popover (Slot 9) */}
      {vaultOpen && (
        <div className="mc-slab mb-3 w-[488px] max-w-[90vw] p-3">
          <div className="mb-2.5 flex items-center justify-between gap-2 border-b-2 border-[#555555] pb-2 shadow-[0_2px_0_0_#ffffff]">
            <span className="text-xs font-black tracking-wide text-[#262626]">
              全部版本 ({instances.length})
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => {
                  setVaultOpen(false);
                  onOpenLocalModpack();
                }}
                className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-bold"
              >
                <McSpriteIcon name="hopper" size={14} />
                <span>导入整合包</span>
              </button>
              <button
                type="button"
                onClick={() => setVaultOpen(false)}
                className="mc-chest-btn flex h-6 w-6 items-center justify-center"
                aria-label="关闭"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          <div className="mc-chest-input mb-2.5 flex items-center gap-2 px-2.5 py-1.5">
            <McSpriteIcon name="spyglass" size={14} />
            <input
              type="text"
              value={vaultQuery}
              onChange={(e) => setVaultQuery(e.target.value)}
              placeholder="搜索版本名称、1.20.1、Fabric / Forge..."
              className="w-full bg-transparent text-xs font-semibold text-white outline-none placeholder:text-[#9a9a9a]"
            />
          </div>

          <div className="mc-chest-scrollbar grid max-h-56 grid-cols-2 gap-2 overflow-y-auto pr-1">
            {filteredVault.map((inst, idx) => {
              const active = inst.id === selectedInstance?.id;
              const badge = resolveLoaderBadge(inst.primaryLoader);
              return (
                <div
                  key={inst.id}
                  className={`mc-chest-well flex items-center justify-between gap-2 p-2 ${
                    active ? "!border-black !bg-[#a4b89f]" : ""
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => {
                      handlePickCartridge(inst.id);
                      setVaultOpen(false);
                    }}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                  >
                    <span
                      className="flex h-7 w-7 shrink-0 items-center justify-center border border-black font-mono text-[10px] font-black text-white"
                      style={{ backgroundColor: badge.bg }}
                    >
                      {badge.tag}
                    </span>
                    <div className="min-w-0">
                      <div className="truncate text-xs font-extrabold text-[#1a1a1a]">
                        {inst.name}
                      </div>
                      <div className="truncate text-[10px] font-semibold text-[#404040]">
                        #{idx + 1} · MC {inst.mcVersion}
                      </div>
                    </div>
                  </button>
                  {!inst.isRunning && (
                    <button
                      type="button"
                      title="删除该版本"
                      onClick={() => {
                        setVaultOpen(false);
                        onRequestDeleteInstance(inst.id);
                      }}
                      className="p-1 opacity-75 transition hover:opacity-100"
                    >
                      <McSpriteIcon name="barrier" size={14} />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Classic Minecraft Hotbar Item-Name Floating Text */}
      {selectedInstance && !vaultOpen && (
        <div
          key={bannerKey}
          className="mc-hotbar-tooltip pointer-events-none mb-2 whitespace-nowrap bg-black/52 px-3 py-1 text-xs font-extrabold tracking-wide text-white"
        >
          <span>{selectedInstance.name}</span>
          <span className="ml-2 text-[11px] font-bold text-[#ffff55]">
            MC {selectedInstance.mcVersion} · {selectedLoaderText}
          </span>
        </div>
      )}

      {/* Authentic Vanilla widgets.png 9-Slot Hotbar */}
      <div
        onWheel={handleWheelCycle}
        className="mc-hotbar"
        role="toolbar"
        aria-label="版本快捷栏"
      >
        {hotbarSlots.map((inst, idx) => {
          const slotNum = idx + 1;
          if (!inst) {
            return (
              <button
                key={`empty-slot-${slotNum}`}
                type="button"
                onClick={onOpenNewModal}
                title="新建版本"
                className="mc-hotbar-slot flex flex-col items-center justify-center opacity-75 hover:opacity-100"
              >
                <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/45">
                  {slotNum}
                </span>
                <Plus className="h-3.5 w-3.5 text-white/40" />
              </button>
            );
          }

          const isSelected = inst.id === selectedInstance?.id;
          const media = visualMediaById.get(inst.id);
          const firstIcon = media?.modIconKeys[0]
            ? convertFileSrc(media.modIconKeys[0], "mcmedia")
            : null;
          const badge = resolveLoaderBadge(inst.primaryLoader);

          return (
            <button
              key={inst.id}
              type="button"
              onClick={() => handlePickCartridge(inst.id)}
              title={`${slotNum}. ${inst.name} (MC ${inst.mcVersion})`}
              className={`mc-hotbar-slot flex flex-col items-center justify-between p-1 ${
                isSelected ? "is-selected" : ""
              }`}
            >
              <div className="flex w-full items-center justify-between">
                <span className="font-mono text-[9px] font-black text-white/80 drop-shadow-[1px_1px_0_#000]">
                  {slotNum}
                </span>
                {inst.isRunning ? (
                  <span className="h-2 w-2 animate-ping bg-[#80ff20]" />
                ) : (
                  <span
                    className="border border-black/70 px-1 font-mono text-[8px] font-black text-white"
                    style={{ backgroundColor: badge.bg }}
                  >
                    {badge.tag}
                  </span>
                )}
              </div>

              {firstIcon ? (
                <img
                  src={firstIcon}
                  alt=""
                  className="mc-pixelated h-5 w-5 border border-black/60 object-cover"
                />
              ) : (
                <McSpriteIcon name="grass_block" size={20} />
              )}

              <span className="w-full truncate text-center text-[9px] font-extrabold text-white drop-shadow-[1px_1px_0_#000]">
                {inst.name}
              </span>
            </button>
          );
        })}

        {/* Slot 8: Quick New Version (Official Crafting Table) */}
        <button
          type="button"
          onClick={onOpenNewModal}
          title="新建游戏版本 (快捷键 N)"
          aria-label="新建游戏版本"
          className="mc-hotbar-slot flex flex-col items-center justify-center gap-0.5"
        >
          <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/60">
            8
          </span>
          <McSpriteIcon name="crafting_table" size={22} />
          <span className="text-[9px] font-extrabold text-white drop-shadow-[1px_1px_0_#000]">
            新建
          </span>
        </button>

        {/* Slot 9: All Versions (Official Chest) */}
        <button
          type="button"
          onClick={() => setVaultOpen(!vaultOpen)}
          title="全部版本"
          aria-label="全部版本"
          className={`mc-hotbar-slot flex flex-col items-center justify-center gap-0.5 ${
            vaultOpen ? "is-selected" : ""
          }`}
        >
          <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/60">
            9
          </span>
          <McSpriteIcon name="chest" size={22} />
          <span className="text-[9px] font-extrabold text-white drop-shadow-[1px_1px_0_#000]">
            全部
          </span>
        </button>
      </div>
    </div>
  );
}
