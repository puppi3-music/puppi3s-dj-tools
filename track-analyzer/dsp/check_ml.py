"""check.py --steps ml: crates/ml against scikit-learn (docs/RUST.md stage 6, part a: predicting).

Every model goes through ml.to_json / from_json, as ml.load reads it, and its predictions are compared with the
sklearn object's on the same rows:
- fixtures: small models trained here on random data for every estimator and option the app uses (scaler,
  BlockWeights, PCA full and randomized, RidgeCV, logistic regression of 2 and 4 classes with string and int labels,
  LogisticRegressionCV, kNN with distance and uniform weights and a row at distance 0, isotonic clip and nan with
  rows outside the range, on thresholds and NaN, HistGradientBoosting of 2 and 4 classes with missing values);
- the saved bundles: the starters, and your own models in the data folder; rows drawn around each model's inputs
  (the scaler's mean and spread; for trees, each feature's split thresholds, values right on them, and NaN).
Trees and isotonic must give sklearn's bits; dot-product models (linear, logistic, PCA) agree within 1e-12
(numpy's BLAS sums in another order); predicted classes must be identical. The rest of each bundle must come back
equal, types included (arrays' dtype and shape, tuples, numpy scalars).
"""

import math
from pathlib import Path

import numpy as np

PLANTS = ("ml-value", "ml-bit")
TOL = 1e-12
EXACT = {"hgb", "isotonic"}


def _same(a, b, path="") -> str | None:
    """Where a and b differ (types included), or None."""
    if type(a) is not type(b):
        return f"{path}: {type(a).__name__} vs {type(b).__name__}"
    if isinstance(a, np.ndarray):
        if a.dtype != b.dtype or a.shape != b.shape:
            return f"{path}: array {a.dtype}{a.shape} vs {b.dtype}{b.shape}"
        if a.dtype.kind == "f":
            return None if np.array_equal(a.view(np.uint8), b.view(np.uint8)) else f"{path}: values"
        if a.dtype.kind == "O":
            for i, (x, y) in enumerate(zip(a.ravel(), b.ravel())):
                if d := _same(x, y, f"{path}[{i}]"):
                    return d
            return None
        return None if np.array_equal(a, b) else f"{path}: values"
    if isinstance(a, np.generic) and a.dtype != b.dtype:
        return f"{path}: {a.dtype} vs {b.dtype}"
    if isinstance(a, (float, np.floating)):
        same = a == b or (math.isnan(a) and math.isnan(b))
        return None if same else f"{path}: {a!r} vs {b!r}"
    if isinstance(a, dict):
        if list(a) != list(b):
            return f"{path}: keys {list(a)[:5]} vs {list(b)[:5]}"
        for k in a:
            if d := _same(a[k], b[k], f"{path}.{k}"):
                return d
        return None
    if isinstance(a, (list, tuple)):
        if len(a) != len(b):
            return f"{path}: length {len(a)} vs {len(b)}"
        for i, (x, y) in enumerate(zip(a, b)):
            if d := _same(x, y, f"{path}[{i}]"):
                return d
        return None
    return None if a == b else f"{path}: {a!r} vs {b!r}"


def _plant(out: np.ndarray, plant: str | None, kind: str) -> np.ndarray:
    if plant == "ml-value" and out.dtype.kind == "f":
        return out + 1e-9
    if plant == "ml-bit" and out.dtype.kind == "f" and kind in EXACT and out.size:
        out = out.copy()
        out.flat[0] = np.nextafter(out.flat[0], np.inf)
    return out


def compare(name: str, ref, got, X, plant: str | None) -> list[str]:
    """ref (sklearn) and got (RustModel) on rows X: the differences found."""
    kind = got.kind
    bad = []
    tol = 0.0 if kind in EXACT else TOL
    for method in ("predict_proba", "predict"):
        if not hasattr(ref, method) or (method == "predict_proba" and got._m.n_classes is None):
            continue
        want = getattr(ref, method)(X)
        have = _plant(getattr(got, method)(X), plant, kind)
        if kind == "knn":  # rows on a training row: sklearn's |x|² + |y|² − 2x·y puts them a little off it
            knn = ref.steps[-1][1] if hasattr(ref, "steps") else ref
            Z = ref[:-1].transform(X) if hasattr(ref, "steps") else X
            near, idx = knn.kneighbors(Z, n_neighbors=1)
            exact = np.linalg.norm(knn._fit_X[idx[:, 0]] - Z, axis=1)
            on = (exact < 1e-9) & (near[:, 0] > 10 * exact)
            if knn.weights == "distance" and on.any():
                if np.abs(have[on] - knn._y[idx[on, 0]]).max() > TOL * np.abs(knn._y).max():
                    bad.append(f"{name}: rows on a training row don't get its value")
                print(f"ml: {name}: {on.sum()} rows on a training row, sklearn up to {near[on, 0].max():.2g} "
                      "off it: Rust gives the row's own value", flush=True)
                want, have = want[~on], have[~on]
        if want.shape != have.shape or want.dtype != have.dtype:
            bad.append(f"{name} {method}: {have.dtype}{have.shape} vs sklearn {want.dtype}{want.shape}")
            continue
        if want.dtype.kind != "f":
            n = int((want != have).sum())
            if n:
                bad.append(f"{name} {method}: {n} of {len(want)} classes differ")
            continue
        nan_ok = np.isnan(want) == np.isnan(have)
        err = np.where(np.isnan(want), 0, np.abs(want - have) / np.maximum(1, np.abs(want)))
        worst = float(np.nanmax(err)) if err.size else 0.0
        if not nan_ok.all() or worst > tol or (tol == 0 and not np.array_equal(
                np.nan_to_num(want).view(np.uint64), np.nan_to_num(have).view(np.uint64))):
            bad.append(f"{name} {method}: max difference {worst:.3g} (allowed {tol:g})"
                       + ("" if nan_ok.all() else ", NaN in different places"))
    return bad


