"""Stage 12a-1a (docs/RUST.md): tracklist.py's pure parts (parse_start, place, slot, window, key_relation,
camelot_step, _speed, _library, _off_key, _pick_keylock, _key_check, _key_summary, corrected's hold,
mixing_effect) and stage 12a-1b's (_runs, parse_offset, anchor, to_video, chapters, mood_energy, highlights,
describe_highlights, tracks_heard, plus fmt_time and _seconds as Rust has them), Rust against python=True, on inputs replayed from the saved mix results in logs/: each mix's
Traktor history (read only) placed at its recording start and at shifted starts and lengths, the saved tracks'
keys and BPMs, the library's rows (normal and tempo views), the cached style scores of the mixes' tracks (and
ties made on purpose), the saved timelines and highlights (tracklists cut short, squeezed, emptied; offsets NaN/negative), short-term
loudness and mood heads made from each mix's timeline (seeded noise, NaN/-inf, silent ends; float32 and float64),
plus made-up edge values (odd Camelot codes, inf/NaN/negative BPMs, odd --start and --offset texts).
"""
from __future__ import annotations

import copy
import glob
import json
import math
from datetime import date, datetime, timedelta
from pathlib import Path

import numpy as np

PLANTS = ("tracklist-key", "highlight-rank")
HISTORY_PLANTS = ("tracklist-history",)
CHECK_PLANTS = ("tracklist-check",)

STARTS = ["21:04:37", "9:5", "21:04", "2026-11-03 21:04:37", "2026-11-03T21:04", "2026-1-3 9:05:07", "2026-02-29 10:00",
          "2024-02-29 10:00", "2026-11-03t21:04:37", "2026-11-03  \t21:04:37", "24:00", "12:60", "12:59:60", "1:2:3",
          " 21:04", "21:04 ", "2026-11-3 1:2", "0000-01-01 00:00", "2026-13-01 10:00", "2026-11- 3 10:00", "",
          "21:04:37.5", "٢١:٠٤", "2026-11-03 21:04:37x", "2026-11-03 21:04", "23:59:59", "00:00"]
CODES = [f"{n}{l}" for n in range(1, 13) for l in "AB"] + ["08A", " 8A", "+8A", "8a", "13A", "0B", "A", "", None,
                                                             "١A", "1_2A", "-1A", "8A ", "8é"]
OFFSETS = ["", None, "14", "14.5", "0:14", "1:02:03", "-3", "0:-5", "1e400", "nan", "inf", "1_0", " 7 ", "٣",
           "a", "1::2", ":", "0:0:0:0:0:0:0:0:0:0:0:0:0:1", "1:2:3:4:5:6:7:8:9:10:11:12:13:14", "0x10"]
TIMES = [0, 0.5, 1.5, 2.5, -0.5, -5, 59.5, 3599.5, 3600, 86400.7, -3601, float("nan"), float("inf"), 1e19]
SECS = ["0:00", "1:02:03", "9:5", "-1:30", " 1:2", "1_0:00", "٣:٠٠", "a:00", "", "1:", "99999999999999999999:0"]
SPEEDS = [None, 0, 1.0, 1.06, 1.1236, 0.94, 0.5, 2.0, 1.2, 1.3, 1.029, 1.0297, 0.9439, float("nan"), True]


def _log(py: bool, mixes: list[dict]) -> list[str]:
    from dj_track_analyzer import analysis, tracklist as tl

    out = []
    add = out.append
    for s in STARTS:
        try:
            add(f"start {s!r} {tl.parse_start(s, date(2026, 11, 3), python=py)!r}")
        except SystemExit as e:
            add(f"start {s!r} exit {e}")
    for a in CODES:
        for b in CODES:
            for f in (tl.key_relation, tl.camelot_step):
                try:
                    add(f"{f.__name__} {a!r} {b!r} {f(a, b, python=py)!r}")
                except ValueError as e:
                    add(f"{f.__name__} {a!r} {b!r} ValueError {e}")
    bpms = [None, 0, 120.0, 126.71, 145, 60.0, 290.0, float("inf"), -120.0, float("nan"), 1e-300]
    for a in bpms:
        for b in bpms:
            add(f"speed {a!r} {b!r} {tl._speed(a, b, python=py)!r}")
    for k in [None, ("A", "minor"), ("F#", "major"), ("Db", "minor"), ()]:
        for s in SPEEDS:
            try:
                add(f"off_key {k!r} {s!r} {tl._off_key({'key': k, 'speed': s}, python=py)!r}")
            except ValueError as e:
                add(f"off_key {k!r} {s!r} ValueError {e}")
    for t in OFFSETS:
        try:
            add(f"offset {t!r} {tl.parse_offset(t, python=py)!r}")
        except SystemExit as e:
            add(f"offset {t!r} exit {e}")
    def via(rust, python):  # as tl._rs: what Rust doesn't take runs in Python
        def f(x):
            try:
                return rust(x)
            except (TypeError, ValueError, OverflowError):
                return python(x)
        return python if py else f

    rs = via(analysis._rust("mixes_fmt_time"), analysis.fmt_time), via(analysis._rust("mixes_seconds"), tl._seconds)
    for x in TIMES:
        try:
            add(f"fmt_time {x!r} {rs[0](x)!r}")
        except (ValueError, OverflowError, TypeError) as e:
            add(f"fmt_time {x!r} {type(e).__name__}")
    for x in SECS:
        try:
            add(f"seconds {x!r} {rs[1](x)!r}")
        except (ValueError, TypeError) as e:
            add(f"seconds {x!r} {type(e).__name__}")
    for a in (0.0, 5, 7.5, float("nan")):
        for b in (0.0, 3, 10.0):
            for c in (0, 0.0, 14.0, -20.0, float("nan")):
                add(f"to_video {a!r} {b!r} {c!r} {tl.to_video(a, b, c, python=py)!r}")
    for m in mixes:
        _clips(py, m, add)
    names = analysis.style_classes()
    for m in mixes:
        for shift, dur in ((0, m["duration"]), (-600, m["duration"]), (900, m["duration"] / 2), (0, 30.0), (10**6, 60.0)):
            placed = tl.place(m["plays"], m["start"] + timedelta(seconds=shift), dur, python=py)
            add(f"place {m['name']} {shift} {placed!r}")
            for p in placed:
                for lag in (*tl.LAGS, -5, 7.5):
                    add(f"window {tl.slot(p, lag, python=py)!r} {tl.window(p, lag, python=py)!r}")
        paths = [p["path"] for p in m["plays"] if p.get("path")]
        for db in m["dbs"]:
            add(f"library {db} {tl._library(paths + ['/nowhere.mp3'], db, python=py)!r}")
        tracks = m["tracks"]
        for t in tracks:
            add(f"speed {t.get('played_bpm')!r} {t.get('bpm')!r} {tl._speed(t.get('played_bpm'), t.get('bpm'), python=py)!r}")
        placed = [{"camelot": t.get("camelot"), "off_key": t.get("expected_camelot")} for t in tracks]
        heard = {}
        for k, lag in enumerate(tl.LAGS):
            for i, t in enumerate(tracks):
                if (i + k) % 4:
                    heard[i, lag] = [t.get("heard_camelot"), t.get("camelot"), t.get("expected_camelot"), None][(i * k) % 4]
        add(f"keylock {m['name']} {tl._pick_keylock(placed, heard, python=py)!r}")
        for verdict in ("on", "off"):
            saved = [dict(t) for t in tracks]
            for t in saved:
                if t.get("heard_camelot"):
                    t.update(tl._key_check(verdict, t.get("camelot"), t.get("expected_camelot"), t["heard_camelot"], python=py))
            kl = {"verdict": verdict}
            add(f"summary {verdict} {tl._key_summary(saved, kl, python=py)!r} {kl!r} {saved!r}")
        acts = [m["acts"][p] for p in paths if p in m["acts"]]
        for a, b in zip(acts, acts[1:] + acts[:1]):
            for heard_v in (b, (a + b) / 2, np.round(b, 1)):
                fixed, basis = tl.corrected(heard_v.astype(np.float32), {"native_acts": a}, python=py)
                add(f"hold {basis} {fixed.dtype} {fixed.tobytes().hex()}")
                for diff in (heard_v - a, np.round(heard_v - a, 1).astype(np.float32), np.zeros(len(a), np.float32)):
                    add(f"mixing {tl.mixing_effect(diff.astype(np.float32), python=py)!r}")
                add(f"mixing n {tl.mixing_effect((heard_v - a).astype(np.float32), 400, 0.0, python=py)!r}")
    return out


