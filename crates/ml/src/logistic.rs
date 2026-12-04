//! sklearn 1.9.1's logistic regression with the lbfgs solver (docs/RUST.md stage 6b part 3): `LinearModelLoss`
//! over `HalfMultinomialLoss` (three or more classes) or `HalfBinomialLoss` (two), an l2 penalty and sample
//! weights; `_logistic_regression_path` (the Cs in turn, each fit starting from the last); `LogisticRegression`
//! and `LogisticRegressionCV` (stratified folds, accuracy, the best C refit from the folds' mean coefficients).
//!
//! The per-row loss kernels are sklearn's Cython ones, operation for operation (`a + b·c` fused, as clang
//! builds them on arm64); the sums over rows follow numpy's orders (`np.sum` of a row, `sum(axis=0)` row by row).
//! The two products with X are numpy's BLAS calls (`X @ W.T`, `G.T @ X`), whose summation order is the BLAS
//! library's own: here each is a plain fused dot product, so the loss and gradient agree with sklearn's to
//! rounding, and so do the fitted coefficients (to the solver's tolerance at worst).
//!
//! Layouts: X is rows × cols, C order. Classes are indices 0..k (sklearn's sorted `classes_`). The solver's
//! vector is sklearn's: for k ≥ 3 classes the (k, cols + 1) matrix in Fortran order (index c + k·j, the
//! intercepts at j = cols), for two classes cols + 1 values (the positive class's weights, then the intercept).

use crate::lbfgsb::{self, Options};
use crate::np_sum;

type Res<T> = Result<T, String>;

/// The objective `LinearModelLoss.loss_gradient` computes.
struct Loss<'a> {
    x: &'a [f64],
    rows: usize,
    cols: usize,
    /// class index per row (multinomial) or 0/1 (binary)
    y: &'a [usize],
    k: usize,
    sw: Option<&'a [f64]>,
    sw_sum: f64,
    l2: f64,
}

impl Loss<'_> {
    fn binary(&self) -> bool {
        self.k == 2
    }

    fn eval(&self, coef: &[f64], grad: &mut [f64]) -> f64 {
        if self.binary() { self.eval_binary(coef, grad) } else { self.eval_multi(coef, grad) }
    }

    fn eval_multi(&self, coef: &[f64], grad: &mut [f64]) -> f64 {
        let (n, p, k) = (self.rows, self.cols, self.k);
        // weights as cols × k (coef's own Fortran layout: w[j·k + c]), intercepts after them
        let w = &coef[..k * p];
        let b = &coef[k * p..];
        // the weights per class (k × cols), for contiguous dot products
        let mut wk = vec![0.0f64; k * p];
        for j in 0..p {
            for c in 0..k {
                wk[c * p + j] = w[j * k + c];
            }
        }
        let mut loss = vec![0.0f64; n];
        let mut gp = vec![0.0f64; n * k];
        let mut raw = vec![0.0f64; k];
        let mut pk = vec![0.0f64; k];
        for i in 0..n {
            let xi = &self.x[i * p..(i + 1) * p];
            for c in 0..k {
                raw[c] = dot(xi, &wk[c * p..(c + 1) * p]) + b[c];
            }
            // sum_exp_minus_max
            let mut mx = raw[0];
            for &v in &raw[1..] {
                if mx < v {
                    mx = v;
                }
            }
            let mut sum = 0.0f64;
            for c in 0..k {
                pk[c] = (raw[c] - mx).exp();
                sum += pk[c];
            }
            let mut li = sum.ln() + mx;
            let yi = self.y[i];
            let swi = self.sw.map(|s| s[i]);
            for c in 0..k {
                if yi == c {
                    li -= raw[c];
                }
                pk[c] /= sum;
                let hit = if yi == c { 1.0 } else { 0.0 };
                gp[i * k + c] = match swi {
                    Some(s) => (pk[c] - hit) * s,
                    None => pk[c] - hit,
                };
            }
            loss[i] = match swi {
                Some(s) => li * s,
                None => li,
            };
        }
        let mut f = np_sum(&loss) / self.sw_sum;
        f += 0.5 * self.l2 * dot(w, w);
        for v in gp.iter_mut() {
            *v /= self.sw_sum;
        }
        // grad_pointwise.T @ X, as k × cols
        let mut gx = vec![0.0f64; k * p];
        for i in 0..n {
            let xi = &self.x[i * p..(i + 1) * p];
            for c in 0..k {
                axpy(gp[i * k + c], xi, &mut gx[c * p..(c + 1) * p]);
            }
        }
        for j in 0..p {
            for c in 0..k {
                grad[c + k * j] = gx[c * p + j] + self.l2 * w[j * k + c];
            }
        }
        // sum(axis=0) of the C-ordered n × k array: the rows in turn from the first
        let mut s: Vec<f64> = gp[..k].to_vec();
        for i in 1..n {
            for c in 0..k {
                s[c] += gp[i * k + c];
            }
        }
        grad[k * p..k * p + k].copy_from_slice(&s);
        f
    }

    fn eval_binary(&self, coef: &[f64], grad: &mut [f64]) -> f64 {
        let (n, p) = (self.rows, self.cols);
        let w = &coef[..p];
        let b = coef[p];
        let mut loss = vec![0.0f64; n];
        let mut gp = vec![0.0f64; n];
        for i in 0..n {
            let xi = &self.x[i * p..(i + 1) * p];
            let raw = dot(xi, w) + b;
            let (l, g) = half_binomial(self.y[i] as f64, raw);
            match self.sw {
                Some(s) => {
                    loss[i] = s[i] * l;
                    gp[i] = s[i] * g;
                }
                None => {
                    loss[i] = l;
                    gp[i] = g;
                }
            }
        }
        let mut f = np_sum(&loss) / self.sw_sum;
        f += 0.5 * self.l2 * dot(w, w);
        for v in gp.iter_mut() {
            *v /= self.sw_sum;
        }
        // X.T @ grad_pointwise
        let mut gx = vec![0.0f64; p];
        for i in 0..n {
            let xi = &self.x[i * p..(i + 1) * p];
            axpy(gp[i], xi, &mut gx);
        }
        for j in 0..p {
            grad[j] = gx[j] + self.l2 * w[j];
        }
        grad[p] = np_sum(&gp);
        f
    }
}

