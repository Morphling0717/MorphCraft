import { useRef, useState } from "react";

import type {
  AccountDto_Serialize,
  AccountSkinAvatarDto,
} from "../../bindings";
import { McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { PlayerFaceAvatar } from "../mc-icons/PlayerFaceAvatar";

export function formatAccountTypeBadge(accountType: string): {
  label: string;
  bg: string;
} {
  switch (accountType) {
    case "microsoft":
      return { label: "微软正版", bg: "#2b79a8" };
    case "yggdrasil":
      return { label: "外置登录", bg: "#6f4ea8" };
    default:
      return { label: "离线", bg: "#3c8527" };
  }
}

export function formatYggServerLabel(apiRoot: string | null): string | null {
  if (!apiRoot) return null;
  if (apiRoot.toLowerCase().includes("littleskin.cn")) return "LittleSkin";
  try {
    return new URL(apiRoot).host;
  } catch {
    return apiRoot;
  }
}

interface ActiveAccountWardrobeBoxProps {
  activeAccount: AccountDto_Serialize | null;
  activeSkin: AccountSkinAvatarDto | undefined;
  dropHighlighted: boolean;
  busy: boolean;
  onUploadLocalSkinBase64: (dataUrl: string) => void;
  onToggleArmModel: () => void;
  onRefreshRemoteSkin: () => void;
  onRestoreDefaultSkin: () => void;
  onCopyUuid: (uuid: string) => void;
  copiedUuid: boolean;
  boxRef: React.RefObject<HTMLDivElement | null>;
}

export function ActiveAccountWardrobeBox({
  activeAccount,
  activeSkin,
  dropHighlighted,
  busy,
  onUploadLocalSkinBase64,
  onToggleArmModel,
  onRefreshRemoteSkin,
  onRestoreDefaultSkin,
  onCopyUuid,
  copiedUuid,
  boxRef,
}: ActiveAccountWardrobeBoxProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [lookOffset, setLookOffset] = useState({ x: 0, y: 0 });

  const badge = activeAccount
    ? formatAccountTypeBadge(activeAccount.accountType)
    : { label: "未登录", bg: "#8b6914" };
  const serverLabel = activeAccount
    ? formatYggServerLabel(activeAccount.yggdrasilApiRoot)
    : null;
  const isRemoteAccount =
    activeAccount?.accountType === "microsoft" ||
    activeAccount?.accountType === "yggdrasil";
  const slimArms = activeSkin?.slimArms ?? false;
  const hasCustomSkin = activeSkin?.hasCustomSkin ?? false;

  const handleFilePicked = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        onUploadLocalSkinBase64(reader.result);
      }
    };
    reader.readAsDataURL(file);
  };

  return (
    <div
      ref={boxRef}
      onMouseMove={(e) => {
        const rect = e.currentTarget.getBoundingClientRect();
        const nx = ((e.clientX - rect.left) / Math.max(1, rect.width) - 0.5) * 5;
        const ny = ((e.clientY - rect.top) / Math.max(1, rect.height) - 0.5) * 4;
        setLookOffset({ x: Math.round(nx), y: Math.round(ny) });
      }}
      onMouseLeave={() => setLookOffset({ x: 0, y: 0 })}
      className="mc-slab-inset p-3"
    >
      <div className="mb-1.5 flex items-center justify-between">
        <span className="text-[11px] font-black text-[#262626]">当前账号</span>
        {activeAccount && (
          <button
            type="button"
            onClick={() => onCopyUuid(activeAccount.uuid)}
            title="点击复制 UUID"
            className="font-mono text-[10px] font-bold text-[#4a4a4a] hover:text-black"
          >
            {copiedUuid
              ? "已复制 UUID"
              : `UUID: ${activeAccount.uuid.slice(0, 8)}...`}
          </button>
        )}
      </div>

      <div className="flex items-center gap-3">
        {/* Authentic inventory.png #000000 Recessed Character Window */}
        <div
          className={`mc-inv-black-box flex h-[78px] w-[72px] shrink-0 items-center justify-center ${
            dropHighlighted ? "is-drop-ready" : ""
          }`}
          title={
            activeAccount
              ? "可将下方账号拖入此处切换，或直接将皮肤 PNG 拖入窗口换肤"
              : "当前未添加账号"
          }
        >
          <div
            style={{
              transform: `translate3d(${lookOffset.x}px, ${lookOffset.y}px, 0)`,
              transition: "transform 90ms ease-out",
            }}
          >
            <PlayerFaceAvatar
              skinDataUrl={activeSkin?.skinDataUrl ?? null}
              size={52}
            />
          </div>
        </div>

        {/* Right Identity & Skin Quick Actions */}
        <div className="min-w-0 flex-1 space-y-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="truncate text-sm font-black text-[#1a1a1a]">
              {activeAccount?.username ?? "未添加账号"}
            </span>
            <span
              className="shrink-0 border border-black px-1.5 py-0.5 text-[10px] font-extrabold text-white"
              style={{ backgroundColor: badge.bg }}
            >
              {badge.label}
            </span>
            {serverLabel && (
              <span className="shrink-0 border border-[#555555] bg-[#d8d8d8] px-1.5 py-0.5 text-[10px] font-extrabold text-[#262626]">
                {serverLabel}
              </span>
            )}
          </div>

          {activeAccount ? (
            <div className="flex flex-wrap items-center gap-1.5">
              <input
                ref={fileInputRef}
                type="file"
                accept="image/png"
                className="hidden"
                onChange={handleFilePicked}
              />

              <button
                type="button"
                disabled={busy}
                onClick={() => fileInputRef.current?.click()}
                className="mc-chest-btn inline-flex items-center gap-1 px-2 py-1 text-[11px] font-extrabold"
              >
                <McSpriteIcon name="armor_stand" size={13} />
                <span>更换皮肤</span>
              </button>

              <button
                type="button"
                disabled={busy}
                onClick={onToggleArmModel}
                title="切换宽臂 (Steve) 与细臂 (Alex) 模型"
                className="mc-chest-btn px-2 py-1 text-[11px] font-extrabold"
              >
                {slimArms ? "细臂 (Alex)" : "宽臂 (Steve)"}
              </button>

              {isRemoteAccount && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={onRefreshRemoteSkin}
                  title="重新从正版或皮肤站同步最新皮肤与披风"
                  className="mc-chest-btn px-2 py-1 text-[11px] font-extrabold"
                >
                  刷新皮肤
                </button>
              )}

              {hasCustomSkin && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={onRestoreDefaultSkin}
                  className="mc-chest-btn px-2 py-1 text-[11px] font-extrabold"
                >
                  恢复原皮肤
                </button>
              )}
            </div>
          ) : (
            <p className="text-xs font-bold text-[#4a4a4a]">
              在右侧选择登录方式添加第一个账号
            </p>
          )}
        </div>
      </div>
    </div>
  );
}
