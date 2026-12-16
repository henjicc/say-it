import { Suspense, lazy, useEffect, useLayoutEffect, useState } from "react";
import { Titlebar } from "@/components/shell/Titlebar";
import { Sidebar } from "@/components/shell/Sidebar";
import { PageErrorBoundary } from "@/components/shell/PageErrorBoundary";
import { MacPermissionBanner } from "@/components/shell/MacPermissionBanner";
import { useUiStore, type ViewKey } from "@/store/useUiStore";
import { applyExternalDictPrefs, type DictPrefs } from "@/store/useDictPrefs";
import { applyExternalSubtitlePrefs, type SubtitlePrefs } from "@/store/useSubtitleStore";
import { Button } from "@/components/ui/Button";
import { CrossSlide, type SlideDirection } from "@/components/ui/CrossSlide";
import { ToastHost } from "@/components/ui/Toast";
import { cn } from "@/lib/cn";
import { CMD, EVT, cmd, on, type ExecutionModeSwitchResponse } from "@/lib/tauri";
import type { SessionStatus } from "@/store/useUiStore";
import { applyExecutionModeResponse } from "@/store/useExecutionModeStore";
import { useTauriBridge } from "@/hooks/useTauriBridge";
import { useT } from "@/i18n";
import {
  applyLiveLocaleChange,
  applyLocaleToDocument,
  useLocaleStore,
  type LocaleChangedPayload,
} from "@/store/useLocaleStore";
import { applySystemGlassToDocument, applyThemeToDocument, useThemeStore } from "@/store/useThemeStore";
import { useFloatingOrbStore } from "@/store/useFloatingOrbStore";
import { initializeSettings } from "@/features/settings/settingsBridge";
import { prefetchPageData } from "@/features/app/prefetchPages";
import { fetchQuery } from "@/hooks/useCachedQuery";
import { setupStatusQuery } from "@/features/app/pageQueries";

import { useLayoutMode } from "@/hooks/useLayoutMode";
import { UpdateFloatingCard } from "@/components/UpdateFloatingCard";
import { PluginDropInstaller } from "@/components/PluginDropInstaller";
import { ShortcutConflictDialog } from "@/features/hotkeys/ShortcutConflictDialog";
import { isMacOS } from "@/lib/platform";
import { retainImeEventSubscription, useImeStore } from "@/store/useImeStore";
import { subscribeUpdaterEvents, useUpdaterStore } from "@/store/useUpdaterStore";
import { useLocalModels } from "@/features/models/localModels";

import { DictationPage } from "@/views/dictation/DictationPage";
import { AssistantPage } from "@/views/assistant/AssistantPage";
import { SubtitlesPage } from "@/views/subtitles/SubtitlesPage";
import { TranscriptionPage } from "@/views/transcription/TranscriptionPage";
import { ModelsPage } from "@/views/models/ModelsPage";
import { LexiconPage } from "@/views/lexicon/LexiconPage";
import { HistoryPage } from "@/views/history/HistoryPage";
import { SettingsPage } from "@/views/settings/SettingsPage";
import { SimpleDictation, SimpleMore } from "@/views/simple/SimplePages";
import { SimpleSettings } from "@/views/simple/SimpleSettings";
import { SimpleSubtitlesHub as SimpleSubtitles } from "@/views/simple/SimpleSubtitlesHub";
import { SimpleTranscriptWorkspace as SimpleTranscription } from "@/views/simple/SimpleTranscriptWorkspace";

// 仅将低频弹窗与开发者调试页保持按需懒加载；常用主导航页同步打包，保证桌面端首次切页 0ms 无白屏。
const OnboardingWizard = lazy(() => import("@/components/OnboardingWizard").then((m) => ({ default: m.OnboardingWizard })));
const DeveloperPage = lazy(() => import("@/views/developer/DeveloperPage").then((m) => ({ default: m.DeveloperPage })));
const AboutDialog = lazy(() => import("@/views/AboutView").then((m) => ({ default: m.AboutDialog })));
const AppUpdateDialog = lazy(() => import("@/components/AppUpdateDialog").then((m) => ({ default: m.AppUpdateDialog })));

function renderProView(view: ViewKey): React.ReactNode {
  switch (view) {
    case "dictation": return <DictationPage />;
    case "assistant": return <AssistantPage />;
    case "subtitles": return <SubtitlesPage />;
    case "transcription": return <TranscriptionPage />;
    case "models": return <ModelsPage />;
    case "lexicon": return <LexiconPage />;
    case "history": return <HistoryPage />;
    case "settings": return <SettingsPage />;
    case "developer": return <Suspense fallback={null}><DeveloperPage /></Suspense>;
  }
}

