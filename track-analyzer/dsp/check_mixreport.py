"""Stage 12b-2 (docs/RUST.md): mixreport's load (web._json_in's raw decode from the first '{', the newest per
recording by mtime, sorted by name), _library_keys (read-only, collection.nfc's lookup) and report end to end, Rust
(crates/library's mixtools.rs) against python=True. On logs/ as it is (only read), and on copies in a temp folder:
teed stderr, a stray '{' before the JSON, broken and truncated JSON, non-mix files, equal and nanosecond-apart
mtimes, saves of one recording in two folders, odd "file" values, NFD and unnormalised track paths, odd names
(.JSON, ".json", "x.json.", a folder named x.json), bytes that aren't UTF-8, JSON Rust can't hold (big ints, lone
surrogates: Python must then read it), and with no library, a missing folder and a library under a path with '#'.
A spy fails the step if one of the three Rust functions never ran.
"""
from __future__ import annotations

import json
import os
import shutil
import tempfile
import unicodedata
from pathlib import Path

PLANTS = ("mixreport",)
WANT = {"mixtools_load", "mixtools_library_keys", "mixtools_report"}


def _try(f, *a):
    try:
        return repr(f(*a))
    except Exception as e:  # noqa: BLE001 (both sides must fail alike)
        return f"{type(e).__name__}: {e}"


def _saved() -> list[Path]:
    return sorted(f for f in Path("logs").glob("*") if f.suffix.lower() in (".json", ".txt") and f.is_file())


