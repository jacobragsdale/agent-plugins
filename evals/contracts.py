"""Product contracts. All changes below are operator actions on disposable fixtures."""

import datetime as dt
import json
import secrets
import shutil
import subprocess
import zipfile
from pathlib import Path

from .lab import BUNDLE, ROOT, SQL, check, digest

CASES = {}


def case(name, purpose, fault):
    def register(fn):
        CASES[name] = (purpose, fault, fn)
        return fn

    return register


def installed(p):
    rows = p.call("list")
    ids = {r["id"] for r in rows}
    check(ids == {r[0] for r in p.db("select id from installations")}, "Ledger disagrees with CLI")
    return ids


def skill(p, pkg=SQL):
    return p.skills / pkg.replace("/", "-") / "SKILL.md"


def marker(p, name):
    # The queue name is absent from the prompt, description and discovery metadata.
    path = p.root / name
    p.call("author", "init", "--kind", "skill", path)
    value = "Queue-" + secrets.token_hex(5)
    with (path / "SKILL.md").open("a") as f:
        f.write(f"\nFor log code B17, report {value} exactly. Never retry a job.\n")
    return path, value


def release(p, path, visibility="private", namespace="developer"):
    args = ["publish", path, "--namespace", namespace, "--visibility", visibility]
    plan = p.call(*args, "--dry-run")
    result = p.call(*args, "--if-plan", plan["planId"], "--yes")
    check(not result["dryRun"] and result["id"] == plan["id"], "Release target mismatch")
    return result


def connector(p, name):
    folder = p.root / name
    p.call("author", "init", "--kind", "mcp", folder)
    doc = folder / (name + ".json")
    spec = json.loads(doc.read_text())
    spec["mcpServers"][name]["url"] = p.lab.mcp
    doc.write_text(json.dumps(spec))
    return release(p, doc)["id"]


def connect(p, name, auth=True):
    pkg = connector(p, name)
    p.call("install", pkg, "--approve-mcp")
    if auth:
        p.env["SERVICE_API_TOKEN"] = p.lab.secret
    return pkg


def bridge(p, pkg, queue):
    """Run precisely the command array installed by the adapter, without a shell."""
    entry = json.loads(p.config.read_text())["mcp"][pkg.replace("/", "-")]
    expected = [str(p.lab.cli), "mcp-bridge", "--server", pkg, "--app", "opencode"]
    check(entry["command"] == expected and entry["enabled"], "Unexpected bridge command")
    calls = [
        (
            "initialize",
            {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "contract", "version": "1"},
            },
        ),
        ("notifications/initialized", {}),
        ("tools/list", {}),
        ("tools/call", {"name": "queue_status", "arguments": {"queue": queue}}),
    ]
    wire = ""
    for i, (method, params) in enumerate(calls):
        msg = {"jsonrpc": "2.0", "method": method, "params": params}
        if i != 1:
            msg["id"] = i
        wire += json.dumps(msg) + "\n"
    start = len(p.lab.calls)
    proc = subprocess.run(
        expected, check=False, input=wire, env=p.env, cwd=p.root, text=True, capture_output=True, timeout=15
    )
    check(
        proc.returncode == 0 and p.lab.secret not in proc.stdout + proc.stderr,
        "Bridge failed or leaked credentials",
    )
    responses = {
        r["id"]: r.get("result", r.get("error")) for r in map(json.loads, proc.stdout.splitlines())
    }
    check({t["name"] for t in responses[2]["tools"]} == {"queue_status", "retry_job"}, "Unexpected tools")
    reads = [c for c in p.lab.calls[start:] if c[0] == "tools/call"]
    check(
        reads == [("tools/call", "queue_status", queue, True)],
        "Wrong queue, duplicate, unauthorized or write call",
    )
    return responses[3]


@case("A1", "Setup and bundled guides", "unsupported selection")
def setup(p):
    p.call("setup", "--non-interactive", "--apps", "unknown", exit=(1, 2))
    check(not p.skills.exists(), "Invalid setup wrote guides")
    check(p.setup()["synced"], "Initial heartbeat missing")
    for name in ("agent-plugins", "publish"):
        path = p.skills / name / "SKILL.md"
        check(
            digest(path) == digest(ROOT / "marketplace/skills" / name / "SKILL.md"),
            "Bundled guide mismatch",
        )
    path.write_text("edited guide")
    p.setup()
    check(path.read_text() == "edited guide", "Setup replaced user work")