def _variants(result: dict) -> list[dict]:
    """The saved result, and copies with its tracklist cut short, squeezed into short plays, missing or nameless."""
    out = [result]
    tracks = (result.get("tracklist") or {}).get("tracks") or []
    for k in (0, 1, 2, 3):
        r = copy.deepcopy(result)
        r["tracklist"]["tracks"] = r["tracklist"]["tracks"][:k]
        out.append(r)
    r = copy.deepcopy(result)  # every other play 5 s long: folded into the next chapter
    for i, t in enumerate(r["tracklist"]["tracks"][1:], 1):
        if i % 2:
            t["start"] = r["tracklist"]["tracks"][i - 1]["start"].rsplit(":", 1)[0] + ":" + \
                f"{min(59, int(r['tracklist']['tracks'][i - 1]['start'].rsplit(':', 1)[1]) + 5):02d}"
    out.append(r)
    r = copy.deepcopy(result)
    for t in r["tracklist"]["tracks"]:
        t.pop("artist", None), t.pop("title", None)
    if tracks:
        r["tracklist"]["tracks"][0].pop("n", None)
    out.append(r)
    r = copy.deepcopy(result)
    r["tracklist"] = None
    out.append(r)
    r = copy.deepcopy(r)
    r.pop("first_sound_seconds", None)
    out.append(r)
    return out


def _clips(py: bool, m: dict, add) -> None:
    """Stage 12a-1b on one saved mix: timelines, chapters, clips and the tracks heard in them."""
    from dj_track_analyzer import tracklist as tl

    res = m["result"]
    tl_ = res.get("timeline", [])
    for field in ("dj_genre", "camelot", "dj_genre_uncorrected", "nothing"):
        add(f"runs {field} {tl._runs(tl_, field, python=py)!r}")
    for r in _variants(res):
        add(f"anchor {tl.anchor(r, python=py)!r}")
        for off in (0, 0.0, 14.0, 95.5, -30.0, 3600.0, float("nan")):
            add(f"chapters {off!r} {tl.chapters(r, off, python=py)!r}")
        for off in (None, 0, 14.0, -30.0):
            h = copy.deepcopy(r)
            tl.describe_highlights(h, off, python=py)
            add(f"describe {off!r} {h.get('highlights')!r}")
    tracks = res["tracklist"]["tracks"]
    dur = tl._seconds(res["duration"])
    for a in range(0, int(dur), 97):
        for w in (0.5, 1.5, 40.0, 300.0):
            add(f"heard {a} {w} {tl.tracks_heard(tracks, float(a), a + w, python=py)!r}")
    # mood heads and short-term loudness from the timeline: one frame per 3 s and per 0.1 s
    rng = np.random.default_rng(len(tracks) * 1009 + int(dur))
    segs = [(tl._seconds(s["start"]), tl._seconds(s["end"]), s) for s in tl_]
    frames = np.arange(0, dur, 3.0)
    heads = {}
    for k in ("party", "aggressive"):
        v = np.array([next((s["mood"].get(k, 0.5) for a, b, s in segs if a <= t < b), 0.5) for t in frames])
        heads[k] = np.clip(v + rng.normal(0, 0.05, len(v)), 0, 1)
    energies = [None]
    for dt in (np.float32, np.float64):
        moods = {k: v.astype(dt) for k, v in heads.items()}
        for d in (dur, dur + 0.7, 0.0, -5.0, 59.9):
            e = tl.mood_energy(moods, d, python=py)
            add(f"energy {dt.__name__} {d!r} {None if e is None else e.tobytes().hex()}")
        energies.append(tl.mood_energy(moods, dur, python=py))
    add(f"energy none {tl.mood_energy(None, dur, python=py)!r} {tl.mood_energy({'party': heads['party']}, dur, python=py)!r}")
    t = np.arange(0, dur, 0.1)
    lufs = np.array([next((s.get("lufs") or -12.0 for a, b, s in segs if a <= x < b), -12.0) for x in t[::10]])
    short = (np.repeat(lufs, 10)[: len(t)] + rng.normal(0, 1.5, len(t))).astype(np.float32)
    short[:150] = -80.0  # silence at the start and end
    short[-100:] = -np.inf
    short[rng.integers(0, len(short), 30)] = np.nan
    for arr in (short, np.round(short.astype(np.float64), 0)):
        for n, length, hop in ((2, 40.0, 0.1), (5, 30.5, 0.1), (0, 15, 0.1), (3, 40.0, 0.25), (2, 40.0, 0.3)):
            for e, w in ((None, 0.0), (energies[1], 0.0), (energies[1], 4.0), (energies[2], 2.5), (energies[2][:900], 3.0)):
                add(f"highlights {arr.dtype} {n} {length} {hop} {w} "
                    f"{tl.highlights(arr, dur, n, length, hop, energy=e, energy_weight=w, python=py)!r}")
    add(f"highlights tiny {tl.highlights(short[:500], 50.0, python=py)!r}")


