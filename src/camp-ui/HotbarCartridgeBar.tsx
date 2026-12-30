import { useEffect, useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { FileArchive, LayoutGrid, Plus, Search, Trash2, X } from "lucide-react";

import type {
  InstanceDto_Serialize,
  InstanceVisualMediaDto_Serialize,
} from "../bindings";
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
  if (lower.includes("neoforge")) return { tag: "NF", bg: "#d97706" };
  if (lower.includes("forge")) return { tag: "FG", bg: "#ea580c" };
  if (lower.includes("fabric")) return { tag: "FB", bg: "#10b981" };
  if (lower.includes("optifine") || lower.includes("quilt"))
    return { tag: "OF", bg: "#8b5cf6" };
  return { tag: "MC", bg: "#22c55e" };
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

  useModalEscape("hotbar-vault", 72, vaultOpen, true, () => setVaultOpen(false));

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
        left: "34%",
        transform: introPlaying
          ? "translate(-50%, 14px)"
          : "translate(-50%, 0px)",
      }}
    >
      {/* All-Versions Pixel Inventory Vault Popover (Slot 9 `[≡]`) */}
      {vaultOpen && (
        <div className="mc-slab mb-3 w-[480px] max-w-[90vw] p-3">
          <div className="mb-2.5 flex items-center justify-between gap-2 border-b-2 border-black/50 pb-2">
            <span className="text-xs font-black tracking-wide">
              全部游戏版本盒 ({instances.length})
            </span>
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                onClick={() => {
                  setVaultOpen(false);
                  onOpenLocalModpack();
                }}
                className="mc-btn-3d inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-bold"
              >
                <FileArchive className="h-3.5 w-3.5 text-amber-400" />
                <span>导入整合包</span>
              </button>
              <button
                type="button"
                onClick={() => setVaultOpen(false)}
                className="mc-btn-3d flex h-6 w-6 items-center justify-center"
                aria-label="关闭版本盒"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          <div className="mc-slab-inset mb-2.5 flex items-center gap-2 px-2.5 py-1.5">
            <Search className="h-3.5 w-3.5 text-white/45" />
            <input
              type="text"
              value={vaultQuery}
              onChange={(e) => setVaultQuery(e.target.value)}
              placeholder="搜索版本名称、1.20.1、Fabric / Forge..."
              className="w-full bg-transparent text-xs font-semibold outline-none placeholder:text-white/35"
            />
          </div>

          <div className="mc-scrollbar grid max-h-56 grid-cols-2 gap-2 overflow-y-auto pr-1">
            {filteredVault.map((inst, idx) => {
              const active = inst.id === selectedInstance?.id;
              const badge = resolveLoaderBadge(inst.primaryLoader);
              return (
                <div
                  key={inst.id}
                  className={`mc-slab-inset flex items-center justify-between gap-2 p-2 ${
                    active ? "ring-2 ring-[var(--mc-accent)]" : ""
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
                      className="flex h-7 w-7 shrink-0 items-center justify-center border border-black font-mono text-[10px] font-black text-black"
                      style={{ backgroundColor: badge.bg }}
                    >
                      {badge.tag}
                    </span>
                    <div className="min-w-0">
                      <div className="truncate text-xs font-extrabold">
                        {inst.name}
                      </div>
                      <div className="truncate text-[10px] text-white/60">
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
                      className="p-1 text-white/40 transition hover:text-rose-400"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {/* Classic Minecraft Hotbar Item Tooltip above the active cartridge */}
      {selectedInstance && !vaultOpen && (
        <div
          key={bannerKey}
          className="mc-hotbar-tooltip pointer-events-none mb-2 whitespace-nowrap border-2 border-black bg-black/82 px-3 py-1 text-xs font-extrabold tracking-wide text-white shadow-lg"
        >
          <span>{selectedInstance.name}</span>
          <span className="ml-2 text-[11px] font-semibold text-amber-300">
            MC {selectedInstance.mcVersion} · {selectedLoaderText}
          </span>
        </div>
      )}

      {/* 9-Slot Minecraft Hotbar Cartridge Belt */}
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
                title={`空卡带槽 ${slotNum}（点击新建版本）`}
                className="mc-hotbar-slot flex flex-col items-center justify-center opacity-55 hover:opacity-90"
              >
                <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/35">
                  {slotNum}
                </span>
                <Plus className="h-3.5 w-3.5 text-white/30" />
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
                <span className="font-mono text-[9px] font-black text-white/65">
                  {slotNum}
                </span>
                {inst.isRunning ? (
                  <span className="h-2 w-2 animate-ping bg-emerald-400" />
                ) : (
                  <span
                    className="px-1 font-mono text-[8px] font-black text-black"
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
                <span
                  className="flex h-5 w-5 items-center justify-center border border-black font-mono text-[9px] font-black text-black"
                  style={{ backgroundColor: badge.bg }}
                >
                  {inst.mcVersion.split(".").slice(1).join(".") || "MC"}
                </span>
              )}

              <span className="w-full truncate text-center text-[9px] font-extrabold text-white/90">
                {inst.name}
              </span>
            </button>
          );
        })}

        {/* Slot 8: Quick New Version (`+`) */}
        <button
          type="button"
          onClick={onOpenNewModal}
          title="新建游戏版本 (快捷键 N)"
          aria-label="新建游戏版本"
          className="mc-hotbar-slot flex flex-col items-center justify-center gap-0.5"
        >
          <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/45">
            8
          </span>
          <Plus className="h-4 w-4 text-emerald-400" />
          <span className="text-[9px] font-bold text-white/75">新建</span>
        </button>

        {/* Slot 9: All-Versions Inventory Vault (`≡`) */}
        <button
          type="button"
          onClick={() => setVaultOpen(!vaultOpen)}
          title="展开全部版本盒与整合包导入"
          aria-label="全部版本盒"
          className={`mc-hotbar-slot flex flex-col items-center justify-center gap-0.5 ${
            vaultOpen ? "is-selected" : ""
          }`}
        >
          <span className="absolute top-0.5 left-1 font-mono text-[9px] font-bold text-white/45">
            9
          </span>
          <LayoutGrid className="h-4 w-4 text-amber-300" />
          <span className="text-[9px] font-bold text-white/75">
            版本盒
          </span>
        </button>
      </div>
    </div>
  );
}
