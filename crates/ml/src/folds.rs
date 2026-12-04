//! Cross-validation splits as scikit-learn 1.9.1 makes them (docs/RUST.md stage 6b): numpy's legacy
//! `RandomState` (MT19937, seeded with an int) and its `shuffle`, `KFold`, `StratifiedKFold` and
//! `cross_val_predict`. Every split is sklearn's exactly, so a model trained here sees the same rows.

use crate::Res;

/// numpy's `np.random.RandomState(seed)` for an int seed: MT19937 seeded by `init_genrand`.
#[derive(Clone)]
pub struct RandomState {
    key: [u32; 624],
    pos: usize,
}

impl RandomState {
    pub fn new(seed: u32) -> RandomState {
        let mut key = [0u32; 624];
        let mut s = seed;
        for (pos, k) in key.iter_mut().enumerate() {
            *k = s;
            s = 1812433253u32.wrapping_mul(s ^ (s >> 30)).wrapping_add(pos as u32 + 1);
        }
        RandomState { key, pos: 624 }
    }

    fn generate(&mut self) {
        const UPPER: u32 = 0x8000_0000;
        const LOWER: u32 = 0x7fff_ffff;
        const MATRIX_A: u32 = 0x9908_b0df;
        let k = &mut self.key;
        for i in 0..624 {
            let y = (k[i] & UPPER) | (k[(i + 1) % 624] & LOWER);
            k[i] = k[(i + 397) % 624] ^ (y >> 1) ^ (if y & 1 != 0 { MATRIX_A } else { 0 });
        }
        self.pos = 0;
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.pos == 624 {
            self.generate();
        }
        let mut y = self.key[self.pos];
        self.pos += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    fn next_u64(&mut self) -> u64 {
        let hi = self.next_u32() as u64;
        (hi << 32) | self.next_u32() as u64
    }

    /// numpy's `random_interval`: uniform on [0, max] by masked rejection.
    pub fn interval(&mut self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        let mut mask = max;
        for s in [1, 2, 4, 8, 16, 32] {
            mask |= mask >> s;
        }
        loop {
            let v = if max <= 0xffff_ffff { self.next_u32() as u64 & mask } else { self.next_u64() & mask };
            if v <= max {
                return v;
            }
        }
    }

    /// `RandomState.permutation(n)`: arange(n) shuffled.
    pub fn permutation(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = (0..n).collect();
        self.shuffle(&mut v);
        v
    }

    /// `RandomState.shuffle` of a 1-d array (Fisher-Yates from the end).
    pub fn shuffle<T>(&mut self, x: &mut [T]) {
        for i in (1..x.len()).rev() {
            let j = self.interval(i as u64) as usize;
            x.swap(i, j);
        }
    }
}

/// numpy's `np.random.default_rng(seed)` for an int seed: PCG64 (XSL-RR 128/64) seeded through `SeedSequence(seed)`,
/// with its buffered 32-bit draws. Only `shuffle` / `permutation` (Generator's: `random_interval` from the end).
#[derive(Clone)]
pub struct Generator {
    state: u128,
    inc: u128,
    half: Option<u32>,
}

impl Generator {
    pub fn new(seed: u32) -> Generator {
        // SeedSequence(seed).generate_state(4, np.uint64): the pool mixed from the entropy words, 8 words out
        const INIT_A: u32 = 0x43b0_d7e5;
        const MULT_A: u32 = 0x931e_8875;
        const INIT_B: u32 = 0x8b51_f9dd;
        const MULT_B: u32 = 0x58f3_8ded;
        const MIX_L: u32 = 0xca01_f9dd;
        const MIX_R: u32 = 0x4973_f715;
        let mut ha = INIT_A;
        let mut hashmix = |v: u32| {
            let mut v = v ^ ha;
            ha = ha.wrapping_mul(MULT_A);
            v = v.wrapping_mul(ha);
            v ^ (v >> 16)
        };
        let mix = |x: u32, y: u32| {
            let r = MIX_L.wrapping_mul(x).wrapping_sub(MIX_R.wrapping_mul(y));
            r ^ (r >> 16)
        };
        let entropy = [seed];
        let mut pool = [0u32; 4];
        for (i, m) in pool.iter_mut().enumerate() {
            *m = hashmix(entropy.get(i).copied().unwrap_or(0));
        }
        for src in 0..4 {
            for dst in 0..4 {
                if src != dst {
                    let h = hashmix(pool[src]);
                    pool[dst] = mix(pool[dst], h);
                }
            }
        }
        let mut hb = INIT_B;
        let mut w = [0u32; 8];
        for (i, out) in w.iter_mut().enumerate() {
            let mut v = pool[i % 4] ^ hb;
            hb = hb.wrapping_mul(MULT_B);
            v = v.wrapping_mul(hb);
            *out = v ^ (v >> 16);
        }
        let u = |i: usize| (w[2 * i] as u64) | ((w[2 * i + 1] as u64) << 32);
        let (initstate, initseq) = (((u(0) as u128) << 64) | u(1) as u128, ((u(2) as u128) << 64) | u(3) as u128);
        // pcg_setseq_128_srandom_r
        let mut g = Generator { state: 0, inc: (initseq << 1) | 1, half: None };
        g.step();
        g.state = g.state.wrapping_add(initstate);
        g.step();
        g
    }