def _hgb_rows(m, rng, n=400) -> np.ndarray:
    """Rows that reach every kind of branch: values between, on and past each feature's thresholds, and NaN."""
    th = [[] for _ in range(m._n_features)]
    for it in m._predictors:
        for p in it:
            for node in p.nodes[~p.nodes["is_leaf"].astype(bool)]:
                th[node["feature_idx"]].append(node["num_threshold"])
    X = np.empty((n, m._n_features))
    for f, t in enumerate(th):
        t = np.array(t or [0.0])
        lo, hi = t.min() - 1, t.max() + 1
        col = rng.uniform(lo, hi, n)
        on = rng.random(n) < 0.15
        col[on] = rng.choice(t, on.sum())
        col[rng.random(n) < 0.05] = np.nan
        X[:, f] = col
    return X


def _rows(model, rng, n=300) -> np.ndarray:
    first = model.steps[0][1] if type(model).__name__ == "Pipeline" else model
    if type(first).__name__ == "HistGradientBoostingClassifier":
        return _hgb_rows(first, rng)
    if type(first).__name__ == "StandardScaler":
        return first.mean_ + first.scale_ * rng.standard_normal((n, len(first.mean_))) * 1.5
    if type(first).__name__ == "IsotonicRegression":
        return np.concatenate([rng.uniform(first.X_min_ - 1, first.X_max_ + 1, n), first.X_thresholds_])
    return rng.standard_normal((n, first.n_features_in_))


def fixtures(rng):
    """(name, fitted sklearn model, rows to predict) for every estimator and option the app uses."""
    from sklearn.decomposition import PCA
    from sklearn.ensemble import HistGradientBoostingClassifier
    from sklearn.isotonic import IsotonicRegression
    from sklearn.linear_model import LogisticRegression, LogisticRegressionCV, RidgeCV
    from sklearn.neighbors import KNeighborsRegressor
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    from dj_track_analyzer.colors import BlockWeights

    X = rng.standard_normal((240, 60)) * rng.uniform(0.1, 30, 60) + rng.uniform(-5, 5, 60)
    w = rng.standard_normal(60)
    y = X @ w / 30 + rng.standard_normal(240)
    T = rng.standard_normal((150, 60)) * X.std(0) * 1.5 + X.mean(0)
    pos = np.clip(np.round((y - y.mean()) / y.std() * 1.5 + 4), 1, 7)
    four = np.array(["Acid", "Deep", "Hard", "Melodic"])[np.digitize(y, np.quantile(y, [0.25, 0.5, 0.75]))]
    out = []
    out.append(("ridge", make_pipeline(StandardScaler(), RidgeCV(alphas=np.logspace(0, 5, 11))).fit(X, y), T))
    out.append(("ridge+weights", make_pipeline(StandardScaler(), BlockWeights(np.r_[np.ones(40), np.full(20, 10.0)]),
                                               RidgeCV(alphas=np.logspace(-1, 5, 25))).fit(X, pos), T))
    out.append(("logistic 2", make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5,
                                                                                 class_weight="balanced")).fit(X, y > 0), T))
    out.append(("logistic 4 str", make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5,
                                                                                     class_weight="balanced")).fit(X, four), T))
    out.append(("logistic cv int", make_pipeline(StandardScaler(), LogisticRegressionCV(
        Cs=[0.003, 0.01, 0.03, 0.1], cv=3, max_iter=3000, class_weight="balanced")).fit(X, pos.astype(int)), T))
    T0 = np.vstack([T, X[:5]])  # rows at distance 0 from a training row
    for solver in ("auto", "full"):
        for wt in ("distance", "uniform"):
            out.append((f"pca {solver} + knn {wt}", make_pipeline(StandardScaler(), PCA(n_components=32, random_state=0,
                        svd_solver=solver), KNeighborsRegressor(n_neighbors=15, weights=wt)).fit(X, pos), T0))
    raw = y + rng.standard_normal(240)
    for oob in ("clip", "nan"):
        iso = IsotonicRegression(y_min=1, y_max=7, out_of_bounds=oob).fit(raw, pos)
        out.append((f"isotonic {oob}", iso, np.concatenate([rng.uniform(raw.min() - 2, raw.max() + 2, 300),
                                                             iso.X_thresholds_, [raw.min(), raw.max()]])))
    Xn = X.copy()
    Xn[rng.random(X.shape) < 0.08] = np.nan
    Xn[:120, 3] = np.nan  # a feature missing on half the rows: splits that send missing either way
    hgb = HistGradientBoostingClassifier(l2_regularization=1.0, learning_rate=0.05, max_iter=120, random_state=0)
    out.append(("hgb 2", hgb.fit(Xn, y > 0.3), None))
    out.append(("hgb 4 int", HistGradientBoostingClassifier(learning_rate=0.05, max_depth=3, random_state=0).fit(
        Xn, np.array([1, 2, 4, 8])[np.digitize(y, np.quantile(y, [0.25, 0.5, 0.75]))]), None))
    out.append(("hgb 4 str", HistGradientBoostingClassifier(max_iter=40, random_state=0).fit(Xn, four), None))
    return [(n, m, _hgb_rows(m, rng) if T is None else T) for n, m, T in out]


