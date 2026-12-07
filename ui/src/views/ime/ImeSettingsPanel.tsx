import { useEffect } from "react";
import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Group, ROW_CONTROL_W, Reveal, Row } from "@/components/ui/Group";
import { Select } from "@/components/ui/Input";
import { Pill } from "@/components/ui/Pill";
import { Switch } from "@/components/ui/Switch";
import { cn } from "@/lib/cn";
import type { ImeSettings, ImeStatus } from "@/lib/tauri";
import {
  DEFAULT_IME_SETTINGS,
  formatImeBytes,
  formatImeError,
  isImeBusyPhase,
  retainImeEventSubscription,
  useImeStore,
} from "@/store/useImeStore";
import { notify } from "@/store/useToastStore";

interface PinyinSchemeOption {
  value: string;
  label: string;
  schemaId: string;
  shuangpinScheme: string | null;
}

const PINYIN_SCHEMES: readonly PinyinSchemeOption[] = [
  { value: "full", label: "全拼", schemaId: "rime_ice", shuangpinScheme: null },
  { value: "double_pinyin_flypy", label: "小鹤双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_flypy" },
  { value: "double_pinyin", label: "自然码双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin" },
  { value: "double_pinyin_mspy", label: "微软双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_mspy" },
  { value: "double_pinyin_sogou", label: "搜狗双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_sogou" },
  { value: "double_pinyin_abc", label: "智能 ABC 双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_abc" },
  { value: "double_pinyin_ziguang", label: "紫光双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_ziguang" },
  { value: "double_pinyin_jiajia", label: "拼音加加双拼", schemaId: "rime_ice", shuangpinScheme: "double_pinyin_jiajia" },
];

const PAGE_SIZE_OPTIONS = [3, 4, 5, 6, 7, 8, 9] as const;

function resolveSchemeKey(settings: ImeSettings): string {
  const sp = settings.shuangpinScheme?.trim().toLowerCase() ?? "";
  if (!sp) return "full";
  if (sp === "flypy" || sp === "xiaohe" || sp === "double_pinyin_flypy") return "double_pinyin_flypy";
  if (sp === "zrm" || sp === "natural" || sp === "ziranma" || sp === "double_pinyin") return "double_pinyin";
  if (sp === "mspy" || sp === "microsoft" || sp === "double_pinyin_mspy") return "double_pinyin_mspy";
  if (sp === "sogou" || sp === "double_pinyin_sogou") return "double_pinyin_sogou";
  if (sp === "abc" || sp === "double_pinyin_abc") return "double_pinyin_abc";
  if (sp === "ziguang" || sp === "double_pinyin_ziguang") return "double_pinyin_ziguang";
  if (sp === "jiajia" || sp === "double_pinyin_jiajia") return "double_pinyin_jiajia";
  return "full";
}

function statusBadge(status: ImeStatus | null): { text: string; tone: "neutral" | "ok" | "warn" | "err" } {
  if (!status) return { text: "读取中", tone: "neutral" };
  if (!status.supported || status.phase === "unsupported") return { text: "暂未开放", tone: "neutral" };
  switch (status.phase) {
    case "ready":
      return { text: "已启用", tone: "ok" };
    case "downloading":
      return { text: "下载中", tone: "warn" };
    case "registering":
      return { text: "等待授权", tone: "warn" };
    case "deploying":
      return { text: "初始化中", tone: "warn" };
    case "unregistering":
      return { text: "关闭中", tone: "warn" };
    case "unregistered":
      return { text: "待重新注册", tone: "warn" };
    case "error":
      return { text: "异常", tone: "err" };
    default:
      return { text: "未启用", tone: "neutral" };
  }
}

function phaseProgressMessage(status: ImeStatus | null): string | null {
  if (!status) return null;
  if (status.phase === "downloading") {
    const p = status.downloadProgress;
    if (p && p.totalBytes > 0) {
      const pct = Math.min(100, Math.round((p.downloadedBytes / p.totalBytes) * 100));
      return `正在下载 ${p.filename}（${formatImeBytes(p.downloadedBytes)} / ${formatImeBytes(p.totalBytes)} · ${pct}%）`;
    }
    return "正在下载输入法组件与词库…";
  }
  if (status.phase === "registering") {
    return "请在弹出的 Windows 管理员授权窗口中点击「是」，以完成系统输入法注册。";
  }
  if (status.phase === "deploying") {
    return "正在初始化拼音引擎与词库…";
  }
  if (status.phase === "unregistering") {
    return "正在从系统语言栏注销说吧输入法…";
  }
  return null;
}

/**
 * 说吧输入法设置面板（默认关闭，开启后平滑展开二级配置）。
 * 专业模式（语音输入 → 输入法）与简单模式（设置 → 通用与外观）共用。
 */
