"""Stage 12b-3 (docs/RUST.md): the groove of a mix in Rust (crates/analysis groove.rs) against python=True, with no
recordings: seeded window-feature dicts through summarize (with and without seeded audio, so find_breakdowns'
filter runs too), find_breakdowns on its own, the threaded driver (groove_analyze) on a short made-up signal against
Python's loop over the same Rust windows, and every saved mix's own groove (plus made-up edges) with seeded model
scores through genre_evidence, why and groove_headline. Floats compared by repr, except gallop_profile (a 48-point
FFT that isn't pocketfft's): within 1e-12 and equal after _rounded's 3 places. A spy fails the step if a Rust
function never gave the answer.
"""
from __future__ import annotations

import copy
import math
from pathlib import Path

import numpy as np

PLANTS = ("groove",)
WANT = {"groove_summarize", "groove_find_breakdowns", "groove_analyze", "groove_evidence", "groove_why",
        "groove_headline"}
SR = 22050


def _try(f, *a, **k):
    try:
        return repr(f(*a, **k))
    except Exception as e:  # noqa: BLE001 (both sides must fail alike)
        return f"{type(e).__name__}: {e}"


def _wins(rng, n, kind="normal"):
    out = []
    for i in range(n):
        bpm = float(rng.choice([128.0, 129.0, 140.0, 145.0, 145.5, 150.0])) if kind != "drift" else 120.0 + i * 0.7
        w = dict(bpm=bpm, kick_contrast=float(rng.uniform(1.0, 6.0)) if kind != "flat" else 1.5,
                 kick_level=float(rng.uniform(0.0, 2.0)), kick_ms=float(rng.uniform(50, 300)),
                 rumble=float(rng.uniform(0, 0.5)), gallop=float(rng.uniform(0, 1)), bass_swell=float(rng.uniform(0.5, 2)),
                 hat_offbeat=float(rng.uniform(0.5, 4)), hat_16ths=float(rng.uniform(0, 1)), pump=float(rng.uniform(-0.5, 1)),
                 chord_change=float(rng.uniform(0, 1)), chroma_dist=float(rng.uniform(0, 0.5)), minor=bool(rng.random() < 0.6),
                 key_conf=float(rng.uniform(0, 1)), melodic_ratio=float(rng.uniform(0.2, 0.9)),
                 profiles=dict(kick=rng.random(64).tolist(), bass=rng.random(64).tolist(), hats=rng.random(64).tolist()),
                 t=i * 30.0)
        if kind == "ties":
            for k in ("kick_ms", "rumble", "gallop", "pump", "melodic_ratio"):
                w[k] = float(i % 3) / 4
        out.append(w)
    return out


def _audio(rng, seconds, bpm, drops=()):
    """Seeded noise with a 60 Hz kick on every beat, the kicks cut in the `drops` spans (seconds)."""
    n = int(seconds * SR)
    t = np.arange(n) / SR
    y = 0.05 * rng.standard_normal(n)
    beat = 60.0 / bpm
    env = np.exp(-((t % beat) / 0.05))
    kick = env * np.sin(2 * np.pi * 60 * t)
    for a, b in drops:
        kick[int(a * SR):int(b * SR)] = 0
    return (y + kick).astype(np.float32)


def _same(a, b, path="") -> list[str]:
    """Differences between two results: repr for floats, gallop_profile within 1e-12 and equal to 3 places."""
    if isinstance(a, dict) and isinstance(b, dict):
        if list(a) != list(b):
            return [f"{path}: keys {list(a)} vs {list(b)}"]
        return [d for k in a for d in _same(a[k], b[k], f"{path}.{k}")]
    if isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)):
        if len(a) != len(b) or type(a) is not type(b):
            return [f"{path}: {a!r:.200} vs {b!r:.200}"]
        return [d for i, (x, y) in enumerate(zip(a, b)) for d in _same(x, y, f"{path}[{i}]")]
    if path.endswith("gallop_profile") and isinstance(a, float) and isinstance(b, float):
        if (math.isnan(a) and math.isnan(b)) or (abs(a - b) <= 1e-12 and round(a, 3) == round(b, 3)):
            return []
    if type(a) is not type(b) or repr(a) != repr(b):
        return [f"{path}: {a!r:.200} vs {b!r:.200}"]
    return []


