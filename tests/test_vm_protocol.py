import hashlib
import io
import json
import struct
import tempfile
from pathlib import Path
import unittest

from scripts.vm_qualification.check_objective_input import make_overlay
from scripts.vm_qualification.objective_executor import ARCHIVE, read_executor
from scripts.vm_qualification.qualify import parse_artifact


class VmArtifactProtocolTest(unittest.TestCase):
    def test_scoped_scalar(self):
        self.assertEqual(parse_artifact("FQ_ARTIFACT A 12", "A"), b"12\n")

    def test_rejects_untrusted_paths_and_mismatches(self):
        for line in ("FQ_ARTIFACT B 12", "FQ_ARTIFACT A ../host",
                     "FQ_ARTIFACT A 12\nother", "FQ_ARTIFACT A 99",
                     "FQ_ARTIFACT A " + "1" * 1000):
            with self.subTest(line=line):
                with self.assertRaises(ValueError):
                    parse_artifact(line, "A")


class ObjectiveSourceInputTest(unittest.TestCase):
    def test_vm_input_is_bound_to_snapshot_bytes_and_confined_to_source_directory(self):
        path = b"bin/check"
        data = b"#!/bin/sh\nexit 0\n"
        digest = hashlib.sha256(
            struct.pack(">Q", len(path)) + path + bytes([4]) + struct.pack(">Q", len(data)) + data
        ).hexdigest()
        manifest = {
            "commit": "a" * 40, "snapshot": digest,
            "files": [{"path": path.decode(), "bytes": len(data), "kind": 4}],
        }

        def capture(payload):
            return make_overlay(io.BytesIO(json.dumps(manifest).encode() + b"\n" + payload))

        observed, overlay, verification = capture(data)
        self.assertEqual(observed["snapshot"], digest)
        self.assertIn(b"excude-objective-input/source/bin/check\0", overlay)
        self.assertEqual(len(verification), 64)
        with self.assertRaisesRegex(ValueError, "differs from"):
            capture(b"x" + data[1:])
        with self.assertRaisesRegex(ValueError, "differs from"):
            capture(data + b"x")
        manifest["files"][0]["path"] = "../../init"
        with self.assertRaisesRegex(ValueError, "invalid source path"):
            capture(data)


    def test_executor_rejects_unpinned_release_archive(self):
        with tempfile.TemporaryDirectory() as directory:
            assets = Path(directory)
            (assets / ARCHIVE).write_bytes(b"unverified archive")
            with self.assertRaisesRegex(ValueError, "pinned asset"):
                read_executor(assets)


if __name__ == "__main__":
    unittest.main()
