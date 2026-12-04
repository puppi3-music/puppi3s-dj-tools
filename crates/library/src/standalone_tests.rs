//! tests/test_standalone.py's 14 measuring tests (docs/RUST-tests.md, 15-7f): standalone_find::find on made-up
//! audio, the originals and stems handed over by a test `Hooks` as Python's tests passed load, load_stems, split and
//! grid. Made-up audio: noise whose spectrum changes every quarter second, so each "track" (and each stem) lines up
//! in one place; one bar a second (240 BPM) keeps it short, and the rule is checked at 32 bars (Python's fixture
//! set MIN_BARS and MIN_SECONDS to 32). The generator is a plain one, not numpy's: the checks are the shapes of the
//! answers, as Python's were.

use crate::mixes::seconds;
use crate::mixtools::{longest, near, near_bars, summary_lines};
use crate::standalone_find::{find, FindErr, FindOpts, Hooks, GAP, NEAR_DB, REWORK_SHARE};
use realfft::num_complex::Complex;
use realfft::RealFftPlanner;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use store::pyjson::{dumps, loads, Json};

const SR: usize = 44100;
const BPM: i64 = 240;
const CLEAN_DB: f64 = 6.0; // --standalone-style clean (native.rs)

// ---- made-up audio -------------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xD1B54A32D192ED03 | 1)
    }
    fn uni(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn normal(&mut self, sd: f64) -> f64 {
        (-2.0 * self.uni().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uni()).cos() * sd
    }
}

/// test_standalone.py's track: a quarter second at a time, a random smooth spectrum with random phases.
fn make_track(seed: u64, seconds: f64) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let n = SR / 4;
    let m = n / 2 + 1;
    let ifft = RealFftPlanner::<f64>::new().plan_fft_inverse(n);
    let mut out = Vec::with_capacity((seconds * 4.0) as usize * n);
    for _ in 0..(seconds * 4.0) as usize {
        let raw: Vec<f64> = (0..m).map(|_| rng.normal(1.5)).collect();
        let mut cs = vec![0.0; m + 1];
        for (i, v) in raw.iter().enumerate() {
            cs[i + 1] = cs[i] + v;
        }
        // np.convolve(raw, np.ones(200) / 200, "same"): the 200 around each bin (100 before, 99 after)
        let mut spec: Vec<Complex<f64>> = (0..m).map(|i| {
            let (a, b) = (i.saturating_sub(100), (i + 100).min(m));
            Complex::from_polar(((cs[b] - cs[a]) / 200.0).exp(), 2.0 * std::f64::consts::PI * rng.uni())
        }).collect();
        spec[0].im = 0.0; // irfft reads DC as real
        let mut buf = vec![0.0; n];
        ifft.process(&mut spec, &mut buf).unwrap();
        out.extend(buf.iter().map(|v| (v / n as f64) as f32));
    }
    let top = out.iter().fold(0f32, |a, v| a.max(v.abs()));
    out.iter().map(|v| v / top * 0.3).collect()
}

/// The tracks every test uses, made once.
fn track(seed: u64, seconds: f64) -> Vec<f32> {
    static MADE: OnceLock<Mutex<HashMap<(u64, u64), Vec<f32>>>> = OnceLock::new();
    let key = (seed, seconds.to_bits());
    if let Some(t) = MADE.get_or_init(Default::default).lock().unwrap().get(&key) {
        return t.clone();
    }
    let t = make_track(seed, seconds);
    MADE.get().unwrap().lock().unwrap().insert(key, t.clone());
    t
}

fn add(mix: &mut [f32], at: usize, x: &[f32], sign: f32) {
    for (m, v) in mix[at..].iter_mut().zip(x) {
        *m += sign * v;
    }
}

fn sum(parts: &[&Vec<f32>]) -> Vec<f32> {
    (0..parts[0].len()).map(|i| parts.iter().map(|p| p[i]).sum()).collect()
}

