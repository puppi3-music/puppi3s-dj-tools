"""check.py --steps train: crates/ml's training against scikit-learn 1.9.1 / scipy 1.17 (docs/RUST.md stage 6b).

Part 1, the exact pieces, each sklearn's bits or its exact indices:
- numpy's RandomState(seed): the MT19937 draws and shuffle;
- KFold and StratifiedKFold splits (shuffled and not; sizes, seeds and class mixes the app meets, incl. the colour
  counts of a ~470-track collection), and the errors sklearn raises;
- StandardScaler.fit (mean_, var_, scale_, n_samples_seen_), with constant, near-constant, offset and NaN columns;
- IsotonicRegression.fit (X_thresholds_, y_thresholds_, X_min_, X_max_): ties, near-ties under 1e-15, weights
  (zeros too), y_min/y_max, decreasing; the app's case (inner-CV predictions against colours 1..7);
- class_weight="balanced" per row.

Part 2, the decompositions (faer's rounding is not LAPACK's: within 1e-9 of the largest value, the choices exact):
- RidgeCV with the two alpha grids of colors._make, both gcv modes (gram when rows <= cols, else cov), 1-d and 2-d
  y: alpha_ the same, coef_, intercept_ and best_score_ within 1e-9;
- PCA(svd_solver="full").fit_transform: mean_, components_ (svd_flip's signs), singular_values_ and U*S within 1e-9;
- the kNN fit (rows kept) and both colour pipelines end to end: specs built from the Rust fits, predicted by
  MlModel on held-out rows, within 1e-9 of sklearn's predict.

Part 3, logistic regression (scipy 1.17's L-BFGS-B ported from its C code; sklearn's LinearModelLoss):
- the loss and gradient (multinomial and binary, with and without sample weights, l2 on and off, raw predictions
  in every branch of the binomial kernel) within 1e-12 of LinearModelLoss.loss_gradient;
- the optimiser alone, driven by sklearn's own loss and by Rosenbrock up to n = 1000 (long runs, maxiter stops,
  line-search failures and restarts, maxcor 1 and 3): bit for bit (x, f, nit, nfev, status) against scipy 1.17.1's
  own __lbfgsb.c built with a reference BLAS of the same algorithms (dsp/lbfgsb_ref: fetched once, sha256 checked).
  scipy's wheel links Accelerate, whose summation order is its own: against it the run counts as information only;
- the fits (_logistic_regression_path over the colour Cs, LogisticRegression(C=0.5, balanced) as the genre training
  runs it, LogisticRegressionCV as colors._make "classes"), gated on sklearn's own spread: at tol=1e-4 these fits
  are chaotic where rows < cols (sklearn against itself, with one BLAS thread or X one ulp off, moves coef_ by up
  to ~1e-2), so each case is rerun those two ways and Rust passes when coef_/intercept_ are within 3x that spread
  (at least 1e-9), its objective is no worse than sklearn's beyond the spread, n_iter is the same wherever sklearn
  reproduces itself to 1e-9, C_ is one sklearn picks, the fold scores differ by at most one test row more than
  sklearn's reruns do; and through MlModel, probabilities within the same band and a class different only on rows
  where sklearn's top two are within it.
"""

from __future__ import annotations

import json
import warnings

import numpy as np

PLANTS = ("train-bit", "train-index", "train-tol")
TOL = 1e-9


def _bits(a, b) -> bool:
    a, b = np.asarray(a, dtype=np.float64), np.asarray(b, dtype=np.float64)
    return a.shape == b.shape and a.view(np.uint64).tobytes() == b.view(np.uint64).tobytes()


def _f(b: bytes) -> np.ndarray:
    return np.frombuffer(b, dtype=np.float64)


class Plant:
    """One planted difference in the Rust side's first output of each kind."""

    def __init__(self, plant):
        self.plant, self.done = plant, set()

    def floats(self, kind, a):
        if self.plant == "train-bit" and kind not in self.done and np.asarray(a).size:
            self.done.add(kind)
            a = np.array(a, dtype=np.float64)
            a.flat[0] = np.nextafter(a.flat[0], np.inf)
        return a

    def tol(self, kind, a):
        """train-tol: the first value 1e-8 off (relative to the largest), past the 1e-9 the decompositions get."""
        a = np.array(a, dtype=np.float64)
        if self.plant == "train-tol" and kind not in self.done and a.size:
            self.done.add(kind)
            a.flat[0] += 1e-8 * max(1.0, np.abs(a).max())
        return a

    def splits(self, kind, s):
        if self.plant == "train-index" and kind not in self.done and s and len(s[0][1]) > 1:
            self.done.add(kind)
            (tr, te), *rest = s
            return [(tr, te[::-1]), *rest]
        return s


def _sk_splits(cv, X, y=None):
    return [(list(map(int, tr)), list(map(int, te))) for tr, te in cv.split(X, y)]


def _near(ref, got) -> tuple[bool, float]:
    """Within TOL of the largest |value| (at least 1); the error so scaled."""
    ref, got = np.asarray(ref, dtype=np.float64), np.asarray(got, dtype=np.float64)
    if ref.shape != got.shape:
        return False, np.inf
    if not ref.size:
        return True, 0.0
    e = float(np.abs(ref - got).max() / max(1.0, np.abs(ref).max()))
    return e <= TOL, e


def _features(rng, rows, cols, rank=12):
    """Correlated columns like the colour sets' (a few strong directions, noise, mixed scales and offsets)."""
    z = rng.normal(size=(rows, rank)) @ rng.normal(size=(rank, cols)) + 0.3 * rng.normal(size=(rows, cols))
    return z * rng.uniform(0.01, 50, cols) + rng.uniform(-100, 100, cols)


def _rs_raw(seed, n):
    return list(map(int, np.random.RandomState(seed)._bit_generator.random_raw(n)))


