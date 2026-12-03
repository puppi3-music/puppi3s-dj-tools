//! cues.py's `cues switch / scan / show / apply` (docs/RUST.md stage 14-3a-3): the tracks with a beat grid
//! (cues.grids, Traktor's or Rekordbox's), the bars and waveform measured once per grid and cached in cache.db's
//! bars and wave tables (on worker processes of the binary, DJTA_WORKER=cues), the cue model bundles (yours and the
//! starter, their trees predicted by crates/ml), the Setup tab's switch, `suggest` (picks, names, corrections,
//! alternatives, loop ideas with their cached parts and lengths), `show`, and `apply`: sync's cues step with
//! `_unticked` (what the model suggested that you left unticked, logged as feedback). The numbers are in cuebars.rs.
//! A child of native.rs: its helpers are used as they are.

use super::rbsync::TkTrack;
use super::*;
use super::bundle::*;
use crate::cuebars as cb;
use analysis::np;
use std::rc::Rc;

const WAVE_VERSION: &str = "wave-2";
const PARTS_VERSION: &str = "parts-3";
const PART_DB: f64 = -20.0;
const PART_BG_DB: f64 = -33.0;
const KICK_STEM_DB: f64 = -25.0;
const SETTING: &str = "cue_model_mode";

type PyErr = String;

/// What Python raised (its type and message): handed off, unless a caller skips it as Python does.
fn py(e: PyErr) -> Error {
    Error::Py(e)
}

// ---- the tracks: cues.grids(nml) --------------------------------------------------------------------------------

/// cues.grids(nml) (gridded tracks): Traktor's collection, or Rekordbox's grids with Rekordbox chosen and no nml.
pub(super) fn cue_grids(nml: Option<&str>) -> Result<Vec<(String, Rc<TkTrack>)>, Error> {
    if nml.is_none() && tk::app()? == "rekordbox" {
        return rb_tracks(None);
    }
    rbsync::tk_grids(&tk::find_collection(nml)?)
}

/// rekordbox.grids(db) as cues reads it: own cues sorted by time (stable), every cue's slot.
pub(super) fn rb_tracks(db: Option<&str>) -> Result<Vec<(String, Rc<TkTrack>)>, Error> {
    let path = rbsync::find(db)?;
    let g = library::rekordbox::grids(&path, false, rbsync::norm)
        .map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's grids: {e}")))?;
    let mut out = vec![];
    for (p, d) in g {
        let Some(gm) = d.grid_ms else { return bad_value() };
        let held = d.cues.iter().map(|c| c.hotcue).collect();
        let every = d.cues.iter().map(|c| (c.ms, Some(if c.loop_ { "loop" } else { "cue" }.to_string()), c.hotcue)).collect();
        let mut cues: Vec<rbsync::TkCue> = vec![];
        for c in &d.cues {
            let name = match &c.name {
                library::rekordbox::Val::Null => None,
                library::rekordbox::Val::Text(s) => Some(s.clone()),
                _ => return bad_value(),
            };
            cues.push((c.ms, c.loop_, c.hotcue, name, c.bars));
        }
        cues.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        out.push((p, Rc::new(TkTrack { bpm: d.bpm, grid_ms: gm, cues, held, every, marks: vec![] })));
    }
    Ok(out)
}

/// cues._one_path_each: each track once, under the first of its paths that exists.
pub(super) fn one_path_each(g: &[(String, Rc<TkTrack>)]) -> Vec<(String, Rc<TkTrack>)> {
    let mut seen: Vec<*const TkTrack> = vec![];
    let mut out = vec![];
    for (p, d) in g {
        let id = Rc::as_ptr(d);
        if !seen.contains(&id) && Path::new(p).exists() {
            seen.push(id);
            out.push((p.clone(), d.clone()));
        }
    }
    out
}

/// g[p]: a dict's value for the path.
fn lookup<'a>(g: &'a [(String, Rc<TkTrack>)], p: &str) -> Option<&'a Rc<TkTrack>> {
    g.iter().find(|(x, _)| x == p).map(|(_, d)| d)
}

// ---- the bars and the waveform, cached per grid ----------------------------------------------------------------

/// cues._grid_key(bpm, grid_ms)
pub(super) fn grid_key(bpm: f64, grid_ms: f64) -> String {
    format!("bars-3|{bpm:.4}|{grid_ms:.3}")
}

/// Cached bars: starts (s) and F (nb rows of `cols` float32).
pub(super) struct Bars {
    pub(super) starts: Vec<f64>,
    pub(super) f: Vec<f32>,
    pub(super) cols: usize,
}

