#!/usr/bin/env python3
"""End-to-end smoke against a compiled Rust mock service in an isolated temp dir."""
import argparse,json,os,pathlib,shutil,signal,socket,sqlite3,subprocess,tempfile,time
from urllib.request import Request,urlopen
ROOT=pathlib.Path(__file__).resolve().parents[1]
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary",type=pathlib.Path,default=ROOT/"target"/"debug"/"software-factory")
args=parser.parse_args();binary=args.binary.resolve()
with tempfile.TemporaryDirectory() as temp:
    root=pathlib.Path(temp)
    shutil.copytree(ROOT/"profiles",root/"profiles");(root/"config").mkdir()
    with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
    config=(ROOT/"config"/"factory.toml").read_text().replace("port = 8787",f"port = {port}").replace("task_duration_ms = 2800","task_duration_ms = 60")
    (root/"config"/"factory.toml").write_text(config)
    def api(path,body=None):
        req=Request(f"http://127.0.0.1:{port}{path}",data=None if body is None else json.dumps(body).encode(),headers={"Content-Type":"application/json"} if body is not None else {})
        with urlopen(req,timeout=5) as r:return json.load(r)
    def wait_for(fn,timeout=15):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            try:
                if value:=fn():return value
            except OSError:pass
            time.sleep(.2)
        raise AssertionError("Timed out waiting for state")
    def state(id):
        return next((t["status"] for t in api("/api/dashboard")["tasks"] if t["id"]==id),None)
    def task(title,deps):
        return api("/api/tasks",dict(title=title,role="qa",priority=3,objective="Test workflow",acceptance="Review",dependencies=deps))["id"]
    proc=subprocess.Popen([str(binary)],cwd=root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
    try:
        wait_for(lambda:api("/api/dashboard")["mode"]=="mock")
        api("/api/control",{"paused":True})
        api("/api/mock/quota",{"remaining":9})
        a=task("Smoke parent",[]);b=task("Smoke child",[a])
        api(f"/api/tasks/{a}/messages",{"kind":"decision","body":"Keep the public API stable."})
        messages=api(f"/api/tasks/{a}/messages")
        assert len(messages)==1 and messages[0]["author"]=="local_api_unverified" and messages[0]["kind"]=="decision"
        assert api(f"/api/tasks/{b}/messages")==[]
        api("/api/control",{"paused":False})
        time.sleep(1.3);assert state(a)=="queued" and state(b)=="queued"
        api("/api/mock/quota",{"remaining":100})
        wait_for(lambda:state(a)=="review")
        assert state(b)=="queued"
        api(f"/api/tasks/{a}/action",{"action":"approve"})
        wait_for(lambda:state(b)=="review")
        api(f"/api/tasks/{b}/action",{"action":"approve"})
        assert state(b)=="completed"
        controls=api("/api/dashboard")["budget_settings"]
        controls["conservation_percent"]=30
        api("/api/budget",controls)
        assert api("/api/dashboard")["budget_settings"]["conservation_percent"]==30
        proc.send_signal(signal.SIGINT);proc.communicate(timeout=5)
        proc=subprocess.Popen([str(binary)],cwd=root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
        wait_for(lambda:api("/api/dashboard")["budget_overridden"])
        assert api("/api/dashboard")["budget_settings"]["conservation_percent"]==30
        api("/api/budget/reset",{})
        assert not api("/api/dashboard")["budget_overridden"]
        assert api("/api/dashboard")["budget_settings"]["conservation_percent"]==40
        # Persist a quota wait through a restart, then let the mock windows reset.
        api("/api/control",{"paused":True})
        api("/api/mock/quota",{"remaining":9})
        waiting=task("Wait for reset",[])
        api("/api/control",{"paused":False})
        wait_for(lambda:api("/api/dashboard")["quota_wait"])
        proc.send_signal(signal.SIGINT);proc.communicate(timeout=5)
        with sqlite3.connect(root/".factory/mock/factory.db") as db:
            quota=json.loads(db.execute("SELECT value FROM settings WHERE key='mock_quota'").fetchone()[0])
            reset=int(time.time())+5
            for window in quota["windows"]:window["reset_at"]=reset
            db.execute("UPDATE settings SET value=? WHERE key='mock_quota'",(json.dumps(quota),))
        proc=subprocess.Popen([str(binary)],cwd=root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
        wait_for(lambda:api("/api/dashboard")["quota_wait"])
        assert api("/api/dashboard")["paused"]  # shutdown preserves manual pause
        api("/api/control",{"paused":False})
        board=api("/api/dashboard")
        queued=next(t for t in board["tasks"] if t["id"]==waiting)
        assert queued["status"]=="queued" and queued["attempts"]==0
        wait_for(lambda:state(waiting)=="review")
        assert next(t for t in api("/api/dashboard")["tasks"] if t["id"]==waiting)["attempts"]==1
        assert api("/api/dashboard")["quota_wait"] is None
        print("Compiled mock service: quota guard, workflow and persistent budget controls smoke passed.")
    finally:
        proc.send_signal(signal.SIGINT)
        try:out=proc.communicate(timeout=5)[0]
        except subprocess.TimeoutExpired:proc.kill();out=proc.communicate()[0]
        if proc.returncode not in (0,None):print(out)
