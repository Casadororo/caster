"""The SVG chart: one bar per row for a numeric column."""

from csvsum.read import numbers

WIDTH = 400
BAR = 20
GAP = 4


def bar_chart(header, rows, column):
    """An SVG document with one horizontal bar per number of `column`, scaled to the largest."""
    values = numbers(header, rows, column)
    top = max(values) if values else 1.0
    height = len(values) * (BAR + GAP) + GAP
    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d">' % (WIDTH, height),
    ]
    for n, value in enumerate(values):
        width = 0 if top <= 0 else int(WIDTH * max(value, 0) / top)
        parts.append('<rect x="0" y="%d" width="%d" height="%d"/>' % (GAP + n * (BAR + GAP), width, BAR))
    parts.append("</svg>")
    return "\n".join(parts) + "\n"
