"""Stage 14-1 (docs/RUST.md): the Rust CLI (crates/app, `dj-track-analyzer`) against cli.py.

- help: every command's -h at widths 80, 50, 140, 30 and 24;
- parses: per command and option, made from cli.py's own parser: valid values (int and float as Python reads
  them: '+4', ' 5 ', '1_0', Arabic-Indic digits, inf, nan, negative numbers), `--opt=value`, every abbreviation
  (unique or ambiguous), a missing or wrong value, wrong choices, options before and between positionals, `--`,
  unknown options and extra arguments, `-h` after an error and the reverse; the parsed values dumped as JSON
  (DJTA_PARSE_ONLY=1 on the Rust side, parse_args stopped on the Python side);
- the checks cli.main makes before starting work (`--chapters`, train's sources, tag --fields, colors' option
  pairs, hold, edit), each in data folders with no tempo view, a whole and a fractional loaded view, a path with
  a trailing slash and one under ~ (the `Library:` note before them);
- hand-offs: a few read-only commands on the real data/ run whole through the Rust binary and the Python app.

stdout, stderr and the exit code must be identical. The plant `cli` changes one Rust answer. Spy: the Rust runs
of the parse and check cases get a Python that doesn't exist, so a hand-off there fails the case.
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PLANTS = ("cli",)
PY = ROOT / ".venv/bin/python"
NO_PYTHON = "/nonexistent/python"


def _binary(tmp: Path) -> Path:
    """The release binary under the name argparse's prog comes from."""
    subprocess.run(["cargo", "build", "--release", "-p", "app"], cwd=ROOT, check=True)
    link = tmp / "bin" / "dj-track-analyzer"
    link.parent.mkdir(parents=True, exist_ok=True)
    if not link.exists():
        link.symlink_to(ROOT / "target/release/dj-track-analyzer")
    return link


def _parser() -> argparse.ArgumentParser:
    sys.path.insert(0, str(ROOT / ".claude/skills/update-docs/scripts"))
    from doc_drift import cli_parser

    return cli_parser()


INTS = ["3", "+4", " 5 ", "1_0", "٣", "-2", "x", "1.5", ""]
FLOATS = ["2.5", "1e3", " 7 ", "inf", "nan", "-1.5", "-.5", "1_0.5", "x", ""]


def _values(a: argparse.Action) -> list[list[str]]:
    if a.nargs == 0:
        return [[]]
    if a.choices:
        one = [[c] for c in a.choices] + [["nope"], [a.choices[0][:2]]]
    elif a.type is int:
        one = [[v] for v in INTS]
    elif a.type is float:
        one = [[v] for v in FLOATS]
    else:
        one = [["x"], ["-x"], ["a b"], ["日本 é"], ["--"], ["-5"]]
    if a.nargs == "+":
        return one + [one[0] + one[0], []]
    if a.nargs == "?":
        return one + [[]]
    return one


def _cases(ap: argparse.ArgumentParser) -> list[list[str]]:
    sub = next(a for a in ap._actions if isinstance(a, argparse._SubParsersAction))
    cases = [[], ["-h"], ["--he"], ["--nope", "stats"], ["bogus"], ["sta"], ["stats", "--native", "--native"],
             ["-hx"], ["-x"], ["--", "stats"], ["stats", "--", "x"], ["clips", "describe", "a.json", "c.mp4"]]
    for name, sp in sub.choices.items():
        typed = "clips describe".split() if name == "clips-describe" else [name]
        pos = [a for a in sp._actions if not a.option_strings]
        opts = [a for a in sp._actions if a.option_strings and not isinstance(a, argparse._HelpAction)]
        base = []
        for a in pos:
            if a.nargs is None:
                base.append(a.choices[0] if a.choices else "p1")
            elif a.nargs == "+":
                base += ["p2", "p3"]
        cases += [typed, typed + base, typed + base + ["--nope"], typed + base + ["extra1", "extra2"],
                  typed + base + ["--", "-x"], typed + ["--"] + base, typed + base + ["-h"], typed + ["-hx"] + base,
                  typed + base + ["--nope", "-h"]]
        for a in pos:
            if a.choices:
                cases.append(typed + [("nope" if p is a else (p.choices[0] if p.choices else "p1")) for p in pos
                                      if p.nargs is None])
            if a.nargs in ("?", "*"):
                cases += [typed + base + ["q1"], typed + base + ["q1", "q2"], typed + ["q1"] + base]
        for a in opts:
            o = a.option_strings[-1] if a.option_strings[-1].startswith("--") else a.option_strings[0]
            for vals in _values(a):
                cases.append(typed + base + [o, *vals])
                cases.append(typed + [o, *vals] + base)
                if len(vals) == 1:
                    cases.append(typed + base + [f"{o}={vals[0]}"])
            if a.nargs == 0:
                cases += [typed + base + [f"{o}=1"], typed + base + [f"{o}="]]
            else:
                cases.append(typed + base + [o])
                if pos:
                    cases.append(typed + [base[0] if base else "p1", o, *_values(a)[0], *base[1:]])
            if isinstance(a, argparse._AppendAction):
                v = _values(a)[0]
                cases.append(typed + base + [o, *v, o, *v])
            for k in range(3, len(o)):
                cases.append(typed + base + [o[:k], *_values(a)[0]])
    return cases


