"""Build the leadership briefing, independently of the technical overview.

    uv run scripts/generate_leadership_pdf.py

docs/briefing contains browser captures of the portal with the development
catalog. The review shows a simulated device response, and the dashboard
contains only demo identities. Replace those captures when the UI changes.
"""

# /// script
# requires-python = ">=3.10"
# dependencies = ["reportlab>=4.2,<5"]
# ///
from math import atan2, cos, sin
from pathlib import Path

from reportlab.lib.colors import HexColor
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen.canvas import Canvas

DOCS = Path(__file__).resolve().parents[1] / "docs"
FONTS = Path("/usr/share/fonts/truetype")
W, H = 1120, 700
L, R = 56, 1064
NAVY, INK, BLUE, TEAL = "#10243E", "#142A44", "#2C54AD", "#006E68"
BG, WHITE, MUTED, RULE = "#FBFCFA", "#FFFFFF", "#405872", "#CEDAE5"
ICE, AQUA, PALE = "#EAF1FC", "#E0F4EF", "#C7D9F2"
MINT, SKY, GOLD, RED = "#80E6D1", "#97BFFF", "#FFD592", "#9E3A31"
TOPICS = [
    "Command line",
    "Discovery",
    "Infrastructure",
    "Access rules",
    "Connection security",
    "Releases",
]


def box(x, y, w, h, fill, r=0, edge=None):
    c.setFillColor(HexColor(fill))
    if edge:
        c.setStrokeColor(HexColor(edge))
        c.setLineWidth(1)
    c.roundRect(x, H - y - h, w, h, r, stroke=int(bool(edge)), fill=1)


def line(x, y, a, b, color=RULE, width=1):
    c.setLineWidth(width)
    c.setStrokeColor(HexColor(color))
    c.line(x, H - y, a, H - b)


def shape(points, fill, edge=None, width=1):
    path = c.beginPath()
    path.moveTo(points[0][0], H - points[0][1])
    for x, y in points[1:]:
        path.lineTo(x, H - y)
    path.close()
    c.setFillColor(HexColor(fill))
    c.setLineWidth(width)
    if edge:
        c.setStrokeColor(HexColor(edge))
    c.drawPath(path, stroke=int(bool(edge)), fill=1)


def arrow(x, y, a, b, col=BLUE, width=2):
    angle = atan2(b - y, a - x)
    line(x, y, a, b, col, width)
    shape(
        [(a, b)]
        + [(a - 10 * cos(angle + t), b - 10 * sin(angle + t)) for t in (-0.5, 0.5)],
        col,
    )


def txt(x, y, s, size=18, font="Body", col=INK, align="left", limit=None):
    width = pdfmetrics.stringWidth(s, font, size)
    start = x - {"left": 0, "right": width, "center": width / 2}[align]
    if start < 0 or start + width > W or (limit and width > limit):
        raise ValueError(f"Slide {page} needs {width:.1f} points for {s}")
    c.setFillColor(HexColor(col))
    c.setFont(font, size)
    c.drawString(start, H - y, s)


def para(x, y, s, w, size=19, col=MUTED, font="Body", lead=None, lines=4):
    parts = []
    for block in s.split("\n"):
        row = ""
        for word in block.split():
            more = (row + " " + word).strip()
            if pdfmetrics.stringWidth(more, font, size) > w:
                parts.append(row)
                row = word
            else:
                row = more
        parts.append(row)
    if len(parts) > lines:
        raise ValueError(f"Slide {page} expected {lines} lines, got {parts}")
    for i, row in enumerate(parts):
        txt(x, y + (lead or size * 1.31) * i, row, size, font, col, limit=w + 1)


def label(x, y, s, col=BLUE, align="left"):
    txt(x, y, s.upper(), 13.5, "Black", col, align)


def logo(x, y, w, dark=False):
    for i, col in enumerate(
        [BLUE, "#709DE9", "#2B4984"] if not dark else [WHITE, SKY, "#668CD9"]
    ):
        cy = y + i * w * 0.244
        shape(
            [
                (x, cy),
                (x + w * 0.5, cy - w * 0.24),
                (x + w, cy),
                (x + w * 0.5, cy + w * 0.24),
            ],
            col,
        )


