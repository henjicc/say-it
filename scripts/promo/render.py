"""生成 README 宣传片与封面。运行 python scripts/promo/render.py。

制作环境使用 numpy、skia-python、FFmpeg、HarmonyOS Sans SC 和 Consolas。
镜头和原声共用节拍，视频逐帧输出，无需启动录屏、语音识别或编程助手。
"""
from contextlib import contextmanager
from functools import lru_cache
from math import cos, pi, sin
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import skia as sk

from score import BEAT, write_score


ROOT = Path(__file__).resolve().parents[2]
MEDIA = ROOT / "docs/images"
FPS = 60
BG, WHITE, INK, GRAY = 0xF8F9FB, 0xFFFFFF, 0x111827, 0x58677C
BLUE, SOFT, LINE = 0x2563EB, 0xE3EDFF, 0xD7DEE9
ICON = sk.Image.open(str(MEDIA / "icon.png"))
FOREST = sk.Image.open(str(ROOT / "ui/public/subtitle-preview-backdrop.webp"))
INPUT = sk.Image.open(str(MEDIA / "01语音输入.jpg"))
MODELS = sk.Image.open(str(MEDIA / "03本地模型.jpg"))
RECT = sk.Rect.MakeXYWH
SAMPLE = sk.SamplingOptions(sk.FilterMode.kLinear)


def ramp(t, a, b):
    return min(1, max(0, (t - a) / (b - a)))


def ease(t, a, b):
    x = ramp(t, a, b)
    return x ** 3 * (10 - 15 * x + 6 * x * x)


def arrive(t, a, b):
    return 1 - (1 - ramp(t, a, b)) ** 4


def mix(x, y, k):
    return x + (y - x) * k


def ink(color, alpha=1):
    return sk.Paint(Color=color | (round(alpha * 255) << 24), AntiAlias=True)


@contextmanager
def place(c, x=0, y=0, scale=1, alpha=1):
    if alpha < 1:
        c.saveLayerAlpha(None, round(255 * alpha))
    else:
        c.save()
    c.translate(x, y)
    c.scale(scale, scale)
    yield
    c.restore()


def box(c, x, y, w, h, r, color, alpha=1, edge=0):
    p = ink(color, alpha)
    if edge:
        p.setStyle(sk.Paint.kStroke_Style)
        p.setStrokeWidth(edge)
    c.drawRoundRect(RECT(x, y, w, h), r, r, p)


@lru_cache(maxsize=16)
def shadow(w, h, r, blur):
    pad = blur * 3
    surface = sk.Surface(w + 2 * pad, h + 2 * pad)
    p = ink(0x112D5B, 0.12)
    p.setMaskFilter(sk.MaskFilter.MakeBlur(sk.kNormal_BlurStyle, blur))
    surface.getCanvas().drawRoundRect(RECT(pad, pad, w, h), r, r, p)
    return surface.makeImageSnapshot()


def panel(c, x, y, w, h, r, color=WHITE, blur=12):
    if blur:
        c.drawImage(shadow(w, h, r, blur), x - 3 * blur, y - 2.35 * blur, SAMPLE)
    box(c, x, y, w, h, r, color)
    box(c, x, y, w, h, r, LINE, edge=1.4)


@lru_cache
def font(size, weight, mono):
    style = sk.FontStyle(weight, 5, sk.FontStyle.kUpright_Slant)
    family = "Consolas" if mono else "HarmonyOS Sans SC"
    face = sk.Typeface.MakeFromName(family, style)
    if face.getFamilyName() != family:
        raise RuntimeError(f"需要安装字体 {family}")
    f = sk.Font(face, size)
    f.setSubpixel(True)
    f.setLinearMetrics(True)
    f.setHinting(sk.FontHinting.kNone)
    return f


def label(c, s, x, y, size, color=INK, weight=500, alpha=1, align=0.5, mono=False):
    f = font(size, weight, mono)
    width = f.measureText(s)
    c.drawString(s, x - align * width, y + size * 0.35, f, ink(color, alpha))
    return width


