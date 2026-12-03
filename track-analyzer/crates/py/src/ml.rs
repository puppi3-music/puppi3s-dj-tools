//! The bindings of crates/ml (docs/RUST.md stage 6): a model from ml.py's JSON spec, predicted on a C-contiguous
//! float64 array; results come back as float64 bytes (np.frombuffer).

use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

#[pyclass(name = "MlModel", frozen)]
pub struct MlModel(ml::Model);

fn f64_bytes<'py>(py: Python<'py>, v: &[f64]) -> Bound<'py, PyBytes> {
    let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    PyBytes::new(py, &b)
}

fn rows_of(x: &Bound<'_, PyAny>) -> PyResult<(Vec<f64>, usize)> {
    let buf = PyBuffer::<f64>::get(x)?;
    if !buf.is_c_contiguous() || buf.dimensions() != 2 {
        return Err(PyValueError::new_err("X must be a C-contiguous 2-d float64 array"));
    }
    let rows = buf.shape()[0];
    Ok((buf.to_vec(x.py())?, rows))
}

#[pymethods]
impl MlModel {
    #[new]
    fn new(spec: &str) -> PyResult<Self> {
        ml::Model::from_json(spec).map(MlModel).map_err(PyValueError::new_err)
    }

    #[getter]
    fn n_features(&self) -> usize {
        self.0.n_features()
    }

    /// predict_proba's width, None for a regressor.
    #[getter]
    fn n_classes(&self) -> Option<usize> {
        self.0.n_classes()
    }

    /// Per row: the value, or for a classifier the index of its class.
    fn predict<'py>(&self, py: Python<'py>, x: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
        let (x, rows) = rows_of(x)?;
        let out = py.detach(|| self.0.predict(&x, rows)).map_err(PyValueError::new_err)?;
        Ok(f64_bytes(py, &out))
    }

    /// rows × classes, row-major.
    fn predict_proba<'py>(&self, py: Python<'py>, x: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
        let (x, rows) = rows_of(x)?;
        let out = py.detach(|| self.0.predict_proba(&x, rows)).map_err(PyValueError::new_err)?;
        Ok(f64_bytes(py, &out))
    }
}

fn vec_of(x: &Bound<'_, PyAny>) -> PyResult<Vec<f64>> {
    let buf = PyBuffer::<f64>::get(x)?;
    if !buf.is_c_contiguous() || buf.dimensions() != 1 {
        return Err(PyValueError::new_err("expected a contiguous 1-d float64 array"));
    }
    buf.to_vec(x.py())
}

fn err(e: String) -> PyErr {
    PyValueError::new_err(e)
}

// Stage 6b, training: the exact pieces (dsp/check_train.py checks them against sklearn).

/// The first `count` outputs of numpy's RandomState(seed) (MT19937 32-bit draws).
#[pyfunction]
fn ml_mt_u32(seed: u32, count: usize) -> Vec<u32> {
    let mut r = ml::folds::RandomState::new(seed);
    (0..count).map(|_| r.next_u32()).collect()
}

/// RandomState(seed).shuffle(np.arange(n)).
#[pyfunction]
fn ml_shuffle(seed: u32, n: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).collect();
    ml::folds::RandomState::new(seed).shuffle(&mut v);
    v
}

/// KFold(...).split: [(train, test), ...].
#[pyfunction]
#[pyo3(signature = (n, n_splits, shuffle, seed=None))]
fn ml_kfold(n: usize, n_splits: usize, shuffle: bool, seed: Option<u32>) -> PyResult<Vec<(Vec<usize>, Vec<usize>)>> {
    ml::folds::kfold(n, n_splits, shuffle, seed).map_err(err)
}

/// StratifiedKFold(...).split on integer class codes.
#[pyfunction]
#[pyo3(signature = (y, n_splits, shuffle, seed=None))]
fn ml_stratified_kfold(y: Vec<usize>, n_splits: usize, shuffle: bool, seed: Option<u32>) -> PyResult<Vec<(Vec<usize>, Vec<usize>)>> {
    ml::folds::stratified_kfold(&y, n_splits, shuffle, seed).map_err(err)
}

