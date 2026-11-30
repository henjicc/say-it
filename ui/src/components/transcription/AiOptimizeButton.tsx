import { useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Loader2, Settings2, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Tooltip } from "@/components/ui/Tooltip";
import { ModelPicker, type ModelPickerOption } from "@/features/models/ModelPicker";
import {
  FOLLOW_DEFAULT_LLM_OPTION,
  llmModelPickerOptions,
  llmModelValue,
} from "@/features/models/llmModelOptions";
import { useUsageIssue } from "@/features/models/usage";
import {
  cancelSubtitleOptimize,
  openLlmProviderSettings,
  optimizeCurrentSubtitles,
  resolveSubtitleOptimizeLlmState,
  updateAiOptimizeModel,
} from "@/features/transcription/controller";
import { hasWordTimestamps } from "@/features/transcription/subtitles";
import { cn } from "@/lib/cn";
import { isMacOS } from "@/lib/platform";
import { useProviderStore } from "@/store/useProviderStore";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";

function useOnlineLlmOptions() {
  const allProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const aiOptimize = useTranscriptionStore((state) => state.aiOptimize);

  const onlineProfiles = useMemo(
    () => allProfiles.filter((profile) => profile.enabled && profile.capabilities.includes("llm")),
    [allProfiles],
  );
  const selectedValue = aiOptimize.providerId === "default"
    ? "default"
    : llmModelValue(aiOptimize.providerId, aiOptimize.model);
  const modelOptions = useMemo(
    () => llmModelPickerOptions(onlineProfiles, selectedValue),
    [onlineProfiles, selectedValue],
  );
  const llmState = useMemo(
    () => resolveSubtitleOptimizeLlmState(allProfiles, defaultLlmId, aiOptimize),
    [allProfiles, defaultLlmId, aiOptimize],
  );

  return { selectedValue, modelOptions, llmState };
}

