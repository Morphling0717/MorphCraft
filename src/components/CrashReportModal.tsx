import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  AlertOctagon,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  FileArchive,
  FolderOpen,
  Loader2,
  RefreshCw,
  ShieldAlert,
  Terminal,
  Wrench,
  X,
  Zap,
} from "lucide-react";

import {
  commands,
  type CrashDiagnosisReport_Serialize,
  type CrashDomain,
  type DiagnosticExportDto,
  type FixAction_Deserialize,
  type FixAction_Serialize,
  type FixExecutionResultDto_Serialize,
} from "../bindings";
import { normalizeCommandError, useModalEscape, useUiStore } from "../stores/uiStore";

interface Props {
  report: CrashDiagnosisReport_Serialize;
  onClose: () => void;
  onOpenLogs: (instanceId: string) => void;
}

const DOMAIN_META: Record<CrashDomain, { label: string; colorClass: string }> = {
  javaRuntime: { label: "Java", colorClass: "bg-amber-500/20 text-amber-200 border-amber-500/35" },
  modDependency: { label: "Mod 冲突", colorClass: "bg-cyan-500/20 text-cyan-200 border-cyan-500/35" },
  mixinBytecode: { label: "Mod 冲突", colorClass: "bg-violet-500/20 text-violet-200 border-violet-500/35" },
  memoryAndPageFile: { label: "内存", colorClass: "bg-rose-500/20 text-rose-200 border-rose-500/35" },
  gpuAndDriver: { label: "显卡 / 光影", colorClass: "bg-orange-500/20 text-orange-200 border-orange-500/35" },
  configAndWorldData: { label: "配置 / 存档", colorClass: "bg-yellow-500/20 text-yellow-200 border-yellow-500/35" },
  coreFilesAndLocks: { label: "游戏文件", colorClass: "bg-sky-500/20 text-sky-200 border-sky-500/35" },
  authAndMultiplayer: { label: "账号 / 联机", colorClass: "bg-indigo-500/20 text-indigo-200 border-indigo-500/35" },
  unknownFallback: { label: "其他", colorClass: "bg-slate-700/60 text-slate-200 border-slate-600/50" },
};

