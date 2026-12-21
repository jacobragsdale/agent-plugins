#!/usr/bin/env python3
"""Generate the ten-slide Agent Plugins overview PDF.

Usage:
    uv run --with reportlab python3 scripts/generate_overview_pdf.py
"""

from __future__ import annotations

from pathlib import Path
from typing import Sequence

from reportlab.lib.colors import HexColor, Color
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen.canvas import Canvas

# ---------------------------------------------------------------------------
# Page geometry & typography (matching trellis-overview.pdf 16:10 proportions)
# ---------------------------------------------------------------------------
W = 1120.0
H = 700.0
LEFT = 54.0
RIGHT = 1066.0
CONTENT_W = RIGHT - LEFT

FONT_DIR = Path("/usr/share/fonts/truetype")

# Palette: warm editorial paper + Agent Plugins brand blue (#234689/#345dbb/#6d93db)
BG = HexColor("#fbfcf9")
WHITE = HexColor("#ffffff")
INK = HexColor("#10243e")
DARK_BOX = HexColor("#10243e")
DARK_BOX_ALT = HexColor("#163154")
MUTED = HexColor("#4a5d73")
MUTED_LIGHT = HexColor("#64748b")
RULE = HexColor("#cbd5e1")
RULE_SOFT = HexColor("#dce4ee")

BRAND_DARK = HexColor("#234689")
BRAND_MID = HexColor("#345dbb")
BRAND_LIGHT = HexColor("#6d93db")

BLUE_BG = HexColor("#e8f0fc")
BLUE_BORDER = HexColor("#b8cff2")
BLUE_TEXT = HexColor("#1d4382")

GREEN_BG = HexColor("#e2f4ec")
GREEN_BORDER = HexColor("#b0dcc8")
GREEN_TEXT = HexColor("#0b624b")

TEAL_BG = HexColor("#e4f3f7")
TEAL_BORDER = HexColor("#aed6e0")
TEAL_TEXT = HexColor("#0d5568")

AMBER_BG = HexColor("#fbf0d8")
AMBER_BORDER = HexColor("#e6cb8e")
AMBER_TEXT = HexColor("#875208")

ROSE_BG = HexColor("#fce7e2")
ROSE_BORDER = HexColor("#edb8ac")
ROSE_TEXT = HexColor("#a82a26")

SLATE_BG = HexColor("#f3f6fa")
SLATE_BORDER = HexColor("#cfd9e5")

CODE_TEXT = HexColor("#edf4fa")
CODE_GREEN = HexColor("#7fedca")
CODE_BLUE = HexColor("#9cc6ff")
CODE_AMBER = HexColor("#ffd98a")
CODE_MUTED = HexColor("#94adc6")

SLIDE_TABS = [
    ("01", "Overview"),
    ("02", "How It Works"),
    ("03", "The CLI"),
    ("04", "Discovery"),
    ("05", "Architecture"),
    ("06", "Identity"),
    ("07", "Visibility"),
    ("08", "MCP & Trust"),
    ("09", "Publishing"),
    ("10", "Governance"),
]


def register_fonts() -> None:
    fonts = {
        "Serif": FONT_DIR / "dejavu/DejaVuSerifCondensed.ttf",
        "SerifItalic": FONT_DIR / "dejavu/DejaVuSerifCondensed-Italic.ttf",
        "Sans": FONT_DIR / "lato/Lato-Regular.ttf",
        "SansMed": FONT_DIR / "lato/Lato-Medium.ttf",
        "SansBold": FONT_DIR / "lato/Lato-Bold.ttf",
        "SansHeavy": FONT_DIR / "lato/Lato-Heavy.ttf",
        "Mono": FONT_DIR / "noto/NotoSansMono-Regular.ttf",
        "MonoBold": FONT_DIR / "noto/NotoSansMono-Bold.ttf",
    }
    for name, path in fonts.items():
        if not path.exists():
            raise FileNotFoundError(f"Missing required font: {path}")
        pdfmetrics.registerFont(TTFont(name, str(path)))


# ---------------------------------------------------------------------------
# Drawing primitives
# ---------------------------------------------------------------------------
def rrect(
    c: Canvas,
    x: float,
    y: float,
    w: float,
    h: float,
    r: float = 6.0,
    fill: Color | None = None,
    stroke: Color | None = None,
    lw: float = 1.0,
    dash: Sequence[float] | None = None,
) -> None:
    c.saveState()
    if fill is not None:
        c.setFillColor(fill)
    if stroke is not None:
        c.setStrokeColor(stroke)
        c.setLineWidth(lw)
        if dash:
            c.setDash(list(dash))
    c.roundRect(x, y, w, h, r, stroke=1 if stroke is not None else 0, fill=1 if fill is not None else 0)
    c.restoreState()


def line(
    c: Canvas,
    x1: float,
    y1: float,
    x2: float,
    y2: float,
    color: Color = RULE,
    lw: float = 1.0,
    dash: Sequence[float] | None = None,
) -> None:
    c.saveState()
    c.setStrokeColor(color)
    c.setLineWidth(lw)
    if dash:
        c.setDash(list(dash))
    c.line(x1, y1, x2, y2)
    c.restoreState()


def _draw_arrowhead(c: Canvas, x: float, y: float, dx: float, dy: float, color: Color, head: float) -> None:
    mag = (dx * dx + dy * dy) ** 0.5
    if mag < 1e-6:
        return
    ux, uy = dx / mag, dy / mag
    px, py = -uy, ux
    p = c.beginPath()
    p.moveTo(x, y)
    p.lineTo(x - ux * head + px * head * 0.52, y - uy * head + py * head * 0.52)
    p.lineTo(x - ux * head - px * head * 0.52, y - uy * head - py * head * 0.52)
    p.close()
    c.setFillColor(color)
    c.drawPath(p, stroke=0, fill=1)


def arrow(
    c: Canvas,
    x1: float,
    y1: float,
    x2: float,
    y2: float,
    color: Color = BRAND_DARK,
    lw: float = 1.5,
    head: float = 6.5,
    both: bool = False,
    dash: Sequence[float] | None = None,
) -> None:
    c.saveState()
    dx, dy = x2 - x1, y2 - y1
    mag = (dx * dx + dy * dy) ** 0.5
    if mag < 1e-6:
        c.restoreState()
        return
    ux, uy = dx / mag, dy / mag
    sx = x1 + (ux * (head * 0.75) if both else 0.0)
    sy = y1 + (uy * (head * 0.75) if both else 0.0)
    ex = x2 - ux * (head * 0.75)
    ey = y2 - uy * (head * 0.75)
    c.setStrokeColor(color)
    c.setLineWidth(lw)
    c.setLineCap(1)
    if dash:
        c.setDash(list(dash))
    c.line(sx, sy, ex, ey)
    c.setDash([])
    _draw_arrowhead(c, x2, y2, dx, dy, color, head)
    if both:
        _draw_arrowhead(c, x1, y1, -dx, -dy, color, head)
    c.restoreState()


def ortho_arrow(
    c: Canvas,
    pts: Sequence[tuple[float, float]],
    color: Color = BRAND_DARK,
    lw: float = 1.5,
    head: float = 6.5,
    both: bool = False,
    dash: Sequence[float] | None = None,
) -> None:
    assert len(pts) >= 2
    c.saveState()
    c.setStrokeColor(color)
    c.setLineWidth(lw)
    c.setLineCap(1)
    c.setLineJoin(1)
    if dash:
        c.setDash(list(dash))
    p = c.beginPath()
    # Shorten ends slightly so arrowheads sit cleanly
    x0, y0 = pts[0]
    x1, y1 = pts[1]
    if both:
        dx0, dy0 = x1 - x0, y1 - y0
        m0 = max((dx0 * dx0 + dy0 * dy0) ** 0.5, 1e-6)
        p.moveTo(x0 + dx0 / m0 * head * 0.7, y0 + dy0 / m0 * head * 0.7)
    else:
        p.moveTo(x0, y0)
    for x, y in pts[1:-1]:
        p.lineTo(x, y)
    xa, ya = pts[-2]
    xb, yb = pts[-1]
    dxb, dyb = xb - xa, yb - ya
    mb = max((dxb * dxb + dyb * dyb) ** 0.5, 1e-6)
    p.lineTo(xb - dxb / mb * head * 0.7, yb - dyb / mb * head * 0.7)
    c.drawPath(p, stroke=1, fill=0)
    c.setDash([])
    _draw_arrowhead(c, xb, yb, dxb, dyb, color, head)
    if both:
        _draw_arrowhead(c, x0, y0, x0 - x1, y0 - y1, color, head)
    c.restoreState()


def badge_circle(
    c: Canvas,
    cx: float,
    cy: float,
    r: float,
    label: str,
    fill: Color = DARK_BOX,
    fg: Color = WHITE,
    font_size: float = 11.5,
) -> None:
    c.saveState()
    c.setFillColor(fill)
    c.circle(cx, cy, r, stroke=0, fill=1)
    c.setFillColor(fg)
    c.setFont("SansBold", font_size)
    c.drawCentredString(cx, cy - font_size * 0.35, label)
    c.restoreState()


def wrap_text(text: str, font: str, size: float, max_w: float) -> list[str]:
    lines: list[str] = []
    for paragraph in text.split("\n"):
        words = paragraph.split()
        if not words:
            lines.append("")
            continue
        cur = words[0]
        for w in words[1:]:
            cand = f"{cur} {w}"
            if pdfmetrics.stringWidth(cand, font, size) <= max_w:
                cur = cand
            else:
                lines.append(cur)
                cur = w
        lines.append(cur)
    return lines


def runs_width(runs: Sequence[tuple[str, str, float, Color]]) -> float:
    return sum(pdfmetrics.stringWidth(t, f, s) for t, f, s, _ in runs)


def draw_wrapped_vcenter(
    c: Canvas,
    text: str,
    x: float,
    y_bot: float,
    h: float,
    max_w: float,
    font: str = "Sans",
    size: float = 10.2,
    leading: float = 13.0,
    color: Color = INK,
) -> None:
    lines = wrap_text(text, font, size, max_w)
    n = len(lines)
    block_h = (n - 1) * leading + size * 0.72
    top_baseline = y_bot + (h + block_h) / 2.0 - size * 0.72
    c.saveState()
    c.setFillColor(color)
    c.setFont(font, size)
    cy = top_baseline
    for ln in lines:
        c.drawString(x, cy, ln)
        cy -= leading
    c.restoreState()


def draw_wrapped(
    c: Canvas,
    text: str,
    x: float,
    y: float,
    max_w: float,
    font: str = "Sans",
    size: float = 11.5,
    leading: float | None = None,
    color: Color = INK,
    align: str = "left",
) -> float:
    """Draw wrapped text starting at baseline y; returns baseline y after last line."""
    lead = leading if leading is not None else size * 1.35
    lines = wrap_text(text, font, size, max_w)
    c.saveState()
    c.setFillColor(color)
    c.setFont(font, size)
    cy = y
    for ln in lines:
        if align == "center":
            c.drawCentredString(x + max_w / 2.0, cy, ln)
        elif align == "right":
            c.drawRightString(x + max_w, cy, ln)
        else:
            c.drawString(x, cy, ln)
        cy -= lead
    c.restoreState()
    return cy


def draw_runs(
    c: Canvas,
    x: float,
    y: float,
    runs: Sequence[tuple[str, str, float, Color]],
) -> float:
    """Draw inline styled runs [(text, font, size, color), ...]. Returns end x."""
    c.saveState()
    cx = x
    for text, font, size, color in runs:
        c.setFont(font, size)
        c.setFillColor(color)
        c.drawString(cx, y, text)
        cx += pdfmetrics.stringWidth(text, font, size)
    c.restoreState()
    return cx


def draw_pill(
    c: Canvas,
    x: float,
    y: float,
    text: str,
    bg: Color,
    fg: Color,
    border: Color | None = None,
    font: str = "SansBold",
    size: float = 9.5,
    pad_x: float = 8.0,
    h: float = 20.0,
) -> float:
    """Draw a rounded pill at bottom-left (x, y). Returns pill width."""
    tw = pdfmetrics.stringWidth(text, font, size)
    w = tw + pad_x * 2
    rrect(c, x, y, w, h, r=h / 2.0, fill=bg, stroke=border, lw=0.8 if border else 0.0)
    c.saveState()
    c.setFont(font, size)
    c.setFillColor(fg)
    c.drawString(x + pad_x, y + (h - size) * 0.5 + 1.2, text)
    c.restoreState()
    return w


