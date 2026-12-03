//! setplan.py's pure parts (docs/RUST.md stage 14-2): the arcs, `parse_arc`, `targets` (np.linspace + np.interp),
//! `_artist`, `transition_costs`, `plan` (the beam search, with numpy 1.26's `argpartition`: its introselect, so ties
//! pick the same tracks), `colour_name`, `text`, and the playlist's NML edit (`_playlist_node`, `_folder_children`,
//! `_with_playlist`). Errors are SystemExit messages as `Error::Py("SystemExit: ...")`.

use crate::py;
use crate::tempo::{fmt_g, np_mean, py_round};
use crate::traktor::{self, Error, Result};

pub const COLOR_NAMES: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Magenta"];
pub const LEARNED: &str = "mine";
pub const FOLDER: &str = "Sets (Track Analyzer)";
pub const BACKUP_PREFIX: &str = "collection.nml.before-set-";

const HYPE_STEP: f64 = 1.5;
const KEY_CLASH: f64 = 4.0;
const KEY_UNKNOWN: f64 = 1.5;
const SAME_ARTIST: f64 = 2.0;
const BPM_JUMP: f64 = 25.0;
const STAR_BONUS: f64 = 0.25;
const BEAM: usize = 256;
const PER_STATE: usize = 24;

pub type Arc = Vec<(f64, f64, f64)>;

pub fn exit<T>(m: impl std::fmt::Display) -> Result<T> {
    Err(Error::Py(format!("SystemExit: {m}")))
}

fn unsup<T>(m: &str) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

/// ARCS[name].
pub fn named_arc(name: &str) -> Option<Arc> {
    Some(match name {
        "warmup" => vec![(0.0, 6.8, 2.0), (1.0, 3.5, 6.5)],
        "peak" => vec![(0.0, 3.0, 7.0), (0.5, 1.5, 9.5), (0.75, 2.5, 8.0), (1.0, 1.2, 10.0)],
        "journey" => vec![(0.0, 6.8, 2.5), (0.35, 4.5, 5.5), (0.75, 1.5, 9.5), (1.0, 5.5, 6.0)],
        "closing" => vec![(0.0, 2.0, 9.0), (0.6, 4.0, 7.0), (1.0, 6.5, 4.0)],
        _ => return None,
    })
}

/// `_colour(name)`.
pub fn colour_of(name: Option<&str>) -> Option<i64> {
    name.and_then(|n| COLOR_NAMES.iter().position(|c| *c == n)).map(|i| i as i64 + 1)
}

/// `colour_name(pos)`: Python's round (half to even), clipped to 1..7.
pub fn colour_name(pos: f64) -> &'static str {
    let r = pos.round_ties_even().clamp(1.0, 7.0);
    COLOR_NAMES[r as usize - 1]
}

fn skip_ws(c: &[char], mut i: usize) -> usize {
    while i < c.len() && py::is_space(c[i]) {
        i += 1;
    }
    i
}

/// re's `\d` on a str pattern (`str.isdecimal`: other scripts' digits too; float() takes them).
fn is_d(c: char) -> bool {
    py::decimal(c).is_some()
}

fn digits(c: &[char], mut i: usize) -> usize {
    while i < c.len() && is_d(c[i]) {
        i += 1;
    }
    i
}

/// re.fullmatch(r"([A-Za-z]+|\d(?:\.\d+)?)\s*/\s*(\d+(?:\.\d+)?)", p): (colour, hype).
fn arc_point(p: &str) -> Option<(String, String)> {
    let c: Vec<char> = p.chars().collect();
    let mut i = 0;
    if c.first()?.is_ascii_alphabetic() {
        while i < c.len() && c[i].is_ascii_alphabetic() {
            i += 1;
        }
    } else if is_d(c[0]) {
        i = 1;
        if i + 1 < c.len() && c[i] == '.' && is_d(c[i + 1]) {
            i = digits(&c, i + 1);
        }
    } else {
        return None;
    }
    let col: String = c[..i].iter().collect();
    i = skip_ws(&c, i);
    if c.get(i) != Some(&'/') {
        return None;
    }
    i = skip_ws(&c, i + 1);
    let h0 = i;
    i = digits(&c, i);
    if i == h0 {
        return None;
    }
    if i < c.len() && c[i] == '.' {
        let j = digits(&c, i + 1);
        if j == i + 1 {
            return None;
        }
        i = j;
    }
    (i == c.len()).then(|| (col, c[h0..].iter().collect()))
}