def _made_up(root: Path, mixes: list[dict]) -> dict[str, list[Path]]:
    """Folders of copies and made-up files; {case: dirs}."""
    a, b, odd = root / "a", root / "b", root / "odd"
    for d in (a, b, odd):
        d.mkdir()
    for f in _saved():  # the real files, copied (logs/ only read)
        shutil.copy2(f, a / f.name)
    m = json.loads(json.dumps(mixes[0])) if mixes else {"type": "dj_mix", "file": "/x/Rec.wav", "timeline": []}
    m.pop("_saved", None)
    text = json.dumps(m)

    def put(name, body, mtime=None, d=odd):
        p = d / name
        p.write_bytes(body if isinstance(body, bytes) else body.encode("utf-8"))
        if mtime is not None:
            os.utime(p, ns=(mtime, mtime))
        return p

    t0 = 1_763_000_000_123_456_789
    put("teed.txt", "Loading models...\nwarning: x\n" + text)
    put("stray.txt", "note {not json}\n" + text)  # first '{' isn't the JSON: None on both sides
    put("broken.json", text[: len(text) // 2])
    put("trailing.json", text + "\n}} garbage")
    put("list.json", "[" + text + "]")
    put("other.json", json.dumps({"type": "track", "file": "/x/Rec.wav"}))
    put("plain.txt", "no json here")
    put("empty.json", "")
    put("bom.json", "﻿" + text)
    put("UPPER.JSON", json.dumps({**m, "file": "/x/Upper.wav"}))
    put(".json", json.dumps({**m, "file": "/x/Hidden.wav"}))
    put("x.json.", json.dumps({**m, "file": "/x/Dot.wav"}))
    put("x.wav", text)
    (odd / "dir.json").mkdir()
    put("nofile.json", json.dumps({k: v for k, v in m.items() if k != "file"}))
    put("emptyfile.json", json.dumps({**m, "file": ""}))
    put("slash.json", json.dumps({**m, "file": "/x/Slash.wav/"}))
    put("dot.json", json.dumps({**m, "file": "/x/DotPart.wav/."}))
    put("dotdot.json", json.dumps({**m, "file": "/x/y/.."}))
    put("root.json", json.dumps({**m, "file": "/"}))
    put("nan.json", json.dumps({**m, "file": "/x/Nan.wav", "duration": float("nan"), "extra": [float("inf")]}))
    put("dup.json", '{"type": "dj_mix", "file": "/x/Dup.wav", "a": 1, "file": "/x/Dup2.wav", "a": 2}')
    put("badutf.json", b'{"type": "dj_mix", "file": "/x/Bad\xff\xfe.wav", "s": "\xed\xa0\x80 \xc3"}')
    put("ctrl.json", '{"type": "dj_mix", "file": "/x/Ctrl.wav", "s": "a\tb"}')
    put("plusu.json", '{"type": "dj_mix", "file": "/x/Plus.wav", "s": "\\u+041"}')
    put("esc.json", '{"type": "dj_mix", "file": "/x/Esc\\u00e9\\ud83d\\ude00.wav"}')
    # equal mtimes: the first in name order wins; 1 ns apart: the newer
    put("eq1.json", json.dumps({**m, "file": "/x/Eq.wav", "n": 1}), t0)
    put("eq2.json", json.dumps({**m, "file": "/y/Eq.wav", "n": 2}), t0)
    put("ns1.json", json.dumps({**m, "file": "/x/Ns.wav", "n": 1}), t0)
    put("ns2.json", json.dumps({**m, "file": "/x/Ns.wav", "n": 2}), t0 + 1)
    put("old.json", json.dumps({**m, "file": "/x/Ns.wav", "n": 0}), t0 - 10**9)
    # the same recording in a second folder, newer and older
    put("again.json", json.dumps({**m, "n": "b-newer"}), None, b)
    put("Eq.json", json.dumps({**m, "file": "/z/Eq.wav", "n": 3}), t0, b)
    # track paths decomposed and unnormalised: the library must still find them
    nfd = json.loads(text)
    for i, t in enumerate((nfd.get("tracklist") or {}).get("tracks") or []):
        if t.get("path"):
            t["path"] = unicodedata.normalize("NFD", t["path"]) if i % 2 else t["path"].replace("/", "//", 1).replace("/", "/./", 2)
    nfd["file"] = "/x/Nfd.wav"
    put("nfd.json", json.dumps(nfd))
    for sub, name, body in (("big", "big.json", '{"type": "dj_mix", "file": "/x/Big.wav", "n": 123456789012345678901234567890}'),
                            ("sur", "sur.json", '{"type": "dj_mix", "file": "/x/Sur.wav", "s": "\\ud800"}'),
                            ("nonstr", "n.json", json.dumps({**m, "file": 5}))):
        (root / sub).mkdir()
        put(name, body, d=root / sub)
    return {"logs-copy": [a], "odd": [odd], "two": [a, b], "all": [odd, b, a], "missing": [root / "nope", odd],
            "a-file": [odd / "teed.txt"], "big": [root / "big", odd], "surrogate": [root / "sur"],
            "nonstr": [root / "nonstr"], "none": []}


def _log(py: bool, cases: dict, lib_paths: list[str], root: Path) -> list[str]:
    from dj_track_analyzer import collection, mixreport as mr

    out = []
    real_db = collection.NATIVE_DB
    out.append(f"report logs {_try(mr.report, [Path('logs')], py)}")
    out.append(f"load logs {_try(mr.load, [Path('logs')], py)}")
    for name, dirs in cases.items():
        out.append(f"load {name} {_try(mr.load, dirs, py)}")
        out.append(f"report {name} {_try(mr.report, dirs, py)}")
    paths = set(lib_paths) | {unicodedata.normalize("NFD", p) for p in lib_paths} | {"/nope.mp3", "", "//x/./y/"}
    out.append(f"library_keys {_try(lambda: sorted(mr._library_keys(paths, py).items()))}")
    out.append(f"library_keys empty {_try(mr._library_keys, set(), py)}")
    hashed = root / "lib#1?x" / "collection.db"
    try:
        for label, db in (("no library", root / "absent.db"), ("hash path", hashed)):
            collection.NATIVE_DB = db
            out.append(f"report {label} {_try(mr.report, cases['two'], py)}")
            out.append(f"library_keys {label} {_try(lambda: sorted(mr._library_keys(paths, py).items()))}")
    finally:
        collection.NATIVE_DB = real_db
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, collection, mixreport as mr

    if analysis._rust("mixtools_report") is None:
        print("mixreport: the module has no mixtools_report (built before stage 12b-2); FAIL")
        return 1
    mixes = mr.load([Path("logs")], python=True)
    lib_paths = sorted({t["path"] for d in mixes for t in (d.get("tracklist") or {}).get("tracks", []) if t.get("path")})
    ran, orig = set(), analysis._rust

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or name not in WANT:
            return f

        def g(*a):
            r = f(*a)
            ran.add(name)  # counted only when Rust gave the answer
            return r
        return g

    sides = []
    with tempfile.TemporaryDirectory() as t:
        root = Path(t)
        cases = _made_up(root, mixes)
        hashed = root / "lib#1?x"
        hashed.mkdir()
        if collection.NATIVE_DB.exists():
            import sqlite3

            src = sqlite3.connect(collection.ro_uri(collection.NATIVE_DB), uri=True)  # a copy, the real one only read
            with sqlite3.connect(hashed / "collection.db") as dst:
                src.backup(dst)
            src.close()
        for py in (False, True):
            analysis._rust = orig if py else spy
            try:
                sides.append([s.replace(str(root), "<tmp>") for s in _log(py, cases, lib_paths, root)])
            finally:
                analysis._rust = orig
    mine, ref = sides
    if plant == "mixreport":
        i = next(k for k, s in enumerate(mine) if s.startswith("report two "))
        mine[i] = mine[i].replace("'_saved': '", "'_saved': 'x", 1).replace("'saved': '", "'saved': 'x", 1)
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  rust:   {a[:400]}\n  python: {b[:400]}")
    missing = sorted(WANT - ran)
    if missing:
        print(f"  spy: never ran in Rust: {missing}")
    print(f"mixreport: {len(mine) - len(diff)} of {len(mine)} identical ({len(mixes)} mixes, {len(lib_paths)} track "
          f"paths){'' if not (diff or missing) else '; FAIL'}")
    return 1 if diff or missing else 0
