//! analysis.analyze_file in the binary (docs/RUST.md stage 14-3c): crates/analysis's pipeline with its hooks answered
//! here instead of in Python: the models loaded as style_models / mood_models / instrument_model / voice_model /
//! extra_heads / maest_model load them (TensorFlow C, the `tf` feature), the cache on its own connection, my genres
//! (crates/ml) and the colour (colors.rs). A child of native.rs.

use super::colors::{Bundles, Info, Track};
use super::*;
use analysis::pipeline::{self, CoreError, Hooks, Maest, Models, Net, Opts, Out, Styles};
use std::cell::RefCell;
use std::sync::Mutex;

use library::model_files::TF_VERSION;
const EFFNET_INPUT: &str = "serving_default_melspectrogram:0";
const EFFNET_OUTPUT: &str = "PartitionedCall:1";
const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];
const INSTRUMENT_MODEL: &str = "mtg_jamendo_instrument-discogs-effnet-1";
const VOICE_MODEL: &str = "voice_instrumental-discogs-effnet-1";
const EXTRA_HEADS: [&str; 2] = ["approachability", "engagement"];

/// A hook's error: Python's exception, as (its type's name, its message).
#[derive(Debug)]
pub struct Raised(pub String, pub String);


fn tensor(name: &str) -> String {
    if name.contains(':') { name.to_string() } else { format!("{name}:0") }
}

fn env_f(k: &str, default: f64) -> f64 {
    std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

/// analysis.USE_MAEST
pub fn use_maest() -> bool {
    !matches!(std::env::var("TRACK_ANALYZER_MAEST").as_deref(), Ok("0" | "false" | "no"))
}



/// The TensorFlow 2.15 C library, opened once (stage 15-5a), found by tflib::find (15-5b: TRACK_ANALYZER_TENSORFLOW,
/// the data folder's download, the checkout's .venv wheel until 15-9).
fn tensorflow() -> Result<(), String> {
    if nets::loaded().is_some() {
        return Ok(());
    }
    let lib = super::tflib::find().ok_or_else(super::tflib::missing)?;
    nets::load(&lib).map_err(|e| e.to_string())
}

/// _session(pb): the graph on TensorFlow C (its version checked as Python checks it).
fn session(pb: &Path) -> Result<nets::Session, String> {
    tensorflow()?;
    let v = nets::version().map_err(|e| e.to_string())?;
    if v != TF_VERSION {
        return Err(format!("TensorFlow C {v} is loaded; the models need {TF_VERSION}"));
    }
    nets::Session::load(pb).map_err(|e| e.to_string())
}

fn read_json(p: &Path) -> Result<Json, String> {
    let t = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    pyjson::loads(&t)
}

fn classes(meta: &Json) -> Result<Vec<String>, String> {
    match jkey(meta, "classes") {
        Some(Json::List(v)) => v.iter().map(|c| match c { Json::Str(s) => Ok(s.clone()), _ => Err("classes".to_string()) }).collect(),
        _ => Err("KeyError: 'classes'".into()),
    }
}

/// A head: its session and tensor names.
struct HeadM {
    sess: nets::Session,
    input: String,
    output: String,
}

impl HeadM {
    fn net(&self) -> Net<'_> {
        Net { sess: &self.sess, input: self.input.clone(), output: self.output.clone() }
    }
}

/// _load_head(name, default_output): the names from its metadata.
fn load_head(name: &str, default_output: &str) -> Result<(HeadM, Vec<String>), String> {
    let (pb, js) = (models_dir().join(format!("{name}.pb")), models_dir().join(format!("{name}.json")));
    let meta = read_json(&js)?;
    let schema = jkey(&meta, "schema");
    let names = |k: &str, purpose: bool| -> Vec<String> {
        match schema.and_then(|s| jkey(s, k)) {
            Some(Json::List(v)) => v.iter()
                .filter(|o| !purpose || matches!(jkey(o, "output_purpose"), Some(Json::Str(p)) if p == "predictions"))
                .filter_map(|o| match jkey(o, "name") { Some(Json::Str(s)) => Some(s.clone()), _ => None }).collect(),
            _ => vec![],
        }
    };
    let (ins, outs) = (names("inputs", false), names("outputs", true));
    let input = tensor(ins.first().map_or("model/Placeholder", |s| s.as_str()));
    let output = tensor(outs.first().map_or(default_output, |s| s.as_str()));
    let sess = session(&pb)?;
    Ok((HeadM { sess, input, output }, classes(&meta)?))
}

fn head_present(name: &str) -> bool {
    models_dir().join(format!("{name}.pb")).exists() && models_dir().join(format!("{name}.json")).exists()
}