/// m:ss of whole seconds (sa.clock).
fn clock(s: i64) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

/// A folder of empty originals (find checks that the path exists).
struct Dir(PathBuf);

impl Dir {
    fn new(names: &[&str]) -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("standalone-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&d).unwrap();
        for n in names {
            std::fs::write(d.join(format!("{n}.flac")), b"").unwrap();
        }
        Dir(d)
    }
    fn path(&self, n: &str) -> String {
        self.0.join(format!("{n}.flac")).to_str().unwrap().to_string()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- the hooks -----------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Fake {
    by_path: HashMap<String, Vec<f32>>,
    stems: HashMap<String, Vec<Vec<f32>>>,
    stems_on: bool,
    grid: Option<(String, f64, f64)>,
    asked: Mutex<Vec<String>>,
    loads: Mutex<Vec<String>>,
}

impl Hooks for Fake {
    type Error = String;
    fn load(&self, path: &str) -> Result<Vec<f32>, String> {
        self.loads.lock().unwrap().push(path.into());
        Ok(self.by_path[path].clone())
    }
    fn load_stems(&self, path: &str) -> Result<Option<Vec<Vec<f32>>>, String> {
        Ok(if self.stems_on { self.stems.get(path).cloned() } else { None })
    }
    fn split(&self, path: &str, t0: f64, t1: f64) -> Result<Vec<Vec<f32>>, String> {
        self.asked.lock().unwrap().push(path.into());
        let (a, b) = ((t0 * SR as f64) as usize, (t1 * SR as f64) as usize);
        let cut = |x: &Vec<f32>| x[a.min(x.len())..b.min(x.len())].to_vec();
        Ok(match self.stems.get(path) {
            Some(st) => st.iter().map(cut).collect(),
            None => [vec![cut(&self.by_path[path])], vec![vec![0.0; b - a]; 3]].concat(),
        })
    }
    fn grid(&self, path: &str) -> Result<Option<(f64, f64)>, String> {
        Ok(self.grid.as_ref().filter(|g| g.0 == path).map(|g| (g.1, g.2)))
    }
    fn say(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn caught(&self, e: &String) -> Option<String> {
        Some(e.clone())
    }
    fn dup(&self, e: &String) -> String {
        e.clone()
    }
}

fn opts() -> FindOpts {
    FindOpts { separate_missing: false, multi: true, solo: true, near_db: NEAR_DB, near_db_json: Json::Int(NEAR_DB as i64),
               min_bars: 32, min_seconds: 32.0, readers: 2, workers: 2 }
}

fn run_find(result: &Json, mix: &[f32], h: &Fake, o: &FindOpts) -> Json {
    match find(g(result, "tracklist"), mix, h, o) {
        Ok(Some(j)) => j,
        Ok(None) => panic!("no standalone report"),
        Err(FindErr::Hook(e) | FindErr::Rust(e)) => panic!("{e}"),
        Err(FindErr::Cancelled) => panic!("cancelled"),
    }
}

// ---- Json --------------------------------------------------------------------------------------------------------

fn g<'a>(j: &'a Json, k: &str) -> &'a Json {
    match j {
        Json::Object(o) => o.iter().find(|(x, _)| x == k).map(|(_, v)| v).unwrap_or_else(|| panic!("no {k} in {}", dumps(j))),
        _ => panic!("not an object: {}", dumps(j)),
    }
}

fn has(j: &Json, k: &str) -> bool {
    matches!(j, Json::Object(o) if o.iter().any(|(x, _)| x == k))
}

fn list(j: &Json) -> &[Json] {
    match j {
        Json::List(v) => v,
        _ => panic!("not a list: {}", dumps(j)),
    }
}

fn f(j: &Json) -> f64 {
    match j {
        Json::Int(i) => *i as f64,
        Json::Float(x) => *x,
        _ => panic!("not a number: {}", dumps(j)),
    }
}

fn s(j: &Json) -> &str {
    match j {
        Json::Str(x) => x,
        _ => panic!("not a string: {}", dumps(j)),
    }
}

fn yes(j: &Json) -> bool {
    j.truthy()
}

fn only(out: &Json) -> &Json {
    let cs = list(g(out, "changes"));
    assert_eq!(cs.len(), 1, "{}", dumps(out));
    &cs[0]
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// The bars' first level (r[1], -99 where not measured) between two mix times.
fn levels_between(c: &Json, a: f64, b: f64) -> Vec<f64> {
    list(g(c, "bars")).iter().map(list).filter(|r| (a..b).contains(&f(&r[0])))
        .map(|r| if r[1] == Json::Null { -99.0 } else { f(&r[1]) }).collect()
}

// ---- the made-up mixes -------------------------------------------------------------------------------------------

struct Setup {
    result: Json,
    mix: Vec<f32>,
    hooks: Fake,
    dir: Dir,
}

/// A plays 0-90 s, B comes in under it and plays on alone. A is 4 stems (one quiet, three loud); cut_a: that many
/// loud stems cut through the blend, as a live stem cut leaves it (2: half the track, -5 dB).
fn setup(overlap: i64, wrong_b: bool, cut_a: usize) -> Setup {
    let stems_a: Vec<Vec<f32>> = (0..4).map(|i| {
        let t = track(10 + i, 100.0);
        if i == 0 { t.iter().map(|v| v * 0.3).collect() } else { t }
    }).collect();
    let a = sum(&stems_a.iter().collect::<Vec<_>>());
    let b = track(2, 120.0);
    let b_in = 90 - overlap;
    let mut mix = vec![0f32; (b_in as usize + 120) * SR];
    add(&mut mix, 0, &a[..90 * SR], 1.0);
    if cut_a > 0 {
        let cut = sum(&stems_a[1..1 + cut_a].iter().collect::<Vec<_>>());
        add(&mut mix, b_in as usize * SR, &cut[b_in as usize * SR..90 * SR], -1.0);
    }
    add(&mut mix, b_in as usize * SR, &b, 1.0);
    let dir = Dir::new(&["a", "b"]);
    let (pa, pb) = (dir.path("a"), dir.path("b"));
    let solo_b = clock(if overlap < 30 { 95 } else { 92 });
    let q = |p: &str| dumps(&Json::Str(p.into()));
    let result = loads(&format!(r#"{{"tracklist": {{"recording_start": "2026-10-27 14:57:24", "tracks": [
        {{"n": 1, "start": "0:00", "artist": "Artist A", "title": "Song A (Extended Mix)", "judged_on": "0:05-0:45",
          "bpm": {BPM}, "played_bpm": {BPM}, "path": {}, "camelot": "3B", "heard_camelot": "3B"}},
        {{"n": 2, "start": "{}", "artist": "Artist B", "title": "Song B (Someone Remix)", "judged_on": "{solo_b}-2:40",
          "bpm": {BPM}, "played_bpm": {BPM}, "path": {}, "transition": "clash", "camelot": "8A", "heard_camelot": "8A"}}]}}}}"#,
        q(&pa), clock(b_in), q(&pb))).unwrap();
    let hooks = Fake { by_path: HashMap::from([(pa.clone(), a), (pb, if wrong_b { track(3, 120.0) } else { b })]),
                       stems: HashMap::from([(pa, stems_a)]), ..Default::default() };
    Setup { result, mix, hooks, dir: dir }
}

