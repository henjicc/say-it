import { HelpLabel, Tooltip } from "@/components/ui/Tooltip";
import { useEffect, useMemo, useState } from "react";
import { notify } from "@/store/useToastStore";
import { Download, Plus, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, NumberInput, Select, Textarea } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { Tabs } from "@/components/ui/Tabs";
import { PersonaProposalBanner } from "@/views/McpIntegrationSection";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
import { cn } from "@/lib/cn";
import { useProviderStore } from "@/store/useProviderStore";
import {
  DEFAULT_HOTWORD_WEIGHT,
  HOTWORDS_PLACEHOLDER,
  MAX_CONTEXT_CHARS,
  MAX_HOTWORDS,
  MAX_HOTWORD_WEIGHT,
  MIN_HOTWORD_WEIGHT,
  renderContextPreview,
  supportsHotwordSync,
  useCustomizationStore,
  type CustomizationPrefs,
  type Hotword,
  type SyncState,
} from "@/store/useCustomizationStore";

const TABLE_GRID = "grid grid-cols-[minmax(0,1fr)_5.5rem_2rem] items-center gap-3";

function useHotwordsController() {
  const prefs = useCustomizationStore((state) => state.prefs);
  const patch = useCustomizationStore((state) => state.patch);
  const syncState = useCustomizationStore((state) => state.syncState);
  const syncMessage = useCustomizationStore((state) => state.syncMessage);
  const syncResults = useCustomizationStore((state) => state.syncResults);
  const pullFromProvider = useCustomizationStore((state) => state.pullFromProvider);
  const clearProviders = useCustomizationStore((state) => state.clearProviders);
  const profiles = useProviderStore((state) => state.profiles);

  const [busy, setBusy] = useState(false);
  const [pullProviderId, setPullProviderId] = useState("");
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false);
  const [newWord, setNewWord] = useState("");

  const targets = useMemo(() => profiles.filter(supportsHotwordSync), [profiles]);

  useEffect(() => {
    if (targets.length && !targets.some((item) => item.id === pullProviderId)) {
      setPullProviderId(targets[0].id);
    }
  }, [targets, pullProviderId]);

  // 全部基于「写入时的最新状态」计算，并把失败显示出来。
  //
  // 此前这三个操作都用渲染时捕获的 prefs.hotwords 按下标算负载，再 `void patch(...)`
  // 发出去：第一次保存还没返回就做第二次操作，后者会基于旧数组算出负载把前者整份
  // 覆盖掉；而后端校验（单条 64 字符、模板 4000 字符）拒绝时，浮动的 promise 把错误
  // 吞掉，store 不更新，受控输入框无声回滚，用户完全不知道发生了什么。
  const save = (
    label: string,
    updater: (current: CustomizationPrefs) => Partial<CustomizationPrefs>,
  ) => {
    void patch(updater).catch((error) => notify(`${label}失败：${String(error)}`, "err"));
  };
  const updateHotword = (index: number, partial: Partial<Hotword>) => {
    save("保存热词", (current) => ({
      hotwords: current.hotwords.map((item, i) => (i === index ? { ...item, ...partial } : item)),
    }));
  };
  const removeHotword = (index: number) => {
    save("删除热词", (current) => ({
      hotwords: current.hotwords.filter((_, i) => i !== index),
    }));
  };
  const addHotword = () => {
    const text = newWord.trim();
    if (!text || prefs.hotwords.length >= MAX_HOTWORDS) return;
    if (prefs.hotwords.some((item) => item.text.trim().toLocaleLowerCase() === text.toLocaleLowerCase())) {
      notify("该词已经在热词表中");
      return;
    }
    // 保存成功后才清空输入框，后端拒绝时（例如超长）原文还在，改一改就能再试。
    void patch((current) => ({ hotwords: [{ text, weight: DEFAULT_HOTWORD_WEIGHT }, ...current.hotwords] }))
      .then(() => setNewWord(""))
      .catch((error) => notify(`新增热词失败：${String(error)}`, "err"));
  };

  const run = async (label: string, action: () => Promise<void>) => {
    setBusy(true);
    try {
      await action();
      notify(`${label}完成`);
    } catch (error) {
      notify(`${label}失败：${String(error)}`, "err");
    } finally {
      setBusy(false);
    }
  };

  return {
    prefs,
    syncState,
    syncMessage,
    syncResults,
    pullFromProvider,
    clearProviders,
    targets,
    busy,
    pullProviderId,
    setPullProviderId,
    clearConfirmOpen,
    setClearConfirmOpen,
    newWord,
    setNewWord,
    addHotword,
    updateHotword,
    removeHotword,
    run,
  };
}

