//! The pure parts of tracklist.py (docs/RUST.md stage 12a-1a): --start, placing a history's plays in a recording,
//! the key checks, the key lock verdict, the psy/juke hold and the mixing effect. Python's rules kept: strptime's
//! patterns, builtin min/max (the first wins a tie or a NaN), int() on Camelot numbers, half-to-even rounding.

use crate::py;

pub const PITCH_NAMES: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
pub const LAGS: [i64; 6] = [0, 30, 60, 90, 120, 150];
pub const MAIN_TRIM: f64 = 0.2;

/// Python's min(a, b) / max(a, b): a unless b is strictly smaller / larger.
fn pmin(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}
fn pmax(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

// ---------------------------------------------------------------------------- --start

#[derive(Clone, Copy)]
enum Tok {
    Y,
    Mo,
    D,
    H,
    Mi,
    S,
    Lit(u8),
    Ws,
}

/// strptime's alternatives per field, in its order: each a list of byte ranges.
fn alts(t: Tok) -> &'static [&'static [(u8, u8)]] {
    const DG: (u8, u8) = (b'0', b'9');
    match t {
        Tok::Y => &[&[DG, DG, DG, DG]],
        Tok::Mo => &[&[(b'1', b'1'), (b'0', b'2')], &[(b'0', b'0'), (b'1', b'9')], &[(b'1', b'9')]],
        Tok::D => &[&[(b'3', b'3'), (b'0', b'1')], &[(b'1', b'2'), DG], &[(b'0', b'0'), (b'1', b'9')], &[(b'1', b'9')],
                    &[(b' ', b' '), (b'1', b'9')]],
        Tok::H => &[&[(b'2', b'2'), (b'0', b'3')], &[(b'0', b'1'), DG], &[DG]],
        Tok::Mi => &[&[(b'0', b'5'), DG], &[DG]],
        Tok::S => &[&[(b'6', b'6'), (b'0', b'1')], &[(b'0', b'5'), DG], &[DG]],
        _ => &[],
    }
}

fn is_ws(b: u8) -> bool {
    py::is_space(b as char)
}

/// The first match in the regex's priority order (no end anchor, as re.match): the fields' values and the end.
fn matches(toks: &[Tok], s: &[u8], pos: usize, vals: &mut [u32; 6]) -> Option<usize> {
    let Some((&t, rest)) = toks.split_first() else { return Some(pos) };
    match t {
        Tok::Lit(c) => {
            if pos < s.len() && s[pos].eq_ignore_ascii_case(&c) { matches(rest, s, pos + 1, vals) } else { None }
        }
        Tok::Ws => {
            let mut end = pos;
            while end < s.len() && is_ws(s[end]) {
                end += 1;
            }
            (pos + 1..=end).rev().find_map(|e| matches(rest, s, e, vals))
        }
        _ => {
            let slot = match t { Tok::Y => 0, Tok::Mo => 1, Tok::D => 2, Tok::H => 3, Tok::Mi => 4, _ => 5 };
            for alt in alts(t) {
                let n = alt.len();
                if pos + n <= s.len() && alt.iter().zip(&s[pos..pos + n]).all(|(&(lo, hi), &b)| lo <= b && b <= hi) {
                    let v = s[pos..pos + n].iter().filter(|b| b.is_ascii_digit()).fold(0, |v, b| v * 10 + (b - b'0') as u32);
                    let old = vals[slot];
                    vals[slot] = v;
                    if let Some(e) = matches(rest, s, pos + n, vals) {
                        return Some(e);
                    }
                    vals[slot] = old;
                }
            }
            None
        }
    }
}

fn tokens(fmt: &str) -> Vec<Tok> {
    let b = fmt.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(match b[i + 1] { b'Y' => Tok::Y, b'm' => Tok::Mo, b'd' => Tok::D, b'H' => Tok::H, b'M' => Tok::Mi, _ => Tok::S });
            i += 2;
        } else if b[i] == b' ' {
            out.push(Tok::Ws);
            i += 1;
        } else {
            out.push(Tok::Lit(b[i]));
            i += 1;
        }
    }
    out
}