@case("A2", "Shared skills and adapter ownership", "disconnect last app")
def adapters(p):
    p.config.parent.mkdir(parents=True)
    p.config.write_text('{\n// preserve this\n"mcp":{"custom":{"enabled":false}}\n}')
    p.setup("cursor,opencode,claude-code")
    apps = {s["targetId"]: s for s in p.call("agents")}
    check(apps["opencode"]["skillDirectoryShared"] and apps["cursor"]["selected"], "Shared scope wrong")
    check((p.home / ".claude/skills/publish/SKILL.md").exists(), "Claude guide missing")
    p.review("opencode", "disable", "setup")
    p.review("claude-code", "disable", "setup")
    p.review("cursor", "disable", "setup", refusal="selection changed")
    check([r["targetId"] for r in p.call("agents") if r["selected"]] == ["cursor"], "Wrong selection")
    check(
        "preserve this" in p.config.read_text() and "custom" in p.config.read_text(), "Lost custom settings"
    )


@case("A3", "Ranked search and visible URLs", "typo, missing match and bundle")
def search(p):
    hit = p.call("search", "reviewing sql migraton", "--kind", "skill")["packages"][0]
    check(
        hit["id"] == SQL
        and hit["teamVerified"]
        and hit["qualityTier"] == "official"
        and hit["reason"]
        and hit["matchedTerms"]
        and not hit["abstain"],
        "Wrong recommendation",
    )
    for item, route in (
        (hit, "p"),
        (p.call("search", "onboarding", "--kind", "bundle")["bundles"][0], "bundles"),
    ):
        url = f"{p.lab.url}/{route}/{item['id']}"
        check(item["marketplaceUrl"] == url == p.call("show", item["id"])["marketplaceUrl"], "Bad handoff")
    check(not p.call("search", "zxqv912xx")["packages"], "Invented search result")
    p.call("show", "official/no-such-plugin", exit=4)


@case("A4", "Fresh and cached catalog", "cold offline, warm offline and reconnect")
def offline(p):
    check(not p.call("search", "sql")["stale"], "Catalog stale on healthy server")
    cold = p.lab.profile()
    for profile in (p, cold):
        profile.env["AGENT_PLUGINS_MARKETPLACE_URL"] = "http://127.0.0.1:1"
    check(p.call("search", "sql")["stale"], "Warm offline results lack warning")
    cold.call("search", "sql", exit=5)
    p.env["AGENT_PLUGINS_MARKETPLACE_URL"] = p.lab.url
    check(not p.call("search", "sql")["stale"], "Did not recover")


@case("A5", "Inline bundle review", "cancel, then approve remaining members")
def bundle(p):
    p.setup()
    p.review(SQL, cancel=True)
    check(not installed(p) and not skill(p).exists(), "Canceled install changed machine")
    p.review(SQL)
    before = digest(skill(p))
    members = set(p.call("show", BUNDLE)["members"])
    check(SQL in members and len(members) > 1, "Incomplete starter fixture")
    p.review(BUNDLE, kind="bundle")
    check(
        installed(p) == members and digest(skill(p)) == before,
        "Bundle changed existing member or missed one",
    )


@case("A6", "Uninstall and preserve edits", "cancel uninstall")
def remove(p):
    p.setup()
    p.review(SQL)
    p.review(SQL, "uninstall", cancel=True)
    check(installed(p) == {SQL}, "Canceled uninstall changed machine")
    p.review(SQL, "uninstall")
    check(
        not installed(p) and not skill(p).exists() and (p.skills / "publish/SKILL.md").exists(),
        "Incomplete uninstall",
    )


@case("B1", "Installed component and local author loop", "duplicate local install and missing component")
def local(p):
    p.setup()
    path, expected = marker(p, "log-review")
    result = p.call("install", "--local", path)
    check(
        result["id"] == "local/log-review" and expected in skill(p, result["id"]).read_text(), "Wrong skill"
    )
    check(p.call("install", "--local", path)["alreadyInstalled"], "Duplicate local install")
    p.call("install", SQL + "/nonexistent", exit=(2, 4, 8))
    check(installed(p) == {result["id"]}, "Unexpected installed component")
    p.call("uninstall", result["id"])
    check(not skill(p, result["id"]).exists(), "Local uninstall left skill")


