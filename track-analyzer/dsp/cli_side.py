"""The Python side of check_cli.py: runs cli.main in this process on each case read from stdin (JSON lines:
{"argv": [...], "columns": N, "mode": "parse" | "full"}) and writes {"out", "err", "code"} per case. "parse" stops
right after parse_args and prints the parsed values as JSON, as the Rust CLI does with DJTA_PARSE_ONLY=1; "full"
runs main as it is (only for cases that stop before any work). TRACK_ANALYZER_HOME is read once, at import.
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import sys


def main() -> None:
    from dj_track_analyzer import cli

    original = argparse.ArgumentParser.parse_args
    mode = {"m": "parse"}

    def parse_only(self, *a, **k):
        ns = original(self, *a, **k)
        if mode["m"] == "parse":
            print(json.dumps(vars(ns), sort_keys=True, ensure_ascii=False))
            raise SystemExit(0)
        return ns

    argparse.ArgumentParser.parse_args = parse_only
    for line in sys.stdin:
        case = json.loads(line)
        os.environ["COLUMNS"] = str(case["columns"])
        mode["m"] = case["mode"]
        argv = case["argv"]
        sys.argv = ["dj-track-analyzer", *argv]
        out, err = io.StringIO(), io.StringIO()
        code = 0
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                cli.main()
            except SystemExit as e:
                if isinstance(e.code, str):
                    print(e.code, file=sys.stderr)
                    code = 1
                else:
                    code = e.code or 0
        sys.__stdout__.write(json.dumps({"out": out.getvalue(), "err": err.getvalue(), "code": code}) + "\n")
        sys.__stdout__.flush()


if __name__ == "__main__":
    main()
