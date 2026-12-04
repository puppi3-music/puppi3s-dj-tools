//! HistGradientBoostingClassifier's training as scikit-learn 1.9.1 fits it (docs/RUST.md stage 8), for cues.py's
//! cue, loop and loop-length models. Part 1: the seeds, the binning (`_BinMapper`: percentile bin edges, the
//! subsample above 2e5 rows, missing values) and the log losses (HalfBinomialLoss, HalfMultinomialLoss: the
//! starting value and the float32 gradients and hessians). Part 2: the tree builder (TreeGrower: histograms by
//! brute force and by subtraction, the splitter, the best-first heap, shrinkage, the predictor nodes) and the
//! boosting loop without early stopping. Part 3: early stopping on the loss (the stratified validation split,
//! binning on the training part only, the scores per iteration and `_should_stop`).
//!
//! Every value is sklearn's own operation in sklearn's order, so the bins are sklearn's exactly. The gradients take
//! sklearn's kernels with the one fused multiply-add its arm64 build makes (as `logistic.rs`): the more exact
//! rounding, the same on every platform.

use std::fmt::Write as _;
use std::thread;

use crate::Res;
use crate::folds::{stratified_shuffle_split, RandomState};
use crate::pairwise;

/// sklearn's ALMOST_INF: bin edges are clipped to it (LightGBM's AvoidInf).
pub const ALMOST_INF: f64 = 1e300;

/// HGB's two seeds from an int `random_state`: `_random_seed` (the validation split and the binning subsample)
/// and the feature-subsampling seed, each `rng.randint(np.iinfo(np.uint32).max, dtype="u8")`.
pub fn seeds(random_state: u32) -> (u32, u64) {
    let mut rs = RandomState::new(random_state);
    let a = rs.interval(u32::MAX as u64 - 1);
    let b = rs.interval(u32::MAX as u64 - 1);
    (a as u32, b)
}

/// numpy's `np.percentile(sorted, q, method="averaged_inverted_cdf")` of one already-sorted array, q in [0, 1]
/// (sklearn's percentile / 100): numpy's virtual index, gamma rule and `_lerp`.
fn percentile_aicdf(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    let v = n as f64 * q - 1.0;
    let (prev, next, prev_f) = if v >= (n - 1) as f64 {
        (n - 1, n - 1, -1.0)
    } else if v < 0.0 {
        (0, 0, 0.0)
    } else {
        let p = v.floor();
        (p as usize, p as usize + 1, p)
    };
    let t = if v - prev_f == 0.0 { 0.5 } else { 1.0 };
    let (a, b) = (sorted[prev], sorted[next]);
    let d = b - a;
    if t >= 0.5 { b - d * (1.0 - t) } else { a + d * t }
}

/// The q of `np.linspace(0, 100, num=max_bins + 1)[1:-1] / 100`.
fn quantiles(max_bins: usize) -> Vec<f64> {
    let step = 100.0 / max_bins as f64;
    (1..max_bins).map(|i| (i as f64 * step + 0.0) / 100.0).collect()
}

/// np.unique: sorted, equal values kept once, NaN last and kept once (edges are NaN where an infinite column
/// makes numpy's lerp take inf - inf)
fn unique(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())));
    v.dedup_by(|a, b| a == b || (a.is_nan() && b.is_nan()));
    v
}

/// `_find_binning_thresholds` without sample weights: the upper edge of each bin of one column.
pub fn thresholds(col: &[f64], max_bins: usize) -> Res<Vec<f64>> {
    let mut d: Vec<f64> = col.iter().copied().filter(|v| !v.is_nan()).collect();
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut distinct = d.clone();
    distinct.dedup();
    if distinct.is_empty() {
        return Err("a feature is all missing values (sklearn: window shape cannot be larger than input array shape)".into());
    }
    if distinct.len() == 1 {
        return Ok(Vec::new());
    }
    let mut t: Vec<f64> = if distinct.len() <= max_bins {
        distinct.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect()
    } else {
        quantiles(max_bins).into_iter().map(|q| percentile_aicdf(&d, q)).collect()
    };
    let u = unique(t.clone());
    if u.len() != t.len() {
        t = u;
    }
    for v in &mut t {
        if *v > ALMOST_INF {
            *v = ALMOST_INF;
        }
    }
    Ok(t)
}

/// A fitted `_BinMapper` (no categorical features: the app has none).
#[derive(Debug, Clone)]
pub struct Bins {
    pub thresholds: Vec<Vec<f64>>,
    pub n_bins_non_missing: Vec<u32>,
    /// `missing_values_bin_idx_`: n_bins - 1, the same for every feature
    pub missing_bin: u8,
}

/// `_BinMapper(n_bins, subsample, random_state=seed).fit(X)`, X row-major `rows` x `cols`.
pub fn fit_bins(x: &[f64], rows: usize, n_bins: usize, subsample: Option<usize>, seed: u32) -> Res<Bins> {
    if !(3..=256).contains(&n_bins) {
        return Err(format!("n_bins={n_bins} should be no smaller than 3 and no larger than 256."));
    }
    if rows == 0 || x.len() % rows != 0 {
        return Err("X must have rows".into());
    }
    let cols = x.len() / rows;
    let take: Option<Vec<usize>> = match subsample {
        Some(s) if rows > s => {
            // rng.choice(rows, s, replace=True): randint(0, rows, size=s)
            let mut rs = RandomState::new(seed);
            Some((0..s).map(|_| rs.interval(rows as u64 - 1) as usize).collect())
        }
        _ => None,
    };
    let mut out = Bins { thresholds: Vec::with_capacity(cols), n_bins_non_missing: Vec::with_capacity(cols),
                         missing_bin: (n_bins - 1) as u8 };
    let mut col = Vec::new();
    for f in 0..cols {
        col.clear();
        match &take {
            Some(idx) => col.extend(idx.iter().map(|&i| x[i * cols + f])),
            None => col.extend((0..rows).map(|i| x[i * cols + f])),
        }
        let t = thresholds(&col, n_bins - 1)?;
        out.n_bins_non_missing.push(t.len() as u32 + 1);
        out.thresholds.push(t);
    }
    Ok(out)
}

