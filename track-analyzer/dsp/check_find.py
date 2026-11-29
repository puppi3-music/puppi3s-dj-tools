"""Stage 13-1 (docs/RUST.md): settings.json and finding the library in Rust (crates/store settings.rs, crates/library
find.rs) against the Python code inside traktor.python_only().

Two rounds. On this computer as it is, read only: the Documents folders, the Traktor glob, the collection found,
chosen and newer, the Recordings/Loops folders, Rekordbox's folder and master.db, the DJ app. Then in a made-up
home (HOME and settings.json swapped for a temp folder): Traktor folders of many versions and names (copies,
other-script digits, lower case, hidden, a folder and a broken link named collection.nml), Settings.tsi files with
odd entries, settings.json holding wrong types, a BOM, a huge int or broken JSON, typed paths (quotes, spaces,
"~", a folder, wrong names, no <NML>), choose_* writes (the settings.json bytes after each), and mac_path on a list
of settings values. Every answer and every error (type and text) must be the same. The plant `find` changes one
Rust answer; a spy fails the step if Rust answered nothing.
"""
from __future__ import annotations

import contextlib
import os
import tempfile
from pathlib import Path

PLANTS = ("find",)


def _call(f, *a):
    try:
        r = f(*a)
    except SystemExit as e:
        return ("SystemExit", str(e))
    except (ValueError, OSError) as e:
        return (type(e).__name__, str(e))
    if isinstance(r, list):
        return sorted(map(str, r))
    return None if r is None else str(r)


@contextlib.contextmanager
def _home(home: Path):
    from dj_track_analyzer import analysis

    old_env, old_settings = os.environ.get("HOME"), analysis.SETTINGS
    os.environ["HOME"] = str(home)
    analysis.SETTINGS = home / "data" / "settings.json"
    try:
        yield analysis.SETTINGS
    finally:
        os.environ["HOME"] = old_env if old_env is not None else ""
        analysis.SETTINGS = old_settings


def _reads():
    from dj_track_analyzer import library, rekordbox, traktor

    return [
        ("app", library.app), ("documents_dirs", traktor.documents_dirs),
        ("glob collection.nml", lambda: traktor.traktor_glob("collection.nml")),
        ("glob Recordings", lambda: traktor.traktor_glob("Recordings")),
        ("glob *.tsi", lambda: traktor.traktor_glob("*.tsi")),
        ("auto_collection", traktor.auto_collection), ("chosen_collection", traktor.chosen_collection),
        ("newer_collection", traktor.newer_collection), ("find_collection", traktor.find_collection),
        ("recording_dirs", traktor.recording_dirs),
        ("recording_dirs recordings", lambda: traktor.recording_dirs(settings=("Browser.Dir.Recordings",))),
        ("default_dirs", rekordbox.default_dirs), ("auto_database", rekordbox.auto_database),
        ("chosen_database", rekordbox.chosen_database), ("find_database", rekordbox.find_collection),
    ]


def _plant(home: Path) -> None:
    """Traktor folders, settings files, a Rekordbox folder in a made-up home."""
    ni = home / "Documents" / "Native Instruments"
    tsi = ('<Entry Name="Browser.Dir.Recordings" Type="3" Value="Macintosh HD:Users:me:Rec &amp; Mix:">\n'
           '<Entry  Name="Browser.Dir.Loops" Other=" Value="/nope" Value="/Users/Shared/Loops/">\r\n'
           '<Entry Name="Browser.Dir.Music" Value="C:\\Music\\">\n')
    for name, nml, extra in (("Traktor 4.5.0", True, tsi), ("Traktor 4.5.0 copy", True, None),
                             ("Traktor 3.11.1", True, '<Entry Name="Browser.Dir.Recordings" Value="/">'),
                             ("Traktor ٤.6", True, None), ("traktor 9.9", True, None), (".Traktor 9", True, None),
                             ("Traktor Pro 10.0.1", "dir", None), ("Traktor 11", "link", None), ("Traktor", True, "\xff\xfe")):
        d = ni / name
        (d / "Recordings").mkdir(parents=True)
        if nml == "dir":
            (d / "collection.nml").mkdir()
        elif nml == "link":
            (d / "collection.nml").symlink_to(d / "gone.nml")
        else:
            (d / "collection.nml").write_text('<?xml version="1.0"?><NML VERSION="20"></NML>')
        if extra is not None:
            (d / "Traktor Settings.tsi").write_bytes(extra.encode("utf-8", "surrogateescape") if isinstance(extra, str)
                                                     else extra)
    (ni / "Traktor 4.5.0" / ".hidden.tsi").write_text(tsi)
    (ni / "Traktor 4.5.0" / "Other.TSI").write_text(tsi)
    rb = home / "Library" / "Pioneer" / "rekordbox"
    rb.mkdir(parents=True)
    (rb / "master.db").write_bytes(b"SQLite format 3\0")
    (home / "elsewhere").mkdir()
    (home / "elsewhere" / "collection.nml").write_text("<NML>")
    (home / "elsewhere" / "notnml.nml").write_text("<NML>")
    (home / "elsewhere" / "plain.nml").write_text("hello")
    (home / "elsewhere" / "collection.NML").write_text("no tag")
    (home / "data").mkdir()


