import { useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { commands } from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import { normalizeCommandError, useUiStore } from "../../stores/uiStore";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { PlayerFaceAvatar } from "../mc-icons/PlayerFaceAvatar";

interface VanillaOfflineAnvilPaneProps {
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onCreatedOfflineAccount: () => Promise<void>;
}

export function VanillaOfflineAnvilPane({
  busy,
  setBusy,
  onCreatedOfflineAccount,
}: VanillaOfflineAnvilPaneProps) {
  const geekMode = useUiStore((s) => s.geekMode);
  const showError = useUiStore((s) => s.showError);
  const setPreviewSkinOverride = useCampStore((s) => s.setPreviewSkinOverride);

  const [username, setUsername] = useState("");
  const [slimArms, setSlimArms] = useState(false);
  const [initialSkinDataUrl, setInitialSkinDataUrl] = useState<string | null>(
    null,
  );
  const [initialSkinFileName, setInitialSkinFileName] = useState<string | null>(
    null,
  );
  const [customUuid, setCustomUuid] = useState("");

  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const defaultSteveQuery = useQuery({
    queryKey: ["account-skin-avatar", null],
    queryFn: () => commands.getAccountSkinAvatarCmd(null),
    staleTime: 300_000,
  });

  const pushLive3dPreview = (
    nextSkinUrl: string | null,
    nextSlim: boolean,
  ) => {
    const fallbackUrl = defaultSteveQuery.data?.skinDataUrl ?? null;
    const effectiveUrl = nextSkinUrl ?? fallbackUrl;
    if (effectiveUrl) {
      setPreviewSkinOverride({
        skinDataUrl: effectiveUrl,
        capeDataUrl: null,
        slimArms: nextSlim,
      });
    }
  };

  const handleFileChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setInitialSkinDataUrl(reader.result);
        setInitialSkinFileName(file.name);
        pushLive3dPreview(reader.result, slimArms);
      }
    };
    reader.readAsDataURL(file);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const clean = username.trim();
    if (!clean) return;

    setBusy(true);
    try {
      const created = await commands.createOfflineAccountCmd(
        clean,
        geekMode && customUuid.trim() ? customUuid.trim() : null,
      );
      if (initialSkinDataUrl || slimArms) {
        await commands.updateAccountLocalSkinCmd(
          created.id,
          initialSkinDataUrl,
          slimArms,
          false,
        );
      }
      setUsername("");
      setCustomUuid("");
      setInitialSkinDataUrl(null);
      setInitialSkinFileName(null);
      setPreviewSkinOverride(null);
      await onCreatedOfflineAccount();
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const previewFaceUrl =
    initialSkinDataUrl ?? defaultSteveQuery.data?.skinDataUrl ?? null;

  return (
    <form
      onMouseLeave={() => {
        if (!initialSkinDataUrl) setPreviewSkinOverride(null);
      }}
      onSubmit={(e) => void handleSubmit(e)}
      className="space-y-3.5"
    >
      <div className="flex items-center gap-2">
        <McSpriteIcon name="name_tag" size={18} />
        <span className="text-sm font-black text-[#1f1f1f]">离线登录</span>
      </div>

      {/* Authentic Anvil Name Tag Input Slot */}
      <div className="mc-slab-inset space-y-3 p-3.5">
        <div className="space-y-1.5">
          <label className="block text-xs font-black text-[#262626]">
            用户名
          </label>
          <div className="flex items-center gap-2.5">
            <PlayerFaceAvatar skinDataUrl={previewFaceUrl} size={36} />
            <input
              type="text"
              maxLength={16}
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="输入玩家名（1~16 字符）"
              className="mc-anvil-input min-w-0 flex-1 px-3 py-2 text-sm font-black"
            />
          </div>
        </div>

        {/* Arm Model Toggle & Optional Local PNG Skin */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 pt-1">
          <div className="flex items-center gap-1.5">
            <span className="text-xs font-black text-[#262626]">模型：</span>
            <button
              type="button"
              onClick={() => {
                setSlimArms(false);
                pushLive3dPreview(initialSkinDataUrl, false);
              }}
              className={`mc-chest-chip px-2.5 py-1 text-xs font-extrabold ${
                !slimArms ? "is-active" : ""
              }`}
            >
              Steve（宽臂）
            </button>
            <button
              type="button"
              onClick={() => {
                setSlimArms(true);
                pushLive3dPreview(initialSkinDataUrl, true);
              }}
              className={`mc-chest-chip px-2.5 py-1 text-xs font-extrabold ${
                slimArms ? "is-active" : ""
              }`}
            >
              Alex（细臂）
            </button>
          </div>

          <div className="flex items-center gap-1.5">
            <input
              ref={fileInputRef}
              type="file"
              accept="image/png"
              className="hidden"
              onChange={handleFileChange}
            />
            <button
              type="button"
              disabled={busy}
              onClick={() => fileInputRef.current?.click()}
              className="mc-chest-btn inline-flex items-center gap-1 px-2.5 py-1 text-xs font-extrabold"
            >
              <McSpriteIcon name="armor_stand" size={14} />
              <span>
                {initialSkinFileName ? "重选皮肤" : "选择本地皮肤（可选）"}
              </span>
            </button>
            {initialSkinDataUrl && (
              <button
                type="button"
                onClick={() => {
                  setInitialSkinDataUrl(null);
                  setInitialSkinFileName(null);
                  setPreviewSkinOverride(null);
                }}
                className="mc-chest-btn px-2 py-1 text-xs font-extrabold"
              >
                清除
              </button>
            )}
          </div>
        </div>

        {initialSkinFileName && (
          <div className="truncate text-[11px] font-bold text-[#2a641c]">
            已选皮肤：{initialSkinFileName}
          </div>
        )}

        {geekMode && (
          <div className="space-y-1 pt-1">
            <label className="block text-xs font-black text-[#262626]">
              自定义 UUID（可选）
            </label>
            <input
              type="text"
              value={customUuid}
              onChange={(e) => setCustomUuid(e.target.value)}
              placeholder="留空按标准离线规则自动生成"
              className="mc-anvil-input w-full px-3 py-1.5 font-mono text-xs font-bold"
            />
          </div>
        )}

        <div className="pt-1">
          <button
            type="submit"
            disabled={busy || !username.trim()}
            className="mc-btn-launch inline-flex items-center gap-1.5 px-5 py-2 text-xs font-black disabled:opacity-50"
          >
            <McSpriteIcon name="name_tag" size={15} />
            <span>{busy ? "正在添加..." : "添加账号"}</span>
          </button>
        </div>
      </div>
    </form>
  );
}
