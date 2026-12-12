const capabilitySources = Object.freeze({
  asr: 'bailian-speech-recognition',
  realtimeAsr: 'bailian-speech-recognition-realtime',
  bailianTts: 'bailian-speech-synthesis',
  translation: 'bailian-translation',
  volcengineAsr: 'volcengine-speech-recognition',
  volcengineRealtimeAsr: 'volcengine-speech-recognition-realtime',
  volcengineTts: 'volcengine-speech-synthesis',
  volcengineTranslation: 'volcengine-translation',
  siliconflowAsr: 'siliconflow-speech-recognition',
  groqAsr: 'groq-speech-recognition',
  deepseekAsr: 'deepseek-speech-recognition',
  deepseekTts: 'deepseek-speech-synthesis',
  mimoAsr: 'mimo-speech-recognition',
  bigmodelAsr: 'bigmodel-speech-recognition',
  minimaxAsr: 'minimax-speech-recognition',
  googleAiStudioAsr: 'google-ai-studio-speech-recognition',
  googleAiStudioRealtimeAsr: 'google-ai-studio-speech-recognition-realtime',
})
const allowedCapabilitySources = new Set(Object.values(capabilitySources))

const resolveCapabilitySource = source => {
  const resolved = capabilitySources[source] ?? source
  if (!allowedCapabilitySources.has(resolved)) {
    throw new Error(`未知内置 SDK capability source：${source}`)
  }
  return resolved
}

const BASE64_CHARS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'
const SDK_ERROR_MARKER = '[sdk_error]'

// 保留 SDK AiRuntimeError 已脱敏的 code 与 details.providerCode，避免 QuickJS 仅序列化 message+stack 时丢失服务端错误码。
function rethrowSdkError(error) {
  if (error && typeof error === 'object') {
    const code = typeof error.code === 'string' ? error.code.trim() : ''
    if (code) {
      const message = typeof error.message === 'string' ? error.message : ''
      const details = error.details && typeof error.details === 'object' ? error.details : {}
      const rawProviderCode = details.providerCode
      const providerCode = typeof rawProviderCode === 'string'
        ? rawProviderCode.trim()
        : (typeof rawProviderCode === 'number' && Number.isFinite(rawProviderCode)
            ? String(rawProviderCode)
            : '')
      const payload = {
        code,
        message,
        ...(providerCode ? { providerCode } : {}),
        ...(typeof details.modelId === 'string' && details.modelId.trim()
          ? { modelId: details.modelId.trim() }
          : {}),
      }
      throw new Error(`${SDK_ERROR_MARKER}${JSON.stringify(payload)}`)
    }
  }
  throw error
}

// 纯 JS 分块编码，避免经宿主桥接走 Array.from + JSON.stringify 导致 64 MiB QuickJS 堆 OOM。
function encodeBytesToBase64(bytes) {
  const len = bytes.length
  if (len === 0) return ''
  const chunks = []
  const chunkSize = 24576
  for (let offset = 0; offset < len; offset += chunkSize) {
    const end = Math.min(offset + chunkSize, len)
    let out = ''
    let i = offset
    for (; i + 2 < end; i += 3) {
      const n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2]
      out += BASE64_CHARS[(n >> 18) & 63]
        + BASE64_CHARS[(n >> 12) & 63]
        + BASE64_CHARS[(n >> 6) & 63]
        + BASE64_CHARS[n & 63]
    }
    if (i < end) {
      const b0 = bytes[i]
      const hasB1 = i + 1 < end
      const b1 = hasB1 ? bytes[i + 1] : 0
      const n = (b0 << 16) | (b1 << 8)
      out += BASE64_CHARS[(n >> 18) & 63]
        + BASE64_CHARS[(n >> 12) & 63]
        + (hasB1 ? BASE64_CHARS[(n >> 6) & 63] : '=')
        + '='
    }
    chunks.push(out)
  }
  return chunks.join('')
}

