//! colors.py's `colors switch / guessed / review / train` (docs/RUST.md stage 14-3b-2): the colour bundles (yours and
//! the starter, their models predicted by crates/ml), analysis.py's colour prediction (color_inputs, color_features,
//! color_position, predict_color, color_confidence, describe_position, the switch), refresh_predictions (its CSV too)
//! and tempo.refresh_all_views (each view's genres, colours, native positions, hype and spreadsheet), the switch, the
//! guessed colours, the review with its marks, kept list and questions, training (colortrain.rs), explain
//! (colorexplain.rs) and apply (colorapply.rs). Rekordbox chosen is Python's. A child of native.rs: its helpers are used as they are.

use super::bundle::*;
use super::*;
use analysis::np;
use std::collections::{HashMap, HashSet};

const SETTING: &str = "colour_model_mode";
const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];
const VOICE_FEATURES: [&str; 2] = ["vocals", "vocal_share"];
const INSTRUMENT_MODEL: &str = "mtg_jamendo_instrument-discogs-effnet-1";
const VOICE_MODEL: &str = "voice_instrumental-discogs-effnet-1";
const VIEW_STRETCH: &str = "r2c6cf";
const PSY_STYLES: [&str; 2] = ["Electronic---Psy-Trance", "Electronic---Goa Trance"];
const PSY_GATE: f64 = 1.5;
const NCOL: usize = 7;

#[path = "colortrain.rs"]
mod colortrain;
#[path = "colorexplain.rs"]
mod colorexplain;
#[path = "colorapply.rs"]
mod colorapply;
#[path = "colordeep.rs"]
mod colordeep;

/// --workers
fn workers(ns: &Namespace) -> Result<Option<i64>, Error> {
    match get(ns, "workers") { Json::Null => Ok(None), Json::Int(i) => Ok(Some(*i)), _ => internal() }
}

fn un<E: std::fmt::Debug>(e: E) -> Error {
    Error::Unsupported(format!("{e:?}"))
}

fn exit<T>(m: impl std::fmt::Display) -> Result<T, Error> {
    tk::exit(m)
}

fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Object(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn r(x: f64, n: usize) -> Json {
    Json::Float(np::py_round(x, n))
}

/// Path(p).name
fn file_name(p: &str) -> String {
    library::write::path_name(p).to_string()
}

/// analysis.FEATURE_SETS
fn feature_set(fs: &str) -> Option<&'static [&'static str]> {
    Some(match fs {
        "sound" => &["sound", "extras"],
        "styles" => &["styles", "extras"],
        "all" => &["sound", "styles", "extras"],
        "maest" => &["maest", "extras"],
        "maest+sound" => &["maest", "sound", "extras"],
        "instruments" => &["instruments", "extras"],
        "maest+instruments" => &["maest", "instruments", "extras"],
        "maest+sound+instruments" => &["maest", "sound", "instruments", "extras"],
        "maest+sound+descriptors" => &["maest", "sound", "extras", "instruments", "approach", "arc"],
        _ => return None,
    })
}

pub(super) const FEATURE_SETS: [&str; 9] = ["sound", "styles", "all", "maest", "maest+sound", "instruments", "maest+instruments",
                                            "maest+sound+instruments", "maest+sound+descriptors"];

// ---- the model files ----------------------------------------------------------------------------------------------

fn models_dir() -> PathBuf {
    host::home().join("models")
}

/// analysis._head_present(name)
fn head_present(name: &str) -> bool {
    models_dir().join(format!("{name}.pb")).exists() && models_dir().join(format!("{name}.json")).exists()
}

/// analysis.mood_heads_present()
pub(super) fn mood_heads_present() -> Vec<&'static str> {
    MOODS.iter().copied().filter(|m| head_present(&format!("mood_{m}-discogs-effnet-1"))).collect()
}

/// analysis.instrument_classes(): the tagger's names (none without its .json; an unreadable one is Python's).
fn instrument_classes() -> Result<Vec<String>, Error> {
    let js = models_dir().join(format!("{INSTRUMENT_MODEL}.json"));
    if !js.exists() {
        return Ok(vec![]);
    }
    let d = pyjson::loads(&std::fs::read_to_string(&js)?)
        .map_err(Error::Unsupported)?;
    match jkey(&d, "classes") {
        Some(Json::List(l)) => l.iter().map(|c| match c { Json::Str(s) => Ok(s.clone()), _ => bad_value() }).collect(),
        _ => bad_value(),
    }
}

/// analysis.instrument_features(): the instruments, then the vocals when their head is there.
pub(super) fn instrument_features() -> Result<Vec<String>, Error> {
    let mut v = instrument_classes()?;
    if head_present(VOICE_MODEL) {
        v.extend(VOICE_FEATURES.iter().map(|s| s.to_string()));
    }
    Ok(v)
}

fn voice() -> Vec<String> {
    VOICE_FEATURES.iter().map(|s| s.to_string()).collect()
}

// ---- the cache -------------------------------------------------------------------------------------------------

/// cache.db as analysis reads it: the normal one, or a tempo view's (its version, and lengths over its stretch).
pub(super) struct Cache {
    con: Option<Con>,
    path: PathBuf,
    version: String,
    stretch: Option<HashMap<String, f64>>,
}

/// One cache_get: (embedding mean, style activations mean) as float32.
type Emb = (Vec<f32>, Vec<f32>);

/// color_position's answer: (position, a class model's likeliest colour, how likely).
type Placed = (f64, Option<i64>, Option<f64>);

/// read_traktor_colors' answer: (collection, {path: COLOR}, coloured entries).
type Colours = (PathBuf, Vec<(String, i64)>, i64);

/// Recolourings: (path, (colour now, new colour)).
type Changes = Vec<(String, (i64, i64))>;

fn f32v(b: &[u8]) -> Result<Vec<f32>, Error> {
    if !b.len().is_multiple_of(4) {
        return shape();
    }
    Ok(b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect())
}

impl Cache {
    pub(super) fn normal() -> Cache {
        Cache { con: None, path: host::home().join("cache.db"), version: CACHE_VERSION.into(), stretch: None }
    }

    pub(super) fn view(bpm: f64, stretch: HashMap<String, f64>) -> Cache {
        Cache { con: None, path: view_home(bpm).join("cache.db"), version: view_version(bpm), stretch: Some(stretch) }
    }

    /// analysis.prune_cache(collection._missing_for_good, collection.sync_conflict) on this cache, committed: the
    /// rows dropped. The connection is closed after it (workers write to the cache next).
    pub(super) fn prune(&mut self) -> Result<usize, Error> {
        let platform = std::env::consts::OS.replace("macos", "darwin");
        let mut gone = |p: &str| library::collection::missing_for_good(p, &platform).map_err(|e| format!("{e:?}").into());
        let mut conflict = |p: &str| library::collection::sync_conflict(p, cfg!(windows)).map_err(|e| format!("{e:?}").into());
        let v = self.version.clone();
        let c = self.con()?;
        let n = store::prune(c, &v, &mut gone, &mut conflict).map_err(un)?;
        c.commit().map_err(sql)?;
        self.con = None;
        Ok(n)
    }

    /// tempo._forget_cached(paths): their emb and deep rows dropped, committed.
    pub(super) fn forget(&mut self, paths: &[String]) -> Result<(), Error> {
        let c = self.con()?;
        for t in ["emb", "deep"] {
            for p in paths {
                c.execute(&format!("DELETE FROM {t} WHERE path=?"), &[Value::Text(p.clone())]).map_err(sql)?;
            }
        }
        c.commit().map_err(sql)?;
        self.con = None;
        Ok(())
    }

    fn con(&mut self) -> Result<&mut Con, Error> {
        if self.con.is_none() {
            let mut c = Con::open(&self.path).map_err(sql)?;
            store::ensure_schema(&mut c, &self.version).map_err(un)?;
            self.con = Some(c);
        }
        Ok(self.con.as_mut().unwrap())
    }

    /// analysis._recover_length's closure for `p`
    fn length(&self, p: &str) -> impl FnMut() -> Result<Option<f64>, store::BoxError> + use<> {
        let s = self.stretch.as_ref().map(|m| m.get(p).copied().unwrap_or(1.0));
        let p = p.to_string();
        move || Ok(tags::audio_length(Path::new(&p)).map(|l| match s { Some(s) => l / s, None => l }))
    }

    /// analysis.cache_get(p)
    pub(super) fn emb(&mut self, p: &str) -> Result<Option<Emb>, Error> {
        let mut len = self.length(p);
        let v = self.version.clone();
        let Some((_d, e, s)) = store::emb_get(self.con()?, p, &v, &mut len).map_err(un)? else { return Ok(None) };
        Ok(Some((f32v(&e)?, f32v(&s)?)))
    }

    /// analysis.cache_put(p, duration, emb_mean, acts_mean), committed
    pub(super) fn put_emb(&mut self, p: &str, duration: f64, emb: &[f32], acts: &[f32]) -> Result<(), Error> {
        let v = self.version.clone();
        let b = |x: &[f32]| x.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        let con = self.con()?;
        store::emb_put(con, p, &v, duration, &b(emb), &b(acts)).map_err(un)?;
        con.commit().map_err(sql)
    }

    /// analysis.deep_put(p, maest, moods, instruments, extra, maest_styles), committed
    #[allow(dead_code)]
    pub(super) fn put_deep(&mut self, p: &str, maest: Option<&[u8]>, moods: &Json, instruments: Option<&Json>, extra: Option<&Json>,
                           maest_styles: Option<&[u8]>) -> Result<(), Error> {
        let v = self.version.clone();
        let con = self.con()?;
        store::deep_put(con, p, &v, maest, moods, instruments, extra, maest_styles).map_err(un)?;
        con.commit().map_err(sql)
    }

    /// analysis.deep_get(p)
    pub(super) fn deep(&mut self, p: &str) -> Result<Option<store::Deep>, Error> {
        let mut len = self.length(p);
        let v = self.version.clone();
        store::deep_get(self.con()?, p, &v, &mut len).map_err(un)
    }

    /// analysis.maest_cached(p)'s style scores
    fn maest_styles(&mut self, p: &str) -> Result<Option<Vec<f32>>, Error> {
        let mut len = self.length(p);
        let v = self.version.clone();
        match store::maest_get(self.con()?, p, &v, &mut len).map_err(un)? {
            Some((s, _)) => Ok(Some(f32v(&s)?)),
            None => Ok(None),
        }
    }
}