def draw_brand_mark(c: Canvas, x: float, y: float, size: float = 26.0) -> None:
    """Vector rendering of website/public/mark.svg (three stacked diamond layers)."""
    s = size / 40.0

    def tx(vx: float) -> float:
        return x + vx * s

    def ty(vy: float) -> float:
        return y + (40.0 - vy) * s

    def q_to_c(
        p: object,
        p0: tuple[float, float],
        q: tuple[float, float],
        p2: tuple[float, float],
    ) -> None:
        c1x = p0[0] + (2.0 / 3.0) * (q[0] - p0[0])
        c1y = p0[1] + (2.0 / 3.0) * (q[1] - p0[1])
        c2x = p2[0] + (2.0 / 3.0) * (q[0] - p2[0])
        c2y = p2[1] + (2.0 / 3.0) * (q[1] - p2[1])
        p.curveTo(tx(c1x), ty(c1y), tx(c2x), ty(c2y), tx(p2[0]), ty(p2[1]))

    c.saveState()

    # Bottom layer (#234689)
    p3 = c.beginPath()
    p3.moveTo(tx(2), ty(27))
    p3.lineTo(tx(7), ty(24.4))
    p3.lineTo(tx(17.5), ty(29.9))
    q_to_c(p3, (17.5, 29.9), (20, 31.2), (22.5, 29.9))
    p3.lineTo(tx(33), ty(24.4))
    p3.lineTo(tx(38), ty(27))
    q_to_c(p3, (38, 27), (40.5, 28.5), (38, 30))
    p3.lineTo(tx(22.5), ty(38))
    q_to_c(p3, (22.5, 38), (20, 39.3), (17.5, 38))
    p3.lineTo(tx(2), ty(30))
    q_to_c(p3, (2, 30), (-0.5, 28.5), (2, 27))
    p3.close()
    c.setFillColor(BRAND_DARK)
    c.drawPath(p3, stroke=0, fill=1)

    # Middle layer (#6d93db)
    p2 = c.beginPath()
    p2.moveTo(tx(2), ty(18))
    p2.lineTo(tx(7), ty(15.4))
    p2.lineTo(tx(17.5), ty(20.9))
    q_to_c(p2, (17.5, 20.9), (20, 22.2), (22.5, 20.9))
    p2.lineTo(tx(33), ty(15.4))
    p2.lineTo(tx(38), ty(18))
    q_to_c(p2, (38, 18), (40.5, 19.5), (38, 21))
    p2.lineTo(tx(22.5), ty(29))
    q_to_c(p2, (22.5, 29), (20, 30.3), (17.5, 29))
    p2.lineTo(tx(2), ty(21))
    q_to_c(p2, (2, 21), (-0.5, 19.5), (2, 18))
    p2.close()
    c.setFillColor(BRAND_LIGHT)
    c.drawPath(p2, stroke=0, fill=1)

    # Top layer (#345dbb)
    p1 = c.beginPath()
    p1.moveTo(tx(3), ty(12))
    q_to_c(p1, (3, 12), (0, 10), (3, 8.5))
    p1.lineTo(tx(17.5), ty(1))
    q_to_c(p1, (17.5, 1), (20, 0), (22.5, 1))
    p1.lineTo(tx(37), ty(8.5))
    q_to_c(p1, (37, 8.5), (40, 10), (37, 12))
    p1.lineTo(tx(22.5), ty(19.5))
    q_to_c(p1, (22.5, 19.5), (20, 21), (17.5, 19.5))
    p1.close()
    c.setFillColor(BRAND_MID)
    c.drawPath(p1, stroke=0, fill=1)

    c.restoreState()


def draw_chrome(
    c: Canvas,
    slide_idx: int,
    right_tag: str,
    title: str,
    subtitle: str,
) -> None:
    """Draw consistent warm canvas, top header, hero headline, and bottom nav."""
    # Background
    c.setFillColor(BG)
    c.rect(0, 0, W, H, stroke=0, fill=1)

    # Top brand header
    draw_brand_mark(c, LEFT, 650.5, size=27.0)
    c.setFillColor(INK)
    c.setFont("SansHeavy", 21.5)
    c.drawString(89.0, 656.0, "Agent Plugins")

    line(c, 241.0, 654.0, 241.0, 673.0, color=RULE, lw=1.3)

    c.setFillColor(MUTED)
    c.setFont("SansBold", 16.0)
    c.drawString(256.0, 657.0, "Internal AI platform")

    c.setFillColor(BRAND_DARK)
    c.setFont("Mono", 13.5)
    c.drawRightString(RIGHT, 658.0, right_tag)

    line(c, LEFT, 633.0, RIGHT, 633.0, color=RULE, lw=1.0)

    # Title + subtitle
    c.setFillColor(INK)
    title_size = 34.5 if len(title) > 46 else 36.0
    c.setFont("Serif", title_size)
    c.drawString(52.0, 577.0, title)

    c.setFillColor(MUTED)
    sub_size = 16.8 if len(subtitle) > 96 else 18.0
    c.setFont("Sans", sub_size)
    c.drawString(LEFT, 543.0, subtitle)

    # Footer nav
    line(c, LEFT, 56.0, RIGHT, 56.0, color=RULE, lw=1.0)

    # Compute evenly spaced tab positions across LEFT .. 964
    tab_font_size = 10.9
    tab_labels = [f"{num}  {name}" for num, name in SLIDE_TABS]
    tab_widths = [pdfmetrics.stringWidth(lbl, "SansBold", tab_font_size) for lbl in tab_labels]
    total_w = sum(tab_widths)
    avail = 964.0 - LEFT
    gap = (avail - total_w) / (len(tab_labels) - 1)

    cx = LEFT
    for idx, (lbl, tw) in enumerate(zip(tab_labels, tab_widths), start=1):
        is_active = idx == slide_idx
        c.setFont("SansBold" if is_active else "Sans", tab_font_size)
        c.setFillColor(BRAND_DARK if is_active else MUTED)
        c.drawString(cx, 25.0, lbl)
        if is_active:
            line(c, cx, 56.0, cx + tw, 56.0, color=BRAND_DARK, lw=3.0)
        cx += tw + gap

    c.setFont("Mono", 11.4)
    c.setFillColor(MUTED)
    c.drawRightString(RIGHT, 25.0, f"{slide_idx} / {len(SLIDE_TABS)}")


def draw_takeaway(c: Canvas, text: str, sub: str | None = None, accent: Color = BRAND_DARK) -> None:
    if sub:
        line(c, LEFT + 2.0, 71.0, LEFT + 2.0, 99.0, color=accent, lw=3.2)
        c.setFont("SansBold", 13.0)
        c.setFillColor(INK)
        c.drawString(LEFT + 14.0, 88.0, text)
        c.setFont("Sans", 11.5)
        c.setFillColor(MUTED)
        c.drawString(LEFT + 14.0, 72.5, sub)
    else:
        c.setFont("SansBold", 14.2)
        c.setFillColor(INK)
        c.drawString(LEFT, 77.0, text)


def draw_section_label(c: Canvas, x: float, y: float, text: str, color: Color = BRAND_DARK) -> None:
    c.saveState()
    c.setFont("SansBold", 10.5)
    c.setFillColor(color)
    c.drawString(x, y, text.upper())
    c.restoreState()


# ---------------------------------------------------------------------------
# Slide 01: Overview (Platform Hub — Option A)
# ---------------------------------------------------------------------------
def slide_01_overview(c: Canvas) -> None:
    draw_chrome(
        c,
        1,
        "VDI  /  Cloud  /  CI",
        "One platform to distribute and govern AI agent capabilities",
        "Connect teams who build skills and MCP tools with local VDIs and cloud agents — under one security boundary.",
    )

    top_y = 518.0
    bot_y = 200.0
    lx, lw = LEFT, 224.0
    cx, cw = 324.0, 404.0
    rx, rw = 774.0, RIGHT - 774.0  # 292

    # --- LEFT COLUMN: PUBLISH ONCE ---
    draw_section_label(c, lx, top_y - 10, "Publish once", GREEN_TEXT)

    c1h = 138.0
    c1y = top_y - 24 - c1h
    rrect(c, lx, c1y, lw, c1h, r=8, fill=GREEN_BG, stroke=GREEN_BORDER, lw=1.0)
    c.setFont("SansBold", 13.0)
    c.setFillColor(GREEN_TEXT)
    c.drawString(lx + 14, c1y + c1h - 24, "Teams & Authors")
    draw_wrapped(
        c,
        "Draft skills or remote MCP specs locally, test discovery offline, and ship via /publish or the web portal.",
        lx + 14,
        c1y + c1h - 44,
        lw - 28,
        font="Sans",
        size=10.5,
        leading=14.2,
        color=INK,
    )
    draw_pill(c, lx + 14, c1y + 14, "/publish  ·  Web portal", WHITE, GREEN_TEXT, GREEN_BORDER, font="MonoBold", size=9.0, h=20)

    c2y = bot_y
    c2h = c1y - 16 - bot_y  # 140
    rrect(c, lx, c2y, lw, c2h, r=8, fill=AMBER_BG, stroke=AMBER_BORDER, lw=1.0)
    c.setFont("SansBold", 13.0)
    c.setFillColor(AMBER_TEXT)
    c.drawString(lx + 14, c2y + c2h - 24, "Git CI Pipelines")
    draw_wrapped(
        c,
        "Validate pull requests offline and release from protected main branches with OIDC or repo-pinned tokens.",
        lx + 14,
        c2y + c2h - 44,
        lw - 28,
        font="Sans",
        size=10.5,
        leading=14.2,
        color=INK,
    )
    draw_pill(c, lx + 14, c2y + 14, "ADO · GitHub · GitLab · Jenkins", WHITE, AMBER_TEXT, AMBER_BORDER, font="SansBold", size=8.8, h=20)

    arrow(c, lx + lw + 3, c1y + c1h / 2.0, cx - 3, c1y + c1h / 2.0, color=GREEN_TEXT, lw=1.8, head=6.5)
    arrow(c, lx + lw + 3, c2y + c2h / 2.0, cx - 3, c2y + c2h / 2.0, color=AMBER_TEXT, lw=1.8, head=6.5)

    # --- CENTER COLUMN: AGENT PLUGINS PLATFORM HUB ---
    draw_section_label(c, cx, top_y - 10, "Agent Plugins platform", BRAND_DARK)
    hub_h = top_y - 24 - bot_y  # 294
    rrect(c, cx, bot_y, cw, hub_h, r=10, fill=DARK_BOX)

    inner_x = cx + 16
    inner_w = cw - 32
    c.setFont("SansBold", 9.6)
    c.setFillColor(CODE_MUTED)
    c.drawString(inner_x, bot_y + hub_h - 22, "WHAT IT DISTRIBUTES")

    p_y = bot_y + hub_h - 54
    p_w = (inner_w - 16) / 3.0
    artifacts = [
        ("Skills", "Reusable workflows", CODE_GREEN),
        ("Remote MCP", "Approved HTTPS tools", CODE_BLUE),
        ("Bundles", "Role & agent kits", CODE_AMBER),
    ]
    for i, (at, asub, acol) in enumerate(artifacts):
        px = inner_x + i * (p_w + 8)
        rrect(c, px, p_y, p_w, 28, r=5, fill=DARK_BOX_ALT, stroke=HexColor("#2c4a6e"), lw=0.8)
        c.setFont("SansBold", 10.2)
        c.setFillColor(acol)
        c.drawCentredString(px + p_w / 2.0, p_y + 15.5, at)
        c.setFont("Sans", 8.0)
        c.setFillColor(CODE_TEXT)
        c.drawCentredString(px + p_w / 2.0, p_y + 5.0, asub)

    line(c, inner_x, p_y - 12, inner_x + inner_w, p_y - 12, color=HexColor("#284466"), lw=0.9)

    c.setFont("SansBold", 9.6)
    c.setFillColor(CODE_MUTED)
    c.drawString(inner_x, p_y - 28, "CORE PLATFORM CAPABILITIES")

    tw = (inner_w - 12) / 2.0
    th = 86.0
    tiles = [
        (0, 0, BLUE_BG, BLUE_TEXT, "Curated Catalog",
         "Structured discovery metadata, ranked search, starter bundles, and version history."),
        (1, 0, GREEN_BG, GREEN_TEXT, "Access Control",
         "Live AD/Entra security groups, cloud OIDC, and bundle-scoped tokens."),
        (0, 1, AMBER_BG, AMBER_TEXT, "Validation & MCP Trust",
         "Shared pre-publish checks, admin MCP review, and zero-secret runtime auth."),
        (1, 1, TEAL_BG, TEAL_TEXT, "agent-plugins CLI",
         "One headless tool for 15-min VDI sync, agent workflows, cloud export & revoke."),
    ]
    grid_top = p_y - 38
    for col_i, row_i, tbg, tcol, thead, tdesc in tiles:
        tx = inner_x + col_i * (tw + 12)
        ty = grid_top - (row_i + 1) * th - row_i * 10
        rrect(c, tx, ty, tw, th, r=6, fill=tbg)
        c.setFont("SansBold", 11.4)
        c.setFillColor(tcol)
        c.drawString(tx + 11, ty + th - 20, thead)
        draw_wrapped(c, tdesc, tx + 11, ty + th - 36, tw - 22, font="Sans", size=9.6, leading=12.8, color=INK)

    arrow(c, cx + cw + 3, c1y + c1h / 2.0, rx - 3, c1y + c1h / 2.0, color=BRAND_DARK, lw=1.8, head=6.5)
    arrow(c, cx + cw + 3, c2y + c2h / 2.0, rx - 3, c2y + c2h / 2.0, color=TEAL_TEXT, lw=1.8, head=6.5)

    # --- RIGHT COLUMN: RUN EVERYWHERE ---
    draw_section_label(c, rx, top_y - 10, "Run everywhere", BRAND_DARK)

    rrect(c, rx, c1y, rw, c1h, r=8, fill=BLUE_BG, stroke=BLUE_BORDER, lw=1.0)
    c.setFont("SansBold", 13.0)
    c.setFillColor(BLUE_TEXT)
    c.drawString(rx + 14, c1y + c1h - 24, "Local Workstations & VDI")
    draw_wrapped(
        c,
        "Set up once without admin rights. Install plugins in local agents through the web portal. Sync runs every 15 minutes.",
        rx + 14,
        c1y + c1h - 43,
        rw - 28,
        font="Sans",
        size=10.3,
        leading=13.8,
        color=INK,
    )
    draw_runs(
        c,
        rx + 14,
        c1y + 18,
        [
            ("Agents: ", "SansBold", 9.6, BLUE_TEXT),
            ("Cursor, GitHub Copilot, Codex, Claude Code", "Sans", 9.6, MUTED),
        ],
    )

    rrect(c, rx, c2y, rw, c2h, r=8, fill=TEAL_BG, stroke=TEAL_BORDER, lw=1.1)
    c.setFont("SansBold", 13.0)
    c.setFillColor(TEAL_TEXT)
    c.drawString(rx + 14, c2y + c2h - 24, "Cloud-Deployed Agents")
    draw_wrapped(
        c,
        "AKS pods, containers, WSL & batch agents pull curated bundles via the agent-plugins CLI — same RBAC & SHA-256 checks.",
        rx + 14,
        c2y + c2h - 43,
        rw - 28,
        font="Sans",
        size=10.3,
        leading=13.8,
        color=INK,
    )
    draw_pill(c, rx + 14, c2y + 14, "agent-plugins export  (OIDC / ap_read_*)", WHITE, TEAL_TEXT, TEAL_BORDER, font="MonoBold", size=8.6, h=20)

    # --- BOTTOM STAKEHOLDER STRIP ---
    sy, sh = 84.0, 92.0
    sw = (CONTENT_W - 32.0) / 3.0
    lenses = [
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "FOR EMPLOYEES",
         "Find vetted team skills and tools in one click — no editing config files or chasing stale links in chat."),
        (TEAL_BG, TEAL_BORDER, TEAL_TEXT, "FOR TEAMS & CLOUD AGENTS",
         "Publish once from Git and deliver the exact same versioned capabilities to both local VDIs and cloud agents."),
        (AMBER_BG, AMBER_BORDER, AMBER_TEXT, "FOR SECURITY & IT",
         "AD/Entra-enforced visibility, zero secrets in agent configs, IT-locked auth domains, and instant fleet revocation."),
    ]
    for idx, (bg, bdr, col, label, body) in enumerate(lenses):
        sx = LEFT + idx * (sw + 16.0)
        rrect(c, sx, sy, sw, sh, r=7, fill=bg, stroke=bdr, lw=0.9)
        draw_section_label(c, sx + 14, sy + sh - 20, label, col)
        draw_wrapped(c, body, sx + 14, sy + sh - 38, sw - 28, font="Sans", size=10.6, leading=14.2, color=INK)


