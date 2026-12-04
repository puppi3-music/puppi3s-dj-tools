//! standalone.find (docs/RUST.md stage 12a-2b-2): the standalone pieces of a recorded mix, on standalone.rs's Mix.
//! Reading the originals (load, load_stems), Demucs (split), the DJ app's grids (grid) and progress (say) are
//! hooks back into Python; everything else runs here. The threads are Python's: a reader pool of `readers` threads
//! decoding each eligible track's original then its stems in tracklist order, one lock per track number so a track
//! is lined up once, one lock around Demucs, and a pool of `workers` threads running the changes in order, then the
//! solo reworks. A hook error is either caught where Python's `except Exception` catches it (Hooks::caught gives its
//! text) or re-raised from find, as Python's would be (the first one in change order).

use crate::mixes::round_to;
use crate::mixtools::{clock, credit, date, longest, near_bars, or_q, piece, plain, st_seconds};
use crate::standalone::{arange, bands, median, nnls_cols, pw32, stretch, Frames, Mix, BLOCKS, FPS, PROBE, SR};
use crate::standalone::AGREE_SHARE;
use store::pyjson::{dumps, float_repr, Json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

pub const NEAR_DB: f64 = 12.0;
pub const MIN_SECONDS: f64 = 150.0;
pub const MIN_BARS: i64 = 64;
pub const GAP: i64 = 1;
pub const STEADY_DB: f64 = -16.0;
pub const STEADY: f64 = 1.0;
pub const PHRASE: i64 = 16;
pub const CONTEXT: usize = 16;
pub const SOLO: f64 = 20.0;
pub const NAMES: [&str; 5] = ["Live Mashup", "Live Rework", "Live Edit", "Bootleg", "Remix"];
pub const REWORK_SHARE: f64 = 0.5;
pub const REWORK_EQ: f64 = 15.0;
pub const EQ_BANDS: usize = 8;
pub const REWORK_STEM: f64 = 20.0;
pub const REWORK_STEM2: f64 = 6.5;
pub const STEM_HEARD: f64 = 0.25;
pub const REWORK_OFF: f64 = 1.0;
pub const LEVEL_HEARD: f64 = 0.05;

/// find's ways back into Python. Audio comes back as mono 44.1 kHz float32.
pub trait Hooks: Sync {
    type Error: Send;
    fn load(&self, path: &str) -> Result<Vec<f32>, Self::Error>;
    fn load_stems(&self, path: &str) -> Result<Option<Vec<Vec<f32>>>, Self::Error>;
    fn split(&self, path: &str, t0: f64, t1: f64) -> Result<Vec<Vec<f32>>, Self::Error>;
    /// (bpm, first downbeat ms) of the original's grid, or None.
    fn grid(&self, path: &str) -> Result<Option<(f64, f64)>, Self::Error>;
    fn say(&self, msg: &str) -> Result<(), Self::Error>;
    /// Some(str(err)) when Python's `except Exception` catches err; None for a stop (KeyboardInterrupt, SystemExit).
    fn caught(&self, e: &Self::Error) -> Option<String>;
    fn dup(&self, e: &Self::Error) -> Self::Error;
}

pub enum FindErr<E> {
    Hook(E),
    Rust(String),
    Cancelled,
}

impl<E> From<String> for FindErr<E> {
    fn from(s: String) -> Self {
        FindErr::Rust(s)
    }
}

impl<E> From<&str> for FindErr<E> {
    fn from(s: &str) -> Self {
        FindErr::Rust(s.into())
    }
}

type Res<T, E> = Result<T, FindErr<E>>;
type R<T> = Result<T, String>;

pub struct FindOpts {
    pub separate_missing: bool,
    pub multi: bool,
    pub solo: bool,
    pub near_db: f64,
    /// near_db as the caller gave it, echoed in the out dict
    pub near_db_json: Json,
    /// MIN_BARS and MIN_SECONDS as standalone.py has them (tests set their own)
    pub min_bars: i64,
    pub min_seconds: f64,
    pub readers: usize,
    pub workers: usize,
}

// ---------------------------------------------------------------------------------------------------------------
// Json helpers (the tracklist's dicts)
// ---------------------------------------------------------------------------------------------------------------

fn get<'a>(t: &'a Json, k: &str) -> Option<&'a Json> {
    match t {
        Json::Object(v) => v.iter().find(|(a, _)| a == k).map(|(_, v)| v),
        _ => None,
    }
}

fn need<'a>(t: &'a Json, k: &str) -> R<&'a Json> {
    get(t, k).ok_or_else(|| format!("KeyError: {k:?}"))
}

fn truthy(t: &Json, k: &str) -> bool {
    get(t, k).is_some_and(|v| v.truthy())
}

fn num(j: &Json) -> R<f64> {
    match j {
        Json::Int(i) => Ok(*i as f64),
        Json::Float(f) => Ok(*f),
        Json::Bool(b) => Ok(f64::from(u8::from(*b))),
        _ => Err("TypeError: not a number".into()),
    }
}

fn text(j: &Json) -> R<&str> {
    match j {
        Json::Str(s) => Ok(s),
        _ => Err("TypeError: not a string".into()),
    }
}

/// t.get(k) or default, as a number
fn or_num(t: &Json, k: &str, default: f64) -> R<f64> {
    match get(t, k) {
        Some(v) if v.truthy() => num(v),
        _ => Ok(default),
    }
}

fn title(t: &Json) -> R<Option<&str>> {
    match get(t, "title") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(s)) => Ok(Some(s)),
        Some(v) if !v.truthy() => Ok(None),
        _ => Err("TypeError: a title that isn't text".into()),
    }
}

fn ptitle(t: &Json) -> R<String> {
    Ok(plain(title(t)?))
}