impl Bins {
    /// `transform`: X row-major in, the bin of each value out column-major (sklearn's Fortran-ordered uint8),
    /// missing values in the last bin, others by sklearn's binary search (value <= edge).
    pub fn transform(&self, x: &[f64], rows: usize) -> Res<Vec<u8>> {
        let cols = self.thresholds.len();
        if rows * cols != x.len() {
            return Err(format!("This estimator was fitted with {cols} features but {} got passed to transform()",
                               if rows == 0 { 0 } else { x.len() / rows }));
        }
        let mut b = vec![0u8; rows * cols];
        for (f, t) in self.thresholds.iter().enumerate() {
            let out = &mut b[f * rows..(f + 1) * rows];
            for (i, o) in out.iter_mut().enumerate() {
                let v = x[i * cols + f];
                *o = if v.is_nan() {
                    self.missing_bin
                } else {
                    let (mut lo, mut hi) = (0usize, t.len());
                    while lo < hi {
                        let mid = lo + (hi - lo - 1) / 2;
                        if v <= t[mid] { hi = mid } else { lo = mid + 1 }
                    }
                    lo as u8
                };
            }
        }
        Ok(b)
    }
}

/// scipy.special.logit (its C++ kernel: the plain formula away from 1/2, log1p's near it).
fn logit(x: f64) -> f64 {
    if !(0.3..=0.65).contains(&x) {
        (x / (1.0 - x)).ln()
    } else {
        let s = 2.0 * (x - 0.5);
        s.ln_1p() - (-s).ln_1p()
    }
}

/// sklearn's log1pexp (`_loss.pyx`): log(1 + exp(x)) by ranges.
fn log1pexp(x: f64) -> f64 {
    if x <= -37.0 {
        x.exp()
    } else if x <= -2.0 {
        x.exp().ln_1p()
    } else if x <= 18.0 {
        (1.0 + x.exp()).ln()
    } else if x <= 33.3 {
        x + (-x).exp()
    } else {
        x
    }
}

/// numpy's mean over `axis=1` of one short row, as scipy's gmean takes it: summed left to right (checked against
/// sklearn on 300 random class mixes of 4 to 7 classes; the app has at most 4).
fn row_sum(a: &[f64]) -> f64 {
    a.iter().fold(0.0, |r, v| r + v)
}

/// The log loss of a classifier with `n_classes` classes (labels 0..n_classes-1 as float64, as `_encode_y`):
/// binary (one tree per iteration) for two or one (sklearn's `n_trees_per_iteration_ = 1 if n_classes <= 2`: y all
/// one label fits a binary model, baseline logit(eps)), multinomial (one tree per class) above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loss {
    Binomial,
    Multinomial(usize),
}

impl Loss {
    pub fn new(n_classes: usize) -> Res<Loss> {
        match n_classes {
            0 => Err("y has no classes".into()),
            1 | 2 => Ok(Loss::Binomial),
            k => Ok(Loss::Multinomial(k)),
        }
    }

    /// trees per iteration
    pub fn trees(&self) -> usize {
        match self {
            Loss::Binomial => 1,
            Loss::Multinomial(k) => *k,
        }
    }

    /// `fit_intercept_only` without sample weights: `_baseline_prediction`, one value per tree.
    pub fn baseline(&self, y: &[f64]) -> Vec<f64> {
        let n = y.len() as f64;
        match *self {
            Loss::Binomial => {
                let eps = 10.0 * f64::EPSILON;
                let p = (y.iter().sum::<f64>() / n).clamp(0.0 + eps, 1.0 - eps);
                vec![logit(p)]
            }
            Loss::Multinomial(k) => {
                let p: Vec<f64> = (0..k)
                    .map(|c| (y.iter().filter(|&&v| v == c as f64).count() as f64 / n)
                        .clamp(f64::EPSILON, 1.0 - f64::EPSILON))
                    .collect();
                let logs: Vec<f64> = p.iter().map(|v| v.ln()).collect();
                let gm = (row_sum(&logs) / k as f64).exp();
                p.iter().map(|v| (v / gm).ln()).collect()
            }
        }
    }

    /// `loss(y, raw)` without sample weights (`BaseLoss.__call__`): the per-row losses of sklearn's kernels
    /// (log1pexp(raw) - y raw; log-sum-exp minus the true class's raw), averaged as np.average does (numpy's
    /// sum in 8192-element buffers, divided by n). `raw` is column-major n x trees.
    pub fn mean_loss(&self, y: &[f64], raw: &[f64]) -> f64 {
        let n = y.len();
        let per: Vec<f64> = match *self {
            Loss::Binomial => (0..n).map(|i| log1pexp(raw[i]) - y[i] * raw[i]).collect(),
            Loss::Multinomial(k) => (0..n)
                .map(|i| {
                    let mut mx = raw[i];
                    for c in 1..k {
                        if mx < raw[c * n + i] {
                            mx = raw[c * n + i];
                        }
                    }
                    let mut s = 0.0;
                    for c in 0..k {
                        s += (raw[c * n + i] - mx).exp();
                    }
                    (s.ln() + mx) - raw[y[i] as usize * n + i]
                })
                .collect(),
        };
        crate::np_sum_1d(&per) / n as f64
    }

