import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronUp, Loader2, RefreshCw, X } from "lucide-react";

import {
  commands,
  type CrashDiagnosisReport_Serialize,
  type CrashDomain,
  type DiagnosticExportDto,
  type FixAction_Deserialize,
  type FixAction_Serialize,
  type FixExecutionResultDto_Serialize,
} from "../bindings";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../stores/uiStore";
import { McSpriteIcon } from "./mc-icons/McSpriteIcon";

interface Props {
  report: CrashDiagnosisReport_Serialize;
  onClose: () => void;
  onOpenLogs: (instanceId: string) => void;
}

const DOMAIN_META: Record<CrashDomain, { label: string; colorClass: string }> =
  {
    javaRuntime: {
      label: "Java",
      colorClass: "border-[#784f0d] bg-[#e6d5a7] text-[#4a2e04]",
    },
    modDependency: {
      label: "Mod 冲突",
      colorClass: "border-[#1d4e89] bg-[#cbe1ea] text-[#133340]",
    },
    mixinBytecode: {
      label: "Mod 冲突",
      colorClass: "border-[#4a287d] bg-[#dfd4f2] text-[#2c1452]",
    },
    memoryAndPageFile: {
      label: "内存",
      colorClass: "border-[#6e1f1f] bg-[#ebc8c8] text-[#4a1212]",
    },
    gpuAndDriver: {
      label: "显卡 / 光影",
      colorClass: "border-[#8a450d] bg-[#efd4bd] text-[#4f2404]",
    },
    configAndWorldData: {
      label: "配置 / 存档",
      colorClass: "border-[#6e5b0d] bg-[#efe5b9] text-[#423603]",
    },
    coreFilesAndLocks: {
      label: "游戏文件",
      colorClass: "border-[#2b5b6e] bg-[#cbe1ea] text-[#133340]",
    },
    authAndMultiplayer: {
      label: "账号 / 联机",
      colorClass: "border-[#2d3c7a] bg-[#d0d7f2] text-[#16204d]",
    },
    unknownFallback: {
      label: "其他",
      colorClass: "border-[#555555] bg-[#d4d4d4] text-[#262626]",
    },
  };

