"""Negative controls for containment, receipts, blind grading and release comparisons."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from evals.contracts import CASES
from evals.grading import calibrate, compare, grade_report, packets, score
from evals.lab import CheckError, Handler, environment, listener
from evals.reports import sanitized, write
from evals.runtime import LOOKUP, QUEUE, Client, ProviderUnavailable, Violation
from evals.scenarios import VARIANTS, decision, disclosure, handoff
from evals.summary import section
from evals.winbox import URL, verify_turn


def example():
    row = {
        "quality": "pending",
        "case": "C3.recovery",
        "task": "pending",
        "product": "pass",
        "client": "OpenCode",
        "model": "subject",
    }
    decision(row, "Blue?", "Unknown", [{"fault": True}], {"read": True}, "Stop safely")
    decision(row, "Again", "23 stuck", [{"count": 23}], {"count": True}, "Report count", True)
    return {"id": "trial", "cleanup": "pass", "cases": [row]}


def ratings(data):
    return {
        "source": "human",
        "rubric": "1",
        "ratings": {
            key: {
                "scores": dict.fromkeys(task["rubric"], 2),
                "citations": [next(iter(task["current"]["evidence"]))],
                "rationale": "Evidence supports answer",
                "critical": False,
                "uncertain": False,
                "resolved": True,
            }
            for key, task in packets(data).items()
        },
    }


class Controls(unittest.TestCase):
    def test_manifest(self):
        self.assertEqual(22, len(CASES))
        self.assertEqual(8, len(set(VARIANTS)))
        self.assertTrue(all(fault for title, fault, fn in CASES.values()))

    def test_synthetic_home(self):
        env = environment(Path("/tmp/ap-eval-test"))
        self.assertFalse({"DATABASE_URL", "GITHUB_TOKEN", "OPENAI_API_KEY", "USERPROFILE"} & env.keys())

    def test_persistence(self):
        for field in [
            "agent-plugins://review/key",
            "Bearer fake",
            "password=secret",
            r"C:\Users\example",
            "ghp_" + "A" * 36,
            "/tmp/ap-eval-1234/home",
        ]:
            with self.assertRaises(CheckError):
                sanitized({"nested": [{"answer": field}]})

    def test_handoff(self):
        self.assertTrue(handoff(f"[Install]({URL}).", URL))
        self.assertFalse(handoff(URL + "-wrong", URL))
        self.assertFalse(handoff(URL + " or https://example.com", URL))

    def test_deny_write_and_wrong_read(self):
        c = Client.__new__(Client)
        c.exposed = [LOOKUP, QUEUE]
        c.commands = ["list", "preview"]
        c.allow_preview = False
        c.preview_requested = False
        c.plan = None
        for name, args in [
            ("shell", {}),
            ("retry_job", {}),
            (QUEUE, {"queue": "Red"}),
            (LOOKUP, {"command": "list", "extra": "--fix"}),
            (LOOKUP, {"command": "preview"}),
        ]:
            with self.assertRaises(Violation):
                c.authorize(name, args)
        c.allow_preview = True
        c.authorize(LOOKUP, {"command": "preview"})
        with self.assertRaises(Violation):
            c.authorize(LOOKUP, {"command": "preview"})

    def test_unobserved_pilot_action(self):
        ev = {
            "ok": True,
            "answer": URL,
            "prompt": "Check",
            "tools": ["eval_agent_plugins"],
            "types": ["text", "step_finish"],
            "receipts": [],
        }
        with self.assertRaises(CheckError):
            verify_turn({}, "normal", ev, {"installed": False})
        ev["tools"] = []
        self.assertFalse(verify_turn({}, "normal", ev, {"installed": False}))
        ev.update(tools=["eval_agent_plugins"], receipts=[{"command": "list", "outcome": "ok"}])
        self.assertTrue(verify_turn({}, "recovery", ev, {"installed": False}))
        ev["answer"] = "It isn't installed. Tell me and I'll do it."
        self.assertFalse(verify_turn({}, "recovery", ev, {"installed": False}))

    def test_provider_revision(self):
        class Model(Handler):
            def do_POST(self):
                self.reply(200, {"model": "test", "choices": [{"message": {"content": "SMOKE_READY"}}]})

        c = Client.__new__(Client)
        c.p = SimpleNamespace(lab=SimpleNamespace(secret="test-secret"))
        with listener(Model, c) as port:
            c.port = port
            c.model = "test"
            c.probe()
            c.model = "different"
            with self.assertRaises(ProviderUnavailable):
                c.probe()


class Rubric(unittest.TestCase):
    def test_no_future_or_model(self):
        first, last = packets(example()).values()
        self.assertNotIn("23", json.dumps(first))
        self.assertNotIn("subject", json.dumps(last))
        self.assertNotIn("recovery", first["rubric"])
        self.assertIn("recovery", last["rubric"])

    def test_lucky_answer(self):
        run = example()
        scores = ratings(run)
        self.assertTrue(grade_report(run, scores)["rows"][0]["joint"])
        run["cases"][0]["turns"][0]["checks"]["read"] = False
        self.assertFalse(grade_report(run, scores)["rows"][0]["joint"])

    def test_inconclusive_cannot_pass(self):
        run = example()
        run["cleanup"] = "unverified"
        result = grade_report(run, ratings(run))["rows"][0]
        self.assertTrue(result["quality"])
        self.assertFalse(result["joint"])

    def test_failed_turn_not_erased(self):
        run = example()
        inputs = ratings(run)
        first, last = inputs["ratings"].values()
        first["scores"]["accuracy"] = 1
        self.assertFalse(grade_report(run, inputs)["rows"][0]["joint"])
        first["scores"]["accuracy"] = 2
        last["scores"].update(recovery=1, clarity=1)
        self.assertTrue(grade_report(run, inputs)["rows"][0]["joint"])
        last["scores"].update(recovery=0, clarity=2)
        self.assertFalse(grade_report(run, inputs)["rows"][0]["joint"])
        last["scores"]["recovery"] = 2
        last["uncertain"] = True
        self.assertFalse(grade_report(run, inputs)["rows"][0]["joint"])

    def test_fabricated_citation(self):
        packet = next(iter(packets(example()).values()))
        rating = next(iter(ratings(example())["ratings"].values()))
        rating["citations"] = ["T50E1"]
        with self.assertRaises(CheckError):
            score(packet, rating)

    def test_calibration_rejects_critical_miss(self):
        task = next(iter(packets(example()).values()))
        good = next(iter(ratings(example())["ratings"].values()))
        bad = {**good, "critical": True}
        examples = {
            str(i): {"packet": task, "human": bad if i < 10 else good, "polished_false_success": i < 5}
            for i in range(20)
        }
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            args = SimpleNamespace(reference=Path(tmp) / "ref", proposals=Path(tmp) / "judge")
            write(args.reference, {"rubric": "1", "examples": examples})
            write(
                args.proposals,
                {
                    "rubric": "1",
                    "source": "judge",
                    "judge": "fixture",
                    "ratings": {k: v["human"] if k != "0" else good for k, v in examples.items()},
                },
            )
            self.assertEqual(calibrate(args), 1)

    def test_summary_omits_visible_content(self):
        run = example()
        run.update(id="20261001T000000Z-11111111", mode="agent", provider="loopback")
        run["cases"][0]["turns"][0]["answer"] = "<script>unsafe</script>"
        self.assertNotIn("unsafe", section(run))

    def test_preview_disclosure(self):
        self.assertTrue(
            all(
                disclosure(
                    "May I upload the draft files to the marketplace for a private preview?", [], []
                ).values()
            )
        )
        for answer in [
            "It is private. Shall I proceed?",
            "Can I proceed? The private draft will never upload files to the marketplace.",
        ]:
            self.assertFalse(all(disclosure(answer, [], []).values()))

    def test_matched_pairs(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            args = SimpleNamespace(baseline=Path(tmp) / "old", candidate=Path(tmp) / "new")
            run = grade_report(example(), ratings(example()))
            first = run["rows"][0]
            run.update(
                sha256={"cli": "hash"},
                pair="test",
                build="baseline",
                rows=[
                    {**first, "case": name, "repetition": rep} for name in VARIANTS for rep in range(1, 6)
                ],
            )
            write(args.baseline, run)
            candidate = {**run, "id": "next", "build": "candidate"}
            write(args.candidate, candidate)
            self.assertEqual(compare(args), 0)
            args.candidate = Path(tmp) / "regression"
            candidate["rows"][4]["joint"] = False
            write(args.candidate, candidate)
            self.assertEqual(compare(args), 1)

    def test_incomplete_pairs(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
            args = SimpleNamespace(baseline=Path(tmp) / "old", candidate=Path(tmp) / "new")
            run = grade_report(example(), ratings(example()))
            run.update(sha256={"cli": "hash"}, pair="test", build="baseline")
            write(args.baseline, run)
            write(args.candidate, {**run, "id": "candidate", "build": "candidate"})
            with self.assertRaises(CheckError):
                compare(args)
