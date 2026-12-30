const LOADER_DISPLAY_NAMES: Record<string, string> = {
  vanilla: "原版",
  fabric: "Fabric",
  neoforge: "NeoForge",
  forge: "Forge",
  quilt: "Quilt",
  optifine: "OptiFine",
  liteloader: "LiteLoader",
  legacyfabric: "LegacyFabric",
  cleanroom: "Cleanroom",
  rift: "Rift",
  babric: "Babric",
  bta: "BTA",
  iris: "Iris",
  canvas: "Canvas",
  datapack: "数据包",
  minecraft: "Minecraft",
};

const MODPACK_FORMAT_NAMES: Record<string, string> = {
  mrpack: "Modrinth",
  curseforge: "CurseForge",
  mcbbs: "MCBBS",
  multimc: "MultiMC",
  hmcl: "HMCL",
};

export function formatLoaderLabel(loader: string, version?: string | null): string {
  const key = loader.trim().toLowerCase();
  const base = LOADER_DISPLAY_NAMES[key] ?? loader;
  return version && key !== "vanilla" ? `${base} ${version}` : base;
}

export function formatModpackFormatLabel(format: string): string {
  const key = format.trim().toLowerCase();
  return MODPACK_FORMAT_NAMES[key] ?? format;
}

export function normalizeGcPreset(
  raw: string | null | undefined,
): "auto" | "g1gc" | "zgc" | "shenandoah" | "none" {
  const norm = (raw ?? "").trim().toLowerCase();
  if (norm === "g1gc_tuned" || norm === "g1gc") return "g1gc";
  if (norm === "auto" || norm === "zgc" || norm === "shenandoah" || norm === "none") {
    return norm;
  }
  return "auto";
}

export function normalizeImeGuardPolicy(
  raw: string | null | undefined,
): "auto" | "force_en" | "off" {
  const norm = (raw ?? "").trim().toLowerCase();
  if (norm === "force_en_us" || norm === "force_en") return "force_en";
  if (norm === "auto" || norm === "off") return norm;
  return "auto";
}

export function normalizePostExitPolicy(
  raw: string | null | undefined,
): "always" | "on_success" | "on_crash" {
  const norm = (raw ?? "").trim().toLowerCase();
  if (norm === "always" || norm === "on_success" || norm === "on_crash") {
    return norm;
  }
  return "always";
}