export function CrashReportModal({ report, onClose, onOpenLogs }: Props) {
  const queryClient = useQueryClient();
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const setActiveCrashReport = useUiStore((s) => s.setActiveCrashReport);

  const [executingKey, setExecutingKey] = useState<string | null>(null);
  const [fixResult, setFixResult] = useState<FixExecutionResultDto_Serialize | null>(null);
  const [exportingZip, setExportingZip] = useState(false);
  const [exportResult, setExportResult] = useState<DiagnosticExportDto | null>(null);
  const [rediagnosing, setRediagnosing] = useState(false);
  const [expandedEvidence, setExpandedEvidence] = useState<Record<string, boolean>>({});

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
        queryClient.invalidateQueries({ queryKey: ["instance-content", report.instanceId] }),
        queryClient.invalidateQueries({ queryKey: ["instance-snapshots", report.instanceId] }),
        queryClient.invalidateQueries({ queryKey: ["instance-components", report.instanceId] }),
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
    <div
      className="fixed inset-0 z-[80] flex items-center justify-center bg-slate-950/80 p-4 backdrop-blur-sm"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[90vh] w-full max-w-3xl flex-col rounded-2xl border border-rose-500/40 bg-slate-900 shadow-2xl">
        {/* Header */}
        <div className="flex items-start justify-between gap-4 border-b border-slate-800 px-6 py-4">
          <div className="flex items-start gap-3">
            <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl bg-rose-500/20 text-rose-400 ring-1 ring-rose-500/35">
              <AlertOctagon className="h-6 w-6" />
            </div>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-bold text-slate-100">
                  崩溃分析 · {report.instanceName}
                </h2>
                <span className="rounded-md border border-rose-500/35 bg-rose-500/15 px-2 py-0.5 font-mono text-[11px] text-rose-200">
                  退出代码 {report.exitCode}
                </span>
                {report.crashedBeforeWindowReady && (
                  <span className="rounded-md border border-amber-500/35 bg-amber-500/15 px-2 py-0.5 text-[11px] text-amber-200">
                    启动阶段崩溃
                  </span>
                )}
              </div>
              {geekMode && report.collectedSources.length > 0 && (
                <p className="mt-1 font-mono text-[11px] text-slate-500">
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
            className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-800 hover:text-slate-100 disabled:opacity-40"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        <div className="space-y-4 overflow-y-auto p-6">
          {fixResult && (
            <div className="rounded-2xl border border-emerald-500/45 bg-emerald-500/10 p-4">
              <div className="flex items-start gap-2.5">
                <CheckCircle2 className="mt-0.5 h-5 w-5 shrink-0 text-emerald-400" />
                <div className="min-w-0 flex-1 space-y-1.5">
                  <div className="text-sm font-semibold text-emerald-200">
                    {fixResult.appliedSummary}
                  </div>
                  {fixResult.createdSnapshotId && (
                    <div className="text-[11px] text-emerald-300/80">
                      修改前已自动备份当前状态
                    </div>
                  )}
                  {fixResult.details.length > 0 && (
                    <ul className="space-y-0.5 pt-1 font-mono text-[11px] text-slate-300">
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
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-cyan-500/40 bg-cyan-500/10 px-4 py-3 text-xs text-cyan-100">
              <div className="min-w-0">
                <div className="font-semibold">
                  错误报告已导出（已自动隐藏隐私信息）
                </div>
                <div className="mt-0.5 truncate font-mono text-[11px] text-cyan-300/90">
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
                className="flex items-center gap-1 rounded-lg border border-cyan-400/40 bg-cyan-500/20 px-3 py-1.5 font-medium text-cyan-100 hover:bg-cyan-500/30"
              >
                <FolderOpen className="h-3.5 w-3.5" /> 打开文件夹
              </button>
            </div>
          )}

          {report.issues.length > 0 ? (
            <div className="space-y-3.5">
              {report.issues.map((issue, idx) => {
                const meta = DOMAIN_META[issue.domain] ?? DOMAIN_META.unknownFallback;
                const isPrimaryCard = idx === 0;
                const showEvidence = expandedEvidence[issue.ruleId] ?? (geekMode && isPrimaryCard);
                const primaryKey = `primary:${issue.ruleId}:${idx}`;

                return (
                  <div
                    key={`${issue.ruleId}-${idx}`}
                    className={`rounded-2xl border p-5 ${
                      isPrimaryCard
                        ? "border-emerald-500/45 bg-slate-950/90 shadow-lg"
                        : "border-slate-800 bg-slate-950/60"
                    }`}
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        {isPrimaryCard && (
                          <span className="rounded-md bg-emerald-500 px-2 py-0.5 text-[11px] font-bold text-slate-950">
                            可能原因
                          </span>
                        )}
                        <span
                          className={`rounded-md border px-2 py-0.5 text-[11px] font-medium ${meta.colorClass}`}
                        >
                          {meta.label}
                        </span>
                        {geekMode && (
                          <span className="font-mono text-[11px] text-slate-500">
                            {issue.confidence}% · {issue.ruleId}
                          </span>
                        )}
                      </div>
                    </div>

                    <h3 className="mt-2.5 text-base font-bold text-white">{issue.titleZh}</h3>
                    <p className="mt-1.5 text-xs leading-relaxed text-slate-300">
                      {issue.explanationZh}
                    </p>

                    {/* Actionable Fix Buttons */}
                    {(issue.primaryFix || issue.alternativeFixes.length > 0) && (
                      <div className="mt-4 flex flex-wrap items-center gap-2.5">
                        {issue.primaryFix && (
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() => handleExecuteFix(primaryKey, issue.primaryFix!)}
                            className="flex items-center gap-2 rounded-xl bg-emerald-500 px-4 py-2.5 text-xs font-bold text-slate-950 shadow-lg shadow-emerald-950/40 transition hover:bg-emerald-400 disabled:opacity-50"
                          >
                            {executingKey === primaryKey ? (
                              <Loader2 className="h-4 w-4 animate-spin" />
                            ) : (
                              <Zap className="h-4 w-4 fill-current" />
                            )}
                            {issue.primaryButtonLabel ?? "尝试修复并重启"}
                          </button>
                        )}
                        {issue.alternativeFixes.map((alt, altIdx) => {
                          const altKey = `alt:${issue.ruleId}:${idx}:${altIdx}`;
                          return (
                            <button
                              key={altKey}
                              type="button"
                              disabled={busy}
                              onClick={() => handleExecuteFix(altKey, alt.action)}
                              className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-900 px-3.5 py-2 text-xs font-medium text-slate-200 hover:border-cyan-500/45 hover:bg-slate-800 disabled:opacity-50"
                            >
                              {executingKey === altKey ? (
                                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                              ) : (
                                <Wrench className="h-3.5 w-3.5 text-cyan-400" />
                              )}
                              {alt.label}
                            </button>
                          );
                        })}
                      </div>
                    )}

                    {/* Collapsible Evidence Snippet */}
                    {issue.evidenceSnippet.trim() !== "" && (
                      <div className="mt-3 border-t border-slate-800/80 pt-2.5">
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedEvidence((prev) => ({
                              ...prev,
                              [issue.ruleId]: !showEvidence,
                            }))
                          }
                          className="flex items-center gap-1 text-[11px] font-medium text-slate-400 hover:text-slate-200"
                        >
                          {showEvidence ? (
                            <ChevronUp className="h-3.5 w-3.5" />
                          ) : (
                            <ChevronDown className="h-3.5 w-3.5" />
                          )}
                          {showEvidence ? "收起日志" : "查看相关日志"}
                        </button>
                        {showEvidence && (
                          <pre className="mt-2 max-h-40 overflow-auto rounded-xl border border-slate-800 bg-slate-950 p-3 font-mono text-[11px] leading-relaxed text-rose-200/90 whitespace-pre-wrap break-all">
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
            <div className="rounded-2xl border border-slate-800 bg-slate-950/75 p-5">
              <div className="flex items-start gap-3">
                <ShieldAlert className="mt-0.5 h-5 w-5 shrink-0 text-amber-400" />
                <div>
                  <h3 className="text-sm font-semibold text-slate-100">未识别出具体原因</h3>
                  <p className="mt-1 text-xs leading-relaxed text-slate-400">
                    可以导出错误报告，或查看并上传日志寻求帮助。
                  </p>
                  {report.fallbackSuspectKeywords.length > 0 && (
                    <div className="mt-3 flex flex-wrap items-center gap-1.5">
                      <span className="text-[11px] text-slate-500">可能相关的模组或组件：</span>
                      {report.fallbackSuspectKeywords.map((kw) => (
                        <span
                          key={kw}
                          className="rounded-md border border-amber-500/35 bg-amber-500/10 px-2 py-0.5 font-mono text-[11px] text-amber-200"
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
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-slate-800 px-6 py-3.5">
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={handleExportZip}
              className="flex items-center gap-1.5 rounded-xl border border-cyan-500/40 bg-cyan-500/10 px-3 py-2 text-xs font-medium text-cyan-200 hover:bg-cyan-500/20 disabled:opacity-40"
            >
              {exportingZip ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <FileArchive className="h-3.5 w-3.5" />
              )}
              导出错误报告
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                onOpenLogs(report.instanceId);
                onClose();
              }}
              className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs font-medium text-slate-200 hover:bg-slate-800 disabled:opacity-40"
            >
              <Terminal className="h-3.5 w-3.5 text-emerald-400" />
              查看日志
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={handleRediagnose}
              className="flex items-center gap-1.5 rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-300 hover:bg-slate-800 disabled:opacity-40"
            >
              <RefreshCw className={`h-3.5 w-3.5 ${rediagnosing ? "animate-spin" : ""}`} />
              重新分析
            </button>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="rounded-xl border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800 disabled:opacity-40"
          >
            关闭
          </button>
        </div>
      </div>
    </div>
  );
}
