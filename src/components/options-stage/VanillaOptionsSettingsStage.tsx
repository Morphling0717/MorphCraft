import { type CSSProperties, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { commands } from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { useModalEscape, useUiStore } from "../../stores/uiStore";
import {
  type McIconName,
  McSpriteIcon,
} from "../mc-icons/McSpriteIcon";
import { GeneralOptionsPane } from "./GeneralOptionsPane";
import { JavaMemoryOptionsPane } from "./JavaMemoryOptionsPane";
import { NetworkAdvancedOptionsPane } from "./NetworkAdvancedOptionsPane";
import { StorageCacheOptionsPane } from "./StorageCacheOptionsPane";

type GlobalOptionsTabId = "general" | "java" | "storage" | "network";

interface VanillaOptionsSettingsStageProps {
  onClose: () => void;
}

export function VanillaOptionsSettingsStage({
  onClose,
}: VanillaOptionsSettingsStageProps) {
  const geekMode = useUiStore((s) => s.geekMode);
  const dirtDataUrl = useCampStore((s) => s.blockTextures.dirt);

  const [tab, setTab] = useState<GlobalOptionsTabId>("general");
  const effectiveTab: GlobalOptionsTabId =
    !geekMode && tab === "network" ? "general" : tab;

  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
  });

  useModalEscape("vanilla-options-stage", 40, true, true, onClose);

  const stageStyle: CSSProperties = dirtDataUrl
    ? ({ "--mc-opt-dirt-url": `url("${dirtDataUrl}")` } as CSSProperties)
    : {};

  const tabs: Array<{
    id: GlobalOptionsTabId;
    label: string;
    icon: McIconName;
    redstone?: boolean;
  }> = [
    { id: "general", label: "常规", icon: "comparator" },
    { id: "java", label: "Java 与内存", icon: "experience_bottle" },
    { id: "storage", label: "存储与缓存", icon: "cauldron" },
    ...(geekMode
      ? ([
          {
            id: "network",
            label: "网络与高级",
            icon: "redstone_torch",
            redstone: true,
          },
        ] as const)
      : []),
  ];

  return (
    <section
      className="mc-opt-stage mc-pixel-scope pointer-events-auto"
      style={stageStyle}
      aria-label="选项"
    >
      {/* Top Vanilla Options Dirt Header + Stone Category Tabs */}
      <header className="mc-opt-dirt-bar shrink-0 px-4 pt-2.5">
        <div className="mb-2 flex items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <McSpriteIcon name="comparator" size={18} />
            <h1 className="mc-opt-shadow text-sm font-black tracking-wide text-white">
              选项...
            </h1>
          </div>
          <span className="mc-opt-shadow-sm font-mono text-[11px] text-[#c8c8c8]">
            Esc 返回主界面
          </span>
        </div>

        <nav className="flex flex-wrap items-end gap-1.5" aria-label="选项分类">
          {tabs.map((t) => {
            const active = effectiveTab === t.id;
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => setTab(t.id)}
                className={`mc-opt-tab text-xs font-extrabold ${
                  active ? "is-active" : ""
                } ${t.redstone ? "is-redstone-active" : ""}`}
              >
                <McSpriteIcon name={t.icon} size={15} />
                <span className="mc-opt-shadow-sm">{t.label}</span>
              </button>
            );
          })}
        </nav>
      </header>

      {/* Center Darkened Dirt Scrolling Option Well */}
      <div className="mc-opt-scroll-well mc-scrollbar px-5 py-5">
        {effectiveTab === "general" && (
          <GeneralOptionsPane
            diagnostics={diagQuery.data}
            onJumpToAdvanced={() => setTab("network")}
            onCloseStage={onClose}
          />
        )}
        {effectiveTab === "java" && <JavaMemoryOptionsPane />}
        {effectiveTab === "storage" && <StorageCacheOptionsPane />}
        {effectiveTab === "network" && geekMode && (
          <NetworkAdvancedOptionsPane diagnostics={diagQuery.data} />
        )}
      </div>

      {/* Bottom Iconic Vanilla "完成" Dirt Footer */}
      <footer className="mc-opt-dirt-bar flex shrink-0 items-center justify-center px-4 py-2.5">
        <button
          type="button"
          onClick={onClose}
          className="mc-opt-toggle-btn flex h-9 w-full max-w-xs items-center justify-center px-6 text-xs font-black"
        >
          <span className="mc-opt-shadow">完成</span>
        </button>
      </footer>
    </section>
  );
}
