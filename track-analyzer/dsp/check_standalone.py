"""Stage 12a-2b-1 (docs/RUST.md): standalone.py's bands, _stretch, Mix (logz, locate, line_up, _frames, gains) and
scipy's nnls in Rust (crates/library's standalone.rs) against python=True / scipy, on made-up audio: three synthetic
originals (beats, noise hats, chords changing every 8 bars, one seed each) and a mix that plays them at a slightly
different speed and blends them, plus edge lengths and random NNLS problems. Seconds, not the real mixes.

Rust's FFT and BLAS-free sums round differently from pocketfft/OpenBLAS, so arrays are held to float rounding
(relative 1e-5 on float32 values, 1e-6 on the match scores, which go through a float32 norm, and 1e-9 on the
NNLS gains) and the decisions to equality: every lineup point's offset,
the chosen speed and offset, agree, span, ok, and the stretched frames byte for byte. The Rust Mix's M and W are
given to the Python twin, so each step is checked on the same input. A spy fails the gate if a step fell back.
"""
from __future__ import annotations

import time

import numpy as np

PLANTS = ("standalone-math", "standalone-find")
SR = 44100


def _track(seed: int, bpm: float, secs: float) -> np.ndarray:
    rng = np.random.default_rng(seed)
    n = int(secs * SR)
    t = np.arange(n) / SR
    beat = 60 / bpm
    x = np.zeros(n, np.float64)
    ph = (t % beat) / beat
    x += np.sin(2 * np.pi * 55 * t * (1 + 2 * np.exp(-ph * 20))) * np.exp(-ph * 8)  # kick
    hat = rng.standard_normal(n) * np.exp(-(((t + beat / 2) % beat) / beat) * 40) * 0.2
    x += np.diff(hat, prepend=0)  # bright noise off-beats
    bar = 4 * beat
    for k in range(int(secs / (8 * bar)) + 1):  # a chord per 8 bars, the structure lineup finds
        a, b = int(k * 8 * bar * SR), min(n, int((k + 1) * 8 * bar * SR))
        for f in rng.choice([220, 247, 262, 294, 330, 349, 392, 440, 494, 523, 587, 659], 3, replace=False) * (1 + seed / 50):
            x[a:b] += 0.15 * np.sin(2 * np.pi * f * t[a:b])
    return (x / np.abs(x).max() * 0.8).astype(np.float32)


def _play(o: np.ndarray, speed: float, start: float, secs: float) -> np.ndarray:
    """Mix seconds 0..secs playing original seconds start + speed * t."""
    t = start + speed * np.arange(int(secs * SR)) / SR
    return np.interp(t * SR, np.arange(len(o)), o, left=0, right=0).astype(np.float32)


