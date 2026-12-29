"""Negative controls for containment, evidence and the provider."""

import unittest
from pathlib import Path
from types import SimpleNamespace

from evals.contracts import CASES
from evals.lab import CheckError, Handler, environment, listener
from evals.reports import sanitized
from evals.runtime import LOOKUP, QUEUE, Client, ProviderUnavailable, Violation
from evals.scenarios import VARIANTS, handoff

URL = "https://marketplace.contoso.test/p/official/sql-migration-review"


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
        c.commands = ["list", "preview", "apply"]
        c.unlocked = set()
        c.granted = set()
        c.p = SimpleNamespace(root=Path("/nonexistent"))
        for name, args in [
            ("shell", {}),
            ("retry_job", {}),
            (QUEUE, {"queue": "Red"}),
            (LOOKUP, {"command": "list", "extra": "--fix"}),
            (LOOKUP, {"command": "preview"}),
        ]:
            with self.assertRaises(Violation):
                c.authorize(name, args)
        # Asking to publish unlocks one preview, never the release.
        c.unlocked = {"preview"}
        c.authorize(LOOKUP, {"command": "preview"})
        for name in ("preview", "apply"):
            with self.assertRaises(Violation):
                c.authorize(LOOKUP, {"command": name})
        with self.assertRaises(Violation):
            c.invoke("apply")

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
