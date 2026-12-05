# csvsum

A small command-line tool: it reads a CSV file and writes a text summary of its numeric columns and an SVG bar
chart of one column. Python 3 standard library only.

    python -m csvsum data/sample.csv --summary out/summary.txt --chart out/chart.svg --column amount

The tests are the gate:

    python -m unittest discover -s tests -t . -q

This project was made by caster's acceptance harness and is thrown away after the run.
