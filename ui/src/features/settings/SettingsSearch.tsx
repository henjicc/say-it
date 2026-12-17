import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Search, X } from "lucide-react";
import { Input } from "@/components/ui/Input";
import { cn } from "@/lib/cn";
import { isImeComposing } from "@/lib/ime";
import { t as defaultT, useT } from "@/i18n";
import { isMacOS } from "@/lib/platform";
import { useUiStore, type DictationNodeKey, type ModelsSectionKey, type SettingsSectionKey } from "@/store/useUiStore";

/** 搜索结果落到的页面分区：模型与密钥页、设置页或听写页的某一类。 */
export type SettingsSearchTarget =
  | { view: "models"; section: ModelsSectionKey }
  | { view: "settings"; section: SettingsSectionKey }
  | { view: "dictation"; section: DictationNodeKey };

export interface SettingsSearchItem {
  id: string;
  label: string;
  target: SettingsSearchTarget;
  tabLabel: string;
  section: string;
  targetText: string;
  keywords: string;
}

export function getSettingsSearchItems(translate: typeof defaultT = defaultT): SettingsSearchItem[] {
  const modelsTab = translate("settings.search.tab.models");
  const dictationTab = translate("settings.search.tab.dictation");
  const generalTab = translate("settings.page.section.general");
  const audioTab = translate("settings.page.section.audio");
  const historyTab = translate("settings.page.section.history");
  const keysTab = translate("settings.page.section.keys");
  const diagnosticsTab = translate("settings.page.section.diagnostics");
  const compareTab = translate("settings.search.tab.compare");
  const appearanceSection = translate("settings.appearance.groupTitle");
  const startupSection = translate("settings.startup.groupTitle");
  const audioTuneSection = translate("settings.search.item.audioTune.section");

  return [
    {
      id: "model-usage",
      label: translate("settings.search.item.modelUsage.label"),
      target: { view: "models", section: "usage" },
      tabLabel: modelsTab,
      section: translate("settings.search.item.modelUsage.section"),
      targetText: translate("settings.search.item.modelUsage.target"),
      keywords: "用途 识别模型 智能模型 大模型 llm 翻译模型 ocr 读屏 字幕 转写 助手 语音输入 默认模型 usage model asr translation transcription assistant dictation default",
    },
    {
      id: "bailian-provider",
      label: translate("settings.search.item.bailian.label"),
      target: { view: "models", section: "provider:bailian" },
      tabLabel: modelsTab,
      section: translate("settings.search.item.bailian.section"),
      targetText: translate("settings.search.item.bailian.target"),
      keywords: "阿里云百炼 百炼 dashscope qwen api key 密钥 供应商 识别 翻译 大模型 alibaba cloud bailian provider",
    },
    {
      id: "local-models",
      label: translate("settings.search.item.localModels.label"),
      target: { view: "models", section: "local" },
      tabLabel: modelsTab,
      section: translate("settings.search.item.localModels.section"),
      targetText: translate("settings.search.item.localModels.target"),
      keywords: "本地模型 离线 模型包 下载 常驻内存 启用 卸载 local models offline pack download preload",
    },
    {
      id: "plugins",
      label: translate("settings.search.item.plugins.label"),
      target: { view: "models", section: "plugins" },
      tabLabel: modelsTab,
      section: translate("settings.search.item.plugins.section"),
      targetText: translate("settings.search.item.plugins.target"),
      keywords: "插件 sayit 安装 扫描 启用 卸载 连接器 plugins install scan connector",
    },
    {
      id: "input-device",
      label: translate("settings.search.item.inputDevice.label"),
      target: { view: "dictation", section: "basics" },
      tabLabel: dictationTab,
      section: translate("settings.search.item.inputDevice.section"),
      targetText: translate("settings.search.item.inputDevice.target"),
      keywords: "麦克风 输入设备 录音设备 音频输入 microphone input device audio recording",
    },
    {
      id: "mute-system-audio",
      label: translate("settings.search.item.muteSystemAudio.label"),
      target: { view: "dictation", section: "basics" },
      tabLabel: dictationTab,
      section: translate("settings.search.item.muteSystemAudio.section"),
      targetText: translate("settings.search.item.muteSystemAudio.target"),
      keywords: "识别时静音电脑 静音 电脑 音乐 串音 系统音频 录音 语音输入 mute system audio music ducking silence",
    },
    {
      id: "local-itn",
      label: translate("settings.search.item.localItn.label"),
      target: { view: "dictation", section: "basics" },
      tabLabel: dictationTab,
      section: translate("settings.search.item.localItn.section"),
      targetText: translate("settings.search.item.localItn.target"),
      keywords: "数字规范化 itn 中文数字 阿拉伯数字 小数 百分比 sensevoice 本地模型 number formatting inverse text normalization",
    },
    {
      id: "quick-snippets",
      label: translate("settings.search.item.quickSnippets.label"),
      target: { view: "dictation", section: "snippets" },
      tabLabel: dictationTab,
      section: translate("settings.search.item.quickSnippets.section"),
      targetText: translate("settings.search.item.quickSnippets.target"),
      keywords: "快捷短语 定型文 常用语 短语 模板 缩写 邮箱 地址 变量 剪贴板 整句触发 同音 短码 输入法 quick snippets phrase template macro clipboard",
    },
    {
      id: "dictation-profiles",
      label: translate("settings.search.item.dictationProfiles.label"),
      target: { view: "dictation", section: "profiles" },
      tabLabel: dictationTab,
      section: translate("settings.search.item.dictationProfiles.section"),
      targetText: translate("settings.search.item.dictationProfiles.target"),
      keywords: "听写方案 按软件区分 按快捷键区分 方案 预设 私密聊天 原文直出 场景 覆写 dictation profiles presets per app shortcut override",
    },
    ...(!isMacOS
      ? [{
        id: "sayit-ime",
        label: translate("settings.search.item.sayitIme.label"),
        target: { view: "dictation" as const, section: "ime" as const },
        tabLabel: dictationTab,
        section: translate("settings.search.item.sayitIme.section"),
        targetText: translate("settings.search.item.sayitIme.target"),
        keywords: "说吧输入法 输入法 beta 测试版 拼音 全拼 双拼 小鹤 自然码 微软 模糊音 候选重排 语法模型 万象 错拼纠错 屏幕热词 流式上屏 sayit ime pinyin",
      }]
      : []),
    {
      id: "microphone-keepalive",
      label: translate("settings.micCue.keepAlive"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: translate("settings.micCue.micGroup"),
      targetText: translate("settings.micCue.keepAlive"),
      keywords: "麦克风保活 麦克风 设备 关闭 延迟 秒 常开 一直保持 预录 蓝牙 蓝牙耳机 无线耳机 耳机 释放 microphone keep alive warm pre-roll always on bluetooth headset release",
    },
    {
      id: "audio-cues",
      label: translate("settings.micCue.cuesGroup"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: translate("settings.search.item.audioCues.section"),
      targetText: translate("settings.micCue.cuesGroup"),
      keywords: "提示音 声音 开始提示音 结束提示音 自定义音效 audio cues sound beep chime start stop",
    },
    {
      id: "autostart",
      label: translate("settings.startup.autostart"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: startupSection,
      targetText: translate("settings.startup.autostart"),
      keywords: "开机自启 登录系统 自动启动 开机启动 launch at startup autostart boot login",
    },
    {
      id: "silent-start",
      label: translate("settings.startup.silentStart"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: startupSection,
      targetText: translate("settings.startup.silentStart"),
      keywords: "静默启动 托盘 不弹窗口 后台启动 start silently tray minimized background",
    },
    {
      id: "data-root",
      label: translate("settings.dataRoot.title"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: translate("settings.search.item.dataRoot.section"),
      targetText: translate("settings.dataRoot.title"),
      keywords: "数据目录 存储位置 迁移 恢复默认 模型目录 插件目录 data folder storage location migrate directory",
    },
    {
      id: "app-update",
      label: translate("settings.update.title"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: translate("settings.update.title"),
      targetText: translate("settings.update.title"),
      keywords: "软件更新 检查更新 自动更新 更新通道 测试版 beta 正式版 下载安装包 版本 software updates check channel stable version",
    },
    {
      id: "setup",
      label: translate("settings.search.item.setup.label"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: translate("settings.setup.rowLabel"),
      targetText: translate("settings.setup.rowLabel"),
      keywords: "使用引导 首次使用 环境检查 权限 引导 setup guide onboarding environment check permissions",
    },
    {
      id: "language",
      label: translate("common.language"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: appearanceSection,
      targetText: translate("common.language"),
      keywords: "界面语言 介面語言 语言 語言 中文 简体 簡體 繁体 繁體 英文 跟随系统 跟隨系統 language locale chinese english i18n",
    },
    {
      id: "tone",
      label: translate("settings.appearance.tone"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: appearanceSection,
      targetText: translate("settings.appearance.tone"),
      keywords: "整体色调 跟随系统 自动 深色 浅色 暗色 亮色 主题 明暗 外观色调 theme tone light dark system appearance",
    },
    {
      id: "accent",
      label: translate("settings.appearance.accent"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: appearanceSection,
      targetText: translate("settings.appearance.accent"),
      keywords: "强调色 主题色 按钮 选中项 焦点 滑块 颜色 accent color primary highlight",
    },
    {
      id: "background",
      label: translate("settings.appearance.bgBase"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: appearanceSection,
      targetText: translate("settings.appearance.background"),
      keywords: "背景基色 背景色 背景 柔和背景 自定义 主题 颜色 background color subtle custom",
    },
    {
      id: "glass",
      label: translate("settings.appearance.globalGlass"),
      target: { view: "settings", section: "general" },
      tabLabel: generalTab,
      section: appearanceSection,
      targetText: translate("settings.appearance.globalGlass"),
      keywords: "全局系统毛玻璃 透明 模糊 材质 底色强度 边框强度 glass vibrancy blur opacity tint border",
    },
    {
      id: "history",
      label: translate("settings.history.localGroup"),
      target: { view: "settings", section: "history" },
      tabLabel: historyTab,
      section: translate("settings.history.localGroup"),
      targetText: translate("settings.history.localGroup"),
      keywords: "本地历史 保存历史 保留天数 排除应用 个性化纠错 学习记忆 清理数据 local history retention excluded apps learning memory",
    },
    {
      id: "key-bindings",
      label: translate("settings.search.item.keyBindings.label"),
      target: { view: "settings", section: "keys" },
      tabLabel: keysTab,
      section: translate("settings.search.item.keyBindings.section"),
      targetText: translate("settings.search.item.keyBindings.target"),
      keywords: "全部快捷键 按键 热键 绑定 单击 长按 冲突 shortcuts hotkeys key bindings tap hold conflict",
    },
    {
      id: "model-compare",
      label: translate("settings.search.item.modelCompare.label"),
      target: { view: "models", section: "compare" },
      tabLabel: compareTab,
      section: translate("settings.search.item.modelCompare.section"),
      targetText: translate("settings.compare.main.idle"),
      keywords: "模型对比 识别效果 多模型 并排比较 上传音频 录音 model compare side by side benchmark audio",
    },
    {
      id: "diagnostics",
      label: translate("settings.diag.title"),
      target: { view: "settings", section: "diagnostics" },
      tabLabel: diagnosticsTab,
      section: translate("settings.search.item.diagnostics.section"),
      targetText: translate("settings.diag.title"),
      keywords: "诊断日志 详细元数据 正文日志 日志目录 清空 导出诊断包 diagnostic logs verbose content export bundle",
    },
    {
      id: "silence-disconnect",
      label: translate("settings.audio.silenceTitle"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: translate("settings.search.item.silenceDisconnect.section"),
      targetText: translate("settings.audio.silenceTitle"),
      keywords: "静音断流 静音 阈值 断开 api 实时字幕 语音输入 silence disconnect threshold timeout",
    },
    {
      id: "loudness-denoise",
      label: translate("settings.audio.loudnessTitle"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: audioTuneSection,
      targetText: translate("settings.audio.loudnessTitle"),
      keywords: "响度归一化 lufs 峰值 目标响度 最大提升 均衡 音量 loudness normalization peak gain volume",
    },
    {
      id: "equalizer",
      label: translate("settings.audio.eqTitle"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: audioTuneSection,
      targetText: translate("settings.audio.eqTitle"),
      keywords: "均衡器 eq 低频 高频 增益 厚度 亮度 equalizer bass treble gain",
    },
    {
      id: "audio-lab",
      label: translate("settings.audio.labTitle"),
      target: { view: "settings", section: "audio" },
      tabLabel: audioTab,
      section: audioTuneSection,
      targetText: translate("settings.audio.labTitle"),
      keywords: "录音试听与波形 ab 试听 原始 处理后 波形 音频 recording preview waveform lab test",
    },
  ];
}

function normalize(value: string) {
  return value.trim().toLocaleLowerCase().replace(/\s+/g, " ");
}

export function filterSettings(query: string, translate: typeof defaultT = defaultT) {
  const terms = normalize(query).split(" ").filter(Boolean);
  if (terms.length === 0) return [];

  return getSettingsSearchItems(translate)
    .filter((item) => {
      const haystack = normalize(`${item.label} ${item.tabLabel} ${item.section} ${item.keywords}`);
      return terms.every((term) => haystack.includes(term));
    })
    .sort((left, right) => {
      const value = normalize(query);
      const leftLabel = normalize(left.label);
      const rightLabel = normalize(right.label);
      const leftRank = leftLabel === value ? 0 : leftLabel.startsWith(value) ? 1 : leftLabel.includes(value) ? 2 : 3;
      const rightRank = rightLabel === value ? 0 : rightLabel.startsWith(value) ? 1 : rightLabel.includes(value) ? 2 : 3;
      return leftRank - rightRank;
    });
}

const MENU_CLOSE_MS = 125;

export function SettingsSearch({ onSelect }: { onSelect: (item: SettingsSearchItem) => void }) {
  const t = useT();
  const listboxId = useId().replace(/:/g, "");
  const rootRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [rendered, setRendered] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const results = useMemo(() => filterSettings(query, t), [query, t]);
  const lastResultsRef = useRef<SettingsSearchItem[]>([]);

  useEffect(() => {
    if (!open) return;
    const closeOnOutsidePointer = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", closeOnOutsidePointer);
    return () => document.removeEventListener("pointerdown", closeOnOutsidePointer);
  }, [open]);

  const choose = (item: SettingsSearchItem) => {
    setQuery(item.label);
    setOpen(false);
    onSelect(item);
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposing(event)) return;
    if (event.key === "Escape") {
      setOpen(false);
      return;
    }
    if (results.length === 0) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setOpen(true);
      setActiveIndex((current) => event.key === "ArrowDown"
        ? (current + 1) % results.length
        : (current - 1 + results.length) % results.length);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      choose(results[Math.min(activeIndex, results.length - 1)]);
    }
  };

  const showResults = open && query.trim().length > 0;
  if (showResults) {
    lastResultsRef.current = results;
  }
  const displayResults = showResults ? results : lastResultsRef.current;

  useEffect(() => {
    if (showResults) {
      setRendered(true);
      return;
    }
    const timer = window.setTimeout(() => setRendered(false), MENU_CLOSE_MS);
    return () => window.clearTimeout(timer);
  }, [showResults]);

  return (
    <div ref={rootRef} className="relative w-full max-w-[760px]">
      <Search className="pointer-events-none absolute left-4 top-1/2 z-10 h-4 w-4 -translate-y-1/2 text-[var(--color-fg-faint)]" strokeWidth={1.8} aria-hidden />
      <Input
        type="search"
        value={query}
        role="combobox"
        aria-label={t("settings.search.ariaLabel")}
        aria-autocomplete="list"
        aria-controls={listboxId}
        aria-expanded={showResults}
        aria-activedescendant={showResults && results[activeIndex] ? `${listboxId}-${results[activeIndex].id}` : undefined}
        placeholder={t("settings.search.placeholder")}
        className="settings-search-input pl-11 pr-11"
        autoComplete="off"
        spellCheck={false}
        onFocus={() => setOpen(true)}
        onChange={(event) => {
          setQuery(event.target.value);
          setActiveIndex(0);
          setOpen(true);
        }}
        onKeyDown={handleKeyDown}
      />
      {query.length > 0 && (
        <button
          type="button"
          aria-label={t("settings.search.clearLabel")}
          className="absolute right-2 top-1/2 z-10 grid h-8 w-8 -translate-y-1/2 place-items-center rounded-[var(--radius-sm)] text-[var(--color-fg-faint)] transition-colors hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg-muted)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-ring)]"
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => {
            setQuery("");
            setActiveIndex(0);
            setOpen(false);
          }}
        >
          <X className="h-[18px] w-[18px]" strokeWidth={2.2} aria-hidden />
        </button>
      )}
      {rendered && (
        <div
          id={listboxId}
          role="listbox"
          aria-label={t("settings.search.resultsLabel")}
          data-state={showResults ? "open" : "closed"}
          onAnimationEnd={() => {
            if (!showResults) setRendered(false);
          }}
          className="dropdown-menu-panel [--dropdown-origin:top] absolute left-0 right-0 top-[calc(100%+0.5rem)] z-[var(--z-popover)] max-h-[min(420px,52vh)] overflow-y-auto rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1.5 shadow-[var(--shadow-popover)]"
        >
          {displayResults.length === 0 ? (
            <p className="px-3 py-3 text-sm text-[var(--color-fg-subtle)]">{t("settings.search.empty")}</p>
          ) : displayResults.map((item, index) => (
            <button
              key={item.id}
              id={`${listboxId}-${item.id}`}
              type="button"
              role="option"
              aria-selected={index === activeIndex}
              className={cn(
                "flex w-full items-center justify-between gap-4 rounded-[var(--radius-md)] px-3 py-2.5 text-left transition-colors",
                index === activeIndex
                  ? "bg-[var(--color-accent-control)] text-[var(--color-accent-control-contrast)]"
                  : "text-[var(--color-fg-muted)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]",
              )}
              onPointerMove={() => setActiveIndex(index)}
              onClick={() => choose(item)}
            >
              <span className="min-w-0">
                <span className="block truncate text-sm font-medium">{item.label}</span>
                <span className={cn(
                  "mt-0.5 block truncate text-xs",
                  index === activeIndex
                    ? "text-[var(--color-accent-control-contrast)] opacity-75"
                    : "text-[var(--color-fg-subtle)]",
                )}>{item.section}</span>
              </span>
              <span className={cn(
                "shrink-0 rounded-[var(--radius-pill)] border px-2 py-0.5 text-[11px]",
                index === activeIndex
                  ? "border-current text-[var(--color-accent-control-contrast)] opacity-75"
                  : "border-[var(--color-line)] text-[var(--color-fg-subtle)]",
              )}>{item.tabLabel}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * 页面切到搜索命中的分区后，在 panelId 容器里按文本找到目标，滚动到可见处、
 * 聚焦其中第一个可操作控件，并短暂高亮。
 */
export function useSearchHitHighlight(view: SettingsSearchTarget["view"], section: string, panelId: string) {
  const hit = useUiStore((state) => state.searchHit);
  const clearSearchHit = useUiStore((state) => state.clearSearchHit);
  useEffect(() => {
    if (!hit || hit.view !== view || hit.section !== section) return;
    let highlightTimer = 0;
    let secondFrame = 0;
    let highlighted: HTMLElement | null = null;
    let cancelled = false;
    const firstFrame = window.requestAnimationFrame(() => {
      secondFrame = window.requestAnimationFrame(() => {
        if (cancelled) return;
        // CrossSlide 重叠过渡期间，退出层（aria-hidden="true"）会短暂保留同 id 旧面板，
        // 必须取可见的活动面板，避免高亮和聚焦落到正在滑出的旧层上。
        const panels = Array.from(document.querySelectorAll<HTMLElement>(`[id="${panelId}"]`));
        const panel = panels.find((el) => !el.closest('[aria-hidden="true"]')) ?? panels[panels.length - 1] ?? null;
        if (!panel) return;
        const targetText = hit.targetText.trim();
        const candidates = Array.from(panel.querySelectorAll<HTMLElement>("h2, h3, label, p, span, button"));
        const target = candidates.find((element) => element.textContent?.trim() === targetText)
          ?? candidates.find((element) => element.textContent?.trim().includes(targetText));
        let owner = target ?? panel;
        const focusSelector = "input:not([type='hidden']):not(:disabled), textarea:not(:disabled), select:not(:disabled), button:not(:disabled), [tabindex]:not([tabindex='-1'])";
        let focusable = owner.matches(focusSelector) ? owner : undefined;
        while (!focusable && owner !== panel) {
          focusable = owner.querySelector<HTMLElement>(focusSelector) ?? undefined;
          if (!focusable && owner.parentElement) owner = owner.parentElement;
        }
        const highlight = owner === panel ? target ?? panel : owner;
        highlighted = highlight;
        highlight.dataset.settingsSearchHit = "true";
        const reduceMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
        highlight.scrollIntoView?.({ behavior: reduceMotion ? "auto" : "smooth", block: "center" });
        focusable?.focus({ preventScroll: true });
        highlightTimer = window.setTimeout(() => {
          delete highlight.dataset.settingsSearchHit;
          highlighted = null;
          clearSearchHit(hit.id);
        }, 1400);
      });
    });
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(firstFrame);
      window.cancelAnimationFrame(secondFrame);
      window.clearTimeout(highlightTimer);
      if (highlighted) delete highlighted.dataset.settingsSearchHit;
    };
  }, [hit, view, section, panelId, clearSearchHit]);
}
