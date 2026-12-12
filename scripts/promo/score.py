"""144 BPM，四拍一小节。短促切分与四拍重鼓在发送提示词时交接。"""
import wave

import numpy as np
from scipy.signal import butter, fftconvolve, sosfilt

import narration

BEAT = 60 / 144
RATE = 48000
TAU = 2 * np.pi


def time(seconds):
    return np.arange(round(RATE * seconds)) / RATE


def phase(t, midi):
    return TAU * 440 * 2 ** ((midi - 69) / 12) * t


def envelope(t, attack, release):
    return np.minimum(1, t / attack) * np.minimum(1, (t[-1] - t) / release)


def mix(track, beat, sound, level, pan=0):
    start = round(beat * BEAT * RATE)
    dest = track[start:start + len(sound)]
    dest += sound[:len(dest), None] * level * np.sqrt([1 - pan, 1 + pan])


def percussion(drums, duck, noise):
    # 鼓头先扫过中频再落在 F#1 上，低音和和弦随每次落槌短暂让位。
    t = time(0.38)
    body = np.sin(TAU * (46.25 * t + 2.2 * (1 - np.exp(-58 * t)) + 0.7 * (1 - np.exp(-420 * t))))
    kick = np.tanh(body * 1.6) * np.exp(-12 * t) + noise(t, 1500, 7500) * np.exp(-360 * t) * 0.55
    kick *= envelope(t, 0.0007, 0.04)
    hits = [0, 2.5, 4, 5.75, 7, 24, 26, 27.5, 28, 30, 44, 45.75, 46.5, 48, 50, 51.5, 52, 54, 66]
    for start in (8, 16, 56):
        hits.extend(start + n for n in (0, 1.78, 2.5, 4, 5.5, 6.28, 7.5))
    for b in hits + list(range(32, 44)) + [64, 64.5]:
        mix(drums, b, kick, 0.86 if b in (0, 8, 32, 66) else 0.68)
        i = round(b * BEAT * RATE)
        duck[i:i + len(t)] = 1 - 0.84 * np.exp(-16 * t)

    # 短拍手、偏后的十六分踩镲与反拍开镲。
    t = time(0.28)
    for b in range(4, 65):
        if b in (7, 30, 31, 54, 55):
            continue
        if b % 2:
            clap = sum(np.where(t >= d, np.exp(-k * (t - d)), 0)
                       for d, k in [(0, 170), (0.01, 220), (0.022, 25)])
            mix(drums, b, noise(t, 970, 10200) * clap, 0.175)
            mix(drums, b, np.sin(TAU * (193 * t - np.exp(-80 * t))) * np.exp(-31 * t), 0.32)
        for offset, gain, decay in [(0.28, 0.044, 110), (0.5, 0.094, 22 if b % 2 else 45), (0.78, 0.056, 93)]:
            if offset != 0.5 and b % 4 == 0:
                continue
            mix(drums, b + offset, noise(t, 6800, 15500) * np.exp(-decay * t), gain, 2 * offset - 1)
    t = time(0.1)
    for start in (29, 52, 63):
        for i in range(8):
            snap = noise(t, 470, 7000) + np.sin(phase(t, 54 + i))
            mix(drums, start + i * 0.25, snap * np.exp(-55 * t), 0.04 + i * 0.018, 0.12 * i - 0.45)


def harmony(music, bass, rng):
    # Dmaj9 / E6 / F#m9 / Amaj9。和弦内声部平滑移动，低音在空拍切入。
    chords = [(38, 57, 61, 64, 66), (28, 56, 59, 61, 64),
              (30, 57, 61, 64, 68), (33, 56, 59, 61, 64)]

    def chord(beat, keys, duration, level):
        t = time(duration * BEAT)
        for i, key in enumerate(keys):
            ph = phase(t, key)
            # 左右声部轻微失谐，逐次衰减的泛音模拟滤波器合拢。
            for side in (-1, 1):
                p = ph * (1 + side * 0.004) + rng.uniform(0, TAU)
                tone = sum(np.sin(p * h) / h * np.exp(-t * h * 2.6 / duration) for h in range(1, 10))
                mix(music, beat + i * 0.009, tone * envelope(t, 0.009, 0.055), level, side * 0.78)

    def low(beat, key, duration, gain):
        t = time(duration * BEAT)
        p = phase(t, key)
        fm = (0.24 + 0.9 * np.exp(-18 * t)) * np.sin(p * 2.005)
        tone = np.sin(p) + 0.43 * np.sin(2 * p + fm) + 0.16 * np.sin(3 * p + fm)
        mix(bass, beat, np.tanh(tone * 1.2) * envelope(t, 0.006, 0.045), gain)

    for bar in range(16):
        b = bar * 4
        root, *keys = chords[bar % 4]
        if b in (0, 4, 24, 28, 52, 60):
            chord(b, keys, 3.65, 0.066)
            low(b + 0.1, root, 1.38, 0.38)
            if b not in (28, 52):
                low(b + 2.5, root, 0.82, 0.33)
        else:
            for at, length, gain in [(0, 1.19, 0.074), (1.5, 0.59, 0.066), (2.78, 0.95, 0.059)]:
                chord(b + at, keys, length, gain)
            for at, length in [(0, 0.89), (1.5, 0.42), (2.5, 0.7), (3.51, 0.41)]:
                low(b + at, root + (12 if at == 1.5 else 0), length, 0.39)
        if 32 <= b < 44:
            # 光谱展开时，反拍的高八度切分与低声部锯齿交替。
            t = time(0.43 * BEAT)
            ph = phase(t, root + 12)
            buzz = sum(np.sin(ph * h) * np.exp(-h * t) / h ** 0.72 for h in range(1, 17))
            for at in (0.5, 2.5, 3.5):
                chord(b + at, [n + 12 for n in keys], 0.51, 0.033)
                mix(music, b + at, buzz * envelope(t, 0.01, 0.033), 0.16)
    chord(64, [56, 59, 61, 64], 0.92, 0.07)
    chord(66, [57, 61, 64, 71], 5.2, 0.085)
    low(66, 33, 2.15, 0.42)