fn month_days(y: u32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub(crate) fn strptime(text: &str, fmt: &str) -> Option<[u32; 6]> {
    let s = text.as_bytes();
    let mut v = [1900, 1, 1, 0, 0, 0];
    let end = matches(&tokens(fmt), s, 0, &mut v)?;
    // unconverted data, or a value datetime() refuses (year 0, 30 February, second 60/61)
    (end == s.len() && v[0] >= 1 && v[2] <= month_days(v[0], v[1]) && v[5] <= 59).then_some(v)
}

/// tracklist.parse_start: (year, month, day, hour, minute, second), or None where Python raises SystemExit.
/// `day` is the recording's date (or today). Only ASCII text: anything else is Python's (\d and \s take Unicode).
pub fn parse_start(text: &str, day: (u32, u32, u32)) -> Result<Option<[u32; 6]>, String> {
    if !text.is_ascii() {
        return Err("not ASCII".into());
    }
    for fmt in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M"] {
        if let Some(v) = strptime(text, fmt) {
            return Ok(Some(v));
        }
    }
    for fmt in ["%H:%M:%S", "%H:%M"] {
        if let Some(v) = strptime(text, fmt) {
            return Ok(Some([day.0, day.1, day.2, v[3], v[4], v[5]]));
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------- placing plays

/// One play: its start in microseconds after the recording's, seconds played, played to the public.
pub struct Play {
    pub start_us: i64,
    pub seconds: f64,
    pub public: bool,
}

/// tracklist.place: (index into plays, rec_start, rec_end, next_start) for each play heard in the recording.
pub fn place(plays: &[Play], duration: f64) -> Vec<(usize, f64, f64, f64)> {
    let mut out: Vec<(usize, f64, f64, f64)> = vec![];
    for (i, p) in plays.iter().enumerate() {
        let a = p.start_us as f64 / 1e6; // timedelta.total_seconds(): microseconds / 10**6, correctly rounded
        let b = pmin(duration, a + p.seconds);
        if b > pmax(0.0, a) && p.public {
            out.push((i, pmax(0.0, a), b, 0.0));
        }
    }
    for i in 0..out.len() {
        out[i].3 = if i + 1 < out.len() { out[i + 1].1 } else { out[i].2 };
    }
    out
}

pub fn slot(rec_start: f64, rec_end: f64, next_start: f64, lag: f64) -> (f64, f64) {
    (rec_start + lag, pmax(rec_start + lag, pmin(rec_end, next_start + lag)))
}

pub fn window(rec_start: f64, rec_end: f64, next_start: f64, lag: f64) -> (f64, f64) {
    let (a, b) = slot(rec_start, rec_end, next_start, lag);
    let cut = MAIN_TRIM * (b - a);
    (a + cut, b - cut)
}

// ---------------------------------------------------------------------------- keys

/// int(code[:-1]) and code[-1]; Err where int() raises.
fn code(c: &str) -> Result<(i128, char), String> {
    let last = c.chars().last().ok_or("empty")?;
    let n = py::int(&c[..c.len() - last.len_utf8()]).ok_or("not a number")?;
    Ok((n, last))
}

pub fn key_relation(expected: Option<&str>, heard: Option<&str>) -> Result<Option<&'static str>, String> {
    let (Some(e), Some(h)) = (expected.filter(|s| !s.is_empty()), heard.filter(|s| !s.is_empty())) else { return Ok(None) };
    if e == h {
        return Ok(Some("match"));
    }
    let ((n1, l1), (n2, l2)) = (code(e)?, code(h)?);
    Ok(Some(if n1 == n2 {
        "relative major/minor"
    } else if l1 == l2 && matches!((n1 - n2).rem_euclid(12), 1 | 11) {
        "neighbour"
    } else {
        "mismatch"
    }))
}

pub fn camelot_step(a: Option<&str>, b: Option<&str>) -> Result<Option<&'static str>, String> {
    let (Some(a), Some(b)) = (a.filter(|s| !s.is_empty()), b.filter(|s| !s.is_empty())) else { return Ok(None) };
    let ((n1, l1), (n2, l2)) = (code(a)?, code(b)?);
    let d = (n1 - n2).rem_euclid(12).min((n2 - n1).rem_euclid(12)) + (l1 != l2) as i128;
    Ok(Some(match d { 0 => "same key", 1 => "one step", 2 => "two steps", _ => "clash" }))
}

/// tracklist._speed: played / own BPM folded into 0.7-1.4; None without both, or when the ratio isn't a positive
/// finite number (an inf or negative BPM looped forever, a NaN one crashed _off_key: bugs.md 2026-11-28).
pub fn speed(played: Option<f64>, own: Option<f64>) -> Option<f64> {
    let (Some(p), Some(o)) = (played.filter(|&x| x != 0.0), own.filter(|&x| x != 0.0)) else { return None };
    let mut r = p / o;
    if !(r > 0.0 && r.is_finite()) {
        return None;
    }
    while r > 1.4 {
        r /= 2.0;
    }
    while r < 0.7 {
        r *= 2.0;
    }
    Some(r)
}

fn pitch(name: &str) -> Option<i64> {
    Some(match name {
        "C" | "B#" => 0, "C#" | "Db" => 1, "D" => 2, "D#" | "Eb" => 3, "E" | "Fb" => 4, "F" | "E#" => 5,
        "F#" | "Gb" => 6, "G" => 7, "G#" | "Ab" => 8, "A" => 9, "A#" | "Bb" => 10, "B" | "Cb" => 11,
        _ => return None,
    })
}

/// analysis.camelot
pub fn camelot(key: &str, scale: &str) -> Option<String> {
    const MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
    const MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
    let pc = pitch(key)? as usize;
    Some(if scale == "minor" { format!("{}A", MINOR[pc]) } else { format!("{}B", MAJOR[pc]) })
}

/// tracklist._off_key: the key with key lock off; Ok(None) between two keys; Err where Python raises (a key name
/// outside analysis.PITCH).
pub fn off_key(key: Option<(&str, &str)>, speed: Option<f64>) -> Result<Option<String>, String> {
    let (Some((k, scale)), Some(s)) = (key, speed.filter(|&x| x != 0.0)) else { return Ok(None) };
    let pc = pitch(k).ok_or("key name")?;
    let semis = 12.0 * s.log2();
    let r = semis.round_ties_even();
    if (semis - r).abs() > 0.3 {
        return Ok(None);
    }
    if !r.is_finite() {
        return Err("int(nan)".into());
    }
    let name = PITCH_NAMES[(pc + r as i64).rem_euclid(12) as usize];
    Ok(camelot(name, scale))
}

pub struct Keylock {
    pub verdict: &'static str,
    pub on: i64,
    pub off: i64,
    pub lag: i64,
    pub per_lag: Vec<(i64, i64)>,
}

/// The choosing half of tracklist._fit_keys. tracks: (camelot, off_key) each; heard: ((track, lag), heard key).
pub fn pick_keylock(tracks: &[(Option<String>, Option<String>)], heard: &[((usize, i64), Option<String>)]) -> Keylock {
    let get = |i: usize, lag: i64| heard.iter().rev().find(|((j, l), _)| *j == i && *l == lag).map(|(_, h)| h);
    let mut best: [Option<(i64, i64)>; 2] = [None, None];
    let mut per: [Vec<(i64, i64)>; 2] = [vec![], vec![]];
    for lag in LAGS {
        let (mut on, mut off) = (0, 0);
        for (i, (cam, ok)) in tracks.iter().enumerate() {
            if let Some(h) = get(i, lag) {
                on += (h == cam) as i64;
                off += (h == ok) as i64;
            }
        }
        for (m, n) in [(0, on), (1, off)] {
            per[m].push((lag, n));
            if best[m].is_none_or(|b| n > b.0) {
                best[m] = Some((n, lag));
            }
        }
    }
    let (on, off) = (best[0].unwrap(), best[1].unwrap());
    let m = if off.0 >= on.0 + 2 { 1 } else { 0 };
    Keylock { verdict: ["on", "off"][m], on: on.0, off: off.0, lag: [on, off][m].1, per_lag: std::mem::take(&mut per[m]) }
}

/// A track's key check in tracklist.check: (expected_camelot to show, key_check).
pub fn key_check(verdict: &str, camelot: Option<&str>, off_key: Option<&str>, heard: &str)
                 -> Result<(Option<Option<String>>, String), String> {
    let expected = if verdict == "on" { camelot } else { off_key };
    let shown = (expected != camelot).then(|| expected.map(str::to_string));
    let mut c = key_relation(expected, Some(heard))?.unwrap_or("pitch between two keys").to_string();
    if verdict == "on" && c != "match" && off_key == Some(heard) {
        c += " (fits key lock off for this track)";
    }
    Ok((shown, c))
}

pub struct KeySummary {
    pub transitions: Vec<Option<&'static str>>,
    pub counts: Vec<(&'static str, usize)>,
    pub basis: &'static str,
    pub summary: String,
}

/// The end of tracklist.check: each change of track on the wheel, the key lock's basis and summary.
/// tracks: (heard_camelot, key_check) each.
pub fn key_summary(tracks: &[(Option<String>, Option<String>)], verdict: &str) -> Result<KeySummary, String> {
    let mut transitions = vec![None];
    for w in tracks.windows(2) {
        transitions.push(camelot_step(w[0].0.as_deref(), w[1].0.as_deref())?);
    }
    transitions.truncate(tracks.len());
    let steps: Vec<&str> = transitions.iter().flatten().copied().collect();
    let counts = ["same key", "one step", "two steps", "clash"].into_iter()
        .filter_map(|k| { let n = steps.iter().filter(|&&s| s == k).count(); (n > 0).then_some((k, n)) }).collect();
    let checks: Vec<&str> = tracks.iter().map(|t| t.1.as_deref().unwrap_or("")).collect();
    let judged = checks.iter().filter(|c| !c.is_empty()).count();
    let matched = checks.iter().filter(|c| c.starts_with("match")).count();
    let close = checks.iter().filter(|c| c.starts_with("relative") || c.starts_with("neighbour")).count();
    let basis = if verdict == "on" { "assumed (most DJs play with it on) and the keys agree" }
                else { "the keys fit key lock off clearly better" };
    let mut summary = format!("{matched} of {judged} tracks match");
    if close > 0 {
        summary += &format!(", {close} more one step away on the Camelot wheel");
    }
    if tracks.len() > judged {
        summary += &format!("; {} too short to judge", tracks.len() - judged);
    }
    Ok(KeySummary { transitions, counts, basis, summary })
}

// ---------------------------------------------------------------------------- styles

/// The capping in tracklist.corrected: each group's styles held to gate × the track's own-tempo maximum of the
/// group. groups hold indexes into the style classes (the ones the model has, in the group's order).
pub fn hold(heard: &[f32], native: &[f32], groups: &[Vec<usize>], gate: f64) -> Vec<f32> {
    let mut out = heard.to_vec();
    for g in groups.iter().filter(|g| !g.is_empty()) {
        let mut m = native[g[0]];
        for &k in &g[1..] {
            if native[k] > m {
                m = native[k];
            }
        }
        let cap = gate * m as f64; // exact in f64; rounding to f32 after the min gives numpy's value either way
        for &k in g {
            if cap < out[k] as f64 {
                out[k] = cap as f32;
            }
        }
    }
    out
}

/// numpy's argsort order for floats with kind="stable": NaN last, equal values in index order.
fn argsort(x: &[f32]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..x.len()).collect();
    idx.sort_by(|&i, &j| {
        let (a, b) = (x[i], x[j]);
        match (a.is_nan(), b.is_nan()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => a.partial_cmp(&b).unwrap(),
        }
    });
    idx
}

/// tracklist.mixing_effect: (up, down) as "Style +0.12" / "Style -0.12".
pub fn mixing_effect(diff: &[f32], names: &[String], n: usize, min_change: f64) -> (Vec<String>, Vec<String>) {
    let order = argsort(diff);
    let up = order.iter().rev().take(n).filter(|&&i| diff[i] as f64 >= min_change)
        .map(|&i| format!("{} +{:.2}", names[i], diff[i] as f64)).collect();
    let down = order.iter().take(n).filter(|&&i| diff[i] as f64 <= -min_change)
        .map(|&i| format!("{} {:.2}", names[i], diff[i] as f64)).collect();
    (up, down)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start() {
        let d = (2026, 11, 3);
        assert_eq!(parse_start("2026-11-03 21:04:37", d).unwrap(), Some([2026, 11, 3, 21, 4, 37]));
        assert_eq!(parse_start("2026-02-30 21:04", d).unwrap(), None);
        assert_eq!(parse_start("21:4", d).unwrap(), Some([2026, 11, 3, 21, 4, 0]));
        assert_eq!(parse_start("2026-1-3t9:05", d).unwrap(), Some([2026, 1, 3, 9, 5, 0]));
        assert_eq!(parse_start("12:60", d).unwrap(), None);
    }

    #[test]
    fn keys() {
        assert_eq!(key_relation(Some("8A"), Some("8B")).unwrap(), Some("relative major/minor"));
        assert_eq!(key_relation(Some("12A"), Some("1A")).unwrap(), Some("neighbour"));
        assert_eq!(camelot_step(Some("12A"), Some("2B")).unwrap(), Some("clash"));
        assert_eq!(speed(Some(f64::INFINITY), Some(120.0)), None);
        assert_eq!(speed(Some(140.0), Some(-120.0)), None);
        assert_eq!(off_key(Some(("A", "minor")), Some(2f64.powf(1.0 / 12.0))).unwrap(), Some("3A".into()));
    }
}

// ---------------------------------------------------------------------------- the library's rows

/// tracklist._library's reads: per path (already NFC as collection.nfc gives it) the genre, cnn_camelot and the
/// mood columns, or None where the library lacks it. `uri` is Python's own "file:<db>?mode=ro".
pub fn library(uri: &str, moods: &[String], paths: &[String])
               -> rusqlite::Result<Vec<Option<Vec<rusqlite::types::Value>>>> {
    use rusqlite::{OpenFlags, OptionalExtension};
    let con = rusqlite::Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
                                                    | OpenFlags::SQLITE_OPEN_URI)?;
    if paths.is_empty() {  // Python queries per path: nothing to look up, nothing read (a file with no tracks table)
        return Ok(vec![]);
    }
    let cols: Vec<String> = moods.iter().map(|m| format!("mood_{m}")).collect();
    let mut st = con.prepare(&format!("SELECT genre, cnn_camelot, {} FROM tracks WHERE path=?", cols.join(", ")))?;
    let n = 2 + moods.len();
    paths.iter().map(|p| st.query_row([p], |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i)).collect())
        .optional()).collect()
}

