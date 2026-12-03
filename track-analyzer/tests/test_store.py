"""cache.db through the Rust store (crates/store, docs/RUST.md stage 4a) against analysis.py's own sqlite3 code
(python=True): the same keys, tables and migration, the same rows byte for byte after puts, the same reads, key
recovery and pruning, and json.dumps' exact text. Each side gets its own cache file. Skipped when the installed
track_analyzer_dsp is older than stage 4. The real cache.db is checked by dsp/check.py --steps cache."""

import json
import os
import sqlite3
import unicodedata

import numpy as np
import pytest

from dj_track_analyzer import analysis as a

pytestmark = pytest.mark.skipif(not hasattr(a.dsp(), "cache_key"), reason="track_analyzer_dsp is older than stage 4")


@pytest.fixture
def use_db(monkeypatch, tmp_path):
    """use_db(name): point analysis at tmp_path/<name>.db, with fresh connections."""
    def switch(name: str):
        monkeypatch.setattr(a, "CACHE_DB", tmp_path / f"{name}.db")
        a._db_ready.clear()
        a._db_local.__dict__.pop("cons", None)
        return tmp_path / f"{name}.db"
    yield switch
    a._db_local.__dict__.pop("cons", None)
    a._db_ready.clear()


def _dump(path) -> list:
    con = sqlite3.connect(path)
    out = [con.execute("PRAGMA user_version").fetchone(),
           con.execute("SELECT type, name, sql FROM sqlite_master ORDER BY name").fetchall()]
    for table in ("emb", "deep"):
        out.append(con.execute(f"SELECT rowid, * FROM {table} ORDER BY rowid").fetchall())
    con.close()
    return out


def _files(tmp_path, n=6):
    rng = np.random.default_rng(7)
    files = []
    for i in range(n):
        f = tmp_path / ("music" if i % 2 else "más música") / f"t{i}-ü.flac"
        f.parent.mkdir(exist_ok=True)
        f.write_bytes(rng.bytes(1000 + i))
        os.utime(f, ns=(1_700_000_000_999_999_999 + i * 10**9, 1_700_000_000_999_999_999 - i * 7 * 10**8))
        files.append(f)
    return files


def _fill(files, python: bool):
    rng = np.random.default_rng(8)
    for i, f in enumerate(files):
        a.cache_put(f, 180.0 + i / 3, rng.random(1280).astype(np.float32), rng.random(400).astype(np.float32),
                    python=python)
        moods = {"aggressive": round(float(rng.random()), 3), "happy": 1e-05, "sad": 0.0001, "x": float(i)}
        instruments = {"piano": 0.062, "voice": 0.5} if i % 3 else {}
        extra = {"drop_lift_db": None, "intro_sec": 12.3, "approachability": 2.5e-7} if i % 2 else None
        maest = None if i == 4 else rng.random(768).astype(np.float32)
        a.deep_put(f, maest, moods, instruments, extra, None if i == 4 else rng.random(519).astype(np.float32),
                   python=python)
    a.deep_put(files[0], None, {"aggressive": 0.5}, None, None, None, python=python)  # keeps MAEST from before
    a._db().commit()


def test_keys(tmp_path, use_db):
    for f in _files(tmp_path):
        assert a._cache_key(f) == a._cache_key(f, python=True)
    with pytest.raises(FileNotFoundError):
        a._cache_key(tmp_path / "gone.mp3")


def test_puts_and_reads(tmp_path, use_db):
    files = _files(tmp_path)
    dumps = []
    for python in (True, False):
        use_db("py" if python else "rs")
        _fill(files, python)
        dumps.append(_dump(a.CACHE_DB))
        reads = []
        for f in [*files, tmp_path / "gone.mp3"]:
            for fn in (a.cache_get, a.deep_get, a.maest_cached):
                reads.append(repr(fn(f, python=python)))
        dumps.append(reads)
    assert dumps[0] == dumps[2]
    assert dumps[1] == dumps[3]


