"""The text summary: count, minimum, maximum and mean of each numeric column."""

from csvsum.read import numbers


def summarise(header, rows):
    """One line per column with at least one number, in header order."""
    lines = []
    for column in header:
        values = numbers(header, rows, column)
        if not values:
            continue
        mean = sum(values) / len(values)
        lines.append(
            "%s: count %d, min %g, max %g, mean %.2f" % (column, len(values), min(values), max(values), mean)
        )
    return "\n".join(lines) + "\n"