def melody(music):
    # 玻璃质感的四音动机，在片尾拉开间距，留出混响尾音。
    def chime(beat, key, gain, sustain=0.18, pan=0):
        t = time(sustain * 7)
        ph = phase(t, key)
        strike = 1.35 * np.exp(-27 * t) * np.sin(ph * 3.005)
        tone = np.sin(ph + strike) + 0.3 * np.sin(ph * 2.01) + 0.17 * np.sin(ph * 4.15) * np.exp(-20 * t)
        x = tone * np.exp(-t / sustain) * envelope(t, 0.002, 0.02)
        mix(music, beat, x, gain, pan)
        mix(music, beat + 0.75, x, gain * 0.21, -0.58)
        mix(music, beat + 1.5, x, gain * 0.09, 0.67)

    for b in (0, 8, 32, 48, 56):
        for offset, key in [(0, 73), (0.75, 76), (1.5, 78), (2.75, 81)]:
            chime(b + offset, key, 0.166, pan=0.21 * (offset - 1.5))
        if b in (8, 32, 48):
            for offset, key in [(4.5, 80), (5.5, 76), (6.25, 73), (7, 71)]:
                chime(b + offset, key, 0.135)
    for beat, key in [(4, 76), (4.5, 73), (6, 68), (14, 76), (16.5, 69), (18, 78), (18.5, 76),
                      (19.5, 73), (22, 71), (24, 73), (26.5, 76), (30, 83), (38, 80), (40.5, 73),
                      (41.75, 78), (42.5, 76), (44, 71), (45.5, 73), (62, 73), (62.5, 76)]:
        chime(beat, key, 0.16, 0.27)
    for b, key in [(66, 69), (66.75, 73), (67.5, 76), (68, 81)]:
        chime(b, key, 0.23, 0.43)


def effects(drums, noise):
    t = time(1.4)
    for b in (0, 8, 32, 56, 66):
        mix(drums, b, noise(t, 90, 8200) * np.exp(-5.7 * t), 0.128)
        mix(drums, b, np.sin(TAU * (36 * t - 7 * np.exp(-6 * t))) * np.exp(-4.1 * t), 0.32)
    for b in (4, 8, 18, 24, 30, 32, 38, 44, 50, 56, 62, 66):
        length = 1.6 if b in (8, 32, 56, 66) else 0.73
        t = time(length * BEAT)
        for side in (-1, 1):
            sweep = noise(t, 400, 6100) * (t / t[-1]) ** 3 * envelope(t, 0.01, 0.029)
            mix(drums, b - length, sweep, 0.17, side)
    t = time(0.08)
    for b in (8, 8.17, 10, 14, 17, 18.25, 18.49, 21, 24, 29.75, 30, 38, 50, 54):
        snap = noise(t, 700, 13000) * np.exp(-180 * t) + np.sin(phase(t, 76)) * np.exp(-130 * t)
        mix(drums, b, snap, 0.52 if b == 8 else 0.23)
        mix(drums, b + 0.082, snap, 0.115, 0.35)
    t = time(0.24)
    for b in (0, 8, 30, 32, 56, 66):
        for i in range(6):
            ping = np.sin(phase(t, (90, 97, 102)[i % 3])) * np.exp(-42 * t)
            mix(drums, b + 0.09 * i, ping * envelope(t, 0.001, 0.01), 0.073 / (i + 1) ** 0.55, 0.72 * (-1) ** i)


def write_score(path):
    rng = np.random.default_rng(144)

    def noise(t, low, high):
        sos = butter(2, (low, high), btype="bandpass", fs=RATE, output="sos")
        return sosfilt(sos, rng.standard_normal(t.size))

    drums = np.zeros((round(72 * BEAT * RATE), 2))
    music = np.zeros_like(drums)
    bass = np.zeros_like(drums)
    duck = np.ones(len(drums))
    percussion(drums, duck, noise)
    harmony(music, bass, rng)
    melody(music)

    # 发送、导出时留出短暂的空拍，切口的气流和机械键盘声单独处理。
    beats = np.arange(len(drums)) / (BEAT * RATE)
    level = np.interp(beats, [0, 8, 17, 24, 29, 30, 30.4, 31, 31.9, 32, 38, 44, 50, 54, 54.5, 56, 62, 66],
                      [1, 1, 0.9, 0.73, 0.83, 1, 0.82, 0.1, 0.1, 1.1, 1.04, 0.92, 1, 0.89, 0.43, 1, 0.87, 1])
    drums *= level[:, None]
    duck *= level
    effects(drums, noise)

    t = time(1.55)
    for channel in range(2):
        room = noise(t, 430, 6700) * np.exp(-5.1 * t) * envelope(t, 0.028, 0.05)
        room *= 0.32 / np.linalg.norm(room)
        music[:, channel] += fftconvolve(music[:, channel], room)[:len(music)]
    stereo = drums + (bass + music) * duck[:, None]
    stereo[-RATE:] *= np.linspace(1, 0, RATE)[:, None]
    stereo = narration.mix(np.tanh(stereo * 1.02) * 0.84, BEAT, RATE)
    stereo *= min(1, 0.89 / np.max(np.abs(stereo)))
    with wave.open(str(path), "wb") as wav:
        wav.setparams((2, 2, RATE, 0, "NONE", ""))
        wav.writeframes((stereo * 32767).astype("<i2").tobytes())
