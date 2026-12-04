//! The app's scikit-learn models, predicted the way sklearn 1.9.1 predicts them (docs/RUST.md stage 6), from the
//! JSON spec `ml.py` exports for each estimator (`ml.spec`):
//! - a pipeline of `standard_scaler`, `block_weights` (colors.BlockWeights) and `pca` steps ending in a model;
//! - `linear` (Ridge, RidgeCV: X·coef + intercept), `logistic` (LogisticRegression(CV): expit of the decision for
//!   two classes, softmax for more), `knn` (KNeighborsRegressor, uniform or distance weights), `isotonic`
//!   (IsotonicRegression's predict: clip, then np.interp's rule), `hgb` (HistGradientBoostingClassifier: the trees
//!   walked on the raw values, summed onto the baseline in sklearn's order, then expit or softmax).
//!
//! Elementwise steps and the tree sums are sklearn's exact operations, so HistGradientBoosting, the scaler and the
//! isotonic step give sklearn's bits. Dot products are compensated sums (more exact than numpy's BLAS, whose
//! summation order differs per library): those results agree with sklearn to about 1e-15 relative. kNN measures
//! each distance directly (sklearn's brute search uses |x|² + |y|² − 2x·y, which loses digits); ties in distance
//! go to the lower training row, as in sklearn.

pub mod boost;
pub mod decomp;
pub mod fit;
pub mod folds;
pub mod joblib;
pub mod json;
pub mod lbfgsb;
pub mod logistic;
pub mod train;

use json::Value;

type Res<T> = Result<T, String>;

/// What `predict` gives per row: a value (regressors, isotonic) or a class index into the spec's `classes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Value,
    Class,
}

#[derive(Debug, Clone)]
enum Step {
    /// (x − mean) / scale; either may be absent (with_mean / with_std off)
    Scaler { mean: Option<Vec<f64>>, scale: Option<Vec<f64>> },
    Weights(Vec<f64>),
    /// X·Cᵀ − mean·Cᵀ, as sklearn 1.9's PCA.transform (no whitening)
    Pca { components: Vec<f64>, k: usize, mean_proj: Vec<f64> },
}

#[derive(Debug, Clone)]
struct Tree {
    feature: Vec<usize>,
    threshold: Vec<f64>,
    missing_left: Vec<bool>,
    left: Vec<usize>,
    right: Vec<usize>,
    leaf: Vec<bool>,
    value: Vec<f64>,
}

impl Tree {
    fn predict(&self, x: &[f64]) -> f64 {
        let mut i = 0;
        loop {
            if self.leaf[i] {
                return self.value[i];
            }
            let v = x[self.feature[i]];
            i = if v.is_nan() {
                if self.missing_left[i] { self.left[i] } else { self.right[i] }
            } else if v <= self.threshold[i] {
                self.left[i]
            } else {
                self.right[i]
            };
        }
    }
}

#[derive(Debug, Clone)]
enum Final {
    /// rows of coef (one row for a 1-d coef_), one intercept per row
    Linear { coef: Vec<f64>, outs: usize, intercept: Vec<f64> },
    Logistic { coef: Vec<f64>, outs: usize, intercept: Vec<f64>, classes: usize },
    Knn { x: Vec<f64>, y: Vec<f64>, k: usize, distance: bool },
    Isotonic { x: Vec<f64>, y: Vec<f64>, clip: Option<(f64, f64)> },
    /// iterations × trees-per-iteration; classes = 2 has one tree per iteration
    Hgb { baseline: Vec<f64>, trees: Vec<Vec<Tree>>, classes: usize },
}

#[derive(Debug, Clone)]
pub struct Model {
    steps: Vec<Step>,
    last: Final,
    n_features: usize,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    // Neumaier's compensated sum of the products
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        let p = x * y;
        let t = s + p;
        c += if s.abs() >= p.abs() { (s - t) + p } else { (p - t) + s };
        s = t;
    }
    s + c
}

/// numpy's sum of a contiguous row (`a.sum(axis=-1)`): the first element, plus the pairwise sum of the rest.
pub fn np_sum(a: &[f64]) -> f64 {
    match a.split_first() {
        None => 0.0,
        Some((first, rest)) => first + pairwise(rest),
    }
}

/// numpy's sum of a long contiguous 1-d array (`a.sum()`, `a.mean()`): pairwise within each buffer of 8192
/// elements, the buffers added in order (checked on 25 arrays of 9,000 to 77,293 values; below 8192 it is plain
/// `pairwise`).
pub(crate) fn np_sum_1d(a: &[f64]) -> f64 {
    a.chunks(8192).fold(0.0, |r, c| r + pairwise(c))
}

