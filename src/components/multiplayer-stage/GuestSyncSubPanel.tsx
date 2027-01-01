import type { UseQueryResult } from "@tanstack/react-query";

import type {
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  P2pSyncPreviewDto_Serialize,
} from "../../bindings";
import { normalizeCommandError } from "../../stores/uiStore";
import { formatLoaderLabel } from "../../utils/formatLabels";
import { formatBytes } from "../../utils/formatters";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

interface GuestSyncSubPanelProps {
  roomState: P2pRoomStateDto_Serialize;
  instances: InstanceDto_Serialize[];
  syncPreviewQuery: UseQueryResult<P2pSyncPreviewDto_Serialize>;
  syncTargetMode: "new" | "existing";
  onChangeSyncTargetMode: (mode: "new" | "existing") => void;
  syncExistingInstanceId: string;
  onChangeSyncExistingInstanceId: (id: string) => void;
  trustUnverifiedJars: boolean;
  onChangeTrustUnverifiedJars: (v: boolean) => void;
  syncingEnvironment: boolean;
  onSyncAndMaybeLaunch: (alsoLaunch: boolean) => void;
  guestLaunchInstanceId: string;
  onChangeGuestLaunchInstanceId: (id: string) => void;
  launchingGame: boolean;
  onLaunchIntoRoom: (instanceId: string) => void;
}

