import { useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  Copy,
  ExternalLink,
  HelpCircle,
  KeyRound,
  Loader2,
  Save,
} from "lucide-react";

import { commands } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";

let globalMsLoginAttemptSeq = 0;

interface Props {
  msSource: string;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onChanged: () => Promise<void>;
}

export function MicrosoftLoginPanel({ msSource, busy, setBusy, onChanged }: Props) {
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const deviceChallenge = useUiStore((s) => s.msChallenge);
  const msPolling = useUiStore((s) => s.msPolling);
  const setDeviceChallenge = useUiStore((s) => s.setMsChallenge);
  const setMsPolling = useUiStore((s) => s.setMsPolling);
  const resetMsLogin = useUiStore((s) => s.resetMsLogin);

  const [customMsClientId, setCustomMsClientId] = useState("");
  const [msSavedHint, setMsSavedHint] = useState<string | null>(null);
  const [showMsGuide, setShowMsGuide] = useState(false);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const msConfigured = msSource !== "unconfigured";

  const handleOpenExternal = async (targetUrl: string) => {
    try {
      await commands.openExternalUrl(targetUrl);
    } catch (err) {
      showError(normalizeCommandError(err));
    }
  };

  const handleCopyText = async (key: string, value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedKey(key);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(
        () => setCopiedKey((prev) => (prev === key ? null : prev)),
        1800,
      );
    } catch {
      // Clipboard blocked
    }
  };

  const handleSaveMsClientId = async (value: string | null) => {
    setBusy(true);
    setMsSavedHint(null);
    try {
      await commands.setRuntimeMsClientId(value);
      setCustomMsClientId("");
      setMsSavedHint(value ? "Client ID 已保存" : "已清除 Client ID");
      await onChanged();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleCancelMicrosoft = async () => {
    globalMsLoginAttemptSeq += 1;
    resetMsLogin();
    setBusy(false);
    try {
      await commands.cancelMicrosoftLogin();
    } catch {
      // Ignore if already completed
    }
  };

  const handleStartMicrosoft = async () => {
    const attemptSeq = ++globalMsLoginAttemptSeq;
    setBusy(true);
    try {
      const challenge = await commands.startMicrosoftLogin(
        customMsClientId.trim() ? customMsClientId.trim() : null,
      );
      if (attemptSeq !== globalMsLoginAttemptSeq) return;
      setDeviceChallenge(challenge);
      setMsPolling(true);
      try {
        await commands.completeMicrosoftLogin(
          challenge.deviceCode,
          challenge.intervalSec,
          challenge.expiresInSec,
        );
        if (attemptSeq === globalMsLoginAttemptSeq) {
          resetMsLogin();
        }
        await onChanged();
      } catch (pollErr) {
        if (attemptSeq === globalMsLoginAttemptSeq) {
          resetMsLogin();
        }
        throw pollErr;
      }
    } catch (err) {
      if (attemptSeq !== globalMsLoginAttemptSeq) return;
      const normalized = normalizeCommandError(err);
      if (normalized.code !== "E_CANCELED") {
        showError(normalized);
      }
    } finally {
      if (attemptSeq === globalMsLoginAttemptSeq) {
        setMsPolling(false);
        setBusy(false);
      }
    }
  };

  return (
    <div className="mt-5 space-y-4">
      <div className="space-y-3 rounded-xl border border-slate-800 bg-slate-950 p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-medium text-slate-200">
            <KeyRound className="h-3.5 w-3.5 text-amber-400" />
            <span>
              Client ID：
              {msSource === "runtimeOverride" ? (
                <span className="ml-1 text-emerald-400">已配置</span>
              ) : msSource === "buildTimeEmbedded" ? (
                <span className="ml-1 text-emerald-400">已内置</span>
              ) : (
                <span className="ml-1 text-amber-300">未配置</span>
              )}
            </span>
          </div>
          <button
            type="button"
            onClick={() => setShowMsGuide((v) => !v)}
            className="flex items-center gap-1 rounded-lg border border-slate-800 bg-slate-900 px-2.5 py-1 text-[11px] text-cyan-300 hover:bg-slate-800"
          >
            <HelpCircle className="h-3.5 w-3.5" />
            配置说明
            {showMsGuide ? <ChevronUp className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />}
          </button>
        </div>

        {(!msConfigured || geekMode || showMsGuide) && (
          <div className="flex flex-wrap gap-2">
            <input
              type="text"
              value={customMsClientId}
              onChange={(e) => setCustomMsClientId(e.target.value)}
              placeholder="输入 Azure Client ID"
              className="min-w-0 flex-1 rounded-lg border border-slate-700 bg-slate-900 px-3 py-2 font-mono text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
            />
            <button
              type="button"
              disabled={busy || !customMsClientId.trim()}
              onClick={() => handleSaveMsClientId(customMsClientId.trim())}
              className="flex items-center gap-1 rounded-lg border border-emerald-500/40 bg-emerald-500/15 px-3 py-2 text-xs font-medium text-emerald-200 hover:bg-emerald-500/25 disabled:opacity-40"
            >
              <Save className="h-3.5 w-3.5" /> 保存
            </button>
            {msSource === "runtimeOverride" && (
              <button
                type="button"
                disabled={busy}
                onClick={() => handleSaveMsClientId(null)}
                className="rounded-lg border border-slate-700 bg-slate-900 px-3 py-2 text-xs text-slate-400 hover:text-rose-300"
              >
                清除
              </button>
            )}
          </div>
        )}

        {msSavedHint && <p className="text-[11px] text-emerald-400">✓ {msSavedHint}</p>}

        {showMsGuide && (
          <div className="space-y-2 rounded-lg border border-slate-800/80 bg-slate-900/70 p-3 text-[11.5px] leading-relaxed text-slate-300">
            <ol className="list-decimal space-y-1 pl-4 text-slate-300">
              <li>
                在 Azure Portal 注册应用，账户类型选含个人 Microsoft 账户，并开启公共客户端流。
              </li>
              <li>复制「应用程序 (客户端) ID」填入上方并保存。</li>
              <li>
                新应用需在 <code className="font-mono text-amber-300">aka.ms/mce-reviewappid</code>{" "}
                通过 Mojang 审核后方可使用。
              </li>
            </ol>
            <div className="flex flex-wrap gap-2 pt-1">
              <button
                type="button"
                onClick={() =>
                  handleOpenExternal(
                    "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
                  )
                }
                className="flex items-center gap-1 rounded-lg border border-cyan-500/35 bg-cyan-500/10 px-2.5 py-1.5 text-[11px] font-medium text-cyan-200 hover:bg-cyan-500/20"
              >
                Azure 应用注册 <ExternalLink className="h-3 w-3" />
              </button>
              <button
                type="button"
                onClick={() => handleOpenExternal("https://aka.ms/mce-reviewappid")}
                className="flex items-center gap-1 rounded-lg border border-amber-500/35 bg-amber-500/10 px-2.5 py-1.5 text-[11px] font-medium text-amber-200 hover:bg-amber-500/20"
              >
                Mojang 审核申请 <ExternalLink className="h-3 w-3" />
              </button>
            </div>
          </div>
        )}
      </div>

      {deviceChallenge ? (
        <div className="space-y-3 rounded-xl border border-emerald-500/40 bg-emerald-500/10 p-4">
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-emerald-200">
              请在浏览器中打开登录页并完成授权：
            </span>
            {msPolling ? (
              <div className="flex items-center gap-2">
                <span className="flex items-center gap-1 text-xs text-emerald-300">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" /> 等待授权...
                </span>
                <button
                  type="button"
                  onClick={handleCancelMicrosoft}
                  className="rounded-lg border border-rose-500/40 bg-rose-500/15 px-2.5 py-1 text-[11px] font-medium text-rose-200 hover:bg-rose-500/25"
                >
                  取消
                </button>
              </div>
            ) : (
              <button
                type="button"
                onClick={handleCancelMicrosoft}
                className="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-300 hover:bg-slate-800"
              >
                重新获取
              </button>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-2.5">
            <code className="rounded-xl bg-slate-950 px-4 py-2 font-mono text-xl font-bold tracking-widest text-emerald-300">
              {deviceChallenge.userCode}
            </code>
            <button
              type="button"
              onClick={() => handleOpenExternal(deviceChallenge.verificationUriComplete)}
              className="flex items-center gap-1 rounded-lg bg-emerald-500 px-3.5 py-2 text-xs font-semibold text-slate-950 hover:bg-emerald-400"
            >
              打开登录页 <ExternalLink className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => handleCopyText("code", deviceChallenge.userCode)}
              className="flex items-center gap-1 rounded-lg border border-emerald-500/40 px-3 py-2 text-xs text-emerald-200 hover:bg-emerald-500/20"
            >
              <Copy className="h-3.5 w-3.5" />
              {copiedKey === "code" ? "已复制" : "复制代码"}
            </button>
            <button
              type="button"
              onClick={() => handleCopyText("url", deviceChallenge.verificationUriComplete)}
              className="flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-xs text-slate-200 hover:bg-slate-800"
            >
              <Copy className="h-3.5 w-3.5" />
              {copiedKey === "url" ? "已复制" : "复制链接"}
            </button>
          </div>
          <p className="text-[11px] text-emerald-200/80">
            建议使用密码登录，邮箱一次性验证码可能导致失败。
          </p>
        </div>
      ) : (
        <button
          type="button"
          disabled={busy || msPolling || (!msConfigured && !customMsClientId.trim())}
          onClick={handleStartMicrosoft}
          className="flex items-center gap-2 rounded-xl bg-emerald-500 px-5 py-2.5 text-sm font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
        >
          {(busy || msPolling) && <Loader2 className="h-4 w-4 animate-spin" />}
          登录微软账号
        </button>
      )}
    </div>
  );
}
