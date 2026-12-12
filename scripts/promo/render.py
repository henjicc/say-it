"""渲染「说吧！」宣传片。项目根目录运行 python scripts/promo/render.py。
依赖 numpy、scipy、skia-python、moderngl (OpenGL 4.3)、FFmpeg，首次先运行 narration.py。
字体用 HarmonyOS Sans SC、Anton、Inter、Consolas。镜头按音乐节拍定位。
"""

from contextlib import contextmanager
from functools import lru_cache
from math import cos, pi, sin
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import skia as sk

from score import BEAT, write_score
from studio import pulse, sculpture

ROOT = Path(__file__).resolve().parents[2]
MEDIA = ROOT / "docs/images"
FPS = 60
SCALE_LINE = "scale = 1 + bass * 0.6"
INK, PAPER, WHITE = 0x0B0D13, 0xF2F3EF, 0xFFFFFF
LIME, BLUE, GRAY = 0xD1FC35, 0x254EFF, 0xA7AEBD
CN, BOLD, MONO, LATIN = "HarmonyOS Sans SC", "Anton", "Consolas", "Inter"
LOGO = sk.Image.open(str(MEDIA / "icon.png"))
MODELS = sk.Image.open(str(MEDIA / "03本地模型.jpg"))
RECT = sk.Rect.MakeXYWH
SAMPLE = sk.SamplingOptions(sk.FilterMode.kLinear)


def ramp(t, a, b):
    return min(1, max(0, (t - a) / (b - a)))


def ease(t, a, b):
    x = ramp(t, a, b)
    return x**3 * (10 - 15 * x + 6 * x * x)


def snap(t, a, b):
    return 1 - (1 - ramp(t, a, b)) ** 4


def ink(color, alpha=1):
    return sk.Paint(Color=color | (round(alpha * 255) << 24), AntiAlias=True)


@contextmanager
def at(c, x=0, y=0, scale=1, rotation=0):
    c.save()
    c.translate(x, y)
    c.rotate(rotation)
    c.scale(scale, scale)
    yield
    c.restore()


def box(c, x, y, w, h, color, r=0, alpha=1, edge=0):
    p = ink(color, alpha)
    if edge:
        p.setStyle(sk.Paint.kStroke_Style)
        p.setStrokeWidth(edge)
    c.drawRoundRect(RECT(x, y, w, h), r, r, p)


def line(c, x, y, dx, dy, color, width=2, alpha=1):
    p = ink(color, alpha)
    p.setStrokeWidth(width)
    p.setStrokeCap(sk.Paint.kRound_Cap)
    c.drawLine(x, y, x + dx, y + dy, p)


@lru_cache
def font(size, face, weight):
    style = sk.FontStyle(weight, 5, sk.FontStyle.kUpright_Slant)
    family = sk.Typeface.MakeFromName(face, style)
    if family.getFamilyName() != face:
        raise RuntimeError(f"需要安装字体 {face}")
    f = sk.Font(family, size)
    f.setSubpixel(True)
    f.setLinearMetrics(True)
    f.setHinting(sk.FontHinting.kNone)
    return f


def text(c, s, x, y, size, color, face=CN, weight=900, align=0, alpha=1):
    f = font(size, face, weight)
    w = f.measureText(s)
    center = size * 0.35 if face == CN else f.getMetrics().fCapHeight / 2
    c.drawString(s, x - align * w, y + center, f, ink(color, alpha))
    return w


def small(c, s, x, y, color, align=0, size=27):
    return text(c, s, x, y, size, color, MONO, 500, align)


def reveal(c, s, x, y, size, color, t, face=CN, align=0):
    # 逐字从同一条裁切线后升起，长句只拉开很短的间隔。
    f = font(size, face, 900)
    x -= align * f.measureText(s)
    with at(c):
        c.clipRect(RECT(-1200, y - 0.66 * size, 4300, 1.27 * size))
        for i, ch in enumerate(s):
            u = t - i * min(0.075, 0.36 / len(s))
            x += text(c, ch, x, y + size * 1.26 * (1 - snap(u, 0, 0.69)), size, color, face)


