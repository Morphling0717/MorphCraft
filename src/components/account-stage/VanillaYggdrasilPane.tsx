import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";

import {
  commands,
  type YggdrasilProfileOption,
  type YggdrasilServerDto,
} from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { PlayerFaceAvatar } from "../mc-icons/PlayerFaceAvatar";

export const LITTLESKIN_URL = "https://littleskin.cn/api/yggdrasil/";

function deriveSkinWebOrigin(apiRoot: string): string | null {
  try {
    const u = new URL(apiRoot);
    return `${u.protocol}//${u.host}`;
  } catch {
    return null;
  }
}

function YggProfileCharacterCard({
  apiRoot,
  profile,
  disabled,
  onSelect,
}: {
  apiRoot: string;
  profile: YggdrasilProfileOption;
  disabled: boolean;
  onSelect: (p: YggdrasilProfileOption) => void;
}) {
  const setPreviewSkinOverride = useCampStore((s) => s.setPreviewSkinOverride);
  const skinQuery = useQuery({
    queryKey: ["ygg-profile-preview", apiRoot, profile.id],
    queryFn: () =>
      commands.previewYggdrasilProfileSkinCmd(
        apiRoot,
        profile.id,
        profile.name,
      ),
    staleTime: 180_000,
  });

  return (
    <button
      type="button"
      disabled={disabled}
      onMouseEnter={() => {
        if (skinQuery.data) {
          setPreviewSkinOverride({
            skinDataUrl: skinQuery.data.skinDataUrl,
            capeDataUrl: skinQuery.data.capeDataUrl ?? null,
            slimArms: skinQuery.data.slimArms,
          });
        }
      }}
      onClick={() => onSelect(profile)}
      className="mc-account-slot-row flex items-center gap-2.5 px-3 py-2 text-left disabled:opacity-50"
    >
      <PlayerFaceAvatar
        skinDataUrl={skinQuery.data?.skinDataUrl ?? null}
        size={34}
      />
      <div className="min-w-0">
        <div className="truncate text-xs font-black text-[#1a1a1a]">
          {profile.name}
        </div>
        <div className="font-mono text-[10px] font-bold text-[#4a4a4a]">
          {profile.id.slice(0, 8)}...
        </div>
      </div>
    </button>
  );
}

interface VanillaYggdrasilPaneProps {
  servers: readonly YggdrasilServerDto[] | undefined;
  serversLoaded: boolean;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onAuthenticated: () => Promise<void>;
}