/// Python's str() of a value in a message
fn py_str(j: &Json) -> String {
    match j {
        Json::Str(s) => s.clone(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => float_repr(*f),
        Json::Bool(b) => (if *b { "True" } else { "False" }).into(),
        Json::Null => "None".into(),
        _ => dumps(j),
    }
}

/// a track number as a dict key (1 == 1.0 == True in Python)
fn key(n: &Json) -> String {
    match n {
        Json::Int(i) => i.to_string(),
        Json::Bool(b) => i64::from(*b).to_string(),
        Json::Float(f) if f.fract() == 0.0 && f.abs() < 9e15 => (*f as i64).to_string(),
        _ => dumps(n),
    }
}

fn same(a: &Json, b: &Json) -> bool {
    match (num(a), num(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn order(a: &Json, b: &Json) -> R<std::cmp::Ordering> {
    match (num(a), num(b), a, b) {
        (Ok(x), Ok(y), _, _) => x.partial_cmp(&y).ok_or_else(|| "NaN track number".into()),
        (_, _, Json::Str(x), Json::Str(y)) => Ok(x.cmp(y)),
        _ => Err("TypeError: track numbers that don't compare".into()),
    }
}

fn path_ok(t: &Json) -> R<bool> {
    Ok(match get(t, "path") {
        Some(p) if p.truthy() => std::path::Path::new(text(p)?).exists(),
        _ => false,
    })
}

fn win(t: &Json) -> R<(f64, f64)> {
    let s = text(need(t, "judged_on")?)?;
    let parts = s.split('-').map(st_seconds).collect::<R<Vec<f64>>>()?;
    match parts[..] {
        [a, b] => Ok((a, b)),
        _ => Err(format!("ValueError: judged_on {s:?} isn't two times")),
    }
}

fn bar(t: &Json) -> R<f64> {
    Ok(240.0 / or_num(t, "played_bpm", 140.0)?)
}

fn set(c: &mut Vec<(String, Json)>, k: &str, v: Json) {
    match c.iter_mut().find(|(a, _)| a == k) {
        Some(slot) => slot.1 = v,
        None => c.push((k.into(), v)),
    }
}

fn obj(items: Vec<(&str, Json)>) -> Vec<(String, Json)> {
    items.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn opt(v: Option<f64>) -> Json {
    v.map_or(Json::Null, Json::Float)
}

fn clock_f(t: f64) -> R<String> {
    clock(&Json::Float(t))
}

/// format(x, "g")
pub fn fmt_g(x: f64) -> String {
    if !x.is_finite() {
        return (if x.is_nan() { "nan" } else if x > 0.0 { "inf" } else { "-inf" }).into();
    }
    if x == 0.0 {
        return (if x.is_sign_negative() { "-0" } else { "0" }).into();
    }
    let e = format!("{x:.5e}");
    let (m, ex) = e.split_once('e').expect("exponent");
    let ex: i32 = ex.parse().expect("exponent");
    let strip = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if (-4..6).contains(&ex) {
        strip(format!("{:.*}", (5 - ex) as usize, x))
    } else {
        format!("{}e{}{:02}", strip(m.to_string()), if ex < 0 { '-' } else { '+' }, ex.abs())
    }
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn db(g: f64, r: f64) -> f64 {
    10.0 * (g.max(1e-9) / r).log10()
}

// ---------------------------------------------------------------------------------------------------------------
// threads
// ---------------------------------------------------------------------------------------------------------------

/// a future's result: filled once, waited on by any number of threads
struct Slot<T> {
    v: Mutex<Option<T>>,
    cv: Condvar,
}

impl<T> Slot<T> {
    fn new() -> Self {
        Slot { v: Mutex::new(None), cv: Condvar::new() }
    }
    fn put(&self, x: T) {
        *self.v.lock().unwrap() = Some(x);
        self.cv.notify_all();
    }
    fn wait<U>(&self, f: impl FnOnce(&T) -> U) -> U {
        let mut g = self.v.lock().unwrap();
        while g.is_none() {
            g = self.cv.wait(g).unwrap();
        }
        f(g.as_ref().unwrap())
    }
}

/// a ThreadPoolExecutor of n threads running f(0..jobs) in order; once a job fails, the jobs not yet started are
/// dropped (Python drops them once the error re-raises: every job before the failed one has started by then).
fn pool<T: Send, E: Send>(n: usize, jobs: usize, f: impl Fn(usize) -> Res<T, E> + Sync) -> Vec<Res<T, E>> {
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let out: Vec<Mutex<Option<Res<T, E>>>> = (0..jobs).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..n.max(1).min(jobs) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, SeqCst);
                if i >= jobs {
                    break;
                }
                let r = if stop.load(SeqCst) { Err(FindErr::Cancelled) } else { f(i) };
                if r.is_err() {
                    stop.store(true, SeqCst);
                }
                *out[i].lock().unwrap() = Some(r);
            });
        }
    });
    out.into_iter().map(|m| m.into_inner().unwrap().expect("every job ran")).collect()
}

/// the results in order, or the first error (as Python's `[f.result() for f in futures]`)
fn in_order<T, E>(rs: Vec<Res<T, E>>) -> Res<Vec<T>, E> {
    rs.into_iter().collect()
}

// ---------------------------------------------------------------------------------------------------------------
// find
// ---------------------------------------------------------------------------------------------------------------

/// A lined-up track (Python's `p` dict).
struct Placed {
    ok: bool,
    why: String,
    speed: f64,
    offset: f64,
    agree: f64,
    s: Frames,
    solo: f64,
    how: &'static str,
    stems: Option<Vec<Frames>>,
    refs: Vec<f64>,
    usual: Vec<f64>,
}

impl Placed {
    fn failed(why: &str) -> Placed {
        Placed { ok: false, why: why.into(), speed: 1.0, offset: 0.0, agree: 0.0, s: Frames { rows: 0, cols: 0, data: vec![] },
                 solo: 0.0, how: "whole", stems: None, refs: vec![], usual: vec![] }
    }
    fn parts(&self) -> Vec<&Frames> {
        match &self.stems {
            Some(v) => v.iter().collect(),
            None => vec![&self.s],
        }
    }
}

type Orig<E> = Slot<Res<Arc<Frames>, E>>;
type Stems<E> = Slot<Res<Option<Arc<Vec<Frames>>>, E>>;

