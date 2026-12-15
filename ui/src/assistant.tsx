import { memo, StrictMode, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Copy, CornerDownLeft, Mic, Pin, RefreshCw, SendHorizontal, X } from "lucide-react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Button } from "@/components/ui/Button";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { CMD, cmd, on } from "@/lib/tauri";
import { isImeComposing } from "@/lib/ime";
import { useEntryTheme } from "@/hooks/useEntryTheme";
import { useEntryLocale } from "@/hooks/useEntryLocale";
import { tFor, useT, type Locale } from "@/i18n";
import "./index.css";
import "./assistant.css";

const resolveAssistantWindowTitle = (locale: Locale) => tFor(locale, "assistant.windowTitle");

interface Answer {
  action?: "translateSpeech" | "editSelection" | "ask" | null;
  text: string;
  reasoning: string;
  sourceText: string;
  error?: string | null;
  canInsert: boolean;
  streaming: boolean;
  pinned: boolean;
}

interface VoiceInputState {
  active: boolean;
  text: string;
}

interface VoiceWaveform {
  active: boolean;
  level: number;
  peaks: number[];
}

export const VOICE_WAVE_BAR_COUNT = 28;
const VOICE_WAVE_MAX_AMPLITUDE = 0.82;
const VOICE_WAVE_MIN_SCALE = 0.09;

function normalizeVoiceAmplitude(value: number) {
  if (!Number.isFinite(value) || value <= 0) return 0;
  const db = 20 * Math.log10(Math.max(value, 0.00001));
  if (db <= -48) return 0;
  const normalized = Math.min(1, (db + 48) / 40);
  return Math.min(VOICE_WAVE_MAX_AMPLITUDE, Math.pow(normalized, 1.65) * VOICE_WAVE_MAX_AMPLITUDE);
}

export function buildVoiceWaveTargets(frame: Pick<VoiceWaveform, "level" | "peaks">) {
  const level = normalizeVoiceAmplitude(frame.level);
  const source = frame.peaks.length > 0 ? frame.peaks : [frame.level];
  return Array.from({ length: VOICE_WAVE_BAR_COUNT }, (_, index) => {
    // 固定柱位并左右镜像：每一帧只改变原地高度，不累积历史，也不会产生横向滚动感。
    const distance = Math.abs(index - (VOICE_WAVE_BAR_COUNT - 1) / 2)
      / ((VOICE_WAVE_BAR_COUNT - 1) / 2);
    const sourceIndex = Math.round(distance * (source.length - 1));
    const local = normalizeVoiceAmplitude(source[sourceIndex] ?? frame.level);
    const envelope = 1 - distance * 0.38;
    return Math.min(VOICE_WAVE_MAX_AMPLITUDE, (level * 0.68 + local * 0.32) * envelope);
  });
}

const EMPTY_ANSWER: Answer = {
  text: "",
  reasoning: "",
  sourceText: "",
  canInsert: false,
  streaming: false,
  pinned: false,
};

const REMARK_PLUGINS = [remarkGfm];

const MARKDOWN_DISALLOWED_ELEMENTS = ["img", "iframe", "script", "object", "embed", "form", "input"];

function safeMarkdownUrl(url: string): string {
  const trimmed = String(url ?? "").trim();
  return /^https?:\/\//i.test(trimmed) ? trimmed : "";
}

const SafeMarkdown = memo(function SafeMarkdown({ text }: { text: string }) {
  return <div className="assistant-markdown text-sm leading-6 text-[var(--color-fg)]">
    <ReactMarkdown
      remarkPlugins={REMARK_PLUGINS}
      disallowedElements={MARKDOWN_DISALLOWED_ELEMENTS}
      urlTransform={safeMarkdownUrl}
      components={{
        a: ({ href, children }) => {
          const safeHref = href ? safeMarkdownUrl(href) : "";
          return (
            <a
              href={safeHref || undefined}
              rel="noopener noreferrer"
              onClick={(event) => {
                event.preventDefault();
                if (safeHref) void cmd(CMD.openExternalLink, { url: safeHref }).catch(() => {});
              }}
              onAuxClick={(event) => {
                event.preventDefault();
                if (safeHref) void cmd(CMD.openExternalLink, { url: safeHref }).catch(() => {});
              }}
              className="text-[var(--color-accent-text)] underline-offset-2 hover:underline"
            >
              {children}
            </a>
          );
        },
      }}
    >
      {text}
    </ReactMarkdown>
  </div>;
});