// ---- the inputs ---------------------------------------------------------------------------------------------------

/// The `info` color_inputs reads: bpm, lufs, loudness_range, key, key_strength, mood_<m> (any may be missing).
#[derive(Clone, Default)]
pub(super) struct Info {
    pub bpm: Option<f64>,
    pub lufs: Option<f64>,
    pub lr: Option<f64>,
    pub key: Option<String>,
    pub ks: Option<f64>,
    pub moods: [Option<f64>; 5],
}

fn vnum_(v: &Value) -> Result<Option<f64>, Error> {
    match v {
        Value::Null => Ok(None),
        Value::Int(i) => Ok(Some(*i as f64)),
        Value::Real(x) => Ok(Some(*x)),
        _ => bad_value(), // float("text") raises
    }
}

fn jnum_opt(v: &Json) -> Result<Option<f64>, Error> {
    match v {
        Json::Null => Ok(None),
        Json::Int(i) => Ok(Some(*i as f64)),
        Json::Float(x) => Ok(Some(*x)),
        Json::Bool(b) => Ok(Some(*b as i64 as f64)),
        _ => bad_value(),
    }
}

impl Info {
    /// From a row's INFO_COLS (`get`: the column's value).
    pub(super) fn from_row(get: &dyn Fn(&str) -> Value) -> Result<Info, Error> {
        let key = match get("key") {
            Value::Null => None,
            Value::Text(s) => Some(s),
            _ => return bad_value(),
        };
        let mut moods = [None; 5];
        for (i, m) in MOODS.iter().enumerate() {
            moods[i] = vnum_(&get(&format!("mood_{m}")))?;
        }
        Ok(Info { bpm: vnum_(&get("bpm"))?, lufs: vnum_(&get("lufs"))?, lr: vnum_(&get("loudness_range"))?, key,
                  ks: vnum_(&get("key_strength"))?, moods })
    }

    /// info.update({f"mood_{m}": v for m, v in moods.items()})
    pub(super) fn update_moods(&mut self, moods: &Json) -> Result<(), Error> {
        if let Json::Object(o) = moods {
            for (k, v) in o {
                if let Some(i) = MOODS.iter().position(|m| m == k) {
                    self.moods[i] = jnum_opt(v)?;
                }
            }
        }
        Ok(())
    }
}

/// What color_inputs reads of a track: the cached means, info, and the deep pass (MAEST, instruments, extras).
pub(super) struct Track<'a> {
    pub emb: &'a [f32],
    pub acts: &'a [f32],
    pub info: &'a Info,
    pub maest: Option<&'a [f32]>,
    pub instruments: Option<&'a Json>,
    pub extra: Option<&'a Json>,
}

fn dget<'a>(d: Option<&'a Json>, k: &str) -> Option<&'a Json> {
    d.and_then(|d| jkey(d, k))
}

/// analysis.color_inputs: the named blocks, float32.
pub(super) fn color_inputs(t: &Track, inst_names: &[String]) -> Result<Vec<(&'static str, Vec<f32>)>, Error> {
    let num = |v: Option<f64>, default: f64, scale: f64| v.unwrap_or(default) / scale;
    let jn = |d: Option<&Json>, k: &str| -> Result<Option<f64>, Error> { dget(d, k).map_or(Ok(None), jnum_opt) };
    let key = t.info.key.as_deref().unwrap_or("");
    let mut extras = vec![
        num(t.info.bpm, 130.0, 100.0),
        num(t.info.lufs, -9.0, 10.0),
        num(t.info.lr, 6.0, 10.0),
        if key.ends_with("minor") { 1.0 } else if key.ends_with("major") { 0.0 } else { 0.5 },
        num(t.info.ks, 0.6, 1.0),
    ];
    extras.extend(t.info.moods.iter().map(|m| num(*m, 0.5, 1.0)));
    let ex = t.extra;
    let approach = [num(jn(ex, "approachability")?, 0.19, 1.0), num(jn(ex, "engagement")?, 0.95, 1.0)];
    let arc = [num(jn(ex, "drop_lift_db")?, 1.5, 1.0), num(jn(ex, "intro_sec")?, 13.0, 10.0),
               num(jn(ex, "breakdown_share")?, 0.09, 1.0), num(jn(ex, "longest_break_sec")?, 11.0, 10.0),
               num(jn(ex, "dynamics_db")?, 5.6, 1.0)];
    let mut inst = vec![];
    for c in inst_names {
        inst.push(match dget(t.instruments, c) {
            None => 0.0,
            Some(v) => match jnum_opt(v)? {
                Some(x) => x as f32,
                None => return nan(), // None in a float32 array: nan
            },
        });
    }
    let f = |v: &[f64]| v.iter().map(|&x| x as f32).collect::<Vec<f32>>();
    Ok(vec![
        ("sound", t.emb.to_vec()),
        ("styles", if t.acts.is_empty() { vec![0.0; 400] } else { t.acts.to_vec() }),
        ("maest", t.maest.map_or(vec![0.0; 768], |m| m.to_vec())),
        ("instruments", inst),
        ("extras", f(&extras)),
        ("approach", f(&approach)),
        ("arc", f(&arc)),
    ])
}

/// analysis.color_features(inputs, fs): the blocks joined, float32.
pub(super) fn color_features(inputs: &[(&str, Vec<f32>)], fs: &str) -> Result<Vec<f32>, Error> {
    let Some(blocks) = feature_set(fs) else { return bad_value() };
    let mut out = vec![];
    for b in blocks {
        out.extend_from_slice(&inputs.iter().find(|(n, _)| n == b).unwrap().1);
    }
    Ok(out)
}

// ---- the bundles ------------------------------------------------------------------------------------------------

/// A colour bundle ready to predict.
pub(super) struct Cb {
    pub b: Json,
    /// (model, its classes) when the bundle has a feature set (older ones can't place a track)
    model: Option<(ml::Model, Vec<Json>)>,
    cal: Option<ml::Model>,
    kind: String,
    fs: String,
    instruments: Option<Vec<String>>,
    pub cv: Option<Cv>,
}

/// A bundle's cross-validated positions and true colours (color_confidence's).
#[derive(Clone)]
pub(super) struct Cv {
    pub p: Vec<f64>,
    pub y: Vec<f64>,
}

fn nums(j: &Json) -> Result<Vec<f64>, Error> {
    match plain(j)? {
        Json::List(l) => l.iter().map(|v| jnum(v).map_or_else(bad_value, Ok)).collect(),
        _ => bad_value(),
    }
}

impl Cb {
    fn new(b: Json) -> Result<Cb, Error> {
        let fs = match jkey(&b, "feature_set") {
            None => None,
            Some(Json::Str(s)) => Some(s.clone()),
            Some(_) => return bad_value(),
        };
        let (mut model, mut cal, mut kind, mut instruments) = (None, None, String::new(), None);
        if fs.is_some() {
            model = Some(model_of(&b, "model")?.map_or_else(bad_value, Ok)?);
            cal = model_of(&b, "calibrator")?.map(|m| m.0);
            kind = match jkey(&b, "kind") { Some(Json::Str(k)) => k.clone(), _ => return bad_value() };
            instruments = match jkey(&b, "instruments").map(plain).transpose()? {
                None | Some(Json::Null) => None,
                Some(Json::List(l)) => Some(l.iter().map(|s| match s { Json::Str(s) => Ok(s.clone()), _ => bad_value() }).collect::<Result<_, _>>()?),
                Some(_) => return bad_value(),
            };
        }
        let cv = match jkey(&b, "cv") {
            Some(c) if c.truthy() => Some(Cv {
                p: nums(jkey(c, "position").ok_or(Error::Unsupported("cv".into()))?)?,
                y: nums(jkey(c, "truth").ok_or(Error::Unsupported("cv".into()))?)?,
            }),
            _ => None,
        };
        Ok(Cb { b, model, cal, kind, fs: fs.unwrap_or_default(), instruments, cv })
    }

    pub(super) fn get(&self, k: &str) -> Option<&Json> {
        jkey(&self.b, k)
    }

    pub(super) fn truthy(&self, k: &str) -> bool {
        self.get(k).is_some_and(Json::truthy)
    }
}

/// The colour bundles as analysis reads them: yours (COLOR_MODEL), the starter's, and the switch.
pub(super) struct Bundles {
    pub own: Option<Cb>,
    pub starter: Option<Cb>,
    /// ml.saved(STARTER_COLOR_MODEL) is not None
    starter_ok: bool,
    pub mode: String,
    inst: Vec<String>,
    moods_present: Vec<&'static str>,
}

pub(super) fn own_base() -> PathBuf {
    host::home().join("my_colors.json")
}

fn starter_base() -> PathBuf {
    host::resources().join("starter/colors.joblib")
}

impl Bundles {
    pub(super) fn read() -> Result<Bundles, Error> {
        let own = load(&own_base())?.map(Cb::new).transpose()?;
        let starter_ok = saved(&starter_base())?.is_some();
        let starter = load(&starter_base())?.map(Cb::new).transpose()?;
        let mode = switch_mode(own.as_ref().map(|o| &o.b), starter_ok, || setting(SETTING))?;
        Ok(Bundles { own, starter, starter_ok, mode, inst: instrument_features()?, moods_present: mood_heads_present() })
    }

    /// analysis.color_model(): yours, else the starter.
    pub(super) fn model(&self) -> Option<&Cb> {
        self.own.as_ref().or(self.starter.as_ref())
    }

    fn weight(&self) -> Result<f64, Error> {
        switch_weight(&self.own.as_ref().ok_or(Error::Unsupported("own".into()))?.b)
    }

