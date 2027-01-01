import type {
  PlatformProjectSummaryDto_Serialize,
  ResourceKind,
} from "../../bindings";
import type { McIconName } from "../mc-icons/McSpriteIcon";

export type DownloadEarTabId = ResourceKind;

export interface QueuedEnchantItem {
  key: string;
  project: PlatformProjectSummaryDto_Serialize;
  kind: Exclude<ResourceKind, "modpack">;
  /** Optional explicit version pinned on the Open Book page; null = auto best compatible */
  pinnedVersionId: string | null;
  pinnedVersionLabel: string | null;
}

export function makeQueuedItemKey(
  platform: string,
  projectId: string,
): string {
  return `${platform}:${projectId}`;
}

export function fallbackSpriteForResourceKind(kind: ResourceKind): McIconName {
  switch (kind) {
    case "mod":
      return "enchanted_book";
    case "modpack":
      return "chest";
    case "resourcePack":
      return "painting";
    case "shaderPack":
      return "ender_eye";
  }
}

export function formatDownloadsCompact(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0";
  if (n >= 100_000_000) return `${(n / 100_000_000).toFixed(1)} 亿`;
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)} 万`;
  return String(Math.floor(n));
}