    /// `gradient_hessian` without sample weights into sklearn's float32 arrays. `raw`, `g` and `h` are
    /// column-major n x trees (sklearn's Fortran order), y the encoded labels.
    pub fn gradient_hessian(&self, y: &[f64], raw: &[f64], g: &mut [f32], h: &mut [f32]) {
        let n = y.len();
        match *self {
            Loss::Binomial => {
                for i in 0..n {
                    let (yt, r) = (y[i], raw[i]);
                    let (gi, hi) = if r > -37.0 {
                        let e = (-r).exp();
                        ((-yt).mul_add(e, 1.0 - yt) / (1.0 + e), e / ((1.0 + e) * (1.0 + e)))
                    } else {
                        let e = r.exp();
                        (e - yt, e)
                    };
                    g[i] = gi as f32;
                    h[i] = hi as f32;
                }
            }
            Loss::Multinomial(k) => {
                let mut p = vec![0.0f64; k];
                for i in 0..n {
                    let mut mx = raw[i];
                    for c in 1..k {
                        if mx < raw[c * n + i] {
                            mx = raw[c * n + i];
                        }
                    }
                    let mut s = 0.0;
                    for c in 0..k {
                        p[c] = (raw[c * n + i] - mx).exp();
                        s += p[c];
                    }
                    for c in 0..k {
                        let pc = p[c] / s;
                        g[c * n + i] = (pc - if y[i] == c as f64 { 1.0 } else { 0.0 }) as f32;
                        h[c * n + i] = (pc * (1.0 - pc)) as f32;
                    }
                }
            }
        }
    }
}

// ---- part 2: the tree builder and the boosting loop

/// `early_stopping`: sklearn's "auto" (on above 10,000 rows), True or False.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EarlyStopping {
    Auto,
    On,
    Off,
}

/// The parameters cues.py sets; the rest stay at sklearn's defaults (min_gain_to_split 0, min_hessian_to_split
/// 1e-3, scoring "loss", no categorical features, constraints, sample weights or max_features).
#[derive(Debug, Clone)]
pub struct Params {
    pub max_iter: usize,
    pub learning_rate: f64,
    pub max_leaf_nodes: Option<usize>,
    pub max_depth: Option<usize>,
    pub min_samples_leaf: usize,
    pub l2_regularization: f64,
    pub max_bins: usize,
    pub random_state: u32,
    pub early_stopping: EarlyStopping,
    /// None: early stopping on the training loss, without a split
    pub validation_fraction: Option<f64>,
    pub n_iter_no_change: usize,
    pub tol: f64,
}

impl Default for Params {
    /// HistGradientBoostingClassifier()'s own defaults
    fn default() -> Params {
        Params { max_iter: 100, learning_rate: 0.1, max_leaf_nodes: Some(31), max_depth: None, min_samples_leaf: 20,
                 l2_regularization: 0.0, max_bins: 255, random_state: 0, early_stopping: EarlyStopping::Auto,
                 validation_fraction: Some(0.1), n_iter_no_change: 10, tol: 1e-7 }
    }
}

const MIN_HESSIAN_TO_SPLIT: f64 = 1e-3;
const MIN_GAIN_TO_SPLIT: f64 = 0.0;

/// One bin of a histogram (sklearn's hist_struct): the float32 gradients and hessians summed in float64.
#[derive(Debug, Clone, Copy, Default)]
struct Hist {
    g: f64,
    h: f64,
    c: u32,
}

/// One node of a fitted tree as sklearn's PREDICTOR_RECORD_DTYPE holds it; a leaf keeps the zeros of sklearn's
/// np.zeros where it sets nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Node {
    pub value: f64,
    pub count: u32,
    pub feature: u32,
    pub num_threshold: f64,
    pub missing_left: bool,
    pub left: u32,
    pub right: u32,
    pub gain: f64,
    pub depth: u32,
    pub bin_threshold: u8,
    pub is_leaf: bool,
}

/// sklearn's split_info_struct (a feature without a split keeps gain -1)
#[derive(Debug, Clone, Copy)]
struct Split {
    gain: f64,
    feature: usize,
    bin: u8,
    missing_left: bool,
    gl: f64,
    gr: f64,
    hl: f64,
    hr: f64,
    vl: f64,
    vr: f64,
}

impl Split {
    fn none(feature: usize) -> Split {
        Split { gain: -1.0, feature, bin: 0, missing_left: false, gl: 0.0, gr: 0.0, hl: 0.0, hr: 0.0, vl: 0.0,
                vr: 0.0 }
    }
}

/// compute_node_value without monotonic bounds (they are -inf and inf)
fn node_value(g: f64, h: f64, l2: f64) -> f64 {
    -g / (h + l2 + 1e-15)
}

/// _split_gain without monotonic constraints: the loss of the node minus each child's (sum_gradient * value).
fn split_gain(gl: f64, hl: f64, gr: f64, hr: f64, loss: f64, l2: f64) -> f64 {
    let (vl, vr) = (node_value(gl, hl, l2), node_value(gr, hr, l2));
    let mut gain = loss;
    gain -= gl * vl;
    gain -= gr * vr;
    gain
}

/// A grower's TreeNode: its samples are partition[start..stop].
struct GNode {
    depth: u32,
    start: usize,
    stop: usize,
    sum_g: f64,
    sum_h: f64,
    value: f64,
    is_leaf: bool,
    split: Option<Split>,
    children: Option<(usize, usize)>,
    hist: Option<Vec<Hist>>,
}