    /// analysis.color_position(b, ...): (position, a class model's likeliest colour and how likely).
    pub(super) fn position(&self, b: Option<&Cb>, t: &Track) -> Result<Option<Placed>, Error> {
        let Some(b) = b else { return Ok(None) };
        let Some((m, classes)) = &b.model else { return Ok(None) };
        let Some(blocks) = feature_set(&b.fs) else { return bad_value() };
        if b.fs.contains("maest") && t.maest.is_none() {
            return Ok(None);
        }
        let inst_ok = t.instruments.is_some_and(|i| match i { Json::Object(o) => !o.is_empty(), j => j.truthy() });
        if blocks.contains(&"instruments") && (!inst_ok || b.instruments.as_ref() != Some(&self.inst)) {
            return Ok(None);
        }
        if blocks.contains(&"arc") && t.extra.is_none() {
            return Ok(None);
        }
        for m in &self.moods_present {
            if t.info.moods[MOODS.iter().position(|x| x == m).unwrap()].is_none() {
                return Ok(None);
            }
        }
        let x: Vec<f64> = color_features(&color_inputs(t, &self.inst)?, &b.fs)?.into_iter().map(f64::from).collect();
        if x.iter().any(|v| !v.is_finite()) {
            return bad_value(); // sklearn's check_array raises
        }
        if b.kind == "classes" {
            let probs = m.predict_proba(&x, 1).map_err(Error::Unsupported)?;
            let cl: Vec<i64> = classes.iter().map(|c| match c { Json::Int(i) => Ok(*i), _ => bad_value() }).collect::<Result<_, _>>()?;
            if probs.len() != cl.len() || probs.iter().any(|p| p.is_nan()) {
                return nan();
            }
            let mut s = 0.0;
            for (p, c) in probs.iter().zip(&cl) {
                s += p * *c as f64;
            }
            let mut best = 0;
            for i in 1..probs.len() {
                if probs[i] > probs[best] {
                    best = i;
                }
            }
            return Ok(Some((s, Some(cl[best]), Some(np::py_round(probs[best], 2)))));
        }
        let mut pos = m.predict(&x, 1).map_err(Error::Unsupported)?[0];
        if let Some(c) = &b.cal {
            pos = c.predict(&[pos], 1).map_err(Error::Unsupported)?[0];
        }
        Ok(Some((clip(pos), None, None)))
    }

    /// analysis.confidence_bundle()'s cross-validated positions (None: no confidence).
    pub(super) fn confidence_cv(&self) -> Result<Option<Cv>, Error> {
        if self.mode == "starter" {
            return Ok(self.starter.as_ref().and_then(|s| s.cv.clone()));
        }
        let own = self.own.as_ref().ok_or(Error::Unsupported("own".into()))?;
        if self.mode == "both" && let Some(cv) = both_cv(own)? {
            return Ok(Some(cv));
        }
        Ok(own.cv.clone())
    }

    /// analysis.predict_color(...): (colour, position, confidence) per the switch.
    pub(super) fn predict(&self, t: &Track) -> Result<Option<Pred>, Error> {
        self.predict_with(|b| self.position(b, t))
    }

    /// predict with the positions from `position` (a bundle's place for the track, None: it can't place it).
    fn predict_with(&self, position: impl Fn(Option<&Cb>) -> Result<Option<Placed>, Error>) -> Result<Option<Pred>, Error> {
        let starter = self.starter.as_ref();
        let b = if self.mode != "starter" { self.own.as_ref() } else { starter };
        let got = position(b)?;
        let (pos, hard, prob, b) = if self.mode == "both" {
            let st = position(starter)?;
            match (got, st) {
                (None, None) => return Ok(None),
                (Some(g), Some(s)) => {
                    let w = self.weight()?;
                    let pos = w * g.0 + (1.0 - w) * s.0;
                    let mut out = describe_position(pos);
                    out.confidence = self.confidence_cv()?.map(|cv| color_confidence(&cv, pos, out.value, 0));
                    return Ok(Some(out));
                }
                (Some(g), None) => (g.0, g.1, g.2, self.own.as_ref()),
                (None, Some(s)) => (s.0, s.1, s.2, starter),
            }
        } else {
            match got {
                None => return Ok(None),
                Some(g) => (g.0, g.1, g.2, b),
            }
        };
        let mut out = describe_position(pos);
        if let Some(h) = hard {
            if !(1..=NCOL as i64).contains(&h) {
                return bad_value();
            }
            out.color = COLOR_NAMES[h as usize - 1];
            out.value = h;
            out.confidence = prob;
            return Ok(Some(out));
        }
        out.confidence = b.and_then(|b| b.cv.as_ref()).map(|cv| color_confidence(cv, pos, out.value, 0));
        Ok(Some(out))
    }
}

/// analysis.both_cv(own)
fn both_cv(own: &Cb) -> Result<Option<Cv>, Error> {
    let Some(cv) = &own.cv else { return Ok(None) };
    let sp = match own.get("switch").map(plain).transpose()?.as_ref().and_then(|s| jkey(s, "starter_position")).cloned() {
        Some(Json::List(l)) if !l.is_empty() => l,
        _ => return Ok(None),
    };
    if sp.len() != cv.p.len() {
        return Ok(None);
    }
    let w = switch_weight(&own.b)?;
    let (mut p, mut y) = (vec![], vec![]);
    for (i, s) in sp.iter().enumerate() {
        if *s == Json::Null {
            continue;
        }
        let s = jnum(s).map_or_else(bad_value, Ok)?;
        p.push(w * cv.p[i] + (1.0 - w) * s);
        y.push(cv.y[i]);
    }
    Ok(Some(Cv { p, y }))
}

fn clip(x: f64) -> f64 {
    x.clamp(1.0, NCOL as f64)
}

/// predict_color's answer.
pub(super) struct Pred {
    pub color: &'static str,
    pub value: i64,
    pub position: f64,
    #[allow(dead_code)] // predict_color's "leaning" (the web page's, not ported yet; explain doesn't use it)
    pub leaning: Option<&'static str>,
    pub confidence: Option<f64>,
}

/// analysis.describe_position(pos)
pub(super) fn describe_position(pos: f64) -> Pred {
    let pos = clip(pos);
    let value = pos.round_ties_even() as i64;
    let lean = pos - value as f64;
    let leaning = (lean.abs() >= 0.25).then(|| COLOR_NAMES[(value + if lean > 0.0 { 1 } else { -1 }) as usize - 1]);
    Pred { color: COLOR_NAMES[value as usize - 1], value, position: np::py_round(pos, 2), leaning, confidence: None }
}

/// np.dot of two float64 vectors as OpenBLAS's arm64 ddot sums them: one two-lane accumulator over the first n & ~3
/// values (multiply, then add), the lanes added, the rest as a chain of fused multiply-adds (checked against numpy on
/// 316 random vectors of 1 to 1000 values).
fn ddot(a: &[f64], b: &[f64]) -> f64 {
    let n4 = a.len() & !3;
    let (mut l0, mut l1) = (0.0f64, 0.0f64);
    for i in (0..n4).step_by(2) {
        l0 += a[i] * b[i];
        l1 += a[i + 1] * b[i + 1];
    }
    let mut s = l0 + l1;
    for i in n4..a.len() {
        s = a[i].mul_add(b[i], s);
    }
    s
}

/// analysis.color_confidence(b, pos, colour, within)
pub(super) fn color_confidence(cv: &Cv, pos: f64, colour: i64, within: i64) -> f64 {
    let c = colour as f64;
    let w_in = within as f64;
    let hit: Vec<f64> = cv.y.iter().map(|y| if (y - c).abs() <= w_in { 1.0 } else { 0.0 }).collect();
    let n_prior = cv.p.iter().zip(&cv.y).filter(|(p, y)| (*y - clip(p.round_ties_even())).abs() <= w_in).count();
    let prior = n_prior as f64 / cv.p.len() as f64;
    let at = clip(pos);
    let w: Vec<f64> = cv.p.iter().map(|p| (-0.5 * ((p - at) / 0.3).powi(2)).exp()).collect();
    let k = 5.0;
    np::py_round((ddot(&w, &hit) + k * prior) / (library::tempo::pairwise_sum(&w) + k), 2)
}

// ---- refresh_predictions ----------------------------------------------------------------------------------------

fn jv(j: &Json) -> Value {
    match j {
        Json::Int(i) => Value::Int(*i),
        Json::Float(x) => Value::Real(*x),
        Json::Bool(b) => Value::Int(*b as i64),
        Json::Str(s) => Value::Text(s.clone()),
        _ => Value::Null,
    }
}

const INFO_COLS: &str = "bpm, lufs, loudness_range, key, key_strength, mood_aggressive, mood_happy, mood_party, mood_relaxed, mood_sad";
const OK: &str = "(error IS NULL OR error LIKE 'tags:%') AND type='track'";

/// One track's cached inputs (cache_get and deep_get), with `info` updated by the deep moods.
pub(super) struct Cached {
    pub emb: Emb,
    pub deep: Option<store::Deep>,
    pub maest: Option<Vec<f32>>,
}

impl Cached {
    pub(super) fn track<'a>(&'a self, info: &'a Info) -> Track<'a> {
        let d = self.deep.as_ref();
        Track { emb: &self.emb.0, acts: &self.emb.1, info, maest: self.maest.as_deref(),
                instruments: d.and_then(|d| d.2.as_ref()), extra: d.and_then(|d| d.3.as_ref()) }
    }
}

/// emb and deep for p (None: not in the cache), info updated by the deep moods.
pub(super) fn cached(cache: &mut Cache, p: &str, info: &mut Info) -> Result<Option<Cached>, Error> {
    let Some(emb) = cache.emb(p)? else { return Ok(None) };
    let deep = cache.deep(p)?;
    let maest = match deep.as_ref().and_then(|d| d.0.as_ref()) {
        Some(b) => Some(f32v(b)?),
        None => None,
    };
    if let Some(d) = &deep {
        info.update_moods(&d.1)?;
    }
    Ok(Some(Cached { emb, deep, maest }))
}

