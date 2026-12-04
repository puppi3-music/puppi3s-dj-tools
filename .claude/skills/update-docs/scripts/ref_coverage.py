"""Check the command reference (docs/commands/*.html) against the real CLI parser: every command and action has a
section (id="<command>" or id="<command>-<action>") on its area's page, and every option appears there in <code>.
Areas whose page isn't written yet are listed as such. Run from track-analyzer/, with the binary built (cli_spec.py):
python3 .claude/skills/update-docs/scripts/ref_coverage.py"""
import html, re
from pathlib import Path

from cli_spec import spec

# command → area page. Keep in step with docs/commands/index.html's area cards.
AREAS = {
    "colours.html": ["colors"],
    "library.html": ["setup", "scan", "analyze", "stats", "export", "keys", "styles"],
    "genres.html": ["tag", "untag", "names", "regenre", "train", "traktor", "hold", "edit"],
    "hype-sets.html": ["hype", "set", "crates"],
    "cues-grids-sync.html": ["cues", "grids", "sync"],
    "tempo.html": ["tempo", "install"],
    "mixes.html": ["mixes", "clips", "clips-describe"],
    "app.html": ["web", "serve", "update"],
}
# options documented on another area's page as well (analyze's mix options live with the mixes)
ALSO = {"analyze": ["mixes.html"]}

# the hidden two-word command (`clips describe`) under its parser's name, as AREAS has it
cmds = {name.replace(" ", "-"): opts for name, opts in spec().items()}

docs = Path("docs/commands")
mapped = {c for v in AREAS.values() for c in v}
for c in sorted(set(cmds) - mapped):
    print(f"UNMAPPED command {c}: add it to AREAS here and to an area card in index.html")
missing = 0
for page, names in AREAS.items():
    f = docs / page
    if not f.exists():
        print(f"not written yet: {page} ({', '.join(names)})"); continue
    text = f.read_text()
    ids = set(re.findall(r'id="([^"]+)"', text))
    codes = " ".join(html.unescape(re.sub("<[^>]+>", "", c)) for c in re.findall(r"<code>(.*?)</code>", text, re.S))
    for name in names:
        if name not in cmds: continue  # e.g. a command on another branch
        opts = cmds[name]
        extra = " ".join((docs / o).read_text() for o in ALSO.get(name, []) if (docs / o).exists())
        acts = [c for strings, c, *_ in opts if strings == ["action"] and c]  # the positional `action`
        want = [f"{name}-{ch}" for c in acts for ch in c] or [name]
        for i in want:
            if i not in ids: missing += 1; print(f"{page}: no section id=\"{i}\"")
        for strings, *_ in opts:
            if not strings[0].startswith("-"): continue  # a positional (its dest)
            o = max(strings, key=len)
            if not re.search(re.escape(o) + r"(?![\w-])", codes + extra):
                missing += 1; print(f"{page}: {name} {o} not in a <code>")
# every page's sidebar lists the area pages in the same order (the order of AREAS)
order = [p for p in AREAS if (docs / p).exists()]
for f in sorted(docs.glob("*.html")):
    nav = re.search(r'<nav class="toc".*?</nav>', f.read_text(encoding="utf-8"), re.S)
    got = [p for p in re.findall(r'<a href="([a-z-]+\.html)"', nav.group(0) if nav else "") if p in AREAS]
    if got != order:
        missing += 1; print(f"{f.name}: sidebar order {' '.join(got)} (want {' '.join(order)})")
print("missing", missing)