def _rel(a, b) -> float:
    a, b = np.asarray(a, np.float64), np.asarray(b, np.float64)
    if a.shape != b.shape:
        return float("inf")
    if not a.size:
        return 0.0
    scale = max(float(np.abs(b).max()), 1e-30)
    return float(np.max(np.abs(a - b) / np.maximum(np.abs(b), 1e-6 * scale)))


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, standalone as st

    if analysis._rust("standalone_Mix") is None:
        print("standalone: the module has no standalone_* (built before stage 12a-2b-1); FAIL")
        return 1
    bad, notes = [], []
    ran: set[str] = set()
    real_call = st.Mix._call

    def call(self, name, *a):
        r = real_call(self, name, *a)
        if r is not st._NO:
            ran.add(name)
        return r

    st.Mix._call = call

    def want(name, ok, what):
        if not ok:
            bad.append(f"{name}: {what}")

    try:
        # bands: edge lengths, float64 input, and the mix itself
        rng = np.random.default_rng(7)
        for n in (0, 100, 4095, 4096, 4097, 4096 + 2048 * 3 + 5, 4096 + 2048 * 2001):
            x = rng.standard_normal(n).astype(np.float32)
            r, p = st.bands(x), st.bands(x, python=True)
            want(f"bands n={n}", r.shape == p.shape and _rel(r, p) <= 1e-5, f"rel {_rel(r, p):.2e}")
        x64 = rng.standard_normal(30000)
        want("bands float64 in", _rel(st.bands(x64), st.bands(x64, python=True)) <= 1e-5, "differs")

        A, B, C = _track(1, 126, 150), _track(2, 128, 150), _track(3, 125, 150)
        own = {"A": (A, 126.0, 127.0, 1.006, 5.0), "B": (B, 128.0, 127.0, 0.995, 2.0), "C": (C, 125.0, 127.0, 1.01, 0.0)}
        secs = 300
        mix = np.zeros(secs * SR, np.float32)
        fade = np.clip((np.arange(secs * SR) / SR - 100) / 30, 0, 1).astype(np.float32)
        fade2 = np.clip((np.arange(secs * SR) / SR - 200) / 20, 0, 1).astype(np.float32)
        mix += _play(A, own["A"][3], own["A"][4], secs) * (1 - fade)
        mix += _play(B, own["B"][3], own["B"][4] - 100 * own["B"][3], secs) * fade * (1 - fade2)
        mix += _play(C, own["C"][3], own["C"][4] - 200 * own["C"][3], secs) * fade2
        mix += rng.standard_normal(len(mix)).astype(np.float32) * 0.01

        t0 = time.monotonic()
        rm = st.Mix(mix)
        t_rm = time.monotonic() - t0
        t0 = time.monotonic()
        pm = st.Mix(mix, python=True)
        t_pm = time.monotonic() - t0
        want("Mix", rm._rs is not None, "Rust Mix not built")
        want("Mix.keep", np.array_equal(rm.keep, pm.keep), "keep differs")
        want("Mix.M", _rel(rm.M, pm.M) <= 1e-5, f"rel {_rel(rm.M, pm.M):.2e}")
        want("Mix.W", np.array_equal(rm.W, 1 / rm.M.mean(0)), "differs from 1 / M.mean(0) on the same M")
        twin = st.Mix.__new__(st.Mix)  # Python's code on Rust's M and W
        twin.python, twin._rs, twin.keep, twin.M, twin.W = True, None, rm.keep, rm.M, rm.W

        want("logz", _rel(rm.logz(rm.M[:3000]), twin.logz(rm.M[:3000])) <= 1e-5, "differs")
        want("logz float64 in (Python)", rm.logz(rm.M[:10].astype(np.float64)).dtype == np.float64, "not Python's")

        tl, tp, n_pts = 0.0, 0.0, 0
        for name, (o, ob, pb, _, _) in own.items():
            O = st.bands(o)[:, rm.keep]
            win = {"A": (10.0, 95.0), "B": (135.0, 195.0), "C": (225.0, 290.0)}[name]
            for s in (pb / ob, pb / ob * 1.01, 0.97):
                want(f"stretch {name} {s:.4f}", np.array_equal(st._stretch(O, s), st._stretch(O, s, True)), "differs")
            t0 = time.monotonic()
            r = rm.line_up(O, ob, pb, win)
            tl += time.monotonic() - t0
            t0 = time.monotonic()
            p = twin.line_up(O, ob, pb, win)
            tp += time.monotonic() - t0
            for k in ("speed", "offset", "agree", "span", "need_span", "ok"):
                want(f"line_up {name} {k}", r[k] == p[k], f"rust {r[k]!r} python {p[k]!r}")
            want(f"line_up {name} score", r["score"][0] == p["score"][0] and abs(r["score"][1] - p["score"][1]) <= 1e-6 * abs(p["score"][1]),
                 f"rust {r['score']} python {p['score']}")
            want(f"line_up {name} S", np.array_equal(r["S"], p["S"]), "differs")
            notes.append(f"{name}: speed {r['speed']:.4f} offset {r['offset']:.2f} agree {r['agree']:.0%} ok {r['ok']}")
            pts = [max(0.0, x) for x in np.arange(win[0] - 30, win[1] + 30, 1.7)] + [1e6, 299.9]
            lr, lp = rm.locate(r["S"], pts), twin.locate(p["S"], pts)
            n_pts += len(pts)
            if plant == "standalone-math":
                lr[3] = (lr[3][0] + 1 / st.FPS, lr[3][1])
            for i, (a, b) in enumerate(zip(lr, lp)):
                want(f"locate {name} point {pts[i]:.1f}", a[0] == b[0] and abs(a[1] - b[1]) <= 1e-6 * max(abs(b[1]), 1e-3), f"rust {a} python {b}")
            want(f"locate {name} short S", rm.locate(r["S"][:100], [5.0]) == [(0.0, 0.0)] == twin.locate(p["S"][:100], [5.0]), "differs")
            for x0, x1, off in ((win[0], win[0] + 20, r["offset"]), (0.0, 1.0, -500.0), (290.0, 310.0, r["offset"]),
                                (win[0], win[0] + 1.9, 0.5 / st.FPS), (5.0, 3.0, 0.0)):
                fr, fp = rm._frames(r["S"], off, x0, x1), twin._frames(p["S"], off, x0, x1)
                want(f"_frames {name} {x0}-{x1}", np.array_equal(fr, fp), "differs")
                if x1 - x0 >= 1:
                    gr = rm.gains(x0, x1, [(r["S"], off)])
                    gp = twin.gains(x0, x1, [(p["S"], off)])
                    want(f"gains {name} {x0}-{x1}", _rel(gr, gp) <= 1e-9 or np.abs(gr - gp).max() <= 1e-12, f"rust {gr} python {gp}")
        parts = [(st.bands(o)[:, rm.keep], 0.0) for o, *_ in own.values()]
        lu = [rm.line_up(P, ob, pb, w) for (P, _), (_, ob, pb, _, _), w in
              zip(parts, own.values(), ((10.0, 95.0), (135.0, 195.0), (225.0, 290.0)))]
        for x0 in np.arange(80, 240, 1.89):  # two or three originals at once, as find's fits
            ps = [(u["S"], u["offset"]) for u in lu]
            gr, gp = rm.gains(x0, x0 + 1.89, ps), twin.gains(x0, x0 + 1.89, ps)
            want(f"gains 3 tracks {x0:.1f}", np.abs(gr - gp).max() <= 1e-9 * max(1.0, np.abs(gp).max()), f"rust {gr} python {gp}")
        for who in (rm, twin):  # an empty window: Python's error either way
            try:
                who.gains(10.0, 10.0, [(lu[0]["S"], 0.0)])
                bad.append("gains on an empty window didn't raise")
            except ValueError:
                pass

        # nnls on random problems, rank-deficient ones and the edge cases
        from scipy.optimize import nnls

        f = analysis._rust("standalone_nnls")
        worst, n_nnls = 0.0, 0
        for i in range(600):
            m, n = int(rng.integers(1, 90)), int(rng.integers(1, 14))
            Am = rng.standard_normal((m, n)) if i % 3 else np.abs(rng.standard_normal((m, n)))
            if i % 7 == 0 and n > 1:
                Am[:, 1] = Am[:, 0]
            if i % 11 == 0:
                Am[:, -1] = 0
            b = rng.standard_normal(m) * (10 ** rng.uniform(-3, 3))
            if i % 13 == 0:
                b = -np.abs(b)
            try:
                xp, rp = nnls(Am, b)
            except RuntimeError:
                xp = None
            try:
                xr, rr = f(np.ascontiguousarray(Am), b)
            except ValueError:
                xr = None
            n_nnls += 1
            if xp is None or xr is None:
                want(f"nnls {i}", xp is None and xr is None, "one raised, the other didn't")
                continue
            d = float(np.abs(np.array(xr) - xp).max() / max(1.0, np.abs(xp).max()))
            worst = max(worst, d)
            want(f"nnls {i} ({m}x{n})", d <= 1e-9 and abs(rr - rp) <= 1e-9 * max(1.0, rp), f"x off {d:.1e}, rnorm {rr} vs {rp}")
        want("nnls 0x0", list(st._nnls(np.zeros((3, 0)), np.zeros(3))) == list(nnls(np.zeros((3, 0)), np.zeros(3))[0]), "differs")
        n_find = _check_find(st, own, mix, plant, want, notes)
    finally:
        st.Mix._call = real_call
    missing = sorted({"logz", "locate", "line_up", "frames", "gains"} - ran)
    if missing:
        bad.append(f"Rust never ran: {', '.join(missing)}")
    import collections
    for k, v in collections.Counter(b.split(" point")[0].split(":")[0] for b in bad).items():
        print(f"  {v} x {k}")
    for b in bad[:3]:
        print(f"  {b}")
    for nline in notes:
        print(f"  {nline}")
    print(f"standalone: find on {n_find} runs; bands, Mix, {n_pts} lineup points, 3 line-ups and {n_nnls} NNLS problems "
          f"(worst x {worst:.1e}); Mix {t_rm:.1f} s vs {t_pm:.1f} s, line_up {tl:.1f} s vs {tp:.1f} s"
          f"{'' if not bad else f'; {len(bad)} FAIL'}")
    return 1 if bad else 0


