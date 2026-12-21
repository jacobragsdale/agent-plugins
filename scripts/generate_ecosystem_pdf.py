"""Generate the system overview with the original deck's drawing primitives.

Run with uv run scripts/generate_ecosystem_pdf.py. Keep terminology aligned
with docs/agent-plugins-terminology.md. The browser captures in docs/briefing
use a demo catalog and a simulated installation review.
"""

# /// script
# requires-python = ">=3.10"
# dependencies = ["reportlab>=4.2,<5"]
# ///
from pathlib import Path

import generate_overview_pdf as base
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase.pdfmetrics import stringWidth
from reportlab.pdfgen.canvas import Canvas

DOCS = Path(__file__).resolve().parents[1] / "docs"
L, R, W, H = 54, 1066, 1120, 700
INK, NAVY, BLUE, TEAL, AMBER = (
    base.INK,
    base.DARK_BOX,
    base.BRAND_DARK,
    base.GREEN_TEXT,
    base.AMBER_TEXT,
)
WHITE, GRAY, RULE = base.WHITE, base.MUTED, base.RULE
MINT, SKY = base.CODE_GREEN, base.CODE_BLUE
LOCAL = (base.BLUE_BG, base.BLUE_BORDER, BLUE)
CLOUD = (base.TEAL_BG, base.TEAL_BORDER, base.TEAL_TEXT)
TEAM = (base.GREEN_BG, base.GREEN_BORDER, TEAL)
GOLD = (base.AMBER_BG, base.AMBER_BORDER, AMBER)
SLATE = (base.SLATE_BG, base.SLATE_BORDER, BLUE)
DARK = (NAVY, None, WHITE)
TABS = [
    "Overview",
    "Discovery",
    "Local agents",
    "Publishing",
    "Cloud agents",
    "Architecture",
    "Access",
    "MCP security",
    "Updates",
    "Governance",
]
BODY = "Sans"
BOLD = "SansHeavy"


def text(x, y, s, size=15, font=BODY, color=INK, w=None, align="left"):
    length = stringWidth(s, font, size)
    start = x - length * {"left": 0, "right": 1, "center": 0.5}[align]
    if start < 0 or start + length > W or (w and length > w + 0.1):
        raise ValueError(f"Slide {num}: {s} needs {length:.1f} of {w} pt")
    c.setFillColor(color)
    c.setFont(font, size)
    c.drawString(start, H - y, s)


def paragraph(x, y, s, w, size=15.5, maxlines=4, color=INK, font=BODY, leading=None):
    rows = base.wrap_text(s, font, size, w)
    if len(rows) > maxlines:
        raise ValueError(
            f"Slide {num} needs {len(rows)} lines instead of {maxlines}: {rows}"
        )
    for i, row in enumerate(rows):
        text(x, y + i * (leading or 1.25 * size), row, size, font, color, w)


def box(x, y, w, h, theme=SLATE, r=8):
    base.rrect(c, x, H - y - h, w, h, r, theme[0], theme[1], 0.95)


def rule(x, y, a, b, col=RULE, lw=1):
    base.line(c, x, H - y, a, H - b, col, lw)


def flow(x, y, a, b, col=BLUE, both=False):
    base.arrow(c, x, H - y, a, H - b, col, 1.8, 7, both)


def tag(x, y, s, col=BLUE):
    text(x, y, s.upper(), 12.5, BOLD, col)


def card(x, y, w, h, head, detail, theme=SLATE, size=15.5, heading=18):
    box(x, y, w, h, theme)
    text(x + 17, y + 29, head, heading, BOLD, theme[2], w - 33)
    lines = int((h - 63) / (size * 1.25)) + 1
    paragraph(
        x + 17, y + 54, detail, w - 34, size, lines, WHITE if theme == DARK else INK
    )


def shot(image, x, y, w, h):
    img = ImageReader(str(DOCS / "briefing" / (image + ".png")))
    iw, ih = img.getSize()
    ih = w * ih / iw
    assert ih >= h
    c.saveState()
    clip = c.beginPath()
    clip.roundRect(x, H - y - h, w, h, 8)
    c.clipPath(clip, stroke=0, fill=0)
    c.drawImage(img, x, H - y - ih, w, ih, mask="auto")
    c.restoreState()
    base.rrect(c, x, H - y - h, w, h, 8, None, RULE)