def brand(c, x, y, h, color):
    c.drawImageRect(LOGO, RECT(x - 0.12 * h, y - 0.62 * h, h * 1.24, h * 1.24), SAMPLE)
    text(c, "说吧!", x + 1.23 * h, y, h * 0.81, color)


def arrow(c, x, y, length, color, angle=0):
    with at(c, x, y, length / 100, angle):
        line(c, -45, 0, 90, 0, color, 10)
        for direction in (-1, 1):
            line(c, 45, 0, -36, direction * 36, color, 10)


def cross(c, x, y, color, radius=11):
    line(c, x - radius, y, radius * 2, 0, color)
    line(c, x, y - radius, 0, radius * 2, color)


def wave(c, b, x, y, width, height, color, count=19):
    step = width / count
    for i in range(count):
        u = i / (count - 1)
        h = 0.51 + 0.28 * sin(i * 1.74 - b * 3.7) + 0.19 * cos(i * 0.34 + b * 1.64)
        h = step * 0.42 + h * height * (0.18 + 0.82 * sin(pi * u))
        box(c, x + (i + 0.27) * step, y - h / 2, 0.46 * step, h, color, 0.23 * step)


def timecode(c, b, x, y, color):
    frame = int(b * BEAT * FPS)
    small(c, f"00:{frame // FPS:02d}:{frame % FPS:02d}", x, y, color, 1)


def tag(c, s, x, y, color, bg):
    w = font(36, CN, 700).measureText(s)
    box(c, x, y - 34, w + 68, 68, bg, 9)
    text(c, s, x + 34, y, 36, color, weight=700)


def keyframe(c, b, x, y, zoom, angles, key=None):
    c.drawImage(sculpture(b, x, y, zoom, angles, key), 0, 0)


def heading(c, b, cover=False):
    # 画面只有数字资产和项目图标，浅色版同时作为 README 封面。
    c.clear(0xFF000000 | PAPER)
    k = 1 if cover else snap(b, 4, 4.72)
    x = 111 if cover else 105
    brand(c, x, 108, 72, INK)
    with at(c, x, 0):
        c.skew(-0.065, 0)
        reveal(c, "VIBE", 19, 325, 295, BLUE, b - 4, BOLD)
        reveal(c, "CODING", 28, 622, 292, INK, b - 4.13, BOLD)
    z = 360 if cover else 346 + 126 * (1 - k) + 14 * sin(b * 1.6)
    keyframe(c, b, 1431 + (1 - k) * 250, 542, z, (0.55, 0.47 + 0.17 * sin(b), -0.61 + 0.21 * b))
    with at(c, 689, 320 + 340 * (1 - k), 0.92 + 0.08 * k, -8):
        box(c, -21, -66, 626, 132, LIME, 5)
        text(c, "开口写提示词", 7, -2, 77, INK)
        arrow(c, 541, 0, 73, INK, -45)
    if cover:
        box(c, 110, 837, 382, 96, INK, 48)
        c.drawPath(sk.Path().moveTo(156, 864).lineTo(156, 906).lineTo(189, 885).close(), ink(LIME))
        text(c, "播放短片", 215, 884, 37, WHITE, weight=700)
        small(c, "0:30", 458, 883, WHITE, 1, 34)
        text(c, "桌面 AI 语音输入", 544, 884, 42, INK, weight=700)
    else:
        wave(c, b, 110, 922, 176, 72, BLUE)
        text(c, "桌面 AI 语音输入", 316, 920, 46, INK, weight=700)
    for dx in (0, 1):
        cross(c, 1806, 100 + dx * 880, INK)