/// A dot product in a fixed order on every platform: eight fused lanes (element j into lane j mod 8) joined as
/// ((0+1)+(2+3))+((4+5)+(6+7)), then the tail fused on in turn. (BLAS orders are the library's own; this one
/// vectorises and gives the same bits everywhere.)
pub(crate) fn dot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let mut l = [0.0f64; 8];
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    let (ta, tb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        for t in 0..8 {
            l[t] = x[t].mul_add(y[t], l[t]);
        }
    }
    let mut s = ((l[0] + l[1]) + (l[2] + l[3])) + ((l[4] + l[5]) + (l[6] + l[7]));
    for (x, y) in ta.iter().zip(tb) {
        s = x.mul_add(*y, s);
    }
    s
}

/// acc += g·x elementwise (fused), the order of the rows fixed by the caller.
fn axpy(g: f64, x: &[f64], acc: &mut [f64]) {
    for (a, &v) in acc.iter_mut().zip(x) {
        *a = g.mul_add(v, *a);
    }
}

/// `closs_grad_half_binomial`: (loss, gradient) for one row.
fn half_binomial(y: f64, raw: f64) -> (f64, f64) {
    if raw <= -37.0 {
        let e = raw.exp();
        ((-y).mul_add(raw, e), e - y)
    } else if raw <= -2.0 {
        let e = raw.exp();
        ((-y).mul_add(raw, e.ln_1p()), (1.0 - y).mul_add(e, -y) / (1.0 + e))
    } else if raw <= 18.0 {
        let e = (-raw).exp();
        ((1.0 - y).mul_add(raw, e.ln_1p()), (-y).mul_add(e, 1.0 - y) / (1.0 + e))
    } else {
        let e = (-raw).exp();
        ((1.0 - y).mul_add(raw, e), (-y).mul_add(e, 1.0 - y) / (1.0 + e))
    }
}

/// `LinearModelLoss.loss_gradient(coef, X, y, sample_weight, l2_reg_strength)` (y as class indices; two
/// classes take the binomial loss with y = 1 for class 1): (loss, gradient).
#[allow(clippy::too_many_arguments)]
pub fn loss_gradient(x: &[f64], rows: usize, cols: usize, y: &[usize], k: usize, sw: Option<&[f64]>, l2: f64,
                     coef: &[f64]) -> Res<(f64, Vec<f64>)> {
    let nw = if k == 2 { cols + 1 } else { k * (cols + 1) };
    if k < 2 || coef.len() != nw || x.len() != rows * cols || y.len() != rows || y.iter().any(|&c| c >= k) {
        return Err(format!("bad shapes or classes for the logistic loss (coef {} values, expected {nw})", coef.len()));
    }
    let sw_sum = match sw {
        Some(s) if s.len() == rows => np_sum(s),
        Some(_) => return Err("sample_weight needs one value per row".into()),
        None => rows as f64,
    };
    let loss = Loss { x, rows, cols, y, k, sw, sw_sum, l2 };
    let mut g = vec![0.0; nw];
    let f = loss.eval(coef, &mut g);
    Ok((f, g))
}

