import { useState } from "react";
import { Package } from "lucide-react";

interface RemoteIconProps {
  src: string | null | undefined;
  alt: string;
  className?: string;
  fallbackClassName?: string;
  loading?: "lazy" | "eager";
}

function RemoteIconInner({
  src,
  alt,
  className,
  fallbackClassName,
  loading,
}: {
  src: string;
  alt: string;
  className: string;
  fallbackClassName: string;
  loading: "lazy" | "eager";
}) {
  // Retry once on transient MCIM/EdgeOne 522 with a cache-busting query param, then
  // fall back cleanly to the styled placeholder icon instead of showing a broken `<img>` box.
  const [stage, setStage] = useState<"primary" | "retry" | "failed">("primary");

  if (stage === "failed") {
    return (
      <div className={fallbackClassName} aria-label={alt}>
        <Package className="h-6 w-6" />
      </div>
    );
  }

  const resolvedSrc =
    stage === "retry"
      ? `${src}${src.includes("?") ? "&" : "?"}mc_r=1`
      : src;

  return (
    <img
      src={resolvedSrc}
      alt={alt}
      loading={loading}
      referrerPolicy="no-referrer"
      onError={() => {
        if (stage === "primary" && src.startsWith("https://mod.mcimirror.top/")) {
          setStage("retry");
        } else {
          setStage("failed");
        }
      }}
      className={className}
    />
  );
}

export function RemoteIcon({
  src,
  alt,
  className = "h-12 w-12 shrink-0 rounded-xl border border-slate-800 bg-slate-950 object-cover",
  fallbackClassName = "flex h-12 w-12 shrink-0 items-center justify-center rounded-xl border border-slate-800 bg-slate-950 text-emerald-400/80",
  loading = "lazy",
}: RemoteIconProps) {
  const cleanSrc = src?.trim() ?? "";
  if (!cleanSrc) {
    return (
      <div className={fallbackClassName} aria-label={alt}>
        <Package className="h-6 w-6" />
      </div>
    );
  }
  return (
    <RemoteIconInner
      key={cleanSrc}
      src={cleanSrc}
      alt={alt}
      className={className}
      fallbackClassName={fallbackClassName}
      loading={loading}
    />
  );
}
