"""Reading a CSV file into a header and rows of text cells."""

import csv


def read_rows(path):
    """The header and the rows of the CSV file at `path`; every row has the header's length."""
    with open(path, newline="", encoding="utf-8") as f:
        reader = csv.reader(f)
        header = next(reader, [])
        rows = []
        for row in reader:
            if len(row) != len(header):
                raise ValueError("row %d has %d cells, not %d" % (reader.line_num, len(row), len(header)))
            rows.append(row)
    return header, rows


def numbers(header, rows, column):
    """The values of `column` that parse as numbers, in row order."""
    i = header.index(column)
    out = []
    for row in rows:
        try:
            out.append(float(row[i]))
        except ValueError:
            pass
    return out
