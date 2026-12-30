import { AppearanceAndSystemSection } from "../components/settings/AppearanceAndSystemSection";
import { CasStorageSection } from "../components/settings/CasStorageSection";
import { GeekNetworkAndKeysSection } from "../components/settings/GeekNetworkAndKeysSection";
import { JavaAndMemorySection } from "../components/settings/JavaAndMemorySection";
import { useUiStore } from "../stores/uiStore";

export function SettingsPage() {
  const geekMode = useUiStore((s) => s.geekMode);

  return (
    <div className="space-y-6">
      <AppearanceAndSystemSection />
      <JavaAndMemorySection />
      <CasStorageSection />
      {geekMode && <GeekNetworkAndKeysSection />}
    </div>
  );
}