/// Python's heapq on node indices, ordered as TreeNode.__lt__ (the larger gain first; ties fall where heapq's
/// sifts leave them).
fn lt(nodes: &[GNode], a: usize, b: usize) -> bool {
    nodes[a].split.map_or(-1.0, |s| s.gain) > nodes[b].split.map_or(-1.0, |s| s.gain)
}

fn sift_down(heap: &mut [usize], nodes: &[GNode], start: usize, mut pos: usize) {
    let new = heap[pos];
    while pos > start {
        let pp = (pos - 1) >> 1;
        let parent = heap[pp];
        if lt(nodes, new, parent) {
            heap[pos] = parent;
            pos = pp;
            continue;
        }
        break;
    }
    heap[pos] = new;
}

fn sift_up(heap: &mut [usize], nodes: &[GNode], mut pos: usize) {
    let (end, start, new) = (heap.len(), pos, heap[pos]);
    let mut child = 2 * pos + 1;
    while child < end {
        let right = child + 1;
        if right < end && !lt(nodes, heap[child], heap[right]) {
            child = right;
        }
        heap[pos] = heap[child];
        pos = child;
        child = 2 * pos + 1;
    }
    heap[pos] = new;
    sift_down(heap, nodes, start, pos);
}

fn heap_push(heap: &mut Vec<usize>, nodes: &[GNode], i: usize) {
    heap.push(i);
    let last = heap.len() - 1;
    sift_down(heap, nodes, 0, last);
}

fn heap_pop(heap: &mut Vec<usize>, nodes: &[GNode]) -> Option<usize> {
    let last = heap.pop()?;
    if heap.is_empty() {
        return Some(last);
    }
    let top = heap[0];
    heap[0] = last;
    sift_up(heap, nodes, 0);
    Some(top)
}

/// The binned training data a grower reads (column-major, sklearn's Fortran order).
struct Data<'a> {
    xb: &'a [u8],
    rows: usize,
    cols: usize,
    nbnm: &'a [u32],
    has_missing: &'a [bool],
    missing_bin: u8,
    threads: usize,
}

/// TreeGrower on one column of gradients and hessians (they are never constant: log losses).
struct Grower<'a> {
    d: &'a Data<'a>,
    p: &'a Params,
    n_bins: usize,
    g: &'a [f32],
    h: &'a [f32],
    partition: Vec<u32>,
    nodes: Vec<GNode>,
    heap: Vec<usize>,
    leaves: Vec<usize>,
}

