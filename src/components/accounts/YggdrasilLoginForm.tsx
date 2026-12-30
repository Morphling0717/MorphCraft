import { useEffect, useRef, useState } from "react";
import { ClipboardPaste, Loader2 } from "lucide-react";

import {
  commands,
  type YggdrasilProfileOption,
  type YggdrasilServerDto,
} from "../../bindings";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";

export const LITTLESKIN_URL = "https://littleskin.cn/api/yggdrasil/";

interface Props {
  servers: YggdrasilServerDto[] | undefined;
  serversLoaded: boolean;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onChanged: () => Promise<void>;
}

export function YggdrasilLoginForm({
  servers,
  serversLoaded,
  busy,
  setBusy,
  onChanged,
}: Props) {
  const showError = useUiStore((s) => s.showError);

  const [serverInput, setServerInput] = useState(LITTLESKIN_URL);
  const [selectedApiRoot, setSelectedApiRoot] = useState<string>(LITTLESKIN_URL);
  const [yggIdentifier, setYggIdentifier] = useState("");
  const [yggPassword, setYggPassword] = useState("");
  const [pendingProfiles, setPendingProfiles] = useState<{
    sessionKey: string;
    profiles: YggdrasilProfileOption[];
  } | null>(null);

  const autoSeededLittleSkinRef = useRef(false);

  // Auto-discover default LittleSkin server once on fresh install when switching to Yggdrasil tab
  useEffect(() => {
    if (!serversLoaded || autoSeededLittleSkinRef.current) return;
    if (servers && servers.length === 0) {
      autoSeededLittleSkinRef.current = true;
      void commands
        .discoverYggdrasilServer(LITTLESKIN_URL)
        .then((srv) => {
          setSelectedApiRoot(srv.apiRoot);
          setServerInput(srv.apiRoot);
          return onChanged();
        })
        .catch(() => {
          // Silent fallback when offline so fresh offline installs never pop an error modal
        });
    } else if (servers && servers.length > 0) {
      autoSeededLittleSkinRef.current = true;
      if (!servers.some((s) => s.apiRoot === selectedApiRoot)) {
        const first = servers[0];
        if (first) {
          setSelectedApiRoot(first.apiRoot);
          setServerInput(first.apiRoot);
        }
      }
    }
  }, [servers, serversLoaded, selectedApiRoot, onChanged]);

  const handleDiscoverServer = async (raw: string): Promise<string | null> => {
    if (!raw.trim()) return null;
    setBusy(true);
    try {
      const srv = await commands.discoverYggdrasilServer(raw.trim());
      setSelectedApiRoot(srv.apiRoot);
      setServerInput(srv.apiRoot);
      await onChanged();
      return srv.apiRoot;
    } catch (err) {
      showError(normalizeCommandError(err));
      return null;
    } finally {
      setBusy(false);
    }
  };

  const handlePasteClipboardServer = async () => {
    try {
      const text = (await navigator.clipboard.readText()).trim();
      if (!text) {
        showError({
          code: "E_VALIDATION",
          title: "剪贴板为空",
          message: "剪贴板中没有皮肤站链接。",
          suggestion: "请先复制皮肤站链接后再试。",
          technicalDetail: null,
          recoverable: true,
        });
        return;
      }
      setServerInput(text);
      await handleDiscoverServer(text);
    } catch (err) {
      showError({
        code: "E_VALIDATION",
        title: "无法读取剪贴板",
        message: "请直接把链接粘贴到上方输入框中。",
        suggestion: null,
        technicalDetail: err instanceof Error ? err.message : String(err),
        recoverable: true,
      });
    }
  };

  const handleLoginYggdrasil = async () => {
    if (!yggIdentifier.trim() || !yggPassword) return;
    setBusy(true);
    try {
      let targetRoot = selectedApiRoot;
      const trimmedInput = serverInput.trim();
      if (trimmedInput && trimmedInput !== selectedApiRoot) {
        const matched = servers?.find((s) => s.apiRoot === trimmedInput);
        if (matched) {
          targetRoot = matched.apiRoot;
          setSelectedApiRoot(matched.apiRoot);
        } else {
          const srv = await commands.discoverYggdrasilServer(trimmedInput);
          targetRoot = srv.apiRoot;
          setSelectedApiRoot(srv.apiRoot);
          setServerInput(srv.apiRoot);
          await onChanged();
        }
      }
      if (!targetRoot) return;

      const res = await commands.loginYggdrasil(targetRoot, yggIdentifier.trim(), yggPassword);
      if (res.state === "needsProfileSelection") {
        setPendingProfiles({
          sessionKey: res.pendingSessionKey,
          profiles: res.profiles,
        });
      } else {
        setYggPassword("");
        setPendingProfiles(null);
        await onChanged();
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSelectProfile = async (profile: YggdrasilProfileOption) => {
    if (!pendingProfiles) return;
    setBusy(true);
    try {
      await commands.selectYggdrasilProfile(pendingProfiles.sessionKey, profile.id, profile.name);
      setPendingProfiles(null);
      setYggPassword("");
      await onChanged();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mt-5 space-y-5">
      <div className="space-y-2">
        <input
          type="text"
          value={serverInput}
          onChange={(e) => setServerInput(e.target.value)}
          placeholder="输入认证服务器地址（如 LittleSkin）"
          className="w-full rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-emerald-500 focus:outline-none"
        />
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleDiscoverServer(serverInput)}
            className="rounded-xl border border-emerald-500/40 bg-emerald-500/15 px-3.5 py-1.5 text-xs font-medium text-emerald-200 hover:bg-emerald-500/25"
          >
            添加服务器
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handlePasteClipboardServer()}
            className="flex items-center gap-1 rounded-xl border border-cyan-500/35 bg-cyan-500/10 px-3 py-1.5 text-xs font-medium text-cyan-200 hover:bg-cyan-500/20"
          >
            <ClipboardPaste className="h-3.5 w-3.5" />
            粘贴链接
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleDiscoverServer(LITTLESKIN_URL)}
            className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
          >
            LittleSkin
          </button>
        </div>
      </div>

      {servers && servers.length > 0 && (
        <div className="space-y-1.5">
          <label className="text-xs text-slate-400">认证服务器</label>
          <div className="flex flex-wrap gap-2">
            {servers.map((srv) => (
              <div
                key={srv.apiRoot}
                className={`flex items-center gap-2 rounded-xl border px-3 py-1.5 text-xs ${
                  selectedApiRoot === srv.apiRoot
                    ? "border-emerald-500 bg-emerald-500/15 text-emerald-200"
                    : "border-slate-800 bg-slate-950 text-slate-300"
                }`}
              >
                <button
                  type="button"
                  onClick={() => {
                    setSelectedApiRoot(srv.apiRoot);
                    setServerInput(srv.apiRoot);
                  }}
                  className="font-medium"
                >
                  {srv.serverName}
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={async () => {
                    setBusy(true);
                    try {
                      await commands.deleteYggdrasilServer(srv.apiRoot);
                      if (selectedApiRoot === srv.apiRoot) {
                        const nextSrv = servers.find((s) => s.apiRoot !== srv.apiRoot);
                        setSelectedApiRoot(nextSrv?.apiRoot ?? "");
                        setServerInput(nextSrv?.apiRoot ?? "");
                      }
                      await onChanged();
                    } catch (err) {
                      showError(normalizeCommandError(err));
                    } finally {
                      setBusy(false);
                    }
                  }}
                  className="text-slate-500 hover:text-rose-400 disabled:opacity-40"
                  title="删除服务器"
                >
                  ×
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          void handleLoginYggdrasil();
        }}
      >
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <input
            type="text"
            value={yggIdentifier}
            onChange={(e) => setYggIdentifier(e.target.value)}
            placeholder="邮箱或用户名"
            className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100"
          />
          <input
            type="password"
            value={yggPassword}
            onChange={(e) => setYggPassword(e.target.value)}
            placeholder="密码"
            className="rounded-xl border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100"
          />
        </div>

        <button
          type="submit"
          disabled={busy || !yggIdentifier.trim() || !yggPassword}
          className="flex items-center gap-2 rounded-xl bg-emerald-500 px-5 py-2 text-sm font-semibold text-slate-950 hover:bg-emerald-400 disabled:opacity-40"
        >
          {busy && <Loader2 className="h-4 w-4 animate-spin" />}
          登录
        </button>
      </form>

      {pendingProfiles && (
        <div className="rounded-xl border border-amber-500/35 bg-amber-500/10 p-4">
          <p className="text-xs font-semibold text-amber-200">请选择角色：</p>
          <div className="mt-2.5 flex flex-wrap gap-2">
            {pendingProfiles.profiles.map((p) => (
              <button
                key={p.id}
                type="button"
                disabled={busy}
                onClick={() => handleSelectProfile(p)}
                className="rounded-lg border border-amber-400/40 bg-slate-950 px-3 py-1.5 text-xs font-medium text-amber-100 hover:bg-amber-500/20 disabled:opacity-40"
              >
                {p.name}
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