/// StandardScaler().fit(X): (mean_, var_, scale_, n_samples_seen_ per column) as float64 bytes.
#[pyfunction]
fn ml_scaler_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>) -> PyResult<Vec<Bound<'py, PyBytes>>> {
    let (v, rows) = rows_of(x)?;
    let cols = if rows == 0 { 0 } else { v.len() / rows };
    let s = py.detach(|| ml::fit::scaler_fit(&v, rows, cols)).map_err(err)?;
    Ok([&s.mean, &s.var, &s.scale, &s.seen].iter().map(|a| f64_bytes(py, a)).collect())
}

/// IsotonicRegression(y_min, y_max, increasing).fit(x, y, w): (X_thresholds_, y_thresholds_ as bytes, X_min_, X_max_).
#[pyfunction]
#[pyo3(signature = (x, y, w=None, y_min=None, y_max=None, increasing=true))]
fn ml_isotonic_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: &Bound<'py, PyAny>, w: Option<&Bound<'py, PyAny>>,
                        y_min: Option<f64>, y_max: Option<f64>, increasing: bool)
                        -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>, f64, f64)> {
    let (x, y) = (vec_of(x)?, vec_of(y)?);
    let w = w.map(vec_of).transpose()?;
    let m = ml::fit::isotonic_fit(&x, &y, w.as_deref(), y_min, y_max, increasing).map_err(err)?;
    Ok((f64_bytes(py, &m.x), f64_bytes(py, &m.y), m.x_min, m.x_max))
}

/// RidgeCV(alphas).fit(X, y), y rows × outs: (alpha_, coef_ as outs × cols bytes, intercept_ bytes, best_score_,
/// "gram" or "cov").
#[pyfunction]
fn ml_ridge_cv_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: &Bound<'py, PyAny>, alphas: Vec<f64>)
                        -> PyResult<(f64, Bound<'py, PyBytes>, Bound<'py, PyBytes>, f64, &'static str)> {
    let (xv, rows) = rows_of(x)?;
    let (yv, yrows) = rows_of(y)?;
    if rows == 0 || yrows != rows {
        return Err(err(format!("X and y need the same rows (got {rows} and {yrows})")));
    }
    let (cols, outs) = (xv.len() / rows, yv.len() / rows);
    let r = py.detach(|| ml::decomp::ridge_cv_fit(&xv, rows, cols, &yv, outs, &alphas)).map_err(err)?;
    Ok((r.alpha, f64_bytes(py, &r.coef), f64_bytes(py, &r.intercept), r.score, if r.gram { "gram" } else { "cov" }))
}

/// PCA(n_components=k, svd_solver="full").fit_transform(X): (mean_, components_, singular_values_, U·S) as bytes.
#[pyfunction]
fn ml_pca_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, k: usize) -> PyResult<Vec<Bound<'py, PyBytes>>> {
    let (v, rows) = rows_of(x)?;
    let cols = if rows == 0 { 0 } else { v.len() / rows };
    let p = py.detach(|| ml::decomp::pca_fit(&v, rows, cols, k)).map_err(err)?;
    Ok([&p.mean, &p.components, &p.singular, &p.transformed].iter().map(|a| f64_bytes(py, a)).collect())
}

/// The kNN fit: (_fit_X, _y) as bytes, checked as sklearn checks them.
#[pyfunction]
fn ml_knn_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: &Bound<'py, PyAny>, k: usize)
                   -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let (v, rows) = rows_of(x)?;
    let cols = if rows == 0 { 0 } else { v.len() / rows };
    let m = ml::decomp::knn_fit(&v, rows, cols, &vec_of(y)?, k).map_err(err)?;
    Ok((f64_bytes(py, &m.x), f64_bytes(py, &m.y)))
}

/// class_weight="balanced" per row, for class indices 0..n_classes.
#[pyfunction]
fn ml_balanced_weights(y: Vec<usize>, n_classes: usize) -> Vec<f64> {
    ml::fit::balanced_weights(&y, n_classes)
}

