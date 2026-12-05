"""Judges a capture: whether the chart.svg in --from reads as an SVG document. Writes its number of problems (0 or
1) as result.json {"value": N}, and what it found, in --out (else CASTER_PROOF_OUT).
"""

import argparse
import json
import os
import pathlib
import sys
import xml.etree.ElementTree as ElementTree


def main():
    """Reads the capture and writes the result."""
    parser = argparse.ArgumentParser(prog="compare")
    parser.add_argument("--from", dest="source", required=True)
    parser.add_argument("--out", default=os.environ.get("CASTER_PROOF_OUT", ""))
    args = parser.parse_args()
    found = "chart.svg reads as an SVG document"
    problems = 0
    try:
        root = ElementTree.parse(os.path.join(args.source, "chart.svg")).getroot()
        if not root.tag.endswith("svg"):
            problems, found = 1, "the root element is %s, not svg" % root.tag
    except (OSError, ElementTree.ParseError) as e:
        problems, found = 1, "chart.svg does not read: %s" % e
    out = pathlib.Path(args.out or ".")
    out.mkdir(parents=True, exist_ok=True)
    (out / "compare.txt").write_text(found + "\n", encoding="utf-8")
    (out / "result.json").write_text(json.dumps({"value": problems}), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
