import { useRef } from "react";
import { Cpu, FileDown } from "lucide-react";
import { renderBrandIconSvg, findProviderIcon, type BrandIconTheme } from "@henjicc/ai-sdk/icons";
import type { SiteMessages } from "@site/i18n/messages";
import { useInView, useLoop } from "@site/lib/motion";
import { TeleAiIcon, XfyunIcon } from "../../../ui/src/components/ui/icons";

/** 开头停顿；之后每个插件依次是拖入、装好两步；最后全部展示一会儿。 */
const DURATIONS = [500, 900, 700, 900, 700, 900, 700, 900, 700, 4200];

function PluginIcon({ id, tone }: { id: string; tone: BrandIconTheme }) {
  if (id === "xfyun") return <XfyunIcon theme={tone} />;
  if (id === "teleai") return <TeleAiIcon theme={tone} />;
  if (id === "local") return <Cpu strokeWidth={1.75} />;
  const asset = findProviderIcon(id);
  return <span dangerouslySetInnerHTML={{ __html: asset ? renderBrandIconSvg(asset, { variant: "color", theme: tone, idPrefix: "site_plugin" }) : "" }} />;
}

/** 把 .sayit 文件逐个拖进窗口，插件随即出现在列表里。 */
export function PluginDemo({ messages, tone }: { messages: SiteMessages; tone: BrandIconTheme }) {
  const { listTitle, examples } = messages.plugins;
  const ref = useRef<HTMLDivElement>(null);
  const { step } = useLoop(DURATIONS, useInView(ref, 0.5), DURATIONS.length - 1);
  const installed = Math.floor(step / 2);
  const dragging = step % 2 === 1 && installed < examples.length ? examples[installed] : null;

  return (
    <div className="plug" ref={ref}>
      <p className="plug-head">{listTitle}</p>
      <ul>
        {examples.map((item, index) => (
          <li key={item.id} className={index < installed ? "is-on" : ""}>
            <span className="plug-icon" aria-hidden="true"><PluginIcon id={item.id} tone={tone} /></span>
            <div><b>{item.name}</b><span>{item.text}</span></div>
            <i className="switch" aria-hidden="true" />
          </li>
        ))}
        {dragging && (
          <li key={`drag-${dragging.id}`} className="plug-file" style={{ top: `${(installed / examples.length) * 100}%` }} aria-hidden="true">
            <FileDown size={18} strokeWidth={1.75} />{dragging.name}.sayit
          </li>
        )}
      </ul>
    </div>
  );
}