/// scipy.optimize.minimize(fun, x0, jac=True, method="L-BFGS-B") with no bounds, `fun(x) -> (f, g)` a Python
/// callable (for the check: the optimiser alone on sklearn's own loss): (x bytes, f, nit, nfev, status).
#[pyfunction]
#[pyo3(signature = (fun, x0, maxcor=10, ftol=2.2204460492503131e-09, gtol=1e-5, maxiter=15000, maxfun=15000, maxls=20))]
#[allow(clippy::too_many_arguments)]
fn ml_lbfgsb<'py>(py: Python<'py>, fun: &Bound<'py, PyAny>, x0: Vec<f64>, maxcor: usize, ftol: f64, gtol: f64,
                  maxiter: usize, maxfun: usize, maxls: usize)
                  -> PyResult<(Bound<'py, PyBytes>, f64, usize, usize, i32)> {
    let opts = ml::lbfgsb::Options { m: maxcor, ftol, gtol, maxiter, maxfun, maxls };
    let mut failure: Option<PyErr> = None;
    let r = ml::lbfgsb::minimize(
        |x, g| {
            if failure.is_some() {
                return f64::NAN;
            }
            let out = (|| -> PyResult<f64> {
                let res = fun.call1((f64_bytes(py, x),))?;
                let (f, gb): (f64, Vec<f64>) = res.extract()?;
                if gb.len() != g.len() {
                    return Err(PyValueError::new_err("gradient has the wrong length"));
                }
                g.copy_from_slice(&gb);
                Ok(f)
            })();
            out.unwrap_or_else(|e| {
                failure = Some(e);
                f64::NAN
            })
        },
        &x0,
        &opts,
    )
    .map_err(err)?;
    if let Some(e) = failure {
        return Err(e);
    }
    Ok((f64_bytes(py, &r.x), r.f, r.nit, r.nfev, r.stop.status()))
}

fn classes_of(y: Vec<usize>, rows: usize) -> PyResult<Vec<usize>> {
    if y.len() != rows {
        return Err(err(format!("X has {rows} rows but y has {}", y.len())));
    }
    Ok(y)
}

/// LinearModelLoss.loss_gradient for k classes (HalfBinomialLoss for two: y 0/1, coef cols + 1; else
/// HalfMultinomialLoss, coef the Fortran-ravelled (k, cols + 1)): (loss, gradient bytes).
#[pyfunction]
#[pyo3(signature = (x, y, k, coef, l2, sample_weight=None))]
fn ml_logistic_loss<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: Vec<usize>, k: usize, coef: Vec<f64>, l2: f64,
                         sample_weight: Option<Vec<f64>>) -> PyResult<(f64, Bound<'py, PyBytes>)> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    let (f, g) = ml::logistic::loss_gradient(&xv, rows, cols, &y, k, sample_weight.as_deref(), l2, &coef).map_err(err)?;
    Ok((f, f64_bytes(py, &g)))
}

/// _logistic_regression_path(solver="lbfgs"): per C (w bytes, n_iter, nfev, status).
#[pyfunction]
#[pyo3(signature = (x, y, k, cs, tol=1e-4, max_iter=100, sample_weight=None, w0=None))]
#[allow(clippy::too_many_arguments)]
fn ml_logistic_path<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: Vec<usize>, k: usize, cs: Vec<f64>, tol: f64,
                         max_iter: usize, sample_weight: Option<Vec<f64>>, w0: Option<Vec<f64>>)
                         -> PyResult<Vec<(Bound<'py, PyBytes>, usize, usize, i32)>> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    let fits = py
        .detach(|| ml::logistic::path(&xv, rows, cols, &y, k, sample_weight.as_deref(), &cs, w0.as_deref(), tol, max_iter))
        .map_err(err)?;
    Ok(fits.iter().map(|f| (f64_bytes(py, &f.w), f.n_iter, f.nfev, f.status)).collect())
}

/// LogisticRegression(C, tol, max_iter, class_weight="balanced" if balanced).fit: (coef_ bytes, intercept_
/// bytes, n_iter).
#[pyfunction]
#[pyo3(signature = (x, y, k, c=1.0, tol=1e-4, max_iter=100, balanced=false))]
#[allow(clippy::too_many_arguments)]
fn ml_logistic_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: Vec<usize>, k: usize, c: f64, tol: f64,
                        max_iter: usize, balanced: bool) -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>, usize)> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    let m = py.detach(|| ml::logistic::logistic_fit(&xv, rows, cols, &y, k, c, tol, max_iter, balanced)).map_err(err)?;
    Ok((f64_bytes(py, &m.coef), f64_bytes(py, &m.intercept), m.n_iter))
}