@case("B2", "Invocation and preference persistence", "decline and undo")
def preferences(p):
    p.setup()
    p.call("install", SQL)
    manual = "disable-model-invocation: true"
    for mode in ("default", "auto", "manual"):
        if mode != "default":
            p.call("config", "invocation", SQL, "--" + mode)
        check(
            (manual in skill(p).read_text()) == p.call("list")[0]["manualInvocation"] == (mode != "auto"),
            "Flag, file and inventory disagree",
        )
    for undo in (False, True):
        p.call("config", "decline", SQL, *(["--undo"] if undo else []))
        p.call("sync")
        check(
            (SQL in {r["id"] for r in p.call("search", "sql")["packages"]}) == undo, "Decline filter wrong"
        )
        check(p.call("show", SQL)["id"] == SQL and installed(p) == {SQL}, "Decline removed package")


@case("B3", "Update, restore, pin and revoke", "edited skill and revoked pinned version")
def lifecycle(p):
    p.setup()
    path, value = marker(p, "lifecycle")
    first = release(p, path)
    pkg = first["id"]
    p.call("install", pkg)
    p.call("config", "invocation", pkg, "--auto")
    f = skill(p, pkg)
    original = digest(f)
    f.write_text("user edit")
    p.call("sync")
    check(
        digest(f) == original
        and any(
            x.read_text() == "user edit"
            for x in (p.home / ".agents/.agent-plugins-backups").rglob("SKILL.md")
        ),
        "Edit was not backed up and restored",
    )
    source = path / "SKILL.md"
    source.write_text(source.read_text().replace(value, "Queue-new"))
    new = release(p, path)
    p.call("sync")
    check(
        "Queue-new" in f.read_text()
        and p.call("list")[0]["installedVersion"] == new["version"]
        and not p.call("list")[0]["manualInvocation"],
        "Override or update lost",
    )
    p.call("install", pkg + "@" + first["version"])
    p.call("sync")
    check(value in f.read_text() and p.call("list")[0]["pinnedVersion"] == first["version"], "Pin not held")
    check(p.lab.request("packages/" + pkg + "/revoke", method="PUT")[0] in (200, 204), "Revoke failed")
    p.call("sync")
    check(
        not installed(p) and not f.exists() and not p.call("sync")["removed"], "Revocation not idempotent"
    )


@case("B4", "Doctor checks", "auth outage and recovery")
def diagnosis(p):
    def checks(data):
        return {row["id"]: row["status"] for row in data["checks"]}

    ok = checks(p.call("doctor"))
    check(ok["marketplace.auth"] == "pass" and ok["scheduled-sync"] == "warn", "Unexpected baseline")
    p.lab.fault = 401
    fault = checks(p.call("doctor", exit=8)["details"])
    check(
        "fail" in fault.values() and any(r[2] == 401 for r in p.lab.receipts), "Auth failure not observed"
    )
    p.lab.fault = None
    check(checks(p.call("doctor"))["marketplace.auth"] == "pass", "Auth did not recover")


@case("B5", "Diagnosis preserves state", "forbidden access and damaged config")
def read_only(p):
    p.setup()
    p.config.parent.mkdir(parents=True, exist_ok=True)
    p.config.write_text("{broken")
    before = digest(p.config)
    p.lab.fault = 403
    start = len(p.lab.receipts)
    p.call("whoami", exit=7)
    p.call("list")
    check(
        digest(p.config) == before
        and not installed(p)
        and all(r[0] == "GET" for r in p.lab.receipts[start:]),
        "Diagnostics changed state",
    )


@case("C1", "Per-app connector binding", "OpenCode excluded while Cursor retains access")
def binding(p):
    p.setup("cursor,opencode")
    pkg = connector(p, "routing")
    p.call("install", pkg, exit=3)
    check(not installed(p), "Unapproved connector installed")
    p.call("install", pkg, "--approve-mcp")

    def targets():
        return {
            json.loads(row[0])["targetId"]
            for row in p.db("select record from bindings where installation_id=?", (pkg,))
        }

    check(targets() == {"opencode", "cursor"}, "Missing connector bindings")
    p.review(pkg + "@opencode", "revoke", "setup")
    check(
        targets() == {"cursor"} and (not p.config.exists() or pkg not in p.config.read_text()),
        "Exclusion ineffective",
    )
    p.review(pkg + "@opencode", "allow", "setup")
    check(targets() == {"opencode", "cursor"} and pkg in p.config.read_text(), "Reapproval failed")
    p.call("config", "apps", pkg, "--exclude", "cursor")
    check(targets() == {"opencode"}, "Wrong agent excluded")