def _mixes() -> list[dict]:
    from dj_track_analyzer import analysis, tracklist as tl

    views = [Path(p) for p in sorted(glob.glob(str(analysis.HOME / "at-*" / "collection.db")))]
    out = []
    for f in sorted(glob.glob("logs/*.json")):
        try:
            d = json.load(open(f))
        except (OSError, ValueError):
            continue
        t = d.get("tracklist") if isinstance(d, dict) else None
        if not t or not t.get("tracks") or not Path(t["history"]).exists():
            continue
        plays = tl.read_history(t["history"])
        acts = {}
        for p in plays:
            if p.get("path") and p["path"] not in acts and Path(p["path"]).exists():
                hit = analysis.cache_get(Path(p["path"]))
                if hit is not None and isinstance(hit[2], np.ndarray):
                    acts[p["path"]] = hit[2]
        out.append({"name": Path(f).stem, "plays": plays, "tracks": t["tracks"], "acts": acts,
                    "start": datetime.strptime(t["recording_start"], "%Y-%m-%d %H:%M:%S"),
                    "duration": tl._seconds(d["duration"]), "dbs": [None, *views], "result": d})
    return out


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis

    if analysis._rust("mixes_place") is None:
        print("tracklist: the module has no mixes_* (built before stage 12a); FAIL")
        return 1
    mixes = _mixes()
    if not mixes:
        print("tracklist: no saved mix with a readable history in logs/; skipped")
        return 0
    mine, ref = _log(False, mixes), _log(True, mixes)
    if plant == "tracklist-key":
        i = next(k for k, s in enumerate(mine) if s.startswith("summary") and "'key_check': 'match'" in s)
        mine[i] = mine[i].replace("'key_check': 'match'", "'key_check': 'neighbour'", 1)
    if plant == "highlight-rank":
        i = next(k for k, s in enumerate(mine) if s.startswith("highlights") and "'rank': 1" in s)
        mine[i] = mine[i].replace("'rank': 1", "'rank': 2", 1)
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  rust:   {a[:300]}\n  python: {b[:300]}")
    n_acts = sum(len(m["acts"]) for m in mixes)
    print(f"tracklist: {len(mine) - len(diff)} of {len(mine)} identical ({len(mixes)} mixes, {n_acts} tracks' style "
          f"scores){'' if not diff else '; FAIL'}")
    return 1 if diff else 0


# ---------------------------------------------------------------------------- stage 12b-1: reading the history

HISTORY_NAMES = ["Recording_2026-11-07_19h44m59s.wav", "Recording_2026-13-01_10h00m00s.wav", "Recording_2026-02-29_10h00m00s.wav",
                 "Recording_2024-02-29_23h59m59s.wav", "Recording_2026-11-07_24h00m00s.wav", "x_2026-11-07_19h44m59s_y.wav",
                 "Recording_٢٠٢٦-١١-٠٧_19h44m59s.wav", "Recording_2026-1-7_19h44m59s.wav", "mix.wav", "", "0000-01-01_00h00m00s"]
KEY_VALUES = [None, "", "0", "11", "12", "23", "24", "-1", " 5 ", "+5", "1_0", "٣", "x", "5.0"]
TAILS = ["/Users/x/Traktor/Tracks/A/B.mp3", "C:\\Users\\x\\traktor\\TRACKS\\A\\B.MP3", "/x/Traktor/Tracks/", "/x/Traktor/Tracks/a\n",
         "/x/Traktor/Tracks/a\nb", "/Traktor/Tracks/x", "Traktor/Tracks/x", "/x/Traktor\\Tracks/É/ß.flac",
         "/x/Tra\u212Ator/Track\u017F/a", "/a/Traktor/Tracks/b/Traktor/Tracks/c", "/x/Traktor/Trackss/a", ""]


def _nml(entries: str, plays: str) -> str:
    return (f'<?xml version="1.0" encoding="UTF-8" standalone="no" ?><NML VERSION="19"><COLLECTION ENTRIES="1">{entries}'
            f'</COLLECTION><PLAYLISTS><NODE TYPE="PLAYLIST" NAME="HISTORY"><PLAYLIST>{plays}</PLAYLIST></NODE></PLAYLISTS></NML>')


def _entry(vol: str, d: str, f: str, bpm: str | None = "126.000000", key: str | None = "21", artist="A", title="T") -> str:
    t = f'<TEMPO BPM="{bpm}"/>' if bpm is not None else ""
    k = f'<MUSICAL_KEY VALUE="{key}"/>' if key is not None else ""
    return f'<ENTRY ARTIST="{artist}" TITLE="{title}"><LOCATION DIR="{d}" FILE="{f}" VOLUME="{vol}"/>{t}{k}</ENTRY>'


def _p(key: str | None, date="132778759", time="71100", dur="300.5", deck="1", public="1", extra="") -> str:
    k = f' KEY="{key}"' if key is not None else ""
    a = "".join(f' {n}="{v}"' for n, v in (("STARTDATE", date), ("STARTTIME", time), ("DURATION", dur), ("DECK", deck),
                                           ("PLAYEDPUBLIC", public)) if v is not None)
    return f'<ENTRY><PRIMARYKEY TYPE="TRACK"{k}/><EXTENDEDDATA{a}{extra}/></ENTRY>'


