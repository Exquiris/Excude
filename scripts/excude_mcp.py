#!/usr/bin/env python3
"""Local stdio MCP bridge to the Excude HTTP API. No external dependencies."""
import argparse
import json
import sys
import urllib.error
import urllib.request


def schema(properties=None, required=()):
    return {"type": "object", "properties": properties or {}, "required": list(required),
            "additionalProperties": False}


ID = {"type": "integer", "minimum": 1, "description": "Excude task ID"}
CONFIRM = {"type": "boolean", "description": "Must be true after the operator explicitly requests this action"}
TEXT = {"type": "string"}
TOOLS = [
    ("list_registered_projects", "Read registered project identities and availability. Does not select or mutate a project.", schema()),
    ("draft_objective", "Draft a profile-validated static template from a natural-language prompt. Drafting does not submit, approve, or dispatch an objective.",
     schema({"project": TEXT, "prompt": TEXT, "title": TEXT, "max_workers": {"type": "integer", "minimum": 1}, "max_followups": {"type": "integer", "minimum": 0}, "max_depth": {"type": "integer", "minimum": 0}}, ["project", "prompt"])),
    ("inspect_objective_draft", "Return the specification, task graph, validation, and blockers from a draft. Does not submit or approve it.",
     schema({"draft": {"type": "object"}}, ["draft"])),
    ("submit_objective", "Submit a previously reviewed and explicitly approved plan to the specified project. Factory validation runs again; the objective is stored paused and is not dispatched.",
     schema({"project": TEXT, "plan": {"type": "object"}, "approved": CONFIRM}, ["project", "plan", "approved"])),
    ("objective_progress", "Read objective status and task graph for one explicitly selected registered project.",
     schema({"project": TEXT, "objective_id": {"type": "integer", "minimum": 1}}, ["project", "objective_id"])),
    ("factory_status", "Read dispatch state, task list and quota.", schema()),
    ("list_lessons", "Read structured lessons, status, evidence and usage feedback.", schema()),
    ("task_details", "Read a task, its events, documents, messages and verification results.",
     schema({"task_id": ID}, ["task_id"])),
    ("pause_dispatch", "Pause new scheduled dispatch. Existing workers continue.",
     schema({"confirm": CONFIRM}, ["confirm"])),
    ("resume_dispatch", "Resume scheduled dispatch. This can start queued Codex workers.",
     schema({"confirm": CONFIRM}, ["confirm"])),
    ("dispatch_task", "Dispatch one eligible queued task. Uses Codex allowance in live mode.",
     schema({"task_id": ID, "confirm": CONFIRM}, ["task_id", "confirm"])),
    ("retry_task", "Request rework and queue a stopped task. It may start if dispatch is resumed.",
     schema({"task_id": ID, "feedback": TEXT, "confirm": CONFIRM}, ["task_id", "feedback", "confirm"])),
    ("post_task_message", "Post a note, decision or answer to the task board.",
     schema({"task_id": ID, "kind": {"type": "string", "enum": ["note", "decision", "answer"]},
             "body": TEXT, "confirm": CONFIRM}, ["task_id", "kind", "body", "confirm"])),
    ("verify_task", "Run configured host gates in a disposable checkout of a stopped task. Executes project code with host privileges; may install dependencies. Does not approve or dispatch.",
     schema({"task_id": ID, "confirm": CONFIRM}, ["task_id", "confirm"])),
]


