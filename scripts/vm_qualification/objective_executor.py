"""Exercise the pinned Codex executor over a private VM serial connection."""
import base64
import hashlib
import io
import json
import re
import tarfile
import time

RELEASE = "0.180.0"
MEMBER = "codex-exec-server-aarch64-unknown-linux-musl"
ARCHIVE = f"{MEMBER}.tar.gz"
ARCHIVE_SIZE = 30030185
ARCHIVE_SHA256 = "31fc00bae5fbf2b33fc518b435374ac5fc2be8ee96d41f251813f62fe238b857"
WORKING_ROOT = "/excude-objective-input"
OUTPUT = "/tmp/excude-source-result"

# Only trusted boot code runs before the fixed transport probe. There are no
# provider credentials or model requests in the guest.
BOOT_EXECUTOR = r"""
/bin/busybox mount -t proc proc /proc
/bin/busybox mount -t sysfs sysfs /sys
/bin/busybox mount -t devtmpfs devtmpfs /dev
for device in /sys/class/net/*; do
    case "$device" in */lo) ;; *) printf 'FQ_VERIFY_FAIL guest network\n'; exit 1 ;; esac
done
/bin/busybox mkdir -p /tmp/excude-home
/bin/busybox stty -F /dev/hvc0 raw -echo
printf 'FQ_EXECUTOR_READY\n'
exec /bin/busybox env -i PATH=/usr/bin:/bin HOME=/tmp/excude-home CODEX_HOME=/tmp/excude-home SHELL=/bin/sh     /excude-objective-input/executor --listen stdio --concurrent-requests 1     </dev/hvc0 >/dev/hvc0 2>/tmp/excude-executor.log
"""


def read_executor(assets):
    with (assets / ARCHIVE).open("rb") as source:
        compressed = source.read(ARCHIVE_SIZE + 1)
    if len(compressed) != ARCHIVE_SIZE or hashlib.sha256(compressed).hexdigest() != ARCHIVE_SHA256:
        raise ValueError("Codex executor release archive does not match the pinned asset")
    with tarfile.open(fileobj=io.BytesIO(compressed), mode="r:gz") as package:
        executable = package.next()
        if (executable is None or executable.name != MEMBER or not executable.isreg()
                or not 0 < executable.size <= 96 * 1024 * 1024):
            raise ValueError("invalid Codex executor archive member")
        with package.extractfile(executable) as source:
            content = source.read()
        if len(content) != executable.size or package.next() is not None:
            raise ValueError("invalid Codex executor archive contents")
    return content


class ExecutorRpc:
    """Sequential requests and bounded, associated process notifications."""

    def __init__(self, guest):
        self.guest = guest
        self.sequence = 0
        self.deadline = time.monotonic() + 20
        self.exits = {}
        self.process_ids = set()

    def send(self, method, params, request_id=None):
        message = {"id": request_id, "method": method, "params": params}
        if request_id is None:
            del message["id"]
        self.guest.send(json.dumps(message))

    def receive(self):
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("Codex executor check timed out")
        line = self.guest.expect("{", timeout=remaining, prefix=True)
        if len(line) > 8192:
            raise ValueError("Codex executor response exceeded the probe limit")
        message = json.loads(line)
        if "id" not in message:
            method, params = message.get("method"), message.get("params", {})
            if (method not in ("process/output", "process/exited", "process/closed")
                    or params.get("processId") not in self.process_ids):
                raise ValueError("unexpected Codex executor notification")
            if method == "process/exited":
                self.exits[params["processId"]] = params
        return message

    def request(self, method, params):
        self.sequence += 1
        self.send(method, params, self.sequence)
        while True:
            message = self.receive()
            if "id" not in message:
                continue
            if message["id"] != self.sequence or "result" not in message:
                error = message.get("error", {})
                code = error.get("code")
                raise RuntimeError(f"Codex executor rejected {method} (code {code})")
            return message["result"]

    def start(self, process_id, argv):
        self.process_ids.add(process_id)
        result = self.request("process/start", {
            "processId": process_id,
            "argv": argv,
            "cwd": f"file://{WORKING_ROOT}",
            "env": {"PATH": "/usr/bin:/bin"},
            "tty": False,
            "pipeStdin": False,
        })
        if result.get("processId") != process_id:
            raise ValueError("Codex executor returned a different process identity")

    def wait_for_exit(self, process_id):
        while process_id not in self.exits:
            if "id" in self.receive():
                raise RuntimeError("unexpected Codex executor response")
        event = self.exits[process_id]
        if event.get("sandboxDenied") is True or type(event.get("exitCode")) is not int:
            raise RuntimeError("Codex executor did not report a process exit")
        return event["exitCode"]


def check_executor(guest, expected):
    guest.expect("FQ_EXECUTOR_READY", timeout=10)
    rpc = ExecutorRpc(guest)
    session = rpc.request("initialize", {"clientName": "excude-vm-probe"})
    if not re.fullmatch(r"[0-9a-fA-F-]{36}", session.get("sessionId", "")):
        raise ValueError("invalid Codex executor session identity")
    rpc.send("initialized", {})
    # The command is built by the factory and reads the fixed manifest inside
    # the guest. There is no route for task commands, project hooks, or inference.
    probe = (
        "set -eu; /bin/busybox sha256sum checksums modes | "
        "/bin/busybox sha256sum > /tmp/excude-source-result"
    )
    rpc.start("excude-source", ["/bin/sh", "-c", probe])
    if rpc.wait_for_exit("excude-source") != 0:
        raise RuntimeError("Codex executor source check command failed")
    result = rpc.request("fs/readFile", {"path": f"file://{OUTPUT}", "followSymlinks": False})
    content = base64.b64decode(result["dataBase64"], validate=True)
    if content != f"{expected}  -\n".encode("ascii"):
        raise ValueError("Codex executor returned an unexpected source result")
    rpc.start("excude-cancel", ["/bin/busybox", "sleep", "120"])
    stopped = rpc.request("process/terminate", {"processId": "excude-cancel", "graceful": True})
    if stopped.get("running") is not True or rpc.wait_for_exit("excude-cancel") == 0:
        raise RuntimeError("Codex executor did not confirm cancellation")
    return {
        "release": RELEASE,
        "archive_sha256": ARCHIVE_SHA256,
        "session_id": session["sessionId"],
        "verified_artifact_sha256": hashlib.sha256(content).hexdigest(),
        "process_and_file_rpcs": True,
        "process_cancellation_confirmed": True,
    }
