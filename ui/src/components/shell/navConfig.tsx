import type { ViewKey } from "@/store/useUiStore";
import { BookMarked, Box, Bug, Captions, FileAudio, History, LayoutGrid, Mic, SlidersHorizontal, Sparkles } from "lucide-react";

export interface NavItem {
  view: ViewKey;
  label: string;
  icon: React.ReactNode;
}

const iconProps = { className: "h-full w-full", strokeWidth: 1.6, "aria-hidden": true };

/** 专业模式侧栏顶部：按「功能 | 资源」分组，开发者模式下多一组开发者入口；历史与设置放在底部。 */
export function proNavGroups(developer: boolean): NavItem[][] {
  return developer ? [...PRO_NAV_GROUPS, [DEVELOPER_NAV]] : PRO_NAV_GROUPS;
}

const DEVELOPER_NAV: NavItem = { view: "developer", label: "开发者", icon: <Bug {...iconProps} /> };

const PRO_NAV_GROUPS: NavItem[][] = [
  [
    { view: "dictation", label: "输入", icon: <Mic {...iconProps} /> },
    { view: "assistant", label: "助手", icon: <Sparkles {...iconProps} /> },
    { view: "subtitles", label: "字幕", icon: <Captions {...iconProps} /> },
    { view: "transcription", label: "转写", icon: <FileAudio {...iconProps} /> },
  ],
  [
    { view: "models", label: "模型", icon: <Box {...iconProps} /> },
    { view: "lexicon", label: "词库", icon: <BookMarked {...iconProps} /> },
  ],
];

export const SETTINGS_NAV: NavItem = { view: "settings", label: "设置", icon: <SlidersHorizontal {...iconProps} /> };

/** 专业模式侧栏底部，自上而下。 */
export const PRO_BOTTOM_NAV: NavItem[] = [
  { view: "history", label: "历史", icon: <History {...iconProps} /> },
  SETTINGS_NAV,
];

/** 简单模式标题栏导航：核心功能与「更多功能」在前，「设置」固定排在最后一位。 */
export const SIMPLE_NAV: NavItem[] = [
  { view: "dictation", label: "语音输入", icon: <Mic {...iconProps} /> },
  { view: "subtitles", label: "实时字幕", icon: <Captions {...iconProps} /> },
  { view: "transcription", label: "录音转写", icon: <FileAudio {...iconProps} /> },
  { view: "assistant", label: "更多功能", icon: <LayoutGrid {...iconProps} /> },
  SETTINGS_NAV,
];

export const SIMPLE_VIEWS: ReadonlySet<ViewKey> = new Set(SIMPLE_NAV.map((item) => item.view));