/// Everything _core_models loads, once per process.
struct Loaded {
    /// (embedding graph, style head, classes), or style_models()'s RuntimeError
    styles: Result<(nets::Session, HeadM, Vec<String>), String>,
    moods: Vec<(String, HeadM, usize)>,
    instruments: Option<(HeadM, Vec<String>)>,
    voice: Option<(HeadM, usize)>,
    extras: Vec<(String, HeadM)>,
    keys: Vec<(String, String)>,
}

/// EffNet, the style head and its classes.
type StyleNets = (nets::Session, HeadM, Vec<String>);

/// style_models(): (EffNet, the style head, its classes), or the RuntimeError's text when they aren't downloaded; an
/// error loading them is raised (no `except` there).
fn load_styles() -> Result<Result<StyleNets, String>, Error> {
    if !models_present() {
        return Ok(Err("Style models are not downloaded yet. Run:  uv run dj-track-analyzer setup".into()));
    }
    let d = models_dir();
    let embed = session(&d.join("discogs-effnet-bs64-1.pb")).map_err(|e| Error::Py(format!("RuntimeError: {e}")))?;
    let head = HeadM { sess: session(&d.join("genre_discogs400-discogs-effnet-1.pb")).map_err(|e| Error::Py(format!("RuntimeError: {e}")))?,
                       input: tensor("serving_default_model_Placeholder"), output: "PartitionedCall:0".into() };
    let cl = classes(&read_json(&d.join("genre_discogs400-discogs-effnet-1.json")).map_err(Error::Unsupported)?).map_err(Error::Unsupported)?;
    Ok(Ok((embed, head, cl)))
}

/// analysis.track_embedding's decode and EffNet on a cache miss, with only the style models loaded (as
/// run_style_model loads them).
pub(super) struct Embedder(Result<StyleNets, String>);

impl Embedder {
    pub(super) fn new() -> Result<Embedder, Error> {
        if std::env::var_os("TF_CPP_MIN_LOG_LEVEL").is_none() {
            unsafe { std::env::set_var("TF_CPP_MIN_LOG_LEVEL", "3") };
        }
        Ok(Embedder(load_styles()?))
    }

    /// (seconds at 16 kHz, emb_mean, acts_mean), or Python's `str(err)`.
    pub(super) fn embed(&self, path: &str) -> Result<(f64, Vec<f32>, Vec<f32>), String> {
        let styles = self.0.as_ref().map(|(e, h, c)| Styles {
            embed: Net { sess: e, input: EFFNET_INPUT.into(), output: EFFNET_OUTPUT.into() },
            head: h.net(),
            classes: c.clone(),
        }).map_err(Clone::clone);
        pipeline::track_embedding(Path::new(path), &styles, env_f("TRACK_ANALYZER_MAIN_SECTION_DB", 6.0))
    }
}

fn load_models() -> Result<Loaded, Error> {
    let keys = (0..24).map(|i| (crate::media::key_name(i), crate::media::camelot_of(i))).collect();
    let none = |styles: String, keys| Loaded { styles: Err(styles), moods: vec![], instruments: None, voice: None, extras: vec![], keys };
    let (embed, head, cl) = match load_styles()? {
        Ok(s) => s,
        Err(e) => return Ok(none(e, keys)),
    };
    let d = models_dir();
    let mut moods = vec![];
    for m in MOODS {
        let (pb, js) = (d.join(format!("mood_{m}-discogs-effnet-1.pb")), d.join(format!("mood_{m}-discogs-effnet-1.json")));
        if !(pb.exists() && js.exists()) {
            continue;
        }
        let got = (|| -> Result<(HeadM, usize), String> {
            let c = classes(&read_json(&js)?)?;
            let idx = c.iter().position(|x| x == m).unwrap_or(0);
            Ok((HeadM { sess: session(&pb)?, input: tensor("model/Placeholder"), output: tensor("model/Softmax") }, idx))
        })();
        match got {
            Ok((h, idx)) => moods.push((m.to_string(), h, idx)),
            Err(e) => host::log(&format!("mood model {m} unavailable ({e})")),
        }
    }
    // instrument_classes() / instrument_model() / voice_model() / extra_heads()
    let inst_classes = if head_present(INSTRUMENT_MODEL) {
        read_json(&d.join(format!("{INSTRUMENT_MODEL}.json"))).and_then(|m| classes(&m)).unwrap_or_default()
    } else {
        vec![]
    };
    let instruments = if head_present(INSTRUMENT_MODEL) && !inst_classes.is_empty() {
        match load_head(INSTRUMENT_MODEL, "model/Sigmoid") {
            Ok((h, _)) => Some((h, inst_classes)),
            Err(e) => {
                host::log(&format!("instrument model unavailable ({e})"));
                None
            }
        }
    } else {
        None
    };
    let voice = if head_present(VOICE_MODEL) {
        match load_head(VOICE_MODEL, "model/Softmax") {
            Ok((h, c)) => match c.iter().position(|x| x == "voice") {
                Some(i) => Some((h, i)),
                None => {
                    host::log("vocals model unavailable ('voice' is not in list)");
                    None
                }
            },
            Err(e) => {
                host::log(&format!("vocals model unavailable ({e})"));
                None
            }
        }
    } else {
        None
    };
    let mut extras = vec![];
    for h in EXTRA_HEADS {
        let name = format!("{h}_regression-discogs-effnet-1");
        if head_present(&name) {
            match load_head(&name, "model/Identity") {
                Ok((m, _)) => extras.push((h.to_string(), m)),
                Err(e) => host::log(&format!("{h} model unavailable ({e})")),
            }
        }
    }
    Ok(Loaded { styles: Ok((embed, head, cl)), moods, instruments, voice, extras, keys })
}