def opening(c, b):
    if b < 4:
        k = ease(b, -0.4, 1.42)
        c.clear(0xFF000000 | INK)
        keyframe(
            c,
            b,
            1360 + 380 * (1 - k),
            546,
            366 + 770 * (1 - k) + 20 * cos(3 * b),
            (0.42 + 0.25 * sin(b), 0.92 - b * 0.14, 0.4 + 0.19 * b),
        )
        brand(c, 116, 117, 75, WHITE)
        reveal(c, "让声音", 102, 428, 196, WHITE, b - 0.62)
        reveal(c, "看得见", 102, 664, 211, LIME, b - 1.38)
        with at(c, 116, 940, snap(b, 0.57, 1.18)):
            wave(c, b, 0, 0, 225, 78, LIME)
        text(c, "桌面 AI 语音输入", 387, 938, 42, PAPER, weight=500, alpha=ease(b, 0.75, 1.22))
    elif b < 7.25:
        heading(c, b)
    else:
        c.clear(0xFF000000 | PAPER)
        press = ease(b, 7.78, 8.04) - ease(b, 8.14, 8.6)
        keyframe(
            c,
            b,
            1170,
            479,
            399 + 122 * snap(b, 7.25, 8.14) + 370 * ease(b, 9.36, 10),
            (0.65 - 0.11 * (b - 7), 0.09, -0.3 + 0.07 * (b - 7)),
            0.19 * press,
        )
        with at(c, 451, 876, 0.84 + 0.16 * snap(b, 7.6, 8.25)):
            box(c, -310, -74, 620, 148, INK, 74)
            wave(c, b, -256, 0, 170, 98, LIME, 13)
            text(c, "一键听写", -35, -2, 68, WHITE)


def editor(c, b):
    c.clear(0xFF000000 | INK)
    snippets = [
        "import * as THREE from 'three';",
        "const clock = new THREE.Clock();",
        "export function draw(fft: Uint8Array) {",
        "  const bass = fft[0] / 255;",
        f"  const {SCALE_LINE};",
        "  group.scale.setScalar(scale);",
        "  group.rotation.z = clock.getElapsedTime();",
        "  renderer.render(scene, camera);",
        "}",
    ]
    with at(c, 0, 124 - (b * 19) % 86):
        for i in range(13):
            s = snippets[(i + int(b * 19 / 86)) % len(snippets)]
            text(c, s, 90, i * 86, 55, 0x95A6DE, MONO, 500, alpha=0.085)


def listening(c, b, x, y, scale=1):
    with at(c, x, y, scale):
        box(c, -148, -48, 296, 96, PAPER, 48)
        wave(c, b, -115, 0, 230, 68, INK, 15)


def dictate(c, b):
    editor(c, b)
    done = ease(b, 16.16, 17.16)
    zoom = 1 + 0.024 * (b - 10) + 0.062 * done
    with at(c, 960, 540, zoom):
        c.drawCircle(-702, -307, 10, ink(LIME))
        text(c, "语音听写" if b < 14.45 else "智能润色", -666, -307, 39, PAPER, weight=700)
        text(c, "AI 编程助手", 697, -307, 36, GRAY, weight=500, align=1)
        line(c, -702, -249, 1404, 0, GRAY, alpha=0.36)
        words = [
            ("用 ", 10.05),
            ("Three.js ", 10.49),
            ("做个", 11.73),
            ("波形，", 12.4),
            ("不对，", 13.7),
            ("做个", 14.56),
            ("圆环", 15.2),
            ("。", 16.1),
        ]
        start = -694 + done * 162
        remove = ease(b, 15.95, 16.49)
        align = ease(b, 16.15, 16.85)
        join = ease(b, 16.65, 17.2)
        strike = ease(b, 14.4, 15.52)
        for i, (word, t) in enumerate(words):
            cancel = 2 <= i < 5
            a = snap(b, t, t + 0.39)
            color = LIME if i in (1, 6) else WHITE
            if cancel and b > 14.45:
                color = GRAY
            if i == 4:
                start = -694 + font(107, CN, 700).measureText("用 Three.js ") * align + 162 * done
            y = (-72 if i < 4 else 103) * (1 - join)
            size = 107
            w = text(
                c,
                word,
                start,
                y + 33 * (1 - a),
                size,
                color,
                weight=700,
                alpha=a * (1 - remove if cancel else 1),
            )
            if cancel and strike:
                box(c, start, y - 4, w * strike, 9, 0xFF5840, 4, 1 - remove)
            start += w * (1 - remove if cancel else 1)
        listening(c, b, 0, 290, 1 - 0.25 * done)


