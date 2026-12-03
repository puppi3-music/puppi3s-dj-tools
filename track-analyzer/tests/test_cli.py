"""cli.py's parser (the Rust CLI in crates/app takes the same options: dsp/check_cli.py)."""
from __future__ import annotations

import sys

import pytest


def _help(monkeypatch, capsys, *argv):
    from dj_track_analyzer import cli

    monkeypatch.setattr(sys, "argv", ["dj-track-analyzer", *argv])
    monkeypatch.setenv("COLUMNS", "80")
    with pytest.raises(SystemExit):
        cli.main()
    return capsys.readouterr().out


def test_hidden_clips_describe_is_not_listed_as_suppress(monkeypatch, capsys):
    """argparse printed the hidden `clips-describe` subcommand under -h as "==SUPPRESS==" (docs/notes/bugs.md)."""
    out = _help(monkeypatch, capsys, "-h")
    assert "SUPPRESS" not in out
    assert "\n    clips-describe" not in out
    assert "usage: dj-track-analyzer clips describe" in _help(monkeypatch, capsys, "clips", "describe", "-h")


def test_library_note_said_once_when_rust_hands_over(monkeypatch, capsys):
    """A native run that hands off after printing the `Library:` note sets DJTA_NOTE_SAID: Python doesn't say it
    again (it was printed twice, docs/notes/bugs.md), and the variable doesn't reach the processes it starts."""
    import argparse
    import os

    from dj_track_analyzer import cli

    args = argparse.Namespace(cmd="names", native=False)
    cli.pick_library(args)
    assert "Library: normal" in capsys.readouterr().err
    monkeypatch.setenv("DJTA_NOTE_SAID", "1")
    cli.pick_library(args)
    assert capsys.readouterr().err == ""
    assert "DJTA_NOTE_SAID" not in os.environ


def test_analyze_out_makes_its_folder(monkeypatch, tmp_path, library):
    """`analyze --out` into a folder that doesn't exist yet crashed with FileNotFoundError on the .part file; the
    folder is made now, as scan's --csv does (docs/notes/bugs.md; the Rust side too: the `analyze` gate group)."""
    import json

    from dj_track_analyzer import cli

    monkeypatch.setattr(cli, "analyze_file", lambda *a, **k: {"type": "track", "bpm": 124.0})
    out = tmp_path / "new" / "dir" / "a.json"
    monkeypatch.setattr(sys, "argv", ["dj-track-analyzer", "analyze", str(library["files"][0]), "--out", str(out)])
    cli.main()
    assert json.loads(out.read_text(encoding="utf-8")) == {"type": "track", "bpm": 124.0}
    assert not list(out.parent.glob(".*.part"))


def test_bad_offset_stops_first(monkeypatch, library):
    """A bad --offset was read only after the (hour-long) analysis; it stops the run before anything is decoded now
    (docs/notes/bugs.md; the Rust side: the `mix` gate group)."""
    from dj_track_analyzer import cli

    def never(*a, **k):
        raise AssertionError("analysed before --offset was read")

    monkeypatch.setattr(cli, "analyze_file", never)
    monkeypatch.setattr(sys, "argv", ["dj-track-analyzer", "analyze", str(library["files"][0]), "--offset", "1:x"])
    with pytest.raises(SystemExit, match="--offset takes seconds"):
        cli.main()


def test_one_track_mix_keeps_going():
    """A tracklist with one track heard: standalone.find gives None, and _standalone_steps' .get on it crashed after
    the whole analysis (docs/notes/bugs.md; the Rust side: the `mix` gate group)."""
    import numpy as np

    from dj_track_analyzer import analysis

    result = {"tracklist": {"tracks": [{"n": 1, "start": "0:00", "artist": "A", "title": "T"}]}}
    analysis._standalone_steps(result, np.zeros(44100, np.float32), ([], "h.nml", None), lambda m: None,
                               True, False, True, True, None)
    assert result["standalone"] is None
