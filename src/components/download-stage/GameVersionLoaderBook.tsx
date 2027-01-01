import type { UseQueryResult } from "@tanstack/react-query";
import { Loader2 } from "lucide-react";

import { commands, type LoaderKind } from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

type LoaderVersionItem = Awaited<
  ReturnType<typeof commands.fetchLoaderVersions>
>[number];

const PRIMARY_LOADERS: ReadonlyArray<{ id: LoaderKind; label: string }> = [
  { id: "vanilla", label: "原版" },
  { id: "fabric", label: "Fabric" },
  { id: "neoForge", label: "NeoForge" },
  { id: "forge", label: "Forge" },
  { id: "quilt", label: "Quilt" },
];

export function isForge1201TooNewForOptiFine(version: string): boolean {
  const parts = version.split(".").map((n) => Number.parseInt(n, 10));
  const major = parts[0] ?? 0;
  const minor = parts[1] ?? 0;
  return major > 47 || (major === 47 && minor >= 3);
}

interface GameVersionLoaderBookProps {
  selectedVersion: string;
  instanceName: string;
  autoInstanceName: string;
  onChangeInstanceName: (name: string) => void;
  primaryLoader: LoaderKind;
  onSelectPrimaryLoader: (loader: LoaderKind) => void;
  primaryVersion: string;
  onSelectPrimaryVersion: (ver: string) => void;
  primaryLoaderQuery: UseQueryResult<LoaderVersionItem[]>;
  autoMatchedForgeHint: string | null;
  canAttachAddons: boolean;
  showLiteLoaderOption: boolean;
  enableOptiFine: boolean;
  onToggleOptiFine: (enabled: boolean) => void;
  optiFineVersion: string;
  onSelectOptiFineVersion: (ver: string) => void;
  optiFineQuery: UseQueryResult<LoaderVersionItem[]>;
  enableLiteLoader: boolean;
  onToggleLiteLoader: (enabled: boolean) => void;
  liteLoaderVersion: string;
  onSelectLiteLoaderVersion: (ver: string) => void;
  liteLoaderQuery: UseQueryResult<LoaderVersionItem[]>;
  canSubmit: boolean;
  creating: boolean;
  onCreate: () => void;
}