pub(crate) fn pairwise(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for x in a {
            res += x;
        }
        res
    } else if n <= 128 {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - n % 8 {
            for j in 0..8 {
                r[j] += a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res += a[i];
            i += 1;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise(&a[..n2]) + pairwise(&a[n2..])
    }
}

/// sklearn.utils.extmath.softmax on one row, in place. `fortran`: the scores sit in a Fortran-ordered array (the
/// trees' raw predictions), whose row sum numpy adds strictly left to right; a C-ordered row (the logistic decision)
/// gets numpy's pairwise sum.
fn softmax(row: &mut [f64], fortran: bool) {
    let m = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    for v in row.iter_mut() {
        *v -= m;
        *v = v.exp();
    }
    let s = if fortran { row.iter().fold(0.0, |a, b| a + b) } else { np_sum(row) };
    for v in row.iter_mut() {
        *v /= s;
    }
}

/// scipy.special.expit
fn expit(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

/// np.interp(x, xp, fp) with its default left/right (fp's ends), for strictly increasing xp.
fn interp(x: f64, xp: &[f64], fp: &[f64]) -> f64 {
    let n = xp.len();
    if x.is_nan() {
        return x;
    }
    if n == 1 {
        return fp[0];
    }
    if x < xp[0] {
        return fp[0];
    }
    if x > xp[n - 1] {
        return fp[n - 1];
    }
    // the j with xp[j] <= x < xp[j + 1]
    let j = xp.partition_point(|&v| v <= x) - 1;
    if j == n - 1 {
        return fp[j];
    }
    if xp[j] == x {
        return fp[j];
    }
    let slope = (fp[j + 1] - fp[j]) / (xp[j + 1] - xp[j]);
    let mut r = slope * (x - xp[j]) + fp[j];
    if r.is_nan() {
        r = slope * (x - xp[j + 1]) + fp[j + 1];
        if r.is_nan() && fp[j] == fp[j + 1] {
            r = fp[j];
        }
    }
    r
}

fn opt_vec(v: &Value, key: &str) -> Res<Option<Vec<f64>>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.f64s().map(Some),
    }
}

/// coef_ as rows: a 1-d coef_ is one row.
fn coef_rows(v: &Value) -> Res<(Vec<f64>, usize, usize)> {
    match v.as_arr()?.first() {
        Some(Value::Arr(_)) => v.matrix(),
        _ => {
            let c = v.f64s()?;
            let n = c.len();
            Ok((c, 1, n))
        }
    }
}

fn intercepts(v: &Value, outs: usize) -> Res<Vec<f64>> {
    let b = match v {
        Value::Num(x) => vec![*x],
        other => other.f64s()?,
    };
    if b.len() != outs {
        return Err(format!("{} intercepts for {outs} rows of coef", b.len()));
    }
    Ok(b)
}

fn tree(v: &Value) -> Res<Tree> {
    let t = Tree {
        feature: v.field("feature")?.usizes()?,
        threshold: v.field("threshold")?.f64s()?,
        missing_left: v.field("missing_left")?.bools()?,
        left: v.field("left")?.usizes()?,
        right: v.field("right")?.usizes()?,
        leaf: v.field("leaf")?.bools()?,
        value: v.field("value")?.f64s()?,
    };
    let n = t.value.len();
    if n == 0
        || [t.feature.len(), t.threshold.len(), t.missing_left.len(), t.left.len(), t.right.len(), t.leaf.len()]
            .iter()
            .any(|&l| l != n)
    {
        return Err("tree columns of different lengths".into());
    }
    for i in 0..n {
        if !t.leaf[i] && (t.left[i] >= n || t.right[i] >= n || t.left[i] <= i || t.right[i] <= i) {
            return Err(format!("tree node {i} points outside the tree"));
        }
    }
    Ok(t)
}

impl Model {
    pub fn from_json(text: &str) -> Res<Model> {
        Model::from_value(&json::parse(text)?)
    }