struct Ctx<'a, H: Hooks> {
    h: &'a H,
    o: &'a FindOpts,
    report: &'a Json,
    tracks: &'a [Json],
    mix: Mix,
    orig: Vec<Option<Orig<H::Error>>>,
    stems: Vec<Option<Stems<H::Error>>>,
    locks: HashMap<String, Mutex<Option<Arc<Placed>>>>,
    split_lock: Mutex<()>,
}

fn how_words(how: &str) -> &'static str {
    match how {
        "stems" => "its stem file",
        "separated" => "stems separated here",
        _ => "the whole track (no stem file)",
    }
}

impl<H: Hooks> Ctx<'_, H> {
    fn say(&self, msg: &str) -> Res<(), H::Error> {
        self.h.say(msg).map_err(FindErr::Hook)
    }

    fn dup(&self, e: &FindErr<H::Error>) -> FindErr<H::Error> {
        match e {
            FindErr::Hook(x) => FindErr::Hook(self.h.dup(x)),
            FindErr::Rust(s) => FindErr::Rust(s.clone()),
            FindErr::Cancelled => FindErr::Cancelled,
        }
    }

    /// `except Exception as err`: Ok(str(err)), or the error when it isn't caught there
    fn catch(&self, e: FindErr<H::Error>) -> Res<String, H::Error> {
        match e {
            FindErr::Hook(x) => match self.h.caught(&x) {
                Some(s) => Ok(s),
                None => Err(FindErr::Hook(x)),
            },
            FindErr::Rust(s) => Ok(s),
            FindErr::Cancelled => Err(FindErr::Cancelled),
        }
    }

    fn n(&self, i: usize) -> R<&Json> {
        need(&self.tracks[i], "n")
    }

    /// the reader pool's job k: track k / 2's original (even k) or its stems (odd k)
    fn read(&self, i: usize, stems: bool) {
        let t = &self.tracks[i];
        let path = match get(t, "path").map(text) {
            Some(Ok(p)) => p,
            _ => unreachable!("only eligible tracks are read"),
        };
        if stems {
            let r = self.h.load_stems(path).map_err(FindErr::Hook)
                .map(|s| s.map(|v| Arc::new(v.iter().map(|x| self.mix.kept(&bands(x))).collect())));
            self.stems[i].as_ref().unwrap().put(r);
        } else {
            let r = self.h.load(path).map_err(FindErr::Hook).map(|x| Arc::new(self.mix.kept(&bands(&x))));
            self.orig[i].as_ref().unwrap().put(r);
        }
    }

    /// Mix seconds where track i is measured: its own window and the changes into and out of it.
    fn span(&self, i: usize) -> R<(f64, f64)> {
        let (mut lo, mut hi) = win(&self.tracks[i])?;
        if i > 0 && truthy(&self.tracks[i - 1], "judged_on") {
            lo = lo.min(win(&self.tracks[i - 1])?.0 + SOLO);
        }
        if i + 1 < self.tracks.len() && truthy(&self.tracks[i + 1], "judged_on") {
            hi = hi.max(win(&self.tracks[i + 1])?.1);
        }
        Ok((lo, hi))
    }

    /// NNLS gains of every part of the given tracks over x0..x1, and each part's own level there.
    fn fit(&self, x0: f64, x1: f64, ps: &[&Placed]) -> R<(Vec<f64>, Vec<f64>)> {
        let m = self.mix.mix_frames(x0, x1);
        let n = m.rows;
        if n == 0 {
            return Err("ValueError: an empty bar".into());
        }
        let k = (n / BLOCKS).max(1);
        let (mut cols, mut live) = (vec![], vec![]);
        for p in ps {
            for s in p.parts() {
                let mut x = self.mix.frames(s, p.offset, x0, x1);
                if x.rows > n {
                    x = Frames { rows: n, cols: x.cols, data: x.data[..n * x.cols].to_vec() };
                }
                cols.push(self.mix.blocks(&x, n, k));
                // float((X * W).sum(1).mean()): float32, pairwise along each row, then down the rows
                let rows: Vec<f32> = (0..n).map(|r| {
                    let w: Vec<f32> = x.row(r).iter().zip(&self.mix.w).map(|(a, b)| a * b).collect();
                    pw32(&w)
                }).collect();
                live.push(f64::from(pw32(&rows) / n as f32));
            }
        }
        let b = self.mix.blocks(&m, n, k);
        Ok((nnls_cols(&cols, &b)?.0, live))
    }

    /// A track's level in one bar, in dB against its own (see standalone.py's level).
    fn level(p: &Placed, g: &[f64], lv: &[f64]) -> Option<f64> {
        let top = lv.iter().copied().fold(f64::NEG_INFINITY, |a, b| if b > a { b } else { a });
        if top <= 0.0 {
            return None;
        }
        let on: Vec<(f64, f64, f64)> = g.iter().zip(&p.refs).zip(lv)
            .filter(|((_, r), l)| **r > 0.0 && (lv.len() == 1 || **l >= LEVEL_HEARD * top))
            .map(|((g, r), l)| (*g, *r, *l)).collect();
        if on.is_empty() {
            return None;
        }
        let num = on.iter().fold(0.0, |a, (g, _, l)| a + g * l);
        let den = on.iter().fold(0.0, |a, (_, r, l)| a + r * l);
        Some(round_to(db(num, den), 1))
    }

    /// Each part's own level (its median gain over the judged-on window, fit with only this track, on the bars
    /// where that part has sound) and how loud its original usually is.
    fn reference(&self, p: &Placed, t: &Json) -> R<(Vec<f64>, Vec<f64>)> {
        let (w0, w1) = win(t)?;
        let l = bar(t)?;
        let (mut gs, mut lvs) = (vec![], vec![]);
        for x in arange(w0, w1 - l, l) {
            let (g, lv) = self.fit(x, x + l, &[p])?;
            gs.push(g);
            lvs.push(lv);
        }
        let parts = p.parts().len();
        let (mut refs, mut usual) = (vec![], vec![]);
        for j in 0..parts {
            let heard: Vec<f64> = lvs.iter().map(|r| r[j]).filter(|v| *v > 0.0).collect();
            let on: Vec<f64> = if heard.is_empty() { vec![] } else {
                let cut = 0.05 * median(&heard);
                lvs.iter().zip(&gs).filter(|(r, _)| r[j] > cut).map(|(_, g)| g[j]).collect()
            };
            refs.push(if on.is_empty() { 0.0 } else { median(&on) });
            usual.push(if heard.is_empty() { 0.0 } else { median(&heard) });
        }
        Ok((refs, usual))
    }

    /// Track i lined up, once: two changes share each track, the second waits for the first.
    fn place(&self, i: usize) -> Res<Arc<Placed>, H::Error> {
        let mut g = self.locks[&key(self.n(i)?)].lock().unwrap();
        if let Some(p) = &*g {
            return Ok(p.clone());
        }
        let p = Arc::new(self.place_new(i)?);
        *g = Some(p.clone());
        Ok(p)
    }

    fn placed(&self, i: usize) -> R<Option<Arc<Placed>>> {
        Ok(self.locks[&key(self.n(i)?)].lock().unwrap().clone())
    }

    fn place_new(&self, i: usize) -> Res<Placed, H::Error> {
        let t = &self.tracks[i];
        let mut p = Placed::failed("");
        let t0 = Instant::now();
        let name = format!("track {}/{} {}", i + 1, self.tracks.len(), ptitle(t)?);
        self.say(&format!("standalone pieces: {name}: reading and lining up the original"))?;
        if !path_ok(t)? {
            p.why = "file not found".into();
        } else if !truthy(t, "bpm") || !truthy(t, "judged_on") {
            p.why = "no BPM or judged-on window".into();
        } else {
            let o = match self.orig[i].as_ref().unwrap().wait(|r| r.as_ref().map(Arc::clone).map_err(|e| self.dup(e))) {
                Ok(o) => Some(o),
                Err(e) => {
                    p.why = format!("couldn't read the file ({})", self.catch(e)?);
                    None
                }
            };
            if let Some(o) = o {
                let window = win(t)?;
                let bpm = num(need(t, "bpm")?)?;
                let lu = self.mix.line_up(&o, bpm, or_num(t, "played_bpm", bpm)?, window)?;
                p = Placed { ok: lu.ok, why: String::new(), speed: lu.speed, offset: lu.offset, agree: lu.agree, s: lu.s,
                             solo: 0.0, how: "whole", stems: None, refs: vec![], usual: vec![] };
                if !p.ok {
                    p.why = if lu.agree < AGREE_SHARE {
                        format!("the file doesn't match what was played (only {} of lineup points agree)", pct(lu.agree))
                    } else {
                        format!("couldn't confirm the speed (the agreeing lineup points cover {:.0} s, {:.0} s needed)",
                                lu.span, lu.need_span)
                    };
                } else {
                    p.solo = self.mix.gains(window.0, window.0 + SOLO, &[(&p.s, p.offset)])?[0];
                    if p.solo <= 0.0 {
                        p.ok = false;
                        p.why = "no solo level".into();
                    }
                }
            }
            if p.ok {
                p.how = "whole";
                let got = (|| -> Res<Option<(Arc<Vec<Frames>>, &'static str)>, H::Error> {
                    let mut st = self.stems[i].as_ref().unwrap().wait(|r| r.as_ref().cloned().map_err(|e| self.dup(e)))?;
                    let mut how = "stems";
                    if st.is_none() && self.o.separate_missing {
                        let (lo, hi) = self.span(i)?;
                        let (o0, o1) = (((lo + p.offset) * p.speed).max(0.0), (hi + p.offset) * p.speed);
                        self.say(&format!("standalone pieces: {name}: no stem file, separating {} of it (slow)",
                                          clock_f(o1 - o0)?))?;
                        let cut = {
                            let _one = self.split_lock.lock().unwrap();
                            self.h.split(text(need(t, "path")?)?, o0, o1).map_err(FindErr::Hook)?
                        };
                        let pad = (o0 * SR) as usize;
                        st = Some(Arc::new(cut.iter().map(|x| {
                            let mut v = vec![0f32; pad];
                            v.extend_from_slice(x);
                            self.mix.kept(&bands(&v))
                        }).collect()));
                        how = "separated";
                    }
                    Ok(st.map(|s| (s, how)))
                })();
                let stems = match got {
                    Ok(s) => s,
                    Err(e) => {
                        let s = self.catch(e)?;
                        self.say(&format!("standalone pieces: {name}: no stems ({s})"))?;
                        None
                    }
                };
                if let Some((st, how)) = stems.filter(|(s, _)| !s.is_empty()) {
                    self.say(&format!("standalone pieces: {name}: measuring the own level of each of its {} stems", st.len()))?;
                    p.stems = Some(st.iter().map(|x| stretch(x, p.speed)).collect());
                    p.how = how;
                    let (refs, usual) = self.reference(&p, t)?;
                    p.refs = refs;
                    p.usual = usual;
                    if !p.refs.iter().any(|r| *r > 0.0) {
                        p.how = "whole";
                        p.stems = None;
                    }
                }
                if p.how == "whole" {
                    p.refs = vec![p.solo];
                }
            }
        }
        let took = format!("{:.0} s", t0.elapsed().as_secs_f64());
        if p.ok {
            self.say(&format!("standalone pieces: {name}: lined up at {:.3}x, {} of points agree, measured with {} ({took})",
                              p.speed, pct(p.agree), how_words(p.how)))?;
        } else {
            self.say(&format!("standalone pieces: {name}: skipped, {} ({took})", p.why))?;
        }
        Ok(p)
    }

    /// (mix seconds rounded, dB of each of ps) of the bar at x; a track missing from ps reads None
    fn levels_of(&self, x: f64, l: f64, ps: &[&Placed]) -> R<Vec<Option<f64>>> {
        let (g, lv) = self.fit(x, x + l, ps)?;
        let mut row = vec![];
        let mut k = 0;
        for p in ps {
            let m = p.parts().len();
            row.push(Self::level(p, &g[k..k + m], &lv[k..k + m]));
            k += m;
        }
        Ok(row)
    }

    fn change(&self, i: usize) -> Res<Json, H::Error> {
        let t_start = Instant::now();
        let (a, b) = (&self.tracks[i], &self.tracks[i + 1]);
        let tn = self.tracks.len();
        let mut c = obj(vec![("from", self.n(i)?.clone()), ("to", self.n(i + 1)?.clone()), ("at", need(b, "start")?.clone())]);
        let (pa, pb) = (self.place(i)?, self.place(i + 1)?);
        let extra_idx: Vec<usize> = if self.o.multi {
            [i as i64 - 1, i as i64 + 2].into_iter().filter(|j| *j >= 0 && (*j as usize) < tn).map(|j| j as usize).collect()
        } else {
            vec![]
        };
        if !(pa.ok && pb.ok) {
            let mut bad = vec![];
            for (t, p) in [(a, &pa), (b, &pb)] {
                if !p.ok {
                    bad.push(format!("{}: {}", ptitle(t)?, p.why));
                }
            }
            set(&mut c, "status", Json::Str(format!("couldn't measure: {}", bad.join("; "))));
            return Ok(Json::Object(c));
        }
        let mut extra = vec![];
        for j in extra_idx {
            let p = self.place(j)?;
            if p.ok {
                extra.push((j, p));
            }
        }
        set(&mut c, "others", Json::List(extra.iter().map(|(j, _)| self.n(*j).cloned()).collect::<R<_>>()?));
        let (mut lo, hi) = (win(a)?.0 + SOLO, win(b)?.0 + SOLO);
        let a_end = pa.s.rows as f64 / FPS - pa.offset;
        let mix_end = self.mix.m.rows as f64 / FPS;
        let limit = (pb.s.rows as f64 / FPS - pb.offset).min(mix_end);
        let mut l = 240.0 / match get(b, "played_bpm").filter(|v| v.truthy()) {
            Some(v) => num(v)?,
            None => or_num(a, "played_bpm", 140.0)?,
        };
        let gb = self.h.grid(text(need(b, "path")?)?).map_err(FindErr::Hook)?;
        let mut phase = 0.0;
        if let Some((bpm, ms)) = gb {
            l = 240.0 / (bpm * pb.speed);
            phase = ms / 1000.0 / pb.speed - pb.offset;
            lo = phase + ((lo - phase) / l).ceil() * l;
        }
        self.say(&format!("standalone pieces: change {}/{} at {}: measuring {} bars{}", i + 1, tn - 1, py_str(need(b, "start")?),
                          (((hi - lo) / l).trunc() as i64).max(0),
                          if gb.is_some() { String::new() } else { format!(" (no beat grid for {})", ptitle(b)?) }))?;
        let near_db = self.o.near_db;
        let row_at = |x: f64| -> R<(f64, Vec<Option<f64>>)> {
            let over = x + l > a_end; // A's original has run out: it counts as silent
            let mut ps: Vec<&Placed> = if over { vec![] } else { vec![&pa] };
            ps.push(&pb);
            ps.extend(extra.iter().map(|(_, p)| &**p));
            let mut row = self.levels_of(x, l, &ps)?;
            if over {
                row.insert(0, None);
            }
            Ok((round_to(x, 2), row))
        };
        let (mut levels, mut near, mut after) = (vec![], vec![], 0usize);
        let mut x = lo;
        while x + l <= limit {
            if x + l > hi {
                let alive = near[near.len().saturating_sub(GAP as usize + 1)..].iter().any(|v| *v) && after == 0;
                after = if alive { 0 } else { after + 1 };
                if after > CONTEXT {
                    break;
                }
            }
            let r = row_at(x)?;
            near.push(r.1.iter().filter(|d| d.is_some_and(|d| d.abs() <= near_db)).count() >= 2);
            levels.push(r);
            x += l;
        }
        let mut bars = vec![];
        for q in (1..=CONTEXT).rev() {
            let xq = lo - q as f64 * l;
            if xq >= 0.0 {
                bars.push(row_at(xq)?);
            }
        }
        bars.extend(levels.iter().cloned());
        let row_json = |(x, r): &(f64, Vec<Option<f64>>)| Json::List(std::iter::once(Json::Float(*x)).chain(r.iter().map(|v| opt(*v))).collect());
        set(&mut c, "bars", Json::List(bars.iter().map(row_json).collect()));
        set(&mut c, "bar", Json::Float(round_to(l, 4)));
        set(&mut c, "measured_with", Json::Object(obj(vec![("from", Json::Str(pa.how.into())), ("to", Json::Str(pb.how.into()))])));
        let rows: Vec<Vec<Option<f64>>> = levels.iter().map(|(x, r)| std::iter::once(Some(*x)).chain(r.iter().copied()).collect()).collect();
        let per = near_bars(&rows, near_db)?;
        let near: Vec<bool> = (0..levels.len()).map(|j| per.iter().filter(|col| col[j]).count() >= 2).collect();
        let (i0, n) = longest(&near, GAP);
        set(&mut c, "status", Json::Str("measured".into()));
        let t0 = if n > 0 { levels[i0].0 } else { 0.0 };
        let mut run = obj(vec![("bars", Json::Int(n as i64)),
                               ("from", Json::Str(if n > 0 { clock_f(t0)? } else { String::new() })),
                               ("to", Json::Str(if n > 0 { clock_f(t0 + n as f64 * l)? } else { String::new() }))]);
        let (mut lead, mut tail) = (0, 0);
        if n > 0 && gb.is_some() {
            let k = ((t0 - phase) / l).round_ties_even() as i64;
            (lead, tail) = (k.rem_euclid(PHRASE), (-(k + n as i64)).rem_euclid(PHRASE));
            run.push(("lead".into(), Json::Int(lead)));
            run.push(("tail".into(), Json::Int(tail)));
        }
        let run = Json::Object(run);
        set(&mut c, "run", run.clone());
        let qualifies = n as f64 * l >= self.o.min_seconds;
        set(&mut c, "qualifies", Json::Bool(qualifies));
        set(&mut c, "short", Json::Bool(!qualifies && n as i64 + lead + tail >= self.o.min_bars));
        if n > 0 {
            let who: Vec<usize> = [i, i + 1].into_iter().chain(extra.iter().map(|(j, _)| *j)).collect();
            let up: Vec<usize> = who.iter().enumerate()
                .filter(|(q, _)| per[*q][i0..i0 + n].iter().filter(|v| **v).count() as f64 >= n as f64 / 4.0)
                .map(|(_, j)| *j).collect();
            set(&mut c, "with", Json::List(who[2..].iter().filter(|j| up.contains(j)).map(|j| self.n(*j).cloned()).collect::<R<_>>()?));
            let mut named: Vec<usize> = if up.len() >= 2 { up } else { who[..2].to_vec() };
            let mut err = None;
            named.sort_by(|x, y| match (self.n(*x), self.n(*y)) {
                (Ok(x), Ok(y)) => order(x, y).unwrap_or_else(|e| { err = Some(e); std::cmp::Ordering::Equal }),
                _ => std::cmp::Ordering::Equal,
            });
            if let Some(e) = err {
                return Err(e.into());
            }
            let names: Vec<Json> = named.iter().map(|j| self.n(*j).cloned()).collect::<R<_>>()?;
            let ts: Vec<&Json> = self.tracks.iter().filter(|t| get(t, "n").is_some_and(|m| names.iter().any(|x| same(x, m)))).collect();
            set(&mut c, "names", Json::List(names));
            if ts.len() < 2 {
                return Err("IndexError: fewer than 2 named tracks".into());
            }
            let more: Vec<Json> = ts[2..].iter().map(|t| (*t).clone()).collect();
            if let Json::Object(items) = piece(ts[0], ts[1], &run, self.report, NAMES[0], "<link>", &more)? {
                for (k, v) in items {
                    set(&mut c, &k, v);
                }
            }
            for (how, words) in [("whole", "measured without stems"), ("separated", "stems separated here")] {
                let mut ts = vec![];
                for (t, p) in [(a, &pa), (b, &pb)] {
                    if p.how == how {
                        ts.push(ptitle(t)?);
                    }
                }
                if !ts.is_empty() {
                    let Some(Json::Str(why)) = get(&Json::Object(c.clone()), "why").cloned() else {
                        return Err("TypeError: piece without a why".into());
                    };
                    set(&mut c, "why", Json::Str(format!("{why}; {words}: {}", ts.join(", "))));
                }
            }
        }
        self.say(&format!("standalone pieces: change {}/{} at {}: done ({:.0} s)", i + 1, tn - 1, py_str(need(b, "start")?),
                          t_start.elapsed().as_secs_f64()))?;
        Ok(Json::Object(c))
    }

    /// Why track p is played changed in bar x0..x1 (empty: as the original). g, lv: its parts' fit.
    fn changed(&self, p: &Placed, x0: f64, x1: f64, g: &[f64], lv: &[f64]) -> Vec<&'static str> {
        let mut why = vec![];
        let mb = self.mix.mix_frames(x0, x1);
        let mut ob = self.mix.frames(&p.s, p.offset, x0, x1);
        if ob.rows > mb.rows {
            ob = Frames { rows: mb.rows, cols: ob.cols, data: ob.data[..mb.rows * ob.cols].to_vec() };
        }
        if mb.rows > 0 && pw32(&ob.data) > 0.0 {
            let nc = mb.cols;
            let (q, r) = (nc / EQ_BANDS, nc % EQ_BANDS);
            let mut gb = vec![];
            let mut c0 = 0;
            for k in 0..EQ_BANDS {
                let c1 = c0 + q + usize::from(k < r);
                let cut = |f: &Frames| -> Vec<f32> { (0..f.rows).flat_map(|i| f.row(i)[c0..c1].to_vec()).collect() };
                let o = pw32(&cut(&ob));
                gb.push(if o > 0.0 { f64::from(10f32 * (pw32(&cut(&mb)).max(1e-12) / o).log10()) } else { f64::NAN });
                c0 = c1;
            }
            let fin: Vec<f64> = gb.iter().copied().filter(|v| v.is_finite()).collect();
            if fin.len() >= EQ_BANDS * 3 / 4 {
                let med = median(&fin);
                if fin.iter().map(|v| (v - med).abs()).fold(f64::NEG_INFINITY, f64::max) > REWORK_EQ {
                    why.push("EQ");
                }
            }
        }
        if p.how != "whole" {
            let top = lv.iter().copied().fold(f64::NEG_INFINITY, f64::max).max(1e-12);
            let mut st: Vec<f64> = g.iter().zip(&p.refs).zip(lv).zip(&p.usual)
                .filter(|(((_, r), l), u)| **r > 0.0 && **l >= 0.05 * top && **l >= STEM_HEARD * **u)
                .map(|(((g, r), _), _)| db(*g, *r).abs()).collect();
            st.sort_by(|a, b| b.total_cmp(a));
            if !st.is_empty() && (st[0] > REWORK_STEM || (st.len() > 1 && st[1] > REWORK_STEM2)) {
                why.push("stems");
            }
        }
        why
    }

    /// Track i alone through its stretch of the mix, and how much of that is played changed.
    fn solo_run(&self, i: usize) -> Res<Option<Json>, H::Error> {
        let t = &self.tracks[i];
        let tn = self.tracks.len();
        let Some(p) = self.placed(i)?.filter(|p| p.ok) else { return Ok(None) };
        let mut nb = vec![];
        let mut others = vec![];
        for j in [i as i64 - 1, i as i64 + 1] {
            if j >= 0 && (j as usize) < tn {
                if let Some(q) = self.placed(j as usize)?.filter(|q| q.ok) {
                    nb.push(q);
                    others.push(self.n(j as usize)?.clone());
                }
            }
        }
        let mix_end = self.mix.m.rows as f64 / FPS;
        let mut a = st_seconds(text(need(t, "start")?)?)?;
        let b = if i + 1 < tn { st_seconds(text(need(&self.tracks[i + 1], "start")?)?)? } else { mix_end };
        let b = b.min(p.s.rows as f64 / FPS - p.offset).min(mix_end);
        let mut l = bar(t)?;
        let mut phase = 0.0;
        let gt = self.h.grid(text(need(t, "path")?)?).map_err(FindErr::Hook)?;
        if let Some((bpm, ms)) = gt {
            l = 240.0 / (bpm * p.speed);
            phase = ms / 1000.0 / p.speed - p.offset;
            a = phase + ((a - phase) / l).ceil() * l;
        }
        let mid = arange(a, b - l, l);
        if mid.is_empty() {
            return Ok(None);
        }
        let end = (p.s.rows as f64 / FPS - p.offset).min(mix_end);
        let before: Vec<f64> = (1..=CONTEXT).rev().map(|q| a - q as f64 * l).filter(|x| *x >= 0.0).collect();
        let last = *mid.last().unwrap();
        let after: Vec<f64> = (1..=CONTEXT).map(|q| last + q as f64 * l).filter(|x| x + l <= end).collect();
        let inside = before.len()..before.len() + mid.len();
        let starts: Vec<f64> = before.into_iter().chain(mid).chain(after).collect();
        let points: Vec<f64> = starts.iter().map(|x| (x - PROBE / 2.0 + l / 2.0).max(0.0)).collect();
        let pos = self.mix.locate(&p.s, &points)?;
        let near_db = self.o.near_db;
        let (mut rows, mut alone, mut why) = (vec![], vec![], vec![]);
        let ps: Vec<&Placed> = std::iter::once(&*p).chain(nb.iter().map(|q| &**q)).collect();
        for (j, (x, (off, _))) in starts.iter().zip(&pos).enumerate() {
            let (g, lv) = self.fit(*x, x + l, &ps)?;
            let m = p.parts().len();
            let own = Self::level(&p, &g[..m], &lv[..m]);
            let mut lvls = vec![];
            let mut k = m;
            for q in &nb {
                let mq = q.parts().len();
                lvls.push(Self::level(q, &g[k..k + mq], &lv[k..k + mq]));
                k += mq;
            }
            let ok = inside.contains(&j) && own.is_some_and(|o| o.abs() <= near_db)
                && lvls.iter().all(|o| o.is_none_or(|o| o < -near_db));
            let mut w = if ok { self.changed(&p, *x, x + l, &g[..m], &lv[..m]) } else { vec![] };
            if ok && (off - p.offset).abs() >= REWORK_OFF {
                w.push("re-arranged");
            }
            rows.push(Json::List([Json::Float(round_to(*x, 2)), opt(own)].into_iter().chain(lvls.iter().map(|v| opt(*v))).collect()));
            alone.push(ok);
            why.push(w);
        }
        let (i0, n) = longest(&alone, GAP);
        if n == 0 {
            return Ok(None);
        }
        let hit: Vec<&Vec<&str>> = (i0..i0 + n).filter(|q| alone[*q] && !why[*q].is_empty()).map(|q| &why[q]).collect();
        let x_of = |r: &Json| match r {
            Json::List(v) => num(&v[0]).unwrap_or(0.0),
            _ => 0.0,
        };
        let t0 = x_of(&rows[i0]);
        let (from, to) = (clock_f(t0)?, clock_f(t0 + n as f64 * l)?);
        let mut run = obj(vec![("bars", Json::Int(n as i64)), ("from", Json::Str(from.clone())), ("to", Json::Str(to.clone()))]);
        let (mut lead, mut tail) = (0, 0);
        if gt.is_some() {
            let k0 = ((t0 - phase) / l).round_ties_even() as i64;
            (lead, tail) = (k0.rem_euclid(PHRASE), (-(k0 + n as i64)).rem_euclid(PHRASE));
            run.push(("lead".into(), Json::Int(lead)));
            run.push(("tail".into(), Json::Int(tail)));
        }
        let share = hit.len() as f64 / n as f64;
        let reworked_bars: Vec<Json> = (0..n).filter(|q| alone[i0 + q] && !why[i0 + q].is_empty()).map(|q| Json::Float(x_of(&rows[i0 + q]))).collect();
        let qualifies = share >= REWORK_SHARE && n as f64 * l >= self.o.min_seconds;
        let short = share >= REWORK_SHARE && !qualifies && n as i64 + lead + tail >= self.o.min_bars;
        let mut kinds: Vec<&str> = hit.iter().flat_map(|w| w.iter().copied()).collect();
        kinds.sort();
        kinds.dedup();
        let name = ptitle(t)?;
        let when = date(self.report)?;
        let start = text(need(t, "start")?)?;
        let c = obj(vec![
            ("at", Json::Str(format!("{start} solo"))), ("solo", self.n(i)?.clone()), ("from", self.n(i)?.clone()),
            ("to", self.n(i)?.clone()), ("status", Json::Str("measured".into())), ("others", Json::List(others)),
            ("bars", Json::List(rows)), ("bar", Json::Float(round_to(l, 4))), ("run", Json::Object(run)),
            ("reworked", Json::Float(round_to(share, 2))), ("reworked_bars", Json::List(reworked_bars)),
            ("qualifies", Json::Bool(qualifies)), ("short", Json::Bool(short)),
            ("title", Json::Str(format!("{} – {name} ({})", or_q(t, "artist")?, NAMES[1]))),
            ("why", Json::Str(format!("{n} bars ({from}–{to}) with {name} alone, played changed in {} of them{}", pct(share),
                                      if kinds.is_empty() { String::new() } else { format!(" ({})", kinds.join(", ")) }))),
            ("credits", Json::Str(format!("Original:\n• {}\n\nRecorded live{} · full set: <link>", credit(t)?,
                                          if when.is_empty() { String::new() } else { format!(" {when}") }))),
        ]);
        Ok(Some(Json::Object(c)))
    }
}

