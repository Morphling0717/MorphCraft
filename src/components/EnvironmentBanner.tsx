import type { EnvironmentSafetyReport } from "../bindings";
import { useUiStore } from "../stores/uiStore";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

interface Props {
  report: EnvironmentSafetyReport;
}

export function EnvironmentBanner({ report }: Props) {
  const geekMode = useUiStore((s) => s.geekMode);
  if (report.issues.length === 0) {
    return (
      <div className="mc-slab flex items-center gap-2.5 px-3.5 py-2.5 text-xs text-[#262626]">
        <McSpriteIcon name="emerald" size={16} />
        <span className="font-black">运行目录正常</span>
      </div>
    );
  }

  return (
    <div className="space-y-2">
      {report.issues.map((issue) => {
        const isBlocking = issue.severity === "blocking";
        return (
          <div
            key={`${issue.code}-${issue.affectedPath}`}
            className="mc-slab p-3 text-[#262626]"
          >
            <div className="flex items-start gap-2.5">
              <div
                className={`mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center border-2 border-black ${
                  isBlocking ? "bg-[#b03a3a]" : "bg-[#b47b1d]"
                }`}
              >
                <McSpriteIcon
                  name={isBlocking ? "barrier" : "redstone_torch"}
                  size={16}
                />
              </div>
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span
                    className={`text-xs font-black ${
                      isBlocking ? "text-[#7f1d1d]" : "text-[#543606]"
                    }`}
                  >
                    {issue.title}
                  </span>
                  {geekMode && (
                    <span className="border border-[#555555] bg-[#b4b4b4] px-1.5 py-0.5 font-mono text-[10px] font-bold text-[#262626]">
                      {issue.code}
                    </span>
                  )}
                </div>
                <p className="mt-1 text-xs font-semibold text-[#262626]">
                  {issue.description}
                </p>
                <p className="mc-slab-inset mt-1.5 px-2 py-1 font-mono text-[11px] font-bold break-all text-[#1f1f1f]">
                  路径：{issue.affectedPath}
                </p>
                <p className="mt-1.5 text-xs font-extrabold text-[#1d4d13]">
                  {issue.recommendedAction}
                </p>
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}
