import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import {
  commands,
  type AccountDto_Serialize,
  type AccountSkinAvatarDto,
} from "../../bindings";
import { computeHeroZoneLayout } from "../../camp-ui/campLayout";
import { useCampStore } from "../../stores/campStore";
import { AccountSkinFaceById } from "../mc-icons/PlayerFaceAvatar";
import {
  formatAccountTypeBadge,
  formatYggServerLabel,
} from "./ActiveAccountWardrobeBox";

interface AccountInventoryListProps {
  accounts: readonly AccountDto_Serialize[];
  busy: boolean;
  onSwitchAccount: (accountId: string) => void;
  onDeleteAccount: (accountId: string) => void;
  wardrobeBoxRef: React.RefObject<HTMLDivElement | null>;
  onDragHoverWardrobeChange: (over: boolean) => void;
}

export function AccountInventoryList({
  accounts,
  busy,
  onSwitchAccount,
  onDeleteAccount,
  wardrobeBoxRef,
  onDragHoverWardrobeChange,
}: AccountInventoryListProps) {
  const queryClient = useQueryClient();
  const setPreviewSkinOverride = useCampStore((s) => s.setPreviewSkinOverride);

  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [draggingAcc, setDraggingAcc] = useState<{
    account: AccountDto_Serialize;
    x: number;
    y: number;
  } | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
    };
  }, []);

  const previewAccountOn3dHero = (acc: AccountDto_Serialize) => {
    const cached = queryClient.getQueryData<AccountSkinAvatarDto>([
      "account-skin-avatar",
      acc.id,
    ]);
    if (cached) {
      setPreviewSkinOverride({
        skinDataUrl: cached.skinDataUrl,
        capeDataUrl: cached.capeDataUrl ?? null,
        slimArms: cached.slimArms,
      });
      return;
    }
    void queryClient
      .fetchQuery({
        queryKey: ["account-skin-avatar", acc.id],
        queryFn: () => commands.getAccountSkinAvatarCmd(acc.id),
        staleTime: 120_000,
      })
      .then((dto) => {
        setPreviewSkinOverride({
          skinDataUrl: dto.skinDataUrl,
          capeDataUrl: dto.capeDataUrl ?? null,
          slimArms: dto.slimArms,
        });
      })
      .catch(() => {});
  };

  const handleRowPointerDown = (
    e: React.PointerEvent<HTMLDivElement>,
    acc: AccountDto_Serialize,
  ) => {
    if (e.button !== 0 || busy || acc.isDefault) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button")) return;

    dragCleanupRef.current?.();

    const startX = e.clientX;
    const startY = e.clientY;
    let draggingStarted = false;

    const isOverDropTarget = (cx: number, cy: number): boolean => {
      const boxRect = wardrobeBoxRef.current?.getBoundingClientRect();
      if (
        boxRect &&
        cx >= boxRect.left - 8 &&
        cx <= boxRect.right + 8 &&
        cy >= boxRect.top - 8 &&
        cy <= boxRect.bottom + 8
      ) {
        return true;
      }
      // Dropping onto the right-hand 3D Character column equips the account too!
      const layout = computeHeroZoneLayout(
        window.innerWidth || 1240,
        window.innerHeight || 780,
      );
      return cx >= layout.stageRightBoundaryX;
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("blur", onCancel);
      dragCleanupRef.current = null;
      onDragHoverWardrobeChange(false);
      setDraggingAcc(null);
    };

    const onMove = (ev: PointerEvent) => {
      const dist = Math.hypot(ev.clientX - startX, ev.clientY - startY);
      if (!draggingStarted && dist > 6) {
        draggingStarted = true;
      }
      if (draggingStarted) {
        setDraggingAcc({ account: acc, x: ev.clientX, y: ev.clientY });
        onDragHoverWardrobeChange(isOverDropTarget(ev.clientX, ev.clientY));
      }
    };

    const onUp = (ev: PointerEvent) => {
      const shouldEquip =
        draggingStarted && isOverDropTarget(ev.clientX, ev.clientY);
      cleanup();
      if (shouldEquip) {
        onSwitchAccount(acc.id);
      }
    };

    const onCancel = () => {
      cleanup();
    };

    dragCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("blur", onCancel);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="mb-1.5 flex items-center justify-between px-0.5">
        <span className="text-xs font-black text-[#262626]">
          账号列表 ({accounts.length})
        </span>
        {accounts.length > 1 && (
          <span className="text-[10px] font-bold text-[#4a4a4a]">
            可拖入角色切换
          </span>
        )}
      </div>

      <div
        onMouseLeave={() => setPreviewSkinOverride(null)}
        className="mc-chest-well mc-chest-scrollbar flex-1 space-y-1.5 overflow-y-auto p-2"
      >
        {accounts.length === 0 ? (
          <div className="flex h-full min-h-[120px] items-center justify-center text-xs font-bold text-[#eeeeee]">
            暂无已保存账号
          </div>
        ) : (
          accounts.map((acc) => {
            const badge = formatAccountTypeBadge(acc.accountType);
            const srvLabel = formatYggServerLabel(acc.yggdrasilApiRoot);
            const confirming = confirmDeleteId === acc.id;

            return (
              <div
                key={acc.id}
                onMouseEnter={() => previewAccountOn3dHero(acc)}
                onPointerDown={(e) => handleRowPointerDown(e, acc)}
                className={`mc-account-slot-row flex items-center justify-between gap-2 p-2 ${
                  acc.isDefault
                    ? "is-equipped"
                    : "cursor-grab active:cursor-grabbing"
                }`}
              >
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  <AccountSkinFaceById accountId={acc.id} size={34} />
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="truncate text-xs font-black text-[#181818]">
                        {acc.username}
                      </span>
                      <span
                        className="shrink-0 border border-black px-1.5 py-0.5 text-[9px] font-extrabold text-white"
                        style={{ backgroundColor: badge.bg }}
                      >
                        {badge.label}
                      </span>
                      {acc.isDefault && (
                        <span className="shrink-0 border border-[#1d4d13] bg-[#3c8527] px-1.5 py-0.5 text-[9px] font-black text-white">
                          当前
                        </span>
                      )}
                    </div>
                    <div className="mt-0.5 truncate text-[10px] font-bold text-[#424242]">
                      {srvLabel
                        ? `${srvLabel} · ${acc.uuid.slice(0, 8)}`
                        : `UUID: ${acc.uuid.slice(0, 12)}...`}
                    </div>
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-1">
                  {!acc.isDefault && !confirming && (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => onSwitchAccount(acc.id)}
                      className="mc-chest-btn mc-chest-btn-primary px-2.5 py-1 text-[11px] font-extrabold"
                    >
                      切换
                    </button>
                  )}

                  {confirming ? (
                    <>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => {
                          setConfirmDeleteId(null);
                          onDeleteAccount(acc.id);
                        }}
                        className="mc-chest-btn mc-chest-btn-danger px-2 py-1 text-[11px] font-extrabold"
                      >
                        删除
                      </button>
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => setConfirmDeleteId(null)}
                        className="mc-chest-btn px-2 py-1 text-[11px] font-extrabold"
                      >
                        取消
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => setConfirmDeleteId(acc.id)}
                      className="mc-chest-btn px-2 py-1 text-[11px] font-extrabold"
                    >
                      删除
                    </button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>

      {/* 60fps Floating Account Equip Ghost during Drag */}
      {draggingAcc && (
        <div
          className="mc-slab pointer-events-none fixed top-0 left-0 z-50 flex items-center gap-2 px-2.5 py-1.5"
          style={{
            transform: `translate3d(${draggingAcc.x + 12}px, ${draggingAcc.y - 18}px, 0)`,
          }}
        >
          <AccountSkinFaceById accountId={draggingAcc.account.id} size={24} />
          <span className="text-xs font-black text-[#1a1a1a]">
            {draggingAcc.account.username}
          </span>
        </div>
      )}
    </div>
  );
}
