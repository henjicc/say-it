import type { ViewKey } from "@/store/useUiStore";
import { t, type MessageKey } from "@/i18n";
import { BookMarked, Box, Bug, Captions, FileAudio, History, LayoutGrid, Mic, SlidersHorizontal, Sparkles } from "lucide-react";

export interface NavItem {
  view: ViewKey;
  readonly label: string;
  labelKey: MessageKey;
  icon: React.ReactNode;
}

const iconProps = { className: "h-full w-full", strokeWidth: 1.6, "aria-hidden": true };

function navItem(view: ViewKey, labelKey: MessageKey, icon: React.ReactNode): NavItem {
  return {
    view,
    labelKey,
    icon,
    get label() {
      return t(labelKey);
    },
  };
}

/** 专业模式侧栏顶部：按「功能 | 资源」分组，开发者模式下多一组开发者入口；历史与设置放在底部。 */
export function proNavGroups(developer: boolean): NavItem[][] {
  return developer ? [...PRO_NAV_GROUPS, [DEVELOPER_NAV]] : PRO_NAV_GROUPS;
}

const DEVELOPER_NAV: NavItem = navItem("developer", "common.nav.developer", <Bug {...iconProps} />);

const PRO_NAV_GROUPS: NavItem[][] = [
  [
    navItem("dictation", "common.nav.pro.dictation", <Mic {...iconProps} />),
    navItem("assistant", "common.nav.pro.assistant", <Sparkles {...iconProps} />),
    navItem("subtitles", "common.nav.pro.subtitles", <Captions {...iconProps} />),
    navItem("transcription", "common.nav.pro.transcription", <FileAudio {...iconProps} />),
  ],
  [
    navItem("models", "common.nav.pro.models", <Box {...iconProps} />),
    navItem("lexicon", "common.nav.pro.lexicon", <BookMarked {...iconProps} />),
  ],
];

export const SETTINGS_NAV: NavItem = navItem("settings", "common.nav.settings", <SlidersHorizontal {...iconProps} />);

/** 专业模式侧栏底部，自上而下。 */
export const PRO_BOTTOM_NAV: NavItem[] = [
  navItem("history", "common.nav.pro.history", <History {...iconProps} />),
  SETTINGS_NAV,
];

/** 简单模式标题栏导航：核心功能与「更多功能」在前，「设置」固定排在最后一位。 */
export const SIMPLE_NAV: NavItem[] = [
  navItem("dictation", "common.nav.simple.dictation", <Mic {...iconProps} />),
  navItem("subtitles", "common.nav.simple.subtitles", <Captions {...iconProps} />),
  navItem("transcription", "common.nav.simple.transcription", <FileAudio {...iconProps} />),
  navItem("assistant", "common.nav.simple.assistant", <LayoutGrid {...iconProps} />),
  SETTINGS_NAV,
];

export const SIMPLE_VIEWS: ReadonlySet<ViewKey> = new Set(SIMPLE_NAV.map((item) => item.view));
