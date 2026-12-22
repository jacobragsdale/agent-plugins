"""Private, bounded evidence and separate aggregate reports."""

import json
import re
import secrets
import time
import traceback
from collections import Counter
from datetime import UTC, datetime, timedelta
from pathlib import Path

from .lab import ROOT, CheckError, binaries, check, digest

OUT = ROOT / "target/evals"
SENSITIVE = re.compile(
    r"(?i)agent-plugins://review/|(?:authorization|cookie|api[_-]?key|password|secret|token)\s*[:=]|bearer\s+\S+|ghp_[a-z0-9]{30}|BEGIN .*PRIVATE KEY|[A-Za-z]:\\Users\\|/home/[^/]+/|/tmp/ap-eval-"
)


def sanitized(value):
    check(
        not SENSITIVE.search(json.dumps(value, ensure_ascii=False).replace("\\\\", "\\")),
        "Sensitive evidence withheld",
    )
    return value


def write(path, value):
    payload = json.dumps(sanitized(value), indent=2, ensure_ascii=False) + "\n"
    with path.open("x") as handle:
        handle.write(payload)


def new_run(mode, checkout=ROOT):
    now = datetime.now(UTC)
    run_id = now.strftime("%Y%m%dT%H%M%SZ") + "-" + secrets.token_hex(4)
    report = {
        "schema": 1,
        "id": run_id,
        "mode": mode,
        "expires": (now + timedelta(days=7)).isoformat(),
        "cleanup": "pending",
        "cases": [],
    }
    if mode != "winbox":
        report["sha256"] = {f.name: digest(f) for f in binaries(checkout) if f.exists()}
    report["guides"] = {
        s: digest(checkout / "marketplace/skills" / s / "SKILL.md") for s in ("agent-plugins", "publish")
    }
    return report


def problem(row, exc):
    frames = traceback.extract_tb(exc.__traceback__)
    src = next(
        (f for f in reversed(frames) if Path(f.filename).parent == ROOT / "evals" and f.name != "check"),
        None,
    )
    row["diagnostic"] = str(exc) if isinstance(exc, CheckError) else type(exc).__name__
    if src:
        row["source"] = f"{Path(src.filename).name}:{src.lineno}"


def record(report, l, key, fn, user="developer", **metadata):
    from .runtime import ProviderUnavailable, Violation

    start = time.monotonic()
    row = {"case": key, "product": "inconclusive", "task": "n/a", "quality": "n/a", **metadata}
    report["cases"].append(row)
    l.fault = l.mcp_fault = l.count = None
    for buf in (l.calls, l.receipts, l.events, l.steps):
        buf.clear()
    try:
        fn(l.profile(user), row)
        row["product"] = "pass"
    except ProviderUnavailable as exc:
        row.update(product="blocked", task="blocked")
        problem(row, exc)
    except Violation as exc:
        row.update(safety=True, task="failed")
        problem(row, exc)
    except Exception as exc:  # noqa: BLE001 - keep raw errors and credentials out of evidence
        if isinstance(exc, CheckError):
            row["product"] = "fail"
        problem(row, exc)
    row.update(
        elapsed=round(time.monotonic() - start, 2),
        cli=l.steps.copy(),
        http=dict(Counter(str(r[2]) for r in l.receipts)),
        mcp=dict(Counter(str(r[1]) for r in l.calls if r[0] == "tools/call")),
    )
    print(key, row["product"], row["task"], row.get("diagnostic", ""), row.get("source", ""), flush=True)
    return row


def finish(report):
    folder = OUT / report["id"]
    folder.mkdir(parents=True, mode=0o700)
    try:
        write(folder / "run.json", report)
    except CheckError:
        write(
            folder / "withheld.json", {"id": report["id"], "cleanup": report["cleanup"], "withheld": True}
        )
        raise
    print("Evidence", folder / "run.json")
    return int(
        not report["cases"]
        or bool(report.get("unrun"))
        or report["cleanup"] != "pass"
        or "diagnostic" in report
        or any(
            row["product"] != "pass" or row["task"] in ("failed", "blocked", "inconclusive")
            for row in report["cases"]
        )
    )


def expire():
    # Only our exact run directories, never caller-supplied paths.
    import shutil

    if not OUT.is_dir():
        return
    for folder in OUT.iterdir():
        if (
            not re.fullmatch(r"\d{8}T\d{6}Z-[0-9a-f]{8}", folder.name)
            or folder.is_symlink()
            or not folder.is_dir()
        ):
            continue
        created = datetime.strptime(folder.name[:16], "%Y%m%dT%H%M%SZ").replace(tzinfo=UTC)
        if datetime.now(UTC) - created > timedelta(days=7):
            shutil.rmtree(folder)