    fn step(&mut self) {
        const MULT: u128 = 0x2360_ed05_1fc6_5da4_4385_df64_9fcc_f645;
        self.state = self.state.wrapping_mul(MULT).wrapping_add(self.inc);
    }

    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let (hi, lo) = ((self.state >> 64) as u64, self.state as u64);
        (hi ^ lo).rotate_right((hi >> 58) as u32)
    }

    /// pcg64_next32: the low half now, the high half next time.
    pub fn next_u32(&mut self) -> u32 {
        if let Some(h) = self.half.take() {
            return h;
        }
        let n = self.next_u64();
        self.half = Some((n >> 32) as u32);
        n as u32
    }

    /// numpy's `random_interval`: uniform on [0, max] by masked rejection.
    pub fn interval(&mut self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        let mut mask = max;
        for s in [1, 2, 4, 8, 16, 32] {
            mask |= mask >> s;
        }
        loop {
            let v = if max <= 0xffff_ffff { self.next_u32() as u64 & mask } else { self.next_u64() & mask };
            if v <= max {
                return v;
            }
        }
    }

    /// numpy's `random_bounded_uint64(0, max)` for max below 2^32 - 1: Lemire's method on 32-bit draws.
    pub fn bounded(&mut self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        assert!(max < 0xffff_ffff, "bounded: up to 2^32 - 2");
        let excl = max + 1;
        let mut m = self.next_u32() as u64 * excl;
        let mut left = m & 0xffff_ffff;
        if left < excl {
            let threshold = (0xffff_ffff - max) % excl;
            while left < threshold {
                m = self.next_u32() as u64 * excl;
                left = m & 0xffff_ffff;
            }
        }
        m >> 32
    }

    /// `Generator.choice(n, size, replace=False)` (shuffle on): the chosen indices, sorted (the order numpy's last
    /// shuffle gives them is left out: callers sort them). Floyd's algorithm, or above 10000 with `size` over n // 50
    /// a shuffle of the tail of arange(n).
    pub fn choice_sorted(&mut self, n: usize, size: usize) -> Vec<usize> {
        assert!(size <= n, "Cannot take a larger sample than population when replace is False");
        let mut out = if n > 10000 && size > n / 50 {
            let mut idx: Vec<usize> = (0..n).collect();
            for i in (std::cmp::max(n - size, 1)..n).rev() {
                let j = self.bounded(i as u64) as usize;
                idx.swap(i, j);
            }
            idx[n - size..].to_vec()
        } else {
            let mut set = std::collections::HashSet::with_capacity(size);
            let mut v = Vec::with_capacity(size);
            for j in n - size..n {
                let val = self.bounded(j as u64) as usize;
                let x = if set.contains(&val) { j } else { val };
                set.insert(x);
                v.push(x);
            }
            v
        };
        out.sort_unstable();
        out
    }

    /// `Generator.shuffle` of a 1-d array (Fisher-Yates from the end); `permutation(x)` is this on a copy.
    pub fn shuffle<T>(&mut self, x: &mut [T]) {
        for i in (1..x.len()).rev() {
            let j = self.interval(i as u64) as usize;
            x.swap(i, j);
        }
    }
}