/// `parse_arc(text)`.
pub fn parse_arc(text: &str) -> Result<Arc> {
    let parts: Vec<&str> = text.split(',').map(py::strip).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return exit("--arc: a name (warmup, peak, journey, closing, mine) or at least two points like Magenta/3,Red/9");
    }
    let mut pts = vec![];
    for (i, p) in parts.iter().enumerate() {
        let Some((c, h)) = arc_point(p) else { return exit(format!("--arc: '{p}' isn't colour/hype, e.g. Magenta/3")) };
        let col = if c.chars().all(|x| x.is_ascii_alphabetic()) {
            let cap = c[..1].to_uppercase() + &c[1..].to_lowercase();
            colour_of(Some(&cap)).map(|v| v as f64)
        } else {
            py::float(&c)
        };
        let Some(col) = col.filter(|v| (1.0..=7.0).contains(v)) else {
            return exit(format!("--arc: '{c}' isn't one of {} (or 1-7)", COLOR_NAMES.join(", ")));
        };
        let Some(h) = py::float(&h) else { return unsup("a hype float") };
        if !(1.0..=10.0).contains(&h) {
            return exit(format!("--arc: hype {} isn't 1-10", fmt_g(h)));
        }
        pts.push((i as f64 / (parts.len() - 1) as f64, col, h));
    }
    Ok(pts)
}

/// np.linspace(a, b, n) for n >= 1.
pub fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    if n == 1 {
        return vec![a];
    }
    let step = (b - a) / (n - 1) as f64;
    let mut y: Vec<f64> = (0..n).map(|i| i as f64 * step + a).collect();
    y[n - 1] = b;
    y
}

/// np.interp(x, xp, fp) for increasing xp of 2+ points (fp may hold NaN or inf: numpy's fix-ups).
fn interp(xs: &[f64], xp: &[f64], fp: &[f64]) -> Vec<f64> {
    let k = xp.len();
    xs.iter()
        .map(|&x| {
            if x < xp[0] {
                return fp[0];
            }
            if x > xp[k - 1] {
                return fp[k - 1];
            }
            let j = (0..k).rev().find(|&j| xp[j] <= x).unwrap();
            if j == k - 1 || xp[j] == x {
                return fp[j];
            }
            let slope = (fp[j + 1] - fp[j]) / (xp[j + 1] - xp[j]);
            let y = slope * (x - xp[j]) + fp[j];
            if !y.is_nan() {
                return y;
            }
            // numpy's second try from the right end, then the flat case (inf to inf)
            let y = slope * (x - xp[j + 1]) + fp[j + 1];
            if y.is_nan() && fp[j] == fp[j + 1] { fp[j] } else { y }
        })
        .collect()
}

/// `targets(arc, n)`: each slot's colour and hype.
pub fn targets(arc: &Arc, n: usize) -> Result<(Vec<f64>, Vec<f64>)> {
    let xs = linspace(0.0, 1.0, n);
    let px: Vec<f64> = arc.iter().map(|p| p.0).collect();
    if px.len() < 2 || px.windows(2).any(|w| !(w[0] < w[1])) {
        // parse_arc, the named arcs and learned_arc all make 2+ increasing positions
        return unsup(&format!("internal error at {}:{}: an arc whose positions don't increase (a bug: please report it)",
                              file!(), line!()));
    }
    let pc: Vec<f64> = arc.iter().map(|p| p.1).collect();
    let ph: Vec<f64> = arc.iter().map(|p| p.2).collect();
    Ok((interp(&xs, &px, &pc), interp(&xs, &px, &ph)))
}

