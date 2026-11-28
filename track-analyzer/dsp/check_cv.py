"""check.py --steps cv: the CV-score gate of docs/RUST.md stage 6b, on the real data, read only (nothing is written).

colors.train: every candidate of colors.CANDIDATES that colors.train would try, cross-validated as colors._cv does
(StratifiedKFold(folds, shuffle, rs=0) outside; the calibrated ones with _calibrator's KFold(4, shuffle, rs=1)
cross_val_predict and the isotonic fit inside), once by sklearn (colors._cv_sklearn) and once by the app's Rust trainer (colors._cv; also checked equal to
the Rust fits composed one by one here)
(ml_* bindings, predicted by MlModel). analysis.train: the genre LogisticRegression(C=0.5, balanced) through
StratifiedKFold(min(5, min_count), shuffle, rs=0) cross_val_predict, then the fit on everything, on genre sets made
of the Traktor playlists named in GENRE_SETS (as the page's "learn from playlists").

sklearn's own spread is the band: every run again with X one ulp up (np.nextafter) and with X in f64 (the app's features
are float32, so sklearn fits those in float32; Rust always fits in f64), and for the kNN candidate with
PCA's exact solver as well (sklearn's `auto` takes the randomized one at these shapes; Rust fits exactly). Gate:
- the folds identical to sklearn's;
- each candidate's scores as good or better, judged as colors.train picks: Rust's unrounded per-colour error at most
  sklearn's plus its own spread (+1e-9), and unless it is better beyond that spread, the plain average error too;
  exact and within-one at least sklearn's minus the spread;
- the same pick as colors.train makes (on the rounded metrics), or one of sklearn's own runs makes;
- the genres: Rust's CV accuracy (examples given their genre) at least sklearn's minus its spread, the other
  report numbers within the spread plus one row, and the final fit's labels on every row equal to sklearn's except
  where sklearn's own runs disagree.
Plant `cv-worse` shifts Rust's colour positions by 0.2 and flips 5% of its genre answers: the gate must fail.
"""
from __future__ import annotations

import json
import sys
import time
import warnings
from pathlib import Path

import numpy as np

PLANTS = ("cv-worse",)
# Traktor playlists that stand for genres (each needs at least 10 tracks). Missing ones are left out.
GENRE_SETS = [["Bangers_crate", "Fet_crate", "Not Candy_crate", "Chill", "Beatport_crate"],
              ["Bangers_crate", "Main Melodic Techno_House_crate"]]
# and the app's own top genres from collection.db (up to GENRE_CAP tracks each, by path): sets the embeddings can tell
# apart, so the CV accuracy is high and a worse fit shows (crates are moods: ~10% accuracy, a weak test)
BUILT_IN_SETS = [["House", "Melodic House & Techno", "Techno", "Trance", "Progressive House"]]
GENRE_CAP = 40
EPS = 1e-9


def _f(b: bytes) -> np.ndarray:
    return np.frombuffer(b, dtype=np.float64).copy()


def _metrics(pos, y, hard) -> dict:
    err = np.abs(pos - y)
    return {"exact": float((hard == y).mean()), "within_one_colour": float((np.abs(hard - y) <= 1).mean()),
            "average_error_in_colours": float(err.mean()),
            "average_error_per_colour": float(np.mean([err[y == c].mean() for c in np.unique(y)]))}


def _rounded(m: dict) -> dict:
    return {k: round(v, 3 if k in ("exact", "within_one_colour") else 2) for k, v in m.items()}


def _pick(results: dict) -> str:
    return min(results, key=lambda k: (results[k]["average_error_per_colour"], results[k]["average_error_in_colours"]))


