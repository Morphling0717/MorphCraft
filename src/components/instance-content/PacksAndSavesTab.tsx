import { FolderOpen, Image as ImageIcon, Map as MapIcon, Sparkles, Trash2 } from "lucide-react";

import type {
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
  WorldSaveSummaryDto,
} from "../../bindings";
import { formatBytes, formatDateTime } from "../../utils/formatters";

interface Props {
  resourcePackItems: InstanceContentItemDto_Serialize[];
  shaderPackItems: InstanceContentItemDto_Serialize[];
  saves: WorldSaveSummaryDto[] | undefined;
  pendingByPath: Map<string, PendingMutationDto[]>;
  busyKey: string | null;
  onOpenFolder: (subfolder: string | null) => void;
  onToggleItem: (item: InstanceContentItemDto_Serialize) => void;
  onDeleteItem: (item: InstanceContentItemDto_Serialize) => void;
  onCancelPendingMutation: (mutationId: number) => void;
}

export function PacksAndSavesTab({
  resourcePackItems,
  shaderPackItems,
  saves,
  pendingByPath,
  busyKey,
  onOpenFolder,
  onToggleItem,
  onDeleteItem,
  onCancelPendingMutation,
}: Props) {
  return (
    <div className="space-y-5">
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        {(
          [
            ["资源包", "resourcepacks", resourcePackItems, ImageIcon],
            ["光影", "shaderpacks", shaderPackItems, Sparkles],
          ] as const
        ).map(([title, subfolder, list, Icon]) => (
          <div key={title} className="rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
            <div className="flex items-center justify-between gap-2 text-xs font-semibold text-slate-200">
              <span className="flex items-center gap-1.5">
                <Icon className="h-4 w-4 text-emerald-400" />
                {title}
              </span>
              <div className="flex items-center gap-2">
                <span className="font-mono text-slate-500">{list.length} 项</span>
                <button
                  type="button"
                  onClick={() => onOpenFolder(subfolder)}
                  className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2 py-0.5 text-[11px] font-normal text-slate-300 hover:border-amber-500/40 hover:text-amber-200"
                >
                  <FolderOpen className="h-3 w-3" />
                  打开文件夹
                </button>
              </div>
            </div>
            {list.length === 0 ? (
              <p className="mt-4 text-center text-xs text-slate-500">
                暂无内容，可将 .zip 文件拖入窗口安装
              </p>
            ) : (
              <div className="mt-3 max-h-48 space-y-2 overflow-y-auto">
                {list.map((it) => {
                  const rowPending = pendingByPath.get(it.relativePath) ?? [];
                  const pendingRemove = rowPending.find((pm) => pm.mutation.kind === "removeFile");
                  const pendingToggle = rowPending.find((pm) => pm.mutation.kind === "setEnabled");
                  const effectiveEnabled =
                    pendingToggle && pendingToggle.mutation.kind === "setEnabled"
                      ? pendingToggle.mutation.enabled
                      : it.enabled;
                  const rowBusy =
                    busyKey === `toggle:${it.relativePath}` ||
                    busyKey === `del:${it.relativePath}` ||
                    rowPending.some((pm) => busyKey === `cancel-pm:${pm.id}`);
                  return (
                    <div
                      key={it.relativePath}
                      className="flex items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/70 px-3 py-2 text-xs"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate font-medium text-slate-100">
                            {it.displayName}
                          </span>
                          {pendingRemove && (
                            <button
                              type="button"
                              disabled={rowBusy}
                              onClick={() => onCancelPendingMutation(pendingRemove.id)}
                              className="shrink-0 rounded bg-rose-500/20 px-1.5 py-0.5 text-[10px] text-rose-200 hover:bg-rose-500/30 disabled:opacity-40"
                              title="撤销"
                            >
                              待移除 ×
                            </button>
                          )}
                          {!pendingRemove &&
                            pendingToggle &&
                            pendingToggle.mutation.kind === "setEnabled" && (
                              <button
                                type="button"
                                disabled={rowBusy}
                                onClick={() => onCancelPendingMutation(pendingToggle.id)}
                                className="shrink-0 rounded bg-amber-500/20 px-1.5 py-0.5 text-[10px] text-amber-200 hover:bg-amber-500/30 disabled:opacity-40"
                                title="撤销"
                              >
                                {pendingToggle.mutation.enabled ? "待启用 ×" : "待禁用 ×"}
                              </button>
                            )}
                        </div>
                        <div className="truncate font-mono text-[10px] text-slate-500">
                          {it.fileName} · {formatBytes(it.fileSize)}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={rowBusy || Boolean(pendingRemove)}
                        onClick={() => onToggleItem(it)}
                        className={`rounded-lg px-2 py-0.5 text-[11px] font-medium disabled:opacity-40 ${
                          effectiveEnabled
                            ? "bg-emerald-500/20 text-emerald-300"
                            : "bg-slate-800 text-slate-400"
                        }`}
                      >
                        {pendingToggle
                          ? effectiveEnabled
                            ? "待启用"
                            : "待禁用"
                          : it.enabled
                            ? "已启用"
                            : "已禁用"}
                      </button>
                      <button
                        type="button"
                        disabled={rowBusy}
                        onClick={() => onDeleteItem(it)}
                        aria-label={`删除 ${it.displayName}`}
                        className="rounded-lg p-1 text-slate-500 hover:bg-rose-500/15 hover:text-rose-400 disabled:opacity-40"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ))}
      </div>

      <div className="rounded-2xl border border-slate-800 bg-slate-950/60 p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-slate-200">
            <MapIcon className="h-4 w-4 text-cyan-400" />
            存档
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => onOpenFolder("saves")}
              className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200 hover:border-amber-500/40 hover:text-amber-200"
            >
              <FolderOpen className="h-3.5 w-3.5" />
              打开文件夹
            </button>
          </div>
        </div>

        {!saves || saves.length === 0 ? (
          <p className="mt-4 py-4 text-center text-xs text-slate-500">
            暂无存档，可将存档文件夹或压缩包直接拖入窗口导入。
          </p>
        ) : (
          <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-2">
            {saves.map((save) => (
              <div
                key={save.folderName}
                className="flex items-center justify-between gap-2 rounded-xl border border-slate-800 bg-slate-900/70 px-3.5 py-2.5 text-xs"
              >
                <div className="min-w-0">
                  <div className="flex items-center gap-1.5 font-semibold text-slate-100">
                    <span className="truncate">{save.folderName}</span>
                  </div>
                  <div className="mt-0.5 font-mono text-[10px] text-slate-500">
                    {formatBytes(save.sizeBytes)} · {formatDateTime(save.modifiedAtMs)}
                  </div>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
