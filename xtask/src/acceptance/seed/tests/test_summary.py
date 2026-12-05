import unittest

from csvsum.summary import summarise


class SummaryTest(unittest.TestCase):
    def test_one_line_per_numeric_column(self):
        text = summarise(["name", "amount"], [["a", "1"], ["b", "3"]])
        self.assertEqual(text, "amount: count 2, min 1, max 3, mean 2.00\n")


if __name__ == "__main__":
    unittest.main()
