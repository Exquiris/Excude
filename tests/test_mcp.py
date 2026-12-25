import importlib.util
import json
import pathlib
import subprocess
import unittest
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("excude_mcp", ROOT / "scripts/excude_mcp.py")
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)


class BridgeTests(unittest.TestCase):
    def setUp(self):
        self.server = bridge.Bridge(8787)

    def test_mutations_require_confirmation(self):
        with patch.object(self.server, "request") as request:
            for name, args in [
                ("resume_dispatch", {"confirm": False}),
                ("dispatch_task", {"task_id": 1}),
                ("verify_task", {"task_id": 1, "confirm": "true"}),
            ]:
                with self.assertRaises(ValueError):
                    self.server.call(name, args)
            request.assert_not_called()

    def test_routes_and_validation(self):
        with patch.object(self.server, "request", return_value={"ok": True}) as request:
            self.server.call("dispatch_task", {"task_id": 6, "confirm": True})
            request.assert_called_once_with("/api/tasks/6/action", {"action": "dispatch"})
            request.reset_mock()
            self.server.call("verify_task", {"task_id": 6, "confirm": True})
            request.assert_called_once_with("/api/tasks/6/verifications", {"confirm": True})
            with self.assertRaises(ValueError):
                self.server.call("dispatch_task", {"task_id": True, "confirm": True})
            with self.assertRaises(ValueError):
                self.server.call("factory_status", {"extra": 1})

    def test_stdio_handshake_and_tools(self):
        messages = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize",
             "params": {"protocolVersion": "2025-06-18"}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
            {"jsonrpc": "2.0", "id": 3, "method": "tools/call",
             "params": {"name": "resume_dispatch", "arguments": {"confirm": False}}},
        ]
        result = subprocess.run(
            ["python3", str(ROOT / "scripts/excude_mcp.py")],
            input="".join(json.dumps(m) + "\n" for m in messages),
            text=True, capture_output=True, check=True, timeout=10)
        replies = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual([r["id"] for r in replies], [1, 2, 3])
        self.assertIn("verify_task", [t["name"] for t in replies[1]["result"]["tools"]])
        self.assertTrue(replies[2]["result"]["isError"])


if __name__ == "__main__":
    unittest.main()
