import {
  ArrowLeft,
  Compass,
  SlidersHorizontal,
  User,
  Users,
} from "lucide-react";

import type {
  InstanceDto_Serialize,
  P2pRoomStateDto_Serialize,
  PlatformProjectSummaryDto_Serialize,
} from "../bindings";
import type { NavTab } from "../hooks/useAppSubscriptions";
import { AccountsPage } from "../pages/AccountsPage";
import { MarketplacePage } from "../pages/MarketplacePage";
import { MultiplayerPage } from "../pages/MultiplayerPage";
import { SettingsPage } from "../pages/SettingsPage";
import { useModalEscape } from "../stores/uiStore";

interface CampWorkbenchDrawerProps {
  nav: Exclude<NavTab, "launchpad">;
  instances: InstanceDto_Serialize[];
  selectedInstanceId: string | null;
  activeAccountId: string | null;
  p2pRoomState: P2pRoomStateDto_Serialize;
  onNavigate: (tab: NavTab) => void;
  onOpenModpackOnline: (project: PlatformProjectSummaryDto_Serialize) => void;
  onOpenModpackLocal: () => void;
  onOpenBlockedSession: (sessionId: string) => void;
  onLaunchedP2pInstance: (instanceId: string) => void;
}

const WORKBENCH_TABS: Array<{
  id: Exclude<NavTab, "launchpad">;
  label: string;
  stationTitle: string;
  icon: typeof Compass;
}> = [
  {
    id: "marketplace",
    label: "下载",
    stationTitle: "附魔书亭 · 下载 Mod / 整合包 / 光影",
    icon: Compass,
  },
  {
    id: "multiplayer",
    label: "联机",
    stationTitle: "下界传送门 · 免公网联机大厅",
    icon: Users,
  },
  {
    id: "accounts",
    label: "账号",
    stationTitle: "营地账本 · 正版 / 外置 / 离线账号",
    icon: User,
  },
  {
    id: "settings",
    label: "设置",
    stationTitle: "红石讲台 · 全局设置与 CAS 缓存池",
    icon: SlidersHorizontal,
  },
];

export function CampWorkbenchDrawer({
  nav,
  instances,
  selectedInstanceId,
  activeAccountId,
  p2pRoomState,
  onNavigate,
  onOpenModpackOnline,
  onOpenModpackLocal,
  onOpenBlockedSession,
  onLaunchedP2pInstance,
}: CampWorkbenchDrawerProps) {
  useModalEscape("camp-workbench-drawer", 40, true, true, () =>
    onNavigate("launchpad"),
  );

  const activeMeta =
    WORKBENCH_TABS.find((t) => t.id === nav) ?? WORKBENCH_TABS[0]!;

  return (
    <section
      className="mc-slab mc-workbench-drawer mc-pixel-scope pointer-events-auto fixed top-11 bottom-4 left-4 z-25 flex flex-col overflow-hidden"
      style={{
        right: "336px",
        backgroundColor: "rgba(22, 24, 32, 0.96)",
        colorScheme: "dark",
      }}
      aria-label={activeMeta.stationTitle}
    >
      {/* Top Pixel-Mechanical Workbench Header */}
      <header className="flex flex-wrap items-center justify-between gap-2 border-b-2 border-black bg-[#15171f] px-4 py-2.5">
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => onNavigate("launchpad")}
            className="mc-btn-3d inline-flex items-center gap-1.5 px-3 py-1 text-xs font-black"
          >
            <ArrowLeft className="h-3.5 w-3.5 text-[var(--mc-accent)]" />
            <span>返回营地</span>
          </button>
          <span className="text-xs font-extrabold tracking-wide text-white/85">
            {activeMeta.stationTitle}
          </span>
        </div>

        {/* Direct 1-click Camp Station Switcher */}
        <nav className="flex items-center gap-1.5" aria-label="营地工位切换">
          {WORKBENCH_TABS.map((t) => {
            const Icon = t.icon;
            const selected = t.id === nav;
            return (
              <button
                key={t.id}
                type="button"
                onClick={() => onNavigate(t.id)}
                className={`mc-btn-3d inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-extrabold ${
                  selected
                    ? "!bg-[var(--mc-accent)] !text-black"
                    : "text-white/75"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                <span>{t.label}</span>
              </button>
            );
          })}
        </nav>
      </header>

      {/* Scrollable Workbench Body */}
      <div className="mc-scrollbar flex-1 overflow-y-auto p-5 text-slate-100">
        {nav === "marketplace" && (
          <MarketplacePage
            instances={instances}
            initialTargetInstanceId={selectedInstanceId}
            onOpenModpackOnline={onOpenModpackOnline}
            onOpenModpackLocal={onOpenModpackLocal}
            onOpenBlockedSession={onOpenBlockedSession}
          />
        )}

        {nav === "multiplayer" && (
          <MultiplayerPage
            instances={instances}
            selectedInstanceId={selectedInstanceId}
            roomState={p2pRoomState}
            activeAccountId={activeAccountId}
            onLaunchedInstance={onLaunchedP2pInstance}
            onRequireAccount={() => onNavigate("accounts")}
          />
        )}

        {nav === "accounts" && <AccountsPage />}
        {nav === "settings" && <SettingsPage />}
      </div>
    </section>
  );
}
