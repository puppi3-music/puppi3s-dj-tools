"""ml.py and crates/ml (docs/RUST.md stage 6): saved models as JSON, predicted in Rust like sklearn.
dsp/check.py --steps ml is the full check (every estimator, the real bundles); this keeps the loader honest."""
import os
import sys

import joblib
import numpy as np
import pytest

from dj_track_analyzer import ml

pytestmark = pytest.mark.skipif(not ml.rust_ok(), reason="track_analyzer_dsp built before stage 6")


def _bundle():
    from sklearn.ensemble import HistGradientBoostingClassifier
    from sklearn.linear_model import LogisticRegression
    from sklearn.pipeline import make_pipeline
    from sklearn.preprocessing import StandardScaler

    rng = np.random.default_rng(0)
    X = rng.standard_normal((120, 6))
    y = np.array(["a", "b", "other"])[np.digitize(X[:, 0], [-0.4, 0.4])]
    X[::7, 2] = np.nan
    lr = make_pipeline(StandardScaler(), LogisticRegression(max_iter=2000)).fit(np.nan_to_num(X), y)
    hgb = HistGradientBoostingClassifier(max_iter=20, random_state=0).fit(X, X[:, 1] > 0)
    meta = {"counts": {"a": np.int64(3)}, "labels": {"x.mp3": ("bars-3|126", (("cue", 1, None),))},
            "cv": {"position": np.arange(4, dtype=np.float32)}, "gap": np.float64(0.25), 7: "int key"}
    return {"model": lr, "cue_model": hgb, **meta}, X


def test_round_trip_and_predictions(tmp_path):
    b, X = _bundle()
    path = tmp_path / "m.joblib"
    joblib.dump(b, path)
    got = ml.load(path)
    assert ml.json_path(path).exists()
    assert isinstance(got["model"], ml.RustModel) and isinstance(got["cue_model"], ml.RustModel)
    Xf = np.nan_to_num(X)
    assert list(got["model"].classes_) == list(b["model"].classes_)
    assert (got["model"].predict(Xf) == b["model"].predict(Xf)).all()
    assert np.abs(got["model"].predict_proba(Xf) - b["model"].predict_proba(Xf)).max() < 1e-12
    assert np.array_equal(got["cue_model"].predict_proba(X), b["cue_model"].predict_proba(X))  # trees: bit for bit
    assert got["labels"] == b["labels"] and type(got["labels"]["x.mp3"]) is tuple
    assert got["counts"]["a"].dtype == np.int64 and got["gap"].dtype == np.float64
    assert got["cv"]["position"].dtype == np.float32 and got[7] == "int key"
    with pytest.raises(ValueError):
        got["model"].predict(X)  # NaN: refused, as sklearn refuses it


def test_newer_joblib_is_exported_again(tmp_path):
    b, _ = _bundle()
    path = tmp_path / "m.joblib"
    joblib.dump(b, path)
    ml.load(path)
    b["gap"] = np.float64(0.5)
    joblib.dump(b, path)
    st = ml.json_path(path).stat()
    os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns + 10**9))
    assert ml.load(path)["gap"] == 0.5


class Stand:  # a stand-in model, as the tests' switches use: kept as joblib loads it
    def fit(self, X, y=None):
        return self

    def get_params(self, deep=True):
        return {}


def test_unknown_models_stay_python(tmp_path):
    path = tmp_path / "m.joblib"
    joblib.dump({"model": Stand(), "n": 1}, path)
    got = ml.load(path)
    assert isinstance(got["model"], Stand) and not ml.json_path(path).exists()
    assert isinstance(ml.load(path, python=True)["model"], Stand)


def test_trained_in_rust_saved_as_json_old_joblib_still_loads(tmp_path):
    """Stage 7: a model trained before it (.joblib) loads as before; a retrain saves .json and removes it."""
    from sklearn.linear_model import LogisticRegression

    from dj_track_analyzer import analysis, colors

    rng = np.random.default_rng(0)
    X = rng.normal(size=(80, 6)).astype(np.float32)
    y = np.repeat(np.arange(1, 5), 20)
    own = tmp_path / "my_colors.json"
    assert ml.saved(own) is None
    old = own.with_suffix(".joblib")
    joblib.dump({"model": LogisticRegression().fit(X, y), "kind": "classes"}, old)
    assert ml.saved(own) == old and ml.load(old)["kind"] == "classes"  # exported to JSON beside it on first use
    m, cal = colors._fit("scale", True, X, y)
    pos, hard = colors._predict("scale", m, cal, X)
    ml.save(own, {"model": m, "calibrator": cal, "kind": "scale"})
    assert not old.exists() and ml.saved(own) == own
    b = ml.load(own)
    p2, h2 = colors._predict("scale", b["model"], b["calibrator"], X)
    assert np.array_equal(pos, p2) and np.array_equal(hard, h2)
    # the CV positions as scikit-learn's within a hair (the fits: dsp/check_train.py, check_cv.py)
    for kind in ("scale", "classes"):
        pr, _ = colors._cv(kind, kind == "scale", X, y, 4)
        ps, _ = colors._cv_sklearn(kind, kind == "scale", X.astype(np.float64), y, 4)
        assert np.abs(pr - ps).max() < 1e-3, kind
    lab, codes = np.unique(np.array(["a", "b"])[y % 2], return_inverse=True)
    g = ml.from_spec(analysis.dsp().ml_genre_fit(np.float64(X), codes.tolist(), 2), lab)
    assert set(g.predict(X)) <= {"a", "b"}


@pytest.mark.parametrize("n_classes", [1, 2, 4])
def test_cue_fits_in_rust_save_the_json_sklearn_would(tmp_path, n_classes):
    """cues' HistGradientBoosting fits (crates/ml boost.rs): the bundle saved byte for byte as with sklearn's model,
    one class (a CV fold without loops) included; the saved model predicts as sklearn's."""
    from dj_track_analyzer import cues

    rng = np.random.default_rng(3)
    X = rng.normal(size=(400, 5)).astype(np.float32)
    X[rng.random(X.shape) < 0.05] = np.nan
    y = (np.argsort(np.argsort(X[:, 0] + rng.normal(size=400))) * n_classes // 400) + 1
    settings = {**cues.CUE_HGB, "max_iter": 25} if n_classes <= 2 else cues.LENGTH_HGB
    mine, ref = cues._fit(X, y, settings), cues._fit(X, y, settings, sklearn=True)
    assert ml.to_json({"m": mine}) == ml.to_json({"m": ref})
    ml.save(tmp_path / "my_cues.json", {"m": mine})
    back = ml.load(ml.saved(tmp_path / "my_cues.json"))["m"]
    if sys.platform == "darwin":  # both sides' exp is the Mac's libm
        np.testing.assert_array_equal(back.predict_proba(X), ref.predict_proba(X))
    else:  # Rust's exp is the C runtime's, scipy's expit its own build's: 1 ulp apart now and then (same model, above)
        np.testing.assert_allclose(back.predict_proba(X), ref.predict_proba(X), rtol=1e-15, atol=1e-15)
    np.testing.assert_array_equal(back.predict(X), ref.predict(X))