def link(x, y, w, h, n):
    c.linkRect("", f"pg{n}", (x, H - y - h, x + w, H - y), thickness=0)


def start(n, title, section, subtitle=None, dark=False, ref=None):
    global page
    page = n
    c.bookmarkPage(f"pg{n}", fit="Fit")
    c.addOutlineEntry(f"{n:02}   {title}", f"pg{n}")
    box(0, 0, W, H, NAVY if dark else BG)
    fg, muted, accent, rule = (
        (WHITE, PALE, MINT, "#37516F") if dark else (INK, MUTED, BLUE, RULE)
    )
    logo(L, 33, 27, dark)
    txt(94, 46, "Agent Plugins", 19, "Black", fg)
    link(L, 16, 175, 42, 1)
    label(R, 45, section, accent, "right")
    line(L, 68, R, 68, rule)
    if n != 1:
        txt(L - 1, 132, title, 38 if n <= 10 else 35, "Title", fg, limit=1010)
        if subtitle:
            txt(L, 174, subtitle, 20, "Body", muted, limit=1008)
    line(L, 642, R, 642, rule)
    if n > 10:
        for i, name in enumerate(TOPICS):
            x = [56, 214, 340, 515, 666, 889][i]
            txt(
                x,
                675,
                name,
                14,
                "Black" if n == 11 + i else "Body",
                accent if n == 11 + i else muted,
            )
            link(x, 650, pdfmetrics.stringWidth(name, "Black", 14) + 9, 35, 11 + i)
            if n == 11 + i:
                line(
                    x, 642, x + pdfmetrics.stringWidth(name, "Black", 14), 642, BLUE, 3
                )
    else:
        txt(L, 675, "Leadership briefing", 15, "Bold", muted)
        target = ref or 11
        name = "Technical appendix" if not ref else f"Appendix   /   {TOPICS[ref - 11]}"
        txt(940, 675, name + "   →", 15, "Bold", accent, "right")
        link(642, 650, 305, 35, target)
    txt(R, 675, f"{n:02}   /   16", 14, "Bold", muted, "right")


def capture(name, x, y, w, edge=RULE, shadow="#E0E9F2", height=None):
    im = ImageReader(str(DOCS / "briefing" / f"{name}.png"))
    iw, ih = im.getSize()
    full_height = w * ih / iw
    h = height or full_height
    box(x + 4, y + 7, w, h, shadow, 10)
    c.saveState()
    path = c.beginPath()
    path.roundRect(x, H - y - h, w, h, 10)
    c.clipPath(path, stroke=0)
    c.drawImage(im, x, H - y - full_height, width=w, height=full_height, mask="auto")
    c.restoreState()
    c.setStrokeColor(HexColor(edge))
    c.setLineWidth(1)
    c.roundRect(x, H - y - h, w, h, 10, stroke=1, fill=0)


def step(x, y, num, heading, body, w=355):
    box(x, y - 22, 32, 32, ICE, 16)
    txt(x + 16, y + 1, str(num), 16, "Black", BLUE, "center")
    txt(x + 46, y, heading, 21, "Black", INK, limit=w - 46)
    para(x + 46, y + 31, body, w - 46, 18.5, lines=3)


def note(text, y=586):
    line(L, y - 19, L, y + 7, TEAL, 4)
    txt(L + 16, y, text, 18, "Bold", TEAL, limit=990)


def waves(x, y):
    c.setLineWidth(0.85)
    for i in range(19):
        c.setStrokeColor(HexColor("#2D5282" if i % 3 else "#3B69A5"))
        c.bezier(
            x,
            H - y,
            x + 246,
            H - y + 125 - i * 16,
            x + 266,
            H - y - 200 + i * 7,
            x + 650,
            H - y + 108 - i * 9,
        )


