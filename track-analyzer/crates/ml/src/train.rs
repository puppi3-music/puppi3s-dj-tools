//! Stage 7: the app's trainers on the Rust fits. `colors._make/_fit/_calibrator/_cv` and analysis.train's genre
//! LogisticRegression, each written out as the JSON spec `Model::from_json` reads (ml.py adds the classes'
//! labels). The fits are the ones dsp/check_train.py and check_cv.py check against sklearn; the folds of a
//! cross-validation run on threads (each fit alone is one thread and the same bits every run, so the threads
//! change nothing in the result).

use std::fmt::Write as _;
use std::thread;

use crate::decomp::{knn_fit, pca_fit, ridge_cv_fit};
use crate::fit::{isotonic_fit, scaler_fit};
use crate::folds::{kfold, stratified_kfold, Split};
use crate::logistic::{logistic_cv_fit, logistic_fit};
use crate::Model;

type Res<T> = Result<T, String>;

/// colors._make's three kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// StandardScaler (+ BlockWeights) + RidgeCV
    Scale,
    /// StandardScaler + LogisticRegressionCV(Cs=[0.003, 0.01, 0.03, 0.1], cv=3, max_iter=3000, balanced)
    Classes,
    /// StandardScaler + PCA(32) + KNeighborsRegressor(15, distance)
    Knn,
}

impl Kind {
    pub fn parse(s: &str) -> Res<Kind> {
        match s {
            "scale" => Ok(Kind::Scale),
            "classes" => Ok(Kind::Classes),
            "knn" => Ok(Kind::Knn),
            _ => Err(format!("unknown model kind {s:?}")),
        }
    }
}

const CLASS_CS: [f64; 4] = [0.003, 0.01, 0.03, 0.1];

fn num(out: &mut String, v: f64) -> Res<()> {
    if !v.is_finite() {
        return Err(format!("a fitted value is {v}"));
    }
    write!(out, "{v:?}").map_err(|e| e.to_string())
}

fn arr(out: &mut String, a: &[f64]) -> Res<()> {
    out.push('[');
    for (i, &v) in a.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        num(out, v)?;
    }
    out.push(']');
    Ok(())
}

fn matrix(out: &mut String, a: &[f64], cols: usize) -> Res<()> {
    out.push('[');
    for (i, row) in a.chunks(cols.max(1)).enumerate() {
        if i > 0 {
            out.push(',');
        }
        arr(out, row)?;
    }
    out.push(']');
    Ok(())
}

