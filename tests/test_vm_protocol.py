import unittest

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


if __name__ == "__main__":
    unittest.main()