def picture(c, image, x, y, w, h, r=0):
    dest = RECT(x, y, w, h)
    c.save()
    if r:
        c.clipRRect(sk.RRect.MakeRectXY(dest, r, r), True)
    c.drawImageRect(image, dest, SAMPLE)
    c.restore()


def brand(c, x, y, size):
    picture(c, ICON, x - size * 0.12, y - size * 0.62, size * 1.24, size * 1.24)
    label(c, "说吧!", x + 1.24 * size, y, size * 0.77, INK, 900, align=0)


def wave(c, b, x, y, n, step, height, color=BLUE, alpha=1):
    for i in range(n):
        u = i / (n - 1)
        h = 0.49 + 0.29 * sin(i * 1.73 - b * 2.8) + 0.19 * cos(i * 0.52 + b * 2.3)
        h *= height * (0.25 + 0.75 * sin(pi * u) ** 2)
        w = step * 0.53
        box(c, x + (i - n / 2 + 0.5) * step - w / 2, y - (h + w) / 2,
            w, h + w, w / 2, color, alpha)


def capsule(c, b, x, y, scale=1):
    with place(c, x, y, scale):
        panel(c, -99, -33, 198, 66, 33, blur=8)
        wave(c, b, 0, 0, 14, 11.7, 43, INK)


def send(c, x, y, enabled):
    box(c, x - 29, y - 29, 58, 58, 11, BLUE if enabled else 0xE7EAF0)
    p = ink(WHITE if enabled else 0x96A1B2)
    p.setStrokeCap(sk.Paint.kRound_Cap)
    p.setStrokeWidth(4)
    c.drawLine(x, y - 13, x, y + 13, p)
    for side in (-1, 1):
        c.drawLine(x, y - 13, x + side * 11, y - 2, p)


def cursor(c, x, y, scale):
    with place(c, x, y, scale):
        p = sk.Path().moveTo(0, 0).lineTo(1, 32).lineTo(10, 24).lineTo(16, 38)
        p.lineTo(23, 35).lineTo(16, 21).lineTo(28, 21).close()
        stroke = ink(WHITE)
        stroke.setStyle(sk.Paint.kStroke_Style)
        stroke.setStrokeWidth(4)
        stroke.setStrokeJoin(sk.Paint.kRound_Join)
        c.drawPath(p, stroke)
        c.drawPath(p, ink(INK))


def title(c, b, s, x, y, size, start, color, align=0.5):
    f = font(size, 900, False)
    x -= f.measureText(s) * align
    for i, ch in enumerate(s):
        k = arrive(b, start + i * 0.052, start + i * 0.052 + 1.05)
        x += label(c, ch, x, y + 0.66 * size * (1 - k), size, color, 900, k, 0)


def intro(c, b):
    k = arrive(b, 0, 1.35)
    for side in (-1, 1):
        x = 960 + side * (460 + 630 * k)
        with place(c, x, 530):
            c.skew(-0.21, 0)
            wave(c, b, 0, 0, 33, 29, 510, BLUE, 1 - 0.72 * k)
    with place(c, 960, 540, 0.95 + 0.05 * k):
        brand(c, -278, -269, 70)
        box(c, -25, -291, 2, 44, 1, LINE)
        label(c, "桌面语音输入", 17, -269, 43, GRAY, align=0)
        title(c, b, "Vibe Coding", 0, -70, 182, 0.15, INK)
        title(c, b, "开口写提示词", 0, 133, 148, 1.1, BLUE)
        if b > 1.6:
            box(c, 465, 57, 10, 157, 5, BLUE, 0.5 + 0.5 * cos(5 * (b - 2.3)))


PROMPT = "给播放器加个进度条。"
REVISED = "给播放器加个可拖动的波形进度条。"