/// colors.refresh_predictions(con, traktor_colors, csv_out, own_bpm): the predicted colour of every scanned track (and
/// the deep moods, instruments and approachability), Traktor's colours, the spreadsheet. The count placed.
pub(super) fn refresh_predictions(con: &mut Con, bs: &Bundles, cache: &mut Cache, traktor_colors: Option<&[(String, i64)]>,
                                  csv_out: Option<&Path>, own_bpm: Option<&HashMap<String, Option<f64>>>) -> Result<i64, Error> {
    let rows = if bs.model().is_some() {
        con.query(&format!("SELECT path, {INFO_COLS} FROM tracks WHERE {OK}"), &[]).map_err(sql)?
    } else {
        vec![]
    };
    let cols: Vec<&str> = std::iter::once("path").chain(INFO_COLS.split(", ")).collect();
    let mut n = 0;
    for r in rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let get = |c: &str| -> Value {
            if c == "bpm" && let Some(ob) = own_bpm {
                return ob.get(p.as_str()).copied().flatten().map_or(Value::Null, Value::Real);
            }
            cols.iter().position(|n| *n == c).map_or(Value::Null, |i| r[i].clone())
        };
        let mut info = Info::from_row(&get)?;
        let hit = if Path::new(p).exists() { cached(cache, p, &mut info)? } else { None };
        let Some(hit) = hit else {
            con.execute("UPDATE tracks SET color=NULL, color_position=NULL, color_confidence=NULL WHERE path=?", &[Value::Text(p.clone())]).map_err(sql)?;
            continue;
        };
        if let Some((_, moods, instruments, extra)) = &hit.deep {
            if moods.truthy() {
                let set: Vec<String> = MOODS.iter().map(|m| format!("mood_{m}=?")).collect();
                let mut ps: Vec<Value> = MOODS.iter().map(|m| jkey(moods, m).map_or(Value::Null, jv)).collect();
                ps.push(Value::Text(p.clone()));
                con.execute(&format!("UPDATE tracks SET {} WHERE path=?", set.join(", ")), &ps).map_err(sql)?;
            }
            if let Some(i) = instruments && i.truthy() {
                let t = library::collection::instruments_text(i, &voice())?;
                con.execute("UPDATE tracks SET instruments=? WHERE path=?", &[t.map_or(Value::Null, Value::Text), Value::Text(p.clone())]).map_err(sql)?;
            }
            if let Some(x) = extra && x.truthy() && let Some(a) = jkey(x, "approachability") && *a != Json::Null {
                con.execute("UPDATE tracks SET approachability=? WHERE path=?", &[jv(a), Value::Text(p.clone())]).map_err(sql)?;
            }
        }
        let col = bs.predict(&hit.track(&info))?;
        let (c, ps, cf) = match &col {
            Some(c) => (Value::Text(c.color.into()), Value::Real(c.position), c.confidence.map_or(Value::Null, Value::Real)),
            None => (Value::Null, Value::Null, Value::Null),
        };
        con.execute("UPDATE tracks SET color=?, color_position=?, color_confidence=? WHERE path=?", &[c, ps, cf, Value::Text(p.clone())]).map_err(sql)?;
        n += col.is_some() as i64;
    }
    if let Some(tc) = traktor_colors {
        con.execute("UPDATE tracks SET traktor_color=NULL", &[]).map_err(sql)?;
        for (p, c) in tc {
            con.execute("UPDATE tracks SET traktor_color=? WHERE path=?", &[Value::Text(COLOR_NAMES[*c as usize - 1].into()), Value::Text(p.clone())]).map_err(sql)?;
        }
    }
    con.commit().map_err(sql)?;
    if let Some(path) = csv_out {
        let csv = library::collection::export_csv_text(con)?;
        std::fs::write(path, csv)?;
        host::log(&format!("Spreadsheet: {}", path.display()));
    }
    Ok(n)
}

// ---- tempo.refresh_all_views ---------------------------------------------------------------------------------------

/// analysis.label_scores(styles, maest styles) as regenre reads them.
fn label_scores(styles: &[f32], maest: Option<&[f32]>, classes: &mut Classes) -> Result<Vec<(String, f64)>, Error> {
    if !library::model_files::tables()[0].iter().all(|(n, _)| models_dir().join(n).exists()) {
        return bad_value();
    }
    if classes.is_none() {
        *classes = Some((model_classes("genre_discogs400-discogs-effnet-1.json")?, None));
    }
    let c = classes.as_mut().unwrap();
    if maest.is_some() && c.1.is_none() {
        c.1 = Some(model_classes("discogs-maest-30s-pw-519l-2.json")?);
    }
    let ev: Vec<f64> = styles.iter().map(|&x| x as f64).collect();
    if ev.len() != c.0.len() {
        return shape();
    }
    let mv: Option<Vec<f64>> = maest.map(|m| m.iter().map(|&x| x as f64).collect());
    let ms = match &mv {
        Some(v) if v.len() == c.1.as_ref().unwrap().len() => Some(analysis::Scores { classes: c.1.as_ref().unwrap(), values: v }),
        Some(_) => return bad_value(),
        None => None,
    };
    let sc = analysis::label_scores(&analysis::Scores { classes: &c.0, values: &ev }, ms.as_ref(), MAEST_WEIGHT);
    if analysis::has_nan(&sc) {
        return nan();
    }
    Ok(sc)
}

/// The hype hooks on a tempo view's cache.
struct ViewHype<'a> {
    cache: &'a mut Cache,
}

impl library::hype::HypeHooks for ViewHype<'_> {
    fn classes(&mut self) -> Result<Vec<String>, Error> {
        model_classes("genre_discogs400-discogs-effnet-1.json")
    }

    fn acts(&mut self, path: &str) -> Result<Option<Vec<f32>>, Error> {
        Ok(self.cache.emb(path)?.map(|e| e.1))
    }

    fn log(&mut self, m: &str) {
        host::log(m);
    }
}

/// A tempo view's cache version: analysis.CACHE_VERSION with tempo.use_view's suffix.
pub(super) fn view_version(bpm: f64) -> String {
    format!("{CACHE_VERSION}|tempo-{}|{VIEW_STRETCH}", tt::fmt_g(bpm))
}

/// tempo.view_db's analysis.STRETCH: {path: view BPM / source BPM} of the view's rows with a source BPM.
pub(super) fn view_stretch(con: &mut Con, bpm: f64) -> Result<HashMap<String, f64>, Error> {
    Ok(con.query("SELECT path, source_bpm FROM tracks WHERE source_bpm > 0", &[]).map_err(sql)?
        .into_iter().filter_map(|r| match (&r[0], vnum_(&r[1])) {
            (Value::Text(p), Ok(Some(b))) => Some((p.clone(), bpm / b)),
            _ => None,
        }).collect())
}

/// The classes label_scores reads once: (the style head's, MAEST's).
pub(super) type Classes = Option<(Vec<String>, Option<Vec<String>>)>;

/// _genre_cols(tempo.view_genres(p, bpm)): the top 3 genres at the view's tempo, psy gated by the track's own-tempo psy
/// (PSY_GATE), as (column, value) in _genre_cols' order; None without the view's cached analysis.
pub(super) fn view_genres(vc: &mut Cache, base: &mut Cache, p: &str, bpm: f64, rules: &[analysis::Rule], classes: &mut Classes)
                          -> Result<Option<Vec<(&'static str, Value)>>, Error> {
    let Some((_, styles)) = vc.emb(p)? else { return Ok(None) };
    let m = vc.maest_styles(p)?;
    let mut sc = label_scores(&styles, m.as_deref(), classes)?;
    if let Some((_, s0)) = base.emb(p)? {
        let m0 = base.maest_styles(p)?;
        let s0 = label_scores(&s0, m0.as_deref(), classes)?;
        let cap = PSY_GATE * PSY_STYLES.iter().map(|k| s0.iter().find(|(n, _)| n == k).map_or(0.0, |x| x.1)).fold(f64::NEG_INFINITY, |a, b| if b > a { b } else { a });
        for (n, v) in sc.iter_mut() {
            if PSY_STYLES.contains(&n.as_str()) && cap < *v {
                *v = cap;
            }
        }
    }
    let g = analysis::dj_genre(&sc, Some(bpm), rules, 3);
    let s = |i: usize| g.get(i).map_or(Value::Null, |x| Value::Text(x.genre.clone()));
    let sc_ = |i: usize| g.get(i).map_or(Value::Null, |x| Value::Real(x.score));
    Ok(Some(vec![("genre", s(0)), ("genre_score", sc_(0)), ("genre_2", s(1)), ("genre_3", s(2)), ("genre_2_score", sc_(1)),
                 ("genre_3_score", sc_(2))]))
}

/// tempo.refresh(bpm): a view's genres again, its colour predictions (view and native, same model), hype, spreadsheet.
pub(super) fn refresh_view(bpm: f64, bs: &Bundles) -> Result<(), Error> {
    let mut con = view_db(bpm)?;
    let stretch = view_stretch(&mut con, bpm)?;
    let all: Vec<String> = con.query("SELECT path FROM tracks", &[]).map_err(sql)?.into_iter()
        .filter_map(|r| if let Value::Text(p) = &r[0] { Some(p.clone()) } else { None }).collect();
    let mut gone = vec![];
    for p in &all {
        if library::collection::missing_for_good(p, std::env::consts::OS.replace("macos", "darwin").as_str())? {
            gone.push(p.clone());
        }
    }
    if !gone.is_empty() {
        for p in &gone {
            con.execute("DELETE FROM tracks WHERE path=?", &[Value::Text(p.clone())]).map_err(sql)?;
        }
        host::log(&format!("Removed {} tracks whose files no longer exist", gone.len()));
    }
    let mut vc = Cache::view(bpm, stretch);
    let mut base = Cache::normal();
    let rules = dj_rules()?;
    let mut classes = None;
    let ok: Vec<String> = con.query(&format!("SELECT path FROM tracks WHERE {OK}"), &[]).map_err(sql)?.into_iter()
        .filter_map(|r| if let Value::Text(p) = &r[0] { Some(p.clone()) } else { None }).collect();
    for p in &ok {
        let Some(cols) = view_genres(&mut vc, &mut base, p, bpm, &rules, &mut classes)? else { continue };
        con.execute("UPDATE tracks SET genre=?, genre_score=?, genre_2=?, genre_3=?, genre_2_score=?, genre_3_score=? WHERE path=?",
                    &[cols[0].1.clone(), cols[1].1.clone(), cols[2].1.clone(), cols[3].1.clone(), cols[4].1.clone(), cols[5].1.clone(),
                      Value::Text(p.clone())]).map_err(sql)?;
    }
    con.commit().map_err(sql)?;
    if bs.model().is_some() {
        let (nr, by) = native_rows()?;
        let own_bpm: HashMap<String, Option<f64>> = by.iter().map(|(p, &i)| Ok((p.clone(), nr.f(i, "bpm")?))).collect::<Result<_, Error>>()?;
        refresh_predictions(&mut con, bs, &mut vc, None, None, Some(&own_bpm))?;
        let paths: Vec<String> = con.query("SELECT path FROM tracks", &[]).map_err(sql)?.into_iter()
            .filter_map(|r| if let Value::Text(p) = &r[0] { Some(p.clone()) } else { None }).collect();
        for p in paths {
            let pos = match by.get(&p) {
                None => None,
                Some(&i) => {
                    // _native_position: the normal cache, info from the normal row
                    let mut info = Info::from_row(&|c| nr.at(i, c))?;
                    match cached(&mut base, &p, &mut info)? {
                        None => None,
                        Some(h) => bs.predict(&h.track(&info))?.map(|c| c.position),
                    }
                }
            };
            con.execute("UPDATE tracks SET native_color_position=? WHERE path=?", &[pos.map_or(Value::Null, Value::Real), Value::Text(p)]).map_err(sql)?;
        }
        con.commit().map_err(sql)?;
    }
    match library::hype::compute(&mut con, &mut ViewHype { cache: &mut vc }, &db_path().to_string_lossy()) {
        Ok(_) => {}
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => host::log(&format!("(hype not scored: {})", &m[12..])),
        Err(e) => return Err(e),
    }
    view_export(&mut con, bpm, &view_home(bpm).join("collection.csv"), &|| {})?;
    Ok(())
}

