type JsonRecord = Record<string, unknown>

function isRecord(value: unknown): value is JsonRecord {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function isInlineImagePart(part: JsonRecord): boolean {
  if (part.type !== 'image_url') return false
  if (!Object.keys(part).every(key => key === 'type' || key === 'imageUrl')) return false
  if (!isRecord(part.imageUrl)) return false
  if (!Object.keys(part.imageUrl).every(key => key === 'url' || key === 'detail')) return false
  if (typeof part.imageUrl.url !== 'string' || !part.imageUrl.url.startsWith('data:image/')) {
    return false
  }
  if (
    part.imageUrl.detail !== undefined
    && part.imageUrl.detail !== 'auto'
    && part.imageUrl.detail !== 'low'
    && part.imageUrl.detail !== 'high'
  ) {
    return false
  }
  return true
}

function isAllowedContent(value: unknown): boolean {
  if (value === undefined || value === null || typeof value === 'string') return true
  if (!Array.isArray(value)) return false
  return value.every(part => {
    if (!isRecord(part)) return false
    if (
      part.type === 'text'
      && typeof part.text === 'string'
      && Object.keys(part).every(key => key === 'type' || key === 'text')
    ) {
      return true
    }
    return isInlineImagePart(part)
  })
}

function invalidInlineRequest(message: string): Error {
  return Object.assign(new Error(message), {
    code: 'SAYIT_INLINE_ONLY',
    statusCode: 400,
  })
}

/**
 * Say-It 的内置大模型请求只接受文本与内联 data:image/ 截图（看屏视觉）。SDK 的轻量 LLM 入口会
 * 静态带入全部 generation 媒体上传策略；在构建期把那层替换为这个边界，既不复制 SDK 的请求实现，
 * 也不让远端媒体上传、外链拉取和 generation credential 进入 bundle。
 */
export async function preprocessRequestBody(
  _providerId: string,
  route: string,
  body: unknown,
): Promise<unknown> {
  if (route !== '/v1/chat/completions') {
    throw invalidInlineRequest(`Say-It 文本与内联图预处理器不处理 ${route}`)
  }
  if (!isRecord(body) || !Array.isArray(body.messages)) {
    throw invalidInlineRequest('Say-It 大模型请求缺少 messages')
  }
  for (const message of body.messages) {
    if (!isRecord(message) || !isAllowedContent(message.content)) {
      throw invalidInlineRequest('Say-It 内置大模型当前只接受文本或内联图片消息')
    }
  }
  return body
}