def _made_up(tmp: Path) -> dict[str, str]:
    """Made-up history files: odd attributes (the read_history bug's cases), broken XML, non-ASCII paths, a history
    from another computer whose track this one has under its Traktor/Tracks folder."""
    here = tmp / "Music" / "Traktor" / "Tracks" / "Sub"
    here.mkdir(parents=True)
    (here / "t.mp3").write_bytes(b"x")
    (here / "é日本.mp3").write_bytes(b"x")
    d = str(here.parent.parent.parent).replace("/", "/:") + "/:"
    k = "Macintosh HD"
    local = _entry(k, d + "Traktor/:Tracks/:Sub/:", "t.mp3")
    other = _entry("Other HD", "/:Users/:bob/:Traktor/:Tracks/:SUB/:", "T.mp3", bpm="abc", key="x")
    uni = _entry(k, d + "Traktor/:Tracks/:Sub/:", "é日本.mp3", bpm="", key="24", artist="Ünï", title="日本")
    gone = _entry("Gone", "/:nowhere/:", "x.mp3", bpm=None, key=None)
    lk, ok, uk = (f"{k}{d}Traktor/:Tracks/:Sub/:t.mp3", "Other HD/:Users/:bob/:Traktor/:Tracks/:SUB/:T.mp3",
                  f"{k}{d}Traktor/:Tracks/:Sub/:é日本.mp3")
    files = {
        "plain": _nml(local + other + uni + gone, _p(lk) + _p(ok, time="71400", deck="2") + _p(uk, time="72000", public="0")
                      + _p("Gone/:nowhere/:x.mp3", time="72300") + _p("not in the collection", time="72600") + _p(None, time="72900")),
        "bad-attrs": _nml(local, "".join(_p(lk, **{"time": str(71100 + 10 * i), **kw}) for i, kw in enumerate([
            {"date": "x"}, {"date": "0"}, {"date": "-5"}, {"date": "9" * 40}, {"date": None}, {"time": "abc"}, {"time": None},
            {"time": "9" * 30}, {"time": "-90000"}, {"dur": "x"}, {"dur": "nan"}, {"dur": "inf"}, {"dur": "1e20"}, {"dur": "-30"},
            {"dur": " 12.5 "}, {"dur": None}, {"dur": "1_0"}, {"deck": "x"}, {"deck": "-1"}, {"deck": "7"}, {"deck": "9" * 40},
            {"deck": None}, {"deck": "٣"}, {"date": str(9999 << 16 | 12 << 8 | 31), "time": "86399", "dur": "1"},
            {"date": str(2026 << 16 | 2 << 8 | 29)}, {"public": None}, {}]))),
        "broken": _nml(local, _p(lk))[:-20],
        "empty-collection": _nml("", _p(lk)),
        "no-plays": _nml(local, ""),
        "duplicate-entries": _nml(local + _entry(k, d + "Traktor/:Tracks/:Sub/:", "t.mp3", bpm="140", artist="B"), _p(lk)),
    }
    out = {}
    for name, text in files.items():
        (tmp / f"{name}.nml").write_text(text, encoding="utf-8")
        out[name] = str(tmp / f"{name}.nml")
    (tmp / "empty.nml").write_bytes(b"")
    out["empty"], out["missing"], out["dir"] = str(tmp / "empty.nml"), str(tmp / "missing.nml"), str(tmp)
    coll = tmp / "collection.nml"
    coll.write_text(_nml(local + uni + _entry(k, d + "Traktor/:Tracks/:Sub/:", "missing.mp3"), ""), encoding="utf-8")
    out["collection"] = str(coll)
    return out


def _try(f, *a, **kw) -> str:
    try:
        return repr(f(*a, **kw))
    except BaseException as e:  # noqa: BLE001 (SystemExit / NoHistory included: the message is compared)
        return f"{type(e).__name__}: {e} {getattr(e, 'kind', '')}"