    pub fn from_value(v: &Value) -> Res<Model> {
        let (step_specs, last_spec): (Vec<&Value>, &Value) = match v.field("type")?.as_str()? {
            "pipeline" => {
                let s = v.field("steps")?.as_arr()?;
                let (last, rest) = s.split_last().ok_or("an empty pipeline")?;
                (rest.iter().collect(), last)
            }
            _ => (vec![], v),
        };
        let mut steps = Vec::new();
        let mut width: Option<usize> = None; // the input width so far
        let mut n_features: Option<usize> = None;
        let take = |n: usize, width: &mut Option<usize>, n_features: &mut Option<usize>| -> Res<()> {
            match *width {
                None => {
                    *n_features = Some(n);
                    *width = Some(n);
                    Ok(())
                }
                Some(w) if w == n => Ok(()),
                Some(w) => Err(format!("a step takes {n} values after one that gives {w}")),
            }
        };
        for s in step_specs {
            match s.field("type")?.as_str()? {
                "standard_scaler" => {
                    let (mean, scale) = (opt_vec(s, "mean")?, opt_vec(s, "scale")?);
                    let n = mean.as_ref().or(scale.as_ref()).map(Vec::len).ok_or("a scaler with neither mean nor scale")?;
                    if mean.as_ref().is_some_and(|m| m.len() != n) {
                        return Err("scaler mean and scale of different lengths".into());
                    }
                    take(n, &mut width, &mut n_features)?;
                    steps.push(Step::Scaler { mean, scale });
                }
                "block_weights" => {
                    let w = s.field("weights")?.f64s()?;
                    take(w.len(), &mut width, &mut n_features)?;
                    steps.push(Step::Weights(w));
                }
                "pca" => {
                    let (components, k, n) = s.field("components")?.matrix()?;
                    let mean = s.field("mean")?.f64s()?;
                    if mean.len() != n {
                        return Err("PCA mean and components of different widths".into());
                    }
                    take(n, &mut width, &mut n_features)?;
                    let mean_proj = (0..k).map(|r| dot(&mean, &components[r * n..(r + 1) * n])).collect();
                    steps.push(Step::Pca { components, k, mean_proj });
                    width = Some(k);
                }
                other => return Err(format!("unknown pipeline step {other:?}")),
            }
        }
        let s = last_spec;
        let (last, n) = match s.field("type")?.as_str()? {
            "linear" => {
                let (coef, outs, n) = coef_rows(s.field("coef")?)?;
                let intercept = intercepts(s.field("intercept")?, outs)?;
                (Final::Linear { coef, outs, intercept }, n)
            }
            "logistic" => {
                let (coef, outs, n) = coef_rows(s.field("coef")?)?;
                let intercept = intercepts(s.field("intercept")?, outs)?;
                let classes = s.field("n_classes")?.as_usize()?;
                if !(classes == 2 && outs == 1 || classes > 2 && outs == classes) {
                    return Err(format!("{outs} rows of coef for {classes} classes"));
                }
                (Final::Logistic { coef, outs, intercept, classes }, n)
            }
            "knn" => {
                let (x, rows, n) = s.field("fit_x")?.matrix()?;
                let y = s.field("y")?.f64s()?;
                let k = s.field("n_neighbors")?.as_usize()?;
                if y.len() != rows || k == 0 || k > rows {
                    return Err("kNN with a bad y or n_neighbors".into());
                }
                let distance = match s.field("weights")?.as_str()? {
                    "distance" => true,
                    "uniform" => false,
                    w => return Err(format!("kNN weights {w:?} not supported")),
                };
                (Final::Knn { x, y, k, distance }, n)
            }
            "isotonic" => {
                let x = s.field("x")?.f64s()?;
                let y = s.field("y")?.f64s()?;
                if x.is_empty() || x.len() != y.len() || x.windows(2).any(|w| !(w[0] < w[1])) {
                    return Err("isotonic thresholds not strictly increasing".into());
                }
                let clip = match s.field("out_of_bounds")?.as_str()? {
                    "clip" => Some((s.field("x_min")?.as_f64()?, s.field("x_max")?.as_f64()?)),
                    "nan" => None,
                    o => return Err(format!("isotonic out_of_bounds {o:?} not supported")),
                };
                (Final::Isotonic { x, y, clip }, 1)
            }
            "hgb" => {
                let baseline = s.field("baseline")?.f64s()?;
                // one class (y all one label): sklearn's binary loss all the same, and two columns of
                // predict_proba, so the model counts as two classes
                let classes = s.field("n_classes")?.as_usize()?.max(2);
                let per = if classes == 2 { 1 } else { classes };
                if baseline.len() != per {
                    return Err(format!("{} baselines for {classes} classes", baseline.len()));
                }
                let n = s.field("n_features")?.as_usize()?;
                let mut trees = Vec::new();
                for it in s.field("trees")?.as_arr()? {
                    let it: Vec<Tree> = it.as_arr()?.iter().map(tree).collect::<Res<_>>()?;
                    if it.len() != per {
                        return Err("an iteration with the wrong number of trees".into());
                    }
                    if it.iter().any(|t| t.feature.iter().zip(&t.leaf).any(|(&f, &l)| !l && f >= n)) {
                        return Err("a tree splits on a feature it doesn't have".into());
                    }
                    trees.push(it);
                }
                (Final::Hgb { baseline, trees, classes }, n)
            }
            other => return Err(format!("unknown model type {other:?}")),
        };
        take(n, &mut width, &mut n_features)?;
        Ok(Model { steps, last, n_features: n_features.unwrap_or(n) })
    }

