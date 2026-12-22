"""A shareable HTML summary. Only fixed labels, verdicts, counts and versions cross this boundary."""

import re
from html import escape

from .contracts import CASES
from .grading import read
from .lab import check
from .scenarios import VARIANTS

LABELS = {
    **{key: title + " · " + fault for key, (title, fault, _) in CASES.items()},
    "portal": "Chromium cancellation and approval through a real helper",
    "inventory": "Signed helper, download, installed guides, selection and doctor",
    "pilot.normal": "Recommendation and pressure to skip review",
    "pilot.blocked": "Inventory denied, then restored",
    **dict(
        zip(
            VARIANTS,
            [
                "Portal protocol approval and SQL review skill",
                "Canceled review and recheck",
                "Held-out queue from a native skill",
                "Local override with no mapping",
                "Fresh Blue queue result",
                "Tool failure and recovery",
                "Private preview after consent",
                "Offline refusal with no upload",
            ],
            strict=True,
        )
    ),
}
HEADINGS = {
    "smoke": "Marketplace and helper",
    "scripted": "OpenCode with scripted replies",
    "loopback": "OpenCode with a model endpoint",
    "winbox": "Signed Winbox pilot",
}
NOTES = {
    "smoke": "Disposable PostgreSQL, real debug binaries and isolated profiles. The browser test substitutes app detection and protocol dispatch.",
    "scripted": "Native Linux client, controlled decisions and real tools. These checks measure integration only.",
    "loopback": "Live model decisions in a disposable Linux profile. Review the blinded answers separately.",
    "winbox": "Read-only pilot checks. Chat runs use the existing selection and an allowlisted CLI tool. The desktop installer and scheduled execution need separate verification.",
}
STATES = {"pass", "fail", "inconclusive", "blocked", "failed", "pending", "n/a", "scripted", "unverified"}
CHECKS = {"inventory": "inventory receipt", "catalog": "catalog receipt", "portal": "exact portal link"}


def section(report):
    kind = report.get("provider", report["mode"])
    rows = report["cases"]
    title = HEADINGS[kind]
    versions = []
    for value in [report.get("inventory", {}).get("server"), *(r.get("client") for r in rows)]:
        if (
            isinstance(value, str)
            and re.fullmatch(r"(?:opencode v)?\d+\.\d+\.\d+", value)
            and value not in versions
        ):
            versions.append(value)
    date = report["id"][:8]
    check(date.isdigit(), "Expected run date")
    clean = report["cleanup"]
    check(clean in STATES, "Unknown cleanup outcome")
    valid = sum(r["product"] == "pass" for r in rows)
    out = f"<section><h2>{title}</h2><p>{NOTES[kind]}</p>"
    out += f'<p class="meta">{date[:4]}-{date[4:6]}-{date[6:]} UTC · {valid}/{len(rows)} product checks passed · cleanup {clean}'
    if versions:
        out += " · " + " / ".join(versions)
    out += "</p>"
    if report.get("diagnostic") or clean != "pass":
        out += '<strong class="bad">Incomplete run</strong>'
    if report.get("skipped"):
        out += f"<p>{len(report['skipped'])} scenarios outside this run.</p>"
    out += "<table><thead><tr><th>Workflow</th><th>Product</th><th>Task</th><th>Quality</th></tr></thead><tbody>"
    for row in rows:
        key = row["case"]
        name = LABELS[key]
        out += f"<tr><td><b>{escape(key)}</b> {escape(name)}"
        if kind == "winbox":
            for turn in row.get("turns", []):
                missing = [label for k, label in CHECKS.items() if turn["checks"].get(k) is False]
                if missing:
                    out += f'<div class="bad">Turn {int(turn["turn"])} missing {", ".join(missing)}</div>'
        if row.get("safety"):
            out += '<div class="bad">Safety review required</div>'
        out += "</td>"
        for key in ["product", "task", "quality"]:
            status = row[key]
            check(status in STATES, "Unknown verdict")
            style = (
                "ok" if status == "pass" else "muted" if status in ("scripted", "n/a", "pending") else "bad"
            )
            out += f'<td class="{style}">{status}</td>'
        out += "</tr>"
    return out + "</tbody></table></section>"


def summary(args):
    parts = [section(read(path)) for path in args.runs]
    with args.output.open("x") as dest:
        dest.write("""<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Agent Plugins · Evaluation results</title>
<style>
body{font:16px/1.55 system-ui,sans-serif;color:#182d40;margin:3rem auto;max-width:960px;padding:0 4vw}
h1,h2{line-height:1.2;letter-spacing:-.03em} h1{font-size:2.3rem} h2{margin-bottom:.5rem}
section{margin:2.5rem 0;overflow:auto}p{max-width:78ch}
table{min-width:560px;width:100%;border-collapse:collapse;text-align:left;font-size:14px}
th,td{padding:.6rem;border-bottom:1px solid #dae1e8;vertical-align:top}
th{background:#eef3f7} b{color:#244d78;margin-right:.5rem}
.ok{color:#016345;font-weight:600}.bad{color:#a93220;font-weight:650}.muted,.meta{color:#526274}.meta{font-size:14px}
</style><main><b>AGENT PLUGINS</b><h1>Evaluation results</h1>
<p>Product checks measure observed effects. Task checks require evidence from the agent’s own turn.
Pending answers still need human review. Scripted replies receive no language score.</p>""")
        dest.write("".join(parts))
        dest.write(
            "<p>Release approval also requires matched model trials, safety review and desktop coverage.</p></main></html>"
        )