impl Loaded {
    fn models<'a>(&'a self, rules: &'a [analysis::Rule], keynet: Option<&'a features::keycnn::KeyNet>) -> Models<'a> {
        Models {
            styles: self.styles.as_ref().map(|(e, h, c)| Styles {
                embed: Net { sess: e, input: EFFNET_INPUT.into(), output: EFFNET_OUTPUT.into() },
                head: h.net(),
                classes: c.clone(),
            }).map_err(Clone::clone),
            moods: self.moods.iter().map(|(n, h, i)| (n.clone(), h.net(), *i)).collect(),
            instruments: self.instruments.as_ref().map(|(h, c)| (h.net(), c.clone())),
            voice: self.voice.as_ref().map(|(h, i)| (h.net(), *i)),
            extras: self.extras.iter().map(|(n, h)| (n.clone(), h.net())).collect(),
            keynet,
            keys: self.keys.clone(),
            rules,
        }
    }
}

/// maest_model()'s state: loaded on first use; disabled with its reason after a failure (for the process).
struct MaestState {
    model: Option<(nets::Session, String, String, String)>,
    classes: Vec<String>,
    disabled: bool,
    why: Option<String>,
}

static MAEST: std::sync::OnceLock<Mutex<MaestState>> = std::sync::OnceLock::new();

fn maest_state() -> &'static Mutex<MaestState> {
    MAEST.get_or_init(|| Mutex::new(MaestState { model: None, classes: vec![], disabled: false, why: None }))
}

/// maest_model(): (session, input, predictions, embeddings) or None, its failure kept for the process.
fn maest_model() -> Option<&'static (nets::Session, String, String, String)> {
    let st = maest_state();
    let mut s = st.lock().unwrap();
    if s.disabled {
        return None;
    }
    if !(use_maest() && maest_present()) {
        s.disabled = true;
        s.why = Some(if use_maest() { "not installed" } else { "turned off" }.into());
        return None;
    }
    if s.model.is_none() {
        let got = (|| -> Result<_, String> {
            let meta = read_json(&models_dir().join(MAEST_JSON))?;
            let outs: Vec<(Option<String>, String)> = match jkey(&meta, "schema").and_then(|x| jkey(x, "outputs")) {
                Some(Json::List(v)) => v.iter().map(|o| {
                    let p = match jkey(o, "output_purpose") { Some(Json::Str(s)) => Some(s.clone()), _ => None };
                    match jkey(o, "name") { Some(Json::Str(n)) => Ok((p, n.clone())), _ => Err("KeyError: 'name'".to_string()) }
                }).collect::<Result<_, _>>()?,
                _ => return Err("KeyError: 'schema'".into()),
            };
            let find = |k: &str, d: &str| outs.iter().rev().find(|o| o.0.as_deref() == Some(k)).map_or(d.to_string(), |o| o.1.clone());
            let pred = find("predictions", "PartitionedCall/Identity_13");
            let emb = find("embeddings", "PartitionedCall/Identity_7");
            let input = match jkey(&meta, "schema").and_then(|x| jkey(x, "inputs")) {
                Some(Json::List(v)) => match v.first().and_then(|i| jkey(i, "name")) {
                    Some(Json::Str(n)) => n.clone(),
                    _ => "melspectrogram".into(),
                },
                _ => "melspectrogram".into(),
            };
            let sess = session(&models_dir().join(MAEST_PB))?;
            Ok((sess, tensor(&input), tensor(&pred), tensor(&emb), classes(&meta)?))
        })();
        match got {
            Ok((sess, i, p, e, c)) => {
                s.model = Some((sess, i, p, e));
                s.classes = c;
            }
            Err(e) => {
                s.disabled = true;
                s.why = Some(format!("failed to load: {e}"));
                host::log(&format!("MAEST model unavailable ({e}); using EffNet only"));
                return None;
            }
        }
    }
    // the session lives for the process (as Python's module-level _maest)
    let m: *const (nets::Session, String, String, String) = s.model.as_ref().unwrap();
    Some(unsafe { &*m })
}