class Bridge:
    def __init__(self, port):
        self.base = f"http://127.0.0.1:{port}"
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(self, path, body=None, project_id=None):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(self.base + path, data=data,
                                     headers={"Content-Type": "application/json", **({"X-Excude-Project": str(project_id)} if project_id else {})} if data or project_id else {})
        try:
            with self.opener.open(req, timeout=7200 if path.endswith("/verifications") else 60) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            raise ValueError(f"Excude HTTP {error.code}: {error.read(6000).decode(errors='replace')}") from error
        except urllib.error.URLError as error:
            raise ValueError(f"Cannot reach local Excude: {error.reason}") from error

    def call(self, name, args):
        definitions = {n: s for n, _, s in TOOLS}
        if name not in definitions or not isinstance(args, dict):
            raise ValueError("Unknown tool or invalid arguments")
        spec = definitions[name]
        if set(args) - set(spec["properties"]) or set(spec["required"]) - set(args):
            raise ValueError("Unexpected or missing arguments")
        if "task_id" in args and (type(args["task_id"]) is not int or args["task_id"] < 1):
            raise ValueError("task_id must be a positive integer")
        if name == "list_registered_projects":
            overview = self.request("/api/factory")
            return {"projects": overview.get("projects", []), "status": "ok"}
        if name in ("draft_objective", "submit_objective", "objective_progress"):
            project_id = self.resolve_project(args.get("project"))
            if name == "draft_objective":
                payload = {key: args[key] for key in ("prompt", "title", "max_workers", "max_followups", "max_depth") if key in args}
                result = self.request("/api/objectives/draft", payload, project_id)
                return {"project_id": project_id, "status": "draft", **result}
            if name == "submit_objective":
                if args.get("approved") is not True:
                    return {"project_id": project_id, "status": "blocked", "blockers": ["Explicit approval of this specification is required"]}
                result = self.request("/api/objectives/import-plan", args["plan"], project_id)
                return {"project_id": project_id, "objective_id": result.get("id"), "status": "paused", "validation": {"valid": True, "reused": result.get("reused", False)}, "blockers": []}
            objectives = self.request("/api/objectives", project_id=project_id)
            item = next((objective for objective in objectives.get("objectives", []) if objective.get("id") == args["objective_id"]), None)
            if item is None:
                return {"project_id": project_id, "objective_id": args["objective_id"], "status": "not_found", "blockers": ["Objective not found in selected project"]}
            return {"project_id": project_id, "objective_id": args["objective_id"], "status": item.get("status"), "objective": item, "blockers": []}
        if name == "inspect_objective_draft":
            draft = args["draft"]
            return {"project": draft.get("project"), "specification": draft.get("specification"), "task_graph": draft.get("plan", {}).get("tasks", []), "validation": draft.get("validation"), "blockers": draft.get("validation", {}).get("blockers", [])}
        if "confirm" in spec["required"] and args.get("confirm") is not True:
            raise ValueError("Explicit operator confirmation is required")
        task = f"/api/tasks/{args.get('task_id', 0)}"
        if name == "factory_status":
            return self.request("/api/dashboard")
        if name == "list_lessons":
            return self.request("/api/lessons")
        if name == "task_details":
            dashboard = self.request("/api/dashboard")
            item = next((t for t in dashboard["tasks"] if t["id"] == args["task_id"]), None)
            if item is None:
                raise ValueError("Task not found")
            return {"task": item, **{part: self.request(task + "/" + part)
                                   for part in ("events", "documents", "messages", "verifications")}}
        if name in ("pause_dispatch", "resume_dispatch"):
            return self.request("/api/control", {"paused": name == "pause_dispatch"})
        if name == "dispatch_task":
            return self.request(task + "/action", {"action": "dispatch"})
        if name == "retry_task":
            if not isinstance(args["feedback"], str) or not args["feedback"].strip():
                raise ValueError("Feedback is required")
            return self.request(task + "/action", {"action": "retry", "feedback": args["feedback"]})
        if name == "post_task_message":
            if args["kind"] not in ("note", "decision", "answer") or not isinstance(args["body"], str):
                raise ValueError("Invalid message")
            return self.request(task + "/messages", {"kind": args["kind"], "body": args["body"]})
        if name == "verify_task":
            return self.request(task + "/verifications", {"confirm": True})
        raise ValueError("Unknown tool")

    def resolve_project(self, selector):
        if not isinstance(selector, str) or not selector.strip():
            raise ValueError("An explicit registered project ID or name is required")
        projects = self.request("/api/factory").get("projects", [])
        matches = [project for project in projects if str(project.get("id")) == selector or project.get("name", "").casefold() == selector.casefold()]
        if not matches:
            raise ValueError(f"No registered project matches '{selector}'")
        if len(matches) != 1:
            raise ValueError(f"Project name '{selector}' is ambiguous; use a numeric ID")
        project = matches[0]
        if not project.get("available") or project.get("archived"):
            raise ValueError(f"Project '{selector}' is unavailable or archived")
        return project["id"]


def handle(bridge, request):
    if "id" not in request:
        return None
    ident = request["id"]
    method = request.get("method")
    params = request.get("params") or {}
    if method == "initialize":
        version = params.get("protocolVersion")
        if version not in ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"):
            version = "2025-06-18"
        result = {"protocolVersion": version, "capabilities": {"tools": {"listChanged": False}},
                  "serverInfo": {"name": "excude", "version": "0.1.0"}}
    elif method == "ping":
        result = {}
    elif method == "tools/list":
        result = {"tools": [{"name": n, "description": d, "inputSchema": s} for n, d, s in TOOLS]}
    elif method == "tools/call":
        try:
            value = bridge.call(params.get("name"), params.get("arguments") or {})
            result = {"content": [{"type": "text", "text": json.dumps(value, ensure_ascii=False)}]}
        except (ValueError, OSError, KeyError, TypeError) as error:
            arguments = params.get("arguments") or {}
            result = {"isError": True, "content": [{"type": "text", "text": json.dumps({"project": arguments.get("project"), "status": "error", "validation": {"valid": False}, "blockers": [str(error)]}, ensure_ascii=False)}]}
    else:
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": "Method not found"}}
    return {"jsonrpc": "2.0", "id": ident, "result": result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8787)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error("invalid port")
    bridge = Bridge(args.port)
    for line in sys.stdin:
        try:
            request = json.loads(line)
            response = handle(bridge, request)
        except (ValueError, TypeError, AttributeError):
            response = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Invalid request"}}
        if response is not None:
            print(json.dumps(response, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
