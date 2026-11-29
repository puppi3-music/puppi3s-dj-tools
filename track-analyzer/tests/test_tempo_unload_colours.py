"""unload's "kept your change" messages name a colour only for 1-7: "0" was shown as Magenta (COLOR_NAMES[-1]) and
"8" raised IndexError, so unload failed (docs/notes/bugs.md). Rust (tempo.rs) and python=True alike."""
import contextlib
from pathlib import Path

import pytest

from dj_track_analyzer import tempo, traktor

NML = ('<NML><COLLECTION ENTRIES="1"><ENTRY MODIFIED_DATE="2026/1/1" MODIFIED_TIME="5" TITLE="t">'
       '<LOCATION DIR="/:m/:" FILE="a.mp3" VOLUME=""></LOCATION><INFO COLOR="{c}" GENRE="Mine"></INFO></ENTRY>'
       '</COLLECTION></NML>')


@pytest.mark.parametrize("python", [False, True])
@pytest.mark.parametrize("now, shown", [("0", "0"), ("8", "8"), ("3", "Yellow"), ("", "(empty)")])
def test_kept_colour_shown(python, now, shown):
    tracks = {"|/:m/:|a.mp3": {"COLOR": ["7", "6"], "GENRE": ["Yours", "Mine"]}}
    stats, kept = {"restored": 0, "kept_your_changes": 0}, []
    with traktor.python_only() if python else contextlib.nullcontext():
        out = tempo.unload_text(NML.format(c=now), Path("c.nml"), tracks, stats, kept, python=python)
    assert stats == {"restored": 1, "kept_your_changes": 1}
    assert kept == [f"a.mp3: color {shown} (view had Violet, normally Magenta)"]
    assert 'GENRE="Yours"' in out and f'COLOR="{now}"' in out