class Rust:
    """colors._fit / _predict and analysis.train's fit with the Rust fits; predictions through MlModel."""

    def __init__(self, dsp, ncol: int):
        self.dsp, self.ncol = dsp, ncol

    def scaler(self, X):
        X = np.ascontiguousarray(X, dtype=np.float64)  # the app's features are float32: Rust fits in f64
        mean, _var, scale, _seen = (_f(b) for b in self.dsp.ml_scaler_fit(np.ascontiguousarray(X)))
        inner = X - mean  # StandardScaler.transform: X -= mean_; X /= scale_
        inner /= scale
        return {"type": "standard_scaler", "mean": mean.tolist(), "scale": scale.tolist()}, inner

    def make_fit(self, kind, X, y, weights):
        from dj_track_analyzer import ml as appml

        rows = len(y)
        sc, inner = self.scaler(X)
        steps = [sc]
        if kind == "scale":
            if weights is not None:
                inner = inner * weights
                steps.append({"type": "block_weights", "weights": weights.tolist()})
                alphas = np.logspace(-1, 5, 25)
            else:
                alphas = np.logspace(0, 5, 11)
            _a, coef, icpt, _s, _m = self.dsp.ml_ridge_cv_fit(np.ascontiguousarray(inner),
                                                                np.ascontiguousarray(y.reshape(rows, 1), dtype=float),
                                                                list(map(float, alphas)))
            steps.append({"type": "linear", "coef": _f(coef).tolist(), "intercept": float(_f(icpt)[0])})
        elif kind == "classes":
            classes = np.unique(y)
            codes = np.searchsorted(classes, y)
            _C, coef, icpt, *_ = self.dsp.ml_logistic_cv_fit(np.ascontiguousarray(inner), codes.tolist(), len(classes),
                                                              [0.003, 0.01, 0.03, 0.1], 3, 1e-4, 3000, True)
            k = len(classes)
            steps.append({"type": "logistic", "coef": _f(coef).reshape(-1, inner.shape[1]).tolist(),
                          "intercept": _f(icpt).tolist(), "n_classes": k, "classes": appml._enc(classes)})
        else:  # knn
            mean, comp, _sv, tr = (_f(b) for b in self.dsp.ml_pca_fit(np.ascontiguousarray(inner), 32))
            fx, fy = (_f(b) for b in self.dsp.ml_knn_fit(np.ascontiguousarray(tr.reshape(rows, 32)),
                                                         np.asarray(y, dtype=float), 15))
            steps.append({"type": "pca", "mean": mean.tolist(), "components": comp.reshape(32, -1).tolist()})
            steps.append({"type": "knn", "fit_x": fx.reshape(rows, 32).tolist(), "y": fy.tolist(), "n_neighbors": 15,
                          "weights": "distance"})
        m = self.dsp.MlModel(json.dumps({"type": "pipeline", "steps": steps}))
        return m, (np.unique(y) if kind == "classes" else None)

    def calibrator(self, kind, X, y, weights):
        inner = np.zeros(len(y))
        for tr, te in self.dsp.ml_kfold(len(y), 4, True, 1):
            m, cl = self.make_fit(kind, X[tr], y[tr], weights)
            inner[te] = self.raw(kind, m, cl, X[te])
        x, yy, lo, hi = self.dsp.ml_isotonic_fit(inner, np.asarray(y, dtype=float), None, 1.0, float(self.ncol))
        return self.dsp.MlModel(json.dumps({"type": "isotonic", "x": _f(x).tolist(), "y": _f(yy).tolist(),
                                            "x_min": lo, "x_max": hi, "out_of_bounds": "clip"}))

    def raw(self, kind, m, classes, X):
        X = np.ascontiguousarray(X, dtype=np.float64)
        if kind == "classes":
            pr = _f(m.predict_proba(X)).reshape(len(X), -1)
            return pr @ classes.astype(float)
        return _f(m.predict(X))

    def predict(self, kind, m, classes, cal, X):
        X = np.ascontiguousarray(X, dtype=np.float64)
        if kind == "classes":
            pr = _f(m.predict_proba(X)).reshape(len(X), -1)
            return pr @ classes.astype(float), classes[pr.argmax(axis=1)]
        pos = _f(m.predict(X))
        if cal is not None:
            pos = _f(cal.predict(np.ascontiguousarray(pos.reshape(-1, 1))))
        pos = np.clip(pos, 1, self.ncol)
        return pos, np.clip(np.round(pos), 1, self.ncol).astype(int)

    def cv(self, kind, calibrate, X, y, folds, weights):
        pos, hard = np.zeros(len(y)), np.zeros(len(y), dtype=int)
        for tr, te in self.dsp.ml_stratified_kfold(y.tolist(), folds, True, 0):
            tr, te = np.asarray(tr), np.asarray(te)
            m, cl = self.make_fit(kind, X[tr], y[tr], weights)
            cal = self.calibrator(kind, X[tr], y[tr], weights) if calibrate else None
            pos[te], hard[te] = self.predict(kind, m, cl, cal, X[te])
        return pos, hard

    def genre_fit(self, X, y):
        """make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, balanced)).fit; predict(X)."""
        classes = np.unique(y)
        sc, inner = self.scaler(X)
        coef, icpt, _nit = self.dsp.ml_logistic_fit(np.ascontiguousarray(inner),
                                                    np.searchsorted(classes, y).tolist(), len(classes),
                                                    0.5, 1e-4, 5000, True)
        k = len(classes)
        from dj_track_analyzer import ml as appml

        lr = {"type": "logistic", "coef": _f(coef).reshape(-1, X.shape[1]).tolist(),
              "intercept": _f(icpt).tolist(), "n_classes": k, "classes": appml._enc(classes)}
        m = self.dsp.MlModel(json.dumps({"type": "pipeline", "steps": [sc, lr]}))

        def predict(Xt):
            pr = _f(m.predict_proba(np.ascontiguousarray(Xt, dtype=np.float64))).reshape(len(Xt), k)
            return classes[pr.argmax(axis=1)]
        return predict