def _history_log(py: bool, files: dict, real: list[str], mixes: list[dict], tmp: Path, rb_db: str | None) -> list[str]:
    from dj_track_analyzer import analysis, library, traktor, tracklist as tl

    out = [f"recording_start {n!r} {_try(tl.recording_start, n, py)}" for n in HISTORY_NAMES]
    out += [f"key_name {v!r} {_try(tl._key_name, v, py)}" for v in KEY_VALUES]
    out += [f"tracks_tail {v!r} {_try(tl._tracks_tail, v, py)}" for v in TAILS]
    find_coll, docs, resolve, length, log, app = (traktor.find_collection, traktor.documents_dirs, analysis.resolve_audio,
                                                  analysis._audio_length, analysis.log, library.app)
    logged = []
    try:
        tl._TRACKS = None
        out.append(f"tracks_index real {_try(lambda: sorted(tl._tracks_index(py).items()))}")
        for f in real:
            out.append(f"read_history {Path(f).name} {_try(tl.read_history, f, py)}")
        traktor.find_collection = lambda nml=None: Path(files["collection"])
        tl._TRACKS = None
        out.append(f"tracks_index made-up {_try(lambda: sorted(tl._tracks_index(py).items()))}")
        for name, f in files.items():
            out.append(f"read_history {name} {_try(tl.read_history, f, py)}")
        traktor.find_collection = find_coll
        tl._TRACKS = None
        for m in mixes:
            for shift in (0, -3600, 600, 86400, 8 * 86400, -2 * 86400):
                for dur in (60, m["duration"], 6 * 3600.0):
                    s = m["start"] + timedelta(seconds=shift)
                    out.append(f"find_history {m['name']} {shift} {dur} {_try(tl.find_history, s, dur, py)}")
            plays = tl.read_history(m["result"]["tracklist"]["history"], py)
            for shift in (0, -1800, 1e-6, 0.5e-6, 1.5e-6):
                out.append(f"overlap {m['name']} {shift} {_try(tl._overlap, plays, m['start'] + timedelta(seconds=shift), m['duration'], py)}")
        # a made-up History folder: the bad-attribute file found, not stopping the search; odd names; a copy losing ties
        traktor.documents_dirs = lambda: [tmp / "Documents"]
        traktor.find_collection = lambda nml=None: Path(files["collection"])
        tl._TRACKS = None
        hist = tmp / "Documents" / "Native Instruments" / "Traktor 4.5.0" / "History"
        hist.mkdir(parents=True, exist_ok=True)
        good = Path(files["plain"]).read_text(encoding="utf-8")
        for name, text in [("history_2026y11m08d_00h11m26s.nml", Path(files["bad-attrs"]).read_text(encoding="utf-8")),
                           ("history_2026y11m07d_23h00m00s.nml", Path(files["broken"]).read_text(encoding="utf-8")),
                           ("history_2026y02m30d_10h00m00s.nml", good), ("history_2026y11m9d_10h00m00s.nml", good),
                           ("history_2026y11m10d_10h00m00s copy.nml", good), ("history_x.nml", good)]:
            (hist / name).write_text(text, encoding="utf-8")
        (hist / "history_2026y11m11d_10h00m00s.nml").mkdir(exist_ok=True)
        for s in (datetime(2026, 11, 7, 19, 44, 59), datetime(2026, 11, 7, 20, 0), datetime(2026, 11, 1), datetime(9999, 12, 30)):
            for dur in (60, 3884, 6 * 3600.0):
                out.append(f"find_history made-up {s} {dur} {_try(tl.find_history, s, dur, py)}")
        # prepare: named, unnamed, --start, no file, an explicit file (good, missing, broken, empty), Rekordbox
        analysis.resolve_audio = lambda p: Path(p)
        analysis._audio_length = lambda p, python=False: 3884.0
        analysis.log = lambda msg, *a, **kw: logged.append(str(msg))
        cases = [("Recording_2026-11-07_19h44m59s.wav", "auto", None), ("mix.wav", "auto", "19:44:59"),
                 ("mix.wav", "auto", "2026-11-07 19:44:59"), ("mix.wav", "auto", None), ("Recording_2026-13-01_10h00m00s.wav", "auto", None),
                 ("Recording_2026-11-01_10h00m00s.wav", "auto", None), ("mix.wav", files["plain"], "2026-11-07 19:44"),
                 ("mix.wav", files["missing"], "19:00"), ("mix.wav", files["broken"], "19:00"), ("mix.wav", files["no-plays"], "19:00"),
                 ("mix.wav", files["dir"], "19:00"), ("mix.wav", files["bad-attrs"], "19:00"), ("mix.wav", "auto", "25:00")]
        for c in cases:
            logged.clear()
            out.append(f"prepare {c[0]} {Path(c[1]).name} {c[2]} {_try(tl.prepare, *c, python=py)} {logged}")
        traktor.documents_dirs, traktor.find_collection = docs, find_coll
        tl._TRACKS = None
        for m in mixes:
            name = f"Recording_{m['start']:%Y-%m-%d_%Hh%Mm%Ss}.wav"
            logged.clear()
            out.append(f"prepare {m['name']} {_try(tl.prepare, name, 'auto', None, python=py)} {logged}")
        if rb_db:
            library.app = lambda: "rekordbox"
            from dj_track_analyzer import rekordbox

            hs = rekordbox.histories(rb_db, py)
            starts = [h["plays"][0]["start"] for h in hs if h["plays"]][:20] + [datetime(2001, 1, 1)]
            for s in starts:
                logged.clear()
                out.append(f"prepare rekordbox {s} {_try(tl.prepare, 'mix.wav', 'auto', f'{s:%Y-%m-%d %H:%M:%S}', python=py, rb_db=rb_db)} {logged}")
    finally:
        traktor.find_collection, traktor.documents_dirs = find_coll, docs
        analysis.resolve_audio, analysis._audio_length, analysis.log, library.app = resolve, length, log, app
        tl._TRACKS = None
    return out


def check_history(plant: str | None) -> int:
    """Step tracklist-history (stage 12b-1): recording_start, _key_name, _tracks_tail, _tracks_index, read_history,
    _overlap, find_history and prepare, Rust against python=True: every history file in Traktor's History folder
    (only read), find_history and _overlap at each saved mix's start and shifted ones, prepare on named, unnamed and
    --start recordings, with no file and on a copy of Rekordbox's master.db, and made-up NMLs. A spy fails the step
    if a Rust function never ran."""
    import shutil
    import tempfile

    from dj_track_analyzer import analysis, traktor

    if analysis._rust("mixes_read_history") is None:
        print("tracklist-history: the module has no mixes_read_history (built before stage 12b-1); FAIL")
        return 1
    real = sorted(traktor.traktor_glob(str(Path("History") / "history_*.nml")))
    mixes = _mixes()
    ran, orig = set(), analysis._rust

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or not name.startswith("mixes_"):
            return f

        def g(*a):
            ran.add(name)
            return f(*a)
        return g

    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        rb_db = None
        try:
            import check_rekordbox
            from dj_track_analyzer import rekordbox

            rb_db = str(check_rekordbox.copy_db(rekordbox.find_collection(), tmp / "rb"))
        except BaseException as e:  # noqa: BLE001 (no Rekordbox here)
            print(f"  tracklist-history: no Rekordbox copy ({type(e).__name__}: {e}); its prepare cases left out")
        sides = []
        for py in (False, True):
            d = tmp / "side"  # the same folder for both sides (paths and parse columns alike)
            shutil.rmtree(d, ignore_errors=True)
            d.mkdir()
            files = _made_up(d)
            analysis._rust = orig if py else spy
            try:
                lines = _history_log(py, files, real, mixes, d, rb_db)
            finally:
                analysis._rust = orig
            sides.append([s.replace(str(d), "<tmp>") for s in lines])
        shutil.rmtree(tmp, ignore_errors=True)
    mine, ref = sides
    if plant == "tracklist-history":
        i = next(k for k, s in enumerate(mine) if s.startswith("read_history bad-attrs"))
        mine[i] = mine[i].replace("'deck': 'D'", "'deck': 'C'", 1)
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        print(f"  rust:   {a[:400]}\n  python: {b[:400]}")
    want = {"mixes_recording_start", "mixes_key_name", "mixes_tracks_tail", "mixes_tracks_index", "mixes_read_history",
            "mixes_overlap", "mixes_find_history", "mixes_parse_start"}
    missing = sorted(want - ran)
    if missing:
        print(f"  spy: never ran in Rust: {missing}")
    print(f"tracklist-history: {len(mine) - len(diff)} of {len(mine)} identical ({len(real)} history files, {len(mixes)} "
          f"mixes, Rekordbox {'copy' if rb_db else 'left out'}){'' if not (diff or missing) else '; FAIL'}")
    return 1 if diff or missing else 0


# ---------------------------------------------------------------------------- stage 12b-4: check and summary

CAMELOTS = [f"{n}{l}" for n in range(1, 13) for l in "AB"]