export default host => {
  let realtimeRuntime
  let realtimeSession

  const disposeRealtime = async () => {
    if (realtimeSession) {
      await realtimeSession.close()
      realtimeSession = undefined
    }
    if (realtimeRuntime) {
      await realtimeRuntime.dispose()
      realtimeRuntime = undefined
    }
  }

  return {
    async invoke(request) {
      const operation = request.operation
      if (operation === 'capability.execute') {
        const sdk = globalThis.__sayitCreateSdkRuntime({
          sources: [resolveCapabilitySource(request.source)],
          capabilityOptions: request.capabilityOptions,
        })
        try {
          const execOptions = {
            requestId: request.requestId,
            timeoutMs: request.timeoutMs,
          }
          if (request.emitEvents !== false) {
            execOptions.onEvent = event => {
              // 语音合成事件携带原始音频字节（Uint8Array），宿主不消费分块事件，避免展开为巨大 JSON 数组。
              if (
                event
                && typeof event === 'object'
                && (event.audio instanceof Uint8Array || event.output?.audio instanceof Uint8Array)
              ) {
                return
              }
              host.emit({ type: 'sdk.capability', event })
            }
          }
          const result = await sdk.capabilities.execute(request.moduleId, request.input, execOptions)
          // 语音合成的 audio 是原始 Uint8Array；直接 JSON 序列化会展开为数字数组，这里编码成 base64 回传宿主。
          if (result && typeof result === 'object' && result.audio instanceof Uint8Array) {
            const { audio, ...rest } = result
            return { ...rest, audioBase64: encodeBytesToBase64(audio) }
          }
          return result
        } catch (error) {
          rethrowSdkError(error)
        } finally {
          await sdk.dispose()
          globalThis.__sayitDisposeRuntimeContext()
        }
      }
      if (operation === 'llm.run') {
        const sdk = globalThis.__sayitCreateSdkRuntime({ sources: ['llm'] })
        try {
          const options = {
            timeoutMs: request.timeoutMs,
            fallbackCapabilities: request.fallbackCapabilities,
          }
          if (request.emitEvents) {
            options.onEvent = event => host.emit({ type: 'sdk.llm', event })
          }
          return await sdk.llm.run(request.input, request.requestId, options)
        } finally {
          await sdk.dispose()
          globalThis.__sayitDisposeRuntimeContext()
        }
      }
      if (operation === 'llm.discover') {
        const sdk = globalThis.__sayitCreateSdkRuntime({ sources: ['llm'] })
        try {
          return await sdk.llm.discover({
            providerId: request.providerId,
            baseUrl: request.baseUrl,
            timeoutMs: request.timeoutMs,
          })
        } finally {
          await sdk.dispose()
          globalThis.__sayitDisposeRuntimeContext()
        }
      }
      throw new Error(`未知内置 SDK 操作：${operation}`)
    },

    async realtimeStart(request) {
      await disposeRealtime()
      realtimeRuntime = globalThis.__sayitCreateSdkRuntime({
        sources: [resolveCapabilitySource(request.source ?? 'realtimeAsr')],
      })
      // 注意：SDK 里 openSession 的 timeoutMs 是"从 open() 起整段会话的强制超时"，
      // 内部直接 setTimeout(abort, timeoutMs)，不会随后续 send/finish 活动续期。
      // 调用方仍会传 request.timeoutMs（那是单次请求预算，默认 45 秒），这里
      // 不转发——否则超过该时长的实时听写/实时字幕会被硬切断。等待 open() 握手
      // 完成的时长由 Rust 侧 realtime_start 传给 runtime.call 的超时参数负责；
      // 会话生命周期交给 finish()/close() 自然驱动结束。
      // 插件路径的同一决策见 plugin_runtime.rs 的 __sayitPluginCapabilityOpen。
      try {
        realtimeSession = await realtimeRuntime.capabilities.openSession(
          request.moduleId,
          request.input,
          {
            requestId: request.requestId,
            onEvent: event => host.emit({ type: 'sdk.capability', event }),
          },
        )
        return null
      } catch (error) {
        rethrowSdkError(error)
      }
    },

    async realtimeAudio(audio) {
      if (!realtimeSession) throw new Error('内置 SDK 实时识别尚未开始')
      try {
        await realtimeSession.send({ bytes: audio })
      } catch (error) {
        rethrowSdkError(error)
      }
    },

    async realtimeFinish() {
      if (!realtimeSession) throw new Error('内置 SDK 实时识别尚未开始')
      try {
        return await realtimeSession.finish()
      } catch (error) {
        rethrowSdkError(error)
      } finally {
        await disposeRealtime()
        globalThis.__sayitDisposeRuntimeContext()
      }
    },

    async realtimeStop() {
      await disposeRealtime()
      globalThis.__sayitDisposeRuntimeContext()
      return null
    },
  }
}
