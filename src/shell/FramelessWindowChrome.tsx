import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  Copy,
  Maximize2,
  Minimize2,
  Minus,
  Moon,
  RotateCcw,
  Square,
  Sun,
  X,
} from "lucide-react";

import { useCampStore } from "../stores/campStore";

export function FramelessWindowChrome() {
  const campDaylight = useCampStore((s) => s.campDaylight);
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
      {/* Continuous top drag region between left brand badge and right window controls */}
      <div
        onMouseDown={handleDragMouseDown}
        className="pointer-events-auto absolute top-0 right-56 left-0 h-9"
        title="按住拖动窗口（双击最大化）"
      />

      {/* Top-Left Pixel Brand Plaque */}
      <div
        onMouseDown={handleDragMouseDown}
        className="mc-slab pointer-events-auto relative z-10 flex items-center gap-2 px-2.5 py-1 text-[11px] font-black tracking-wider"
      >
        <span
          className="inline-block h-2.5 w-2.5 border border-black"
          style={{ backgroundColor: "var(--mc-accent)" }}
        />
        <span>MORPHCRAFT</span>
      </div>

      {/* Top-Right Pixel-Mechanical Camp Atmosphere & Window Buttons */}
      <div className="mc-slab pointer-events-auto relative z-10 flex items-center gap-0.5 p-0.5">
        <button
          type="button"
          onClick={toggleCampDaylight}
          title={
            campDaylight
              ? "切换至篝火夜色营地 (快捷键 D)"
              : "切换至晴空白昼营地 (快捷键 D)"
          }
          aria-label={campDaylight ? "切换至篝火夜色营地" : "切换至晴空白昼营地"}
          className="flex h-6 w-7 items-center justify-center text-white/80 transition hover:bg-white/12 hover:text-white"
        >
          {campDaylight ? (
            <Moon className="h-3.5 w-3.5 text-indigo-300" />
          ) : (
            <Sun className="h-3.5 w-3.5 text-amber-300" />
          )}
        </button>

        <button
          type="button"
          onClick={replayIntro}
          title="重播开场小人敲屏登场动画"
          aria-label="重播登场"
          className="flex h-6 w-7 items-center justify-center text-white/80 transition hover:bg-white/12 hover:text-white"
        >
          <RotateCcw className="h-3.5 w-3.5" />
        </button>

        <span className="mx-0.5 h-3.5 w-0.5 bg-white/15" />

        <button
          type="button"
          onClick={handleToggleFullscreen}
          title={isFullscreen ? "退出全屏" : "全屏"}
          aria-label={isFullscreen ? "退出全屏" : "全屏"}
          className="flex h-6 w-7 items-center justify-center text-white/80 transition hover:bg-white/12 hover:text-white"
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
          className="flex h-6 w-7 items-center justify-center text-white/80 transition hover:bg-white/12 hover:text-white"
        >
          <Minus className="h-3.5 w-3.5" />
        </button>

        <button
          type="button"
          onClick={handleToggleMaximize}
          title={isMaximized ? "向下还原" : "最大化"}
          aria-label={isMaximized ? "向下还原" : "最大化"}
          className="flex h-6 w-7 items-center justify-center text-white/80 transition hover:bg-white/12 hover:text-white"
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
          className="flex h-6 w-8 items-center justify-center text-white/85 transition hover:bg-rose-600 hover:text-white"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
