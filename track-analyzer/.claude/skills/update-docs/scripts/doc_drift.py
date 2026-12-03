"""Compare the CLI surface in the code with what README.md, docs/GUIDE.html and docs/IDEAS.md mention.

Run from the project root:  uv run python .claude/skills/update-docs/scripts/doc_drift.py
Read-only. Prints the real CLI (commands, options, defaults), then what each doc is missing,
broken in-page anchors/links in docs/GUIDE.html, and docs mentioning options that no longer exist.
"""
import argparse
import re
import sys
from pathlib import Path

ROOT = Path.cwd()
DOCS = ["README.md", "docs/GUIDE.html", "docs/IDEAS.md"]
NOT_OURS = {"--directory", "--version", "--project", "--python", "--extra", "--inexact",  # uv / tool flags the docs may show
            "--rm"}  # docker compose run --rm


class _Captured(Exception):
    pass


def cli_parser() -> argparse.ArgumentParser:
    """Build cli.main()'s parser without running anything (parse_args is intercepted)."""
    from dj_track_analyzer import cli

    holder = {}
    original = argparse.ArgumentParser.parse_args

    def grab(self, *a, **k):
        holder["p"] = self
        raise _Captured

    argparse.ArgumentParser.parse_args = grab
    try:
        cli.main()
    except _Captured:
        pass
    finally:
        argparse.ArgumentParser.parse_args = original
    return holder["p"]


def surface(parser):
    """{command: [(option strings, choices, default, help)]}"""
    out = {}
    for act in parser._actions:
        if isinstance(act, argparse._SubParsersAction):
            for name, sp in act.choices.items():
                opts = []
                for a in sp._actions:
                    if isinstance(a, argparse._HelpAction):
                        continue
                    opts.append((a.option_strings or [a.dest], a.choices, a.default, a.help or ""))
                # a hidden parser typed as two words (`clips describe` runs `clips-describe`): its prog says how
                out[sp.prog.split(" ", 1)[1] if " " in sp.prog and "-" in name else name] = opts
    return out


def rust_surface() -> dict | None:
    """The Rust CLI's commands and options (crates/app, docs/RUST.md stage 14) in surface()'s form, or None when
    the binary isn't built (cargo build --release -p app)."""
    import json
    import os
    import subprocess

    exe = ROOT / "target/release" / ("dj-track-analyzer.exe" if sys.platform == "win32" else "dj-track-analyzer")
    if not exe.exists():
        return None
    out = subprocess.run([str(exe)], env={**os.environ, "DJTA_DUMP_SPEC": "1"}, capture_output=True, text=True,
                         check=True).stdout
    return {cmd: [(s, c, d, h) for s, c, d, h in opts] for cmd, opts in json.loads(out).items()}


def cli_differences(py: dict, rs: dict) -> list[str]:
    """What one CLI has and the other lacks, or has differently (choices, default, help)."""
    out = [f"{cmd}: only in {side}" for side, a, b in (("Python", py, rs), ("Rust", rs, py)) for cmd in a if cmd not in b]
    for cmd in py.keys() & rs.keys():
        p = {s: (list(c) if c else None, d, h) for strings, c, d, h in py[cmd] for s in strings}
        r = {s: (list(c) if c else None, d, h) for strings, c, d, h in rs[cmd] for s in strings}
        out += [f"{cmd} {s}: only in Python" for s in p if s not in r]
        out += [f"{cmd} {s}: only in Rust" for s in r if s not in p]
        for s in p.keys() & r.keys():
            for what, x, y in zip(("choices", "default", "help"), p[s], r[s]):
                if x != y:
                    out.append(f"{cmd} {s}: {what} {x!r} in Python, {y!r} in Rust")
    return sorted(out)