export function ImeSettingsPanel() {
  const status = useImeStore((s) => s.status);
  const busyAction = useImeStore((s) => s.busyAction);
  const actionError = useImeStore((s) => s.actionError);
  const refresh = useImeStore((s) => s.refresh);
  const enable = useImeStore((s) => s.enable);
  const disable = useImeStore((s) => s.disable);
  const updateSettings = useImeStore((s) => s.updateSettings);
  const setGrammarModelEnabled = useImeStore((s) => s.setGrammarModelEnabled);

  useEffect(() => {
    const release = retainImeEventSubscription();
    void refresh();
    return release;
  }, [refresh]);

  const supported = status ? status.supported && status.phase !== "unsupported" : true;
  const settings = status?.settings ?? DEFAULT_IME_SETTINGS;
  const enabled = Boolean(status?.enabled);
  const busy = busyAction !== null || isImeBusyPhase(status?.phase);
  const badge = statusBadge(status);
  const progressText = phaseProgressMessage(status);
  const downloadPercent = status?.phase === "downloading" && status.downloadProgress && status.downloadProgress.totalBytes > 0
    ? Math.min(100, Math.round((status.downloadProgress.downloadedBytes / status.downloadProgress.totalBytes) * 100))
    : null;
  const errorText = actionError || formatImeError(status?.lastError, enabled ? "disable" : "enable");

  const masterMessage = progressText ? (
    <div className="space-y-1.5" role="status" aria-live="polite">
      <span>{progressText}</span>
      {status?.phase === "downloading" && (
        <div className="h-1.5 w-full max-w-[320px] overflow-hidden rounded-full bg-[var(--color-surface-strong)]">
          <div
            className="h-full rounded-full bg-[var(--color-accent)] transition-[width] duration-150"
            style={{ width: `${downloadPercent ?? 12}%` }}
          />
        </div>
      )}
    </div>
  ) : errorText ? (
    <span role="alert" className="text-[var(--color-err)]">
      {errorText}
    </span>
  ) : enabled && status?.phase === "ready" ? (
    <span role="status">
      已就绪，可在系统语言栏切换为「说吧输入法」
      {status.activeSessions > 0 ? ` · 已接入 ${status.activeSessions} 个输入会话` : ""}
    </span>
  ) : undefined;

  const handleToggle = async (next: boolean) => {
    if (next) {
      const ok = await enable();
      if (ok) notify("已启用说吧输入法，可在系统语言栏切换使用");
    } else {
      const ok = await disable(true);
      if (ok) notify("已关闭并从系统语言栏移除说吧输入法");
    }
  };

  const handleSchemeChange = (key: string) => {
    const option = PINYIN_SCHEMES.find((item) => item.value === key) ?? PINYIN_SCHEMES[0];
    void updateSettings({
      schemaId: option.schemaId,
      shuangpinScheme: option.shuangpinScheme,
    });
  };

  const handleSettingChange = (patch: Partial<ImeSettings>) => {
    void updateSettings(patch);
  };

  const handleGrammarModelToggle = async (next: boolean) => {
    const ok = await setGrammarModelEnabled(next);
    if (ok) {
      notify(next ? "已启用离线语法语言模型，长句与上下文首选已生效" : "已关闭离线语法语言模型");
    }
  };

  const showDetails = supported && enabled;
  const schemeKey = resolveSchemeKey(settings);

  return (
    <div className="flex flex-col gap-6">
      <Group
        title="说吧输入法（可选 · Beta）"
        right={
          <Pill
            className={cn(
              "px-2 py-0.5 text-[11px]",
              badge.tone === "ok" && "border-transparent bg-[color-mix(in_srgb,var(--color-ok)_14%,transparent)] text-[var(--color-ok)]",
              badge.tone === "warn" && "border-transparent bg-[color-mix(in_srgb,var(--color-warn)_16%,transparent)] text-[var(--color-warn)]",
              badge.tone === "err" && "border-transparent bg-[color-mix(in_srgb,var(--color-err)_14%,transparent)] text-[var(--color-err)]",
            )}
          >
            {badge.text}
          </Pill>
        }
      >
        {!supported ? (
          <Row
            label="启用说吧输入法"
            disabled
            message="当前平台暂未开放系统级内置输入法，语音听写与屏幕感知功能不受影响。"
          >
            <Switch checked={false} disabled label="启用说吧输入法" onChange={() => undefined} />
          </Row>
        ) : (
          <Row
            label="启用说吧输入法"
            hint="默认关闭的可选功能。开启后将下载拼音词库并请求一次 Windows 管理员授权，无需重启即可在语言栏切换；关闭后自动移除语言栏条目。"
            message={masterMessage}
          >
            {status?.phase === "unregistered" && (
              <Button size="sm" variant="text" disabled={busy} onClick={() => void handleToggle(true)}>
                重新注册
              </Button>
            )}
            <Switch
              checked={enabled}
              disabled={busy || !status}
              label="启用说吧输入法"
              onChange={(value) => void handleToggle(value)}
            />
          </Row>
        )}
      </Group>

      <Reveal open={showDetails}>
        <div className="flex flex-col gap-6">
          <Group title="输入方案">
            <Row
              label="拼音方案"
              controlId="ime-pinyin-scheme"
              hint="支持全拼与主流双拼布局，切换后实时生效。"
            >
              <Select
                id="ime-pinyin-scheme"
                aria-label="拼音方案"
                className={ROW_CONTROL_W}
                disabled={busy}
                value={schemeKey}
                onChange={(event) => handleSchemeChange(event.target.value)}
              >
                {PINYIN_SCHEMES.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </Select>
            </Row>

            <Row
              label="模糊音"
              hint="开启后对常见平翘舌（zh/z、ch/c、sh/s）与前后鼻音（ang/an、eng/en、ing/in）进行容错匹配。"
            >
              <Switch
                checked={settings.fuzzyPinyin}
                disabled={busy}
                label="模糊音"
                onChange={(fuzzyPinyin) => handleSettingChange({ fuzzyPinyin })}
              />
            </Row>

            <Row
              label="Shift 切换中英文"
              hint="轻按 Shift 键在中文与英文直通模式间快速切换。"
            >
              <Switch
                checked={settings.shiftToggleEn}
                disabled={busy}
                label="Shift 切换中英文"
                onChange={(shiftToggleEn) => handleSettingChange({ shiftToggleEn })}
              />
            </Row>

            <Row
              label="每页候选词数量"
              controlId="ime-page-size"
              hint="单页候选条展示的词条个数（3 至 9 个）。"
            >
              <Select
                id="ime-page-size"
                aria-label="每页候选词数量"
                className={ROW_CONTROL_W}
                disabled={busy}
                value={String(settings.pageSize)}
                onChange={(event) => {
                  const parsed = Number.parseInt(event.target.value, 10);
                  if (Number.isFinite(parsed)) handleSettingChange({ pageSize: parsed });
                }}
              >
                {PAGE_SIZE_OPTIONS.map((count) => (
                  <option key={count} value={String(count)}>
                    {count} 个
                  </option>
                ))}
              </Select>
            </Row>
          </Group>

          <Group title="屏幕与 AI 增强">
            <Row
              label="离线语法语言模型（万象 · 364 MB）"
              hint="在拼音引擎内同步运行（1~2ms，绝不跳动），显著提升长句整句与上下文同音词的首选准确率；首次开启将按需下载并校验离线模型。"
            >
              <Switch
                checked={settings.grammarModelEnabled}
                disabled={busy}
                label="离线语法语言模型"
                onChange={(value) => void handleGrammarModelToggle(value)}
              />
            </Row>

            <Row
              label="屏幕动态热词"
              hint="窗口切换时提取当前屏幕中的专有名词、人名与代码标识符，零延迟展示在候选栏第 2~3 位；切到说吧输入法时语音听写同步走原生流式上屏，不覆写剪贴板；密码框与隐私黑名单应用内自动静默。"
            >
              <Switch
                checked={settings.screenHotwordsEnabled}
                disabled={busy}
                label="屏幕动态热词"
                onChange={(screenHotwordsEnabled) => handleSettingChange({ screenHotwordsEnabled })}
              />
            </Row>

            <Row
              label="候选语义重排"
              hint="输入长拼音短暂停顿时，利用已驻留的本地 GPU 模型结合光标前上文与屏幕内容微调同音候选排序；超时自动跳过，绝不阻塞按键。"
              message="自动重排仅在本地 GPU 模型已驻留时自动生效，不会在后台偷占显存。"
            >
              <Switch
                checked={settings.aiRerankEnabled}
                disabled={busy}
                label="候选语义重排"
                onChange={(aiRerankEnabled) => handleSettingChange({ aiRerankEnabled })}
              />
            </Row>

            <Row
              label="错拼整句纠错（Ctrl + Enter）"
              hint="处于拼音组合状态时按 Ctrl + Enter，针对漏字母、错序或同音专词生成整句纠错建议；非输入拼音时不拦截软件原有快捷键。"
            >
              <Switch
                checked={settings.aiCorrectionEnabled}
                disabled={busy}
                label="错拼整句纠错（Ctrl + Enter）"
                onChange={(aiCorrectionEnabled) => handleSettingChange({ aiCorrectionEnabled })}
              />
            </Row>
          </Group>

          <Group title="状态与维护">
            <Row
              label="重新部署与修复注册"
              hint="重新校验系统输入法注册与词库文件；系统更新或词库异常时可使用。"
              message="Beta 阶段提示：部分强内核反作弊游戏可能拦截第三方未签名输入法模块，游玩时切换回系统默认输入法即可；若说吧主程序退出，输入法会自动静默直通英文。"
            >
              <Button
                size="sm"
                variant="text"
                disabled={busy}
                onClick={() => void handleToggle(true)}
              >
                <RefreshCw className="h-3.5 w-3.5" strokeWidth={1.75} aria-hidden />
                <span>重新部署</span>
              </Button>
            </Row>
          </Group>
        </div>
      </Reveal>
    </div>
  );
}