    pub fn n_features(&self) -> usize {
        self.n_features
    }

    /// Classes for a classifier (predict_proba's width), None for a regressor.
    pub fn n_classes(&self) -> Option<usize> {
        match &self.last {
            Final::Logistic { classes, .. } | Final::Hgb { classes, .. } => Some(*classes),
            _ => None,
        }
    }

    pub fn output(&self) -> Output {
        if self.n_classes().is_some() { Output::Class } else { Output::Value }
    }

    fn transform(&self, row: &[f64]) -> Vec<f64> {
        let mut x = row.to_vec();
        for s in &self.steps {
            match s {
                Step::Scaler { mean, scale } => {
                    if let Some(m) = mean {
                        for (v, m) in x.iter_mut().zip(m) {
                            *v -= m;
                        }
                    }
                    if let Some(sc) = scale {
                        for (v, s) in x.iter_mut().zip(sc) {
                            *v /= s;
                        }
                    }
                }
                Step::Weights(w) => {
                    for (v, w) in x.iter_mut().zip(w) {
                        *v *= w;
                    }
                }
                Step::Pca { components, k, mean_proj } => {
                    let n = x.len();
                    x = (0..*k).map(|r| dot(&x, &components[r * n..(r + 1) * n]) - mean_proj[r]).collect();
                }
            }
        }
        x
    }

    fn check(&self, x: &[f64], rows: usize) -> Res<()> {
        if x.len() != rows * self.n_features {
            return Err(format!(
                "X has {} values for {rows} rows; the model takes {} features",
                x.len(),
                self.n_features
            ));
        }
        Ok(())
    }

    /// Raw scores: the decision (linear, logistic), the summed trees (hgb), or the regressor's value.
    fn raw(&self, z: &[f64]) -> Vec<f64> {
        match &self.last {
            Final::Linear { coef, outs, intercept } | Final::Logistic { coef, outs, intercept, .. } => {
                let n = z.len();
                (0..*outs).map(|r| dot(z, &coef[r * n..(r + 1) * n]) + intercept[r]).collect()
            }
            Final::Hgb { baseline, trees, .. } => {
                let mut raw = baseline.clone();
                for it in trees {
                    for (r, t) in raw.iter_mut().zip(it) {
                        *r += t.predict(z);
                    }
                }
                raw
            }
            Final::Knn { x, y, k, distance } => {
                let n = z.len();
                let mut d: Vec<(f64, usize)> = (0..y.len())
                    .map(|i| {
                        let row = &x[i * n..(i + 1) * n];
                        let sq: Vec<f64> = row.iter().zip(z).map(|(a, b)| (a - b) * (a - b)).collect();
                        (pairwise(&sq).sqrt(), i)
                    })
                    .collect();
                d.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let near = &d[..*k];
                let w: Vec<f64> = if !*distance {
                    vec![1.0; *k]
                } else if near.iter().any(|p| p.0 == 0.0) {
                    near.iter().map(|p| if p.0 == 0.0 { 1.0 } else { 0.0 }).collect()
                } else {
                    near.iter().map(|p| 1.0 / p.0).collect()
                };
                let num: Vec<f64> = near.iter().zip(&w).map(|(p, w)| y[p.1] * w).collect();
                if *distance {
                    vec![np_sum(&num) / np_sum(&w)]
                } else {
                    let ys: Vec<f64> = near.iter().map(|p| y[p.1]).collect();
                    vec![np_sum(&ys) / *k as f64]
                }
            }
            Final::Isotonic { x, y, clip } => {
                let mut t = z[0];
                if let Some((lo, hi)) = clip {
                    t = t.max(*lo).min(*hi); // np.clip, NaN stays NaN
                    if z[0].is_nan() {
                        t = z[0];
                    }
                }
                let v = if clip.is_none() && !(t >= x[0] && t <= x[x.len() - 1]) {
                    f64::NAN // interp1d's fill value outside the range
                } else {
                    interp(t, x, y)
                };
                vec![v]
            }
        }
    }

