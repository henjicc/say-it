import {
  bailianNonRealtimeAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/bailian'
import {
  bailianRealtimeAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/bailian/realtime'
import {
  volcengineBigAsrFileTurbo,
  volcengineFileAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/volcengine'
import {
  volcengineRealtimeAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/volcengine/realtime'
import {
  siliconFlowAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/siliconflow'
import {
  groqAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/groq'
import {
  deepSeekAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/deepseek'
import {
  mimoAsrPresets,
  mimoV25Asr,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/mimo'
import {
  bigModelAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/bigmodel'
import {
  miniMaxAsr10,
  miniMaxAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/minimax'
import {
  GOOGLE_TRANSCRIBE_MAX_FILE_BYTES,
  googleAiStudioAsrPresetList,
  googleGemini35Transcribe,
  googleGeminiTranscribe1,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/google-ai-studio'
import {
  googleAiStudioRealtimeAsrPresets,
} from '@henjicc/ai-sdk/capabilities/speech-recognition/google-ai-studio/realtime'
import {
  BAILIAN_QWEN_MT_PRESETS,
} from '@henjicc/ai-sdk/capabilities/translation/bailian'
import {
  VOLCENGINE_MT_LANGUAGES,
  VOLCENGINE_MT_PRESET,
} from '@henjicc/ai-sdk/capabilities/translation/volcengine'
import { findModelIcon, findProviderIcon, renderBrandIconSvg } from '@henjicc/ai-sdk/icons'
import {
  DEEPSEEK_OFFICIAL_FLASH_ALIASES,
  LLM_MODEL_CATALOG_ENTRIES,
  LLM_PROVIDER_PRESETS,
  normalizeCatalogModelId,
} from '@henjicc/ai-sdk/llm'
import { estimateAudioDurationCost } from '@henjicc/ai-sdk/pricing'
import { readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'

const outDir = process.env.OUT_DIR
if (!outDir) {
  throw new Error('缺少 OUT_DIR')
}

const symbol = (currency) => (currency === 'USD' ? '$' : '¥')
const amount = (value) => String(Number(value >= 1 ? value.toFixed(2) : value.toPrecision(2)))

function formatTokenPrice(pricing) {
  if (!pricing || typeof pricing.inputPerMillionTokens !== 'number' || typeof pricing.outputPerMillionTokens !== 'number') {
    return null
  }
  const unit = symbol(pricing.currency)
  const from = Array.isArray(pricing.tiers) && pricing.tiers.length > 0 ? ' 起' : ''
  return `${unit}${amount(pricing.inputPerMillionTokens)} / ${unit}${amount(pricing.outputPerMillionTokens)}${from}`
}

function formatAudioPrice(pricing) {
  if (!pricing) return null
  const hour = estimateAudioDurationCost(pricing, 3_600_000)
  if (!hour) return null
  if (hour.amount === 0) return '免费'
  const approx = pricing.billing === 'tokens' ? '约 ' : ''
  return `${approx}${symbol(hour.currency)}${amount(hour.amount)}/时`
}

// 1. 品牌图标（覆盖所有内置 ASR + 可添加云端 LLM + ACP 对应品牌）
const asrModels = JSON.parse(readFileSync('../shared/asr-models.json', 'utf8'))
const icons = {}
const addIcon = (id, sdkKey, useModelIcon = false) => {
  if (icons[id]) return
  const asset = useModelIcon
    ? (findModelIcon(sdkKey) || findProviderIcon(sdkKey))
    : (findProviderIcon(sdkKey) || findModelIcon(sdkKey))
  if (asset) {
    icons[id] = ['light', 'dark'].map((theme) => {
      const ink = theme === 'dark' ? '#f4f4f5' : '#18181b'
      return renderBrandIconSvg(asset, {
        theme,
        variant: 'color',
        idPrefix: `brand-${id.replace(/[^a-z0-9]/gi, '-')}`,
      }).replaceAll('currentColor', ink)
    })
  }
}

for (const { providerId: id, sdkCapabilitySource } of asrModels) {
  if (!sdkCapabilitySource) continue
  if (id === 'llm-gemini') {
    addIcon(id, 'gemini', true)
  } else {
    addIcon(id, id.replace(/^llm-/, ''))
  }
}

for (const [id, sdkKey, useModelIcon] of [
  ['bailian', 'bailian', false],
  ['volcengine', 'volcengine', false],
  ['siliconflow', 'siliconflow', false],
  ['llm-groq', 'groq', false],
  ['groq', 'groq', false],
  ['llm-deepseek', 'deepseek', false],
  ['deepseek', 'deepseek', false],
  ['llm-mimo', 'mimo', false],
  ['mimo', 'mimo', false],
  ['llm-bigmodel', 'bigmodel', false],
  ['bigmodel', 'bigmodel', false],
  ['llm-minimax', 'minimax', false],
  ['minimax', 'minimax', false],
  ['llm-gemini', 'gemini', true],
  ['gemini', 'gemini', true],
  ['llm-openai', 'openai', true],
  ['openai', 'openai', true],
  ['acp:codex', 'openai', true],
  ['llm-anthropic', 'anthropic', false],
  ['anthropic', 'anthropic', false],
  ['llm-kimi', 'kimi', false],
  ['kimi', 'kimi', false],
  ['llm-ppio', 'ppio', false],
  ['ppio', 'ppio', false],
  ['acp:claude', 'anthropic', false],
]) {
  addIcon(id, sdkKey, useModelIcon)
}

writeFileSync(path.join(outDir, 'providers.json'), JSON.stringify(icons))
writeFileSync(path.join(outDir, 'volcengine-languages.json'), JSON.stringify(VOLCENGINE_MT_LANGUAGES))

// 2. 官方参考定价（来自 @henjicc/ai-sdk 唯一事实源）
const capPricing = {}
const registerPreset = (preset) => {
  if (!preset) return
  const pricing = preset.descriptor?.pricing || preset.pricing
  if (!pricing) return
  const id = preset.descriptor?.id || preset.moduleId || preset.capabilityId || preset.id
  if (id) capPricing[id] = pricing
}

for (const list of [
  Object.values(bailianNonRealtimeAsrPresets || {}),
  Object.values(bailianRealtimeAsrPresets || {}),
  Object.values(volcengineFileAsrPresets || {}),
  Object.values(volcengineRealtimeAsrPresets || {}),
  Object.values(siliconFlowAsrPresets || {}),
  Object.values(groqAsrPresets || {}),
  Object.values(deepSeekAsrPresets || {}),
  Object.values(mimoAsrPresets || {}),
  Object.values(bigModelAsrPresets || {}),
  Object.values(miniMaxAsrPresets || {}),
  googleAiStudioAsrPresetList || [],
  Object.values(googleAiStudioRealtimeAsrPresets || {}),
  Object.values(BAILIAN_QWEN_MT_PRESETS || {}),
  [VOLCENGINE_MT_PRESET],
]) {
  for (const preset of list) registerPreset(preset)
}

const asrPrices = {}
const translationPrices = {}
for (const model of asrModels) {
  const pricing = model.capabilityId ? capPricing[model.capabilityId] : null
  if (!pricing) continue
  if (model.category === 'translation') {
    const text = formatTokenPrice(pricing)
    if (text) translationPrices[model.id] = text
  } else {
    const text = formatAudioPrice(pricing)
    if (text) asrPrices[model.id] = text
  }
}

for (const preset of Object.values(BAILIAN_QWEN_MT_PRESETS || {})) {
  const text = formatTokenPrice(preset.pricing)
  const modelId = preset.modelId || preset.model
  if (text && modelId) translationPrices[modelId] = text
}
if (VOLCENGINE_MT_PRESET?.pricing) {
  const text = formatTokenPrice(VOLCENGINE_MT_PRESET.pricing)
  if (text) {
    translationPrices['volcengine-mt'] = text
    const modelId = VOLCENGINE_MT_PRESET.modelId || VOLCENGINE_MT_PRESET.model
    if (modelId) translationPrices[modelId] = text
  }
}

const llmPrices = {}
for (const preset of LLM_PROVIDER_PRESETS) {
  if (!preset.modelPricing) continue
  const adapter = preset.providerId === 'google-ai-studio' ? 'gemini' : preset.providerId
  const map = {}
  for (const [modelId, pricing] of Object.entries(preset.modelPricing)) {
    const text = formatTokenPrice(pricing)
    if (text) map[modelId] = text
  }
  if (Object.keys(map).length > 0) {
    llmPrices[adapter] = map
  }
}

writeFileSync(
  path.join(outDir, 'pricing.json'),
  JSON.stringify({ asr: asrPrices, translation: translationPrices, llm: llmPrices })
)

// 3. 文件转写模型专属体积与格式限制（与 @henjicc/ai-sdk 实际校验保持一致）
// 出处：
// - volcengine: speech-recognition/volcengine/presets.js (maxInlineBytes = 100_000_000, audioFormats)
// - bailian 短音频: speech-recognition/bailian/presets.js (preset.maxInlineBytes, 如 qwen3-asr-flash / qwen-audio-3.1-asr-flash 为 7_500_000)
// - mimo: speech-recognition/mimo/module.js (DEFAULT_MAX_FILE_BYTES = 7_499_000, wav/mp3)
// - google: speech-recognition/google-ai-studio/index.js (GOOGLE_TRANSCRIBE_MAX_FILE_BYTES = 2_000_000_000)
// - minimax: speech-recognition/minimax/module.js (DEFAULT_MAX_FILE_BYTES = 52_428_800)
// - deepseek: speech-recognition/deepseek/module.js (MAX_FILE_BYTES = 8 * 1024 * 1024, wav/ogg/opus)
// - bigmodel: speech-recognition/bigmodel/module.js (DEFAULT_MAX_FILE_BYTES = 25_000_000, wav/mp3)
// - groq: speech-recognition/groq/module.js (DEFAULT_MAX_FILE_BYTES = 25_000_000)
// - siliconflow: speech-recognition/siliconflow/module.js (DEFAULT_MAX_FILE_BYTES = 50_000_000)
const limitsByCapability = {
  [volcengineBigAsrFileTurbo.id]: {
    maxBytes: volcengineBigAsrFileTurbo.maxInlineBytes,
    extensions: [...volcengineBigAsrFileTurbo.audioFormats, 'opus'],
  },
  [mimoV25Asr.id]: {
    maxBytes: 7_499_000,
    extensions: ['wav', 'mp3'],
  },
  [googleGemini35Transcribe.id]: {
    maxBytes: GOOGLE_TRANSCRIBE_MAX_FILE_BYTES,
    extensions: ['mp3', 'wav', 'flac', 'ogg', 'mp4', 'webm'],
  },
  [googleGeminiTranscribe1.id]: {
    maxBytes: GOOGLE_TRANSCRIBE_MAX_FILE_BYTES,
    extensions: ['mp3', 'wav', 'flac', 'ogg', 'mp4', 'webm'],
  },
  [miniMaxAsr10.id]: {
    maxBytes: 52_428_800,
    extensions: ['wav', 'aiff', 'flac', 'mp4', 'm4a', 'mp3', 'aac', 'opus', 'ogg'],
  },
}
for (const preset of Object.values(bailianNonRealtimeAsrPresets || {})) {
  if (preset?.id && typeof preset.maxInlineBytes === 'number' && preset.maxInlineBytes > 0) {
    limitsByCapability[preset.id] = {
      maxBytes: preset.maxInlineBytes,
      extensions: [],
    }
  }
}
for (const preset of Object.values(deepSeekAsrPresets || {})) {
  if (preset?.id) {
    limitsByCapability[preset.id] = {
      maxBytes: 8 * 1024 * 1024,
      extensions: ['wav', 'ogg', 'opus'],
    }
  }
}
for (const preset of Object.values(bigModelAsrPresets || {})) {
  if (preset?.id) {
    limitsByCapability[preset.id] = {
      maxBytes: 25_000_000,
      extensions: ['wav', 'mp3'],
    }
  }
}
for (const preset of Object.values(groqAsrPresets || {})) {
  if (preset?.id) {
    limitsByCapability[preset.id] = {
      maxBytes: 25_000_000,
      extensions: [],
    }
  }
}
for (const preset of Object.values(siliconFlowAsrPresets || {})) {
  if (preset?.id) {
    limitsByCapability[preset.id] = {
      maxBytes: 50_000_000,
      extensions: [],
    }
  }
}
const fileLimitsByModel = {}
for (const model of asrModels) {
  const lim = model.capabilityId ? limitsByCapability[model.capabilityId] : null
  if (lim) fileLimitsByModel[model.id] = lim
}
writeFileSync(
  path.join(outDir, 'file-recognition-limits.json'),
  JSON.stringify(fileLimitsByModel)
)

// 4. 大模型上下文窗口与最大输出 Token 上限（来自 @henjicc/ai-sdk/llm 目录单一事实源）
const llmLimits = {}
const registerLlmLimit = (rawId, contextWindow, maxOutputTokens) => {
  if (!rawId) return
  if (typeof contextWindow !== 'number' && typeof maxOutputTokens !== 'number') return
  const key = normalizeCatalogModelId(rawId)
  if (!key) return
  llmLimits[key] = {
    contextWindow: typeof contextWindow === 'number' ? contextWindow : null,
    maxOutputTokens: typeof maxOutputTokens === 'number' ? maxOutputTokens : null,
  }
}
for (const entry of [...LLM_MODEL_CATALOG_ENTRIES, ...DEEPSEEK_OFFICIAL_FLASH_ALIASES]) {
  registerLlmLimit(entry.id, entry.contextWindow, entry.maxOutputTokens)
  for (const alias of entry.aliases || []) {
    registerLlmLimit(alias, entry.contextWindow, entry.maxOutputTokens)
  }
  if (entry.snapshots) {
    for (const [snapId, snap] of Object.entries(entry.snapshots)) {
      registerLlmLimit(
        snapId,
        snap.contextWindow ?? entry.contextWindow,
        snap.maxOutputTokens ?? entry.maxOutputTokens,
      )
    }
  }
}
writeFileSync(path.join(outDir, 'llm-limits.json'), JSON.stringify(llmLimits))
