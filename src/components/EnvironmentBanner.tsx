import { AlertTriangle, ShieldAlert, ShieldCheck } from "lucide-react";
import type { EnvironmentSafetyReport } from "../bindings";
import { useUiStore } from "../stores/uiStore";

interface Props {
  report: EnvironmentSafetyReport;
}

export function EnvironmentBanner({ report }: Props) {
  const geekMode = useUiStore((s) => s.geekMode);
  if (report.issues.length === 0) {
    return (
      <div className="flex items-center gap-3 rounded-xl border border-emerald-500/25 bg-emerald-500/10 px-4 py-3 text-sm text-emerald-200">
        <ShieldCheck className="h-5 w-5 shrink-0 text-emerald-400" />
        <div>
          <span className="font-medium">运行目录正常</span>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-2.5">
      {report.issues.map((issue) => {
        const isBlocking = issue.severity === "blocking";
        return (
          <div
            key={`${issue.code}-${issue.affectedPath}`}
            className={`rounded-xl border p-4 ${
              isBlocking
                ? "border-rose-500/40 bg-rose-500/10 text-rose-100"
                : "border-amber-500/40 bg-amber-500/10 text-amber-100"
            }`}
          >
            <div className="flex items-start gap-3">
              {isBlocking ? (
                <ShieldAlert className="mt-0.5 h-5 w-5 shrink-0 text-rose-400" />
              ) : (
                <AlertTriangle className="mt-0.5 h-5 w-5 shrink-0 text-amber-400" />
              )}
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="font-semibold">{issue.title}</span>
                  {geekMode && (
                    <span className="rounded bg-black/30 px-1.5 py-0.5 font-mono text-[11px]">
                      {issue.code}
                    </span>
                  )}
                </div>
                <p className="mt-1 text-xs opacity-90">{issue.description}</p>
                <p className="mt-1 font-mono text-[11px] opacity-75">路径：{issue.affectedPath}</p>
                <p className="mt-1.5 text-xs font-medium">{issue.recommendedAction}</p>
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}