def _sk_cv(make, calibrate, X, y, folds, ncol):
    """colors._cv, one fold after another, with `make` for _make (an alternative sklearn run for the band)."""
    from sklearn.isotonic import IsotonicRegression
    from sklearn.model_selection import KFold, StratifiedKFold, cross_val_predict

    pos, hard = np.zeros(len(y)), np.zeros(len(y), dtype=int)
    for tr, te in StratifiedKFold(folds, shuffle=True, random_state=0).split(X, y):
        m = make().fit(X[tr], y[tr])
        cal = None
        if calibrate:
            inner = cross_val_predict(make(), X[tr], y[tr], cv=KFold(4, shuffle=True, random_state=1))
            cal = IsotonicRegression(y_min=1, y_max=ncol, out_of_bounds="clip").fit(inner, y[tr])
        if hasattr(m, "predict_proba") and hasattr(m[-1], "classes_") and m[-1].__class__.__name__.startswith("Logistic"):
            pr = m.predict_proba(X[te])
            pos[te], hard[te] = pr @ m.classes_.astype(float), m.classes_[pr.argmax(axis=1)]
            continue
        p = m.predict(X[te])
        if cal is not None:
            p = cal.predict(p)
        p = np.clip(p, 1, ncol)
        pos[te], hard[te] = p, np.clip(np.round(p), 1, ncol).astype(int)
    return pos, hard


def _colour_data(progress):
    """colors.train's loading, read only (deep features from the cache only; nothing extracted or written)."""
    from dj_track_analyzer import analysis, collection, colors

    nml_path, cols, _n = colors.read_traktor_colors(None)
    con = collection.db()
    rows = {r["path"]: dict(r) for r in con.execute(
        f"SELECT path, filename, {', '.join(colors.INFO_COLS)} FROM tracks "
        "WHERE (error IS NULL OR error LIKE 'tags:%') AND type='track'")}
    guesses = collection.unchecked_guesses(cols)
    pairs = [(p, c) for p, c in cols.items() if p in rows and p not in guesses]
    inputs, y = [], []
    counts = {"maest": 0, "instr": 0, "extra": 0}
    for i, (p, c) in enumerate(pairs, 1):
        try:
            _d, emb_mean, acts_mean = analysis.track_embedding(Path(p))
        except Exception as err:
            progress(f"  skip {Path(p).name}: {err}")
            continue
        info, maest, instruments, extra = dict(rows[p]), None, None, None
        hit = analysis.deep_get(Path(p))
        if hit:
            maest, instruments, extra = hit[0], hit[2], hit[3]
            info.update({f"mood_{m}": v for m, v in hit[1].items()})
        counts["maest"] += maest is not None
        counts["instr"] += bool(instruments) and not analysis.instruments_missing(instruments)
        counts["extra"] += extra is not None
        inputs.append(analysis.color_inputs(emb_mean, acts_mean, info, maest, instruments, extra))
        y.append(c)
        if i % 100 == 0:
            progress(f"  [{i}/{len(pairs)}] loading the coloured tracks")
    y = np.array(y)
    min_count = min(int((y == c).sum()) for c in np.unique(y))
    folds = max(2, min(5, min_count))
    n = len(y)
    have_maest = counts["maest"] >= 0.95 * n
    have_instr = bool(analysis.instrument_features()) and counts["instr"] >= 0.95 * n
    have_extra = counts["extra"] >= 0.95 * n
    tries = [(name, c) for name, c in colors.CANDIDATES.items()
             if not ("maest" in c[0] and not have_maest)
             and not ("instruments" in analysis.FEATURE_SETS[c[0]] and not have_instr)
             and not ("arc" in analysis.FEATURE_SETS[c[0]] and not have_extra)]
    Xs = {fs: np.vstack([analysis.color_features(inp, fs) for inp in inputs]) for fs in {c[0] for _, c in tries}}
    progress(f"colours: {n} tracks from {nml_path.name}, counts {np.bincount(y)[1:].tolist()}, {folds} folds, "
             f"{len(tries)} candidates; maest {counts['maest']}, instruments {counts['instr']}, arc {counts['extra']}")
    return Xs, y, folds, tries, inputs[0]


