import unittest

from csvsum.chart import WIDTH, bar_chart


class ChartTest(unittest.TestCase):
    def test_one_bar_per_number_scaled_to_the_largest(self):
        svg = bar_chart(["amount"], [["1"], ["2"]], "amount")
        self.assertTrue(svg.startswith("<svg"))
        self.assertEqual(svg.count("<rect"), 2)
        self.assertIn('width="%d"' % WIDTH, svg)


if __name__ == "__main__":
    unittest.main()
