import { Hash, TextQuote } from "lucide-react";
import { useT } from "@/i18n";
import { MasterDetail, NodeList, type NodeItem } from "@/components/layout/MasterDetail";
import { useUiStore, type LexiconSectionKey } from "@/store/useUiStore";
import { ContextTab, HotwordsTab } from "@/views/CustomizationView";

const iconProps = { strokeWidth: 1.6, "aria-hidden": true } as const;

export function LexiconPage() {
  const t = useT();
  const section = useUiStore((s) => s.lexiconSection);
  const setSection = useUiStore((s) => s.setLexiconSection);
  const items: NodeItem<LexiconSectionKey>[] = [
    { key: "hotwords", label: t("dictation.customization.hotwordsTitle"), icon: <Hash {...iconProps} /> },
    { key: "context", label: t("dictation.customization.contextTitle"), icon: <TextQuote {...iconProps} /> },
  ];

  return (
    <MasterDetail
      title={t("dictation.lexicon.title")}
      activeKey={section}
      keyOrder={items.map((item) => item.key)}
      list={<NodeList ariaLabel={t("dictation.lexicon.ariaLabel")} items={items} active={section} onSelect={setSection} />}
    >
      {section === "hotwords" ? <HotwordsTab /> : <ContextTab />}
    </MasterDetail>
  );
}