def check(plant: str | None) -> int:
    import track_analyzer_dsp as dsp
    from sklearn.isotonic import IsotonicRegression
    from sklearn.model_selection import KFold, StratifiedKFold
    from sklearn.preprocessing import StandardScaler
    from sklearn.utils.class_weight import compute_class_weight

    if not hasattr(dsp, "ml_kfold"):
        print("train: SKIPPED, this track_analyzer_dsp has no training (built before stage 6b)")
        return 1
    P = Plant(plant)
    rng = np.random.default_rng(66)
    results: dict[str, list[int]] = {}  # kind: [checked, bad]
    fails: list[str] = []

    def count(kind, ok, what):
        r = results.setdefault(kind, [0, 0])
        r[0] += 1
        if not ok:
            r[1] += 1
            if len(fails) < 30:
                fails.append(f"{kind}: {what}")

    # -- the generator and shuffle
    seeds = [0, 1, 2, 42, 2**31, 2**32 - 1, *map(int, rng.integers(0, 2**32, 6))]
    for s in seeds:
        got = dsp.ml_mt_u32(s, 1500)  # more than one 624-word refill
        count("mt19937", got == _rs_raw(s, 1500) and not (plant == "train-index" and s == 0), f"seed {s}")
        for n in (0, 1, 2, 3, 7, 100, 471, 2000):
            ref = np.arange(n)
            np.random.RandomState(s).shuffle(ref)
            got = dsp.ml_shuffle(s, n)
            if plant == "train-index" and s == 0 and n == 100:
                got = got[::-1]
            count("shuffle", got == ref.tolist(), f"seed {s}, n {n}")

    # -- KFold
    sizes = [*range(2, 41), 97, 100, 375, 469, 470, 471, 1000]
    for n in sizes:
        X = np.zeros((n, 1))
        for k in (2, 3, 4, 5, 10):
            if k > n:
                continue
            for shuffle, seed in ((False, None), (True, 0), (True, 1), (True, int(rng.integers(0, 2**32)))):
                ref = _sk_splits(KFold(k, shuffle=shuffle, random_state=seed), X)
                got = P.splits("kfold", [(list(a), list(b)) for a, b in dsp.ml_kfold(n, k, shuffle, seed)])
                count("kfold", got == ref, f"n {n}, k {k}, shuffle {shuffle}, seed {seed}")
    for n, k in ((3, 4), (1, 2), (5, 1)):  # errors both sides
        try:
            dsp.ml_kfold(n, k, False)
            ok = False
        except ValueError:
            ok = True
        count("kfold", ok, f"n {n}, k {k}: Rust should refuse")

    # -- StratifiedKFold
    colour = np.repeat(np.arange(1, 8), [112, 56, 87, 82, 47, 32, 53])
    label_sets = [colour, rng.permutation(colour), np.array(["b", "a", "c"] * 7 + ["a"] * 4)]
    for _ in range(40):
        k = int(rng.integers(2, 9))
        n = int(rng.integers(6, 300))
        p = rng.dirichlet(np.ones(k) * rng.uniform(0.3, 3))
        label_sets.append(rng.choice(k, size=n, p=p) * 3 + 5)  # codes not 0..k
    genres = np.array(["Techno"] * 40 + ["House"] * 25 + ["Acid"] * 4 + ["__other__"] * 300)
    label_sets += [genres, rng.permutation(genres)]
    for y in label_sets:
        codes = np.unique(y, return_inverse=True)[1].astype(int).tolist()
        X = np.zeros((len(y), 1))
        for k in (2, 3, 4, 5):
            for shuffle, seed in ((False, None), (True, 0), (True, 1), (True, int(rng.integers(0, 2**32)))):
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore")
                    try:
                        ref = _sk_splits(StratifiedKFold(k, shuffle=shuffle, random_state=seed), X, y)
                    except ValueError:
                        ref = None
                try:
                    got = P.splits("stratified", [(list(a), list(b)) for a, b in dsp.ml_stratified_kfold(codes, k, shuffle, seed)])
                except ValueError:
                    got = None
                count("stratified", got == ref, f"n {len(y)}, {len(set(codes))} classes, k {k}, shuffle {shuffle}, seed {seed}"
                      + (" (one side refused)" if (got is None) != (ref is None) else ""))
    for y in (np.array([0, 0, 1, 1]), np.array([0, 1, 2, 0, 1, 2])):  # every class smaller than k: both refuse
        try:
            dsp.ml_stratified_kfold(y.tolist(), 3, False)
            ok = False
        except ValueError:
            ok = True
        count("stratified", ok, f"{y.tolist()}, k 3: Rust should refuse")

    # -- StandardScaler.fit
    def scaler_case(X):
        sk = StandardScaler().fit(X)
        mean, var, scale, seen = (_f(b) for b in dsp.ml_scaler_fit(np.ascontiguousarray(X)))
        seen_ref = np.broadcast_to(np.asarray(sk.n_samples_seen_, dtype=np.float64), mean.shape)
        ok = all(_bits(a, b) for a, b in ((sk.mean_, mean), (sk.var_, var), (sk.scale_, P.floats("scaler", scale)),
                                          (seen_ref, seen)))
        count("scaler", ok, f"shape {X.shape}")

    for rows, cols in ((1, 1), (1, 5), (2, 3), (7, 1), (50, 1), (300, 1), (469, 2062), (375, 2062), (40, 128), (200, 9)):
        X = rng.normal(size=(rows, cols)) * rng.uniform(0.01, 100, cols) + rng.normal(size=cols) * 10
        scaler_case(X)
    X = rng.normal(size=(120, 8))
    X[:, 0] = 3.7  # constant
    X[:, 1] = 1e8 + rng.normal(size=120) * 1e-9  # near-constant on a big offset
    X[:, 2] = 0.0
    X[:, 3] = rng.integers(0, 3, 120)  # few values
    X[:, 4] = 1e-300 * rng.normal(size=120)
    scaler_case(X)
    Xn = rng.normal(size=(80, 6))
    Xn[rng.random((80, 6)) < 0.1] = np.nan
    Xn[:, 5] = np.nan
    Xn[0, 5] = 1.0
    scaler_case(Xn)

    # -- IsotonicRegression.fit
    def iso_case(x, y, w=None, **kw):
        sk = IsotonicRegression(out_of_bounds="clip", **kw).fit(x, y, sample_weight=w)
        inc = kw.get("increasing", True)
        xt, yt, xmin, xmax = dsp.ml_isotonic_fit(np.ascontiguousarray(x, dtype=np.float64), np.ascontiguousarray(y, dtype=np.float64),
                                                 None if w is None else np.ascontiguousarray(w, dtype=np.float64),
                                                 kw.get("y_min"), kw.get("y_max"), inc)
        ok = (_bits(sk.X_thresholds_, _f(xt)) and _bits(sk.y_thresholds_, P.floats("isotonic", _f(yt)))
              and _bits(sk.X_min_, xmin) and _bits(sk.X_max_, xmax))
        count("isotonic", ok, f"n {len(x)}, {kw}, weights {w is not None}")

    for n in (1, 2, 3, 5, 20, 100, 469, 2000):
        x = rng.normal(size=n)
        y = x + rng.normal(size=n) * 2
        iso_case(x, y)
        iso_case(x, y, increasing=False)
        iso_case(np.round(x, 1), np.round(y), rng.uniform(0.1, 3, n), y_min=-1, y_max=1.5)
        w = rng.uniform(0, 2, n)
        w[rng.random(n) < 0.2] = 0
        if (w > 0).any():
            iso_case(np.round(x * 3) / 3, y, w, y_min=0.0)
    # near-ties: closer than 1e-15 merges, at or past it does not
    base = rng.uniform(0, 1, 60)
    xs = np.concatenate([base, base + 4e-16, base + 1.2e-15, np.nextafter(base, 2)])
    iso_case(xs, rng.normal(size=len(xs)))
    iso_case(np.full(10, 2.5), np.arange(10.0))  # one x value
    iso_case(np.arange(10.0), np.full(10, 3.0))  # flat y
    # the app's calibrator: out-of-fold positions against colours 1..7
    for _ in range(6):
        yc = rng.permutation(colour)
        pos = yc + rng.normal(size=len(yc)) * 1.2
        iso_case(pos, yc, y_min=1, y_max=7)
        iso_case(np.round(pos, 2), yc, y_min=1, y_max=7)

    # -- class_weight="balanced"
    for y in label_sets:
        classes, codes = np.unique(y, return_inverse=True)
        ref = compute_class_weight("balanced", classes=classes, y=y)[codes]
        got = P.floats("balanced", dsp.ml_balanced_weights(codes.astype(int).tolist(), len(classes)))
        count("balanced", _bits(ref, got), f"n {len(y)}, {len(classes)} classes")

    # -- part 2: RidgeCV, PCA and kNN on faer
    if hasattr(dsp, "ml_ridge_cv_fit"):
        _part2(dsp, P, rng, count, plant)
    else:
        count("part 2", False, "this track_analyzer_dsp has no RidgeCV/PCA fit (built before stage 6b part 2)")
    if hasattr(dsp, "ml_logistic_cv_fit"):
        _part3(dsp, P, rng, count, plant)
    else:
        count("part 3", False, "this track_analyzer_dsp has no logistic fit (built before stage 6b part 3)")

    if hasattr(dsp, "ml_hgb_bins"):
        _part4_hgb(dsp, P, rng, count, plant)
    else:
        count("hgb", False, "this track_analyzer_dsp has no HistGradientBoosting training (built before stage 8)")

    bad = sum(r[1] for r in results.values())
    for f in fails:
        print("  DIFF", f)
    print("train: " + ", ".join(f"{k} {c - b}/{c}" for k, (c, b) in results.items())
          + (" — all match (identical; within 1e-9 for the decompositions; the logistic fits within sklearn's own spread)" if not bad else f" — {bad} different"))
    return bad