export function CrashReportModal({ report, onClose, onOpenLogs }: Props) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);

  const [executingKey, setExecutingKey] = useState<string | null>(null);
  const [fixResult, setFixResult] =
    useState<FixExecutionResultDto_Serialize | null>(null);
  const [exportingZip, setExportingZip] = useState(false);
  const [exportResult, setExportResult] = useState<DiagnosticExportDto | null>(
    null,
  );
  const [rediagnosing, setRediagnosing] = useState(false);
  const [expandedEvidence, setExpandedEvidence] = useState<
    Record<string, boolean>
  >({});

  const busy = executingKey !== null || exportingZip || rediagnosing;
  useModalEscape("crash-report-modal", 80, true, !busy, onClose);

  const handleExecuteFix = async (key: string, action: FixAction_Serialize) => {
    setExecutingKey(key);
    setFixResult(null);
    try {
      const res = await commands.executeCrashFixActionCmd(
        report.instanceId,
        action as unknown as FixAction_Deserialize,
      );
      setFixResult(res);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["instances"] }),
        queryClient.invalidateQueries({
          queryKey: ["instance-content", report.instanceId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["instance-snapshots", report.instanceId],
        }),
        queryClient.invalidateQueries({
          queryKey: ["instance-components", report.instanceId],
        }),
        queryClient.invalidateQueries({ queryKey: ["java-runtimes"] }),
        queryClient.invalidateQueries({ queryKey: ["cas-storage-stats"] }),
      ]);
      if (res.shouldRelaunch) {
        if (geekMode) {
          onOpenLogs(report.instanceId);
        }
        onClose();
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setExecutingKey(null);
    }
  };

  const handleExportZip = async () => {
    setExportingZip(true);
    setExportResult(null);
    try {
      const res = await commands.exportDiagnosticBundleCmd(report.instanceId);
      setExportResult(res);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setExportingZip(false);
    }
  };

  const handleRediagnose = async () => {
    setRediagnosing(true);
    setFixResult(null);
    try {
      const fresh = await commands.diagnoseInstanceLogsCmd(report.instanceId);
      setActiveCrashReport(fresh);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setRediagnosing(false);
    }
  };

  return (
    <section
      className="mc-chest-stage mc-pixel-scope z-[80]"
      role="dialog"
      aria-modal="true"
      aria-label={`崩溃分析 · ${report.instanceName}`}
    >
      <div className="mc-chest-frame">
        {/* Header */}
        <header className="mc-chest-header flex items-start justify-between gap-3 px-4 py-2.5">
          <div className="flex min-w-0 items-start gap-2.5">
            <div className="mc-face-slot flex h-9 w-9 shrink-0 items-center justify-center">
              <McSpriteIcon name="redstone_torch" size={20} />
            </div>
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-sm font-black text-[#1a1a1a]">
                  崩溃分析 · {report.instanceName}
                </h2>
                <span className="border border-[#6e1f1f] bg-[#b03a3a] px-2 py-0.5 font-mono text-[11px] font-black text-white">
                  退出代码 {report.exitCode}
                </span>
                {report.crashedBeforeWindowReady && (
                  <span className="border border-[#784f0d] bg-[#b47b1d] px-2 py-0.5 text-[11px] font-black text-white">
                    启动阶段崩溃
                  </span>
                )}
              </div>
              {geekMode && report.collectedSources.length > 0 && (
                <p className="mt-0.5 truncate font-mono text-[10px] font-bold text-[#555555]">
                  日志来源：{report.collectedSources.join(" / ")}
                </p>
              )}
            </div>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            aria-label="关闭"
            className="mc-chest-btn flex h-7 w-7 shrink-0 items-center justify-center"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        {/* Body */}
        <div className="mc-chest-scrollbar flex-1 space-y-3.5 overflow-y-auto p-4">
          {fixResult && (
            <div className="border-2 border-[#2a641c] bg-[#cfe6c8] p-3.5 text-[#194010]">
              <div className="flex items-start gap-2.5">
                <McSpriteIcon
                  name="emerald"
                  size={18}
                  className="mt-0.5 shrink-0"
                />
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="text-xs font-black">
                    {fixResult.appliedSummary}
                  </div>
                  {fixResult.createdSnapshotId && (
                    <div className="text-[11px] font-bold">
                      修改前已自动备份当前状态
                    </div>
                  )}
                  {fixResult.details.length > 0 && (
                    <ul className="space-y-0.5 pt-1 font-mono text-[11px] font-semibold">
                      {fixResult.details.map((d, idx) => (
                        <li key={idx}>• {d}</li>
                      ))}
                    </ul>
                  )}
                </div>
              </div>
            </div>
          )}

          {exportResult && (
            <div className="flex flex-wrap items-center justify-between gap-3 border-2 border-[#2b5b6e] bg-[#cbe1ea] px-3.5 py-2.5 text-xs text-[#133340]">
              <div className="min-w-0 flex-1">
                <div className="font-black">
                  错误报告已导出（已自动隐藏隐私信息）
                </div>
                <div className="mt-0.5 truncate font-mono text-[11px] font-bold">
                  {exportResult.zipPath}
                </div>
              </div>
              <button
                type="button"
                onClick={() =>
                  commands
                    .openInstanceFolder(report.instanceId, null)
                    .catch((e) => showError(normalizeCommandError(e)))
                }
                className="mc-chest-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
              >
                <McSpriteIcon name="bundle" size={14} />
                <span>打开文件夹</span>
              </button>
            </div>
          )}

          {report.issues.length > 0 ? (
            <div className="space-y-3">
              {report.issues.map((issue, idx) => {
                const meta =
                  DOMAIN_META[issue.domain] ?? DOMAIN_META.unknownFallback;
                const isPrimaryCard = idx === 0;
                const showEvidence =
                  expandedEvidence[issue.ruleId] ?? (geekMode && isPrimaryCard);
                const primaryKey = `primary:${issue.ruleId}:${idx}`;

                return (
                  <div
                    key={`${issue.ruleId}-${idx}`}
                    className={`mc-chest-well p-4 text-[#262626] ${
                      isPrimaryCard ? "!border-[#2a641c]" : ""
                    }`}
                  >
                    <div className="flex flex-wrap items-center gap-2">
                      {isPrimaryCard && (
                        <span className="border border-[#1d4d13] bg-[#3c8527] px-2 py-0.5 text-[11px] font-black text-white">
                          可能原因
                        </span>
                      )}
                      <span
                        className={`border px-2 py-0.5 text-[11px] font-extrabold ${meta.colorClass}`}
                      >
                        {meta.label}
                      </span>
                      {geekMode && (
                        <span className="font-mono text-[11px] font-bold text-[#555555]">
                          {issue.confidence}% · {issue.ruleId}
                        </span>
                      )}
                    </div>

                    <h3 className="mt-2 text-sm font-black text-[#1a1a1a]">
                      {issue.titleZh}
                    </h3>
                    <p className="mt-1 text-xs leading-relaxed font-semibold text-[#262626]">
                      {issue.explanationZh}
                    </p>

                    {(issue.primaryFix ||
                      issue.alternativeFixes.length > 0) && (
                      <div className="mt-3 flex flex-wrap items-center gap-2">
                        {issue.primaryFix && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() =>
                              handleExecuteFix(primaryKey, issue.primaryFix!)
                            }
                            className="mc-chest-btn mc-chest-btn-primary inline-flex items-center gap-1.5 px-4 py-2 text-xs font-black"
                          >
                            {executingKey === primaryKey ? (
                              <Loader2 className="h-4 w-4 animate-spin" />
                            ) : (
                              <McSpriteIcon name="emerald" size={15} />
                            )}
                            <span>
                              {issue.primaryButtonLabel ?? "尝试修复并重启"}
                            </span>
                          </button>
                        )}
                        {issue.alternativeFixes.map((alt, altIdx) => {
                          const altKey = `alt:${issue.ruleId}:${idx}:${altIdx}`;
                          return (
                            <button
                              key={altKey}
                              type="button"
                              disabled={busy}
                              onClick={() =>
                                handleExecuteFix(altKey, alt.action)
                              }
                              className="mc-chest-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
                            >
                              {executingKey === altKey ? (
                                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              ) : (
                                <McSpriteIcon name="iron_pickaxe" size={14} />
                              )}
                              <span>{alt.label}</span>
                            </button>
                          );
                        })}
                      </div>
                    )}

                    {issue.evidenceSnippet.trim() !== "" && (
                      <div className="mt-3 border-t-2 border-[#8b8b8b] pt-2">
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedEvidence((prev) => ({
                              ...prev,
                              [issue.ruleId]: !showEvidence,
                            }))
                          }
                          className="flex items-center gap-1 text-[11px] font-extrabold text-[#373737] hover:text-[#111111]"
                        >
                          {showEvidence ? (
                            <ChevronUp className="h-3.5 w-3.5" />
                          ) : (
                            <ChevronDown className="h-3.5 w-3.5" />
                          )}
                          <span>
                            {showEvidence ? "收起日志" : "查看相关日志"}
                          </span>
                        </button>
                        {showEvidence && (
                          <pre className="mc-chest-scrollbar mt-2 max-h-40 overflow-auto border-2 border-black bg-black p-3 font-mono text-[11px] leading-relaxed break-all whitespace-pre-wrap text-[#ff8888]">
                            {issue.evidenceSnippet}
                          </pre>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="mc-chest-well p-4 text-[#262626]">
              <div className="flex items-start gap-3">
                <McSpriteIcon
                  name="spyglass"
                  size={20}
                  className="mt-0.5 shrink-0"
                />
                <div>
                  <h3 className="text-sm font-black text-[#1a1a1a]">
                    未识别出具体原因
                  </h3>
                  <p className="mt-1 text-xs leading-relaxed font-semibold text-[#404040]">
                    可以导出错误报告，或查看并上传日志寻求帮助。
                  </p>
                  {report.fallbackSuspectKeywords.length > 0 && (
                    <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                      <span className="text-[11px] font-bold text-[#404040]">
                        可能相关的模组或组件：
                      </span>
                      {report.fallbackSuspectKeywords.map((kw) => (
                        <span
                          key={kw}
                          className="border border-[#784f0d] bg-[#e6d5a7] px-2 py-0.5 font-mono text-[11px] font-bold text-[#4a2e04]"
                        >
                          {kw}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </div>
          )}
        </div>

        {/* Footer Toolbar */}
        <footer className="flex flex-wrap items-center justify-between gap-2 border-t-2 border-[#555555] bg-[#c6c6c6] px-4 py-2.5 shadow-[inset_0_2px_0_0_#ffffff]">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={handleExportZip}
              className="mc-chest-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
            >
              {exportingZip ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <McSpriteIcon name="hopper" size={14} />
              )}
              <span>导出错误报告</span>
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                onOpenLogs(report.instanceId);
                onClose();
              }}
              className="mc-chest-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
            >
              <McSpriteIcon name="writable_book" size={14} />
              <span>查看日志</span>
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={handleRediagnose}
              className="mc-chest-btn inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-extrabold"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${rediagnosing ? "animate-spin" : ""}`}
              />
              <span>重新分析</span>
            </button>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="mc-chest-btn px-4 py-1.5 text-xs font-extrabold"
          >
            关闭
          </button>
        </footer>
      </div>
    </section>
  );
}
