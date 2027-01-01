import { useEffect, useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";

import {
  type McIconName,
  McSpriteIcon,
} from "./mc-icons/McSpriteIcon";

interface RemoteIconProps {
  src: string | null | undefined;
  mediaKey?: string | null;
  alt: string;
  className?: string;
  fallbackClassName?: string;
  fallbackSprite?: McIconName;
  loading?: "lazy" | "eager";
}

const SLOW_CANDIDATE_STALL_MS = 850;
const MCIM_OUTAGE_COOLDOWN_MS = 5 * 60 * 1000;
const MAX_VERIFIED_ICON_CACHE = 1200;

let mcimImageOutageUntilMs = 0;

/**
 * Remembers verified decoded URLs across tab switches, staging-tray drags, and scroll remounts
 * so `<RemoteIcon>` renders synchronously on frame 0 without flashing the fallback sprite.
 */
const verifiedIconUrlMap = new Map<string, string>();

function recordVerifiedIconUrl(cacheKey: string, verifiedUrl: string) {
  if (verifiedIconUrlMap.size >= MAX_VERIFIED_ICON_CACHE) {
    const oldest = verifiedIconUrlMap.keys().next().value;
    if (oldest !== undefined) verifiedIconUrlMap.delete(oldest);
  }
  verifiedIconUrlMap.set(cacheKey, verifiedUrl);
}

const primingInflight = new Set<string>();

/**
 * Background-decodes a catalog icon into WebView2's bitmap cache and records the verified URL
 * so mounting `<RemoteIcon>` later paints on frame 0 with `loaded = true` (zero fallback flash).
 */
export function primeRemoteIconInMemory(
  rawSrc: string | null | undefined,
  mediaKey?: string | null,
) {
  if (typeof window === "undefined") return;
  const cleanSrc = rawSrc?.trim() ?? "";
  const cleanMediaKey = mediaKey?.trim() || null;
  if (!cleanSrc && !cleanMediaKey) return;

  const identityKey = `${cleanMediaKey ?? ""}|${cleanSrc}`;
  if (
    verifiedIconUrlMap.has(identityKey) ||
    primingInflight.has(identityKey)
  ) {
    return;
  }
  const candidates = buildRemoteIconCandidates(cleanSrc, cleanMediaKey);
  if (candidates.length === 0) return;

  primingInflight.add(identityKey);
  let idx = 0;

  const tryNext = () => {
    const url = candidates[idx];
    if (!url) {
      primingInflight.delete(identityKey);
      return;
    }
    const img = new Image();
    img.decoding = "async";
    img.referrerPolicy = "no-referrer";
    const timer = window.setTimeout(() => {
      img.onload = null;
      img.onerror = null;
      tripMcimImageCircuitBreaker(url);
      idx += 1;
      tryNext();
    }, SLOW_CANDIDATE_STALL_MS);

    img.onload = () => {
      window.clearTimeout(timer);
      primingInflight.delete(identityKey);
      recordVerifiedIconUrl(identityKey, url);
    };
    img.onerror = () => {
      window.clearTimeout(timer);
      tripMcimImageCircuitBreaker(url);
      idx += 1;
      tryNext();
    };
    img.src = url;
  };

  tryNext();
}

function isMcimAvatarHost(urlStr: string): boolean {
  try {
    return new URL(urlStr).hostname.toLowerCase() === "mod.mcimirror.top";
  } catch {
    return false;
  }
}

function tripMcimImageCircuitBreaker(failedUrl: string) {
  if (isMcimAvatarHost(failedUrl)) {
    mcimImageOutageUntilMs = Date.now() + MCIM_OUTAGE_COOLDOWN_MS;
  }
}

/**
 * Expands a Modrinth or CurseForge project icon URL (plus optional local `mcmedia://` sealed
 * `catalog-icon/<sha256>` key) into a resilient China-first multi-CDN failover chain.
 */
export function buildRemoteIconCandidates(
  rawSrc: string,
  mediaKey?: string | null,
): string[] {
  const trimmed = rawSrc.trim();
  const cleanMediaKey = mediaKey?.trim() ?? "";

  const mcimHealthy = Date.now() >= mcimImageOutageUntilMs;
  const out: string[] = [];
  const pushUnique = (u: string) => {
    if (u && !out.includes(u)) out.push(u);
  };

  if (cleanMediaKey) {
    try {
      pushUnique(convertFileSrc(cleanMediaKey, "mcmedia"));
    } catch {
      // Non-Tauri test preview fallback
    }
  }

  if (!trimmed) return out;

  const remoteList: string[] = [];
  const pushRemote = (u: string) => {
    if (u && !remoteList.includes(u)) remoteList.push(u);
  };
  const appendOrderedRemotes = () => {
    const ordered = mcimHealthy
      ? remoteList
      : [
          ...remoteList.filter((u) => !isMcimAvatarHost(u)),
          ...remoteList.filter((u) => isMcimAvatarHost(u)),
        ];
    for (const u of ordered) pushUnique(u);
  };

  try {
    const parsed = new URL(trimmed);
    const host = parsed.hostname.toLowerCase();
    const pathAndQuery = `${parsed.pathname}${parsed.search}`;

    if (host === "mod.mcimirror.top") {
      pushRemote(trimmed);
      if (pathAndQuery.startsWith("/data/")) {
        pushRemote(`https://cdn.modrinth.com${pathAndQuery}`);
      } else if (pathAndQuery.startsWith("/avatars/")) {
        pushRemote(`https://mediafilez.forgecdn.net${pathAndQuery}`);
        pushRemote(`https://media.forgecdn.net${pathAndQuery}`);
      }
      appendOrderedRemotes();
      return out;
    }

    if (host === "cdn.modrinth.com") {
      pushRemote(`https://mod.mcimirror.top${pathAndQuery}`);
      pushRemote(trimmed);
      appendOrderedRemotes();
      return out;
    }

    if (host === "mediafilez.forgecdn.net" || host === "media.forgecdn.net") {
      pushRemote(`https://mod.mcimirror.top${pathAndQuery}`);
      pushRemote(trimmed);
      pushRemote(
        host === "mediafilez.forgecdn.net"
          ? `https://media.forgecdn.net${pathAndQuery}`
          : `https://mediafilez.forgecdn.net${pathAndQuery}`,
      );
      appendOrderedRemotes();
      return out;
    }
  } catch {
    // Non-standard or relative URI: render verbatim
  }

  pushUnique(trimmed);
  return out;
}

function OfficialFallbackIcon({
  alt,
  fallbackClassName,
  fallbackSprite,
}: {
  alt: string;
  fallbackClassName: string;
  fallbackSprite: McIconName;
}) {
  return (
    <div className={fallbackClassName} aria-label={alt}>
      <McSpriteIcon name={fallbackSprite} size={26} />
    </div>
  );
}

function RemoteIconInner({
  identityKey,
  src,
  mediaKey,
  alt,
  className,
  fallbackClassName,
  fallbackSprite,
  loading,
}: {
  identityKey: string;
  src: string;
  mediaKey: string | null;
  alt: string;
  className: string;
  fallbackClassName: string;
  fallbackSprite: McIconName;
  loading: "lazy" | "eager";
}) {
  const candidates = useMemo(() => {
    const base = buildRemoteIconCandidates(src, mediaKey);
    const verified = verifiedIconUrlMap.get(identityKey);
    if (verified && base.includes(verified) && base[0] !== verified) {
      return [verified, ...base.filter((u) => u !== verified)];
    }
    return base;
  }, [identityKey, mediaKey, src]);

  const [candIdx, setCandIdx] = useState(0);
  const [loaded, setLoaded] = useState(() =>
    verifiedIconUrlMap.has(identityKey),
  );

  const activeUrl = candidates[candIdx] ?? null;
  const hasNext = candIdx + 1 < candidates.length;

  // Watchdog: if an external CDN silently stalls >850ms without firing `onError`, advance immediately.
  useEffect(() => {
    if (!activeUrl || loaded || !hasNext) return;
    const timer = window.setTimeout(() => {
      tripMcimImageCircuitBreaker(activeUrl);
      setCandIdx((idx) => (idx + 1 < candidates.length ? idx + 1 : idx));
    }, SLOW_CANDIDATE_STALL_MS);
    return () => window.clearTimeout(timer);
  }, [activeUrl, candidates.length, hasNext, loaded]);

  if (!activeUrl) {
    return (
      <OfficialFallbackIcon
        alt={alt}
        fallbackClassName={fallbackClassName}
        fallbackSprite={fallbackSprite}
      />
    );
  }

  if (loaded) {
    return (
      <img
        src={activeUrl}
        alt={alt}
        loading={loading}
        decoding="async"
        referrerPolicy="no-referrer"
        onError={() => {
          verifiedIconUrlMap.delete(identityKey);
          tripMcimImageCircuitBreaker(activeUrl);
          setLoaded(false);
          setCandIdx((idx) => idx + 1);
        }}
        className={className}
      />
    );
  }

  return (
    <div className="relative h-full w-full">
      <OfficialFallbackIcon
        alt={alt}
        fallbackClassName={fallbackClassName}
        fallbackSprite={fallbackSprite}
      />
      <img
        src={activeUrl}
        alt={alt}
        loading={loading}
        decoding="async"
        referrerPolicy="no-referrer"
        onLoad={() => {
          recordVerifiedIconUrl(identityKey, activeUrl);
          setLoaded(true);
        }}
        onError={() => {
          verifiedIconUrlMap.delete(identityKey);
          tripMcimImageCircuitBreaker(activeUrl);
          setLoaded(false);
          setCandIdx((idx) => idx + 1);
        }}
        className="pointer-events-none absolute inset-0 h-full w-full object-cover opacity-0"
      />
    </div>
  );
}

export function RemoteIcon({
  src,
  mediaKey = null,
  alt,
  className = "mc-pixelated h-12 w-12 shrink-0 object-cover",
  fallbackClassName = "mc-face-slot flex h-12 w-12 shrink-0 items-center justify-center",
  fallbackSprite = "enchanted_book",
  loading = "eager",
}: RemoteIconProps) {
  const cleanSrc = src?.trim() ?? "";
  const cleanMediaKey = mediaKey?.trim() || null;
  if (!cleanSrc && !cleanMediaKey) {
    return (
      <OfficialFallbackIcon
        alt={alt}
        fallbackClassName={fallbackClassName}
        fallbackSprite={fallbackSprite}
      />
    );
  }
  const identityKey = `${cleanMediaKey ?? ""}|${cleanSrc}`;
  return (
    <RemoteIconInner
      key={identityKey}
      identityKey={identityKey}
      src={cleanSrc}
      mediaKey={cleanMediaKey}
      alt={alt}
      className={className}
      fallbackClassName={fallbackClassName}
      fallbackSprite={fallbackSprite}
      loading={loading}
    />
  );
}