/** 字幕编辑器工具栏用的「AI 优化」轻按钮 + 独立在线模型选择菜单（仅列在线大模型，排除本地 4B 润色模型）。 */
export function AiOptimizeButton({ disabled = false }: { disabled?: boolean }) {
  const [menuOpen, setMenuOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const result = useTranscriptionStore((state) => state.result);
  const aiOptimizing = useTranscriptionStore((state) => state.aiOptimizing);
  const setRuntime = useTranscriptionStore((state) => state.setRuntime);
  const { selectedValue, modelOptions, llmState } = useOnlineLlmOptions();

  const canAlign = hasWordTimestamps(result);
  const buttonDisabled = disabled || (!aiOptimizing && !canAlign);

  useEffect(() => {
    if (!menuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setMenuOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenuOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [menuOpen]);

  const handleRunOrCancel = () => {
    if (aiOptimizing) {
      cancelSubtitleOptimize();
      return;
    }
    if (!llmState.ready) {
      setRuntime({ aiOptimizeError: llmState.issue });
      setMenuOpen(true);
      return;
    }
    void optimizeCurrentSubtitles();
  };

  const handleSelectOption = (value: string) => {
    setMenuOpen(false);
    if (value === "default") {
      updateAiOptimizeModel("default", "");
      return;
    }
    const [providerId, model] = JSON.parse(value) as [string, string];
    updateAiOptimizeModel(providerId, model);
  };

  const tooltipText = aiOptimizing
    ? "点击取消当前字幕 AI 优化请求。"
    : !canAlign
      ? "当前识别结果缺少逐字时间戳，请切换带时间戳的识别模型后再使用 AI 优化。"
      : llmState.ready
        ? `使用在线大模型（${llmState.displayLabel}）结合音频停顿做语义断句与轻校对，结果支持 ${isMacOS ? "⌘Z" : "Ctrl+Z"} 撤销。`
        : llmState.issue;

  return (
    <div ref={rootRef} className="relative inline-flex items-center">
      <Tooltip content={tooltipText}>
        <Button
          size="sm"
          variant="text"
          disabled={buttonDisabled}
          onClick={handleRunOrCancel}
          className="pr-1.5"
        >
          {aiOptimizing ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.8} aria-hidden />
          ) : (
            <Sparkles className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
          )}
          <span>{aiOptimizing ? "取消优化" : "AI 优化"}</span>
        </Button>
      </Tooltip>
      <Button
        size="sm"
        variant="text"
        disabled={disabled || aiOptimizing}
        aria-label="选择字幕 AI 优化模型"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        title={`当前在线模型：${llmState.displayLabel}`}
        onClick={() => setMenuOpen((value) => !value)}
        className="w-6 px-0 text-[var(--color-fg-subtle)]"
      >
        <ChevronDown className="h-3 w-3" strokeWidth={1.8} aria-hidden />
      </Button>

      {menuOpen && (
        <div
          role="menu"
          className="absolute top-[calc(100%+6px)] right-0 z-[var(--z-popover)] w-64 rounded-[var(--radius-md)] border border-[var(--color-line-strong)] bg-[var(--color-overlay)] p-1 shadow-[var(--shadow-popover)]"
        >
          <div className="px-2.5 py-1.5 text-[11px] font-medium text-[var(--color-fg-subtle)]">
            字幕 AI 优化模型（在线）
          </div>
          {llmState.issue && (
            <p className="mx-1 mb-1 rounded-[var(--radius-xs)] bg-[color-mix(in_srgb,var(--color-warn)_10%,transparent)] px-2 py-1.5 text-[11px] leading-relaxed text-[var(--color-warn)]">
              {llmState.issue}
            </p>
          )}
          <div className="max-h-64 overflow-y-auto">
            <button
              type="button"
              role="menuitemradio"
              aria-checked={selectedValue === "default"}
              onClick={() => handleSelectOption("default")}
              className={cn(
                "flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs transition-colors",
                selectedValue === "default"
                  ? "bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)]"
                  : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
              )}
            >
              <span className="min-w-0 truncate">跟随默认大模型</span>
              {selectedValue === "default" && <Check className="h-3.5 w-3.5 flex-none" strokeWidth={2} aria-hidden />}
            </button>

            {modelOptions.map((option) => {
              const checked = selectedValue === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="menuitemradio"
                  aria-checked={checked}
                  onClick={() => handleSelectOption(option.value)}
                  className={cn(
                    "flex w-full cursor-pointer items-center justify-between gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs transition-colors",
                    checked
                      ? "bg-[var(--accent-soft)] font-medium text-[var(--color-accent-text)]"
                      : "text-[var(--color-fg)] hover:bg-[var(--color-surface-hover)]",
                  )}
                >
                  <span className="min-w-0">
                    <span className="block truncate">{option.label}</span>
                    <span className="block truncate text-[10.5px] text-[var(--color-fg-subtle)]">
                      {option.providerLabel}{option.price ? ` · ${option.price}` : ""}
                    </span>
                  </span>
                  {checked && <Check className="h-3.5 w-3.5 flex-none" strokeWidth={2} aria-hidden />}
                </button>
              );
            })}
          </div>

          <div className="mt-1 border-t border-[var(--color-line)] pt-1">
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setMenuOpen(false);
                openLlmProviderSettings();
              }}
              className="flex w-full cursor-pointer items-center gap-2 rounded-[var(--radius-xs)] px-2.5 py-1.5 text-left text-xs text-[var(--color-fg-subtle)] transition-colors hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
            >
              <Settings2 className="h-3.5 w-3.5 flex-none" strokeWidth={1.75} aria-hidden />
              <span>配置在线大模型…</span>
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

/** 专业模式与「用途」页共用的字幕 AI 优化模型行（只列在线大模型）。 */
export function SubtitleOptimizeModelRow({ label = "字幕优化" }: { label?: string } = {}) {
  const aiOptimize = useTranscriptionStore((state) => state.aiOptimize);
  const { selectedValue, modelOptions } = useOnlineLlmOptions();
  const options: ModelPickerOption[] = [FOLLOW_DEFAULT_LLM_OPTION, ...modelOptions];
  const issue = useUsageIssue(
    aiOptimize.providerId === "default" ? undefined : aiOptimize.providerId,
    true,
    "llm",
  );

  return (
    <Row
      label={label}
      controlId="subtitle-ai-optimize-model"
      hint="用于录音转写字幕的 AI 语义断句与轻校对，仅使用在线大模型，结果锚定回逐字时间戳。"
      message={issue}
    >
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="subtitle-ai-optimize-model"
          value={selectedValue}
          options={options}
          panelLabel="选择字幕优化模型"
          onChange={(value) => {
            if (value === "default") {
              updateAiOptimizeModel("default", "");
              return;
            }
            const [providerId, model] = JSON.parse(value) as [string, string];
            updateAiOptimizeModel(providerId, model);
          }}
        />
      </div>
    </Row>
  );
}