/// The tempo views with a database, as sorted(HOME.glob("at-*")) finds them: (folder name, BPM).
pub(super) fn views() -> Result<Vec<(String, f64)>, Error> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(host::home()) else { return Ok(v) };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("at-") && e.path().join("collection.db").exists() {
            let Some(b) = library::py::float(&name[3..]) else { return bad_value() };
            v.push((name, b));
        }
    }
    v.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    Ok(v)
}

/// tempo.refresh_all_views(): the folder names refreshed.
pub(super) fn refresh_all_views(bs: &Bundles) -> Result<Vec<String>, Error> {
    let mut done = vec![];
    for (name, bpm) in views()? {
        host::log(&format!("Refreshing the tempo view {name} with the new model..."));
        refresh_view(bpm, bs)?;
        done.push(name);
    }
    Ok(done)
}

// ---- the switch ---------------------------------------------------------------------------------------------------

/// colors.mode_status()
pub(super) fn mode_status(bs: &Bundles) -> Result<Json, Error> {
    switch_status(bs.own.as_ref().map(|o| &o.b), bs.starter.as_ref().map(|s| &s.b), SETTING, &bs.mode)
}

/// colors.check_mode(mode, own, starter_ok, "colours")
pub(super) fn check_mode(mode: &str, bs: &Bundles) -> Result<(), Error> {
    if !MODEL_MODES.contains(&mode) && mode != "auto" {
        return bad_value();
    }
    if mode != "starter" && bs.own.is_none() {
        return exit("Learn your colours first (Setup tab); until then the starter is used.");
    }
    if (mode == "starter" || mode == "both") && !bs.starter_ok {
        return exit("No starter colours model in this copy of the app; only yours can be used.");
    }
    Ok(())
}

pub(super) fn save_mode(mode: &str) -> Result<(), Error> {
    let v = if mode == "auto" { None } else { Some(Json::Str(mode.into())) };
    store::settings::save(&tk::settings(), SETTING, v).map_err(un)
}

/// colors.set_mode(mode) / mode_status()
fn switch(use_: Option<&str>) -> Result<Json, Error> {
    let bs = Bundles::read()?;
    let Some(mode) = use_ else { return mode_status(&bs) };
    check_mode(mode, &bs)?;
    save_mode(mode)?;
    let bs = Bundles::read()?;
    let mut con = db()?;
    host::log(&format!("Colours now from: {}. Recolouring your scanned tracks...", bs.mode));
    let n = refresh_predictions(&mut con, &bs, &mut Cache::normal(), None, Some(&db_path().with_file_name("collection.csv")), None)?;
    drop(con);
    let views = refresh_all_views(&bs)?;
    let Json::Object(mut out) = mode_status(&bs)? else { return bad_value() };
    out.push(("predictions_updated".into(), Json::Int(n)));
    if !views.is_empty() {
        out.push(("tempo_views_refreshed".into(), Json::List(views.into_iter().map(Json::Str).collect())));
    }
    Ok(Json::Object(out))
}

// ---- the command ------------------------------------------------------------------------------------------------------

/// `colors`: cli.main's branch for switch, guessed, review (and its --kept), train, explain and apply; Rekordbox chosen
/// is Python's.
pub(super) fn colors(ns: &Namespace, note: &dyn Fn()) -> R {
    let action = match get(ns, "action") { Json::Str(a) => a.clone(), _ => return internal() };
    let ostr = |k: &str| match get(ns, k) { Json::Null => Ok(None), Json::Str(s) => Ok(Some(s.clone())), _ => internal() };
    let use_ = ostr("use")?;
    let nml = ostr("nml")?;
    let fnum = |k: &str| match get(ns, k) { Json::Null => Ok(None), j => jnum(j).map(Some).map_or_else(bad_value, Ok) };
    if action == "switch" {
        let Some(mode) = use_ else {
            note();
            print_json(&switch(None)?);
            return Ok(Done::Code(ExitCode::SUCCESS));
        };
        let bs = Bundles::read()?;
        note();
        check_mode(&mode, &bs)?;
        return written(|| {
            print_json(&switch(Some(&mode))?);
            Ok(())
        });
    }
    if !db_path().exists() {
        return bad_value(); // no database: Python's errors
    }
    if action == "explain" {
        return colorexplain::run(ns, nml.as_deref(), note);
    }
    if action == "apply" {
        return colorapply::run(ns, nml.as_deref(), note);
    }
    if action == "train" {
        return colortrain::run(ns, nml.as_deref(), use_.as_deref(), note);
    }
    if action == "guessed" {
        note();
        let accept = ostr("accept")?;
        return written(|| {
            print_json(&guessed(accept.as_deref(), nml.as_deref())?);
            Ok(())
        });
    }
    if truthy(ns, "kept") {
        let (forget, keep) = (ostr("forget")?, ostr("keep")?);
        note();
        return written(|| {
            print_json(&kept(forget.as_deref(), keep.as_deref(), nml.as_deref())?);
            Ok(())
        });
    }
    let only = match get(ns, "track") {
        Json::Null => None,
        Json::List(l) => Some(l.iter().map(|v| match v { Json::Str(s) => Ok(s.clone()), _ => bad_value() }).collect::<Result<Vec<_>, _>>()?),
        _ => return internal(),
    };
    use std::io::IsTerminal;
    let o = ReviewOpts {
        apply: truthy(ns, "apply"), dry: truthy(ns, "dry_run"), min_gap: fnum("min_gap")?.unwrap_or(2.5),
        min_conf: fnum("min_confidence")?.unwrap_or(0.75), nml: nml.as_deref(),
        ask: std::io::stdin().is_terminal() && !truthy(ns, "yes") && !truthy(ns, "track") && !truthy(ns, "planned"),
        only, planned: truthy(ns, "planned"), limit: 25,
    };
    note();
    let b = review_bundle()?;
    let (apply, dry) = (o.apply, o.dry);
    written(|| {
        let out = review(&b, o)?;
        print_json(&out);
        if apply {
            say_if_nothing(&out, dry);
        }
        Ok(())
    })
}

// ---- your colours ---------------------------------------------------------------------------------------------------

/// rekordbox.colors(None): (master.db, {file path: colour 1-7 on our scale}, coloured tracks).
pub(super) fn rb_colours() -> Result<Colours, Error> {
    let path = super::rbsync::find(None)?;
    let rows = library::rekordbox::load(&path).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e:?}")))?;
    let (mut out, mut at, mut n): (Vec<(String, i64)>, HashMap<String, usize>, i64) = (vec![], HashMap::new(), 0);
    for t in &rows.tracks {
        let get = |k: &str| t.iter().find(|x| x.0 == k).map(|x| &x.1);
        let c = match get("color") { Some(library::rekordbox::Val::Int(c)) => super::rb_to_our(*c), _ => None };
        let p = match get("path") { Some(library::rekordbox::Val::Text(p)) if !p.is_empty() => p.clone(), _ => continue };
        let Some(c) = c else { continue };
        n += 1;
        let k = super::rbsync::norm(&p);
        match at.get(&k) {
            Some(&i) => out[i].1 = c,
            None => {
                at.insert(k.clone(), out.len());
                out.push((k, c));
            }
        }
    }
    Ok((path, out, n))
}

/// colors.read_traktor_colors(nml): Traktor's, or with Rekordbox chosen rb_colours: (collection, {path: COLOR 1-7} in the
/// dict's order, coloured entries).
pub(super) fn read_traktor_colors(nml: Option<&str>) -> Result<Colours, Error> {
    if tk::app()? == "rekordbox" {
        return rb_colours(); // Python's reads the chosen app's, whatever `nml` says
    }
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    let text = library::traktor::read_text(&path)?;
    let (Some(c0), Some(c1)) = (text.find("<COLLECTION"), text.find("</COLLECTION>")) else { return bad_value() };
    let body = if c1 >= c0 { &text[c0..c1] } else { "" };
    let mut out: Vec<(String, i64)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut n = 0;
    for e in library::traktor::entries(body) {
        let tag = |t: &str| library::traktor::search_tag(e, t, 0).map(|(a, b)| library::traktor::attrs(&e[a..b]));
        let (Some(loc), Some(info)) = (tag("LOCATION"), tag("INFO")) else { continue };
        let Some(color) = library::traktor::get(&info, "COLOR") else { continue };
        if color.is_empty() || !color.chars().all(|c| c.is_ascii_digit()) {
            if color.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
                return bad_value(); // str.isdigit() says yes, int() says no
            }
            continue;
        }
        let c: i64 = match color.trim_start_matches('0').parse::<i64>() {
            Ok(c) => c,
            Err(_) if color.chars().all(|c| c == '0') => 0,
            Err(_) => continue,
        };
        if !(1..=NCOL as i64).contains(&c) {
            continue;
        }
        n += 1;
        for p in library::traktor::location_paths(&loc) {
            match at.get(&p) {
                Some(&i) => out[i].1 = c,
                None => {
                    at.insert(p.clone(), out.len());
                    out.push((p, c));
                }
            }
        }
    }
    Ok((path, out, n))
}

