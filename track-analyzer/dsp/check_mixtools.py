"""Stage 12a-2a (docs/RUST.md): the pure parts of mixreport.py (_secs, keys, view, shape, arc, the report rows, text),
clips.py (parse_pick, rank_with_movement, _stamp, _label, _check_fits), clipdesc.py (confident, per_second,
video_offset, parse_at, line) and standalone.py (seconds, clock, _longest, _near, _near_bars, _plain, _credit, _date,
piece, summary_lines), Rust (crates/library's mixtools.rs) against python=True, on the saved mix results in logs/
(the newest per recording, as the Mixes tab reads them), on copies of them with fields dropped, emptied, turned into
None, NaN, ints or the wrong type, and on made-up edge values (odd --pick / --at texts, NaN/inf times, float32 and
float64 loudness, seeded level columns). A spy counts which Rust functions ran, so a silent fall back to Python fails.
"""
from __future__ import annotations

import copy
import random
from pathlib import Path

import numpy as np

PLANTS = ("mixtools-text",)
REPORT_NAMES = {"mixtools_load", "mixtools_library_keys", "mixtools_report"}  # step mixreport's (stage 12b-2)

PICKS = ["1", "2", "3", "99", "0", "7:35-8:15", "8:15-7:35", "1:2:3-1:2:4", "1:02:03-1:02:05", "٣", "²", "1:234-5",
         "a", "", "1-", "-1", "1:2-1:3-1:4", "01:00-1:00", " 1", "٣:٠٠-٤:٠٠", "1:2:3:4-5", "1_0"]
ATS = [["2=41:20"], ["3=1:02:05", "2=0:10", "3=9"], [" 2 = 41:20 "], ["2=41:20x"], ["x=1"], ["٢=١:٠٠"], ["2="], ["=1"],
       ["2=1:-5"], ["2=1e400"], ["2=..."], ["99999999999999999999=1"], ["2=1.5.5"], [" 2=1"], []]
TIMES = [0, 0.5, 1.5, 2.5, -0.5, 59.5, 3599.5, 3600, 86400.7, float("nan"), float("inf"), 1e19, True, 7, -3]
SECS = ["0:00", "1:02:03", "9:5", "-1:30", " 1:2", "1_0:00", "٣:٠٠", "a:00", "", "1:", "1e3:0", "inf", "nan:1",
        "0:0:0:0:0:0:0:0:0:0:0:0:0:1"]
TITLES = [None, "", "Desire (Deviu, MARTMAD Remix)", "A (B) C (D)", "A ((B)", "(x)", "A [B]", "A (B", "A (B)\n",
          "A (B) x", "  A  (B)  ", "A (B) ", "A (B]\n\n", "A ( ) ( )", "Ü (Ö)", "[x] (y)", "?"]


def _mixes() -> list[dict]:
    from dj_track_analyzer import mixreport

    return mixreport.load([Path("logs")])


def _variants(d: dict, rng: random.Random) -> list[dict]:
    """Copies of a saved mix with its fields broken in the ways the code has to take (or refuse like Python)."""
    out = []
    tl = d.get("tracklist") or {}
    for k in ("tracklist", "timeline", "file", "duration", "highlights", "standalone"):
        for v in (None, {}, [], 0, "x"):
            e = copy.deepcopy(d)
            e[k] = v
            out.append(e)
    for k in ("keylock", "tracks", "transitions", "key_model"):
        for v in (None, {}, [], "cnn", {"verdict": "on", "blend_lag_seconds": 30.5}, {"same key": 2.5}):
            e = copy.deepcopy(d)
            (e.setdefault("tracklist", {}) if isinstance(e.get("tracklist"), dict) else {})[k] = v
            out.append(e)
    e = copy.deepcopy(d)  # values turned odd one at a time across tracks and segments
    for t in (e.get("tracklist") or {}).get("tracks", []):
        k = rng.choice(["heard_mood", "own_mood", "view_mood", "heard_camelot", "path", "start", "n", "genre"])
        t[k] = rng.choice([None, 0, 1, 1.0, float("nan"), "", "x", {}, [], {"happy": 1}, {"happy": 0.5}])
    for s in e.get("timeline", []) or []:
        k = rng.choice(["lufs", "mood", "start", "end"])
        s[k] = rng.choice([None, -14, -14.5, float("nan"), float("-inf"), {}, "0:30", "1e400", {"happy": 0.25}])
    out.append(e)
    e = copy.deepcopy(d)  # a mix played with key lock on, every track's key heard, its moods all present
    tl = e.setdefault("tracklist", {}) if isinstance(e.get("tracklist"), dict) else {}
    tl["keylock"] = {"verdict": "on", "blend_lag_seconds": 60}
    tl["key_model"] = "cnn"
    out.append(e)
    return out