def cover():
    start(
        1,
        "A shared marketplace for AI skills and tools",
        "Platform overview",
        dark=True,
    )
    waves(633, 354)
    # The portal mark, expanded into three offset isometric layers.
    for j, (top, side, border) in enumerate(
        [
            ("#184386", "#143669", "#6594DE"),
            ("#2576A4", "#17547C", "#71C8E6"),
            ("#3969CC", "#234B9D", "#9CBDFF"),
        ]
    ):
        x, y, w = 852, 404 - 79 * j, 166

        layer = [(x - w, y), (x, y - 86), (x + w, y), (x, y + 86)]

        shape([(a, b + 26) for a, b in layer], NAVY, border, 0.8)
        shape(
            [
                (x - w, y),
                (x, y + 86),
                (x + w, y),
                (x + w, y + 13),
                (x, y + 99),
                (x - w, y + 13),
            ],
            side,
            border,
        )
        shape(layer, top, border, 1.4)
        if j == 2:
            for dy in [23, 0, -23]:
                if dy == -23:
                    shape(
                        [
                            (x - 48, y + dy),
                            (x, y + dy - 24),
                            (x + 48, y + dy),
                            (x, y + dy + 24),
                        ],
                        WHITE,
                    )
                else:
                    shape(
                        [
                            (x - 48, y + dy),
                            (x - 35, y + dy - 7),
                            (x, y + dy + 11),
                            (x + 35, y + dy - 7),
                            (x + 48, y + dy),
                            (x, y + dy + 24),
                        ],
                        MINT if dy == 23 else SKY,
                    )
    label(L, 157, "Internal marketplace", MINT)
    txt(L - 3, 233, "A shared marketplace", 52, "Title", WHITE)
    txt(L - 3, 300, "for AI skills and tools", 52, "Title", WHITE)
    para(
        L,
        369,
        "Teams publish the procedures and tools they use. Colleagues can find these plugins in one place and use them in local agents or cloud agents.",
        548,
        23,
        PALE,
        lines=4,
    )
    line(L, 522, 578, 522, "#395779")
    txt(L, 598, "100+", 57, "Black", MINT)
    txt(219, 566, "users in an informal internal pilot", 21, "Bold", WHITE)
    txt(
        219,
        596,
        "Other internal systems are starting to adopt Agent Plugins.",
        18,
        "Body",
        PALE,
    )


def basics():
    start(
        2,
        "What teams can share",
        "Marketplace",
        "A plugin gives an AI agent instructions, a connection to a tool, or both.",
        ref=12,
    )
    capture("discover", L, 214, 554)
    label(L, 631, "Marketplace  /  Demo catalog")
    for i, (head, body) in enumerate(
        [
            (
                "Skills",
                "A skill teaches an AI agent a procedure, such as how to investigate a failed overnight job.",
            ),
            (
                "Connected tools",
                "The Model Context Protocol (MCP) lets an AI agent call a service, such as a data warehouse, with the required credentials.",
            ),
            (
                "Starter bundles",
                "New data engineers can install a collection of skills and tools together, including the team’s troubleshooting guide.",
            ),
        ]
    ):
        y = 252 + 137 * i
        if i:
            line(653, y - 40, R, y - 40)
        txt(653, y, head, 25, "Black", BLUE if i != 1 else TEAL)
        para(653, y + 32, body, 404, 18.5, lines=4)


def scenario():
    start(3, "“What went wrong overnight?”", "Illustrative workflow", dark=True)
    txt(
        L,
        177,
        "A morning report is late. An analyst asks the AI agent to use the team’s triage skill.",
        21,
        "Body",
        PALE,
    )
    for i, (title, body) in enumerate(
        [
            (
                "Follow the team’s procedure",
                "The skill guides the AI agent to find the first error in the job log and assess its impact.",
            ),
            (
                "Check the data",
                "With authorized warehouse access, the AI agent checks when the data last changed.",
            ),
            (
                "Prepare an update",
                "The AI agent drafts a short explanation for the analyst to check before sharing.",
            ),
        ]
    ):
        y = 257 + 138 * i
        if i < 2:
            line(75, y + 17, 75, y + 111, "#47668E", 1.5)
        box(56, y - 25, 38, 38, "#1E4166", 19)
        txt(75, y + 1, str(i + 1), 18, "Black", MINT, "center")
        txt(115, y, title, 22, "Black", WHITE)
        para(115, y + 33, body, 383, 18.5, PALE, lines=3)
    box(549, 221, 515, 373, WHITE, 13)
    label(582, 264, "Example draft  /  For review", TEAL)
    txt(582, 313, "Morning report delayed", 29, "Title")
    line(582, 335, 1026, 335)
    for i, (h, b) in enumerate(
        [
            ("Impact", "The report still shows yesterday’s figures."),
            ("Cause", "The overnight data feed did not arrive."),
            (
                "Next step",
                "Operations will check the feed and rerun the report once it arrives.",
            ),
        ]
    ):
        y = 380 + i * 68
        txt(582, y, h, 18, "Black", BLUE)
        para(691, y, b, 333, 18, INK, lines=3)


