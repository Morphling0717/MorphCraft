const ROOM_CODE_ALPHABET = "0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const RECENT_ROOMS_STORAGE_KEY = "morphcraft.p2p.recentRooms.v1";

const SEGMENTED_RE =
  /U\/\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})\s*[-_]\s*([0-9A-Z]{4})/i;
const COMPACT_RE = /U\/\s*([0-9A-Z]{16})(?![0-9A-Z])/i;

export type RoomCodeValidation =
  | { ok: true; canonical: string }
  | { ok: false; reason: string };

/**
 * Pure client-side `Scaffolding-MC` 21-char Base34 mod-7 room code validator.
 * 100% wire-compatible with `crates/core-p2p/src/room_code.rs` (Terracotta / PCL2 CE / HMCL).
 */
export function parseScaffoldingRoomCode(raw: string): RoomCodeValidation {
  const normalized = raw
    .replace(/[－—–‐‑‒―]/g, "-")
    .replace(/[／＼]/g, "/")
    .trim();

  if (!normalized) {
    return { ok: false, reason: "请输入房间口令" };
  }

  let compact16 = "";
  const segMatch = SEGMENTED_RE.exec(normalized);
  if (segMatch) {
    compact16 = `${segMatch[1]}${segMatch[2]}${segMatch[3]}${segMatch[4]}`;
  } else {
    const compMatch = COMPACT_RE.exec(normalized);
    if (compMatch && compMatch[1]) {
      compact16 = compMatch[1];
    } else {
      return {
        ok: false,
        reason: "口令需以 U/ 开头，格式如 U/XXXX-XXXX-XXXX-XXXX",
      };
    }
  }

  const upper = compact16.toUpperCase();
  if (upper.includes("I") || upper.includes("O")) {
    return {
      ok: false,
      reason: "口令不含字母 I 或 O，请检查是否将数字 1 或 0 输错",
    };
  }

  let acc = 0n;
  let weight = 1n;
  for (let i = 0; i < 16; i++) {
    const ch = upper[i]!;
    const digit = ROOM_CODE_ALPHABET.indexOf(ch);
    if (digit < 0) {
      return { ok: false, reason: `口令包含无效字符 '${ch}'` };
    }
    acc += BigInt(digit) * weight;
    weight *= 34n;
  }

  if (acc % 7n !== 0n) {
    return {
      ok: false,
      reason: "口令校验未通过，请确认是否漏字或输错字符",
    };
  }

  const canonical = `U/${upper.slice(0, 4)}-${upper.slice(4, 8)}-${upper.slice(8, 12)}-${upper.slice(12, 16)}`;
  return { ok: true, canonical };
}

export interface RecentP2pRoomEntry {
  code: string;
  label: string;
  updatedAtMs: number;
}

export function loadRecentP2pRooms(): RecentP2pRoomEntry[] {
  try {
    const raw = window.localStorage.getItem(RECENT_ROOMS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (item): item is RecentP2pRoomEntry =>
          typeof item === "object" &&
          item !== null &&
          typeof (item as RecentP2pRoomEntry).code === "string" &&
          typeof (item as RecentP2pRoomEntry).label === "string",
      )
      .slice(0, 4);
  } catch {
    return [];
  }
}

export function recordRecentP2pRoom(
  rawCode: string,
  label: string,
): RecentP2pRoomEntry[] {
  const checked = parseScaffoldingRoomCode(rawCode);
  const canonical = checked.ok ? checked.canonical : rawCode.trim();
  if (!canonical) return loadRecentP2pRooms();
  const prev = loadRecentP2pRooms().filter((r) => r.code !== canonical);
  const next: RecentP2pRoomEntry[] = [
    {
      code: canonical,
      label: label.trim() || "联机房间",
      updatedAtMs: Date.now(),
    },
    ...prev,
  ].slice(0, 4);
  try {
    window.localStorage.setItem(RECENT_ROOMS_STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore storage quota errors
  }
  return next;
}

export function clearRecentP2pRooms(): void {
  try {
    window.localStorage.removeItem(RECENT_ROOMS_STORAGE_KEY);
  } catch {
    // ignore
  }
}