def _clips(d: dict, rng: random.Random) -> list[dict]:
    hs = [h for h in d.get("highlights") or [] if isinstance(h, dict)] if isinstance(d.get("highlights"), list) else []
    clips = []
    for i, h in enumerate(hs):
        c = {"n": i + 1, "start": rng.choice([60.0 * i, 30 * i, 1e9]), "end": 60.0 * i + 40,
             "rank": h.get("rank"), "track": h.get("track"), "movement": rng.choice([0.1, 0.5, 0.5, 2, 0.25 * i])}
        clips.append(c)
    return clips


def _line_clips(d: dict, rng: random.Random) -> list[dict]:
    out = []
    hs = [h for h in d.get("highlights") or [] if isinstance(h, dict)] if isinstance(d.get("highlights"), list) else []
    for i, h in enumerate(hs):
        c = {"n": i + 1, "file": f"clip-{i}.mp4"}
        if rng.random() < 0.2:
            c["match"] = rng.choice([{}, {"score": 0.41, "next": 0.3}, None, {"score": 1}])
        else:
            c.update({"start": h.get("start"), "end": h.get("end")})
            for k, vs in (("video", [None, h.get("video"), ""]), ("lufs", [None, -9.5, -9, -9.25]),
                          ("rise_lu", [None, 0.5, 1, 1.05, 4.25, float("nan"), float("inf")]),
                          ("energy", [None, 0.125, 1, 0.555]), ("track", [None, h.get("track"), ""]),
                          ("tracks", [h.get("tracks", []), []]), ("placed", [None, "by hand", "auto"]),
                          ("genre", [None, ["Techno"], ["Trance", "Hard Trance"], []]),
                          ("moods", [None, {"happy": 0.5, "dark": 0.125, "party": 0.995, "sad": 0.1}, {}]),
                          ("bpm", [None, 145, 126.5, 0]), ("error", [None, "no audio", ""])):
                v = rng.choice(vs)
                if v is not None:
                    c[k] = v
        out.append(c)
    return out