def install():
    start(
        4,
        "Installing plugins in local agents",
        "Employee experience",
        "Employees select local agents during setup. They can install plugins in those agents without administrator rights.",
        ref=15,
    )
    step(
        L,
        253,
        1,
        "Find the skill",
        "Search by task or ask an AI agent for a marketplace link.",
        356,
    )
    step(
        L,
        386,
        2,
        "Check the details",
        "Check the publisher, read the instructions and review which local agents will change.",
        360,
    )
    step(
        L,
        526,
        3,
        "Confirm and use it",
        "New skills default to manual use. Employees choose whether to allow automatic use.",
        363,
    )
    capture("triage", 449, 215, 615, height=119)
    arrow(756, 345, 756, 375)
    capture("review", 492, 385, 528, edge="#9AB2D6", shadow="#C8D6E8")
    label(449, 624, "Plugin details and install review  /  Demo device")


def publishing():
    start(
        5,
        "How a team shares its work",
        "Publishing",
        "Authors can start with a skill they already use. Teams can also publish from a shared code repository.",
        ref=16,
    )
    for i, (title, body) in enumerate(
        [
            (
                "Individual author",
                "Search for similar work first. Ask an AI agent to help draft a plugin, or upload it in the portal and review the release.",
            ),
            (
                "Engineering team",
                "Keep the plugin in Git. A pipeline checks proposed changes and publishes from the team’s repository.",
            ),
        ]
    ):
        y = 217 + 193 * i
        box(L, y, 433, 167, ICE if i == 0 else AQUA, 10)
        txt(81, y + 42, title, 23, "Black", BLUE if i == 0 else TEAL)
        para(81, y + 76, body, 386, 18, INK, lines=4)
        line(489, y + 83, 534, y + 83, BLUE, 2)
    line(534, 300, 534, 493, BLUE, 2)
    arrow(534, 397, 582, 397)
    box(583, 217, 481, 360, NAVY, 10)
    label(613, 260, "Shared release checks", MINT)
    for i, (h, b) in enumerate(
        [
            (
                "Validate the contents",
                "Check structure and look for restricted files and exposed credentials.",
            ),
            (
                "Confirm the release",
                "Check the files and sharing settings against the preview. Flag external tools for review when required.",
            ),
            (
                "Publish to the catalog",
                "People with access can find the new version and see who maintains it.",
            ),
        ]
    ):
        y = [297, 386, 495][i]
        txt(613, y, h, 20, "Black", WHITE)
        para(613, y + 26, b, 423, 17.5, PALE, lines=3)
    note(
        "Publishing checks reduce risk. The team still needs to test what its plugin does.",
        617,
    )


def delivery():
    start(
        6,
        "One catalog serves local agents and cloud agents",
        "Distribution",
        "The same plugin can support an employee at a desk and an automated job in the cloud.",
        ref=11,
    )
    box(L, 214, 1008, 69, NAVY, 10)
    logo(381, 242, 25, True)
    txt(426, 256, "Data Engineering Starter Kit", 21, "Bold", WHITE)
    for i, (title, body, update, examples) in enumerate(
        [
            (
                "Local agents",
                "An employee selects local agents in the web portal. The Agent Plugins CLI installs the kit’s plugins in those agents.",
                "The CLI checks every 15 minutes for updates. It skips pinned versions and pauses changes that need approval.",
                "Cursor, GitHub Copilot and Codex",
            ),
            (
                "Cloud agent",
                "An automated job uses its own identity to download the plugins it can access at build time or startup.",
                "The workload owner decides when to refresh the files. A running copy keeps its current version until replaced.",
                "Containers, scheduled jobs and Kubernetes",
            ),
        ]
    ):
        x = 72 + i * 517
        col = TEAL if i else BLUE
        arrow(x + 223, 283, x + 223, 322, col)
        txt(x, 362, title, 24, "Black", col)
        para(x, 404, body, 448, 19, INK, lines=3)
        para(x, 499, update, 450, 19, lines=4)
        txt(x, 603, examples, 17.5, "Bold", col)
    line(562, 339, 562, 612)