fn real(v: &Value) -> Option<f64> {
    match v {
        Value::Real(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// The row is for different audio now (cues.bars_get's length check).
fn other_audio(p: &str, dur: f64) -> bool {
    tags::audio_length(Path::new(p)).is_some_and(|l| (l - dur).abs() > 0.25)
}

/// cues.bars_get(p, bpm, grid_ms). Err: what Python raised.
pub(super) fn bars_get(p: &str, bpm: f64, grid_ms: f64) -> Result<Option<Bars>, PyErr> {
    let k = grids::sha1(&format!("{p}|{}{}", grid_key(bpm, grid_ms), grids::offset_key(p)?));
    let rows = grids::with_bars_db(|c| c.query("SELECT duration, starts, feats FROM bars WHERE k=?", &[Value::Text(k.clone())]))?;
    let Some(r) = rows.into_iter().next() else { return Ok(None) };
    let dur = real(&r[0]).ok_or("TypeError: unsupported operand type(s) for -")?;
    if other_audio(p, dur) {
        return Ok(None);
    }
    let (Value::Blob(sb), Value::Blob(fb)) = (&r[1], &r[2]) else { return Err("TypeError: a bytes-like object is required".into()) };
    if sb.len() % 8 != 0 || fb.len() % 4 != 0 {
        return Err("ValueError: buffer size must be a multiple of element size".into());
    }
    let starts: Vec<f64> = sb.as_chunks::<8>().0.iter().map(|b| f64::from_le_bytes(*b)).collect();
    let f: Vec<f32> = fb.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let nb = starts.len();
    if nb == 0 || !f.len().is_multiple_of(nb) {
        return Err(format!("ValueError: cannot reshape array of size {} into shape ({nb},newaxis)", f.len()));
    }
    Ok(Some(Bars { cols: f.len() / nb, starts, f }))
}

/// cues.wave_get(p): the overview's bytes (slices × 5) and the length in seconds.
fn wave_get(p: &str) -> Result<Option<(Vec<u8>, f64)>, PyErr> {
    let k = grids::sha1(&format!("{p}|{WAVE_VERSION}{}", grids::offset_key(p)?));
    let rows = grids::with_bars_db(|c| c.query("SELECT duration, data FROM wave WHERE k=?", &[Value::Text(k.clone())]))?;
    let Some(r) = rows.into_iter().next() else { return Ok(None) };
    let dur = real(&r[0]).ok_or("TypeError: unsupported operand type(s) for -")?;
    if other_audio(p, dur) {
        return Ok(None);
    }
    let Value::Blob(d) = &r[1] else { return Err("TypeError: a bytes-like object is required".into()) };
    if d.len() % 5 != 0 {
        return Err(format!("ValueError: cannot reshape array of size {} into shape (5)", d.len()));
    }
    Ok(Some((d.clone(), dur)))
}

/// cues._on_traktor_time and _spectra's decoding: the mono 44.1 kHz signal shifted onto Traktor's timeline.
pub(super) fn traktor_time(p: &str) -> Result<Vec<f32>, PyErr> {
    let (mono, sr) = crate::media::mono_native(Path::new(p))?;
    if sr == 0.0 || mono.is_empty() {
        // FFmpeg opened it but found no audio (a junk .flac): no rate for Traktor's time
        return Err(format!("ValueError: can't open {p}: no audio in it"));
    }
    let x = crate::media::to44(mono, sr)?;
    let n = np::py_round_int(grids::audio_offset(p)? as f64 * cb::SR as f64 / sr);
    Ok(match n {
        n if n > 0 => {
            let mut y = vec![0f32; n as usize];
            y.extend_from_slice(&x);
            y
        }
        n if n < 0 => x[(-n as usize).min(x.len())..].to_vec(),
        _ => x,
    })
}

/// cues.bars(p, bpm, grid_ms): measured once per grid; the waveform overview kept at the same time.
pub(super) fn bars(p: &str, bpm: f64, grid_ms: f64) -> Result<Bars, PyErr> {
    if let Some(hit) = bars_get(p, bpm, grid_ms)?
        && wave_get(p)?.is_some()
    {
        return Ok(hit);
    }
    let x = traktor_time(p)?;
    let sp = cb::spectra(&x)?;
    let (starts, f) = cb::bars_from_spectra(&sp, bpm, grid_ms);
    let off = grids::offset_key(p)?;
    let k = grids::sha1(&format!("{p}|{}{off}", grid_key(bpm, grid_ms)));
    let wk = grids::sha1(&format!("{p}|{WAVE_VERSION}{off}"));
    let sb: Vec<u8> = starts.iter().flat_map(|s| s.to_le_bytes()).collect();
    let fb: Vec<u8> = f.iter().flat_map(|s| s.to_le_bytes()).collect();
    let wb: Vec<u8> = sp.wave.iter().flatten().copied().collect();
    grids::with_bars_db(|c| {
        c.execute("INSERT OR REPLACE INTO bars VALUES (?,?,?,?,?,?)",
                  &[Value::Text(k), Value::Text(p.into()), Value::Text(grid_key(bpm, grid_ms)), Value::Real(sp.dur), Value::Blob(sb), Value::Blob(fb)])?;
        c.execute("INSERT OR REPLACE INTO wave VALUES (?,?,?,?)", &[Value::Text(wk), Value::Text(p.into()), Value::Real(sp.dur), Value::Blob(wb)])
    })?;
    Ok(Bars { starts, f, cols: cb::COLS })
}

/// cues.forget_track(p): drop a track's measured bars and waveform so the next look measures it again.
pub(super) fn forget_track(p: &str) -> Result<(), PyErr> {
    grids::with_bars_db(|c| {
        c.execute("DELETE FROM bars WHERE path=?", &[Value::Text(p.into())])?;
        c.execute("DELETE FROM wave WHERE path=?", &[Value::Text(p.into())])
    })
}

/// A worker's job (DJTA_WORKER=cues): [path, bpm, grid_ms] → {path} or {path, error}, as _measure_one.
pub fn job(j: &Json) -> Json {
    let Json::List(l) = j else { return Json::Null };
    let p = match l.first() { Some(Json::Str(p)) => p.clone(), _ => String::new() };
    let mut out = vec![("path".to_string(), Json::Str(p.clone()))];
    match (grids::num(l.get(1)), grids::num(l.get(2))) {
        (Some(b), Some(g)) => {
            if let Err(e) = bars(&crate::py_path(&p), b, g) {
                out.push(("error".into(), Json::Str(e)));
            }
        }
        _ => out.push(("error".into(), Json::Str("TypeError: a number is required".into()))),
    }
    Json::Object(out)
}

fn name(p: &str) -> String {
    library::write::path_name(p).to_string()
}

/// cues.measure(jobs, workers): every (path, bpm, grid_ms) with its bars cached (parallel, resumable).
fn measure(jobs: &[(String, f64, f64)], workers: Option<i64>) -> Result<Vec<(String, Json)>, Error> {
    let mut todo: Vec<Json> = vec![];
    for (p, bpm, g) in jobs {
        let pp = crate::py_path(p);
        if Path::new(&pp).exists() && (bars_get(&pp, *bpm, *g).map_err(py)?.is_none() || wave_get(&pp).map_err(py)?.is_none()) {
            todo.push(Json::List(vec![Json::Str(p.clone()), Json::Float(*bpm), Json::Float(*g)]));
        }
    }
    if todo.is_empty() {
        return Ok(vec![("measured".into(), Json::Int(0))]);
    }
    let n = todo.len();
    let cpus = std::thread::available_parallelism().map_or(4, |c| c.get()) as i64;
    let w = match workers { Some(w) if w != 0 => w, _ => (cpus / 2).clamp(1, 5) };
    let w = w.min(n as i64).max(1) as usize;
    host::log(&format!("Listening for phrases: {n} tracks, {w} workers. Runs once per beat grid; Ctrl-C is safe, run again to continue."));
    let t0 = std::time::Instant::now();
    let mut done = 0usize;
    let mut errors: Vec<String> = vec![];
    crate::workers::catch_ctrl_c();
    let finished = crate::workers::imap_unordered("cues", &todo, w, |r| -> Result<(), Error> {
        done += 1;
        let p = match field(&r, "path") { Some(Json::Str(p)) => p.clone(), _ => String::new() };
        if let Some(Json::Str(e)) = field(&r, "error") {
            errors.push(format!("{}: {e}", name(&crate::py_path(&p))));
        }
        let rate = done as f64 / t0.elapsed().as_secs_f64().max(1e-6);
        host::log(&format!("  [{done}/{n}  ~{} left] listening: {}", analysis::fmt_time((n - done) as f64 / rate), name(&crate::py_path(&p))));
        Ok(())
    })?;
    if !finished {
        host::exit_interrupted();
    }
    let strs = |v: Vec<String>| Json::List(v.into_iter().map(Json::Str).collect());
    Ok(vec![
        ("measured".into(), Json::Int(done as i64)),
        ("errors".into(), strs(errors.into_iter().take(20).collect())),
        ("minutes".into(), Json::Float(np::py_round(t0.elapsed().as_secs_f64() / 60.0, 1))),
    ])
}

/// cues.scan(nml, workers, rescan)
fn scan(nml: Option<&str>, workers: Option<i64>, rescan: bool) -> Result<Json, Error> {
    let jobs: Vec<(String, f64, f64)> = one_path_each(&cue_grids(nml)?).into_iter().map(|(p, d)| (p, d.bpm, d.grid_ms)).collect();
    if rescan {
        grids::with_bars_db(|c| c.execute("DELETE FROM bars", &[])).map_err(py)?;
    }
    let mut out = measure(&jobs, workers)?;
    out.push(("tracks_with_grid".into(), Json::Int(jobs.len() as i64)));
    Ok(Json::Object(out))
}

// ---- the models -------------------------------------------------------------------------------------------------

/// cues.model_mode() and cues.has_starter() (the web page's correction counts key on them).
pub(super) fn mode_and_starter() -> Result<(String, Option<PathBuf>), Error> {
    let b = Bundles::read()?;
    Ok((b.mode()?, crate::native::bundle::saved(&host::resources().join("starter/cues.joblib"))?))
}

/// cues.model(): your cue model's bundle, else the starter's.
pub(super) fn model_json() -> Result<Option<Json>, Error> {
    Ok(Bundles::read()?.model().cloned())
}

/// The bundles as cues.py reads them: yours (MODEL), the starter's, and model() (yours, else the starter's).
struct Bundles {
    own: Option<Json>,
    starter_raw: Option<Json>,
}

impl Bundles {
    fn read() -> Result<Bundles, Error> {
        let own = load(&host::home().join("my_cues.json"))?;
        let starter_raw = load(&host::resources().join("starter/cues.joblib"))?;
        Ok(Bundles { own, starter_raw })
    }

    /// cues.starter_model(): the starter if its bars are measured as now.
    fn starter(&self) -> Option<&Json> {
        self.starter_raw.as_ref().filter(|b| jkey(b, "version").is_none_or(|v| *v == Json::Str("bars-3".into())))
    }

    /// cues.model(): yours, else the starter.
    fn model(&self) -> Option<&Json> {
        self.own.as_ref().or(self.starter_raw.as_ref())
    }

    /// analysis.switch_mode("cue_model_mode", own, starter_ok)
    fn mode(&self) -> Result<String, Error> {
        switch_mode(self.own.as_ref(), self.starter().is_some(), || setting(SETTING))
    }
}

/// cues.mode_status() / cues.set_mode(mode)
pub(super) fn switch(use_: Option<&str>) -> Result<Json, Error> {
    let b = Bundles::read()?;
    if let Some(mode) = use_ {
        if !MODEL_MODES.contains(&mode) && mode != "auto" {
            return Err(Error::Py("ValueError: mode must be one of starter, both, mine or auto".into()));
        }
        if mode != "starter" && b.own.is_none() {
            return tk::exit("Learn your cue points first (Setup tab); until then the starter is used.");
        }
        if (mode == "starter" || mode == "both") && b.starter().is_none() {
            return tk::exit("No starter cue points model in this copy of the app; only yours can be used.");
        }
        let v = if mode == "auto" { None } else { Some(Json::Str(mode.into())) };
        store::settings::save(&tk::settings(), SETTING, v).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
    }
    switch_status(b.own.as_ref(), b.starter(), SETTING, &b.mode()?)
}

/// A bundle ready to predict: its models and the values suggest reads.
struct Ready {
    b: Json,
    cue: ml::Model,
    loop_: Option<ml::Model>,
    length: Option<(ml::Model, Vec<Json>)>,
}

impl Ready {
    fn new(b: &Json) -> Result<Ready, Error> {
        let cue = model_of(b, "cue_model")?.ok_or(Error::Unsupported("KeyError: cue_model".into()))?.0;
        Ok(Ready { b: b.clone(), cue, loop_: model_of(b, "loop_model")?.map(|m| m.0), length: model_of(b, "length_model")? })
    }
    fn num(&self, k: &str) -> Result<f64, Error> {
        jkey(&self.b, k).and_then(jnum).map_or_else(bad_value, Ok)
    }
}

/// cues.active(): the model whose settings and scores of your cues are used, the starter to mix in, your share,
/// and the switch as it applies.
pub(super) struct Active {
    b: Ready,
    mix: Option<Ready>,
    w: f64,
    mode: String,
}

/// cues.active(); None: no model yet.
pub(super) fn active() -> Result<Option<Active>, Error> {
    let bs = Bundles::read()?;
    let mode = bs.mode()?;
    let (b, mix, w) = if mode == "starter" {
        (bs.starter().or(bs.model()), None, 1.0)
    } else {
        let own = bs.own.as_ref();
        let both = mode == "both";
        (own, if both { bs.starter() } else { None }, if both { switch_weight(own.unwrap())? } else { 1.0 })
    };
    let Some(b) = b else { return Ok(None) };
    Ok(Some(Active { b: Ready::new(b)?, mix: mix.map(Ready::new).transpose()?, w, mode }))
}

/// cues.scores(mine, starter, w, X) from the models' per-bar scores: Both mixes yours (share w) with the starter's,
/// cue and loop each; a loop model only one of them has scores alone.
fn scores(pc: Vec<f64>, pl: Option<Vec<f64>>, starter: Option<(Vec<f64>, Option<Vec<f64>>)>, w: f64) -> (Vec<f64>, Option<Vec<f64>>) {
    let Some((sc, sl)) = starter else { return (pc, pl) };
    let mix = |a: &[f64], b: &[f64]| -> Vec<f64> { a.iter().zip(b).map(|(p, q)| w * p + (1.0 - w) * q).collect() };
    let pl = match (pl, sl) {
        (None, sl) => sl,
        (pl, None) => pl,
        (Some(p), Some(q)) => Some(mix(&p, &q)),
    };
    (mix(&pc, &sc), pl)
}

fn proba1(m: &ml::Model, x: &[f64], rows: usize) -> Result<Vec<f64>, Error> {
    let p = m.predict_proba(x, rows).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
    let k = p.len() / rows.max(1);
    Ok((0..rows).map(|i| p[i * k + 1]).collect())
}

// ---- suggestions ------------------------------------------------------------------------------------------------

fn r2(x: f64) -> Json {
    Json::Float(np::py_round(x, 2))
}

fn r3(x: f64) -> Json {
    Json::Float(np::py_round(x, 3))
}

fn clock(s: f64) -> Result<Json, Error> {
    Ok(Json::Str(library::cues::clock(s)?))
}

fn opt_str(s: &Option<String>) -> Json {
    s.as_ref().map_or(Json::Null, |s| Json::Str(s.clone()))
}

/// cues._own_bars: (cue, nearest bar, distance in beats).
fn own_bars<'a>(starts: &[f64], bpm: f64, own: &'a [rbsync::TkCue]) -> Vec<(&'a rbsync::TkCue, usize, f64)> {
    let beat = 60.0 / bpm;
    own.iter().map(|c| {
        let t = c.0 / 1000.0;
        let i = cb::argmin(&starts.iter().map(|s| (s - t).abs()).collect::<Vec<_>>());
        (c, i, (starts[i] - t).abs() / beat)
    }).collect()
}

/// Python's (a - b) % m for ints.
fn pmod(a: i64, m: i64) -> i64 {
    a.rem_euclid(m)
}

/// cues.corrections(starts, bpm, own, p, zero, thr)
fn corrections(starts: &[f64], bpm: f64, own: &[rbsync::TkCue], p: &[f64], zero: usize, thr: f64) -> Result<Vec<Json>, Error> {
    let mine = own_bars(starts, bpm, own);
    let mut out = vec![];
    for &(c, i, dist) in &mine {
        if c.1 {
            continue;
        }
        let (lo, hi) = (i.saturating_sub(2), (i + 3).min(p.len()));
        let j = lo + cb::argmax(&p[lo..hi]);
        let here = if dist <= 1.01 { p[i] } else { 0.0 };
        let taken = mine.iter().any(|&(_, k, _)| k == j && k != i);
        if (j != i || dist > 1.01) && !taken && p[j] >= thr && p[j] - here >= 0.2 {
            out.push(Json::Object(vec![
                ("hotcue".into(), Json::Int(c.2)),
                ("name".into(), opt_str(&c.3)),
                ("from_ms".into(), Json::Float(c.0)),
                ("to_ms".into(), r3(starts[j] * 1000.0)),
                ("from_bar".into(), Json::Int(i as i64 - zero as i64 + 1)),
                ("to_bar".into(), Json::Int(j as i64 - zero as i64 + 1)),
                ("to_time".into(), clock(starts[j])?),
                ("score_here".into(), r2(here)),
                ("score_there".into(), r2(p[j])),
                ("phrase_grid".into(), Json::Bool(pmod(j as i64 - zero as i64, 8) == 0)),
            ]));
        }
    }
    Ok(out)
}

/// cues.alternatives(starts, bpm, mine, cues, p, zero, floor)
fn alternatives(starts: &[f64], bpm: f64, mine: &[(&rbsync::TkCue, usize, f64)], cues: &[(usize, String)], p: &[f64], zero: usize, floor: f64)
    -> Result<Vec<Json>, Error> {
    let mut out = vec![];
    for &(c, i, dist) in mine {
        if c.1 {
            continue;
        }
        let mut set: Vec<usize> = (i.saturating_sub(4)..(i + 5).min(starts.len())).filter(|&j| p[j] >= floor || j.abs_diff(i) == 1).collect();
        set.extend(cues.iter().map(|q| q.0));
        let off = (starts[i] - c.0 / 1000.0).abs() / (60.0 / bpm) > 0.05;
        if off {
            set.push(i);
        }
        set.retain(|&j| !mine.iter().any(|&(_, k, _)| k == j && k != i));
        set.sort_unstable();
        set.dedup();
        let mut opts = vec![];
        for j in set {
            if j == i && !off {
                continue;
            }
            let mut o = vec![
                ("to_ms".to_string(), r3(starts[j] * 1000.0)),
                ("to_bar".into(), Json::Int(j as i64 - zero as i64 + 1)),
                ("to_time".into(), clock(starts[j])?),
                ("score".into(), r2(p[j])),
                ("phrase_grid".into(), Json::Bool(pmod(j as i64 - zero as i64, 8) == 0)),
            ];
            if let Some(q) = cues.iter().rev().find(|q| q.0 == j) {
                o.push(("name".into(), Json::Str(q.1.clone())));
            }
            opts.push(Json::Object(o));
        }
        if !opts.is_empty() {
            out.push(Json::Object(vec![
                ("hotcue".into(), Json::Int(c.2)),
                ("name".into(), opt_str(&c.3)),
                ("from_ms".into(), Json::Float(c.0)),
                ("from_bar".into(), Json::Int(i as i64 - zero as i64 + 1)),
                ("score_here".into(), r2(if dist <= 1.01 { p[i] } else { 0.0 })),
                ("options".into(), Json::List(opts)),
            ]));
        }
    }
    Ok(out)
}

use super::parts::parts_available;

/// cues._parts_shares(m) with the label (_parts_label); None for a measurement this can't read.
fn parts_of(m: &Json) -> Result<Json, Error> {
    let list = |v: Option<&Json>| -> Result<Vec<f64>, Error> {
        match v {
            Some(Json::List(l)) => l.iter().map(|x| jnum(x).map_or_else(bad_value, Ok)).collect(),
            _ => bad_value(),
        }
    };
    let share = |xs: &[f64], t: f64| -> f64 { np::py_round(xs.iter().filter(|x| **x > t).count() as f64 / xs.len() as f64, 3) };
    let Some(Json::Object(db)) = jkey(m, "db") else { return bad_value() };
    let mut sh: Vec<(String, f64)> = vec![];
    for (k, v) in db {
        let xs = list(Some(v))?;
        match sh.iter_mut().find(|(n, _)| n == k) {
            Some(s) => s.1 = share(&xs, PART_DB),
            None => sh.push((k.clone(), share(&xs, PART_DB))),
        }
    }
    let synth = db.iter().rev().find(|(k, _)| k == "synth").map(|(_, v)| v);
    let bg = share(&list(synth)?, PART_BG_DB);
    sh.push(("synth_bg".into(), bg));
    let (kd, kp) = (list(jkey(m, "kick_db"))?, list(jkey(m, "kick_pulse"))?);
    if kd.len() != kp.len() {
        return shape(); // numpy can't broadcast them
    }
    let kick = np::py_round(kd.iter().zip(&kp).filter(|(d, p)| **d > KICK_STEM_DB && **p > 0.0).count() as f64 / kd.len() as f64, 3);
    sh.push(("kick".into(), kick));
    let g = |k: &str| sh.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
    let (Some(voc), Some(syn), Some(bass), Some(drums)) = (g("vocals"), g("synth"), g("bass"), g("drums")) else { return bad_value() };
    let mut tags: Vec<String> = vec![];
    if voc >= 0.5 {
        tags.push("vocals".into());
    } else if voc >= 0.125 {
        tags.push("vocal bits".into());
    }
    if syn >= 0.5 {
        tags.push("synth".into());
    } else if bg >= 0.5 {
        tags.push("background synth".into());
    }
    if !tags.is_empty() && bass < 0.5 {
        tags.push("no bass".into());
    }
    let rest: Vec<&str> = [("drums", drums), ("bass", bass)].iter().filter(|(_, v)| *v >= 0.5).map(|(k, _)| *k).collect();
    if tags.is_empty() && !rest.is_empty() {
        tags.push(format!("{} only", rest.join(" + ")));
    }
    let mut o: Vec<(String, Json)> = sh.into_iter().map(|(k, v)| (k, Json::Float(v))).collect();
    o.push(("label".into(), Json::Str(tags.join(" · "))));
    Ok(Json::Object(o))
}

/// cues.parts_cached(p, ideas): {idea ms: its cached measurements}.
fn parts_cached(p: &str, ideas: &[(f64, f64)]) -> Result<Vec<Option<Json>>, Error> {
    let keys: Vec<String> = ideas.iter().map(|(ms, len)| grids::sha1(&format!("{p}|{ms:.0}|{len:.0}|{PARTS_VERSION}"))).collect();
    let rows = grids::with_cache_db(|c| {
        c.execute("CREATE TABLE IF NOT EXISTS parts (k TEXT PRIMARY KEY, path TEXT, data TEXT)", &[])?;
        let mut out = vec![];
        for k in &keys {
            out.push(c.query("SELECT data FROM parts WHERE k=?", &[Value::Text(k.clone())])?.into_iter().next());
        }
        Ok(out)
    }).map_err(py)?;
    let mut got: Vec<(f64, Json)> = vec![];
    for ((ms, _), r) in ideas.iter().zip(rows) {
        if let Some(r) = r {
            let Value::Text(d) = &r[0] else { return bad_value() };
            let j = crate::fail::loads(d)?;
            match got.iter_mut().find(|(m, _)| m == ms) {
                Some(g) => g.1 = j,
                None => got.push((*ms, j)),
            }
        }
    }
    ideas.iter().map(|(ms, _)| got.iter().find(|(m, _)| m == ms).map(|(_, j)| parts_of(j)).transpose()).collect()
}

/// cues.store_parts(p, l, m): an idea's measurements in cache.db's parts table.
fn store_parts(p: &str, ms: f64, len_ms: f64, m: &Json) -> Result<(), Error> {
    let k = grids::sha1(&format!("{p}|{ms:.0}|{len_ms:.0}|{PARTS_VERSION}"));
    grids::with_cache_db(|c| {
        c.execute("CREATE TABLE IF NOT EXISTS parts (k TEXT PRIMARY KEY, path TEXT, data TEXT)", &[])?;
        c.execute("INSERT OR REPLACE INTO parts VALUES (?,?,?)", &[Value::Text(k), Value::Text(p.into()), Value::Text(pyjson::dumps(m))])?;
        Ok(())
    }).map_err(py)
}

/// web.loop_parts(path): the track's loop ideas with what plays in each, separated now where not cached (each idea
/// stored as it's done); the web page's /api/cues/parts (webmedia.rs), and the native gate's DJTA_LOOP_PARTS. cancel:
/// stops before the next idea (Cancelled); the ones done so far stay stored.
pub(super) fn loop_parts(a: &Active, path: &str, bpm: f64, grid_ms: f64, cancel: &dyn Fn() -> bool) -> Result<Json, Error> {
    let s = suggest(a, path, bpm, grid_ms, false, &[])?;
    let ideas: Vec<(f64, f64)> = match field(&s, "loop_ideas") {
        Some(Json::List(l)) => l.iter().map(|o| (field(o, "ms").and_then(jnum).unwrap_or(f64::NAN), field(o, "len_ms").and_then(jnum).unwrap_or(f64::NAN))).collect(),
        _ => vec![],
    };
    let pp = crate::py_path(path);
    let todo: Vec<(f64, f64)> = if parts_available() {
        let got = parts_cached(&pp, &ideas)?;
        let have: Vec<f64> = ideas.iter().zip(&got).filter(|(_, g)| g.is_some()).map(|(i, _)| i.0).collect();
        ideas.iter().copied().filter(|i| !have.contains(&i.0)).collect()
    } else {
        vec![]
    };
    super::parts::separate_parts(&pp, &todo, bpm, cancel, &mut |n, m| store_parts(&pp, todo[n].0, todo[n].1, &m))?;
    let s = suggest(a, path, bpm, grid_ms, false, &[])?;
    Ok(Json::Object(vec![("loop_ideas".into(), field(&s, "loop_ideas").cloned().unwrap_or(Json::List(vec![])))]))
}

/// cues.ignored(path): the corrections you chose to ignore.
fn ignored(path: &str) -> Result<Vec<(i64, f64, f64)>, Error> {
    let mut con = db()?;
    cue_tables(&mut con)?;
    let rows = con.query("SELECT hotcue, from_ms, to_ms FROM cue_ignore WHERE path=?", &[Value::Text(path.into())]).map_err(sql)?;
    con.commit().map_err(sql)?;
    rows.iter().map(|r| match (&r[0], real(&r[1]), real(&r[2])) {
        (Value::Int(h), Some(a), Some(b)) => Ok((*h, a, b)),
        _ => bad_value(),
    }).collect()
}

/// cues.suggest(path, bpm, grid_ms, measure_if_needed, own): the full answer the web page gets.
pub(super) fn suggest(a: &Active, path: &str, bpm: f64, grid_ms: f64, measure_if_needed: bool, own: &[rbsync::TkCue]) -> Result<Json, Error> {
    let starter_only = truthy_key(&a.b.b, "starter");
    let pp = crate::py_path(path);
    let hit = if measure_if_needed { Some(bars(&pp, bpm, grid_ms).map_err(py)?) } else { bars_get(&pp, bpm, grid_ms).map_err(py)? };
    let Some(bs) = hit else {
        return tk::exit("This track hasn't been listened to for phrases yet. Run: uv run dj-track-analyzer cues scan");
    };
    let starts = &bs.starts;
    let nb = starts.len();
    if bs.cols < 3 || (bs.cols != cb::COLS) {
        return shape(); // bars of another shape: numpy's own errors
    }
    let fm = cb::Fm { f: &bs.f, nb, cols: bs.cols };
    let s = cb::similarity(&fm);
    let (x, ncol, info) = cb::features(starts, &fm, &s, grid_ms, grids::kick_on);
    let _ = ncol;
    let pc = proba1(&a.b.cue, &x, nb)?;
    let pl = a.b.loop_.as_ref().map(|m| proba1(m, &x, nb)).transpose()?;
    let starter = match &a.mix {
        Some(mix) => Some((proba1(&mix.cue, &x, nb)?, mix.loop_.as_ref().map(|m| proba1(m, &x, nb)).transpose()?)),
        None => None,
    };
    let (pc, pl) = scores(pc, pl, starter, a.w);
    let max_cues = a.b.num("max_cues")?;
    let thr = a.b.num("threshold")?;
    let picks = cb::pick(&pc, max_cues.max(0.0) as usize, thr);
    let mine = own_bars(starts, bpm, own);
    let nm = |i: usize, first: bool| cb::name(i, first, &info.loud, &info.kick_on, nb, &info.bass_on);
    let cue_json = |i: usize, name: &str| -> Result<Vec<(String, Json)>, Error> {
        Ok(vec![
            ("bar".into(), Json::Int(i as i64)),
            ("ms".into(), r3(starts[i] * 1000.0)),
            ("time".into(), clock(starts[i])?),
            ("name".into(), Json::Str(name.into())),
            ("score".into(), r2(pc[i])),
        ])
    };
    let names: Vec<(usize, String)> = picks.iter().enumerate().map(|(n, &i)| (i, nm(i, n == 0).to_string())).collect();
    let mut cues: Vec<Vec<(String, Json)>> = names.iter().map(|(i, n)| cue_json(*i, n)).collect::<Result<_, _>>()?;
    let held: Vec<usize> = mine.iter().map(|m| m.1).collect();
    let mut more: Vec<usize> = vec![];
    for i in cb::argsort(&pc.iter().map(|v| -v).collect::<Vec<_>>()) {
        if more.len() >= 6 {
            break;
        }
        if held.iter().all(|&j| i.abs_diff(j) >= 2) && picks.iter().chain(&more).all(|&j| i.abs_diff(j) >= 4) {
            more.push(i);
        }
    }
    let first = picks.iter().chain(&held).chain(&more).min().copied();
    more.sort_unstable();
    let more_json: Vec<Json> = more.iter().map(|&i| cue_json(i, nm(i, Some(i) == first)).map(Json::Object)).collect::<Result<_, _>>()?;
    let zero = cb::argmin(&starts.iter().map(|s| (s - grid_ms / 1000.0).abs()).collect::<Vec<_>>());
    let mut moved: Vec<(&rbsync::TkCue, usize, f64, usize, Json, Json)> = vec![];
    for (q, (bar, _)) in cues.iter_mut().zip(&names) {
        let bar = *bar;
        let Some(&(c, j, dist)) = mine.iter().fold(None, |best: Option<&(&rbsync::TkCue, usize, f64)>, m| match best {
            Some(b) if b.1.abs_diff(bar) <= m.1.abs_diff(bar) => Some(b),
            _ => Some(m),
        }) else { continue };
        if j.abs_diff(bar) > 2 {
            continue;
        }
        if c.1 {
            if j.abs_diff(bar) <= 1 {
                q.push(("at_your_loop".into(), Json::Bool(true)));
            }
            continue;
        }
        if j == bar && dist <= 1.01 {
            q.push(("matches".into(), Json::Int(c.2)));
        } else if !starter_only && !mine.iter().any(|m| m.1 == bar) {
            q.push(("moves".into(), Json::Int(c.2)));
            let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or(Json::Null);
            moved.push((c, j, dist, bar, get("ms"), get("time")));
        }
    }
    let oof = jkey(&a.b.b, "oof").and_then(|o| jkey(o, path));
    let fair: Option<Vec<f64>> = match oof {
        Some(o) => {
            let grid = jkey(o, "grid");
            let p = match jkey(o, "p").map(plain).transpose()? {
                Some(Json::List(l)) => Some(l.iter().map(|v| jnum(v).map_or_else(bad_value, Ok)).collect::<Result<Vec<f64>, Error>>()?),
                _ => return bad_value(),
            };
            match p {
                Some(p) if grid == Some(&Json::Str(grid_key(bpm, grid_ms))) && p.len() == nb => Some(p),
                _ => None,
            }
        }
        None => Some(if a.mix.is_none() { pc.clone() } else { proba1(&a.b.cue, &x, nb)? }),
    };
    let fair = if starter_only { None } else { fair };
    let mut fixes = match &fair {
        Some(f) if !own.is_empty() => corrections(starts, bpm, own, f, zero, thr)?,
        _ => vec![],
    };
    for (c, j, dist, bar, ms, time) in moved {
        let to_bar = bar as i64 - zero as i64 + 1;
        if fixes.iter().any(|f| field(f, "hotcue") == Some(&Json::Int(c.2)) && field(f, "to_bar") == Some(&Json::Int(to_bar))) {
            continue;
        }
        let sc = fair.as_ref().unwrap_or(&pc);
        fixes.push(Json::Object(vec![
            ("hotcue".into(), Json::Int(c.2)),
            ("name".into(), opt_str(&c.3)),
            ("from_ms".into(), Json::Float(c.0)),
            ("to_ms".into(), ms),
            ("from_bar".into(), Json::Int(j as i64 - zero as i64 + 1)),
            ("to_bar".into(), Json::Int(to_bar)),
            ("to_time".into(), time),
            ("score_here".into(), r2(if dist <= 1.01 { sc[j] } else { 0.0 })),
            ("score_there".into(), r2(sc[bar])),
            ("phrase_grid".into(), Json::Bool(pmod(bar as i64 - zero as i64, 8) == 0)),
            ("suggested_as".into(), Json::Str(names.iter().find(|n| n.0 == bar).map(|n| n.1.clone()).unwrap_or_default())),
        ]));
    }
    let alts = alternatives(starts, bpm, &mine, &names, fair.as_ref().unwrap_or(&pc), zero, thr / 2.0)?;
    let mut ideas: Vec<Vec<(String, Json)>> = vec![];
    if let Some(pl) = &pl {
        let l = a.b.num("loop_bars")?;
        if l < 1.0 || l.fract() != 0.0 {
            return bad_value();
        }
        let l = l as usize;
        let align = match jkey(&a.b.b, "loop_align") { None => 1, Some(v) => jnum(v).map_or_else(bad_value, Ok)? as i64 };
        if align == 0 {
            return bad_value(); // ZeroDivisionError
        }
        let loud_raw = cb::loudness(&fm);
        let lp = cb::loopability(nb, &s, &loud_raw, l);
        let fin: Vec<f64> = lp.iter().copied().filter(|v| v.is_finite()).collect();
        let p90 = if fin.is_empty() { f64::NAN } else { cb::percentile_f64(&fin, 90.0) };
        let lmax = cb::max32(&loud_raw);
        for (i, why) in cb::loop_ideas(pl, &lp, &loud_raw, &info.kick_on, &picks, l, zero, align, 6, 2) {
            let level = (cb::mean32(&loud_raw[i..i + l]) - lmax) as f64;
            let k = cb::mean_bool(&info.kick_on[i..i + l]) > 0.5;
            let steady = !fin.is_empty() && lp[i] >= p90;
            ideas.push(vec![
                ("bar".into(), Json::Int(i as i64)),
                ("ms".into(), r3(starts[i] * 1000.0)),
                ("time".into(), clock(starts[i])?),
                ("bars".into(), Json::Int(l as i64)),
                ("len_ms".into(), r3(l as f64 * 4.0 * 60000.0 / bpm)),
                ("kind".into(), Json::Str(cb::kind(level, k, steady))),
                ("level_db".into(), r2(level)),
                ("steady".into(), Json::Bool(steady)),
                ("why".into(), Json::Str(why.into())),
                ("score".into(), r2(pl[i])),
            ]);
        }
        let get = |o: &[(String, Json)], k: &str| o.iter().find(|(n, _)| n == k).and_then(|(_, v)| jnum(v)).unwrap_or(f64::NAN);
        if !ideas.is_empty() {
            let keys: Vec<(f64, f64)> = ideas.iter().map(|o| (get(o, "ms"), get(o, "len_ms"))).collect();
            let parts = parts_cached(&pp, &keys)?;
            for (o, pt) in ideas.iter_mut().zip(parts) {
                let Some(pt) = pt else { continue };
                let kick = field(&pt, "kick").and_then(jnum).unwrap_or(0.0) >= 0.5;
                let steady = matches!(o.iter().find(|(n, _)| n == "steady"), Some((_, Json::Bool(true))));
                let mut kd = cb::kind(get(o, "level_db"), kick, steady);
                if let Some(Json::Str(lb)) = field(&pt, "label")
                    && !lb.is_empty()
                {
                    kd += &format!(" · {lb}");
                }
                o.push(("parts".into(), pt));
                if let Some(x) = o.iter_mut().find(|(n, _)| n == "kind") {
                    x.1 = Json::Str(kd);
                }
            }
        }
        if !ideas.is_empty()
            && let Some((m, classes)) = &a.b.length
        {
            let at: Vec<usize> = ideas.iter().map(|o| get(o, "bar") as usize).collect();
            let lf = cb::length_features(nb, &s, &loud_raw, &at, bpm);
            let guess = m.predict(&lf, at.len()).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
            for (o, g) in ideas.iter_mut().zip(guess) {
                let Some(c) = classes.get(g as usize).and_then(jnum) else { return bad_value() };
                let lv = c.trunc() as i64;
                if get(o, "bar") as i64 + lv <= nb as i64 {
                    o.push(("suggested_bars".into(), Json::Int(lv)));
                }
            }
        }
    }
    let wave = match wave_get(&pp).map_err(py)? {
        Some((d, secs)) => Json::Object(vec![
            ("slices".into(), Json::Int((d.len() / 5) as i64)),
            ("seconds".into(), r3(secs)),
            ("data".into(), Json::Str(b64(&d))),
        ]),
        None => Json::Null,
    };
    if !own.is_empty() {
        let ign = ignored(path)?;
        for f in fixes.iter_mut() {
            let n = |k: &str| field(f, k).and_then(jnum).unwrap_or(f64::NAN);
            let h = match field(f, "hotcue") { Some(Json::Int(h)) => *h, _ => i64::MIN };
            if ign.iter().any(|(gh, gf, gt)| *gh == h && (n("from_ms") - gf).abs() < 1.0 && (n("to_ms") - gt).abs() < 1.0)
                && let Json::Object(o) = f
            {
                o.push(("ignored".into(), Json::Bool(true)));
            }
        }
    }
    let pending = !ideas.is_empty() && parts_available() && ideas.iter().any(|o| !o.iter().any(|(n, _)| n == "parts"));
    let loop_ = ideas.first().map_or(Json::Null, |o| Json::Object(o.clone()));
    Ok(Json::Object(vec![
        ("loop_ideas".into(), Json::List(ideas.into_iter().map(Json::Object).collect())),
        ("parts_pending".into(), Json::Bool(pending)),
        ("corrections".into(), Json::List(fixes)),
        ("alternatives".into(), Json::List(alts)),
        ("wave".into(), wave),
        ("bpm".into(), Json::Float(bpm)),
        ("bar_seconds".into(), Json::Float(np::py_round(4.0 * 60.0 / bpm, 4))),
        ("first_bar_s".into(), Json::Float(np::py_round(starts[0], 4))),
        ("grid_bar".into(), Json::Int(zero as i64)),
        ("bars".into(), Json::Int(nb as i64)),
        ("cues".into(), Json::List(cues.into_iter().map(Json::Object).collect())),
        ("more_cues".into(), Json::List(more_json)),
        ("loop".into(), loop_),
        ("loudness".into(), Json::List(info.loud.iter().map(|v| Json::Float(np::py_round(*v as f64, 1))).collect())),
        ("kick".into(), Json::List(info.kick.iter().map(|v| Json::Float(np::py_round(*v as f64, 1))).collect())),
        ("trained_at".into(), jkey(&a.b.b, "trained_at").map(plain).transpose()?.ok_or(Error::Unsupported("KeyError: trained_at".into()))?),
        ("starter".into(), Json::Bool(starter_only)),
        ("model_mode".into(), Json::Str(a.mode.clone())),
    ]))
}

/// base64.b64encode(data).decode()
pub(super) fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { T[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// The whole suggest answer, written where DJTA_CUES_SUGGEST names (the native gate compares it with Python's).
fn dump_suggest(path: &str, s: &Json) {
    if let Ok(f) = std::env::var("DJTA_CUES_SUGGEST") {
        dump_to(&f, path, s);
    }
}

/// [path, s] as a JSON line appended to f.
fn dump_to(f: &str, path: &str, s: &Json) {
    use std::io::Write;
    if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
        let _ = writeln!(fh, "{}", pyjson::dumps(&Json::List(vec![Json::Str(path.into()), s.clone()])));
    }
}

/// cues.show(text, nml)
fn show(text: &str, nml: Option<&str>) -> Result<Json, Error> {
    let g = cue_grids(nml)?;
    let want = py_lower(text);
    let mut hits: Vec<String> = one_path_each(&g).into_iter().map(|(p, _)| p).filter(|p| py_lower(p).contains(&want)).collect();
    hits.sort();
    if hits.is_empty() {
        return tk::exit(format!("No track in Traktor with a beat grid has \"{text}\" in its path."));
    }
    if hits.len() > 1 {
        return tk::exit(format!("\"{text}\" matches {} tracks, e.g. {}; use more of the name.", hits.len(), name(&hits[0])));
    }
    let p = &hits[0];
    let d = lookup(&g, p).ok_or(Error::Unsupported("KeyError".into()))?.clone();
    let Some(a) = active()? else { return tk::exit("No cue model yet. Run: uv run dj-track-analyzer cues train") };
    let s = match suggest(&a, p, d.bpm, d.grid_ms, true, &d.cues) {
        // a file that can't be decoded: said plainly (as scan lists it), no traceback
        Err(Error::Py(m)) if ["ValueError: ", "OSError: ", "FileNotFoundError: ", "PermissionError: ", "IsADirectoryError: "]
            .iter().any(|k| m.starts_with(k)) => return tk::exit(format!("Couldn't listen to {}: {m}", name(p))),
        s => s?,
    };
    let s = match std::env::var("DJTA_LOOP_PARTS") {
        // the native gate: the web page's loop parts (separated and stored), then the answer with them
        Ok(f) => {
            let lp = loop_parts(&a, p, d.bpm, d.grid_ms, &|| false)?;
            dump_to(&f, p, &lp);
            suggest(&a, p, d.bpm, d.grid_ms, true, &d.cues)?
        }
        Err(_) => s,
    };
    dump_suggest(p, &s);
    let num = |k: &str| field(&s, k).and_then(jnum).unwrap_or(f64::NAN);
    let (bar_s, first) = (num("bar_seconds"), num("first_bar_s"));
    let mut yours = vec![];
    for c in &d.cues {
        let mut o = vec![
            ("time".to_string(), clock(c.0 / 1000.0)?),
            ("bar".into(), r2((c.0 / 1000.0 - first) / bar_s)),
            ("type".into(), Json::Str(if c.1 { "loop" } else { "cue" }.into())),
        ];
        if let Some(b) = c.4.filter(|b| *b != 0.0) {
            o.push(("bars".into(), Json::Float(b)));
        }
        o.push(("name".into(), opt_str(&c.3)));
        yours.push(Json::Object(o));
    }
    let take = |k: &str| field(&s, k).cloned().unwrap_or(Json::Null);
    Ok(Json::Object(vec![
        ("track".into(), Json::Str(name(p))),
        ("bpm".into(), Json::Float(d.bpm)),
        ("suggested".into(), take("cues")),
        ("suggested_loop".into(), take("loop")),
        ("yours".into(), Json::List(yours)),
        ("corrections".into(), take("corrections")),
    ]))
}

// ---- apply ------------------------------------------------------------------------------------------------------

/// cues._unticked(todo, g): for each track about to be written, the suggestions you didn't tick. `todo`: (path,
/// grid, plan's adds as ms) in the order given. A track whose suggestions can't be made (no bars yet) is left out.
pub(super) fn unticked(todo: &[(String, String, Vec<f64>)], g: &[(String, Rc<TkTrack>)]) -> Result<Vec<(Value, Json)>, Error> {
    let bs = Bundles::read()?;
    let starter_only = bs.mode()? == "starter";
    let a = active()?;
    let mut out = vec![];
    for (p, grid, adds) in todo {
        let Some(d) = lookup(g, p) else { continue };
        if !same_grid(grid, d.bpm, d.grid_ms) {
            continue;
        }
        let Some(a) = &a else { continue }; // "No cue model yet": SystemExit, skipped
        let s = match suggest(a, p, d.bpm, d.grid_ms, false, &d.cues) {
            Ok(s) => s,
            Err(Error::Py(m)) if ["SystemExit: ", "OSError: ", "FileNotFoundError: ", "PermissionError: ", "IsADirectoryError: "]
                .iter().any(|k| m.starts_with(k)) => continue,
            Err(Error::Io(_)) => continue,
            Err(e) => return Err(e),
        };
        let half = 2.0 * 60000.0 / d.bpm;
        let taken: Vec<f64> = adds.iter().copied().chain(d.cues.iter().map(|c| c.0)).collect();
        let mut sug: Vec<Json> = match field(&s, "cues") { Some(Json::List(l)) => l.clone(), _ => vec![] };
        if let Some(Json::Object(l)) = field(&s, "loop") {
            let mut l = l.clone();
            match l.iter_mut().find(|(k, _)| k == "type") {
                Some(t) => t.1 = Json::Str("loop".into()),
                None => l.push(("type".into(), Json::Str("loop".into()))),
            }
            sug.push(Json::Object(l));
        }
        let mut left = vec![];
        for c in &sug {
            let ms = field(c, "ms").and_then(jnum).unwrap_or(f64::NAN);
            if taken.iter().all(|t| (ms - t).abs() >= half) {
                left.push(Json::Object(vec![
                    ("ms".into(), field(c, "ms").cloned().unwrap_or(Json::Null)),
                    ("type".into(), field(c, "type").cloned().unwrap_or(Json::Str("cue".into()))),
                    ("name".into(), field(c, "name").cloned().unwrap_or(Json::Null)),
                    ("score".into(), field(c, "score").cloned().unwrap_or(Json::Null)),
                ]));
            }
        }
        let mut slots: Vec<i64> = d.held.iter().copied().filter(|h| *h != -1).collect();
        slots.sort_unstable();
        slots.dedup();
        out.push((Value::Text(p.clone()), Json::Object(vec![
            ("grid".into(), Json::Str(grid.clone())),
            ("free_slots".into(), Json::Int(8 - slots.len() as i64)),
            ("starter".into(), Json::Bool(starter_only)),
            ("unticked".into(), Json::List(left)),
            ("ticked".into(), Json::Int(adds.len() as i64)),
        ])));
    }
    Ok(out)
}

fn same_grid(key: &str, bpm: f64, grid_ms: f64) -> bool {
    let k = key.split_once('|').map_or(key, |(_, r)| r);
    k == format!("{bpm:.4}|{grid_ms:.3}")
}

/// Whether `_unticked` can run here (the models read natively), checked before a sync writes anything.
pub(super) fn models_ready() -> Result<(), Error> {
    if !crate::media::HAS_DECODER {
        return not_built("decoder (FFmpeg) or TensorFlow");
    }
    let _ = Bundles::read()?.mode()?;
    if let Some(a) = active()? {
        let _ = (a.b.num("max_cues")?, a.b.num("threshold")?);
    }
    Ok(())
}

/// cues.apply(nml, dry_run): sync's cues step with only the approvals not written yet.
pub(super) fn apply(nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    let rekordbox = tk::app()? == "rekordbox";
    if !rekordbox {
        let path = tk::find_collection(nml)?;
        tk::refuse_if_tempo_view(&path)?;
        tk::check_closed(dry, "these changes")?;
    }
    let mut con = db()?;
    cue_tables(&mut con)?;
    con.commit().map_err(sql)?;
    let (todo, _) = cue_todo(&mut con)?;
    drop(con);
    let todo: Vec<_> = todo.into_iter().filter(|(_, t)| !t.restore).collect();
    if todo.is_empty() {
        return tk::exit("Nothing approved yet: approve cues in the web page (uv run dj-track-analyzer web).");
    }
    if !dry {
        models_ready()?;
    }
    let out = if rekordbox { rbsync::cues_step(nml, dry, todo, &[], false)? } else { sync_cues(nml, dry, todo, &[], false)? };
    Ok(Json::Object(out))
}

#[path = "cuetrain.rs"]
pub(super) mod cuetrain;

/// cli.py's cues branch: cues.main(args): switch, train, scan, show and apply.
pub(super) fn cues(ns: &Namespace) -> R {
    let action = match get(ns, "action") { Json::Str(a) => a.clone(), _ => return internal() };
    let use_ = match get(ns, "use") { Json::Null => None, Json::Str(s) => Some(s.clone()), _ => return internal() };
    if use_.is_some() && action != "train" && action != "switch" {
        return tk::exit("--use goes with switch or train: uv run dj-track-analyzer cues switch --use starter|both|mine|auto");
    }
    if !crate::media::HAS_DECODER && action != "switch" {
        return not_built("decoder (FFmpeg) or TensorFlow");
    }
    let nml = match get(ns, "nml") { Json::Null => None, Json::Str(s) => Some(s.clone()), _ => return internal() };
    let out = match action.as_str() {
        "switch" => switch(use_.as_deref())?,
        "train" => {
            let workers = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
            cuetrain::train(nml.as_deref(), workers, use_.as_deref())?
        }
        "scan" => {
            let workers = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
            scan(nml.as_deref(), workers, truthy(ns, "rescan"))?
        }
        "apply" => apply(nml.as_deref(), truthy(ns, "dry_run"))?,
        _ => match get(ns, "track") {
            Json::Str(t) if !t.is_empty() => show(t, nml.as_deref())?,
            Json::Null | Json::Str(_) => return tk::exit("Which track? uv run dj-track-analyzer cues show \"part of the name\""),
            _ => return internal(),
        },
    };
    print_json(&out);
    Ok(Done::Code(ExitCode::SUCCESS))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Json {
        store::pyjson::loads(t).unwrap()
    }

    /// test_model_switches.py's old_starter_cue_features_are_not_mixed_in: a starter whose bars were measured another
    /// way isn't one to use, so yours applies whatever training measured.
    #[test]
    fn old_starter_cue_features_are_not_mixed_in() {
        let b = Bundles { own: Some(j(r#"{"trained_at": "t", "switch": {"auto": "both"}}"#)),
                          starter_raw: Some(j(r#"{"starter": true, "version": "bars-1", "trained_at": "s"}"#)) };
        assert!(b.starter().is_none());
        assert_eq!(switch_mode(b.own.as_ref(), b.starter().is_some(), || Ok(None)).unwrap(), "mine");
        let now = Bundles { starter_raw: Some(j(r#"{"starter": true, "version": "bars-3"}"#)), ..b };
        assert!(now.starter().is_some());
        assert_eq!(switch_mode(now.own.as_ref(), true, || Ok(None)).unwrap(), "both");
    }

    /// test_model_switches.py's both_mixes_cue_and_loop_scores_per_bar (Const: column 0 of X, scaled).
    #[test]
    fn both_mixes_cue_and_loop_scores_per_bar() {
        let x = [0.2, 0.8, 0.4];
        let half: Vec<f64> = x.iter().map(|v| v * 0.5).collect();
        let (pc, pl) = scores(x.to_vec(), None, Some((half, Some(x.to_vec()))), 0.5);
        for i in 0..3 {
            assert!((pc[i] - (0.5 * x[i] + 0.5 * 0.5 * x[i])).abs() < 1e-12);
        }
        assert_eq!(pl.unwrap(), x); // yours has no loop model: the starter's loop scores alone
        let (pc, pl) = scores(x.to_vec(), None, None, 1.0);
        assert!(pc == x && pl.is_none());
        let (_, pl) = scores(x.to_vec(), Some(vec![1.0; 3]), Some((x.to_vec(), Some(vec![0.0; 3]))), 0.25);
        assert_eq!(pl.unwrap(), [0.25; 3]);
    }
}
