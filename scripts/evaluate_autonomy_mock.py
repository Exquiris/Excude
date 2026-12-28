"""Run synthetic objective scenarios against an isolated mock factory instance.

Build with cargo build first. No live provider or repository changes are used.
"""
import json
import pathlib
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[1]


def main():
    namespace = "autonomy-test-" + uuid.uuid4().hex
    state = ROOT / ".factory" / "mock" / namespace
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    config = (ROOT / "config/factory.toml").read_text()
    config = config.replace("port = 8787", f"port = {port}")
    config = config.replace('[project]\n', f'[project]\nstate_namespace = "{namespace}"\n')
    config = config.replace("task_duration_ms = 2800", "task_duration_ms = 30")
    base = f"http://127.0.0.1:{port}/api/"

    def request(path, payload=None):
        data = json.dumps(payload).encode() if payload is not None else None
        req = urllib.request.Request(base + path, data=data,
                                     headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=3) as response:
            return json.load(response)

    with tempfile.TemporaryDirectory() as temp:
        path = pathlib.Path(temp) / "factory.toml"
        path.write_text(config)
        with open(pathlib.Path(temp) / "server.log", "w+") as log:
            process = subprocess.Popen(
                [str(ROOT / "target/debug/software-factory"), "--config", str(path)],
                cwd=ROOT, stdout=log, stderr=log)
            try:
                for _ in range(100):
                    if process.poll() is not None:
                        raise RuntimeError("mock factory exited")
                    try:
                        defaults = request("objectives")["defaults"]
                        break
                    except (OSError, urllib.error.URLError):
                        time.sleep(0.1)
                else:
                    raise RuntimeError("mock factory did not start")
                # New namespaces start paused.
                request("control", {"paused": False})
                for scenario, expected in [("simple", 1), ("parallel", 3), ("blocker", 2)]:
                    baseline_start = time.monotonic()
                    root = request("tasks", dict(title=f"Baseline {scenario}", role="native",
                                                 objective="Synthetic objective", acceptance="Synthetic checks pass"))["id"]
                    ids = [root]
                    for n in range(1, expected):
                        ids.append(request("tasks", dict(title=f"Baseline follow-up {n}", role="native",
                            objective="Synthetic investigation", acceptance="Synthetic evidence",
                            dependencies=[root]))["id"])
                    for task_id in ids:
                        for _ in range(200):
                            tasks = request("dashboard")["tasks"]
                            task = next(t for t in tasks if t["id"] == task_id)
                            if task["status"] == "review":
                                break
                            time.sleep(0.05)
                        else:
                            raise RuntimeError("baseline did not reach review")
                        request(f"tasks/{task_id}/action", {"action": "approve"})
                    print(f"{scenario} baseline: {len(ids)} tasks, {len(ids)} simulated operator approvals, "
                          f"{time.monotonic()-baseline_start:.2f}s")
                    start = time.monotonic()
                    contract = dict(version=1, repository=defaults["repository"],
                                    roles=["native"], models=["luna", "sol", "astra"],
                                    provider="mock", max_workers=2, max_followups=4,
                                    max_depth=2, max_attempts=2, timeout_secs=60,
                                    independent_review=True)
                    payload = dict(title=scenario, objective="Synthetic objective",
                                   acceptance="Synthetic checks pass", role="native",
                                   scenario=scenario, contract=contract)
                    oid = request("objectives", payload)["id"]
                    for _ in range(200):
                        obj = next(x for x in request("objectives")["objectives"] if x["id"] == oid)
                        if obj["status"] != "active":
                            break
                        time.sleep(0.05)
                    assert obj["status"] == "ready", obj["status"]
                    assert len(obj["tasks"]) == expected
                    assert all(t["status"] == "completed" for t in obj["tasks"])
                    request(f"objectives/{oid}/action", {"action": "accept", "decision": "Synthetic review"})
                    print(f"{scenario}: {expected} tasks, ready and accepted, {time.monotonic()-start:.2f}s")
            finally:
                process.terminate()
                process.wait(timeout=10)
                if state.exists():
                    shutil.rmtree(state)


if __name__ == "__main__":
    main()