export function GuestSyncSubPanel({
  roomState,
  instances,
  syncPreviewQuery,
  syncTargetMode,
  onChangeSyncTargetMode,
  syncExistingInstanceId,
  onChangeSyncExistingInstanceId,
  trustUnverifiedJars,
  onChangeTrustUnverifiedJars,
  syncingEnvironment,
  onSyncAndMaybeLaunch,
  guestLaunchInstanceId,
  onChangeGuestLaunchInstanceId,
  launchingGame,
  onLaunchIntoRoom,
}: GuestSyncSubPanelProps) {
  if (!roomState.peerSupportsSync) {
    return (
      <div className="mc-mp-inset-box space-y-2.5 p-3.5">
        <div className="mc-mp-shadow text-xs font-black text-white">
          启动游戏进服
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <select
            value={guestLaunchInstanceId}
            onChange={(e) => onChangeGuestLaunchInstanceId(e.target.value)}
            className="mc-mp-input min-w-[220px] flex-1 px-2.5 py-1.5 text-xs font-bold"
          >
            {instances.length === 0 && (
              <option value="">请先在主界面新建版本</option>
            )}
            {instances.map((inst) => (
              <option key={inst.id} value={inst.id}>
                {inst.name} (MC {inst.mcVersion} ·{" "}
                {formatLoaderLabel(
                  inst.primaryLoader,
                  inst.primaryLoaderVersion,
                )}
                )
              </option>
            ))}
          </select>

          <button
            type="button"
            disabled={
              !guestLaunchInstanceId ||
              launchingGame ||
              !roomState.guestLocalPort
            }
            onClick={() => onLaunchIntoRoom(guestLaunchInstanceId)}
            className="mc-btn-launch inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
          >
            <McSpriteIcon name="grass_block" size={14} />
            <span>
              {launchingGame
                ? "正在启动..."
                : roomState.guestLocalPort
                  ? "启动并进服"
                  : "等待房主开放局域网"}
            </span>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="mc-mp-inset-box space-y-3 p-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="mc-mp-shadow text-xs font-black text-white">
            同步房主 Mod 与配置
          </div>
          {syncPreviewQuery.data && (
            <div className="mc-mp-shadow-sm mt-0.5 text-[11px] font-bold text-[#bdbdbd]">
              房主版本：{syncPreviewQuery.data.hostInstanceName}（MC{" "}
              {syncPreviewQuery.data.mcVersion} ·{" "}
              {formatLoaderLabel(
                syncPreviewQuery.data.primaryLoader,
                syncPreviewQuery.data.primaryLoaderVersion,
              )}
              ）
            </div>
          )}
        </div>

        <button
          type="button"
          onClick={() => void syncPreviewQuery.refetch()}
          className="mc-btn-3d px-2.5 py-1 text-[11px] font-extrabold"
        >
          刷新差异
        </button>
      </div>

      {syncPreviewQuery.isLoading && (
        <div className="mc-mp-shadow-sm py-2 text-xs font-bold text-[#aaaaaa]">
          正在检查房主 Mod 列表...
        </div>
      )}

      {syncPreviewQuery.isError && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-2 border-[#a83232] bg-[#2b0d0d] p-2.5 text-xs">
          <span className="mc-mp-shadow-sm font-bold text-[#ff8888]">
            获取房主 Mod 列表失败：
            {normalizeCommandError(syncPreviewQuery.error).message}
          </span>
          <button
            type="button"
            onClick={() => void syncPreviewQuery.refetch()}
            className="mc-btn-3d px-2.5 py-1 text-xs font-extrabold"
          >
            重试
          </button>
        </div>
      )}

      {syncPreviewQuery.data && (
        <>
          {syncPreviewQuery.data.alreadySynced &&
          syncPreviewQuery.data.matchedLocalInstanceId ? (
            <div className="flex flex-wrap items-center justify-between gap-3 border-2 border-[#3c8527] bg-[#0e220b] p-3">
              <span className="mc-mp-shadow-sm text-xs font-bold text-[#55ff55]">
                本地已有匹配版本「
                {syncPreviewQuery.data.matchedLocalInstanceName}」
              </span>
              <button
                type="button"
                disabled={launchingGame || !roomState.guestLocalPort}
                onClick={() =>
                  onLaunchIntoRoom(
                    syncPreviewQuery.data!.matchedLocalInstanceId!,
                  )
                }
                className="mc-btn-launch inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
              >
                <McSpriteIcon name="grass_block" size={14} />
                <span>
                  {launchingGame
                    ? "正在启动..."
                    : roomState.guestLocalPort
                      ? "启动并进服"
                      : "等待房主开放局域网"}
                </span>
              </button>
            </div>
          ) : (
            <div className="space-y-3">
              <div className="grid gap-2 sm:grid-cols-3">
                <div className="border-2 border-[#3d3d3d] bg-black/75 p-2.5">
                  <div className="text-[11px] font-bold text-[#aaaaaa]">
                    复用本地缓存
                  </div>
                  <div className="mc-mp-shadow-sm mt-0.5 text-xs font-black text-[#55ff55]">
                    {syncPreviewQuery.data.casReusableFiles} 项 (
                    {formatBytes(syncPreviewQuery.data.casReusableBytes)})
                  </div>
                </div>
                <div className="border-2 border-[#3d3d3d] bg-black/75 p-2.5">
                  <div className="text-[11px] font-bold text-[#aaaaaa]">
                    在线镜像下载
                  </div>
                  <div className="mc-mp-shadow-sm mt-0.5 text-xs font-black text-[#55ffff]">
                    {syncPreviewQuery.data.publicMirrorFiles} 项 (
                    {formatBytes(syncPreviewQuery.data.publicMirrorBytes)})
                  </div>
                </div>
                <div className="border-2 border-[#3d3d3d] bg-black/75 p-2.5">
                  <div className="text-[11px] font-bold text-[#aaaaaa]">
                    同步房主文件
                  </div>
                  <div className="mc-mp-shadow-sm mt-0.5 text-xs font-black text-white">
                    {syncPreviewQuery.data.p2pConfigFiles} 项 (
                    {formatBytes(syncPreviewQuery.data.p2pConfigBytes)})
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => onChangeSyncTargetMode("new")}
                  className={`mc-btn-3d px-3 py-1 text-xs font-extrabold ${
                    syncTargetMode === "new" ? "!bg-[#3c8527]" : ""
                  }`}
                >
                  新建联机版本（推荐）
                </button>
                {instances.length > 0 && (
                  <button
                    type="button"
                    onClick={() => onChangeSyncTargetMode("existing")}
                    className={`mc-btn-3d px-3 py-1 text-xs font-extrabold ${
                      syncTargetMode === "existing" ? "!bg-[#3c8527]" : ""
                    }`}
                  >
                    同步到已有版本（自动备份）
                  </button>
                )}
                {syncTargetMode === "existing" && instances.length > 0 && (
                  <select
                    value={syncExistingInstanceId}
                    onChange={(e) =>
                      onChangeSyncExistingInstanceId(e.target.value)
                    }
                    className="mc-mp-input px-2.5 py-1 text-xs font-bold"
                  >
                    {instances.map((inst) => (
                      <option key={inst.id} value={inst.id}>
                        {inst.name} (MC {inst.mcVersion})
                      </option>
                    ))}
                  </select>
                )}
              </div>

              {syncPreviewQuery.data.unverifiedCustomJars.length > 0 && (
                <div className="space-y-2 border-2 border-[#b87314] bg-[#241604] p-3">
                  <div className="mc-mp-shadow-sm text-xs font-black text-[#ffaa00]">
                    检测到 {syncPreviewQuery.data.unverifiedCustomJars.length}{" "}
                    个未在公网收录的自制 Mod
                  </div>
                  <div className="mc-mp-scrollbar max-h-24 space-y-1 overflow-y-auto border border-[#6e460d] bg-black/75 p-2 font-mono text-[11px]">
                    {syncPreviewQuery.data.unverifiedCustomJars.map((jar) => (
                      <div
                        key={jar.relativePath}
                        className="flex items-center justify-between gap-2 text-[#fde68a]"
                      >
                        <span className="truncate">{jar.fileName}</span>
                        <span className="shrink-0 text-[#aaaaaa]">
                          {formatBytes(jar.fileSize)}
                        </span>
                      </div>
                    ))}
                  </div>
                  <label className="mc-mp-shadow-sm flex cursor-pointer items-center gap-2 text-xs font-bold text-white">
                    <input
                      type="checkbox"
                      checked={trustUnverifiedJars}
                      onChange={(e) =>
                        onChangeTrustUnverifiedJars(e.target.checked)
                      }
                      className="h-3.5 w-3.5 accent-[#ffaa00]"
                    />
                    <span>我确认信任房主提供的以上自制 Mod</span>
                  </label>
                </div>
              )}

              <div>
                <button
                  type="button"
                  disabled={
                    syncingEnvironment ||
                    (syncPreviewQuery.data.unverifiedCustomJars.length > 0 &&
                      !trustUnverifiedJars)
                  }
                  onClick={() =>
                    onSyncAndMaybeLaunch(Boolean(roomState.guestLocalPort))
                  }
                  className="mc-btn-launch inline-flex items-center gap-1.5 px-4 py-1.5 text-xs font-black disabled:opacity-50"
                >
                  <McSpriteIcon name="hopper" size={14} />
                  <span>
                    {syncingEnvironment
                      ? "正在同步..."
                      : roomState.guestLocalPort
                        ? "同步并进服"
                        : "同步 Mod 与配置"}
                  </span>
                </button>
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}
