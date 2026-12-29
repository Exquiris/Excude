"""Mount a checked Git snapshot in the existing networkless guest and verify its bytes.

The input stream comes from Excude's committed-tree reader. Repository files
become data in a scoped initramfs directory and are never executed.
"""
import gzip
import hashlib
import json
from pathlib import Path
import re
import struct
import sys
import tempfile

if __package__:
    from .build_initrd import INITRD_SHA, KERNEL_SHA, archive, verify
    from .qualify import LAB, Guest
    from .objective_executor import BOOT_EXECUTOR, check_executor, read_executor
    from .objective_app_server import check_app_server
else:
    from build_initrd import INITRD_SHA, KERNEL_SHA, archive, verify
    from qualify import LAB, Guest
    from objective_executor import BOOT_EXECUTOR, check_executor, read_executor
    from objective_app_server import check_app_server

MAX_FILES = 4096
MAX_BYTES = 64 * 1024 * 1024
MAX_MANIFEST = 5 * 1024 * 1024
GUEST_ROOT = "excude-objective-input"
INIT = r"""#!/bin/sh
set -eu
cd /excude-objective-input
if ! /bin/busybox sha256sum -c checksums >/dev/null 2>&1; then
    printf 'FQ_VERIFY_FAIL source checksums\n'
    exit 1
fi
while IFS= read -r row; do
    mode=${row%% *}
    path=${row#* }
    if [ ! -f "$path" ] || [ -L "$path" ]; then
        printf 'FQ_VERIFY_FAIL source file type\n'
        exit 1
    fi
    case "$mode" in
        4) [ -x "$path" ] || exit 1 ;;
        1) [ ! -x "$path" ] || exit 1 ;;
        *) exit 1 ;;
    esac
done < modes
sum=$(/bin/busybox sha256sum checksums modes | /bin/busybox sha256sum)
printf 'FQ_SOURCE_OK %s\n' "${sum%% *}"
while IFS= read -r _; do :; done
"""


def components_for(path):
    parts = path.split("/")
    if (not path or len(path) > 1024 or not path.isascii()
            or any(not 32 <= ord(char) <= 126 or char == "\\" for char in path)
            or any(part.lower() in ("", ".", "..", ".git") for part in parts)):
        raise ValueError("invalid source path")
    return parts


def read_exact(source, count):
    data = source.read(count)
    if len(data) != count:
        raise ValueError("incomplete source payload")
    return data


def make_overlay(source, executor=None):
    header = source.readline(MAX_MANIFEST + 1)
    if not header.endswith(b"\n") or len(header) > MAX_MANIFEST:
        raise ValueError("invalid objective input manifest")
    manifest = json.loads(header)
    if (not re.fullmatch("[0-9a-f]{64}", manifest["snapshot"])
            or not re.fullmatch("[0-9a-f]{40}|[0-9a-f]{64}", manifest["commit"])
            or len(manifest["files"]) > MAX_FILES):
        raise ValueError("invalid objective source identity or file count")

    init = INIT.rsplit("while IFS= read -r _; do :; done", 1)[0] + BOOT_EXECUTOR if executor else INIT
    overlay = bytearray(archive("init", init.encode(), 0o100755))
    overlay.extend(archive(GUEST_ROOT, b"", 0o040755))
    overlay.extend(archive(f"{GUEST_ROOT}/source", b"", 0o040755))
    if executor:
        overlay.extend(archive(f"{GUEST_ROOT}/executor", executor, 0o100500))
    directories = {}
    seen = set()
    digest = hashlib.sha256()
    total = 0
    checksums = []
    modes = []
    for entry in manifest["files"]:
        path = entry["path"]
        parts = components_for(path)
        size, kind = entry["bytes"], entry["kind"]
        if (type(size) is not int or not 0 <= size <= MAX_BYTES - total
                or type(kind) is not int or kind not in (1, 4)
                or path.lower() in seen):
            raise ValueError("invalid objective source file bounds")
        seen.add(path.lower())
        total += size
        data = read_exact(source, size)
        name = path.encode("ascii")
        digest.update(struct.pack(">Q", len(name)) + name)
        digest.update(bytes([kind]) + struct.pack(">Q", size))
        digest.update(data)
        for index in range(1, len(parts)):
            folder = "/".join(parts[:index])
            previous = directories.get(folder.lower())
            if previous is not None and previous != folder:
                raise ValueError("case-colliding source directory")
            if previous is None:
                directories[folder.lower()] = folder
                overlay.extend(archive(f"{GUEST_ROOT}/source/{folder}", b"", 0o040755))
        overlay.extend(archive(f"{GUEST_ROOT}/source/{path}", data, 0o100755 if kind == 4 else 0o100644))
        checksums.append(f"{hashlib.sha256(data).hexdigest()}  source/{path}\n")
        modes.append(f"{kind} source/{path}\n")
    if seen.intersection(directories) or source.read(1) or digest.hexdigest() != manifest["snapshot"]:
        raise ValueError("objective source payload differs from the approved tree snapshot")
    checksums = "".join(checksums).encode("ascii")
    modes = "".join(modes).encode("ascii")
    if not checksums:
        raise ValueError("empty objective input")
    overlay.extend(archive(f"{GUEST_ROOT}/checksums", checksums, 0o100444))
    overlay.extend(archive(f"{GUEST_ROOT}/modes", modes, 0o100444))
    overlay.extend(archive("TRAILER!!!", b"", 0))
    check_manifest = (
        f"{hashlib.sha256(checksums).hexdigest()}  checksums\n"
        f"{hashlib.sha256(modes).hexdigest()}  modes\n"
    ).encode("ascii")
    return manifest, overlay, hashlib.sha256(check_manifest).hexdigest()


def main():
    if sys.argv[1:] not in ([], ["--verify-executor"]):
        raise ValueError("invalid VM input verifier arguments")
    executor = read_executor(LAB) if sys.argv[1:] else None
    manifest, overlay, expected = make_overlay(sys.stdin.buffer, executor)
    verify(LAB / "vmlinuz", KERNEL_SHA)
    base_initrd = (LAB / "initrd.gz").read_bytes()
    if hashlib.sha256(base_initrd).hexdigest() != INITRD_SHA:
        raise ValueError("Debian initramfs digest mismatch")

    executor_report = None
    with tempfile.TemporaryDirectory(prefix="excude-objective-input-") as directory:
        initrd = Path(directory) / "objective-initrd.gz"
        initrd.write_bytes(base_initrd + gzip.compress(overlay, mtime=0))
        with tempfile.TemporaryFile() as log:
            guest = Guest("objective-input", initrd, log)
            try:
                guest.expect(f"FQ_SOURCE_OK {expected}", timeout=45)
                if executor:
                    executor_report = check_executor(guest, expected)
            finally:
                guest.stop()
        if executor_report is not None:
            executor_report["app_server"] = check_app_server(initrd, expected, Path(directory))
    report = {
        "source_commit": manifest["commit"],
        "source_snapshot": manifest["snapshot"],
        "verified_files": len(manifest["files"]),
        "guest_file_checks_and_modes": True,
        "termination_confirmed": True,
        "live_provider_started": False,
    }
    if executor_report is not None:
        report["executor"] = executor_report
    print(json.dumps(report))


if __name__ == "__main__":
    main()
