"""Renders a scene's chart in the tree the proof measures: the scene names a CSV under data/, charted on its first
numeric column. Writes chart.svg and, as result.json {"value": N}, its number of bars, in --out (else
CASTER_PROOF_OUT).
"""

import argparse
import json
import os
import pathlib
import sys


def main():
    """Renders the scene and writes its result."""
    parser = argparse.ArgumentParser(prog="capture")
    parser.add_argument("--scene", required=True)
    parser.add_argument("--out", default=os.environ.get("CASTER_PROOF_OUT", ""))
    args = parser.parse_args()
    sys.path.insert(0, os.getcwd())
    from csvsum.chart import bar_chart
    from csvsum.read import numbers, read_rows

    header, rows = read_rows(os.path.join("data", args.scene + ".csv"))
    column = next((c for c in header if numbers(header, rows, c)), None)
    svg = bar_chart(header, rows, column) if column else "<svg/>\n"
    out = pathlib.Path(args.out or ".")
    out.mkdir(parents=True, exist_ok=True)
    (out / "chart.svg").write_text(svg, encoding="utf-8")
    (out / "result.json").write_text(json.dumps({"value": svg.count("<rect")}), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
