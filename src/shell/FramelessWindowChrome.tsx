import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Copy,
  Maximize2,
  Minimize2,
  Minus,
  RotateCcw,
  Square,
  X,
} from "lucide-react";

import { McSpriteIcon } from "../components/mc-icons/McSpriteIcon";
import { useCampStore } from "../stores/campStore";

export function FramelessWindowChrome() {
  const toggleCampDaylight = useCampStore((s) => s.toggleCampDaylight);
  const replayIntro = useCampStore((s) => s.replayIntro);

  const [isMaximized, setIsMaximized] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);

  useEffect(() => {
    let active = true;
    const syncState = async () => {
      try {
        const win = getCurrentWindow();
        const [max, full] = await Promise.all([
          win.isMaximized(),
          win.isFullscreen(),
        ]);
        if (active) {
          setIsMaximized(max);
          setIsFullscreen(full);
        }
      } catch {
        // Non-Tauri preview
      }
    };
    void syncState();
    window.addEventListener("resize", syncState);
    return () => {
      active = false;
      window.removeEventListener("resize", syncState);
    };
  }, []);

  const handleDragMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    if (e.detail === 2) {
      void getCurrentWindow()
        .toggleMaximize()
        .then(async () => setIsMaximized(await getCurrentWindow().isMaximized()))
        .catch(() => {});
      return;
    }
    void getCurrentWindow().startDragging().catch(() => {});
  };

  const handleMinimize = () => {
    void getCurrentWindow().minimize().catch(() => {});
  };

  const handleToggleMaximize = () => {
    void getCurrentWindow()
      .toggleMaximize()
      .then(async () => setIsMaximized(await getCurrentWindow().isMaximized()))
      .catch(() => {});
  };

  const handleToggleFullscreen = () => {
    void getCurrentWindow()
      .isFullscreen()
      .then(async (cur) => {
        await getCurrentWindow().setFullscreen(!cur);
        setIsFullscreen(!cur);
      })
      .catch(() => {});
  };

  const handleClose = () => {
    void getCurrentWindow().close().catch(() => {});
  };

  return (
    <div className="pointer-events-none fixed top-0 right-0 left-0 z-[9999] flex h-10 items-center justify-between px-3">
      {/* Continuous top drag region between left brand plaque and right window controls */}
      <div
        onMouseDown={handleDragMouseDown}
        className="pointer-events-auto absolute top-0 right-56 left-0 h-9"
        title="按住拖动窗口（双击最大化）"
      />

      {/* Top-Left Vanilla Stone Brand Plaque with Official Grass Block Icon */}
      <div
        onMouseDown={handleDragMouseDown}
        className="mc-slab pointer-events-auto relative z-10 flex items-center gap-2 px-2.5 py-1 text-[11px] font-black tracking-wider text-[#262626]"
      >
        <McSpriteIcon name="grass_block" size={16} />
        <span>MORPHCRAFT</span>
      </div>

      {/* Top-Right Vanilla Stone Window Controls */}
      <div className="mc-slab pointer-events-auto relative z-10 flex items-center gap-0.5 p-0.5">
        <button
          type="button"
          onClick={toggleCampDaylight}
          title="切换昼夜 (D)"
          aria-label="切换昼夜"
          className="flex h-6 w-7 items-center justify-center text-[#262626] transition hover:bg-[#a8a8a8]"
        >
          <McSpriteIcon name="clock_00" size={15} />
        </button>

        <button
          type="button"
          onClick={replayIntro}
          title="重播开场动画"
          aria-label="重播开场动画"
          className="flex h-6 w-7 items-center justify-center text-[#262626] transition hover:bg-[#a8a8a8]"
        >
          <RotateCcw className="h-3.5 w-3.5" />
        </button>

        <span className="mx-0.5 h-3.5 w-0.5 bg-[#555555]" />

        <button
          type="button"
          onClick={handleToggleFullscreen}
          title={isFullscreen ? "退出全屏" : "全屏"}
          aria-label={isFullscreen ? "退出全屏" : "全屏"}
          className="flex h-6 w-7 items-center justify-center text-[#262626] transition hover:bg-[#a8a8a8]"
        >
          {isFullscreen ? (
            <Minimize2 className="h-3.5 w-3.5" />
          ) : (
            <Maximize2 className="h-3.5 w-3.5" />
          )}
        </button>

        <button
          type="button"
          onClick={handleMinimize}
          title="最小化"
          aria-label="最小化"
          className="flex h-6 w-7 items-center justify-center text-[#262626] transition hover:bg-[#a8a8a8]"
        >
          <Minus className="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          onClick={handleToggleMaximize}
          title={isMaximized ? "向下还原" : "最大化"}
          aria-label={isMaximized ? "向下还原" : "最大化"}
          className="flex h-6 w-7 items-center justify-center text-[#262626] transition hover:bg-[#a8a8a8]"
        >
          {isMaximized ? (
            <Copy className="h-3 w-3" />
          ) : (
            <Square className="h-3 w-3" />
          )}
        </button>

        <button
          type="button"
          onClick={handleClose}
          title="关闭窗口"
          aria-label="关闭窗口"
          className="flex h-6 w-8 items-center justify-center text-[#262626] transition hover:bg-[#b03a3a] hover:text-white"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
