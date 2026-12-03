"""`cues scan` on a fresh data folder runs in the binary: cache.db has no `bars` or `wave` table yet, and the Rust
side read `bars` before making it, so the whole command went to Python (docs/notes/bugs.md). Python can't be
reached here, so a hand-off fails the test."""

import os
import re
import subprocess


def test_cues_scan_fresh_cache(library):
    from conftest import APP

    nml = library["nml"]
    f = library["files"][0]
    text = nml.read_text(encoding="utf-8")
    m = re.search(r'<ENTRY\b[^>]*TITLE="' + re.escape(f.stem) + r'".*?</ENTRY>', text, flags=re.S)
    entry = m.group(0).replace("</ENTRY>", '<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="12.5" LEN="0" '
                                           'REPEATS="-1" HOTCUE="0"></CUE_V2>\n</ENTRY>')
    nml.write_text(text.replace(m.group(0), entry), encoding="utf-8")
    env = {**os.environ, "TRACK_ANALYZER_PYTHON": os.devnull + "-no-python", "DJTA_WHY": "1"}
    r = subprocess.run([str(APP), "cues", "scan"], capture_output=True, text=True, encoding="utf-8", timeout=600,
                       env=env)
    assert "couldn't start the Python app" not in r.stderr, r.stderr
    assert r.returncode == 0, r.stdout + r.stderr
