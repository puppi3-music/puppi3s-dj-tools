//! numpy 1.26's and Python 3.11's arithmetic where the analysis relies on it, step for step, so results are the
//! same to the bit (checked against numpy on random data by tests/test_analysis_glue.py).

/// numpy's reduction buffer: a reduction hands its inner loop at most this many values at a time (np.getbufsize()).
pub const NUMPY_BUFSIZE: usize = 8192;

/// `np.add.reduce` of a 1-D float32 array: numpy's pairwise sum of each 8192-value buffer, the buffers added one
/// after another.
pub fn sum_f32(a: &[f32]) -> f32 {
    let mut chunks = a.chunks(NUMPY_BUFSIZE);
    let mut res = chunks.next().map_or(0.0, pairwise_sum_f32);
    for c in chunks {
        res += pairwise_sum_f32(c);
    }
    res
}

/// numpy's pairwise sum (pairwise_sum_FLOAT): 8 running sums in blocks of up to 128 values, halves above.
pub fn pairwise_sum_f32(a: &[f32]) -> f32 {
    let n = a.len();
    if n < 8 {
        let mut r = 0f32;
        for &v in a {
            r += v;
        }
        r
    } else if n <= 128 {
        let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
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
        pairwise_sum_f32(&a[..n2]) + pairwise_sum_f32(&a[n2..])
    }
}

/// numpy's pairwise sum of a float64 array of up to 128 values (as `probs.sum()` of KeyCNN's 24).
pub fn pairwise_sum_f64(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        return a.iter().fold(0.0, |r, v| r + v);
    }
    if n > 128 {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        return pairwise_sum_f64(&a[..n2]) + pairwise_sum_f64(&a[n2..]);
    }
    let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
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
}

/// `x.mean()` of a 1-D float32 array (NaN when empty, as numpy gives with a warning).
pub fn mean_f32(a: &[f32]) -> f32 {
    (sum_f32(a) as f64 / a.len() as f64) as f32
}

/// `x.mean(axis=0)` of the chosen rows of a C-ordered float32 matrix: numpy adds the rows one after another in
/// float32, then divides by the row count in float32.
pub fn mean_rows_f32<'a>(mut rows: impl Iterator<Item = &'a [f32]>, cols: usize) -> Vec<f32> {
    let Some(first) = rows.next() else { return vec![f32::NAN; cols] };
    let mut acc = first.to_vec();
    let mut n = 1usize;
    for r in rows {
        for (a, v) in acc.iter_mut().zip(r) {
            *a += *v;
        }
        n += 1;
    }
    let n = n as f32;
    acc.iter_mut().for_each(|a| *a /= n);
    acc
}

/// `np.percentile(x, q)` of a float32 array with no NaN (numpy's "linear" method): a float64. The difference of the
/// two neighbours is taken in float32, the interpolation in float64 (from the upper one when the weight is ≥ 0.5).
pub fn percentile_f32(x: &[f32], q: f64) -> f64 {
    let mut s = x.to_vec();
    s.sort_by(f32::total_cmp);
    percentile_sorted(&s, q)
}

pub fn percentile_sorted(s: &[f32], q: f64) -> f64 {
    let n = s.len();
    if n == 0 {
        return f64::NAN;
    }
    let v = (n - 1) as f64 * (q / 100.0);
    let prev = v.floor();
    let (i, j) = if v >= (n - 1) as f64 { (n - 1, n - 1) } else if v < 0.0 { (0, 0) } else { (prev as usize, prev as usize + 1) };
    let g = v - prev;
    let (a, b) = (s[i], s[j]);
    let d = (b - a) as f64;
    if g >= 0.5 { b as f64 - d * (1.0 - g) } else { a as f64 + d * g }
}

/// `np.median(x)` of a float32 array with no NaN: a float32 (the mean of the two middle values in float32).
pub fn median_f32(x: &[f32]) -> f32 {
    let mut s = x.to_vec();
    s.sort_by(f32::total_cmp);
    let n = s.len();
    if n == 0 {
        f32::NAN
    } else if n % 2 == 1 {
        s[n / 2]
    } else {
        mean_f32(&s[n / 2 - 1..n / 2 + 1])
    }
}

/// Python's `round(x, ndigits)`: the decimal nearest the exact value (ties to even), read back as a double; the same
/// as formatting with `ndigits` places, which Rust also does exactly.
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse().expect("a formatted float reads back")
}

/// Python's `round(x)` to an int: ties to even.
pub fn py_round_int(x: f64) -> i64 {
    x.round_ties_even() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_like_python() {
        // python3 -c "print(round(0.125, 2), round(0.0625, 3), round(2.675, 2), round(-0.5), round(2.5), round(0.3125, 3))"
        assert_eq!(py_round(0.125, 2), 0.12);
        assert_eq!(py_round(0.0625, 3), 0.062);
        assert_eq!(py_round(2.675, 2), 2.67);
        assert_eq!(py_round(0.3125, 3), 0.312);
        assert_eq!(py_round_int(-0.5), 0);
        assert_eq!(py_round_int(2.5), 2);
        assert_eq!(py_round_int(3.5), 4);
    }

    #[test]
    fn pairwise_blocks() {
        let x: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.37).sin() * 1e3 + 1e-3).collect();
        let sum: f32 = sum_f32(&x);
        assert!((sum as f64 - x.iter().map(|&v| v as f64).sum::<f64>()).abs() < 1e-1);
        assert_eq!(sum_f32(&[]), 0.0);
        assert_eq!(median_f32(&[3.0, 1.0, 2.0, 4.0]), 2.5);
        assert_eq!(percentile_f32(&[1.0, 2.0, 3.0, 4.0, 5.0], 90.0), 4.6);
    }
}