type HotwordsController = ReturnType<typeof useHotwordsController>;

function HotwordsAddBar({ ctrl, className }: { ctrl: HotwordsController; className?: string }) {
  const full = ctrl.prefs.hotwords.length >= MAX_HOTWORDS;
  return (
    <div className={cn("flex items-center gap-2", className)}>
      <Input
        size="sm"
        value={ctrl.newWord}
        placeholder="输入新热词，回车添加（人名、品牌名、专业术语）"
        spellCheck={false}
        aria-label="新热词"
        maxLength={64}
        disabled={full}
        onChange={(event) => ctrl.setNewWord(event.target.value)}
        onKeyDown={(event) => {
          // macOS 的 WebView 用回车确认输入法候选时 isComposing 已为 false，只能靠 keyCode 229 认出来。
          if (event.key === "Enter" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) {
            ctrl.addHotword();
          }
        }}
        className="flex-1"
      />
      <Button
        size="sm"
        variant="primary"
        disabled={full || !ctrl.newWord.trim()}
        onClick={ctrl.addHotword}
      >
        <Plus className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
        <span>添加</span>
      </Button>
    </div>
  );
}

function HotwordsTable({
  ctrl,
  rowPaddingClass,
  scrollClassName,
}: {
  ctrl: HotwordsController;
  rowPaddingClass: string;
  scrollClassName?: string;
}) {
  const { hotwords } = ctrl.prefs;

  if (hotwords.length === 0) {
    return (
      <div className={cn("flex flex-1 items-center justify-center py-10 text-xs text-[var(--color-fg-subtle)]", rowPaddingClass)}>
        还没有热词，在上方输入常用人名、品牌名或术语即可添加。
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className={cn(TABLE_GRID, "h-8 shrink-0 border-b border-[var(--color-line)] text-[11.5px] font-medium text-[var(--color-fg-subtle)]", rowPaddingClass)}>
        <span>词语</span>
        <div className="flex justify-end pr-1">
          <HelpLabel content="数值越高，发音相近时越优先识别成这个词。部分识别服务不支持此设置。">
            权重
          </HelpLabel>
        </div>
        <span aria-hidden />
      </div>

      <div className={cn("min-h-0 flex-1 overflow-y-auto divide-y divide-[var(--color-line)]", scrollClassName)}>
        {hotwords.map((hotword, index) => (
          <div
            key={index}
            className={cn(
              TABLE_GRID,
              "group h-10 transition-colors duration-[var(--dur-fast)] hover:bg-[var(--color-row-hover)]",
              rowPaddingClass,
            )}
          >
            <input
              type="text"
              value={hotword.text}
              placeholder="热词"
              spellCheck={false}
              aria-label={`第 ${index + 1} 个热词`}
              onChange={(event) => ctrl.updateHotword(index, { text: event.target.value })}
              className="h-7 w-full min-w-0 border-b border-transparent bg-transparent px-0 text-[13px] text-[var(--color-fg)] outline-none transition-colors focus:border-[var(--accent-ring)]"
            />
            <div className="flex justify-end">
              <NumberInput
                value={hotword.weight}
                min={MIN_HOTWORD_WEIGHT}
                max={MAX_HOTWORD_WEIGHT}
                aria-label={`第 ${index + 1} 个热词的权重`}
                onValueChange={(weight) => ctrl.updateHotword(index, { weight })}
                className="w-[4.5rem]"
                inputClassName="ui-inline-field text-right"
                size="sm"
              />
            </div>
            <div className="flex justify-end">
              {/* 删除只在悬停或键盘聚焦这一行时出现，几十个热词不会排出一整列垃圾桶。 */}
              <IconButton
                size="sm"
                variant="dangerText"
                className="shrink-0 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                label={`删除热词 ${hotword.text || index + 1}`}
                onClick={() => ctrl.removeHotword(index)}
              >
                <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
              </IconButton>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function ClearCloudConfirmModal({ ctrl }: { ctrl: HotwordsController }) {
  return (
    <Modal
      open={ctrl.clearConfirmOpen}
      onClose={() => !ctrl.busy && ctrl.setClearConfirmOpen(false)}
      title="清除云端词表"
      showCloseButton={false}
      className="max-w-[430px]"
      footer={
        <>
          <Button size="sm" autoFocus disabled={ctrl.busy} onClick={() => ctrl.setClearConfirmOpen(false)}>
            取消
          </Button>
          <Button
            size="sm"
            variant="danger"
            disabled={ctrl.busy}
            onClick={async () => {
              await ctrl.run("清除云端词表", ctrl.clearProviders);
              ctrl.setClearConfirmOpen(false);
            }}
          >
            {ctrl.busy ? "正在清除..." : "清除词表"}
          </Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
        将删除所有已启用供应商在云端保存的热词词表。上面的热词列表会保留，下次修改时会重新上传。
      </p>
    </Modal>
  );
}

export function HotwordsTab() {
  const ctrl = useHotwordsController();

  return (
    <>
      <InspectorHeader
        title="热词"
        right={
          <>
            <SyncStatus state={ctrl.syncState} message={ctrl.syncMessage} />
            <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">
              {ctrl.prefs.hotwords.length} / {MAX_HOTWORDS}
            </span>
          </>
        }
      />
      <InspectorBody>
        <div className="flex flex-col gap-3">
          <PersonaProposalBanner />
          <HotwordsAddBar ctrl={ctrl} />
          <div className="border-y border-[var(--color-line)]">
            <HotwordsTable ctrl={ctrl} rowPaddingClass="px-2" scrollClassName="max-h-[26rem]" />
          </div>
        </div>

        {ctrl.targets.length > 0 && (
          <Group title="供应商同步" description="需要云端热词表的服务会自动同步，你无需手动上传。">
            <Row
              label="云端词表"
              hint="获取会用云端词表替换当前热词列表，上下文模板不受影响。"
            >
              <Select
                className="w-36"
                value={ctrl.pullProviderId}
                aria-label="云端词表所属的供应商"
                onChange={(event) => ctrl.setPullProviderId(event.target.value)}
              >
                {ctrl.targets.map((profile) => (
                  <option key={profile.id} value={profile.id}>
                    {profile.displayName}
                  </option>
                ))}
              </Select>
              <Button
                size="sm"
                variant="text"
                disabled={ctrl.busy || !ctrl.pullProviderId}
                onClick={() => void ctrl.run("获取热词", () => ctrl.pullFromProvider(ctrl.pullProviderId))}
              >
                <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                <span>获取</span>
              </Button>
              <Button
                size="sm"
                variant="dangerText"
                disabled={ctrl.busy}
                onClick={() => ctrl.setClearConfirmOpen(true)}
              >
                清除
              </Button>
            </Row>
            {ctrl.syncResults.length > 0 && (
              <ul className="flex flex-col gap-1 py-2 text-xs">
                {ctrl.syncResults.map((result) => (
                  <li
                    key={result.providerId}
                    className={result.ok ? "text-[var(--color-fg-subtle)]" : "text-[var(--color-err)]"}
                  >
                    {result.displayName}：{result.message}
                  </li>
                ))}
              </ul>
            )}
          </Group>
        )}

        <ClearCloudConfirmModal ctrl={ctrl} />
      </InspectorBody>
    </>
  );
}

/** 简易模式「语音输入」复用的通栏工作台热词弹窗：上添加、中独立滚动表、下云端操作与完成。 */
export function HotwordsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const ctrl = useHotwordsController();
  const singleTarget = ctrl.targets.length === 1 ? ctrl.targets[0] : null;

  return (
    <>
      <Modal
        open={open}
        onClose={onClose}
        padded={false}
        title={
          <span className="inline-flex items-center gap-2.5">
            <span>热词词库</span>
            <span className="text-xs font-normal tabular-nums text-[var(--color-fg-subtle)]">
              {ctrl.prefs.hotwords.length} / {MAX_HOTWORDS}
            </span>
            <SyncStatus state={ctrl.syncState} message={ctrl.syncMessage} />
          </span>
        }
        className="h-[70vh] max-h-[600px] max-w-[600px]"
        bodyClassName="flex flex-col overflow-hidden"
        footer={
          <>
            {ctrl.targets.length > 0 && (
              <div className="mr-auto flex min-w-0 items-center gap-1.5">
                {singleTarget ? (
                  <span className="text-xs text-[var(--color-fg-subtle)]">{singleTarget.displayName}</span>
                ) : (
                  <Select
                    size="sm"
                    className="w-32"
                    value={ctrl.pullProviderId}
                    aria-label="云端词表所属的供应商"
                    onChange={(event) => ctrl.setPullProviderId(event.target.value)}
                  >
                    {ctrl.targets.map((profile) => (
                      <option key={profile.id} value={profile.id}>
                        {profile.displayName}
                      </option>
                    ))}
                  </Select>
                )}
                <Tooltip content="从所选供应商拉取云端词表并替换当前本地热词（不影响上下文模板）。">
                  <Button
                    size="sm"
                    variant="text"
                    disabled={ctrl.busy || !ctrl.pullProviderId}
                    onClick={() => void ctrl.run("获取热词", () => ctrl.pullFromProvider(ctrl.pullProviderId))}
                  >
                    <Download className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                    <span>云端获取</span>
                  </Button>
                </Tooltip>
                <Tooltip content="清除已启用供应商云端保存的热词表，本地列表会保留。">
                  <Button
                    size="sm"
                    variant="dangerText"
                    disabled={ctrl.busy}
                    onClick={() => ctrl.setClearConfirmOpen(true)}
                  >
                    清除云端
                  </Button>
                </Tooltip>
              </div>
            )}
            <Button size="sm" variant="primary" onClick={onClose}>
              完成
            </Button>
          </>
        }
      >
        <div className="shrink-0 border-b border-[var(--color-line)] px-5 py-3">
          <HotwordsAddBar ctrl={ctrl} />
        </div>
        <HotwordsTable ctrl={ctrl} rowPaddingClass="px-5" />
      </Modal>
      <ClearCloudConfirmModal ctrl={ctrl} />
    </>
  );
}

/** 简洁模式「个性设定」双 Tab 弹窗：去权重数字、去模板占位符，一站管理常用词与个人背景。 */
export function PersonaModal({
  open,
  onClose,
  initialTab = "words",
}: {
  open: boolean;
  onClose: () => void;
  initialTab?: "words" | "background";
}) {
  const ctrl = useHotwordsController();
  const patch = useCustomizationStore((state) => state.patch);
  const [tab, setTab] = useState<"words" | "background">(initialTab);
  useEffect(() => {
    if (open) setTab(initialTab);
  }, [initialTab, open]);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="个性设定"
      padded={false}
      className="h-[66vh] max-h-[560px] max-w-[540px]"
      bodyClassName="flex flex-col overflow-hidden"
      footer={
        <Button size="sm" variant="primary" onClick={onClose}>
          完成
        </Button>
      }
    >
      <div className="shrink-0 border-b border-[var(--color-line)] px-5 py-3 space-y-3">
        <PersonaProposalBanner open={open} />
        <Tabs<"words" | "background">
          variant="view"
          ariaLabel="个性设定分页"
          tabs={[
            { key: "words", label: "常用词" },
            { key: "background", label: "个人背景" },
          ]}
          active={tab}
          onChange={setTab}
          className="w-full grid grid-cols-2"
        />
      </div>

      {tab === "words" ? (
        <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-5 py-4">
          <HotwordsAddBar ctrl={ctrl} />
          {ctrl.prefs.hotwords.length === 0 ? (
            <p className="py-8 text-center text-xs text-[var(--color-fg-subtle)]">
              还没有常用词，输入容易听错的人名、品牌名或术语后回车即可添加。
            </p>
          ) : (
            <div className="flex flex-wrap gap-2">
              {ctrl.prefs.hotwords.map((item, index) => (
                <span
                  key={`${item.text}-${index}`}
                  className="inline-flex max-w-full items-center gap-1 rounded-[var(--radius-sm)] border border-[var(--color-line)] bg-[var(--color-surface)] px-2.5 py-1 text-xs text-[var(--color-fg)]"
                >
                  <span className="truncate">{item.text}</span>
                  <button
                    type="button"
                    aria-label={`删除 ${item.text}`}
                    onClick={() => ctrl.removeHotword(index)}
                    className="grid h-4 w-4 flex-none cursor-pointer place-items-center rounded-[var(--radius-xs)] text-[var(--color-fg-faint)] hover:bg-[var(--color-surface-hover)] hover:text-[var(--color-fg)]"
                  >
                    <X className="h-3 w-3" strokeWidth={1.75} aria-hidden />
                  </button>
                </span>
              ))}
            </div>
          )}
          <p className="mt-auto pt-2 text-xs text-[var(--color-fg-subtle)]">
            自动用于语音识别与润色纠错；如需调整权重或云端词表，可在专业模式「词库」管理。
          </p>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-5 py-4">
          <p className="text-xs leading-relaxed text-[var(--color-fg-muted)]">
            用一两句话介绍你的职业、常用工具或表达习惯，润色模型会更准确地理解同音词与专业语境。
          </p>
          <Textarea
            rows={7}
            spellCheck={false}
            aria-label="个人背景"
            maxLength={MAX_CONTEXT_CHARS}
            placeholder="例如：我做桌面软件开发和视频剪辑，平时经常聊 Rust、React、达芬奇，输出希望简洁直接。"
            value={ctrl.prefs.contextTemplate}
            onChange={(event) => {
              void patch({ contextTemplate: event.target.value }).catch((error) =>
                notify(`保存个人背景失败：${String(error)}`, "err"),
              );
            }}
          />
          <div className="flex items-center justify-between text-xs text-[var(--color-fg-subtle)]">
            <span>留空则不使用背景说明</span>
            <span className="tabular-nums">
              {ctrl.prefs.contextTemplate.length} / {MAX_CONTEXT_CHARS}
            </span>
          </div>
        </div>
      )}
    </Modal>
  );
}

const SYNC_TONE: Record<SyncState, string> = {
  idle: "",
  pending: "text-[var(--color-fg-subtle)]",
  syncing: "text-[var(--color-fg-subtle)]",
  done: "text-[var(--color-fg-subtle)]",
  error: "text-[var(--color-err)]",
};

function SyncStatus({ state, message }: { state: SyncState; message: string }) {
  if (state === "idle" || !message) return null;
  return (
    <span className={`text-xs font-normal ${SYNC_TONE[state]}`} role="status">
      {message}
    </span>
  );
}

export function ContextTab() {
  const prefs = useCustomizationStore((state) => state.prefs);
  const patch = useCustomizationStore((state) => state.patch);
  const preview = renderContextPreview(prefs);

  const insertHotwordsVariable = () => {
    const template = prefs.contextTemplate;
    void patch({
      contextTemplate: template ? `${template}${HOTWORDS_PLACEHOLDER}` : HOTWORDS_PLACEHOLDER,
    });
  };

  return (
    <>
    <InspectorHeader title="上下文" />
    <InspectorBody>
      <Group
        title="模板"
        description="在这里写下录音中可能出现的人名、术语和背景信息，帮助支持此功能的模型识别。请写出具体人名或术语，只有笼统描述无法帮助纠正这些词。留空则不使用；点击“插入热词”可带上热词表。"
        right={<Button size="sm" variant="text" onClick={insertHotwordsVariable}>插入热词</Button>}
      >
        <div className="py-3">
          <Textarea
            rows={8}
            spellCheck={false}
            aria-label="上下文模板"
            placeholder={`例如：\n本次录音涉及以下术语：${HOTWORDS_PLACEHOLDER}。内容为一场关于语音识别的技术分享。`}
            value={prefs.contextTemplate}
            onChange={(event) => void patch({ contextTemplate: event.target.value })}
          />
        </div>
      </Group>

      <Group
        title="发送内容预览"
        description={`这里是识别时会使用的背景文字，最多保留 ${MAX_CONTEXT_CHARS} 个字符。`}
        right={<span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{preview.length} / {MAX_CONTEXT_CHARS} 字符</span>}
      >
        <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words py-3 text-xs text-[var(--color-fg-muted)]">
          {preview || "（未填写，识别时不使用背景文字）"}
        </pre>
      </Group>
    </InspectorBody>
    </>
  );
}
