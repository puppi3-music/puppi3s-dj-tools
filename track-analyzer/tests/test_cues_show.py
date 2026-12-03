"""`cues show` on a track whose file can't be decoded: a plain message, as `cues scan` lists it, not a traceback
(docs/notes/bugs.md; the Rust side is held to the same by dsp/check_native.py's `cues` group)."""

import argparse
import re

import pytest


def test_show_unreadable_file(library):
    from dj_track_analyzer import cues

    nml = library["nml"]
    f = library["files"][0]
    text = nml.read_text(encoding="utf-8")
    m = re.search(r'<ENTRY\b[^>]*TITLE="' + re.escape(f.stem) + r'".*?</ENTRY>', text, flags=re.S)
    entry = m.group(0).replace("</ENTRY>", '<CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="12.5" LEN="0" '
                                           'REPEATS="-1" HOTCUE="0"></CUE_V2>\n</ENTRY>')
    nml.write_text(text.replace(m.group(0), entry), encoding="utf-8")
    f.write_bytes(b"not audio at all" * 64)
    args = argparse.Namespace(action="show", track=f.stem, nml=str(nml), use=None, workers=None, rescan=False,
                              dry_run=False)
    with pytest.raises(SystemExit) as e:
        cues.main(args)
    assert str(e.value).startswith(f"Couldn't listen to {f.name}: ")