def dictionary(c, b):
    c.clear(0xFF000000 | BLUE)
    with at(c, 0, 0, 1, -6):
        labels = ["Node.js", "GitHub", "TypeScript", "Three.js", "WebGL", "React", "Tailwind"]
        line_y = 710
        travel = 408 * (1 - snap(b, 18, 20.45)) - 9 * ease(b, 21, 22)
        for i, s in enumerate(labels):
            y = line_y + (i - 3) * 222 + travel
            color = LIME if i == 3 else WHITE
            text(c, s, 1430, y, 155, color, LATIN, 900, 0.5, 1 if i == 3 else 0.21)
        box(c, 911, line_y - 107, 1018, 222, LIME, 12, edge=5)
    brand(c, 114, 114, 73, WHITE)
    reveal(c, "热词词库", 98, 449, 160, WHITE, b - 18)
    reveal(c, "记住你的术语", 105, 626, 99, LIME, b - 18.4)
    arrow(c, 198, 919, 145, WHITE)


def edit(c, b):
    editor(c, b)
    selected = ease(b, 22.1, 23.08)
    replace = ease(b, 28.33, 28.97)
    push = ease(b, 30, 31.57)
    with at(c, 960 - 600 * push, 540 - 58 * push, 1 + 0.02 * (b - 22) + push):
        reveal(c, "选中" if b < 24 else "开口改写", 0, -277, 118, LIME, b - (22 if b < 24 else 24), align=0.5)
        box(c, -746, -128, 1492, 268, PAPER, 31)
        text(c, "＋    Agent", -680, 70, 37, INK, weight=700)
        tag(c, "Three.js", -407, 72, INK, 0xDCE2ED)
        box(c, 581, 10, 114, 105, BLUE, 22)
        arrow(c, 638, 62, 58, WHITE, -90)
        old = "用 Three.js 做个圆环。"
        width = font(68, CN, 700).measureText(old)
        box(c, -694, -87, width * selected, 93, 0xA5C5FF, 6, 1 - replace)
        text(c, old, -694, -44 - 22 * replace, 68, INK, weight=700, alpha=1 - replace)
        if replace:
            text(
                c,
                "用 Three.js 做一个随鼓点跳动的银色圆环。",
                -694,
                -44 + 56 * (1 - replace),
                62,
                INK,
                weight=700,
                alpha=replace,
            )
        if b < 24:
            x = -695 + width * selected
            for y in (-80, -6):
                line(c, x - 12, y, 24, 0, BLUE, 5)
            line(c, x, -80, 0, 74, BLUE, 5)
        elif b < 28.94:
            k = snap(b, 24, 24.38) * (1 - ease(b, 28.62, 28.94))
            with at(c, 0, 266, k):
                wave(c, b, -374, 0, 173, 85, LIME, 15)
                text(
                    c,
                    "银色的，跟着鼓点跳。"[: round(10 * ramp(b, 24.45, 28.5))],
                    -150,
                    0,
                    56,
                    WHITE,
                    weight=700,
                )
        else:
            k = ease(b, 28.94, 29.93)
            with at(c, 275 + 365 * k, 247 - 178 * k, 1 - 0.2 * sin(pi * ramp(b, 29.85, 30.32))):
                p = sk.Path().moveTo(0, 0).lineTo(4, 83).lineTo(29, 63).lineTo(45, 96)
                p.lineTo(62, 88).lineTo(45, 54).lineTo(78, 52).close()
                outline = ink(INK)
                outline.setStyle(sk.Paint.kStroke_Style)
                outline.setStrokeWidth(8)
                c.drawPath(p, outline)
                c.drawPath(p, ink(LIME))