/// run_maest's `except`: the reason kept, the line said.
fn maest_failed(err: &str) {
    maest_state().lock().unwrap().why = Some(format!("failed on this track: {err}"));
    host::log(&format!("MAEST failed on this track ({err}); its genre uses EffNet only"));
}

/// maest_model() as the pipeline takes it.
fn maest_net() -> Option<Maest<'static>> {
    maest_model().map(|(s, i, p, e)| Maest { sess: s, input: i.clone(), pred: p.clone(), emb: e.clone() })
}

/// my genres: the model and classes (analysis.my_genre_model), loaded once per process.
type MyGenre = Option<(ml::Model, Vec<String>)>;

/// predict_my_genres(emb, top, nearest)[0] as its list of {"genre", "confidence"}, or None.
fn predict_my_genre(m: &MyGenre, emb: &[f32], top: usize, nearest: bool) -> Result<Option<Json>, Raised> {
    let Some((model, classes)) = m else { return Ok(None) };
    let x: Vec<f64> = emb.iter().map(|v| *v as f64).collect();
    if x.iter().any(|v| !v.is_finite()) {
        return Err(Raised("ValueError".into(), "Input X contains NaN.".into()));
    }
    let p = model.predict_proba(&x, 1).map_err(|e| Raised("ValueError".into(), e))?;
    // np.argsort(p)[::-1]
    let mut order = crate::cuebars::argsort(&p);
    order.reverse();
    if classes[order[0]] == OTHER_GENRE && !nearest {
        return Ok(None);
    }
    let list: Vec<Json> = order.iter().filter(|&&i| classes[i] != OTHER_GENRE).take(top).map(|&i| {
        Json::Object(vec![("genre".into(), Json::Str(classes[i].clone())),
                          ("confidence".into(), Json::Float(analysis::np::py_round(p[i], 3)))])
    }).collect();
    Ok(Some(Json::List(list)))
}

fn truthy_json(j: &Option<Json>) -> bool {
    matches!(j, Some(Json::List(v)) if !v.is_empty())
}

/// The hooks for one file.
struct AppHooks<'a> {
    path: String,
    progress: bool,
    t0: f64,
    cache: RefCell<host::Con>,
    my_genre: &'a MyGenre,
    colours: &'a RefCell<Option<Bundles>>,
    /// a tempo view's run: the ratio its cache's recovery divides the file's length by (the stretched length)
    view_ratio: Option<f64>,
}

fn out_json(v: &Out<Json>) -> Json {
    match v {
        Out::Null => Json::Null,
        Out::Bool(b) => Json::Bool(*b),
        Out::Int(i) => Json::Int(*i),
        Out::Float(x) => Json::Float(*x),
        Out::Str(s) => Json::Str(s.clone()),
        Out::List(l) => Json::List(l.iter().map(out_json).collect()),
        Out::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), out_json(v))).collect()),
        Out::Obj(o) => o.clone(),
    }
}

