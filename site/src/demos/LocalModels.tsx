import type { SiteMessages } from "@site/i18n/messages";

export function LocalModels({ messages }: { messages: SiteMessages }) {
  const { polishTitle, tiers, asrTitle, asr } = messages.local;
  return (
    <div className="local">
      {[{ title: asrTitle, models: asr }, { title: polishTitle, models: tiers }].map((group) => (
        <div key={group.title}>
          <h3>{group.title}</h3>
          <ul className="models">
            {group.models.map((model) => <li key={model.name}><b>{model.name}</b><span>{model.tag}</span></li>)}
          </ul>
        </div>
      ))}
    </div>
  );
}