def speech(c, b, edit):
    # 让删除的字在原位划去后收拢，保留文字沿同一条基线移入输入框。
    parts = ["改成波形，要能拖动"] if edit else ["给播放器加个", "音量条，哦不，", "进度条"]
    start, end = (22, 25) if edit else (8, 14)
    done = ease(b, end + (0.35 if edit else 2.05), end + (1 if edit else 3))
    shrink = 0 if edit else ease(b, 15.15, 16.22)
    count = sum(map(len, parts))
    pos = ramp(b, start, end - 0.7) * count
    width = (pos - (len(parts[1]) * shrink if not edit else 0)) * 36
    with place(c, 0, 124 - 46 * done, 1 - 0.08 * done, arrive(b, start, start + 0.36) * (1 - done)):
        panel(c, -width / 2 - 36, -40, width + 72, 80, 14, blur=0)
        i = 0
        x = -width / 2
        for j, part in enumerate(parts):
            strike = ease(b, 13.88, 14.84) if j == 1 else 0
            for ch in part:
                opacity = ramp(pos, i, i + 0.75) * (1 - shrink if j == 1 else 1)
                label(c, ch, x, 0, 36, GRAY if strike else INK, 500, opacity, 0)
                x += 36 * (1 - shrink if j == 1 else 1)
                i += 1
            if strike:
                length = len(part) * 36 * (1 - shrink)
                box(c, x - length, 0, length * strike, 3, 1.5, 0xDB4B50, 1 - shrink)


def dictation(c, b):
    edit = b >= 20
    for at, line1, line2, until in [(6, "按下快捷键，", "直接说", 13),
                                    (13, "说错了？", "自动修正", 20),
                                    (20, "选中提示词，", "开口改", 29)]:
        if at <= b < until:
            k = ease(b, until - 0.65, until)
            x = (len(line1) - len(line2)) * 28
            with place(c, 0, -202 - k * 26, alpha=1 - k):
                title(c, b, line1, x, 0, 56, at, INK, 1)
                title(c, b, line2, x, 0, 56, at + 0.28, BLUE, 0)
    panel(c, -421, -66, 842, 132, 18, blur=16)
    box(c, -421, -66, 842, 132, 18, BLUE, 0.64, 1.7)
    send(c, 371, 17, b >= 16.8)
    label(c, "＋", -383, 31, 28, GRAY)
    label(c, "Agent", -343, 31, 21, GRAY, align=0)
    selection = ease(b, 20.8, 21.84)
    output = ease(b, 16.5, 17.25)
    rewrite = ease(b, 25.6, 26.33)
    width = 36 * len(PROMPT)
    if b < 16.5:
        label(c, "描述你想要的功能", -376, -21, 33, GRAY, 400, 0.65 * (1 - ease(b, 16, 16.5)), 0)
    if selection:
        box(c, -391, -47, (width + 7) * selection, 52, 5, 0xA6CBFF, 1 - rewrite)
    if rewrite < 1:
        label(c, PROMPT, -386, -21 + (1 - output) * 12 - 20 * rewrite,
              36, INK, 500, output * (1 - rewrite), 0)
    if rewrite:
        label(c, REVISED, -386, -21 + 30 * (1 - rewrite), 36, INK, 500, rewrite, 0)
    if not selection or rewrite == 1:
        caret = -389 + (len(REVISED) if rewrite else len(PROMPT)) * 36 * output
        box(c, caret, -42, 3, 43, 1, BLUE, 0.6 + 0.4 * cos(b * 4))
    if 20 < b < 22.6:
        cursor(c, -386 + width * selection, -9, ease(b, 20, 20.47) * (1 - ease(b, 22, 22.6)))
    if 27.5 < b < 30.6:
        travel = ease(b, 27.5, 29.2)
        cursor(c, 125 + 240 * travel, 189 - 176 * travel,
               1.14 * (1 - 0.23 * sin(pi * ramp(b, 29.15, 29.85))) * (1 - ease(b, 29.9, 30.6)))
    if 6.7 < b < 27:
        key = sum(sin(pi * ramp(b, t - 0.2, t + 0.38)) for t in (8, 14, 22, 25))
        with place(c, 0, 5 * key, alpha=ease(b, 6.7, 7.5) * (1 - ease(b, 26, 27))):
            panel(c, -421, 187, 164, 58, 10, blur=5)
            box(c, -421, 187, 164, 58, 10, BLUE, key)
            label(c, "Caps Lock", -339, 216, 28, WHITE if key > 0.5 else INK)
        start, finish = (22, 26) if edit else (8, 17)
        on = arrive(b, start - 0.1, start + 0.45) * (1 - ease(b, finish - 0.62, finish))
        if on:
            with place(c, 0, 216 + 15 * (1 - on), alpha=on):
                capsule(c, b, 0, 0)
            speech(c, b, edit)