def _bundles() -> list[Path]:
    from dj_track_analyzer import analysis, cues

    return [p for p in (analysis.STARTER_COLOR_MODEL, cues.STARTER_MODEL, analysis.COLOR_MODEL, cues.MODEL,
                        analysis.GENRE_MODEL) if p.suffix == ".joblib" and p.exists()]  # the JSON ones are ml.save's own


def _models(b: dict, prefix: str):
    for k, v in b.items():
        if hasattr(v, "fit"):
            yield f"{prefix} {k}", v


def check(plant: str | None) -> int:
    import joblib

    from dj_track_analyzer import analysis, ml

    if not ml.rust_ok():
        print("ml: SKIPPED, this track_analyzer_dsp has no MlModel (built before stage 6)")
        return 1
    rng = np.random.default_rng(6)
    bad = 0
    checked = 0
    for name, model, X in fixtures(rng):
        got = ml.from_json(ml.to_json({"m": model}))["m"]
        diffs = compare(name, model, got, X, plant)
        if got.kind != "hgb":  # NaN refused on both sides, as sklearn's check_array refuses it
            Xn = X.copy()
            Xn.flat[0] = np.nan
            for side, m in (("sklearn", model), ("Rust", got)):
                try:
                    m.predict(Xn)
                    diffs.append(f"{name}: {side} took a NaN")
                except ValueError:
                    pass
        checked += 1
        bad += bool(diffs)
        for d in diffs:
            print("ml DIFFERENT:", d, flush=True)
    from dj_track_analyzer import colors

    import sys

    sys.modules.setdefault("colors", colors)
    for path in _bundles():
        b = joblib.load(path)
        text = ml.to_json(b)
        back = ml.from_json(text)
        for k in b:
            if not hasattr(b[k], "fit") and (d := _same(b[k], back[k], k)):
                print(f"ml DIFFERENT: {path.name}: bundle {d}", flush=True)
                bad += 1
        for name, model in _models(b, path.name):
            X = _rows(model, rng)
            diffs = compare(name, model, back[name.split(" ", 1)[1]], X, plant)
            checked += 1
            bad += bool(diffs)
            for d in diffs:
                print("ml DIFFERENT:", d, flush=True)
        print(f"ml: {path.name}: {len(text) // 1024} KB of JSON", flush=True)
    # the loader: ml.load on a copy (writes the JSON, then reads it back) gives the same predictions
    import shutil
    import tempfile

    for path in _bundles()[:2]:
        with tempfile.TemporaryDirectory() as tmp:
            cp = Path(tmp) / path.name
            shutil.copy2(path, cp)
            first, again = ml.load(cp), ml.load(cp)
            if not ml.json_path(cp).exists() or any(not isinstance(again[k], ml.RustModel)
                                                    for k, v in joblib.load(cp).items() if hasattr(v, "fit")):
                print(f"ml DIFFERENT: ml.load({path.name}) didn't write or read its JSON", flush=True)
                bad += 1
    print(f"ml: {checked - bad} of {checked} models the same as sklearn"
          f" ({len(_bundles())} saved bundles; analysis home {analysis.HOME})", flush=True)
    return bad
