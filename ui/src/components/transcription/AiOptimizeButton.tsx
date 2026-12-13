import { useMemo, useState } from "react";
import { ChevronDown, Loader2, Settings2, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { Tooltip } from "@/components/ui/Tooltip";
import { ModelPicker, type ModelPickerOption } from "@/features/models/ModelPicker";
import {
  llmModelValue,
  llmPickerOptionsForMode,
  localPolishModelOptions,
  unavailableLlmLabel,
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
import { useExecutionModeStore } from "@/store/useExecutionModeStore";
import { useProviderStore } from "@/store/useProviderStore";
import { useTranscriptionStore } from "@/store/useTranscriptionStore";

function useOnlineLlmOptions() {
  const allProfiles = useProviderStore((state) => state.profiles);
  const defaultLlmId = useProviderStore((state) => state.defaults.llm);
  const aiOptimize = useTranscriptionStore((state) => state.aiOptimize);
  const executionMode = useExecutionModeStore((state) => state.mode);

  const onlineProfiles = useMemo(
    () => allProfiles.filter((profile) => profile.enabled && profile.capabilities.includes("llm")),
    [allProfiles],
  );
  const localOptions = useMemo(
    () => localPolishModelOptions(allProfiles),
    [allProfiles],
  );
  const selectedValue = aiOptimize.providerId === "default"
    ? "default"
    : llmModelValue(aiOptimize.providerId, aiOptimize.model);
  const options: ModelPickerOption[] = useMemo(
    () => llmPickerOptionsForMode({
      mode: executionMode,
      onlineProfiles,
      localOptions,
      selected: selectedValue,
    }),
    [executionMode, localOptions, onlineProfiles, selectedValue],
  );
  const llmState = useMemo(
    () => resolveSubtitleOptimizeLlmState(allProfiles, defaultLlmId, aiOptimize),
    [allProfiles, defaultLlmId, aiOptimize],
  );

  return { selectedValue, options, llmState };
}

function handleModelSelection(value: string) {
  if (value === "default") {
    updateAiOptimizeModel("default", "");
    return;
  }
  const [providerId, model] = JSON.parse(value) as [string, string];
  updateAiOptimizeModel(providerId, model);
}

/** 字幕编辑器工具栏用的「AI 优化」轻按钮 + 复用全站统一的 ModelPicker 模型选择面板（仅列在线大模型）。 */
export function AiOptimizeButton({ disabled = false }: { disabled?: boolean }) {
  const [pickerOpen, setPickerOpen] = useState(false);
  const result = useTranscriptionStore((state) => state.result);
  const aiOptimizing = useTranscriptionStore((state) => state.aiOptimizing);
  const { selectedValue, options, llmState } = useOnlineLlmOptions();

  const canAlign = hasWordTimestamps(result);
  const buttonDisabled = disabled || (!aiOptimizing && !canAlign);

  const handleRunOrCancel = () => {
    if (aiOptimizing) {
      cancelSubtitleOptimize();
      return;
    }
    if (!llmState.ready) {
      setPickerOpen(true);
      return;
    }
    void optimizeCurrentSubtitles();
  };

  const tooltipText = aiOptimizing
    ? "点击取消当前字幕 AI 优化请求。"
    : !canAlign
      ? "当前识别结果缺少逐字时间戳，请切换带时间戳的识别模型后再使用 AI 优化。"
      : llmState.ready
        ? `使用 ${llmState.displayLabel} 结合音频停顿做语义断句与轻校对，结果支持 ${isMacOS ? "⌘Z" : "Ctrl+Z"} 撤销。`
        : llmState.issue;

  return (
    <div className="relative inline-flex items-center">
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

      <ModelPicker
        value={selectedValue}
        options={options}
        open={pickerOpen}
        onOpenChange={setPickerOpen}
        disabled={disabled || aiOptimizing}
        panelLabel="选择字幕 AI 优化模型"
        onChange={handleModelSelection}
        notice={llmState.issue || undefined}
        footer={
          <div className="flex items-center justify-between gap-2">
            <span className="truncate px-1 text-xs text-[var(--color-fg-subtle)]">
              当前：{llmState.displayLabel}
            </span>
            <Button
              size="sm"
              variant="text"
              onClick={() => {
                setPickerOpen(false);
                openLlmProviderSettings();
              }}
            >
              <Settings2 className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
              <span>配置在线大模型…</span>
            </Button>
          </div>
        }
        renderTrigger={({ ref, id, open, disabled: triggerDisabled, panelId, toggle, openPanel, closeAndFocus }) => (
          <Button
            ref={ref}
            id={id}
            size="sm"
            variant="text"
            disabled={triggerDisabled}
            aria-label="选择字幕 AI 优化模型"
            aria-controls={panelId}
            aria-expanded={open}
            aria-haspopup="dialog"
            title={`选择字幕优化模型（当前：${llmState.displayLabel}）`}
            onClick={toggle}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown") {
                event.preventDefault();
                openPanel();
              } else if (event.key === "Escape") {
                closeAndFocus();
              }
            }}
            className="w-6 px-0 text-[var(--color-fg-subtle)]"
          >
            <ChevronDown
              className={cn("h-3 w-3 transition-transform", open && "rotate-180")}
              strokeWidth={1.8}
              aria-hidden
            />
          </Button>
        )}
      />
    </div>
  );
}

/** 专业模式与「用途」页共用的字幕 AI 优化模型行（支持本地多任务模型与在线大模型）。 */
export function SubtitleOptimizeModelRow({ label = "字幕优化" }: { label?: string } = {}) {
  const allProfiles = useProviderStore((state) => state.profiles);
  const aiOptimize = useTranscriptionStore((state) => state.aiOptimize);
  const { selectedValue, options } = useOnlineLlmOptions();
  const fallbackLabel = unavailableLlmLabel(aiOptimize.providerId, aiOptimize.model, allProfiles);
  const issue = useUsageIssue(
    aiOptimize.providerId === "default" ? undefined : aiOptimize.providerId,
    true,
    "llm",
  );

  return (
    <Row
      label={label}
      controlId="subtitle-ai-optimize-model"
      hint="用于录音转写字幕的 AI 语义断句与轻校对，支持本地 SayIt-Polish 模型与在线大模型，结果锚定回逐字时间戳。"
      message={issue}
    >
      <div className={ROW_CONTROL_W}>
        <ModelPicker
          id="subtitle-ai-optimize-model"
          value={selectedValue}
          options={options}
          fallbackLabel={fallbackLabel}
          panelLabel="选择字幕优化模型"
          onChange={handleModelSelection}
        />
      </div>
    </Row>
  );
}