fn tvals(colors: &[(String, i64)]) -> Vec<(Value, Value)> {
    colors.iter().map(|(p, c)| (Value::Text(p.clone()), Value::Int(*c))).collect()
}

fn texts(v: Vec<Value>) -> Vec<String> {
    v.into_iter().filter_map(|v| if let Value::Text(s) = v { Some(s) } else { None }).collect()
}

/// collection.unchecked_guesses(colors): {path: colour} (none without the database).
pub(super) fn unchecked_guesses(colors: &[(String, i64)]) -> Result<Vec<(String, i64)>, Error> {
    if !db_path().exists() {
        return Ok(vec![]);
    }
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let g = colledit::unchecked_guesses(&mut con, &tvals(colors))?;
    con.commit().map_err(sql)?;
    g.into_iter().map(|(p, c)| match (p, c) {
        (Value::Text(p), Value::Int(c)) => Ok((p, c)),
        _ => bad_value(),
    }).collect()
}

fn accept_guesses(paths: &[String]) -> Result<(), Error> {
    if paths.is_empty() || !db_path().exists() {
        return Ok(());
    }
    let mut con = Con::open(&db_path()).map_err(sql)?;
    colledit::accept_guesses(&mut con, &paths.iter().map(|p| Value::Text(p.clone())).collect::<Vec<_>>())?;
    con.commit().map_err(sql)
}

/// str.lower() (Python's full lowercase mapping)
fn lower(s: &str) -> String {
    library::py::lower(s)
}

/// colors.guessed(accept, nml)
fn guessed(accept: Option<&str>, nml: Option<&str>) -> Result<Json, Error> {
    let (_p, colors, _n) = read_traktor_colors(nml)?;
    let mut g = unchecked_guesses(&colors)?;
    let mut out: Vec<(String, Json)> = vec![];
    if let Some(a) = accept.filter(|a| !a.is_empty()) {
        let all = lower(a.trim()) == "all";
        let hit: Vec<String> = g.iter().filter(|(p, _)| all || lower(p).contains(&lower(a))).map(|(p, _)| p.clone()).collect();
        if hit.is_empty() {
            return exit(format!("No guessed colour has \"{a}\" in its path."));
        }
        if hit.len() > 10 && !all {
            return exit(format!("\"{a}\" matches {} guessed colours; use more of the name, or `all`.", hit.len()));
        }
        accept_guesses(&hit)?;
        let mut names: Vec<String> = hit.iter().map(|p| file_name(p)).collect();
        names.sort();
        out.push(("accepted".into(), Json::List(names.into_iter().map(Json::Str).collect())));
        g.retain(|(p, _)| !hit.contains(p));
    }
    g.sort();
    out.push(("guessed_not_checked".into(), Json::List(g.iter().map(|(p, c)| obj(vec![
        ("file", Json::Str(file_name(p))), ("colour", Json::Str(COLOR_NAMES[*c as usize - 1].into()))])).collect())));
    out.push(("note".into(), Json::Str("Change a guessed colour in Traktor, or accept it (colors guessed --accept TEXT, or the Tracks tab), \
                                        and colors train learns from it.".into())));
    Ok(Json::Object(out))
}

// ---- kept and the plan ------------------------------------------------------------------------------------------------

/// colors._kept_forever(): collection.held("colour")
/// colors.explain(extract=False): the web page's profile.
pub(super) fn explain_json(nml: Option<&str>) -> Result<Json, Error> {
    colorexplain::json(nml)
}

pub(super) fn kept_forever() -> Result<HashSet<String>, Error> {
    held_paths("colour")
}

/// colors._keep_forever(paths, olds): set_hold("colour", ...) and its feedback.
fn keep_forever(paths: &[String], olds: &HashMap<String, i64>) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    let values: Vec<(Value, Value)> = paths.iter().map(|p| (Value::Text(p.clone()), Value::Text(COLOR_NAMES[olds[p] as usize - 1].into()))).collect();
    let mut con = hold_db()?;
    colledit::set_hold(&mut con, "colour", &values, true)?;
    con.commit().map_err(sql)?;
    log_feedback("hold", &colledit::hold_feedback("colour", &values, true)?)
}

fn log_feedback(kind: &str, items: &[(Value, Json)]) -> Result<(), Error> {
    if items.is_empty() {
        return Ok(());
    }
    let mut con = Con::open(&db_path()).map_err(sql)?;
    colledit::log_feedback(&mut con, kind, items)?;
    con.commit().map_err(sql)
}

/// colors._plan_db()
fn plan_db() -> Result<Con, Error> {
    let mut con = Con::open(&db_path()).map_err(sql)?;
    con.execute("CREATE TABLE IF NOT EXISTS colour_plan (path TEXT PRIMARY KEY, action TEXT, at TEXT)", &[]).map_err(sql)?;
    Ok(con)
}

/// colors.plans(): {path: action}
pub(super) fn plans() -> Result<Vec<(String, String)>, Error> {
    let mut con = plan_db()?;
    con.query("SELECT path, action, at FROM colour_plan", &[]).map_err(sql)?.into_iter().map(|r| match (&r[0], &r[1]) {
        (Value::Text(p), Value::Text(a)) => Ok((p.clone(), a.clone())),
        _ => bad_value(),
    }).collect()
}

/// colors.set_plan(paths, None)
fn unplan(paths: &[String]) -> Result<(), Error> {
    let mut con = plan_db()?;
    for p in paths {
        con.execute("DELETE FROM colour_plan WHERE path=?", &[Value::Text(p.clone())]).map_err(sql)?;
    }
    con.commit().map_err(sql)
}

/// colors.set_plan(paths, action): mark review tracks to approve or keep ("approve" / "keep"), None unmarks;
/// {marked: how many are marked now}. Only tracks the review lists can be marked.
pub(super) fn set_plan(paths: &[String], action: Option<&str>) -> Result<Json, Error> {
    if let Some(a) = action {
        let listed: HashSet<String> = match Bundles::read()?.model().and_then(|b| b.get("disagreements")).map(plain).transpose()? {
            Some(Json::List(dis)) => dis.iter().filter_map(|d| match jkey(d, "path") { Some(Json::Str(p)) => Some(p.clone()), _ => None }).collect(),
            _ => HashSet::new(),
        };
        if paths.iter().any(|p| !listed.contains(p)) {
            return Err(Error::Py("ValueError: Only tracks the review lists can be marked".into()));
        }
        let mut con = plan_db()?;
        let now = crate::web::local_now();
        for p in paths {
            con.execute("INSERT OR REPLACE INTO colour_plan VALUES (?, ?, ?)", &[Value::Text(p.clone()), Value::Text(a.into()), Value::Text(now.clone())])
                .map_err(sql)?;
        }
        con.commit().map_err(sql)?;
    } else {
        unplan(paths)?;
    }
    Ok(obj(vec![("marked", Json::Int(plans()?.len() as i64))]))
}

/// colors.kept(forget, keep, nml)
pub(super) fn kept(forget: Option<&str>, keep: Option<&str>, nml: Option<&str>) -> Result<Json, Error> {
    kept_with(forget, &[], keep, nml)
}

/// colors.kept(forget, keep, nml, forget_paths): forget_paths are exact paths (the page's Forget).
pub(super) fn kept_with(forget: Option<&str>, forget_paths: &[String], keep: Option<&str>, nml: Option<&str>) -> Result<Json, Error> {
    kept_forever()?;
    let mut out: Vec<(String, Json)> = vec![];
    if let Some(k) = keep.filter(|k| !k.is_empty()) {
        let (_p, colors, _n) = read_traktor_colors(nml)?;
        let mut con = db()?;
        let scanned: HashSet<String> = texts(con.query("SELECT path FROM tracks", &[]).map_err(sql)?.into_iter().map(|mut r| r.remove(0)).collect())
            .into_iter().collect();
        drop(con);
        let hits: Vec<(String, i64)> = colors.into_iter().filter(|(p, _)| lower(p).contains(&lower(k)) && scanned.contains(p)).collect();
        if hits.is_empty() {
            return exit(format!("No coloured track in Traktor has \"{k}\" in its path."));
        }
        if hits.len() > 10 {
            return exit(format!("\"{k}\" matches {} tracks; use more of the name.", hits.len()));
        }
        let paths: Vec<String> = hits.iter().map(|h| h.0.clone()).collect();
        keep_forever(&paths, &hits.iter().cloned().collect())?;
        out.push(("added".into(), Json::List(hits.iter().map(|(p, c)| obj(vec![
            ("file", Json::Str(file_name(p))), ("your_colour", Json::Str(COLOR_NAMES[*c as usize - 1].into()))])).collect())));
    }
    let mut con = db()?;
    let mut rows = con.query("SELECT path, colour, at FROM color_keep ORDER BY at, path", &[]).map_err(sql)?;
    if forget.is_some_and(|f| !f.is_empty()) || !forget_paths.is_empty() {
        let f = forget.filter(|f| !f.is_empty()).map(lower);
        let (gone, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| matches!(&r[0], Value::Text(p)
            if forget_paths.contains(p) || f.as_ref().is_some_and(|f| lower(p).contains(f))));
        for r in &gone {
            con.execute("DELETE FROM color_keep WHERE path=?", &[r[0].clone()]).map_err(sql)?;
        }
        con.commit().map_err(sql)?;
        out.push(("forgotten".into(), Json::List(gone.iter().map(|r| match &r[0] { Value::Text(p) => Json::Str(file_name(p)), _ => Json::Null }).collect())));
        rows = rest;
    }
    out.push(("always_kept".into(), Json::List(rows.iter().map(|r| {
        let p = match &r[0] { Value::Text(p) => p.clone(), _ => String::new() };
        Ok(obj(vec![("file", Json::Str(file_name(&p))), ("your_colour", colledit::to_json(&r[1])?),
                    ("kept_since", colledit::to_json(&r[2])?), ("path", Json::Str(p))]))
    }).collect::<Result<_, Error>>()?)));
    Ok(Json::Object(out))
}

// ---- review ---------------------------------------------------------------------------------------------------------

