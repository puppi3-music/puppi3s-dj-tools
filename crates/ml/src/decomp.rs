//! The fits that need a matrix decomposition, done the way scikit-learn 1.9.1 does them (docs/RUST.md stage 6b
//! part 2), on faer: `RidgeCV` (its efficient leave-one-out, `_RidgeGCV`), `PCA` by exact SVD (`_fit_full` with
//! `svd_flip`), and the kNN fit (the rows kept). LAPACK's and faer's rounding differ, so these agree with sklearn
//! to about 1e-12, not bit for bit; the chosen alpha is the same.

use crate::Res;
use crate::fit::col_sums;
use faer::{Mat, Side};

fn finite(x: &[f64], what: &str) -> Res<()> {
    if x.iter().any(|v| !v.is_finite()) {
        return Err(format!("Input {what} contains NaN or infinity."));
    }
    Ok(())
}

/// numpy's `mean(axis=0)` of a C-ordered rows × cols array (rows added in order; one column pairwise).
fn col_means(x: &[f64], rows: usize, cols: usize) -> Vec<f64> {
    col_sums(x, rows, cols, |v| v).into_iter().map(|s| s / rows as f64).collect()
}

fn centred(x: &[f64], rows: usize, cols: usize, mean: &[f64]) -> Mat<f64> {
    Mat::from_fn(rows, cols, |i, j| x[i * cols + j] - mean[j])
}

/// The self-adjoint eigendecomposition, eigenvalues ascending as LAPACK's `syevd` gives them.
fn eigh(m: &Mat<f64>) -> Res<(Vec<f64>, Mat<f64>)> {
    let e = m.self_adjoint_eigen(Side::Lower).map_err(|e| format!("eigendecomposition failed: {e:?}"))?;
    let n = m.nrows();
    let w: Vec<f64> = (0..n).map(|i| e.S()[i]).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| w[a].total_cmp(&w[b]));
    let u = e.U();
    Ok((order.iter().map(|&i| w[i]).collect(), Mat::from_fn(n, n, |i, j| u[(i, order[j])])))
}

/// A fitted `RidgeCV` (fit_intercept, no sample weights, the default scoring: leave-one-out squared error).
#[derive(Debug, Clone)]
pub struct Ridge {
    pub alpha: f64,
    /// outs × cols, row-major (sklearn's `coef_`)
    pub coef: Vec<f64>,
    pub intercept: Vec<f64>,
    /// `best_score_`: minus the mean leave-one-out squared error at `alpha`
    pub score: f64,
    /// the mode `gcv_mode="auto"` picked: the Gram matrix X Xᵀ (rows ≤ cols), else the covariance Xᵀ X
    pub gram: bool,
}

