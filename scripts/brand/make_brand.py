"""rbxport_mø brand graphics, drawn from the fonts so they render the same
everywhere (GitHub, the app, the installer): no font is needed to view them.

    python scripts/brand/make_brand.py

Writes docs/mo/*.svg and public/brand/*.svg. The logo follows the møušn
system: Bitcount Prop Single at weight 370, one red slash at 45° through the
o (centre at x_o + 250, 250 font units; 740 × 75 units).
"""
from __future__ import annotations

import math
import pathlib

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = pathlib.Path(__file__).resolve().parents[2]
FONT = ROOT / "public" / "fonts" / "BitcountPropSingle.ttf"
MONO = ROOT / "public" / "fonts" / "MartianMono.ttf"
OUT_DOCS = ROOT / "docs" / "mo"
OUT_APP = ROOT / "public" / "brand"

BG = "#060607"
SURFACE = "#0D0D0F"
KEY = "#1C1C1F"
LINE = "#1F1F23"
LINE_STRONG = "#2A2A2E"
ORBIT = "#34343A"
TEXT = "#EDECE6"
SUBTLE = "#8A8A86"
SIGNAL = "#E80700"
SIGNAL_HOT = "#FF5A4A"


def instance(path: pathlib.Path, **axes: float) -> TTFont:
    font = TTFont(path)
    if "fvar" in font:
        pins = {a.axisTag: a.defaultValue for a in font["fvar"].axes}
        pins.update(axes)
        font = instancer.instantiateVariableFont(font, pins)
    return font


DISPLAY = instance(FONT, wght=370)
CAPTION = instance(MONO, wght=400, wdth=100) if MONO.exists() else None


def text_paths(font: TTFont, text: str, size: float, x: float, baseline: float, fill: str,
               tracking: float = 0.0) -> tuple[str, list[float], float]:
    """SVG paths for `text` set at `size` px from (x, baseline). Returns the
    markup, the x of each glyph's origin in font units, and the advance in px."""
    glyphs = font.getGlyphSet()
    cmap = font.getBestCmap()
    upm = font["head"].unitsPerEm
    scale = size / upm
    pen_x = 0.0
    origins: list[float] = []
    parts: list[str] = []
    for ch in text:
        name = cmap.get(ord(ch))
        if name is None:
            continue
        origins.append(pen_x)
        svg = SVGPathPen(glyphs)
        glyphs[name].draw(TransformPen(svg, (1, 0, 0, 1, pen_x, 0)))
        d = svg.getCommands()
        if d:
            parts.append(f'<path d="{d}"/>')
        pen_x += glyphs[name].width + tracking * upm
    group = (f'<g fill="{fill}" transform="translate({x:.2f} {baseline:.2f}) scale({scale:.5f} {-scale:.5f})">'
             + "".join(parts) + "</g>")
    return group, origins, pen_x * scale


def slash(x_o_units: float, size: float, x: float, baseline: float, glow: bool) -> str:
    """The møušn slash through an o whose origin is at x_o (font units)."""
    upm = 1000
    s = size / upm
    cx = x + (x_o_units + 250) * s
    cy = baseline - 250 * s
    w, h = 740 * s, 75 * s
    filt = ' filter="url(#glow)"' if glow else ""
    return (f'<rect x="{cx - w / 2:.2f}" y="{cy - h / 2:.2f}" width="{w:.2f}" height="{h:.2f}" fill="{SIGNAL}"'
            f' transform="rotate(-45 {cx:.2f} {cy:.2f})"{filt}/>')


GLOW = (f'<defs><filter id="glow" x="-50%" y="-50%" width="200%" height="200%">'
        f'<feGaussianBlur stdDeviation="{{std}}" result="b"/><feFlood flood-color="{SIGNAL}" flood-opacity=".8"/>'
        f'<feComposite in2="b" operator="in"/><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>'
        f'</filter></defs>')


def word(text: str, slash_at: int, size: float, x: float, baseline: float, fill: str, glow: bool) -> tuple[str, float]:
    group, origins, advance = text_paths(DISPLAY, text, size, x, baseline, fill)
    return group + slash(origins[slash_at], size, x, baseline, glow), advance


def wordmark(text: str, slash_at: int, size: float, caption: str | None, label: str, light: bool = False) -> str:
    fill = "#0B0B0C" if light else TEXT
    pad = size * 0.35
    body, advance = word(text, slash_at, size, pad, pad + size * 0.78, fill, not light)
    width = advance + pad * 2
    height = size * 0.78 + pad * 2
    extra = ""
    if caption and CAPTION is not None:
        cap_size = size * 0.17
        cap, _, _ = text_paths(CAPTION, caption.upper(), cap_size, pad + size * 0.02,
                               pad + size * 0.78 + cap_size * 2.3, SUBTLE, tracking=0.16)
        extra = cap
        height += cap_size * 2.6
    defs = GLOW.replace("{std}", f"{size * 0.012:.2f}") if not light else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:.0f} {height:.0f}" '
            f'width="{width:.0f}" height="{height:.0f}" role="img" aria-label="{label}">'
            f"{defs}{body}{extra}</svg>")


