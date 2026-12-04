//! Fitting the exact estimators the way scikit-learn 1.9.1 (with scipy 1.17) fits them (docs/RUST.md stage 6b):
//! `StandardScaler`, `IsotonicRegression` and `class_weight="balanced"`. Each gives sklearn's bits.

use crate::Res;

/// A fitted `StandardScaler` (with_mean and with_std on).
#[derive(Debug, Clone)]
pub struct Scaler {
    pub mean: Vec<f64>,
    pub var: Vec<f64>,
    pub scale: Vec<f64>,
    /// non-NaN rows per column (`n_samples_seen_`)
    pub seen: Vec<f64>,
}

/// numpy's `nansum(axis=0)` of a C-ordered rows × cols array: rows added one after another into each column, the
/// first row as the start.
pub(crate) fn col_sums(x: &[f64], rows: usize, cols: usize, f: impl Fn(f64) -> f64) -> Vec<f64> {
    let g = |v: f64| if v.is_nan() { 0.0 } else { f(v) };
    // (a single column is contiguous: numpy's pairwise sum from the first element)
    if cols == 1 {
        let v: Vec<f64> = x.iter().map(|&v| g(v)).collect();
        return vec![crate::pairwise(&v)];
    }
    let mut s: Vec<f64> = x[..cols].iter().map(|&v| g(v)).collect();
    for r in 1..rows {
        for (c, acc) in s.iter_mut().enumerate() {
            *acc += g(x[r * cols + c]);
        }
    }
    s
}

/// `StandardScaler().fit(X)`: `_incremental_mean_and_var` from zero (the corrected two-pass variance), then
/// `_is_constant_feature` and `_handle_zeros_in_scale`. NaN is left out per column, as sklearn does.
pub fn scaler_fit(x: &[f64], rows: usize, cols: usize) -> Res<Scaler> {
    if rows == 0 || cols == 0 || x.len() != rows * cols {
        return Err(format!("StandardScaler needs a non-empty rows × cols array (got {} values for {rows} × {cols})", x.len()));
    }
    if x.iter().any(|v| v.is_infinite()) {
        return Err("Input X contains infinity.".into());
    }
    let sum = col_sums(x, rows, cols, |v| v);
    // new_sample_count = n - nansum(isnan(X)) (a float sum of 0/1, exact)
    let seen: Vec<f64> = (0..cols)
        .map(|c| rows as f64 - (0..rows).filter(|&r| x[r * cols + c].is_nan()).count() as f64)
        .collect();
    let mean: Vec<f64> = sum.iter().zip(&seen).map(|(s, n)| (0.0 + s) / n).collect();
    let t: Vec<f64> = sum.iter().zip(&seen).map(|(s, n)| s / n).collect();
    let temp: Vec<f64> = x.iter().enumerate().map(|(i, v)| v - t[i % cols]).collect();
    let corr = col_sums(&temp, rows, cols, |v| v);
    let sq = col_sums(&temp, rows, cols, |v| v * v);
    let var: Vec<f64> = (0..cols).map(|c| (sq[c] - corr[c] * corr[c] / seen[c]) / seen[c]).collect();
    // n_samples_seen_ is one integer when every column saw the same count; the bound is the same either way
    let eps = f64::EPSILON;
    let scale = (0..cols)
        .map(|c| {
            let n = seen[c];
            let bound = n * eps * var[c] + (n * mean[c] * eps).powi(2);
            if var[c] <= bound { 1.0 } else { var[c].sqrt() }
        })
        .collect();
    Ok(Scaler { mean, var, scale, seen })
}

/// A fitted `IsotonicRegression` (`X_thresholds_`, `y_thresholds_`, `X_min_`, `X_max_`).
#[derive(Debug, Clone)]
pub struct Isotonic {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub x_min: f64,
    pub x_max: f64,
}

/// scipy.optimize's `pava` (Busing 2022, as scipy 1.17 has it), in place; returns the number of blocks. scipy's
/// macOS arm64 build fuses the three weighted sums into FMAs (clang's default contraction; 3 `fmadd` in
/// _pava_pybind): `mul_add` gives those bits on every platform (and is the more exact of the two).
fn pava(x: &mut [f64], w: &mut [f64]) -> usize {
    let n = x.len();
    let mut r = vec![0usize; n + 1];
    r[1] = 1;
    let mut b = 0usize;
    let (mut xb_prev, mut wb_prev) = (x[0], w[0]);
    let mut i = 1;
    while i < n {
        b += 1;
        let (mut xb, mut wb) = (x[i], w[i]);
        if xb_prev >= xb {
            b -= 1;
            let mut sb = wb_prev.mul_add(xb_prev, wb * xb);
            wb += wb_prev;
            xb = sb / wb;
            while i < n - 1 && xb >= x[i + 1] {
                i += 1;
                sb = w[i].mul_add(x[i], sb);
                wb += w[i];
                xb = sb / wb;
            }
            while b > 0 && x[b - 1] >= xb {
                b -= 1;
                sb = w[b].mul_add(x[b], sb);
                wb += w[b];
                xb = sb / wb;
            }
        }
        x[b] = xb;
        xb_prev = xb;
        w[b] = wb;
        wb_prev = wb;
        r[b + 1] = i + 1;
        i += 1;
    }
    let mut f = n as isize - 1;
    for k in (0..=b).rev() {
        let t = r[k] as isize;
        let xk = x[k];
        let mut j = f;
        while j >= t {
            x[j as usize] = xk;
            j -= 1;
        }
        f = t - 1;
    }
    b + 1
}

