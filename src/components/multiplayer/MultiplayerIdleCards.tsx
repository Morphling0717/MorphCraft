import { ClipboardPaste, Globe, Loader2, Plus, Users, Wifi } from "lucide-react";

import type { InstanceDto_Serialize } from "../../bindings";
import { formatLoaderLabel } from "../../utils/formatLabels";

interface Props {
  instances: InstanceDto_Serialize[];
  hostInstanceId: string;
  onChangeHostInstanceId: (id: string) => void;
  shareEnvironment: boolean;
  onChangeShareEnvironment: (v: boolean) => void;
  joinCodeInput: string;
  onChangeJoinCodeInput: (v: string) => void;
  onPasteCode: () => void;
  creatingRoom: boolean;
  joiningRoom: boolean;
  onCreateRoom: () => void;
  onJoinRoom: () => void;
}

export function MultiplayerIdleCards({
  instances,
  hostInstanceId,
  onChangeHostInstanceId,
  shareEnvironment,
  onChangeShareEnvironment,
  joinCodeInput,
  onChangeJoinCodeInput,
  onPasteCode,
  creatingRoom,
  joiningRoom,
  onCreateRoom,
  onJoinRoom,
}: Props) {
  return (
    <div className="grid gap-5 md:grid-cols-2">
      <section className="flex flex-col justify-between rounded-3xl border border-slate-800 bg-slate-900/80 p-6 shadow-xl">
        <div className="space-y-4">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-2xl bg-emerald-500/15 text-emerald-400">
              <Plus className="h-5 w-5" />
            </div>
            <div>
              <h3 className="text-base font-bold text-slate-100">创建房间</h3>
              <p className="text-xs text-slate-400">作为房主生成房间口令发给好友</p>
            </div>
          </div>

          <div className="space-y-2">
            <label className="block text-xs font-medium text-slate-300">游玩版本</label>
            <select
              value={hostInstanceId}
              onChange={(e) => onChangeHostInstanceId(e.target.value)}
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2.5 text-sm text-slate-100 focus:border-emerald-500 focus:outline-none"
            >
              {instances.map((inst) => (
                <option key={inst.id} value={inst.id}>
                  {inst.name} (MC {inst.mcVersion} ·{" "}
                  {formatLoaderLabel(inst.primaryLoader, inst.primaryLoaderVersion)})
                  {inst.isRunning ? " [运行中]" : ""}
                </option>
              ))}
              <option value="">仅转发本地端口（不绑定版本）</option>
            </select>
          </div>

          {hostInstanceId && (
            <label className="flex cursor-pointer items-center gap-2.5 rounded-xl border border-slate-800 bg-slate-950/60 px-3.5 py-2.5 text-xs text-slate-200">
              <input
                type="checkbox"
                checked={shareEnvironment}
                onChange={(e) => onChangeShareEnvironment(e.target.checked)}
                className="h-4 w-4 rounded accent-emerald-500"
              />
              <span>允许好友同步 Mod 与配置</span>
            </label>
          )}
        </div>

        <button
          type="button"
          disabled={creatingRoom || joiningRoom}
          onClick={onCreateRoom}
          className="mt-6 flex w-full items-center justify-center gap-2 rounded-2xl bg-emerald-500 px-5 py-3 text-sm font-bold text-slate-950 shadow-lg shadow-emerald-950/40 transition hover:bg-emerald-400 disabled:opacity-50"
        >
          {creatingRoom ? (
            <Loader2 className="h-4 w-4 animate-spin" />
          ) : (
            <Wifi className="h-4 w-4" />
          )}
          {creatingRoom ? "正在创建房间..." : "创建房间"}
        </button>
      </section>

      <section className="flex flex-col justify-between rounded-3xl border border-slate-800 bg-slate-900/80 p-6 shadow-xl">
        <div className="space-y-4">
          <div className="flex items-center gap-3">
            <div className="flex h-10 w-10 items-center justify-center rounded-2xl bg-cyan-500/15 text-cyan-400">
              <Users className="h-5 w-5" />
            </div>
            <div>
              <h3 className="text-base font-bold text-slate-100">加入房间</h3>
              <p className="text-xs text-slate-400">输入好友分享的房间口令即可进服</p>
            </div>
          </div>

          <div className="space-y-2">
            <div className="flex items-center justify-between">
              <label className="text-xs font-medium text-slate-300">房间口令</label>
              <button
                type="button"
                onClick={onPasteCode}
                className="inline-flex items-center gap-1 text-xs text-cyan-400 hover:text-cyan-300"
              >
                <ClipboardPaste className="h-3.5 w-3.5" /> 粘贴
              </button>
            </div>
            <input
              type="text"
              value={joinCodeInput}
              onChange={(e) => onChangeJoinCodeInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && joinCodeInput.trim()) {
                  onJoinRoom();
                }
              }}
              placeholder="例如 U/XXXX-XXXX-XXXX-XXXX（可直接粘贴聊天记录）"
              className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3.5 py-2.5 font-mono text-sm text-slate-100 placeholder:font-sans placeholder:text-slate-500 focus:border-cyan-500 focus:outline-none"
            />
            {joinCodeInput.trim().length > 0 && !/u\//i.test(joinCodeInput) && (
              <p className="text-[11px] text-amber-300">
                房间口令应以 <code className="font-mono">U/</code> 开头，共 21 位。
              </p>
            )}
          </div>
        </div>

        <button
          type="button"
          disabled={!joinCodeInput.trim() || joiningRoom || creatingRoom}
          onClick={onJoinRoom}
          className="mt-6 flex w-full items-center justify-center gap-2 rounded-2xl bg-cyan-500 px-5 py-3 text-sm font-bold text-slate-950 shadow-lg shadow-cyan-950/40 transition hover:bg-cyan-400 disabled:opacity-50"
        >
          {joiningRoom ? (
            <Loader2 className="h-4 w-4 animate-spin" />
          ) : (
            <Globe className="h-4 w-4" />
          )}
          {joiningRoom ? "正在加入房间..." : "加入房间"}
        </button>
      </section>
    </div>
  );
}