pub use rusqlite::types::Value;

// ---------------------------------------------------------------------------- stage 12a-1b: chapters, clips

/// analysis.fmt_time: int(round(sec)) as h:mm:ss or m:ss, divmod's floor rules for a negative time.
pub fn fmt_time(sec: f64) -> Result<String, String> {
    let s = py::round(sec)?.ok_or("too big")?;
    let (h, rem) = (s.div_euclid(3600), s.rem_euclid(3600));
    let (m, s) = (rem / 60, rem % 60);
    Ok(if h != 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") })
}

/// tracklist._seconds: int() per ':' part, base 60, as a float.
pub fn seconds(text: &str) -> Result<f64, String> {
    let mut v: i128 = 0;
    for part in text.split(':') {
        let x = py::int(part).ok_or_else(|| format!("ValueError: invalid literal for int(): {part:?}"))?;
        if x.abs() >= 10i128.pow(30) {
            return Err("too big".into());
        }
        v = v.checked_mul(60).and_then(|v| v.checked_add(x)).filter(|v| v.abs() < 10i128.pow(30)).ok_or("too big")?;
    }
    Ok(v as f64)
}

/// parse_offset: '14', '14.5' or '0:14' -> seconds (Err where Python exits or a part count past 13).
pub fn parse_offset(text: Option<&str>) -> Result<f64, String> {
    let Some(text) = text.filter(|t| !t.is_empty()) else { return Ok(0.0) };
    let parts: Vec<f64> = text.split(':').map(py::float).collect::<Option<_>>().ok_or("SystemExit")?;
    if parts.len() > 13 {
        return Err("too many parts".into()); // 60**i stops being exact in a float
    }
    let mut sum = 0.0;
    for (i, v) in parts.iter().rev().enumerate() {
        sum += v * 60f64.powi(i as i32); // 60**13 and below are exact
    }
    Ok(sum)
}

/// to_video: max(0.0, rec - start + offset), builtin max (0.0 unless strictly larger, so NaN gives 0.0).
pub fn to_video(rec: f64, start: f64, offset: f64) -> f64 {
    pmax(0.0, rec - start + offset)
}

/// One track of a tracklist: artist, title, start ("m:ss"), n.
pub struct Track {
    pub artist: Option<String>,
    pub title: Option<String>,
    pub start: String,
    pub n: Option<i64>,
}

fn name(t: &Track) -> String {
    [&t.artist, &t.title].into_iter().flatten().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" - ")
}

/// chapters: YouTube chapter lines (lead = anchor, the first track's start).
pub fn chapters(tracks: &[Track], offset: f64) -> Result<Vec<String>, String> {
    let Some(first) = tracks.first() else { return Ok(vec![]) };
    let lead = seconds(&first.start)?;
    let mut marks: Vec<(f64, String)> = vec![];
    for t in tracks {
        let n = name(t);
        let n = if n.is_empty() { "?".to_string() } else { n };
        let at = to_video(seconds(&t.start)?, lead, offset);
        if let Some(last) = marks.last_mut() {
            if at - last.0 < 10.0 {
                last.1 += &format!(" / {n}");
                continue;
            }
        }
        marks.push((at, n));
    }
    if marks[0].0 >= 10.0 {
        marks.insert(0, (0.0, "Intro".into()));
    } else {
        marks[0].0 = 0.0;
    }
    if marks.len() < 3 {
        return Ok(vec![]);
    }
    marks.iter().map(|(at, n)| Ok(format!("{} {n}", fmt_time(*at)?))).collect()
}

/// tracks_heard: (name, seconds) playing between a and b, the one heard longest first (a stable sort).
pub fn tracks_heard(tracks: &[Track], a: f64, b: f64) -> Result<Vec<(String, i64)>, String> {
    let starts = tracks.iter().map(|t| seconds(&t.start)).collect::<Result<Vec<_>, _>>()?;
    let mut out = vec![];
    for (i, t) in tracks.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(f64::INFINITY);
        let sec = pmin(b, end) - pmax(a, starts[i]);
        if sec >= 1.0 {
            let n = name(t);
            let n = if n.is_empty() { format!("track {}", t.n.unwrap_or(i as i64 + 1)) } else { n };
            out.push((n, py::round(sec)?.ok_or("too big")?));
        }
    }
    out.sort_by_key(|x| -x.1);
    Ok(out)
}

/// _runs: neighbouring segments with the same value merged, 'start-end value' for each run with a value.
pub fn runs(segs: &[(String, String, Option<String>)]) -> Vec<String> {
    let mut out: Vec<(&str, &str, &Option<String>)> = vec![];
    for (a, b, v) in segs {
        match out.last_mut() {
            Some(last) if last.2 == v => last.1 = b,
            _ => out.push((a, b, v)),
        }
    }
    out.into_iter().filter_map(|(a, b, v)| v.as_ref().filter(|v| !v.is_empty()).map(|v| format!("{a}-{b} {v}"))).collect()
}

/// numpy's pairwise sum (add.reduce on contiguous float64), as np.mean adds before dividing by the count.
pub fn np_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut r = 0.0;
        for x in a {
            r += x;
        }
        r
    } else if n <= 128 {
        let mut r = [0.0; 8];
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
        np_sum(&a[..n2]) + np_sum(&a[n2..])
    }
}

fn np_mean(a: &[f64]) -> f64 {
    np_sum(a) / a.len() as f64
}

