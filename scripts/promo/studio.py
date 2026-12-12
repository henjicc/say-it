"""离屏渲染三维声谱和快捷键，输出带预乘透明通道的图层。"""

from functools import cache
from math import exp
from pathlib import Path

import moderngl as gl
import skia as sk


def key_atlas():
    surface = sk.Surface(2560, 1280)
    c = surface.getCanvas()
    c.clear(sk.ColorBLACK)
    f = sk.Font(sk.Typeface.MakeFromName("Inter", sk.FontStyle.Bold()), 66)
    p = sk.Paint(Color=sk.ColorWHITE, AntiAlias=True)
    for i, row in enumerate(
        ["Esc 1 2 3 4", "Tab Q W E R", "Caps_Lock A S D F", "Shift Z X C V", "Ctrl Fn Alt Cmd Opt"]
    ):
        for j, key in enumerate(row.split()):
            text = key.replace("_", " ")
            c.drawString(text, j * 512 + 256 - f.measureText(text) / 2, (4 - i) * 256 + 151, f, p)
    return surface.makeImageSnapshot().tobytes()


@cache
def scene():
    ctx = gl.create_standalone_context(require=430)
    program = ctx.program(
        vertex_shader="""#version 430
        void main() {
            gl_Position = vec4(gl_VertexID == 1 ? 3. : -1., gl_VertexID == 2 ? 3. : -1., 0., 1.);
        }""",
        fragment_shader=Path(__file__).with_suffix(".frag").read_text(encoding="utf8"),
    )
    texture = ctx.texture((2560, 1280), 4, key_atlas())
    texture.build_mipmaps()
    texture.use()
    return program, ctx.vertex_array(program, []), ctx.simple_framebuffer((1920, 1080), components=4)


def pulse(b):
    phase = b % 1
    return max(exp(-5 * phase), exp(39 * (phase - 1)))


def sculpture(b, x, y, size, angles, key=None):
    program, mesh, target = scene()
    target.use()
    program["center"].value = (x, y)
    program["zoom"].value = size
    program["beat"].value = b
    program["turn"].value = angles
    program["pulse"].value = pulse(b)
    program["keyboard"].value = int(key is not None)
    program["keyDepth"].value = key or 0
    mesh.render(vertices=3)
    return sk.Image.frombytes(
        target.read(components=4), (1920, 1080), sk.kRGBA_8888_ColorType, sk.kPremul_AlphaType
    )