def player(c, b):
    # 编程助手的示例输出与「说吧！」的听写面板分列显示。
    k = ease(b, 35.6, 37.6)
    seek = ease(b, 40, 42.25)
    progress = 0.18 + 0.006 * (b - 30) + 0.49 * seek
    panel(c, -288, -305, 576, 610, 28, blur=20)
    with place(c, 0, -60 * k):
        picture(c, FOREST, -139, -188, 278, 278, 17)
        label(c, "山间来信", 0, 149, 38, INK, 700)
        label(c, "Morning Mist", 0, 196, 23, GRAY)
    for i in range(73):
        u = i / 72
        a = arrive(b, 36 + 1.16 * u, 37.3 + 1.16 * u)
        x = mix(-238, 238, u)
        h = a * (7 + 46 * abs(sin(1.2 * i) * cos(i * 0.29)) + 10 * cos(i * 0.56) ** 2)
        box(c, x - 2, 201 - h / 2, 4, h, 2, BLUE if u < progress else LINE)
    if k:
        x = mix(-238, 238, progress)
        c.drawCircle(x, 201, 10 * k, ink(BLUE))
        label(c, f"0:{round(59 * progress):02d}", -238, 258, 20, GRAY, 500, k, 0, True)
        label(c, "0:59", 238, 258, 20, GRAY, 500, k, 1, True)
        c.drawCircle(0, 263, 24 * k, ink(BLUE))
        for dx in (-6, 2):
            box(c, dx, 254, 4, 18, 2, WHITE, k)
        hold = ease(b, 39.76, 40.06) * (1 - ease(b, 42.2, 42.6))
        c.drawCircle(x, 201, 22 * hold, ink(BLUE, 0.14))
        if 38.7 < b < 43.25:
            cursor(c, x + 80 * (1 - ease(b, 38.7, 39.93)), 203 + 80 * (1 - ease(b, 38.7, 39.93)),
                   (1 - 0.15 * hold) * (1 - ease(b, 42.5, 43.25)))


def coding(c, b):
    k = ease(b, 29.7, 31.45)
    with place(c, 0, -267 * k, mix(1, 0.90, k)):
        if k < 1:
            with place(c, alpha=1 - k):
                dictation(c, b)
        if k:
            box(c, -420, -58, 840, 116, 17, SOFT, k)
            label(c, REVISED, 0, 0, 37, INK, 500, k)
    if b < 30.3:
        return
    label(c, "正在修改播放器" if b < 36 else "已更新播放器", -373, -124, 34, INK, 700, arrive(b, 30.3, 31.4), 0)
    label(c, "Player.tsx", -348, -45, 25, GRAY, 500, arrive(b, 31, 31.9), 0, True)
    for i, line in enumerate(["<Waveform", "  peaks={peaks}", "  progress={time / duration}",
                              "  onSeek={ratio => {", "    audio.currentTime = ratio * duration",
                              "  }}", "/>"]):
        t = 31.5 + i * 0.58
        if b < t:
            continue
        label(c, str(i + 1), -350, 14 + i * 39, 25, GRAY, 500, align=0, mono=True)
        n = round(len(line) * ramp(b, t, t + 0.56))
        label(c, line[:n], -300, 14 + i * 39, 30,
              BLUE if i in (0, 6) else INK, 500, align=0, mono=True)
    done = ease(b, 35.6, 36.6)
    if done:
        label(c, "已添加可拖动的波形进度条。", -373, 325, 30, BLUE, 700, done, 0)