/// LogisticRegressionCV(Cs, cv=folds, tol, max_iter, class_weight="balanced" if balanced).fit: (C_, coef_
/// bytes, intercept_ bytes, scores folds × Cs, n_iter folds × Cs, the refit's n_iter).
#[pyfunction]
#[pyo3(signature = (x, y, k, cs, folds=5, tol=1e-4, max_iter=100, balanced=false))]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn ml_logistic_cv_fit<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: Vec<usize>, k: usize, cs: Vec<f64>, folds: usize,
                           tol: f64, max_iter: usize, balanced: bool)
                           -> PyResult<(f64, Bound<'py, PyBytes>, Bound<'py, PyBytes>, Vec<f64>, Vec<usize>, usize)> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    let r = py
        .detach(|| ml::logistic::logistic_cv_fit(&xv, rows, cols, &y, k, &cs, folds, tol, max_iter, balanced))
        .map_err(err)?;
    Ok((r.c, f64_bytes(py, &r.model.coef), f64_bytes(py, &r.model.intercept), r.scores, r.n_iter, r.model.n_iter))
}

// Stage 7: the trainers (crates/ml train.rs); each returns the fitted model's JSON spec.

fn weights_of(w: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<f64>>> {
    w.map(vec_of).transpose()
}

/// colors._make(kind, weights).fit(X, y) (y the colours as float64): the pipeline's JSON spec.
#[pyfunction]
#[pyo3(signature = (x, y, kind, weights=None))]
fn ml_colour_fit(py: Python<'_>, x: &Bound<'_, PyAny>, y: &Bound<'_, PyAny>, kind: &str, weights: Option<&Bound<'_, PyAny>>)
                 -> PyResult<String> {
    let (xv, rows) = rows_of(x)?;
    let (y, w, kind) = (vec_of(y)?, weights_of(weights)?, ml::train::Kind::parse(kind).map_err(err)?);
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    py.detach(|| ml::train::colour_fit(&xv, rows, cols, &y, kind, w.as_deref())).map_err(err)
}

/// colors._calibrator: the isotonic's JSON spec.
#[pyfunction]
#[pyo3(signature = (x, y, kind, ncol, weights=None))]
fn ml_colour_calibrator(py: Python<'_>, x: &Bound<'_, PyAny>, y: &Bound<'_, PyAny>, kind: &str, ncol: usize,
                        weights: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let (xv, rows) = rows_of(x)?;
    let (y, w, kind) = (vec_of(y)?, weights_of(weights)?, ml::train::Kind::parse(kind).map_err(err)?);
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    py.detach(|| ml::train::colour_calibrator(&xv, rows, cols, &y, kind, w.as_deref(), ncol)).map_err(err)
}

/// colors._cv: (positions, hard colours) as float64 bytes.
#[pyfunction]
#[pyo3(signature = (x, y, kind, calibrate, folds, ncol, weights=None))]
#[allow(clippy::too_many_arguments)]
fn ml_colour_cv<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, y: &Bound<'py, PyAny>, kind: &str, calibrate: bool,
                     folds: usize, ncol: usize, weights: Option<&Bound<'py, PyAny>>)
                     -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let (xv, rows) = rows_of(x)?;
    let (y, w, kind) = (vec_of(y)?, weights_of(weights)?, ml::train::Kind::parse(kind).map_err(err)?);
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    let (p, h) = py
        .detach(|| ml::train::colour_cv(&xv, rows, cols, &y, kind, w.as_deref(), calibrate, folds, ncol))
        .map_err(err)?;
    Ok((f64_bytes(py, &p), f64_bytes(py, &h)))
}

/// analysis.train's genre pipeline fitted on class codes 0..k: its JSON spec.
#[pyfunction]
fn ml_genre_fit(py: Python<'_>, x: &Bound<'_, PyAny>, y: Vec<usize>, k: usize) -> PyResult<String> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    py.detach(|| ml::train::genre_fit(&xv, rows, cols, &y, k)).map_err(err)
}

/// cross_val_predict of the genre pipeline over StratifiedKFold(folds, shuffle, 0): each row's class code.
#[pyfunction]
fn ml_genre_cv(py: Python<'_>, x: &Bound<'_, PyAny>, y: Vec<usize>, folds: usize) -> PyResult<Vec<usize>> {
    let (xv, rows) = rows_of(x)?;
    let y = classes_of(y, rows)?;
    let cols = if rows == 0 { 0 } else { xv.len() / rows };
    py.detach(|| ml::train::genre_cv(&xv, rows, cols, &y, folds)).map_err(err)
}

// Stage 8, HistGradientBoosting training (part 1: seeds, binning, loss; part 2: trees, the boosting loop).