/// `RidgeCV(alphas).fit(X, y)` with `y` rows × outs (outs = 1 for a 1-d y): `_preprocess_data` centring, then
/// `_RidgeGCV` in the mode `auto` picks; `alpha_` is the first alpha with the best score (strictly better wins).
pub fn ridge_cv_fit(x: &[f64], rows: usize, cols: usize, y: &[f64], outs: usize, alphas: &[f64]) -> Res<Ridge> {
    if rows < 2 || cols == 0 || outs == 0 || x.len() != rows * cols || y.len() != rows * outs {
        return Err(format!("RidgeCV needs rows × cols X and rows × outs y (got {} and {} values for {rows} × {cols}, {outs})",
                           x.len(), y.len()));
    }
    if alphas.is_empty() || alphas.iter().any(|&a| !(a > 0.0 && a.is_finite())) {
        return Err("RidgeCV alphas must be finite and > 0".into());
    }
    finite(x, "X")?;
    finite(y, "y")?;
    let n = rows as f64;
    let x_off = col_means(x, rows, cols);
    let y_off = col_means(y, rows, outs);
    let xc = centred(x, rows, cols, &x_off);
    let yc = centred(y, rows, outs, &y_off);
    let ones = Mat::<f64>::from_fn(rows, 1, |_, _| 1.0);
    let gram = rows <= cols;

    // per alpha: the leave-one-out errors (rows × outs) and what the coefficients need
    let mut best: Option<(f64, f64, Mat<f64>)> = None; // (score, alpha, c or coef)
    let mut score_of = |looe: &Mat<f64>, alpha: f64, keep: Mat<f64>| {
        // np.mean(-looe**2) over the C-ordered array: one pairwise sum
        let sq: Vec<f64> = (0..rows).flat_map(|i| (0..outs).map(move |o| (i, o))).map(|(i, o)| -(looe[(i, o)] * looe[(i, o)])).collect();
        let s = col_sums(&sq, sq.len(), 1, |v| v)[0] / sq.len() as f64;
        if best.as_ref().is_none_or(|b| s > b.0) {
            best = Some((s, alpha, keep));
        }
    };
    if gram {
        let k = &xc * xc.transpose();
        let (w, q) = eigh(&k)?;
        let qty = q.transpose() * &yc;
        let qt1 = q.transpose() * &ones;
        for &a in alphas {
            let d: Vec<f64> = w.iter().map(|&e| 1.0 / (e + a)).collect();
            let dq = Mat::from_fn(rows, outs, |j, o| d[j] * qty[(j, o)]);
            let c = &q * &dq;
            let g = &q * Mat::from_fn(rows, 1, |j, _| d[j] * qt1[(j, 0)]);
            let looe = Mat::from_fn(rows, outs, |i, o| {
                let diag: f64 = (0..rows).map(|j| d[j] * q[(i, j)] * q[(i, j)]).sum::<f64>() - g[(i, 0)] / n;
                c[(i, o)] / diag
            });
            score_of(&looe, a, c);
        }
    } else {
        let cov = xc.transpose() * &xc;
        let (w, v) = eigh(&cov)?;
        let xty = xc.transpose() * &yc;
        let xt1 = xc.transpose() * &ones;
        for &a in alphas {
            let hinv = Mat::from_fn(cols, cols, |i, j| (0..cols).map(|k| v[(i, k)] / (w[k] + a) * v[(j, k)]).sum::<f64>());
            let h_xty = &hinv * &xty;
            let x_h_xty = &xc * &h_xty;
            let x_h_xt1 = &xc * (&hinv * &xt1);
            let xh = &xc * &hinv;
            let looe = Mat::from_fn(rows, outs, |i, o| {
                let xax: f64 = (0..cols).map(|k| xh[(i, k)] * xc[(i, k)]).sum();
                let diag = 1.0 - xax - (1.0 - x_h_xt1[(i, 0)]) / n;
                (yc[(i, o)] - x_h_xty[(i, o)]) / diag
            });
            score_of(&looe, a, h_xty);
        }
    }
    let (score, alpha, keep) = best.ok_or("no alpha")?;
    let coef_m = if gram { xc.transpose() * &keep } else { keep }; // cols × outs
    let coef: Vec<f64> = (0..outs).flat_map(|o| (0..cols).map(move |j| (o, j))).map(|(o, j)| coef_m[(j, o)]).collect();
    let intercept = (0..outs)
        .map(|o| y_off[o] - crate::dot(&x_off, &coef[o * cols..(o + 1) * cols]))
        .collect();
    Ok(Ridge { alpha, coef, intercept, score, gram })
}

/// A fitted `PCA(n_components=k, svd_solver="full")`.
#[derive(Debug, Clone)]
pub struct Pca {
    pub mean: Vec<f64>,
    /// k × cols, row-major (`components_`)
    pub components: Vec<f64>,
    /// the k largest singular values (`singular_values_`)
    pub singular: Vec<f64>,
    /// rows × k: what `fit_transform` returns, U·S (a pipeline hands this to the next step)
    pub transformed: Vec<f64>,
}