def chamfer(size: float, cut: float) -> str:
    """The møušn cut: two opposite corners at 45° (top right, bottom left)."""
    s, c = size, cut
    return f"M0 0H{s - c}L{s} {c}V{s}H{c}L0 {s - c}Z"


def dotted_ring(cx: float, cy: float, r: float, spacing: float, dot: float, colour: str,
                lit: tuple[float, float] | None = None, lit_colour: str = TEXT) -> str:
    """A groove of dots; `lit` = (from, to) degrees clockwise from 12 o'clock."""
    n = max(12, round(2 * math.pi * r / spacing))
    out = []
    for i in range(n):
        deg = i * 360 / n
        a = math.radians(deg)
        x, y = cx + r * math.sin(a), cy - r * math.cos(a)
        on = lit is not None and lit[0] <= deg <= lit[1]
        out.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{dot:.1f}" fill="{lit_colour if on else colour}"/>')
    return "".join(out)


def app_icon(small: bool = False) -> str:
    """The app icon: a turntable platter in dots, seen from above, with mø on
    its label and a lit arc where the record is playing. `small` is the
    16–32 px version: just mø, which stays legible there."""
    S = 1024
    cut = 150
    parts = [f'<path d="{chamfer(S, cut)}" fill="{BG}"/>',
             f'<path d="{chamfer(S, cut)}" fill="none" stroke="{LINE_STRONG}" stroke-width="6"/>']
    if small:
        size = 600
        body, advance = word("mo", 1, size, 0, 0, TEXT, True)
        x = (S - advance) / 2
        body, _ = word("mo", 1, size, x, S / 2 + size * 0.27, TEXT, True)
        defs = GLOW.replace("{std}", "8")
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {S} {S}" width="{S}" height="{S}">'
                f"{defs}{''.join(parts)}{body}</svg>")
    cx = cy = S / 2
    # The platter: a rim, then grooves of dots towards the label.
    parts.append(f'<circle cx="{cx}" cy="{cy}" r="420" fill="{SURFACE}" stroke="{LINE_STRONG}" stroke-width="5"/>')
    radii = [392, 356, 320, 284, 248, 212]
    for i, r in enumerate(radii):
        if i == 0:
            # The outer groove is the jog ring: lit from the cue mark round to
            # where the track is, the head of it in signal red.
            parts.append(dotted_ring(cx, cy, r, 26, 7.5, ORBIT, lit=(0, 228), lit_colour=TEXT))
            a = math.radians(228)
            parts.append(f'<circle cx="{cx + r * math.sin(a):.1f}" cy="{cy - r * math.cos(a):.1f}" r="11" fill="{SIGNAL}" filter="url(#glow)"/>')
        else:
            parts.append(dotted_ring(cx, cy, r, 24, 5.5 - i * 0.4, ORBIT))
    # The cue mark at twelve o'clock, as on a jog wheel.
    parts.append(f'<rect x="{cx - 7}" y="{cy - 438}" width="14" height="46" fill="{SIGNAL}" filter="url(#glow)"/>')
    # The label, with mø on it.
    parts.append(f'<circle cx="{cx}" cy="{cy}" r="172" fill="{KEY}" stroke="{ORBIT}" stroke-width="4"/>')
    size = 250
    _, advance = word("mo", 1, size, 0, 0, TEXT, True)
    body, _ = word("mo", 1, size, cx - advance / 2, cy + size * 0.27, TEXT, True)
    parts.append(body)
    defs = GLOW.replace("{std}", "6")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {S} {S}" width="{S}" height="{S}">'
            f"{defs}{''.join(parts)}</svg>")


def write(name: str, svg: str, *dirs: pathlib.Path) -> None:
    for d in dirs:
        d.mkdir(parents=True, exist_ok=True)
        (d / name).write_text(svg, encoding="utf-8")
        print(d / name)


if __name__ == "__main__":
    write("rbxport-mo-wordmark.svg", wordmark("rbxport_mo", 9, 160, "the møušn edition of rbxport", "rbxport_mø"), OUT_DOCS, OUT_APP)
    write("rbxport-mo-wordmark-light.svg", wordmark("rbxport_mo", 9, 160, None, "rbxport_mø", light=True), OUT_DOCS)
    write("mousn.svg", wordmark("moušn", 1, 120, None, "møušn"), OUT_DOCS, OUT_APP)
    write("mo-icon.svg", app_icon(), OUT_DOCS, OUT_APP)
    write("mo-icon-small.svg", app_icon(small=True), OUT_DOCS)
