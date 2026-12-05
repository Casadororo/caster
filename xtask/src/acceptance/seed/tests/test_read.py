import os
import tempfile
import unittest

from csvsum.read import numbers, read_rows


class ReadTest(unittest.TestCase):
    def write(self, text):
        fd, path = tempfile.mkstemp(suffix=".csv")
        with os.fdopen(fd, "w", encoding="utf-8", newline="") as f:
            f.write(text)
        self.addCleanup(os.remove, path)
        return path

    def test_reads_the_header_and_the_rows(self):
        header, rows = read_rows(self.write("name,amount\na,1\nb,2.5\n"))
        self.assertEqual(header, ["name", "amount"])
        self.assertEqual(rows, [["a", "1"], ["b", "2.5"]])

    def test_refuses_a_short_row(self):
        with self.assertRaises(ValueError):
            read_rows(self.write("name,amount\na\n"))

    def test_numbers_skip_cells_that_are_not_numbers(self):
        self.assertEqual(numbers(["x"], [["1"], ["n/a"], ["3"]], "x"), [1.0, 3.0])


if __name__ == "__main__":
    unittest.main()