def test_migration_from_an_old_file(tmp_path, use_db):
    files = _files(tmp_path)
    dumps = []
    for python in (True, False):
        db = use_db("py" if python else "rs")
        con = sqlite3.connect(db)  # a cache.db from before `ver`, instruments, extra and maest_styles
        con.execute("CREATE TABLE emb (k TEXT PRIMARY KEY, path TEXT, duration REAL, embedding BLOB, styles BLOB)")
        con.execute("CREATE TABLE deep (k TEXT PRIMARY KEY, path TEXT, maest BLOB, moods TEXT)")
        for i, f in enumerate(files):
            k = a._cache_key(f, python=True) if i % 2 else "stale" + str(i)
            con.execute("INSERT INTO emb VALUES (?,?,?,?,?)", (k, str(f), 1.0, b"\0" * 4, b"\0" * 4))
            con.execute("INSERT INTO deep VALUES (?,?,?,?)", (k, str(f), None, "{}"))
        con.commit()
        con.close()
        a._db(python=python)
        dumps.append(_dump(db))
    assert dumps[0] == dumps[1]
    assert dumps[1][0] == (1,)


def test_recover_and_prune(tmp_path, use_db, monkeypatch):
    files = _files(tmp_path)
    monkeypatch.setattr(a, "_audio_length", lambda p: 180.0 + int(p.name[1]) / 3 + 0.1)
    dumps = []
    for python in (True, False):
        use_db("py" if python else "rs")
        _fill(files, python)
        con = a._db()
        con.execute("INSERT INTO emb VALUES ('old-ver', ?, 1, x'00', x'00', 'other')", (str(files[1]),))
        con.execute("INSERT INTO emb VALUES ('gone', ?, 1, x'00', x'00', ?)", (str(tmp_path / "gone.mp3"), a.CACHE_VERSION))
        con.execute("INSERT INTO emb VALUES ('unplugged', '/Volumes/Off/x.mp3', 1, x'00', x'00', ?)", (a.CACHE_VERSION,))
        con.execute("INSERT INTO emb VALUES ('older', ?, 1, x'00', x'00', ?)", (str(files[2]), a.CACHE_VERSION))
        nfd = unicodedata.normalize("NFD", str(files[0]))
        con.execute("INSERT INTO deep (k, path, moods, ver) VALUES ('nfd', ?, '{}', ?)", (nfd, a.CACHE_VERSION))
        con.execute("INSERT INTO deep (k, path, moods, ver) VALUES ('conflict', ?, '{}', ?)",
                    (str(tmp_path / "x.sync-conflict-1.mp3"), a.CACHE_VERSION))
        con.commit()
        for f in files[3:5]:  # a tag edit: new size and date, same audio
            f.write_bytes(f.read_bytes() + b"tag")
            # the date fixed: the key has int(st_mtime), and the two sides' edits can fall in different seconds
            os.utime(f, ns=(1_700_000_100 * 10**9, 1_700_000_100 * 10**9))
        got = [a.cache_get(f, python=python) is not None for f in files]
        for f in files[3:5]:
            f.write_bytes(f.read_bytes()[:-3])
        os.utime(files[3], ns=(1_700_000_000_999_999_999 + 3 * 10**9, 1_700_000_000_999_999_999 - 21 * 10**8))
        n = a.prune_cache(lambda p: not p.startswith("/Volumes/"), lambda p: "sync-conflict" in p, python=python)
        a._db().commit()
        dumps.append((got, n, _dump(a.CACHE_DB)))
    assert dumps[0] == dumps[1]
    assert dumps[0][1] > 0


def test_python_json():
    rng = np.random.default_rng(9)
    m = a.dsp()
    for k in range(3000):
        v = {f"k{i}": round(float(rng.standard_normal() * 10.0 ** int(rng.integers(-9, 18))), int(rng.integers(0, 12)))
             for i in range(int(rng.integers(0, 6)))}
        v["n"] = None
        v["list"] = [1, -2, True, "é\n\"\\\x01\U0001F600", 1e16, 1e-5, 0.0001, -0.0, float("nan"), float("inf")]
        v["sub"] = {"a": [], "b": {}}
        text = json.dumps(v)
        assert m.py_json_dumps(v) == text, v
        back = m.py_json_loads(text)
        assert json.dumps(back) == text
