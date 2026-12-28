import unittest
from counter import parse_count


class CounterTests(unittest.TestCase):
    def test_positive(self):
        self.assertEqual(parse_count("12"), 12)

    def test_negative_rejected(self):
        with self.assertRaises(ValueError):
            parse_count("-1")


if __name__ == "__main__":
    unittest.main()