def performance(c, b):
    c.clear(0xFF000000 | INK)
    # 镜头沿着节奏由大特写拉到正面，最后把动画放进教程的双语字幕轨道。
    if b < 38:
        u = snap(b, 31.95, 33.76)
        slide = ease(b, 34.48, 35.72)
        size = 322 + 735 * (1 - u) - 84 * slide + 30 * pulse(b)
        x = 960 + 330 * (1 - u) + 520 * slide
        angles = (1.24 - 0.88 * u + sin(b * 1.9) * 0.19, 0.43 * cos(b * 0.91), b * 0.32)
        for i in range(160):
            a = i * pi / 80
            r = 477 - 91 * slide
            m = 21 if i % 10 == 0 else 6
            line(c, x + r * cos(a), 540 + r * sin(a), m * cos(a), m * sin(a), GRAY, 2, 0.58)
        keyframe(c, b, x, 540, size, angles)
        if slide:
            with at(c, -1080 * (1 - slide), 0):
                small(c, "ring.ts", 106, 382, GRAY, size=42)
                box(c, 100, 480, 940, 130, 0x252933, 18)
                small(c, SCALE_LINE[: round(22 * ramp(b, 35.02, 36.17))], 151, 543, LIME, size=57)
                small(
                    c,
                    "group.scale.setScalar(scale)"[: round(28 * ramp(b, 36.17, 37.16))],
                    111,
                    708,
                    PAPER,
                    size=46,
                )
        with at(c, 0, -210 * (1 - u)):
            text(c, "AI 编程助手", 90, 103, 40, WHITE, CN, 700)
            text(c, "效果预览", 90, 166, 38, LIME, weight=700)
            timecode(c, b, 1826, 106, GRAY)
        with at(c, 0, 160 * (1 - u)):
            wave(c, b, 92, 963, 265, 85, LIME, 27)
            for i in range(4):
                box(c, 1630 + 48 * i, 939, 37, 35, LIME if i <= int(b) % 4 else 0x363945)
    else:
        k = snap(b, 44, 44.82)
        size = 280 - 50 * k
        keyframe(
            c,
            b,
            960 + 520 * (1 - k),
            385 + 176 * (1 - k),
            size,
            (0.24 + 0.3 * cos(b * 0.82), 0.31 * sin(b), 0.7 + b * 0.16),
        )
        tag(c, "实时双语字幕", 96, 105, INK, LIME)
        timecode(c, b, 1820, 108, WHITE)
        for i, (s, t) in enumerate([("The ring moves to the beat.", 44.33), ("圆环随鼓点跳动。", 45.12)]):
            y = 788 + 96 * i
            box(c, 365, y - 40, 1190, 82, 0x242732, 14, snap(b, t, t + 0.4))
            chars = round(ramp(b, t, t + 1.67) * len(s))
            text(c, s[:chars], 960, y, 55, WHITE if not i else LIME, CN, 700, 0.5)
        box(c, 96, 979, 1728, 6, 0x424653, 3)
        box(c, 96, 979, 1728 * (0.29 + 0.044 * (b - 44)), 6, LIME, 3)


def ask(c, b):
    c.clear(0xFF000000 | PAPER)
    keyframe(c, b, 1480, 561, 280 + 22 * pulse(b), (0.5, 0.49, -0.17 * b))
    brand(c, 105, 112, 68, INK)
    reveal(c, "看屏问答", 91, 326, 147, INK, b - 38)
    box(c, 100, 480, 940, 130, INK, 18)
    small(c, SCALE_LINE, 151, 543, LIME, size=57)
    line(c, 140, 618, 0, 89, INK, 3)
    line(c, 140, 707, 65, 0, INK, 3)
    wave(c, b, 225, 709, 112, 63, BLUE, 13)
    text(c, "这行代码做什么？", 377, 709, 56, INK, weight=700)
    k = snap(b, 40.82, 41.6)
    if k:
        with at(c, 100, 863 + 64 * (1 - k), k):
            box(c, 0, -70, 961, 140, BLUE, 22)
            text(c, "低音越强，圆环就越大。", 50, -2, 66, WHITE, weight=700)


