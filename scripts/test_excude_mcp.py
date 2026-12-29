import importlib.util
import json
import pathlib
import unittest


MODULE_PATH = pathlib.Path(__file__).with_name("excude_mcp.py")
SPEC = importlib.util.spec_from_file_location("excude_mcp", MODULE_PATH)
mcp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mcp)


class SyntheticBridge(mcp.Bridge):
    def __init__(self, projects):
        super().__init__(8787)
        self.projects = projects
        self.calls = []

    def request(self, path, body=None, project_id=None):
        self.calls.append((path, body, project_id))
        if path == "/api/factory":
            return {"projects": self.projects}
        if path == "/api/objectives/draft":
            return {"draft_kind": "static_template_fallback", "validation": {"valid": True}, "plan": {"tasks": []}}
        if path == "/api/objectives/import-plan":
            return {"id": 19, "reused": False}
        if path == "/api/objectives":
            return {"objectives": [{"id": 19, "status": "paused", "tasks": []}]}
        raise AssertionError(f"unexpected API call: {path}")


PROJECTS = [
    {"id": 3, "name": "Arx", "available": True, "archived": False},
    {"id": 4, "name": "Arx", "available": True, "archived": False},
]


class McpObjectiveTests(unittest.TestCase):
    def test_existing_tools_remain_listed_and_new_tools_have_schemas(self):
        tools = {name: (description, tool_schema) for name, description, tool_schema in mcp.TOOLS}
        for name in ("factory_status", "task_details", "pause_dispatch", "resume_dispatch", "dispatch_task"):
            self.assertIn(name, tools)
        for name in ("list_registered_projects", "draft_objective", "inspect_objective_draft", "submit_objective", "objective_progress"):
            self.assertIn(name, tools)
        self.assertIn("approved", tools["submit_objective"][1]["properties"])

    def test_project_name_ambiguity_requires_numeric_id(self):
        bridge = SyntheticBridge(PROJECTS)
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            bridge.resolve_project("Arx")
        self.assertEqual(bridge.resolve_project("3"), 3)

    def test_unavailable_project_is_rejected(self):
        bridge = SyntheticBridge([{ "id": 7, "name": "Old", "available": False, "archived": True }])
        with self.assertRaisesRegex(ValueError, "unavailable"):
            bridge.resolve_project("Old")

    def test_submission_requires_explicit_approval_and_targets_selected_project(self):
        bridge = SyntheticBridge([PROJECTS[0]])
        blocked = bridge.call("submit_objective", {"project": "3", "plan": {}, "approved": False})
        self.assertEqual(blocked["status"], "blocked")
        self.assertEqual(len(bridge.calls), 1)
        created = bridge.call("submit_objective", {"project": "3", "plan": {"version": 1}, "approved": True})
        self.assertEqual(created["objective_id"], 19)
        self.assertEqual(bridge.calls[-1][2], 3)
        self.assertEqual(created["status"], "paused")

    def test_progress_is_project_scoped(self):
        bridge = SyntheticBridge([PROJECTS[0]])
        progress = bridge.call("objective_progress", {"project": "3", "objective_id": 19})
        self.assertEqual(progress["status"], "paused")
        self.assertEqual(bridge.calls[-1][2], 3)

    def test_mcp_error_response_is_structured_and_identifies_project(self):
        response = mcp.handle(SyntheticBridge([PROJECTS[0]]), {
            "id": 8,
            "method": "tools/call",
            "params": {"name": "submit_objective", "arguments": {"project": "3", "plan": {}}},
        })
        payload = json.loads(response["result"]["content"][0]["text"])
        self.assertEqual(payload["project"], "3")
        self.assertEqual(payload["validation"]["valid"], False)
        self.assertTrue(payload["blockers"])


if __name__ == "__main__":
    unittest.main()