def start(i, title, summary, context):
    global num
    num = i
    c.bookmarkPage(f"page{i}", fit="Fit")
    c.addOutlineEntry(f"{i:02}   {title}", f"page{i}")
    box(0, 0, W, H, (base.BG, None, INK), 0)
    base.draw_brand_mark(c, L, 648, 28)
    text(91, 46, "Agent Plugins", 21.5, BOLD)
    rule(242, 26, 242, 49)
    text(258, 45, "Internal marketplace", 16, "SansBold", GRAY)
    text(R, 45, context, 14, "SansBold", BLUE, align="right")
    rule(L, 65, R, 65)
    text(L - 1, 117, title, 35, "Serif", INK, 1013)
    text(L, 155, summary, 18, "SansMed", GRAY, 1012)
    rule(L, 644, R, 644)
    widths = [stringWidth(t, BOLD, 12.5) for t in TABS]
    gap = (944 - L - sum(widths)) / (len(TABS) - 1)
    x = L
    for j, (tab, width) in enumerate(zip(TABS, widths, strict=True), 1):
        text(x, 674, tab, 12.5, BOLD if i == j else "SansMed", BLUE if i == j else GRAY)
        if j == i:
            rule(x, 644, x + width, 644, BLUE, 3)
        c.linkRect("", f"page{j}", (x - 5, 12, x + width + 5, 54), thickness=0)
        x += width + gap
    text(R, 674, f"{i:02}   /   10", 13, "Mono", GRAY, align="right")


def takeaway(s):
    rule(L + 1, 602, L + 1, 626, BLUE, 3)
    text(L + 14, 620, s, 16.5, "SansBold", INK, 995)


def table(y, headers, widths, rows, height, size=15.5, mono=None):
    assert sum(widths) == 1012
    box(L, y, 1012, 39, DARK, 5)
    x = L
    for head, width in zip(headers, widths, strict=True):
        text(x + 15, y + 25, head, 15, BOLD, WHITE, width - 27)
        x += width
    for i, record in enumerate(rows):
        top = y + 39 + i * height
        box(
            L, top, 1012, height, (base.SLATE_BG if i % 2 == 0 else WHITE, None, INK), 0
        )
        x = L
        for j, (s, w) in enumerate(zip(record, widths, strict=True)):
            sz = size - 1.9 if j == mono else size
            font = "Mono" if j == mono else BOLD if j == 0 else BODY
            color = TEAL if j == mono else BLUE if j == 0 else INK
            lines = len(base.wrap_text(s, font, sz, w - 30))
            used = (lines - 1) * size * 1.22 + sz
            if used > height - 10:
                raise ValueError(
                    f"Slide {num} row {i} needs {used:.1f} pt in {height} for {s}"
                )
            paragraph(
                x + 15,
                top + (height - used) / 2 + sz * 0.82,
                s,
                w - 30,
                sz,
                lines,
                color,
                font,
                size * 1.22,
            )
            x += w
        rule(L, top + height, R, top + height)


