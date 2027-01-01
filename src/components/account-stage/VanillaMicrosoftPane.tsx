import { useEffect, useRef, useState } from "react";
import { ExternalLink } from "lucide-react";

import { commands } from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";

let globalMsLoginAttemptSeq = 0;

interface VanillaMicrosoftPaneProps {
  msSource: string;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onAuthenticated: () => Promise<void>;
}

export function VanillaMicrosoftPane({
  msSource,
  busy,
  setBusy,
  onAuthenticated,
}: VanillaMicrosoftPaneProps) {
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
      setMsSavedHint(value ? "Client ID 已保存" : "已恢复默认");
      await onAuthenticated();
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
      void handleCopyText("code", challenge.userCode);
      void commands
        .openExternalUrl(challenge.verificationUriComplete)
        .catch(() => {});
      try {
        await commands.completeMicrosoftLogin(
          challenge.deviceCode,
          challenge.intervalSec,
          challenge.expiresInSec,
        );
        if (attemptSeq === globalMsLoginAttemptSeq) {
          resetMsLogin();
        }
        await onAuthenticated();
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
    <div className="space-y-3.5">
      <div className="flex items-center gap-2">
        <McSpriteIcon name="diamond" size={18} />
        <span className="text-sm font-black text-[#1f1f1f]">微软正版登录</span>
      </div>

      {(!msConfigured || geekMode) && (
        <div className="mc-slab-inset space-y-2.5 p-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="font-extrabold text-[#262626]">
              Client ID：
              {msSource === "runtimeOverride"
                ? "已自定义"
                : msSource === "buildTimeEmbedded"
                  ? "已内置"
                  : "未配置"}
            </span>
            <button
              type="button"
              onClick={() => setShowMsGuide((v) => !v)}
              className="mc-chest-btn px-2 py-0.5 text-[11px] font-extrabold"
            >
              {showMsGuide ? "收起说明" : "配置说明"}
            </button>
          </div>

          <div className="flex flex-wrap gap-1.5">
            <input
              type="text"
              value={customMsClientId}
              onChange={(e) => setCustomMsClientId(e.target.value)}
              placeholder="输入自定义 Azure Client ID"
              className="mc-anvil-input min-w-0 flex-1 px-2.5 py-1.5 font-mono text-xs font-bold"
            />
            <button
              type="button"
              disabled={busy || !customMsClientId.trim()}
              onClick={() => void handleSaveMsClientId(customMsClientId.trim())}
              className="mc-chest-btn mc-chest-btn-primary px-3 py-1.5 text-xs font-extrabold"
            >
              保存
            </button>
            {msSource === "runtimeOverride" && (
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleSaveMsClientId(null)}
                className="mc-chest-btn px-2.5 py-1.5 text-xs font-extrabold"
              >
                恢复默认
              </button>
            )}
          </div>

          {msSavedHint && (
            <p className="text-[11px] font-extrabold text-[#2a641c]">
              {msSavedHint}
            </p>
          )}

          {showMsGuide && (
            <div className="space-y-2 border-t border-[#8b8b8b] pt-2 text-[11px] font-bold text-[#333333]">
              <ol className="list-decimal space-y-1 pl-4">
                <li>
                  在 Azure Portal 注册应用（选含个人 Microsoft 账户，开启公共客户端流）。
                </li>
                <li>复制「应用程序 (客户端) ID」填入上方保存。</li>
                <li>
                  新应用需在 <code className="font-mono">aka.ms/mce-reviewappid</code>{" "}
                  通过 Mojang 白名单审核后生效。
                </li>
              </ol>
              <div className="flex flex-wrap gap-1.5">
                <button
                  type="button"
                  onClick={() =>
                    void handleOpenExternal(
                      "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
                    )
                  }
                  className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
                >
                  <span>Azure 应用注册</span>
                  <ExternalLink className="h-3 w-3" />
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void handleOpenExternal("https://aka.ms/mce-reviewappid")
                  }
                  className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
                >
                  <span>Mojang 审核申请</span>
                  <ExternalLink className="h-3 w-3" />
                </button>
              </div>
            </div>
          )}
        </div>
      )}

      {deviceChallenge ? (
        <div className="mc-ms-code-plaque space-y-3 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
            <span className="font-bold text-[#e5e5e5]">
              代码已复制，请在打开的网页按 Ctrl+V 粘贴并完成登录
            </span>
            <button
              type="button"
              onClick={() => void handleCancelMicrosoft()}
              className="mc-btn-3d mc-btn-danger-3d px-2.5 py-0.5 text-[11px] font-extrabold"
            >
              {msPolling ? "取消" : "重新获取"}
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2.5">
            <code className="border-2 border-[#555555] bg-black px-4 py-2 font-mono text-xl font-black tracking-widest text-[#55ff55] select-all">
              {deviceChallenge.userCode}
            </code>

            <button
              type="button"
              onClick={() =>
                void handleOpenExternal(
                  deviceChallenge.verificationUriComplete,
                )
              }
              className="mc-btn-launch inline-flex items-center gap-1.5 px-3.5 py-2 text-xs font-black"
            >
              <span>打开登录页</span>
              <ExternalLink className="h-3.5 w-3.5" />
            </button>

            <button
              type="button"
              onClick={() =>
                void handleCopyText("code", deviceChallenge.userCode)
              }
              className="mc-btn-3d px-3 py-2 text-xs font-extrabold"
            >
              {copiedKey === "code" ? "已复制" : "复制代码"}
            </button>

            <button
              type="button"
              onClick={() =>
                void handleCopyText(
                  "url",
                  deviceChallenge.verificationUriComplete,
                )
              }
              className="mc-btn-3d px-3 py-2 text-xs font-extrabold"
            >
              {copiedKey === "url" ? "已复制" : "复制链接"}
            </button>
          </div>

          {msPolling && (
            <div className="space-y-1">
              <div className="mc-xp-bar">
                <div
                  className="mc-xp-bar-fill animate-pulse"
                  style={{ width: "68%" }}
                />
              </div>
              <div className="text-[11px] font-bold text-[#a3e635]">
                等待网页授权完成...
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="mc-slab-inset space-y-3 p-4">
          <button
            type="button"
            disabled={
              busy ||
              msPolling ||
              (!msConfigured && !customMsClientId.trim())
            }
            onClick={() => void handleStartMicrosoft()}
            className="mc-btn-launch inline-flex items-center gap-2 px-5 py-2.5 text-sm font-black disabled:opacity-50"
          >
            <McSpriteIcon name="diamond" size={16} />
            <span>
              {busy || msPolling ? "正在请求登录码..." : "登录微软账号"}
            </span>
          </button>
        </div>
      )}
    </div>
  );
}