const PRO_VIEW_ORDER: readonly ViewKey[] = [
  "dictation",
  "assistant",
  "subtitles",
  "transcription",
  "models",
  "lexicon",
  "developer",
  "history",
  "settings",
];

type SimpleViewKey = "dictation" | "subtitles" | "transcription" | "assistant" | "settings";

const SIMPLE_VIEW_KEYS: readonly SimpleViewKey[] = ["dictation", "subtitles", "transcription", "assistant", "settings"];
const SIMPLE_VIEW_TRANSITION_MS = 320;

interface SimpleViewTransition {
  from: SimpleViewKey;
  to: SimpleViewKey;
  dir: -1 | 1;
  seq: number;
}

/** 简单模式暴露核心任务、更多功能与设置；停在专业模式独有的页面时先显示语音输入。 */
function resolveSimpleView(view: ViewKey): SimpleViewKey {
  return (SIMPLE_VIEW_KEYS as readonly string[]).includes(view) ? (view as SimpleViewKey) : "dictation";
}

export default function App() {
  const view = useUiStore((s) => s.view);
  const aboutOpen = useUiStore((s) => s.aboutOpen);
  const closeAbout = useUiStore((s) => s.closeAbout);
  const updateModalOpen = useUpdaterStore((s) => s.modalOpen);
  const setSession = useUiStore((s) => s.setSession);
  const setView = useUiStore((s) => s.setView);
  const showProModeTip = useUiStore((s) => s.showProModeTip);
  const theme = useThemeStore((s) => s.theme);
  const systemTone = useThemeStore((s) => s.systemTone);
  const locale = useLocaleStore((s) => s.locale);
  const t = useT();
  const systemGlass = useFloatingOrbStore((s) => s.settings);
  const [settingsReady, setSettingsReady] = useState(false);
  // 首次启动必须走完引导；从设置页重新运行的可以随时关闭。
  const [setup, setSetup] = useState<"closed" | "required" | "optional">("closed");
  const [initError, setInitError] = useState("");
  const [macBannerVisible, setMacBannerVisible] = useState(false);

  const bridgeReady = useTauriBridge();
  const layoutMode = useUiStore((s) => s.layoutMode);
  const macPro = isMacOS && layoutMode === "pro";
  useLayoutMode();

  const activeSimpleView = resolveSimpleView(view);
  const [prevProView, setPrevProView] = useState<ViewKey>(view);
  const [proViewDir, setProViewDir] = useState<SlideDirection>(0);
  if (view !== prevProView) {
    const prevIdx = PRO_VIEW_ORDER.indexOf(prevProView);
    const nextIdx = PRO_VIEW_ORDER.indexOf(view);
    setPrevProView(view);
    setProViewDir(layoutMode === "pro" && prevIdx >= 0 && nextIdx >= 0 ? (nextIdx > prevIdx ? 1 : -1) : 0);
  }
  const [prevSimpleView, setPrevSimpleView] = useState<SimpleViewKey>(activeSimpleView);
  const [simpleTransition, setSimpleTransition] = useState<SimpleViewTransition | null>(null);
  if (activeSimpleView !== prevSimpleView) {
    const prevIdx = SIMPLE_VIEW_KEYS.indexOf(prevSimpleView);
    const nextIdx = SIMPLE_VIEW_KEYS.indexOf(activeSimpleView);
    setPrevSimpleView(activeSimpleView);
    if (layoutMode === "simple") {
      setSimpleTransition({
        from: prevSimpleView,
        to: activeSimpleView,
        dir: nextIdx > prevIdx ? 1 : -1,
        seq: (simpleTransition?.seq ?? 0) + 1,
      });
    } else if (simpleTransition !== null) {
      setSimpleTransition(null);
    }
  } else if (layoutMode !== "simple" && simpleTransition !== null) {
    setSimpleTransition(null);
  }
  const [visitedSimpleViews, setVisitedSimpleViews] = useState<SimpleViewKey[]>([activeSimpleView]);
  const mountedSimpleViews = [
    ...visitedSimpleViews,
    ...(simpleTransition && !visitedSimpleViews.includes(simpleTransition.from) ? [simpleTransition.from] : []),
    ...(visitedSimpleViews.includes(activeSimpleView) || simpleTransition?.from === activeSimpleView ? [] : [activeSimpleView]),
  ];

  useEffect(() => {
    if (layoutMode !== "simple") return;
    setVisitedSimpleViews((prev) => (prev.includes(activeSimpleView) ? prev : [...prev, activeSimpleView]));
  }, [layoutMode, activeSimpleView]);

  useEffect(() => {
    if (!simpleTransition) return;
    const seq = simpleTransition.seq;
    const timer = window.setTimeout(() => {
      setSimpleTransition((current) => (current?.seq === seq ? null : current));
    }, SIMPLE_VIEW_TRANSITION_MS + 60);
    return () => window.clearTimeout(timer);
  }, [simpleTransition]);

  useEffect(() => {
    // 初始化失败不能当作正常启动。这里是前端唯一一次从 Rust 拉取权威配置的地方，
    // 失败意味着各个 store 停在空默认值上；照常渲染的话，用户一次正常编辑就会把
    // 默认值整份写回后端，覆盖掉磁盘上的真实配置（热词与上下文没有 localStorage
    // 镜像，覆盖后不可恢复）。所以要把错误显式呈现出来，而不是只写 console。
    void initializeSettings()
      .catch((error: unknown) => setInitError(String(error)))
      .finally(() => setSettingsReady(true));
  }, []);

  useEffect(() => {
    if (!settingsReady || !bridgeReady) return;
    void cmd(CMD.mainWindowReady).catch((error) => {
      console.error("主窗口 ready 握手失败", error);
    });
  }, [bridgeReady, settingsReady]);

  // 布局阶段写入主题令牌：之后运行的各处 effect（如波形画布重绘）读到的已是新主题。
  useLayoutEffect(() => {
    applyThemeToDocument(theme, document, systemTone);
  }, [theme, systemTone]);

  useLayoutEffect(() => {
    applyLocaleToDocument(locale, document, t("common.brand"));
  }, [locale, t]);

  useEffect(() => {
    applySystemGlassToDocument(systemGlass);
  }, [systemGlass.glassEnabled, systemGlass.glassTint]);

  useEffect(() => {
    cmd<SessionStatus>(CMD.getSessionStatus)
      .then((status) => setSession(status))
      .catch(() => {});
  }, [setSession]);

  useEffect(() => {
    if (!settingsReady) return;
    void prefetchPageData();
    // 引导版本升级不能撤销用户已关闭的选择；后续只通过设置页手动打开。
    void fetchQuery(setupStatusQuery).then((status) => { if (status.onboardingVersion === 0) setSetup("required"); }).catch(() => {});
    const open = () => setSetup((current) => current === "required" ? current : "optional");
    window.addEventListener("sayit-open-setup", open);
    return () => window.removeEventListener("sayit-open-setup", open);
  }, [settingsReady]);

  // 托盘、指示窗等窗口外入口要打开的页面：窗口新建时请求先记在后端，加载后取走；已打开时收到通知再取。
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];
    const register = (promise: Promise<() => void>) => {
      void promise
        .then((unlisten) => {
          if (active) unlisteners.push(unlisten);
          else unlisten();
        })
        .catch((error) => console.error("订阅主窗口事件失败", error));
    };
    const openRequested = () => {
      void cmd<string | null>(CMD.takePendingMainView).then((requested) => {
        if (!requested) return;
        if (requested === "updates") {
          void useUpdaterStore.getState().refresh();
          void useLocalModels.getState().hydrateCached();
          useUpdaterStore.getState().openModal();
        } else {
          setView(requested as ViewKey);
        }
      });
    };
    openRequested();
    register(on(EVT.openMainView, openRequested));
    register(on<Partial<DictPrefs>>(EVT.dictationPrefsChangedExternally, applyExternalDictPrefs));
    register(on<Partial<SubtitlePrefs>>(EVT.subtitlePrefsChangedExternally, applyExternalSubtitlePrefs));
    register(on<ExecutionModeSwitchResponse>(EVT.executionModeChanged, applyExecutionModeResponse));
    register(on<LocaleChangedPayload>(EVT.localeChanged, applyLiveLocaleChange));
    register(subscribeUpdaterEvents());
    void useUpdaterStore.getState().refresh();
    const releaseIme = isMacOS ? () => {} : retainImeEventSubscription();
    if (!isMacOS) {
      void useImeStore.getState().refresh({ silent: true });
    }
    return () => {
      active = false;
      releaseIme();
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [setView]);

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-[var(--color-bg-sidebar)] text-[var(--color-fg)]">
      {!settingsReady ? null : <>
      {!macPro && <Titlebar onboardingOpen={setup !== "closed"} />}
      {initError && (
        <div
          role="alert"
          className="flex flex-none items-start gap-3 border-b border-[var(--color-line)] bg-[color-mix(in_srgb,var(--color-err)_10%,transparent)] px-9 py-3"
        >
          <div className="min-w-0 flex-1 text-xs leading-relaxed text-[var(--color-err)]">
            {t("common.app.settingsLoadFailed")}
            <span className="opacity-80">{t("common.app.settingsLoadFailedHint")}</span>
            <span className="mt-1 block break-all font-mono opacity-70">{initError}</span>
          </div>
          <Button size="sm" variant="primary" onClick={() => void cmd(CMD.restartApp)}>
            {t("common.action.restartNow")}
          </Button>
        </div>
      )}
      <div className="relative flex min-h-0 flex-1">
        {layoutMode === "pro" && <Sidebar />}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[var(--color-bg)]">
          <MacPermissionBanner
            suppressed={setup !== "closed"}
            macPro={macPro}
            onVisibleChange={setMacBannerVisible}
          />
          <div className={cn(
            "relative flex min-h-0 min-w-0 flex-1 overflow-hidden bg-[var(--color-bg)]",
            layoutMode === "simple" && "flex-col",
            macPro && macBannerVisible && "[&_.window-drag-strip]:hidden",
          )}>
            {layoutMode === "pro" ? (
              <CrossSlide
                activeKey={view}
                direction={proViewDir}
                axis="y"
                layout="fill"
                surfaceClassName="bg-[var(--color-bg)]"
              >
                <PageErrorBoundary key={`pro:${view}`}>
                  {renderProView(view)}
                </PageErrorBoundary>
              </CrossSlide>
            ) : (
              mountedSimpleViews.map((simpleKey) => {
                const isActive = simpleKey === activeSimpleView;
                const isEntering = isActive && simpleTransition?.to === simpleKey;
                const isExiting = !isActive && simpleTransition?.from === simpleKey;
                const transitionSeq = simpleTransition?.seq;
                const motionClass = isEntering
                  ? (simpleTransition.dir === 1 ? "simple-view-enter-right" : "simple-view-enter-left")
                  : isExiting
                    ? (simpleTransition.dir === 1 ? "simple-view-exit-left" : "simple-view-exit-right")
                    : "";
                return (
                  <div
                    key={simpleKey}
                    aria-hidden={isExiting ? true : undefined}
                    onAnimationEnd={isEntering ? (event) => {
                      if (event.target !== event.currentTarget) return;
                      setSimpleTransition((current) => (current?.seq === transitionSeq ? null : current));
                    } : undefined}
                    className={cn(
                      "min-h-0 min-w-0 flex-col overflow-hidden",
                      isEntering && `absolute inset-0 z-[2] flex bg-[var(--color-bg)] ${motionClass}`,
                      isExiting && `pointer-events-none absolute inset-0 z-[1] flex bg-[var(--color-bg)] ${motionClass}`,
                      isActive && !isEntering && "flex flex-1",
                      !isActive && !isExiting && "hidden",
                    )}
                  >
                    <PageErrorBoundary key={`simple:${simpleKey}`}>
                      {simpleKey === "dictation" && <SimpleDictation />}
                      {simpleKey === "subtitles" && <SimpleSubtitles active={isActive} />}
                      {simpleKey === "transcription" && <SimpleTranscription active={isActive} />}
                      {simpleKey === "assistant" && <SimpleMore />}
                      {simpleKey === "settings" && <SimpleSettings />}
                    </PageErrorBoundary>
                  </div>
                );
              })
            )}
          </div>
        </div>
        <Suspense fallback={null}>
          {aboutOpen && <AboutDialog open={aboutOpen} onClose={closeAbout} />}
          {updateModalOpen && setup === "closed" && <AppUpdateDialog suppressed={false} />}
          {setup !== "closed" && (
            <OnboardingWizard
              open
              required={setup === "required"}
              onComplete={() => {
                if (layoutMode === "simple") showProModeTip?.();
              }}
              onClose={() => setSetup("closed")}
            />
          )}
        </Suspense>
        <UpdateFloatingCard suppressed={setup !== "closed"} />
        <PluginDropInstaller />
        <ShortcutConflictDialog />
        <ToastHost />
      </div>
      </>}
    </div>
  );
}