class _Pool:
    """A stand-in AudioPool: answers measure() from `answer(job)`, logging each call and its meter texts."""

    def __init__(self, answer, log):
        self.answer, self.log = answer, log

    def measure(self, jobs, meter):
        self.log.append(f"measure {jobs!r}")
        self.log.append(f"meter {[meter(n) for n in range(len(jobs) + 1)]!r}")
        return [self.answer(j) for j in jobs]


def _variants_check(m: dict, classes: list[str]) -> list[tuple]:
    """(name, pool answer, acts, scores, moods) per case for one mix; seeded from the mix's name."""
    from dj_track_analyzer import analysis, tracklist as tl

    seed = sum(map(ord, m["name"]))
    dur = m["duration"]
    placed = tl.place(m["plays"], m["start"], dur)
    saved = m["tracks"]
    frames = max(1, int(dur / 10))

    def acts(k):
        r = np.random.default_rng(seed + k)
        a = r.random((frames, len(classes)), dtype=np.float32) ** 4
        return a

    def moods(k, dt):
        r = np.random.default_rng(seed + 100 + k)
        return {mo: r.random(max(1, int(dur / 7))).astype(dt) for mo in analysis.MOODS}

    def scores(k):
        r = np.random.default_rng(seed + 200 + k)
        return {c: float(v) for c, v in zip(classes, r.random(len(classes)) ** 3)}

    def seeded(k):
        r = np.random.default_rng(seed + 300 + k)

        def answer(job):
            if job[2]:
                return {} if r.random() < 0.1 else {"bpm": float(r.uniform(60, 230))}
            return {"cnn_camelot": None if r.random() < 0.05 else CAMELOTS[int(r.integers(24))]}
        return answer

    def which(job):  # the placed track a window belongs to
        for i, p in enumerate(placed):
            if any(tl.window(p, lag) == (job[0], job[1]) for lag in tl.LAGS):
                return i
        return None

    def replay(job):
        i = which(job)
        t = saved[i] if i is not None and i < len(saved) else {}
        if job[2]:
            b = t.get("played_bpm") or t.get("bpm")
            return {"bpm": float(b)} if b else {}
        return {"cnn_camelot": t.get("heard_camelot") or t.get("camelot")}

    def fixed_bpm(f):
        def answer(job):
            if job[2]:
                i = which(job)
                b = f(placed[i]) if i is not None else None
                return {} if b is None else {"bpm": float(b)}
            return replay(job)
        return answer

    views = [float(d.name[3:]) for d in sorted(analysis.HOME.glob("at-*")) if (d / "cache.db").exists() and d.name != "at-1.2.3"]
    v = views[0] if views else 145.0
    return [
        ("seeded", seeded(0), acts(0), scores(0), moods(0, np.float32)),
        ("replay", replay, acts(1), None, moods(1, np.float64)),
        ("no-model", seeded(2), None, scores(2), None),
        ("empty-acts", replay, np.zeros((0, len(classes)), np.float32), None, moods(3, np.float32)),
        ("no-bpms", fixed_bpm(lambda p: None), acts(4), scores(4), None),
        ("view-3-off", fixed_bpm(lambda p: v + 3), acts(5), scores(5), moods(5, np.float32)),
        ("no-view", fixed_bpm(lambda p: 100.0), acts(6), None, None),
        ("speed-genre", fixed_bpm(lambda p: p["bpm"] * (1 + tl.SPEED_GENRE) if p.get("bpm") else None), acts(7), scores(7), None),
    ]


def _check_log(py: bool, mixes: list[dict], cases: list[list[tuple]]) -> list[str]:
    from dj_track_analyzer import tracklist as tl

    out = []
    for m, cs in zip(mixes, cases):
        for name, answer, acts, scores, moods in cs:
            log = []
            result = copy.deepcopy(m["result"])
            result.pop("tracklist", None)
            try:
                tl.check(result, _Pool(answer, log), acts, copy.deepcopy(scores), m["duration"], copy.deepcopy(m["plays"]),
                         Path(m["result"]["tracklist"]["history"]), m["start"], moods, python=py)
                res = json.dumps(result, default=repr)
            except Exception as e:  # noqa: BLE001
                res = f"{type(e).__name__}: {e}"
            try:
                text = tl.summary(result, python=py)
            except Exception as e:  # noqa: BLE001
                text = f"{type(e).__name__}: {e}"
            out += [f"{m['name']} {name} result {res}", f"{m['name']} {name} summary {text}",
                    *(f"{m['name']} {name} {s}" for s in log)]
    return out


def _edge_summaries() -> list[dict]:
    """Made-up results for summary alone: the optional parts present, absent, empty and odd."""
    base = {"file": "/x/y/mix.wav", "duration": "1:00:00"}
    tr = {"n": 1, "start": "0:00", "deck": "A", "artist": "Ärtist", "title": "T" * 40, "bpm": 126, "played_bpm": 145,
          "camelot": "8A", "heard_camelot": "9A", "key_check": "neighbour", "library_genre": "Hard Trance & Acid Breaks",
          "genre": "Trance"}
    rep = {"history": "/h/history_2026y11m03d.nml", "recording_start": "2026-11-03 21:04:37", "overlap_share": 0.425,
           "keylock": {"verdict": "on", "matches_with_keylock_on": 3, "matches_with_keylock_off": 1,
                       "blend_lag_seconds": 30, "matches_per_lag": {"0": 1, "30": 3}, "summary": "3 of 4 tracks match"},
           "tracks": [tr, {**tr, "n": 12, "artist": None, "played_bpm": None, "key_check": "clash"},
                      {"n": 3, "start": "1:00:00", "deck": "B"}], "transitions": {"one step": 2}}
    tl_ = [{"start": "0:00", "end": "8:00", "dj_genre": "Trance", "bpm": 145, "camelot": "8A"},
           {"start": "8:00", "end": "16:00", "dj_genre": "Trance", "bpm": 146.5}, {"start": "16:00", "end": "20:00"}]
    hl = [{"start": "1:00", "end": "1:40", "lufs": -8.1, "rise_lu": 3.25, "rank": 1, "energy": 0.5, "track": "A - T"},
          {"start": "2:00", "end": "2:40", "lufs": -9, "rise_lu": 0.5, "energy": None, "video": "0:30-1:10"}]
    return [base, {**base, "tracklist_skipped": "no history"}, {**base, "timeline": tl_},
            {**base, "timeline": tl_, "tracklist": rep, "dj_genre": [{"genre": "Trance"}, {"genre": "Hard Trance"}],
             "dj_genre_uncorrected": [{"genre": "Psytrance"}], "discogs_styles_limited": [{"style": "Trance", "score": 0.5}] * 5,
             "discogs_styles": [{"style": "Psy-Trance", "score": 1}], "loudness": {"integrated_lufs": -8.5, "loudness_range_lu": 4},
             "mood": {"happy": 0.5, "sad": 0.5, "dark": 0.7, "party": 0.1}, "vocal_share": 0.333,
             "mixing": {"up": ["Trance +0.10"], "down": ["House -0.05"]}, "chapters": ["0:00 Intro"], "highlights": hl},
            {**base, "highlights": hl[:1], "mood": {}, "loudness": {}, "dj_genre": []},
            {**base, "file": "", "tracklist": {**rep, "keylock": {**rep["keylock"], "matches_per_lag": {}}, "transitions": {}}},
            {**base, "mood": {"a": float("nan")}}, {**base, "timeline": [{"start": "0:00", "end": "1:00", "bpm": 0}]}]