def _diff(a, b, path, out, tol):
    """Where Rust's find output differs from Python's: floats within tol (levels are rounded to 0.1 dB, so a value
    on a rounding edge may land a step apart), everything else equal; tuples read as lists."""
    if isinstance(a, tuple):
        a = list(a)
    if isinstance(b, tuple):
        b = list(b)
    if isinstance(a, dict) and isinstance(b, dict):
        if list(a) != list(b):
            out.append(f"{path}: keys {list(a)} vs {list(b)}")
            return
        for k in a:
            _diff(a[k], b[k], f"{path}.{k}", out, tol)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append(f"{path}: {len(a)} vs {len(b)} items")
            return
        for i, (x, y) in enumerate(zip(a, b)):
            _diff(x, y, f"{path}[{i}]", out, tol)
    elif isinstance(a, float) and isinstance(b, float):
        if not (a == b or abs(a - b) <= tol):
            out.append(f"{path}: {a!r} vs {b!r}")
    elif type(a) is not type(b) or a != b:
        out.append(f"{path}: {a!r} vs {b!r}")


def _check_find(st, own, mix, plant, want, notes) -> int:
    """find on the synthetic mix with stand-in hooks, Rust against python=True: a track with a stem file, one
    separated (a stand-in Demucs), one with a grid, a missing file and an unreadable one; then a say that stops and
    settings switched."""
    import tempfile
    from pathlib import Path

    from dj_track_analyzer import analysis

    tmp = Path(tempfile.mkdtemp(prefix="check-standalone-"))
    audio = {}
    tracks = []
    rows = [("A", "0:00", "0:10-1:35"), ("B", "1:40", "2:15-3:15"), ("C", "3:20", "3:45-4:50"), ("D", "4:55", "4:55-5:00")]
    for n, (name, start, judged) in enumerate(rows, 1):
        f = tmp / f"{name}.wav"
        if name != "D":  # D: file not found
            f.write_bytes(b"")
        if name in own:
            audio[str(f)] = own[name][0]
        tracks.append({"n": n, "path": str(f), "title": f"Track {name} (Original Mix)", "artist": f" Artist {name} ",
                       "bpm": own[name][1] if name in own else 130.0, "played_bpm": 127.0, "start": start,
                       "judged_on": judged})
    bad_path = tmp / "E.wav"
    bad_path.write_bytes(b"")
    tracks.append({"n": 5, "path": str(bad_path), "title": "Track E", "artist": "E", "bpm": 127, "start": "5:00",
                   "judged_on": "5:00-5:20"})
    report = {"tracks": tracks, "recording_start": "2026-11-03 21:00:00"}
    paths = [t["path"] for t in tracks]

    def load(path):
        if path not in audio:
            raise ValueError(f"can't decode {Path(path).name}")
        return audio[path]

    def bandsplit(x):
        x = x.astype(np.float64)
        spec = np.fft.rfft(x)
        f = np.fft.rfftfreq(len(x), 1 / SR)
        return [np.fft.irfft(spec * ((f >= a) & (f < b)), len(x)).astype(np.float32) * g
                for (a, b), g in zip(((0, 150), (150, 1000), (1000, 5000), (5000, 1e9)), (1.0, 0.5, 2.0, 1.0))]

    def load_stems(path):  # B has a stem file: four bands of it, each its own level
        return bandsplit(audio[path]) if path == paths[1] else None

    def split(path, t0, t1):  # a stand-in Demucs: the original's seconds t0..t1 in four bands
        return bandsplit(audio[path][int(t0 * SR):int(t1 * SR)])

    def grid(path):
        return (126.0, 40.0) if path == paths[0] else (125.0, 0.0) if path == paths[2] else None

    used = []
    real = st._rsf

    def spy(name, python):
        f = real(name, python)
        if name == "find" and f is not None:
            used.append(name)
        return f

    st._rsf = spy
    n = 0
    try:
        for kw in ({}, {"multi": False}, {"near_db": st.CLEAN_DB, "workers": 1}, {"solo": False, "separate_missing": False}):
            kw = {"separate_missing": True, **kw}
            got = {}
            for python in (False, True):
                lines = []
                t0 = time.monotonic()
                got[python] = st.find({"tracklist": report}, mix, load=load, load_stems=load_stems, split=split,
                                      grid=grid, say=lines.append, python=python, **kw)
                got[python, "t"] = time.monotonic() - t0
                got[python, "say"] = sorted(ln for ln in lines if not ln.endswith(" s)"))
            n += 1
            if plant == "standalone-find":
                got[False]["changes"][0]["bars"][3][2] = (got[False]["changes"][0]["bars"][3][2] or 0) + 0.5
            out = []
            _diff(got[False], got[True], "out", out, 0.1 + 1e-9)
            want(f"find {kw}", not out, f"{len(out)} differences, first {out[:3]}")
            want(f"find {kw} say", got[False, "say"] == got[True, "say"],
                 f"{sorted(set(got[False, 'say']) ^ set(got[True, 'say']))[:3]}")
            r = got[True]
            notes.append(f"find {kw}: {len(r['changes'])} changes, {len(r['solos'])} solos, picks {r['picks']} shorts "
                         f"{r['shorts']}, with {r['measured_with']}; {got[False, 't']:.1f} s vs {got[True, 't']:.1f} s")

        # a stop from the page (say raising KeyboardInterrupt) and an error in a hook re-raise, as Python's
        for exc in (KeyboardInterrupt, RuntimeError):
            for python in (False, True):
                def say(line, exc=exc):
                    if "lined up at" in line:
                        raise exc("stop")
                try:
                    st.find({"tracklist": report}, mix, load=load, load_stems=load_stems, split=split, grid=grid,
                            say=say, python=python)
                    want(f"find {exc.__name__} python={python}", False, "didn't raise")
                except exc:
                    pass
            n += 1
    finally:
        st._rsf = real
    want("find spy", len(used) == 4 + 2, f"Rust find ran {len(used)} times")
    if analysis._rust("standalone_find") is None:
        want("find", False, "the module has no standalone_find")
    return n