CHECKS = [["analyze", "x.wav", "--chapters"], ["analyze", "x.wav", "--chapters", "--tracklist"],
          ["analyze", "x.wav", "--chapters", "--tracklist", "h.nml"], ["analyze", "x.wav", "--chapters", "--tracklist="],
          ["train", "a", "--traktor-genre", "g"], ["train", "--traktor-playlist", "p", "--traktor-genre", "g"],
          ["train"], ["train", "--by-tag"], ["train", ""],
          ["tag", "--fields", "foo"], ["tag", "--fields", "key,camelot"], ["tag", "--fields", " Genre , KEY,camelot"],
          ["tag", "--fields", "genre,,bpm,x"], ["tag", "--fields", "GENRE,İ"],
          ["colors", "review", "--use", "mine"], ["colors", "apply", "--use", "auto"], ["colors", "guessed", "--use", "mine"],
          ["colors", "review", "--accept", "x"], ["colors", "apply", "--accept", "x"], ["colors", "review", "--planned"],
          ["colors", "review", "--keep", "x"], ["colors", "review", "--forget", "x", "--apply"],
          ["hold", "--genre", "a", "--colour", "b"], ["hold", "--release"], ["hold", "--genre", "", "--release"],
          ["edit", "--colour", "Red"], ["edit", "--clear", "genre"], ["edit", "", "--hype", "3"], ["edit", "--bpm", ""]]
HANDOFFS = [["hold"], ["edit"], ["mixes", "--json"], ["stats", "--native"], ["clips", "describe", "-h"]]


def _homes(tmp: Path) -> list[tuple[str, str]]:
    homes = []
    for label, state in (("none", None), ("view 145", '{"bpm": 145}'), ("view 145.5", '{"bpm": 145.5, "x": 1}'),
                         ("view 1e-7", '{"bpm": 1e-7}'), ("view 0", '{"bpm": 0}')):
        d = tmp / f"home-{len(homes)}"
        d.mkdir()
        if state:
            (d / "tempo-loaded.json").write_text(state, encoding="utf-8")
        homes.append((label, str(d)))
    homes.append(("trailing slash", str(tmp / "home-1") + "//"))
    homes.append(("under ~", "~/.dj-track-analyzer-check-missing"))
    return homes


def _python(cases: list[tuple[list[str], int, str]], home: str) -> list[dict]:
    env = {**os.environ, "TRACK_ANALYZER_HOME": home}
    stdin = "".join(json.dumps({"argv": a, "columns": c, "mode": m}) + "\n" for a, c, m in cases)
    r = subprocess.run([str(PY), str(ROOT / "dsp/cli_side.py")], input=stdin, capture_output=True, text=True,
                       env=env, cwd=ROOT, check=True)
    return [json.loads(line) for line in r.stdout.splitlines()]


def _rust(binary: Path, argv: list[str], columns: int, mode: str, home: str | None, python: str) -> dict:
    env = {**os.environ, "COLUMNS": str(columns), "TRACK_ANALYZER_PYTHON": python}
    env.pop("DJTA_PARSE_ONLY", None)
    if mode == "parse":
        env["DJTA_PARSE_ONLY"] = "1"
    if home is not None:
        env["TRACK_ANALYZER_HOME"] = home
    r = subprocess.run([str(binary), *argv], capture_output=True, text=True, env=env, cwd=ROOT)
    return {"out": r.stdout, "err": r.stderr, "code": r.returncode}