def check_check(plant: str | None) -> int:
    """Step tracklist-check (stage 12b-4): tracklist.check after place, and summary, Rust (python=False) against a
    fully Python run (every _rust None), on the saved mixes with a history: stand-in pools (seeded BPMs and keys;
    the saved tracklist's played BPMs and heard keys replayed; no BPMs; a view exactly 3 BPM off; none within 3; a
    median speed at SPEED_GENRE), seeded acts, moods (float32 and float64) and scores, no model and empty acts, on a
    copy of the real library, cache.db and tempo views (a fresh copy per side). Result dict, summary text and every
    measure call and meter text compared; summary also on made-up results. A spy fails the step if mixes_check or
    mixes_summary never gave the answer."""
    import shutil
    import tempfile

    from dj_track_analyzer import analysis, collection, tempo, tracklist as tl

    if analysis._rust("mixes_check") is None:
        print("tracklist-check: the module has no mixes_check (built before stage 12b-4); FAIL")
        return 1
    mixes = _mixes()
    if not mixes:
        print("tracklist-check: no saved mix with a readable history in logs/; skipped")
        return 0
    classes = analysis.style_classes()
    ran, orig = set(), analysis._rust
    saved = (analysis.HOME, analysis.CACHE_DB, analysis.CACHE_VERSION, tempo.HOME, collection.DB, collection.DEFAULT_CSV,
             analysis.style_models, dict(analysis.STRETCH))

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or name not in ("mixes_check", "mixes_summary"):
            return f

        def g(*a):
            r = f(*a)  # a TypeError (Python then runs) doesn't count
            ran.add(name)
            return r
        return g

    sides = []
    with tempfile.TemporaryDirectory() as t:
        for py in (False, True):
            home = Path(t) / "home"  # the same path on both sides
            shutil.rmtree(home, ignore_errors=True)
            home.mkdir()
            for f in ("cache.db", "collection.db"):
                if (saved[0] / f).exists():
                    shutil.copy2(saved[0] / f, home / f)
            for d in sorted(saved[0].glob("at-*")):
                if (d / "cache.db").exists():
                    (home / d.name).mkdir()
                    for f in ("cache.db", "collection.db"):
                        if (d / f).exists():
                            shutil.copy2(d / f, home / d.name / f)
            (home / "at-1.2.3").mkdir()  # a view folder name that isn't a number
            (home / "at-1.2.3" / "cache.db").write_bytes(b"")
            analysis.HOME, analysis.CACHE_DB, tempo.HOME = home, home / "cache.db", home
            collection.DB, collection.DEFAULT_CSV = home / "collection.db", home / "collection.csv"
            analysis.style_models = lambda: {"classes": classes}  # the classes only: no TensorFlow here
            analysis._rust = (lambda name, python=False: None) if py else spy
            try:
                cases = [_variants_check(m, classes) for m in mixes]  # fresh seeded pools per side
                lines = _check_log(py, mixes, cases)
                lines += [f"edge {i} {_try(tl.summary, r, python=py)}" for i, r in enumerate(_edge_summaries())]
            finally:
                analysis._rust = orig
                (analysis.HOME, analysis.CACHE_DB, analysis.CACHE_VERSION, tempo.HOME, collection.DB,
                 collection.DEFAULT_CSV, analysis.style_models, stretch) = saved
                analysis.STRETCH.clear()
                analysis.STRETCH.update(stretch)
            sides.append([s.replace(str(home), "<home>") for s in lines])
    mine, ref = sides
    if plant == "tracklist-check":
        i = next(k for k, s in enumerate(mine) if " summary " in s and "Key lock" in s)
        mine[i] += " "
    diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in diff[:6]:
        k = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), 0)
        print(f"  rust:   …{a[max(0, k - 150):k + 250]}\n  python: …{b[max(0, k - 150):k + 250]}")
    missing = sorted({"mixes_check", "mixes_summary"} - ran)
    if missing:
        print(f"  spy: never ran in Rust: {missing}")
    print(f"tracklist-check: {len(mine) - len(diff)} of {len(mine)} identical ({len(mixes)} mixes × 8 cases, "
          f"{len(_edge_summaries())} made-up summaries){'' if not (diff or missing) else '; FAIL'}")
    return 1 if diff or missing else 0


REAL_PLANTS = ("tracklist-real",)


class _Recorder:
    """A pool that passes measure on and keeps every call (jobs, results): the two sides' measuring compared."""

    def __init__(self, pool, calls: list, plant: bool = False):
        self.pool, self.calls, self.plant, self.workers = pool, calls, plant, pool.workers

    def measure(self, jobs, meter=None, **kw):
        got = self.pool.measure(jobs, meter, **kw)
        if kw.get("fn") is not None:  # Python's groove windows (Rust's don't come through a pool)
            return got
        if self.plant and got and "bpm" in got[0]:
            got[0]["bpm"] += 0.5
            self.plant = False
        self.calls.append((type(self.pool).__name__, [list(j) for j in jobs], got))
        return got