impl Hooks for AppHooks<'_> {
    type Obj = Json;
    type Error = Raised;

    fn runtime_message(&self, err: &CoreError<Raised>) -> Option<String> {
        match err {
            CoreError::Runtime(s) => Some(s.clone()),
            CoreError::Nets(nets::Error::Other(s)) => Some(s.clone()),
            CoreError::Hook(Raised(t, m)) if t == "RuntimeError" => Some(m.clone()),
            CoreError::Store(store::Error::Backend(b)) => Some(b.to_string()),
            _ => None,
        }
    }

    fn say(&self, msg: &str) -> Result<(), Raised> {
        if self.progress {
            host::log(&format!("[{:5.1}s] {msg}", library::scanloop::now() - self.t0));
        }
        Ok(())
    }

    fn log(&self, msg: &str) -> Result<(), Raised> {
        host::log(msg);
        Ok(())
    }

    fn meter(&self, line: &str, last: bool) -> Result<(), Raised> {
        use std::io::Write;
        let mut e = std::io::stderr();
        let _ = write!(e, "\r{line}{}", if last { "\n" } else { "" });
        let _ = e.flush();
        Ok(())
    }

    fn stretch(&self, stereo: Vec<f32>, sr: f64, src: f64, dst: f64) -> Result<Vec<f32>, Raised> {
        if self.view_ratio.is_none() {
            return Err(Raised("RuntimeError".into(), "the tempo stretch outside a tempo view".into())); // no tempo there
        }
        super::webmedia::stretch_analysis(&stereo, sr as u32, src, dst).map_err(|e| match e {
            Error::Py(m) if m.starts_with("SystemExit: ") => Raised("SystemExit".into(), m[12..].into()), // Rubber Band missing
            Error::Py(m) => match m.split_once(": ") {
                Some((t, rest)) if !t.contains(' ') => Raised(t.into(), rest.into()),
                _ => Raised("RuntimeError".into(), m),
            },
            Error::Io(e) => Raised("OSError".into(), e.to_string()),
            e => Raised("RuntimeError".into(), format!("{e:?}")),
        })
    }

    fn sql<R, F>(&self, f: F) -> Result<R, CoreError<Raised>>
    where
        F: FnOnce(&mut dyn store::Sql, store::Length) -> store::Result<R>,
    {
        let p = self.path.clone();
        let r = self.view_ratio.unwrap_or(1.0);
        let mut len = move || -> Result<Option<f64>, store::BoxError> { Ok(tags::audio_length(Path::new(&p)).map(|l| l / r)) };
        let mut c = self.cache.borrow_mut();
        match f(&mut *c, &mut len) {
            Ok(r) => {
                c.commit().map_err(|e| CoreError::Store(store::Error::Backend(e)))?;
                Ok(r)
            }
            Err(e) => {
                let _ = c.0.execute_batch("ROLLBACK"); // `with con:` on an exception
                Err(CoreError::Store(e))
            }
        }
    }

    fn maest(&self) -> Result<Option<Maest<'_>>, Raised> {
        Ok(maest_net())
    }

    fn maest_classes(&self) -> Result<Vec<String>, Raised> {
        maest_model();
        Ok(maest_state().lock().unwrap().classes.clone())
    }

    fn maest_why(&self) -> Result<Option<String>, Raised> {
        Ok(maest_state().lock().unwrap().why.clone())
    }

    fn maest_failed(&self, err: &str) -> Result<(), Raised> {
        maest_failed(err);
        Ok(())
    }

    fn key_logits(&self, _mono44: &[f32]) -> Result<Vec<f64>, Raised> {
        // keycnn's numpy path on audio the Rust net refuses (under ~1.8 s) raises this at every such length
        Err(Raised("ValueError".into(), "window shape cannot be larger than input array shape".into()))
    }

    fn my_genre(&self, emb_mean: &[f32]) -> Result<(Option<Json>, Option<Json>), Raised> {
        let mine = predict_my_genre(self.my_genre, emb_mean, 3, false)?;
        let nearest = predict_my_genre(self.my_genre, emb_mean, 1, true)?;
        let first = match nearest {
            Some(Json::List(v)) if !v.is_empty() => Some(v[0].clone()),
            _ => None,
        };
        Ok((truthy_json(&mine).then(|| mine.unwrap()), first))
    }

    fn segment_my_genre(&self, emb_mean: &[f32]) -> Result<Option<String>, Raised> {
        Ok(match predict_my_genre(self.my_genre, emb_mean, 1, false)? {
            Some(Json::List(v)) if !v.is_empty() => {
                let g = match jkey(&v[0], "genre") { Some(Json::Str(s)) => s.clone(), _ => String::new() };
                let c = jkey(&v[0], "confidence").and_then(jnum).unwrap_or(0.0);
                Some(format!("{g} {c:.2}"))
            }
            _ => None,
        })
    }

    fn color(&self, emb_mean: &[f32], acts_mean: &[f32], info: &Out<Json>, maest_emb: Option<&[f32]>,
             instruments: Option<&Out<Json>>, extra: &Out<Json>) -> Result<Option<Json>, Raised> {
        let num = |k: &str| match info.get(k) {
            Some(Out::Int(i)) => Some(*i as f64),
            Some(Out::Float(x)) => Some(*x),
            _ => None,
        };
        let inf = Info {
            bpm: num("bpm"), lufs: num("lufs"), lr: num("loudness_range"),
            key: match info.get("key") { Some(Out::Str(s)) => Some(s.clone()), _ => None },
            ks: num("key_strength"),
            moods: MOODS.map(|m| num(&format!("mood_{m}"))),
        };
        let inst = instruments.map(out_json);
        let ex = out_json(extra);
        let t = Track { emb: emb_mean, acts: acts_mean, info: &inf, maest: maest_emb, instruments: inst.as_ref(), extra: Some(&ex) };
        let err = |e: Error| Raised("RuntimeError".into(), format!("{e:?}"));
        let mut b = self.colours.borrow_mut();
        if b.is_none() {
            *b = Some(Bundles::read().map_err(err)?);
        }
        let Some(p) = b.as_ref().unwrap().predict(&t).map_err(err)? else { return Ok(None) };
        let mut o = vec![("color".to_string(), Json::Str(p.color.into())), ("value".into(), Json::Int(p.value)),
                         ("position".into(), Json::Float(p.position))];
        if let Some(l) = p.leaning {
            o.push(("leaning".into(), Json::Str(l.into())));
        }
        o.push(("confidence".into(), p.confidence.map_or(Json::Null, Json::Float)));
        Ok(Some(Json::Object(o)))
    }
}

