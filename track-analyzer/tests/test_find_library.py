"""Stage 13-1: settings.json and finding the library in Rust (crates/library find.rs) against the Python code, and
the bugs fixed on both sides on the way (docs/notes/bugs.md)."""
from __future__ import annotations

import os
import sys

import pytest

from dj_track_analyzer import analysis, library, rekordbox, traktor

needs_rust = pytest.mark.skipif(analysis._rust("traktor_find_collection") is None, reason="module built before 13-1")


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setenv("USERPROFILE", str(tmp_path))
    monkeypatch.setattr(analysis, "SETTINGS", tmp_path / "data" / "settings.json")
    return tmp_path


def _both(f, *a):
    out = []
    for py in (False, True):
        ctx = traktor.python_only() if py else _nothing()
        with ctx:
            try:
                out.append(("ok", str(f(*a))))
            except (SystemExit, ValueError, OSError) as e:
                out.append((type(e).__name__, str(e)))
    return out


class _nothing:
    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False


@pytest.mark.parametrize("content", ['{"dj_app": ["x"], "traktor_collection": 5, "rekordbox_database": 1.5}',
                                     '{"dj_app": {}, "traktor_collection": [], "rekordbox_database": true}'])
@pytest.mark.parametrize("py", [False, True])
def test_wrong_types_in_settings_count_as_not_chosen(home, content, py):
    """A list as dj_app crashed `in APPS` (TypeError), a number as a chosen path crashed Path() (both sides)."""
    analysis.SETTINGS.parent.mkdir(parents=True)
    analysis.SETTINGS.write_text(content)
    with traktor.python_only() if py else _nothing():
        assert library.app() == "traktor"
        assert traktor.chosen_collection() is None
        assert rekordbox.chosen_database() is None


def _traktor(home, name):
    d = home / "Documents" / "Native Instruments" / name
    d.mkdir(parents=True)
    return d


@pytest.mark.skipif(sys.platform == "win32", reason="symlinks need rights on Windows")
@pytest.mark.parametrize("py", [False, True])
def test_auto_collection_takes_only_files(home, py):
    """A folder or a broken link named collection.nml in a newer Traktor folder was taken, or crashed getmtime."""
    good = _traktor(home, "Traktor 4.5.0") / "collection.nml"
    good.write_text("<NML></NML>")
    (_traktor(home, "Traktor 5.0") / "collection.nml").mkdir()
    (_traktor(home, "Traktor 6.0") / "collection.nml").symlink_to(home / "gone.nml")
    with traktor.python_only() if py else _nothing():
        assert traktor.auto_collection() == good


@needs_rust
def test_rust_answers_and_agrees(home, monkeypatch):
    for name in ("Traktor 4.5.0", "Traktor 4.5.0 copy", "Traktor 3.11.1"):
        d = _traktor(home, name)
        (d / "collection.nml").write_text("<NML></NML>")
        (d / "Recordings").mkdir()
    (home / "Documents/Native Instruments/Traktor 4.5.0/Traktor Settings.tsi").write_text(
        '<Entry Name="Browser.Dir.Recordings" Type="3" Value="Macintosh HD:Users:me:Rec &amp; Mix:">'
        '<Entry Name="Browser.Dir.Loops" Value="C:">')
    ran, orig = [], analysis._rust

    def spy(name, python=False):
        f = orig(name, python)
        if f is not None and not python:
            ran.append(name)
        return f

    monkeypatch.setattr(analysis, "_rust", spy)
    calls = [(traktor.auto_collection,), (traktor.find_collection,), (traktor.recording_dirs,),
             (traktor.newer_collection,), (traktor.check_collection, f' "{home}/Documents/Native Instruments/Traktor 3.11.1" '),
             (traktor.check_collection, "~/nowhere"), (traktor.find_collection, "~/nowhere"),
             (traktor.mac_path, "Macintosh HD:Users:me:"), (rekordbox.find_collection,), (rekordbox.check_database, ""),
             (library.app,), (library.choose_app, "rekordbox"), (library.choose_app, "x")]
    for c in calls:
        mine, ref = _both(*c)
        assert mine == ref, c
    for name in ("traktor_auto_collection", "traktor_find_collection", "traktor_recording_dirs", "traktor_mac_path",
                 "rekordbox_find_collection", "library_app"):
        assert name in ran, name


@needs_rust
def test_choose_writes_the_same_file(home):
    _traktor(home, "Traktor 4.5.0").joinpath("collection.nml").write_text("<NML></NML>")
    files = []
    for py in (False, True):
        analysis.SETTINGS.parent.mkdir(parents=True, exist_ok=True)
        analysis.SETTINGS.write_text('{"keep": "é", "dj_app": "rekordbox"}', encoding="utf-8")
        with traktor.python_only() if py else _nothing():
            got = traktor.choose_collection(str(home / "Documents/Native Instruments/Traktor 4.5.0"))
            library.choose_app("traktor")
        files.append((str(got), analysis.SETTINGS.read_bytes()))
    assert files[0] == files[1]
    assert b'"keep": "\xc3\xa9"' in files[0][1] and b"dj_app" not in files[0][1]


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="the Linux message")
def test_linux_message(home):
    assert _both(traktor.find_collection)[0] == _both(traktor.find_collection)[1]
    with pytest.raises(SystemExit, match="Linux"):
        traktor.find_collection()


def test_settings_bigint_falls_back(home):
    analysis.SETTINGS.parent.mkdir(parents=True)
    analysis.SETTINGS.write_text('{"n": 123456789012345678901234567890}')
    assert analysis.app_setting("n") == 123456789012345678901234567890
    analysis.save_app_setting("m", "x")
    assert analysis.app_setting("n") == 123456789012345678901234567890 and analysis.app_setting("m") == "x"
    assert os.path.exists(analysis.SETTINGS) and not os.path.exists(str(analysis.SETTINGS) + ".part")


@needs_rust
def test_traktor_folder_beats_its_copy_in_rust(home):
    real = _traktor(home, "Traktor 4.5.0") / "collection.nml"
    copy = _traktor(home, "Traktor 4.5.0 copy") / "collection.nml"
    copy.write_text("<NML></NML>")
    real.write_text("<NML></NML>")
    os.utime(copy, (2e9, 2e9))  # the copy saved later still loses
    assert traktor.auto_collection() == real
    assert _both(traktor.auto_collection)[0] == _both(traktor.auto_collection)[1]