/// standalone.find from `tracks = report["tracks"]` on (find's Python checks there are 2+ first). Ok(None): a
/// mix too short for one band frame, which standalone.py's own Mix handles.
pub fn find<H: Hooks>(report: &Json, mono44: &[f32], h: &H, o: &FindOpts) -> Res<Option<Json>, H::Error> {
    let tracks = match need(report, "tracks")? {
        Json::List(v) => &v[..],
        _ => return Err("TypeError: tracks isn't a list".into()),
    };
    let full = bands(mono44);
    if full.rows == 0 {
        return Ok(None);
    }
    h.say(&format!("standalone pieces: reading the mix, then lining up {} original files", tracks.len())).map_err(FindErr::Hook)?;
    let mix = Mix::new(&full);
    drop(full);
    let mut jobs = vec![];
    let (mut orig, mut stems) = (vec![], vec![]);
    for (i, t) in tracks.iter().enumerate() {
        let ok = path_ok(t)? && truthy(t, "bpm") && truthy(t, "judged_on");
        orig.push(ok.then(Slot::new));
        stems.push(ok.then(Slot::new));
        if ok {
            jobs.push((i, false));
            jobs.push((i, true));
        }
    }
    let mut locks = HashMap::new();
    for t in tracks {
        locks.insert(key(need(t, "n")?), Mutex::new(None));
    }
    let ctx = Ctx { h, o, report, tracks, mix, orig, stems, locks, split_lock: Mutex::new(()) };
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (changes, solos) = std::thread::scope(|sc| {
        for _ in 0..o.readers.max(1).min(jobs.len()) {
            sc.spawn(|| loop {
                let k = next.fetch_add(1, SeqCst);
                let Some(&(i, st)) = jobs.get(k) else { break };
                if stop.load(SeqCst) {
                    if st {
                        ctx.stems[i].as_ref().unwrap().put(Err(FindErr::Cancelled));
                    } else {
                        ctx.orig[i].as_ref().unwrap().put(Err(FindErr::Cancelled));
                    }
                } else {
                    ctx.read(i, st);
                }
            });
        }
        let r = (|| -> Res<(Vec<Json>, Vec<Json>), H::Error> {
            let changes = in_order(pool(o.workers, tracks.len() - 1, |i| ctx.change(i)))?;
            let solos: Vec<Json> = if o.solo {
                in_order(pool(o.workers, tracks.len(), |i| ctx.solo_run(i)))?.into_iter().flatten().collect()
            } else {
                vec![]
            };
            Ok((changes, solos))
        })();
        stop.store(true, SeqCst); // the reads not started yet are dropped
        r
    })?;
    let at = |c: &Json| get(c, "at").cloned().unwrap_or(Json::Null);
    let flag = |c: &Json, k: &str| get(c, k).is_some_and(|v| v.truthy());
    let measured: Vec<&Json> = changes.iter().filter(|c| get(c, "status") == Some(&Json::Str("measured".into()))).collect();
    let picks: Vec<Json> = measured.iter().filter(|c| flag(c, "qualifies")).map(|c| at(c)).collect();
    let shorts: Vec<Json> = measured.iter().filter(|c| flag(c, "short")).map(|c| at(c)).collect();
    let solo_picks: Vec<Json> = solos.iter().filter(|c| flag(c, "qualifies")).map(at).collect();
    let solo_shorts: Vec<Json> = solos.iter().filter(|c| flag(c, "short")).map(at).collect();
    let mut with = vec![];
    for (i, t) in tracks.iter().enumerate() {
        if let Some(p) = ctx.placed(i)?.filter(|p| p.ok) {
            set(&mut with, &py_str(need(t, "n")?), Json::Str(p.how.into()));
        }
    }
    let gap_words = match GAP {
        1 => ", single off bars allowed".to_string(),
        0 => String::new(),
        g => format!(", up to {g} off bars in a row allowed"),
    };
    let rule = format!("{} within {} dB of their own level (with a stem file: its stems that play there, by loudness) \
                        or lower down to {} dB but steady (bar to bar within {} dB) for {}+ (short edits: {}+ bars \
                        in whole phrases){gap_words}",
                       if o.multi { "2 or more of the tracks around a change" } else { "both tracks" }, fmt_g(o.near_db),
                       fmt_g(STEADY_DB), fmt_g(STEADY), clock_f(o.min_seconds)?, o.min_bars);
    let (np, ns, nm, nc) = (picks.len(), shorts.len(), measured.len(), changes.len());
    let (nsp, nss) = (solo_picks.len(), solo_shorts.len());
    let miss = if np == 0 && ns == 0 && nm > 0 {
        let bars = |c: &Json| get(c, "run").and_then(|r| get(r, "bars")).and_then(|b| num(b).ok()).unwrap_or(0.0);
        let best = measured.iter().fold(None, |m: Option<&&Json>, c| match m {
            Some(b) if bars(b) >= bars(c) => Some(b),
            _ => Some(c),
        });
        best.filter(|c| bars(c) > 0.0).map(|c| at(c))
    } else {
        None
    };
    let mut out = obj(vec![
        ("multi", Json::Bool(o.multi)), ("rule", Json::Str(rule)), ("near_db", o.near_db_json.clone()),
        ("steady_db", Json::Float(STEADY_DB)), ("steady", Json::Float(STEADY)), ("min_bars", Json::Int(o.min_bars)),
        ("min_seconds", Json::Float(o.min_seconds)), ("gap", Json::Int(GAP)),
        ("names", Json::List(NAMES.iter().map(|s| Json::Str(s.to_string())).collect())),
        ("changes", Json::List(changes.clone())), ("picks", Json::List(picks)), ("shorts", Json::List(shorts)),
        ("solo", Json::Bool(o.solo)), ("solos", Json::List(solos)), ("rework_share", Json::Float(REWORK_SHARE)),
        ("solo_picks", Json::List(solo_picks)), ("solo_shorts", Json::List(solo_shorts)),
        ("measured_with", Json::Object(with)),
    ]);
    h.say(&format!("standalone pieces: done, {np} of {nm} measured changes qualify as tracks, {ns} as short edits{}{}",
                   if nc > nm { format!(" ({} couldn't be measured)", nc - nm) } else { String::new() },
                   if o.solo { format!("; {nsp} solo reworks, {nss} short") } else { String::new() }))
        .map_err(FindErr::Hook)?;
    if let Some(m) = miss {
        out.push(("closest_miss".into(), m));
    }
    Ok(Some(Json::Object(out)))
}