/// `_artist(a)` of an already lower-cased artist: the text before the first " feat. ", " ft ", " & ", " x ", " vs " or
/// ",", stripped.
pub fn artist_key(lower: &str) -> String {
    let c: Vec<char> = lower.chars().collect();
    let joins: [&[char]; 5] = [&['f', 'e', 'a', 't'], &['f', 't'], &['&'], &['x'], &['v', 's']];
    let mut cut = c.len();
    'scan: for p in 0..c.len() {
        if c[p] == ',' {
            cut = p;
            break;
        }
        if !py::is_space(c[p]) {
            continue;
        }
        let q = skip_ws(&c, p);
        for (n, w) in joins.iter().enumerate() {
            if c.len() >= q + w.len() && &c[q..q + w.len()] == *w {
                let mut e = q + w.len();
                if n != 2 && n != 3 && c.get(e) == Some(&'.') && c.get(e + 1).is_some_and(|x| py::is_space(*x)) {
                    e += 1;
                }
                if c.get(e).is_some_and(|x| py::is_space(*x)) {
                    cut = p;
                    break 'scan;
                }
            }
        }
    }
    py::strip(&c[..cut].iter().collect::<String>()).to_string()
}

/// What the planner knows of a track (`library()`'s dict).
#[derive(Clone, Debug)]
pub struct Track {
    pub path: String,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub bpm: Option<i64>,
    pub camelot: Option<String>,
    pub colour: f64,
    pub colour_is_yours: bool,
    pub hype: i64,
    pub stars: Option<i64>,
    pub seconds: Option<f64>,
    pub genres: Vec<String>,
    /// The scan's approachability (crates' Warm-up order).
    pub approachability: Option<f64>,
    /// `_artist(artist)`, filled by the caller (needs Python's lower).
    pub artist_key: String,
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// `transition_costs(tracks, bpm_step)`, row-major n×n. `neighbours(key)`: collection.camelot_neighbors.
pub fn transition_costs(tracks: &[Track], bpm_step: Option<f64>, neighbours: &dyn Fn(&str) -> Result<Vec<String>>) -> Result<Vec<f64>> {
    let n = tracks.len();
    let mut cost = vec![0.0f64; n * n];
    let mut mixes: std::collections::HashMap<&str, Vec<String>> = Default::default();
    for t in tracks {
        if let Some(k) = nonempty(&t.camelot)
            && !mixes.contains_key(k)
        {
            mixes.insert(k, neighbours(k)?);
        }
    }
    let bpms: Vec<f64> = tracks.iter().map(|t| t.bpm.filter(|b| *b != 0).map_or(f64::NAN, |b| b as f64)).collect();
    for a in 0..n {
        let ka = nonempty(&tracks[a].camelot);
        for b in 0..n {
            let kb = nonempty(&tracks[b].camelot);
            let c = &mut cost[a * n + b];
            match (ka, kb) {
                (Some(ka), Some(kb)) => {
                    if !mixes[ka].iter().any(|m| m == kb) {
                        *c += KEY_CLASH;
                    }
                }
                _ => *c += KEY_UNKNOWN,
            }
            if !tracks[a].artist_key.is_empty() && tracks[a].artist_key == tracks[b].artist_key {
                *c += SAME_ARTIST;
            }
        }
    }
    if let Some(step) = bpm_step.filter(|s| *s != 0.0) {
        for a in 0..n {
            for b in 0..n {
                let mut jump = (bpms[b] - bpms[a]).abs() / bpms[a] * 100.0;
                if jump.is_nan() {
                    jump = 0.0;
                } else if jump.is_infinite() {
                    jump = if jump > 0.0 { f64::MAX } else { f64::MIN };
                }
                cost[a * n + b] += if jump > step { BPM_JUMP } else { 0.0 };
            }
        }
    }
    for a in 0..n {
        cost[a * n + a] = f64::INFINITY;
    }
    Ok(cost)
}

// ---- numpy 1.26's argpartition (npysort/selection.cpp, introselect_<Tag, arg=true>) ----------------------------------

fn less(a: f64, b: f64) -> bool {
    a < b || (b != b && a == a)
}

fn msb(mut n: usize) -> i64 {
    let mut d = 0;
    while n > 1 {
        n >>= 1;
        d += 1;
    }
    d
}

/// np.argpartition(v, kth) (one kth, 0 <= kth < len).
pub fn argpartition(v: &[f64], kth: usize) -> Result<Vec<usize>> {
    let mut t: Vec<usize> = (0..v.len()).collect();
    introselect(&|a, b| less(v[a], v[b]), &mut t, kth);
    Ok(t)
}

/// numpy 1.26's introselect_ (selection.cpp) on the indices `t` (arg=true, no pivot store): median of 3 while the
/// depth lasts, then the median of medians of 5.
fn introselect(lt: &dyn Fn(usize, usize) -> bool, t: &mut [usize], kth: usize) {
    let num = t.len();
    let mut low = 0usize;
    let mut high = num - 1;
    if kth - low < 3 {
        for i in 0..=kth {
            let mut mi = i;
            let mut mv = t[i];
            for k in i + 1..num {
                if lt(t[k], mv) {
                    mi = k;
                    mv = t[k];
                }
            }
            t.swap(i, mi);
        }
        return;
    }
    if kth == num - 1 {
        let mut mi = low;
        let mut mv = t[low];
        for k in low + 1..num {
            if !lt(t[k], mv) {
                mi = k;
                mv = t[k];
            }
        }
        t.swap(kth, mi);
        return;
    }
    let mut depth = msb(num) * 2;
    while low + 1 < high {
        let mut ll = low + 1;
        let mut hh = high;
        if depth > 0 || hh - ll < 5 {
            let mid = low + (high - low) / 2;
            if lt(t[high], t[mid]) {
                t.swap(high, mid);
            }
            if lt(t[high], t[low]) {
                t.swap(high, low);
            }
            if lt(t[low], t[mid]) {
                t.swap(low, mid);
            }
            t.swap(mid, low + 1);
        } else {
            #[cfg(test)]
            MOM.with(|c| c.set(c.get() + 1));
            let mid = ll + median_of_median5(lt, &mut t[ll..hh]);
            t.swap(mid, low);
            ll -= 1;
            hh += 1;
        }
        depth -= 1;
        let pivot = t[low]; // not moved by the loop below
        loop {
            loop {
                ll += 1;
                if !lt(t[ll], pivot) {
                    break;
                }
            }
            loop {
                hh -= 1;
                if !lt(pivot, t[hh]) {
                    break;
                }
            }
            if hh < ll {
                break;
            }
            t.swap(ll, hh);
        }
        t.swap(low, hh);
        if hh >= kth {
            high = hh - 1;
        }
        if hh <= kth {
            low = ll;
        }
    }
    if low + 1 == high && lt(t[high], t[low]) {
        t.swap(high, low);
    }
}

#[cfg(test)]
thread_local!(static MOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// numpy's median5_: sorts enough of 5 to name the median's place (1, 2 or 3).
fn median5(lt: &dyn Fn(usize, usize) -> bool, t: &mut [usize]) -> usize {
    for (a, b) in [(1, 0), (4, 3), (3, 0), (4, 1), (2, 1)] {
        if lt(t[a], t[b]) {
            t.swap(a, b);
        }
    }
    if lt(t[3], t[2]) {
        if lt(t[3], t[1]) { 1 } else { 3 }
    } else {
        2
    }
}

/// numpy's median_of_median5_: each group of 5's median moved to the front, then their median selected; its place.
fn median_of_median5(lt: &dyn Fn(usize, usize) -> bool, t: &mut [usize]) -> usize {
    let nmed = t.len() / 5;
    for i in 0..nmed {
        let m = median5(lt, &mut t[i * 5..i * 5 + 5]);
        t.swap(i * 5 + m, i);
    }
    if nmed > 2 {
        introselect(lt, &mut t[..nmed], nmed / 2);
    }
    nmed / 2
}

/// `plan(tracks, tc, th, bpm_step, bpm_target, first, last)`: (track indices in order, total cost).
pub fn plan(tracks: &[Track], tc: &[f64], th: &[f64], trans: &[f64], bpm_target: Option<&[f64]>, first: Option<usize>,
            last: Option<usize>) -> Result<(Vec<usize>, f64)> {
    let (n, k) = (tc.len(), tracks.len());
    let mut node = vec![0.0f64; n * k];
    for i in 0..n {
        for (j, t) in tracks.iter().enumerate() {
            let dc = t.colour - tc[i];
            let dh = (t.hype as f64 - th[i]) / HYPE_STEP;
            let mut c = dc * dc + dh * dh;
            c -= STAR_BONUS * (t.stars.filter(|s| *s != 0).unwrap_or(3) as f64 - 3.0);
            if let Some(bt) = bpm_target {
                let b = t.bpm.filter(|b| *b != 0).map_or(f64::NAN, |b| b as f64);
                let d = (b - bt[i]) / 2.0;
                let x = d * d * 0.25;
                c += if x.is_nan() { 1.0 } else if x.is_infinite() { f64::MAX } else { x };
            }
            node[i * k + j] = c;
        }
    }
    for (i, j) in [(0, first), (n - 1, last)] {
        if let Some(j) = j {
            for r in 0..n {
                node[r * k + j] = f64::INFINITY;
            }
            for c in 0..k {
                node[i * k + c] = f64::INFINITY;
            }
            node[i * k + j] = 0.0;
        }
    }
    let mut beam: Vec<(f64, Vec<usize>)> = (0..k).filter(|&j| node[j].is_finite()).map(|j| (node[j], vec![j])).collect();
    beam.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    beam.truncate(BEAM);
    let mut v = vec![0.0f64; k];
    for i in 1..n {
        let mut cands: Vec<(f64, Vec<usize>)> = vec![];
        for (cost, seq) in &beam {
            let last = *seq.last().unwrap();
            for j in 0..k {
                v[j] = (cost + trans[last * k + j]) + node[i * k + j];
            }
            for &s in seq {
                v[s] = f64::INFINITY;
            }
            let top: Vec<usize> = if k > PER_STATE {
                let mut p = argpartition(&v, PER_STATE.min(k - 1))?;
                p.truncate(PER_STATE);
                p
            } else {
                (0..k).collect()
            };
            for j in top {
                if v[j].is_finite() {
                    let mut s = seq.clone();
                    s.push(j);
                    cands.push((v[j], s));
                }
            }
        }
        cands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut seen = std::collections::HashSet::new();
        beam = vec![];
        for (c, seq) in cands {
            let mut set = seq.clone();
            set.sort_unstable();
            if seen.insert((*seq.last().unwrap(), set)) {
                beam.push((c, seq));
                if beam.len() == BEAM {
                    break;
                }
            }
        }
        if beam.is_empty() {
            return exit("No set fits these rules (check --start and --end).");
        }
    }
    let (cost, seq) = beam.swap_remove(0);
    Ok((seq, cost))
}

/// round(x, n) as a float.
pub fn r(x: f64, n: usize) -> f64 {
    py_round(x, n)
}

/// One row of the plan (build's dict).
pub struct Row {
    pub slot: usize,
    pub target_colour: f64,
    pub target_hype: f64,
    pub colour: &'static str,
    pub colour_position: f64,
    pub colour_is_yours: bool,
    pub hype: i64,
    pub camelot: Option<String>,
    pub key_mixes: Option<bool>,
    pub bpm: Option<i64>,
    pub stars: Option<i64>,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub path: String,
}

pub struct Built {
    pub arc: String,
    pub points: Arc,
    pub sessions: Option<i64>,
    pub library: String,
    pub pool: usize,
    pub rows: Vec<Row>,
    pub clashes: i64,
    pub cost: f64,
    pub colour_off: f64,
    pub hype_off: f64,
    pub minutes: Option<i64>,
}

/// build's rows and sums from the plan.
pub fn rows(tracks: &[Track], seq: &[usize], tc: &[f64], th: &[f64], neighbours: &dyn Fn(&str) -> Result<Vec<String>>)
    -> Result<(Vec<Row>, i64, f64, f64, Option<i64>)> {
    let mut rows = vec![];
    let mut clashes = 0;
    for (i, &j) in seq.iter().enumerate() {
        let t = &tracks[j];
        let mut mix = None;
        if i > 0 {
            let prev = &tracks[seq[i - 1]];
            mix = match (nonempty(&t.camelot), nonempty(&prev.camelot)) {
                (Some(a), Some(b)) => Some(neighbours(b)?.iter().any(|m| m == a)),
                _ => None,
            };
            clashes += (mix == Some(false)) as i64;
        }
        rows.push(Row {
            slot: i + 1, target_colour: r(tc[i], 2), target_hype: r(th[i], 1), colour: colour_name(t.colour),
            colour_position: r(t.colour, 2), colour_is_yours: t.colour_is_yours, hype: t.hype, camelot: t.camelot.clone(),
            key_mixes: mix, bpm: t.bpm, stars: t.stars, artist: t.artist.clone(), title: t.title.clone(), path: t.path.clone(),
        });
    }
    let secs: Vec<f64> = seq.iter().filter_map(|&j| tracks[j].seconds.filter(|s| *s != 0.0)).collect();
    let co: Vec<f64> = rows.iter().map(|r| (r.colour_position - r.target_colour).abs()).collect();
    let ho: Vec<f64> = rows.iter().map(|r| (r.hype as f64 - r.target_hype).abs()).collect();
    let minutes = if secs.is_empty() {
        None
    } else {
        let s = secs.iter().fold(0.0, |a, b| a + b) / 60.0;
        Some(py::round(s).map_err(Error::Py)?.ok_or(Error::Unsupported("round of a big sum".into()))?)
    };
    Ok((rows, clashes, r(np_mean(&co), 2), r(np_mean(&ho), 2), minutes))
}

fn or_none(s: &Option<String>) -> String {
    s.clone().unwrap_or_else(|| "None".into())
}

/// `text(d)`.
pub fn text(d: &Built) -> String {
    let arc: Vec<String> = d.points.iter().map(|p| format!("{}/{}", colour_name(r(p.1, 2)), fmt_g(r(p.2, 1)))).collect();
    let mut head = format!("Set: {} ({}), {}", d.arc, arc.join(" → "), d.library);
    if let Some(s) = d.sessions.filter(|s| *s != 0) {
        head += &format!(", learned from {s} sessions");
    }
    let mut out = vec![head, format!("{} tracks chosen from {}", d.rows.len(), d.pool), String::new(),
                       format!("  {:>2}  {:12} {:8} {:>4}  {:>4}   {:>4} {:5}  track", "#", "aim", "colour", "hype", "key", "bpm", "stars")];
    for row in &d.rows {
        let aim = format!("{}/{:.0}", &colour_name(row.target_colour).chars().take(7).collect::<String>(), row.target_hype);
        let col = format!("{}{}", row.colour, if row.colour_is_yours { "" } else { "?" });
        let mark = if row.slot > 1 { match row.key_mixes { Some(true) => " ", Some(false) => "✗", None => "·" } } else { " " };
        let stars = match row.stars { Some(s) if s != 0 => "★".repeat(s.max(0) as usize), _ => "-".into() };
        let name = match nonempty(&row.artist) {
            Some(a) => format!("{a} - {}", or_none(&row.title)),
            None => or_none(&row.title),
        };
        let key = nonempty(&row.camelot).unwrap_or("-");
        let bpm = row.bpm.filter(|b| *b != 0).map_or("-".into(), |b| b.to_string());
        out.push(format!("  {:>2}  {:12} {:8} {:>4}  {:>4} {} {:>4} {:5}  {}", row.slot, aim, col, row.hype, key, mark, bpm, stars,
                         name.chars().take(64).collect::<String>()));
    }
    let mut last = format!("Key clashes: {}. Off the arc on average: {} colours, {} hype.", d.clashes, fmt_g(d.colour_off), fmt_g(d.hype_off));
    if let Some(m) = d.minutes.filter(|m| *m != 0) {
        last += &format!(" Played in full: {m} min.");
    }
    out.extend([String::new(), last,
                "aim = the arc's colour/hype for that slot. ✗ = key doesn't mix with the track before, · = key unknown, colour ? = predicted, not set by you.".into()]);
    out.join("\n")
}

// ---- the Traktor playlist --------------------------------------------------------------------------------------

/// `_playlist_node(name, keys, folder)`.
pub fn playlist_node(name: &str, keys: &[String], folder: &str) -> String {
    let seed = if folder == FOLDER { format!("set:{name}") } else { format!("{folder}:{name}") };
    let uid = traktor::uuid5_hex(&seed);
    let entries: String = keys.iter().map(|k| format!("<ENTRY><PRIMARYKEY TYPE=\"TRACK\" KEY=\"{}\"></PRIMARYKEY>\n</ENTRY>\n", traktor::esc(k))).collect();
    format!("<NODE TYPE=\"PLAYLIST\" NAME=\"{}\"><PLAYLIST ENTRIES=\"{}\" TYPE=\"LIST\" UUID=\"{uid}\">{entries}</PLAYLIST>\n</NODE>\n",
            traktor::esc(name), keys.len())
}

/// `_folder_children(folder)`.
fn folder_children(folder: &str) -> Result<Vec<String>> {
    let Some(s) = folder.find("<SUBNODES") else { return unsup("a folder without SUBNODES (Python: ValueError)") };
    let Some(g) = folder[s..].find('>') else { return unsup("a folder without SUBNODES' end") };
    let mut i = s + g + 1;
    let mut kids = vec![];
    while let Some(k) = folder[i..].find("<NODE ") {
        let j = i + k;
        let end = traktor::node_span(folder, j)?;
        kids.push(folder[j..end].to_string());
        i = end;
    }
    Ok(kids)
}

/// `_with_playlist(text, name, node, folder, first)`: (text, whether a playlist of that name was there).
pub fn with_playlist(text: &str, name: &str, node: Option<&str>, folder: &str, first: bool) -> Result<(String, bool)> {
    let head = format!("<NODE TYPE=\"FOLDER\" NAME=\"{}\">", traktor::esc(folder));
    let i = text.find(&head);
    let mut kids = match i {
        Some(i) => folder_children(&text[i..traktor::node_span(text, i)?])?,
        None => vec![],
    };
    let mine = format!("<NODE TYPE=\"PLAYLIST\" NAME=\"{}\">", traktor::esc(name));
    let at = kids.iter().position(|k| k.starts_with(&mine));
    if let Some(a) = at {
        kids.splice(a..a + 1, node.map(String::from));
    } else if let Some(n) = node {
        if first { kids.insert(0, n.to_string()) } else { kids.push(n.to_string()) }
    }
    let node_text = format!("{head}<SUBNODES COUNT=\"{}\">{}</SUBNODES>\n</NODE>\n", kids.len(), kids.concat());
    let had = at.is_some();
    Ok(match i {
        Some(_) if kids.is_empty() => (traktor::remove_root_folder(text, folder)?.0, had),
        Some(_) => (traktor::swap_root_folder(text, folder, &node_text)?.0, had),
        None if !kids.is_empty() => (traktor::insert_root_node(text, &node_text)?, had),
        None => (text.to_string(), had),
    })
}

/// `bpm_bounds(text)` of a non-empty range: (lo, hi).
pub fn bpm_bounds(text: &str) -> Result<(f64, f64)> {
    let bad = || exit("--bpm: a range like 124-132 (or one BPM)");
    let c: Vec<char> = text.chars().collect();
    let num = |i: usize| -> Option<(usize, f64)> {
        let j = digits(&c, i);
        if j == i {
            return None;
        }
        let mut e = j;
        if c.get(j) == Some(&'.') && c.get(j + 1).is_some_and(|&x| is_d(x)) {
            e = digits(&c, j + 1);
        }
        Some((e, py::float(&c[i..e].iter().collect::<String>())?))
    };
    let mut i = skip_ws(&c, 0);
    let Some((e, lo)) = num(i) else { return bad() };
    i = skip_ws(&c, e);
    let mut hi = lo;
    if c.get(i) == Some(&'-') {
        let Some((e, h)) = num(skip_ws(&c, i + 1)) else { return bad() };
        hi = h;
        i = skip_ws(&c, e);
    }
    if i != c.len() {
        return bad();
    }
    Ok((lo.min(hi), lo.max(hi)))
}

#[cfg(test)]
mod argpartition_tests {
    use super::*;

    #[test]
    fn interp_with_nan_and_inf_like_numpy() {
        let (c, _) = targets(&vec![(0.1, 1.0, 1.0), (0.3, f64::NAN, 1.0), (0.5, 3.0, 1.0), (0.7, f64::INFINITY, 1.0),
                                   (0.9, f64::INFINITY, 1.0)], 7).unwrap();
        let want = [1.0, f64::NAN, f64::NAN, 3.0, f64::INFINITY, f64::INFINITY, f64::INFINITY]; // np.interp
        assert!(c.iter().zip(want).all(|(a, b)| a == &b || (a.is_nan() && b.is_nan())), "{c:?}");
    }
    use std::cell::{Cell, RefCell};

    /// McIlroy's antiqsort adversary drives introselect into its median-of-medians fallback; numpy 1.26's
    /// np.argpartition on the values it fixes gives the same order.
    #[test]
    fn median_of_medians_like_numpy() {
        let n = 40usize;
        let gas = n as i64;
        let val = RefCell::new(vec![gas; n]);
        let (solid, cand) = (Cell::new(0i64), Cell::new(0usize));
        let lt = |x: usize, y: usize| {
            let mut v = val.borrow_mut();
            if v[x] == gas && v[y] == gas {
                let f = if x == cand.get() { x } else { y };
                v[f] = solid.get();
                solid.set(solid.get() + 1);
            }
            if v[x] == gas {
                cand.set(x)
            } else if v[y] == gas {
                cand.set(y)
            }
            v[x] < v[y]
        };
        introselect(&lt, &mut (0..n).collect::<Vec<_>>(), n / 2);
        let v: Vec<f64> = val.borrow().iter().map(|&x| x as f64).collect();
        MOM.with(|c| c.set(0));
        let r = argpartition(&v, n / 2).unwrap();
        assert!(MOM.with(|c| c.get()) > 0);
        assert_eq!(r, [19, 39, 20, 0, 21, 2, 22, 4, 23, 6, 24, 8, 25, 10, 26, 12, 27, 14, 28, 16, 5, 11, 13, 15, 29, 30, 7, 35, 1,
                       3, 17, 31, 9, 33, 34, 32, 36, 37, 38, 18]);
    }
}