def overview():
    start(
        1,
        "One marketplace for local and cloud AI agents",
        "Teams publish a plugin once. Agent Plugins installs it in local agents or exports it for cloud agents.",
        "Publishing   /   Distribution   /   Governance",
    )
    tag(L, 201, "Who publishes", TEAL)
    tag(344, 201, "Plugins and starter bundles")
    tag(812, 201, "Where plugins run")
    card(
        L,
        218,
        255,
        138,
        "Individual authors",
        "An author can prepare a plugin with an AI agent or upload it directly through the web portal.",
        TEAM,
    )
    card(
        L,
        373,
        255,
        138,
        "Engineering teams",
        "Teams can publish versioned plugins from a Git repository through a continuous integration (CI) pipeline.",
        TEAM,
    )
    box(344, 218, 433, 293, DARK)
    for i, (head, body) in enumerate(
        [
            (
                "Skills",
                "A plugin can include skills, which tell an AI agent how to perform a task such as tracing a failed job.",
            ),
            (
                "MCP server definitions",
                "A plugin can connect an AI agent to a remote server that offers tools via the Model Context Protocol (MCP).",
            ),
            (
                "Starter bundles",
                "Teams group plugins by role. A new analyst can start with the skills and tools the team already uses.",
            ),
        ]
    ):
        y = 251 + 94 * i
        if i:
            rule(365, y - 30, 756, y - 30, base.DARK_BOX_ALT, 2)
        text(365, y, head, 18, BOLD, MINT)
        paragraph(365, y + 23, body, 391, 15.4, 2, WHITE)
    card(
        812,
        218,
        254,
        138,
        "Local agents",
        "Employees choose local agents such as Cursor or GitHub Copilot on a workstation or virtual desktop.",
        LOCAL,
    )
    card(
        812,
        373,
        254,
        138,
        "Cloud agents",
        "A deployment pipeline exports plugins for cloud agents that run in containers or scheduled jobs.",
        CLOUD,
    )
    for y in (287, 442):
        flow(309, y, 343, y, TEAL)
        flow(777, y, 811, y, BLUE if y < 350 else CLOUD[2])
    box(L, 534, 1012, 88, SLATE)
    text(74, 592, "100+", 38, BOLD, BLUE)
    text(184, 569, "users in an informal internal pilot", 18, BOLD)
    text(
        184,
        596,
        "Other internal systems are starting to adopt Agent Plugins.",
        16,
        BODY,
        GRAY,
    )
    rule(648, 551, 648, 605)
    paragraph(
        672,
        561,
        "Employees can reuse another team’s expertise. IT can set sign-in policies and review external tool connections.",
        371,
        15.4,
        3,
    )


def discovery():
    start(
        2,
        "How employees and AI agents find plugins",
        "Employees can browse the web portal or ask an AI agent to search the catalog. Both routes respect the same access rules.",
        "Web portal   /   Agent Plugins CLI",
    )
    tag(L, 201, "Web portal   /   Demo catalog")
    shot("discover", L, 217, 513, 362)
    tag(593, 201, "An analyst asks a local agent")
    box(593, 217, 473, 115, DARK)
    text(
        610,
        247,
        "“Find a skill to check failed overnight jobs.”",
        18,
        "SansBold",
        WHITE,
    )
    text(610, 276, "The local agent uses the Agent Plugins command-line", 15, BODY, SKY)
    text(610, 297, "interface (CLI) to search the marketplace.", 15, BODY, SKY)
    text(610, 319, 'agent-plugins search "overnight" --json', 13.4, "Mono", MINT)
    card(
        593,
        345,
        473,
        112,
        "Example match   /   Overnight Batch Triage",
        "The local agent recommends the Data Engineering team’s skill for diagnosing overnight failures and links to the plugin in the web portal.",
        LOCAL,
    )
    card(
        593,
        470,
        473,
        109,
        "How the marketplace ranks results",
        "Search matches terms against descriptions, aliases and capabilities in discovery.yaml. It favors Official plugins and plugins from verified teams.",
        SLATE,
        15,
    )
    takeaway(
        "The analyst can read the skill’s instructions before installing the plugin in a local agent."
    )