/// colors.sync_traktor_colours(nml): the colours in collection.db as Traktor has them now (not while a view is loaded).
pub(super) fn sync_traktor_colours(nml: Option<&str>) -> Result<(), Error> {
    let rb = tk::app()? == "rekordbox"; // its master.db, not a Traktor collection that may not even exist
    let Ok(path) = (if rb { super::rbsync::find(None) } else { tk::find_collection(nml) }) else { return Ok(()) };
    if !db_path().exists() {
        return Ok(());
    }
    if tk::tempo_state()?.is_some_and(|s| s.truthy()) {
        return Ok(());
    }
    let ps = path.to_string_lossy().to_string();
    let (_p, now, _n) = read_traktor_colors(if rb { None } else { Some(&ps) })?;
    let now: HashMap<String, i64> = now.into_iter().collect();
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let stored = con.query("SELECT path, traktor_color FROM tracks", &[]).map_err(sql)?;
    let mut last: Vec<(String, Value)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for r in stored {
        let Value::Text(p) = &r[0] else { return bad_value() };
        match at.get(p) {
            Some(&i) => last[i].1 = r[1].clone(),
            None => {
                at.insert(p.clone(), last.len());
                last.push((p.clone(), r[1].clone()));
            }
        }
    }
    for (p, was) in last {
        let new = now.get(&p).map_or(Value::Null, |c| Value::Text(COLOR_NAMES[*c as usize - 1].into()));
        if new != was {
            con.execute("UPDATE tracks SET traktor_color=? WHERE path=?", &[new, Value::Text(p)]).map_err(sql)?;
        }
    }
    con.commit().map_err(sql)
}

/// library.check_closed(dry_run, what): the chosen app's.
pub(super) fn lib_check_closed(dry: bool, what: &str) -> Result<(), Error> {
    if tk::app()? == "rekordbox" { super::rbsync::check_closed(dry, what) } else { tk::check_closed(dry, what) }
}

/// library.set_colors(changes, nml, dry_run) for Traktor: {path: (colour it has now, new)}.
fn set_colors(changes: &[(String, (i64, i64))], nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" {
        let c: Vec<(String, (Option<i64>, i64))> = changes.iter().map(|(p, (o, n))| (p.clone(), (Some(*o), *n))).collect();
        return Ok(Json::Object(super::rbsync::set_colors(&c, dry)?));
    }
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    let text = library::traktor::read_text(&path)?;
    let cch: Vec<(String, Option<i64>, i64)> = changes.iter().map(|(p, (o, n))| (p.clone(), Some(*o), *n)).collect();
    let pass = library::write::set_colors(&text, &cch, &super::colors())?;
    let Some(new) = pass.text else {
        return exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    };
    let mut stats: Vec<(String, Json)> = vec![
        ("collection".into(), Json::Str(path.display().to_string())), ("colours_changed".into(), Json::Int(pass.changed as i64)),
        ("skipped_changed_since".into(), Json::Int(pass.skipped as i64)),
        ("not_in_collection".into(), Json::Int(changes.len() as i64 - pass.done as i64)),
        ("changes".into(), Json::List(pass.examples.into_iter().map(Json::Str).collect())),
    ];
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    if !dry && stats.iter().any(|(k, v)| k == "changed" && v.truthy()) {
        accept_guesses(&pass.paths)?;
    }
    Ok(Json::Object(stats))
}

/// colors._ask_each(changes, names): yes / no / keep always / all the rest / cancel, on stderr and stdin.
fn ask_each(changes: &[(String, (i64, i64))], names: &HashMap<String, String>) -> Result<(Changes, Vec<String>, Vec<String>), Error> {
    use std::io::Write;
    let (mut keep, mut skipped, mut forever, mut take_all) = (vec![], vec![], vec![], false);
    for (n, (p, (old, new))) in changes.iter().enumerate() {
        if !take_all {
            let name = names.get(p).cloned().unwrap_or_else(|| file_name(p));
            let q = format!("[{}/{}] {name}\n  {} -> {}?  [y]es / [n]o / [k]eep always / [a]ll the rest / [c]ancel: ",
                            n + 1, changes.len(), COLOR_NAMES[*old as usize - 1], COLOR_NAMES[*new as usize - 1]);
            let a = loop {
                eprint!("{q}");
                let _ = std::io::stderr().flush();
                let mut line = String::new();
                let got = std::io::stdin().read_line(&mut line).unwrap_or(0);
                let a = if got == 0 { "c".to_string() } else { lower(line.trim()).chars().take(1).collect() };
                if ["y", "n", "k", "a", "c"].contains(&a.as_str()) {
                    break a;
                }
            };
            if a == "c" {
                return exit("Cancelled, nothing changed.");
            }
            if a == "n" || a == "k" {
                skipped.push(name);
                if a == "k" {
                    forever.push(p.clone());
                }
                continue;
            }
            take_all = a == "a";
        }
        keep.push((p.clone(), (*old, *new)));
    }
    Ok((keep, skipped, forever))
}

fn idx(name: &Json) -> Result<i64, Error> {
    match name {
        Json::Str(s) => COLOR_NAMES.iter().position(|c| c == s).map(|i| i as i64 + 1).map_or_else(bad_value, Ok),
        _ => bad_value(),
    }
}

fn s_of(j: Option<&Json>) -> Result<String, Error> {
    match j {
        Some(Json::Str(s)) => Ok(s.clone()),
        _ => bad_value(),
    }
}

/// The review's options.
pub(super) struct ReviewOpts<'a> {
    pub apply: bool,
    pub dry: bool,
    pub min_gap: f64,
    pub min_conf: f64,
    pub nml: Option<&'a str>,
    pub ask: bool,
    pub only: Option<Vec<String>>,
    pub planned: bool,
    /// how many tracks a plain review lists (the CLI 25, the web page 200)
    pub limit: i64,
}

/// colors.review(...): the checks before anything is written (None: go on; the review's bundle)
pub(super) fn review_bundle() -> Result<Cb, Error> {
    let bs = Bundles::read()?;
    let Some(b) = bs.own.or(bs.starter) else { return exit("No colour model yet. Run: uv run dj-track-analyzer colors train") };
    if b.truthy("starter") {
        return exit("Review compares your colours with a model trained on them; the starter model learned \
                     another DJ's. Train your own first: uv run dj-track-analyzer colors train");
    }
    if b.get("kind") != Some(&Json::Str("classes".into())) && !b.truthy("cv") {
        return exit("This colour model is from before confidence was measured properly. \
                     Retrain it: uv run dj-track-analyzer colors train");
    }
    Ok(b)
}