impl<'a> Grower<'a> {
    fn new(d: &'a Data<'a>, p: &'a Params, g: &'a [f32], h: &'a [f32]) -> Grower<'a> {
        Grower { d, p, n_bins: p.max_bins + 1, g, h, partition: (0..d.rows as u32).collect(), nodes: Vec::new(),
                 heap: Vec::new(), leaves: Vec::new() }
    }

    /// compute_histograms_brute: every feature's bins over partition[start..stop], in sample order (the root
    /// reads the samples in index order, which its partition still is).
    fn brute(&self, start: usize, stop: usize) -> Vec<Hist> {
        let (d, nb) = (self.d, self.n_bins);
        let idx = &self.partition[start..stop];
        let root = idx.len() == d.rows;
        let (og, oh): (Vec<f32>, Vec<f32>) = if root {
            (Vec::new(), Vec::new())
        } else {
            (idx.iter().map(|&i| self.g[i as usize]).collect(), idx.iter().map(|&i| self.h[i as usize]).collect())
        };
        let (og, oh) = if root { (self.g, self.h) } else { (&og[..], &oh[..]) };
        let work = |f0: usize, out: &mut [Hist]| {
            for (j, o) in out.chunks_mut(nb).enumerate() {
                let col = &d.xb[(f0 + j) * d.rows..(f0 + j + 1) * d.rows];
                if root {
                    for i in 0..col.len() {
                        let b = &mut o[col[i] as usize];
                        b.g += og[i] as f64;
                        b.h += oh[i] as f64;
                        b.c += 1;
                    }
                } else {
                    for (i, &s) in idx.iter().enumerate() {
                        let b = &mut o[col[s as usize] as usize];
                        b.g += og[i] as f64;
                        b.h += oh[i] as f64;
                        b.c += 1;
                    }
                }
            }
        };
        let mut out = vec![Hist::default(); d.cols * nb];
        if d.threads > 1 && idx.len() * d.cols >= 1 << 17 {
            let per = d.cols.div_ceil(d.threads);
            let work = &work;
            thread::scope(|s| {
                for (k, chunk) in out.chunks_mut(per * nb).enumerate() {
                    s.spawn(move || work(k * per, chunk));
                }
            });
        } else {
            work(0, &mut out);
        }
        out
    }

    /// Splitter.find_node_split: each feature scanned left to right (missing values right), then right to left
    /// (missing values left) when it has missing values; the first feature of the largest gain.
    fn find_split(&self, n: u32, hist: &[Hist], sum_g: f64, sum_h: f64, value: f64) -> Split {
        let mut best = Split::none(0);
        for f in 0..self.d.cols {
            let mut sp = self.left_to_right(f, n, hist, sum_g, sum_h, value);
            if self.d.has_missing[f] {
                self.right_to_left(f, n, hist, sum_g, sum_h, value, &mut sp);
            }
            if f == 0 || sp.gain > best.gain {
                best = sp;
            }
        }
        best
    }

    fn finish(&self, sp: &mut Split, bin: usize, missing_left: bool, gl: f64, hl: f64, sum_g: f64, sum_h: f64) {
        let l2 = self.p.l2_regularization;
        sp.bin = bin as u8;
        sp.missing_left = missing_left;
        sp.gl = gl;
        sp.gr = sum_g - gl;
        sp.hl = hl;
        sp.hr = sum_h - hl;
        sp.vl = node_value(sp.gl, sp.hl, l2);
        sp.vr = node_value(sp.gr, sp.hr, l2);
    }

    fn left_to_right(&self, f: usize, n: u32, hist: &[Hist], sum_g: f64, sum_h: f64, value: f64) -> Split {
        let hf = &hist[f * self.n_bins..(f + 1) * self.n_bins];
        let end = (self.d.nbnm[f] - 1 + self.d.has_missing[f] as u32) as usize;
        let (msl, l2) = (self.p.min_samples_leaf as u32, self.p.l2_regularization);
        let loss = sum_g * value;
        let (mut gl, mut hl, mut nl) = (0.0f64, 0.0f64, 0u32);
        let mut sp = Split::none(f);
        let mut best: Option<(usize, f64, f64)> = None;
        for (b, hb) in hf.iter().enumerate().take(end) {
            nl += hb.c;
            let nr = n - nl;
            hl += hb.h;
            let hr = sum_h - hl;
            gl += hb.g;
            let gr = sum_g - gl;
            if nl < msl {
                continue;
            }
            if nr < msl {
                break;
            }
            if hl < MIN_HESSIAN_TO_SPLIT {
                continue;
            }
            if hr < MIN_HESSIAN_TO_SPLIT {
                break;
            }
            let gain = split_gain(gl, hl, gr, hr, loss, l2);
            if gain > sp.gain && gain > MIN_GAIN_TO_SPLIT {
                sp.gain = gain;
                best = Some((b, gl, hl));
            }
        }
        if let Some((b, gl, hl)) = best {
            self.finish(&mut sp, b, false, gl, hl, sum_g, sum_h);
        }
        sp
    }

    #[allow(clippy::too_many_arguments)]
    fn right_to_left(&self, f: usize, n: u32, hist: &[Hist], sum_g: f64, sum_h: f64, value: f64, sp: &mut Split) {
        let hf = &hist[f * self.n_bins..(f + 1) * self.n_bins];
        // sklearn's unsigned loop counter runs no bins at all for a feature of one bin
        let nbnm = self.d.nbnm[f] as usize;
        if nbnm < 2 {
            return;
        }
        let (msl, l2) = (self.p.min_samples_leaf as u32, self.p.l2_regularization);
        let loss = sum_g * value;
        let (mut gr, mut hr, mut nr) = (0.0f64, 0.0f64, 0u32);
        let mut best: Option<(usize, f64, f64)> = None;
        for b in (0..=nbnm - 2).rev() {
            let hb = hf[b + 1];
            nr += hb.c;
            let nl = n - nr;
            hr += hb.h;
            let hl = sum_h - hr;
            gr += hb.g;
            let gl = sum_g - gr;
            if nr < msl {
                continue;
            }
            if nl < msl {
                break;
            }
            if hr < MIN_HESSIAN_TO_SPLIT {
                continue;
            }
            if hl < MIN_HESSIAN_TO_SPLIT {
                break;
            }
            let gain = split_gain(gl, hl, gr, hr, loss, l2);
            if gain > sp.gain && gain > MIN_GAIN_TO_SPLIT {
                sp.gain = gain;
                best = Some((b, gl, hl));
            }
        }
        if let Some((b, gl, hl)) = best {
            self.finish(sp, b, true, gl, hl, sum_g, sum_h);
        }
    }

    fn finalize(&mut self, i: usize) {
        self.nodes[i].is_leaf = true;
        self.leaves.push(i);
    }

    /// _compute_best_split_and_push
    fn split_or_leaf(&mut self, i: usize) {
        let nd = &self.nodes[i];
        let hist = nd.hist.as_ref().expect("a node to split has its histograms");
        let sp = self.find_split((nd.stop - nd.start) as u32, hist, nd.sum_g, nd.sum_h, nd.value);
        self.nodes[i].split = Some(sp);
        if sp.gain <= 0.0 {
            self.finalize(i);
        } else {
            heap_push(&mut self.heap, &self.nodes, i);
        }
    }

    fn grow(&mut self) {
        let (rows, nb, msl) = (self.d.rows, self.n_bins, self.p.min_samples_leaf);
        let hist = self.brute(0, rows);
        // numpy's pairwise sums over the first feature's histogram
        let sum_g = pairwise(&hist[..nb].iter().map(|b| b.g).collect::<Vec<_>>());
        let sum_h = pairwise(&hist[..nb].iter().map(|b| b.h).collect::<Vec<_>>());
        self.nodes.push(GNode { depth: 0, start: 0, stop: rows, sum_g, sum_h, value: 0.0, is_leaf: false,
                                split: None, children: None, hist: None });
        if rows < 2 * msl || sum_h < MIN_HESSIAN_TO_SPLIT {
            self.finalize(0);
        } else {
            self.nodes[0].hist = Some(hist);
            self.split_or_leaf(0);
        }
        while let Some(i) = heap_pop(&mut self.heap, &self.nodes) {
            self.split_next(i);
        }
        for &l in &self.leaves {
            self.nodes[l].value *= self.p.learning_rate;
        }
    }

    /// Splitter.split_indices: a stable partition of the node's samples, left ones first; the left count.
    fn split_indices(&mut self, i: usize, sp: &Split) -> usize {
        let (start, stop) = (self.nodes[i].start, self.nodes[i].stop);
        let d = self.d;
        let col = &d.xb[sp.feature * d.rows..(sp.feature + 1) * d.rows];
        let (mut left, mut right) = (Vec::with_capacity(stop - start), Vec::new());
        for &s in &self.partition[start..stop] {
            let b = col[s as usize];
            if (sp.missing_left && b == d.missing_bin) || b <= sp.bin {
                left.push(s);
            } else {
                right.push(s);
            }
        }
        let nl = left.len();
        self.partition[start..start + nl].copy_from_slice(&left);
        self.partition[start + nl..stop].copy_from_slice(&right);
        nl
    }

    fn split_next(&mut self, i: usize) {
        let msl = self.p.min_samples_leaf;
        let sp = self.nodes[i].split.expect("a node in the heap has a split");
        let pos = self.split_indices(i, &sp);
        let (start, stop, depth) = (self.nodes[i].start, self.nodes[i].stop, self.nodes[i].depth + 1);
        let n_leaf_nodes = self.leaves.len() + self.heap.len() + 2;
        let (l, r) = (self.nodes.len(), self.nodes.len() + 1);
        self.nodes.push(GNode { depth, start, stop: start + pos, sum_g: sp.gl, sum_h: sp.hl, value: sp.vl,
                                is_leaf: false, split: None, children: None, hist: None });
        self.nodes.push(GNode { depth, start: start + pos, stop, sum_g: sp.gr, sum_h: sp.hr, value: sp.vr,
                                is_leaf: false, split: None, children: None, hist: None });
        self.nodes[i].children = Some((l, r));
        let (nl, nr) = (pos, stop - start - pos);
        if !self.d.has_missing[sp.feature] {
            if let Some(s) = self.nodes[i].split.as_mut() {
                s.missing_left = nl > nr;
            }
        }
        let parent_hist = self.nodes[i].hist.take();
        if self.p.max_leaf_nodes == Some(n_leaf_nodes) {
            self.finalize(l);
            self.finalize(r);
            while let Some(n) = self.heap.pop() {
                self.finalize(n);
            }
            return;
        }
        if self.p.max_depth == Some(depth as usize) {
            self.finalize(l);
            self.finalize(r);
            return;
        }
        if nl < 2 * msl {
            self.finalize(l);
        }
        if nr < 2 * msl {
            self.finalize(r);
        }
        let (sl, sr) = (!self.nodes[l].is_leaf, !self.nodes[r].is_leaf);
        if sl || sr {
            let (small, large) = if nl < nr { (l, r) } else { (r, l) };
            let hs = self.brute(self.nodes[small].start, self.nodes[small].stop);
            let mut hp = parent_hist.expect("a split node has its histograms");
            for (a, b) in hp.iter_mut().zip(&hs) {
                a.g -= b.g;
                a.h -= b.h;
                a.c -= b.c;
            }
            self.nodes[small].hist = Some(hs);
            self.nodes[large].hist = Some(hp);
            if sl {
                self.split_or_leaf(l);
            }
            if sr {
                self.split_or_leaf(r);
            }
            for c in [l, r] {
                if self.nodes[c].is_leaf {
                    self.nodes[c].hist = None;
                }
            }
        }
    }

    /// make_predictor: the nodes depth first, each left subtree before its right one.
    fn predictor(&self, thresholds: &[Vec<f64>]) -> Vec<Node> {
        let mut out = Vec::with_capacity(self.nodes.len());
        self.fill(0, thresholds, &mut out);
        out
    }

    fn fill(&self, i: usize, thresholds: &[Vec<f64>], out: &mut Vec<Node>) {
        let nd = &self.nodes[i];
        let k = out.len();
        out.push(Node { value: nd.value, count: (nd.stop - nd.start) as u32, depth: nd.depth,
                        gain: nd.split.map_or(-1.0, |s| s.gain), ..Node::default() });
        if nd.is_leaf {
            out[k].is_leaf = true;
            return;
        }
        let sp = nd.split.expect("an inner node has a split");
        let (l, r) = nd.children.expect("an inner node has children");
        let f = sp.feature;
        out[k].feature = f as u32;
        out[k].bin_threshold = sp.bin;
        out[k].missing_left = sp.missing_left;
        out[k].num_threshold =
            if sp.bin as u32 == self.d.nbnm[f] - 1 { f64::INFINITY } else { thresholds[f][sp.bin as usize] };
        out[k].left = out.len() as u32;
        self.fill(l, thresholds, out);
        out[k].right = out.len() as u32;
        self.fill(r, thresholds, out);
    }

    /// _update_raw_predictions: each leaf's value added to its samples' raw predictions.
    fn update(&self, raw: &mut [f64]) {
        for &l in &self.leaves {
            let nd = &self.nodes[l];
            for &s in &self.partition[nd.start..nd.stop] {
                raw[s as usize] += nd.value;
            }
        }
    }
}

/// A fitted HistGradientBoostingClassifier: per iteration, one tree per class above two classes (one for two).
#[derive(Debug, Clone)]
pub struct Fitted {
    pub baseline: Vec<f64>,
    pub trees: Vec<Vec<Vec<Node>>>,
    pub n_classes: usize,
    pub n_features: usize,
    /// whether early stopping ran (`do_early_stopping_`), and its scores (negative mean losses) from the
    /// baseline on: one more than the iterations, empty without early stopping
    pub early_stopped: bool,
    pub train_score: Vec<f64>,
    pub validation_score: Vec<f64>,
}

/// `_predict_one_binned` for every row of column-major binned data, added into `raw`.
fn add_binned(nodes: &[Node], xb: &[u8], rows: usize, missing_bin: u8, raw: &mut [f64]) {
    for (i, r) in raw.iter_mut().enumerate() {
        let mut nd = &nodes[0];
        while !nd.is_leaf {
            let v = xb[nd.feature as usize * rows + i];
            let left = if v == missing_bin { nd.missing_left } else { v <= nd.bin_threshold };
            nd = &nodes[if left { nd.left } else { nd.right } as usize];
        }
        *r += nd.value;
    }
}

/// `_should_stop`: none of the last n_iter_no_change scores beats the one before them by more than tol.
fn should_stop(scores: &[f64], n: usize, tol: f64) -> bool {
    if scores.len() < n + 1 {
        return false;
    }
    let reference = scores[scores.len() - n - 1] + tol;
    !scores[scores.len() - n..].iter().any(|&s| s > reference)
}

/// rows `idx` of a row-major array, in that order
fn take_rows(x: &[f64], cols: usize, idx: &[usize]) -> Vec<f64> {
    idx.iter().flat_map(|&i| x[i * cols..(i + 1) * cols].iter().copied()).collect()
}

/// `HistGradientBoostingClassifier(...).fit(X, y)` with scoring "loss": X row-major `rows` x cols (float64, NaN
/// for missing), y the encoded labels 0..n_classes-1 (`_encode_y`).
pub fn fit(x: &[f64], rows: usize, y: &[f64], n_classes: usize, p: &Params) -> Res<Fitted> {
    if rows == 0 || x.len() % rows != 0 || y.len() != rows {
        return Err(format!("X is {} values for {rows} rows, y {}", x.len(), y.len()));
    }
    if !(2..=255).contains(&p.max_bins) {
        return Err(format!("max_bins={} should be no smaller than 2 and no larger than 255.", p.max_bins));
    }
    if p.max_iter < 1 || p.min_samples_leaf < 1 || !(p.learning_rate > 0.0) || !(p.l2_regularization >= 0.0)
        || p.max_leaf_nodes.is_some_and(|m| m < 2) || p.max_depth.is_some_and(|m| m < 1) || p.n_iter_no_change < 1
        || !(p.tol >= 0.0) || p.validation_fraction.is_some_and(|f| !(f > 0.0 && f < 1.0))
    {
        return Err(format!("invalid HistGradientBoosting parameters {p:?}"));
    }
    if y.iter().any(|&v| !(v >= 0.0 && v < n_classes as f64 && v.fract() == 0.0)) {
        return Err(format!("labels must be the codes 0..{}", n_classes.saturating_sub(1)));
    }
    let cols = x.len() / rows;
    let loss = Loss::new(n_classes)?;
    let seed = seeds(p.random_state).0;
    let early = match p.early_stopping {
        EarlyStopping::Auto => rows > 10_000,
        EarlyStopping::On => true,
        EarlyStopping::Off => false,
    };
    // the validation part, in train_test_split's shuffled order (the training part's order is the one its trees
    // see: its sums and partitions run in it)
    let split = match p.validation_fraction {
        Some(f) if early => {
            let codes: Vec<usize> = y.iter().map(|&v| v as usize).collect();
            let (tr, te) = stratified_shuffle_split(&codes, f, seed)?;
            Some((take_rows(x, cols, &tr), tr.iter().map(|&i| y[i]).collect::<Vec<f64>>(),
                  take_rows(x, cols, &te), te.iter().map(|&i| y[i]).collect::<Vec<f64>>()))
        }
        _ => None,
    };
    let (x, y, rows) = match &split {
        Some((xt, yt, _, _)) => (&xt[..], &yt[..], yt.len()),
        None => (x, y, rows),
    };
    let bins = fit_bins(x, rows, p.max_bins + 1, Some(200_000), seed)?;
    let xb = bins.transform(x, rows)?;
    let val = match &split {
        Some((_, _, xv, yv)) => Some((bins.transform(xv, yv.len())?, &yv[..])),
        None => None,
    };
    let has_missing: Vec<bool> =
        (0..cols).map(|f| xb[f * rows..(f + 1) * rows].contains(&bins.missing_bin)).collect();
    let threads = thread::available_parallelism().map_or(1, |n| n.get());
    let d = Data { xb: &xb, rows, cols, nbnm: &bins.n_bins_non_missing, has_missing: &has_missing,
                   missing_bin: bins.missing_bin, threads };
    let t = loss.trees();
    let baseline = loss.baseline(y);
    let mut raw = vec![0.0f64; rows * t];
    for (c, b) in baseline.iter().enumerate() {
        raw[c * rows..(c + 1) * rows].iter_mut().for_each(|v| *v += b);
    }
    let nv = val.as_ref().map_or(0, |v| v.1.len());
    let mut raw_val = vec![0.0f64; nv * t];
    for (c, b) in baseline.iter().enumerate() {
        raw_val[c * nv..(c + 1) * nv].iter_mut().for_each(|v| *v += b);
    }
    let (mut train_score, mut validation_score) = (Vec::new(), Vec::new());
    // _check_early_stopping_loss: the scores, and whether to stop
    let mut score = |raw: &[f64], raw_val: &[f64]| -> bool {
        train_score.push(-loss.mean_loss(y, raw));
        match &val {
            Some((_, yv)) => {
                validation_score.push(-loss.mean_loss(yv, raw_val));
                should_stop(&validation_score, p.n_iter_no_change, p.tol)
            }
            None => should_stop(&train_score, p.n_iter_no_change, p.tol),
        }
    };
    if early {
        score(&raw, &raw_val);
    }
    let (mut g, mut h) = (vec![0f32; rows * t], vec![0f32; rows * t]);
    let mut trees: Vec<Vec<Vec<Node>>> = Vec::with_capacity(p.max_iter);
    for _ in 0..p.max_iter {
        loss.gradient_hessian(y, &raw, &mut g, &mut h);
        let mut it = Vec::with_capacity(t);
        for c in 0..t {
            let mut gr = Grower::new(&d, p, &g[c * rows..(c + 1) * rows], &h[c * rows..(c + 1) * rows]);
            gr.grow();
            it.push(gr.predictor(&bins.thresholds));
            gr.update(&mut raw[c * rows..(c + 1) * rows]);
        }
        if early {
            if let Some((xvb, _)) = &val {
                for (c, tree) in it.iter().enumerate() {
                    add_binned(tree, xvb, nv, bins.missing_bin, &mut raw_val[c * nv..(c + 1) * nv]);
                }
            }
            trees.push(it);
            if score(&raw, &raw_val) {
                break;
            }
        } else {
            trees.push(it);
        }
    }
    drop(score);
    Ok(Fitted { baseline, trees, n_classes, n_features: cols, early_stopped: early, train_score, validation_score })
}

/// a JSON number, with JavaScript's Infinity for the thresholds of a split that sends every value left
fn jnum(out: &mut String, v: f64) -> Res<()> {
    if v == f64::INFINITY {
        out.push_str("Infinity");
        Ok(())
    } else if v.is_finite() {
        write!(out, "{v:?}").map_err(|e| e.to_string())
    } else {
        Err(format!("a fitted value is {v}"))
    }
}

fn jlist<T>(out: &mut String, key: &str, nodes: &[Node], f: impl Fn(&Node) -> T, w: impl Fn(&mut String, T) -> Res<()>)
            -> Res<()> {
    write!(out, "\"{key}\":[").map_err(|e| e.to_string())?;
    for (i, n) in nodes.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        w(out, f(n))?;
    }
    out.push(']');
    Ok(())
}

