import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Search, X } from "lucide-react";
import { Input } from "@/components/ui/Input";
import { cn } from "@/lib/cn";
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

export const SETTINGS_SEARCH_ITEMS: SettingsSearchItem[] = [
  { id: "model-usage", label: "用途", target: { view: "models", section: "usage" }, tabLabel: "模型与密钥", section: "各功能使用的模型", targetText: "通用大模型", keywords: "识别模型 智能模型 大模型 llm 翻译模型 ocr 读屏 字幕 转写 助手 语音输入 默认模型" },
  { id: "bailian-provider", label: "阿里云百炼", target: { view: "models", section: "provider:bailian" }, tabLabel: "模型与密钥", section: "供应商", targetText: "API Key", keywords: "百炼 dashscope qwen api key 密钥 供应商 识别 翻译 大模型" },
  { id: "local-models", label: "本地模型", target: { view: "models", section: "local" }, tabLabel: "模型与密钥", section: "下载、启用与卸载", targetText: "本地模型", keywords: "离线 模型包 下载 常驻内存 启用 卸载" },
  { id: "plugins", label: "插件", target: { view: "models", section: "plugins" }, tabLabel: "模型与密钥", section: "安装、启用与卸载", targetText: "插件", keywords: "sayit 安装 扫描 启用 卸载 连接器" },
  { id: "input-device", label: "麦克风", target: { view: "dictation", section: "basics" }, tabLabel: "语音输入", section: "基础", targetText: "麦克风", keywords: "输入设备 录音设备 音频输入" },
  { id: "local-itn", label: "数字规范化（ITN）", target: { view: "dictation", section: "basics" }, tabLabel: "语音输入", section: "基础", targetText: "数字规范化（ITN）", keywords: "itn 中文数字 阿拉伯数字 小数 百分比 sensevoice 本地模型" },
  { id: "quick-snippets", label: "快捷短语", target: { view: "dictation", section: "snippets" }, tabLabel: "语音输入", section: "快捷短语", targetText: "快捷短语", keywords: "定型文 常用语 短语 模板 缩写 邮箱 地址 变量 剪贴板 整句触发 同音 短码 输入法" },
  { id: "dictation-profiles", label: "听写方案", target: { view: "dictation", section: "profiles" }, tabLabel: "语音输入", section: "听写方案", targetText: "听写方案", keywords: "按软件区分 按快捷键区分 方案 预设 私密聊天 原文直出 场景 覆写" },
  ...(!isMacOS
    ? [{ id: "sayit-ime", label: "说吧输入法（Beta）", target: { view: "dictation" as const, section: "ime" as const }, tabLabel: "语音输入", section: "输入法 · Beta", targetText: "启用说吧输入法", keywords: "输入法 beta 测试版 拼音 全拼 双拼 小鹤 自然码 微软 模糊音 候选重排 语法模型 万象 错拼纠错 屏幕热词 流式上屏" }]
    : []),
  { id: "microphone-keepalive", label: "麦克风保活", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "麦克风", targetText: "麦克风保活", keywords: "麦克风 设备 关闭 延迟 秒 常开 一直保持 预录" },
  { id: "audio-cues", label: "提示音", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "开始与结束提示", targetText: "提示音", keywords: "声音 开始提示音 结束提示音 自定义音效" },
  { id: "autostart", label: "开机自启", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "启动设置", targetText: "开机自启", keywords: "登录系统 自动启动 开机启动" },
  { id: "silent-start", label: "静默启动", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "启动设置", targetText: "静默启动", keywords: "托盘 不弹窗口 后台启动" },
  { id: "data-root", label: "数据目录", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "存储位置", targetText: "数据目录", keywords: "存储位置 迁移 恢复默认 模型目录 插件目录" },
  { id: "app-update", label: "软件更新", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "软件更新", targetText: "软件更新", keywords: "检查更新 自动更新 更新通道 测试版 beta 正式版 下载安装包 版本" },
  { id: "setup", label: "使用引导与环境状态", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "使用引导", targetText: "使用引导", keywords: "首次使用 环境检查 权限 引导" },
  { id: "tone", label: "整体色调", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "外观", targetText: "整体色调", keywords: "跟随系统 自动 深色 浅色 暗色 亮色 主题 明暗 外观色调" },
  { id: "accent", label: "强调色", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "外观", targetText: "强调色", keywords: "主题色 按钮 选中项 焦点 滑块 颜色" },
  { id: "background", label: "背景基色", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "外观", targetText: "背景色", keywords: "背景 柔和背景 自定义 主题 颜色" },
  { id: "glass", label: "全局系统毛玻璃", target: { view: "settings", section: "general" }, tabLabel: "通用", section: "外观", targetText: "全局系统毛玻璃", keywords: "透明 模糊 材质 底色强度 边框强度" },
  { id: "history", label: "本地历史", target: { view: "settings", section: "history" }, tabLabel: "历史与学习", section: "本地历史", targetText: "本地历史", keywords: "保存历史 保留天数 排除应用 个性化纠错 学习记忆 清理数据" },
  { id: "key-bindings", label: "全部快捷键", target: { view: "settings", section: "keys" }, tabLabel: "快捷键", section: "总览", targetText: "主快捷键", keywords: "按键 热键 绑定 单击 长按 冲突" },
  { id: "model-compare", label: "模型对比", target: { view: "models", section: "compare" }, tabLabel: "模型对比", section: "录音或音频文件", targetText: "开始对比", keywords: "识别效果 多模型 并排比较 上传音频 录音" },
  { id: "diagnostics", label: "诊断日志", target: { view: "settings", section: "diagnostics" }, tabLabel: "诊断与数据", section: "日志与诊断包", targetText: "诊断日志", keywords: "详细元数据 正文日志 日志目录 清空 导出诊断包" },
  { id: "silence-disconnect", label: "静音断流", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "连接与阈值", targetText: "静音断流", keywords: "静音 阈值 断开 api 实时字幕 语音输入" },
  { id: "loudness-denoise", label: "响度归一化", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "音频调校", targetText: "响度归一化", keywords: "lufs 峰值 目标响度 最大提升 均衡 音量" },
  { id: "equalizer", label: "均衡器（高低频）", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "音频调校", targetText: "均衡器（高低频）", keywords: "eq 低频 高频 增益 厚度 亮度" },
  { id: "audio-lab", label: "录音试听与波形", target: { view: "settings", section: "audio" }, tabLabel: "音频", section: "音频调校", targetText: "录音试听与波形", keywords: "ab 试听 原始 处理后 波形 音频" },
];

