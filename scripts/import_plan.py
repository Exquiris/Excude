#!/usr/bin/env python3
"""Validate an agent-generated plan; optionally queue it on the local factory.

Dependencies are symbolic keys in the plan, transformed to numeric IDs
when imported in topological order. No API call on validation-only runs.
"""
import argparse
import json
import sys
from pathlib import Path
from urllib.request import Request, urlopen
from urllib.error import HTTPError

def ordered_tasks(plan):
    if not isinstance(plan,dict) or not isinstance(plan.get("tasks"),list) or not plan["tasks"]:
        raise ValueError("Plan must contain a nonempty tasks array")
    version = plan.get("schema_version")
    if version is not None and version != 1:
        raise ValueError("Unsupported plan schema version")
    tasks={}
    for t in plan["tasks"]:
        if not isinstance(t, dict):
            raise ValueError("Task must be an object")
        if version == 1:
            for field in ("inputs", "workflows", "deliverables", "verification", "out_of_scope"):
                value = t.get(field)
                if not isinstance(value, list) or not value or not all(isinstance(x, str) and x.strip() for x in value):
                    raise ValueError(f"Invalid {field}")
            if t.get("resource") not in ("luna", "sol", "astra", "human"):
                raise ValueError("Invalid resource preference")
            if any(w not in ("research", "align", "implement", "testing", "verify", "security", "stride") for w in t["workflows"]):
                raise ValueError("Unknown workflow")

        for field in ("key","title","role","objective","acceptance"):
            if not isinstance(t.get(field),str) or not t[field].strip():
                raise ValueError(f"Missing nonempty string: {field}")
        key=t["key"]
        if key in tasks:
            raise ValueError(f"Duplicate key: {key}")
        if type(t.get("priority",1)) is not int or not 0<=t.get("priority",1)<=3:
            raise ValueError(f"{key}: priority must be 0 through 3")
        dependencies=t.get("depends_on",[])
        if not isinstance(dependencies,list) or not all(isinstance(d,str) for d in dependencies):
            raise ValueError(f"{key}: depends_on must be string keys")
        if len(set(dependencies))!=len(dependencies):
            raise ValueError(f"{key}: duplicate dependency")
        tasks[key]=t
    for k,t in tasks.items():
        missing=set(t.get("depends_on",[]))-tasks.keys()
        if missing: raise ValueError(f"{k}: unknown dependencies {sorted(missing)}")
    out=[]
    seen=set()
    while len(out)<len(tasks):
        ready=[t for k,t in tasks.items() if k not in seen and set(t.get("depends_on",[]))<=seen]
        if not ready:
            raise ValueError("Dependency cycle")
        for t in ready: seen.add(t["key"]);out.append(t)
    return out

def validate_inputs(tasks, root):
    root = root.resolve()
    for task in tasks:
        for name in task.get("inputs", []):
            path = (root / name).resolve()
            if not path.is_relative_to(root) or not path.is_file():
                raise ValueError(f"{task['key']}: missing or outside project input {name}")

def task_objective(task):
    objective = task["objective"]
    for key in ("inputs", "workflows", "deliverables", "verification", "out_of_scope"):
        if key in task:
            objective += "\n\n" + key.replace("_", " ").title() + "\n" + "\n".join("- " + x for x in task[key])
    if "resource" in task:
        objective += "\nResource preference: " + task["resource"]
    return objective

def request(port,path,body=None):
    req=Request(f"http://127.0.0.1:{port}{path}",data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"} if body is not None else {})
    with urlopen(req,timeout=15) as r:return json.load(r)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("plan",type=Path)
    ap.add_argument("--port",type=int,default=8787)
    ap.add_argument("--queue",action="store_true",help="Queue tasks; factory must already be paused.")
    args=ap.parse_args()
    plan = json.loads(args.plan.read_text())
    ordered=ordered_tasks(plan)
    if plan.get("schema_version") == 1:
        validate_inputs(ordered, args.plan.parent)
    print("Validated plan:")
    for t in ordered:print(f"  {t['key']} [{t['role']}] {t['title']} <- {', '.join(t.get('depends_on',[])) or 'none'}")
    if not args.queue:print("Validation only. Use --queue to import while dispatch is paused.");return
    dashboard=request(args.port,"/api/dashboard")
    if not dashboard["paused"]:raise ValueError("Pause factory dispatch before importing a plan.")
    invalid=set(t["role"] for t in ordered)-set(dashboard["roles"])
    if invalid:raise ValueError(f"Roles not in active profile: {sorted(invalid)}")
    if plan.get("schema_version") == 1:
        approvals = set(dashboard.get("approval_roles", []))
        workflows = dashboard.get("workflows", {})
        for t in ordered:
            if (t["resource"] == "human") != (t["role"] in approvals):
                raise ValueError(f"{t['key']}: approval role mismatch")
            if t["role"] not in approvals and workflows.get(t["role"]) != t["workflows"]:
                raise ValueError(f"{t['key']}: profile workflow mismatch")
            if t["role"] not in approvals and dashboard.get("routes", {}).get(t["role"], "luna") != t["resource"]:
                raise ValueError(f"{t['key']}: profile resource mismatch")
            if len(task_objective(t).encode()) > 32000:
                raise ValueError(f"{t['key']}: objective too long")
    if input(f"Queue {len(ordered)} tasks in {dashboard['mode']} mode? Type YES: ")!="YES":return
    ids={}
    try:
        for t in ordered:
            result=request(args.port,"/api/tasks",{**{k:t[k] for k in ("title","role","acceptance")},"objective":task_objective(t),"priority":t.get("priority",1),"dependencies":[ids[d] for d in t.get("depends_on",[])]})
            ids[t["key"]]=result["id"]
            print(f"  Queued {t['key']} => #{result['id']}")
    except Exception:
        print("Partial import. Do not rerun blindly. Successfully-created IDs:",ids,file=sys.stderr)
        raise
    print("Tasks queued. Review the dashboard and resume dispatch when ready.")

if __name__=="__main__":
    try:main()
    except (ValueError,HTTPError,OSError,KeyError) as e:
        print(f"Import stopped: {e}",file=sys.stderr);sys.exit(1)