def _compare(label: str, cases, py, rs, plant: str | None, shown: list[int]) -> int:
    bad = 0
    for k, ((argv, cols, _), p, r) in enumerate(zip(cases, py, rs)):
        if plant == "cli" and k == len(cases) // 2:
            r = {**r, "err": r["err"] + "x"}
        if p != r:
            bad += 1
            if shown[0] < 8:
                shown[0] += 1
                print(f"  {label}: {argv!r} at {cols} columns")
                for key in ("code", "out", "err"):
                    if p[key] != r[key]:
                        print(f"    {key}: python {p[key]!r}\n    {'':{len(key)}}  rust   {r[key]!r}")
    return bad


GOLDEN = ROOT / "crates/app/tests/goldens/cli.json.gz"


def _golden(tmp: Path, cases, home0: str, homes, checks) -> None:
    """Stage 15-8: Python's answers to the help, parse and check cases, for crates/app/tests/goldens_cli.rs. The temp
    folder is written "{tmp}" and the home folder "{~}" (the Rust test puts its own back)."""
    import gzip

    def norm(r: dict) -> dict:
        return {k: v.replace(str(tmp), "{tmp}").replace(str(Path.home()), "{~}") if isinstance(v, str) else v
                for k, v in r.items()}

    out = [{"argv": a, "columns": c, "mode": m, "home": "parse", **norm(r)}
           for (a, c, m), r in zip(cases, _python(cases, home0))]
    for label, home in homes:
        out += [{"argv": a, "columns": c, "mode": m, "home": label, **norm(r)}
                for (a, c, m), r in zip(checks, _python(checks, home))]
    GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    GOLDEN.write_bytes(gzip.compress(json.dumps(out, ensure_ascii=False, separators=(",", ":")).encode(), 9, mtime=0))
    print(f"cli: {len(out)} cases kept in {GOLDEN}")


def check(plant: str | None) -> int:
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        binary = _binary(tmp)
        ap = _parser()
        sub = next(a for a in ap._actions if isinstance(a, argparse._SubParsersAction))
        shown = [0]
        bad = total = 0

        helps = [([], w, "parse") for w in (80, 50, 140, 30, 24)]
        for name in sub.choices:
            typed = "clips describe".split() if name == "clips-describe" else [name]
            helps += [(typed + ["-h"], w, "parse") for w in (80, 50, 140, 30, 24)]
        helps = [(a if a else ["-h"], w, m) for a, w, m in helps]
        parses = [(a, 80, "parse") for a in _cases(ap)]
        cases = helps + parses
        home0 = str(tmp / "home-parse")
        py = _python(cases, home0)
        rs = [_rust(binary, a, c, m, home0, NO_PYTHON) for a, c, m in cases]
        b = _compare("parse", cases, py, rs, plant, shown)
        print(f"help and parses: {len(cases) - b} of {len(cases)} identical ({len(helps)} help texts)")
        bad += b
        total += len(cases)

        checks = [(a, 80, "full") for a in CHECKS]
        n = 0
        homes = _homes(tmp)
        for label, home in homes:
            py = _python(checks, home)
            rs = [_rust(binary, a, c, m, home, NO_PYTHON) for a, c, m in checks]
            b = _compare(f"checks ({label})", checks, py, rs, None, shown)
            n += len(checks) - b
            bad += b
            total += len(checks)
        print(f"checks before work: {n} of {len(checks) * len(homes)} identical ({len(homes)} data folders)")
        if os.environ.get("GOLDENS"):
            _golden(tmp, cases, home0, homes, checks)

        hand = []
        for argv in HANDOFFS:
            env = {k: v for k, v in os.environ.items() if k not in ("TRACK_ANALYZER_HOME", "DJTA_PARSE_ONLY")}
            env["COLUMNS"] = "80"
            p = subprocess.run([str(ROOT / ".venv/bin/dj-track-analyzer"), *argv], capture_output=True, text=True,
                               env=env, cwd=ROOT)
            hand.append({"out": p.stdout, "err": p.stderr, "code": p.returncode})
        rs = [_rust(binary, a, 80, "full", None, str(PY)) for a in HANDOFFS]
        hcases = [(a, 80, "full") for a in HANDOFFS]
        b = _compare("hand-off", hcases, hand, rs, None, shown)
        print(f"hand-offs: {len(HANDOFFS) - b} of {len(HANDOFFS)} identical")
        bad += b
        total += len(HANDOFFS)
        print(f"cli: {total - bad} of {total} identical")
        return bad


if __name__ == "__main__":
    raise SystemExit(1 if check(sys.argv[1] if len(sys.argv) > 1 else None) else 0)