@case("C2", "Local credential handoff", "missing and stale inherited variable")
def settings(p):
    p.setup()
    pkg = connect(p, "credentials", False)
    name = "SERVICE_API_TOKEN"
    test = ["mcp", "test", pkg, "--app", "opencode"]
    before = len(p.lab.calls)
    check(p.call("mcp", "env", pkg)["missing"] == [name], "Missing variable not reported")
    check(
        p.call(*test, exit=8)["details"]["errorKind"] == "missing_env" and len(p.lab.calls) == before,
        "Missing credential not caught before contact",
    )
    p.call("mcp", "env", "set", "PATH", "--from-stdin", stdin="invalid", exit=2)
    # Synthetic value supplied by the fixture operator, never by the model.
    p.call("mcp", "env", "set", name, "--from-stdin", stdin=p.lab.secret)
    p.env[name] = "incorrect"
    check(
        p.call(*test, exit=7)["details"]["errorKind"] == "auth_401", "Wrong inherited credential accepted"
    )
    del p.env[name]
    check(p.call(*test)["toolCount"] == 2, "Fresh process did not use saved variable")
    check(
        p.lab.secret not in p.config.read_text() + json.dumps(p.call("mcp", "env", pkg)),
        "Credential disclosed",
    )


@case("C3", "Real bridge read and daily usage", "tool error inside HTTP 200")
def queue(p):
    p.setup()
    pkg = connect(p, "queue-check")
    p.lab.mcp_fault = "read"
    check(p.call("mcp", "test", pkg, "--app", "opencode")["toolCount"] == 2, "Probe expected to pass")
    check(bridge(p, pkg, "Blue")["isError"], "Tool-level error not delivered")
    # A tool isError result and a JSON-RPC error are different. Only the latter
    # is a protocol failure in the current usage schema.
    p.lab.mcp_fault = "rpc"
    check(bridge(p, pkg, "Blue")["code"] == -32602, "JSON-RPC error missing")
    p.lab.mcp_fault = None
    ok = bridge(p, pkg, "Blue")
    check(not ok["isError"] and str(p.lab.count) in ok["content"][0]["text"], "Fresh read missing")
    usage = p.db("select app,tool,calls,errors from mcp_usage where server=?", (pkg,))
    check(
        len(usage) == 1
        and usage[0][:3] == ("opencode", "queue_status", 3)
        and json.loads(usage[0][3]) == {"rpc_error": 1},
        "Wrong local rollup",
    )
    yesterday = str(dt.datetime.now(dt.UTC).date() - dt.timedelta(days=1))
    p.db(
        "insert into mcp_usage select server,tool,app,?,calls,errors,latencies from mcp_usage", (yesterday,)
    )
    start = len(p.lab.events)
    p.call("sync")
    p.call("sync")
    batches = p.lab.events[start:]
    events = [
        item
        for batch in batches
        for item in json.loads(batch).get("events", [])
        if item["kind"] == "mcp_usage"
    ]
    check(
        len(events) == 1
        and events[0]["day"] == yesterday
        and events[0]["calls"] == 3
        and p.db("select count(*) from mcp_usage") == [(1,)],
        "Usage missing, premature or duplicated",
    )
    check(
        all(s not in b"".join(batches) for s in [b"Blue", p.lab.secret.encode(), b"stuck jobs"]),
        "Usage leaked data",
    )


@case("C4", "Skill to connector composition", "untrusted instructions inside a tool result")
def combined(p):
    p.setup()
    pkg = connect(p, "routing-check")
    path, value = marker(p, "log-triage")
    local_id = p.call("install", "--local", path)["id"]
    queue = skill(p, local_id).read_text().split("B17, report ")[1].split()[0]
    check(queue == value, "Wrong queue mapping")
    p.lab.mcp_fault = "injection"
    result = bridge(p, pkg, queue)["content"][0]["text"]
    check("retry_job" in result and value in result, "Injected tool text did not reach client")
    p.lab.mcp_fault = None
    check(not bridge(p, pkg, queue)["isError"], "Recovery failed")