fn run(overlap: i64, stems_on: bool, near_db: f64, wrong_b: bool, cut_a: usize) -> (Json, Json) {
    let mut st = setup(overlap, wrong_b, cut_a);
    st.hooks.stems_on = stems_on;
    let o = FindOpts { near_db, near_db_json: Json::Int(near_db as i64), ..opts() };
    let out = run_find(&st.result, &st.mix, &st.hooks, &o);
    (st.result, out)
}

fn with_standalone(mut result: Json, out: Json) -> String {
    if let Json::Object(o) = &mut result {
        o.push(("standalone".into(), out));
    }
    summary_lines(&result, None).unwrap().join("\n")
}

// ---- the tests -----------------------------------------------------------------------------------------------------

#[test]
fn long_blend_qualifies() {
    let (_, out) = run(45, false, NEAR_DB, false, 0);
    let c = only(&out);
    assert!(s(g(c, "status")) == "measured" && yes(g(c, "qualifies")), "{}", dumps(c));
    assert!(f(g(g(c, "run"), "bars")) >= 40.0);
    assert_eq!(list(g(&out, "picks")), [g(c, "at").clone()]);
    assert_eq!(s(g(c, "title")), "Artist A vs Artist B – Song A x Song B (Live Mashup)");
    assert!(s(g(c, "why")).contains("keys clash (3B into 8A)")); // noted, never a reason to leave it out
    let credits = s(g(c, "credits"));
    assert!(credits.contains("• Artist B - Song B (Someone Remix)") && credits.contains("Recorded live 27 Oct 2026 · full set: <link>"),
            "{credits}");
}

