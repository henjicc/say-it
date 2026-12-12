"""在渲染前运行 python scripts/promo/narration.py，离线生成 24 kHz 普通话配音。

配音依赖 kokoro==0.9.4、torch、transformers<5、numpy、scipy。
将 https://huggingface.co/hexgrad/Kokoro-82M-v1.1-zh 的 config.json、
kokoro-v1_1-zh.pth 和 voices 下的 zf_001.pt、zm_010.pt 放入 .local/tmp/promo-voice/。
"""

from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import resample_poly

DIR = Path(__file__).resolve().parents[2] / ".local/tmp/promo-voice"
RATE = 24000

# 起拍、音色、台词、Kokoro 中文发音序列、目标秒数。手动标注多音字和中英文混读。
LINES = [
    (0.18, "zm_010", "让声音，看得见。", "ㄖㄤ4/ㄕㄥ1阴1, ㄎㄢ4ㄉㄜ5ㄐ言4.", 1.4),
    (4.16, "zm_010", "开口，写提示词。", "ㄎㄞ1ㄎㄡ3, ㄒㄝ3/ㄊㄧ2ㄕ十4ㄘㄭ2.", 1.1),
    (
        9.91,
        "zf_001",
        "用 Three.js 做个波形，不对，做个圆环。",
        "用4 θɹˈi ʤˈA ˈɛs ㄗ我4ㄍㄜ5/ㄅㄛ1ㄒ应2, ㄅㄨ2ㄉ为4, ㄗ我4ㄍㄜ5/元2ㄏ万2.",
        3.04,
    ),
    (17.86, "zm_010", "专业术语，加入热词。", "ㄓ万1ㄝ4/ㄕㄨ4ㄩ3, ㄐ压1ㄖㄨ4/ㄖㄜ4ㄘㄭ2.", 1.55),
    (21.95, "zm_010", "选中，开口改。", "ㄒ元3ㄓ中4, ㄎㄞ1ㄎㄡ2/ㄍㄞ3.", 1.08),
    (24.62, "zf_001", "银色的，跟着鼓点跳。", "阴2ㄙㄜ4/ㄉㄜ5, ㄍㄣ1ㄓㄜ5/ㄍㄨ2ㄉ言3/ㄊ要4.", 1.7),
    (38.04, "zf_001", "这行代码做什么？", "ㄓㄜ4ㄏㄤ2/ㄉㄞ4ㄇㄚ3/ㄗ我4/ㄕㄣ2ㄇㄜ5?", 1.3),
    (44, "zm_010", "看教程，实时双语字幕。", "ㄎㄢ4/ㄐ要4ㄔㄥ2, ㄕ十2ㄕ十2/ㄕ王1ㄩ3/ㄗㄭ4ㄇㄨ4.", 1.92),
    (50, "zm_010", "校对完，一键导出。", "ㄐ要4ㄉ为4/万2, ㄧ2ㄐ言4/ㄉㄠ3ㄔㄨ1.", 1.72),
    (56, "zm_010", "听写、润色，断网也能用。", "ㄊ应1ㄒㄝ3, ㄖ文4ㄙㄜ4, ㄉ万4王2/ㄝ3ㄋㄥ2/用4.", 2.1),
    (62, "zm_010", "在线模型，随你选。", "ㄗㄞ4ㄒ言4/ㄇㄛ2ㄒ应2, ㄙ为2ㄋㄧ2/ㄒ元3.", 1.43),
    (66.27, "zm_010", "说吧。说了，就写好了。", "ㄕ我1ㄅㄚ5. ㄕ我1ㄌㄜ5, ㄐ又4/ㄒㄝ2ㄏㄠ3ㄌㄜ5.", 2.0),
]


def generate():
    import torch
    from kokoro import KModel

    torch.set_num_threads(4)
    model = (
        KModel(
            repo_id="hexgrad/Kokoro-82M-v1.1-zh",
            config=str(DIR / "config.json"),
            model=str(DIR / "kokoro-v1_1-zh.pth"),
        )
        .to("cuda" if torch.cuda.is_available() else "cpu")
        .eval()
    )

    def synth(phones, voice, speed):
        torch.manual_seed(129)
        x = model(phones, voice[len(phones) - 1], speed=speed).numpy()
        active = np.flatnonzero(np.abs(x) > 0.006)
        return x[max(0, active[0] - 720) : active[-1] + 1080]

    for i, (_, speaker, _, phones, target) in enumerate(LINES):
        voice = torch.load(DIR / f"{speaker}.pt", map_location="cpu", weights_only=True)
        original = synth(phones, voice, 1.0)
        speed = np.clip(len(original) / RATE / target, 0.90, 1.35).item()
        x = synth(phones, voice, speed)
        x[:240] *= np.linspace(0, 1, 240)
        x[-480:] *= np.linspace(1, 0, 480)
        wavfile.write(DIR / f"line-{i}.wav", RATE, x)


def mix(stereo, beat, rate):
    # 整句压低配乐，句间平滑恢复，避免换气时底鼓的音量忽高忽低。
    level = np.ones(len(stereo))
    speech = np.zeros(len(stereo))
    for i, (b, *_) in enumerate(LINES):
        hz, x = wavfile.read(DIR / f"line-{i}.wav")
        x = resample_poly(x, rate, hz)
        x = 0.68 * np.tanh(x * (0.23 / np.sqrt(np.mean(x**2))))
        start = round(b * beat * rate)
        stop = start + len(x)
        speech[start:stop] += x
        left, right = max(0, start - rate // 10), min(len(level), stop + rate // 5)
        gain = np.interp(np.arange(left, right), [left, start, stop, right], [1, 0.46, 0.46, 1])
        level[left:right] = np.minimum(level[left:right], gain)
    return stereo * level[:, None] + speech[:, None]


if __name__ == "__main__":
    generate()