def check(plant: str | None, progress=print) -> int:
    import track_analyzer_dsp as dsp
    from sklearn.decomposition import PCA
    from sklearn.model_selection import StratifiedKFold

    from dj_track_analyzer import analysis, colors

    warnings.simplefilter("ignore")
    bad = total = 0

    def count(kind, ok, what):
        nonlocal bad, total
        total += 1
        if not ok:
            bad += 1
            progress(f"  FAIL {kind}: {what}")

    ncol = len(colors.COLOR_NAMES)
    Xs, y, folds, tries, inp0 = _colour_data(progress)
    rust = Rust(dsp, ncol)
    ref, alt, got, table = {}, {}, {}, []
    t0 = time.time()
    for k, (name, (fs, kind, cal)) in enumerate(tries, 1):
        X, w = Xs[fs], colors.block_weights(fs, inp0)
        if k == 1:
            progress(f"colour features {X.dtype}: sklearn fits in that, Rust in f64")
        sk_s = [(np.asarray(a), np.asarray(b)) for a, b in StratifiedKFold(folds, shuffle=True, random_state=0).split(X, y)]
        rs_s = [(np.asarray(a), np.asarray(b)) for a, b in dsp.ml_stratified_kfold(y.tolist(), folds, True, 0)]
        count("outer folds", all(np.array_equal(a, c) and np.array_equal(b, d) for (a, b), (c, d) in zip(sk_s, rs_s))
              and len(sk_s) == len(rs_s), name)
        t = time.time()
        ps, hs = colors._cv_sklearn(kind, cal, X, y, folds, w)
        t_sk = time.time() - t
        # sklearn's own spread: X one ulp up, and X in f64 (the app's features are float32, so sklearn's scaler,
        # ridge and PCA run in float32 there; Rust always fits in f64)
        alts = [_sk_cv(lambda: colors._make(kind, w), cal, np.nextafter(X, np.inf), y, folds, ncol),
                _sk_cv(lambda: colors._make(kind, w), cal, X.astype(np.float64), y, folds, ncol)]
        if kind == "knn":
            from sklearn.neighbors import KNeighborsRegressor
            from sklearn.pipeline import make_pipeline
            from sklearn.preprocessing import StandardScaler

            def full():
                return make_pipeline(StandardScaler(), PCA(n_components=32, svd_solver="full", random_state=0),
                                     KNeighborsRegressor(n_neighbors=15, weights="distance"))
            alts += [_sk_cv(full, cal, X, y, folds, ncol), _sk_cv(full, cal, X.astype(np.float64), y, folds, ncol)]
        t = time.time()
        pr, hr = colors._cv(kind, cal, X, y, folds, w)  # the app's trainer (crates/ml train.rs, folds on threads)
        t_rs = time.time() - t
        cp, ch = rust.cv(kind, cal, X, y, folds, w)  # the same fits composed here one by one, as stage 6 checked them
        # equal but for "classes": its probabilities x colours summed in order, numpy's pr @ classes by BLAS (ulps)
        count("trainer = composed fits", np.allclose(pr, cp, rtol=0, atol=1e-12) and np.array_equal(hr, ch), name)
        if plant == "cv-worse":
            pr = np.clip(pr + 0.2, 1, ncol)
            hr = np.clip(np.round(pr), 1, ncol).astype(int) if kind != "classes" else hr
        ms, mr = _metrics(ps, y, hs), _metrics(pr, y, hr)
        ma = [_metrics(p, y, h) for p, h in alts]
        spread = {m: max(abs(a[m] - ms[m]) for a in ma) for m in ms}
        # judged as colors.train picks (user's choice, 2026-11-28): per colour first; the plain average only when the
        # per-colour errors tie within sklearn's band
        pc, av = "average_error_per_colour", "average_error_in_colours"
        better = mr[pc] < ms[pc] - spread[pc] - EPS
        ok = (mr[pc] <= ms[pc] + spread[pc] + EPS and (better or mr[av] <= ms[av] + spread[av] + EPS)
              and all(mr[m] >= ms[m] - spread[m] - EPS for m in ("exact", "within_one_colour")))
        count("cv score", ok, f"{name}: rust {_rounded(mr)} vs sklearn {_rounded(ms)}, spread "
              f"{ {m: round(v, 4) for m, v in spread.items()} }")
        ref[name], got[name] = _rounded(ms), _rounded(mr)
        for i, a in enumerate(ma):
            alt.setdefault(i, {})[name] = _rounded(a)
        table.append((name, ms, mr, spread, float(np.abs(pr - ps).max()), t_sk, t_rs))
        left = (time.time() - t0) / k * (len(tries) - k)
        progress(f"[{k}/{len(tries)} ~{left / 60:.1f} min left] {name}: per colour sklearn "
                 f"{ms['average_error_per_colour']:.4f} rust {mr['average_error_per_colour']:.4f} "
                 f"(spread {spread['average_error_per_colour']:.4f}), max |pos diff| {table[-1][4]:.1e}, "
                 f"{t_sk:.1f} s vs {t_rs:.1f} s")
    picks = {_pick(ref)} | {_pick({**ref, **{n: v for n, v in a.items()}}) for a in alt.values()}
    count("pick", _pick(got) in picks, f"rust {_pick(got)!r}, sklearn {sorted(picks)}")
    progress(f"colours: pick sklearn {_pick(ref)!r} (its own runs {sorted(picks)}), rust {_pick(got)!r}")

    # analysis.train's genres
    from dj_track_analyzer import mygenres

    from dj_track_analyzer import collection

    con = collection.db()
    sources = [("playlists", n) for n in GENRE_SETS] + [("built-in", n) for n in BUILT_IN_SETS]
    for src, names in sources:
        if src == "playlists":
            try:
                sets, _src = mygenres.traktor_sets(names, None)
            except Exception as err:
                progress(f"genres {names}: not available ({err})")
                continue
        else:
            sets = {g: [p for (p,) in con.execute("SELECT path FROM tracks WHERE type='track' AND genre=? AND error IS NULL "
                                                    "ORDER BY path LIMIT ?", (g, GENRE_CAP))] for g in names}
        sets = {g: [Path(f) for f in fs] for g, fs in sets.items() if fs}
        X, yl, used = [], [], []
        for g, fs in sets.items():
            for f in fs:
                try:
                    X.append(analysis.track_embedding(f)[1])
                    yl.append(g)
                    used.append(str(f))
                except Exception:
                    pass
        X, yl = np.vstack(X), np.array(yl)
        counts = {g: int((yl == g).sum()) for g in sets}
        B = analysis.background_embeddings(used, X)
        Xa = np.vstack([X, B])
        ya = np.concatenate([yl, np.full(len(B), analysis.OTHER_GENRE, dtype=object)]).astype(str)
        nf = min(5, min(counts.values()))
        what = f"{src} genres {counts} + {len(B)} others, {Xa.shape[0]}x{Xa.shape[1]}, {nf} folds"
        progress(f"{what}...")
        from sklearn.linear_model import LogisticRegression
        from sklearn.model_selection import cross_val_predict
        from sklearn.pipeline import make_pipeline
        from sklearn.preprocessing import StandardScaler

        def clf():
            return make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, class_weight="balanced"))

        def report(pred):
            ex, rest = pred[: len(yl)], pred[len(yl):]
            r = {"cross_validated_accuracy": float((ex == yl).mean()), "kept_built_in": float((ex == analysis.OTHER_GENRE).mean()),
                 "others_given_yours": float((rest != analysis.OTHER_GENRE).mean())}
            r.update({f"accuracy {g}": float((ex[yl == g] == g).mean()) for g in counts})
            return r

        cv = StratifiedKFold(nf, shuffle=True, random_state=0)
        t = time.time()
        ps = cross_val_predict(clf(), Xa, ya, cv=cv)
        pa = cross_val_predict(clf(), np.nextafter(Xa, np.inf), ya, cv=cv)
        pd = cross_val_predict(clf(), Xa.astype(np.float64), ya, cv=cv)
        t_sk = (time.time() - t) / 3
        codes = np.searchsorted(np.unique(ya), ya)
        rs_s = dsp.ml_stratified_kfold(codes.tolist(), nf, True, 0)
        count("genre folds", all(np.array_equal(a, c) and np.array_equal(b, d)
                                 for (a, b), (c, d) in zip(cv.split(Xa, ya), rs_s)), what)
        t = time.time()
        labels = np.unique(ya)
        Xf = np.ascontiguousarray(Xa, dtype=np.float64)
        pr = labels[np.asarray(dsp.ml_genre_cv(Xf, codes.tolist(), nf))]  # the app's trainer, as analysis.train
        t_rs = time.time() - t
        cp = np.empty(len(ya), dtype=ya.dtype)
        for tr, te in rs_s:
            cp[np.asarray(te)] = rust.genre_fit(Xa[tr], ya[tr])(Xa[te])
        count("genre trainer = composed fits", np.array_equal(pr, cp), what)
        if plant == "cv-worse":
            flip = np.arange(len(pr)) % 20 == 0
            pr[flip] = np.where(pr[flip] == analysis.OTHER_GENRE, ya[0], analysis.OTHER_GENRE)
        rs_, rr, ra, rd = report(ps), report(pr), report(pa), report(pd)
        own = {m: max(abs(ra[m] - rs_[m]), abs(rd[m] - rs_[m])) for m in rs_}
        one = 1.0 / min(counts.values())
        acc = rr["cross_validated_accuracy"] >= rs_["cross_validated_accuracy"] - own["cross_validated_accuracy"] - EPS
        count("genre cv accuracy", acc, f"{what}: rust {rr['cross_validated_accuracy']:.4f} vs sklearn "
              f"{rs_['cross_validated_accuracy']:.4f} (own runs {ra['cross_validated_accuracy']:.4f}, {rd['cross_validated_accuracy']:.4f})")
        worst = max(abs(rr[m] - rs_[m]) - own[m] for m in rs_)
        count("genre report", worst <= one + EPS, f"{what}: worst beyond sklearn's spread {worst:.4f} (one row {one:.4f})")
        rows_differ, own_differ = int((pr != ps).sum()), max(int((pa != ps).sum()), int((pd != ps).sum()))
        # the final fit, every row
        t = time.time()
        fin_s = clf().fit(Xa, ya)
        fs_ = fin_s.predict(Xa)
        fa_ = clf().fit(np.nextafter(Xa, np.inf), ya).predict(Xa)
        fd_ = clf().fit(Xa.astype(np.float64), ya).predict(Xa.astype(np.float64))
        from dj_track_analyzer import ml as appml

        fr = appml.from_spec(dsp.ml_genre_fit(Xf, codes.tolist(), len(labels)), labels).predict(Xf)
        count("genre final fit = composed", np.array_equal(fr, rust.genre_fit(Xa, ya)(Xa)), what)
        diff = (fr != fs_) & (fa_ == fs_) & (fd_ == fs_)
        count("genre final fit", not diff.any(), f"{what}: {int(diff.sum())} rows differ where sklearn agrees with itself")
        progress(f"  accuracy sklearn {rs_['cross_validated_accuracy']:.4f} (own runs {ra['cross_validated_accuracy']:.4f}, {rd['cross_validated_accuracy']:.4f}) "
                 f"rust {rr['cross_validated_accuracy']:.4f}; CV labels differ on {rows_differ} rows "
                 f"(sklearn vs itself {own_differ}); final fit differs on {int((fr != fs_).sum())} rows "
                 f"(sklearn vs itself {max(int((fa_ != fs_).sum()), int((fd_ != fs_).sum()))}); {t_sk:.1f} s vs {t_rs:.1f} s per CV "
                 f"(final {time.time() - t:.1f} s)")
        progress("  sklearn " + json.dumps({k: round(v, 3) for k, v in rs_.items()}))
        progress("  rust    " + json.dumps({k: round(v, 3) for k, v in rr.items()}))

    progress("\ncv: candidate | per colour sk / rust (spread) | avg sk / rust | exact sk / rust | max|pos diff| | s sk / rust")
    for name, ms, mr, sp, d, a, b in table:
        progress(f"  {name:55s} {ms['average_error_per_colour']:.4f} / {mr['average_error_per_colour']:.4f} "
                 f"({sp['average_error_per_colour']:.4f}) | {ms['average_error_in_colours']:.4f} / "
                 f"{mr['average_error_in_colours']:.4f} | {ms['exact']:.3f} / {mr['exact']:.3f} | {d:.1e} | {a:.0f} / {b:.0f}")
    progress(f"cv: {total - bad} of {total} pass")
    return bad


if __name__ == "__main__":
    sys.exit(1 if check(sys.argv[1] if len(sys.argv) > 1 else None) else 0)