/// HGB's (_random_seed, feature-subsample seed) from an int random_state.
#[pyfunction]
fn ml_hgb_seeds(random_state: u32) -> (u32, u64) {
    ml::boost::seeds(random_state)
}

/// _BinMapper(n_bins, subsample, random_state=seed).fit_transform(X): (bin_thresholds_ as float64 bytes per
/// feature, n_bins_non_missing_, the binned X as uint8 bytes in Fortran order).
#[pyfunction]
#[pyo3(signature = (x, n_bins=256, subsample=Some(200_000), seed=0))]
fn ml_hgb_bins<'py>(py: Python<'py>, x: &Bound<'py, PyAny>, n_bins: usize, subsample: Option<usize>, seed: u32)
    -> PyResult<(Vec<Bound<'py, PyBytes>>, Vec<u32>, Bound<'py, PyBytes>)> {
    let (xv, rows) = rows_of(x)?;
    let (bins, binned) = py.detach(|| {
        let b = ml::boost::fit_bins(&xv, rows, n_bins, subsample, seed)?;
        let t = b.transform(&xv, rows)?;
        Ok::<_, String>((b, t))
    }).map_err(err)?;
    Ok((bins.thresholds.iter().map(|t| f64_bytes(py, t)).collect(), bins.n_bins_non_missing,
        PyBytes::new(py, &binned)))
}

/// The log loss of n_classes classes on encoded labels y (float64) and raw predictions (C-contiguous n x trees):
/// (baseline as float64 bytes, gradient and hessian as float32 bytes, C order n x trees).
#[pyfunction]
fn ml_hgb_loss<'py>(py: Python<'py>, y: &Bound<'py, PyAny>, raw: &Bound<'py, PyAny>, n_classes: usize)
    -> PyResult<(Bound<'py, PyBytes>, Bound<'py, PyBytes>, Bound<'py, PyBytes>)> {
    let y = vec_of(y)?;
    let (rv, rows) = rows_of(raw)?;
    let loss = ml::boost::Loss::new(n_classes).map_err(err)?;
    let k = loss.trees();
    if rows != y.len() || rv.len() != rows * k {
        return Err(err(format!("raw must be {} x {k}", y.len())));
    }
    let n = rows;
    let col: Vec<f64> = (0..n * k).map(|j| rv[(j % n) * k + j / n]).collect();
    let (mut g, mut h) = (vec![0f32; n * k], vec![0f32; n * k]);
    loss.gradient_hessian(&y, &col, &mut g, &mut h);
    let c_order = |v: &[f32]| -> Vec<u8> { (0..n * k).flat_map(|j| v[(j % k) * n + j / k].to_le_bytes()).collect() };
    Ok((f64_bytes(py, &loss.baseline(&y)), PyBytes::new(py, &c_order(&g)), PyBytes::new(py, &c_order(&h))))
}

/// HistGradientBoostingClassifier(early_stopping=False, ...).fit(X, y) on encoded labels y (0..n_classes-1): the
/// fitted model's JSON spec (MlModel reads it), each tree with sklearn's predictor nodes.
#[pyfunction]
#[pyo3(signature = (x, y, n_classes, max_iter=100, learning_rate=0.1, max_leaf_nodes=Some(31), max_depth=None,
                    min_samples_leaf=20, l2_regularization=0.0, max_bins=255, random_state=0, early_stopping=None,
                    validation_fraction=Some(0.1), n_iter_no_change=10, tol=1e-7))]
#[allow(clippy::too_many_arguments)]
fn ml_hgb_fit(py: Python<'_>, x: &Bound<'_, PyAny>, y: &Bound<'_, PyAny>, n_classes: usize, max_iter: usize,
              learning_rate: f64, max_leaf_nodes: Option<usize>, max_depth: Option<usize>, min_samples_leaf: usize,
              l2_regularization: f64, max_bins: usize, random_state: u32, early_stopping: Option<&Bound<'_, PyAny>>,
              validation_fraction: Option<f64>, n_iter_no_change: usize, tol: f64) -> PyResult<String> {
    use ml::boost::EarlyStopping;
    // sklearn's early_stopping: "auto" (the default), True or False
    let early_stopping = match early_stopping {
        None => EarlyStopping::Auto,
        Some(v) if v.is_instance_of::<pyo3::types::PyBool>() => {
            if v.extract::<bool>()? { EarlyStopping::On } else { EarlyStopping::Off }
        }
        Some(v) if v.extract::<String>().is_ok_and(|s| s == "auto") => EarlyStopping::Auto,
        Some(v) => return Err(err(format!("early_stopping must be 'auto', True or False, got {v}"))),
    };
    let (xv, rows) = rows_of(x)?;
    let y = vec_of(y)?;
    let p = ml::boost::Params { max_iter, learning_rate, max_leaf_nodes, max_depth, min_samples_leaf,
                                l2_regularization, max_bins, random_state, early_stopping, validation_fraction,
                                n_iter_no_change, tol };
    py.detach(|| ml::boost::fit(&xv, rows, &y, n_classes, &p)?.spec()).map_err(err)
}