/// `PCA._fit_full`: centre, thin SVD, `svd_flip(u_based_decision=False)` (each row of Vᵀ made positive at its
/// largest absolute value, the first such on a tie), keep the first k.
pub fn pca_fit(x: &[f64], rows: usize, cols: usize, k: usize) -> Res<Pca> {
    if rows == 0 || cols == 0 || x.len() != rows * cols {
        return Err(format!("PCA needs a non-empty rows × cols array (got {} values for {rows} × {cols})", x.len()));
    }
    if k > rows.min(cols) {
        return Err(format!("n_components={k} must be between 0 and min(n_samples, n_features)={} with svd_solver='full'",
                           rows.min(cols)));
    }
    finite(x, "X")?;
    let mean = col_means(x, rows, cols);
    let xc = centred(x, rows, cols, &mean);
    let svd = xc.thin_svd().map_err(|e| format!("SVD failed: {e:?}"))?;
    let (u, s, v) = (svd.U(), svd.S(), svd.V());
    let m = rows.min(cols);
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| s[b].total_cmp(&s[a]));
    let mut components = Vec::with_capacity(k * cols);
    let mut singular = Vec::with_capacity(k);
    let mut transformed = vec![0.0; rows * k];
    for (r, &j) in order.iter().take(k).enumerate() {
        let row: Vec<f64> = (0..cols).map(|c| v[(c, j)]).collect();
        let mut at = 0;
        for (c, val) in row.iter().enumerate() {
            if val.abs() > row[at].abs() {
                at = c;
            }
        }
        let sign = if row[at] > 0.0 { 1.0 } else if row[at] < 0.0 { -1.0 } else { 0.0 };
        components.extend(row.iter().map(|val| val * sign));
        singular.push(s[j]);
        for i in 0..rows {
            transformed[i * k + r] = u[(i, j)] * sign * s[j];
        }
    }
    Ok(Pca { mean, components, singular, transformed })
}

/// The kNN fit: the training rows and targets kept as they are (`_fit_X`, `_y`).
#[derive(Debug, Clone)]
pub struct Knn {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub k: usize,
}

pub fn knn_fit(x: &[f64], rows: usize, cols: usize, y: &[f64], k: usize) -> Res<Knn> {
    if rows == 0 || cols == 0 || x.len() != rows * cols || y.len() != rows {
        return Err(format!("kNN needs rows × cols X and one y per row (got {} and {} values for {rows} × {cols})", x.len(), y.len()));
    }
    if k == 0 || k > rows {
        return Err(format!("Expected n_neighbors <= n_samples_fit, but n_neighbors = {k}, n_samples_fit = {rows}"));
    }
    finite(x, "X")?;
    Ok(Knn { x: x.to_vec(), y: y.to_vec(), k })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ridge_recovers_a_line() {
        // y = 2 x0 - x1 + 3, tiny alpha: coef ≈ (2, -1), intercept ≈ 3, in both modes
        let pts = [(0.0, 1.0), (1.0, 0.0), (2.0, 3.0), (3.0, 1.0), (4.0, 5.0), (5.0, 2.0)];
        let x: Vec<f64> = pts.iter().flat_map(|&(a, b)| [a, b]).collect();
        let y: Vec<f64> = pts.iter().map(|&(a, b)| 2.0 * a - b + 3.0).collect();
        let r = ridge_cv_fit(&x, 6, 2, &y, 1, &[1e-9, 1.0]).unwrap();
        assert!(!r.gram && r.alpha == 1e-9);
        assert!((r.coef[0] - 2.0).abs() < 1e-6 && (r.coef[1] + 1.0).abs() < 1e-6 && (r.intercept[0] - 3.0).abs() < 1e-6);
    }

    #[test]
    fn pca_signs_and_shapes() {
        let x = [1.0, 2.0, 3.0, 2.0, 4.0, 7.0, 3.0, 6.0, 8.0, 4.0, 8.0, 15.0];
        let p = pca_fit(&x, 4, 3, 2).unwrap();
        assert_eq!((p.components.len(), p.transformed.len()), (6, 8));
        for r in 0..2 {
            let row = &p.components[r * 3..r * 3 + 3];
            let big = row.iter().copied().fold(0.0f64, |m, v| if v.abs() > m.abs() { v } else { m });
            assert!(big > 0.0);
        }
        assert!(p.singular[0] >= p.singular[1]);
    }
}
