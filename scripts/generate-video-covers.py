#!/usr/bin/env python3
"""为多语言 README 生成带轻柔焦暗幕与半透明毛玻璃播放按钮的视频封面图。

基于现有封面原图叠加轻度柔焦暗幕、半透明磨砂玻璃播放键与多语言加粗引导文案，支持按语言扩展。
示例：
    python scripts/generate-video-covers.py --out-dir docs/images
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from io import BytesIO
import math
from pathlib import Path
import sys
import urllib.request
from PIL import Image, ImageDraw, ImageEnhance, ImageFilter, ImageFont

DEFAULT_SOURCE_URL = (
    "https://i2.hdslb.com/bfs/archive/679d729f7e22fb0ed2cc98b09320c97477e43117.jpg"
)
DEFAULT_WIDTH = 1600
DEFAULT_HEIGHT = 900


@dataclass(frozen=True)
class LocaleSpec:
    label: str
    output: str
    font_candidates: tuple[str, ...]
    font_size_ratio: float
    letter_spacing_ratio: float
    source: str | None = None


# 新增语言只需在此处追加配置；若某语言有独立视频底图，可填写 `source`。
LOCALE_SPECS: dict[str, LocaleSpec] = {
    "zh": LocaleSpec(
        label="点击观看视频介绍",
        output="video-cover-zh.jpg",
        font_candidates=(
            "HarmonyOS_Sans_SC_Bold.ttf",
            "HarmonyOS_Sans_SC_Black.ttf",
            "PingFang Bold.ttf",
            "SourceHanSansCN-Bold.otf",
            "MiSans-Bold.ttf",
            "msyhbd.ttc",
        ),
        font_size_ratio=0.044,
        letter_spacing_ratio=0.08,
    ),
    "en": LocaleSpec(
        label="Watch Video Introduction",
        output="video-cover-en.jpg",
        font_candidates=(
            "HarmonyOS_Sans_Bold.ttf",
            "HarmonyOS_Sans_SC_Bold.ttf",
            "Inter-Bold-4.otf",
            "Inter-SemiBold.ttf",
            "segoeuib.ttf",
            "SFNS.ttf",
            "HelveticaNeue.ttc",
        ),
        font_size_ratio=0.041,
        letter_spacing_ratio=0.02,
    ),
}


def font_search_dirs() -> list[Path]:
    home = Path.home()
    candidates = [
        Path("C:/Windows/Fonts"),
        home / "AppData/Local/Microsoft/Windows/Fonts",
        Path("/System/Library/Fonts"),
        Path("/Library/Fonts"),
        home / "Library/Fonts",
        Path("/usr/share/fonts"),
        home / ".local/share/fonts",
    ]
    return [p for p in candidates if p.exists()]


def resolve_font(candidates: tuple[str, ...], size: int) -> ImageFont.FreeTypeFont:
    dirs = font_search_dirs()
    for name in candidates:
        for directory in dirs:
            direct = directory / name
            if direct.is_file():
                return ImageFont.truetype(str(direct), size=size)
    raise RuntimeError(f"未找到可用字体，候选列表：{', '.join(candidates)}")


def load_source_image(source: str) -> Image.Image:
    if source.startswith(("http://", "https://")):
        req = urllib.request.Request(
            source,
            headers={
                "User-Agent": "Mozilla/5.0",
                "Referer": "https://www.bilibili.com/",
            },
        )
        with urllib.request.urlopen(req, timeout=30) as resp:
            return Image.open(BytesIO(resp.read())).convert("RGB")
    return Image.open(source).convert("RGB")


def fit_cover(image: Image.Image, width: int, height: int) -> Image.Image:
    src_w, src_h = image.size
    target_ratio = width / height
    src_ratio = src_w / src_h
    if abs(src_ratio - target_ratio) > 1e-4:
        if src_ratio > target_ratio:
            new_w = round(src_h * target_ratio)
            left = (src_w - new_w) // 2
            image = image.crop((left, 0, left + new_w, src_h))
        else:
            new_h = round(src_w / target_ratio)
            top = (src_h - new_h) // 2
            image = image.crop((0, top, src_w, top + new_h))
    return image.resize((width, height), Image.Resampling.LANCZOS)


def make_vignette_mask(
    width: int,
    height: int,
    center_alpha: float,
    edge_alpha: float,
    power: float = 1.75,
) -> Image.Image:
    """生成由中心向四角平滑过渡的暗角蒙版。"""
    grid_w, grid_h = 320, 180
    cx, cy = grid_w / 2.0, grid_h / 2.0
    max_r = math.hypot(cx, cy)
    data = bytearray(grid_w * grid_h)
    idx = 0
    for y in range(grid_h):
        dy = y - cy
        dy2 = dy * dy
        for x in range(grid_w):
            dx = x - cx
            t = min(1.0, math.sqrt(dx * dx + dy2) / max_r) ** power
            alpha = center_alpha + (edge_alpha - center_alpha) * t
            data[idx] = max(0, min(255, round(alpha * 255)))
            idx += 1
    small = Image.frombytes("L", (grid_w, grid_h), bytes(data))
    return small.resize((width, height), Image.Resampling.BICUBIC)


def draw_rounded_triangle(
    draw: ImageDraw.ImageDraw,
    vertices: list[tuple[float, float]],
    corner_radius: float,
    fill: tuple[int, int, int, int],
) -> None:
    """绘制带圆角的实心三角形，使播放图标饱满柔和。"""
    n = len(vertices)
    polygon_pts: list[tuple[float, float]] = []
    arc_steps = 12

    for i in range(n):
        p_prev = vertices[(i - 1) % n]
        p_curr = vertices[i]
        p_next = vertices[(i + 1) % n]

        v1x, v1y = p_prev[0] - p_curr[0], p_prev[1] - p_curr[1]
        v2x, v2y = p_next[0] - p_curr[0], p_next[1] - p_curr[1]
        l1 = math.hypot(v1x, v1y)
        l2 = math.hypot(v2x, v2y)
        u1x, u1y = v1x / l1, v1y / l1
        u2x, u2y = v2x / l2, v2y / l2

        dot = max(-1.0, min(1.0, u1x * u2x + u1y * u2y))
        half_angle = math.acos(dot) / 2.0
        dist_along_edge = corner_radius / math.tan(half_angle)

        t1 = (p_curr[0] + u1x * dist_along_edge, p_curr[1] + u1y * dist_along_edge)
        t2 = (p_curr[0] + u2x * dist_along_edge, p_curr[1] + u2y * dist_along_edge)

        bx, by = u1x + u2x, u1y + u2y
        bl = math.hypot(bx, by)
        center_dist = corner_radius / math.sin(half_angle)
        arc_cx = p_curr[0] + (bx / bl) * center_dist
        arc_cy = p_curr[1] + (by / bl) * center_dist

        a1 = math.atan2(t1[1] - arc_cy, t1[0] - arc_cx)
        a2 = math.atan2(t2[1] - arc_cy, t2[0] - arc_cx)
        delta = a2 - a1
        while delta <= -math.pi:
            delta += 2 * math.pi
        while delta > math.pi:
            delta -= 2 * math.pi

        for s in range(arc_steps + 1):
            ang = a1 + delta * (s / arc_steps)
            polygon_pts.append(
                (arc_cx + math.cos(ang) * corner_radius, arc_cy + math.sin(ang) * corner_radius)
            )

    draw.polygon(polygon_pts, fill=fill)


def measure_tracked_text(
    text: str, font: ImageFont.FreeTypeFont, spacing: float
) -> tuple[float, float, float]:
    total_w = 0.0
    min_top = 1e9
    max_bottom = -1e9
    for idx, ch in enumerate(text):
        bbox = font.getbbox(ch)
        adv = font.getlength(ch)
        total_w += adv
        if idx < len(text) - 1:
            total_w += spacing
        if bbox:
            min_top = min(min_top, bbox[1])
            max_bottom = max(max_bottom, bbox[3])
    if min_top > max_bottom:
        min_top, max_bottom = 0.0, 0.0
    return total_w, min_top, max_bottom - min_top


def draw_tracked_text(
    draw: ImageDraw.ImageDraw,
    text: str,
    center_x: float,
    center_y: float,
    font: ImageFont.FreeTypeFont,
    spacing: float,
    fill: tuple[int, int, int, int],
) -> None:
    total_w, min_top, ink_h = measure_tracked_text(text, font, spacing)
    x = center_x - total_w / 2.0
    y = center_y - ink_h / 2.0 - min_top
    for idx, ch in enumerate(text):
        draw.text((x, y), ch, font=font, fill=fill)
        x += font.getlength(ch) + (spacing if idx < len(text) - 1 else 0.0)


def render_cover(
    source_image: Image.Image,
    spec: LocaleSpec,
    width: int = DEFAULT_WIDTH,
    height: int = DEFAULT_HEIGHT,
) -> Image.Image:
    fitted = fit_cover(source_image, width, height)
    # 适度提升饱和度，避免叠暗幕后原图品牌蓝显得发灰
    vivid = ImageEnhance.Color(fitted).enhance(1.18).convert("RGBA")
    cx, cy = width / 2.0, height / 2.0

    # 1. 轻度柔焦暗幕：保留底图文字可辨识度，同时把背景自然推后一层景深
    blurred_bg = vivid.filter(ImageFilter.GaussianBlur(radius=width * 0.0025))
    scrim_color = Image.new("RGBA", (width, height), (8, 13, 25, 255))
    vignette_mask = make_vignette_mask(width, height, center_alpha=0.46, edge_alpha=0.62, power=1.75)
    canvas = Image.composite(scrim_color, blurred_bg, vignette_mask)

    # 2. 使用与具体语言字高解耦的统一垂直居中锚点，确保切换语言时按钮与文字垂直位置严格对齐
    btn_radius = height * 0.094  # 直径 ~169px @ 900h
    gap = height * 0.044
    slot_text_h = height * 0.038
    group_h = btn_radius * 2 + gap + slot_text_h
    play_cy = cy - group_h / 2.0 + btn_radius
    label_cy = play_cy + btn_radius + gap + slot_text_h / 2.0

    font_size = round(height * spec.font_size_ratio)
    font = resolve_font(spec.font_candidates, font_size)
    spacing = font_size * spec.letter_spacing_ratio

    ss = 4
    sw, sh = width * ss, height * ss
    r_hi = btn_radius * ss

    # 3. 柔和投影，使半透明毛玻璃按钮自然浮于画面之上
    shadow_layer = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    ImageDraw.Draw(shadow_layer).ellipse(
        (
            cx - btn_radius * 1.02,
            play_cy + height * 0.016 - btn_radius * 1.02,
            cx + btn_radius * 1.02,
            play_cy + height * 0.016 + btn_radius * 1.02,
        ),
        fill=(0, 0, 0, 130),
    )
    shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(radius=height * 0.030))
    canvas = Image.alpha_composite(canvas, shadow_layer)

    # 4. 半透明毛玻璃播放按钮本体（局部更深一档高斯模糊 + 半透明玻璃着色）
    btn_mask_hi = Image.new("L", (sw, sh), 0)
    ImageDraw.Draw(btn_mask_hi).ellipse(
        (cx * ss - r_hi, play_cy * ss - r_hi, cx * ss + r_hi, play_cy * ss + r_hi),
        fill=255,
    )
    btn_mask = btn_mask_hi.resize((width, height), Image.Resampling.LANCZOS)

    glass_backdrop = canvas.filter(ImageFilter.GaussianBlur(radius=width * 0.018))
    glass_tint = Image.new("RGBA", (width, height), (255, 255, 255, 52))
    glass_surface = Image.alpha_composite(glass_backdrop, glass_tint)
    canvas.paste(glass_surface, (0, 0), btn_mask)

    # 5. 超采样绘制玻璃描边与居中纯白圆角播放三角
    fg_hi = Image.new("RGBA", (sw, sh), (0, 0, 0, 0))
    fgd = ImageDraw.Draw(fg_hi)

    fgd.ellipse(
        (cx * ss - r_hi, play_cy * ss - r_hi, cx * ss + r_hi, play_cy * ss + r_hi),
        outline=(255, 255, 255, 138),
        width=round(1.8 * ss),
    )
    r_inner_rim = (btn_radius - 2.2) * ss
    fgd.ellipse(
        (
            cx * ss - r_inner_rim,
            play_cy * ss - r_inner_rim,
            cx * ss + r_inner_rim,
            play_cy * ss + r_inner_rim,
        ),
        outline=(255, 255, 255, 36),
        width=round(1.4 * ss),
    )

    tri_h = btn_radius * 0.82 * ss
    tri_w = tri_h * 0.86
    tri_cx = cx * ss + btn_radius * 0.095 * ss
    tri_cy = play_cy * ss
    vertices = [
        (tri_cx - tri_w * 0.52, tri_cy - tri_h * 0.5),
        (tri_cx - tri_w * 0.52, tri_cy + tri_h * 0.5),
        (tri_cx + tri_w * 0.48, tri_cy),
    ]

    tri_shadow_hi = Image.new("RGBA", (sw, sh), (0, 0, 0, 0))
    draw_rounded_triangle(
        ImageDraw.Draw(tri_shadow_hi),
        [(x, y + 2.5 * ss) for (x, y) in vertices],
        corner_radius=btn_radius * 0.09 * ss,
        fill=(0, 0, 0, 88),
    )
    tri_shadow = tri_shadow_hi.resize((width, height), Image.Resampling.LANCZOS).filter(
        ImageFilter.GaussianBlur(radius=height * 0.009)
    )
    canvas = Image.alpha_composite(canvas, tri_shadow)

    draw_rounded_triangle(
        fgd,
        vertices,
        corner_radius=btn_radius * 0.09 * ss,
        fill=(255, 255, 255, 244),
    )
    canvas = Image.alpha_composite(canvas, fg_hi.resize((width, height), Image.Resampling.LANCZOS))

    # 6. 下方加粗引导文案（扁平纯白 HarmonyOS Sans Bold，无文字阴影）
    text_layer = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    draw_tracked_text(
        ImageDraw.Draw(text_layer),
        spec.label,
        cx,
        label_cy,
        font,
        spacing,
        fill=(255, 255, 255, 250),
    )
    canvas = Image.alpha_composite(canvas, text_layer)

    return canvas.convert("RGB")


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="生成多语言 README 视频封面图")
    parser.add_argument(
        "--source",
        default=DEFAULT_SOURCE_URL,
        help="底图本地路径或 HTTP(S) 图片地址（默认使用现有 B 站宣传片封面）",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path("docs/images"),
        help="输出目录（默认 docs/images）",
    )
    parser.add_argument(
        "--locales",
        nargs="+",
        choices=tuple(LOCALE_SPECS.keys()),
        default=list(LOCALE_SPECS.keys()),
        help="要生成的语言列表（默认全部语言）",
    )
    parser.add_argument("--width", type=int, default=DEFAULT_WIDTH, help="输出宽度")
    parser.add_argument("--height", type=int, default=DEFAULT_HEIGHT, help="输出高度")
    parser.add_argument("--quality", type=int, default=90, help="JPEG 质量（1-95）")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv if argv is not None else sys.argv[1:])
    args.out_dir.mkdir(parents=True, exist_ok=True)
    cache: dict[str, Image.Image] = {}

    for locale in args.locales:
        spec = LOCALE_SPECS[locale]
        src_key = spec.source or args.source
        if src_key not in cache:
            cache[src_key] = load_source_image(src_key)
        rendered = render_cover(
            cache[src_key],
            spec,
            width=args.width,
            height=args.height,
        )
        out_path = args.out_dir / spec.output
        rendered.save(out_path, format="JPEG", quality=args.quality, optimize=True, progressive=True)
        size_kb = out_path.stat().st_size / 1024
        print(f"Generated {out_path} ({args.width}x{args.height}, {size_kb:.1f} KB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