def local():
    start(
        3,
        "Installing plugins in local agents",
        "Employees review changes in the web portal. The Agent Plugins CLI applies them to the selected local agents.",
        "Local agents   /   Setup and sync",
    )
    for i, (heading, body) in enumerate(
        [
            (
                "Set up once",
                "Sign in with a work account. Run the setup wizard and select the local agents to connect. No administrator rights are required.",
            ),
            (
                "Review the plugin",
                "Check who published the plugin and what it contains. The CLI shows which local agents will change and flags new MCP connections.",
            ),
            (
                "Confirm in the web portal",
                "The CLI verifies the downloaded files and installs the plugin in the selected local agents. New skills run on request by default.",
            ),
        ]
    ):
        x = L + 349 * i
        card(x, 193, 314, 158, f"{i + 1}    {heading}", body, LOCAL, 15.5, 17.5)
        if i != 2:
            flow(x + 314, 272, x + 348, 272)
    tag(L, 387, "Installation review   /   Demo data")
    shot("review", L, 402, 462, 169)
    tag(546, 387, "What happens after confirmation")
    for i, (h, b) in enumerate(
        [
            (
                "Shared skills",
                "Other compatible local agents may also see skills in a shared folder. MCP connections are configured per local agent.",
            ),
            (
                "Background sync",
                "The CLI checks for plugin updates in local agents every 15 minutes. Employees can pin a version and choose whether a skill can run automatically.",
            ),
        ]
    ):
        y = 426 + i * 92
        text(546, y, h, 17.5, BOLD, BLUE)
        paragraph(546, y + 24, b, 514, 15.4, 3)
    takeaway(
        "The analyst runs Overnight Batch Triage in a local agent to identify the failed job and draft a status update."
    )


def publish():
    start(
        4,
        "Two ways to publish a plugin",
        "Authors and CI pipelines use the same validation rules. The marketplace checks each release against its preview.",
        "Authoring   /   Validation   /   Release",
    )
    tag(L, 199, "Publishing paths", TEAL)
    tag(502, 199, "Marketplace checks")
    tag(827, 199, "Release")
    card(
        L,
        215,
        409,
        127,
        "Individual author",
        "An author can ask an AI agent to run /publish or upload a plugin in the web portal. The author reviews the files and intended audience.",
        TEAM,
        15.5,
        17.5,
    )
    card(
        L,
        358,
        409,
        127,
        "CI pipeline from Git",
        "The CI pipeline checks pull requests. After a merge, it previews and publishes the release from the linked Git repository.",
        TEAM,
        15.5,
    )
    for y in (279, 422):
        flow(463, y, 501, y, TEAL)
    box(502, 215, 287, 270, DARK)
    for i, (h, b) in enumerate(
        [
            (
                "Validate files",
                "Check for prohibited binaries, unsafe paths and signs of exposed credentials.",
            ),
            (
                "Verify the release plan",
                "The publisher, files and access rules must match the preview. The plan expires after 30 minutes.",
            ),
        ]
    ):
        y = 248 + 122 * i
        text(520, y, h, 17.5, BOLD, MINT)
        paragraph(520, y + 25, b, 251, 15.3, 5, WHITE)
    flow(789, 349, 826, 349)
    box(827, 215, 239, 270, LOCAL)
    text(844, 248, "Versioned plugin", 18, BOLD, BLUE)
    paragraph(
        844,
        277,
        "The marketplace stores a versioned archive and records its SHA-256 digest.",
        205,
        15.5,
        4,
    )
    rule(844, 359, 1049, 359, LOCAL[1])
    paragraph(
        844,
        390,
        "The CLI checks each download against the digest to detect changes to the archive.",
        205,
        15.5,
        5,
    )
    box(L, 504, 1012, 79, SLATE)
    text(71, 536, "Discovery checks", 17.5, BOLD, BLUE)
    paragraph(
        242,
        535,
        "For a shared skill, authors supply at least three example requests that should match and two that should not. They can test the skill against other plugins in the catalog.",
        803,
        15.5,
        2,
    )
    takeaway(
        "Teams can improve a plugin listing without reinstalling the plugin in local agents or redeploying cloud agents."
    )


