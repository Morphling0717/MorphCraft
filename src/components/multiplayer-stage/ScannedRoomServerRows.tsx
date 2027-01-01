import { useCallback, useEffect, useState } from "react";

import { commands } from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  clearRecentP2pRooms,
  type RecentP2pRoomEntry,
  parseScaffoldingRoomCode,
} from "./roomCodeClient";
import { VanillaPingIcon } from "./VanillaPingIcon";

const LAN_SCAN_FRAMES = ["O o o", "o O o", "o o O", "o O o"] as const;

interface ScannedRoomServerRowsProps {
  joinCodeInput: string;
  onChangeJoinCodeInput: (v: string) => void;
  onPasteCode: () => void;
  joiningRoom: boolean;
  creatingRoom: boolean;
  onJoinRoomCode: (code: string) => void;
  selectedScannedCode: string | null;
  onSelectScannedCode: (code: string | null) => void;
  recentRooms: RecentP2pRoomEntry[];
  onClearedRecentRooms: () => void;
}

export function ScannedRoomServerRows({
  joinCodeInput,
  onChangeJoinCodeInput,
  onPasteCode,
  joiningRoom,
  creatingRoom,
  onJoinRoomCode,
  selectedScannedCode,
  onSelectScannedCode,
  recentRooms,
  onClearedRecentRooms,
}: ScannedRoomServerRowsProps) {
  const items = useCampStore((s) => s.fallbackItemIcons);
  const [clipboardCode, setClipboardCode] = useState<string | null>(null);
  const [hoveredCode, setHoveredCode] = useState<string | null>(null);
  const [scanDotIdx, setScanDotIdx] = useState(0);

  const scanClipboardSilently = useCallback(async () => {
    try {
      const sniff = await commands.sniffClipboardP2pRoomCodeCmd();
      if (sniff.supported) {
        setClipboardCode(sniff.roomCode);
        return;
      }
      if (navigator.clipboard?.readText) {
        const text = await navigator.clipboard.readText();
        const parsed = parseScaffoldingRoomCode(text);
        setClipboardCode(parsed.ok ? parsed.canonical : null);
        return;
      }
      setClipboardCode(null);
    } catch {
      // Silent no-op when clipboard inaccessible
    }
  }, []);

  useEffect(() => {
    void scanClipboardSilently();
    const onFocus = () => void scanClipboardSilently();
    const onVis = () => {
      if (!document.hidden) void scanClipboardSilently();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVis);
    const pollId = window.setInterval(() => {
      void scanClipboardSilently();
    }, 2000);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVis);
      window.clearInterval(pollId);
    };
  }, [scanClipboardSilently]);

  useEffect(() => {
    const id = window.setInterval(() => {
      setScanDotIdx((i) => (i + 1) % LAN_SCAN_FRAMES.length);
    }, 320);
    return () => window.clearInterval(id);
  }, []);

  const inputTrimmed = joinCodeInput.trim();
  const inputValidation = inputTrimmed
    ? parseScaffoldingRoomCode(inputTrimmed)
    : null;

  const dedupedRecent = recentRooms.filter((r) => r.code !== clipboardCode);
  const unknownServerSrc = items.unknown_server;
  const joinNormalSrc = items.server_join;
  const joinHiSrc = items.server_join_highlighted ?? joinNormalSrc;

  const renderServerRow = (opts: {
    key: string;
    code: string;
    title: string;
    tagText: string;
    tagColor: string;
    hintText: string;
  }) => {
    const isSelected = selectedScannedCode === opts.code;
    const isHovered = hoveredCode === opts.code;

    return (
      <div
        key={opts.key}
        role="button"
        tabIndex={0}
        onMouseEnter={() => setHoveredCode(opts.code)}
        onMouseLeave={() =>
          setHoveredCode((cur) => (cur === opts.code ? null : cur))
        }
        onClick={() => onSelectScannedCode(opts.code)}
        onDoubleClick={() => {
          if (!joiningRoom && !creatingRoom) onJoinRoomCode(opts.code);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !joiningRoom && !creatingRoom) {
            onJoinRoomCode(opts.code);
          }
        }}
        className={`mc-mp-server-row is-scan-row flex cursor-pointer items-center gap-3 p-2.5 ${
          isSelected ? "is-selected" : ""
        }`}
      >
        {/* Authentic 64x64 Minecraft Server Icon + Hover Join Arrow */}
        <div
          className="mc-mp-server-icon"
          onClick={(e) => {
            e.stopPropagation();
            if (!joiningRoom && !creatingRoom) onJoinRoomCode(opts.code);
          }}
          title="点击立即加入房间"
        >
          {unknownServerSrc ? (
            <img
              src={unknownServerSrc}
              alt=""
              draggable={false}
              className="mc-pixelated h-full w-full object-cover"
            />
          ) : (
            <div className="flex h-full w-full items-center justify-center">
              <McSpriteIcon name="ender_pearl" size={28} />
            </div>
          )}
          <div className="mc-mp-join-overlay">
            {(isHovered ? joinHiSrc : joinNormalSrc) ? (
              <img
                src={(isHovered ? joinHiSrc : joinNormalSrc)!}
                alt="加入"
                draggable={false}
                className="mc-pixelated h-8 w-8 object-contain"
              />
            ) : (
              <span className="mc-mp-shadow text-lg font-black text-[#ffffa0]">
                ▶
              </span>
            )}
          </div>
        </div>

        {/* Vanilla 3-line Server Entry Text */}
        <div className="min-w-0 flex-1 space-y-0.5">
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="mc-mp-shadow truncate text-sm font-black text-white">
                {opts.title}
              </span>
              <span
                className="mc-mp-shadow-sm shrink-0 text-[11px] font-extrabold"
                style={{ color: opts.tagColor }}
              >
                {opts.tagText}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <VanillaPingIcon mode="scanning" />
            </div>
          </div>

          <div className="mc-mp-shadow-sm truncate font-mono text-xs font-bold text-[#bdbdbd]">
            {opts.code}
          </div>

          <div className="mc-mp-shadow-sm truncate text-xs font-bold text-[#55ff55]">
            {opts.hintText}
          </div>
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-3">
      {/* Authentic Vanilla "Direct Connect" Room Code Bar */}
      <div className="mc-mp-server-row p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="mc-mp-shadow text-sm font-black text-white">
            加入房间
          </span>
        </div>

        <div className="mt-2.5 flex flex-wrap items-center gap-2">
          <input
            type="text"
            value={joinCodeInput}
            onChange={(e) => onChangeJoinCodeInput(e.target.value)}
            onKeyDown={(e) => {
              if (
                e.key === "Enter" &&
                inputTrimmed &&
                !joiningRoom &&
                !creatingRoom
              ) {
                onJoinRoomCode(
                  inputValidation?.ok ? inputValidation.canonical : inputTrimmed,
                );
              }
            }}
            placeholder="输入或粘贴 U/ 开头的房间口令"
            className="mc-mp-input min-w-[220px] flex-1 px-3 py-1.5 font-mono text-xs font-bold"
          />

          <button
            type="button"
            onClick={onPasteCode}
            className="mc-btn-3d px-3 py-1.5 text-xs font-extrabold"
          >
            粘贴
          </button>

          <button
            type="button"
            disabled={!inputTrimmed || joiningRoom || creatingRoom}
            onClick={() =>
              onJoinRoomCode(
                inputValidation?.ok ? inputValidation.canonical : inputTrimmed,
              )
            }
            className="mc-btn-3d inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
          >
            <McSpriteIcon name="ender_pearl" size={15} />
            <span>{joiningRoom ? "正在加入..." : "加入房间"}</span>
          </button>
        </div>

        {inputValidation && !inputValidation.ok && (
          <p className="mc-mp-shadow-sm mt-1.5 text-[11px] font-bold text-[#ffaa00]">
            {inputValidation.reason}
          </p>
        )}
      </div>

      {/* Auto-Discovered Clipboard Room Code & Recent Rooms (Vanilla LAN Server List) */}
      <div className="space-y-2">
        {clipboardCode &&
          renderServerRow({
            key: `clip:${clipboardCode}`,
            code: clipboardCode,
            title: "剪贴板房间口令",
            tagText: "已自动识别",
            tagColor: "#55ff55",
            hintText: "双击此行或点击左侧 ▶ 立即加入",
          })}

        {dedupedRecent.map((item) =>
          renderServerRow({
            key: `recent:${item.code}`,
            code: item.code,
            title: item.label,
            tagText: "最近加入",
            tagColor: "#aaaaaa",
            hintText: "双击此行或点击左侧 ▶ 重新加入",
          }),
        )}

        {/* Classic Vanilla Minecraft Bottom LAN Scanning Indicator */}
        <div className="flex items-center justify-between px-2 pt-1.5 pb-1">
          <div className="flex-1 text-center">
            <div className="mc-mp-shadow-sm text-xs font-bold text-[#d0d0d0]">
              正在扫描剪贴板中的房间口令
            </div>
            <div className="mc-mp-shadow-sm mt-0.5 font-mono text-xs font-bold text-[#808080]">
              {LAN_SCAN_FRAMES[scanDotIdx]}
            </div>
          </div>

          {recentRooms.length > 0 && (
            <button
              type="button"
              onClick={() => {
                clearRecentP2pRooms();
                onClearedRecentRooms();
              }}
              className="mc-mp-shadow-sm text-[11px] font-bold text-[#9e9e9e] underline hover:text-white"
            >
              清空记录
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