/// One fit of `_logistic_regression_path`: the solver's vector and scipy's iteration count.
#[derive(Debug, Clone)]
pub struct PathFit {
    pub w: Vec<f64>,
    pub n_iter: usize,
    pub nfev: usize,
    pub status: i32,
}

/// `_logistic_regression_path(X, y, Cs, solver="lbfgs", tol, max_iter, sample_weight)` for classes 0..k
/// (k ≥ 2): one fit per C, each starting from the last (the first from `w0`, or zeros).
#[allow(clippy::too_many_arguments)]
pub fn path(x: &[f64], rows: usize, cols: usize, y: &[usize], k: usize, sw: Option<&[f64]>, cs: &[f64],
            w0: Option<&[f64]>, tol: f64, max_iter: usize) -> Res<Vec<PathFit>> {
    if k < 2 {
        return Err("This solver needs samples of at least 2 classes".into());
    }
    if x.len() != rows * cols || y.len() != rows || sw.is_some_and(|s| s.len() != rows) {
        return Err("X, y and the sample weights need the same rows".into());
    }
    if let Some(&c) = y.iter().find(|&&c| c >= k) {
        return Err(format!("class index {c} out of 0..{k}"));
    }
    let nw = if k == 2 { cols + 1 } else { k * (cols + 1) };
    let mut w = match w0 {
        Some(v) if v.len() == nw => v.to_vec(),
        Some(v) => return Err(format!("initial coefficients have {} values, expected {nw}", v.len())),
        None => vec![0.0; nw],
    };
    // binary: y_bin is 1 for the positive class (classes[1])
    let yb: Vec<usize>;
    let y = if k == 2 {
        yb = y.iter().map(|&c| (c == 1) as usize).collect();
        &yb[..]
    } else {
        y
    };
    let sw_sum = match sw {
        Some(s) => np_sum(s),
        None => rows as f64,
    };
    let opts = Options { m: 10, ftol: 64.0 * f64::EPSILON, gtol: tol, maxiter: max_iter, maxfun: 15000, maxls: 50 };
    let mut out = Vec::with_capacity(cs.len());
    for &c in cs {
        let loss = Loss { x, rows, cols, y, k, sw, sw_sum, l2: 1.0 / (c * sw_sum) };
        let r = lbfgsb::minimize(|v, g| loss.eval(v, g), &w, &opts)?;
        w = r.x;
        out.push(PathFit { w: w.clone(), n_iter: r.nit.min(max_iter), nfev: r.nfev, status: r.stop.status() });
    }
    Ok(out)
}

/// A fitted model as sklearn stores it: `coef_` (outs × cols, outs = 1 for two classes, else k) and `intercept_`.
#[derive(Debug, Clone)]
pub struct Logit {
    pub coef: Vec<f64>,
    pub intercept: Vec<f64>,
    pub outs: usize,
    pub cols: usize,
    pub n_iter: usize,
}

impl Logit {
    fn from_w(w: &[f64], k: usize, cols: usize, n_iter: usize) -> Logit {
        if k == 2 {
            return Logit { coef: w[..cols].to_vec(), intercept: vec![w[cols]], outs: 1, cols, n_iter };
        }
        let mut coef = vec![0.0; k * cols];
        for c in 0..k {
            for j in 0..cols {
                coef[c * cols + j] = w[c + k * j];
            }
        }
        Logit { coef, intercept: (0..k).map(|c| w[c + k * cols]).collect(), outs: k, cols, n_iter }
    }

    /// `predict` as class indices: `X @ coef_.T + intercept_`, then `> 0` (two classes) or the first argmax.
    pub fn predict(&self, x: &[f64], rows: usize) -> Vec<usize> {
        let p = self.cols;
        (0..rows)
            .map(|i| {
                let xi = &x[i * p..(i + 1) * p];
                let d: Vec<f64> = (0..self.outs).map(|c| dot(xi, &self.coef[c * p..(c + 1) * p]) + self.intercept[c]).collect();
                if self.outs == 1 {
                    (d[0] > 0.0) as usize
                } else {
                    let mut best = 0;
                    for c in 1..d.len() {
                        if d[c] > d[best] {
                            best = c;
                        }
                    }
                    best
                }
            })
            .collect()
    }
}