def cloud():
    start(
        5,
        "How cloud agents use the same plugins",
        "A deployment pipeline uses the Agent Plugins CLI to export a plugin or starter bundle for a cloud agent.",
        "Cloud agents   /   Build and deployment",
    )
    box(L, 188, 1012, 102, DARK)
    tag(L + 18, 215, "Example   /   Data Engineering Starter Kit", MINT)
    text(
        L + 18,
        248,
        "agent-plugins export data-team/starter-kit --out /app/plugins",
        17,
        "Mono",
        WHITE,
    )
    text(
        L + 18,
        274,
        "The export includes skill files, MCP server definitions and a record of the plugin versions and archive digests.",
        15.5,
        BODY,
        SKY,
    )
    table(
        310,
        ["Delivery", "Local agents", "Cloud agents"],
        [180, 416, 416],
        [
            (
                "Identity",
                "The CLI uses the employee’s work identity to access the marketplace.",
                "The deployment pipeline uses a workload identity or a scoped read token.",
            ),
            (
                "Plugin files",
                "The CLI installs the plugin in selected local agents after the employee confirms.",
                "The CLI exports the files at build time or startup. The cloud agent loads them from the export.",
            ),
            (
                "Tool access",
                "The CLI connects local agents to MCP servers using the employee’s configured credentials.",
                "The cloud agent needs its own credentials to call tools through an MCP server.",
            ),
            (
                "Updates",
                "The CLI checks for changes every 15 minutes and respects pinned versions.",
                "The deployment owner chooses when to export again and refresh the cloud agent.",
            ),
        ],
        60,
        15,
    )
    takeaway(
        "A cloud agent can run Overnight Batch Triage on a schedule and draft the same status update before the analyst signs in."
    )


def architecture():
    start(
        6,
        "System architecture",
        "The marketplace distributes plugins. Local agents and cloud agents call tools without routing tool data through it.",
        "Agent Plugins CLI   /   Marketplace   /   MCP servers",
    )
    tag(L, 199, "AI agents and publishing teams")
    tag(433, 199, "Marketplace service")
    tag(802, 199, "Supporting services")
    for i, (h, b, theme) in enumerate(
        [
            (
                "Local agents",
                "The CLI updates local agent settings and records plugin versions in SQLite.",
                LOCAL,
            ),
            (
                "Cloud agents",
                "The Linux CLI exports plugins for cloud agents at build time or startup.",
                CLOUD,
            ),
            (
                "Publishing teams",
                "Authors and CI pipelines submit plugin files and request release previews.",
                TEAM,
            ),
        ]
    ):
        y = 213 + i * 104
        card(L, y, 311, 92, h, b, theme, 14.4, 17)
        flow(432, y + 46, 366, y + 46, theme[2], True)
    box(433, 213, 303, 300, DARK)
    for i, (head, body) in enumerate(
        [
            (
                "Web portal and API",
                "Handle sign-in, catalog queries and installation reviews.",
            ),
            (
                "Access and discovery",
                "Filter results and downloads by identity, team role and sharing rules.",
            ),
            (
                "Validation and publishing",
                "Check release plans, record review decisions and store plugin versions.",
            ),
        ]
    ):
        y = 242 + i * 99
        if i:
            rule(450, y - 29, 719, y - 29, base.DARK_BOX_ALT, 2)
        text(451, y, head, 17.5, BOLD, MINT)
        paragraph(451, y + 24, body, 266, 14.5, 3, WHITE)
    for i, (h, b, theme) in enumerate(
        [
            (
                "Corporate identity",
                "Windows sign-in, Active Directory security groups and Entra ID.",
                GOLD,
            ),
            (
                "PostgreSQL 16",
                "Plugin listings, access rules, audit events and device check-ins.",
                SLATE,
            ),
            (
                "Artifact Keeper",
                "Versioned plugin archives with SHA-256 integrity checks.",
                SLATE,
            ),
        ]
    ):
        y = 213 + i * 104
        card(802, y, 264, 92, h, b, theme, 14.4, 17)
        flow(737, y + 46, 801, y + 46, BLUE, True)
    box(L, 531, 1012, 56, CLOUD)
    text(73, 565, "Local agents via the CLI   /   Cloud agents", 16, BOLD, CLOUD[2])
    flow(402, 559, 557, 559, CLOUD[2], True)
    text(480, 549, "HTTPS", 11.5, BOLD, CLOUD[2], align="center")
    text(581, 565, "MCP server", 16, BOLD, CLOUD[2])
    flow(694, 559, 779, 559, CLOUD[2], True)
    text(797, 565, "Connected business system", 16, BOLD, CLOUD[2])
    takeaway(
        "One Rust service hosts the web portal and API. Installation reviews rely on a single instance for session state."
    )