def _scores(rng, mix=None):
    """Seeded style-score dicts: from a mix's discogs_styles, every alias in odd spellings, unrelated labels."""
    from dj_track_analyzer.groove_genre import ALIASES

    out = [None, {}]
    if mix:
        out.append({f"{s['parent_genre']}---{s['style']}" if s["parent_genre"] else s["style"]: s["score"]
                    for s in mix.get("discogs_styles", [])})
    spell = [f"Electronic---{k.title()}" for k in ALIASES] + [f" Electronic---{k.upper()} " for k in ALIASES][:5] + \
            ["Psytrance\x1c", "Electronic---Tech Trance　", "Rock---Techno", "Electronic---House", "Ambient"]
    out.append({k: float(rng.uniform(0, 0.8)) for k in spell})
    out.append({k: 0.3 for k in spell})                                         # ties everywhere
    big = {f"Electronic---Style {i}": float(rng.random()) for i in range(390)}
    big.update({k: float(rng.random()) for k in spell[:10]})
    out.append(big)
    out.append({"Electronic---Psy-Trance": 0.56, "Electronic---Techno": 0.1, "Electronic---Goa Trance": 0.0999})
    out.append({"Electronic---Psy-Trance": 1, "Electronic---Hard Trance": 0})  # ints
    return out


def _grooves(rng, mixes):
    """Every saved mix's groove, plus edges at the table's lines."""
    out = [(Path(m["_saved"]).name, m["groove"]) for m in mixes if m.get("groove")]
    base = copy.deepcopy(out[0][1]) if out else dict(
        bpm=145.0, gallop=0.3, hat_16ths=0.2, hat_offbeat=2.0, bass_swell=1.2, chord_change=0.2, minor_share=0.6,
        rumble=0.2, melodic_ratio=0.6, psy_windows=0.05, long_breakdown_share=0.3)
    edges = {
        "bpm 136.0": dict(bpm=136.0), "bpm 150": dict(bpm=150), "bpm 132.0": dict(bpm=132.0), "bpm 100": dict(bpm=100.0),
        "bpm 210": dict(bpm=210.0), "gallop .4": dict(gallop=0.4), "gallop .55": dict(gallop=0.55),
        "melodic trance": dict(bpm=140.0, minor_share=0.5, chord_change=0.29, melodic_ratio=0.56, hat_offbeat=3.0),
        "psy moments": dict(psy_windows=0.1, gallop=0.1), "halves": dict(hat_16ths=0.125, chord_change=0.005),
        "zeros": {k: 0.0 for k in ("gallop", "hat_16ths", "hat_offbeat", "bass_swell", "chord_change", "minor_share",
                                   "rumble", "melodic_ratio")},
        "nan bpm": dict(bpm=float("nan")), "nan gallop": dict(gallop=float("nan")), "inf": dict(hat_offbeat=float("inf")),
        "int bpm": dict(bpm=145), "bool": dict(minor_share=True),
    }
    for name, ch in edges.items():
        out.append((name, {**base, **ch}))
    out.append(("no optional", {k: v for k, v in base.items() if k not in ("psy_windows", "long_breakdown_share")}))
    out.append(("missing bpm", {k: v for k, v in base.items() if k != "bpm"}))
    out.append(("none share", {**base, "long_breakdown_share": None}))
    for i in range(20):
        out.append((f"seeded {i}", {**base, "bpm": float(rng.uniform(115, 170)), "gallop": float(rng.random()),
                                    "psy_windows": float(rng.random() * 0.4), "melodic_ratio": float(rng.random()),
                                    "long_breakdown_share": float(rng.random())}))
    return out


