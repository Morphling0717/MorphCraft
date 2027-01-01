import { useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  Loader2,
  Pin,
  Plus,
  RotateCcw,
} from "lucide-react";

import type {
  InstanceSnapshotDto,
  InstanceVisualMediaDto_Serialize,
  WorldSaveSummaryDto_Serialize,
} from "../../bindings";
import { formatBytes, formatDateTime } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

const CHEST_COLS = 9;
const MIN_ROWS = 5;

interface SavesChestViewProps {
  mode: "saves";
  saves: WorldSaveSummaryDto_Serialize[] | undefined;
  visualMedia: InstanceVisualMediaDto_Serialize | undefined;
  onOpenFolder: (subfolder: string | null) => void;
}

interface SnapshotsChestViewProps {
  mode: "snapshots";
  snapshots: InstanceSnapshotDto[] | undefined;
  snapshotLabel: string;
  onChangeSnapshotLabel: (v: string) => void;
  onCreateSnapshot: () => void;
  confirmRollbackSnap: InstanceSnapshotDto | null;
  onRequestRollback: (snap: InstanceSnapshotDto | null) => void;
  onConfirmRollback: (snap: InstanceSnapshotDto) => void;
  onDeleteSnapshot: (snap: InstanceSnapshotDto) => void;
  busyKey: string | null;
  isRunning: boolean;
}

type Props = SavesChestViewProps | SnapshotsChestViewProps;

