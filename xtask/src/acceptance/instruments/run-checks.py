"""Runs one of the project's checks in the tree the proof measures and writes its count of problems.

--check tests: the unit tests under tests/, their failures and errors (1 when none ran).
--check lints: the files under csvsum/ that do not parse, and the names a module imports and never reads.

The count goes to result.json as {"value": N} in --out, else in CASTER_PROOF_OUT; the check's log beside it.
"""

import argparse
import ast
import io
import json
import os
import pathlib
import sys
import unittest


def tests(log):
    """Failures and errors of the unit tests; 1 when no test ran."""
    sys.path.insert(0, os.getcwd())
    suite = unittest.defaultTestLoader.discover("tests", top_level_dir=".")
    result = unittest.TextTestRunner(stream=log, verbosity=2).run(suite)
    if result.testsRun == 0:
        log.write("no test ran\n")
        return 1
    return len(result.failures) + len(result.errors)


def unused_imports(tree):
    """The names a module imports and never reads, with their lines."""
    imported = {}
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                imported[(alias.asname or alias.name).split(".")[0]] = node.lineno
        elif isinstance(node, ast.ImportFrom):
            for alias in node.names:
                imported[alias.asname or alias.name] = node.lineno
    read = {n.id for n in ast.walk(tree) if isinstance(n, ast.Name)}
    return sorted((line, name) for name, line in imported.items() if name not in read)


def lints(log):
    """Files under csvsum/ that do not parse, and imports nothing reads."""
    problems = 0
    for path in sorted(pathlib.Path("csvsum").rglob("*.py")):
        text = path.read_text(encoding="utf-8")
        try:
            tree = ast.parse(text, filename=str(path))
        except SyntaxError as e:
            log.write("%s:%s: does not parse: %s\n" % (path.as_posix(), e.lineno, e.msg))
            problems += 1
            continue
        for line, name in unused_imports(tree):
            log.write("%s:%d: %s is imported and never read\n" % (path.as_posix(), line, name))
            problems += 1
    return problems


def main():
    """Runs the check and writes its result."""
    parser = argparse.ArgumentParser(prog="run-checks")
    parser.add_argument("--check", choices=["tests", "lints"], required=True)
    parser.add_argument("--out", default=os.environ.get("CASTER_PROOF_OUT", ""))
    args = parser.parse_args()
    out = pathlib.Path(args.out or ".")
    out.mkdir(parents=True, exist_ok=True)
    log = io.StringIO()
    value = tests(log) if args.check == "tests" else lints(log)
    (out / ("%s.log" % args.check)).write_text(log.getvalue(), encoding="utf-8")
    (out / "result.json").write_text(json.dumps({"value": value}), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
