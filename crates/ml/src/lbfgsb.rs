//! scipy 1.17's L-BFGS-B (`scipy/optimize/__lbfgsb.c`, the C translation of Zhu, Byrd, Lu and Nocedal's
//! L-BFGS-B 3.0) as `scipy.optimize.minimize(method="L-BFGS-B")` drives it, for problems without bounds: that is
//! all sklearn's logistic regression asks of it (docs/RUST.md stage 6b part 3).
//!
//! Ported routine by routine from the C, in its order of operations: `mainlb` (the loop, its restarts and stops),
//! `cauchy` (with no bounds and no correction pairs, as it is reached here: x − g/θ), `freev`, `formk`, `formt`,
//! `cmprlb`, `subsm`, `lnsrlb`, `matupd`, `projgr`, and Moré–Thuente's `dcsrch`/`dcstep`. The matrices are kept
//! column-major, as in the C. `a + b·c` in one C expression is fused (clang contracts those on arm64; Rust's
//! `mul_add` gives the same bits everywhere). The BLAS and LAPACK calls (`ddot`, `dnrm2`, `daxpy`, `dpotrf`,
//! `dtrtrs`) are the reference algorithms with fused updates; scipy's macOS wheel links Accelerate, whose
//! summation order is its own, so results agree with scipy's to rounding, not bit for bit.
//!
//! The driver is `_minimize_lbfgsb`'s: the iteration count goes up at each new iterate and `maxiter` is checked
//! there, before the convergence tests; an evaluation at the point last evaluated is not repeated (scipy's
//! `ScalarFunction` cache), so `nfev` counts as scipy's does.

/// Why the run stopped, as scipy's `task` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// CONVERGENCE: NORM OF PROJECTED GRADIENT <= PGTOL
    Gradient,
    /// CONVERGENCE: RELATIVE REDUCTION OF F <= FACTR*EPSMCH
    Reduction,
    /// STOP: TOTAL NO. OF ITERATIONS REACHED LIMIT
    MaxIter,
    /// STOP: TOTAL NO. OF F,G EVALUATIONS EXCEEDS LIMIT
    MaxFun,
    /// ABNORMAL: the line search failed with no correction pairs left to drop
    Abnormal,
}

