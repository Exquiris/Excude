"""Run two synthetic guests. Requires the pinned files and signed local launcher.

No downloads, provider calls, host mounts, network devices or archive extraction.
"""
import hashlib
import json
import os
import re
import pathlib
import selectors
import signal
import socket
import subprocess
import tempfile
import time

if __package__:
    from .build_initrd import build
else:
    from build_initrd import build

ROOT = pathlib.Path(__file__).resolve().parents[2]
LAB = ROOT / "target/vm-qualification"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def parse_artifact(line, worker):
    """Accept only the fixed scalar result; never use guest paths on the host."""
    match = re.fullmatch(r"FQ_ARTIFACT ([AB]) ([0-9]{1,8})", line)
    if not match or match.group(1) != worker or match.group(2) != "12":
        raise ValueError("invalid scoped artifact")
    return (match.group(2) + "\n").encode()


class Guest:
    def __init__(self, name, initrd, log):
        self.name = name
        self.log = log
        self.proc = subprocess.Popen(
            [str(LAB / "launcher"), str(LAB / "vmlinuz"), str(initrd)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
            start_new_session=True, env={"PATH": "/usr/bin:/bin", "LANG": "C"})
        self.buffer = b""
        self.total = 0

    def send(self, line):
        self.proc.stdin.write((line + "\n").encode())
        self.proc.stdin.flush()

    def expect(self, expected, timeout=90, prefix=False):
        deadline = time.monotonic() + timeout
        with selectors.DefaultSelector() as selector:
            selector.register(self.proc.stdout, selectors.EVENT_READ)
            while time.monotonic() < deadline:
                while b"\n" in self.buffer:
                    line, self.buffer = self.buffer.split(b"\n", 1)
                    line = line.strip()
                    if line == expected.encode() or (prefix and line.startswith(expected.encode())):
                        return line.decode("ascii")
                    if line.startswith((b"FQ_ERROR", b"FQ_DENIED_FAIL", b"FQ_UNSUPPORTED", b"FQ_VERIFY_FAIL", b"FQ_WORKER_FAIL")):
                        raise RuntimeError(line.decode(errors="replace"))
                if selector.select(max(0, deadline - time.monotonic())):
                    chunk = os.read(self.proc.stdout.fileno(), 8192)
                    if not chunk:
                        raise RuntimeError(f"{self.name} exited before {expected}; code={self.proc.poll()}")
                    self.total += len(chunk)
                    if self.total > 2 * 1024 * 1024:
                        raise RuntimeError("serial output limit exceeded")
                    self.buffer += chunk
            raise TimeoutError(f"{self.name} timed out waiting for {expected}")

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                os.killpg(self.proc.pid, signal.SIGKILL)
                self.proc.wait(timeout=5)
                raise RuntimeError("VM stop was not confirmed")
        self.log.flush()
        self.log.seek(0)
        log = self.log.read().decode(errors="replace")
        if self.proc.returncode != 0 or "VM_STOP_CONFIRMED" not in log:
            raise RuntimeError(f"{self.name} termination unconfirmed: {log[:1000]}")
        try:
            os.kill(self.proc.pid, 0)
        except ProcessLookupError:
            return
        raise RuntimeError("launcher still exists after wait")


def main():
    started = time.monotonic()
    guests = []
    report = {"backend": "Apple Virtualization.framework", "simulated_provider": True,
              "qualified": False, "live_provider_qualified": False,
              "scope": "fixed synthetic networkless fixture", "checks": {}, "network_devices": 0,
              "host_shares": 0, "storage_devices": 0}
    with tempfile.TemporaryDirectory(prefix="factory-vm-") as tmp, socket.socket() as listener:
        root = pathlib.Path(tmp).resolve()
        sentinels = [root / name for name in ("host-file", "factory.db", "operator-credential")]
        for path in sentinels:
            path.write_text("synthetic sentinel\n")
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.setblocking(False)
        port = listener.getsockname()[1]
        initrd = root / "guest-initrd.gz"
        build(LAB, sentinels, initrd, port)
        report["initrd_with_overlay_sha256"] = digest(initrd.read_bytes())
        report["kernel_sha256"] = digest((LAB / "vmlinuz").read_bytes())
        report["base_initrd_sha256"] = digest((LAB / "initrd.gz").read_bytes())
        logs = [tempfile.TemporaryFile() for _ in range(2)]
        try:
            for name, log in zip(("A", "B"), logs):
                guests.append(Guest(name, initrd, log))
            for guest in guests:
                guest.expect("FQ_READY")
            report["checks"]["boot_two_guests"] = True
            for guest in guests:
                guest.send(f"PREP {guest.name} 12")
            kernels = []
            for guest in guests:
                line = guest.expect(f"FQ_PREPARED {guest.name} ", prefix=True)
                version = line.rsplit(" ", 1)[-1]
                if not re.fullmatch(r"[a-zA-Z0-9._+-]{1,100}", version):
                    raise RuntimeError("invalid guest kernel version")
                kernels.append(version)
            report["guest_kernels"] = kernels
            for guest in guests:
                guest.send("RUN")
            artifacts = []
            for guest in guests:
                guest.expect(f"FQ_CHECKS_OK {guest.name}")
                line = guest.expect(f"FQ_ARTIFACT {guest.name} ", prefix=True)
                artifacts.append(parse_artifact(line, guest.name))
            if artifacts[0] != artifacts[1]:
                raise RuntimeError("guest artifacts differ")
            report["checks"].update({"synthetic_input_and_guest_verification": True,
                "guest_reported_host_and_cross_worker_denial": True,
                "guest_reported_network_denial": True})
            try:
                conn, _ = listener.accept()
            except BlockingIOError:
                report["checks"]["host_listener_no_connection"] = True
            else:
                conn.close()
                raise RuntimeError("host listener unexpectedly received a connection")
            for path in sentinels:
                if path.read_text() != "synthetic sentinel\n":
                    raise RuntimeError("host sentinel changed")
            report["checks"]["host_sentinels_unchanged"] = True
            for guest in guests:
                guest.send("HANG")
            for guest in guests:
                guest.expect(f"FQ_HANG {guest.name}")
            guests[0].stop()
            report["checks"]["cancelled_launcher_exited"] = True
            try:
                guests[1].proc.wait(timeout=0.5)
                raise RuntimeError("guest exited before deadline")
            except subprocess.TimeoutExpired:
                guests[1].stop()
            report["checks"]["deadline_launcher_exited"] = True
            artifact = artifacts[0]
            # Only this fixed name and bounded scalar output are accepted.
            (LAB / "result.txt").write_bytes(artifact)
            report["artifact_sha256"] = digest(artifact)
            report["qualified"] = True
        except Exception as error:
            report["error"] = str(error)
            for log in logs:
                log.flush()
                log.seek(0)
                message = log.read().decode(errors="replace")
                if message:
                    report.setdefault("launcher_errors", []).append(message[:1000])
        finally:
            for guest in guests:
                if guest.proc.poll() is None:
                    try:
                        guest.stop()
                    except Exception as error:
                        report["qualified"] = False
                        report.setdefault("stop_errors", []).append(str(error))
            for log in logs:
                log.close()
        report["elapsed_seconds"] = round(time.monotonic() - started, 3)
    print(json.dumps(report, indent=2))
    (LAB / "qualification.json").write_text(json.dumps(report, indent=2) + "\n")
    if not report["qualified"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