def architecture():
    start(
        7,
        "Where the data goes",
        "Architecture",
        "The marketplace distributes plugins. The AI agent calls connected systems directly.",
        ref=13,
    )
    label(L, 237, "When a team publishes or installs")
    for i, (head, body) in enumerate(
        [
            ("Publishing team", "Supplies instructions and tool connection details."),
            ("Marketplace", "Checks access and delivers the plugin files."),
            ("Local agent or cloud agent", "Uses the plugin in its own environment."),
        ]
    ):
        x = [56, 414, 772][i]
        box(x, 256, 292, 135, NAVY if i == 1 else ICE, 10)
        txt(x + 20, 298, head, 20.5, "Black", WHITE if i == 1 else BLUE, limit=259)
        para(x + 20, 334, body, 252, 18, PALE if i == 1 else INK, lines=2)
        if i != 2:
            arrow(x + 292, 324, x + 355, 324)
    label(L, 460, "When an AI agent uses a tool", TEAL)
    box(L, 481, 650, 121, AQUA, 10)
    txt(78, 521, "Connected business system", 21, "Black", TEAL)
    para(
        78,
        553,
        "The service checks the caller’s credentials and decides which data or actions it permits.",
        578,
        18.5,
        INK,
        lines=2,
    )
    line(911, 392, 911, 544, TEAL, 2.5)
    arrow(911, 544, 707, 544, TEAL, 2.5)
    txt(892, 479, "Direct tool call", 18, "Bold", TEAL, "right")
    txt(892, 506, "over HTTPS", 18, "Body", TEAL, "right")
    line(928, 562, 928, 392, TEAL, 2)
    line(706, 562, 928, 562, TEAL, 2)
    arrow(928, 410, 928, 392, TEAL, 2)
    txt(720, 592, "Tool result", 16.5, "Bold", TEAL)


def access():
    start(
        8,
        "Who can see, publish and use plugins?",
        "Access and ownership",
        "Employees sign in with their work identity. Team roles and security groups determine marketplace access.",
        ref=14,
    )
    label(56, 240, "Within a team")
    for i, (role, action) in enumerate(
        [
            ("Member", "Find and use the team’s private plugins."),
            (
                "Publisher",
                "Publish new versions, maintain bundles and withdraw a release.",
            ),
            (
                "Owner",
                "Manage who has access, connect publishing pipelines and revoke a plugin.",
            ),
        ]
    ):
        y = 294 + i * 106
        line(L, y - 32, 542, y - 32)
        txt(L, y, role, 21, "Black", BLUE)
        para(182, y, action, 346, 18.5, INK, lines=3)
    box(576, 214, 488, 390, NAVY, 12)
    label(608, 258, "Example  /  Data Engineering", MINT)
    txt(608, 315, "Can I query the warehouse?", 27, "Title", WHITE)
    para(
        608,
        363,
        "An employee may be able to install the overnight triage skill while the warehouse connector remains restricted to the data team.",
        422,
        19,
        PALE,
        lines=4,
    )
    line(608, 471, 1032, 471, "#3B5574")
    para(
        608,
        513,
        "Even with the connector installed, the warehouse decides which records the caller can read.",
        422,
        20,
        WHITE,
        "Bold",
        lines=3,
    )


def table(headers, rows, widths, top=211, height=78, sz=17.5, mono=False):
    assert sum(widths) == 1008
    box(L, top, 1008, 44, NAVY, 6)
    x = L
    for head, w in zip(headers, widths, strict=True):
        txt(x + 16, top + 28, head, 16, "Bold", WHITE, limit=w - 25)
        x += w
    for i, row in enumerate(rows):
        y = top + 44 + i * height
        x = L
        if i % 2 == 0:
            box(L, y, 1008, height, "#F0F5FA")
        for j, (s, w) in enumerate(zip(row, widths, strict=True)):
            font = "Black" if j == 0 else "Mono" if j == 1 and mono else "Body"
            col = BLUE if j == 0 else TEAL if mono and j == 1 else INK
            size = sz - 2 if font == "Mono" else sz
            para(
                x + 16,
                y + 28,
                s,
                w - 29,
                size,
                col,
                font,
                lead=sz * 1.22,
                lines=3 if height >= 79 else 2,
            )
            x += w
        line(L, y + height, R, y + height)


