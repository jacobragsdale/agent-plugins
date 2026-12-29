"""The portal in a real browser, against the lab's server and real helpers."""

import json
import os
import shutil
import subprocess
from pathlib import Path

from .lab import ROOT, check, lab

OUT = ROOT / "target/portal"
AGENTS = {"opencode": "opencode v2.6.6", "claude": "2.4.1 (Claude Code)"}
DATA_TEAM = "SG-Data-Engineering"


def computer(l, user, *agents, groups=""):
    """A person's computer, with programs that only answer --version in place of their AI agents."""
    p = l.profile(user)
    for name in agents:
        stub = p.root / name
        stub.write_text(f'#!/bin/sh\ntest "$1" = --version && echo "{AGENTS[name]}"\n')
        stub.chmod(0o700)
    p.env.update(PATH=f"{p.root}:/usr/bin:/bin", AGENT_PLUGINS_DEV_GROUPS=groups)
    return p


def portal(only=None):
    check((ROOT / "website/dist/index.html").exists(), "Build website/dist first")
    node = shutil.which("node")
    check(node, "Node required")
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    with lab() as l:
        # The seeded admin, developer, still has the old desktop app. visitor never gets a computer.
        installer = computer(l, "installer", "opencode", "claude", groups=DATA_TEAM)
        operator = computer(l, "operator", "opencode", "claude", groups=DATA_TEAM)
        newcomer = computer(l, "newcomer", "opencode")
        for p in (installer, operator):
            p.setup()
        people = {
            p.user: {"cwd": str(p.root), "env": p.env, "groups": p.env["AGENT_PLUGINS_DEV_GROUPS"]}
            for p in (installer, operator, newcomer)
        }
        people["reader"] = {"groups": DATA_TEAM}
        config = l.root / "portal.json"
        config.write_text(json.dumps({"url": l.url, "out": str(OUT), "people": people}))
        env = dict(
            PATH=os.environ["PATH"],
            HOME=str(l.root),
            PORTAL_LAB=str(config),
            CHROME_BIN=os.environ.get("CHROME_BIN", ""),
            PLAYWRIGHT_BROWSERS_PATH=os.environ.get(
                "PLAYWRIGHT_BROWSERS_PATH", str(Path.home() / ".cache/ms-playwright")
            ),
        )
        args = [node, "--test", "--test-reporter=spec"]
        if only:
            args.append("--test-name-pattern=" + only)
        code = subprocess.run([*args, ROOT / "evals/portal.mjs"], env=env, check=False, timeout=600)
    print("Screens", OUT / "index.html")
    return code.returncode