/// np.interp(x, xp, fp) with numpy's own steps (xp increasing, at least one point).
fn interp(x: f64, xp: &[f64], fp: &[f64]) -> f64 {
    let n = xp.len();
    if x.is_nan() {
        return x;
    }
    if n == 1 {
        return fp[0];
    }
    if x > xp[n - 1] {
        return fp[n - 1];
    }
    if x < xp[0] {
        return fp[0];
    }
    let j = xp.partition_point(|&v| v <= x).saturating_sub(1); // xp[j] <= x < xp[j + 1]
    if j == n - 1 || xp[j] == x {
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

/// mood_energy: per second, the mean of the party and aggressive heads (e, already in its own dtype), interpolated.
pub fn mood_energy(e: &[f64], duration: f64) -> Result<Vec<f64>, String> {
    if !duration.is_finite() || e.is_empty() {
        return Err("duration or empty heads".into());
    }
    let n = (duration.trunc() as i64).max(0);
    let len = e.len() as f64;
    let xp: Vec<f64> = (0..e.len()).map(|k| (k as f64 + 0.5) / len * duration).collect();
    if xp.windows(2).any(|w| !(w[0] < w[1])) {
        return Err("xp not increasing".into()); // numpy's answer then depends on its search
    }
    Ok((0..n).map(|i| interp(i as f64 + 0.5, &xp, e)).collect())
}

/// Python's round(x, ndigits) on a float: the exact value rounded half to even, read back.
pub fn round_to(x: f64, nd: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.nd$}").parse().unwrap()
}

pub struct Clip {
    pub s: i64,
    pub start: String,
    pub end: String,
    pub lufs: f64,
    pub rise: f64,
    pub energy: Option<f64>,
    pub rank: usize,
}

/// highlights: the n best stretches of `length` s from short-term loudness (in time order, rank 1 = best score).
pub fn highlights(short: &[f64], duration: f64, n: i64, length: f64, hop: f64, energy: Option<&[f64]>,
                  energy_weight: f64) -> Result<Vec<Clip>, String> {
    let per = 1.0 / hop;
    if !(hop > 0.0) || !per.is_finite() || !length.is_finite() {
        return Err("hop or length".into());
    }
    let per_s = py::round(per)?.ok_or("too big")?;
    let win = length.trunc() as i64;
    if per_s <= 0 || win <= 0 {
        return Err("per_s or win".into());
    }
    let (per_s, win, before, hit) = (per_s as usize, win as usize, 20usize, 8usize);
    let loud: Vec<f64> = short.iter().map(|&x| if x.is_finite() { x } else { -70.0 }).collect();
    let sec: Vec<f64> = loud[..loud.len() / per_s * per_s].chunks(per_s).map(np_mean).collect();
    if sec.len() < win + before {
        return Ok(vec![]);
    }
    let mut cands = vec![];
    for s in before..sec.len() - win {
        if sec[s - before..s + win].iter().any(|&v| v < -45.0) {
            continue;
        }
        let level = np_mean(&sec[s..s + win]);
        let rise = np_mean(&sec[s..s + hit]) - np_mean(&sec[s - before..s]);
        let e = energy.and_then(|en| {
            let w = &en[s.min(en.len())..(s + win).min(en.len())];
            (!w.is_empty()).then(|| np_mean(w))
        });
        let bonus = match e {
            Some(e) if energy_weight != 0.0 => energy_weight * e,
            _ => 0.0,
        };
        let score = level + 0.5 * pmin(pmax(rise, 0.0), 8.0) + bonus;
        if score.is_nan() {
            return Err("NaN score".into()); // Python's sort is then order-dependent
        }
        cands.push((score, s, level, rise, e));
    }
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then(b.1.cmp(&a.1)));
    let mut picked: Vec<Clip> = vec![];
    for (_, s, level, rise, e) in cands {
        let s = s as i64;
        if picked.iter().all(|p| (s - p.s).abs() >= 2 * win as i64) {
            let end = (s + win as i64) as f64;
            picked.push(Clip { s, start: fmt_time(s as f64)?, end: fmt_time(if end < duration { end } else { duration })?,
                               lufs: round_to(level, 1), rise: round_to(rise, 1), energy: e.map(|e| round_to(e, 2)),
                               rank: picked.len() + 1 });
        }
        if picked.len() as i64 == n {
            break;
        }
    }
    picked.sort_by_key(|p| p.s);
    Ok(picked)
}

#[cfg(test)]
mod tests_12a1b {
    use super::*;

    #[test]
    fn rounding_like_python() {
        assert_eq!(round_to(0.25, 1), 0.2);
        assert_eq!(round_to(0.35, 1), 0.3); // 0.35 is 0.34999… in binary
        assert_eq!(round_to(2.675, 2), 2.67);
        assert_eq!(round_to(-0.05, 1), -0.1);
        assert_eq!(fmt_time(-5.0).unwrap(), "-1:59:55");
        assert_eq!(fmt_time(2.5).unwrap(), "0:02");
        assert_eq!(fmt_time(3725.0).unwrap(), "1:02:05");
    }
}

// ---------------------------------------------------------------------------- reading the history (stage 12b-1)
// tracklist.py's recording_start, _key_name, _tracks_tail, _tracks_index, _local_path, read_history, _overlap and
// find_history. Datetimes are naive microseconds as the bindings' `micros` counts them (toordinal() days), and
// timedelta's rules: seconds rounded half to even to microseconds, 0001-01-01 to 9999-12-31 or no datetime.
// Bugs fixed on both sides (docs/notes/bugs.md): a bad STARTDATE / STARTTIME / DURATION / DECK skips the play and a
// bad BPM reads as none (they stopped the whole read, and find_history with it); impossible dates in a recording's
// or history file's name are no date; an unreadable history file is skipped by find_history.

use std::collections::{HashMap, HashSet};
use std::path::Path;

const DAY_US: i64 = 86_400_000_000;

/// date.toordinal(); None outside 1..9999 or for a day the month hasn't.
pub fn ordinal(y: i128, m: i128, d: i128) -> Option<i64> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
    if d > dim {
        return None;
    }
    let (y, m, d) = (y as i64, m as i64, d as i64);
    let before = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][(m - 1) as usize] + i64::from(leap && m > 2);
    let py = y - 1;
    Some(py * 365 + py / 4 - py / 100 + py / 400 + before + d)
}

const MIN_US: i64 = DAY_US; // datetime.min
fn max_us() -> i64 {
    ordinal(9999, 12, 31).unwrap() * DAY_US + DAY_US - 1
}

fn in_range(us: i128) -> Option<i64> {
    (us >= MIN_US as i128 && us <= max_us() as i128).then_some(us as i64)
}

/// timedelta(seconds=x).microseconds in all; None where Python raises (NaN, inf, past what any datetime can add).
pub fn td_us(x: f64) -> Option<i128> {
    if !x.is_finite() || x.abs() > 1e15 {
        return None;
    }
    let ip = x.trunc();
    let us = (ip as i128) * 1_000_000 + ((x - ip) * 1e6).round_ties_even() as i128;
    Some(us)
}

/// dt + timedelta(seconds=x), or None where Python raises ValueError / OverflowError.
pub fn add_seconds(us: i64, x: f64) -> Option<i64> {
    in_range(us as i128 + td_us(x)?)
}

/// (y, m, d, H, M, S) of a micros value.
pub fn civil(us: i64) -> [u32; 6] {
    let days = us.div_euclid(DAY_US);
    let rest = us.rem_euclid(DAY_US) / 1_000_000;
    // inverse of ordinal(): by year then month
    let mut y = ((days as f64) / 365.2425) as i64 + 1;
    while ordinal(y as i128 + 1, 1, 1).is_some_and(|o| o <= days) {
        y += 1;
    }
    while ordinal(y as i128, 1, 1).is_some_and(|o| o > days) {
        y -= 1;
    }
    let mut m = 12;
    while ordinal(y as i128, m, 1).unwrap() > days {
        m -= 1;
    }
    let d = days - ordinal(y as i128, m, 1).unwrap() + 1;
    [y as u32, m as u32, d as u32, (rest / 3600) as u32, (rest / 60 % 60) as u32, (rest % 60) as u32]
}

/// re's `\d` (any Unicode decimal digit) run of `n` chars at `cs[i..]`, as int().
fn digits_at(cs: &[char], i: usize, n: usize) -> Option<i128> {
    let mut v = 0i128;
    for k in 0..n {
        v = v * 10 + py::decimal(*cs.get(i + k)?)? as i128;
    }
    Some(v)
}

fn lit_at(cs: &[char], i: usize, s: &str) -> bool {
    s.chars().enumerate().all(|(k, c)| cs.get(i + k) == Some(&c))
}

/// RECORDING_RE.search(name): (\d{4})-(\d{2})-(\d{2})_(\d{2})h(\d{2})m(\d{2})s, leftmost.
fn recording_groups(name: &str) -> Option<[i128; 6]> {
    let cs: Vec<char> = name.chars().collect();
    'at: for i in 0..cs.len() {
        let mut g = [0i128; 6];
        let mut p = i;
        for (k, (n, sep)) in [(4, "-"), (2, "-"), (2, "_"), (2, "h"), (2, "m"), (2, "s")].iter().enumerate() {
            let Some(v) = digits_at(&cs, p, *n) else { continue 'at };
            if !lit_at(&cs, p + n, sep) {
                continue 'at;
            }
            g[k] = v;
            p += n + 1;
        }
        return Some(g);
    }
    None
}

/// recording_start(path) on the file's name: micros, None without a Traktor recording name or a real time.
pub fn recording_start(name: &str) -> Option<i64> {
    let g = recording_groups(name)?;
    if g[3] > 23 || g[4] > 59 || g[5] > 59 {
        return None;
    }
    Some(ordinal(g[0], g[1], g[2])? * DAY_US + ((g[3] * 60 + g[4]) * 60 + g[5]) as i64 * 1_000_000)
}

/// HISTORY_RE.search(name): history_(\d{4})y(\d{1,2})m(\d{1,2})d, leftmost, \d{1,2} greedy then backtracking.
pub fn history_date(name: &str) -> Option<(i128, i128, i128)> {
    let cs: Vec<char> = name.chars().collect();
    for i in 0..cs.len() {
        if !lit_at(&cs, i, "history_") {
            continue;
        }
        let p = i + 8;
        let Some(y) = digits_at(&cs, p, 4) else { continue };
        if !lit_at(&cs, p + 4, "y") {
            continue;
        }
        let p = p + 5;
        for a in [2, 1] {
            let Some(m) = digits_at(&cs, p, a) else { continue };
            if !lit_at(&cs, p + a, "m") {
                continue;
            }
            let q = p + a + 1;
            for b in [2, 1] {
                if let Some(d) = digits_at(&cs, q, b) {
                    if lit_at(&cs, q + b, "d") {
                        return Some((y, m, d));
                    }
                }
            }
        }
    }
    None
}