def lifecycle():
    start(
        9,
        "How teams respond to a faulty release",
        "Risk and response",
        "An owner can withdraw one faulty release or revoke the whole plugin.",
        ref=16,
    )
    table(
        ["Action", "New installations", "Existing copies"],
        [
            (
                "Withdraw a version",
                "The catalog offers an earlier eligible version if one is available.",
                "Installed copies can stay in use. Unpinned desktops may return to an earlier version on sync.",
            ),
            (
                "Revoke a plugin",
                "The marketplace stops offering it for new downloads.",
                "Managed desktops remove it at the next successful sync. Cloud owners must replace deployed copies.",
            ),
            (
                "Purge an archive",
                "An administrator permanently deletes the stored release file.",
                "Copies already distributed may remain. If a credential leaked, its owner must rotate it.",
            ),
        ],
        [216, 357, 435],
        height=100,
        sz=18,
    )
    note("An offline device must reconnect before it can receive a revocation.", 607)


def governance():
    start(10, "Who keeps shared plugins useful?", "Operating model", dark=True)
    txt(
        L,
        176,
        "As more teams rely on a plugin, they need a named owner and a way to report problems.",
        20,
        "Body",
        PALE,
    )
    label(L, 236, "Proposed responsibilities", MINT)
    for i, (who, what) in enumerate(
        [
            (
                "Publishing teams",
                "Test the workflow, maintain its instructions and respond when a release breaks.",
            ),
            (
                "IT and security",
                "Set authentication policy and review external tools before wider sharing.",
            ),
            (
                "Platform operators",
                "Maintain the service, track adoption and investigate failed connections.",
            ),
        ]
    ):
        y = 285 + i * 111
        txt(L, y, who, 21.5, "Black", WHITE)
        para(L, y + 31, what, 397, 18.5, PALE, lines=3)
    label(491, 236, "Admin dashboard  /  Demo data only", MINT)
    capture("admin", 491, 253, 573, edge="#456185", shadow="#0C1B30", height=241)
    para(
        491,
        535,
        "Device check-ins measure reach. For the triage skill, teams could also track time to the first accurate update.",
        566,
        17.5,
        PALE,
        lines=2,
    )
    txt(
        L,
        612,
        "One team maintains the procedure. Colleagues and cloud agents can reuse it wherever they work.",
        19,
        "Bold",
        MINT,
    )


def appendix(n, title, sub):
    start(n, title, f"Technical appendix    /    {n - 10} of 6", sub)


def cli():
    appendix(
        11,
        "How agents and pipelines use the command line",
        "The agent-plugins executable runs on Windows and Linux. Agents can request structured JSON output.",
    )
    table(
        ["Task", "Command after agent-plugins", "Result"],
        [
            (
                "Find a plugin",
                'search "overnight" --json',
                "Returns visible matches and marketplace links for review.",
            ),
            (
                "Check a device",
                "doctor --json",
                "Checks setup, authentication and network connectivity.",
            ),
            (
                "Check a draft",
                "validate . --audience shared",
                "Runs local checks against the requirements for shared plugins.",
            ),
            (
                "Export a bundle",
                "export data-team/starter-kit\n--out /app/plugins",
                "Writes skills, connector definitions and a record of versions and digests.",
            ),
            (
                "Inspect a plugin",
                "show data-team/overnight-triage\n--include-files --json",
                "Lists the plugin files and shows the instructions for each skill.",
            ),
        ],
        [201, 371, 436],
        top=205,
        height=67,
        sz=17,
        mono=True,
    )
    note(
        "Cloud jobs need a marketplace URL and a workload identity or scoped read token.",
        621,
    )