# ---------------------------------------------------------------------------
# Slide 02: How It Works (VDI + Cloud-Deployed Agents)
# ---------------------------------------------------------------------------
def slide_02_how_it_works(c: Canvas) -> None:
    draw_chrome(
        c,
        2,
        "VDI sync  /  Cloud export",
        "From catalog to local VDIs and cloud agents",
        "Employees install with one click and stay synced; cloud agents pull the same verified bundles headlessly.",
    )

    # Top Band: Employee VDI 4-step workflow
    rrect(c, LEFT, 330, CONTENT_W, 190, r=8, fill=SLATE_BG, stroke=SLATE_BORDER, lw=0.9)
    draw_section_label(c, LEFT + 16, 499, "Local workstations & VDI  /  Self-service with zero admin rights", BLUE_TEXT)

    steps = [
        ("1", "Discover", BLUE_BG, BLUE_BORDER, BLUE_TEXT,
         "Open the web portal via Windows SSO. Browse Starter Bundles, For Your Team, Company Essentials, or ranked search."),
        ("2", "One-time setup", GREEN_BG, GREEN_BORDER, GREEN_TEXT,
         "Download & run the one-time setup wizard from the web portal (no admin rights). Connects your AI tools & background sync."),
        ("3", "Verified install", BLUE_BG, BLUE_BORDER, BLUE_TEXT,
         "Click Install → the agent-plugins CLI checks your device and shows exact apps, MCP risks, and env vars in the browser."),
        ("4", "Always in sync", GREEN_BG, GREEN_BORDER, GREEN_TEXT,
         "Every 15 min: updates unpinned skills, backs up & restores edited files, and removes revoked packages automatically."),
    ]
    sw = 228.0
    sgap = 22.0
    sx0 = LEFT + 16.0
    sy = 372.0
    sh = 114.0
    for idx, (num, heading, bg, bdr, hcol, body) in enumerate(steps):
        sx = sx0 + idx * (sw + sgap)
        rrect(c, sx, sy, sw, sh, r=7, fill=bg, stroke=bdr, lw=0.9)
        badge_circle(c, sx + 19, sy + sh - 19, 10.5, num, fill=DARK_BOX, fg=WHITE, font_size=10.5)
        c.setFont("SansBold", 13.0)
        c.setFillColor(hcol)
        c.drawString(sx + 36, sy + sh - 23.5, heading)
        draw_wrapped(c, body, sx + 12, sy + sh - 44, sw - 24, font="Sans", size=10.5, leading=14.2, color=INK)
        if idx < 3:
            arrow(c, sx + sw + 2, sy + sh / 2.0, sx + sw + sgap - 2, sy + sh / 2.0, color=BRAND_DARK, lw=1.6, head=6.0)

    # VDI outcome strip inside top band (value prop, leaving AST/tx mechanics to Slide 03)
    rrect(c, LEFT + 16, 340, CONTENT_W - 32, 23, r=4, fill=WHITE, stroke=RULE_SOFT, lw=0.8)
    draw_runs(
        c,
        LEFT + 28,
        347.5,
        [
            ("Built-in safety: ", "SansBold", 10.2, BLUE_TEXT),
            ("Zero admin rights  ·  Local edits backed up before restore  ·  Auto-update pauses if an MCP server changes", "Sans", 10.2, MUTED),
        ],
    )

    # Bottom Left: Cloud-Deployed Agents (AKS, Containers & WSL)
    rrect(c, LEFT, 108, 554, 206, r=8, fill=TEAL_BG, stroke=TEAL_BORDER, lw=1.0)
    draw_section_label(c, LEFT + 16, 294, "Cloud-deployed agents  /  AKS pods, containers & WSL", TEAL_TEXT)
    draw_wrapped(
        c,
        "Cloud agents and batch workloads pull the exact same catalog and bundles at image build or pod startup — with no interactive UI and no Node/Python runtime:",
        LEFT + 16,
        276,
        522,
        font="Sans",
        size=10.8,
        leading=14.3,
        color=INK,
    )

    # Dark terminal snippet
    rrect(c, LEFT + 16, 174, 522, 78, r=6, fill=DARK_BOX)
    code_y = 236.0
    code_lines = [
        [("# Self-contained Linux CLI in image build or init-container", "Mono", 9.5, CODE_MUTED)],
        [("curl -fsSLO ", "Mono", 9.6, CODE_TEXT), ("$MARKETPLACE_URL/downloads/linux-x64/agent-plugins", "Mono", 9.6, CODE_BLUE)],
        [("export ", "MonoBold", 9.6, CODE_GREEN), ("AGENT_PLUGINS_TOKEN", "Mono", 9.6, CODE_AMBER), ("=", "Mono", 9.6, CODE_TEXT), ("\"$OIDC_OR_AP_READ_TOKEN\"", "Mono", 9.6, CODE_TEXT)],
        [("agent-plugins export ", "MonoBold", 9.6, CODE_GREEN), ("team/ops-bot-kit ", "Mono", 9.6, CODE_AMBER), ("--out /app/plugins", "Mono", 9.6, CODE_TEXT)],
    ]
    for cl in code_lines:
        draw_runs(c, LEFT + 26, code_y, cl)
        code_y -= 16.5

    # Output pills
    px = LEFT + 16
    px += draw_pill(c, px, 144, "skills/<ns>-<skill>/", WHITE, TEAL_TEXT, TEAL_BORDER, font="MonoBold", size=9.1, h=20) + 7
    px += draw_pill(c, px, 144, "mcp.json (HTTPS)", WHITE, TEAL_TEXT, TEAL_BORDER, font="MonoBold", size=9.1, h=20) + 7
    draw_pill(c, px, 144, "agent-plugins-export.json (digests)", WHITE, TEAL_TEXT, TEAL_BORDER, font="MonoBold", size=9.1, h=20)

    c.setFont("Sans", 10.4)
    c.setFillColor(MUTED)
    c.drawString(LEFT + 16, 121, "Enforces the exact same RBAC, SHA-256 verification, MCP approvals, and revocations as local VDIs.")

    # Bottom Right: Clean 2-column runtime delivery table
    rx = 626.0
    rw = RIGHT - rx  # 440
    rrect(c, rx, 108, rw, 206, r=8, fill=BLUE_BG, stroke=BLUE_BORDER, lw=0.9)
    draw_section_label(c, rx + 16, 294, "Supported runtimes  /  Where skills & MCPs land", BLUE_TEXT)

    # Mini table inside blue card
    rrect(c, rx + 14, 122, rw - 28, 162, r=6, fill=WHITE, stroke=BLUE_BORDER, lw=0.7)
    rows = [
        ("Local agents", "Cursor, GitHub Copilot (CLI & VS Code), Grok Build, Codex, OpenCode",
         "~/.agents/skills/ + managed MCP config"),
        ("Claude Code", "Local agent with its own skills directory",
         "~/.claude/skills/ + managed MCP config"),
        ("Cloud agents (AKS / Docker)", "Autonomous pods & batch containers",
         "agent-plugins CLI (Linux) → portable export"),
        ("WSL & headless Linux", "WSL distros & remote dev boxes",
         "agent-plugins CLI (Linux) → sync or export"),
    ]
    rh = 162.0 / 4.0
    for idx, (rt, sub, mech) in enumerate(rows):
        ry = 122 + 162 - (idx + 1) * rh
        if idx > 0:
            line(c, rx + 14, ry + rh, rx + rw - 14, ry + rh, color=RULE_SOFT, lw=0.7)
        c.setFont("SansBold", 10.4)
        c.setFillColor(BLUE_TEXT)
        c.drawString(rx + 24, ry + rh - 15.5, rt)
        c.setFont("Mono", 8.6)
        c.setFillColor(INK)
        c.drawRightString(rx + rw - 24, ry + rh - 15.5, mech)
        c.setFont("Sans", 9.1)
        c.setFillColor(MUTED)
        c.drawString(rx + 24, ry + 8.5, sub)

    draw_takeaway(c, "One catalog serves developers on local VDIs and autonomous cloud agents running in containers.")


# ---------------------------------------------------------------------------
# Slide 03: The agent-plugins CLI
# ---------------------------------------------------------------------------
def slide_03_the_cli(c: Canvas) -> None:
    draw_chrome(
        c,
        3,
        "agent-plugins --json  /  Windows + Linux",
        "The agent-plugins CLI: built for agents, pipelines, and cloud",
        "One headless tool lets AI agents, background sync, CI, and cloud pods run every workflow — people never have to touch it.",
    )

    # --- TOP SPOTLIGHT BAND: AI AGENTS DRIVE THE CLI DIRECTLY (y = 434 .. 518) ---
    rrect(c, LEFT, 434, CONTENT_W, 84, r=8, fill=DARK_BOX)
    c.setFont("SansBold", 10.2)
    c.setFillColor(CODE_GREEN)
    c.drawString(LEFT + 16, 499, "AGENT-FIRST DESIGN  ·  BUNDLED SKILLS + STRUCTURED --JSON ENVELOPE")

    # Left half inside dark spotlight: how agents talk to it
    draw_wrapped(
        c,
        "Setup bundles the agent-plugins and /publish skills into every connected AI tool. Every command returns a predictable JSON envelope ({ ok, data } / { error: { code, hint } }) with --fields projection and semantic exit codes (0–8) — so agents can run workflows reliably without scraping text.",
        LEFT + 16,
        482,
        544,
        font="Sans",
        size=10.2,
        leading=13.5,
        color=CODE_TEXT,
    )

    # Vertical divider inside dark spotlight
    line(c, LEFT + 576, 444, LEFT + 576, 506, color=HexColor("#284466"), lw=0.9)

    # Right half inside dark spotlight: concrete user prompt -> agent CLI actions
    c.setFont("SansBold", 9.4)
    c.setFillColor(CODE_AMBER)
    c.drawString(LEFT + 592, 499, "WHAT YOU ASK YOUR AGENT  →  CLI COMMANDS IT RUNS")
    examples = [
        ("“Find a SQL review skill”", "search + show --json → returns web portal link"),
        ("“Why isn’t this MCP working?”", "doctor + mcp test --json → diagnoses proxy/auth"),
        ("“/publish this for my team”", "author init → validate → discovery test → --dry-run"),
    ]
    ey = 481.0
    for prompt, cmd in examples:
        draw_runs(
            c,
            LEFT + 592,
            ey,
            [
                (prompt + "  ", "SansBold", 9.4, WHITE),
                (cmd, "Mono", 8.5, CODE_BLUE),
            ],
        )
        ey -= 15.5

    # --- MIDDLE: 5-WORKFLOW CAPABILITY TABLE (y = 166 .. 418) ---
    draw_section_label(c, LEFT, 412, "What the agent-plugins CLI does across every workflow", BRAND_DARK)

    tx, ty, tw, th = LEFT, 168, CONTENT_W, 236
    c.saveState()
    clip = c.beginPath()
    clip.roundRect(tx, ty, tw, th, 7.0)
    c.clipPath(clip, stroke=0, fill=0)

    c.setFillColor(WHITE)
    c.rect(tx, ty, tw, th, stroke=0, fill=1)
    c.setFillColor(SLATE_BG)
    c.rect(tx, ty + th - 26, tw, 26, stroke=0, fill=1)
    line(c, tx, ty + th - 26, tx + tw, ty + th - 26, color=RULE, lw=0.8)

    col_x = [tx + 14, tx + 178, tx + 356, tx + 594]
    headers = ["WORKFLOW", "WHO DRIVES IT", "KEY COMMANDS", "WHAT IT DOES"]
    c.setFont("SansBold", 9.4)
    c.setFillColor(BRAND_DARK)
    for hx, htxt in zip(col_x, headers):
        c.drawString(hx, ty + th - 16.5, htxt)

    workflows = [
        (
            WHITE, BLUE_TEXT, "Discover & inspect",
            [("Agent", GREEN_BG, GREEN_TEXT, GREEN_BORDER)],
            "search · show · list\nagents · whoami",
            "Search the RBAC-filtered catalog with match reasons & quality tiers; inspect SKILL.md, files, updates, and writable teams.",
        ),
        (
            SLATE_BG, BLUE_TEXT, "Install, configure & sync",
            [("Web Portal", BLUE_BG, BLUE_TEXT, BLUE_BORDER), ("15m Sync", SLATE_BG, MUTED, SLATE_BORDER), ("Agent", GREEN_BG, GREEN_TEXT, GREEN_BORDER)],
            "handle-link · sync\ninstall · update · config",
            "Transactional writes (stage → journal → activate) with local SQLite ledger, AST edits preserving JSON/JSONC/TOML comments & invocation rules.",
        ),
        (
            WHITE, AMBER_TEXT, "Connect & debug MCPs",
            [("Runtime", AMBER_BG, AMBER_TEXT, AMBER_BORDER), ("Agent", GREEN_BG, GREEN_TEXT, GREEN_BORDER)],
            "mcp-bridge · mcp test\nmcp env · doctor --fix",
            "Run remote HTTPS MCPs over stdio with zero secrets in agent configs; diagnose proxy, TLS, Kerberos, PATH & agent setup issues.",
        ),
        (
            SLATE_BG, GREEN_TEXT, "Author & publish",
            [("Agent", GREEN_BG, GREEN_TEXT, GREEN_BORDER), ("Git CI", AMBER_BG, AMBER_TEXT, AMBER_BORDER)],
            "author init|schema · validate\ndiscovery test · publish[-repo]",
            "Scaffold skills, MCPs & repos, run offline validation matching server rules, score discovery prompts & publish via /publish or CI.",
        ),
        (
            WHITE, TEAL_TEXT, "Export for cloud agents",
            [("Cloud / AKS", TEAL_BG, TEAL_TEXT, TEAL_BORDER), ("Agent", GREEN_BG, GREEN_TEXT, GREEN_BORDER), ("Git CI", AMBER_BG, AMBER_TEXT, AMBER_BORDER)],
            "export <pkg|bundle>\n--format portable --out ./out",
            "Write verified skills, MCP server definitions and a digest manifest for cloud agents in AKS pods or other containers.",
        ),
    ]

    row_h = (th - 26) / 5.0  # 42 pt per row
    for idx, (rbg, wcol, wname, pills, cmds, desc) in enumerate(workflows):
        ry = ty + th - 26 - (idx + 1) * row_h
        c.setFillColor(rbg)
        c.rect(tx, ry, tw, row_h, stroke=0, fill=1)
        if idx > 0:
            line(c, tx, ry + row_h, tx + tw, ry + row_h, color=RULE_SOFT, lw=0.7)

        draw_wrapped_vcenter(c, wname, col_x[0], ry, row_h, 156, font="SansBold", size=11.0, leading=13.0, color=wcol)

        # Caller pills (vertically centered)
        px = col_x[1]
        py_pill = ry + (row_h - 18.0) / 2.0
        for ptxt, pbg, pfg, pbdr in pills:
            pw = draw_pill(c, px, py_pill, ptxt, pbg, pfg, pbdr, font="SansBold", size=8.4, pad_x=6.5, h=18.0)
            px += pw + 5.0

        draw_wrapped_vcenter(c, cmds, col_x[2], ry, row_h, 228, font="Mono", size=8.8, leading=12.0, color=INK)
        draw_wrapped_vcenter(c, desc, col_x[3], ry, row_h, tx + tw - col_x[3] - 14, font="Sans", size=9.8, leading=12.6, color=INK)

    c.restoreState()
    rrect(c, tx, ty, tw, th, r=7, fill=None, stroke=SLATE_BORDER, lw=0.9)

    # --- BOTTOM GUARDRAIL & FOOTPRINT PAIR (y = 104 .. 154) ---
    rrect(c, LEFT, 104, 520, 50, r=6, fill=AMBER_BG, stroke=AMBER_BORDER, lw=0.9)
    draw_runs(
        c,
        LEFT + 14,
        134.5,
        [
            ("Human-in-the-loop guardrails: ", "SansBold", 10.3, AMBER_TEXT),
            ("Agents run discovery, diagnostics, and drafts freely —", "Sans", 10.2, INK),
        ],
    )
    c.setFont("Sans", 10.0)
    c.setFillColor(INK)
    c.drawString(LEFT + 14, 118.0, "but installs, secrets, and publishing always require explicit approval in the web portal or chat.")

    rrect(c, LEFT + 536, 104, CONTENT_W - 536, 50, r=6, fill=BLUE_BG, stroke=BLUE_BORDER, lw=0.9)
    draw_runs(
        c,
        LEFT + 550,
        134.5,
        [
            ("Zero-dependency footprint: ", "SansBold", 10.3, BLUE_TEXT),
            ("Self-contained Windows & Linux executables.", "Sans", 10.2, INK),
        ],
    )
    c.setFont("Sans", 10.0)
    c.setFillColor(INK)
    c.drawString(LEFT + 550, 118.0, "No Node, Python, or admin rights; native Kerberos, OS certs, corporate proxy & HKLM policy support.")

    draw_takeaway(c, "People use the web portal or ask their agent — the agent-plugins CLI runs every workflow across VDI, CI, and cloud.")


