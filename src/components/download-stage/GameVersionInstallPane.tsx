import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, X } from "lucide-react";

import {
  commands,
  type LoaderKind,
  type VersionCategory,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import {
  GameVersionLoaderBook,
  isForge1201TooNewForOptiFine,
} from "./GameVersionLoaderBook";

interface GameVersionInstallPaneProps {
  onCreatedInstance: (newInstanceId: string) => void;
}

const VERSION_TABS: ReadonlyArray<{
  key: "popular" | VersionCategory;
  label: string;
}> = [
  { key: "popular", label: "常用" },
  { key: "release", label: "正式版" },
  { key: "snapshot", label: "快照版" },
  { key: "aprilFools", label: "愚人节" },
  { key: "oldBeta", label: "远古 Beta" },
  { key: "oldAlpha", label: "远古 Alpha" },
];

function supportsLiteLoader(mcVersion: string): boolean {
  return [
    "1.7.10",
    "1.8",
    "1.8.9",
    "1.9.4",
    "1.10.2",
    "1.11.2",
    "1.12",
    "1.12.2",
  ].includes(mcVersion);
}

function buildAutoInstanceName(
  mcVersion: string,
  primary: LoaderKind,
  withOptiFine: boolean,
  withLiteLoader: boolean,
): string {
  const parts = [`Minecraft ${mcVersion}`];
  if (primary === "fabric") parts.push("Fabric");
  else if (primary === "neoForge") parts.push("NeoForge");
  else if (primary === "forge") parts.push("Forge");
  else if (primary === "quilt") parts.push("Quilt");
  if (withOptiFine) parts.push("OptiFine");
  if (withLiteLoader) parts.push("LiteLoader");
  return parts.join(" ");
}

function formatCategoryLabel(cat: VersionCategory): string {
  switch (cat) {
    case "release":
      return "正式版";
    case "snapshot":
      return "快照版";
    case "aprilFools":
      return "愚人节";
    case "oldBeta":
      return "远古 Beta";
    case "oldAlpha":
      return "远古 Alpha";
  }
}

export function GameVersionInstallPane({
  onCreatedInstance,
}: GameVersionInstallPaneProps) {
  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);

  const [selectedVersion, setSelectedVersion] = useState<string>("");
  const [instanceName, setInstanceName] = useState<string>("");
  const [nameEditedManually, setNameEditedManually] = useState(false);
  const [categoryTab, setCategoryTab] = useState<"popular" | VersionCategory>(
    "popular",
  );
  const [search, setSearch] = useState("");

  const [primaryLoader, setPrimaryLoader] = useState<LoaderKind>("vanilla");
  const [primaryVersion, setPrimaryVersion] = useState<string>("");
  const [enableOptiFine, setEnableOptiFine] = useState(false);
  const [optiFineVersion, setOptiFineVersion] = useState<string>("");
  const [enableLiteLoader, setEnableLiteLoader] = useState(false);
  const [liteLoaderVersion, setLiteLoaderVersion] = useState<string>("");
  const [creating, setCreating] = useState(false);
  const [autoMatchedForgeHint, setAutoMatchedForgeHint] = useState<
    string | null
  >(null);

  const catalogQuery = useQuery({
    queryKey: ["minecraft-version-catalog"],
    queryFn: () => commands.fetchMinecraftVersions(),
    staleTime: 5 * 60 * 1000,
  });

  useEffect(() => {
    if (selectedVersion || !catalogQuery.data) return;
    const first =
      catalogQuery.data.popular[0] ?? catalogQuery.data.versions[0];
    if (first) setSelectedVersion(first.id);
  }, [catalogQuery.data, selectedVersion]);

  useEffect(() => {
    if (!selectedVersion) return;
    const loadersToWarm: LoaderKind[] = [
      "fabric",
      "neoForge",
      "forge",
      "quilt",
      "optiFine",
    ];
    for (const loader of loadersToWarm) {
      void queryClient.prefetchQuery({
        queryKey: ["loader-versions", selectedVersion, loader],
        queryFn: () => commands.fetchLoaderVersions(selectedVersion, loader),
        staleTime: 3 * 60 * 1000,
      });
    }
  }, [queryClient, selectedVersion]);

  const primaryLoaderQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, primaryLoader],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, primaryLoader),
    enabled: Boolean(selectedVersion) && primaryLoader !== "vanilla",
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  const canAttachAddons =
    primaryLoader === "vanilla" || primaryLoader === "forge";
  const showLiteLoaderOption =
    canAttachAddons && supportsLiteLoader(selectedVersion);

  const optiFineQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, "optiFine"],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, "optiFine"),
    enabled: Boolean(selectedVersion) && canAttachAddons && enableOptiFine,
    staleTime: 3 * 60 * 1000,
    retry: 1,
  });

  const liteLoaderQuery = useQuery({
    queryKey: ["loader-versions", selectedVersion, "liteLoader"],
    queryFn: () => commands.fetchLoaderVersions(selectedVersion, "liteLoader"),
    enabled:
      Boolean(selectedVersion) && showLiteLoaderOption && enableLiteLoader,
    staleTime: 5 * 60 * 1000,
  });

  useEffect(() => {
    if (primaryLoader === "vanilla") {
      setPrimaryVersion("");
      setAutoMatchedForgeHint(null);
      return;
    }
    const list = primaryLoaderQuery.data;
    if (!list || list.length === 0) {
      setPrimaryVersion("");
      return;
    }
    if (
      selectedVersion === "1.20.1" &&
      primaryLoader === "forge" &&
      enableOptiFine
    ) {
      const compat = list.find((v) => !isForge1201TooNewForOptiFine(v.version));
      if (compat) {
        setPrimaryVersion(compat.version);
        setAutoMatchedForgeHint(`已自动匹配兼容 OptiFine 的 Forge ${compat.version}`);
        return;
      }
    }
    setAutoMatchedForgeHint(null);
    const rec = list.find((v) => v.recommended) ?? list[0];
    if (rec) setPrimaryVersion(rec.version);
  }, [enableOptiFine, primaryLoader, primaryLoaderQuery.data, selectedVersion]);

  useEffect(() => {
    if (!enableOptiFine || !canAttachAddons) {
      setOptiFineVersion("");
      return;
    }
    const list = optiFineQuery.data;
    const rec = list?.find((v) => v.recommended) ?? list?.[0];
    setOptiFineVersion(rec?.version ?? "");
  }, [canAttachAddons, enableOptiFine, optiFineQuery.data]);

  useEffect(() => {
    if (!enableLiteLoader || !showLiteLoaderOption) {
      setLiteLoaderVersion("");
      return;
    }
    setLiteLoaderVersion(liteLoaderQuery.data?.[0]?.version ?? "");
  }, [enableLiteLoader, liteLoaderQuery.data, showLiteLoaderOption]);

  useEffect(() => {
    if (!canAttachAddons) {
      setEnableOptiFine(false);
      setEnableLiteLoader(false);
    }
  }, [canAttachAddons]);

  useEffect(() => {
    if (!supportsLiteLoader(selectedVersion)) {
      setEnableLiteLoader(false);
    }
  }, [selectedVersion]);

  const autoInstanceName = useMemo(
    () =>
      selectedVersion
        ? buildAutoInstanceName(
            selectedVersion,
            primaryLoader,
            enableOptiFine && canAttachAddons,
            enableLiteLoader && showLiteLoaderOption,
          )
        : "Minecraft 1.20.1",
    [
      canAttachAddons,
      enableLiteLoader,
      enableOptiFine,
      primaryLoader,
      selectedVersion,
      showLiteLoaderOption,
    ],
  );

  useEffect(() => {
    if (!selectedVersion || nameEditedManually) return;
    setInstanceName(autoInstanceName);
  }, [autoInstanceName, nameEditedManually, selectedVersion]);

  const filteredVersions = useMemo(() => {
    const data = catalogQuery.data;
    if (!data) return [];
    const q = search.trim().toLowerCase();
    if (q) {
      return data.versions
        .filter((v) => v.id.toLowerCase().includes(q))
        .slice(0, 100);
    }
    if (categoryTab === "popular") return data.popular;
    return data.versions
      .filter((v) => v.category === categoryTab)
      .slice(0, 140);
  }, [catalogQuery.data, categoryTab, search]);

  const canSubmit =
    !creating &&
    Boolean(selectedVersion) &&
    (primaryLoader === "vanilla" || Boolean(primaryVersion)) &&
    (!enableOptiFine || !canAttachAddons || Boolean(optiFineVersion)) &&
    (!enableLiteLoader || !showLiteLoaderOption || Boolean(liteLoaderVersion));

  const handleCreate = async () => {
    if (!selectedVersion) return;
    const finalName = instanceName.trim() || autoInstanceName;
    setCreating(true);
    try {
      const created = await commands.createModdedInstance({
        name: finalName,
        mcVersion: selectedVersion,
        primaryLoader,
        primaryVersion:
          primaryLoader === "vanilla" ? null : primaryVersion || null,
        optifineVersion:
          enableOptiFine && canAttachAddons ? optiFineVersion || null : null,
        liteloaderVersion:
          enableLiteLoader && showLiteLoaderOption
            ? liteLoaderVersion || null
            : null,
      });
      onCreatedInstance(created.id);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setCreating(false);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 gap-3">
      {/* Left Column: Minecraft Version Parchment List */}
      <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
        <div className="mc-chest-input flex items-center gap-2 px-2.5 py-1.5">
          <McSpriteIcon name="spyglass" size={14} />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="搜索版本号（1.21.4 / 1.20.1 / 1.12.2 / 1.7.10）..."
            className="w-full bg-transparent text-xs font-bold text-white outline-none placeholder:text-[#9a9a9a]"
          />
          {search && (
            <button
              type="button"
              onClick={() => setSearch("")}
              className="text-[#a0a0a0] hover:text-white"
              aria-label="清空"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-1">
          {VERSION_TABS.map((t) => (
            <button
              key={t.key}
              type="button"
              onClick={() => {
                setCategoryTab(t.key);
                setSearch("");
              }}
              className={`mc-chest-chip px-2.5 py-0.5 text-[11px] font-extrabold ${
                categoryTab === t.key && !search ? "is-active" : ""
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>

        <div className="mc-enchant-well mc-chest-scrollbar flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto p-1.5">
          {catalogQuery.isLoading ? (
            <div className="flex flex-1 flex-col items-center justify-center p-8 text-xs text-[#e8dec8]">
              <Loader2 className="h-6 w-6 animate-spin" />
              <p className="mt-2 font-bold">正在获取版本列表...</p>
            </div>
          ) : catalogQuery.isError ? (
            <div className="flex flex-1 flex-col items-center justify-center p-6 text-center text-xs text-white">
              <p className="font-bold text-[#ffd2d2]">获取版本列表失败</p>
              <button
                type="button"
                onClick={() => void catalogQuery.refetch()}
                className="mc-chest-btn mt-3 px-4 py-1.5 text-xs font-extrabold"
              >
                重试
              </button>
            </div>
          ) : (
            filteredVersions.map((ver) => {
              const selected = selectedVersion === ver.id;
              return (
                <button
                  key={ver.id}
                  type="button"
                  onClick={() => setSelectedVersion(ver.id)}
                  className={`mc-parchment-row flex w-full items-center justify-between gap-2.5 px-2.5 py-2 text-left ${
                    selected ? "is-selected" : ""
                  }`}
                >
                  <div className="flex min-w-0 items-center gap-2.5">
                    <div className="mc-parchment-icon-slot flex h-9 w-9 shrink-0 items-center justify-center">
                      <McSpriteIcon name="grass_block" size={22} />
                    </div>
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <span className="font-mono text-xs font-black">
                          Minecraft {ver.id}
                        </span>
                        {ver.isLatestRelease && (
                          <span className="border border-[#1d4d13] bg-[#3c8527] px-1.5 py-0.5 text-[9px] font-black text-white">
                            最新正式版
                          </span>
                        )}
                      </div>
                      <div className="mc-parchment-meta mt-0.5 text-[10px] font-bold">
                        {formatCategoryLabel(ver.category)} · 发布于{" "}
                        {ver.releaseTime.slice(0, 10)}
                      </div>
                    </div>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right Column: Open Book Loader & Addon Configurator */}
      <GameVersionLoaderBook
        selectedVersion={selectedVersion}
        instanceName={instanceName}
        autoInstanceName={autoInstanceName}
        onChangeInstanceName={(name) => {
          setInstanceName(name);
          setNameEditedManually(true);
        }}
        primaryLoader={primaryLoader}
        onSelectPrimaryLoader={setPrimaryLoader}
        primaryVersion={primaryVersion}
        onSelectPrimaryVersion={(ver) => {
          setPrimaryVersion(ver);
          setAutoMatchedForgeHint(null);
        }}
        primaryLoaderQuery={primaryLoaderQuery}
        autoMatchedForgeHint={autoMatchedForgeHint}
        canAttachAddons={canAttachAddons}
        showLiteLoaderOption={showLiteLoaderOption}
        enableOptiFine={enableOptiFine}
        onToggleOptiFine={setEnableOptiFine}
        optiFineVersion={optiFineVersion}
        onSelectOptiFineVersion={setOptiFineVersion}
        optiFineQuery={optiFineQuery}
        enableLiteLoader={enableLiteLoader}
        onToggleLiteLoader={setEnableLiteLoader}
        liteLoaderVersion={liteLoaderVersion}
        onSelectLiteLoaderVersion={setLiteLoaderVersion}
        liteLoaderQuery={liteLoaderQuery}
        canSubmit={canSubmit}
        creating={creating}
        onCreate={() => void handleCreate()}
      />
    </div>
  );
}
