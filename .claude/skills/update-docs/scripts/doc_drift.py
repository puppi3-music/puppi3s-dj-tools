"""Compare the CLI surface in the code with what README.md, docs/GUIDE.html and docs/IDEAS.md mention.

Run from the repo's root, with the binary built:  python3 .claude/skills/update-docs/scripts/doc_drift.py
Read-only. Prints the real CLI (commands, options, defaults; read from the binary, cli_spec.py), then what each doc is missing,
broken in-page anchors/links in docs/GUIDE.html, and docs mentioning options that no longer exist.
"""
import re

from cli_spec import ROOT, spec

DOCS = ["README.md", "docs/GUIDE.html", "docs/IDEAS.md"]
NOT_OURS = {"--directory", "--version", "--project", "--python", "--extra", "--inexact",  # uv / tool flags the docs may show
            "--rm"}  # docker compose run --rm


def main() -> None:
    cli = spec()
    docs = {d: (ROOT / d).read_text() if (ROOT / d).exists() else "" for d in DOCS}

    print("== CLI in the code ==")
    for cmd, opts in cli.items():
        print(f"\n{cmd}")
        for strings, choices, default, help_ in opts:
            extra = f" choices={list(choices)}" if choices else ""
            if default not in (None, False, [], "==SUPPRESS=="):
                extra += f" default={default}"
            print(f"  {', '.join(strings):28}{extra}  {help_}")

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