def discovery():
    appendix(
        12,
        "How a search finds the right skill",
        "The portal and command line rank plugins the caller can access. Authors can test how a draft ranks.",
    )
    box(L, 217, 501, 376, NAVY, 10)
    label(82, 260, "Example  /  Overnight job diagnosis", MINT)
    for i, (caption, example) in enumerate(
        [
            ("Should match", "“Which step failed last night?”"),
            ("Should also match", "“Who owns the failed job?”"),
            ("Should not match", "“Restart the overnight load.”"),
        ]
    ):
        y = 320 + i * 99
        txt(82, y, caption, 17, "Bold", SKY if i != 2 else GOLD)
        txt(82, y + 38, example, 23, "Title", WHITE)
    for i, (head, body) in enumerate(
        [
            (
                "Describe the task",
                "The discovery.yaml file describes systems, capabilities, aliases and side effects. A shared listing needs at least three positive and two negative examples.",
            ),
            (
                "Test the match",
                "The discovery test command checks example prompts. With --live, it compares the draft against the caller’s visible catalog.",
            ),
            (
                "Tune the listing",
                "Search examples test ranking. They are excluded from the search index. Teams can refine a listing without reinstalling the skill.",
            ),
        ]
    ):
        y = [240, 390, 516][i]
        txt(597, y, head, 21, "Black", BLUE)
        para(597, y + 31, body, 458, 17.5, INK, lines=4)


def infra():
    appendix(
        13,
        "What IT operates",
        "A Rust service hosts the web portal and API. It relies on the corporate directory, a database and archive storage.",
    )
    for i, (h, b) in enumerate(
        [
            ("Desktop helper", "Windows or Linux\nLocal install records in SQLite"),
            ("Cloud workload", "Exports plugin files at build time or startup"),
            (
                "Publishing pipeline",
                "Sends a release preview and commits a checked plan",
            ),
        ]
    ):
        y = 212 + 116 * i
        box(L, y, 279, 98, ICE, 8)
        txt(72, y + 28, h, 18, "Black", BLUE)
        para(72, y + 54, b, 250, 16, INK, lines=2)
        line(335, y + 49, 362, y + 49, BLUE, 2)
    line(362, 261, 362, 493, BLUE, 2)
    arrow(362, 377, 394, 377)
    box(394, 212, 315, 330, NAVY, 10)
    label(416, 250, "Marketplace service", MINT)
    for i, (h, b) in enumerate(
        [
            ("Portal and API", "Sign-in, catalog, search and access checks"),
            (
                "Release service",
                "Validation, approval records and archive verification",
            ),
            ("Device reviews", "Short-lived sessions held in server memory"),
        ]
    ):
        y = 293 + i * 90
        txt(416, y, h, 19, "Black", WHITE)
        para(416, y + 25, b, 254, 16.5, PALE, lines=2)
    line(709, 377, 741, 377, TEAL, 2)
    line(741, 261, 741, 493, TEAL, 2)
    for i, (h, b) in enumerate(
        [
            ("Corporate identity", "Windows sign-in, directory groups and Entra ID"),
            (
                "PostgreSQL 16",
                "Catalog, permissions, audit events and device check-ins",
            ),
            ("Artifact Keeper", "Versioned archives with SHA-256 integrity checks"),
        ]
    ):
        y = 212 + 116 * i
        arrow(741, y + 49, 770, y + 49, TEAL)
        box(770, y, 294, 98, AQUA, 8)
        txt(788, y + 28, h, 18, "Black", TEAL)
        para(788, y + 54, b, 262, 16, INK, lines=2)
    para(
        L,
        585,
        "Device reviews currently assume one server instance. During an outage, installed files remain on devices, but fresh access checks, updates and revocations resume when devices reconnect.",
        1008,
        18,
        INK,
        lines=2,
    )


def identity():
    appendix(
        14,
        "How access rules apply",
        "Search, plugin details and downloads use the same server-side visibility rules.",
    )
    table(
        ["Caller", "Identity", "Scope"],
        [
            (
                "Employee",
                "Windows single sign-on or delegated Entra identity",
                "Direct membership and directory security groups determine team roles.",
            ),
            (
                "Cloud reader",
                "OIDC workload identity or scoped read token",
                "Read-only access. Teams can limit read tokens to one bundle.",
            ),
            (
                "Publishing pipeline",
                "OIDC workload identity or publishing token",
                "Team publishing rights. A token can be limited to one repository.",
            ),
        ],
        [225, 319, 464],
        height=76,
        sz=17.5,
    )
    for i, (h, b) in enumerate(
        [
            (
                "Sharing defaults",
                "New teams default to private. A plugin can inherit the team’s rules and add readers, or replace the inherited rules with an explicit policy.",
            ),
            (
                "Bundles and private items",
                "A bundle normally omits inaccessible items. An explicit setting can grant access to private items from the same team. Tool review rules still apply.",
            ),
        ]
    ):
        x = L + i * 520
        txt(x, 531, h, 20, "Black", BLUE)
        para(x, 561, b, 480, 17.5, INK, lines=4)