def timeline(c, b):
    c.clear(0xFF000000 | PAPER)
    reveal(c, "波形校对", 98, 211, 158, INK, b - 50)
    rise = snap(b, 50, 50.85)
    with at(c, 0, 530 + 500 * (1 - rise)):
        box(c, 0, -136, 1920, 272, INK)
        with at(c, -(b - 50) * 74, 0):
            for i in range(310):
                h = 10 + 197 * abs(sin(i * 0.157) * cos(i * 2.1) * sin(i * 0.061))
                box(c, i * 8, -h / 2, 5, h, LIME if i * 8 < 1190 else GRAY, 2)
            for x, w, s in [
                (124, 518, "声音变成图形。"),
                (656, 664, "圆环随鼓点跳动。"),
                (1334, 580, "试着加快节奏。"),
            ]:
                active = x == 656
                box(c, x, 155, w, 130, BLUE if active else 0xDCE1EA, 15)
                text(c, s, x + 48, 219, 49, WHITE if active else INK, weight=700)
        point = 1190 - (b - 50) * 74
        box(c, point - 2, -174, 4, 488, BLUE)
        box(c, point - 12, -177, 24, 26, BLUE, 3)
    if b > 52.1:
        for i, s in enumerate(["SRT", "VTT"]):
            t = snap(b, 52.13 + i * 0.59, 52.98 + i * 0.59)
            with at(c, 1234 + i * 344, 213 + 66 * (1 - t), t, -6 + i * 9):
                box(c, -155, -88, 310, 176, BLUE if not i else LIME, 16)
                text(c, s, -119, 0, 112, WHITE if not i else INK, BOLD)
                arrow(c, 95, 1, 64, WHITE if not i else INK, -90)
    text(c, "导出字幕", 1790, 958, 44, INK, weight=700, align=1)


def local(c, b):
    c.clear(0xFF000000 | INK)
    k = snap(b, 56, 57.24)
    with at(c, 891 + 1120 * (1 - k), 176 - 13 * (b - 56), 0.81):
        c.clipRRect(sk.RRect.MakeRectXY(RECT(0, 0, 1937, 1280), 26, 26), True)
        c.drawImageRect(MODELS, RECT(0, 0, 1937, 1280), SAMPLE)
    brand(c, 104, 115, 72, WHITE)
    reveal(c, "断网照用", 94, 368, 164, LIME, b - 56.2)
    text(c, "下载本地模型后", 104, 519, 52, WHITE, weight=500)
    for i, (name, role) in enumerate([("Qwen3-ASR", "本地识别"), ("SayIt-Polish", "本地润色")]):
        start = 56.4 + 1.13 * i
        u = snap(b, start, start + 0.97)
        with at(c, 70 - 1070 * (1 - u), 702 + i * 158):
            box(c, 0, -67, 977, 134, BLUE if not i else LIME, 16)
            color = WHITE if not i else INK
            text(c, name, 46, 0, 68, color, LATIN, 700)
            text(c, role, 908, 0, 49, color, weight=700, align=1)
            arrow(c, 570, 0, 61, color)