def _part2(dsp, P, rng, count, plant) -> None:
    from sklearn.preprocessing import StandardScaler
    from sklearn.decomposition import PCA
    from sklearn.linear_model import RidgeCV
    from sklearn.neighbors import KNeighborsRegressor
    from sklearn.pipeline import make_pipeline

    from dj_track_analyzer import ml as appml
    from dj_track_analyzer.colors import BlockWeights

    worst: dict[str, float] = {}

    def near(kind, ref, got, what):
        ok, e = _near(ref, P.tol(kind, got))
        worst[kind] = max(worst.get(kind, 0.0), e)
        count(kind, ok, f"{what}: error {e:.2e}")

    grids = [np.logspace(-1, 5, 25), np.logspace(0, 5, 11)]
    shapes = [(469, 2062), (469, 600), (120, 300), (60, 60), (12, 40), (469, 200), (469, 31), (300, 12), (2000, 5)]
    for rows, cols in shapes:
        X = _features(rng, rows, cols)
        Xs = StandardScaler().fit_transform(X)
        w = np.where(rng.random(cols) < 0.3, 1.0, 0.4)
        signal = Xs[:, :5] @ rng.normal(size=5)
        targets = [np.clip(np.round(4 + signal / max(1e-9, signal.std()) * 1.5), 1, 7),  # colours 1..7
                   signal + rng.normal(size=rows), np.column_stack([signal, -signal, rng.normal(size=rows)])]
        for gi, alphas in enumerate(grids):
            Xin = Xs * w if gi == 0 else Xs
            for y in targets:
                what = f"{rows}x{cols}, grid {gi}, y{'2' if y.ndim == 2 else '1'}"
                ref = RidgeCV(alphas=alphas).fit(Xin, y)
                a, coef, icpt, score, mode = dsp.ml_ridge_cv_fit(Xin, np.ascontiguousarray(y.reshape(rows, -1)),
                                                                list(map(float, alphas)))
                count("ridge mode", mode == ("gram" if rows <= cols else "cov"), what)
                count("ridge alpha", a == ref.alpha_ and not (plant == "train-index" and rows == 60), f"{what}: {a} vs {ref.alpha_}")
                near("ridge coef", np.ravel(ref.coef_), _f(coef), what)
                near("ridge intercept", np.ravel(ref.intercept_), _f(icpt), what)
                near("ridge score", ref.best_score_, score, what)

    for rows, cols, k in [(469, 2062, 32), (469, 300, 32), (469, 31, 31), (100, 40, 32), (40, 100, 32), (40, 100, 39),
                          (300, 8, 1), (469, 2062, 1)]:
        X = StandardScaler().fit_transform(_features(rng, rows, cols))
        ref = PCA(n_components=k, svd_solver="full")
        T = ref.fit_transform(X)
        mean, comp, sv, tr = (_f(b) for b in dsp.ml_pca_fit(X, k))
        what = f"{rows}x{cols}, k {k}"
        count("pca mean", _bits(ref.mean_, P.floats("pca mean", mean)), what)
        near("pca components", ref.components_, comp.reshape(k, cols), what)
        near("pca singular", ref.singular_values_, sv, what)
        near("pca transform", T, tr.reshape(rows, k), what)

    # both colour pipelines end to end: Rust's fits in the spec, MlModel's predict against sklearn's
    for rows, cols in [(469, 2062), (469, 400), (469, 60)]:
        X = _features(rng, rows + 80, cols)
        Xtr, Xte = X[:rows], X[rows:]
        y = np.clip(np.round(4 + StandardScaler().fit_transform(Xtr)[:, :4].sum(1)), 1, 7)
        w = np.where(np.arange(cols) % 3 == 0, 1.0, 0.4)
        for name, pipe in [("ridge+weights", make_pipeline(StandardScaler(), BlockWeights(w), RidgeCV(alphas=grids[0]))),
                           ("ridge", make_pipeline(StandardScaler(), RidgeCV(alphas=grids[1]))),
                           ("knn", make_pipeline(StandardScaler(), PCA(n_components=32, svd_solver="full", random_state=0),
                                                 KNeighborsRegressor(n_neighbors=15, weights="distance")))]:
            pipe.fit(Xtr, y)
            spec = appml.spec(pipe)
            inner = pipe[0].transform(Xtr)  # what the fit handed on (fit_transform gives the same bits)
            for step in pipe[1:-1] if name != "knn" else ():
                inner = step.transform(inner)
            what = f"{name} {rows}x{cols}"
            if name == "knn":
                mean, comp, _, tr = (_f(b) for b in dsp.ml_pca_fit(inner, 32))
                fx, fy = (_f(b) for b in dsp.ml_knn_fit(np.ascontiguousarray(tr.reshape(rows, 32)), y, 15))
                count("knn fit", _bits(fy, y) and fx.size == rows * 32, what)
                near("knn fit_X", pipe[-1]._fit_X, fx.reshape(rows, 32), what)
                spec["steps"][1].update(mean=mean.tolist(), components=comp.reshape(32, cols).tolist())
                spec["steps"][2].update(fit_x=fx.reshape(rows, 32).tolist())
            else:
                a, coef, icpt, _, _ = dsp.ml_ridge_cv_fit(np.ascontiguousarray(inner), y.reshape(rows, 1),
                                                          list(map(float, pipe[-1].alphas)))
                count("ridge alpha", a == pipe[-1].alpha_, what)
                spec["steps"][-1].update(coef=_f(coef).tolist(), intercept=float(_f(icpt)[0]))
            got = _f(dsp.MlModel(json.dumps(spec)).predict(np.ascontiguousarray(Xte)))
            near("pipeline predict", pipe.predict(Xte), got, what)
    print("train: worst scaled errors " + ", ".join(f"{k} {v:.1e}" for k, v in worst.items()))



