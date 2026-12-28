"""Append a small initramfs overlay without extracting the Debian archive."""
import gzip
import hashlib
import pathlib
import shlex
import sys

KERNEL_SHA = "0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65"
INITRD_SHA = "25043bd5f0cc587aa7d55ba2f2e2a26df72bcbd82accb8905c0435439a9e501b"


def verify(path, digest):
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise ValueError("Debian input digest mismatch: " + str(path))


def archive(name, data, mode):
    name = name.encode() + b"\0"
    fields = [1, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name), 0]
    header = b"070701" + b"".join(f"{v:08x}".encode() for v in fields)
    out = header + name
    out += b"\0" * (-len(out) % 4)
    out += data
    return out + b"\0" * (-len(out) % 4)


def build(directory, sentinels, destination, port):
    verify(directory / "vmlinuz", KERNEL_SHA)
    verify(directory / "initrd.gz", INITRD_SHA)
    source = pathlib.Path(__file__).with_name("guest-init.sh").read_text()
    source = source.replace("__SENTINELS__", " ".join(shlex.quote(str(p)) for p in sentinels))
    source = source.replace("__HOST_PORT__", str(int(port)))
    overlay = archive("init", source.encode(), 0o100755)
    worker = pathlib.Path(__file__).with_name("worker.sh").read_bytes()
    overlay += archive("worker.sh", worker, 0o100555)
    overlay += archive("TRAILER!!!", b"", 0)
    # Kernel supports concatenated initramfs archives.
    destination.write_bytes((directory / "initrd.gz").read_bytes() + gzip.compress(overlay, mtime=0))


if __name__ == "__main__":
    raise SystemExit("Use qualify.py to build a scoped synthetic initramfs")