/// train_test_split(..., test_size, stratify=y, random_state=seed) on integer class codes: (train, test) rows in
/// sklearn's shuffled order.
#[pyfunction]
fn ml_stratified_shuffle_split(y: Vec<usize>, test_size: f64, seed: u32) -> PyResult<(Vec<usize>, Vec<usize>)> {
    ml::folds::stratified_shuffle_split(&y, test_size, seed).map_err(err)
}

/// GroupKFold(n_splits).split on integer group codes.
#[pyfunction]
fn ml_group_kfold(groups: Vec<usize>, n_splits: usize) -> PyResult<Vec<(Vec<usize>, Vec<usize>)>> {
    ml::folds::group_kfold(&groups, n_splits).map_err(err)
}

/// StratifiedGroupKFold(n_splits, shuffle, random_state=seed).split on integer class and group codes.
#[pyfunction]
#[pyo3(signature = (y, groups, n_splits, shuffle, seed=None))]
fn ml_stratified_group_kfold(y: Vec<usize>, groups: Vec<usize>, n_splits: usize, shuffle: bool, seed: Option<u32>)
    -> PyResult<Vec<(Vec<usize>, Vec<usize>)>> {
    ml::folds::stratified_group_kfold(&y, &groups, n_splits, shuffle, seed).map_err(err)
}

/// ml.to_json(joblib.load(file)) from the file's bytes (stage 15-2); ValueError "Unsupported: ..." where ml.to_json
/// raises ml.Unsupported, "Invalid: ..." where joblib.load would raise.
#[pyfunction]
fn ml_joblib_json(data: &[u8]) -> PyResult<String> {
    ml::joblib::to_json(data).map_err(|e| match e {
        ml::joblib::Error::Unsupported(m) => PyValueError::new_err(format!("Unsupported: {m}")),
        ml::joblib::Error::Invalid(m) => PyValueError::new_err(format!("Invalid: {m}")),
    })
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MlModel>()?;
    m.add_function(wrap_pyfunction!(ml_joblib_json, m)?)?;
    m.add_function(wrap_pyfunction!(ml_mt_u32, m)?)?;
    m.add_function(wrap_pyfunction!(ml_shuffle, m)?)?;
    m.add_function(wrap_pyfunction!(ml_kfold, m)?)?;
    m.add_function(wrap_pyfunction!(ml_stratified_kfold, m)?)?;
    m.add_function(wrap_pyfunction!(ml_scaler_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_isotonic_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_ridge_cv_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_pca_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_knn_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_balanced_weights, m)?)?;
    m.add_function(wrap_pyfunction!(ml_lbfgsb, m)?)?;
    m.add_function(wrap_pyfunction!(ml_logistic_loss, m)?)?;
    m.add_function(wrap_pyfunction!(ml_logistic_path, m)?)?;
    m.add_function(wrap_pyfunction!(ml_logistic_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_logistic_cv_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_colour_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_colour_calibrator, m)?)?;
    m.add_function(wrap_pyfunction!(ml_colour_cv, m)?)?;
    m.add_function(wrap_pyfunction!(ml_genre_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_genre_cv, m)?)?;
    m.add_function(wrap_pyfunction!(ml_hgb_seeds, m)?)?;
    m.add_function(wrap_pyfunction!(ml_hgb_bins, m)?)?;
    m.add_function(wrap_pyfunction!(ml_hgb_loss, m)?)?;
    m.add_function(wrap_pyfunction!(ml_hgb_fit, m)?)?;
    m.add_function(wrap_pyfunction!(ml_stratified_shuffle_split, m)?)?;
    m.add_function(wrap_pyfunction!(ml_group_kfold, m)?)?;
    m.add_function(wrap_pyfunction!(ml_stratified_group_kfold, m)?)
}
