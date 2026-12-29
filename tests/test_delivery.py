"""Exercise objective intake through acceptance on a disposable mock service."""
import json
import pathlib
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ROOT = pathlib.Path(__file__).resolve().parents[1]


def exercise(base, root):
    def api(path, body=None):
        request = Request(
            f"{base}/api/{path}",
            data=json.dumps(body).encode() if body is not None else None,
            headers={"Content-Type": "application/json"},
        )
        with urlopen(request, timeout=3) as reply:
            return json.load(reply)

    def refused(path, body, reason):
        try:
            api(path, body)
        except HTTPError as error:
            assert error.code == 400
            assert reason in json.load(error)["error"]
        else:
            raise AssertionError(f"{path} accepted {body}")

    api("control", {"paused": True})
    assert api("objectives")["defaults"]["delivery_fixture"]
    request = {"title": "Count validation", "objective": "Reject negative counts and preserve zero"}
    objective_id = api("objectives/delivery", request)["id"]
    action = f"objectives/{objective_id}/delivery"

    def objective():
        return next(x for x in api("objectives")["objectives"] if x["id"] == objective_id)

    draft = objective()
    assert draft["status"] == "awaiting_spec" and draft["tasks"] == []
    assert draft["delivery"]["request"] == request["objective"]
    api(action, {"action": "revise", "expected_revision": 1, "clarification": "Zero must remain valid."})
    refused(action, {"action": "approve_spec", "expected_revision": 1}, "specification changed")
    api(action, {"action": "approve_spec", "expected_revision": 2})
    approved = objective()
    implementation, coverage = approved["tasks"]
    assert approved["delivery"]["approved_spec"] == 2
    assert coverage["dependencies"] == [implementation["id"]]
    assert [r["revision"] for r in approved["delivery"]["specifications"]] == [1, 2]
    assert approved["delivery"]["specifications"][1]["clarifications"] == ["Zero must remain valid."]
    refused(f"tasks/{implementation['id']}/action", {"action": "dispatch"}, "objective-managed")
    refused(f"objectives/{objective_id}/action", {"action": "pause"}, "fixture objective actions")
    api("control", {"paused": False})
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        finished = objective()
        if finished["status"] != "active":
            break
        time.sleep(.03)
    assert finished["status"] == "ready", finished
    assert [task["attempts"] for task in finished["tasks"]] == [2, 1]
    assert all(task["status"] == "completed" for task in finished["tasks"])
    events = [event["kind"] for event in finished["events"]]
    assert events.count("spec_approved") == events.count("correction_queued") == events.count("delivery_ready") == 1
    assert events.count("child_integrated") == 2
    delivery = finished["delivery"]
    rejected, corrected, dependent = delivery["reviews"]
    assert not rejected["integrated"] and rejected["evidence"]["review"] == "changes"
    assert rejected["evidence"]["finding"]["status"] == "open"
    assert corrected["evidence"]["finding"]["id"] == rejected["evidence"]["finding"]["id"]
    assert corrected["evidence"]["finding"]["status"] == "closed"
    assert corrected["integrated"] and dependent["integrated"]
    assert dependent["base"] == corrected["candidate"]
    handoff = delivery["handoff"]
    assert handoff["candidate"] == dependent["candidate"] == delivery["candidate"]
    assert handoff["policy"] == dependent["policy"]
    assert handoff["specification"]["revision"] == 2
    assert handoff["resolved_findings"] == [rejected["evidence"]["finding"]["id"]]
    assert [criterion["id"] for criterion in handoff["criteria"]] == ["AC-1", "AC-2", "AC-3"]
    assert all(criterion["evidence"] for criterion in handoff["criteria"])

    repository = pathlib.Path(handoff["repository"])
    assert repository.is_relative_to(root / ".factory" / "mock" / "objective-fixtures")

    def git(*args):
        return subprocess.check_output(["git", "--git-dir", str(repository), *args], text=True).strip()

    candidate, branch = handoff["candidate"], handoff["branch"]
    assert git("rev-parse", branch) == candidate
    assert git("rev-parse", "refs/heads/main") == delivery["base"]
    assert git("rev-list", "--count", f"refs/heads/main..{branch}") == "2"
    # Independently execute the known Python acceptance fixture from the exact
    # delivered commit. The service itself never executes project code.
    fixture = root / "acceptance"
    fixture.mkdir()
    for file in ("counter.py", "test_counter.py"):
        (fixture / file).write_text(git("show", f"{candidate}:{file}") + "\n")
    tests = subprocess.run(
        [sys.executable, "-B", "-m", "unittest", "-v"],
        cwd=fixture, check=True, capture_output=True, text=True,
    )
    assert "Ran 3 tests" in tests.stderr
    accept = {"action": "accept", "candidate": candidate, "decision": "Fixture acceptance passed."}
    refused(action, {**accept, "candidate": corrected["candidate"]}, "candidate or policy")
    git("update-ref", branch, delivery["base"], candidate)
    refused(action, accept, "branch changed")
    git("update-ref", branch, candidate, delivery["base"])
    api(action, accept)
    refused(action, accept, "objective is not ready")
    assert objective()["status"] == "accepted"
    assert [event["kind"] for event in objective()["events"]].count("accepted") == 1
    assert not (root / "workspace").exists()


def main():
    with tempfile.TemporaryDirectory() as directory:
        root = pathlib.Path(directory).resolve()
        shutil.copytree(ROOT / "profiles", root / "profiles")
        (root / "config").mkdir()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        config = (ROOT / "config" / "factory.toml").read_text()
        config = config.replace("port = 8787", f"port = {port}")
        config = config.replace("task_duration_ms = 2800", "task_duration_ms = 25")
        (root / "config" / "factory.toml").write_text(config)
        base = f"http://127.0.0.1:{port}"
        with subprocess.Popen([ROOT / "target/debug/software-factory"], cwd=root) as process:
            try:
                deadline = time.monotonic() + 6
                while True:
                    try:
                        with urlopen(f"{base}/api/dashboard", timeout=1):
                            break
                    except OSError:
                        if time.monotonic() >= deadline or process.poll() is not None:
                            raise
                        time.sleep(.03)
                exercise(base, root)
            finally:
                process.send_signal(signal.SIGINT)
                process.wait(timeout=5)
    print("Mock objective delivery passed, including three Python acceptance tests on the delivered commit.")


if __name__ == "__main__":
    main()