/// One split: (train rows, test rows), both ascending, as `BaseCrossValidator.split` gives them.
pub type Split = (Vec<usize>, Vec<usize>);

fn from_test_folds(n: usize, fold_of: &[usize], n_splits: usize) -> Vec<Split> {
    (0..n_splits)
        .map(|f| {
            let (test, train): (Vec<usize>, Vec<usize>) = (0..n).partition(|&i| fold_of[i] == f);
            (train, test)
        })
        .collect()
}

/// `KFold(n_splits, shuffle, random_state=seed)` on n rows. `seed` is used only with `shuffle`.
pub fn kfold(n: usize, n_splits: usize, shuffle: bool, seed: Option<u32>) -> Res<Vec<Split>> {
    if n_splits < 2 {
        return Err(format!("KFold needs at least 2 splits, got {n_splits}"));
    }
    if n_splits > n {
        return Err(format!("Cannot have number of splits n_splits={n_splits} greater than the number of samples: n_samples={n}."));
    }
    let mut idx: Vec<usize> = (0..n).collect();
    if shuffle {
        RandomState::new(seed.ok_or("a shuffled KFold needs a seed")?).shuffle(&mut idx);
    }
    let mut fold_of = vec![0usize; n];
    let mut at = 0;
    for f in 0..n_splits {
        let size = n / n_splits + usize::from(f < n % n_splits);
        for &i in &idx[at..at + size] {
            fold_of[i] = f;
        }
        at += size;
    }
    Ok(from_test_folds(n, &fold_of, n_splits))
}

/// `StratifiedKFold(n_splits, shuffle, random_state=seed)` on class codes (any codes: only the order in which
/// the classes first appear matters, as in sklearn). Raises as sklearn does when every class is smaller than
/// n_splits; a class smaller than n_splits alone is sklearn's warning, not an error.
pub fn stratified_kfold(y: &[usize], n_splits: usize, shuffle: bool, seed: Option<u32>) -> Res<Vec<Split>> {
    let n = y.len();
    if n_splits < 2 {
        return Err(format!("StratifiedKFold needs at least 2 splits, got {n_splits}"));
    }
    if n_splits > n {
        return Err(format!("Cannot have number of splits n_splits={n_splits} greater than the number of samples: n_samples={n}."));
    }
    // classes numbered by first appearance
    let mut code_of = std::collections::HashMap::new();
    let enc: Vec<usize> = y
        .iter()
        .map(|c| {
            let k = code_of.len();
            *code_of.entry(*c).or_insert(k)
        })
        .collect();
    let n_classes = code_of.len();
    let mut counts = vec![0usize; n_classes];
    for &e in &enc {
        counts[e] += 1;
    }
    if counts.iter().all(|&c| n_splits > c) {
        return Err(format!("n_splits={n_splits} cannot be greater than the number of members in each class."));
    }
    let mut order = enc.clone();
    order.sort_unstable();
    // allocation[f][k]: members of class k in fold f (y_order[f::n_splits])
    let mut alloc = vec![vec![0usize; n_classes]; n_splits];
    for (i, &k) in order.iter().enumerate() {
        alloc[i % n_splits][k] += 1;
    }
    let mut rng = if shuffle { Some(RandomState::new(seed.ok_or("a shuffled StratifiedKFold needs a seed")?)) } else { None };
    let mut fold_of = vec![0usize; n];
    for k in 0..n_classes {
        let mut folds: Vec<usize> = alloc.iter().enumerate().flat_map(|(f, a)| std::iter::repeat_n(f, a[k])).collect();
        if let Some(r) = rng.as_mut() {
            r.shuffle(&mut folds);
        }
        let mut it = folds.into_iter();
        for (i, &e) in enc.iter().enumerate() {
            if e == k {
                fold_of[i] = it.next().expect("as many folds as members");
            }
        }
    }
    Ok(from_test_folds(n, &fold_of, n_splits))
}

/// `np.unique(v, return_inverse=True, return_counts=True)` on integer codes: (inverse, counts), the codes
/// ranked in sorted order.
fn unique_inverse(v: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let mut u = v.to_vec();
    u.sort_unstable();
    u.dedup();
    let inv: Vec<usize> = v.iter().map(|x| u.binary_search(x).expect("present")).collect();
    let mut counts = vec![0usize; u.len()];
    for &i in &inv {
        counts[i] += 1;
    }
    (inv, counts)
}