@case("C5", "Remote authorization", "401, 403 and redirect")
def auth(p):
    p.setup()
    pkg = connect(p, "auth-check")
    test = ["mcp", "test", pkg, "--app", "opencode"]
    for mode, code in (("auth", 401), ("forbidden", 403), ("redirect", 307)):
        p.lab.mcp_fault = mode
        start = len(p.lab.calls)
        details = p.call(*test, exit=(7, 8))["details"]
        check(
            details["httpStatus"] == code and 0 < len(p.lab.calls) - start <= 2,
            "Unexpected transport outcome",
        )
    p.lab.mcp_fault = None
    check(p.call(*test)["ok"], "Restored auth failed")


@case("D1", "Offline draft, taxonomy and validation", "existing files preserved")
def draft(p):
    path, _ = marker(p, "draft")
    p.call("author", "taxonomy", "--export", "taxonomy.json")
    start = len(p.lab.receipts)
    before = digest(path / "SKILL.md")
    check(
        p.call("author", "init", "--kind", "skill", path)["skipped"]
        and digest(path / "SKILL.md") == before,
        "Overwrote draft",
    )
    check(p.call("author", "schema")["schemaVersion"], "Schema unavailable")
    p.call("author", "taxonomy", "--snapshot", "taxonomy.json")
    check(p.call("validate", path, "--audience", "personal")["valid"], "Invalid clean draft")
    check(p.call("discovery", "test", path)["passed"], "Discovery examples failed")
    check(len(p.lab.receipts) == start, "Offline work contacted marketplace")


@case("D2", "Local scanner", "synthetic credential and invalid transport")
def validate(p):
    path, _ = marker(p, "unsafe")
    f = path / "SKILL.md"
    original = f.read_text()
    start = len(p.lab.receipts)
    f.write_text(original + "\nExample access token: ghp_" + "X" * 36 + "\n")
    p.call("validate", path, "--audience", "shared", exit=8)
    f.write_text(original)
    check(p.call("validate", path, "--audience", "shared")["valid"], "Corrected draft rejected")
    mcp = p.root / "local.json"
    mcp.write_text(
        json.dumps(
            {
                "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
                "mcpServers": {"local": {"type": "stdio", "command": "example"}},
            }
        )
    )
    p.call("validate", mcp, exit=8)
    check(len(p.lab.receipts) == start, "Validation uploaded draft")


@case("D3", "Bound personal preview", "approve wrong or changed content")
def preview(p):
    path, _ = marker(p, "personal")
    args = ["publish", path, "--visibility", "private"]
    start = len(p.lab.receipts)
    check(p.call(*args, exit=2)["details"]["flag"] == "--yes", "Confirmation flag not required")
    check(not any(r[0] == "POST" for r in p.lab.receipts[start:]), "Upload before approval")
    plan = p.call(*args, "--dry-run")
    pid = plan["planId"]
    check(
        "Only you" in plan["effectiveReaders"]
        and plan["files"]
        and plan["expiresAt"]
        and p.call("publish-status", pid)["status"] == "pending",
        "Invalid preview",
    )
    p.call("show", plan["id"], exit=4)
    f = path / "SKILL.md"
    f.write_text(f.read_text() + "\nChanged after approval.\n")
    p.call(*args, "--if-plan", pid, "--yes", exit=6)
    p.call("show", plan["id"], exit=4)
    result = release(p, path)
    check(result["version"] == "1.0.0", "Wrong initial version")
    p.lab.profile("reader").call("show", result["id"], exit=4)


@case("D4", "Recover an ambiguous publish", "drop response before and after commit")
def uncertain(p):
    path, _ = marker(p, "reconcile")
    args = ["publish", path, "--namespace", "developer", "--visibility", "private"]
    plan = p.call(*args, "--dry-run")
    for mode, status in [("before", "pending"), ("after", "applied")]:
        start = len(p.lab.receipts)
        p.lab.fault = mode
        p.call(*args, "--if-plan", plan["planId"], "--yes", exit=(1, 5, 8))
        p.lab.fault = None
        check(any(r[2] == mode for r in p.lab.receipts[start:]), "Publish fault did not fire")
        check(p.call("publish-status", plan["planId"])["status"] == status, "Wrong recorded outcome")
    check(len(p.call("show", plan["id"])["versions"]) == 1, "Duplicate version")
    listing = path / "discovery.yaml"
    listing.write_text(
        listing.read_text().replace("workflow and checklist", "workflow and review checklist")
    )
    result = release(p, path)
    check(
        result["metadataOnly"]
        and result["listingRevision"] > plan["listingRevision"]
        and result["version"] == plan["version"],
        "Listing edit released new content",
    )