/// StandardScaler().fit_transform as sklearn does it (X -= mean_; X /= scale_): (its spec, the scaled rows).
fn scaler(x: &[f64], rows: usize, cols: usize) -> Res<(String, Vec<f64>)> {
    let s = scaler_fit(x, rows, cols)?;
    let mut inner = x.to_vec();
    for r in inner.chunks_mut(cols) {
        for j in 0..cols {
            r[j] -= s.mean[j];
            r[j] /= s.scale[j];
        }
    }
    let mut js = String::from(r#"{"type":"standard_scaler","mean":"#);
    arr(&mut js, &s.mean)?;
    js.push_str(r#","scale":"#);
    arr(&mut js, &s.scale)?;
    js.push('}');
    Ok((js, inner))
}

fn logistic_spec(coef: &[f64], intercept: &[f64], cols: usize, k: usize) -> Res<String> {
    let mut js = String::from(r#"{"type":"logistic","coef":"#);
    matrix(&mut js, coef, cols)?;
    js.push_str(r#","intercept":"#);
    arr(&mut js, intercept)?;
    write!(js, r#","n_classes":{k}}}"#).map_err(|e| e.to_string())?;
    Ok(js)
}

/// The sorted distinct colours of `y` and each row's index among them (np.unique + searchsorted).
fn classes(y: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mut cl = y.to_vec();
    cl.sort_by(f64::total_cmp);
    cl.dedup();
    let codes = y.iter().map(|v| cl.partition_point(|c| c < v)).collect();
    (cl, codes)
}

/// colors._make(kind, weights).fit(X, y): the pipeline's spec.
pub fn colour_fit(x: &[f64], rows: usize, cols: usize, y: &[f64], kind: Kind, weights: Option<&[f64]>) -> Res<String> {
    if rows == 0 || x.len() != rows * cols || y.len() != rows {
        return Err(format!("X is {} values for {rows} rows of {cols}, y {}", x.len(), y.len()));
    }
    let (sc, mut inner) = scaler(x, rows, cols)?;
    let mut steps = vec![sc];
    match kind {
        Kind::Scale => {
            let alphas: Vec<f64> = match weights {
                Some(w) => {
                    if w.len() != cols {
                        return Err(format!("{} weights for {cols} columns", w.len()));
                    }
                    for r in inner.chunks_mut(cols) {
                        for j in 0..cols {
                            r[j] *= w[j];
                        }
                    }
                    let mut js = String::from(r#"{"type":"block_weights","weights":"#);
                    arr(&mut js, w)?;
                    js.push('}');
                    steps.push(js);
                    logspace(-1.0, 5.0, 25)
                }
                None => logspace(0.0, 5.0, 11),
            };
            let r = ridge_cv_fit(&inner, rows, cols, y, 1, &alphas)?;
            let mut js = String::from(r#"{"type":"linear","coef":"#);
            arr(&mut js, &r.coef)?;
            js.push_str(r#","intercept":"#);
            num(&mut js, r.intercept[0])?;
            js.push('}');
            steps.push(js);
        }
        Kind::Classes => {
            let (cl, codes) = classes(y);
            let r = logistic_cv_fit(&inner, rows, cols, &codes, cl.len(), &CLASS_CS, 3, 1e-4, 3000, true)?;
            steps.push(logistic_spec(&r.model.coef, &r.model.intercept, cols, cl.len())?);
        }
        Kind::Knn => {
            let p = pca_fit(&inner, rows, cols, 32)?;
            let m = knn_fit(&p.transformed, rows, 32, y, 15)?;
            let mut js = String::from(r#"{"type":"pca","mean":"#);
            arr(&mut js, &p.mean)?;
            js.push_str(r#","components":"#);
            matrix(&mut js, &p.components, cols)?;
            js.push('}');
            steps.push(js);
            let mut js = String::from(r#"{"type":"knn","fit_x":"#);
            matrix(&mut js, &m.x, 32)?;
            js.push_str(r#","y":"#);
            arr(&mut js, &m.y)?;
            js.push_str(r#","n_neighbors":15,"weights":"distance"}"#);
            steps.push(js);
        }
    }
    Ok(format!(r#"{{"type":"pipeline","steps":[{}]}}"#, steps.join(",")))
}

/// np.logspace(a, b, n): 10 ** np.linspace(a, b, n) (numpy's linspace: start + i * step, the end set exactly).
fn logspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    let step = (b - a) / (n - 1) as f64;
    (0..n).map(|i| if i == n - 1 { b } else { a + i as f64 * step }).map(|e| 10f64.powf(e)).collect()
}

fn sub(x: &[f64], cols: usize, idx: &[usize]) -> Vec<f64> {
    let mut out = Vec::with_capacity(idx.len() * cols);
    for &i in idx {
        out.extend_from_slice(&x[i * cols..(i + 1) * cols]);
    }
    out
}

/// The position on the scale before calibration (colors._predict without the calibrator and the clip; for
/// "classes" the probabilities times the colours), and for "classes" the argmax colour.
fn raw(m: &Model, kind: Kind, cl: &[f64], x: &[f64], rows: usize) -> Res<(Vec<f64>, Option<Vec<f64>>)> {
    if kind != Kind::Classes {
        return Ok((m.predict(x, rows)?, None));
    }
    let k = cl.len();
    let pr = m.predict_proba(x, rows)?;
    let mut pos = Vec::with_capacity(rows);
    let mut hard = Vec::with_capacity(rows);
    for r in pr.chunks(k) {
        pos.push(r.iter().zip(cl).map(|(p, c)| p * c).sum());
        let mut best = 0;
        for (i, &p) in r.iter().enumerate() {
            if p > r[best] {
                best = i; // np.argmax: the first of equal maxima
            }
        }
        hard.push(cl[best]);
    }
    Ok((pos, Some(hard)))
}

/// Runs `f` on every split at once, one thread each; the results in split order.
fn on_threads<T: Send, F: Fn(&Split) -> Res<T> + Sync>(splits: &[Split], f: F) -> Res<Vec<T>> {
    thread::scope(|s| {
        let hs: Vec<_> = splits.iter().map(|sp| s.spawn(|| f(sp))).collect();
        hs.into_iter().map(|h| h.join().map_err(|_| "a training thread panicked".to_string())?).collect()
    })
}

/// colors._calibrator: isotonic (1..=ncol, clip) on cross_val_predict over KFold(4, shuffle, random_state=1).
pub fn colour_calibrator(x: &[f64], rows: usize, cols: usize, y: &[f64], kind: Kind, weights: Option<&[f64]>,
                         ncol: usize) -> Res<String> {
    let splits = kfold(rows, 4, true, Some(1))?;
    let parts = on_threads(&splits, |(tr, te)| {
        let ytr: Vec<f64> = tr.iter().map(|&i| y[i]).collect();
        let m = Model::from_json(&colour_fit(&sub(x, cols, tr), tr.len(), cols, &ytr, kind, weights)?)?;
        let (cl, _) = classes(&ytr);
        Ok(raw(&m, kind, &cl, &sub(x, cols, te), te.len())?.0)
    })?;
    let mut inner = vec![0.0; rows];
    for ((_, te), p) in splits.iter().zip(parts) {
        for (&i, v) in te.iter().zip(p) {
            inner[i] = v;
        }
    }
    let iso = isotonic_fit(&inner, y, None, Some(1.0), Some(ncol as f64), true)?;
    let mut js = String::from(r#"{"type":"isotonic","x":"#);
    arr(&mut js, &iso.x)?;
    js.push_str(r#","y":"#);
    arr(&mut js, &iso.y)?;
    js.push_str(r#","x_min":"#);
    num(&mut js, iso.x_min)?;
    js.push_str(r#","x_max":"#);
    num(&mut js, iso.x_max)?;
    js.push_str(r#","out_of_bounds":"clip"}"#);
    Ok(js)
}

/// colors._predict: (position, hard colour) per row.
fn predict(m: &Model, cal: Option<&Model>, kind: Kind, cl: &[f64], x: &[f64], rows: usize, ncol: usize)
           -> Res<(Vec<f64>, Vec<f64>)> {
    let (mut pos, hard) = raw(m, kind, cl, x, rows)?;
    if let Some(h) = hard {
        return Ok((pos, h));
    }
    if let Some(c) = cal {
        pos = c.predict(&pos, rows)?;
    }
    let top = ncol as f64;
    let pos: Vec<f64> = pos.into_iter().map(|p| p.clamp(1.0, top)).collect();
    let hard = pos.iter().map(|p| p.round_ties_even().clamp(1.0, top)).collect(); // np.round: half to even
    Ok((pos, hard))
}

/// colors._cv: every row predicted by a model fitted (and calibrated) without it, over
/// StratifiedKFold(folds, shuffle, random_state=0); the folds on threads.
#[allow(clippy::too_many_arguments)]
pub fn colour_cv(x: &[f64], rows: usize, cols: usize, y: &[f64], kind: Kind, weights: Option<&[f64]>, calibrate: bool,
                 folds: usize, ncol: usize) -> Res<(Vec<f64>, Vec<f64>)> {
    let (_, codes) = classes(y);
    let splits = stratified_kfold(&codes, folds, true, Some(0))?;
    let parts = on_threads(&splits, |(tr, te)| {
        let (xtr, ytr): (Vec<f64>, Vec<f64>) = (sub(x, cols, tr), tr.iter().map(|&i| y[i]).collect());
        let m = Model::from_json(&colour_fit(&xtr, tr.len(), cols, &ytr, kind, weights)?)?;
        let cal = if calibrate {
            Some(Model::from_json(&colour_calibrator(&xtr, tr.len(), cols, &ytr, kind, weights, ncol)?)?)
        } else {
            None
        };
        let (cl, _) = classes(&ytr);
        predict(&m, cal.as_ref(), kind, &cl, &sub(x, cols, te), te.len(), ncol)
    })?;
    let (mut pos, mut hard) = (vec![0.0; rows], vec![0.0; rows]);
    for ((_, te), (p, h)) in splits.iter().zip(parts) {
        for (j, &i) in te.iter().enumerate() {
            pos[i] = p[j];
            hard[i] = h[j];
        }
    }
    Ok((pos, hard))
}

/// analysis.train's make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, balanced)).fit on
/// class codes 0..k: the pipeline's spec.
pub fn genre_fit(x: &[f64], rows: usize, cols: usize, y: &[usize], k: usize) -> Res<String> {
    if rows == 0 || x.len() != rows * cols || y.len() != rows {
        return Err(format!("X is {} values for {rows} rows of {cols}, y {}", x.len(), y.len()));
    }
    let (sc, inner) = scaler(x, rows, cols)?;
    let m = logistic_fit(&inner, rows, cols, y, k, 0.5, 1e-4, 5000, true)?;
    Ok(format!(r#"{{"type":"pipeline","steps":[{sc},{}]}}"#, logistic_spec(&m.coef, &m.intercept, cols, k)?))
}

/// cross_val_predict of genre_fit over StratifiedKFold(folds, shuffle, random_state=0): each row's class code.
/// A fold missing a class still predicts codes of the whole set (sklearn's labels are the fold's own classes).
pub fn genre_cv(x: &[f64], rows: usize, cols: usize, y: &[usize], folds: usize) -> Res<Vec<usize>> {
    let splits = stratified_kfold(y, folds, true, Some(0))?;
    let parts = on_threads(&splits, |(tr, te)| {
        let ytr: Vec<usize> = tr.iter().map(|&i| y[i]).collect();
        let mut seen: Vec<usize> = ytr.clone();
        seen.sort_unstable();
        seen.dedup();
        let local: Vec<usize> = ytr.iter().map(|c| seen.partition_point(|s| s < c)).collect();
        let m = Model::from_json(&genre_fit(&sub(x, cols, tr), tr.len(), cols, &local, seen.len())?)?;
        Ok(m.predict(&sub(x, cols, te), te.len())?.into_iter().map(|c| seen[c as usize]).collect::<Vec<_>>())
    })?;
    let mut out = vec![0; rows];
    for ((_, te), p) in splits.iter().zip(parts) {
        for (&i, c) in te.iter().zip(p) {
            out[i] = c;
        }
    }
    Ok(out)
}