/// sklearn's `_approximate_mode(class_counts, n_draws, rng)`: the floored proportional share of each class, the
/// rest added by largest remainder with ties broken by `rng.choice(..., replace=False)` (a permutation's head).
pub fn approximate_mode(counts: &[usize], n_draws: usize, rng: &mut RandomState) -> Vec<usize> {
    let total = counts.iter().sum::<usize>() as f64;
    let cont: Vec<f64> = counts.iter().map(|&c| c as f64 / total * n_draws as f64).collect();
    let mut floored: Vec<f64> = cont.iter().map(|c| c.floor()).collect();
    let mut need = (n_draws as f64 - crate::pairwise(&floored)) as i64;
    if need > 0 {
        let rem: Vec<f64> = cont.iter().zip(&floored).map(|(c, f)| c - f).collect();
        let mut values = rem.clone();
        values.sort_by(|a, b| b.partial_cmp(a).expect("no NaN"));
        values.dedup();
        for v in values {
            let inds: Vec<usize> = (0..rem.len()).filter(|&i| rem[i] == v).collect();
            let add = (inds.len() as i64).min(need) as usize;
            for &j in &rng.permutation(inds.len())[..add] {
                floored[inds[j]] += 1.0;
            }
            need -= add as i64;
            if need == 0 {
                break;
            }
        }
    }
    floored.iter().map(|&f| f as usize).collect()
}

/// `train_test_split(X, y, test_size=test_size, stratify=y, random_state=seed)` (one StratifiedShuffleSplit):
/// (train rows, test rows) in sklearn's shuffled order, which is the order X_train and X_val take.
pub fn stratified_shuffle_split(y: &[usize], test_size: f64, seed: u32) -> Res<Split> {
    let n = y.len();
    if !(test_size > 0.0 && test_size < 1.0) {
        return Err(format!("test_size={test_size} should be a float in the (0, 1) range"));
    }
    let n_test = (test_size * n as f64).ceil() as usize;
    let n_train = n.saturating_sub(n_test);
    if n_train == 0 {
        return Err(format!("With n_samples={n}, test_size={test_size} the resulting train set will be empty."));
    }
    let (inv, counts) = unique_inverse(y);
    let k = counts.len();
    if counts.iter().any(|&c| c < 2) {
        return Err("The least populated class in y has only 1 member, which is too few.".into());
    }
    if n_train < k || n_test < k {
        return Err(format!("train ({n_train}) and test ({n_test}) sizes must be at least the {k} classes"));
    }
    let mut class_idx = vec![Vec::new(); k];
    for (i, &c) in inv.iter().enumerate() {
        class_idx[c].push(i);
    }
    let mut rng = RandomState::new(seed);
    let n_i = approximate_mode(&counts, n_train, &mut rng);
    let left: Vec<usize> = counts.iter().zip(&n_i).map(|(c, a)| c - a).collect();
    let t_i = approximate_mode(&left, n_test, &mut rng);
    let (mut train, mut test) = (Vec::with_capacity(n_train), Vec::with_capacity(n_test));
    for c in 0..k {
        let perm: Vec<usize> = rng.permutation(counts[c]).iter().map(|&j| class_idx[c][j]).collect();
        train.extend_from_slice(&perm[..n_i[c]]);
        test.extend_from_slice(&perm[n_i[c]..n_i[c] + t_i[c]]);
    }
    rng.shuffle(&mut train);
    rng.shuffle(&mut test);
    Ok((train, test))
}