impl Stop {
    /// scipy's `status`: 0 converged, 1 a limit, 2 otherwise.
    pub fn status(self) -> i32 {
        match self {
            Stop::Gradient | Stop::Reduction => 0,
            Stop::MaxIter | Stop::MaxFun => 1,
            Stop::Abnormal => 2,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Result {
    pub x: Vec<f64>,
    pub f: f64,
    pub g: Vec<f64>,
    /// scipy's `nit`
    pub nit: usize,
    pub nfev: usize,
    pub stop: Stop,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// maxcor
    pub m: usize,
    pub ftol: f64,
    pub gtol: f64,
    pub maxiter: usize,
    pub maxfun: usize,
    pub maxls: usize,
}

impl Default for Options {
    /// `_minimize_lbfgsb`'s defaults.
    fn default() -> Self {
        Options { m: 10, ftol: 2.2204460492503131e-09, gtol: 1e-5, maxiter: 15000, maxfun: 15000, maxls: 20 }
    }
}

const EPSMACH: f64 = 2.220446049250313e-016;

fn ddot(a: &[f64], b: &[f64]) -> f64 {
    let mut s = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        s = x.mul_add(*y, s);
    }
    s
}

fn dnrm2(a: &[f64]) -> f64 {
    ddot(a, a).sqrt()
}

/// LAPACK's dpotf2, upper: A = UᵀU in place on the leading n × n of a column-major array with leading dimension
/// `lda`. Returns `info` (0, or the 1-based column that is not positive).
fn dpotrf(a: &mut [f64], off: usize, lda: usize, n: usize) -> i32 {
    let at = |i: usize, j: usize| off + i + lda * j;
    for j in 0..n {
        let mut s = 0.0;
        for k in 0..j {
            s = a[at(k, j)].mul_add(a[at(k, j)], s);
        }
        let ajj = a[at(j, j)] - s;
        if ajj <= 0.0 || ajj.is_nan() {
            a[at(j, j)] = ajj;
            return j as i32 + 1;
        }
        let ajj = ajj.sqrt();
        a[at(j, j)] = ajj;
        let r = 1.0 / ajj;
        for c in j + 1..n {
            let mut s = 0.0;
            for k in 0..j {
                s = a[at(k, c)].mul_add(a[at(k, j)], s);
            }
            a[at(j, c)] = (a[at(j, c)] - s) * r;
        }
    }
    0
}

/// LAPACK's dtrtrs for an upper, non-unit triangle (column-major, at `aoff` with leading dimension `lda`), `trans`
/// for Uᵀ: solves in place the `nrhs` columns of B (at `boff`, leading dimension `ldb`). B may share A's storage
/// (formk solves the block right of the triangle). Returns `info`: the 1-based index of a zero diagonal, or 0.
fn dtrtrs(buf: &mut [f64], aoff: usize, lda: usize, trans: bool, n: usize, nrhs: usize, boff: usize, ldb: usize) -> i32 {
    for i in 0..n {
        if buf[aoff + i + lda * i] == 0.0 {
            return i as i32 + 1;
        }
    }
    for j in 0..nrhs {
        let b = |i: usize| boff + i + ldb * j;
        if trans {
            for i in 0..n {
                let mut t = buf[b(i)];
                for k in 0..i {
                    t = (-buf[aoff + k + lda * i]).mul_add(buf[b(k)], t);
                }
                buf[b(i)] = t / buf[aoff + i + lda * i];
            }
        } else {
            for k in (0..n).rev() {
                if buf[b(k)] != 0.0 {
                    buf[b(k)] /= buf[aoff + k + lda * k];
                    let bk = buf[b(k)];
                    for i in 0..k {
                        buf[b(i)] = (-bk).mul_add(buf[aoff + i + lda * k], buf[b(i)]);
                    }
                }
            }
        }
    }
    0
}

/// The limited-memory matrices (column-major as in the C: `ws`/`wy` are n × m, `sy`/`ss`/`wt` m × m, `wn`/`snd`
/// 2m × 2m).
struct Mem {
    n: usize,
    m: usize,
    ws: Vec<f64>,
    wy: Vec<f64>,
    sy: Vec<f64>,
    ss: Vec<f64>,
    wt: Vec<f64>,
    wn: Vec<f64>,
    snd: Vec<f64>,
    col: usize,
    head: usize,
    itail: usize,
    theta: f64,
    iupdat: usize,
    updatd: bool,
}

impl Mem {
    fn new(n: usize, m: usize) -> Mem {
        Mem {
            n,
            m,
            ws: vec![0.0; n * m],
            wy: vec![0.0; n * m],
            sy: vec![0.0; m * m],
            ss: vec![0.0; m * m],
            wt: vec![0.0; m * m],
            wn: vec![0.0; 4 * m * m],
            snd: vec![0.0; 4 * m * m],
            col: 0,
            head: 0,
            itail: 0,
            theta: 1.0,
            iupdat: 0,
            updatd: false,
        }
    }

    /// mainlb's reset after a failed factorisation or line search: drop the correction pairs.
    fn reset(&mut self) {
        self.col = 0;
        self.head = 0;
        self.theta = 1.0;
        self.iupdat = 0;
        self.updatd = false;
    }

    /// `formk` with every variable free (`nsub` = n, `ind` the identity, nothing entering or leaving): the
    /// middle matrix of the subspace step, factorised. Returns `info` (0, -1 or -2).
    fn formk(&mut self) -> i32 {
        let (n, m, col, head, theta) = (self.n, self.m, self.col, self.head, self.theta);
        let m2 = 2 * m;
        let (ws, wy, wn1) = (&self.ws, &self.wy, &mut self.snd);
        let upcl;
        if self.updatd {
            if self.iupdat > m {
                // shift the old part of wn1 up and left by one
                for jy in 0..m - 1 {
                    let js = m + jy;
                    let len = m - (jy + 1);
                    for t in 0..len {
                        wn1[jy + m2 * jy + t] = wn1[(jy + 1) + m2 * (jy + 1) + t];
                        wn1[js + m2 * js + t] = wn1[(js + 1) + m2 * (js + 1) + t];
                    }
                    for t in 0..m - 1 {
                        wn1[m + m2 * jy + t] = wn1[(m + 1) + m2 * (jy + 1) + t];
                    }
                }
            }
            // the new row (Y'Y over the free set) and column (S'S and the lower S'Y over the active set: empty)
            let iy = col - 1;
            let is = m + col - 1;
            let mut ipntr = head + col - 1;
            if ipntr >= m {
                ipntr -= m;
            }
            let mut jpntr = head;
            for jy in 0..col {
                let js = m + jy;
                let mut t1 = 0.0f64;
                for k1 in 0..n {
                    t1 = wy[k1 + n * ipntr].mul_add(wy[k1 + n * jpntr], t1);
                }
                wn1[iy + m2 * jy] = t1;
                wn1[is + m2 * js] = 0.0;
                wn1[is + m2 * jy] = 0.0;
                jpntr = (jpntr + 1) % m;
            }
            let jy = col - 1;
            let mut jpntr = head + col - 1;
            if jpntr >= m {
                jpntr -= m;
            }
            let mut ipntr = head;
            for i in 0..col {
                let is = m + i;
                let mut t3 = 0.0f64;
                for k1 in 0..n {
                    t3 = ws[k1 + n * ipntr].mul_add(wy[k1 + n * jpntr], t3);
                }
                ipntr = (ipntr + 1) % m;
                wn1[is + m2 * jy] = t3;
            }
            upcl = col - 1;
        } else {
            upcl = col;
        }
        // (the updates for entering and leaving variables add nothing here: none enter or leave)
        let _ = upcl;
        let wn = &mut self.wn;
        for iy in 0..col {
            let is = col + iy;
            let is1 = m + iy;
            for jy in 0..=iy {
                let js = col + jy;
                let js1 = m + jy;
                wn[jy + m2 * iy] = wn1[iy + m2 * jy] / theta;
                wn[js + m2 * is] = wn1[is1 + m2 * js1] * theta;
            }
            for jy in 0..iy {
                wn[jy + m2 * is] = -wn1[is1 + m2 * jy];
            }
            for jy in iy..col {
                wn[jy + m2 * is] = wn1[is1 + m2 * jy];
            }
            wn[iy + m2 * iy] += self.sy[iy + m * iy];
        }
        if dpotrf(wn, 0, m2, col) != 0 {
            return -1;
        }
        let col2 = 2 * col;
        dtrtrs(wn, 0, m2, true, col, col, m2 * col, m2);
        for is in col..col2 {
            for js in is..col2 {
                let mut s = 0.0f64;
                for k in 0..col {
                    s = wn[k + m2 * is].mul_add(wn[k + m2 * js], s);
                }
                wn[is + m2 * js] += s;
            }
        }
        if dpotrf(wn, col + m2 * col, m2, col) != 0 {
            return -2;
        }
        0
    }

    /// `formt`: the upper half of T = θ·S'S + L·D⁻¹·L', factorised. Returns `info` (0 or -3).
    fn formt(&mut self) -> i32 {
        let (m, col, theta) = (self.m, self.col, self.theta);
        let (wt, sy, ss) = (&mut self.wt, &self.sy, &self.ss);
        for j in 0..col {
            wt[m * j] = theta * ss[m * j];
        }
        for i in 1..col {
            for j in i..col {
                let k1 = i.min(j);
                let mut ddum = 0.0f64;
                for k in 0..k1 {
                    ddum += (sy[i + m * k] * sy[j + m * k]) / sy[k + m * k];
                }
                wt[i + m * j] = theta.mul_add(ss[i + m * j], ddum);
            }
        }
        if dpotrf(wt, 0, m, col) != 0 {
            return -3;
        }
        0
    }

    /// `matupd`: store the new pair (s = d, y = r) and update S'Y, S'S and θ.
    fn matupd(&mut self, d: &[f64], r: &[f64], rr: f64, dr: f64, stp: f64, dtd: f64) {
        let (n, m) = (self.n, self.m);
        if self.iupdat <= m {
            self.col = self.iupdat;
            self.itail = (self.head + self.iupdat - 1) % m;
        } else {
            self.itail = (self.itail + 1) % m;
            self.head = (self.head + 1) % m;
        }
        let it = self.itail;
        self.ws[it * n..(it + 1) * n].copy_from_slice(d);
        self.wy[it * n..(it + 1) * n].copy_from_slice(r);
        self.theta = rr / dr;
        let col = self.col;
        if self.iupdat > m {
            for j in 1..col {
                for t in 0..j {
                    self.ss[m * (j - 1) + t] = self.ss[1 + m * j + t];
                }
                for t in 0..col - j {
                    self.sy[(j - 1) + m * (j - 1) + t] = self.sy[j + m * j + t];
                }
            }
        }
        let mut pointr = self.head;
        for j in 0..col - 1 {
            self.sy[col - 1 + m * j] = ddot(d, &self.wy[pointr * n..(pointr + 1) * n]);
            self.ss[j + m * (col - 1)] = ddot(&self.ws[pointr * n..(pointr + 1) * n], d);
            pointr = (pointr + 1) % m;
        }
        self.ss[(col - 1) + m * (col - 1)] = if stp == 1.0 { dtd } else { stp * stp * dtd };
        self.sy[(col - 1) + m * (col - 1)] = dr;
    }

    /// `cmprlb` without bounds (r = −g) and `subsm` with every variable free: the subspace step from the Cauchy
    /// point z, added to z in place. Returns `info` from the triangular solves.
    fn subspace_step(&self, g: &[f64], z: &mut [f64]) -> i32 {
        let (n, m, col, head, theta) = (self.n, self.m, self.col, self.head, self.theta);
        let mut d: Vec<f64> = g.iter().map(|v| -v).collect();
        let m2 = 2 * m;
        let mut wv = vec![0.0f64; m2];
        let mut pointr = head;
        for i in 0..col {
            let (mut t1, mut t2) = (0.0f64, 0.0f64);
            for k in 0..n {
                t1 = self.wy[k + n * pointr].mul_add(d[k], t1);
                t2 = self.ws[k + n * pointr].mul_add(d[k], t2);
            }
            wv[i] = t1;
            wv[col + i] = theta * t2;
            pointr = (pointr + 1) % m;
        }
        let col2 = 2 * col;
        // dtrtrs on wn's leading 2col × 2col (wn and wv are separate arrays: solve on a joined buffer)
        let mut buf = Vec::with_capacity(self.wn.len() + m2);
        buf.extend_from_slice(&self.wn);
        buf.extend_from_slice(&wv);
        let boff = self.wn.len();
        let info = dtrtrs(&mut buf, 0, m2, true, col2, 1, boff, m2);
        if info != 0 {
            return info;
        }
        for i in 0..col {
            buf[boff + i] = -buf[boff + i];
        }
        let info = dtrtrs(&mut buf, 0, m2, false, col2, 1, boff, m2);
        if info != 0 {
            return info;
        }
        let wv = &buf[boff..];
        let mut pointr = head;
        for jy in 0..col {
            let js = col + jy;
            for i in 0..n {
                d[i] = self.ws[i + n * pointr].mul_add(wv[js], d[i] + (self.wy[i + n * pointr] * wv[jy] / theta));
            }
            pointr = (pointr + 1) % m;
        }
        let temp = 1.0 / theta;
        for v in d.iter_mut() {
            *v *= temp;
        }
        for i in 0..n {
            z[i] += d[i];
        }
        0
    }
}

/// Moré–Thuente's line search state (`dcsrch`'s isave/dsave).
#[derive(Default)]
struct Csrch {
    brackt: bool,
    stage: u8,
    ginit: f64,
    gtest: f64,
    gx: f64,
    gy: f64,
    finit: f64,
    fx: f64,
    fy: f64,
    stx: f64,
    sty: f64,
    stmin: f64,
    stmax: f64,
    width: f64,
    width1: f64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Ls {
    Fg,
    Convergence,
    Warning,
    Error,
}

const FTOL: f64 = 1e-3;
const GTOL: f64 = 0.9;
const XTOL: f64 = 0.1;

/// `dcsrch` (stpmin 0): `start` for the first call of a search.
fn dcsrch(s: &mut Csrch, start: bool, f: f64, g: f64, stp: &mut f64, stpmax: f64) -> Ls {
    let stpmin = 0.0;
    let (xtrapl, xtrapu) = (1.1f64, 4.0f64);
    if start {
        if *stp < stpmin || *stp > stpmax || g >= 0.0 || stpmax < stpmin {
            return Ls::Error;
        }
        s.brackt = false;
        s.stage = 1;
        s.finit = f;
        s.ginit = g;
        s.gtest = FTOL * s.ginit;
        s.width = stpmax - stpmin;
        s.width1 = s.width / 0.5;
        s.stx = 0.0;
        s.fx = s.finit;
        s.gx = s.ginit;
        s.sty = 0.0;
        s.fy = s.finit;
        s.gy = s.ginit;
        s.stmin = 0.0;
        s.stmax = xtrapu.mul_add(*stp, *stp);
        return Ls::Fg;
    }
    let ftest = (*stp).mul_add(s.gtest, s.finit);
    if s.stage == 1 && f <= ftest && g >= 0.0 {
        s.stage = 2;
    }
    let mut task = Ls::Fg;
    if s.brackt && (*stp <= s.stmin || *stp >= s.stmax) {
        task = Ls::Warning;
    }
    if s.brackt && (s.stmax - s.stmin) <= XTOL * s.stmax {
        task = Ls::Warning;
    }
    if *stp == stpmax && f <= ftest && g <= s.gtest {
        task = Ls::Warning;
    }
    if *stp == stpmin && (f > ftest || g >= s.gtest) {
        task = Ls::Warning;
    }
    if f <= ftest && g.abs() <= GTOL * (-s.ginit) {
        task = Ls::Convergence;
    }
    if task != Ls::Fg {
        return task;
    }
    if s.stage == 1 && f <= s.fx && f > ftest {
        let fm = (-*stp).mul_add(s.gtest, f);
        let mut fxm = (-s.stx).mul_add(s.gtest, s.fx);
        let mut fym = (-s.sty).mul_add(s.gtest, s.fy);
        let gm = g - s.gtest;
        let mut gxm = s.gx - s.gtest;
        let mut gym = s.gy - s.gtest;
        dcstep(&mut s.stx, &mut fxm, &mut gxm, &mut s.sty, &mut fym, &mut gym, stp, fm, gm, &mut s.brackt, s.stmin, s.stmax);
        s.fx = s.stx.mul_add(s.gtest, fxm);
        s.fy = s.sty.mul_add(s.gtest, fym);
        s.gx = gxm + s.gtest;
        s.gy = gym + s.gtest;
    } else {
        dcstep(&mut s.stx, &mut s.fx, &mut s.gx, &mut s.sty, &mut s.fy, &mut s.gy, stp, f, g, &mut s.brackt, s.stmin, s.stmax);
    }
    if s.brackt {
        if (s.sty - s.stx).abs() >= 0.66 * s.width1 {
            *stp = 0.5f64.mul_add(s.sty - s.stx, s.stx);
        }
        s.width1 = s.width;
        s.width = (s.sty - s.stx).abs();
    }
    if s.brackt {
        s.stmin = s.stx.min(s.sty);
        s.stmax = s.stx.max(s.sty);
    } else {
        s.stmin = xtrapl.mul_add(*stp - s.stx, *stp);
        s.stmax = xtrapu.mul_add(*stp - s.stx, *stp);
    }
    *stp = stp.max(stpmin);
    *stp = stp.min(stpmax);
    if (s.brackt && (*stp <= s.stmin || *stp >= s.stmax)) || (s.brackt && s.stmax - s.stmin <= XTOL * s.stmax) {
        *stp = s.stx;
    }
    Ls::Fg
}

#[allow(clippy::too_many_arguments)]
fn dcstep(stx: &mut f64, fx: &mut f64, dx: &mut f64, sty: &mut f64, fy: &mut f64, dy: &mut f64, stp: &mut f64,
          fp: f64, dp: f64, brackt: &mut bool, stpmin: f64, stpmax: f64) {
    let sgnd = dp * (*dx / dx.abs());
    let stpf;
    // `3·(fx − fp)/(stp − stx) + dx + dp`: the division ends the product, so nothing fuses there
    if fp > *fx {
        let theta = 3.0 * (*fx - fp) / (*stp - *stx) + *dx + dp;
        let s = theta.abs().max(dx.abs().max(dp.abs()));
        let mut gamma = s * (-(*dx / s)).mul_add(dp / s, (theta / s).powi(2)).sqrt();
        if *stp < *stx {
            gamma = -gamma;
        }
        let p = (gamma - *dx) + theta;
        let q = ((gamma - *dx) + gamma) + dp;
        let r = p / q;
        let stpc = r.mul_add(*stp - *stx, *stx);
        let stpq = ((*dx / ((*fx - fp) / (*stp - *stx) + *dx)) / 2.0).mul_add(*stp - *stx, *stx);
        stpf = if (stpc - *stx).abs() < (stpq - *stx).abs() { stpc } else { stpc + (stpq - stpc) / 2.0 };
        *brackt = true;
    } else if sgnd < 0.0 {
        let theta = 3.0 * (*fx - fp) / (*stp - *stx) + *dx + dp;
        let s = theta.abs().max(dx.abs().max(dp.abs()));
        let mut gamma = s * (-(*dx / s)).mul_add(dp / s, (theta / s).powi(2)).sqrt();
        if *stp > *stx {
            gamma = -gamma;
        }
        let p = (gamma - dp) + theta;
        let q = ((gamma - dp) + gamma) + *dx;
        let r = p / q;
        let stpc = r.mul_add(*stx - *stp, *stp);
        let stpq = (dp / (dp - *dx)).mul_add(*stx - *stp, *stp);
        stpf = if (stpc - *stp).abs() > (stpq - *stp).abs() { stpc } else { stpq };
        *brackt = true;
    } else if dp.abs() < dx.abs() {
        let theta = 3.0 * (*fx - fp) / (*stp - *stx) + *dx + dp;
        let s = theta.abs().max(dx.abs().max(dp.abs()));
        let mut gamma = s * (0.0f64.max(-(*dx / s)).mul_add(dp / s, (theta / s).powi(2))).sqrt();
        if *stp > *stx {
            gamma = -gamma;
        }
        let p = (gamma - dp) + theta;
        let q = (gamma + (*dx - dp)) + gamma;
        let r = p / q;
        let stpc = if r < 0.0 && gamma != 0.0 {
            r.mul_add(*stx - *stp, *stp)
        } else if *stp > *stx {
            stpmax
        } else {
            stpmin
        };
        let stpq = (dp / (dp - *dx)).mul_add(*stx - *stp, *stp);
        if *brackt {
            let f = if (stpc - *stp).abs() < (stpq - *stp).abs() { stpc } else { stpq };
            stpf = if *stp > *stx {
                0.66f64.mul_add(*sty - *stp, *stp).min(f)
            } else {
                0.66f64.mul_add(*sty - *stp, *stp).max(f)
            };
        } else {
            let f = if (stpc - *stp).abs() > (stpq - *stp).abs() { stpc } else { stpq };
            stpf = stpmin.max(stpmax.min(f));
        }
    } else if *brackt {
        let theta = 3.0 * (fp - *fy) / (*sty - *stp) + *dy + dp;
        let s = theta.abs().max(dy.abs().max(dp.abs()));
        let mut gamma = s * (-(*dy / s)).mul_add(dp / s, (theta / s).powi(2)).sqrt();
        if *stp > *sty {
            gamma = -gamma;
        }
        let p = (gamma - dp) + theta;
        let q = ((gamma - dp) + gamma) + *dy;
        let r = p / q;
        stpf = r.mul_add(*sty - *stp, *stp);
    } else if *stp > *stx {
        stpf = stpmax;
    } else {
        stpf = stpmin;
    }
    if fp > *fx {
        *sty = *stp;
        *fy = fp;
        *dy = dp;
    } else {
        if sgnd < 0.0 {
            *sty = *stx;
            *fy = *fx;
            *dy = *dx;
        }
        *stx = *stp;
        *fx = fp;
        *dx = dp;
    }
    *stp = stpf;
}

/// `projgr` without bounds: the largest |g|, or the NaN met first.
fn projgr(g: &[f64]) -> f64 {
    let mut s = 0.0f64;
    for &gi in g {
        if gi.is_nan() {
            return gi;
        }
        s = s.max(gi.abs());
    }
    s
}

/// The objective with scipy's ScalarFunction cache: a point equal to the last one evaluated is not evaluated again.
struct Fun<'a, F: FnMut(&[f64], &mut [f64]) -> f64> {
    fun: &'a mut F,
    x: Vec<f64>,
    f: f64,
    g: Vec<f64>,
    nfev: usize,
}

impl<F: FnMut(&[f64], &mut [f64]) -> f64> Fun<'_, F> {
    fn eval(&mut self, x: &[f64]) -> (f64, Vec<f64>) {
        if x != self.x.as_slice() {
            self.x.copy_from_slice(x);
            self.f = (self.fun)(x, &mut self.g);
            self.nfev += 1;
        }
        (self.f, self.g.clone())
    }
}

/// `scipy.optimize.minimize(fun, x0, jac=True, method="L-BFGS-B", options)` with no bounds. `fun` returns f
/// and fills the gradient.
pub fn minimize<F: FnMut(&[f64], &mut [f64]) -> f64>(mut fun: F, x0: &[f64], o: &Options) -> std::result::Result<Result, String> {
    let n = x0.len();
    let m = o.m;
    if n == 0 {
        return Err("L-BFGS-B needs at least one variable".into());
    }
    if m == 0 {
        return Err("maxcor must be positive".into());
    }
    if o.maxls == 0 {
        return Err("maxls must be positive.".into());
    }
    let factr = o.ftol / f64::EPSILON;
    if factr < 0.0 || o.gtol < 0.0 {
        return Err("ftol and gtol must not be negative".into());
    }
    let pgtol = o.gtol;
    let tol = factr * EPSMACH;
    // ScalarFunction evaluates at x0 when it is made
    let mut g0 = vec![0.0; n];
    let f0 = fun(x0, &mut g0);
    let mut sf = Fun { fun: &mut fun, x: x0.to_vec(), f: f0, g: g0, nfev: 1 };

    let mut x = x0.to_vec();
    let (mut f, mut g) = sf.eval(&x);
    let mut mem = Mem::new(n, m);
    let mut iter = 0usize;
    let mut n_iterations = 0usize;
    let mut z = vec![0.0f64; n];
    let mut d = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];
    let mut t = vec![0.0f64; n];
    let mut fold;
    let done = |x: Vec<f64>, f: f64, g: Vec<f64>, nit: usize, nfev: usize, stop: Stop| Ok(Result { x, f, g, nit, nfev, stop });

