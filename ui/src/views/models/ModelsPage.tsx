import { useEffect, useState } from "react";
import { GitCompareArrows, Plus, SlidersHorizontal } from "lucide-react";
import { InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { IconButton } from "@/components/ui/IconButton";
import { PluginIcon } from "@/components/ui/icons";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { useSearchHitHighlight } from "@/features/settings/SettingsSearch";
import { isManagedProvider, providerReady } from "@/features/models/providerModels";
import { LOCAL_SOURCE_KEY, orderModelSources, useProviderOrderStore } from "@/features/models/providerOrder";
import { useT } from "@/i18n";
import { localizeProviderName } from "@/i18n/catalog";
import { useProviderStore } from "@/store/useProviderStore";
import { useUiStore, type ModelsSectionKey } from "@/store/useUiStore";
import { LocalModelsPanel, PluginsPanel } from "@/views/PluginManagerPanel";
import { SettingsComparePanel } from "@/views/SettingsComparePanel";
import { AddProviderModal } from "./AddProviderModal";
import { ProviderPanel } from "./ProviderPanel";
import { UsagePanel } from "./UsagePanel";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;
const PANEL_ID = "models-section-panel";

export function ModelsPage({ simple = false }: { simple?: boolean } = {}) {
  const t = useT();
  const section = useUiStore((s) => s.modelsSection);
  const setSection = useUiStore((s) => s.setModelsSection);
  const profiles = useProviderStore((s) => s.profiles);
  const loadProviders = useProviderStore((s) => s.load);
  const sourceOrder = useProviderOrderStore((s) => s.order);
  const setSourceOrder = useProviderOrderStore((s) => s.setOrder);
  const [adding, setAdding] = useState(false);
  useSearchHitHighlight("models", section, PANEL_ID);

  useEffect(() => {
    void loadProviders();
  }, [loadProviders]);

  const providers = profiles.filter(isManagedProvider);
  const rawSourceItems: Array<{ sourceKey: string; item: NodeItem<ModelsSectionKey> }> = [
    {
      sourceKey: LOCAL_SOURCE_KEY,
      item: {
        key: "local",
        label: t("models.source.localModels"),
        icon: <ProviderIcon provider="local" className="h-full w-full" />,
        draggableGroup: "sources",
      },
    },
    ...providers.map((profile) => ({
      sourceKey: profile.id,
      item: {
        key: `provider:${profile.id}` as ModelsSectionKey,
        label: localizeProviderName(profile.id, profile.displayName),
        icon: <ProviderIcon provider={profile} className="h-full w-full" />,
        status: providerReady(profile)
          ? { tone: "ok" as const, label: t("models.page.configured") }
          : { tone: "unset" as const, label: t("models.page.notConfigured") },
        draggableGroup: "sources",
      },
    })),
  ];

  const orderedSourceItems = orderModelSources(
    rawSourceItems,
    sourceOrder,
    (entry) => entry.sourceKey,
    (entry) => entry.item.label,
  ).map((entry, index): NodeItem<ModelsSectionKey> => (
    index === 0
      ? {
          ...entry.item,
          headingBefore: {
            label: t("models.page.sources"),
            action: (
              <IconButton size="sm" label={t("models.page.addProvider")} onClick={() => setAdding(true)}>
                <Plus className="h-3.5 w-3.5" aria-hidden />
              </IconButton>
            ),
          },
        }
      : entry.item
  ));

  const handleReorder = (group: string, orderedKeys: ModelsSectionKey[]) => {
    if (group !== "sources") return;
    const nextVisible = orderedKeys.map((key) =>
      key === "local" ? LOCAL_SOURCE_KEY : key.replace(/^provider:/, ""),
    );
    const visibleSet = new Set(nextVisible);
    // 保留暂未显示的旧服务商顺序，恢复启用后不丢位置。
    const preservedHidden = sourceOrder.filter((key) => !visibleSet.has(key));
    setSourceOrder([...nextVisible, ...preservedHidden]);
  };

  const items: NodeItem<ModelsSectionKey>[] = [
    { key: "usage", label: t("models.page.usage"), icon: <SlidersHorizontal {...iconProps} /> },
    ...orderedSourceItems,
    { key: "plugins" as const, label: t("models.page.plugins"), icon: <PluginIcon {...iconProps} />, dividerBefore: true },
    ...(!simple
      ? [{ key: "compare" as const, label: t("models.page.compare"), icon: <GitCompareArrows {...iconProps} /> }]
      : []),
  ];
  const provider = section.startsWith("provider:")
    ? providers.find((profile) => `provider:${profile.id}` === section)
    : undefined;
  // 供应商被删除后或简易模式下停在专业专属子页时回到「用途」，不留空白检查器。
  const simpleUnavailable = simple && section === "compare";
  const active = (section.startsWith("provider:") && !provider) || simpleUnavailable ? "usage" : section;

  return (
    <MasterDetail
      title={t("models.page.title")}
      embedded={simple}
      activeKey={active}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("models.page.sectionsAria")} items={items} active={active} onSelect={setSection} onReorder={handleReorder} />}
    >
      <div id={PANEL_ID}>
        {active === "usage" && <><InspectorHeader title={t("models.page.usage")} /><UsagePanel simple={simple} /></>}
        {provider && <ProviderPanel key={provider.id} profile={provider} simple={simple} />}
        {active === "local" && <LocalModelsPanel simple={simple} />}
        {active === "plugins" && (
          <PluginsPanel
            canConfigureProvider={(id) => providers.some((profile) => profile.id === id)}
            onConfigureProvider={(id) => setSection(`provider:${id}`)}
          />
        )}
        {!simple && active === "compare" && <><InspectorHeader title={t("models.page.compare")} /><SettingsComparePanel /></>}
      </div>
      <AddProviderModal
        open={adding}
        onClose={() => setAdding(false)}
        onAdded={(id) => setSection(`provider:${id}`)}
        onOpenPlugins={() => {
          setAdding(false);
          setSection("plugins");
        }}
      />
    </MasterDetail>
  );
}