def workspace(c, b):
    # 同一张双栏工作台，先推近输入框，再跟着发送动作移向右侧播放器。
    enter = ease(b, 3.55, 5.55)
    left = ease(b, 5.85, 8) - ease(b, 29.5, 31.55)
    right = ease(b, 37.4, 39.7)
    scale = 0.91 + 1.07 * left + 0.56 * right
    with place(c, 960, 540 + (1 - enter) * 1100, scale):
        c.translate(444 * left - 495 * right, -42 * left - 43 * right)
        if left < 1 and right < 1:
            with place(c, alpha=1 - max(left, right)):
                panel(c, -920, -494, 1840, 988, 24, BG, 24)
                box(c, -920, -396, 1840, 1.5, 0, LINE)
                box(c, 69, -396, 1.5, 890, 0, LINE)
                label(c, "AI 编程助手", -857, -446, 32, INK, 700, align=0)
                label(c, "Player.tsx", -98, -446, 26, GRAY, 500, mono=True)
                label(c, "效果预览", 122, -446, 32, INK, 700, align=0)
                for i in range(3):
                    c.drawCircle(797 + i * 26, -445, 5, ink(GRAY))
        if right < 1:
            with place(c, -444, 42, alpha=1 - right):
                coding(c, b)
        with place(c, 495, 43):
            player(c, b)


def desktop(c, b):
    # 用仓库里的公开界面图展示模型配置，不读取本机账户或工作区内容。
    models = ease(b, 48.1, 49.7)
    slide = arrive(b, 43.5, 45.5)
    with place(c, 120, 0):
        brand(c, 0, 165, 72)
        if b < 48.9:
            with place(c, -42 * models, 0, alpha=1 - ease(b, 48.1, 48.9)):
                title(c, b, "编辑器里", 0, 424, 112, 43.6, INK, 0)
                title(c, b, "直接听写", 0, 567, 112, 44.15, BLUE, 0)
                label(c, "文字自动填到光标处", 4, 727, 40, GRAY, 500, slide, 0)
        else:
            with place(c, 52 * (1 - models), 0, alpha=ease(b, 48.9, 49.6)):
                title(c, b, "断网也能", 0, 424, 112, 48.86, INK, 0)
                title(c, b, "写提示词", 0, 567, 112, 49.23, BLUE, 0)
                label(c, "装好本地模型，离线听写和润色", 4, 727, 34, GRAY, 500, models, 0)
    with place(c, 720 + 400 * (1 - slide) - 55 * models, 141 - 4 * (b - 44), 0.68 + 0.09 * models):
        panel(c, 0, 0, 1937, 1280, 23, blur=34)
        if b < 48.9:
            picture(c, INPUT, 0, 0, 1937, 1280, 23)
            box(c, 795, 365, 982, 595, 12, 0xF0F1F5)
            panel(c, 854, 509, 866, 90, 12, blur=6)
            send(c, 1675, 554, b > 46.6)
            if b > 46.6:
                label(c, REVISED, 885, 554, 33, INK, 500, arrive(b, 46.6, 47.1), 0)
            else:
                capsule(c, b, 1287, 736)
                label(c, REVISED[:round(ramp(b, 43.8, 46.2) * len(REVISED))], 1287, 649, 30)
        else:
            with place(c, 0, 60 * (1 - models)):
                picture(c, MODELS, 0, 0, 1937, 1280, 23)
    for i, (model, role) in enumerate([("Qwen3-ASR", "本地识别"), ("SayIt-Polish", "本地润色")]):
        t = 49.8 + i * 1.72
        if b > t:
            k = arrive(b, t, t + 1)
            with place(c, 1224, 476 + i * 176 + 60 * (1 - k), 0.94 + 0.06 * k, k):
                panel(c, -449, -70, 898, 140, 21, blur=26)
                box(c, -403, -31, 66, 62, 10, SOFT)
                wave(c, b, -370, 0, 5, 9, 40)
                label(c, model, -299, 0, 49, INK, 700, align=0)
                label(c, role, 402, 0, 34, BLUE, 700, align=1)


def outro(c, b):
    k = ease(b, 55.6, 57.4)
    for side in (-1, 1):
        with place(c, 960 + side * (940 - 80 * k), 410):
            c.skew(-0.21, 0)
            wave(c, b, 0, 0, 39, 24, 360, BLUE, 0.28 * k)
    with place(c, 960, 425, 0.8 + 0.2 * k):
        brand(c, -327, 0, 220)
    title(c, b, "说了，就写好了", 960, 655, 79, 57.25, INK)
    label(c, "免费开源    /    Windows  ·  macOS", 960, 822, 41, GRAY, 500, ease(b, 58.6, 59.9))


