"""16 小节的原声配乐。界面动作和音乐共用 128 BPM 的时间轴。"""
import wave
from pathlib import Path

import numpy as np

BEAT = 60 / 128
RATE = 48000
TAU = 2 * np.pi


def time(seconds):
    return np.arange(round(RATE * seconds)) / RATE


def write_score(path):
    rng = np.random.default_rng(128)
    stereo = np.zeros((RATE * 30, 2))

    def mix(beat, signal, gain, pan=0):
        start = round(beat * BEAT * RATE)
        out = stereo[start:start + len(signal)]
        out += signal[:len(out), None] * gain * np.sqrt([1 - pan, 1 + pan])

    def note(beat, midi, gain, duration, pan=0, bass=False):
        t = time(duration)
        ph = TAU * 440 * 2 ** ((midi - 69) / 12) * t
        if bass:
            x = np.sin(ph) + 0.35 * np.sin(2 * ph) + 0.1 * np.sin(3 * ph)
            env = np.minimum(1, t * 90) * np.minimum(1, (duration - t) * 12)
        else:
            # 带轻微失谐的电钢琴，越高的泛音越早衰减。
            x = np.sin(ph + 0.8 * np.exp(-18 * t) * np.sin(ph * 2.002))
            x += 0.34 * np.sin(ph * 1.003) + 0.14 * np.exp(-7 * t) * np.sin(3.99 * ph)
            env = np.minimum(1, t * 230) * np.exp(-5 * t / duration)
            mix(beat + 0.75, x * env, gain * 0.16, -pan)
        mix(beat, x * env, gain, pan)

    # Fmaj9 / G6 / Em7 / Am9，最后两小节收在 C 大调。
    chords = [(41, 57, 60, 64, 67), (43, 55, 59, 62, 64),
              (40, 55, 59, 62, 67), (45, 55, 59, 60, 64)]
    hook = [[(0, 72), (0.75, 76), (1.5, 79), (3, 81)],
            [(0.5, 79), (1.5, 76), (2, 74)],
            [(0, 71), (0.75, 74), (1.5, 76), (2.75, 79), (3.5, 74)],
            [(0.5, 72), (1.5, 71), (2.5, 69)]]
    for bar in range(15):
        b = bar * 4
        root, *keys = chords[bar % 4] if bar < 14 else (36, 55, 60, 64, 71)
        for i, key in enumerate(keys):
            pan = (-1) ** i * 0.43
            note(b + i * 0.028, key, 0.092, 2.6, pan)
            if 1 < bar < 14:
                note(b + 1.5 + i * 0.018, key, 0.05, 0.57, pan)
                note(b + 2.5 + i * 0.1, key + 12, 0.046, 0.91, -pan)
        if bar != 11:
            note(b, root, 0.21, 0.64 if bar < 14 else 1.9, bass=True)
        if 2 <= bar < 14 and bar not in (8, 11):
            note(b + 1.5, root, 0.18, 0.31, bass=True)
            note(b + 2.5, root + 12, 0.12, 0.23, bass=True)
            note(b + 3, root, 0.17, 0.36, bass=True)
        if bar in (0, 1, 4, 5, 6, 7, 9, 10, 12, 13):
            for offset, key in hook[bar % 4]:
                note(b + offset, key, 0.106, 1.27, 0.18 * np.cos(b + offset))
    for b, key in [(56, 67), (56.75, 72), (57.5, 76), (59, 79), (59.06, 84)]:
        note(b, key, 0.12, 2.2)

    t = time(0.4)
    kick = np.sin(TAU * (51 * t + 2.9 * (1 - np.exp(-44 * t)))) * np.exp(-11 * t)
    for b in range(56):
        if b in (0, 4, 32, 36, 44, 48) or (8 <= b < 44 or b >= 48) and b % 2 == 0:
            mix(b, kick, 0.38)
        if 8 <= b < 44 or b >= 48:
            noise = rng.standard_normal(t.size)
            if b % 2:
                clap = np.diff(noise) * np.exp(-26 * t[1:])
                mix(b + 0.02, clap, 0.063)
                mix(b, np.sin(TAU * 186 * t) * np.exp(-36 * t), 0.11)
            mix(b + 0.51, np.diff(noise, 2) * np.exp(-56 * t[2:]), 0.018, 0.35)
    mix(56, kick, 0.35)
    for b in (4, 7.9, 19.8, 31.5, 39.6, 44, 50, 56):
        t = time(0.55)
        air = np.convolve(rng.standard_normal(t.size), np.hanning(31) / 15, mode="same")
        mix(b - 0.82, air * np.sin(np.pi * (t / 0.55) ** 1.7) ** 3, 0.20, -0.33)

    # 真实应用提示音对应录音开始、结束与文字上屏。
    for b, name in [(8, "marimba-up"), (14, "marimba-down"), (17, "tick-up"),
                    (22, "marimba-up"), (25, "marimba-down"), (26, "tick-up"),
                    (50, "marimba-up"), (53, "tick-up"), (59, "arp-up")]:
        with wave.open(str(Path(__file__).parents[2] / "ui/public/cues" / f"{name}.wav")) as wav:
            data = np.frombuffer(wav.readframes(wav.getnframes()), "<i2") / 32768
            mix(b, np.interp(time(len(data) / wav.getframerate()) * wav.getframerate(),
                             np.arange(len(data)), data), 0.72)

    stereo[-RATE:] *= np.linspace(1, 0, RATE)[:, None]
    stereo = np.tanh(stereo * 1.55)
    with wave.open(str(path), "wb") as wav:
        wav.setparams((2, 2, RATE, 0, "NONE", ""))
        wav.writeframes((stereo * (28500 / np.max(np.abs(stereo)))).astype("<i2").tobytes())