def main() -> None:
    cli = surface(cli_parser())
    docs = {d: (ROOT / d).read_text() if (ROOT / d).exists() else "" for d in DOCS}

    print("== CLI in the code ==")
    for cmd, opts in cli.items():
        print(f"\n{cmd}")
        for strings, choices, default, help_ in opts:
            extra = f" choices={list(choices)}" if choices else ""
            if default not in (None, False, [], argparse.SUPPRESS):
                extra += f" default={default}"
            print(f"  {', '.join(strings):28}{extra}  {help_}")

    rs = rust_surface()
    print("\n== Rust CLI vs Python CLI (until stage 15 removes Python) ==")
    if rs is None:
        print("  not built: cargo build --release -p app")
    else:
        diff = cli_differences(cli, rs)
        print("  " + ("\n  ".join(diff) if diff else "the same commands and options"))

    print("\n== Missing from docs (README = reference, so it should have everything) ==")
    for d in ("README.md", "docs/GUIDE.html"):
        text = docs[d]
        miss = []
        for cmd, opts in cli.items():
            if not re.search(rf"\b{re.escape(cmd)}\b", text):
                miss.append(cmd)
            for strings, choices, *_ in opts:
                for s in strings:
                    if s.startswith("--") and s not in text:
                        miss.append(f"{cmd} {s}")
                for c in choices or []:
                    forms = [cmd] + [s for s in strings if s.startswith("--")]  # `tempo load` or `--use mine`
                    if not any(re.search(rf"{re.escape(f)} {re.escape(str(c))}\b", text) for f in forms):
                        miss.append(f"{cmd} {c}")
        print(f"\n{d}: {len(miss)}")
        for m in miss:
            print(f"  - {m}")

    print("\n== Options mentioned in docs that the CLI doesn't have ==")
    known = {s for opts in cli.values() for o in opts for s in o[0]}
    for d, text in docs.items():
        text = re.sub(r"<style.*?</style>|var\(--[\w-]+\)", "", text, flags=re.S)
        stale = sorted({m for m in re.findall(r"(?<![\w-])--[a-z][a-z0-9-]+", text)} - known - NOT_OURS)
        print(f"  {d}: {', '.join(stale) or 'none'}")

    print("\n== docs/GUIDE.html links ==")
    g = docs["docs/GUIDE.html"]
    ids = set(re.findall(r'\bid="([^"]+)"', g))
    bad = [h for h in re.findall(r'href="#([^"]+)"', g) if h not in ids]
    files = [f for f in re.findall(r'href="([^"#:]+)"', g) if not (ROOT / "docs" / f).exists()]
    print(f"  broken anchors: {bad or 'none'}\n  missing files: {files or 'none'}")
    # README.md#anchor links (GitHub slugs: lowercase, punctuation dropped, spaces → -)
    readme = (ROOT / "README.md").read_text()
    slugs = {re.sub(r"[^\w\- ]", "", h.strip().lower()).replace(" ", "-")
             for h in re.findall(r"^#{1,6} (.+)$", readme, flags=re.M)}
    refs = re.findall(r"\]\(#([^)]+)\)", readme) + re.findall(r'href="\.\./README\.md#([^"]+)"', g)
    print(f"  broken README anchors: {sorted(set(r for r in refs if r not in slugs)) or 'none'}")
    for d in ("README.md", "docs/IDEAS.md", "CLAUDE.md"):
        text = (ROOT / d).read_text() if (ROOT / d).exists() else ""
        files = [f for f in re.findall(r"\]\(([^)#:]+)\)", text) if not ((ROOT / d).parent / f).exists()]
        if files:
            print(f"  {d} missing files: {files}")
    # example folder names carry the current version (puppi3s-track-analyzer-<version>)
    ver = re.search(r'^version = "([^"]+)"', (ROOT / "pyproject.toml").read_text(), re.M).group(1)
    for d in ["README.md", "docs/GUIDE.html", "docs/WINDOWS.md", *sorted(str(p.relative_to(ROOT)) for p in (ROOT / "docs/commands").glob("*.html"))]:
        old = sorted({v for v in re.findall(r"puppi3s-track-analyzer-(\d+\.\d+\.\d+)", (ROOT / d).read_text(encoding="utf-8")) if v != ver})
        if old:
            print(f"  {d}: example version {', '.join(old)} (now {ver})")


if __name__ == "__main__":
    main()