SETTINGS_FILES = [None, b"{}", b"[1]", b"{broken", "\ufeff{}".encode(), b'{"traktor_collection": 5, "dj_app": ["x"]}',
                  b'{"traktor_collection": "", "dj_app": "rekordbox", "rekordbox_database": "~/Library/Pioneer/rekordbox/master.db"}',
                  b'{"traktor_collection": "~/Documents/Native Instruments/Traktor 3.11.1/collection.nml"}',
                  b'{"traktor_collection": "/nowhere/collection.nml", "rekordbox_database": "/nowhere/master.db"}',
                  b'{"traktor_collection": "~/elsewhere//collection.nml/", "big": 123456789012345678901234567890}',
                  b'{"dj_app": "Traktor", "other": {"x": [1, 2.5, null, true]}}', b"\xff"]

TYPED = ["", "   ", '"~/elsewhere/collection.nml"', "'~/elsewhere'", "  ~/elsewhere/collection.nml\u3000", "~/elsewhere/notnml.nml",
         "~/elsewhere/plain.nml", "~/elsewhere/collection.NML", "~/nowhere", "~/Documents/Native Instruments/Traktor 4.5.0",
         "~/Library/Pioneer/rekordbox", "~/Library/Pioneer/rekordbox/master.db", "~/elsewhere/../elsewhere/collection.nml"]

MAC_PATHS = ["", "  ", "/", "//x//", "/Users/me/Rec/", "Macintosh HD:Users:me:Music:", "Macintosh HD:", "x", "Nowhere:a::b:",
             "C:\\Users\\me\\Music\\Traktor\\Samples\\", "c:/a/../b", "\\\\srv\\share\\x\\..\\y", "C:", "C:x",
             "Macintosh HD:Users:me:R&amp;B:", "&#58;a:b", "Data:Music\u00a0:", "/Volumes/x/"]


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, library, rekordbox, traktor

    if analysis._rust("traktor_find_collection") is None:
        print("find-library: the module has no traktor_find_collection (built before stage 13-1); FAIL")
        return 1
    orig, ran = analysis._rust, []

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python:
            return f

        def g(*a):
            ran.append(name)
            r = f(*a)
            if plant == "find" and name == "traktor_recording_dirs" and r:
                r = r[1:]
            return r
        return g

    bad = total = 0

    def same(what, f, *a):
        nonlocal bad, total
        total += 1
        analysis._rust = spy
        try:
            mine = _call(f, *a)
        finally:
            analysis._rust = orig
        with traktor.python_only():
            ref = _call(f, *a)
        if mine != ref:
            bad += 1
            if bad <= 10:
                print(f"  {what}: Rust {mine!r}\n  {' ' * len(what)}  Python {ref!r}")
        return mine

    for what, f in _reads():  # this computer as it is (nothing is written)
        same(f"real {what}", f)
    with tempfile.TemporaryDirectory() as t:
        home = Path(t).resolve()
        _plant(home)
        with _home(home) as sfile:
            for i, content in enumerate(SETTINGS_FILES):
                if content is None:
                    sfile.unlink(missing_ok=True)
                else:
                    sfile.write_bytes(content)
                for what, f in _reads():
                    same(f"settings {i} {what}", f)
                for key in ("dj_app", "traktor_collection", "big", "other", "missing"):
                    same(f"settings {i} app_setting {key}", analysis.app_setting, key, "dflt")
                same(f"settings {i} recording_dirs nml", traktor.recording_dirs,
                     str(home / "Documents/Native Instruments/Traktor 3.11.1/collection.nml"))
            for p in TYPED:
                same(f"check_collection {p!r}", traktor.check_collection, p)
                same(f"check_database {p!r}", rekordbox.check_database, p)
                same(f"find_collection {p!r}", traktor.find_collection, p)
                same(f"find_database {p!r}", rekordbox.find_collection, p)
            for v in MAC_PATHS:
                same(f"mac_path {v!r}", traktor.mac_path, v)
            # the writes: each side from the same start, then the files compared byte for byte
            for start in (b'{"keep": "\xc3\xa9", "dj_app": "rekordbox"}', b"[]", None):
                for step, f, a in (("choose_app rekordbox", library.choose_app, ("rekordbox",)),
                                   ("choose_app traktor", library.choose_app, ("traktor",)),
                                   ("choose_app bad", library.choose_app, ("Serato's",)),
                                   ("choose_collection", traktor.choose_collection, ("~/elsewhere",)),
                                   ("choose_collection bad", traktor.choose_collection, ("~/elsewhere/plain.nml",)),
                                   ("choose_collection none", traktor.choose_collection, (None,)),
                                   ("choose_database", rekordbox.choose_database, ("~/Library/Pioneer/rekordbox",)),
                                   ("choose_database none", rekordbox.choose_database, ("",)),
                                   ("save_app_setting", analysis.save_app_setting, ("x", "y\n\u00e9"))):
                    files = []
                    for py in (False, True):
                        if start is None:
                            sfile.unlink(missing_ok=True)
                        else:
                            sfile.write_bytes(start)
                        ctx = traktor.python_only() if py else contextlib.nullcontext()
                        if not py:
                            analysis._rust = spy
                        try:
                            with ctx:
                                out = _call(f, *a)
                        finally:
                            analysis._rust = orig
                        files.append((out, sfile.read_bytes() if sfile.exists() else None))
                    total += 1
                    if files[0] != files[1]:
                        bad += 1
                        print(f"  write {step} from {start!r}: Rust {files[0]!r}\n    Python {files[1]!r}")
    if not ran:
        print("find-library: Rust answered none of the calls; FAIL")
        return 1
    print(f"find-library: {total - bad} of {total} identical ({len(ran)} Rust calls)" + ("" if not bad else "; FAIL"))
    return 1 if bad else 0