export function SavesAndSnapshotsChestTab(props: Props) {
  const [hoveredSaveKey, setHoveredSaveKey] = useState<string | null>(null);
  const [pinnedSaveKey, setPinnedSaveKey] = useState<string | null>(null);

  const [hoveredSnapId, setHoveredSnapId] = useState<string | null>(null);
  const [pinnedSnapId, setPinnedSnapId] = useState<string | null>(null);

  const saveIconMap = useMemo(() => {
    const map = new Map<string, string>();
    if (props.mode === "saves") {
      if (props.visualMedia) {
        for (const ws of props.visualMedia.worldSaves) {
          if (ws.iconMediaKey) {
            map.set(ws.folderName, convertFileSrc(ws.iconMediaKey, "mcmedia"));
          }
        }
      }
      for (const s of props.saves ?? []) {
        if (s.iconMediaKey) {
          map.set(s.folderName, convertFileSrc(s.iconMediaKey, "mcmedia"));
        }
      }
    }
    return map;
  }, [props]);

  if (props.mode === "saves") {
    const savesLoading = props.saves === undefined;
    const list = props.saves ?? [];
    const rowCount = Math.max(MIN_ROWS, Math.ceil(list.length / CHEST_COLS));
    const activeKey =
      pinnedSaveKey ?? hoveredSaveKey ?? list[0]?.folderName ?? null;
    const inspectedSave =
      list.find((s) => s.folderName === activeKey) ?? list[0] ?? null;

    return (
      <div className="flex min-h-0 flex-1 gap-3">
        {/* Left 9-Column Saves Grid */}
        <div className="mc-chest-compartment flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          <div className="flex items-center justify-between px-0.5 pb-1 text-xs">
            <span className="font-extrabold text-[#404040]">
              存档 ({list.length})
            </span>
          </div>

          <div className="mc-chest-scrollbar min-h-0 flex-1 overflow-y-auto pr-1">
            <div>
              {Array.from({ length: rowCount }, (_, rIdx) => {
                const base = rIdx * CHEST_COLS;
                return (
                  <div key={rIdx} className="grid grid-cols-9 gap-0">
                    {Array.from({ length: CHEST_COLS }, (_, col) => {
                      const save = list[base + col] ?? null;
                      if (!save) {
                        return (
                          <div
                            key={`empty-save-${rIdx}-${col}`}
                            className="mc-chest-slot is-empty"
                          />
                        );
                      }
                      const iconUrl = saveIconMap.get(save.folderName);
                      const isPinned = pinnedSaveKey === save.folderName;
                      return (
                        <button
                          key={save.folderName}
                          type="button"
                          aria-label={save.folderName}
                          onPointerEnter={() =>
                            setHoveredSaveKey(save.folderName)
                          }
                          onClick={() =>
                            setPinnedSaveKey((cur) =>
                              cur === save.folderName ? null : save.folderName,
                            )
                          }
                          className={`mc-chest-slot is-filled ${
                            isPinned ? "is-pinned" : ""
                          }`}
                        >
                          <div className="mc-slot-visual flex h-[78%] w-[78%] items-center justify-center overflow-hidden border border-[#373737] bg-[#6e6e6e]">
                            {iconUrl ? (
                              <img
                                src={iconUrl}
                                alt=""
                                className="mc-pixelated h-full w-full object-cover"
                              />
                            ) : (
                              <McSpriteIcon name="filled_map" size={24} />
                            )}
                          </div>
                          {!save.hasLevelDat && (
                            <span className="pointer-events-none absolute right-1 bottom-1 z-10 h-2 w-2 border border-black bg-amber-400" />
                          )}
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          </div>
        </div>

        {/* Right Save Inspector */}
        <aside className="mc-lectern-desk flex w-[256px] shrink-0 flex-col justify-between gap-3 pl-3 lg:w-[292px]">
          <div className="space-y-2.5">
            <div className="flex items-center justify-between border-b-2 border-[#555555] pb-1.5 shadow-[0_2px_0_0_#ffffff]">
              <span className="text-xs font-extrabold text-[#404040]">详情</span>
              {pinnedSaveKey && (
                <button
                  type="button"
                  onClick={() => setPinnedSaveKey(null)}
                  className="mc-chest-chip is-active inline-flex items-center gap-1 px-1.5 py-0.5 text-[10px] font-bold"
                >
                  <Pin className="h-2.5 w-2.5" />
                  <span>取消固定</span>
                </button>
              )}
            </div>

            {!inspectedSave ? (
              <div className="mc-chest-well p-4 text-center text-xs font-bold text-[#404040]">
                {savesLoading ? "读取中..." : "暂无存档"}
              </div>
            ) : (
              <>
                <div className="mc-chest-well flex items-center gap-2.5 p-2.5">
                  <div className="mc-chest-slot !h-14 !w-14 shrink-0 overflow-hidden p-1">
                    {saveIconMap.get(inspectedSave.folderName) ? (
                      <img
                        src={saveIconMap.get(inspectedSave.folderName)}
                        alt=""
                        className="mc-pixelated h-full w-full object-cover"
                      />
                    ) : (
                      <McSpriteIcon name="filled_map" size={32} />
                    )}
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="line-clamp-2 text-xs font-black break-words text-[#1a1a1a]">
                      {inspectedSave.displayName || inspectedSave.folderName}
                    </div>
                    {inspectedSave.displayName &&
                      inspectedSave.displayName !==
                        inspectedSave.folderName && (
                        <div className="truncate font-mono text-[10px] font-bold text-[#555555]">
                          {inspectedSave.folderName}
                        </div>
                      )}
                    {(inspectedSave.gameMode ||
                      inspectedSave.hardcore ||
                      inspectedSave.mcVersionName) && (
                      <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px] font-bold">
                        {(inspectedSave.hardcore || inspectedSave.gameMode) && (
                          <span
                            className={`border px-1 py-0.2 text-white ${
                              inspectedSave.hardcore
                                ? "border-[#6e1f1f] bg-[#9e2626]"
                                : "border-[#2a641c] bg-[#3c8527]"
                            }`}
                          >
                            {inspectedSave.hardcore
                              ? "极限"
                              : inspectedSave.gameMode}
                          </span>
                        )}
                        {inspectedSave.mcVersionName && (
                          <span className="border border-[#555555] bg-[#c6c6c6] px-1 py-0.2 font-mono text-[#262626]">
                            {inspectedSave.mcVersionName}
                          </span>
                        )}
                      </div>
                    )}
                    {!inspectedSave.hasLevelDat && (
                      <div className="mt-1 text-[10px] font-bold text-[#9e2626]">
                        缺少 level.dat
                      </div>
                    )}
                  </div>
                </div>

                <div className="mc-chest-well space-y-1.5 p-2.5 text-[11px]">
                  <div className="flex items-center justify-between">
                    <span className="text-[#555555]">占用空间</span>
                    <span className="font-mono font-bold text-[#1f1f1f]">
                      {inspectedSave.sizeBytes > 0
                        ? formatBytes(inspectedSave.sizeBytes)
                        : "统计中..."}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="shrink-0 text-[#555555]">最后修改</span>
                    <span className="truncate font-mono text-[10px] font-bold text-[#1f1f1f]">
                      {formatDateTime(inspectedSave.modifiedAtMs)}
                    </span>
                  </div>
                </div>
              </>
            )}
          </div>

          <button
            type="button"
            onClick={() => props.onOpenFolder("saves")}
            className="mc-chest-btn flex w-full items-center justify-center gap-1.5 py-2 text-xs font-black"
          >
            <McSpriteIcon name="bundle" size={15} />
            <span>打开文件夹</span>
          </button>
        </aside>
      </div>
    );
  }

  // SNAPSHOTS ("备份") MODE
  const snaps = props.snapshots ?? [];
  const rowCount = Math.max(MIN_ROWS, Math.ceil(snaps.length / CHEST_COLS));
  const activeSnapId =
    props.confirmRollbackSnap?.id ??
    pinnedSnapId ??
    hoveredSnapId ??
    snaps[0]?.id ??
    null;
  const inspectedSnap =
    snaps.find((s) => s.id === activeSnapId) ?? snaps[0] ?? null;

  return (
    <div className="flex min-h-0 flex-1 gap-3">
      {/* Left 9-Column Backups Grid */}
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="mc-chest-input flex min-w-[180px] flex-1 items-center px-2.5 py-1.5">
            <input
              type="text"
              value={props.snapshotLabel}
              onChange={(e) => props.onChangeSnapshotLabel(e.target.value)}
              placeholder="备份备注（可选）..."
              className="w-full bg-transparent text-xs font-bold text-white outline-none placeholder:text-[#9a9a9a]"
            />
          </div>
          <button
            type="button"
            disabled={props.busyKey !== null}
            onClick={props.onCreateSnapshot}
            className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-black"
          >
            {props.busyKey === "create-snap" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Plus className="h-3.5 w-3.5" />
            )}
            <span>创建备份</span>
          </button>
        </div>

        <div className="mc-chest-compartment flex min-h-0 flex-1 flex-col overflow-hidden">
          <div className="flex items-center justify-between px-0.5 pb-1 text-xs">
            <span className="font-extrabold text-[#404040]">
              备份 ({snaps.length})
            </span>
          </div>

          <div className="mc-chest-scrollbar min-h-0 flex-1 overflow-y-auto pr-1">
            <div>
              {Array.from({ length: rowCount }, (_, rIdx) => {
                const base = rIdx * CHEST_COLS;
                return (
                  <div key={rIdx} className="grid grid-cols-9 gap-0">
                    {Array.from({ length: CHEST_COLS }, (_, col) => {
                      const idx = base + col;
                      const snap = snaps[idx] ?? null;
                      if (!snap) {
                        return (
                          <div
                            key={`empty-snap-${rIdx}-${col}`}
                            className="mc-chest-slot is-empty"
                          />
                        );
                      }
                      const isPinned = pinnedSnapId === snap.id;
                      return (
                        <button
                          key={snap.id}
                          type="button"
                          aria-label={snap.triggerReason}
                          onPointerEnter={() => setHoveredSnapId(snap.id)}
                          onClick={() =>
                            setPinnedSnapId((cur) =>
                              cur === snap.id ? null : snap.id,
                            )
                          }
                          className={`mc-chest-slot is-filled ${
                            isPinned ? "is-pinned" : ""
                          }`}
                        >
                          <div
                            className={`mc-slot-visual flex h-[74%] w-[74%] flex-col items-center justify-center border border-black ${
                              snap.isAuto
                                ? "bg-[#606060] text-white"
                                : "bg-[#3c8527] text-white"
                            }`}
                          >
                            <McSpriteIcon name="clock_00" size={18} />
                            <span className="font-mono text-[9px] font-black">
                              #{idx + 1}
                            </span>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      </div>

      {/* Right Backup Inspector */}
      <aside className="mc-lectern-desk flex w-[256px] shrink-0 flex-col justify-between gap-2.5 pl-3 lg:w-[292px]">
        <div className="space-y-2.5">
          <div className="flex items-center justify-between border-b-2 border-[#555555] pb-1.5 shadow-[0_2px_0_0_#ffffff]">
            <span className="text-xs font-extrabold text-[#404040]">详情</span>
            {pinnedSnapId && (
              <button
                type="button"
                onClick={() => setPinnedSnapId(null)}
                className="mc-chest-chip is-active inline-flex items-center gap-1 px-1.5 py-0.5 text-[10px] font-bold"
              >
                <Pin className="h-2.5 w-2.5" />
                <span>取消固定</span>
              </button>
            )}
          </div>

          {!inspectedSnap ? (
            <div className="mc-chest-well flex flex-col items-center justify-center p-5 text-center text-xs font-bold text-[#404040]">
              <McSpriteIcon name="clock_00" size={26} className="mb-2" />
              <span>暂无备份</span>
            </div>
          ) : (
            <>
              <div className="mc-chest-well p-2.5">
                <span
                  className={`inline-block border px-1.5 py-0.5 text-[10px] font-bold text-white ${
                    inspectedSnap.isAuto
                      ? "border-[#373737] bg-[#606060]"
                      : "border-[#2a641c] bg-[#3c8527]"
                  }`}
                >
                  {inspectedSnap.isAuto ? "自动备份" : "手动备份"}
                </span>
                <div className="mt-1.5 text-xs leading-snug font-black break-words text-[#1a1a1a]">
                  {inspectedSnap.triggerReason}
                </div>
                <div className="mt-1 font-mono text-[10px] text-[#555555]">
                  {formatDateTime(inspectedSnap.createdAtMs)}
                </div>
              </div>

              <div className="mc-chest-well space-y-1.5 p-2.5 text-[11px]">
                <div className="flex items-center justify-between">
                  <span className="text-[#555555]">模组数</span>
                  <span className="font-mono font-bold text-[#1f1f1f]">
                    {inspectedSnap.modCount}
                  </span>
                </div>
                <div className="flex items-center justify-between">
                  <span className="text-[#555555]">资源包 / 光影</span>
                  <span className="font-mono font-bold text-[#1f1f1f]">
                    {inspectedSnap.resourcepackCount} /{" "}
                    {inspectedSnap.shaderpackCount}
                  </span>
                </div>
                {inspectedSnap.hasConfigArchive && (
                  <div className="flex items-center justify-between">
                    <span className="text-[#555555]">配置文件包</span>
                    <span className="font-mono font-bold text-[#1f1f1f]">
                      {formatBytes(inspectedSnap.configArchiveBytes)}
                    </span>
                  </div>
                )}
              </div>

              {props.confirmRollbackSnap?.id === inspectedSnap.id && (
                <div className="border-2 border-[#784f0d] bg-[#e6d5a7] p-2.5 text-[11px] text-[#4a2e04]">
                  <div className="flex items-center gap-1.5 font-black">
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                    <span>确认恢复到此备份？</span>
                  </div>
                  <p className="mt-1 leading-relaxed">
                    恢复前会自动备份当前状态，不影响存档。
                  </p>
                  <div className="mt-2 flex items-center gap-2">
                    <button
                      type="button"
                      disabled={props.busyKey !== null}
                      onClick={() => props.onConfirmRollback(inspectedSnap)}
                      className="mc-chest-btn mc-chest-btn-amber flex-1 py-1 text-[11px] font-black"
                    >
                      确认恢复
                    </button>
                    <button
                      type="button"
                      disabled={props.busyKey !== null}
                      onClick={() => props.onRequestRollback(null)}
                      className="mc-chest-btn px-2.5 py-1 text-[11px] font-extrabold"
                    >
                      取消
                    </button>
                  </div>
                </div>
              )}
            </>
          )}
        </div>

        {inspectedSnap && (
          <div className="flex items-center gap-2 border-t-2 border-[#555555] pt-2.5 shadow-[inset_0_2px_0_0_#ffffff]">
            <button
              type="button"
              disabled={props.busyKey !== null || props.isRunning}
              onClick={() => props.onRequestRollback(inspectedSnap)}
              title={props.isRunning ? "请先关闭游戏" : "恢复此备份"}
              className="mc-chest-btn mc-chest-btn-primary flex flex-1 items-center justify-center gap-1.5 py-2 text-xs font-black"
            >
              <RotateCcw className="h-3.5 w-3.5" />
              <span>{props.isRunning ? "游戏运行中" : "恢复备份"}</span>
            </button>
            <button
              type="button"
              disabled={props.busyKey !== null}
              onClick={() => props.onDeleteSnapshot(inspectedSnap)}
              title="删除"
              className="mc-chest-btn mc-chest-btn-danger flex items-center justify-center px-2.5 py-2"
            >
              <McSpriteIcon name="lava_bucket" size={15} />
            </button>
          </div>
        )}
      </aside>
    </div>
  );
}