export function GameVersionLoaderBook({
  selectedVersion,
  instanceName,
  autoInstanceName,
  onChangeInstanceName,
  primaryLoader,
  onSelectPrimaryLoader,
  primaryVersion,
  onSelectPrimaryVersion,
  primaryLoaderQuery,
  autoMatchedForgeHint,
  canAttachAddons,
  showLiteLoaderOption,
  enableOptiFine,
  onToggleOptiFine,
  optiFineVersion,
  onSelectOptiFineVersion,
  optiFineQuery,
  enableLiteLoader,
  onToggleLiteLoader,
  liteLoaderVersion,
  onSelectLiteLoaderVersion,
  liteLoaderQuery,
  canSubmit,
  creating,
  onCreate,
}: GameVersionLoaderBookProps) {
  return (
    <aside className="flex w-[290px] shrink-0 flex-col lg:w-[332px]">
      <div className="mc-open-book flex min-h-0 flex-1 flex-col">
        <div
          key={selectedVersion || "empty"}
          className="mc-open-book-page flex min-h-0 flex-1 flex-col justify-between gap-2.5 p-3"
        >
          {!selectedVersion ? (
            <div className="flex flex-1 items-center justify-center text-xs font-extrabold text-[#5a3f28]">
              请在左侧选择一个游戏版本
            </div>
          ) : (
            <>
              <div className="mc-book-scrollbar flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto pr-1">
                <div className="flex items-center gap-2 border-b border-[#cbb68c] pb-2">
                  <McSpriteIcon name="crafting_table" size={26} />
                  <div className="font-mono text-sm font-black text-[#26170c]">
                    Minecraft {selectedVersion}
                  </div>
                </div>

                <div>
                  <label className="mb-1 block text-[11px] font-extrabold text-[#26170c]">
                    版本名称
                  </label>
                  <input
                    type="text"
                    value={instanceName}
                    onChange={(e) => onChangeInstanceName(e.target.value)}
                    placeholder={autoInstanceName}
                    className="mc-book-field w-full px-2.5 py-1.5 text-xs font-bold"
                  />
                </div>

                <div>
                  <div className="mb-1.5 text-[11px] font-extrabold text-[#26170c]">
                    加载器
                  </div>
                  <div className="grid grid-cols-3 gap-1">
                    {PRIMARY_LOADERS.map((l) => (
                      <button
                        key={l.id}
                        type="button"
                        onClick={() => onSelectPrimaryLoader(l.id)}
                        className={`mc-chest-btn py-1 text-[11px] font-extrabold ${
                          primaryLoader === l.id ? "mc-chest-btn-primary" : ""
                        }`}
                      >
                        {l.label}
                      </button>
                    ))}
                  </div>

                  {primaryLoader !== "vanilla" && (
                    <div className="mt-2">
                      {primaryLoaderQuery.isLoading ? (
                        <div className="mc-book-well flex items-center gap-1.5 px-2.5 py-1.5 text-[11px] font-bold">
                          <Loader2 className="h-3 w-3 animate-spin" />
                          <span>加载版本中...</span>
                        </div>
                      ) : primaryLoaderQuery.data &&
                        primaryLoaderQuery.data.length === 0 ? (
                        <div className="mc-book-well px-2.5 py-1.5 text-[11px] font-bold text-[#7c3f06]">
                          当前 MC 版本暂无该加载器
                        </div>
                      ) : (
                        <select
                          aria-label="加载器版本"
                          value={primaryVersion}
                          onChange={(e) =>
                            onSelectPrimaryVersion(e.target.value)
                          }
                          className="mc-book-field w-full cursor-pointer px-2 py-1.5 font-mono text-[11px] font-bold"
                        >
                          {primaryLoaderQuery.data?.map((v) => (
                            <option key={v.version} value={v.version}>
                              {v.version}
                              {v.recommended ? " ★ 推荐" : ""}
                            </option>
                          ))}
                        </select>
                      )}
                      {autoMatchedForgeHint && (
                        <p className="mt-1 text-[10px] font-bold text-[#2a641c]">
                          {autoMatchedForgeHint}
                        </p>
                      )}
                      {selectedVersion === "1.20.1" &&
                        primaryLoader === "forge" &&
                        enableOptiFine &&
                        primaryVersion &&
                        isForge1201TooNewForOptiFine(primaryVersion) && (
                          <p className="mt-1 text-[10px] font-bold text-[#8f1d1d]">
                            Forge {primaryVersion} 与 OptiFine 不兼容，请选 47.2.x
                          </p>
                        )}
                    </div>
                  )}
                </div>

                <div className="space-y-1.5 border-t border-[#cbb68c] pt-2">
                  <div className="text-[11px] font-extrabold text-[#26170c]">
                    附加组件
                  </div>
                  {canAttachAddons ? (
                    <>
                      <div className="mc-book-well space-y-1.5 p-2">
                        <label className="flex cursor-pointer items-center gap-1.5 text-xs font-extrabold">
                          <input
                            type="checkbox"
                            checked={enableOptiFine}
                            onChange={(e) => onToggleOptiFine(e.target.checked)}
                            className="h-3.5 w-3.5 accent-[#3c8527]"
                          />
                          <span>OptiFine</span>
                        </label>
                        {enableOptiFine &&
                          (optiFineQuery.isLoading ? (
                            <div className="flex items-center gap-1.5 text-[11px] font-bold text-[#5a3f28]">
                              <Loader2 className="h-3 w-3 animate-spin" />
                              <span>加载 OptiFine 版本中...</span>
                            </div>
                          ) : optiFineQuery.isError ? (
                            <div className="flex items-center justify-between gap-2 text-[11px] font-bold text-[#8f1d1d]">
                              <span>获取 OptiFine 列表失败</span>
                              <button
                                type="button"
                                onClick={() => void optiFineQuery.refetch()}
                                className="mc-chest-btn px-2 py-0.5 text-[10px]"
                              >
                                重试
                              </button>
                            </div>
                          ) : optiFineQuery.data &&
                            optiFineQuery.data.length > 0 ? (
                            <select
                              aria-label="OptiFine 版本"
                              value={optiFineVersion}
                              onChange={(e) =>
                                onSelectOptiFineVersion(e.target.value)
                              }
                              className="mc-book-field w-full px-2 py-1 font-mono text-[11px] font-bold"
                            >
                              {optiFineQuery.data.map((v) => (
                                <option key={v.version} value={v.version}>
                                  {v.version}
                                </option>
                              ))}
                            </select>
                          ) : (
                            <div className="text-[11px] font-bold text-[#7c3f06]">
                              当前 MC 版本暂无 OptiFine
                            </div>
                          ))}
                      </div>

                      {showLiteLoaderOption && (
                        <div className="mc-book-well space-y-1.5 p-2">
                          <label className="flex cursor-pointer items-center gap-1.5 text-xs font-extrabold">
                            <input
                              type="checkbox"
                              checked={enableLiteLoader}
                              onChange={(e) =>
                                onToggleLiteLoader(e.target.checked)
                              }
                              className="h-3.5 w-3.5 accent-[#3c8527]"
                            />
                            <span>LiteLoader</span>
                          </label>
                          {enableLiteLoader && (
                            <select
                              aria-label="LiteLoader 版本"
                              value={liteLoaderVersion}
                              onChange={(e) =>
                                onSelectLiteLoaderVersion(e.target.value)
                              }
                              className="mc-book-field w-full px-2 py-1 font-mono text-[11px] font-bold"
                            >
                              {liteLoaderQuery.data?.map((v) => (
                                <option key={v.version} value={v.version}>
                                  {v.version}
                                </option>
                              ))}
                            </select>
                          )}
                        </div>
                      )}
                    </>
                  ) : (
                    <div className="mc-book-well p-2 text-[10px] font-bold text-[#6e543c]">
                      当前加载器不支持 OptiFine，安装后可在「Mod」页下载 钠 + Iris。
                    </div>
                  )}
                </div>
              </div>

              <button
                type="button"
                disabled={!canSubmit}
                onClick={onCreate}
                className="mc-chest-btn mc-chest-btn-primary flex w-full items-center justify-center gap-1.5 py-2 text-xs font-black"
              >
                {creating && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                <span>{creating ? "正在创建..." : "开始安装"}</span>
              </button>
            </>
          )}
        </div>
      </div>
    </aside>
  );
}
