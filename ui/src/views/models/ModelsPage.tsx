import { useEffect, useState } from "react";
import { GitCompareArrows, Plus, SlidersHorizontal } from "lucide-react";
import { InspectorHeader, MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { IconButton } from "@/components/ui/IconButton";
import { PluginIcon } from "@/components/ui/icons";
import { ProviderIcon } from "@/components/ui/ProviderIcon";
import { useSearchHitHighlight } from "@/features/settings/SettingsSearch";
import { isManagedProvider, providerReady } from "@/features/models/providerModels";
import { LOCAL_SOURCE_KEY, orderModelSources, useProviderOrderStore } from "@/features/models/providerOrder";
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
        label: "本地模型",
        icon: <ProviderIcon provider="local" className="h-full w-full" />,
        draggableGroup: "sources",
      },
    },
    ...providers.map((profile) => ({
      sourceKey: profile.id,
      item: {
        key: `provider:${profile.id}` as ModelsSectionKey,
        label: profile.displayName,
        icon: <ProviderIcon provider={profile} className="h-full w-full" />,
        status: providerReady(profile)
          ? { tone: "ok" as const, label: "已配置" }
          : { tone: "unset" as const, label: "未配置" },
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
            label: "模型来源",
            action: (
              <IconButton size="sm" label="添加大模型服务" onClick={() => setAdding(true)}>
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
    { key: "usage", label: "用途", icon: <SlidersHorizontal {...iconProps} /> },
    ...orderedSourceItems,
    { key: "plugins" as const, label: "插件", icon: <PluginIcon {...iconProps} />, dividerBefore: true },
    ...(!simple
      ? [{ key: "compare" as const, label: "模型对比", icon: <GitCompareArrows {...iconProps} /> }]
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
      title="模型与服务"
      embedded={simple}
      activeKey={active}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel="模型分类" items={items} active={active} onSelect={setSection} onReorder={handleReorder} />}
    >
      <div id={PANEL_ID}>
        {active === "usage" && <><InspectorHeader title="用途" /><UsagePanel simple={simple} /></>}
        {provider && <ProviderPanel key={provider.id} profile={provider} />}
        {active === "local" && <LocalModelsPanel simple={simple} />}
        {active === "plugins" && (
          <PluginsPanel
            canConfigureProvider={(id) => providers.some((profile) => profile.id === id)}
            onConfigureProvider={(id) => setSection(`provider:${id}`)}
          />
        )}
        {!simple && active === "compare" && <><InspectorHeader title="模型对比" /><SettingsComparePanel /></>}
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