def access():
    start(
        7,
        "Identity, team roles and plugin visibility",
        "The marketplace checks who is requesting access before returning a listing, a search result or a plugin archive.",
        "Access control   /   Sharing rules",
    )
    for i, (h, b, theme) in enumerate(
        [
            (
                "Employees",
                "Windows sign-in or Entra ID identifies the employee. Direct membership and security groups determine team roles.",
                LOCAL,
            ),
            (
                "Cloud agents",
                "The deployment pipeline uses OpenID Connect (OIDC) or a scoped read token. A team can limit a token to one starter bundle.",
                CLOUD,
            ),
            (
                "CI pipelines",
                "A publishing team can authorize a CI pipeline through OIDC or limit a publishing token to one linked Git repository.",
                TEAM,
            ),
        ]
    ):
        card(L + 344 * i, 187, 324, 145, h, b, theme, 15.1, 17.8)
    tag(L, 368, "Team roles")
    tag(558, 368, "Plugin visibility")
    for i, (h, b) in enumerate(
        [
            ("Member", "Find and use private plugins from the team."),
            (
                "Publisher",
                "Publish plugin versions, withdraw a version and manage starter bundles.",
            ),
            (
                "Owner",
                "Manage team roles and access rules, link Git repositories and revoke plugins.",
            ),
        ]
    ):
        y = 409 + i * 68
        rule(L, y - 25, 526, y - 25)
        text(L, y, h, 16.5, BOLD, BLUE)
        paragraph(167, y, b, 354, 15.5, 3)
    box(558, 384, 508, 201, SLATE)
    for i, (h, b) in enumerate(
        [
            (
                "Private by default",
                "New teams start private. An Owner can apply the team’s rules to a plugin, grant access to additional readers or set separate rules.",
            ),
            (
                "Sharing a starter bundle",
                "Employees normally see only plugins they can access. A team can also use a starter bundle to grant access to its own private plugins.",
            ),
        ]
    ):
        y = 413 + i * 90
        text(576, y, h, 17, BOLD, BLUE)
        paragraph(576, y + 23, b, 470, 15, 3)
    takeaway(
        "Department and job title can influence recommendations. They never grant access to a plugin."
    )


def security():
    start(
        8,
        "MCP server review and tool access",
        "The marketplace checks which connections teams can share. Each connected system controls access to its data.",
        "MCP security   /   Credentials and approvals",
    )
    tag(L, 197, "How a local agent calls a tool")
    for i, (h, b, theme) in enumerate(
        [
            (
                "Local agent",
                "To check when the overnight job last ran, the local agent sends a query through the CLI’s MCP bridge.",
                LOCAL,
            ),
            (
                "Agent Plugins CLI",
                "The MCP bridge connects over HTTPS. IT can restrict which servers receive the employee’s sign-in credentials.",
                DARK,
            ),
            (
                "Remote MCP server",
                "The MCP server sends the query to the data warehouse. The warehouse checks the caller’s permissions before returning data.",
                CLOUD,
            ),
        ]
    ):
        x = L + 349 * i
        card(x, 211, 314, 142, h, b, theme, 15, 17.5)
        if i < 2:
            flow(x + 315, 282, x + 348, 282, TEAL, True)
    table(
        373,
        ["Control", "What Agent Plugins checks", "Who decides"],
        [205, 448, 359],
        [
            (
                "MCP server review",
                "The marketplace accepts only remote HTTPS servers. Internal domains can qualify for automatic approval.",
                "Marketplace administrators review external MCP servers before sharing across the company or with directory groups.",
            ),
            (
                "Installation review",
                "The CLI checks the device and plugin files. The web portal encrypts approval and binds it to the changes shown.",
                "Employees confirm changes to local agents. A changed MCP connection can require another review.",
            ),
            (
                "Credentials",
                "The MCP bridge keeps credentials out of local agent settings and blocks redirects during tool calls.",
                "IT can lock the allowed sign-in domains through Windows machine policy.",
            ),
        ],
        59,
        14.2,
    )
    takeaway(
        "Installing a plugin in a local agent does not give the employee permission to query the warehouse."
    )