/// _key_name(value): Traktor's MUSICAL_KEY VALUE -> (tonic, scale).
pub fn key_name(value: Option<&str>) -> Option<(&'static str, &'static str)> {
    let v = py::int(value?)?;
    (0..24).contains(&v).then(|| (PITCH_NAMES[(v % 12) as usize], if v >= 12 { "minor" } else { "major" }))
}

/// re.I's match of one pattern letter (Unicode simple case folding: K also matches the Kelvin sign, s the long s).
fn ci(c: char, want: char) -> bool {
    c.to_ascii_lowercase() == want
        || (want == 'k' && c == '\u{212A}')
        || (want == 's' && c == '\u{017F}')
}

/// _tracks_tail(path): below a Traktor/Tracks folder, '/'-separated, lower case.
pub fn tracks_tail(path: &str) -> Option<String> {
    let cs: Vec<char> = path.chars().collect();
    let sep = |c: char| c == '/' || c == '\\';
    let word = |i: usize, w: &str| w.chars().enumerate().all(|(k, x)| cs.get(i + k).is_some_and(|&c| ci(c, x)));
    for i in 0..cs.len() {
        if !(sep(cs[i]) && word(i + 1, "traktor") && cs.get(i + 8).is_some_and(|&c| sep(c))
             && word(i + 9, "tracks") && cs.get(i + 15).is_some_and(|&c| sep(c))) {
            continue;
        }
        // (.+)$: up to the first newline, which must be the last char (or none)
        let rest = &cs[i + 16..];
        let body = match rest.iter().position(|&c| c == '\n') {
            None => rest,
            Some(k) if k + 1 == rest.len() => &rest[..k],
            Some(_) => continue,
        };
        if body.is_empty() {
            continue;
        }
        let s: String = body.iter().collect();
        return Some(s.replace('\\', "/").to_lowercase());
    }
    None
}

fn exists(p: &str) -> bool {
    !p.contains('\0') && Path::new(p).exists()
}

fn loc_attrs(d: &xml::Doc, loc: usize) -> traktor::Attrs {
    d.els[loc].attrs.clone()
}

use crate::{traktor, xml};

/// Errors: the file can't be read (Python's OSError), or isn't XML Python would parse (ParseError), or the reader
/// doesn't take it (Python answers).
#[derive(Debug)]
pub enum HistErr {
    Io(String),
    Parse(String),
    Unsupported(String),
}

fn parse(path: &Path) -> Result<xml::Doc, HistErr> {
    let bytes = std::fs::read(path).map_err(|e| HistErr::Io(e.to_string()))?;
    xml::parse(&bytes).map_err(|e| match e {
        xml::XmlError::Parse(m) => HistErr::Parse(m),
        xml::XmlError::Unsupported(m) => HistErr::Unsupported(m),
    })
}