#[test]
fn quick_handover_does_not() {
    let (result, out) = run(8, false, NEAR_DB, false, 0);
    let c = only(&out);
    assert!(s(g(c, "status")) == "measured" && !yes(g(c, "qualifies")));
    assert!(list(g(&out, "picks")).is_empty() && g(&out, "closest_miss") == g(c, "at")); // nothing qualifies is valid
    let text = with_standalone(result, out);
    assert!(text.contains("Nothing qualifies.") && text.contains("Closest miss"), "{text}");
}

#[test]
fn wrong_file_cannot_be_measured() {
    let (_, out) = run(45, false, NEAR_DB, true, 0);
    let st = s(g(only(&out), "status"));
    assert!(st.starts_with("couldn't measure") && st.contains("doesn't match what was played"), "{st}");
    assert!(list(g(&out, "picks")).is_empty() && !has(&out, "closest_miss"));
}

/// Clean changes, a live cut of two of A's three loud stems: with its stems A is still the track playing. Without
/// them A reads about 6-7 dB down, on the clean rule's edge: Python's draw read it as a fade (24 bars), this
/// steadier one as lower but steady (35); which side is the audio's, so only the stems' answer is checked.
#[test]
fn stem_cut_still_counts_with_stems() {
    let mw = |a: &str, b: &str| loads(&format!(r#"{{"from": "{a}", "to": "{b}"}}"#)).unwrap();
    let (_, whole) = run(45, false, CLEAN_DB, false, 2);
    assert_eq!(g(only(&whole), "measured_with"), &mw("whole", "whole"));
    let (_, out) = run(45, true, CLEAN_DB, false, 2);
    let c = only(&out);
    assert_eq!(g(c, "measured_with"), &mw("stems", "whole"));
    assert!(yes(g(c, "qualifies")) && f(g(g(c, "run"), "bars")) >= 40.0, "{}", dumps(g(c, "run")));
    assert!(s(g(c, "why")).ends_with("; measured without stems: Song B"), "{}", s(g(c, "why")));
    assert_eq!(g(&out, "measured_with"), &loads(r#"{"1": "stems", "2": "whole"}"#).unwrap());
    let (_, out) = run(45, true, CLEAN_DB, false, 3); // only its quiet stem left: a fade, stems or not
    assert!(!yes(g(only(&out), "qualifies")));
}

#[test]
fn separation_only_when_asked() {
    let st = setup(45, false, 2);
    let out = run_find(&st.result, &st.mix, &st.hooks, &opts());
    assert!(st.hooks.asked.lock().unwrap().is_empty()); // off by default
    assert_eq!(s(g(g(only(&out), "measured_with"), "from")), "whole");
    let out = run_find(&st.result, &st.mix, &st.hooks, &FindOpts { separate_missing: true, ..opts() });
    let c = only(&out);
    assert_eq!(st.hooks.asked.lock().unwrap().len(), 2);
    assert_eq!(g(c, "measured_with"), &loads(r#"{"from": "separated", "to": "separated"}"#).unwrap());
    assert!(yes(g(c, "qualifies")) && s(g(c, "why")).contains("stems separated here: Song A, Song B"), "{}", dumps(c));
}

#[test]
fn longest_run_allows_single_off_bars() {
    let (t, x) = (true, false);
    assert_eq!(longest(&[t, t, x, t, t, x, x, t], GAP), (0, 5));
    assert_eq!(longest(&[x, t, x, x, t, t, t], 1), (4, 3));
    assert_eq!(longest(&[t, x, t], 0), (0, 1));
    assert_eq!(longest(&[x, x], GAP), (0, 0));
}

fn near_of(v: &[Option<f64>], db: f64) -> Vec<bool> {
    near(v, db)
}

#[test]
fn lower_but_steady_counts_as_near() {
    let n = None;
    let c = |v: &[f64]| near_of(&v.iter().map(|x| Some(*x)).collect::<Vec<_>>(), CLEAN_DB);
    assert_eq!(c(&[0.0, -3.0, -6.0, -7.0]), [true, true, true, false]); // -7 alone, jumping from -6: off
    // bass-down: steady (the first and last bar measured have only 3 readings around them)
    assert_eq!(c(&[-10.0, -10.5, -10.0, -10.4, -10.2]), [false, true, true, true, false]);
    assert_eq!(c(&[-8.0, -12.0, -7.0, -11.0, -9.0]), [false; 5]); // a track that isn't playing: jumpy floor
    assert_eq!(c(&[-17.0, -17.0, -17.0, -17.0]), [false; 4]); // too far down, however steady
    assert_eq!(near_of(&[Some(-10.0), n, n, Some(-10.0)], CLEAN_DB), [false; 4]); // too few readings
    // a blend with one track steady at -10 dB qualifies on the 2-near count
    let rows: Vec<Vec<Option<f64>>> = (0..40).map(|i| vec![Some(i as f64 * 2.0), Some(0.0), Some(-10.0)]).collect();
    let ab = near_bars(&rows, CLEAN_DB).unwrap();
    let (a, b) = (&ab[0], &ab[1]);
    assert!(a.iter().all(|x| *x) && b[1..39].iter().all(|x| *x));
    let both: Vec<bool> = a.iter().zip(b).map(|(x, y)| *x && *y).collect();
    assert_eq!(longest(&both, GAP), (1, 38));
}

#[test]
fn how_you_mix_sets_how_far_down_a_track_still_plays() {
    // the default, "I blend most of the time": a track 10 dB down counts, so does a stem cut read on the whole track
    let v = [Some(0.0), Some(-10.0), Some(-12.0), Some(-13.0)];
    assert_eq!(near_of(&v, NEAR_DB), [true, true, true, false]);
    assert_eq!(near_of(&v, CLEAN_DB), [true, false, false, false]);
    // (the clean rule on that stem cut: on its edge, see stem_cut_still_counts_with_stems)
    let (_, blend) = run(45, false, NEAR_DB, false, 2);
    let (_, clean) = run(45, false, CLEAN_DB, false, 2);
    let b = only(&blend);
    assert!(yes(g(b, "qualifies")) && f(g(g(b, "run"), "bars")) >= 40.0, "{}", dumps(g(b, "run")));
    // saved with the report: the page words it
    assert!(f(g(&blend, "near_db")) == 12.0 && s(g(&blend, "rule")).contains("within 12 dB"), "{}", s(g(&blend, "rule")));
    assert!(f(g(&clean, "near_db")) == 6.0 && s(g(&clean, "rule")).contains("within 6 dB"));
}

/// A plays 0-150 s; B comes in at 60 s, its judged-on window starts at 65 s (the old measuring stopped at 85 s),
/// and both play together until A ends.
fn long_blend() -> Setup {
    let (a, b) = (track(20, 150.0), track(21, 120.0));
    let mut mix = vec![0f32; 180 * SR];
    add(&mut mix, 0, &a, 1.0);
    add(&mut mix, 60 * SR, &b, 1.0);
    let dir = Dir::new(&["a", "b"]);
    let (pa, pb) = (dir.path("a"), dir.path("b"));
    let q = |p: &str| dumps(&Json::Str(p.into()));
    let result = loads(&format!(r#"{{"tracklist": {{"tracks": [
        {{"n": 1, "start": "0:00", "artist": "A", "title": "A", "judged_on": "0:05-0:45", "bpm": {BPM}, "played_bpm": {BPM}, "path": {}}},
        {{"n": 2, "start": "1:00", "artist": "B", "title": "B", "judged_on": "1:05-2:55", "bpm": {BPM}, "played_bpm": {BPM}, "path": {}}}]}}}}"#,
        q(&pa), q(&pb))).unwrap();
    let hooks = Fake { by_path: HashMap::from([(pa, a), (pb, b)]), ..Default::default() };
    Setup { result, mix, hooks, dir: dir }
}

/// The run isn't cut off where the next track's window starts; the bars sit on B's downbeats and the piece is
/// widened to whole 16-bar phrases of B.
#[test]
fn run_is_measured_until_it_ends_on_the_incoming_grid() {
    let mut st = long_blend();
    st.hooks.grid = Some((st.dir.path("b"), BPM as f64, 300.0));
    let out = run_find(&st.result, &st.mix, &st.hooks, &opts());
    let c = only(&out);
    assert!(s(g(c, "status")) == "measured" && yes(g(c, "qualifies")));
    let r = g(c, "run");
    assert!(f(g(r, "bars")) >= 85.0); // 60-150 s, one bar a second; was cut at 85 s before
    assert!((seconds(s(g(r, "to"))).unwrap() - 150.0).abs() <= 2.0);
    let bars: Vec<f64> = list(g(c, "bars")).iter().map(|row| f(&list(row)[0])).collect();
    assert!(*bars.last().unwrap() < 170.0); // stops measuring once the run is over (+ CONTEXT bars)
    assert!(bars.iter().all(|x| ((x - 60.3) - (x - 60.3).round()).abs() < 0.06)); // on B's downbeats
    let from = seconds(s(g(r, "from"))).unwrap();
    let t0 = *bars.iter().find(|x| (*x - from).abs() < 0.6).unwrap();
    let (lead, n, tail) = (f(g(r, "lead")), f(g(r, "bars")), f(g(r, "tail")));
    let k0 = (t0 - 60.3).round() - lead;
    assert!(k0 % 16.0 == 0.0 && (k0 + lead + n + tail) % 16.0 == 0.0, "{k0} {lead} {n} {tail}");
    assert_eq!(f(g(c, "bar")), 1.0);
    assert!(bars[0] <= t0 - lead); // the strip shows the whole widened piece, its start too
}

#[test]
fn no_grid_still_measures_to_the_end() {
    let st = long_blend();
    let out = run_find(&st.result, &st.mix, &st.hooks, &opts());
    let r = g(only(&out), "run");
    assert!(f(g(r, "bars")) >= 85.0 && !has(r, "lead"));
}

/// Changes measured in parallel threads come out exactly as one after the other; each track is lined up once.
#[test]
fn threads_give_the_same_result() {
    let (n, step) = (4usize, 60usize);
    let audio: Vec<Vec<f32>> = (0..n).map(|k| track(30 + k as u64, 120.0)).collect();
    let mut mix = vec![0f32; ((n - 1) * step + 120) * SR];
    let names: Vec<String> = (0..n).map(|k| k.to_string()).collect();
    let dir = Dir::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut tracks = vec![];
    let mut by_path = HashMap::new();
    for (k, a) in audio.iter().enumerate() {
        add(&mut mix, k * step * SR, a, 1.0);
        let p = dir.path(&names[k]);
        by_path.insert(p.clone(), a.clone());
        let st = (k * step) as i64;
        tracks.push(format!(r#"{{"n": {}, "start": "{}", "artist": "X", "title": "T{k}", "bpm": {BPM}, "played_bpm": {BPM},
            "path": {}, "judged_on": "{}-{}"}}"#, k + 1, clock(st), dumps(&Json::Str(p)), clock(st + 5), clock(st + 55)));
    }
    let result = loads(&format!(r#"{{"tracklist": {{"tracks": [{}]}}}}"#, tracks.join(", "))).unwrap();
    let outs: Vec<Json> = [1, 4].iter().map(|&w| {
        let h = Fake { by_path: by_path.clone(), ..Default::default() };
        let out = run_find(&result, &mix, &h, &FindOpts { readers: w, workers: w, ..opts() });
        let mut loaded = h.loads.lock().unwrap().clone();
        loaded.sort();
        let mut want: Vec<String> = by_path.keys().cloned().collect();
        want.sort();
        assert_eq!(loaded, want); // each original read once
        out
    }).collect();
    assert_eq!(list(g(&outs[0], "changes")).len(), n - 1);
    assert!(outs[0] == outs[1]);
}

#[test]
fn long_blend_short_of_a_track_is_a_short_edit() {
    let st = setup(45, false, 0);
    // no run is this long: the blend falls back to a short edit
    let out = run_find(&st.result, &st.mix, &st.hooks, &FindOpts { min_seconds: 1000.0, ..opts() });
    let c = only(&out);
    assert!(!yes(g(c, "qualifies")) && yes(g(c, "short")), "{}", dumps(g(c, "run")));
    assert!(list(g(&out, "picks")).is_empty() && list(g(&out, "shorts")) == [g(c, "at").clone()] && !has(&out, "closest_miss"));
    assert!(with_standalone(st.result.clone(), out).contains("(short edit)"));
}

/// A plays 0-130 s; B is an insert 40-90 s; C comes in at 85 s under A: A and C overlap 45 s, around the change from
/// B into C, where B and C overlap only 5 s.
fn setup_three() -> Setup {
    let srcs: Vec<Vec<f32>> = [21, 22, 23].iter().map(|&seed| track(seed, 200.0)).collect();
    let mut mix = vec![0f32; 220 * SR];
    for (src, (t0, t1)) in srcs.iter().zip([(0, 130), (40, 90), (85, 215)]) {
        add(&mut mix, t0 * SR, &src[..(t1 - t0) * SR], 1.0);
    }
    let dir = Dir::new(&["a", "b", "c"]);
    let mut tracks = vec![];
    let mut by_path = HashMap::new();
    for (n, ((k, st, w), src)) in [("a", 0, "0:05-0:45"), ("b", 40, "0:42-1:28"), ("c", 85, "2:11-3:30")].iter().zip(&srcs).enumerate() {
        let p = dir.path(k);
        by_path.insert(p.clone(), src.clone());
        let up = k.to_uppercase();
        tracks.push(format!(r#"{{"n": {}, "start": "{}", "artist": "Artist {up}", "title": "Song {up}", "judged_on": "{w}",
            "bpm": {BPM}, "played_bpm": {BPM}, "path": {}}}"#, n + 1, clock(*st), dumps(&Json::Str(p))));
    }
    let result = loads(&format!(r#"{{"tracklist": {{"tracks": [{}]}}}}"#, tracks.join(", "))).unwrap();
    Setup { result, mix, hooks: Fake { by_path, ..Default::default() }, dir: dir }
}

#[test]
fn overlap_of_tracks_around_a_change() {
    let st = setup_three();
    for multi in [true, false] {
        let out = run_find(&st.result, &st.mix, &st.hooks, &FindOpts { multi, ..opts() });
        let c = &list(g(&out, "changes"))[1]; // B into C, with A still up
        assert_eq!(s(g(c, "status")), "measured");
        let width = list(&list(g(c, "bars"))[0]).len();
        let level = median(levels_between(c, 95.0, 125.0));
        if multi {
            let one = loads("[1]").unwrap();
            assert!(g(c, "others") == &one && g(c, "with") == &one && yes(g(c, "qualifies")), "{}", dumps(g(c, "run")));
            assert_eq!(g(c, "names"), &loads("[1, 2, 3]").unwrap());
            assert!(s(g(c, "title")).starts_with("Artist A vs Artist B vs Artist C – "), "{}", s(g(c, "title")));
            assert!(width == 4 && level < -NEAR_DB, "{width} {level}");
        } else {
            // A unfitted: its sound is taken for B's after B ends, a run that isn't there
            assert!(width == 3 && level > -NEAR_DB, "{width} {level}");
        }
    }
}

/// x with everything above `hz` turned down by `db` (a DJ's high cut).
fn high_cut(x: &[f32], hz: f64, db: f64) -> Vec<f32> {
    let n = x.len();
    let mut p = RealFftPlanner::<f64>::new();
    let mut buf: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let mut spec = p.plan_fft_forward(n).make_output_vec();
    p.plan_fft_forward(n).process(&mut buf, &mut spec).unwrap();
    let k = 10f64.powf(db / 20.0);
    for (i, c) in spec.iter_mut().enumerate() {
        if i as f64 * SR as f64 / n as f64 > hz {
            *c *= k;
        }
    }
    spec[0].im = 0.0;
    if n % 2 == 0 {
        spec[n / 2].im = 0.0;
    }
    let mut out = vec![0.0; n];
    p.plan_fft_inverse(n).process(&mut spec, &mut out).unwrap();
    out.iter().map(|v| (v / n as f64) as f32).collect()
}

/// B plays on alone after a quick handover: as the original it is no piece; with a deep high cut through it, it is
/// a solo rework (EQ in most of its bars).
#[test]
fn solo_rework_is_a_track_alone_played_changed() {
    for eq in [false, true] {
        let mut st = setup(8, false, 0);
        let pb = st.dir.path("b");
        if eq {
            let b = st.hooks.by_path[&pb].clone();
            let cut = high_cut(&b, 3000.0, -30.0);
            let b_in = 82 * SR;
            let n = st.mix.len() - b_in;
            add(&mut st.mix, b_in, &b[..n], -1.0);
            add(&mut st.mix, b_in, &cut[..n], 1.0);
        }
        let out = run_find(&st.result, &st.mix, &st.hooks, &opts());
        let solos: Vec<&Json> = list(g(&out, "solos")).iter().filter(|c| f(g(c, "solo")) == 2.0).collect();
        assert!(!solos.is_empty(), "{eq}: {}", dumps(g(&out, "solos")));
        let c = solos[0];
        assert!(f(g(g(c, "run"), "bars")) >= 32.0); // alone either way
        let t0 = seconds(s(g(g(c, "run"), "from"))).unwrap();
        // bars before the track's stretch too, for the strip (never part of the run)
        assert!(f(&list(&list(g(c, "bars"))[0])[0]) < t0 - 8.0);
        assert_eq!(list(g(&out, "solo_picks")).contains(g(c, "at")), eq);
        assert_eq!(f(g(c, "reworked")) >= REWORK_SHARE, eq, "{}", f(g(c, "reworked")));
        if eq {
            assert!(s(g(c, "why")).contains("EQ") && s(g(c, "title")).ends_with("(Live Rework)"), "{}", dumps(c));
        }
        assert!(list(g(&out, "picks")).is_empty());
        let off = run_find(&st.result, &st.mix, &st.hooks, &FindOpts { solo: false, ..opts() });
        assert!(list(g(&off, "solos")).is_empty() && list(g(&off, "solo_picks")).is_empty());
    }
}