def security():
    appendix(
        15,
        "What the marketplace checks",
        "Installation, automatic sign-in and tool execution each have a separate control.",
    )
    table(
        ["Stage", "How it works", "Limit or responsibility"],
        [
            (
                "Publish a tool",
                "Only remote HTTPS connectors can be published. Administrators can allow automatic approval for internal domains.",
                "External connectors require review for public or directory-group sharing. An unchanged specification can retain approval.",
            ),
            (
                "Confirm an install",
                "The Agent Plugins CLI checks the device and installed state. The browser binds encrypted approval to the exact preview.",
                "The review session lasts three minutes. The CLI checks the approval and package digest before writing files.",
            ),
            (
                "Connect at runtime",
                "The desktop bridge keeps secret values out of agent configuration. It restricts automatic corporate sign-in to allowed hosts.",
                "IT can enforce AllowedAuthDomains by Windows machine policy. Cloud workloads must supply their own service credentials.",
            ),
            (
                "Measure use",
                "The bridge reports tool names, counts, error categories and latency. Its usage reports omit prompts, arguments and results.",
                "Reports can identify the caller. Department summaries require at least five active users. Remote systems have their own logging policies.",
            ),
        ],
        [184, 410, 414],
        top=206,
        height=96,
        sz=16.5,
    )


def releases():
    appendix(
        16,
        "How a release reaches users",
        "An author or pipeline previews the change. The server checks the plan again before committing it.",
    )
    table(
        ["Step", "Control", "Operational detail"],
        [
            (
                "1   Validate",
                "The client and server check for unsafe archive paths, prohibited binaries, invalid packages and known secret patterns.",
                "Local validation runs offline. The server preview uploads candidate files without publishing them.",
            ),
            (
                "2   Preview",
                "The plan records the publisher, audience, file digests, current revisions and policy.",
                "The plan expires after 30 minutes. If the underlying state changes, the publisher must obtain a fresh preview.",
            ),
            (
                "3   Release",
                "The server records a versioned archive. A client checks the downloaded archive against its SHA-256 digest.",
                "Git-managed plugins block direct edits until an owner detaches them. Listing-only edits can keep the same release version.",
            ),
            (
                "4   Refresh",
                "Desktop sync updates unpinned plugins. Each cloud export records the versions it resolved from a bundle.",
                "A bundle can change membership. Offline exports may use cached files. Rebuild or redeploy to replace existing copies.",
            ),
        ],
        [181, 414, 413],
        top=205,
        height=93,
        sz=16.5,
    )


def build():
    global c
    for key, file in [
        ("Body", "lato/Lato-Regular"),
        ("Bold", "lato/Lato-Bold"),
        ("Black", "lato/Lato-Heavy"),
        ("Title", "dejavu/DejaVuSerifCondensed"),
        ("Mono", "noto/NotoSansMono-Regular"),
    ]:
        pdfmetrics.registerFont(TTFont(key, str(FONTS / (file + ".ttf"))))
    out = DOCS / "agent-plugins-leadership.pdf"
    c = Canvas(str(out), pagesize=(W, H), pageCompression=1, invariant=True)
    c.setTitle("Agent Plugins | A shared marketplace for AI skills and tools")
    c.setAuthor("Agent Plugins")
    c.setSubject("Leadership briefing and technical appendix")
    for draw in (
        cover,
        basics,
        scenario,
        install,
        publishing,
        delivery,
        architecture,
        access,
        lifecycle,
        governance,
        cli,
        discovery,
        infra,
        identity,
        security,
        releases,
    ):
        draw()
        c.showPage()
    c.save()


if __name__ == "__main__":
    build()