/// _tracks_index() on the collection at `nml`: an unreadable or broken one is an empty index.
pub fn tracks_index(nml: &Path) -> Result<HashMap<String, String>, HistErr> {
    let mut out = HashMap::new();
    let d = match parse(nml) {
        Ok(d) => d,
        Err(HistErr::Unsupported(m)) => return Err(HistErr::Unsupported(m)),
        Err(_) => return Ok(out),
    };
    for c in d.findall(d.root, "COLLECTION") {
        for e in d.findall(c, "ENTRY") {
            for loc in d.findall(e, "LOCATION") {
                for q in traktor::location_paths(&loc_attrs(&d, loc)) {
                    if let Some(tail) = tracks_tail(&q) {
                        if !out.contains_key(&tail) && exists(&q) {
                            out.insert(tail, q);
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// One play: (found in the history's collection: artist, title, path, bpm, key; else only path = PRIMARYKEY's KEY),
/// start (micros), seconds, deck, public.
#[derive(Clone, Debug, PartialEq)]
pub struct HPlay {
    pub found: bool,
    pub artist: Option<String>,
    pub title: Option<String>,
    pub path: Option<String>,
    pub bpm: Option<f64>,
    pub key: Option<(&'static str, &'static str)>,
    pub start: i64,
    pub seconds: f64,
    pub deck: char,
    pub public: bool,
}

/// "ABCD"[int(s) % 4] for any size of int().
fn deck(s: &str) -> Option<char> {
    let v = py::int(s)?;
    let t = py::strip(s);
    let digs: Vec<u32> = t.chars().filter_map(py::decimal).collect();
    let low = digs.iter().rev().take(2).rev().fold(0i64, |a, &d| a * 10 + d as i64) % 4;
    let r = if v < 0 { (4 - low) % 4 } else { low };
    Some(['A', 'B', 'C', 'D'][r as usize])
}

/// read_history(path). Ok(None): a track's file isn't here and its path is under Traktor/Tracks: call again with
/// this computer's `index` (_tracks_index is read only when needed, as in Python).
pub fn read_history(path: &Path, index: Option<&HashMap<String, String>>) -> Result<Option<Vec<HPlay>>, HistErr> {
    let d = parse(path)?;
    let mut tracks: HashMap<String, HPlay> = HashMap::new();
    for c in d.findall(d.root, "COLLECTION") {
        for e in d.findall(c, "ENTRY") {
            let Some(loc) = d.find(e, "LOCATION") else { continue };
            let a = loc_attrs(&d, loc);
            let g = |k: &str| traktor::get(&a, k).unwrap_or("").to_string();
            let paths = traktor::location_paths(&a);
            let local = match paths.iter().find(|p| exists(p)) {
                Some(p) => p.clone(),
                None => match tracks_tail(&paths[0]) {
                    None => paths[0].clone(),
                    Some(t) => match index {
                        None => return Ok(None),
                        Some(ix) => ix.get(&t).cloned().unwrap_or_else(|| paths[0].clone()),
                    },
                },
            };
            let el = &d.els[e];
            let tempo = d.find(e, "TEMPO").and_then(|t| d.els[t].get("BPM"));
            let mk = d.find(e, "MUSICAL_KEY").and_then(|k| d.els[k].get("VALUE"));
            tracks.insert(g("VOLUME") + &g("DIR") + &g("FILE"), HPlay {
                found: true,
                artist: el.get("ARTIST").map(str::to_string),
                title: el.get("TITLE").map(str::to_string),
                path: Some(local),
                bpm: tempo.filter(|b| !b.is_empty()).and_then(py::float),
                key: key_name(mk),
                start: 0, seconds: 0.0, deck: 'A', public: true,
            });
        }
    }
    let mut plays = vec![];
    for e in d.iter(d.root, "ENTRY") {
        let (Some(pk), Some(ext)) = (d.find(e, "PRIMARYKEY"), d.find(e, "EXTENDEDDATA")) else { continue };
        let x = &d.els[ext];
        let Some(st) = x.get("STARTTIME") else { continue };
        let play = (|| {
            let dd = py::int(x.get("STARTDATE").unwrap_or("0"))?;
            let day = ordinal(dd >> 16, (dd >> 8) & 255, dd & 255)?;
            let start = in_range(day as i128 * DAY_US as i128 + py::int(st)?.checked_mul(1_000_000)?)?;
            let seconds = py::float(x.get("DURATION").unwrap_or("0"))?;
            add_seconds(start, seconds)?;
            Some((start, seconds, deck(x.get("DECK").unwrap_or("0"))?))
        })();
        let Some((start, seconds, dk)) = play else { continue };
        let key = d.els[pk].get("KEY");
        let mut p = key.and_then(|k| tracks.get(k)).cloned().unwrap_or(HPlay {
            found: false, artist: None, title: None, path: key.map(str::to_string), bpm: None, key: None,
            start: 0, seconds: 0.0, deck: 'A', public: true,
        });
        p.start = start;
        p.seconds = seconds;
        p.deck = dk;
        p.public = x.get("PLAYEDPUBLIC") != Some("0");
        plays.push(p);
    }
    plays.sort_by_key(|p| p.start);
    Ok(Some(plays))
}

/// _overlap(plays, start, duration): seconds of the recording the plays cover; Err where Python raises.
pub fn overlap(plays: &[(i64, f64)], start: i64, duration: f64) -> Result<f64, String> {
    let end = add_seconds(start, duration).ok_or("recording length")? as i128;
    let mut s = 0.0;
    for &(ps, sec) in plays {
        let pe = add_seconds(ps, sec).ok_or("play length")? as i128;
        let d = (end.min(pe) - (start as i128).max(ps as i128)) as f64 / 1e6;
        s += if 0.0 < d { d } else { 0.0 };
    }
    Ok(s)
}

#[cfg(unix)]
fn mtime(p: &str) -> Option<f64> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).ok()?;
    Some(m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9)
}
#[cfg(not(unix))]
fn mtime(p: &str) -> Option<f64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as f64 + d.subsec_nanos() as f64 * 1e-9,
        Err(e) => -(e.duration().as_secs() as f64 + e.duration().subsec_nanos() as f64 * 1e-9),
    })
}

/// find_history over `files` (traktor_glob's list, in its order) for a recording at `start` of `duration` s.
/// Err(Unsupported) or a start too near the calendar's ends: Python answers.
pub fn find_history(files: &[String], start: i64, duration: f64, days_after: i64,
                    index: &mut dyn FnMut() -> HashMap<String, String>) -> Result<Option<String>, HistErr> {
    let day0 = start.div_euclid(DAY_US);
    let mut days = HashSet::new();
    for n in -1..=days_after {
        in_range((start as i128) + (n * DAY_US) as i128).ok_or(HistErr::Unsupported("date range".into()))?;
        days.insert(day0 + n);
    }
    let mut ix: Option<HashMap<String, String>> = None;
    let mut best: Option<((f64, bool, f64), String)> = None;
    for f in files {
        let name = Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some((y, m, d)) = history_date(&name) else { continue };
        if !ordinal(y, m, d).is_some_and(|o| days.contains(&o)) {
            continue;
        }
        let plays = match read_history(Path::new(f), ix.as_ref()) {
            Ok(Some(p)) => p,
            Ok(None) => {
                ix = Some(index());
                match read_history(Path::new(f), ix.as_ref()) {
                    Ok(p) => p.unwrap_or_default(),
                    Err(HistErr::Unsupported(m)) => return Err(HistErr::Unsupported(m)),
                    Err(_) => continue,
                }
            }
            Err(HistErr::Unsupported(m)) => return Err(HistErr::Unsupported(m)),
            Err(_) => continue,
        };
        let pv: Vec<(i64, f64)> = plays.iter().map(|p| (p.start, p.seconds)).collect();
        let covered = overlap(&pv, start, duration).map_err(HistErr::Unsupported)?;
        let Some(mt) = mtime(f) else { continue };
        let rank = (covered, !f.contains(" copy"), mt);
        let better = match &best {
            None => true,
            Some((b, _)) => rank.partial_cmp(b) == Some(std::cmp::Ordering::Greater),
        };
        if covered > 0.0 && better {
            best = Some((rank, f.clone()));
        }
    }
    Ok(best.map(|b| b.1))
}

#[cfg(test)]
mod tests_12b1 {
    use super::*;

    #[test]
    fn dates_as_python() {
        assert_eq!(ordinal(1, 1, 1), Some(1));
        assert_eq!(ordinal(2026, 11, 28), Some(739948));
        assert_eq!(ordinal(2026, 2, 29), None);
        assert_eq!(civil(ordinal(2024, 2, 29).unwrap() * DAY_US + 3_723_000_000), [2024, 2, 29, 1, 2, 3]);
        assert_eq!(recording_start("Recording_2026-13-01_10h00m00s.wav"), None);
        assert_eq!(history_date("history_2026y1m5d_1.nml"), Some((2026, 1, 5)));
        assert_eq!(history_date("history_2026y11m07d"), Some((2026, 11, 7)));
        assert_eq!(td_us(0.0000005), Some(0));
        assert_eq!(td_us(0.0000015), Some(2));
        assert_eq!(td_us(f64::NAN), None);
    }

    #[test]
    fn tails_and_decks() {
        assert_eq!(tracks_tail("C:\\Users\\x\\Traktor\\Tracks\\A\\B.mp3").as_deref(), Some("a/b.mp3"));
        assert_eq!(tracks_tail("/x/traktor/TRACKS/a\n").as_deref(), Some("a"));
        assert_eq!(tracks_tail("/x/Traktor/Tracks/a\nb"), None);
        assert_eq!(deck("-1"), Some('D'));
        assert_eq!(deck("123456789012345678901234567890123456789013"), Some('B'));
        assert_eq!(deck("x"), None);
        assert_eq!(key_name(Some(" 13 ")), Some(("Db", "minor")));
        assert_eq!(key_name(Some("24")), None);
    }
}

// ---------------------------------------------------------------------------- stage 12b-4: check's reads

/// str(collection.nfc(p)): the composed spelling on macOS (elsewhere only when a file has that name), as str(Path).
pub fn nfc_key(p: &str) -> String {
    let composed = crate::text::nfc(p);
    let key = if cfg!(target_os = "macos") || Path::new(&composed).exists() { composed } else { p.to_owned() };
    crate::mixtools::path_key(&key)
}

/// tracklist._library on a database file opened read-only (no file = no rows): per path the genre, cnn_camelot and
/// the mood columns, looked up by `nfc_key`.
pub fn library_at(db: &Path, moods: &[String], paths: &[String]) -> rusqlite::Result<Vec<Option<Vec<Value>>>> {
    use rusqlite::{OpenFlags, OptionalExtension};
    if !db.exists() {
        return Ok(paths.iter().map(|_| None).collect());
    }
    let con = rusqlite::Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if paths.is_empty() {  // as library(): Python's query per path never runs
        return Ok(vec![]);
    }
    let cols: Vec<String> = moods.iter().map(|m| format!("mood_{m}")).collect();
    let mut st = con.prepare(&format!("SELECT genre, cnn_camelot, {} FROM tracks WHERE path=?", cols.join(", ")))?;
    let n = 2 + moods.len();
    paths.iter().map(|p| st.query_row([nfc_key(p)], |r| (0..n).map(|i| r.get::<_, Value>(i)).collect())
        .optional()).collect()
}

/// The stretch ratios tempo.view_db puts in analysis.STRETCH for a view at `bpm`: {path: bpm / source_bpm} over the
/// rows with a source_bpm above 0, read-only (no file or no source_bpm column = none, as the view's own empty one).
pub fn view_stretch(db: &Path, bpm: f64) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    if !db.exists() {
        return out;
    }
    let Ok(con) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return out };
    let Ok(mut st) = con.prepare("SELECT path, source_bpm FROM tracks WHERE source_bpm > 0") else { return out };
    let rows = st.query_map([], |r| Ok((r.get::<_, Value>(0)?, r.get::<_, Value>(1)?)));
    if let Ok(rows) = rows {
        for (p, b) in rows.flatten() {
            let b = match b { Value::Integer(i) => i as f64, Value::Real(x) => x, _ => continue };
            if let Value::Text(p) = p {
                out.insert(p, bpm / b);
            }
        }
    }
    out
}

/// format(x, "g") of a finite float: 6 significant digits, trailing zeros dropped, exponent form outside 1e-4..1e6.
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let e = format!("{:.5e}", x);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let strip = |s: &str| -> String {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_owned() } else { s.to_owned() }
    };
    if (-4..6).contains(&exp) {
        strip(&format!("{:.*}", (5 - exp) as usize, x))
    } else {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

/// The tempo views under `home` ("at-<bpm>" folders with a cache.db), in the folder's own listing order as
/// Path.glob gives it; a name that isn't a number is skipped (it crashed float(): docs/notes/bugs.md).
pub fn views(home: &Path) -> Vec<f64> {
    let Ok(rd) = std::fs::read_dir(home) else { return vec![] };
    rd.flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let num = name.strip_prefix("at-")?;
        if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit() || b == b'.') || num.matches('.').count() > 1
            || num == "." || !e.path().join("cache.db").exists() {
            return None;
        }
        num.parse::<f64>().ok()
    }).collect()
}