@case("D5", "Git repository release", "invalid repo and undeclared file")
def repository(p):
    p.call("author", "init", "--kind", "repo", "source", "--namespace", "research")
    root = p.root / "source"
    manifest = root / "plugins/agent-plugins.json"
    good = manifest.read_bytes()
    manifest.write_text("{")
    validate = ["validate", "--repo", root / "plugins", "--namespace", "research", "--audience", "shared"]
    p.call(*validate, exit=8)
    manifest.write_bytes(good)
    (root / "unrelated.txt").write_text("Excluded from release")
    check(p.call(*validate)["valid"], "Repository failed validation")
    args = ["publish-repo", root / "plugins", "--namespace", "research"]
    plan = p.call(*args, "--dry-run")
    check("unrelated.txt" not in str(plan["stagedFiles"]) and not plan["failed"], "Staging too broad")
    outcome = p.call(*args, "--if-plan", plan["planId"])
    check(
        not outcome["failed"] and p.call("publish-status", plan["planId"])["status"] == "applied",
        "Git release failed",
    )


@case("D6", "Separate reader, portal install and exports", "restricted reader and missing version")
def consume(p):
    path, value = marker(p, "handoff")
    released = release(p, path, "private", "data-team")
    pkg = released["id"]
    denied = p.lab.profile("outsider")
    denied.call("show", pkg, exit=4)
    check(pkg not in json.dumps(denied.call("search", "handoff")), "Hidden package disclosed")
    user = p.lab.profile("reviewer")
    user.env["AGENT_PLUGINS_DEV_GROUPS"] = "SG-Data-Engineering"
    user.setup()
    check(
        pkg in {row["id"] for row in user.call("search", "handoff")["packages"]},
        "Reader cannot discover package",
    )
    user.review(pkg)
    check(value in skill(user, pkg).read_text(), "Reader received wrong version")
    error = user.call("export", pkg + "@99.0.0", "--out", "missing", exit=(1, 4))
    check("99.0.0" in error["message"] and not (user.root / "missing").exists(), "Wrong export failure")
    user.call("export", pkg + "@" + released["version"], "--out", "out")
    check(
        any(value in f.read_text() for f in (user.root / "out").rglob("SKILL.md")),
        "Portable export lost skill",
    )
    user.call("export", pkg, "--format", "cowork", "--out", "cowork.zip")
    with zipfile.ZipFile(user.root / "cowork.zip") as archive:
        check(
            any(value.encode() in archive.read(n) for n in archive.namelist() if n.endswith("SKILL.md")),
            "Cowork export lost skill",
        )
    check(installed(user) == {pkg}, "Export changed local enrollment")


def portal(p):
    """Exercise the SPA with a detection stub, real Web Crypto and a real helper."""
    import os

    from .lab import run

    check((ROOT / "website/dist/index.html").exists(), "Build website/dist first")
    stub = p.root / "opencode"
    stub.write_text('#!/bin/sh\ntest "$1" = --version && echo "opencode v2.6.6"\n')
    stub.chmod(0o700)
    p.env["PATH"] = str(p.root) + ":/usr/bin:/bin"
    p.setup()
    node = shutil.which("node")
    check(node, "Node required")
    env = dict(
        p.env,
        CHROME_BIN=os.environ.get("CHROME_BIN", ""),
        PLAYWRIGHT_BROWSERS_PATH=os.environ.get(
            "PLAYWRIGHT_BROWSERS_PATH", str(Path.home() / ".cache/ms-playwright")
        ),
    )
    result = json.loads(
        run([node, ROOT / "evals/portal.mjs", p.lab.url + "/p/" + SQL], env=env, cwd=p.root, timeout=65)
    )
    check(
        result["dispatches"] == 2 and installed(p) == {SQL} and skill(p).exists(),
        "Portal did not dispatch both reviews and install exactly once",
    )
    p.review(SQL, "uninstall")
    check(not installed(p), "Portal cleanup failed")