function VoiceWave() {
  const t = useT();
  const barsRef = useRef<Array<HTMLSpanElement | null>>([]);
  const targetsRef = useRef<number[]>(Array(VOICE_WAVE_BAR_COUNT).fill(0));

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void on<VoiceWaveform>("assistant-answer-waveform", (value) => {
      if (disposed || !value.active) return;
      targetsRef.current = buildVoiceWaveTargets(value);
    })
      .then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const current = Array(VOICE_WAVE_BAR_COUNT).fill(0) as number[];
    let animationFrame = 0;
    let previousTime = performance.now();
    const animate = (time: number) => {
      const elapsed = Math.min(50, Math.max(1, time - previousTime));
      previousTime = time;
      for (let index = 0; index < VOICE_WAVE_BAR_COUNT; index += 1) {
        const target = targetsRef.current[index] ?? 0;
        const timeConstant = target > current[index] ? 58 : 135;
        const blend = 1 - Math.exp(-elapsed / timeConstant);
        current[index] += (target - current[index]) * blend;
        const scale = VOICE_WAVE_MIN_SCALE + current[index] * (1 - VOICE_WAVE_MIN_SCALE);
        const bar = barsRef.current[index];
        if (bar && Math.abs(Number(bar.dataset.scale || 0) - scale) > 0.002) {
          bar.dataset.scale = String(scale);
          bar.style.transform = `scaleY(${scale})`;
        }
      }
      animationFrame = requestAnimationFrame(animate);
    };
    animationFrame = requestAnimationFrame(animate);
    return () => cancelAnimationFrame(animationFrame);
  }, []);

  return <div className="assistant-voice-wave" role="img" aria-label={t("assistant.answer.receivingVoice")}>
    {Array.from({ length: VOICE_WAVE_BAR_COUNT }, (_, index) => <span
      key={index}
      ref={(node) => { barsRef.current[index] = node; }}
    />)}
  </div>;
}