def _part3(dsp, P, rng, count, plant) -> None:
    from scipy import optimize
    from sklearn._loss.loss import HalfBinomialLoss, HalfMultinomialLoss
    from sklearn.linear_model import LogisticRegression, LogisticRegressionCV
    from sklearn.linear_model._linear_loss import LinearModelLoss
    from sklearn.linear_model._logistic import _logistic_regression_path
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler
    from sklearn.utils.class_weight import compute_class_weight
    from threadpoolctl import threadpool_limits

    from dj_track_analyzer import ml as appml

    worst: dict[str, float] = {}
    CS = [0.003, 0.01, 0.03, 0.1]  # colors._make "classes"

    def rel(a, b):
        a, b = np.asarray(a, dtype=np.float64), np.asarray(b, dtype=np.float64)
        return float(np.abs(a - b).max() / max(1.0, np.abs(a).max())) if a.size else 0.0

    def tight(kind, ref, got, what, tol):
        e = rel(ref, P.tol(kind, got))
        worst[kind] = max(worst.get(kind, 0.0), e)
        count(kind, e <= tol, f"{what}: error {e:.2e}")

    def lml(k):
        return LinearModelLoss(HalfBinomialLoss() if k == 2 else HalfMultinomialLoss(n_classes=k), fit_intercept=True)

    def target(y, k):
        return (y == 1).astype(np.float64) if k == 2 else y.astype(np.float64)

    def case(rows, cols, k, extra=0):
        X = _features(rng, rows + extra, cols)
        Xs = StandardScaler().fit(X[:rows])
        q = min(6, cols)
        sig = Xs.transform(X)[:, :q] @ rng.normal(size=q) + rng.normal(size=rows + extra)
        cuts = np.quantile(sig[:rows], np.linspace(0, 1, k + 1)[1:-1])
        return X, np.digitize(sig, cuts).astype(int)

    def nudge(X):
        return np.nextafter(X, np.where(np.random.default_rng(1).random(X.shape) < 0.5, np.inf, -np.inf))

    # -- the loss and gradient
    for rows, cols, k in [(469, 2062, 7), (469, 600, 7), (300, 400, 2), (1200, 1280, 4), (60, 5, 3), (40, 3, 2),
                          (200, 30, 2), (9, 4, 3)]:
        X, y = case(rows, cols, k)
        X = np.ascontiguousarray(StandardScaler().fit_transform(X))
        nw = cols + 1 if k == 2 else k * (cols + 1)
        for sw in (None, compute_class_weight("balanced", classes=np.arange(k), y=y)[y]):
            for scale in (0.0, 0.01, 3.0):  # 3.0 drives raw predictions past -37, -2 and 18
                coef = rng.normal(size=nw) * scale
                for l2 in (0.0, 1e-3):
                    rf, rg = lml(k).loss_gradient(coef, X, target(y, k), sw, l2)
                    gf, gg = dsp.ml_logistic_loss(X, y.tolist(), k, coef.tolist(), l2,
                                                  None if sw is None else sw.tolist())
                    what = f"{rows}x{cols} k{k}, sw {sw is not None}, scale {scale}, l2 {l2}"
                    tight("logistic loss", rf, gf, what, 1e-12)
                    tight("logistic gradient", rg, _f(gg), what, 1e-12)

    # -- the optimiser alone: bit for bit against scipy's own C built with the reference BLAS (dsp/lbfgsb_ref);
    #    against scipy's wheel (Accelerate's BLAS) for information
    try:
        from lbfgsb_ref import build as cref
        cref.library()
    except Exception as e:  # noqa: BLE001
        cref = None
        count("lbfgsb vs scipy C", False, f"could not build scipy's L-BFGS-B C code: {e}")
    wheel = [0, 0, 0.0]  # runs, same iterations, worst x

    def opt_case(fun, x0, what, **o):
        x, fv, nit, nfev, st = dsp.ml_lbfgsb(lambda b: (lambda r: (float(r[0]), list(map(float, r[1]))))(fun(_f(b))),
                                             list(map(float, x0)), **o)
        x = P.floats("lbfgsb x", _f(x))
        if plant == "train-index" and "lbfgsb nit" not in P.done:
            P.done.add("lbfgsb nit")
            nit += 1
        if cref is not None:
            cx, cf, cn, cfe, cs = cref.minimize(fun, x0, **o)
            count("lbfgsb vs scipy C", (nit, nfev, st) == (cn, cfe, cs) and _bits(cx, x) and _bits(cf, fv),
                  f"{what}: nit {nit}/{cn}, nfev {nfev}/{cfe}, status {st}/{cs}, x error {rel(cx, x):.1e}")
        ref = optimize.minimize(fun, x0, method="L-BFGS-B", jac=True, options=o)
        wheel[0] += 1
        wheel[1] += (nit, nfev, st) == (ref.nit, ref.nfev, ref.status)
        wheel[2] = max(wheel[2], rel(ref.x, x))

    for rows, cols, k, C in [(469, 2062, 7, 0.01), (469, 600, 7, 0.1), (300, 400, 2, 0.03), (700, 1280, 4, 0.5)]:
        X, y = case(rows, cols, k)
        X = np.ascontiguousarray(StandardScaler().fit_transform(X))
        sw = compute_class_weight("balanced", classes=np.arange(k), y=y)[y]
        L, t, l2 = lml(k), target(y, k), 1.0 / (C * sw.sum())
        nw = cols + 1 if k == 2 else k * (cols + 1)
        opt_case(lambda w: L.loss_gradient(w, X, t, sw, l2), np.zeros(nw), f"sk {rows}x{cols} k{k} C {C}",
                 maxiter=3000, maxls=50, gtol=1e-4, ftol=64 * np.finfo(float).eps)

    def rosen(x):
        f = float(np.sum(100.0 * (x[1:] - x[:-1] ** 2) ** 2 + (1 - x[:-1]) ** 2))
        g = np.zeros_like(x)
        g[:-1] = -400 * x[:-1] * (x[1:] - x[:-1] ** 2) - 2 * (1 - x[:-1])
        g[1:] += 200 * (x[1:] - x[:-1] ** 2)
        return f, g

    for n in (2, 10, 100, 1000):
        x0 = np.linspace(-1.2, 1.0, n)
        opt_case(rosen, x0, f"rosenbrock {n}")
        opt_case(rosen, x0, f"rosenbrock {n}, maxiter 5", maxiter=5)
        opt_case(rosen, x0, f"rosenbrock {n}, maxcor 3, maxls 2", maxcor=3, maxls=2)
        opt_case(rosen, x0, f"rosenbrock {n}, maxcor 1", maxcor=1)
        opt_case(rosen, 3 * x0, f"rosenbrock {n}, far, tight", maxls=50, gtol=1e-8, ftol=64 * np.finfo(float).eps)
    print(f"train part 3: L-BFGS-B against scipy's wheel (its own BLAS, for information): the same iterations in "
          f"{wheel[1]}/{wheel[0]} runs, worst x {wheel[2]:.1e}")

    # -- the fits, against sklearn's own spread
    def band(kind, ref, got, alts, what):
        s = max(rel(ref, a) for a in alts)
        e = rel(ref, P.tol(kind, got))
        lim = max(TOL, 3 * s)
        worst[kind + " (x spread)"] = max(worst.get(kind + " (x spread)", 0.0), e / max(TOL, s))
        count(kind, e <= lim, f"{what}: error {e:.2e}, sklearn's own spread {s:.2e}")
        return s

    def objective(kind, fref, fgot, falts, what):
        fs = max(abs(a - fref) for a in falts)
        ok = fgot <= fref + max(3 * fs, 1e-12 * abs(fref))
        count(kind, ok, f"{what}: f {fgot!r} vs sklearn {fref!r} (own spread {fs:.1e})")

    def f_at(X, y, k, sw, C, w):
        return float(lml(k).loss(w, X, target(y, k), sw, 1.0 / (C * sw.sum())))

    def sk_runs(fn, X):
        """sklearn's result, then the same with one BLAS thread and with X one ulp off."""
        ref = fn(X)
        with threadpool_limits(1):
            one = fn(X)
        return ref, [one, fn(nudge(X))]

    # the path over the colour Cs (warm starts), and the genre LogisticRegression
    for rows, cols, k in [(469, 2062, 7), (469, 600, 7), (1200, 1280, 4), (300, 400, 2)]:
        X, y = case(rows, cols, k)
        X = np.ascontiguousarray(StandardScaler().fit_transform(X))
        sw = compute_class_weight("balanced", classes=np.arange(k), y=y)[y]

        def skp(XX):
            c, _, it = _logistic_regression_path(XX, y, classes=np.arange(k), Cs=CS, solver="lbfgs", tol=1e-4,
                                                 max_iter=3000, sample_weight=sw.copy(), check_input=False)
            return [np.ravel(w, order="F") for w in c], list(map(int, it))

        (rw, rit), alts = sk_runs(skp, X)
        got = dsp.ml_logistic_path(X, y.tolist(), k, CS, 1e-4, 3000, sw.tolist())
        for i, C in enumerate(CS):
            what = f"path {rows}x{cols} k{k} C {C}"
            gw = _f(got[i][0])
            s = band("logistic path coef", rw[i], gw, [a[0][i] for a in alts], what)
            objective("logistic path objective", f_at(X, y, k, sw, C, rw[i]), f_at(X, y, k, sw, C, gw),
                      [f_at(X, y, k, sw, C, a[0][i]) for a in alts], what)
            if s <= TOL:
                count("logistic n_iter (reproducible)", got[i][1] == rit[i], f"{what}: {got[i][1]} vs {rit[i]}")

    def proba_gate(what, pipe_ref, alts_proba, spec, Xte):
        pr = pipe_ref.predict_proba(Xte)
        sp = max(rel(pr, a) for a in alts_proba)
        lim = max(TOL, 3 * sp)
        m = dsp.MlModel(json.dumps(spec))
        gp = _f(m.predict_proba(np.ascontiguousarray(Xte))).reshape(pr.shape)
        band("logistic proba", pr, gp, alts_proba, what)
        gc = _f(m.predict(np.ascontiguousarray(Xte))).astype(int)
        top2 = np.sort(pr, axis=1)[:, -2:]
        close = (top2[:, 1] - top2[:, 0]) <= 2 * lim
        rc = np.argmax(pr, axis=1)
        count("logistic predict", bool(np.all((gc == rc) | close)), f"{what}: {int((gc != rc).sum())} rows differ, "
              f"{int(close.sum())} within the band")

    # LogisticRegression(C=0.5, max_iter=5000, class_weight="balanced"), as analysis.train fits the genres
    for rows, cols, k in [(700, 1280, 4), (400, 1280, 2), (1500, 1280, 6)]:
        X, y = case(rows, cols, k, extra=80)
        Xtr, ytr, Xte = X[:rows], y[:rows], X[rows:]

        def skl(XX):
            return make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, class_weight="balanced")).fit(XX, ytr)

        ref, alts = sk_runs(skl, Xtr)
        inner = np.ascontiguousarray(ref[0].transform(Xtr))
        coef, icpt, nit = dsp.ml_logistic_fit(inner, ytr.tolist(), k, 0.5, 1e-4, 5000, True)
        what = f"LR {rows}x{cols} k{k}"
        lr = ref[-1]
        s = band("logistic coef", lr.coef_, _f(coef).reshape(lr.coef_.shape), [a[-1].coef_ for a in alts], what)
        band("logistic intercept", lr.intercept_, _f(icpt), [a[-1].intercept_ for a in alts], what)
        if s <= TOL:
            count("logistic n_iter (reproducible)", nit == int(lr.n_iter_[0]), f"{what}: {nit} vs {lr.n_iter_[0]}")
        spec = appml.spec(ref)
        spec["steps"][-1].update(coef=_f(coef).reshape(lr.coef_.shape).tolist(), intercept=_f(icpt).tolist())
        proba_gate(what, ref, [a.predict_proba(Xte) for a in alts], spec, Xte)

    # LogisticRegressionCV as colors._make "classes" (colours 1..7, the classes' own labels)
    for rows, cols, k in [(469, 2062, 7), (469, 600, 7), (300, 200, 2)]:
        X, y = case(rows, cols, k, extra=80)
        y = y + 1
        Xtr, ytr, Xte = X[:rows], y[:rows], X[rows:]

        def skc(XX):
            with warnings.catch_warnings():
                warnings.simplefilter("ignore")
                return make_pipeline(StandardScaler(), LogisticRegressionCV(
                    Cs=CS, cv=3, max_iter=3000, class_weight="balanced", n_jobs=-1)).fit(XX, ytr)

        ref, alts = sk_runs(skc, Xtr)
        lr = ref[-1]
        inner = np.ascontiguousarray(ref[0].transform(Xtr))
        codes = np.searchsorted(lr.classes_, ytr)
        C, coef, icpt, scores, nits, nit = dsp.ml_logistic_cv_fit(inner, codes.tolist(), k, CS, 3, 1e-4, 3000, True)
        what = f"LRCV {rows}x{cols} k{k}"
        picks = {float(lr.C_[0])} | {float(a[-1].C_[0]) for a in alts}
        count("logistic C_", C in picks and not (plant == "train-index" and cols == 600),
              f"{what}: {C} vs sklearn's {sorted(picks)}")
        key = lr.classes_[-1] if k > 2 else lr.classes_[1]
        rs = np.asarray(lr.scores_[key])
        gs = np.asarray(scores).reshape(rs.shape)
        own = max(float(np.abs(np.asarray(a[-1].scores_[key]) - rs).max()) for a in alts)
        one_row = 1.0 / (rows // 3)
        count("logistic fold scores", float(np.abs(gs - rs).max()) <= own + one_row + 1e-12,
              f"{what}: max diff {np.abs(gs - rs).max():.4f}, sklearn's own {own:.4f}")
        if C == float(lr.C_[0]):
            band("logistic coef", lr.coef_, _f(coef).reshape(lr.coef_.shape), [a[-1].coef_ for a in alts], what)
            band("logistic intercept", lr.intercept_, _f(icpt), [a[-1].intercept_ for a in alts], what)
            spec = appml.spec(ref)
            spec["steps"][-1].update(coef=_f(coef).reshape(lr.coef_.shape).tolist(), intercept=_f(icpt).tolist())
            proba_gate(what, ref, [a.predict_proba(Xte) for a in alts], spec, Xte)
    print("train part 3: worst " + ", ".join(f"{k} {v:.1e}" for k, v in worst.items()))


def _cue_rows():
    """cues.train's rows without measuring: (X, cue labels, loop labels, length X, length y), or None."""
    from collections import Counter  # noqa: F401
    from pathlib import Path

    from dj_track_analyzer import cues

    try:
        g = cues.grids(None)
    except (Exception, SystemExit) as e:  # no Traktor collection here
        print(f"train part 4: no real cue rows ({e})")
        return None
    tracks = [(p, d) for p, d in cues._one_path_each(g) if sum(c["type"] == "cue" for c in d["cues"]) >= cues.MIN_CUES]
    Xs, ycs, yls, LX, Ly, grp, Lgrp = [], [], [], [], [], [], []
    for p, d in tracks:
        hit = cues.bars_get(Path(p), d["bpm"], d["grid_ms"])
        if hit is None or len(hit[0]) < 24:
            continue
        X, _info = cues.features(hit[0], hit[1], d["grid_ms"])
        yc, yl, _lens = cues.labels(hit[0], d["bpm"], d["cues"])
        grp.append(np.full(len(yc), len(Xs))), Xs.append(X), ycs.append(yc), yls.append(yl)
        starts, bpm, F = hit[0], d["bpm"], hit[1]
        for c in d["cues"]:  # as cues.train_lengths
            if c["type"] != "loop" or not c.get("bars") or round(c["bars"]) not in cues.LOOP_LENGTHS:
                continue
            t = c["ms"] / 1000
            i = int(np.argmin(np.abs(starts - t)))
            if abs(starts[i] - t) <= 60 / bpm * 1.01:
                LX.append(cues.length_features(F, [i], bpm)[0])
                Ly.append(round(c["bars"]))
                Lgrp.append(len(Xs) - 1)
    if not Xs:
        return None
    return (np.vstack(Xs), np.concatenate(ycs), np.concatenate(yls), np.array(LX), np.array(Ly), len(Xs),
            np.concatenate(grp), np.array(Lgrp, dtype=int))


def _part4_hgb(dsp, P, rng, count, plant) -> None:
    from sklearn._loss.loss import HalfBinomialLoss, HalfMultinomialLoss
    from sklearn.ensemble import HistGradientBoostingClassifier
    from sklearn.ensemble._hist_gradient_boosting.binning import _BinMapper

    planted = set()

    def once(kind):
        if plant and kind not in planted:
            planted.add(kind)
            return True
        return False

    # -- the seeds, against what a fitted HGB keeps
    Xs, ys = rng.normal(size=(40, 2)), np.arange(40) % 2
    for rs in [0, 1, 42, 2**31, 2**32 - 1]:
        m = HistGradientBoostingClassifier(max_iter=1, random_state=rs).fit(Xs, ys)
        r = np.random.RandomState(rs)
        want = (int(m._random_seed), int(r.randint(np.iinfo(np.uint32).max, dtype="u8")))
        want = (want[0], int(r.randint(np.iinfo(np.uint32).max, dtype="u8")))
        got = tuple(map(int, dsp.ml_hgb_seeds(rs)))
        if plant == "train-index" and once("hgb seeds"):
            got = (got[0] + 1, got[1])
        count("hgb seeds", got == want, f"random_state {rs}: {got} vs sklearn's {want}")

    # -- binning
    def bins_case(X, what, n_bins=256, subsample=int(2e5), seed=0):
        X = np.ascontiguousarray(X, dtype=np.float64)
        ref = _BinMapper(n_bins=n_bins, subsample=subsample, random_state=seed).fit(X)
        rb = ref.transform(X)
        th, nnm, binned = dsp.ml_hgb_bins(X, n_bins, subsample, seed)
        th = [P.floats("hgb bin edges", _f(t)) for t in th]
        # bits, but -0.0 and 0.0 as one value (+ 0.0): numpy's sort leaves equal zeros in its own order, and an
        # edge of either sign bins and predicts every value the same (v <= edge)
        same = lambda a, b: _bits(np.asarray(a) + 0.0, np.asarray(b) + 0.0)  # noqa: E731
        ok = len(th) == len(ref.bin_thresholds_) and all(same(a, b) for a, b in zip(ref.bin_thresholds_, th))
        bad_f = next((f for f, (a, b) in enumerate(zip(ref.bin_thresholds_, th)) if not same(a, b)), None)
        count("hgb bin edges", ok, f"{what}: feature {bad_f} differs")
        count("hgb bins used", list(map(int, ref.n_bins_non_missing_)) == list(nnm), f"{what}: n_bins_non_missing_")
        got = np.frombuffer(binned, dtype=np.uint8).reshape(X.shape[::-1]).T
        if plant == "train-index" and once("hgb binned X"):
            got = got.copy()
            got.flat[0] ^= 1
        n_bad = int((got != rb).sum())
        count("hgb binned X", n_bad == 0, f"{what}: {n_bad} values in another bin")

    n = 3000
    many = rng.normal(size=n) * 1e3
    cols = {
        "normal": many,
        "few distinct": rng.integers(0, 20, n).astype(float),
        "exactly 255 distinct": np.resize(np.arange(255.0), n),
        "256 distinct": np.resize(np.arange(256.0), n),
        "heavy ties": np.where(rng.random(n) < 0.7, 1.5, rng.normal(size=n)),
        "NaN 20%": np.where(rng.random(n) < 0.2, np.nan, many),
        "inf and -inf": np.where(rng.random(n) < 0.05, np.inf, np.where(rng.random(n) < 0.05, -np.inf, many)),
        "-0.0 and 0.0": rng.choice([-0.0, 0.0, 1.0, -1.0], n),
        "past 1e300": np.where(rng.random(n) < 0.3, 1e305, many),
        "constant": np.full(n, 7.0),
        "one value, rest NaN": np.where(np.arange(n) == 5, 2.0, np.nan),
        "float32 values": rng.normal(size=n).astype(np.float32).astype(float),
        "tiny steps": 1.0 + np.arange(n) * 1e-16,
        "discrete 0..2": rng.integers(0, 3, n).astype(float),
    }
    bins_case(np.column_stack(list(cols.values())), "fixtures " + ", ".join(cols))
    for k, v in cols.items():
        bins_case(v[:, None], f"fixture {k}")
        bins_case(v[:, None], f"fixture {k}, n_bins 3", n_bins=3)
        bins_case(v[:37, None], f"fixture {k}, 37 rows", n_bins=17)
    big = np.column_stack([many, cols["heavy ties"], cols["NaN 20%"]])
    for sub, seed in [(1000, 0), (500, 2**31 + 7), (2999, 12345)]:
        bins_case(big, f"subsample {sub} of {n}, seed {seed}", subsample=sub, seed=seed)
    huge = rng.normal(size=(200_001 + 4321, 2))
    bins_case(huge, "the default subsample (204321 rows > 2e5)", seed=int(dsp.ml_hgb_seeds(0)[0]))

    # -- the losses
    def loss_case(y, raw, k, what):
        y = np.ascontiguousarray(y, dtype=np.float64)
        raw = np.ascontiguousarray(raw, dtype=np.float64).reshape(len(y), -1)
        loss = HalfBinomialLoss() if k == 2 else HalfMultinomialLoss(n_classes=k)
        base = np.atleast_1d(loss.fit_intercept_only(y)).reshape(-1)
        rr = raw[:, 0] if k == 2 else np.asfortranarray(raw)
        g = np.empty(rr.shape, dtype=np.float32, order="F")
        h = np.empty(rr.shape, dtype=np.float32, order="F")
        loss.gradient_hessian(y_true=y, raw_prediction=rr, sample_weight=None, gradient_out=g, hessian_out=h)
        gb, gg, gh = dsp.ml_hgb_loss(y, raw, k)
        gb = P.floats("hgb baseline", _f(gb))
        gg = np.frombuffer(gg, dtype=np.float32).reshape(raw.shape)
        gh = np.frombuffer(gh, dtype=np.float32).reshape(raw.shape)
        if plant == "train-bit" and once("hgb gradient"):
            gg = gg.copy()
            gg.flat[0] = np.nextafter(gg.flat[0], np.float32(np.inf))
        count("hgb baseline", _bits(base, gb), f"{what}: {gb} vs sklearn's {base}")
        for kind, a, b in (("hgb gradient", g.reshape(raw.shape), gg), ("hgb hessian", h.reshape(raw.shape), gh)):
            nb = int((a.view(np.uint32) != b.view(np.uint32)).sum())
            count(kind, nb == 0, f"{what}: {nb} of {a.size} differ")

    branches = np.concatenate([np.linspace(-60, 60, 2001), [-37, -37 + 1e-12, -36.9999, -2, 18, 0, -0.0, 1e-300,
                                                            -700, 700]])
    for p1 in (0.5, 0.03, 0.97, 1e-4):
        y = (rng.random(len(branches)) < p1).astype(float)
        loss_case(y, branches, 2, f"binomial, {p1:g} positive, raw -60..60")
    loss_case(np.r_[1.0, np.zeros(9999)], rng.normal(size=10000) * 5, 2, "binomial, one positive in 10000")
    loss_case(np.zeros(50), np.zeros(50), 2, "binomial, no positive (clipped)")
    loss_case(np.ones(50), np.zeros(50), 2, "binomial, all positive (clipped)")
    for k in (3, 4, 7):
        for mix in ("even", "skewed", "one row"):
            m = 3000
            if mix == "even":
                y = rng.integers(0, k, m)
            elif mix == "skewed":
                y = np.minimum(rng.geometric(0.6, m) - 1, k - 1)
            else:
                y = np.r_[np.arange(k), np.zeros(m - k, int)]
            raw = rng.normal(size=(m, k)) * rng.choice([0.1, 3, 30, 300], (m, 1))
            loss_case(y.astype(float), raw, k, f"multinomial k{k}, {mix}")
            base = np.atleast_1d(HalfMultinomialLoss(n_classes=k).fit_intercept_only(y.astype(float)))
            loss_case(y.astype(float), np.tile(base, (m, 1)), k, f"multinomial k{k}, {mix}, at the baseline")
    raw = np.zeros((20, 4))
    raw[:, 2] = np.inf
    loss_case(np.arange(20) % 4, np.where(np.arange(80).reshape(20, 4) % 5 == 0, -1e300, raw), 4,
              "multinomial, ties and -1e300")

    # -- the splits: early stopping's validation part, the cue and loop-length CV folds
    if hasattr(dsp, "ml_group_kfold"):
        _part4_folds(dsp, rng, count, once, plant, None)
    else:
        count("hgb folds", False, "this track_analyzer_dsp has no group folds (built before stage 8 part 3)")
    # -- the trees and the boosting loop, early stopping off and on
    if hasattr(dsp, "ml_hgb_fit"):
        _part4_trees(dsp, rng, count, once, plant, None)
    else:
        count("hgb trees", False, "this track_analyzer_dsp has no HGB tree builder (built before stage 8 part 2)")

    # -- the real cue rows
    real = _cue_rows()
    if real is None:
        return
    X, yc, yl, LX, Ly, ntr, _grp, _lgrp = real
    from collections import Counter
    from sklearn.model_selection import GroupKFold  # noqa: F401

    lc = Counter(Ly.tolist())
    print(f"train part 4: {ntr} tracks, {len(X)} cue rows x {X.shape[1]} ({X.dtype}), {int(yc.sum())} cue points, "
          f"{int(yl.sum())} loops; {len(Ly)} loop lengths {dict(sorted(lc.items()))}")
    print(f"train part 4: early_stopping='auto' is {'ON' if len(X) > 10_000 else 'off'} for the cue and loop models "
          f"({len(X)} rows, ~{len(X) * 4 // 5} per CV fold), {'ON' if len(Ly) > 10_000 else 'off'} for the length "
          f"model ({len(Ly)}); the 2e5-row binning subsample is {'ON' if len(X) > 2e5 else 'off'}")
    seed = int(dsp.ml_hgb_seeds(0)[0])
    bins_case(X, f"real cue rows {X.shape}", seed=seed)
    if len(Ly):
        bins_case(LX, f"real loop-length rows {LX.shape}", seed=seed)
    for name, y in (("cue", yc), ("loop", yl)):
        y = y.astype(float)
        b = float(np.atleast_1d(HalfBinomialLoss().fit_intercept_only(y))[0])
        loss_case(y, np.full(len(y), b), 2, f"real {name} labels at the baseline")
        loss_case(y, b + rng.normal(size=len(y)) * 3, 2, f"real {name} labels, raw spread")
    if len(lc) >= 2:
        classes = np.array(sorted(lc))
        yy = np.searchsorted(classes, Ly).astype(float)
        k = len(classes)
        base = np.atleast_1d(HalfBinomialLoss().fit_intercept_only(yy)) if k == 2 else \
            HalfMultinomialLoss(n_classes=k).fit_intercept_only(yy)
        loss_case(yy, np.tile(base, (len(yy), 1)), k, f"real loop lengths ({k} classes) at the baseline")
        loss_case(yy, np.tile(base, (len(yy), 1)) + rng.normal(size=(len(yy), base.size)), k,
                  f"real loop lengths ({k} classes), raw spread")
    if hasattr(dsp, "ml_group_kfold"):
        _part4_folds(dsp, rng, count, once, plant, real)
    if hasattr(dsp, "ml_hgb_fit"):
        _part4_trees(dsp, rng, count, once, plant, real)
    if hasattr(dsp, "ml_hgb_fit"):
        _part4_train(count, once, plant)


# sklearn's predictor-node fields, by the names of the spec ml_hgb_fit returns
_NODE_FIELDS = (("feature", "feature_idx"), ("threshold", "num_threshold"), ("missing_left", "missing_go_to_left"),
                ("left", "left"), ("right", "right"), ("leaf", "is_leaf"), ("value", "value"), ("count", "count"),
                ("depth", "depth"), ("gain", "gain"), ("bin_threshold", "bin_threshold"))

# cues.py's _model() and _length_model() (early_stopping is sklearn's "auto" in both)
CUE_HGB = dict(max_iter=300, learning_rate=0.05, max_leaf_nodes=31, l2_regularization=1.0, random_state=0)
LENGTH_HGB = dict(max_depth=3, max_iter=100, learning_rate=0.05, random_state=0)


def _part4_train(count, once, plant) -> None:
    """The app's trainer, cues.train (its CV folds, cue and loop models, train_lengths), run twice on the real rows:
    fitted in Rust as the app runs it and with sklearn=True. The two saved bundles' JSON must be the same text
    (models, metrics, out-of-fold scores, everything but trained_at), and the reports the same. Measures nothing
    (the bars come from the cache) and saves into a temporary folder."""
    import json
    import tempfile
    import time
    from pathlib import Path
    from unittest import mock

    from dj_track_analyzer import cues

    try:
        cues.grids(None)
    except (Exception, SystemExit) as e:
        print(f"train part 4: no cue trainer run ({e})")
        return
    runs = {}
    with tempfile.TemporaryDirectory() as tmp:
        for name, sk in (("sklearn", True), ("Rust", False)):
            path = Path(tmp) / name / "my_cues.json"
            path.parent.mkdir()
            t0 = time.perf_counter()
            with mock.patch.object(cues, "MODEL", path), mock.patch.object(cues, "measure", lambda *a, **k: {}):
                cues._bundle.clear()
                out = cues.train(None, progress=lambda *_: None, sklearn=sk)
                cues._bundle.clear()
            d = json.loads(path.read_text(encoding="utf-8"))
            d["bundle"].pop("trained_at")
            out.pop("saved_to")
            runs[name] = (d, out, time.perf_counter() - t0)
    (dr, outr, tr), (ds, outs, ts) = runs["Rust"], runs["sklearn"]
    if plant == "train-bit" and once("cues.train model"):
        v = dr["bundle"]["cue_model"]["__model__"]["trees"][-1][0]["value"]
        v[-1] = float(np.nextafter(v[-1], np.inf))
    bs, br = ds["bundle"], dr["bundle"]
    for k in sorted(set(bs) | set(br)):
        a, b = json.dumps(bs.get(k), allow_nan=True), json.dumps(br.get(k), allow_nan=True)
        count("cues.train bundle", a == b, f"{k}: differs ({len(b)} vs sklearn's {len(a)} characters)"
              + ("" if a == b else f", first at {next(i for i, (x, y) in enumerate(zip(a + ' ', b + ' ')) if x != y)}"))
    count("cues.train report", json.dumps(outr, default=str) == json.dumps(outs, default=str),
          f"report differs: {outr} vs sklearn's {outs}")
    cv = outr.get("cue_points_cross_validated", {}).get("exact_bar")
    print(f"train part 4: cues.train on {outr.get('trained_on')} tracks, the same JSON "
          f"({len(json.dumps(br)) // 1024} KB) and report; CV exact bar {cv}; sklearn {ts:.0f} s, Rust {tr:.0f} s")


def _part4_folds(dsp, rng, count, once, plant, real) -> None:
    """The row splits against sklearn's indices, in sklearn's order: early stopping's stratified 10% validation
    split (StratifiedShuffleSplit as train_test_split runs it), GroupKFold(5) (cues.train) and
    StratifiedGroupKFold(5, shuffle=True, random_state=0) (cues.train_lengths)."""
    from sklearn.model_selection import GroupKFold, StratifiedGroupKFold, StratifiedShuffleSplit

    def same(kind, want, got, what):
        if plant == "train-index" and once(kind) and len(got[0][1]) > 1:
            got = [(got[0][0], got[0][1][::-1]), *got[1:]]
        bad = None
        if len(got) != len(want):
            bad = f"{len(got)} splits vs sklearn's {len(want)}"
        for f, ((a, b), (c, d)) in enumerate(zip(want, got)):
            if bad:
                break
            for part, u, v in (("train", a, c), ("test", b, d)):
                if list(map(int, u)) != list(map(int, v)):
                    j = next((i for i, (p, q) in enumerate(zip(u, v)) if p != q), min(len(u), len(v)))
                    bad = f"split {f} {part}: {len(v)} rows vs {len(u)}, first difference at {j}"
                    break
        count(kind, bad is None, f"{what}: {bad}")

    def val_case(y, seed, what, test_size=0.1):
        codes = np.searchsorted(np.unique(y), y)
        want = [next(StratifiedShuffleSplit(test_size=test_size, random_state=np.uint64(seed)).split(codes, codes))]
        same("hgb validation split", want, [tuple(dsp.ml_stratified_shuffle_split(codes.tolist(), test_size, seed))],
             what)

    def group_case(y, groups, what, k=5):
        gc = np.searchsorted(np.unique(groups), groups)
        same("hgb GroupKFold", list(GroupKFold(k).split(groups, y, groups)), dsp.ml_group_kfold(gc.tolist(), k),
             f"{what}, GroupKFold({k})")
        if len(np.unique(y)) >= 2 and np.bincount(np.searchsorted(np.unique(y), y)).max() >= k:
            yc = np.searchsorted(np.unique(y), y)
            for shuffle, seed in ((True, 0), (True, 7), (False, None)):
                want = list(StratifiedGroupKFold(k, shuffle=shuffle, random_state=seed).split(groups, y, groups))
                same("hgb StratifiedGroupKFold", want,
                     dsp.ml_stratified_group_kfold(yc.tolist(), gc.tolist(), k, shuffle, seed),
                     f"{what}, StratifiedGroupKFold({k}, shuffle={shuffle}, random_state={seed})")

    if real is not None:
        X, yc, yl, LX, Ly, _ntr, grp, lgrp = real
        seed = int(dsp.ml_hgb_seeds(0)[0])
        val_case(yc, seed, f"real cue labels ({len(yc)} rows), _random_seed of random_state 0")
        val_case(yl, seed, f"real loop labels ({len(yl)} rows)")
        for k, (tr, _te) in enumerate(GroupKFold(5).split(X, yc, grp)):
            val_case(yc[tr], seed, f"real cue labels, CV fold {k} ({len(tr)} rows)")
            val_case(yl[tr], seed, f"real loop labels, CV fold {k}")
        group_case(yc, grp, f"real cue rows ({len(set(grp.tolist()))} tracks)")
        if len(Ly):
            group_case(Ly, lgrp, f"real loop lengths ({len(Ly)} rows, {len(set(lgrp.tolist()))} tracks)")
        return

    seeds = [int(dsp.ml_hgb_seeds(rs)[0]) for rs in (0, 1, 42)] + [0, 5, 2**32 - 1]
    for n in (20, 101, 3000, 12345):
        for p in (0.5, 0.1, 0.013):
            y = (rng.random(n) < p).astype(int)
            if np.bincount(y, minlength=2).min() < 2 or np.ceil(0.1 * n) < 2:
                continue
            for seed in seeds[:3] if n > 1000 else seeds:
                val_case(y, seed, f"binary {n} rows, p {p}, seed {seed}")
    for k in (3, 4, 7):
        y = rng.choice(k, 997, p=np.r_[np.full(k - 1, 0.5 / (k - 1)), 0.5])
        for seed in seeds:
            val_case(y, seed, f"{k} classes, 997 rows, seed {seed}")
        val_case(np.repeat(np.arange(k), 30), seeds[0], f"{k} classes of 30 each (tied remainders)")
        val_case(np.repeat(np.arange(k), 30), seeds[0], f"{k} classes of 30, test_size 0.25", 0.25)
    val_case(np.array([1, 2, 4, 8])[rng.choice(4, 458, p=[0.06, 0.31, 0.44, 0.19])], seeds[0],
             "loop-length codes 1/2/4/8, 458 rows")
    for n_groups, n in ((5, 60), (37, 900), (300, 20000)):
        groups = rng.integers(0, n_groups, n) * 3 + 11  # sparse codes, not 0..n-1
        y = (rng.random(n) < 0.2).astype(int)
        group_case(y, groups, f"{n} rows in {n_groups} groups")
        group_case(rng.choice([1, 2, 4, 8], n, p=[0.06, 0.31, 0.44, 0.19]), groups,
                   f"{n} rows in {n_groups} groups, 4 classes")
    group_case(np.arange(40) % 2, np.repeat(np.arange(8), 5), "equal groups (ties)")


def _part4_trees(dsp, rng, count, once, plant, real) -> None:
    """HGB fits with early_stopping=False against sklearn: every predictor node's every field bit for bit (the
    thresholds with -0.0 as 0.0, as the bin edges), and predict_proba bit for bit."""
    import json
    import time

    from sklearn.ensemble import HistGradientBoostingClassifier

    def tree_case(X, y, what, Xp=None, **kw):
        X = np.ascontiguousarray(X, dtype=np.float64)
        classes = np.unique(y)
        yy = np.ascontiguousarray(np.searchsorted(classes, y), dtype=np.float64)
        t0 = time.perf_counter()
        kw.setdefault("early_stopping", False)
        kw.setdefault("random_state", 0)  # sklearn's None draws a seed from np.random: the split would differ
        ref = HistGradientBoostingClassifier(**kw).fit(X, y)
        t1 = time.perf_counter()
        spec = dsp.ml_hgb_fit(X, yy, len(classes), **kw)
        t2 = time.perf_counter()
        js = json.loads(spec)
        if plant == "train-bit" and once("hgb tree value"):
            v = js["trees"][0][0]["value"]
            v[-1] = float(np.nextafter(v[-1], np.inf))
        if plant == "train-index" and once("hgb tree feature"):
            js["trees"][0][0]["bin_threshold"][0] ^= 1
        count("hgb fit baseline", _bits(np.ravel(ref._baseline_prediction), js["baseline"]),
              f"{what}: {js['baseline']} vs sklearn's {np.ravel(ref._baseline_prediction)}")
        bad, n_trees, n_nodes = None, 0, 0
        if len(js["trees"]) != len(ref._predictors):
            bad = f"{len(js['trees'])} iterations vs sklearn's {len(ref._predictors)}"
        for i, (mine, theirs) in enumerate(zip(js["trees"], ref._predictors)):
            if bad:
                break
            if len(mine) != len(theirs):
                bad = f"iteration {i}: {len(mine)} trees vs {len(theirs)}"
                break
            for k, (t, p) in enumerate(zip(mine, theirs)):
                n_trees += 1
                nd = p.nodes
                n_nodes += len(nd)
                if len(t["value"]) != len(nd):
                    bad = f"iteration {i} tree {k}: {len(t['value'])} nodes vs sklearn's {len(nd)}"
                    break
                for mk, sk in _NODE_FIELDS:
                    a = np.asarray(nd[sk], dtype=np.float64)
                    b = np.asarray(t[mk], dtype=np.float64)
                    if mk == "threshold":
                        a, b = a + 0.0, b + 0.0
                    if not _bits(a, b):
                        j = int(np.flatnonzero(a.view(np.uint64) != b.view(np.uint64))[0])
                        bad = f"iteration {i} tree {k} node {j} {mk}: {t[mk][j]!r} vs sklearn's {nd[sk][j]!r}"
                        break
                if bad:
                    break
        count("hgb trees", bad is None, f"{what}: {bad}")
        if ref.do_early_stopping_:
            for key in ("train_score", "validation_score"):
                want, got = getattr(ref, key + "_"), np.asarray(js.get(key, []), dtype=np.float64)
                if plant == "train-bit" and once("hgb " + key):
                    got = got.copy()
                    got[-1] = np.nextafter(got[-1], np.inf)
                count("hgb " + key, _bits(want, got),
                      f"{what}: {len(got)} {key}s vs sklearn's {len(want)}"
                      + (f", first difference at {(j := int(np.flatnonzero(want != got)[0]))}: {got[j]!r} vs "
                         f"{want[j]!r}" if len(want) == len(got) and len(want) and not _bits(want, got) else ""))
        elif "train_score" in js:
            count("hgb train_score", False, f"{what}: scores without early stopping")
        Xp = X if Xp is None else np.ascontiguousarray(Xp, dtype=np.float64)
        want = ref.predict_proba(Xp)
        got = np.frombuffer(dsp.MlModel(json.dumps(js, allow_nan=True)).predict_proba(Xp),
                            dtype=np.float64).reshape(want.shape)
        nb = int((want.view(np.uint64) != got.view(np.uint64)).sum())
        count("hgb predict_proba", nb == 0, f"{what}: {nb} of {want.size} differ")
        es = f"early stopping at {ref.n_iter_} of {kw.get('max_iter', 100)}; " if ref.do_early_stopping_ else ""
        print(f"train part 4: {what}: {es}{n_trees} trees, {n_nodes} nodes; sklearn {t1 - t0:.2f} s, "
              f"Rust {t2 - t1:.2f} s")

    if real is not None:
        X, yc, yl, LX, Ly, _ntr, grp, _lgrp = real
        Xf = X.astype(np.float64)  # sklearn's check_array makes the float32 rows float64
        tree_case(Xf, yc, f"real cue rows {X.shape}, cues._model(), no early stopping", **CUE_HGB)
        tree_case(Xf, yl, f"real loop rows {X.shape}, cues._model(), no early stopping", **CUE_HGB)
        tree_case(Xf, yc, f"real cue rows {X.shape}, cues._model()", **CUE_HGB, early_stopping="auto")
        tree_case(Xf, yl, f"real loop rows {X.shape}, cues._model()", **CUE_HGB, early_stopping="auto")
        from sklearn.model_selection import GroupKFold

        tr, te = next(GroupKFold(5).split(X, yc, grp))  # as cues.train's first CV fold
        tree_case(Xf[tr], yc[tr], f"real cue rows, CV fold 0 ({len(tr)} rows), cues._model()", Xf[te], **CUE_HGB,
                  early_stopping="auto")
        tree_case(Xf[tr], yl[tr], f"real loop rows, CV fold 0, cues._model()", Xf[te], **CUE_HGB,
                  early_stopping="auto")
        if len(set(Ly.tolist())) >= 2:
            tree_case(LX, Ly, f"real loop lengths {LX.shape}, cues._length_model()", **LENGTH_HGB,
                      early_stopping="auto")
            tree_case(LX, Ly, f"real loop lengths {LX.shape}, cues._length_model(), early stopping on",
                      **LENGTH_HGB, early_stopping=True)
        return

    n = 3000
    Xn = rng.normal(size=(n, 5))
    yb = (Xn[:, 0] + Xn[:, 1] * Xn[:, 2] + rng.normal(size=n) * 0.5 > 0).astype(int)
    tree_case(Xn, yb, "binary, 5 normal features, defaults", max_iter=20)
    tree_case(Xn, yb, "binary, cues._model() for 40 iterations", **{**CUE_HGB, "max_iter": 40})
    tree_case(Xn, yb, "binary, max_depth 3", **{**LENGTH_HGB, "max_iter": 30})
    tree_case(Xn, yb, "binary, max_leaf_nodes 2", max_iter=10, max_leaf_nodes=2)
    tree_case(Xn, yb, "binary, min_samples_leaf 1, no leaf limit", max_iter=3, max_leaf_nodes=None,
              min_samples_leaf=1)
    tree_case(Xn, yb, "binary, max_bins 7, random_state 3", max_iter=15, max_bins=7, random_state=3)
    # missing values: both scan directions, a missing-only bin to the left, one value plus NaN
    Xm = Xn.copy()
    Xm[rng.random(n) < 0.15, 0] = np.nan
    Xm[:, 3] = np.where(rng.random(n) < 0.5, 2.0, np.nan)
    Xm[:, 4] = np.where(Xm[:, 1] > 0.8, np.nan, Xm[:, 4])
    ym = (np.nan_to_num(Xm[:, 0], nan=1.5) + np.isnan(Xm[:, 3]) - (Xm[:, 1] > 0.8) > 0.2).astype(int)
    Xp = np.vstack([Xm, np.full((3, 5), np.nan), rng.normal(size=(50, 5)) * 5])
    tree_case(Xm, ym, "binary with NaN in 3 features", Xp, **{**CUE_HGB, "max_iter": 40})
    # ties: identical columns (the first wins), discrete features (equal gains in many nodes)
    Xt = np.column_stack([Xn[:, 0], Xn[:, 0], np.round(Xn[:, 1]), np.round(Xn[:, 1])])
    tree_case(Xt, yb, "binary, duplicated columns", max_iter=20)
    Xd = rng.integers(0, 3, size=(n, 8)).astype(float)
    yd = ((Xd[:, 0] == 1) ^ (Xd[:, 1] == 2) ^ (rng.random(n) < 0.2)).astype(int)
    tree_case(Xd, yd, "binary, 8 features 0..2", max_iter=40)
    tree_case(np.vstack([Xd[:500]] * 4), np.tile(yd[:500], 4), "binary, the same 500 rows four times",
              max_iter=20, min_samples_leaf=5)
    # multinomial
    for k in (3, 4):
        yk = np.digitize(Xn[:, 0] + 0.5 * Xn[:, 3], np.quantile(Xn[:, 0], np.linspace(0, 1, k + 1)[1:-1]))
        tree_case(Xn, yk, f"multinomial k{k}, cues._length_model()", **LENGTH_HGB)
        tree_case(Xm, np.where(np.isnan(Xm[:, 0]), 0, yk), f"multinomial k{k} with NaN, 31 leaves", max_iter=15)
    tree_case(Xn[:458], np.array([1, 2, 4, 8])[rng.choice(4, 458, p=[0.06, 0.31, 0.44, 0.19])],
              "multinomial, 458 rows like the loop lengths", **LENGTH_HGB)
    # few rows: a root that can't split (< 2 * min_samples_leaf), one that just can
    tree_case(Xn[:39], yb[:39], "39 rows (the root stays a leaf)", max_iter=5)
    tree_case(Xn[:40], np.r_[np.zeros(20, int), np.ones(20, int)], "40 rows, 20 of each", max_iter=5)
    tree_case(Xn[:200], yb[:200] * 0 + (np.arange(200) == 7), "one positive in 200", max_iter=5)
    # one class (a CV fold whose training part has no loops): sklearn fits a binary model all the same
    tree_case(Xn[:300], np.zeros(300, int), "one class (all 0), cues._model() for 30 iterations",
              **{**CUE_HGB, "max_iter": 30})
    tree_case(Xn[:300], np.ones(300, int), "one class (all 1)", max_iter=10)
    tree_case(Xn[:300], np.zeros(300, int), "one class, early stopping on", max_iter=50, early_stopping=True)
    # early stopping: on (3000 rows), "auto" above 10,000 rows, on the training loss alone, a quick stop
    tree_case(Xn, yb, "binary, early stopping on, cues._model()", **CUE_HGB, early_stopping=True)
    tree_case(Xm, ym, "binary with NaN, early stopping on", Xp, max_iter=200, early_stopping=True)
    tree_case(Xd, yd, "binary 0..2, early stopping on the training loss", max_iter=200, early_stopping=True,
              validation_fraction=None)
    tree_case(Xn, yb, "binary, n_iter_no_change 2, tol 1e-3", max_iter=200, early_stopping=True,
              n_iter_no_change=2, tol=1e-3)
    n2 = 12000
    Xa = rng.normal(size=(n2, 6))
    ya = (Xa[:, 0] * Xa[:, 1] + Xa[:, 2] + rng.normal(size=n2) > 0.8).astype(int)
    Xa[rng.random(n2) < 0.1, 4] = np.nan
    tree_case(Xa, ya, f"binary {n2} rows, early stopping 'auto', cues._model()", **CUE_HGB, early_stopping="auto")
    tree_case(Xa[:10000], ya[:10000], "binary 10,000 rows, 'auto' (off)", max_iter=10, early_stopping="auto")
    for k in (3, 4):
        yk = np.digitize(Xn[:, 0] + 0.5 * Xn[:, 3], np.quantile(Xn[:, 0], np.linspace(0, 1, k + 1)[1:-1]))
        tree_case(Xn, yk, f"multinomial k{k}, early stopping on", max_iter=200, early_stopping=True,
                  learning_rate=0.3)
    tree_case(Xn[:458], np.array([1, 2, 4, 8])[rng.choice(4, 458, p=[0.06, 0.31, 0.44, 0.19])],
              "multinomial, 458 rows like the loop lengths, early stopping on", **LENGTH_HGB, early_stopping=True)
