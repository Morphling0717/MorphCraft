import { RotateCcw, Save } from "lucide-react";

import type { InstanceComponentDto_Serialize } from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

interface ComponentPatchEditorProps {
  component: InstanceComponentDto_Serialize;
  patchDraft: string;
  busy: boolean;
  onChangeDraft: (next: string) => void;
  onSavePatch: (uid: string, jsonOrNull: string | null) => void;
}

export function ComponentGeekPatchPane({
  component,
  patchDraft,
  busy,
  onChangeDraft,
  onSavePatch,
}: ComponentPatchEditorProps) {
  const missingBaseline =
    !component.defaultPatchJson && !component.hasCustomPatch;

  return (
    <div className="mt-2.5 space-y-2 border-t-2 border-[#8b8b8b] pt-2.5">
      {missingBaseline && (
        <div className="border-2 border-[#784f0d] bg-[#e6d5a7] px-3 py-1.5 text-[11px] font-bold text-[#4a2e04]">
          请先完成该版本的文件下载后再编辑配置。
        </div>
      )}
      <textarea
        value={patchDraft}
        onChange={(e) => onChangeDraft(e.target.value)}
        rows={8}
        className="mc-chest-scrollbar w-full border-2 border-black bg-black p-2.5 font-mono text-[11px] text-[#e5e5e5] focus:outline-none"
      />
      <div className="flex justify-end gap-2">
        {component.hasCustomPatch && (
          <button
            type="button"
            disabled={busy}
            onClick={() => onSavePatch(component.componentUid, null)}
            className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1 px-3 py-1 text-xs font-black"
          >
            <RotateCcw className="h-3.5 w-3.5" />
            <span>恢复默认</span>
          </button>
        )}
        <button
          type="button"
          disabled={busy || missingBaseline}
          onClick={() => onSavePatch(component.componentUid, patchDraft)}
          className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1 px-3 py-1 text-xs font-black"
        >
          <Save className="h-3.5 w-3.5" />
          <span>保存</span>
        </button>
      </div>
    </div>
  );
}

const PRESET_LWJGL_VERSIONS = ["3.3.3", "3.3.2", "3.3.1", "3.2.2"] as const;

interface LwjglSwitcherProps {
  lwjglDraft: string;
  busy: boolean;
  onChangeDraft: (ver: string) => void;
  onSwitchLwjgl: (targetVer: string | null) => void;
}

export function ComponentLwjglSwitcher({
  lwjglDraft,
  busy,
  onChangeDraft,
  onSwitchLwjgl,
}: LwjglSwitcherProps) {
  return (
    <section className="mc-chest-well space-y-2.5 p-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs font-black text-[#1a1a1a]">
          <McSpriteIcon name="comparator" size={16} />
          <span>LWJGL 版本</span>
        </div>
        <button
          type="button"
          disabled={busy}
          onClick={() => onSwitchLwjgl(null)}
          className="mc-chest-btn mc-chest-btn-amber inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-black"
        >
          <RotateCcw className="h-3 w-3" />
          <span>恢复默认</span>
        </button>
      </div>
      <div className="flex flex-wrap items-center gap-1.5">
        {PRESET_LWJGL_VERSIONS.map((ver) => (
          <button
            key={ver}
            type="button"
            disabled={busy}
            onClick={() => {
              onChangeDraft(ver);
              onSwitchLwjgl(ver);
            }}
            className={`mc-chest-chip px-2.5 py-1 font-mono text-xs font-extrabold ${
              lwjglDraft === ver ? "is-active" : ""
            }`}
          >
            {ver}
          </button>
        ))}
        <input
          type="text"
          value={lwjglDraft}
          onChange={(e) => onChangeDraft(e.target.value)}
          placeholder="版本号"
          className="mc-chest-input w-28 px-2.5 py-1 font-mono text-xs font-bold outline-none"
        />
        <button
          type="button"
          disabled={busy || !lwjglDraft.trim()}
          onClick={() => onSwitchLwjgl(lwjglDraft.trim())}
          className="mc-chest-btn mc-chest-btn-primary px-3 py-1 text-xs font-black"
        >
          应用
        </button>
      </div>
    </section>
  );
}