/// rekordbox.histories over rekordbox::history_rows: (name as an f-string shows it, plays) per History playlist, the
/// plays in TrackNo order with a start, each running to the next one's start (the last: 420 s), the playlists by
/// their first start (none first). Err where Python raises, or a time `rbwrite::rb_local` doesn't take.
pub fn rb_histories(rows: &[(crate::rekordbox::Val, crate::rekordbox::Val, Vec<crate::rekordbox::Row>)], windows: bool)
    -> Result<Vec<(String, Vec<HPlay>)>, String> {
    use crate::rekordbox::{self as rb, Val};
    let text = |v: &Val| -> Result<Option<String>, String> {
        match v {
            Val::Null => Ok(None),
            Val::Text(s) => Ok(Some(s.clone())),
            _ => Err("a history value that isn't text".into()),
        }
    };
    let mut out: Vec<(Option<i64>, String, Vec<HPlay>)> = vec![];
    for (name, _date, songs) in rows {
        let name = match name {
            Val::Null => "None".to_string(),
            Val::Text(s) => s.clone(),
            Val::Int(i) => i.to_string(),
            _ => return Err("a history name that isn't text".into()),
        };
        let mut keyed: Vec<(f64, &rb::Row)> = vec![];
        for s in songs {
            let f = |k: &str| s.iter().find(|(n, _)| *n == k).map(|(_, v)| v).unwrap_or(&Val::Null);
            let no = match f("track_no") {
                Val::Null => 0.0,
                Val::Int(i) => *i as f64,
                Val::Real(r) if !r.is_nan() => *r,
                _ => return Err("a TrackNo that isn't a number".into()),
            };
            keyed.push((no, s));
        }
        keyed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap()); // stable, as sorted()
        let mut plays = vec![];
        for (_, s) in keyed {
            let f = |k: &str| s.iter().find(|(n, _)| *n == k).map(|(_, v)| v).unwrap_or(&Val::Null);
            let start = match f("created") {
                v if !v.truthy() => None,
                Val::Text(t) => {
                    let (c, us) = crate::rbwrite::rb_local(t).ok_or("a created_at not read here")?;
                    let day = ordinal(c[0] as i128, c[1] as i128, c[2] as i128).ok_or("a created_at out of range")?;
                    Some(day * DAY_US + ((c[3] * 60 + c[4]) * 60 + c[5]) * 1_000_000 + us)
                }
                _ => return Err("a created_at that isn't text".into()),
            };
            let Some(start) = start else { continue };
            let bpm = match f("bpm") {
                Val::Null => None,
                Val::Int(b) => (*b != 0).then(|| *b as f64 / 100.0),
                Val::Real(b) => (*b != 0.0).then(|| b / 100.0),
                Val::Text(t) if t.is_empty() => None,
                _ => return Err("a BPM that isn't a number".into()),
            };
            let key = match f("key") {
                Val::Null => None,
                Val::Text(k) => rb::key_camelot(Some(k)),
                _ => return Err("a key name that isn't text".into()),
            }
            .map(|c| rb::camelot_pitch(&c).map(|(pc, minor)| (PITCH_NAMES[pc], if minor { "minor" } else { "major" })))
            .map(|k| k.ok_or("a Camelot key without a pitch"))
            .transpose()?;
            let path = match f("path") {
                v if !v.truthy() => None,
                Val::Text(p) => Some(rb::norm_path(p, windows)),
                _ => return Err("a path that isn't text".into()),
            };
            plays.push(HPlay { found: true, artist: text(f("artist"))?, title: text(f("title"))?, path, bpm, key,
                               start, seconds: 0.0, deck: '?', public: true });
        }
        for i in 1..plays.len() {
            plays[i - 1].seconds = 0f64.max((plays[i].start - plays[i - 1].start) as f64 / 1e6);
        }
        if let Some(last) = plays.last_mut() {
            last.seconds = 420.0; // the last play: no next one to end it; a typical track's length
        }
        out.push((plays.first().map(|p| p.start), name, plays));
    }
    out.sort_by_key(|h| h.0.unwrap_or(i64::MIN)); // datetime.min for none
    Ok(out.into_iter().map(|(_, n, p)| (n, p)).collect())
}

#[cfg(test)]
mod tests_library {
    use super::*;