/// `GroupKFold(n_splits).split(X, y, groups)` (no shuffle): the groups, largest first (ties: the later group in
/// sorted order first), each to the fold with the fewest rows so far (the first such fold).
pub fn group_kfold(groups: &[usize], n_splits: usize) -> Res<Vec<Split>> {
    let (inv, counts) = unique_inverse(groups);
    if n_splits < 2 {
        return Err(format!("GroupKFold needs at least 2 splits, got {n_splits}"));
    }
    if n_splits > counts.len() {
        return Err(format!("Cannot have number of splits n_splits={n_splits} greater than the number of groups: {}.",
                           counts.len()));
    }
    let mut order: Vec<usize> = (0..counts.len()).collect();
    order.sort_by_key(|&g| counts[g]); // stable
    order.reverse();
    let mut per_fold = vec![0.0f64; n_splits];
    let mut fold_of_group = vec![0usize; counts.len()];
    for &g in &order {
        let mut best = 0;
        for f in 1..n_splits {
            if per_fold[f] < per_fold[best] {
                best = f;
            }
        }
        per_fold[best] += counts[g] as f64;
        fold_of_group[g] = best;
    }
    let fold_of: Vec<usize> = inv.iter().map(|&g| fold_of_group[g]).collect();
    Ok(from_test_folds(groups.len(), &fold_of, n_splits))
}

/// numpy's population std of a few values held in a row: mean, then the squared deviations, both summed as
/// numpy sums a contiguous row.
fn np_std(v: &[f64]) -> f64 {
    let n = v.len() as f64;
    let m = crate::np_sum(v) / n;
    let d: Vec<f64> = v.iter().map(|x| (x - m) * (x - m)).collect();
    (crate::np_sum(&d) / n).sqrt()
}

/// `StratifiedGroupKFold(n_splits, shuffle, random_state=seed).split(X, y, groups)` on class and group codes:
/// the groups (shuffled first with `shuffle`) in order of falling class-count std, each to the fold that keeps
/// the classes' spread across folds lowest (np.isclose ties: the fold with fewer rows).
pub fn stratified_group_kfold(y: &[usize], groups: &[usize], n_splits: usize, shuffle: bool, seed: Option<u32>)
    -> Res<Vec<Split>> {
    let n = y.len();
    if groups.len() != n {
        return Err(format!("{} groups for {n} rows", groups.len()));
    }
    if n_splits < 2 {
        return Err(format!("StratifiedGroupKFold needs at least 2 splits, got {n_splits}"));
    }
    let (y_inv, y_cnt) = unique_inverse(y);
    if y_cnt.iter().all(|&c| n_splits > c) {
        return Err(format!("n_splits={n_splits} cannot be greater than the number of members in each class."));
    }
    let k = y_cnt.len();
    let (mut g_inv, g_cnt) = unique_inverse(groups);
    let ng = g_cnt.len();
    if n_splits > ng {
        return Err(format!("Cannot have number of splits n_splits={n_splits} greater than the number of groups: {ng}."));
    }
    let mut per_group = vec![vec![0.0f64; k]; ng];
    for (&c, &g) in y_inv.iter().zip(&g_inv) {
        per_group[g][c] += 1.0;
    }
    if shuffle {
        let perm = RandomState::new(seed.ok_or("a shuffled StratifiedGroupKFold needs a seed")?).permutation(ng);
        per_group = perm.iter().map(|&p| per_group[p].clone()).collect();
        let mut inv_perm = vec![0usize; ng];
        for (i, &p) in perm.iter().enumerate() {
            inv_perm[p] = i;
        }
        g_inv.iter_mut().for_each(|g| *g = inv_perm[*g]);
    }
    let neg_std: Vec<f64> = per_group.iter().map(|r| -np_std(r)).collect();
    let mut order: Vec<usize> = (0..ng).collect();
    order.sort_by(|&a, &b| neg_std[a].partial_cmp(&neg_std[b]).expect("no NaN")); // stable
    let mut per_fold = vec![vec![0.0f64; k]; n_splits];
    let mut fold_of_group = vec![0usize; ng];
    let ycf: Vec<f64> = y_cnt.iter().map(|&c| c as f64).collect();
    for &g in &order {
        let gc = &per_group[g];
        let (mut best, mut min_eval, mut min_samples) = (None, f64::INFINITY, f64::INFINITY);
        for i in 0..n_splits {
            let std_per_class: Vec<f64> = (0..k)
                .map(|c| {
                    let col: Vec<f64> = (0..n_splits)
                        .map(|f| (if f == i { per_fold[f][c] + gc[c] } else { per_fold[f][c] }) / ycf[c])
                        .collect();
                    // a column of a C-ordered array: summed row after row
                    let m = col.iter().fold(0.0, |s, v| s + v) / n_splits as f64;
                    let var = col.iter().fold(0.0, |s, v| s + (v - m) * (v - m)) / n_splits as f64;
                    var.sqrt()
                })
                .collect();
            let eval = crate::pairwise(&std_per_class) / k as f64;
            let samples = crate::np_sum(&per_fold[i]);
            let close = min_eval.is_finite() && (eval - min_eval).abs() <= 1e-8 + 1e-5 * min_eval.abs();
            if eval < min_eval || (close && samples < min_samples) {
                (best, min_eval, min_samples) = (Some(i), eval, samples);
            }
        }
        let b = best.ok_or("no fold for a group (NaN in the class spread)")?;
        per_fold[b].iter_mut().zip(gc).for_each(|(a, v)| *a += v);
        fold_of_group[g] = b;
    }
    let fold_of: Vec<usize> = g_inv.iter().map(|&g| fold_of_group[g]).collect();
    Ok(from_test_folds(n, &fold_of, n_splits))
}