export function VanillaYggdrasilPane({
  servers,
  serversLoaded,
  busy,
  setBusy,
  onAuthenticated,
}: VanillaYggdrasilPaneProps) {
  const showError = useUiStore((s) => s.showError);
  const setPreviewSkinOverride = useCampStore((s) => s.setPreviewSkinOverride);

  const [selectedApiRoot, setSelectedApiRoot] =
    useState<string>(LITTLESKIN_URL);
  const [showAddServerInput, setShowAddServerInput] = useState(false);
  const [serverDraft, setServerDraft] = useState("");
  const [yggIdentifier, setYggIdentifier] = useState("");
  const [yggPassword, setYggPassword] = useState("");
  const [pendingProfiles, setPendingProfiles] = useState<{
    apiRoot: string;
    sessionKey: string;
    profiles: YggdrasilProfileOption[];
  } | null>(null);

  useEffect(() => {
    if (!serversLoaded || !servers || servers.length === 0) return;
    if (
      selectedApiRoot !== LITTLESKIN_URL &&
      !servers.some((s) => s.apiRoot === selectedApiRoot)
    ) {
      const first = servers[0];
      if (first) setSelectedApiRoot(first.apiRoot);
    }
  }, [selectedApiRoot, servers, serversLoaded]);

  const handleDiscoverServer = async (raw: string): Promise<string | null> => {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    setBusy(true);
    try {
      const srv = await commands.discoverYggdrasilServer(trimmed);
      setSelectedApiRoot(srv.apiRoot);
      setServerDraft("");
      setShowAddServerInput(false);
      await onAuthenticated();
      return srv.apiRoot;
    } catch (err) {
      showError(normalizeCommandError(err));
      return null;
    } finally {
      setBusy(false);
    }
  };

  const handlePasteServerLink = async () => {
    try {
      const text = (await navigator.clipboard.readText()).trim();
      if (!text) {
        setShowAddServerInput(true);
        return;
      }
      await handleDiscoverServer(text);
    } catch {
      setShowAddServerInput(true);
    }
  };

  const handleLogin = async () => {
    if (!yggIdentifier.trim() || !yggPassword) return;
    setBusy(true);
    try {
      let targetRoot = selectedApiRoot;
      if (
        !servers?.some((s) => s.apiRoot === targetRoot) &&
        targetRoot.trim()
      ) {
        const srv = await commands.discoverYggdrasilServer(targetRoot);
        targetRoot = srv.apiRoot;
        setSelectedApiRoot(srv.apiRoot);
      }
      const res = await commands.loginYggdrasil(
        targetRoot,
        yggIdentifier.trim(),
        yggPassword,
      );
      if (res.state === "needsProfileSelection") {
        setPendingProfiles({
          apiRoot: res.apiRoot,
          sessionKey: res.pendingSessionKey,
          profiles: res.profiles,
        });
      } else {
        setYggPassword("");
        setPendingProfiles(null);
        await onAuthenticated();
      }
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePickProfile = async (profile: YggdrasilProfileOption) => {
    if (!pendingProfiles) return;
    setBusy(true);
    try {
      await commands.selectYggdrasilProfile(
        pendingProfiles.sessionKey,
        profile.id,
        profile.name,
      );
      setPreviewSkinOverride(null);
      setPendingProfiles(null);
      setYggPassword("");
      await onAuthenticated();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const hasLittleSkin = Boolean(
    servers?.some((s) => s.apiRoot.toLowerCase().includes("littleskin.cn")),
  );
  const webOrigin = deriveSkinWebOrigin(selectedApiRoot);

  return (
    <div className="space-y-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <McSpriteIcon name="armor_stand" size={18} />
          <span className="text-sm font-black text-[#1f1f1f]">外置登录</span>
        </div>

        {webOrigin && (
          <button
            type="button"
            onClick={() =>
              void commands.openExternalUrl(webOrigin).catch(() => {})
            }
            className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-[11px] font-extrabold"
          >
            <span>打开皮肤站网页</span>
            <ExternalLink className="h-3 w-3" />
          </button>
        )}
      </div>

      {/* Skin Station Chips & Add/Paste Bar */}
      <div className="mc-slab-inset space-y-2.5 p-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-black text-[#262626]">皮肤站</span>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handlePasteServerLink()}
              className="mc-chest-btn px-2 py-0.5 text-[11px] font-extrabold"
            >
              粘贴链接
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => setShowAddServerInput((v) => !v)}
              className="mc-chest-btn px-2 py-0.5 text-[11px] font-extrabold"
            >
              {showAddServerInput ? "收起" : "+ 添加皮肤站"}
            </button>
          </div>
        </div>

        <div className="flex flex-wrap gap-1.5">
          {!hasLittleSkin && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleDiscoverServer(LITTLESKIN_URL)}
              className={`mc-chest-chip px-2.5 py-1 text-xs font-extrabold ${
                selectedApiRoot === LITTLESKIN_URL ? "is-active" : ""
              }`}
            >
              LittleSkin
            </button>
          )}

          {servers?.map((srv) => {
            const active = selectedApiRoot === srv.apiRoot;
            return (
              <div
                key={srv.apiRoot}
                className={`mc-chest-chip inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-extrabold ${
                  active ? "is-active" : ""
                }`}
              >
                <button
                  type="button"
                  onClick={() => setSelectedApiRoot(srv.apiRoot)}
                  className="font-extrabold"
                >
                  {srv.serverName}
                </button>
                <button
                  type="button"
                  disabled={busy}
                  title="移除该皮肤站"
                  onClick={async () => {
                    setBusy(true);
                    try {
                      await commands.deleteYggdrasilServer(srv.apiRoot);
                      if (selectedApiRoot === srv.apiRoot) {
                        const nextSrv = servers.find(
                          (s) => s.apiRoot !== srv.apiRoot,
                        );
                        setSelectedApiRoot(
                          nextSrv?.apiRoot ?? LITTLESKIN_URL,
                        );
                      }
                      await onAuthenticated();
                    } catch (err) {
                      showError(normalizeCommandError(err));
                    } finally {
                      setBusy(false);
                    }
                  }}
                  className="ml-0.5 opacity-75 hover:opacity-100"
                >
                  ×
                </button>
              </div>
            );
          })}
        </div>

        {showAddServerInput && (
          <div className="flex flex-wrap gap-1.5 pt-1">
            <input
              type="text"
              value={serverDraft}
              onChange={(e) => setServerDraft(e.target.value)}
              placeholder="输入皮肤站地址或拖入网页「拖拽到启动器」按钮"
              className="mc-anvil-input min-w-0 flex-1 px-2.5 py-1.5 font-mono text-xs font-bold"
            />
            <button
              type="button"
              disabled={busy || !serverDraft.trim()}
              onClick={() => void handleDiscoverServer(serverDraft)}
              className="mc-chest-btn mc-chest-btn-primary px-3 py-1.5 text-xs font-extrabold"
            >
              添加
            </button>
          </div>
        )}
      </div>

      {/* Credentials Form */}
      <form
        className="mc-slab-inset space-y-3 p-3.5"
        onSubmit={(e) => {
          e.preventDefault();
          void handleLogin();
        }}
      >
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          <div className="space-y-1">
            <label className="block text-xs font-black text-[#262626]">
              邮箱或用户名
            </label>
            <input
              type="text"
              value={yggIdentifier}
              onChange={(e) => setYggIdentifier(e.target.value)}
              placeholder="输入皮肤站账号"
              className="mc-anvil-input w-full px-3 py-1.5 text-xs font-bold"
            />
          </div>

          <div className="space-y-1">
            <label className="block text-xs font-black text-[#262626]">
              密码
            </label>
            <input
              type="password"
              value={yggPassword}
              onChange={(e) => setYggPassword(e.target.value)}
              placeholder="输入密码"
              className="mc-anvil-input w-full px-3 py-1.5 text-xs font-bold"
            />
          </div>
        </div>

        <button
          type="submit"
          disabled={busy || !yggIdentifier.trim() || !yggPassword}
          className="mc-btn-launch inline-flex items-center gap-1.5 px-5 py-2 text-xs font-black disabled:opacity-50"
        >
          <span>{busy ? "正在登录..." : "登录"}</span>
        </button>
      </form>

      {/* Multi-Profile Character Selector with Live 2D Faces & 3D Hover Preview */}
      {pendingProfiles && (
        <div
          onMouseLeave={() => setPreviewSkinOverride(null)}
          className="mc-slab-inset space-y-2.5 p-3"
        >
          <div className="text-xs font-black text-[#262626]">
            选择要添加的角色（共 {pendingProfiles.profiles.length} 个）
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {pendingProfiles.profiles.map((prof) => (
              <YggProfileCharacterCard
                key={prof.id}
                apiRoot={pendingProfiles.apiRoot}
                profile={prof}
                disabled={busy}
                onSelect={(p) => void handlePickProfile(p)}
              />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
