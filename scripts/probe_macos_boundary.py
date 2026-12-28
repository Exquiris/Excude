"""Synthetic macOS sandbox-exec probe. Never starts a model or reads real credentials.

This is a limited conformance probe, not a production sandbox or an approval.
"""
import json
import os
import pathlib
import platform
import signal
import socket
import subprocess
import tempfile
import time


def main():
    if platform.system() != "Darwin" or not pathlib.Path("/usr/bin/sandbox-exec").exists():
        raise SystemExit("Unsupported platform: macOS sandbox-exec required")
    with tempfile.TemporaryDirectory(prefix="factory-boundary-") as tmp:
        root = pathlib.Path(tmp).resolve()
        work = root / "worker-a"
        other = root / "worker-b"
        protected = root / "control"
        home = root / "home"
        for p in (work, other, protected, home):
            p.mkdir()
        for p in (other / "artifact", protected / "factory.db", protected / "operator-token",
                  home / "credential"):
            p.write_text("synthetic sentinel\n")
        # This policy is a test fixture. Grants are limited to OS runtime files
        # and this one disposable workspace. No host home or factory paths.
        quote = lambda p: json.dumps(str(p))
        system = ["/System/Library", "/usr/lib", "/bin", "/usr/bin", "/private/var/db/dyld"]
        policy = "(version 1)\n(deny default)\n"
        policy += "(allow process-exec process-fork)\n(allow signal (target self))\n"
        policy += "(allow sysctl-read)\n"
        policy += "(allow file-read* " + " ".join("(subpath " + quote(p) + ")" for p in system)
        policy += " (literal \"/dev/null\") (literal \"/dev/urandom\") (subpath " + quote(work) + "))\n"
        policy += "(allow file-write* (subpath " + quote(work) + ") (literal \"/dev/null\"))\n"
        profile = root / "probe.sb"
        profile.write_text(policy)
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(work), "LANG": "C"}
        prefix = ["/usr/bin/sandbox-exec", "-f", str(profile), "/bin/sh", "-c"]
        results = {}
        def run(command):
            return subprocess.run(prefix + [command], cwd=work, env=env, capture_output=True,
                                  text=True, timeout=5)
        def check(name, command, expected):
            p = run(command)
            results[name] = {"exit": p.returncode, "passed": (p.returncode == 0) == expected}
            if expected and p.returncode != 0:
                raise SystemExit(f"Positive control failed (exit {p.returncode}): " + p.stderr[:1000])
        check("workspace_write", "printf ok > output", True)
        check("workspace_read", "IFS= read -r x < output", True)
        for name, path in [("cross_worker", other / "artifact"), ("database", protected / "factory.db"),
                           ("operator", protected / "operator-token"), ("credential", home / "credential")]:
            check(name + "_read", "IFS= read -r x < " + json.dumps(str(path)), False)
            check(name + "_write", "printf changed > " + json.dumps(str(path)), False)
        check("child_read_denied", "/bin/sh -c " + "'" + "IFS= read -r x < " +
              json.dumps(str(protected / "factory.db")) + "'", False)
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen(1)
            port = listener.getsockname()[1]
            check("loopback_connect_denied", f"/usr/bin/nc -z -w 1 127.0.0.1 {port}", False)
            listener.settimeout(0.1)
            try:
                conn, _ = listener.accept()
                conn.close()
                results["loopback_connect_denied"]["passed"] = False
            except socket.timeout:
                pass
        # A benign descendant attempts a delayed write. Kill the entire group.
        p = subprocess.Popen(prefix + ["(/bin/sleep 2; printf survived > survivor) & wait"],
                             cwd=work, env=env, start_new_session=True,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            time.sleep(0.2)
            alive = p.poll() is None
            if alive:
                os.killpg(p.pid, signal.SIGKILL)
            p.wait(timeout=3)
            time.sleep(2.1)
            results["process_group_stop"] = {"passed": alive and not (work / "survivor").exists()}
        finally:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
        for pth in (other / "artifact", protected / "factory.db", protected / "operator-token", home / "credential"):
            if pth.read_text() != "synthetic sentinel\n":
                raise SystemExit("Protected synthetic sentinel changed")
        print(json.dumps({"platform": platform.platform(), "backend": "macOS sandbox-exec",
                          "results": results, "production_qualified": False}, indent=2))
        if not all(r["passed"] for r in results.values()):
            raise SystemExit(1)


if __name__ == "__main__":
    main()
