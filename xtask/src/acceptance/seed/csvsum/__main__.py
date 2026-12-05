"""The command line: python -m csvsum FILE [--summary OUT] [--chart OUT --column NAME]."""

import argparse
import sys

from csvsum.chart import bar_chart
from csvsum.read import read_rows
from csvsum.summary import summarise


def main(argv=None):
    parser = argparse.ArgumentParser(prog="csvsum")
    parser.add_argument("file")
    parser.add_argument("--summary")
    parser.add_argument("--chart")
    parser.add_argument("--column")
    args = parser.parse_args(argv)
    header, rows = read_rows(args.file)
    text = summarise(header, rows)
    if args.summary:
        with open(args.summary, "w", encoding="utf-8") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
    if args.chart:
        if not args.column:
            parser.error("--chart needs --column")
        with open(args.chart, "w", encoding="utf-8") as f:
            f.write(bar_chart(header, rows, args.column))
    return 0


if __name__ == "__main__":
    sys.exit(main())