export function AssistantAnswerApp() {
  useEntryTheme();
  useEntryLocale(resolveAssistantWindowTitle);
  const t = useT();
  const [answer, setAnswer] = useState<Answer>(EMPTY_ANSWER);
  const [message, setMessage] = useState("");
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [voiceActive, setVoiceActive] = useState(false);

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const register = async <T,>(event: string, handler: (payload: T) => void) => {
      try {
        const unlisten = await on<T>(event, (payload) => {
          if (!disposed) handler(payload);
        });
        if (disposed) unlisten(); else unlisteners.push(unlisten);
      } catch (error) {
        console.error(`订阅助手窗口事件失败：${event}`, error);
      }
    };
    void cmd<Answer>(CMD.getAssistantAnswer)
      .then((value) => { if (!disposed) setAnswer(value); })
      .catch(() => undefined);
    void register<Answer>("assistant-answer-changed", setAnswer);
    void register<VoiceInputState>("assistant-answer-voice-input", (value) => {
      setVoiceActive(value.active);
      if (value.active) {
        if (value.text) setDraft(value.text);
      } else {
        setDraft("");
      }
    });
    const keydown = (event: KeyboardEvent) => {
      if (event.key === "Escape") void cmd(CMD.closeAssistantAnswer);
    };
    window.addEventListener("keydown", keydown);
    return () => {
      disposed = true;
      for (const unlisten of unlisteners) unlisten();
      window.removeEventListener("keydown", keydown);
    };
  }, []);

  async function copy() {
    await navigator.clipboard.writeText(answer.text);
    setMessage(t("assistant.answer.copied"));
  }

  async function regenerate() {
    setBusy(true);
    setMessage("");
    try {
      await cmd(CMD.regenerateAssistantAnswer);
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  }

  async function togglePinned() {
    try {
      const next = await cmd<Answer>(CMD.setAssistantAnswerPinned, { pinned: !answer.pinned });
      setAnswer(next);
    } catch (error) {
      setMessage(String(error));
    }
  }

  async function startVoiceInput() {
    if (voiceActive || answer.streaming || busy) return;
    setMessage("");
    setDraft("");
    try {
      await cmd(CMD.startAssistantFollowUpVoice);
      setVoiceActive(true);
    } catch (error) {
      setMessage(String(error));
    }
  }

  async function sendFollowUp() {
    if (answer.streaming || busy) return;
    setMessage("");
    if (voiceActive) {
      setVoiceActive(false);
      try {
        await cmd(CMD.stopAssistantFollowUpVoice);
      } catch (error) {
        setMessage(String(error));
      }
      return;
    }
    const prompt = draft.trim();
    if (!prompt) return;
    setBusy(true);
    setDraft("");
    try {
      await cmd(CMD.continueAssistantAnswer, { prompt });
    } catch (error) {
      const text = String(error);
      if (!text.includes("已取消") && !text.toLowerCase().includes("cancel")) {
        setMessage(text);
        setDraft(prompt);
      }
    } finally {
      setBusy(false);
    }
  }

  return <div className="assistant-answer-window flex flex-col overflow-hidden text-[var(--color-fg)]">
    <header data-tauri-drag-region className="flex h-12 flex-none items-center border-b border-[var(--color-line)] px-4">
      <strong data-tauri-drag-region className="text-sm">{t("assistant.windowTitle")}</strong>
      <button
        type="button"
        className={`assistant-title-button ml-auto ${answer.pinned ? "is-active" : ""}`}
        aria-label={answer.pinned ? t("assistant.answer.unpin") : t("assistant.answer.pin")}
        aria-pressed={answer.pinned}
        title={answer.pinned ? t("assistant.answer.unpin") : t("assistant.answer.pin")}
        onClick={() => void togglePinned()}
      >
        <Pin className="h-4 w-4" />
      </button>
      <button type="button" className="assistant-title-button" aria-label={t("assistant.answer.close")} onClick={() => void cmd(CMD.closeAssistantAnswer)}>
        <X className="h-4 w-4" />
      </button>
    </header>
    <main className="min-h-0 flex-1 overflow-y-auto p-5">
      {answer.sourceText && <blockquote className="mb-4 line-clamp-3 whitespace-pre-line border-l-2 border-[var(--color-accent)] pl-3 text-xs text-[var(--color-fg-subtle)]">{answer.sourceText}</blockquote>}
      {answer.reasoning && <details className="assistant-reasoning mb-4" open={answer.streaming}>
        <summary>{answer.streaming ? t("assistant.answer.reasoningStreaming") : t("assistant.answer.reasoning")}</summary>
        <div className="mt-2 whitespace-pre-wrap break-words">{answer.reasoning}</div>
      </details>}
      {/* 正文与错误必须同时渲染：生成中断时后端会把已生成的部分连同错误一起下发，
          二选一的渲染会把用户已经读到一半的回答整段抹掉。 */}
      {answer.text
        ? <SafeMarkdown text={answer.text} />
        : !answer.error && <p className="text-sm text-[var(--color-fg-subtle)]">{answer.streaming ? t("assistant.answer.generating") : t("assistant.answer.waiting")}</p>}
      {answer.error && <p className={`text-sm text-[var(--color-err)]${answer.text ? " mt-4" : ""}`}>{answer.error}</p>}
    </main>
    <footer className="assistant-footer flex-none border-t border-[var(--color-line)]">
      <div className="assistant-actions">
        <Button size="sm" onClick={() => void copy()} disabled={!answer.text || answer.streaming}><Copy className="h-4 w-4" />{t("assistant.answer.copy")}</Button>
        <Button size="sm" onClick={() => void regenerate()} disabled={busy || answer.streaming || voiceActive}><RefreshCw className="h-4 w-4" />{t("assistant.answer.regenerate")}</Button>
        {answer.canInsert && <Button size="sm" variant="primary" onClick={() => void cmd(CMD.insertAssistantAnswer)} disabled={answer.streaming || voiceActive}><CornerDownLeft className="h-4 w-4" />{t("assistant.answer.insert")}</Button>}
        <span role="status" className="ml-auto truncate text-xs text-[var(--color-fg-subtle)]">{message}</span>
      </div>
      <div className={`assistant-composer ${voiceActive ? "is-listening" : ""}`}>
        <button
          type="button"
          className="assistant-composer-button"
          aria-label={voiceActive ? t("assistant.answer.voiceActive") : t("assistant.answer.startVoice")}
          aria-pressed={voiceActive}
          title={t("assistant.answer.voiceTitle")}
          disabled={answer.streaming || busy}
          onClick={() => void startVoiceInput()}
        >
          <Mic className="h-4 w-4" />
        </button>
        <div className="assistant-composer-input">
          {voiceActive
            ? <VoiceWave />
            : <textarea
              value={draft}
              rows={1}
              maxLength={8000}
              aria-label={t("assistant.answer.followUpAria")}
              placeholder={t("assistant.answer.followUpPlaceholder")}
              disabled={answer.streaming || busy}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey && !isImeComposing(event)) {
                  event.preventDefault();
                  void sendFollowUp();
                }
              }}
            />}
        </div>
        <button
          type="button"
          className="assistant-send-button"
          aria-label={voiceActive ? t("assistant.answer.stopVoiceAndSend") : t("assistant.answer.sendFollowUp")}
          title={voiceActive ? t("assistant.answer.stopVoiceAndSend") : t("assistant.answer.sendFollowUp")}
          disabled={answer.streaming || busy || (!voiceActive && !draft.trim())}
          onClick={() => void sendFollowUp()}
        >
          <SendHorizontal className="h-4 w-4" />
        </button>
      </div>
    </footer>
  </div>;
}

const root = document.getElementById("assistant-root");
if (root) createRoot(root).render(<StrictMode><PageErrorBoundary><AssistantAnswerApp /></PageErrorBoundary></StrictMode>);
