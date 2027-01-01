import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";

import { commands } from "../../bindings";
import { useCampStore } from "../../stores/campStore";
import {
  normalizeCommandError,
  useModalEscape,
  useUiStore,
} from "../../stores/uiStore";
import { type McIconName, McSpriteIcon } from "../mc-icons/McSpriteIcon";
import { AccountInventoryList } from "./AccountInventoryList";
import { ActiveAccountWardrobeBox } from "./ActiveAccountWardrobeBox";
import { VanillaMicrosoftPane } from "./VanillaMicrosoftPane";
import { VanillaOfflineAnvilPane } from "./VanillaOfflineAnvilPane";
import { VanillaYggdrasilPane } from "./VanillaYggdrasilPane";

export type AccountLoginTab = "microsoft" | "yggdrasil" | "offline";

const ACCOUNT_EAR_TABS: ReadonlyArray<{
  id: AccountLoginTab;
  label: string;
  icon: McIconName;
}> = [
  { id: "microsoft", label: "微软正版", icon: "diamond" },
  { id: "yggdrasil", label: "外置登录", icon: "armor_stand" },
  { id: "offline", label: "离线登录", icon: "name_tag" },
];

interface PlayerWardrobeAccountStageProps {
  initialTab?: AccountLoginTab;
  onClose: () => void;
}

