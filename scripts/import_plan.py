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
    tasks={}
    for t in plan["tasks"]:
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

def request(port,path,body=None):
    req=Request(f"http://127.0.0.1:{port}{path}",data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"} if body is not None else {})
    with urlopen(req,timeout=15) as r:return json.load(r)

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("plan",type=Path)
    ap.add_argument("--port",type=int,default=8787)
    ap.add_argument("--queue",action="store_true",help="Queue tasks; factory must already be paused.")
    args=ap.parse_args()
    ordered=ordered_tasks(json.loads(args.plan.read_text()))
    print("Validated plan:")
    for t in ordered:print(f"  {t['key']} [{t['role']}] {t['title']} <- {', '.join(t.get('depends_on',[])) or 'none'}")
    if not args.queue:print("Validation only. Use --queue to import while dispatch is paused.");return
    dashboard=request(args.port,"/api/dashboard")
    if not dashboard["paused"]:raise ValueError("Pause factory dispatch before importing a plan.")
    invalid=set(t["role"] for t in ordered)-set(dashboard["roles"])
    if invalid:raise ValueError(f"Roles not in active profile: {sorted(invalid)}")
    if input(f"Queue {len(ordered)} tasks in {dashboard['mode']} mode? Type YES: ")!="YES":return
    ids={}
    try:
        for t in ordered:
            result=request(args.port,"/api/tasks",{**{k:t[k] for k in ("title","role","objective","acceptance")},"priority":t.get("priority",1),"dependencies":[ids[d] for d in t.get("depends_on",[])]})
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
