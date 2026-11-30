import { HelpLabel } from "@/components/ui/Tooltip";
import { useEffect, useMemo, useState } from "react";
import { notify } from "@/store/useToastStore";
import { Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, Row } from "@/components/ui/Group";
import { IconButton } from "@/components/ui/IconButton";
import { Input, NumberInput, Select, Textarea } from "@/components/ui/Input";
import { Modal } from "@/components/ui/Modal";
import { InspectorBody, InspectorHeader } from "@/components/layout/MasterDetail";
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

export function HotwordsTab({ embedded = false }: { embedded?: boolean } = {}) {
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
  const [newWord, setNewWord] = useState("");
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

  const body = (
    <>
      {embedded && (
        <div className="flex items-center justify-between gap-2 text-xs text-[var(--color-fg-subtle)]">
          <SyncStatus state={syncState} message={syncMessage} />
          <span className="ml-auto tabular-nums">{prefs.hotwords.length} / {MAX_HOTWORDS}</span>
        </div>
      )}
      <Group>
        <label className="flex min-h-[var(--row-h)] items-center gap-2">
          <Plus className="h-4 w-4 flex-none text-[var(--color-fg-subtle)]" strokeWidth={1.8} aria-hidden />
          <Input
            value={newWord}
            placeholder="输入新热词，回车添加"
            spellCheck={false}
            aria-label="新热词"
            maxLength={64}
            disabled={prefs.hotwords.length >= MAX_HOTWORDS}
            onChange={(event) => setNewWord(event.target.value)}
            onKeyDown={(event) => {
              // macOS 的 WebView 用回车确认输入法候选时 isComposing 已为 false，只能靠 keyCode 229 认出来。
              if (event.key === "Enter" && !event.nativeEvent.isComposing && event.nativeEvent.keyCode !== 229) addHotword();
            }}
            className="ui-inline-field flex-1"
          />
        </label>
        {prefs.hotwords.length > 0 && (
          <div className="max-h-[26rem] overflow-y-auto [&>*+*]:border-t [&>*+*]:border-[var(--color-line)]">
            {prefs.hotwords.map((hotword, index) => (
              <div key={index} className="group flex min-h-10 items-center gap-2 py-1">
                <Input
                  value={hotword.text}
                  placeholder="热词"
                  spellCheck={false}
                  aria-label={`第 ${index + 1} 个热词`}
                  onChange={(event) => updateHotword(index, { text: event.target.value })}
                  size="sm"
                  className="ui-inline-field flex-1 -ml-2.5"
                />
                <label className="flex shrink-0 items-center gap-1 text-[11px] text-[var(--color-fg-subtle)]">
                  <HelpLabel content="数值越高，发音相近时越优先识别成这个词。部分识别服务不支持此设置。">权重</HelpLabel>
                  <NumberInput
                    value={hotword.weight}
                    min={MIN_HOTWORD_WEIGHT}
                    max={MAX_HOTWORD_WEIGHT}
                    aria-label={`第 ${index + 1} 个热词的权重`}
                    onValueChange={(weight) => updateHotword(index, { weight })}
                    className="w-14"
                    inputClassName="ui-inline-field"
                    size="sm"
                  />
                </label>
                {/* 删除只在悬停或键盘聚焦这一行时出现，几十个热词不会排出一整列垃圾桶。 */}
                <IconButton
                  size="sm"
                  variant="dangerText"
                  className="shrink-0 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100"
                  label={`删除热词 ${hotword.text || index + 1}`}
                  onClick={() => removeHotword(index)}
                >
                  <Trash2 className="h-3.5 w-3.5" strokeWidth={1.8} aria-hidden />
                </IconButton>
              </div>
            ))}
          </div>
        )}
      </Group>

      {targets.length > 0 && <Group title="供应商同步" description="需要云端热词表的服务会自动同步，你无需手动上传。">
          <Row label="云端词表" message="获取会用云端词表替换当前热词列表，上下文模板不受影响。">
            <Select
              className="w-40"
              value={pullProviderId}
              aria-label="云端词表所属的供应商"
              onChange={(event) => setPullProviderId(event.target.value)}
            >
              {targets.map((profile) => (
                <option key={profile.id} value={profile.id}>
                  {profile.displayName}
                </option>
              ))}
            </Select>
            <Button
              size="sm"
              variant="link"
              disabled={busy || !pullProviderId}
              onClick={() => void run("获取热词", () => pullFromProvider(pullProviderId))}
            >
              获取
            </Button>
            <Button
              size="sm"
              variant="dangerText"
              disabled={busy}
              onClick={() => setClearConfirmOpen(true)}
            >
              清除
            </Button>
          </Row>
        {syncResults.length > 0 && (
          <ul className="flex flex-col gap-1 py-3 text-xs">
            {syncResults.map((result) => (
              <li
                key={result.providerId}
                className={result.ok ? "text-[var(--color-fg-subtle)]" : "text-[var(--color-err)]"}
              >
                {result.displayName}：{result.message}
              </li>
            ))}
          </ul>
        )}
      </Group>}

      <Modal
        open={clearConfirmOpen}
        onClose={() => !busy && setClearConfirmOpen(false)}
        title="清除云端词表"
        showCloseButton={false}
        className="max-w-[430px]"
        footer={
          <>
            <Button size="sm" autoFocus disabled={busy} onClick={() => setClearConfirmOpen(false)}>
              取消
            </Button>
            <Button
              size="sm"
              variant="danger"
              disabled={busy}
              onClick={async () => {
                await run("清除云端词表", clearProviders);
                setClearConfirmOpen(false);
              }}
            >
              {busy ? "正在清除..." : "清除词表"}
            </Button>
          </>
        }
      >
        <p className="text-sm leading-relaxed text-[var(--color-fg-subtle)]">
          将删除所有已启用供应商在云端保存的热词词表。上面的热词列表会保留，下次修改时会重新上传。
        </p>
      </Modal>
    </>
  );

  if (embedded) {
    return <div className="flex flex-col gap-5">{body}</div>;
  }

  return (
    <>
      <InspectorHeader
        title={<HelpLabel content="添加容易听错的人名、产品名或专业词，帮助提高识别准确率。修改后会自动保存并同步。">热词</HelpLabel>}
        right={<>
          <SyncStatus state={syncState} message={syncMessage} />
          <span className="text-xs tabular-nums text-[var(--color-fg-subtle)]">{prefs.hotwords.length} / {MAX_HOTWORDS}</span>
        </>}
      />
      <InspectorBody>{body}</InspectorBody>
    </>
  );
}

/** 简易模式「语音输入」复用的热词词库管理弹窗。 */
export function HotwordsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  return (
    <Modal
      open={open}
      onClose={onClose}
      title="热词词库"
      className="h-[74vh] max-h-[640px] max-w-2xl"
      footer={
        <Button size="sm" variant="primary" onClick={onClose}>
          完成
        </Button>
      }
    >
      <HotwordsTab embedded />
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
    <span className={`text-xs ${SYNC_TONE[state]}`} role="status">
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