/// `compute_class_weight("balanced")` per row.
fn balanced(y: &[usize], k: usize) -> Vec<f64> {
    crate::fit::balanced_weights(y, k)
}

/// `LogisticRegression(C, max_iter, tol, class_weight="balanced" or None).fit(X, y)`.
#[allow(clippy::too_many_arguments)]
pub fn logistic_fit(x: &[f64], rows: usize, cols: usize, y: &[usize], k: usize, c: f64, tol: f64,
                    max_iter: usize, balanced_weights: bool) -> Res<Logit> {
    let sw = balanced_weights.then(|| balanced(y, k));
    let fit = path(x, rows, cols, y, k, sw.as_deref(), &[c], None, tol, max_iter)?;
    Ok(Logit::from_w(&fit[0].w, k, cols, fit[0].n_iter))
}

/// `LogisticRegressionCV(Cs, cv=StratifiedKFold(folds), max_iter, tol, class_weight, refit=True)`, scored by
/// accuracy (the default while `scoring` is left at "warn").
#[derive(Debug, Clone)]
pub struct LogitCv {
    pub model: Logit,
    pub c: f64,
    /// folds × Cs, as `scores_[class]`
    pub scores: Vec<f64>,
    /// folds × Cs
    pub n_iter: Vec<usize>,
    /// folds × Cs × the solver's vector, as `coefs_paths_` before sklearn reshapes it
    pub paths: Vec<Vec<f64>>,
}

#[allow(clippy::too_many_arguments)]
pub fn logistic_cv_fit(x: &[f64], rows: usize, cols: usize, y: &[usize], k: usize, cs: &[f64], folds: usize,
                       tol: f64, max_iter: usize, balanced_weights: bool) -> Res<LogitCv> {
    if cs.is_empty() {
        return Err("Cs must not be empty".into());
    }
    if k < 2 {
        return Err("This solver needs samples of at least 2 classes in the data".into());
    }
    let splits = crate::folds::stratified_kfold(y, folds, false, None)?;
    // class weights from the whole y, as LogisticRegressionCV.fit computes them before splitting
    let sw_all = balanced_weights.then(|| balanced(y, k));
    let mut scores = Vec::with_capacity(splits.len() * cs.len());
    let mut n_iter = Vec::new();
    let mut paths = Vec::new();
    for (train, test) in &splits {
        let sub = |idx: &[usize]| -> Vec<f64> { idx.iter().flat_map(|&i| x[i * cols..(i + 1) * cols].iter().copied()).collect() };
        let xt = sub(train);
        let yt: Vec<usize> = train.iter().map(|&i| y[i]).collect();
        let swt: Option<Vec<f64>> = sw_all.as_ref().map(|s| train.iter().map(|&i| s[i]).collect());
        let fits = path(&xt, train.len(), cols, &yt, k, swt.as_deref(), cs, None, tol, max_iter)?;
        let xs = sub(test);
        for f in fits {
            let m = Logit::from_w(&f.w, k, cols, f.n_iter);
            let pred = m.predict(&xs, test.len());
            let hits = pred.iter().zip(test).filter(|&(p, &i)| *p == y[i]).count();
            scores.push(hits as f64 / test.len() as f64);
            n_iter.push(f.n_iter);
            paths.push(f.w);
        }
    }
    // scores.sum(axis=0) over the folds, the first best C
    let nc = cs.len();
    let mut sums = scores[..nc].to_vec();
    for f in 1..splits.len() {
        for c in 0..nc {
            sums[c] += scores[f * nc + c];
        }
    }
    let mut best = 0;
    for c in 1..nc {
        if sums[c] > sums[best] {
            best = c;
        }
    }
    // np.mean over the folds of the coefficients at the best C: the folds added in order, divided by their count
    let nw = paths[0].len();
    let mut init = paths[best].clone();
    for f in 1..splits.len() {
        for (a, b) in init.iter_mut().zip(&paths[f * nc + best]) {
            *a += b;
        }
    }
    let nf = splits.len() as f64;
    init.iter_mut().for_each(|v| *v /= nf);
    debug_assert_eq!(init.len(), nw);
    let fit = path(x, rows, cols, y, k, sw_all.as_deref(), &[cs[best]], Some(&init), tol, max_iter)?;
    Ok(LogitCv { model: Logit::from_w(&fit[0].w, k, cols, fit[0].n_iter), c: cs[best], scores, n_iter, paths })
}
