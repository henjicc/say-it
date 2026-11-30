// 与 Rust audio_dsp.rs 对应的共享 DSP 参数形状与浏览器侧编码 helper。
// 实际处理在 Rust（nnnoiseless + ebur128）；本文件让 UI / 实时采集 / 调试台用同一参数结构。
// 移植自旧 ui/audio-dsp.js。

export interface DspParams {
  denoiseEnabled: boolean;
  denoiseStrength: number;
  targetLufs: number;
  peakLimitDbfs: number;
  maxGainDb: number;
  vadGate: number;
  /** 低频搁架增益（dB），拐点约 150Hz。0=不调整。 */
  bassGainDb: number;
  /** 高频搁架增益（dB），拐点约 4000Hz。0=不调整。 */
  trebleGainDb: number;
}

export const dspDefaults: DspParams = {
  denoiseEnabled: false,
  denoiseStrength: 1.0,
  targetLufs: -20.0,
  peakLimitDbfs: -1.0,
  maxGainDb: 50.0,
  vadGate: 0.0,
  bassGainDb: 0.0,
  trebleGainDb: 0.0,
};

export function dspParamsFromPrefs(prefs: Partial<DspParams> = {}): DspParams {
  return {
    // 单通道降噪会显著拉高远场与低电平识别字错率，生产路径固定不启用（保留字段兼容已存配置）。
    denoiseEnabled: false,
    denoiseStrength: Number(prefs.denoiseStrength ?? dspDefaults.denoiseStrength),
    targetLufs: Number(prefs.targetLufs ?? dspDefaults.targetLufs),
    peakLimitDbfs: Number(prefs.peakLimitDbfs ?? dspDefaults.peakLimitDbfs),
    maxGainDb: Number(prefs.maxGainDb ?? dspDefaults.maxGainDb),
    vadGate: Number(prefs.vadGate ?? dspDefaults.vadGate),
    bassGainDb: Number(prefs.bassGainDb ?? dspDefaults.bassGainDb),
    trebleGainDb: Number(prefs.trebleGainDb ?? dspDefaults.trebleGainDb),
  };
}

export function float32ToBase64(samples: Float32Array): string {
  const bytes = new Uint8Array(samples.length * 4);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < samples.length; i += 1) {
    view.setFloat32(i * 4, samples[i], true);
  }
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunkSize));
  }
  return btoa(binary);
}

export function base64ToFloat32(base64: string): Float32Array {
  const binary = atob(base64);
  const length = Math.floor(binary.length / 4);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  const view = new DataView(bytes.buffer);
  const samples = new Float32Array(length);
  for (let i = 0; i < length; i += 1) {
    samples[i] = view.getFloat32(i * 4, true);
  }
  return samples;
}

export function measure(samples: Float32Array): { rms: number; peak: number } {
  let sum = 0;
  let peak = 0;
  for (let i = 0; i < samples.length; i += 1) {
    const a = Math.abs(samples[i]);
    sum += samples[i] * samples[i];
    if (a > peak) peak = a;
  }
  return {
    rms: Math.sqrt(sum / Math.max(1, samples.length)),
    peak,
  };
}