    /// predict_proba: rows × classes, row-major.
    pub fn predict_proba(&self, x: &[f64], rows: usize) -> Res<Vec<f64>> {
        self.check(x, rows)?;
        let classes = self.n_classes().ok_or("predict_proba on a regressor")?;
        let mut out = Vec::with_capacity(rows * classes);
        for r in 0..rows {
            let z = self.transform(&x[r * self.n_features..(r + 1) * self.n_features]);
            let mut raw = self.raw(&z);
            if classes == 2 {
                let p = expit(raw[0]);
                out.extend([1.0 - p, p]);
            } else {
                softmax(&mut raw, matches!(self.last, Final::Hgb { .. }));
                out.extend(raw);
            }
        }
        Ok(out)
    }

    /// predict: the value per row (regressors), or the index of the predicted class (classifiers; sklearn's rule:
    /// decision > 0 for two classes, the first largest score for more).
    pub fn predict(&self, x: &[f64], rows: usize) -> Res<Vec<f64>> {
        self.check(x, rows)?;
        let mut out = Vec::with_capacity(rows);
        for r in 0..rows {
            let z = self.transform(&x[r * self.n_features..(r + 1) * self.n_features]);
            let raw = self.raw(&z);
            out.push(match self.n_classes() {
                None => raw[0],
                Some(2) => f64::from(u8::from(raw[0] > 0.0)),
                Some(_) => {
                    let mut best = 0;
                    for (i, v) in raw.iter().enumerate() {
                        if *v > raw[best] {
                            best = i;
                        }
                    }
                    best as f64
                }
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpy_sum_order() {
        let a: Vec<f64> = (0..20).map(|i| 0.1 * i as f64 + 1e-17 * i as f64).collect();
        let mut want = a[0];
        let rest = &a[1..];
        let mut r = [0.0; 8];
        r.copy_from_slice(&rest[..8]);
        for j in 0..8 {
            r[j] += rest[8 + j];
        }
        let mut s = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for v in &rest[16..] {
            s += v;
        }
        want += s;
        assert_eq!(np_sum(&a).to_bits(), want.to_bits());
    }

    #[test]
    fn interp_rules() {
        let xp = [1.0, 2.0, 4.0];
        let fp = [10.0, 20.0, 30.0];
        assert_eq!(interp(0.0, &xp, &fp), 10.0);
        assert_eq!(interp(5.0, &xp, &fp), 30.0);
        assert_eq!(interp(2.0, &xp, &fp), 20.0);
        assert_eq!(interp(3.0, &xp, &fp), 25.0);
        assert_eq!(interp(4.0, &xp, &fp), 30.0);
    }

    #[test]
    fn json_numbers_round_trip() {
        let v = json::parse(r#"{"a": [0.1, -2.5e-300, 1e308, NaN, -Infinity, 3], "s": "é\n"}"#).unwrap();
        let a = v.field("a").unwrap().f64s().unwrap();
        assert_eq!(a[0].to_bits(), 0.1f64.to_bits());
        assert_eq!(a[1], -2.5e-300);
        assert!(a[3].is_nan() && a[4] == f64::NEG_INFINITY && a[5] == 3.0);
        assert_eq!(v.field("s").unwrap().as_str().unwrap(), "é\n");
    }

    #[test]
    fn tree_and_logistic() {
        let m = Model::from_json(
            r#"{"type": "hgb", "n_classes": 2, "n_features": 2, "baseline": [-1.0], "trees": [[{"feature": [1, 0, 0],
            "threshold": [0.5, 0, 0], "missing_left": [true, false, false], "left": [1, 0, 0], "right": [2, 0, 0],
            "leaf": [false, true, true], "value": [0, 0.25, 2.0]}]]}"#,
        )
        .unwrap();
        let p = m.predict_proba(&[0.0, 0.2, 0.0, f64::NAN, 0.0, 0.9], 3).unwrap();
        assert_eq!(p[1], expit(-0.75));
        assert_eq!(p[3], expit(-0.75));
        assert_eq!(p[5], expit(1.0));
        assert_eq!(m.predict(&[0.0, 0.9], 1).unwrap(), vec![1.0]);
    }
}