def check_real(plant: str | None, limit: int | None = None) -> int:
    """Stage 12a-2b-2's real-mix gate (step standalone-real): find on every saved mix in logs/ with a tracklist
    (the newest per recording, as the Mixes tab reads them), Rust against python=True with the app's own hooks: the
    mix and the originals really decoded, their stem files, the DJ app's grids; separate_missing off (no Demucs).
    The mix is decoded once and given to both; the out dict compared as _check_find's _diff does (floats to 0.1 dB
    rounding, everything else equal), the say lines equal. A spy fails a mix whose Rust find fell back. Minutes per mix."""
    from pathlib import Path

    from dj_track_analyzer import analysis, mixreport, standalone as st

    if analysis._rust("standalone_find") is None:
        print("standalone-real: the module has no standalone_find; FAIL")
        return 1
    mixes = [d for d in mixreport.load([Path("logs")])
             if len((d.get("tracklist") or {}).get("tracks", [])) >= 2 and Path(d.get("file", "")).exists()]
    if limit:
        mixes = mixes[:limit]
    if not mixes:
        print("standalone-real: no saved mix with a tracklist whose recording is on disk; FAIL")
        return 1
    used = []
    real = st._rsf

    def spy(name, python):
        f = real(name, python)
        if name == "find" and f is not None and not python:
            used.append(name)
        return f

    bad, n = 0, 0
    st._rsf = spy
    try:
        for i, d in enumerate(mixes, 1):
            name = Path(d["file"]).name
            t0 = time.monotonic()
            _, mono44, _, _ = analysis.load_audio(Path(d["file"]))
            print(f"[{i}/{len(mixes)}] {name}: {len(d['tracklist']['tracks'])} tracks, decoded in "
                  f"{time.monotonic() - t0:.0f} s", flush=True)
            got = {}
            k = len(used)
            for python in (False, True):
                lines = []
                t0 = time.monotonic()
                got[python] = st.find(d, mono44, separate_missing=False, say=lines.append, python=python)
                got[python, "t"] = time.monotonic() - t0
                got[python, "say"] = sorted(ln for ln in lines if not ln.endswith(" s)"))
            del mono44
            if plant == "standalone-find" and got[False] and got[False].get("changes"):
                c = got[False]["changes"][0]
                if c.get("bars"):
                    c["bars"][0][2] = (c["bars"][0][2] or 0) + 0.5
            out = []
            _diff(got[False], got[True], "out", out, 0.1 + 1e-9)
            say_diff = sorted(set(got[False, "say"]) ^ set(got[True, "say"]))
            fell = len(used) == k
            r = got[True] or {}
            status = "FAIL" if out or say_diff or fell else "ok"
            print(f"  {status}: {len(r.get('changes', []))} changes, {len(r.get('solos', []))} solos, picks "
                  f"{r.get('picks')}; Rust {got[False, 't']:.0f} s vs Python {got[True, 't']:.0f} s", flush=True)
            if fell:
                print("  Rust find didn't run (fell back to Python)", flush=True)
            if out:
                print(f"  {len(out)} differences, first {out[:3]}", flush=True)
            if say_diff:
                print(f"  say lines differ: {say_diff[:3]}", flush=True)
            bad += status == "FAIL"
            n += 1
    finally:
        st._rsf = real
    print(f"standalone-real: {n - bad} of {n} mixes identical{'' if not bad else f'; {bad} FAIL'}", flush=True)
    return 1 if bad else 0