def check_real(plant: str | None, limit: int | None = None) -> int:
    """Step tracklist-real (stage 12b-5): a saved mix's steps after the timeline (_mix_steps: the groove, the
    headline, tracklist.check with its measuring) in Rust (MixPool on threads, groove_analyze, groove_headline,
    mixes_check) against the Python reference (AudioPool's processes, python=True everywhere), on every saved mix
    with its recording and history. Each mix is decoded once by analyze_core (on a copy of the home: its cache rows
    go there) and both sides start from that result. The result dict (groove, groove_label/why, dj_genre, the
    tracklist, the timeline segments' tracks and genres), every measure call, chapters and the summary text must be
    identical. A spy fails a mix whose measuring didn't run in MixPool or whose Rust steps fell back. Minutes per mix."""
    import shutil
    import tempfile
    import time

    from dj_track_analyzer import analysis, collection, tempo, tracklist as tl

    dsp = analysis.dsp()
    if getattr(dsp, "MixPool", None) is None or getattr(dsp, "analyze_core", None) is None:
        print("tracklist-real: the module has no MixPool or analyze_core (needs the core build); FAIL")
        return 1
    mixes = [m for m in _mixes() if Path(m["result"].get("file", "")).exists()]
    if limit:
        mixes = mixes[:limit]
    if not mixes:
        print("tracklist-real: no saved mix with a history whose recording is on disk; FAIL")
        return 1
    ran, orig = set(), analysis._rust

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or python or name not in ("groove_analyze", "groove_headline", "mixes_check"):
            return f

        def g(*a):
            r = f(*a)  # a TypeError (Python then runs) doesn't count
            ran.add(name)
            return r
        return g

    saved = (analysis.HOME, analysis.CACHE_DB, tempo.HOME, collection.DB, collection.DEFAULT_CSV, dict(analysis.STRETCH))
    bad = 0
    with tempfile.TemporaryDirectory() as t:
        home = Path(t)
        for f in ("cache.db", "collection.db"):
            if (saved[0] / f).exists():
                shutil.copy2(saved[0] / f, home / f)
        for d in sorted(saved[0].glob("at-*")):
            if (d / "cache.db").exists():
                (home / d.name).mkdir()
                for f in ("cache.db", "collection.db"):
                    if (d / f).exists():
                        shutil.copy2(d / f, home / d.name / f)
        analysis.HOME, analysis.CACHE_DB, tempo.HOME = home, home / "cache.db", home
        collection.DB, collection.DEFAULT_CSV = home / "collection.db", home / "collection.csv"
        analysis._rust = spy
        try:
            for k, m in enumerate(mixes, 1):
                p = Path(m["result"]["file"])
                t0 = time.monotonic()
                said = []
                base, timeline, st = dsp.analyze_core(
                    str(p), analysis._core_opts(None, True, None, None, None), analysis._core_models(),
                    analysis._genre_rules(), analysis._db(), analysis._CoreHooks(p, said.append))
                if st is None:
                    print(f"[{k}/{len(mixes)}] {p.name}: not read as a mix; FAIL", flush=True)
                    bad += 1
                    continue
                if timeline is not None:
                    base["timeline"] = timeline
                mono44 = np.frombuffer(st["mono44"], dtype=np.float32)
                acts = None if st["acts"] is None else np.frombuffer(st["acts"][0], dtype=np.float32).reshape(-1, st["acts"][1])
                moods = None if st["moods"] is None else {n: np.frombuffer(v, dtype=np.float32) for n, v in st["moods"].items()}
                genre_bpm = st["genre_bpm"]
                mono22 = analysis.resample_medium(mono44, 44100, analysis.GROOVE_SR)
                plays = (m["plays"], Path(m["result"]["tracklist"]["history"]), m["start"])
                print(f"[{k}/{len(mixes)}] {p.name}: {len(m['plays'])} plays, analyze_core in {time.monotonic() - t0:.0f} s",
                      flush=True)
                got, ran_before = {}, set(ran)
                ran.clear()
                for python in (False, True):
                    calls, lines = [], []
                    r = copy.deepcopy(base)
                    t0 = time.monotonic()
                    with analysis._mix_pool(mono44, mono22, python=python) as pool:
                        analysis._mix_steps(r, _Recorder(pool, calls, plant == "tracklist-real" and not python), mono22,
                                            st["scores"], genre_bpm, acts, st["duration"], plays, moods, lines.append,
                                            python=python)
                    got[python] = {"result": json.loads(json.dumps(r, default=str)),
                                   "calls": [(j, g) for _, j, g in calls], "pools": sorted({c[0] for c in calls}),
                                   "summary": tl.summary(r, python=python), "chapters": tl.chapters(r, 0, python=python),
                                   "say": [ln.replace("threads", "processes") for ln in lines],
                                   "t": time.monotonic() - t0}
                mine, ref = got[False], got[True]
                diff = [key for key in ("result", "calls", "summary", "chapters", "say") if mine[key] != ref[key]]
                missing = sorted({"groove_analyze", "groove_headline", "mixes_check"} - ran)
                pools = mine["pools"] != ["MixPool"] if mine["calls"] else False
                ran |= ran_before
                status = "FAIL" if diff or missing or pools else "ok"
                n_calls = sum(len(j) for j, _ in mine["calls"])
                print(f"  {status}: {len(mine['calls'])} measure calls ({n_calls} jobs), "
                      f"{len((mine['result'].get('tracklist') or {}).get('tracks', []))} tracks; Rust {mine['t']:.0f} s "
                      f"vs Python {ref['t']:.0f} s", flush=True)
                for key in diff:
                    a, b = json.dumps(mine[key], default=str), json.dumps(ref[key], default=str)
                    i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                    print(f"  {key} differs:\n    rust:   …{a[max(0, i - 150):i + 200]}\n    python: …{b[max(0, i - 150):i + 200]}",
                          flush=True)
                if missing:
                    print(f"  spy: never ran in Rust: {missing}", flush=True)
                if pools:
                    print(f"  spy: measured in {mine['pools']}, not MixPool", flush=True)
                bad += status == "FAIL"
                del mono44, mono22, st
        finally:
            analysis._rust = orig
            (analysis.HOME, analysis.CACHE_DB, tempo.HOME, collection.DB, collection.DEFAULT_CSV, stretch) = saved
            analysis.STRETCH.clear()
            analysis.STRETCH.update(stretch)
    print(f"tracklist-real: {len(mixes) - bad} of {len(mixes)} mixes identical{'' if not bad else f'; {bad} FAIL'}",
          flush=True)
    return 1 if bad else 0