function normalize(value: string) {
  return value.trim().toLocaleLowerCase().replace(/\s+/g, " ");
}

export function filterSettings(query: string) {
  const terms = normalize(query).split(" ").filter(Boolean);
  if (terms.length === 0) return [];

  return SETTINGS_SEARCH_ITEMS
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
  const listboxId = useId().replace(/:/g, "");
  const rootRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [rendered, setRendered] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const results = useMemo(() => filterSettings(query), [query]);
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
        aria-label="搜索设置项"
        aria-autocomplete="list"
        aria-controls={listboxId}
        aria-expanded={showResults}
        aria-activedescendant={showResults && results[activeIndex] ? `${listboxId}-${results[activeIndex].id}` : undefined}
        placeholder="搜索设置项，例如“开机自启”“提示音”“强调色”"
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
          aria-label="清空设置搜索"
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
          aria-label="设置搜索结果"
          data-state={showResults ? "open" : "closed"}
          onAnimationEnd={() => {
            if (!showResults) setRendered(false);
          }}
          className="dropdown-menu-panel [--dropdown-origin:top] absolute left-0 right-0 top-[calc(100%+0.5rem)] z-[var(--z-popover)] max-h-[min(420px,52vh)] overflow-y-auto rounded-[var(--radius-lg)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1.5 shadow-[var(--shadow-popover)]"
        >
          {displayResults.length === 0 ? (
            <p className="px-3 py-3 text-sm text-[var(--color-fg-subtle)]">没有匹配的设置项</p>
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