export function PlayerWardrobeAccountStage({
  initialTab,
  onClose,
}: PlayerWardrobeAccountStageProps) {
  useModalEscape("player-wardrobe-account-stage", 48, true, true, onClose);

  const queryClient = useQueryClient();
  const showError = useUiStore((s) => s.showError);
  const deviceChallenge = useUiStore((s) => s.msChallenge);
  const triggerSkinSpin = useCampStore((s) => s.triggerSkinSpin);
  const setPreviewSkinOverride = useCampStore((s) => s.setPreviewSkinOverride);

  const [tab, setTab] = useState<AccountLoginTab>(
    deviceChallenge ? "microsoft" : (initialTab ?? "microsoft"),
  );
  const [busy, setBusy] = useState(false);
  const [dropHighlighted, setDropHighlighted] = useState(false);
  const [copiedUuid, setCopiedUuid] = useState(false);
  const wardrobeBoxRef = useRef<HTMLDivElement | null>(null);
  const uuidCopyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (initialTab) setTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    if (deviceChallenge) setTab("microsoft");
  }, [deviceChallenge]);

  // Guarantee transient 3D hover preview never stays stuck when closing stage
  useEffect(() => {
    return () => {
      setPreviewSkinOverride(null);
      if (uuidCopyTimerRef.current !== null) {
        window.clearTimeout(uuidCopyTimerRef.current);
      }
    };
  }, [setPreviewSkinOverride]);

  const accountsQuery = useQuery({
    queryKey: ["accounts"],
    queryFn: () => commands.listAccounts(),
  });
  const serversQuery = useQuery({
    queryKey: ["yggdrasil-servers"],
    queryFn: () => commands.listYggdrasilServers(),
  });
  const diagQuery = useQuery({
    queryKey: ["system-diagnostics"],
    queryFn: () => commands.getSystemDiagnostics(),
  });

  const accountsData = accountsQuery.data;
  const accounts = accountsData ?? [];
  const activeAccount =
    accounts.find((a) => a.isDefault) ?? accounts[0] ?? null;

  useEffect(() => {
    if (!accountsData || accountsData.length === 0) return;
    const allCached = accountsData.every((a) =>
      Boolean(queryClient.getQueryData(["account-skin-avatar", a.id])),
    );
    if (allCached) return;
    let active = true;
    void commands
      .listAccountSkinAvatarsCmd()
      .then((list) => {
        if (!active) return;
        const now = Date.now();
        queryClient.setQueryData(["account-skin-avatars"], list, {
          updatedAt: now,
        });
        for (const skin of list) {
          queryClient.setQueryData(
            ["account-skin-avatar", skin.accountId],
            skin,
            { updatedAt: now },
          );
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, [accountsData, queryClient]);

  const activeSkinQuery = useQuery({
    queryKey: ["account-skin-avatar", activeAccount?.id ?? null],
    queryFn: () =>
      commands.getAccountSkinAvatarCmd(activeAccount?.id ?? null),
    staleTime: 120_000,
  });

  const refreshAllAccountsAndSkins = async (spinHero = false) => {
    setPreviewSkinOverride(null);
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ["accounts"] }),
      queryClient.invalidateQueries({ queryKey: ["account-skin-avatar"] }),
      queryClient.invalidateQueries({ queryKey: ["instances"] }),
      queryClient.invalidateQueries({ queryKey: ["yggdrasil-servers"] }),
      queryClient.invalidateQueries({ queryKey: ["system-diagnostics"] }),
    ]);
    if (spinHero) triggerSkinSpin();
  };

  const handleSwitchAccount = async (accountId: string) => {
    setBusy(true);
    try {
      await commands.setDefaultAccount(accountId);
      await refreshAllAccountsAndSkins(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteAccount = async (accountId: string) => {
    setBusy(true);
    try {
      await commands.deleteAccount(accountId);
      await refreshAllAccountsAndSkins(false);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUploadLocalSkinBase64 = async (dataUrl: string) => {
    if (!activeAccount) return;
    setBusy(true);
    try {
      await commands.updateAccountLocalSkinCmd(
        activeAccount.id,
        dataUrl,
        null,
        false,
      );
      await refreshAllAccountsAndSkins(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggleArmModel = async () => {
    if (!activeAccount) return;
    setBusy(true);
    try {
      await commands.updateAccountLocalSkinCmd(
        activeAccount.id,
        null,
        !(activeSkinQuery.data?.slimArms ?? false),
        false,
      );
      await refreshAllAccountsAndSkins(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRefreshRemoteSkin = async () => {
    if (!activeAccount) return;
    setBusy(true);
    try {
      await commands.refreshAccountSkinCmd(activeAccount.id);
      await refreshAllAccountsAndSkins(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRestoreDefaultSkin = async () => {
    if (!activeAccount) return;
    setBusy(true);
    try {
      await commands.updateAccountLocalSkinCmd(
        activeAccount.id,
        null,
        null,
        true,
      );
      await refreshAllAccountsAndSkins(true);
    } catch (err) {
      showError(normalizeCommandError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleCopyUuid = (uuid: string) => {
    void navigator.clipboard
      .writeText(uuid)
      .then(() => {
        setCopiedUuid(true);
        if (uuidCopyTimerRef.current !== null) {
          window.clearTimeout(uuidCopyTimerRef.current);
        }
        uuidCopyTimerRef.current = window.setTimeout(
          () => setCopiedUuid(false),
          1800,
        );
      })
      .catch(() => {});
  };

  const msSource =
    diagQuery.data?.credentialStatus.msClientIdSource ?? "unconfigured";

  return (
    <section
      className="mc-chest-stage mc-pixel-scope"
      role="dialog"
      aria-label="账号管理"
    >
      {/* 3 Protruding Vanilla Login Mode Ear-Tabs */}
      <nav className="mc-chest-ear-row" aria-label="登录方式">
        {ACCOUNT_EAR_TABS.map((t) => {
          const active = tab === t.id;
          return (
            <button
              key={t.id}
              type="button"
              onClick={() => {
                setPreviewSkinOverride(null);
                setTab(t.id);
              }}
              className={`mc-chest-ear-tab ${active ? "is-active" : ""}`}
            >
              <McSpriteIcon name={t.icon} size={16} />
              <span>{t.label}</span>
            </button>
          );
        })}
      </nav>

      {/* Main #C6C6C6 Vanilla Survival Inventory Frame */}
      <div className="mc-chest-frame">
        <header className="mc-chest-header flex items-center justify-between gap-2 px-3.5 py-2">
          <div className="flex items-center gap-2">
            <McSpriteIcon name="name_tag" size={18} />
            <span className="text-sm font-black tracking-tight text-[#262626]">
              账号管理
            </span>
          </div>

          <button
            type="button"
            onClick={onClose}
            aria-label="关闭"
            title="关闭 (Esc)"
            className="mc-chest-btn flex h-7 w-7 items-center justify-center"
          >
            <X className="h-4 w-4" />
          </button>
        </header>

        <div className="grid min-h-0 flex-1 grid-cols-1 gap-3.5 overflow-y-auto p-3.5 lg:grid-cols-12">
          {/* Left Column (5 cols): Active Account #000000 Inventory Wardrobe Box + Saved Account Slots */}
          <div className="flex min-h-0 flex-col gap-3 lg:col-span-5">
            <ActiveAccountWardrobeBox
              activeAccount={activeAccount}
              activeSkin={activeSkinQuery.data}
              dropHighlighted={dropHighlighted}
              busy={busy}
              onUploadLocalSkinBase64={(url) =>
                void handleUploadLocalSkinBase64(url)
              }
              onToggleArmModel={() => void handleToggleArmModel()}
              onRefreshRemoteSkin={() => void handleRefreshRemoteSkin()}
              onRestoreDefaultSkin={() => void handleRestoreDefaultSkin()}
              onCopyUuid={handleCopyUuid}
              copiedUuid={copiedUuid}
              boxRef={wardrobeBoxRef}
            />

            <AccountInventoryList
              accounts={accounts}
              busy={busy}
              onSwitchAccount={(id) => void handleSwitchAccount(id)}
              onDeleteAccount={(id) => void handleDeleteAccount(id)}
              wardrobeBoxRef={wardrobeBoxRef}
              onDragHoverWardrobeChange={setDropHighlighted}
            />
          </div>

          {/* Right Column (7 cols): Selected Login Mode Work Pane */}
          <div className="mc-chest-scrollbar min-h-0 overflow-y-auto pr-0.5 lg:col-span-7">
            {tab === "microsoft" && (
              <VanillaMicrosoftPane
                msSource={msSource}
                busy={busy}
                setBusy={setBusy}
                onAuthenticated={() => refreshAllAccountsAndSkins(true)}
              />
            )}

            {tab === "yggdrasil" && (
              <VanillaYggdrasilPane
                servers={serversQuery.data}
                serversLoaded={serversQuery.isSuccess}
                busy={busy}
                setBusy={setBusy}
                onAuthenticated={() => refreshAllAccountsAndSkins(true)}
              />
            )}

            {tab === "offline" && (
              <VanillaOfflineAnvilPane
                busy={busy}
                setBusy={setBusy}
                onCreatedOfflineAccount={() =>
                  refreshAllAccountsAndSkins(true)
                }
              />
            )}
          </div>
        </div>
      </div>
    </section>
  );
}
