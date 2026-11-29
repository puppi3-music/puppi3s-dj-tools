"""Stage 13-7: comments.py's with_hype, model_files.py and _warnings.py in Rust against the Python code, and the
bugs fixed on both sides on the way (docs/notes/bugs.md)."""
from __future__ import annotations

import contextlib
import warnings

import pytest

from dj_track_analyzer import _warnings, comments, model_files, traktor

sides = pytest.mark.parametrize("python", [False, True])


def _side(python):
    return traktor.python_only() if python else contextlib.nullcontext()


@sides
@pytest.mark.parametrize("c,h,want", [(None, 7, "Hype 07"), ("x · Hype 03", 7, "x · Hype 07"),
                                      ("x · Hype 03", None, "x"), ("x　Hype ٠٣　", True, "x · Hype 01")])
def test_with_hype(python, c, h, want):
    with _side(python):
        assert comments.with_hype(c, h) == want


@sides
def test_plan_order(tmp_path, python, monkeypatch):
    (tmp_path / "discogs-effnet-bs64-1.pb").write_bytes(b"x")
    (tmp_path / "mood_sad-discogs-effnet-1.pb").write_bytes(b"x")
    with _side(python):
        monkeypatch.setattr(model_files, "_fetch", lambda url, dest: False)
        gone = model_files.download(tmp_path, maest=False)
    assert [n for n, _ in gone] == ["genre_discogs400-discogs-effnet-1.pb", "genre_discogs400-discogs-effnet-1.json"]


@sides
def test_warning_with_lone_surrogate_is_logged(tmp_path, python, monkeypatch):
    """A warning text with a lone surrogate (a file name from os.listdir) raised UnicodeEncodeError out of
    warnings.warn: open(..., encoding="utf-8") isn't an OSError. Now escaped."""
    monkeypatch.delenv("PYTHONWARNINGS", raising=False)
    monkeypatch.setattr("sys.warnoptions", [])
    log = tmp_path / "w.log"
    old = warnings.showwarning, list(warnings.filters)
    try:
        with _side(python):
            assert _warnings.route_warnings(log)
            warnings.warn("bad name a\udcffb")
    finally:
        warnings.showwarning, warnings.filters[:] = old
    assert b"bad name a\\udcffb" in log.read_bytes()


def test_cut_short_download_is_not_kept(tmp_path, monkeypatch):
    """urllib's fallback renamed whatever arrived to the model's name: a connection cut short left a truncated model
    that every later run took as there ('ok'). Now its size must match Content-Length."""
    import io
    import shutil

    class R(io.BytesIO):
        headers = {"Content-Length": "10"}

        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

    monkeypatch.setattr(shutil, "which", lambda _: None)
    monkeypatch.setattr(model_files.urllib.request, "urlopen", lambda *a, **k: R(b"abc"))
    monkeypatch.setattr(model_files.time, "sleep", lambda s: None)
    dest = tmp_path / "m.pb"
    assert not model_files._fetch("https://x/m.pb", dest)
    assert not dest.exists()
    monkeypatch.setattr(model_files.urllib.request, "urlopen", lambda *a, **k: R(b"0123456789"))
    assert model_files._fetch("https://x/m.pb", dest) and dest.read_bytes() == b"0123456789"
