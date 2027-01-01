import type { CreatedShortcutDto } from "../../bindings";
import {
  type McIconName,
  McSpriteIcon,
} from "../mc-icons/McSpriteIcon";

const FOLDER_SHORTCUTS: Array<{
  label: string;
  subfolder: string | null;
  icon: McIconName;
}> = [
  { label: "游戏目录", subfolder: null, icon: "grass_block" },
  { label: "Mod", subfolder: "mods", icon: "chest" },
  { label: "存档", subfolder: "saves", icon: "filled_map" },
  { label: "资源包", subfolder: "resourcepacks", icon: "painting" },
  { label: "光影", subfolder: "shaderpacks", icon: "ender_eye" },
  { label: "日志", subfolder: "logs", icon: "writable_book" },
  { label: "崩溃报告", subfolder: "crash-reports", icon: "barrier" },
];

interface InstanceFoldersAndShortcutPaneProps {
  shortcutServer: string;
  onChangeShortcutServer: (v: string) => void;
  shortcutWorld: string;
  onChangeShortcutWorld: (v: string) => void;
  creatingShortcut: boolean;
  createdShortcut: CreatedShortcutDto | null;
  onCreateShortcut: () => void;
  onOpenFolder: (subfolder: string | null) => void;
}

export function InstanceFoldersAndShortcutPane({
  shortcutServer,
  onChangeShortcutServer,
  shortcutWorld,
  onChangeShortcutWorld,
  creatingShortcut,
  createdShortcut,
  onCreateShortcut,
  onOpenFolder,
}: InstanceFoldersAndShortcutPaneProps) {
  return (
    <div className="mx-auto max-w-3xl space-y-4">
      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex items-center gap-2 text-xs font-bold">
          <McSpriteIcon name="chest" size={17} />
          <span className="mc-opt-shadow">打开文件夹</span>
        </div>

        <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
          {FOLDER_SHORTCUTS.map((item) => (
            <button
              key={item.label}
              type="button"
              onClick={() => onOpenFolder(item.subfolder)}
              className="mc-opt-toggle-btn flex h-9 items-center justify-center gap-1.5 px-3 text-xs font-bold"
            >
              <McSpriteIcon name={item.icon} size={15} />
              <span className="mc-opt-shadow-sm">{item.label}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="mc-opt-slot-box space-y-3 p-3.5">
        <div className="flex items-center gap-2 text-xs font-bold">
          <McSpriteIcon name="compass_16" size={17} />
          <span className="mc-opt-shadow">桌面快捷方式</span>
        </div>

        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <input
            type="text"
            value={shortcutServer}
            onChange={(e) => onChangeShortcutServer(e.target.value)}
            placeholder="直连服务器地址（可选）"
            className="mc-opt-input h-9 px-3 font-mono text-xs"
          />
          <input
            type="text"
            value={shortcutWorld}
            onChange={(e) => onChangeShortcutWorld(e.target.value)}
            placeholder="直进存档名称（可选，1.20+）"
            className="mc-opt-input h-9 px-3 font-mono text-xs"
          />
        </div>

        <div className="flex justify-end">
          <button
            type="button"
            disabled={creatingShortcut}
            onClick={onCreateShortcut}
            className="mc-opt-toggle-btn h-9 px-4 text-xs font-bold"
          >
            <span className="mc-opt-shadow-sm">
              {creatingShortcut ? "正在创建..." : "创建快捷方式"}
            </span>
          </button>
        </div>

        {createdShortcut && (
          <div className="border-2 border-black bg-[#1b3a17] px-3 py-2 font-mono text-[11px] text-[#9dff8f]">
            已创建：{createdShortcut.shortcutPath}
          </div>
        )}
      </div>
    </div>
  );
}
