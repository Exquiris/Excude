"""Connect the host Codex App Server to the guest executor over stdio."""
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import tempfile
import time

if __package__:
    from .objective_executor import RELEASE, WORKING_ROOT
    from .qualify import Guest
else:
    from objective_executor import RELEASE, WORKING_ROOT
    from qualify import Guest

ENVIRONMENT = "excude-objective"
MAX_RPC_BYTES = 2 * 1024 * 1024


def bridge(initrd, expected, receipt_path):
    """Forward the app server's executor stream after validating guest readiness."""
    receipt = {}
    forwarded = [0, 0]
    with tempfile.TemporaryFile() as log:
        guest = Guest("objective-app-server", Path(initrd), log)
        try:
            guest.expect(f"FQ_SOURCE_OK {expected}", timeout=45)
            guest.expect("FQ_EXECUTOR_READY", timeout=10)
            deadline = time.monotonic() + 45
            pending = guest.buffer
            guest.buffer = b""
            with selectors.DefaultSelector() as selector:
                selector.register(sys.stdin, selectors.EVENT_READ, "app")
                selector.register(guest.proc.stdout, selectors.EVENT_READ, "guest")
                while time.monotonic() < deadline:
                    if pending:
                        while b"\n" in pending:
                            line, pending = pending.split(b"\n", 1)
                            message = json.loads(line)
                            environment = message.get("result", {}).get("environmentInfo")
                            if environment and message["result"].get("sessionId"):
                                receipt["session_id"] = message["result"]["sessionId"]
                                receipt["cwd"] = environment["cwd"]
                            sys.stdout.buffer.write(line + b"\n")
                            sys.stdout.buffer.flush()
                    events = selector.select(max(0, deadline - time.monotonic()))
                    for key, _ in events:
                        chunk = os.read(key.fd, 8192)
                        if not chunk and key.data == "app":
                            return
                        if not chunk:
                            raise RuntimeError("guest executor disconnected")
                        channel = 0 if key.data == "app" else 1
                        forwarded[channel] += len(chunk)
                        if forwarded[channel] > MAX_RPC_BYTES:
                            raise ValueError("Codex App Server verification exceeded transport limit")
                        if channel == 0:
                            guest.proc.stdin.write(chunk)
                            guest.proc.stdin.flush()
                        else:
                            pending += chunk
            raise TimeoutError("Codex App Server executor bridge timed out")
        finally:
            guest.stop()
            receipt["termination_confirmed"] = True
            destination = Path(receipt_path)
            pending_receipt = destination.with_suffix(".pending")
            pending_receipt.write_text(json.dumps(receipt))
            pending_receipt.replace(destination)


def request(process, request_id, method, params):
    line = json.dumps({"id": request_id, "method": method, "params": params}).encode()
    process.stdin.write(line + b"\n")
    process.stdin.flush()
    deadline = time.monotonic() + 55
    buffered = b""
    received = 0
    with selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        while time.monotonic() < deadline:
            if not selector.select(max(0, deadline - time.monotonic())):
                break
            data = os.read(process.stdout.fileno(), 8192)
            if not data:
                raise RuntimeError(f"Codex App Server disconnected during {method}")
            received += len(data)
            if received > MAX_RPC_BYTES:
                raise ValueError("Codex App Server response exceeded verification limit")
            buffered += data
            while b"\n" in buffered:
                line, buffered = buffered.split(b"\n", 1)
                value = json.loads(line)
                if value.get("id") == request_id:
                    if "result" not in value:
                        reason = value.get("error", {}).get("message", "unknown response")
                        raise RuntimeError(f"Codex App Server rejected {method}: {reason[:300]}")
                    return value["result"]
    raise TimeoutError(f"Codex App Server timed out during {method}")


def check_app_server(initrd, expected, directory):
    """Start an ephemeral, explicitly guest-bound thread without an inference turn."""
    home = directory / "codex-home"
    home.mkdir(mode=0o700)
    receipt_path = directory / "bridge-receipt.json"
    bridge_args = ["-B", "-S", str(Path(__file__).resolve()), str(initrd), expected, str(receipt_path)]
    (home / "environments.toml").write_text(
        f"default = {json.dumps(ENVIRONMENT)}\n"
        "include_local = false\n"
        f"[[environments]]\nid = {json.dumps(ENVIRONMENT)}\n"
        f"program = {json.dumps(sys.executable)}\n"
        f"args = {json.dumps(bridge_args)}\n"
    )
    env = {"PATH": os.environ["PATH"], "CODEX_HOME": str(home), "HOME": str(home)}
    version = subprocess.run(["codex", "--version"], env=env, check=True,
                             capture_output=True, text=True, timeout=10)
    if version.stdout.strip() != f"codex-cli {RELEASE}":
        raise ValueError(f"Codex App Server verification requires CLI {RELEASE}")

    command = ["codex", "app-server", "--listen", "stdio://"]
    for feature in ("apps", "hooks", "plugins", "remote_plugin", "skill_mcp_dependency_install"):
        command.extend(["--disable", feature])
    with tempfile.TemporaryFile() as log, subprocess.Popen(
        command, env=env, cwd=directory,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
    ) as process:
        try:
            request(process, 1, "initialize", {
                "clientInfo": {"name": "excude-vm-check", "version": "0.1.0"},
                "capabilities": {"experimentalApi": True},
            })
            process.stdin.write(b'{"method":"initialized","params":{}}\n')
            process.stdin.flush()
            started = request(process, 2, "thread/start", {
                "ephemeral": True,
                "baseInstructions": "Execution environment diagnostic.",
                "developerInstructions": "This thread must not start an inference turn.",
                "approvalPolicy": "never",
                "config": {"mcp_servers": {}},
                "environments": [{"environmentId": ENVIRONMENT, "cwd": f"{WORKING_ROOT}/source"}],
            })
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=65)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
                raise RuntimeError("Codex App Server shutdown was not confirmed")
        if process.returncode != 0:
            raise RuntimeError("Codex App Server did not shut down cleanly")

    # App Server can exit as soon as it closes the child's stdin. Wait for
    # the independent bridge to finish stopping the guest and publish its receipt.
    stop_deadline = time.monotonic() + 22
    while not receipt_path.is_file():
        if time.monotonic() >= stop_deadline:
            raise TimeoutError("App Server guest stop receipt did not arrive")
        time.sleep(0.05)
    receipt = json.loads(receipt_path.read_bytes())
    selected = started["thread"].get("environments") or []
    workdir = f"{WORKING_ROOT}/source"
    if (len(selected) != 1 or selected[0].get("environmentId") != ENVIRONMENT
            or selected[0].get("cwd") not in (workdir, f"file://{workdir}")
            or not receipt.get("session_id") or receipt.get("cwd") != f"file://{WORKING_ROOT}"
            or receipt.get("termination_confirmed") is not True):
        raise ValueError("Codex App Server did not attach to the expected guest and stop it")
    return {
        "environment": ENVIRONMENT,
        "guest_session_id": receipt["session_id"],
        "thread_id": started["thread"]["id"],
        "inference_started": False,
        "termination_confirmed": True,
    }


def stop_bridge(_signal, _frame):
    raise SystemExit(1)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, stop_bridge)
    if len(sys.argv) != 4:
        raise SystemExit("usage: objective_app_server.py INITRD EXPECTED RECEIPT")
    bridge(*sys.argv[1:])