    let mut sbgnrm = projgr(&g);
    if sbgnrm <= pgtol {
        return done(x, f, g, 0, sf.nfev, Stop::Gradient);
    }
    loop {
        // LINE222: the search direction
        if mem.col > 0 {
            z.copy_from_slice(&x);
            let wrk = mem.updatd;
            let mut info = if wrk { mem.formk() } else { 0 };
            if info == 0 {
                info = mem.subspace_step(&g, &mut z);
            }
            if info != 0 {
                mem.reset();
                continue;
            }
        } else {
            // cauchy with no bounds and no pairs: the generalised Cauchy point x + dtm·(−g)
            if sbgnrm <= 0.0 {
                z.copy_from_slice(&x);
            } else {
                let mut f1 = 0.0f64;
                for &gi in &g {
                    let neggi = -gi;
                    f1 = (-neggi).mul_add(neggi, f1);
                }
                let f2 = -mem.theta * f1;
                let mut dtm = -f1 / f2;
                if dtm <= 0.0 {
                    dtm = 0.0;
                }
                let tsum = 0.0 + dtm;
                for i in 0..n {
                    z[i] = tsum.mul_add(-g[i], x[i]);
                }
            }
        }
        for i in 0..n {
            d[i] = z[i] - x[i];
        }

        // LINE666: lnsrlb
        let dnorm = dnrm2(&d);
        let dtd = dnorm.powi(2);
        let stpmx = 1.0e+10;
        let mut stp = if iter == 0 { (1.0 / dnorm).min(stpmx) } else { 1.0 };
        t.copy_from_slice(&x);
        r.copy_from_slice(&g);
        fold = f;
        let mut ifun = 0usize;
        let mut iback = 0usize;
        let mut cs = Csrch::default();
        let mut start = true;
        let mut gdold = 0.0f64;
        let mut gd = 0.0f64;
        let mut failed: Option<i32> = None;
        loop {
            let gdn = ddot(&g, &d);
            if ifun == 0 {
                gdold = gdn;
                if gdn >= 0.0 {
                    failed = Some(-4);
                    break;
                }
            }
            let task = dcsrch(&mut cs, start, f, gdn, &mut stp, stpmx);
            start = false;
            if task == Ls::Error {
                failed = Some(-4);
                break;
            }
            if task == Ls::Fg {
                ifun += 1;
                iback = ifun - 1;
                if iback >= o.maxls {
                    break;
                }
                if stp == 1.0 {
                    x.copy_from_slice(&z);
                } else {
                    for i in 0..n {
                        x[i] = stp.mul_add(d[i], t[i]);
                    }
                }
                let (fv, gv) = sf.eval(&x);
                f = fv;
                g = gv;
                continue;
            }
            gd = gdn;
            // NEW_X
            iter += 1;
            sbgnrm = projgr(&g);
            break;
        }
        if failed.is_some() || iback >= o.maxls {
            x.copy_from_slice(&t);
            g.copy_from_slice(&r);
            f = fold;
            if mem.col == 0 {
                return done(x, f, g, n_iterations, sf.nfev, Stop::Abnormal);
            }
            mem.reset();
            continue;
        }
        // back in _minimize_lbfgsb at NEW_X
        n_iterations += 1;
        if n_iterations >= o.maxiter {
            return done(x, f, g, n_iterations, sf.nfev, Stop::MaxIter);
        } else if sf.nfev > o.maxfun {
            return done(x, f, g, n_iterations, sf.nfev, Stop::MaxFun);
        }
        // LINE777
        if sbgnrm <= pgtol {
            return done(x, f, g, n_iterations, sf.nfev, Stop::Gradient);
        }
        let ddum = fold.abs().max(f.abs()).max(1.0);
        if (fold - f) <= tol * ddum {
            return done(x, f, g, n_iterations, sf.nfev, Stop::Reduction);
        }
        for i in 0..n {
            r[i] = g[i] - r[i];
        }
        let rr = dnrm2(&r).powi(2);
        let (dr, ddum);
        if stp == 1.0 {
            dr = gd - gdold;
            ddum = -gdold;
        } else {
            dr = (gd - gdold) * stp;
            for v in d.iter_mut() {
                *v *= stp;
            }
            ddum = -gdold * stp;
        }
        if dr <= EPSMACH * ddum {
            mem.updatd = false;
            continue;
        }
        mem.updatd = true;
        mem.iupdat += 1;
        mem.matupd(&d, &r, rr, dr, stp, dtd);
        if mem.formt() != 0 {
            mem.reset();
        }
    }
}
