import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Group, Reveal, Row, ROW_CONTROL_W } from "@/components/ui/Group";
import { NumberInput, Select } from "@/components/ui/Input";
import { Switch } from "@/components/ui/Switch";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { InspectorBody } from "@/components/layout/MasterDetail";
import { FeatureDemo } from "@/components/FeatureDemo";
import { SmartLlmRow } from "@/views/smart-text/ModelRows";
import { useActiveAppContextToggle } from "@/features/models/OnlineScreenNoticeModal";
import { SceneAppsModal } from "@/views/smart-text/SceneAppsModal";
import { SmartTemplateManager } from "@/views/smart-text/SmartTemplateManager";
import {
  DEFAULT_SMART_PROCESSING_MIN_CHARS,
  MAX_SMART_PROCESSING_MIN_CHARS,
  POLISH_SCENE_GROUPS,
  useDictPrefs,
  type PolishLevel,
} from "@/store/useDictPrefs";
import { useUiStore } from "@/store/useUiStore";

const POLISH_LEVEL_OPTIONS: TabItem<PolishLevel>[] = [
  { key: "light", label: "轻" },
  { key: "medium", label: "中" },
  { key: "high", label: "高" },
];

export function SmartTextPanel() {
  const prefs = useDictPrefs((state) => state.prefs);
  const patch = useDictPrefs((state) => state.patch);
  const setDictationNode = useUiStore((state) => state.setDictationNode);
  const templates = prefs.smartTemplates;
  const active = templates.find((template) => template.id === prefs.smartTemplateId) ?? templates[0];
  const [managerOpen, setManagerOpen] = useState(false);
  const [sceneAppsOpen, setSceneAppsOpen] = useState(false);
  const contextToggle = useActiveAppContextToggle("软件上下文");

  return (
    <InspectorBody>
      <Group>
        <FeatureDemo kind="polish" />
        <SmartLlmRow />
        <Row
          label="软件上下文"
          controlId="smart-text-app-context"
          hint="读取当前软件里的文字一起交给模型，专有名词和指代更准确。文字在本机读取；使用云端模型时会一并发送。"
        >
          <Switch
            id="smart-text-app-context"
            checked={prefs.activeAppContextEnabled}
            onChange={contextToggle.toggle}
          />
        </Row>
        <Reveal open={prefs.activeAppContextEnabled}>
          <Row
            label="屏幕内容脱敏"
            controlId="smart-text-app-context-redact"
            hint="屏幕文字送出前自动遮蔽常见 API 密钥、手机号、证件号与银行卡号；不需要时可关闭。"
          >
            <Switch
              id="smart-text-app-context-redact"
              checked={prefs.activeAppContextRedactionEnabled}
              onChange={(checked) => void patch({ activeAppContextRedactionEnabled: checked })}
            />
          </Row>
        </Reveal>
        <Row label="处理时机">
          <Select
            className={ROW_CONTROL_W}
            aria-label="处理时机"
            value={prefs.smartProcessingMinChars === 0 ? "always" : "minimum"}
            onChange={(event) => void patch({
              smartProcessingMinChars: event.target.value === "always"
                ? 0
                : prefs.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS,
            })}
          >
            <option value="always">每次语音输入</option>
            <option value="minimum">达到指定长度</option>
          </Select>
        </Row>
        <Reveal open={prefs.smartProcessingMinChars > 0}>
          <Row
            label="最少文本长度"
            hint={`少于 ${prefs.smartProcessingMinChars} 个字符时跳过智能处理，仍会执行本地处理。`}
          >
            <NumberInput
              className="w-32"
              aria-label="最少文本长度"
              min={1}
              max={MAX_SMART_PROCESSING_MIN_CHARS}
              step={10}
              value={prefs.smartProcessingMinChars || DEFAULT_SMART_PROCESSING_MIN_CHARS}
              onValueChange={(value) => void patch({ smartProcessingMinChars: value })}
            />
          </Row>
        </Reveal>
        <Row label="润色模板" controlId="smart-text-template">
          <Select
            id="smart-text-template"
            className="w-40"
            value={active?.id ?? ""}
            onChange={(event) => void patch({ smartTemplateId: event.target.value })}
          >
            {templates.map((template) => (
              <option key={template.id} value={template.id}>{template.name}</option>
            ))}
          </Select>
          <Button size="sm" onClick={() => setManagerOpen(true)}>
            管理模板
          </Button>
        </Row>
        <Row
          label="热词与全局上下文"
          hint="管理人名、专业术语和个人背景模板，提升语音识别与智能处理准确率。"
        >
          <Button
            size="sm"
            variant="text"
            onClick={() => useUiStore.setState({ view: "lexicon", lexiconSection: "hotwords" })}
          >
            前往词库
          </Button>
        </Row>
        <Row
          label="本地规则"
          controlId="smart-text-local-rules"
          hint="在智能处理之后执行自定义替换与正则规则，两者可同时开启作确定性兜底。"
        >
          <Button size="sm" variant="text" onClick={() => setDictationNode("rules")}>
            管理规则
          </Button>
          <Switch
            id="smart-text-local-rules"
            checked={prefs.localRulesEnabled}
            onChange={(checked) => void patch({ localRulesEnabled: checked })}
            label="启用本地规则"
          />
        </Row>
      </Group>

      <Group
        title="整理程度"
        description="按前台软件自动匹配场景。轻：保留原话，只加标点和去语气词。中：去掉口头禅和改口。高：重组语序，多件事分点。"
        right={
          <Button variant="text" size="sm" onClick={() => setSceneAppsOpen(true)}>
            编辑软件名单
          </Button>
        }
      >
        {POLISH_SCENE_GROUPS.map((group) => (
          <Row key={group.key} label={group.label}>
            <Tabs<PolishLevel>
              variant="view"
              ariaLabel={`${group.label}的整理程度`}
              tabs={POLISH_LEVEL_OPTIONS}
              active={prefs.smartPolishLevels[group.scenes[0]]}
              onChange={(level) => void patch({
                smartPolishLevels: {
                  ...prefs.smartPolishLevels,
                  ...Object.fromEntries(group.scenes.map((scene) => [scene, level])),
                },
              })}
            />
          </Row>
        ))}
      </Group>

      <SceneAppsModal
        open={sceneAppsOpen}
        onClose={() => setSceneAppsOpen(false)}
      />

      <SmartTemplateManager
        open={managerOpen}
        onClose={() => setManagerOpen(false)}
      />
      {contextToggle.modal}
    </InspectorBody>
  );
}