def _log(py: bool, mixes: list[dict]) -> list[str]:
    from dj_track_analyzer import clipdesc as cd, clips as cl, mixreport as mr, standalone as sa

    out = []

    def add(label, f, *a, **kw):
        try:
            out.append(f"{label} {f(*a, python=py, **kw)!r}")
        except BaseException as e:  # SystemExit, ValueError, ...: the same on both sides
            out.append(f"{label} {type(e).__name__} {e}")

    rng = random.Random(12)
    every = [m for d in mixes for m in [d, *_variants(d, rng)]]
    add("report", mr.summarise, mixes)
    add("report all", mr.summarise, every)
    for i, d in enumerate(every):
        add(f"report {i}", mr.summarise, [d])
    for i in range(0, len(every), 7):
        add(f"report group {i}", mr.summarise, every[i:i + 7])
    r = mr.summarise(mixes, python=True)
    add("text", mr.text, r)
    for i, d in enumerate(every):
        try:
            ri = mr.summarise([d], python=True)
        except BaseException:
            continue
        add(f"text {i}", mr.text, ri)
    for t in [*SECS, 5, 2.5, None, "1:2:3.5"]:
        add(f"secs {t!r}", mr._secs, t)

    rng = random.Random(3)
    for i, d in enumerate(every):
        clips = _clips(d, rng)
        for p in PICKS:
            add(f"pick {i} {p!r}", cl.parse_pick, p, clips)
        c2 = copy.deepcopy(clips)
        add(f"rank {i}", cl.rank_with_movement, c2)
        out.append(f"ranked {i} {c2!r}")
        for c in clips:
            add(f"label {i}", cl._label, c)
        for length in (0.0, 120.0, 1e10, float("nan")):
            add(f"fits {i} {length}", cl._check_fits, clips, length)
        for c in _line_clips(d, rng):
            for cli in (True, False):
                add(f"line {i} {cli}", cd.line, c, cli)
        add(f"video_offset {i}", cd.video_offset, d)
    for t in TIMES:
        if not isinstance(t, bool):
            add(f"stamp {t!r}", cl._stamp, t)
        add(f"clock {t!r}", sa.clock, t)
    for m in [{"at": None, "score": 1, "next": 0}, {"at": 3, "score": 0.5, "next": 0.35}, {"at": 3, "score": 0.65,
              "next": 0.5}, {"at": 0, "score": 0.9, "next": 0.1}, {"at": 1, "score": float("nan"), "next": 0}]:
        add(f"confident {m!r}", cd.confident, m)
    for items in ATS:
        add(f"at {items!r}", cd.parse_at, items)
    add("at None", cd.parse_at, None)
    g = np.random.default_rng(5)
    for dtype in (np.float32, np.float64):
        for n in (0, 9, 10, 95, 1234):
            x = (g.normal(-14, 6, n)).astype(dtype)
            if n > 20:
                x[3], x[7], x[11] = np.nan, -np.inf, np.inf
            for hop in (0.1, 0.5, 1, 0.3, 3, 0, 0.01):
                add(f"per_second {dtype.__name__} {n} {hop}", lambda *a, **k: cd.per_second(*a, **k).tolist(), x, hop)

    for t in SECS:
        add(f"seconds {t!r}", sa.seconds, t)
    for k in range(40):
        flags = [g.random() < 0.6 for _ in range(int(g.integers(0, 40)))]
        for gap in (0, 1, 2):
            add(f"longest {k} {gap}", sa._longest, flags, gap)
    for k in range(60):
        n = int(g.integers(0, 30))
        col = [None if g.random() < 0.2 else float(g.normal(-8, 8)) for _ in range(n)]
        if k % 7 == 3 and n:
            col[n // 2] = float("nan")
        if k % 5 == 1 and n:
            col[0] = -20
        for near_db in (12.0, 6.0):
            add(f"near {k} {near_db}", sa._near, col, near_db)
        rows = [(float(i), *(None if g.random() < 0.1 else float(g.normal(-6, 9)) for _ in range(k % 4)))
                for i in range(n)]
        add(f"near_bars {k}", sa._near_bars, rows, 12.0)
    titles = list(TITLES)
    for d in mixes:
        titles += [t.get("title") for t in (d.get("tracklist") or {}).get("tracks", [])]
    for t in titles:
        add(f"plain {t!r}", sa._plain, t)
    for d in every:
        tracks = (d.get("tracklist") or {}).get("tracks", []) if isinstance(d.get("tracklist"), dict) else []
        if not isinstance(tracks, list):
            continue
        add("date", sa._date, d.get("tracklist") or {})
        for t in tracks[:12]:
            if isinstance(t, dict):
                add("credit", sa._credit, t)
        for a, b in zip(tracks, tracks[1:12]):
            if isinstance(a, dict) and isinstance(b, dict):
                run = {"bars": 64, "from": "1:00", "to": "3:00"}
                add("piece", sa.piece, a, b, run, d.get("tracklist") or {})
                add("piece more", sa.piece, a, b, run, {}, name="Remix", link="x", more=[b, a])
        add("summary", sa.summary_lines, d, ["0:00 Intro", "1:00 A - B"])
        add("summary none", sa.summary_lines, d, None)
    for rs in ("2026-11-03 21:04:37", "2026-02-30 10:00:00", "0999-01-01 00:00:00", "2026-1-3 9:5:7", "x", 5, None,
               "2026-11-03  21:04:37", "2026-11-03 21:04:60"):
        add(f"date {rs!r}", sa._date, {"recording_start": rs})
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis

    if analysis._rust("mixtools_view") is None:
        print("mixtools: the module has no mixtools_* (built before stage 12a-2a); FAIL")
        return 1
    mixes = _mixes()
    if not mixes:
        print("mixtools: no saved mix in logs/; skipped")
        return 0
    ran = set()
    real = analysis._rust

    def spy(name, python=False):
        f = real(name, python)
        if f is None or not name.startswith("mixtools_"):
            return f

        def g(*a):
            r = f(*a)
            ran.add(name)
            return r
        return g

    analysis._rust = spy
    try:
        mine = _log(False, mixes)
    finally:
        analysis._rust = real
    ref = _log(True, mixes)
    if plant == "mixtools-text":
        i = next(k for k, s in enumerate(mine) if s.startswith("text ") and "tracks" in s)
        mine[i] = mine[i].replace("tracks", "track", 1)
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  rust:   {a[:400]}\n  python: {b[:400]}")
    names = {n for n in dir(analysis.dsp()) if n.startswith("mixtools_")} - REPORT_NAMES
    missing = sorted(names - ran)
    if missing:
        print(f"  Rust never ran: {', '.join(missing)}")
    print(f"mixtools: {len(mine) - len(diff)} of {len(mine)} identical ({len(mixes)} mixes; Rust ran {len(ran - REPORT_NAMES)} of "
          f"{len(names)} functions){'' if not diff and not missing else '; FAIL'}")
    return 1 if diff or missing else 0