def providers(c, b):
    c.clear(0xFF000000 | LIME)
    reveal(c, "在线模型，随你选", 960, 267, 128, INK, b - 62, align=0.5)
    k = snap(b, 62, 63.55)
    with at(c, 960, 650 - 46 * k, 1, -6):
        for j, row in enumerate(
            [
                ["OpenAI", "DeepSeek", "Claude", "Gemini", "Kimi"],
                ["Kimi", "MiniMax", "Qwen", "GLM", "OpenAI", "Groq"],
            ]
        ):
            x = -1460 + (1 - 2 * j) * (355 * (1 - k) + 62 * (b - 63))
            for s in row:
                w = font(90, LATIN, 700).measureText(s) + 132
                box(c, x, j * 218, w, 193, INK if not j else WHITE, 96)
                text(c, s, x + 66, j * 218 + 94, 90, WHITE if not j else INK, LATIN, 700)
                x += w + 21


def outro(c, b):
    c.clear(0xFF000000 | PAPER)
    k = ease(b, 65.88, 67.08)
    if k < 1:
        keyframe(c, b, 960, 510, 465 + 1640 * k, (0.13, 0.17, 0.31 * b))
    with at(c, 960, 449, 0.58 + 0.42 * snap(b, 66.3, 67.1)):
        brand(c, -407, 0, 255, INK)
    reveal(c, "说了，就写好了", 960, 729, 89, INK, b - 66.98, align=0.5)
    text(
        c,
        "免费开源    /    Windows  +  macOS",
        960,
        903,
        46,
        BLUE,
        weight=700,
        align=0.5,
        alpha=ease(b, 67.65, 68.58),
    )
    for x in (-50, 1510):
        with at(c, x, 448):
            c.skew(-0.2, 0)
            with at(c, 230, 0, snap(b, 66.5, 67.37)):
                wave(c, b, -230, 0, 460, 246, BLUE, 19)


def frame(b):
    surface = sk.Surface.MakeRaster(
        sk.ImageInfo.Make(1920, 1080, sk.kBGRA_8888_ColorType, sk.kPremul_AlphaType)
    )
    c = surface.getCanvas()
    for end, draw in [
        (10, opening),
        (18, dictate),
        (22, dictionary),
        (31.33, edit),
        (38, performance),
        (44, ask),
        (50, performance),
        (56, timeline),
        (62, local),
        (66, providers),
        (72, outro),
    ]:
        if b < end:
            draw(c, b)
            break
    # 在发送箭头的方向上擦入预览，切点对齐配乐留白。
    if 30.6 < b < 32:
        with at(c, 960, 540):
            c.skew(-0.24, 0)
            x = 2400 * (2 * ease(b, 30.65, 32) - 1)
            box(c, x - 1190, -544, 2380, 1088, BLUE)
            arrow(c, x, 0, 570, LIME, -45)
    return surface.makeImageSnapshot()


def poster():
    surface = sk.Surface(1920, 1080)
    heading(surface.getCanvas(), 5.42, True)
    return surface.makeImageSnapshot()


def render():
    tmp = ROOT / ".local/tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=tmp) as work:
        audio = Path(work) / "score.wav"
        write_score(audio)
        movie = Path(work) / "say-it.mp4"
        command = [
            "ffmpeg",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s",
            "1920x1080",
            "-r",
            str(FPS),
            "-i",
            "pipe:0",
            "-i",
            str(audio),
            "-vf",
            "scale=out_color_matrix=bt709,format=yuv420p",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-c:v",
            "libx264",
            "-crf",
            "18",
            "-preset",
            "medium",
            "-maxrate",
            "8000k",
            "-bufsize",
            "9600k",
            "-g",
            "120",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
            str(movie),
        ]
        with subprocess.Popen(command, stdin=subprocess.PIPE) as encoder:
            for i in range(round(72 * BEAT * FPS)):
                encoder.stdin.write(frame(i / (FPS * BEAT)).tobytes())
            encoder.stdin.close()
            if encoder.wait():
                raise subprocess.CalledProcessError(encoder.returncode, command)
        cover = Path(work) / "say-it-cover.png"
        poster().resize(1600, 900, sk.SamplingOptions(sk.CubicResampler.Mitchell())).save(str(cover))
        movie.replace(MEDIA / movie.name)
        cover.replace(MEDIA / cover.name)


if __name__ == "__main__":
    render()
