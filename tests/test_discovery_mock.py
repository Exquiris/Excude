"""Opt-in end-to-end test of the compiled factory using disposable mock state only."""
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
PACK = ROOT.parent / "agent-security-control-plane"
BINARY = os.environ.get("FACTORY_MOCK_BINARY")


@unittest.skipUnless(BINARY, "set FACTORY_MOCK_BINARY to a reviewed local build")
class DiscoveryMockTest(unittest.TestCase):
    def test_discovery_checkpoint_flow(self):
        self.run_flow()

    def test_changed_inputs_revoke_approvals(self):
        for mutation in ("skill", "document", "graph", "policy"):
            with self.subTest(mutation=mutation):
                self.run_flow(mutation=mutation)

    def test_cancel_synthetic_session(self):
        self.run_flow(cancel=True)

    def run_flow(self, mutation=None, cancel=False):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("config/runwrit-discovery.toml", "profiles/security/profile.toml",
                         "profiles/security/contract.md", "scripts/import_plan.py"):
                dst = root / name
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(ROOT / name, dst)
            profile = root / "profiles/security/profile.toml"
            profile.write_text(profile.read_text().replace("../engineering-guard", "fixtures/engineering-guard"))
            for name in ("research", "align", "implement", "testing", "verify", "security", "stride"):
                source = root / f"fixtures/engineering-guard/.agents/skills/{name}/SKILL.md"
                source.parent.mkdir(parents=True, exist_ok=True)
                source.write_text(f"# Synthetic {name} guidance")
            plan = json.loads((PACK / "discovery-plan.v1.json").read_text())
            pack = root / "pack"
            pack.mkdir()
            shutil.copy(PACK / "discovery-plan.v1.json", pack)
            for task in plan["tasks"]:
                for name in task["inputs"]:
                    dst = pack / name
                    dst.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy(PACK / name, dst)
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                port = sock.getsockname()[1]
            config = root / "config/runwrit-discovery.toml"
            config.write_text(config.read_text().replace('repo = "../agent-security-control-plane"', 'repo = "pack"')
                              .replace("port = 8787", f"port = {port}")
                              .replace("task_duration_ms = 2800", "task_duration_ms = 1000" if cancel else "task_duration_ms = 30"))
            def api(path, body=None):
                req = Request(f"http://127.0.0.1:{port}{path}",
                              data=None if body is None else json.dumps(body).encode(),
                              headers={} if body is None else {"Content-Type": "application/json"})
                try:
                    with urlopen(req, timeout=3) as response:
                        return json.load(response)
                except HTTPError as error:
                    error.close()
                    raise
            with tempfile.TemporaryFile() as log:
                proc = subprocess.Popen([BINARY, "--config", str(config)], cwd=root,
                                        stdout=log, stderr=log)
                try:
                    deadline = time.monotonic() + 15
                    while True:
                        try:
                            board = api("/api/dashboard")
                            break
                        except (URLError, TimeoutError):
                            if proc.poll() is not None or time.monotonic() > deadline:
                                self.fail("mock factory failed to start")
                            time.sleep(.1)
                    self.assertTrue(board["paused"])
                    self.assertEqual(board["mode"], "mock")
                    result = subprocess.run([sys.executable, str(root / "scripts/import_plan.py"),
                                             str(pack / "discovery-plan.v1.json"), "--queue",
                                             "--port", str(port)], input="YES\n", text=True,
                                            capture_output=True, check=True)
                    self.assertIn("Tasks queued", result.stdout)
                    tasks = api("/api/dashboard")["tasks"]
                    ids = dict(zip((t["key"] for t in plan["tasks"]), (t["id"] for t in tasks)))
                    with self.assertRaises(HTTPError):
                        api(f"/api/tasks/{ids['baseline']}/action", {"action": "dispatch"})
                    with self.assertRaises(HTTPError):
                        api(f"/api/tasks/{ids['decision']}/action", {"action": "approve", "feedback": "early"})
                    api(f"/api/tasks/{ids['scope']}/action",
                        {"action": "approve", "feedback": "Synthetic test scope approved"})
                    if mutation:
                        paths = {
                            "skill": root / "fixtures/engineering-guard/.agents/skills/research/SKILL.md",
                            "document": pack / "README.md",
                            "graph": pack / "discovery-plan.v1.json",
                            "policy": root / "profiles/security/profile.toml",
                        }
                        path = paths[mutation]
                        original = path.read_bytes()
                        path.write_bytes(original + b"\n")
                        with self.assertRaises(HTTPError):
                            api(f"/api/tasks/{ids['baseline']}/action", {"action": "dispatch"})
                        path.write_bytes(original)
                        with self.assertRaises(HTTPError):
                            api(f"/api/tasks/{ids['baseline']}/action", {"action": "dispatch"})
                        with sqlite3.connect(root / ".factory/mock/runwrit-discovery/factory.db") as db:
                            valid = db.execute("SELECT valid FROM workflow_decisions WHERE task_id=?",
                                               (ids["scope"],)).fetchone()[0]
                            self.assertEqual(valid, 0)
                        return
                    if cancel:
                        api(f"/api/tasks/{ids['baseline']}/action", {"action": "dispatch"})
                        api(f"/api/tasks/{ids['baseline']}/action", {"action": "cancel"})
                        deadline = time.monotonic() + 5
                        while time.monotonic() < deadline:
                            task = next(t for t in api("/api/dashboard")["tasks"] if t["id"] == ids["baseline"])
                            if task["status"] == "cancelled":
                                break
                            time.sleep(.05)
                        else:
                            self.fail("synthetic session did not cancel")
                        evidence = api(f"/api/tasks/{ids['baseline']}/verifications")["structured_evidence"]
                        self.assertEqual(evidence[0]["status"], "cancelled")
                        return
                    api("/api/control", {"paused": False})
                    deadline = time.monotonic() + 20
                    while time.monotonic() < deadline:
                        tasks = api("/api/dashboard")["tasks"]
                        for task in tasks:
                            if task["status"] == "review":
                                api(f"/api/tasks/{task['id']}/action", {"action": "approve"})
                        if all(t["status"] == "completed" for t in tasks if t["role"] != "owner") and any(
                            t["id"] == ids["decision"] and t["status"] == "queued" for t in tasks):
                            break
                        time.sleep(.15)
                    else:
                        self.fail("mock tasks failed to reach final checkpoint")
                    api("/api/control", {"paused": True})
                    api(f"/api/tasks/{ids['decision']}/action",
                        {"action": "approve", "feedback": "Synthetic findings reviewed; no implementation"})
                    final = api("/api/dashboard")
                    self.assertTrue(final["paused"])
                    self.assertEqual(len(final["tasks"]), len(plan["tasks"]))
                    self.assertTrue(all(t["status"] == "completed" for t in final["tasks"]))
                finally:
                    proc.terminate()
                    proc.wait(timeout=5)