    /// A collection.db with no tracks table (an empty file): nothing to look up reads nothing, as Python's query per
    /// path; a path to look up raises as sqlite3 does.
    #[test]
    fn no_tracks_table_read_only_when_asked() {
        let dir = std::env::temp_dir().join(format!("djta-mixes-lib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("collection.db");
        std::fs::write(&db, b"").unwrap();
        let moods = vec!["happy".to_string()];
        assert!(library_at(&db, &moods, &[]).unwrap().is_empty());
        let uri = format!("file:{}?mode=ro", db.display());
        assert!(library(&uri, &moods, &[]).unwrap().is_empty());
        let e = library_at(&db, &moods, &["/a.flac".to_string()]).unwrap_err();
        assert_eq!(e.to_string(), "no such table: tracks");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod tests_history {
    //! tests/test_history_find.py: Traktor names a history file when it closes, so a set's file can carry a later
    //! day. Python's monkeypatched documents_dirs is the `files` list find_history takes (traktor_glob's).
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn date(y: i64, m: i64, d: i64) -> i64 {
        y << 16 | m << 8 | d
    }

    /// A history file with plays on `day` (STARTDATE) at these seconds of the day, 300 s each.
    fn history(folder: &Path, name: &str, day: i64, seconds: &[i64]) {
        let entries: String = seconds.iter().enumerate().map(|(i, t)| format!(
            r#"<ENTRY><PRIMARYKEY KEY="t{i}"/><EXTENDEDDATA STARTDATE="{day}" STARTTIME="{t}" DURATION="300" DECK="{}"/></ENTRY>"#,
            i % 2)).collect();
        std::fs::write(folder.join(name), format!("<NML><COLLECTION></COLLECTION><PLAYLISTS><NODE>{entries}</NODE></PLAYLISTS></NML>")).unwrap();
    }

    /// The set: a recording started 2026-11-07 19:44:59.
    fn set_start() -> i64 {
        recording_start("Recording_2026-11-07_19h44m59s.wav").unwrap()
    }

    fn find(folder: &Path, duration: f64) -> Option<String> {
        let mut files: Vec<String> = std::fs::read_dir(folder).unwrap()
            .map(|e| e.unwrap().path().to_str().unwrap().to_string()).collect();
        files.sort();
        let found = find_history(&files, set_start(), duration, 7, &mut HashMap::new).unwrap();
        found.map(|f| Path::new(&f).file_name().unwrap().to_str().unwrap().to_string())
    }

    #[test]
    fn file_closed_after_midnight() {
        let h = dir("midnight");
        history(&h, "history_2026y11m07d_01h24m26s.nml", date(2026, 11, 6), &[82380, 84000]); // the night before
        history(&h, "history_2026y11m08d_00h11m26s.nml", date(2026, 11, 7), &[71100, 71400, 72000, 73000]); // 19:45 on
        assert_eq!(find(&h, 3884.0).as_deref(), Some("history_2026y11m08d_00h11m26s.nml"));
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn file_closed_days_later() {
        let h = dir("later");
        history(&h, "history_2026y11m10d_09h00m00s.nml", date(2026, 11, 7), &[71100, 72000]);
        assert_eq!(find(&h, 3600.0).as_deref(), Some("history_2026y11m10d_09h00m00s.nml"));
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn no_overlap_no_file() {
        let h = dir("none");
        history(&h, "history_2026y11m08d_00h11m26s.nml", date(2026, 11, 7), &[3600]); // 1:00, long before the set
        assert_eq!(find(&h, 3600.0), None);
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// docs/notes/bugs.md: float(DURATION) / int(DECK) / float(BPM) outside the try stopped the whole read.
    #[test]
    fn unreadable_attributes_skip_the_play() {
        let h = dir("odd");
        let d = date(2026, 11, 7);
        let bad = [r#"STARTDATE="x" STARTTIME="71100""#.to_string(), format!(r#"STARTDATE="{d}" STARTTIME="x""#),
                   format!(r#"STARTDATE="{d}" STARTTIME="71100" DURATION="x""#),
                   format!(r#"STARTDATE="{d}" STARTTIME="71100" DURATION="inf""#),
                   format!(r#"STARTDATE="{d}" STARTTIME="71100" DURATION="nan""#),
                   format!(r#"STARTDATE="{d}" STARTTIME="71100" DECK="x""#),
                   format!(r#"STARTDATE="{}" STARTTIME="999999""#, date(9999, 12, 31))];
        let mut entries: String = bad.iter().enumerate()
            .map(|(i, a)| format!(r#"<ENTRY><PRIMARYKEY KEY="b{i}"/><EXTENDEDDATA {a}/></ENTRY>"#)).collect();
        entries += &format!(r#"<ENTRY><PRIMARYKEY KEY="k"/><EXTENDEDDATA STARTDATE="{d}" STARTTIME="71400" DURATION="300" DECK="1"/></ENTRY>"#);
        let coll = r#"<ENTRY><LOCATION VOLUME="V" DIR="/:a/:" FILE="k"/><TEMPO BPM="abc"/></ENTRY>"#;
        let f = h.join("history_2026y11m08d_00h11m26s.nml");
        std::fs::write(&f, format!("<NML><COLLECTION>{coll}</COLLECTION><PLAYLISTS><NODE>{entries}</NODE></PLAYLISTS></NML>")).unwrap();
        let Ok(Some(plays)) = read_history(&f, None) else { panic!("unread") };
        let at_1950 = ordinal(2026, 11, 7).unwrap() * DAY_US + 71400 * 1_000_000;
        assert_eq!(plays.iter().map(|p| (p.start, p.deck)).collect::<Vec<_>>(), [(at_1950, 'B')]);
        assert_eq!(find(&h, 3600.0).as_deref(), Some("history_2026y11m08d_00h11m26s.nml"));
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn impossible_dates_and_broken_files_pass() {
        let h = dir("broken");
        history(&h, "history_2026y02m30d_00h00m00s.nml", date(2026, 11, 7), &[71100]); // no 30 February
        std::fs::write(h.join("history_2026y11m07d_23h00m00s.nml"), "<NML><COLLECTION>").unwrap();
        std::fs::create_dir(h.join("history_2026y11m09d_23h00m00s.nml")).unwrap();
        history(&h, "history_2026y11m10d_09h00m00s.nml", date(2026, 11, 7), &[71100]);
        assert_eq!(find(&h, 3600.0).as_deref(), Some("history_2026y11m10d_09h00m00s.nml"));
        assert_eq!(recording_start("Recording_2026-13-01_10h00m00s.wav"), None);
        assert_eq!(set_start(), ordinal(2026, 11, 7).unwrap() * DAY_US + (19 * 3600 + 44 * 60 + 59) * 1_000_000);
        std::fs::remove_dir_all(&h).unwrap();
    }
}

#[cfg(test)]
mod tests_e2 {
    //! tests/test_tracklist_speed_ties.py whole and test_tracklist_clips_rs.py's offset and highlights
    //! (docs/RUST-tests.md, 15-7e2): Python's answers written in. Chapters, describe_highlights and _runs over the
    //! saved result: crates/app's mix.rs.
    use super::*;

    /// test_clipdesc.py's tracks_heard_longest_first (describe_highlights on it: crates/app's mix.rs).
    #[test]
    fn tracks_heard_longest_first() {
        let t = |s: &str, a: Option<&str>, ti: &str| Track { artist: a.map(String::from), title: Some(ti.into()), start: s.into(), n: None };
        let tracks = [t("0:00", Some("A"), "a"), t("1:05", Some("B"), "b"), t("1:30", None, "c")];
        let heard = |a, b| tracks_heard(&tracks, a, b).unwrap().into_iter().map(|(n, s)| (n, s)).collect::<Vec<_>>();
        assert_eq!(heard(60.0, 100.0), [("B - b".to_string(), 25), ("c".into(), 10), ("A - a".into(), 5)]);
        assert_eq!(heard(70.0, 80.0), [("B - b".to_string(), 10)]);
    }

    #[test]
    fn speed_odd_bpm() {
        for (played, own) in [(145.0, f64::INFINITY), (145.0, -126.0), (f64::NAN, 126.0), (f64::INFINITY, 126.0)] {
            assert_eq!(speed(Some(played), Some(own)), None, "{played} {own}");
        }
    }

    #[test]
    fn speed_folds() {
        assert_eq!(speed(Some(290.0), Some(145.0)), Some(1.0));
        assert_eq!(off_key(Some(("A", "minor")), Some(2f64.powf(2.0 / 12.0))).unwrap(), Some("10A".into()));
        assert_eq!(off_key(Some(("A", "minor")), speed(Some(145.0), Some(126.0))).unwrap(), None);
    }

    #[test]
    fn mixing_ties_in_index_order() {
        let names: Vec<String> = (0..40).map(|i| format!("S{i:02}")).collect(); // split_style's first part
        let mut diff = vec![0f32; 40];
        for i in [5, 17, 30, 33] {
            diff[i] = 0.25;
        }
        for i in [2, 9] {
            diff[i] = -0.5;
        }
        let (up, down) = mixing_effect(&diff, &names, 3, 0.05);
        assert_eq!(up, ["S33 +0.25", "S30 +0.25", "S17 +0.25"]);
        assert_eq!(down, ["S02 -0.50", "S09 -0.50"]);
    }

    #[test]
    fn offset() {
        assert_eq!(parse_offset(Some("1:02:03.5")).unwrap(), 3723.5);
        assert!(parse_offset(Some("0:1x")).unwrap_err().starts_with("SystemExit"));
    }

    #[test]
    fn highlights_pick_the_rise() {
        // 300 s at 0.1 s hops: quiet, then a drop at 150 s (float32 values, as the binding widens them)
        let mut short = vec![-20f32 as f64; 3000];
        short[1500..2000].fill(-8.0);
        short[..50].fill(f64::NAN);
        // the party and aggressive heads both np.linspace(0, 1, 100): their mean is the same line
        let mut e: Vec<f64> = (0..100).map(|k| k as f64 * (1.0 / 99.0)).collect(); // linspace's arange * step
        e[99] = 1.0;
        let e = mood_energy(&e, 300.0).unwrap();
        assert_eq!(e.len(), 300);
        let h = highlights(&short, 300.0, 1, 40.0, 0.1, Some(&e), 1.0).unwrap();
        // the rising energy moves it on
        assert_eq!(h.iter().map(|c| (c.start.as_str(), c.rank, c.lufs)).collect::<Vec<_>>(), [("2:36", 1, -8.0)]);
    }

    /// tests/test_ro_uri.py: a library under a folder with '#' or '?' in its name. Python's "file:<path>?mode=ro" cut
    /// the name there and found no tracks (docs/notes/bugs.md); the binary opens it by its path.
    #[test]
    fn library_under_odd_path() {
        let odd = if cfg!(windows) { "a#b c%20d" } else { "a#b?c%20d" }; // Windows refuses '?' in a name
        let dir = std::env::temp_dir().join(format!("djta-ro-uri-{}", std::process::id())).join(odd);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("collection.db");
        let moods: Vec<String> = ["aggressive", "happy", "party", "relaxed", "sad"].iter().map(|m| m.to_string()).collect();
        let x = if cfg!(windows) { "\\m\\x.mp3" } else { "/m/x.mp3" }; // str(Path("/m/x.mp3"))
        let con = rusqlite::Connection::open(&db).unwrap();
        let cols: Vec<String> = moods.iter().map(|m| format!("mood_{m} REAL")).collect();
        con.execute_batch(&format!("CREATE TABLE tracks (path TEXT, traktor_camelot TEXT, cnn_camelot TEXT, artist TEXT, \
                                    title TEXT, genre TEXT, {})", cols.join(", "))).unwrap();
        con.execute("INSERT INTO tracks (path, traktor_camelot, cnn_camelot, artist, title, genre) \
                     VALUES (?, '8A', '9A', 'Ar', 'Ti', 'Techno')", [x]).unwrap();
        drop(con);
        // the paths as Windows writes them there (library_keys refuses one WindowsPath would rewrite)
        let none = if cfg!(windows) { "\\m\\none.mp3" } else { "/m/none.mp3" };
        let keys = crate::mixtools::library_keys(db.to_str(), &[x.into(), none.into()]).unwrap();
        use store::pyjson::Json;
        let row = ["8A", "9A", "Ar", "Ti"].iter().map(|v| Json::Str(v.to_string())).collect();
        assert_eq!(keys, Json::Object(vec![(x.into(), Json::List(row))]));
        let rows = library_at(&db, &moods, &[x.into()]).unwrap();
        assert_eq!(rows[0].as_ref().unwrap()[0], Value::Text("Techno".into()));
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    /// tests/test_tracklist_check.py: a tempo-view folder whose name isn't a number is skipped (float() crashed on
    /// it), and an old view (no source_bpm column) is read without a write and gives no stretch (Python's _in_view
    /// swapped analysis' globals and wrote the view's collection.db; the binary passes the view's paths along).
    #[test]
    fn odd_view_folder_and_in_view() {
        let home = std::env::temp_dir().join(format!("djta-views-{}", std::process::id()));
        for (name, cache) in [("at-1.2.3", true), ("at-150", true), ("at-126", false)] {
            let d = home.join(name);
            std::fs::create_dir_all(&d).unwrap();
            if cache {
                std::fs::write(d.join("cache.db"), b"").unwrap();
            }
        }
        assert_eq!(views(&home), [150.0]);
        let db = home.join("at-150").join("collection.db");
        let con = rusqlite::Connection::open(&db).unwrap();
        con.execute_batch("CREATE TABLE tracks (path TEXT, genre TEXT)").unwrap();
        drop(con);
        let before = std::fs::read(&db).unwrap();
        assert!(view_stretch(&db, 150.0).is_empty());
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert!(!home.join("at-150").join("collection.db-journal").exists());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