/// A track of a tempo view's scan (tempo._scan_one's job): the view's BPM, the track's own (Traktor's) BPM the stretch
/// starts from, the BPM we measured at its own tempo (for the colour model), and the ratio the cache's recovery scales
/// the file's length by: view BPM / src, this run's stretch (docs/notes/bugs.md: Python's in-process run used the
/// view's previous source BPM, so a track whose file and BPM both changed got its old stretch's analysis back).
pub(super) struct View {
    pub bpm: f64,
    pub src: f64,
    pub own: Option<f64>,
    pub ratio: f64,
}

/// What a process loads once: the models, the rules, KeyNet, my genres, the colour bundles.
pub(super) struct Analyzer {
    loaded: Loaded,
    rules: Vec<analysis::Rule>,
    my_genre: MyGenre,
    colours: RefCell<Option<Bundles>>,
}

/// _pool_workers()
pub(super) fn pool_workers() -> usize {
    let n = std::thread::available_parallelism().map_or(4, |n| n.get());
    (n / 2).clamp(1, 5)
}

/// What analyze_file gave: the result, or a mix up to its timeline (mix.rs's steps come next).
pub(super) enum Analysed {
    Done(Json),
    Mix(Box<MixOut>),
}

/// A mix as analyze_core leaves it: the result up to the timeline, the timeline, what the steps after it need, and
/// when the analysis started (its analysis_seconds count from there).
pub(super) struct MixOut {
    pub result: Json,
    pub timeline: Option<Json>,
    pub st: pipeline::MixState,
    pub t0: f64,
}

/// time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
pub(super) fn utc_now() -> String {
    utc_stamp(std::time::SystemTime::now())
}

impl Analyzer {
    /// dj_genres.json's rules
    pub(super) fn rules(&self) -> &[analysis::Rule] {
        &self.rules
    }

    /// style_classes() (the style head's classes), None when the style models didn't load
    pub(super) fn style_classes(&self) -> Option<&[String]> {
        self.loaded.styles.as_ref().ok().map(|s| &s.2[..])
    }

    pub(super) fn new() -> Result<Analyzer, Error> {
        if std::env::var_os("TF_CPP_MIN_LOG_LEVEL").is_none() {
            // analysis.py's os.environ.setdefault("TF_CPP_MIN_LOG_LEVEL", "3"): read when TensorFlow first logs
            unsafe { std::env::set_var("TF_CPP_MIN_LOG_LEVEL", "3") };
        }
        let my_genre = my_genre_model()?.map(|(m, c, _)| (m, c));
        Ok(Analyzer { loaded: load_models()?, rules: dj_rules()?, my_genre, colours: RefCell::new(None) })
    }

    /// analyze_file(path, timeline=..., genre_bpm=..., progress=...) for a track (no tracklist, no tempo).
    pub(super) fn analyze(&self, path: &str, segment_seconds: Option<f64>, timeline: bool, genre_bpm: Option<f64>,
                          progress: bool) -> Result<Result<Analysed, Raised>, Error> {
        self.run(path, segment_seconds, timeline, genre_bpm, progress, None)
    }

    /// tempo._scan_one's analyze_file(path, timeline=False, genre_bpm=bpm, tempo=(src, bpm), own_bpm=own) with the
    /// view's cache (tempo.use_view).
    pub(super) fn analyze_view(&self, path: &str, v: &View) -> Result<Result<Analysed, Raised>, Error> {
        self.run(path, None, false, Some(v.bpm), false, Some(v))
    }