# ---------------------------------------------------------------------------
# Slide 04: Discovery — Structured Metadata, Agent Self-Discovery & Anti-Duplication
# ---------------------------------------------------------------------------
def slide_04_discovery(c: Canvas) -> None:
    draw_chrome(
        c,
        4,
        "discovery.yaml  /  search --json  /  discovery test",
        "Structured discovery for agents and authors",
        "Rich sidecar metadata helps AI agents find the right skill for a task — and catches duplicate skills before publish.",
    )

    # --- LEFT COLUMN: discovery.yaml Sidecar Card + Quality Floors ---
    lx, lw = LEFT, 422.0
    draw_section_label(c, lx, 508, "discovery.yaml  /  Enforced when shared beyond personal", BRAND_DARK)

    # Dark YAML code card (Trellis Slide 2 homage)
    rrect(c, lx, 190, lw, 308, r=8, fill=DARK_BOX)
    c.setFont("Mono", 8.6)
    c.setFillColor(CODE_MUTED)
    c.drawRightString(lx + lw - 14, 481, "skills/sql-review/discovery.yaml")

    yaml_lines = [
        [("version: ", "Mono", 9.2, CODE_BLUE), ("1", "MonoBold", 9.2, CODE_AMBER)],
        [("summary: ", "Mono", 9.2, CODE_BLUE), ("Review SQL migrations for lock & index risks", "Mono", 9.0, CODE_TEXT)],
        [("category: ", "Mono", 9.2, CODE_BLUE), ("data-engineering", "Mono", 9.2, CODE_TEXT)],
        [("systems: ", "Mono", 9.2, CODE_BLUE), ("[postgres, sql-server]", "MonoBold", 9.1, CODE_GREEN), ("  # taxonomy", "Mono", 8.5, CODE_MUTED)],
        [("capabilities: ", "Mono", 9.2, CODE_BLUE), ("[sql-review, migration-safety]", "Mono", 9.0, CODE_TEXT)],
        [("audience:", "Mono", 9.2, CODE_BLUE)],
        [("  roles: ", "Mono", 9.2, CODE_BLUE), ("[backend-engineer, dba]", "Mono", 9.1, CODE_TEXT)],
        [("behavior:", "Mono", 9.2, CODE_BLUE)],
        [("  sideEffects: ", "Mono", 9.2, CODE_BLUE), ("[read]", "MonoBold", 9.2, CODE_AMBER), ("  # read|write|delete|execute", "Mono", 8.4, CODE_MUTED)],
        [("  invocation: ", "Mono", 9.2, CODE_BLUE), ("manual", "Mono", 9.2, CODE_TEXT), ("  # default safe mode", "Mono", 8.5, CODE_MUTED)],
        [("discovery:", "Mono", 9.2, CODE_BLUE)],
        [("  aliases: ", "Mono", 9.2, CODE_BLUE), ("[ddl-check, schema-lint]", "MonoBold", 9.1, CODE_GREEN)],
        [("  examples:", "Mono", 9.2, CODE_BLUE), ("  # ≥ 3 prompts that should match", "Mono", 8.5, CODE_MUTED)],
        [("    - ", "Mono", 9.2, CODE_MUTED), ("\"Check this Postgres migration for locks\"", "Mono", 8.9, CODE_TEXT)],
        [("  negativeExamples:", "Mono", 9.2, CODE_BLUE), ("  # ≥ 2 non-matches", "Mono", 8.5, CODE_MUTED)],
        [("    - ", "Mono", 9.2, CODE_MUTED), ("\"Build a quarterly revenue dashboard\"", "Mono", 8.9, CODE_TEXT)],
    ]
    yy = 478.0
    for yruns in yaml_lines:
        draw_runs(c, lx + 14, yy, yruns)
        yy -= 17.6

    # Progressive Quality Floors box beneath YAML
    rrect(c, lx, 108, lw, 70, r=7, fill=AMBER_BG, stroke=AMBER_BORDER, lw=0.9)
    draw_section_label(c, lx + 14, 161, "Progressive metadata floors", AMBER_TEXT)
    draw_wrapped(
        c,
        "Personal drafts stay lightweight. Widening to a team or AD group enforces the Shared floor (≥ 3 positive & ≥ 2 negative examples, curated systems & summary); Official forbids unknown side effects.",
        lx + 14,
        144,
        lw - 28,
        font="Sans",
        size=9.7,
        leading=12.8,
        color=INK,
    )

    # --- RIGHT COLUMN: Top (Agent Self-Discovery) + Bottom (Anti-Duplication & Live Test) ---
    rx = lx + lw + 22.0  # 498
    rw = RIGHT - rx      # 568

    # Top Right: How Agents Self-Discover Skills
    draw_section_label(c, rx, 508, "1  How agents self-discover the right skill", BLUE_TEXT)
    rrect(c, rx, 316, rw, 182, r=8, fill=BLUE_BG, stroke=BLUE_BORDER, lw=0.9)

    # Mini 3-step horizontal flow inside top of card
    fy, fh = 442.0, 44.0
    rrect(c, rx + 14, fy, 152, fh, r=5, fill=WHITE, stroke=BLUE_BORDER, lw=0.8)
    c.setFont("SansBold", 9.8)
    c.setFillColor(BLUE_TEXT)
    c.drawString(rx + 23, fy + 27, "User task in chat")
    c.setFont("Sans", 8.8)
    c.setFillColor(MUTED)
    c.drawString(rx + 23, fy + 12, "“Review this SQL DDL”")

    arrow(c, rx + 166, fy + fh / 2, rx + 190, fy + fh / 2, color=BRAND_DARK, lw=1.5, head=5.5)

    rrect(c, rx + 190, fy, 174, fh, r=5, fill=DARK_BOX)
    c.setFont("MonoBold", 9.6)
    c.setFillColor(CODE_GREEN)
    c.drawString(rx + 200, fy + 27, "search --json")
    c.setFont("Sans", 8.8)
    c.setFillColor(CODE_TEXT)
    c.drawString(rx + 200, fy + 12, "Shared ranker (authorized)")

    arrow(c, rx + 364, fy + fh / 2, rx + 388, fy + fh / 2, color=GREEN_TEXT, lw=1.5, head=5.5)

    rrect(c, rx + 388, fy, 166, fh, r=5, fill=GREEN_BG, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("SansBold", 9.8)
    c.setFillColor(GREEN_TEXT)
    c.drawString(rx + 398, fy + 27, "Verified match")
    c.setFont("Sans", 8.8)
    c.setFillColor(INK)
    c.drawString(rx + 398, fy + 12, "Reason + web portal link")

    # 3 crisp bullets with bold blue lead-in titles
    disc_bullets = [
        ("One shared ranker everywhere", "Web portal, agent-plugins CLI, and local tests score identical fields (summary, systems, capabilities, aliases, tags) strictly over authorized packages."),
        ("Explainable & abstains safely", "Returns matchedTerms, quality tier (preferring Official & verified teams), and closestAlternative score gap — abstaining on weak fits; proactive nudges cap at ≤ 2 hits."),
        ("Inspect before installing", "Agents read SKILL.md via show --json and hand the user a clickable web portal link so humans review and approve installs."),
    ]
    by = 423.0
    for bhead, bbody in disc_bullets:
        c.setFont("SansBold", 10.0)
        c.setFillColor(BLUE_TEXT)
        c.drawString(rx + 14, by, "·")
        c.drawString(rx + 24, by, bhead + ":")
        head_w = pdfmetrics.stringWidth(bhead + ": ", "SansBold", 10.0)
        # Draw first line remainder next to bold head, then wrap remaining words cleanly
        words = bbody.split()
        first_line = []
        avail_first = (rw - 38) - head_w
        idx_w = 0
        while idx_w < len(words):
            cand = " ".join(first_line + [words[idx_w]])
            if pdfmetrics.stringWidth(cand, "Sans", 9.6) <= avail_first:
                first_line.append(words[idx_w])
                idx_w += 1
            else:
                break
        c.setFont("Sans", 9.6)
        c.setFillColor(INK)
        c.drawString(rx + 24 + head_w, by, " ".join(first_line))
        rest = " ".join(words[idx_w:])
        if rest:
            by = draw_wrapped(c, rest, rx + 24, by - 12.6, rw - 38, font="Sans", size=9.6, leading=12.6, color=INK) - 5.0
        else:
            by -= 17.6

    # Bottom Right: Preventing Duplicates & Testing Before Publish
    draw_section_label(c, rx, 294, "2  Stopping duplicate skills & testing before publish", GREEN_TEXT)
    rrect(c, rx, 108, rw, 176, r=8, fill=GREEN_BG, stroke=GREEN_BORDER, lw=0.9)

    pub_steps = [
        ("1", "Duplicate check before drafting (/publish)",
         "Before creating a new skill, the agent searches the live catalog and inspects close matches — guiding authors to update or collaborate with an existing owner instead of creating duplicates."),
        ("2", "Honest live evaluation (discovery test --live)",
         "Scores the draft’s positive & negative prompts in memory against the live catalog (never publishing or logging draft prompts). Example prompts are never indexed, so tests only pass if real metadata genuinely wins."),
        ("3", "Zero-churn discovery tuning",
         "Separate listing metadata hashing lets teams refine aliases, systems, and descriptions to improve agent matching anytime — without bumping versions or triggering fleet reinstalls."),
    ]
    py = 266.0
    for idx, (num, phead, pbody) in enumerate(pub_steps):
        if idx > 0:
            line(c, rx + 14, py + 12, rx + rw - 14, py + 12, color=GREEN_BORDER, lw=0.7)
        badge_circle(c, rx + 24, py - 5, 9.0, num, fill=DARK_BOX, fg=WHITE, font_size=9.2)
        c.setFont("SansBold", 10.6)
        c.setFillColor(GREEN_TEXT)
        c.drawString(rx + 40, py - 2, phead)
        py = draw_wrapped(c, pbody, rx + 40, py - 16.5, rw - 54, font="Sans", size=9.6, leading=12.7, color=INK) - 9.0

    draw_takeaway(c, "Agents find vetted skills when a task calls for them, abstain when nothing fits, and check for overlap before creating new ones.")


# ---------------------------------------------------------------------------
# Slide 05: Architecture (Planar zero-crossing 3-column system map)
# ---------------------------------------------------------------------------
def slide_05_architecture(c: Canvas) -> None:
    draw_chrome(
        c,
        5,
        "Rust server  /  agent-plugins CLI  /  PG + Artifact Keeper",
        "System architecture",
        "One Rust server container governs catalog, RBAC, and storage; VDI and cloud clients verify every artifact.",
    )

    # --- TOP-LEFT: Workstation / VDI (Per-User) ---
    vx, vy, vw, vh = LEFT, 238, 344, 282
    rrect(c, vx, vy, vw, vh, r=8, fill=GREEN_BG, stroke=GREEN_BORDER, lw=1.0)
    draw_section_label(c, vx + 14, vy + vh - 20, "Workstation / VDI  (per-user, no admin)", GREEN_TEXT)

    # Browser Web Portal box
    rrect(c, vx + 14, vy + 210, 316, 40, r=5, fill=WHITE, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("SansBold", 11.5)
    c.setFillColor(INK)
    c.drawString(vx + 24, vy + 233, "Browser (Web Portal)")
    c.setFont("Sans", 9.8)
    c.setFillColor(MUTED)
    c.drawString(vx + 24, vy + 218, "Windows SSO → 15m JWT · AES-GCM device review")

    # Small arrow down through agent-plugins:// launcher
    arrow(c, vx + 110, vy + 210, vx + 110, vy + 189, color=GREEN_TEXT, lw=1.3, head=5.0)
    draw_pill(c, vx + 124, vy + 190, "agent-plugins:// windowless launcher", WHITE, GREEN_TEXT, GREEN_BORDER, font="Mono", size=8.6, pad_x=7, h=17)

    # agent-plugins CLI + SQLite Ledger
    rrect(c, vx + 14, vy + 126, 316, 56, r=5, fill=DARK_BOX)
    c.setFont("SansBold", 11.5)
    c.setFillColor(CODE_GREEN)
    c.drawString(vx + 24, vy + 164, "agent-plugins CLI")
    c.setFont("Mono", 9.3)
    c.setFillColor(CODE_TEXT)
    c.drawString(vx + 24, vy + 148, "15m sync · transactional writes · AST config edits")
    c.setFont("Mono", 9.1)
    c.setFillColor(CODE_AMBER)
    c.drawString(vx + 24, vy + 134, "SQLite state.db (WAL ledger) + SHA-256 cache")

    # Arrow down to mcp-bridge + AI Agents
    arrow(c, vx + 84, vy + 126, vx + 84, vy + 104, color=GREEN_TEXT, lw=1.3, head=5.0)
    arrow(c, vx + 254, vy + 126, vx + 254, vy + 104, color=GREEN_TEXT, lw=1.3, head=5.0)

    rrect(c, vx + 14, vy + 52, 140, 50, r=5, fill=WHITE, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("MonoBold", 10.5)
    c.setFillColor(GREEN_TEXT)
    c.drawString(vx + 23, vy + 84, "mcp-bridge")
    draw_wrapped(c, "stdio ↔ HTTPS\nNegotiate / Entra", vx + 23, vy + 71, 122, font="Sans", size=9.4, leading=11.8, color=MUTED)

    rrect(c, vx + 178, vy + 52, 152, 50, r=5, fill=WHITE, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("SansBold", 10.8)
    c.setFillColor(INK)
    c.drawString(vx + 187, vy + 84, "AI Agents")
    draw_wrapped(c, "Cursor, GitHub Copilot, Codex, Claude Code", vx + 187, vy + 71, 134, font="Sans", size=9.2, leading=11.8, color=MUTED)
    arrow(c, vx + 177, vy + 77, vx + 155, vy + 77, color=INK, lw=1.2, head=4.8, both=True)

    # HKLM Policy strip at bottom of VDI
    rrect(c, vx + 14, vy + 12, 316, 30, r=4, fill=AMBER_BG, stroke=AMBER_BORDER, lw=0.8)
    draw_runs(
        c,
        vx + 22,
        vy + 23,
        [
            ("HKLM Policy: ", "SansBold", 9.6, AMBER_TEXT),
            ("MarketplaceUrl, AllowedAuthDomains", "Mono", 9.0, INK),
        ],
    )

    # --- BOTTOM-LEFT: Remote MCP Servers ---
    mx, my, mw, mh = LEFT, 108, 344, 84
    rrect(c, mx, my, mw, mh, r=8, fill=SLATE_BG, stroke=BRAND_MID, lw=1.1)
    draw_section_label(c, mx + 14, my + mh - 20, "Remote MCP servers (data plane)", BRAND_DARK)
    draw_wrapped(
        c,
        "Internal & admin-approved external HTTPS endpoints (streamable-http). Never proxied through the Agent Plugins server.",
        mx + 14,
        my + mh - 38,
        mw - 28,
        font="Sans",
        size=10.3,
        leading=13.5,
        color=INK,
    )
    c.setFont("Mono", 9.1)
    c.setFillColor(MUTED)
    c.drawString(mx + 14, my + 12, "Auth: Kerberos Negotiate · Entra ID · OIDC · declared ${VAR}")

    # --- TOP-CENTER: Agent Plugins Server (Control Plane) ---
    cx, cy, cw, ch = 462, 238, 290, 282
    rrect(c, cx, cy, cw, ch, r=8, fill=BLUE_BG, stroke=BRAND_MID, lw=1.2)
    draw_section_label(c, cx + 14, cy + ch - 20, "Agent Plugins server (control plane)", BLUE_TEXT)
    c.setFont("Mono", 9.2)
    c.setFillColor(MUTED)
    c.drawString(cx + 14, cy + ch - 35, "Single Rust container (non-root) · HTTPS API")

    layers = [
        (DARK_BOX, CODE_AMBER, CODE_TEXT, "Security & Policy Gate",
         "CSRF / Origin · Rate limits · AuthN · Client min-ver"),
        (WHITE, BLUE_TEXT, MUTED, "Web Portal & Downloads",
         "Web UI (strict CSP) · CLI downloads · JSON schemas"),
        (WHITE, BLUE_TEXT, MUTED, "V2 API & Access Engine",
         "Central RBAC · Ranked search · Device review"),
        (WHITE, BLUE_TEXT, MUTED, "Shared Validator & Publisher",
         "Shared validation · Bound publish plans · MCP reviews"),
    ]
    ly = cy + ch - 94
    for lbg, lhead, lsub, title, desc in layers:
        rrect(c, cx + 14, ly, cw - 28, 46, r=5, fill=lbg, stroke=None if lbg == DARK_BOX else BLUE_BORDER, lw=0.8)
        c.setFont("SansBold", 11.2)
        c.setFillColor(lhead)
        c.drawString(cx + 24, ly + 28, title)
        c.setFont("Sans", 9.6)
        c.setFillColor(lsub)
        c.drawString(cx + 24, ly + 12, desc)
        ly -= 54

    # --- BOTTOM-CENTER: Cloud-Deployed Agents (AKS / Containers) ---
    ax, ay, aw, ah = 462, 108, 290, 84
    rrect(c, ax, ay, aw, ah, r=8, fill=TEAL_BG, stroke=TEAL_BORDER, lw=1.1)
    draw_section_label(c, ax + 14, ay + ah - 20, "Cloud-deployed agents (AKS / Docker)", TEAL_TEXT)
    c.setFont("MonoBold", 9.8)
    c.setFillColor(INK)
    c.drawString(ax + 14, ay + ah - 39, "agent-plugins CLI (Linux) → export")
    draw_wrapped(
        c,
        "Pulls approved bundles at build/startup into skills/ + mcp.json via OIDC or ap_read_*.",
        ax + 14,
        ay + ah - 55,
        aw - 28,
        font="Sans",
        size=10.0,
        leading=13.0,
        color=MUTED,
    )

    # --- TOP-RIGHT: 3 Enterprise Backend Boxes ---
    rx = 814.0
    rw = RIGHT - rx  # 252
    backends = [
        (434, 86, AMBER_BG, AMBER_BORDER, AMBER_TEXT, "Identity & Directory",
         "AD Kerberos (SPNEGO / GSSAPI)\nLDAP / LDAPS security groups\nEntra ID & OIDC JWKS"),
        (336, 86, SLATE_BG, SLATE_BORDER, BLUE_TEXT, "PostgreSQL 16",
         "Catalog, teams & access rules\nPublish plans, tokens & bindings\nHeartbeats, telemetry & audit"),
        (238, 86, SLATE_BG, SLATE_BORDER, BLUE_TEXT, "Artifact Keeper",
         "Immutable .zip package store\nSHA-256 verified on upload & pull\n(or local store for dev/pilot)"),
    ]
    for by, bh, bbg, bbdr, bcol, btitle, btext in backends:
        rrect(c, rx, by, rw, bh, r=7, fill=bbg, stroke=bbdr, lw=0.9)
        draw_section_label(c, rx + 12, by + bh - 19, btitle, bcol)
        ty = by + bh - 37
        for bline in btext.split("\n"):
            c.setFont("Sans", 10.1)
            c.setFillColor(INK)
            c.drawString(rx + 12, ty, bline)
            ty -= 14.5

    # --- BOTTOM-RIGHT: Git CI Pipelines ---
    gx, gy, gw, gh = rx, 108, rw, 84
    rrect(c, gx, gy, gw, gh, r=8, fill=AMBER_BG, stroke=AMBER_BORDER, lw=0.9)
    draw_section_label(c, gx + 12, gy + gh - 20, "Git CI pipelines", AMBER_TEXT)
    c.setFont("SansBold", 10.4)
    c.setFillColor(INK)
    c.drawString(gx + 12, gy + gh - 38, "ADO · GitHub · GitLab · Jenkins")
    draw_wrapped(
        c,
        "PR: offline validate --repo\nMain: publish-repo (OIDC / ap_pub_*)",
        gx + 12,
        gy + gh - 54,
        gw - 24,
        font="Mono",
        size=9.1,
        leading=13.0,
        color=MUTED,
    )

    # --- ZERO-CROSSING PLANAR ARROWS ---
    # 1. VDI <-> Control Plane (top & middle)
    arrow(c, vx + vw, 424, cx, 424, color=BRAND_DARK, lw=1.6, head=6.0, both=True)
    c.setFont("Mono", 8.5)
    c.setFillColor(BRAND_DARK)
    c.drawCentredString((vx + vw + cx) / 2.0, 434, "HTTPS")
    c.drawCentredString((vx + vw + cx) / 2.0, 410, "Kerberos/JWT")

    # 2. VDI mcp-bridge -> Remote MCP Servers (straight DOWN)
    arrow(c, vx + 84, vy, vx + 84, my + mh, color=GREEN_TEXT, lw=1.7, head=6.2)
    c.setFont("MonoBold", 8.5)
    c.setFillColor(GREEN_TEXT)
    c.drawString(vx + 94, 217, "Direct HTTPS + Kerberos / Entra")
    c.setFont("Sans", 8.5)
    c.setFillColor(MUTED)
    c.drawString(vx + 94, 205, "(only AllowedAuthDomains)")

    # 3. Cloud Agents -> Control Plane (straight UP, shifted left for wide label clearance)
    arrow(c, ax + 72, ay + ah, ax + 72, cy, color=TEAL_TEXT, lw=1.7, head=6.2)
    c.setFont("MonoBold", 8.4)
    c.setFillColor(TEAL_TEXT)
    c.drawString(ax + 82, 218, "HTTPS + OIDC / ap_read_*")
    c.setFont("Sans", 8.4)
    c.setFillColor(MUTED)
    c.drawString(ax + 82, 206, "catalog + verified zips")

    # 4. Cloud Agents -> Remote MCP Servers (straight LEFT)
    arrow(c, ax, ay + 42, mx + mw, ay + 42, color=TEAL_TEXT, lw=1.7, head=6.2)
    c.setFont("MonoBold", 8.4)
    c.setFillColor(TEAL_TEXT)
    c.drawCentredString((mx + mw + ax) / 2.0, ay + 52, "Direct HTTPS")
    c.setFont("Sans", 8.3)
    c.setFillColor(MUTED)
    c.drawCentredString((mx + mw + ax) / 2.0, ay + 29, "Entra / OIDC")

    # 5. Control Plane <-> 3 Backends (3 straight horizontal arrows)
    arrow(c, cx + cw, 476, rx, 476, color=AMBER_TEXT, lw=1.5, head=5.8, both=True)
    c.setFont("Mono", 8.2)
    c.setFillColor(AMBER_TEXT)
    c.drawCentredString((cx + cw + rx) / 2.0, 485, "GSSAPI")
    c.drawCentredString((cx + cw + rx) / 2.0, 463, "LDAPS/JWKS")

    arrow(c, cx + cw, 379, rx, 379, color=BRAND_DARK, lw=1.5, head=5.8, both=True)
    c.setFont("Mono", 8.2)
    c.setFillColor(BRAND_DARK)
    c.drawCentredString((cx + cw + rx) / 2.0, 388, "Postgres")
    c.drawCentredString((cx + cw + rx) / 2.0, 366, "TLS")

    arrow(c, cx + cw, 281, rx, 281, color=BRAND_DARK, lw=1.5, head=5.8, both=True)
    c.setFont("Mono", 8.2)
    c.setFillColor(BRAND_DARK)
    c.drawCentredString((cx + cw + rx) / 2.0, 290, "SHA-256")
    c.drawCentredString((cx + cw + rx) / 2.0, 268, ".zip API")

    # 6. Git CI -> Control Plane (clean orthogonal elbow, zero text overlap)
    ortho_arrow(c, [(gx + 92, gy + gh), (gx + 92, 213), (cx + cw - 18, 213), (cx + cw - 18, cy)], color=AMBER_TEXT, lw=1.6, head=6.0)
    c.setFont("MonoBold", 8.4)
    c.setFillColor(AMBER_TEXT)
    c.drawCentredString((cx + cw - 18 + gx + 92) / 2.0, 220, "HTTPS + OIDC / ap_pub_*")

    draw_takeaway(
        c,
        "One container to operate, zero proxy bottleneck — runtime MCP traffic flows directly to approved servers.",
        sub="Both local VDIs and cloud agents verify SHA-256 archives independently and never store secrets in agent configs or the control plane.",
    )


# ---------------------------------------------------------------------------
# Slide 06: Access Control Part 1 — Identity, Namespaces & Team RBAC
# ---------------------------------------------------------------------------
def slide_06_identity_rbac(c: Canvas) -> None:
    draw_chrome(
        c,
        6,
        "Kerberos  /  Entra OIDC  /  Scoped tokens",
        "Access control: identity, namespaces, and roles",
        "Reuses existing Windows Kerberos, AD security groups, Entra ID, and cloud OIDC — no separate user directory or passwords.",
    )

    # Top 3-column actor band
    draw_section_label(c, LEFT, 508, "1  Who can authenticate  (every API request is authenticated & scoped by identity type)", BRAND_DARK)
    aw = 324.0
    agap = 20.0
    ay = 342.0
    ah = 158.0

    actors = [
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "People  (VDI & Web Portal)",
         [
             ("Auth:", "Windows Kerberos Negotiate (stateless GSSAPI, no NTLM) → 15-min HS256 web portal JWT; or Entra delegated OIDC (scp required)."),
             ("Groups:", "Transitive AD/Entra security groups resolved live (security groups only — distribution lists excluded)."),
             ("Access:", "Full web portal, device setup/review, and team admin by role."),
         ]),
        (TEAL_BG, TEAL_BORDER, TEAL_TEXT, "Cloud Agents  (AKS / Containers)",
         [
             ("Auth:", "App-only OIDC workload identity (mapped to team namespaces) or SHA-256 hashed ap_read_* token."),
             ("Scope:", "Read-only (Member) on one team namespace — optionally narrowed to a single starter bundle."),
             ("Guard:", "Machine identity blocked from publishing & human mutations."),
         ]),
        (AMBER_BG, AMBER_BORDER, AMBER_TEXT, "CI / Git Pipelines",
         [
             ("Auth:", "App-only OIDC JWT (rejects scp human tokens) or SHA-256 hashed ap_pub_* token."),
             ("Scope:", "Publisher on one team namespace; ap_pub_* can pin strictly to one Git repository binding."),
             ("Guard:", "Limited to read, publish & telemetry; instant token revocation."),
         ]),
    ]
    for idx, (bg, bdr, col, title, bullets) in enumerate(actors):
        ax = LEFT + idx * (aw + agap)
        rrect(c, ax, ay, aw, ah, r=7, fill=bg, stroke=bdr, lw=0.9)
        c.setFont("SansBold", 13.0)
        c.setFillColor(col)
        c.drawString(ax + 14, ay + ah - 22, title)
        line(c, ax + 14, ay + ah - 30, ax + aw - 14, ay + ah - 30, color=bdr, lw=0.7)
        by = ay + ah - 46
        for bhead, bbody in bullets:
            c.setFont("SansBold", 10.3)
            c.setFillColor(col)
            c.drawString(ax + 14, by, bhead)
            by = draw_wrapped(c, bbody, ax + 58, by, aw - 72, font="Sans", size=10.1, leading=13.2, color=INK) - 4

    # Bottom Left: 3 Namespace Lanes
    draw_section_label(c, LEFT, 314, "2  Namespace lanes & quality tiers", BRAND_DARK)
    lanes = [
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "official", "Official tier",
         "Reserved namespace. Published by platform admins & approved publishers (or promoted by an admin)."),
        (GREEN_BG, GREEN_BORDER, GREEN_TEXT, "team", "Team tier",
         "Self-service team namespace (defaults Private). Optional independent verified-team badge beyond AD links."),
        (SLATE_BG, SLATE_BORDER, MUTED, "personal", "Community tier",
         "Auto-created on first human sign-in. Sharing publicly or with groups enforces the Shared discovery metadata floor."),
    ]
    ly = 248.0
    for bg, bdr, col, slug, tier, desc in lanes:
        rrect(c, LEFT, ly, 434, 58, r=6, fill=bg, stroke=bdr, lw=0.9)
        draw_pill(c, LEFT + 12, ly + 31, slug, DARK_BOX, WHITE, font="MonoBold", size=9.6, pad_x=8, h=19)
        c.setFont("SansBold", 11.4)
        c.setFillColor(col)
        c.drawString(LEFT + 92, ly + 36, tier)
        draw_wrapped(c, desc, LEFT + 12, ly + 20, 410, font="Sans", size=9.9, leading=12.6, color=INK)
        ly -= 68

    # Bottom Right: Team Role Hierarchy
    rx = 508.0
    rw = RIGHT - rx  # 558
    draw_section_label(c, rx, 314, "3  Team RBAC  (highest role across direct members + up to 50 live AD/Entra groups)", BRAND_DARK)
    rrect(c, rx, 112, rw, 194, r=7, fill=SLATE_BG, stroke=SLATE_BORDER, lw=0.9)

    roles = [
        (DARK_BOX, WHITE, "Owner",
         "Manage direct members (always ≥ 1 direct Owner), AD/Entra group bindings, OIDC publishers, ap_pub_*/ap_read_* tokens, Git bindings, access rules, revoke & delete."),
        (BRAND_MID, WHITE, "Publisher",
         "Publish & yank versions, deprecate packages, and manage bundles. Cannot alter visibility/access rules, tokens, bindings, or revoke."),
        (BLUE_BG, BLUE_TEXT, "Member",
         "Team insider: sees private team packages, pending/yanked versions, and team info. Read-only (also used by ap_read_* & cloud OIDC readers)."),
    ]
    ry = 258.0
    for idx, (pbg, pfg, rname, rdesc) in enumerate(roles):
        if idx > 0:
            line(c, rx + 110, ry + 42, rx + rw - 14, ry + 42, color=RULE_SOFT, lw=0.8)
            arrow(c, rx + 55, ry + 56, rx + 55, ry + 35, color=BRAND_DARK, lw=1.3, head=4.8)
        rrect(c, rx + 14, ry + 11, 82, 23, r=5, fill=pbg, stroke=BLUE_BORDER if pbg == BLUE_BG else None, lw=0.8)
        c.setFont("SansBold", 11.0)
        c.setFillColor(pfg)
        c.drawCentredString(rx + 55, ry + 18.5, rname)
        draw_wrapped(c, rdesc, rx + 110, ry + 31, rw - 124, font="Sans", size=10.0, leading=12.8, color=INK)
        ry -= 46.0

    # Admin & Blocked footer bar inside role card
    rrect(c, rx + 14, 120, rw - 28, 38, r=5, fill=ROSE_BG, stroke=ROSE_BORDER, lw=0.8)
    draw_runs(
        c,
        rx + 24,
        142,
        [
            ("Platform Admins ", "SansBold", 9.8, ROSE_TEXT),
            ("(AD/Entra admin group or named accounts): ", "Sans", 9.4, MUTED),
            ("govern MCP reviews, Official status & purge.", "Sans", 9.8, INK),
        ],
    )
    draw_runs(
        c,
        rx + 24,
        127,
        [
            ("Blocked users: ", "SansBold", 9.8, ROSE_TEXT),
            ("blocked from all write operations & personal items automatically flip private.", "Sans", 9.8, INK),
        ],
    )

    draw_takeaway(c, "Short-lived 15-min web portal JWTs and live AD/Entra security group resolution ensure access revocations converge quickly.")


# ---------------------------------------------------------------------------
# Slide 07: Access Control Part 2 — Visibility Rules & Enforcement
# ---------------------------------------------------------------------------
def slide_07_visibility(c: Canvas) -> None:
    draw_chrome(
        c,
        7,
        "public  /  private  /  inherit",
        "Access control: visibility rules and enforcement",
        "Namespaces set the default posture; packages inherit or override, and one engine filters every read path.",
    )

    # Left Column: Precedence & Bundle Diagrams
    lx, lw = LEFT, 526.0
    draw_section_label(c, lx, 508, "How visibility precedence resolves", BRAND_DARK)

    # Outer precedence card
    rrect(c, lx, 252, lw, 248, r=8, fill=SLATE_BG, stroke=SLATE_BORDER, lw=0.9)

    # Top Namespace Rule box
    rrect(c, lx + 16, 444, lw - 32, 42, r=6, fill=DARK_BOX)
    c.setFont("SansBold", 12.0)
    c.setFillColor(CODE_BLUE)
    c.drawString(lx + 28, 469, "Namespace Rule  (public  or  private)")
    c.setFont("Sans", 10.2)
    c.setFillColor(CODE_TEXT)
    c.drawString(lx + 28, 453, "New teams & Git bindings default to private · Optional namespace allow-list")

    # Branching arrows
    mid_x = lx + lw / 2.0
    ortho_arrow(c, [(mid_x - 100, 444), (mid_x - 100, 422)], color=GREEN_TEXT, lw=1.6, head=5.8)
    ortho_arrow(c, [(mid_x + 100, 444), (mid_x + 100, 422)], color=AMBER_TEXT, lw=1.6, head=5.8)

    # Left branch: inherit
    bw = (lw - 46) / 2.0
    rrect(c, lx + 16, 338, bw, 82, r=6, fill=GREEN_BG, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("MonoBold", 11.2)
    c.setFillColor(GREEN_TEXT)
    c.drawString(lx + 26, 401, "Package = inherit")
    c.setFont("SansBold", 9.5)
    c.setFillColor(MUTED)
    c.drawRightString(lx + 16 + bw - 10, 401, "(default)")
    draw_wrapped(
        c,
        "Keeps namespace public/private state AND unions namespace + package allow-lists.",
        lx + 26,
        381,
        bw - 20,
        font="Sans",
        size=10.6,
        leading=14.4,
        color=INK,
    )

    # Right branch: explicit override
    rrect(c, lx + 30 + bw, 338, bw, 82, r=6, fill=AMBER_BG, stroke=AMBER_BORDER, lw=0.9)
    c.setFont("MonoBold", 11.2)
    c.setFillColor(AMBER_TEXT)
    c.drawString(lx + 40 + bw, 401, "public  or  private")
    c.setFont("SansBold", 9.5)
    c.setFillColor(MUTED)
    c.drawRightString(lx + lw - 26, 401, "(explicit)")
    draw_wrapped(
        c,
        "Overrides namespace completely — replaces both visibility state and allow-list.",
        lx + 40 + bw,
        381,
        bw - 20,
        font="Sans",
        size=10.6,
        leading=14.4,
        color=INK,
    )

    # Allow-list box at bottom of precedence card
    rrect(c, lx + 16, 266, lw - 32, 60, r=6, fill=WHITE, stroke=BLUE_BORDER, lw=0.9)
    c.setFont("SansBold", 10.6)
    c.setFillColor(BLUE_TEXT)
    c.drawString(lx + 28, 307, "Allow-lists only (no deny rules · max 200 entries per target)")
    px = lx + 28
    px += draw_pill(c, px, 277, "Specific users", BLUE_BG, BLUE_TEXT, BLUE_BORDER, size=9.6, h=20) + 10
    px += draw_pill(c, px, 277, "Other team namespaces", GREEN_BG, GREEN_TEXT, GREEN_BORDER, size=9.6, h=20) + 10
    draw_pill(c, px, 277, "AD / Entra security groups", AMBER_BG, AMBER_TEXT, AMBER_BORDER, size=9.6, h=20)

    # Bottom Left: Bundles, GrantTeamItems & Cloud Agent Scoping
    draw_section_label(c, lx, 230, "Curated bundle access  (VDI onboarding & cloud agent scoping)", TEAL_TEXT)
    rrect(c, lx, 108, lw, 114, r=8, fill=TEAL_BG, stroke=TEAL_BORDER, lw=1.0)

    # Mini flow inside bundle card
    rrect(c, lx + 14, 166, 206, 42, r=5, fill=WHITE, stroke=TEAL_BORDER, lw=0.9)
    c.setFont("SansBold", 10.8)
    c.setFillColor(TEAL_TEXT)
    c.drawString(lx + 24, 192, "Visible Starter Bundle")
    c.setFont("Mono", 9.1)
    c.setFillColor(MUTED)
    c.drawString(lx + 24, 176, "team/ops-bot-kit (1–50 pkgs)")

    arrow(c, lx + 220, 187, lx + 286, 187, color=TEAL_TEXT, lw=1.6, head=5.8)
    c.setFont("SansBold", 8.4)
    c.setFillColor(TEAL_TEXT)
    c.drawCentredString(lx + 253, 194, "Grant team")
    c.drawCentredString(lx + 253, 174, "items")

    rrect(c, lx + 286, 166, 226, 42, r=5, fill=WHITE, stroke=TEAL_BORDER, lw=0.9)
    c.setFont("SansBold", 10.8)
    c.setFillColor(INK)
    c.drawString(lx + 296, 192, "Private Same-Team Items")
    c.setFont("Sans", 9.5)
    c.setFillColor(MUTED)
    c.drawString(lx + 296, 176, "Grants read access + preserves MCP review")

    draw_runs(
        c,
        lx + 14,
        147,
        [
            ("Bundle-scoped ", "SansBold", 10.2, TEAL_TEXT),
            ("ap_read_*", "MonoBold", 9.7, TEAL_TEXT),
            (" tokens restrict a cloud agent strictly to that bundle’s members —", "Sans", 10.2, INK),
        ],
    )
    c.setFont("Sans", 10.2)
    c.setFillColor(INK)
    c.drawString(lx + 14, 132.5, "every other package and bundle in the catalog returns 404.")

    # Right Column: 4 Uniform Enforcement Guarantees
    rx = 602.0
    rw = RIGHT - rx  # 464
    draw_section_label(c, rx, 508, "Uniform server-side enforcement guarantees", BRAND_DARK)

    cards = [
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "1  One access filter on every read path",
         "Catalog (with per-caller strong SHA-256 ETag), ranked search, recommendations, package details, file previews, and .zip archive downloads all execute through the exact same access rules."),
        (GREEN_BG, GREEN_BORDER, GREEN_TEXT, "2  No existence oracle (404, not 403)",
         "Packages a caller cannot see return 404 everywhere. Non-insiders never see yanked, purged, or pending-review newer versions, nor internal review notes; unreadable bundle members are omitted."),
        (AMBER_BG, AMBER_BORDER, AMBER_TEXT, "3  Profile attributes never grant access",
         "AD/Entra department and job title are strictly soft relevance signals that rank and group already-authorized packages — they can never widen visibility."),
        (ROSE_BG, ROSE_BORDER, ROSE_TEXT, "4  Widening triggers metadata & MCP gates",
         "Sharing a personal package validates discovery.yaml against the Shared quality floor. Exposing an external MCP server publicly or to AD/Entra groups requires admin approval before outsiders see it."),
    ]
    cy = 408.0
    for bg, bdr, col, title, body in cards:
        rrect(c, rx, cy, rw, 92, r=7, fill=bg, stroke=bdr, lw=0.9)
        c.setFont("SansBold", 12.2)
        c.setFillColor(col)
        c.drawString(rx + 14, cy + 72, title)
        draw_wrapped(c, body, rx + 14, cy + 54, rw - 28, font="Sans", size=10.2, leading=13.6, color=INK)
        cy -= 100.0

    draw_takeaway(c, "Whether an employee browses the web portal or a cloud agent runs export, the exact same access engine decides what exists.")


# ---------------------------------------------------------------------------
# Slide 08: MCP Security & Verified Installs
# ---------------------------------------------------------------------------
def slide_08_mcp_trust(c: Canvas) -> None:
    draw_chrome(
        c,
        8,
        "mcp-bridge  /  AllowedAuthDomains  /  AES-256-GCM",
        "Zero-secret MCP auth and verified local installs",
        "Credentials stay out of agent configs, tokens only reach IT-approved hosts, and browser installs are E2E verified.",
    )

    # --- TOP BAND: MCP Trust Tiers & Zero-Secret Auth (VDI + Cloud) ---
    rrect(c, LEFT, 294, CONTENT_W, 226, r=8, fill=SLATE_BG, stroke=SLATE_BORDER, lw=0.9)
    draw_section_label(c, LEFT + 16, 502, "MCP security boundary  /  Zero secrets in agent configs across local VDIs and cloud agents", BRAND_DARK)

    # Dual-path pipeline diagram (Row 1: VDI via mcp-bridge, Row 2: Cloud Agents direct HTTPS)
    r1y, rh_p = 463.0, 32.0
    r2y = 425.0

    # Row 1: Local VDI -> mcp-bridge -> Approved Remote MCP
    rrect(c, LEFT + 16, r1y, 204, rh_p, r=5, fill=WHITE, stroke=BLUE_BORDER, lw=0.9)
    c.setFont("SansBold", 10.4)
    c.setFillColor(INK)
    c.drawString(LEFT + 25, r1y + 18, "Local VDI Agent Config")
    c.setFont("Mono", 8.3)
    c.setFillColor(MUTED)
    c.drawString(LEFT + 25, r1y + 6.5, "command: agent-plugins, env: {}")

    arrow(c, LEFT + 220, r1y + rh_p / 2, LEFT + 278, r1y + rh_p / 2, color=INK, lw=1.5, head=5.5, both=True)
    c.setFont("MonoBold", 8.2)
    c.setFillColor(INK)
    c.drawCentredString(LEFT + 249, r1y + rh_p / 2 + 6, "stdio")

    rrect(c, LEFT + 278, r1y, 306, rh_p, r=5, fill=DARK_BOX)
    c.setFont("MonoBold", 10.3)
    c.setFillColor(CODE_GREEN)
    c.drawString(LEFT + 290, r1y + 18, "agent-plugins mcp-bridge")
    c.setFont("Sans", 8.8)
    c.setFillColor(CODE_TEXT)
    c.drawString(LEFT + 290, r1y + 6.5, "Declared ${VAR} · Kerberos / Entra · No redirects")

    arrow(c, LEFT + 584, r1y + rh_p / 2, LEFT + 764, r1y + rh_p / 2, color=BRAND_DARK, lw=1.5, head=5.8, both=True)
    c.setFont("MonoBold", 8.2)
    c.setFillColor(BRAND_DARK)
    c.drawCentredString(LEFT + 674, r1y + rh_p / 2 + 6, "HTTPS streamable-http")
    c.setFont("Sans", 8.0)
    c.setFillColor(MUTED)
    c.drawCentredString(LEFT + 674, r1y + rh_p / 2 - 11, "AllowedAuthDomains only")

    # Row 2: Cloud Agents -> Approved Remote MCP
    rrect(c, LEFT + 16, r2y, 568, rh_p, r=5, fill=TEAL_BG, stroke=TEAL_BORDER, lw=0.9)
    draw_runs(
        c,
        LEFT + 26,
        r2y + 12,
        [
            ("Cloud Agents (AKS / Docker)   ", "SansBold", 10.2, TEAL_TEXT),
            ("Pull approved HTTPS specs via ", "Sans", 9.5, INK),
            ("agent-plugins export", "MonoBold", 8.9, TEAL_TEXT),
            (" — zero static keys.", "Sans", 9.5, INK),
        ],
    )

    arrow(c, LEFT + 584, r2y + rh_p / 2, LEFT + 764, r2y + rh_p / 2, color=TEAL_TEXT, lw=1.5, head=5.8, both=True)
    c.setFont("MonoBold", 8.2)
    c.setFillColor(TEAL_TEXT)
    c.drawCentredString(LEFT + 674, r2y + rh_p / 2 + 6, "Direct HTTPS + Entra / OIDC")
    c.setFont("Sans", 8.0)
    c.setFillColor(MUTED)
    c.drawCentredString(LEFT + 674, r2y + rh_p / 2 - 11, "Workload identity")

    # Shared Right Box: Approved Remote MCP (spans both rows)
    rrect(c, LEFT + 764, r2y, 232, (r1y + rh_p) - r2y, r=6, fill=GREEN_BG, stroke=GREEN_BORDER, lw=1.0)
    c.setFont("SansBold", 11.6)
    c.setFillColor(GREEN_TEXT)
    c.drawString(LEFT + 776, r1y + 14, "Approved Remote MCP")
    draw_wrapped(
        c,
        "Internal or admin-reviewed HTTPS endpoints serving both local VDIs and cloud agents.",
        LEFT + 776,
        r1y - 2,
        208,
        font="Sans",
        size=9.4,
        leading=12.4,
        color=INK,
    )

    # Three compact cards underneath pipeline
    cw = 316.0
    cgap = 16.0
    cy = 306.0
    ch = 109.0
    mcp_cards = [
        (AMBER_BG, AMBER_BORDER, AMBER_TEXT, "1  Publish-time trust tiers",
         "Local stdio MCP servers are blocked on publish. Approved internal domains auto-approve as internal-remote; external-remote requires admin review when public or group-shared. Prior approval carries forward if the endpoint spec SHA-256 is unchanged."),
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "2  Declared-only secrets",
         "Agent configs never hold tokens or URLs. User variables live in HKCU\\Environment or 0600 ~/.config/agent-plugins/env. mcp-bridge expands only manifest-declared variables and blocks reserved system/proxy vars."),
        (TEAL_BG, TEAL_BORDER, TEAL_TEXT, "3  IT-locked auth boundary",
         "On Windows, HKLM\\...\\AllowedAuthDomains is authoritative (never HKCU) and fails closed if empty; HTTP redirects are disabled so tokens never leak. Cloud agents reach the same approved HTTPS endpoints using Entra/OIDC."),
    ]
    for idx, (bg, bdr, col, title, body) in enumerate(mcp_cards):
        cx = LEFT + 16 + idx * (cw + cgap)
        rrect(c, cx, cy, cw, ch, r=6, fill=bg, stroke=bdr, lw=0.8)
        c.setFont("SansBold", 11.0)
        c.setFillColor(col)
        c.drawString(cx + 12, cy + ch - 19, title)
        draw_wrapped(c, body, cx + 12, cy + ch - 34, cw - 24, font="Sans", size=9.4, leading=12.2, color=INK)

    # --- BOTTOM BAND: In-Browser Device Review ---
    rrect(c, LEFT, 108, CONTENT_W, 170, r=8, fill=SLATE_BG, stroke=SLATE_BORDER, lw=0.9)
    draw_section_label(c, LEFT + 16, 258, "In-browser device review (agent-plugins://review/)  /  Blocks untrusted links, forged previews & TOCTOU swaps", BRAND_DARK)

    rev_steps = [
        ("1", "Start session", "Browser", BLUE_BG, BLUE_BORDER, BLUE_TEXT,
         "Generates a fresh 32-byte AES-256-GCM key locally & starts a 180 s server session bound to (user, device). The server never sees the key."),
        ("2", "Link rendezvous", "OS Link", GREEN_BG, GREEN_BORDER, GREEN_TEXT,
         "Opens agent-plugins://review/<session>/<key> (no command in URI). Windowless launcher invokes the agent-plugins CLI as the same OS user & device."),
        ("3", "Local preview", "CLI", AMBER_BG, AMBER_BORDER, AMBER_TEXT,
         "The agent-plugins CLI reads catalog & ledger independently, pins expected archive SHA-256 digests, and posts the exact local preview + challenge UUID."),
        ("4", "Sealed confirm", "Browser → CLI", BLUE_BG, BLUE_BORDER, BLUE_TEXT,
         "Browser encrypts env vars with AES-256-GCM using the exact preview JSON as AAD. The CLI verifies AEAD + SHA-256 before writing disk."),
    ]
    rw = 228.0
    rgap = 22.0
    rx0 = LEFT + 16.0
    ry = 122.0
    rh = 124.0
    for idx, (num, heading, role_tag, bg, bdr, col, body) in enumerate(rev_steps):
        rx = rx0 + idx * (rw + rgap)
        rrect(c, rx, ry, rw, rh, r=6, fill=bg, stroke=bdr, lw=0.9)
        badge_circle(c, rx + 18, ry + rh - 18, 9.5, num, fill=DARK_BOX, fg=WHITE, font_size=9.5)
        c.setFont("SansBold", 11.4)
        c.setFillColor(col)
        c.drawString(rx + 33, ry + rh - 22, heading)
        tw_tag = pdfmetrics.stringWidth(role_tag, "SansBold", 8.0) + 12
        draw_pill(c, rx + rw - 10 - tw_tag, ry + rh - 26, role_tag, WHITE, col, bdr, font="SansBold", size=8.0, pad_x=6, h=16)
        draw_wrapped(c, body, rx + 12, ry + rh - 41, rw - 24, font="Sans", size=9.6, leading=12.6, color=INK)
        if idx < 3:
            arrow(c, rx + rw + 2, ry + rh / 2, rx + rw + rgap - 2, ry + rh / 2, color=BRAND_DARK, lw=1.6, head=6.0)

    draw_takeaway(c, "Prompt injection or forged links cannot silently install plugins, and agent configs never hold corporate secrets.")


# ---------------------------------------------------------------------------
# Slide 09: Publishing & Validation
# ---------------------------------------------------------------------------
def slide_09_publishing(c: Canvas) -> None:
    draw_chrome(
        c,
        9,
        "/publish  /  publish-repo  /  --if-plan",
        "Publish safely from a desktop or Git CI",
        "Both AI-assisted desktop authoring and Git CI pass through one shared validator and bound two-step plans.",
    )

    # Top Converging Pipeline
    draw_section_label(c, LEFT, 508, "Two publishing paths, one validation & release gate", BRAND_DARK)

    # Lane A: AI Agent (/publish) or Web Portal
    rrect(c, LEFT, 404, 488, 94, r=7, fill=GREEN_BG, stroke=GREEN_BORDER, lw=0.9)
    c.setFont("SansBold", 12.6)
    c.setFillColor(GREEN_TEXT)
    c.drawString(LEFT + 14, 478, "Path A  ·  AI Agent (/publish) or Web Portal")
    rrect(c, LEFT + 14, 434, 460, 34, r=5, fill=DARK_BOX)
    draw_runs(
        c,
        LEFT + 22,
        447,
        [
            ("Agent runs: ", "Mono", 9.0, CODE_MUTED),
            ("author init", "MonoBold", 9.1, CODE_GREEN),
            (" → ", "Mono", 9.0, CODE_MUTED),
            ("validate", "MonoBold", 9.1, CODE_BLUE),
            (" + ", "Mono", 9.0, CODE_MUTED),
            ("discovery test", "MonoBold", 9.1, CODE_BLUE),
            (" → ", "Mono", 9.0, CODE_MUTED),
            ("--dry-run", "MonoBold", 9.1, CODE_AMBER),
            (" → ", "Mono", 9.0, CODE_MUTED),
            ("--if-plan", "MonoBold", 9.1, CODE_GREEN),
        ],
    )
    c.setFont("Sans", 9.9)
    c.setFillColor(INK)
    c.drawString(LEFT + 14, 415, "Ask your agent to /publish — you approve the preview (or upload directly in the web portal).")

    # Lane B: Git CI
    rrect(c, LEFT, 294, 488, 94, r=7, fill=BLUE_BG, stroke=BLUE_BORDER, lw=0.9)
    c.setFont("SansBold", 12.6)
    c.setFillColor(BLUE_TEXT)
    c.drawString(LEFT + 14, 368, "Path B  ·  Git CI  (Azure Pipelines, GitHub, GitLab, Jenkins)")
    rrect(c, LEFT + 14, 324, 460, 34, r=5, fill=DARK_BOX)
    draw_runs(
        c,
        LEFT + 22,
        337,
        [
            ("PR (no creds): ", "Mono", 9.3, CODE_MUTED),
            ("validate --repo", "MonoBold", 9.5, CODE_BLUE),
            ("  |  main: ", "Mono", 9.3, CODE_MUTED),
            ("publish-repo --dry-run", "MonoBold", 9.5, CODE_AMBER),
            (" → ", "Mono", 9.3, CODE_MUTED),
            ("--if-plan", "MonoBold", 9.5, CODE_GREEN),
        ],
    )
    c.setFont("Sans", 10.0)
    c.setFillColor(INK)
    c.drawString(LEFT + 14, 305, "Authenticates via OIDC or binding-pinned ap_pub_*; all-or-nothing preflight before writing any package.")

    # Converging arrows to Shared Gate
    gx, gy, gw, gh = 582, 294, 232, 204
    ortho_arrow(c, [(LEFT + 488, 451), (562, 451), (562, 412), (gx, 412)], color=GREEN_TEXT, lw=1.7, head=6.0)
    ortho_arrow(c, [(LEFT + 488, 341), (562, 341), (562, 380), (gx, 380)], color=BLUE_TEXT, lw=1.7, head=6.0)

    # Middle Dark Gate Box
    rrect(c, gx, gy, gw, gh, r=8, fill=DARK_BOX)
    c.setFont("SansBold", 12.2)
    c.setFillColor(CODE_AMBER)
    c.drawString(gx + 16, gy + gh - 26, "Shared Validator & Plan")
    line(c, gx + 16, gy + gh - 36, gx + gw - 16, gy + gh - 36, color=HexColor("#2c4a6e"), lw=0.8)
    gate_items = [
        ("Shared validation engine", "Identical rules run offline before upload and on the server."),
        ("Bound planId (30 min)", "Pins actor, visibility, digests, live revisions & policy digest."),
        ("Drift protection (409)", "Commit aborts if anything changed; retries replay idempotently."),
    ]
    gcy = gy + gh - 56
    for gt, gd in gate_items:
        c.setFont("SansBold", 10.6)
        c.setFillColor(CODE_GREEN)
        c.drawString(gx + 16, gcy, gt)
        gcy = draw_wrapped(c, gd, gx + 16, gcy - 14, gw - 32, font="Sans", size=9.6, leading=12.5, color=CODE_TEXT) - 7

    # Arrow to Immutable Release
    rx = 846.0
    rw = RIGHT - rx  # 220
    arrow(c, gx + gw, 396, rx, 396, color=BRAND_DARK, lw=1.7, head=6.2)

    rrect(c, rx, gy, rw, gh, r=8, fill=BLUE_BG, stroke=BRAND_MID, lw=1.1)
    c.setFont("SansBold", 12.2)
    c.setFillColor(BLUE_TEXT)
    c.drawString(rx + 14, gy + gh - 26, "Immutable Release")
    line(c, rx + 14, gy + gh - 36, rx + rw - 14, gy + gh - 36, color=BLUE_BORDER, lw=0.8)
    rel_items = [
        ("Monotonic SemVer", "Release versions only; never reused after yank or purge."),
        ("Artifact Keeper .zip", "SHA-256 verified on upload and every client download."),
        ("VDI & Cloud ready", "Live immediately for 15-min VDI sync and cloud export."),
    ]
    rcy = gy + gh - 56
    for rt, rd in rel_items:
        c.setFont("SansBold", 10.6)
        c.setFillColor(BLUE_TEXT)
        c.drawString(rx + 14, rcy, rt)
        rcy = draw_wrapped(c, rd, rx + 14, rcy - 14, rw - 28, font="Sans", size=9.6, leading=12.5, color=INK) - 7

    # Bottom 3 Safeguard Cards
    bw = 324.0
    bgap = 20.0
    by = 108.0
    bh = 166.0
    safeguards = [
        (ROSE_BG, ROSE_BORDER, ROSE_TEXT, "1  What the shared validator blocks",
         [
             "Compiled binaries (.exe, .dll, .msi, .so, .dylib, .sys)",
             "Local stdio MCP servers (only remote HTTPS allowed)",
             "15+ secret patterns & key files (.env, .pfx, PEM, tokens, literal MCP headers)",
             "Zip bombs (>50 MB / 2,000 files), symlinks & path traversal",
         ]),
        (BLUE_BG, BLUE_BORDER, BLUE_TEXT, "2  Git single source of truth",
         [
             "Team repo bindings enforce globally disjoint sourceRoots across all teams",
             "Git-managed packages block direct desktop & web portal edits (409) until detached",
             "CI cannot silently hijack unmanaged packages (owner must adopt into Git first)",
             "OIDC subject matching repoUrl marks provenance as verified",
         ]),
        (GREEN_BG, GREEN_BORDER, GREEN_TEXT, "3  Metadata updates without reinstalls",
         [
             "Update descriptions, tags & search examples anytime — without bumping SemVer or forcing fleet reinstalls",
             "contentDigest hashes installed runtime files (excluding discovery.yaml)",
             "listingDigest tracks discovery metadata and bumps listingRevision independently",
         ]),
    ]
    for idx, (bg, bdr, col, title, bullets) in enumerate(safeguards):
        bx = LEFT + idx * (bw + bgap)
        rrect(c, bx, by, bw, bh, r=7, fill=bg, stroke=bdr, lw=0.9)
        c.setFont("SansBold", 11.8)
        c.setFillColor(col)
        c.drawString(bx + 14, by + bh - 22, title)
        line(c, bx + 14, by + bh - 30, bx + bw - 14, by + bh - 30, color=bdr, lw=0.7)
        ty = by + bh - 46
        for item in bullets:
            c.setFont("SansBold", 10.0)
            c.setFillColor(col)
            c.drawString(bx + 14, ty, "·")
            ty = draw_wrapped(c, item, bx + 25, ty, bw - 38, font="Sans", size=9.7, leading=12.6, color=INK) - 3.5

    draw_takeaway(c, "Authors get fast offline checks and exact previews via /publish; teams get reproducible, tamper-proof Git releases.")


# ---------------------------------------------------------------------------
# Slide 10: Governance, Lifecycle & Adoption
# ---------------------------------------------------------------------------
def slide_10_governance(c: Canvas) -> None:
    draw_chrome(
        c,
        10,
        "Yank  /  Revoke  /  Admin console",
        "Lifecycle controls, governance, and adoption",
        "Manage package lifecycles across local VDIs and cloud agents with full auditability and privacy-safe metrics.",
    )

    # Top 4-row Lifecycle Action Table (clipped cleanly to rounded corners)
    tx, ty, tw, th = LEFT, 336, CONTENT_W, 184

    c.saveState()
    clip = c.beginPath()
    clip.roundRect(tx, ty, tw, th, 7.0)
    c.clipPath(clip, stroke=0, fill=0)

    # Table base fill & header
    c.setFillColor(WHITE)
    c.rect(tx, ty, tw, th, stroke=0, fill=1)
    c.setFillColor(DARK_BOX)
    c.rect(tx, ty + th - 30, tw, 30, stroke=0, fill=1)

    cols = [
        (tx + 16, "ACTION"),
        (tx + 182, "WHO CAN RUN IT"),
        (tx + 358, "CATALOG & CLOUD EXPORTS"),
        (tx + 694, "EXISTING VDI MACHINES"),
    ]
    c.setFont("SansBold", 10.0)
    c.setFillColor(CODE_BLUE)
    for cx_col, label in cols:
        c.drawString(cx_col, ty + th - 19, label)

    rows = [
        (WHITE, INK, "Yank version", "Publisher, Owner, Admin",
         "Hides version from new installs; falls back to prior good version.",
         "Existing VDI installs keep working (no forced removal)."),
        (ROSE_BG, ROSE_TEXT, "Revoke package", "Team Owner, Admin",
         "Removed from catalog immediately; cloud export fails closed.",
         "Kill switch: auto-uninstalled on next 15m sync (admin revokes locked)."),
        (WHITE, INK, "Purge archive", "Platform Admin only",
         "Permanently deletes .zip blob from Artifact Keeper (leaked secret).",
         "Cannot be unyanked or re-downloaded; version permanently burned."),
        (SLATE_BG, INK, "Detach / Adopt Git", "Team Owner, Admin",
         "Switches ownership cleanly between Git CI and direct publishing.",
         "Invalidates pending publish plans; preserves live installed version."),
    ]
    row_h = (th - 30) / 4.0
    for idx, (rbg, acol, act, who, cat_eff, vdi_eff) in enumerate(rows):
        ry = ty + th - 30 - (idx + 1) * row_h
        c.setFillColor(rbg)
        c.rect(tx, ry, tw, row_h, stroke=0, fill=1)
        if idx > 0:
            line(c, tx, ry + row_h, tx + tw, ry + row_h, color=RULE_SOFT, lw=0.7)

        draw_wrapped_vcenter(c, act, tx + 16, ry, row_h, 156, font="SansBold", size=11.4, leading=13.5, color=acol)
        draw_wrapped_vcenter(c, who, tx + 182, ry, row_h, 166, font="Sans", size=10.4, leading=13.0, color=MUTED)
        draw_wrapped_vcenter(c, cat_eff, tx + 358, ry, row_h, 322, font="Sans", size=10.2, leading=13.0, color=INK)
        draw_wrapped_vcenter(
            c,
            vdi_eff,
            tx + 694,
            ry,
            row_h,
            tw - 710,
            font="SansBold" if acol == ROSE_TEXT else "Sans",
            size=10.2,
            leading=13.0,
            color=ROSE_TEXT if acol == ROSE_TEXT else INK,
        )
    c.restoreState()

    # Crisp outer border over clipped table
    rrect(c, tx, ty, tw, th, r=7, fill=None, stroke=SLATE_BORDER, lw=0.9)

    # Bottom 2-column split: Admin Console + Privacy-Safe Telemetry
    bw = 496.0
    by = 112.0
    bh = 206.0

    # Left: Admin Console (/admin)
    rrect(c, LEFT, by, bw, bh, r=8, fill=BLUE_BG, stroke=BLUE_BORDER, lw=0.9)
    draw_section_label(c, LEFT + 16, by + bh - 20, "Admin console (/admin)  /  Central governance", BLUE_TEXT)
    admin_items = [
        ("Pending MCP reviews", "Inspect external remote servers, side effects, and manifest contradictions; approve or reject with required note."),
        ("Trust & curation", "Grant independent verified-team badges, promote/demote Official packages, and curate taxonomy systems."),
        ("Immutable audit trail", "Full audit and approval logs for MCP reviews, revocations, Official promotions, and access-rule changes."),
    ]
    ay = by + bh - 42
    for idx, (at, ad) in enumerate(admin_items):
        if idx > 0:
            line(c, LEFT + 16, ay + 12, LEFT + bw - 16, ay + 12, color=BLUE_BORDER, lw=0.7)
        c.setFont("SansBold", 11.6)
        c.setFillColor(BLUE_TEXT)
        c.drawString(LEFT + 16, ay, at)
        ay = draw_wrapped(c, ad, LEFT + 16, ay - 15, bw - 32, font="Sans", size=10.3, leading=13.5, color=INK) - 10

    # Right: Privacy-Safe Telemetry
    rx = LEFT + bw + 20.0
    rrect(c, rx, by, bw, bh, r=8, fill=GREEN_BG, stroke=GREEN_BORDER, lw=0.9)
    draw_section_label(c, rx + 16, by + bh - 20, "Privacy-safe adoption & MCP telemetry", GREEN_TEXT)
    tel_items = [
        ("VDI & cloud adoption", "7-day / 30-day active users, multi-device health (Windows VDI + WSL), AI agent mix, and top packages across VDI and cloud exports."),
        ("Department privacy floor (≥ 5 users)", "Department adoption breakdowns and “Popular with peers” social proof automatically suppress cohorts under 5 users."),
        ("Zero-payload MCP metrics", "mcp-bridge rolls up per-tool call counts, error classes, and p50/p95 latency — never prompts, arguments, or results."),
    ]
    ty_r = by + bh - 42
    for idx, (tt, td) in enumerate(tel_items):
        if idx > 0:
            line(c, rx + 16, ty_r + 12, rx + bw - 16, ty_r + 12, color=GREEN_BORDER, lw=0.7)
        c.setFont("SansBold", 11.6)
        c.setFillColor(GREEN_TEXT)
        c.drawString(rx + 16, ty_r, tt)
        ty_r = draw_wrapped(c, td, rx + 16, ty_r - 15, bw - 32, font="Sans", size=10.3, leading=13.5, color=INK) - 10

    draw_takeaway(
        c,
        "One control plane to curate trusted plugins, revoke risky ones across VDI and cloud, and measure adoption safely.",
        sub="Zero-admin adoption for employees, headless delivery for cloud agents, and verifiable security from Git to runtime.",
    )


def build_pdf(out_path: Path) -> None:
    register_fonts()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    c = Canvas(str(out_path), pagesize=(W, H))
    c.setTitle("Agent Plugins | One platform to distribute and govern AI agent capabilities")
    c.setAuthor("Agent Plugins")
    c.setCreator("Agent Plugins")
    c.setSubject(
        "Platform overview, VDI and cloud-agent delivery, the agent-plugins CLI, discovery, architecture, access control, MCP trust, publishing, and governance"
    )

    slides = [
        slide_01_overview,
        slide_02_how_it_works,
        slide_03_the_cli,
        slide_04_discovery,
        slide_05_architecture,
        slide_06_identity_rbac,
        slide_07_visibility,
        slide_08_mcp_trust,
        slide_09_publishing,
        slide_10_governance,
    ]
    for fn in slides:
        fn(c)
        c.showPage()

    c.save()


if __name__ == "__main__":
    repo_root = Path(__file__).resolve().parent.parent
    out = repo_root / "docs" / "agent-plugins-overview.pdf"
    build_pdf(out)
    print(f"Wrote {out} ({out.stat().st_size:,} bytes)")