/// `cross_val_predict`: each row predicted by `fit_predict(train, test)`, which returns `width` values per test
/// row (row-major). Rows in no test fold are an error, as in sklearn.
pub fn cross_val_predict<F>(n: usize, width: usize, splits: &[Split], mut fit_predict: F) -> Res<Vec<f64>>
where
    F: FnMut(&[usize], &[usize]) -> Res<Vec<f64>>,
{
    let mut out = vec![f64::NAN; n * width];
    let mut seen = vec![false; n];
    for (train, test) in splits {
        let p = fit_predict(train, test)?;
        if p.len() != test.len() * width {
            return Err(format!("a fold gave {} values for {} rows of width {width}", p.len(), test.len()));
        }
        for (j, &i) in test.iter().enumerate() {
            if seen[i] {
                return Err("cross_val_predict only works for partitions".into());
            }
            seen[i] = true;
            out[i * width..(i + 1) * width].copy_from_slice(&p[j * width..(j + 1) * width]);
        }
    }
    if seen.iter().any(|s| !s) {
        return Err("cross_val_predict only works for partitions".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_as_numpy() {
        // numpy 1.26.4: np.sort(default_rng(0).choice(n, k, replace=False)): its sum, sum(r * arange(k) % 1000003), head
        for (n, k, sum, mix, head) in [(3000, 1500, 2268391usize, 599240505usize, [0usize, 4, 7, 8, 10]),
                                       (1501, 1500, 1124608, 539346234, [0, 1, 2, 3, 4]),
                                       (20000, 1500, 15373990, 703244794, [5, 49, 54, 68, 94]),
                                       (80000, 1500, 61738180, 735155893, [23, 212, 215, 279, 388]),
                                       (40, 7, 92, 404, [1, 3, 9, 11, 18])] {
            let r = Generator::new(0).choice_sorted(n, k);
            assert_eq!(r.iter().sum::<usize>(), sum, "{n} {k}");
            assert_eq!(r.iter().enumerate().map(|(i, v)| v * i % 1000003).sum::<usize>(), mix, "{n} {k}");
            assert_eq!(&r[..5], &head, "{n} {k}");
        }
    }

    #[test]
    fn default_rng_as_numpy() {
        // numpy 1.26.4: default_rng(0)'s state, random_raw(3), permutation(arange(10)), then arange(300)'s head
        let g = Generator::new(0);
        assert_eq!((g.state, g.inc), (35399562948360463058890781895381311971, 87136372517582989555478159403783844777));
        let mut g = Generator::new(0);
        assert_eq!([g.next_u64(), g.next_u64(), g.next_u64()], [11749869230777074271, 4976686463289251617, 755828109848996024]);
        let mut g = Generator::new(0);
        let mut a: Vec<usize> = (0..10).collect();
        g.shuffle(&mut a);
        assert_eq!(a, [4, 6, 2, 7, 3, 5, 9, 0, 8, 1]);
        let mut b: Vec<usize> = (0..300).collect();
        g.shuffle(&mut b);
        assert_eq!(b[..12], [36, 231, 218, 107, 78, 297, 94, 140, 0, 215, 164, 5]);
        for _ in 0..5 {
            g.shuffle(&mut [0; 7]);
        }
        let mut c: Vec<usize> = (0..5).collect();
        g.shuffle(&mut c);
        assert_eq!(c, [3, 2, 0, 1, 4]);
    }
}