def updates():
    start(
        9,
        "Plugin updates, withdrawal and revocation",
        "The CLI syncs local agents every 15 minutes. Deployment owners control when cloud agents receive changes.",
        "Version history   /   Sync   /   Deployment",
    )
    table(
        190,
        ["Action", "Marketplace", "Local agents", "Cloud agents"],
        [166, 285, 285, 276],
        [
            (
                "Release a version",
                "The marketplace makes a new version available after required checks and reviews.",
                "The CLI updates unpinned plugins during sync. Changes that need approval wait for review.",
                "The deployment owner can export the new version for the next deployment.",
            ),
            (
                "Edit a listing",
                "A Publisher changes the description, tags or search examples.",
                "Skills and MCP connections stay in place. Only the listing changes.",
                "The cloud agent can keep using its existing files.",
            ),
            (
                "Withdraw a version",
                "The marketplace offers an earlier eligible version if one exists.",
                "The plugin stays in local agents. Sync may move an unpinned plugin to an earlier version.",
                "The cloud agent keeps its copy until the deployment owner replaces it.",
            ),
            (
                "Revoke a plugin",
                "An Owner or marketplace administrator blocks new downloads of the plugin.",
                "The CLI removes the revoked plugin from local agents at the next successful sync.",
                "The deployment owner must replace or remove copies already in cloud agents.",
            ),
            (
                "Purge an archive",
                "A marketplace administrator permanently deletes one stored version’s archive.",
                "Deleting the archive does not remove copies already installed in local agents.",
                "Existing exports may remain. Rotate any exposed credentials separately.",
            ),
        ],
        72,
        14.6,
    )
    takeaway(
        "Revocation blocks new downloads. Offline exports for cloud agents can still use cached files."
    )


def governance():
    start(
        10,
        "Marketplace governance and adoption",
        "Publishing teams maintain plugins. Marketplace administrators review shared tools, monitor use and audit changes.",
        "Ownership   /   Audit history   /   Usage",
    )
    tag(L, 200, "Admin dashboard   /   Demo data")
    shot("admin", L, 215, 483, 298)
    text(
        L,
        553,
        "Active users are people whose devices checked in during a",
        14.5,
        "SansMed",
        GRAY,
    )
    text(
        L,
        572,
        "7-day or 30-day period. Cloud exports do not count as users.",
        14.5,
        "SansMed",
        GRAY,
    )
    tag(565, 200, "Marketplace administration")
    for i, (heading, body, theme) in enumerate(
        [
            (
                "Team verification and plugin status",
                "A verified team badge identifies a publishing team that marketplace administrators have checked. Administrators can separately promote a plugin to Official status.",
                LOCAL,
            ),
            (
                "Reviews and audit history",
                "Marketplace administrators record decisions on external MCP servers. The audit history also covers access changes, plugin revocations and promotions.",
                SLATE,
            ),
            (
                "Adoption and tool usage",
                "The dashboard hides departments with fewer than five active users. The MCP bridge reports call counts, errors and latency without prompts, arguments or results.",
                CLOUD,
            ),
        ]
    ):
        card(565, 215 + 127 * i, 501, 116, heading, body, theme, 15, 17)
    takeaway(
        "Teams maintain one plugin for local agents and cloud agents. Connected systems retain control of their data."
    )


def build():
    global c
    base.register_fonts()
    c = Canvas(
        str(DOCS / "agent-plugins-ecosystem.pdf"),
        pagesize=(W, H),
        pageCompression=1,
        invariant=True,
    )
    c.setAuthor("Agent Plugins")
    c.setTitle("Agent Plugins | One marketplace for local and cloud AI agents")
    c.setSubject(
        "Plugin discovery, publishing, distribution to local and cloud agents, architecture, access and governance"
    )
    for draw in (
        overview,
        discovery,
        local,
        publish,
        cloud,
        architecture,
        access,
        security,
        updates,
        governance,
    ):
        draw()
        c.showPage()
    c.save()


if __name__ == "__main__":
    build()
