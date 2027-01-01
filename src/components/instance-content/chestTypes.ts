import { convertFileSrc } from "@tauri-apps/api/core";

import type {
  ContentDomain,
  InstanceContentItemDto_Serialize,
  PendingMutationDto,
} from "../../bindings";

export function resolveOfficialFallbackItemIcon(
  domain: ContentDomain,
  fallbackItemIcons: Readonly<Record<string, string>>,
): string | null {
  if (domain === "resourcePacks") {
    return fallbackItemIcons.painting ?? fallbackItemIcons.enchanted_book ?? null;
  }
  if (domain === "shaderPacks") {
    return fallbackItemIcons.ender_eye ?? fallbackItemIcons.enchanted_book ?? null;
  }
  return fallbackItemIcons.enchanted_book ?? null;
}

export function resolveChestItemIconSrc(
  item: Pick<
    InstanceContentItemDto_Serialize,
    "iconMediaKey" | "iconDataUri" | "domain"
  >,
  fallbackItemIcons: Readonly<Record<string, string>>,
): string | null {
  if (item.iconMediaKey) {
    return convertFileSrc(item.iconMediaKey, "mcmedia");
  }
  return (
    item.iconDataUri ??
    resolveOfficialFallbackItemIcon(item.domain, fallbackItemIcons)
  );
}

export type ChestEarTabId =
  | "mods"
  | "resourcePacks"
  | "shaderPacks"
  | "saves"
  | "snapshots";

export type InitialChestTabProp = ChestEarTabId | "packs";

export type ChestDropZoneId =
  | "upper-enable"
  | "lower-disable"
  | "anvil-lock"
  | "lava-destroy";

export type ChestOriginFilter = "all" | "user" | "modpack" | "locked";

export function normalizeInitialChestTab(
  tab?: InitialChestTabProp,
): ChestEarTabId {
  if (!tab) return "mods";
  if (tab === "packs") return "resourcePacks";
  return tab;
}

export function classMajorToJava(major: number | null): string | null {
  if (major === null || major < 45) return null;
  return `Java ${major - 44}`;
}

export function formatModVersionBadge(version: string): string {
  const trimmed = version.trim();
  if (/^(v|pack_format)/i.test(trimmed)) return trimmed;
  return `v${trimmed}`;
}

export interface EffectiveContentItemState {
  effectiveEnabled: boolean;
  pendingRemove: PendingMutationDto | undefined;
  pendingToggle: PendingMutationDto | undefined;
  pendingDecouple: PendingMutationDto | undefined;
  rowPending: PendingMutationDto[];
}

export function resolveEffectiveItemState(
  item: InstanceContentItemDto_Serialize,
  pendingByPath: ReadonlyMap<string, PendingMutationDto[]>,
): EffectiveContentItemState {
  const rowPending = pendingByPath.get(item.relativePath) ?? [];
  const pendingRemove = rowPending.find(
    (pm) => pm.mutation.kind === "removeFile",
  );
  const pendingToggle = rowPending.find(
    (pm) => pm.mutation.kind === "setEnabled",
  );
  const pendingDecouple = rowPending.find(
    (pm) => pm.mutation.kind === "decoupleToCopy",
  );
  const effectiveEnabled =
    pendingToggle && pendingToggle.mutation.kind === "setEnabled"
      ? pendingToggle.mutation.enabled
      : item.enabled;

  return {
    effectiveEnabled,
    pendingRemove,
    pendingToggle,
    pendingDecouple,
    rowPending,
  };
}

const TOME_PALETTE: ReadonlyArray<{ bg: string; border: string; fg: string }> = [
  { bg: "#122b24", border: "#10b981", fg: "#6ee7b7" },
  { bg: "#122436", border: "#38bdf8", fg: "#bae6fd" },
  { bg: "#241838", border: "#a78bfa", fg: "#ddd6fe" },
  { bg: "#2f2110", border: "#f59e0b", fg: "#fde68a" },
  { bg: "#311626", border: "#f472b6", fg: "#fbcfe8" },
  { bg: "#112b2e", border: "#2dd4bf", fg: "#99f6e4" },
  { bg: "#2e1c13", border: "#fb923c", fg: "#fed7aa" },
  { bg: "#1a1e38", border: "#818cf8", fg: "#c7d2fe" },
];

export interface PixelTomeBadge {
  glyph: string;
  bg: string;
  border: string;
  fg: string;
}

export function computePixelTomeBadge(
  item: Pick<
    InstanceContentItemDto_Serialize,
    "displayName" | "modId" | "fileName"
  >,
): PixelTomeBadge {
  const seedStr = item.modId || item.displayName || item.fileName;
  let hash = 2166136261;
  for (let i = 0; i < seedStr.length; i++) {
    hash ^= seedStr.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  const palette = TOME_PALETTE[(hash >>> 0) % TOME_PALETTE.length]!;

  const rawLabel = (item.displayName || item.modId || item.fileName).trim();
  const cjkMatch = rawLabel.match(/[\u4e00-\u9fff]/);
  let glyph = "MC";
  if (cjkMatch) {
    glyph = cjkMatch[0];
  } else {
    const alnum = rawLabel.replace(/[^a-zA-Z0-9]/g, "").toUpperCase();
    glyph = alnum.slice(0, 2) || "MD";
  }

  return {
    glyph,
    bg: palette.bg,
    border: palette.border,
    fg: palette.fg,
  };
}