impl Fitted {
    /// The JSON spec `Model` reads (ml.py's export of a fitted HGB), each tree with sklearn's count, depth, gain
    /// and bin_threshold too.
    pub fn spec(&self) -> Res<String> {
        let int = |o: &mut String, v: u64| write!(o, "{v}").map_err(|e| e.to_string());
        let boolean = |o: &mut String, v: bool| {
            o.push_str(if v { "true" } else { "false" });
            Ok(())
        };
        let mut s = format!("{{\"type\":\"hgb\",\"n_classes\":{},\"n_features\":{},\"baseline\":[", self.n_classes,
                            self.n_features);
        for (i, &b) in self.baseline.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            jnum(&mut s, b)?;
        }
        s.push_str("],\"trees\":[");
        for (i, it) in self.trees.iter().enumerate() {
            s.push_str(if i > 0 { ",[" } else { "[" });
            for (j, t) in it.iter().enumerate() {
                s.push_str(if j > 0 { ",{" } else { "{" });
                jlist(&mut s, "feature", t, |n| n.feature as u64, int)?;
                s.push(',');
                jlist(&mut s, "threshold", t, |n| n.num_threshold, jnum)?;
                s.push(',');
                jlist(&mut s, "missing_left", t, |n| n.missing_left, boolean)?;
                s.push(',');
                jlist(&mut s, "left", t, |n| n.left as u64, int)?;
                s.push(',');
                jlist(&mut s, "right", t, |n| n.right as u64, int)?;
                s.push(',');
                jlist(&mut s, "leaf", t, |n| n.is_leaf, boolean)?;
                s.push(',');
                jlist(&mut s, "value", t, |n| n.value, jnum)?;
                s.push(',');
                jlist(&mut s, "count", t, |n| n.count as u64, int)?;
                s.push(',');
                jlist(&mut s, "depth", t, |n| n.depth as u64, int)?;
                s.push(',');
                jlist(&mut s, "gain", t, |n| n.gain, jnum)?;
                s.push(',');
                jlist(&mut s, "bin_threshold", t, |n| n.bin_threshold as u64, int)?;
                s.push('}');
            }
            s.push(']');
        }
        s.push(']');
        if self.early_stopped {
            for (key, v) in [("train_score", &self.train_score), ("validation_score", &self.validation_score)] {
                write!(s, ",\"{key}\":[").map_err(|e| e.to_string())?;
                for (i, &x) in v.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    jnum(&mut s, x)?;
                }
                s.push(']');
            }
        }
        s.push('}');
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_of_few_values_are_midpoints() {
        assert_eq!(thresholds(&[3.0, 1.0, f64::NAN, 2.0, 1.0], 255).unwrap(), vec![1.5, 2.5]);
        assert!(thresholds(&[4.0, 4.0], 255).unwrap().is_empty());
    }

    #[test]
    fn many_values_give_max_bins_minus_one_edges() {
        let col: Vec<f64> = (0..1000).map(|i| (i * 7919 % 1000) as f64).collect();
        let t = thresholds(&col, 255).unwrap();
        assert_eq!(t.len(), 254);
        assert!(t.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn binary_search_and_missing_bin() {
        let x = [1.0, 2.0, 3.0, f64::NAN, 1.5, 9.0];
        let b = fit_bins(&x, 6, 256, None, 0).unwrap();
        assert_eq!(b.transform(&x, 6).unwrap(), vec![0, 2, 3, 255, 1, 4]);
    }

    #[test]
    fn a_tree_splits_where_the_labels_change() {
        let rows = 200;
        let x: Vec<f64> = (0..rows).map(|i| i as f64).collect();
        let y: Vec<f64> = (0..rows).map(|i| (i >= 120) as u8 as f64).collect();
        let p = Params { max_iter: 2, ..Params::default() };
        let m = fit(&x, rows, &y, 2, &p).unwrap();
        let root = &m.trees[0][0][0];
        assert!(!root.is_leaf && root.feature == 0 && (119.0..120.0).contains(&root.num_threshold));
        assert!(crate::Model::from_json(&m.spec().unwrap()).is_ok());
    }
}