def _log(py: bool, mixes) -> list:
    from dj_track_analyzer import analysis
    from dj_track_analyzer.groove_genre import groove_genre as gg

    rng = np.random.default_rng(1203)
    log = []
    # summarize on seeded windows, with no audio and with seeded audio
    for kind, n in (("normal", 1), ("normal", 2), ("normal", 7), ("normal", 50), ("normal", 301), ("flat", 9),
                    ("drift", 40), ("ties", 12)):
        wins = _wins(rng, n, kind)
        log.append((f"summarize {kind} {n}", gg.summarize(copy.deepcopy(wins), python=py)))
    for secs, bpm, drops in ((5.0, 145.0, ()), (95.0, 145.0, ((30, 50),)), (400.0, 128.0, ((60, 150), (200, 210), (300, 380))),
                             (130.0, 175.0, ((25.0, 33.3),))):
        y = _audio(rng, secs, bpm, drops)
        wins = _wins(rng, max(1, int(secs // 30)))
        for w in wins:
            w["bpm"] = bpm
        log.append((f"summarize audio {secs}", gg.summarize(copy.deepcopy(wins), y, python=py)))
        for b, mb, th in ((bpm, 4, 0.3), (bpm * 2, 2, 0.5), (60.0, 1, 0.9), (1000.0, 4, 0.3), (-120.0, 4, 0.3), (0.0, 4, 0.3)):
            log.append((f"breakdowns {secs} {b} {mb} {th}", _try(gg.find_breakdowns, y, b, mb, th, python=py)))
    log.append(("breakdowns empty", _try(gg.find_breakdowns, np.zeros(0, np.float32), 145.0, python=py)))
    log.append(("summarize none", _try(gg.summarize, [], python=py)))
    log.append(("summarize missing", _try(gg.summarize, [{"bpm": 1.0}], python=py)))
    # the driver: Rust's threads vs Python's loop over the same (Rust) windows, summary in Python
    y = _audio(rng, 100.0, 145.0, ((40, 55),))
    for stride in (1, 2):
        if py:
            r = gg.analyze(y, stride=stride, run=lambda starts, n: [gg.analyze_window(y[s:s + n]) for s in starts], python=True)
        else:
            r = gg.analyze(y, stride=stride)
        log.append((f"analyze stride {stride}", r))
    log.append(("analyze short", gg.analyze(y[:SR * 10], python=py) if not py else
                gg.analyze(y[:SR * 10], run=lambda starts, n: [gg.analyze_window(y[:SR * 10][s:s + n]) for s in starts], python=True)))
    # evidence, why and the headline on the saved grooves and edges, with seeded scores
    for name, groove in _grooves(rng, mixes):
        for k, sc in enumerate(_scores(rng, next((m for m in mixes if Path(m.get("_saved", "")).name == name), None))):
            ev = _try(gg.genre_evidence, copy.deepcopy(groove), copy.deepcopy(sc), python=py)
            log.append((f"evidence {name} {k}", ev))
            try:
                e = gg.genre_evidence(copy.deepcopy(groove), copy.deepcopy(sc), python=True)
                log.append((f"why {name} {k}", _try(gg.why, e, copy.deepcopy(sc), python=py)))
            except Exception:  # noqa: BLE001 (the evidence row already shows it)
                pass
            for bpm in (None, 0, 147.0):
                res = {"groove": copy.deepcopy(groove), "other": 1}
                out = _try(analysis.groove_headline, res, copy.deepcopy(sc), bpm, python=py)
                log.append((f"headline {name} {k} {bpm}", (out, res)))
    log.append(("headline no groove", (_try(analysis.groove_headline, {"groove": {}}, {"a": 1.0}, None, python=py))))
    log.append(("headline missing", (_try(analysis.groove_headline, {}, None, None, python=py))))
    return log


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, mixreport as mr
    from dj_track_analyzer.groove_genre import groove_genre as gg

    if analysis._rust("groove_headline") is None:
        print("groove: the module has no groove_headline (built before stage 12b-3); FAIL")
        return 1
    mixes = mr.load([Path("logs")], python=True)
    ran = set()
    orig_a, orig_g = analysis._rust, gg._rust_fn

    def spying(orig):
        def spy(name, python=False):
            f = orig(name, python)
            if f is None or name not in WANT:
                return f

            def g(*a, **k):
                r = f(*a, **k)
                ran.add(name)  # counted only when Rust gave the answer
                return r
            return g
        return spy

    sides = []
    for py in (False, True):
        analysis._rust, gg._rust_fn = (orig_a, orig_g) if py else (spying(orig_a), spying(orig_g))
        try:
            sides.append(_log(py, mixes))
        finally:
            analysis._rust, gg._rust_fn = orig_a, orig_g
    mine, ref = sides
    if plant == "groove":
        i = next(k for k, (n, _v) in enumerate(mine) if n.startswith("summarize normal 50"))
        mine[i][1]["pump"] = math.nextafter(mine[i][1]["pump"], 9)
    bad = []
    for (na, a), (nb, b) in zip(mine, ref):
        d = _same(a, b, na) if na == nb else [f"name {na} vs {nb}"]
        if d:
            bad.append(d)
    if len(mine) != len(ref):
        bad.append(["length"])
    for d in bad[:6]:
        print("  " + "\n  ".join(d[:3]))
    missing = sorted(WANT - ran)
    if missing:
        print(f"  spy: never ran in Rust: {missing}")
    n_g = sum(1 for m in mixes if m.get("groove"))
    print(f"groove: {len(mine) - len(bad)} of {len(mine)} identical ({n_g} saved grooves)"
          f"{'' if not (bad or missing) else '; FAIL'}")
    return 1 if bad or missing else 0