/// `IsotonicRegression(y_min, y_max, increasing).fit(X, y, sample_weight)`: rows with weight 0 dropped, lexsort
/// by (X, y), duplicate X (within float64's resolution, 1e-15) merged to their weighted mean, scipy's PAVA, the
/// clip to [y_min, y_max], then the interior points equal to both neighbours trimmed.
pub fn isotonic_fit(x: &[f64], y: &[f64], w: Option<&[f64]>, y_min: Option<f64>, y_max: Option<f64>, increasing: bool) -> Res<Isotonic> {
    if x.len() != y.len() || w.is_some_and(|w| w.len() != x.len()) {
        return Err("Found input variables with inconsistent numbers of samples".into());
    }
    if x.is_empty() {
        return Err("Found array with 0 sample(s) while a minimum of 1 is required.".into());
    }
    if x.iter().chain(y).chain(w.unwrap_or(&[])).any(|v| !v.is_finite()) {
        return Err("Input contains NaN or infinity.".into());
    }
    let ones = vec![1.0; x.len()];
    let w = w.unwrap_or(&ones);
    let mut idx: Vec<usize> = (0..x.len()).filter(|&i| w[i] > 0.0).collect();
    // np.lexsort((y, X)) is stable
    idx.sort_by(|&a, &b| x[a].partial_cmp(&x[b]).unwrap().then(y[a].partial_cmp(&y[b]).unwrap()));
    // _make_unique
    let (mut ux, mut uy, mut uw) = (Vec::new(), Vec::new(), Vec::new());
    let eps = 1e-15; // np.finfo(np.float64).resolution
    let mut cur_x = x[idx[0]];
    let (mut cur_y, mut cur_w) = (0.0f64, 0.0f64);
    for &j in &idx {
        let v = x[j];
        if v - cur_x >= eps {
            ux.push(cur_x);
            uw.push(cur_w);
            uy.push(cur_y / cur_w);
            cur_x = v;
            cur_w = w[j];
            cur_y = y[j] * w[j];
        } else {
            cur_w += w[j];
            cur_y = y[j].mul_add(w[j], cur_y); // fused in sklearn's arm64 build too
        }
    }
    ux.push(cur_x);
    uw.push(cur_w);
    uy.push(cur_y / cur_w);
    // scipy.optimize.isotonic_regression: decreasing runs on the reversed arrays
    if !increasing {
        uy.reverse();
        uw.reverse();
    }
    pava(&mut uy, &mut uw);
    if !increasing {
        uy.reverse();
    }
    if y_min.is_some() || y_max.is_some() {
        let (lo, hi) = (y_min.unwrap_or(f64::NEG_INFINITY), y_max.unwrap_or(f64::INFINITY));
        for v in uy.iter_mut() {
            // np.clip: min(max(v, lo), hi)
            *v = v.max(lo).min(hi);
        }
    }
    let x_min = ux.iter().cloned().fold(f64::INFINITY, f64::min);
    let x_max = ux.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let n = uy.len();
    let keep: Vec<bool> = (0..n).map(|i| i == 0 || i == n - 1 || uy[i] != uy[i - 1] || uy[i] != uy[i + 1]).collect();
    let xs = ux.iter().zip(&keep).filter(|(_, k)| **k).map(|(v, _)| *v).collect();
    let ys = uy.iter().zip(&keep).filter(|(_, k)| **k).map(|(v, _)| *v).collect();
    Ok(Isotonic { x: xs, y: ys, x_min, x_max })
}

/// `compute_class_weight("balanced")` spread onto the rows: n / (n_classes · count of the row's class).
/// `y` holds class indices 0..n_classes.
pub fn balanced_weights(y: &[usize], n_classes: usize) -> Vec<f64> {
    let mut counts = vec![0usize; n_classes];
    for &c in y {
        counts[c] += 1;
    }
    let per: Vec<f64> = counts.iter().map(|&c| y.len() as f64 / (n_classes as f64 * c as f64)).collect();
    y.iter().map(|&c| per[c]).collect()
}