    fn run(&self, path: &str, segment_seconds: Option<f64>, timeline: bool, genre_bpm: Option<f64>, progress: bool,
           view: Option<&View>) -> Result<Result<Analysed, Raised>, Error> {
        let p = crate::media::resolve_audio(path).map_err(Error::Py)?;
        let t0 = library::scanloop::now();
        let p = p.to_string_lossy().into_owned();
        if progress {
            host::log(&format!("[{:5.1}s] decoding {}", library::scanloop::now() - t0, Path::new(&p).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
        }
        let (cache_db, version) = match view {
            None => (host::home().join("cache.db"), CACHE_VERSION.to_string()),
            Some(v) => {
                let vh = super::view_home(v.bpm);
                std::fs::create_dir_all(&vh)?;
                (vh.join("cache.db"), super::colors::view_version(v.bpm))
            }
        };
        let mut cache = Con::open(&cache_db).map_err(sql)?;
        store::ensure_schema(&mut cache, &version).map_err(un)?;
        let h = AppHooks { path: p.clone(), progress, t0, cache: RefCell::new(cache), my_genre: &self.my_genre, colours: &self.colours,
                           view_ratio: view.map(|v| v.ratio) };
        let silence = 10f64.powf(-60.0 / 20.0); // tracklist.SILENCE
        let o = Opts {
            path: p, segment_seconds, timeline, genre_bpm, tempo: view.map(|v| (v.src, v.bpm)), own_bpm: view.and_then(|v| v.own),
            bpm_min: env_f("TRACK_ANALYZER_BPM_MIN", 85.0), bpm_max: env_f("TRACK_ANALYZER_BPM_MAX", 220.0),
            bpm_range: format!("{}-{}", tt::fmt_g(env_f("TRACK_ANALYZER_BPM_MIN", 85.0)), tt::fmt_g(env_f("TRACK_ANALYZER_BPM_MAX", 220.0))),
            mix_threshold: env_f("TRACK_ANALYZER_MIX_THRESHOLD", 720.0), use_maest: use_maest(),
            maest_blocks: (env_f("TRACK_ANALYZER_MAEST_BLOCKS", 3.0) as i64).max(1) as usize, maest_weight: 0.6,
            main_section_db: env_f("TRACK_ANALYZER_MAIN_SECTION_DB", 6.0), silence, cache_version: version,
            workers: pool_workers(), my_genre_model: self.my_genre.is_some(),
        };
        let keynet = crate::media::keynet().ok();
        let m = self.loaded.models(&self.rules, keynet);
        let out = match pipeline::analyze(&h, &o, &m) {
            Ok(o) => o,
            Err(CoreError::Hook(r)) => return Ok(Err(r)),
            Err(CoreError::Runtime(s)) => return Ok(Err(Raised("RuntimeError".into(), s))),
            Err(CoreError::Value(s)) => return Ok(Err(Raised("ValueError".into(), s))),
            // the decoder's errors as Python's _av_decode raises them (crates/py audio_err): a file that isn't audio
            // is a ValueError "can't open …", not this run's RuntimeError (docs/notes/bugs.md)
            Err(CoreError::Audio(audio::Error::NotFound(s))) => return Ok(Err(Raised("FileNotFoundError".into(), s))),
            Err(CoreError::Audio(audio::Error::Other(s))) => return Ok(Err(Raised("ValueError".into(), s))),
            Err(e) => return Ok(Err(Raised("RuntimeError".into(), format!("{e:?}")))),
        };
        if let Some(st) = out.mix {
            return Ok(Ok(Analysed::Mix(Box::new(MixOut { result: out_json(&out.result), timeline: out.timeline.as_ref().map(out_json),
                                                          st, t0 }))));
        }
        let mut r = out_json(&out.result);
        if let (Json::Object(m), Some(t)) = (&mut r, &out.timeline) {
            m.push(("timeline".into(), out_json(t)));
        }
        if let Json::Object(m) = &mut r {
            m.push(("analysis_seconds".into(), Json::Float(analysis::np::py_round(library::scanloop::now() - t0, 1))));
            m.push(("analysed_at".into(), Json::Str(utc_stamp(std::time::SystemTime::now()))));
        }
        Ok(Ok(Analysed::Done(r)))
    }
}

/// time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
fn utc_stamp(t: std::time::SystemTime) -> String {
    let s = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // days to civil date (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// analysis.my_genres_mode() (to_row's `mode` for an analysed track); "starter" when the model can't be read here.
pub(super) fn scan_mode() -> String {
    let ready = my_genre_model().ok().flatten().is_some_and(|m| m.2);
    my_genres_mode(ready).unwrap_or_else(|_| "starter".into())
}

// ---- the deep listening pass ----------------------------------------------------------------------------------------

/// analysis.deep_features in a process of the deep listening pass (colors._deep_one): the heads loaded once, when the
/// first track asks for them, as Python's worker loads them.
pub(super) struct Deeper(Loaded);

thread_local! {
    static DEEPER: RefCell<Option<Result<Deeper, String>>> = const { RefCell::new(None) };
}

/// colors._deep_one(path), the worker's job: [path, MAEST's embedding is there, None] or [path, false, the error as
/// f"{type(err).__name__}: {err}"].
pub(crate) fn deep_job(j: &Json) -> Json {
    let path = match j { Json::Str(s) => s.clone(), _ => String::new() };
    let got = DEEPER.with(|d| {
        let mut d = d.borrow_mut();
        if d.is_none() {
            *d = Some(Deeper::new().map_err(|e| super::scanhost::err_text(&e)));
        }
        let dp = d.as_ref().unwrap().as_ref().map_err(Clone::clone)?;
        dp.features(&path).map_err(|e| super::scanhost::err_text(&e))
    });
    let (ok, err) = match got {
        Ok(ok) => (ok, Json::Null),
        Err(e) => (false, Json::Str(e)),
    };
    Json::List(vec![Json::Str(path), Json::Bool(ok), err])
}

/// analysis.maest_available(): turned on, downloaded, and not failed to load in this process.
fn maest_available() -> bool {
    use_maest() && maest_present() && !maest_state().lock().unwrap().disabled
}

impl Deeper {
    fn new() -> Result<Deeper, Error> {
        if std::env::var_os("TF_CPP_MIN_LOG_LEVEL").is_none() {
            unsafe { std::env::set_var("TF_CPP_MIN_LOG_LEVEL", "3") };
        }
        Ok(Deeper(load_models()?))
    }

    /// deep_missing(hit) with the heads this process loaded.
    fn missing(&self, hit: Option<&store::Deep>) -> Result<bool, Error> {
        let Some((maest, moods, inst, extra)) = hit else { return Ok(true) };
        let has = |d: Option<&Json>, k: &str| matches!(d, Some(Json::Object(o)) if o.iter().any(|(n, _)| n == k));
        if (maest.is_none() && maest_available()) || self.0.moods.iter().any(|(m, _, _)| !has(Some(moods), m)) {
            return Ok(true);
        }
        // instruments_missing: nothing when neither the tagger nor the vocals head loaded
        if (self.0.instruments.is_some() || self.0.voice.is_some())
            && super::colors::instrument_features()?.iter().any(|k| !has(inst.as_ref(), k))
        {
            return Ok(true);
        }
        let extras = analysis::ARC_FEATURES.iter().copied().chain(self.0.extras.iter().map(|e| e.0.as_str()));
        Ok(extras.into_iter().any(|k| !has(extra.as_ref(), k)))
    }

    /// deep_features(Path(path))[0] is not None.
    fn features(&self, path: &str) -> Result<bool, Error> {
        let mut cache = super::colors::Cache::normal();
        let hit = cache.deep(path)?;
        if !self.missing(hit.as_ref())? {
            return Ok(hit.is_some_and(|h| h.0.is_some()));
        }
        let cached_maest = hit.as_ref().and_then(|h| h.0.clone());
        let run_maest = hit.is_none() || (cached_maest.is_none() && maest_available());
        let blocks = (env_f("TRACK_ANALYZER_MAEST_BLOCKS", 3.0) as i64).max(1) as usize;
        let rules: [analysis::Rule; 0] = [];
        let m = self.0.models(&rules, None);
        let log = |s: &str| -> Result<(), Error> {
            host::log(s);
            Ok(())
        };
        let net = maest_net;
        let d = {
            let mut put = |d: f64, e: &[f32], a: &[f32]| cache.put_emb(path, d, e, a);
            pipeline::deep_features(Path::new(path), &m, run_maest.then_some((&net as &dyn Fn() -> Option<Maest<'static>>, blocks)),
                                    env_f("TRACK_ANALYZER_MAIN_SECTION_DB", 6.0), &mut put, &log)
        };
        let d = match d {
            Ok(d) => d,
            Err(CoreError::Hook(e)) => return Err(e),
            Err(CoreError::Runtime(s)) => return Err(Error::Py(format!("RuntimeError: {s}"))),
            Err(CoreError::Value(s)) => return Err(Error::Py(format!("ValueError: {s}"))),
            Err(CoreError::Audio(audio::Error::NotFound(s))) => return Err(Error::Py(format!("FileNotFoundError: {s}"))),
            Err(CoreError::Audio(audio::Error::Other(s))) => return Err(Error::Py(format!("ValueError: {s}"))),
            Err(e) => return Err(Error::Py(format!("RuntimeError: {e:?}"))),
        };
        let bytes = |x: &[f32]| x.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
        // deep_features: (styles, embedding) from run_maest when it ran, else the cached embedding
        let (styles, emb) = match d.maest {
            Some(Ok((s, e))) => (Some(bytes(&s)), Some(bytes(&e))),
            Some(Err(e)) => {
                maest_failed(&e);
                (None, None)
            }
            None if run_maest => (None, None),
            None => (None, cached_maest),
        };
        cache.put_deep(path, emb.as_deref(), &d.moods, d.instruments.as_ref(), Some(&d.extra), styles.as_deref())?;
        Ok(emb.is_some())
    }
}