/// colors.review(...)
pub(super) fn review(b: &Cb, o: ReviewOpts) -> Result<Json, Error> {
    let scale = b.get("kind") != Some(&Json::Str("classes".into()));
    let keep_forever_ = kept_forever()?;
    sync_traktor_colours(o.nml)?;
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let mut colour_now: HashMap<String, Option<String>> = HashMap::new();
    for r in con.query("SELECT path, traktor_color FROM tracks", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        colour_now.insert(p.clone(), match &r[1] { Value::Text(s) => Some(s.clone()), Value::Null => None, _ => return bad_value() });
    }
    drop(con);
    let dis = match b.get("disagreements").map(plain).transpose()? {
        Some(Json::List(l)) => l,
        _ => return bad_value(),
    };
    let mut listed: HashMap<String, &Json> = HashMap::new();
    for d in &dis {
        listed.insert(s_of(jkey(d, "path"))?, d);
    }
    let your = |p: &str| -> Result<String, Error> { s_of(jkey(listed[p], "your_colour")) };
    let mut plan = plans()?;
    let mut stale = vec![];
    for (p, _) in &plan {
        let gone = !listed.contains_key(p) || keep_forever_.contains(p)
            || colour_now.get(p).cloned().flatten().is_some_and(|c| c != your(p).unwrap_or_default());
        if gone {
            stale.push(p.clone());
        }
    }
    if !stale.is_empty() {
        unplan(&stale)?;
        plan.retain(|(p, _)| !stale.contains(p));
    }
    let keeps: Vec<String> = if o.planned { plan.iter().filter(|(_, a)| a == "keep").map(|(p, _)| p.clone()).collect() } else { vec![] };
    let only = if o.planned { Some(plan.iter().filter(|(_, a)| a == "approve").map(|(p, _)| p.clone()).collect()) } else { o.only.clone() };
    let use_picked = only.is_some();
    let picked: HashSet<String> = only.clone().unwrap_or_default().into_iter().collect();
    if !picked.is_empty() {
        if !o.apply {
            return exit("--track goes with --apply: uv run dj-track-analyzer colors review --apply --track <path>");
        }
        let mut unknown: Vec<String> = picked.iter().filter(|p| !listed.contains_key(*p)).map(|p| file_name(p)).collect();
        if !unknown.is_empty() {
            unknown.sort();
            return exit(format!("Not among the tracks the review lists: {}", unknown.join(", ")));
        }
        let mut kept_ones: Vec<String> = picked.iter().filter(|p| keep_forever_.contains(*p)).map(|p| file_name(p)).collect();
        if !kept_ones.is_empty() {
            kept_ones.sort();
            return exit(format!("You chose to keep these colours always: {}. Take them off that list first: \
                                 uv run dj-track-analyzer colors review --kept --forget \"<part of the name>\"", kept_ones.join(", ")));
        }
    }
    let planned_of: HashMap<&str, &str> = plan.iter().map(|(p, a)| (p.as_str(), a.as_str())).collect();
    let cv = b.cv.as_ref();
    let (mut tracks, mut changes): (Vec<Json>, Changes) = (vec![], vec![]);
    let (mut recoloured, mut i) = (0i64, -1i64);
    for d in &dis {
        let p = s_of(jkey(d, "path"))?;
        if use_picked && !picked.contains(&p) {
            continue;
        }
        let yours = s_of(jkey(d, "your_colour"))?;
        let now = colour_now.get(&p).cloned().flatten();
        let changed = now.as_ref().is_some_and(|n| *n != yours);
        recoloured += changed as i64;
        if changed && o.apply {
            continue;
        }
        i += 1;
        if o.apply && keep_forever_.contains(&p) {
            continue;
        }
        let pos = jnum(jkey(d, "position").ok_or(Error::Unsupported("position".into()))?).map_or_else(bad_value, Ok)?;
        let sl = idx(jkey(d, "sounds_like").unwrap_or(&Json::Null))?;
        let conf = if scale { Some(color_confidence(cv.ok_or(Error::Unsupported("cv".into()))?, pos, sl, 1)) } else { None };
        let gap = jnum(jkey(d, "gap").ok_or(Error::Unsupported("gap".into()))?).map_or_else(bad_value, Ok)?;
        let chosen = scale && !changed && (use_picked || gap >= o.min_gap && conf.unwrap() >= o.min_conf);
        if chosen {
            changes.push((p.clone(), (idx(&Json::Str(yours.clone()))?, sl)));
        }
        if if o.apply { chosen } else { i < o.limit } {
            let mut t: Vec<(String, Json)> = ["file", "your_colour", "sounds_like", "position"].iter()
                .map(|k| (k.to_string(), jkey(d, k).cloned().unwrap_or(Json::Null))).collect();
            t.push(("gap".into(), jkey(d, "gap").cloned().unwrap_or(Json::Null)));
            if scale {
                t.push(("confidence".into(), Json::Float(conf.unwrap())));
                t.push(("confidence_exact".into(), Json::Float(color_confidence(cv.unwrap(), pos, sl, 0))));
            }
            t.push(("meets_apply_threshold".into(), Json::Bool(chosen)));
            if keep_forever_.contains(&p) {
                t.push(("kept".into(), Json::Bool(true)));
            }
            if let Some(a) = planned_of.get(p.as_str()) {
                t.push(("marked".into(), Json::Str(a.to_string())));
            }
            if changed {
                t.push(("recoloured".into(), Json::Str(now.clone().unwrap())));
            }
            t.push(("path".into(), Json::Str(p.clone())));
            tracks.push(Json::Object(t));
        }
    }
    let gf = |x: f64| pyjson::float_repr(x);
    let mut out: Vec<(String, Json)> = vec![
        ("trained_at".into(), b.get("trained_at").map(plain).transpose()?.map_or_else(bad_value, Ok)?),
        ("model".into(), b.get("name").map(plain).transpose()?.unwrap_or(Json::Null)),
        ("accuracy".into(), b.get("metrics").map(plain).transpose()?.map_or_else(bad_value, Ok)?),
        ("note".into(), Json::Str("Tracks whose sound (in cross-validation, i.e. without having seen them) points to a \
            colour at least 1.5 steps from the one you gave them, biggest gap first. Some will \
            be the model's mistakes, some may be worth recolouring. gap = distance in colours \
            between yours and the prediction. confidence = how often tracks the model placed at this \
            position (in cross-validation) really were that colour or a neighbour of it.".into())),
        ("apply_threshold".into(), obj(vec![("min_gap", Json::Float(o.min_gap)), ("min_confidence", Json::Float(o.min_conf)),
                                             ("tracks_meeting_it", Json::Int(changes.len() as i64))])),
        ("tracks".into(), Json::List(tracks.clone())),
    ];
    if !keep_forever_.is_empty() {
        out.push(("always_kept".into(), Json::Int(keep_forever_.len() as i64)));
    }
    if recoloured > 0 {
        out.push(("recoloured_since_training".into(), Json::Int(recoloured)));
    }
    if !plan.is_empty() {
        out.push(("marked".into(), obj(["approve", "keep"].iter().map(|a| (*a, Json::Int(plan.iter().filter(|(_, x)| x == a).count() as i64))).collect())));
    }
    if !o.apply {
        out.push(("apply_hint".into(), Json::Str(format!("uv run dj-track-analyzer colors review --apply --dry-run  (previews recolouring the \
            {} tracks with gap >= {} and confidence >= {})", changes.len(), gf(o.min_gap), gf(o.min_conf)))));
        return Ok(Json::Object(out));
    }
    if !scale {
        return exit("--apply needs a scale model (this one treats colours as classes).");
    }
    if o.ask && !changes.is_empty() && !o.dry {
        lib_check_closed(false, "these changes")?;
        let names: HashMap<String, String> = tracks.iter().filter_map(|t| match (jkey(t, "path"), jkey(t, "file")) {
            (Some(Json::Str(p)), Some(Json::Str(f))) => Some((p.clone(), f.clone())),
            _ => None,
        }).collect();
        let asked = changes.clone();
        let (k, skipped, forever) = ask_each(&changes, &names)?;
        changes = k;
        out.push(("kept_your_colour".into(), Json::List(skipped.into_iter().map(Json::Str).collect())));
        let olds: HashMap<String, i64> = asked.iter().map(|(p, (o, _))| (p.clone(), *o)).collect();
        keep_forever(&forever, &olds)?;
        let said = |p: &str| {
            let (o, n) = asked.iter().find(|a| a.0 == p).unwrap().1;
            obj(vec![("yours", Json::Str(COLOR_NAMES[o as usize - 1].into())), ("model", Json::Str(COLOR_NAMES[n as usize - 1].into()))])
        };
        log_feedback("colour_keep", &forever.iter().map(|p| (Value::Text(p.clone()), said(p))).collect::<Vec<_>>())?;
        let no: Vec<(Value, Json)> = asked.iter().filter(|(p, _)| !changes.iter().any(|c| c.0 == *p) && !forever.contains(p))
            .map(|(p, _)| (Value::Text(p.clone()), said(p))).collect();
        log_feedback("colour_no", &no)?;
    }
    let mut tk_changed = false;
    if !changes.is_empty() || !o.planned {
        let t = set_colors(&changes, o.nml, o.dry)?;
        tk_changed = jkey(&t, "changed").is_some_and(Json::truthy);
        out.push(("traktor".into(), t));
        if !o.dry && tk_changed {
            out.push(("undo".into(), Json::Str("uv run dj-track-analyzer traktor --undo   (undoes the last change in your DJ app)".into())));
        }
    }
    if o.planned {
        let mut names: Vec<String> = keeps.iter().map(|p| s_of(jkey(listed[p], "file"))).collect::<Result<_, _>>()?;
        names.sort();
        if o.dry {
            out.push(("would_keep_always".into(), Json::List(names.into_iter().map(Json::Str).collect())));
        } else {
            let olds: HashMap<String, i64> = keeps.iter().map(|p| Ok((p.clone(), idx(&Json::Str(your(p)?))?))).collect::<Result<_, Error>>()?;
            keep_forever(&keeps, &olds)?;
            log_feedback("colour_keep", &keeps.iter().map(|p| Ok((Value::Text(p.clone()), obj(vec![
                ("yours", jkey(listed[p], "your_colour").cloned().unwrap_or(Json::Null)),
                ("model", jkey(listed[p], "sounds_like").cloned().unwrap_or(Json::Null))])))).collect::<Result<Vec<_>, Error>>()?)?;
            out.push(("kept_always".into(), Json::List(names.into_iter().map(Json::Str).collect())));
            let mut done: Vec<String> = changes.iter().map(|c| c.0.clone()).collect();
            done.extend(keeps.iter().cloned());
            unplan(&done)?;
        }
        out.push(("changed".into(), Json::Bool(!keeps.is_empty() || tk_changed)));
    }
    Ok(Json::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_sums_as_numpy() {
        let x: Vec<f64> = (0..11).map(|i| (i as f64 * 1.7).sin() * 3.1).collect();
        let y: Vec<f64> = (0..11).map(|i| (i as f64 * 0.9).cos() / 7.0).collect();
        for (n, want) in [(3, 0.29870191936651785), (4, 0.6693747929643639), (7, 0.20188437972537507), (11, 0.5047796184817975)] {
            assert_eq!(ddot(&x[..n], &y[..n]), want, "{n} values");
        }
    }

    #[test]
    fn positions_described_as_python() {
        let d = describe_position(2.5);
        assert_eq!((d.color, d.value, d.position, d.leaning), ("Orange", 2, 2.5, Some("Yellow")));
        let d = describe_position(3.74);
        assert_eq!((d.color, d.value, d.position, d.leaning), ("Green", 4, 3.74, Some("Yellow")));
        let d = describe_position(9.0);
        assert_eq!((d.color, d.value, d.leaning), ("Magenta", 7, None));
    }

    /// test_model_switches.py's both_mixes_colour_positions_by_the_measured_share (the bundles' positions stood in
    /// for, as Python's color_position was).
    #[test]
    fn both_mixes_colour_positions_by_the_measured_share() {
        let j = |t: &str| Cb::new(store::pyjson::loads(t).unwrap()).unwrap();
        let bs = |mode: &str| Bundles { own: Some(j(r#"{"who": "mine", "switch": {"auto": "both", "both_weight": 0.75}}"#)),
                                        starter: Some(j(r#"{"who": "starter", "starter": true}"#)), starter_ok: true,
                                        mode: mode.into(), inst: vec![], moods_present: vec![] };
        let at = |starter: Option<f64>| move |b: Option<&Cb>| -> Result<Option<Placed>, Error> {
            Ok(match b.and_then(|b| b.get("who")) {
                Some(Json::Str(w)) if w == "mine" => Some((6.0, None, None)),
                Some(_) => starter.map(|s| (s, None, None)),
                None => None,
            })
        };
        let pos = |mode: &str, starter: Option<f64>| bs(mode).predict_with(at(starter)).unwrap().unwrap().position;
        assert_eq!(pos("both", Some(2.0)), 5.0); // 0.75·6 + 0.25·2
        assert_eq!(pos("starter", Some(2.0)), 2.0);
        assert_eq!(pos("mine", Some(2.0)), 6.0);
        assert_eq!(pos("both", None), 6.0); // the starter can't place this track (a feature it needs is missing): yours alone
        assert!(bs("both").predict_with(at(None)).unwrap().unwrap().confidence.is_none());
    }

    #[test]
    fn spearman_and_times_as_python() {
        let v = [0.1, 0.5, 0.5, 0.2, 0.9, 0.3, 0.7, 0.7, 0.05, 0.6];
        let c = [1.0, 2.0, 2.0, 3.0, 7.0, 1.0, 5.0, 6.0, 1.0, 4.0];
        assert!((colortrain::spearman(&v, &c) - 0.8978715458702518).abs() < 1e-15);
        assert_eq!(colortrain::fmt_time(3725.5), "1:02:06");
        assert_eq!(colortrain::fmt_time(59.5), "1:00");
    }
}
