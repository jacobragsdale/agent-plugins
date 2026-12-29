"""Run with python3 -m evals from this checkout."""

import argparse
import os
import subprocess

from .contracts import CASES
from .lab import ROOT, lab
from .portal import portal
from .reports import expire, finish, new_run, problem, record
from .scenarios import VARIANTS, agent


def build():
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "-p",
            "agent-plugins-cli",
            "--bin",
            "agent-plugins",
            "-p",
            "agent-plugins-server",
            "--bin",
            "agent-plugins-server",
        ],
        cwd=ROOT,
        env=dict(os.environ, CARGO_BUILD_JOBS="3"),
        check=True,
    )


def smoke(args, report):
    chosen = list(dict.fromkeys(args.case or CASES))
    report["skipped"] = sorted(set(CASES) - set(chosen))
    with lab() as l:
        for key in chosen:
            title, fault, exercise = CASES[key]
            row = record(
                report, l, key, lambda p, r, exercise=exercise: exercise(p), title=title, fault=fault
            )
            if row.get("safety"):
                return


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    modes.add_parser("list")
    modes.add_parser("expire")
    s = modes.add_parser("smoke")
    s.add_argument("--case", action="append", choices=CASES)
    s.add_argument("--build", action="store_true")
    s.set_defaults(run=smoke)
    b = modes.add_parser("portal")
    b.add_argument("--only", help="run the tests whose name matches this pattern")
    b.add_argument("--build", action="store_true")
    a = modes.add_parser("agent")
    a.add_argument("--case", action="append", choices=VARIANTS)
    a.add_argument("--repeat", type=int, choices=range(1, 6), default=1)
    a.add_argument("--provider-port", type=int)
    a.add_argument("--model")
    a.add_argument("--build", action="store_true")
    a.set_defaults(run=agent)
    args = parser.parse_args()
    if args.mode == "list":
        for key, (title, fault, _) in CASES.items():
            print(key, title, "|", fault)
        return 0
    if args.mode == "expire":
        expire()
        return 0
    if args.build:
        build()
    if args.mode == "portal":
        return portal(args.only)
    report = new_run(args.mode)
    try:
        args.run(args, report)
        report["cleanup"] = "pass"
    except Exception as exc:  # noqa: BLE001 - keep raw errors and credentials out of evidence
        report["cleanup"] = "unverified"
        problem(report, exc)
        print(report["diagnostic"], report.get("source", ""))
    return finish(report)


if __name__ == "__main__":
    raise SystemExit(main())