def frame(b):
    surface = sk.Surface.MakeRaster(sk.ImageInfo.Make(1920, 1080, sk.kBGRA_8888_ColorType, sk.kPremul_AlphaType))
    c = surface.getCanvas()
    c.clear(BG | 0xFF000000)
    if b < 5.5:
        with place(c, 0, -1100 * ease(b, 3.4, 5.5)):
            intro(c, b)
    if 3.4 <= b < 44:
        workspace(c, b)
    if 44 <= b < 56:
        desktop(c, b)
    if b >= 56:
        outro(c, b)
    # 一道与图标同斜度的色块擦过画面，在完全遮挡时换景。
    for cut in (44, 56):
        if abs(b - cut) <= 1:
            with place(c, 960, 540):
                c.skew(-0.21, 0)
                x = 2640 * (ease(b, cut - 1, cut + 1) * 2 - 1)
                box(c, x - 1340, -550, 2540, 1100, 0, SOFT)
                box(c, x - 1170, -550, 2340, 1100, 0, BLUE)
    return surface.makeImageSnapshot()


def poster():
    surface = sk.Surface(1920, 840)
    c = surface.getCanvas()
    c.clear(BG | 0xFF000000)
    brand(c, 106, 122, 81)
    label(c, "Vibe Coding", 100, 319, 133, INK, 900, align=0)
    label(c, "开口写提示词", 100, 483, 122, BLUE, 900, align=0)
    box(c, 106, 639, 408, 107, 21, BLUE)
    c.drawPath(sk.Path().moveTo(154, 670).lineTo(154, 715).lineTo(190, 692).close(), ink(WHITE))
    label(c, "播放短片", 295, 691, 39, WHITE, 700)
    label(c, "0:30", 442, 692, 34, WHITE)
    with place(c, 1064, 101):
        c.rotate(-5)
        panel(c, 0, 0, 990, 643, 30, WHITE, 37)
        label(c, "Player.tsx", 60, 62, 38, INK, 700, align=0, mono=True)
        box(c, 0, 121, 990, 2, 0, LINE)
        box(c, 44, 118, 258, 6, 2, BLUE)
        for i, (s, color) in enumerate([("function Player() {", BLUE), ("  const src = song.url", INK),
                                       ("  return <audio src={src} />", GRAY), ("}", BLUE)]):
            label(c, s, 67, 172 + i * 57, 40, color, 500, align=0, mono=True)
        panel(c, -158, 380, 948, 149, 23, WHITE, 24)
        label(c, "给播放器加个波形进度条", -107, 453, 60, INK, 700, align=0)
        box(c, 564, 416, 5, 72, 2, BLUE)
        with place(c, 704, 455, 1.65):
            send(c, 0, 0, True)
        cursor(c, 717, 474, 1.9)
        panel(c, 73, 581, 420, 139, 70, WHITE, 19)
        wave(c, 5, 283, 650, 17, 20, 97)
    return surface.makeImageSnapshot()


def render():
    tmp = ROOT / ".local/tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=tmp) as work:
        audio = Path(work) / "score.wav"
        write_score(audio)
        movie = Path(work) / "say-it.mp4"
        command = [
            "ffmpeg", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgra",
            "-s", "1920x1080", "-r", str(FPS), "-i", "pipe:0", "-i", str(audio),
            "-vf", "scale=out_color_matrix=bt709,format=yuv420p", "-colorspace", "bt709",
            "-color_primaries", "bt709", "-color_trc", "bt709",
            "-c:v", "libx264", "-crf", "17", "-preset", "fast", "-g", "120",
            "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", str(movie),
        ]
        with subprocess.Popen(command, stdin=subprocess.PIPE) as encoder:
            for i in range(30 * FPS):
                encoder.stdin.write(frame(i / FPS / BEAT).tobytes())
            encoder.stdin.close()
            if encoder.wait():
                raise subprocess.CalledProcessError(encoder.returncode, command)
        cover = Path(work) / "say-it-cover.png"
        poster().save(str(cover))
        movie.replace(MEDIA / movie.name)
        cover.replace(MEDIA / cover.name)


if __name__ == "__main__":
    render()
