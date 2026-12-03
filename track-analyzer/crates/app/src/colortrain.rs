//! colors.train (docs/RUST.md stage 14-3b-2): learn your colour scale from the tracks you coloured. The candidates
//! cross-validated and the chosen one fitted by crates/ml (as colors._cv and _fit call them), the baseline, the
//! per-colour scores, the biggest disagreements, the scale check, the instruments that move with your colours
//! (scipy's spearmanr), the switch measured against the starter (with analysis.track_hash), the bundle as ml.save
//! writes it, then the predictions, every tempo view and `--use`. Native only when the deep listening pass has
//! nothing to do (every scanned track's MAEST, moods, instruments and extras cached) and every coloured track's
//! embedding is cached; otherwise the whole command is Python's (it decodes and runs the models). A child of
//! colors.rs.

use super::*;
use ml::train::Kind;
use std::time::Instant;

const MIN_TRACKS: usize = 30;
const ARC_FEATURES: [&str; 5] = ["drop_lift_db", "intro_sec", "breakdown_share", "longest_break_sec", "dynamics_db"];
const EXTRA_HEADS: [&str; 2] = ["approachability", "engagement"];

/// colors.CANDIDATES: (name, feature set, kind, calibrate)
const CANDIDATES: [(&str, &str, &str, bool); 17] = [
    ("scale, MAEST", "maest", "scale", false),
    ("scale, MAEST, calibrated", "maest", "scale", true),
    ("scale, MAEST + sound", "maest+sound", "scale", false),
    ("scale, MAEST + sound, calibrated", "maest+sound", "scale", true),
    ("scale, MAEST + sound, descriptors weighted", "maest+sound+descriptors", "scale", false),
    ("scale, MAEST + sound, descriptors weighted, calibrated", "maest+sound+descriptors", "scale", true),
    ("scale, MAEST + sound + instruments", "maest+sound+instruments", "scale", false),
    ("scale, MAEST + instruments", "maest+instruments", "scale", false),
    ("scale, instruments", "instruments", "scale", false),
    ("colours as classes, MAEST + instruments", "maest+instruments", "classes", false),
    ("colours as classes, MAEST", "maest", "classes", false),
    ("scale, sound", "sound", "scale", false),
    ("scale, sound, calibrated", "sound", "scale", true),
    ("scale, styles, calibrated", "styles", "scale", true),
    ("scale, all, calibrated", "all", "scale", true),
    ("colours as classes, all", "all", "classes", false),
    ("nearest neighbours, all", "all", "knn", false),
];

/// analysis.fmt_time(sec)
pub(super) fn fmt_time(sec: f64) -> String {
    let s = sec.round_ties_even() as i64;
    let (h, rem) = (s.div_euclid(3600), s.rem_euclid(3600));
    let (m, s) = (rem / 60, rem % 60);
    if h != 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// repr(float)
fn fr(x: f64) -> String {
    pyjson::float_repr(x)
}

/// colors._metrics(pos, y, hard), in its order.
fn metrics(pos: &[f64], y: &[i64], hard: &[i64]) -> Vec<(&'static str, f64)> {
    let n = y.len() as f64;
    let err: Vec<f64> = pos.iter().zip(y).map(|(p, y)| (p - *y as f64).abs()).collect();
    let exact = hard.iter().zip(y).filter(|(h, y)| h == y).count() as f64 / n;
    let one = hard.iter().zip(y).filter(|(h, y)| (**h - **y).abs() <= 1).count() as f64 / n;
    let mut cs: Vec<i64> = y.to_vec();
    cs.sort();
    cs.dedup();
    let per: Vec<f64> = cs.iter().map(|c| {
        let e: Vec<f64> = err.iter().zip(y).filter(|(_, y)| *y == c).map(|(e, _)| *e).collect();
        library::tempo::np_mean(&e)
    }).collect();
    vec![("exact", np::py_round(exact, 3)), ("within_one_colour", np::py_round(one, 3)),
         ("average_error_in_colours", np::py_round(library::tempo::np_mean(&err), 2)),
         ("average_error_per_colour", np::py_round(library::tempo::np_mean(&per), 2))]
}

fn mget(m: &[(&str, f64)], k: &str) -> f64 {
    m.iter().find(|x| x.0 == k).unwrap().1
}

fn mkey(m: &[(&str, f64)]) -> (f64, f64) {
    (mget(m, "average_error_per_colour"), mget(m, "average_error_in_colours"))
}

fn lt(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// The metrics as JSON
fn mjson(m: &[(&str, f64)]) -> Json {
    obj(m.iter().map(|(k, v)| (*k, Json::Float(*v))).collect())
}

/// str(dict) of the metrics
fn mrepr(m: &[(&str, f64)]) -> String {
    format!("{{{}}}", m.iter().map(|(k, v)| format!("'{k}': {}", fr(*v))).collect::<Vec<_>>().join(", "))
}

fn clip_round(p: f64) -> i64 {
    p.round_ties_even().clamp(1.0, NCOL as f64) as i64
}

/// analysis.deep_missing(hit), with the heads that are downloaded counted as loaded.
pub(super) struct Heads {
    maest: bool,
    moods: Vec<&'static str>,
    instruments: Option<Vec<String>>,
    extras: Vec<&'static str>,
}

impl Heads {
    pub(super) fn now() -> Result<Heads, Error> {
        let use_maest = !matches!(std::env::var("TRACK_ANALYZER_MAEST").unwrap_or("1".into()).as_str(), "0" | "false" | "no");
        let maest = use_maest && ["discogs-maest-30s-pw-519l-2.pb", "discogs-maest-30s-pw-519l-2.json"].iter().all(|f| models_dir().join(f).exists());
        let inst = head_present(INSTRUMENT_MODEL) && !instrument_classes()?.is_empty();
        let instruments = if inst || head_present(VOICE_MODEL) { Some(instrument_features()?) } else { None };
        let extras = EXTRA_HEADS.iter().copied().filter(|h| head_present(&format!("{h}_regression-discogs-effnet-1"))).collect();
        Ok(Heads { maest, moods: mood_heads_present(), instruments, extras })
    }

    fn has(d: Option<&Json>, k: &str) -> bool {
        d.and_then(|d| if let Json::Object(o) = d { Some(o) } else { None }).is_some_and(|o| o.iter().any(|(n, _)| n == k))
    }

    /// deep_missing(hit)
    pub(super) fn missing(&self, hit: Option<&store::Deep>) -> bool {
        let Some((maest, moods, inst, extra)) = hit else { return true };
        (maest.is_none() && self.maest)
            || self.moods.iter().any(|m| !Self::has(Some(moods), m))
            || self.inst_missing(inst.as_ref())
            || ARC_FEATURES.iter().chain(self.extras.iter()).any(|k| !Self::has(extra.as_ref(), k))
    }

    /// instruments_missing(cached)
    fn inst_missing(&self, inst: Option<&Json>) -> bool {
        self.instruments.as_ref().is_some_and(|names| names.iter().any(|k| !Self::has(inst, k)))
    }
}

/// An instrument's correlation with your colours and its average per colour.
type InstRow<'a> = (String, f64, Vec<(&'a str, Json)>);

/// A candidate's cross-validated (name, positions, colours, metrics).
type Tried<'a> = (&'a str, Vec<f64>, Vec<i64>, Vec<(&'static str, f64)>);

/// One coloured track as training reads it.
struct Pair {
    path: String,
    colour: i64,
    info: Info,
    hit: Cached,
    /// rows[p] after the deep moods: what the scale check averages
    row: HashMap<String, Value>,
    /// its place among the coloured scanned tracks (from 1)
    at: usize,
}

/// scipy.stats.spearmanr(v, y)[0]: the ranks' correlation (np.corrcoef), NaN when it isn't defined.
pub(super) fn spearman(v: &[f64], y: &[f64]) -> f64 {
    if v.len() <= 1 || v.iter().all(|x| *x == v[0]) || y.iter().all(|x| *x == y[0]) || v.iter().chain(y).any(|x| x.is_nan()) {
        return f64::NAN;
    }
    let (a, b) = (library::hype::rankdata(v), library::hype::rankdata(y));
    let n = a.len() as f64;
    let (ma, mb) = (library::tempo::pairwise_sum(&a) / n, library::tempo::pairwise_sum(&b) / n);
    let (xa, xb): (Vec<f64>, Vec<f64>) = (a.iter().map(|x| x - ma).collect(), b.iter().map(|x| x - mb).collect());
    let dot = |p: &[f64], q: &[f64]| p.iter().zip(q).fold(0.0, |s, (x, y)| s + x * y) / (n - 1.0);
    let (caa, cbb, cab) = (dot(&xa, &xa), dot(&xb, &xb), dot(&xa, &xb));
    (cab / caa.sqrt() / cbb.sqrt()).clamp(-1.0, 1.0)
}

/// np.std(v)
fn np_std(v: &[f64]) -> f64 {
    let n = v.len() as f64;
    let m = library::tempo::pairwise_sum(v) / n;
    let d: Vec<f64> = v.iter().map(|x| (x - m) * (x - m)).collect();
    (library::tempo::pairwise_sum(&d) / n).sqrt()
}

/// colors._instrument_check(instr_rows, y, used)
fn instrument_check(rows: &[Option<&Json>], y: &[i64], used: &[i64], names: &[String]) -> Result<Json, Error> {
    let yf: Vec<f64> = y.iter().map(|&c| c as f64).collect();
    let mut out: Vec<InstRow> = vec![];
    for name in names {
        let v: Vec<f64> = rows.iter().map(|r| match r.and_then(|r| jkey(r, name)) {
            None => Ok(0.0),
            Some(j) => jnum(j).map_or_else(bad_value, Ok),
        }).collect::<Result<_, Error>>()?;
        if np_std(&v) < 1e-6 {
            continue;
        }
        let rho = spearman(&v, &yf);
        if rho.is_nan() {
            continue;
        }
        let avgs = used.iter().map(|c| {
            let s: Vec<f64> = v.iter().zip(y).filter(|(_, y)| *y == c).map(|(x, _)| *x).collect();
            (COLOR_NAMES[*c as usize - 1], r(library::tempo::np_mean(&s), 3))
        }).collect();
        out.push((name.clone(), rho, avgs));
    }
    out.sort_by(|a, b| b.1.abs().partial_cmp(&a.1.abs()).unwrap());
    Ok(Json::Object(out.into_iter().take(10).map(|(n, rho, avgs)| {
        let mut o = vec![("correlation".to_string(), r(rho, 2))];
        o.extend(avgs.into_iter().map(|(k, v)| (k.to_string(), v)));
        (n, Json::Object(o))
    }).collect()))
}

/// colors._disagreements(paths, y, pos): the tracks placed 1.5 colours or more from yours, the biggest gap first.
fn disagreements(paths: &[&str], y: &[i64], pos: &[f64]) -> Vec<Json> {
    let mut dis: Vec<(f64, Json)> = vec![];
    for (i, p) in paths.iter().enumerate() {
        let (ps, a) = (pos[i], y[i] as f64);
        if (ps - a).abs() >= 1.5 {
            let gap = np::py_round((ps - a).abs(), 2);
            dis.push((gap, obj(vec![("file", Json::Str(file_name(p))), ("path", Json::Str(p.to_string())),
                                    ("your_colour", Json::Str(COLOR_NAMES[y[i] as usize - 1].into())),
                                    ("sounds_like", Json::Str(describe_position(ps).color.into())),
                                    ("position", r(ps, 2)), ("gap", Json::Float(gap))])));
        }
    }
    dis.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    dis.into_iter().map(|d| d.1).collect()
}

/// colors.measure_switch(paths, y, mine, raws)
fn measure_switch(bs: &Bundles, pairs: &[Pair], y: &[i64], mine: &[f64]) -> Result<Option<Json>, Error> {
    let Some(sb) = bs.starter.as_ref() else { return Ok(None) };
    let mut sp: Vec<Option<f64>> = vec![];
    for p in pairs {
        sp.push(bs.position(Some(sb), &p.hit.track(&p.info))?.map(|g| np::py_round(g.0, 3)));
    }
    let paths: Vec<&str> = pairs.iter().map(|p| p.path.as_str()).collect();
    measured(sb, &paths, sp, y, mine, track_hash)
}

/// measure_switch with the starter's positions `sp` (rounded; None: it couldn't place the track) and `hash` for the
/// tracks it learned from.
fn measured(sb: &Cb, paths: &[&str], sp: Vec<Option<f64>>, y: &[i64], mine: &[f64], hash: impl Fn(&str) -> String)
            -> Result<Option<Json>, Error> {
    let placed: Vec<usize> = (0..sp.len()).filter(|&i| sp[i].is_some()).collect();
    let learned: Vec<String> = match sb.get("learned_from").map(plain).transpose()? {
        Some(Json::List(l)) => l.into_iter().map(|v| if let Json::Str(s) = v { Ok(s) } else { bad_value() }).collect::<Result<_, _>>()?,
        _ => vec![],
    };
    let learned: HashSet<String> = learned.into_iter().collect();
    let seen: HashSet<usize> = if learned.is_empty() { placed.iter().copied().collect() } else {
        placed.iter().copied().filter(|&i| learned.contains(&hash(paths[i]))).collect()
    };
    let fair: Vec<usize> = placed.iter().copied().filter(|i| !seen.contains(i)).collect();
    let n = y.len();
    let mut out: Vec<(String, Json)> = vec![
        ("starter_trained_at".into(), sb.get("trained_at").map(plain).transpose()?.unwrap_or(Json::Null)),
        ("tracks".into(), Json::Int(n as i64)), ("measured_on".into(), Json::Int(fair.len() as i64)),
        ("starter_learned_from_these".into(), if learned.is_empty() { Json::Null } else { Json::Int(seen.len() as i64) }),
        ("starter_couldnt_place".into(), Json::Int((n - placed.len()) as i64)),
        ("starter_position".into(), Json::List(sp.iter().map(|v| v.map_or(Json::Null, Json::Float)).collect())),
    ];
    if fair.len() < SWITCH_MIN_FAIR {
        let why = if learned.is_empty() { "this starter doesn't list the tracks it learned from".to_string() } else {
            format!("the starter learned from {} of your {n} coloured tracks", seen.len())
                + &if placed.len() < n { format!(" and couldn't place {}", n - placed.len()) } else { String::new() }
        };
        let note = format!("Starter and Both not measured: {why}, which leaves {} (needs {SWITCH_MIN_FAIR}). Mine only is used \
                            unless you choose otherwise.", fair.len());
        host::log(&format!("  switch: {note}"));
        out.push(("auto".into(), Json::Str("mine".into())));
        out.push(("errors".into(), Json::Null));
        out.push(("note".into(), Json::Str(note)));
        return Ok(Some(Json::Object(out)));
    }
    let yy: Vec<i64> = fair.iter().map(|&i| y[i]).collect();
    let mm: Vec<f64> = fair.iter().map(|&i| mine[i]).collect();
    let ss: Vec<f64> = fair.iter().map(|&i| sp[i].unwrap()).collect();
    let score = |p: &[f64]| metrics(p, &yy, &p.iter().map(|&x| clip_round(x)).collect::<Vec<_>>());
    let both: Vec<(f64, Vec<(&str, f64)>)> = SWITCH_WEIGHTS.iter().map(|&w| {
        let p: Vec<f64> = mm.iter().zip(&ss).map(|(m, s)| w * m + (1.0 - w) * s).collect();
        (w, score(&p))
    }).collect();
    let mut bi = 0;
    for i in 1..both.len() {
        if lt(mkey(&both[i].1), mkey(&both[bi].1)) {
            bi = i;
        }
    }
    let w = both[bi].0;
    let errors = [("mine", score(&mm)), ("both", both[bi].1.clone()), ("starter", score(&ss))];
    let mut auto = 0;
    for i in 1..3 {
        if lt(mkey(&errors[i].1), mkey(&errors[auto].1)) {
            auto = i;
        }
    }
    let auto = errors[auto].0;
    host::log(&format!("  switch, average error per colour on {} of your tracks the starter didn't learn from: starter {}, Both ({}% yours) {}, \
                        Mine only {} → {auto}", fair.len(), fr(mget(&errors[2].1, "average_error_per_colour")), np::py_round_int(w * 100.0),
                       fr(mget(&errors[1].1, "average_error_per_colour")), fr(mget(&errors[0].1, "average_error_per_colour"))));
    out.push(("errors".into(), obj(errors.iter().map(|(k, m)| (*k, mjson(m))).collect())));
    out.push(("both_weight".into(), Json::Float(w)));
    out.push(("both_tried".into(), Json::Object(both.iter().map(|(w, m)| (fr(*w), mjson(m))).collect())));
    out.push(("auto".into(), Json::Str(auto.into())));
    out.push(("chosen_by".into(), Json::Str("average_error_per_colour on the tracks the starter didn't learn from".into())));
    Ok(Some(Json::Object(out)))
}

/// ml.from_spec(spec, classes)'s {"__model__": spec} (classes: np.unique(y), an int64 array, on the last step)
fn model_json(spec: &str, classes: Option<&[i64]>) -> Result<Json, Error> {
    let mut s = crate::fail::loads(spec)?;
    if let Some(cl) = classes {
        let arr = obj(vec![("__ndarray__", obj(vec![("dtype", Json::Str("<i8".into())), ("shape", Json::List(vec![Json::Int(cl.len() as i64)])),
                                                   ("data", Json::List(cl.iter().map(|&c| Json::Int(c)).collect()))]))]);
        let last = match &mut s {
            Json::Object(o) if jkey(&Json::Object(o.clone()), "type") == Some(&Json::Str("pipeline".into())) => {
                match o.iter_mut().find(|(k, _)| k == "steps") {
                    Some((_, Json::List(st))) if !st.is_empty() => st.last_mut().unwrap(),
                    _ => return bad_value(),
                }
            }
            x => x,
        };
        let Json::Object(lo) = last else { return bad_value() };
        match lo.iter_mut().find(|(k, _)| k == "classes") {
            Some((_, v)) => *v = arr,
            None => lo.push(("classes".into(), arr)),
        }
    }
    Ok(obj(vec![("__model__", s)]))
}

/// ml.save(COLOR_MODEL, bundle)
fn save(bundle: Json) -> Result<PathBuf, Error> {
    let path = own_base();
    let tmp = host::home().join(format!(".my_colors.json.{}.tmp", std::process::id()));
    let text = pyjson::dumps_compact(&obj(vec![("format", Json::Int(1)), ("bundle", bundle)]));
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path));
    let _ = std::fs::remove_file(&tmp);
    done?;
    let _ = std::fs::remove_file(host::home().join("my_colors.joblib"));
    Ok(path)
}

fn vtext(v: &Value) -> Option<String> {
    if let Value::Text(s) = v { Some(s.clone()) } else { None }
}

/// `colors train` (cli.main's branch with --refresh-views).
pub(super) fn run(ns: &Namespace, nml: Option<&str>, use_: Option<&str>, note: &dyn Fn()) -> R {
    if use_.is_some_and(|u| !MODEL_MODES.contains(&u) && u != "auto") {
        return bad_value();
    }
    let deep = !truthy(ns, "no_deep");
    // what's decided before anything is said: the colours, the scanned rows, the guesses, the cache
    let (nml_path, colors, n_coloured) = match read_traktor_colors(nml) {
        Ok(x) => x,
        Err(e) => {
            note();
            return Err(e);
        }
    };
    if colors.is_empty() {
        note();
        return exit(format!("No coloured tracks found in {}.", nml_path.display()));
    }
    let mut con = db()?;
    let cols: Vec<&str> = ["path", "filename"].into_iter().chain(INFO_COLS.split(", ")).collect();
    let mut rows: HashMap<String, HashMap<String, Value>> = HashMap::new();
    let mut order: Vec<String> = vec![];
    for r in con.query(&format!("SELECT path, filename, {INFO_COLS} FROM tracks WHERE {OK}"), &[]).map_err(sql)? {
        let Some(p) = vtext(&r[0]) else { return bad_value() };
        if !rows.contains_key(&p) {
            order.push(p.clone());
        }
        rows.insert(p, cols.iter().zip(r).map(|(c, v)| (c.to_string(), v)).collect());
    }
    let guesses: HashSet<String> = unchecked_guesses(&colors)?.into_iter().map(|g| g.0).collect();
    let pairs0: Vec<(String, i64)> = colors.iter().filter(|(p, _)| rows.contains_key(p) && !guesses.contains(p)).cloned().collect();
    let say_count = || host::log(&format!("{n_coloured} coloured tracks in Traktor, {} of them scanned{}", pairs0.len(),
        if guesses.is_empty() { String::new() } else { format!(" and yours ({} guessed by the app, not checked yet, left out)", guesses.len()) }));
    if pairs0.len() < MIN_TRACKS {
        note();
        say_count();
        return exit("Need at least 30 coloured tracks that are also scanned. Scan the folders your \
                     Traktor tracks live in first: uv run dj-track-analyzer scan <folder>");
    }
    let bs = Bundles::read()?;
    let heads = Heads::now()?;
    let mut cache = Cache::normal();
    note();
    say_count();
    if deep {
        // all scanned tracks, so new ones get a colour too
        let mut all = order.clone();
        all.sort();
        super::colordeep::extract_deep(&all, workers(ns)?, &mut cache)?;
    }
    let t0 = Instant::now();
    #[cfg(feature = "tf")]
    let mut embedder: Option<super::analyze::Embedder> = None;
    let mut pairs: Vec<Pair> = vec![];
    for (at, (p, c)) in pairs0.iter().enumerate() {
        let row = rows[p].clone();
        let mut info = Info::from_row(&|k| row.get(k).cloned().unwrap_or(Value::Null))?;
        // analysis.track_embedding: cached from the scan, else decoded; any error skips the track
        let got: Result<_, String> = match cache.emb(p)? {
            Some(e) => Ok(e),
            #[cfg(feature = "tf")]
            None => {
                if embedder.is_none() {
                    embedder = Some(super::analyze::Embedder::new()?);
                }
                match embedder.as_ref().unwrap().embed(p) {
                    Ok((d, e, a)) => {
                        cache.put_emb(p, d, &e, &a)?;
                        Ok((e, a))
                    }
                    Err(m) => Err(m), // a file gone: the decoder's "No such file: <path>"
                }
            }
            #[cfg(not(feature = "tf"))]
            None => return gap("a build without TF"),
        };
        let emb = match got {
            Ok(e) => e,
            Err(m) => {
                host::log(&format!("  skip {}: {m}", Path::new(p).file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
                continue;
            }
        };
        let mut hit = Cached { emb, deep: None, maest: None };
        let mut row = row;
        if deep && let Some(d) = cache.deep(p)? {
            info.update_moods(&d.1)?;
            if let Json::Object(o) = &d.1 {
                for (m, v) in o {
                    row.insert(format!("mood_{m}"), jv(v));
                }
            }
            hit.maest = match &d.0 { Some(b) => Some(f32v(b)?), None => None };
            hit.deep = Some(d);
        }
        pairs.push(Pair { path: p.clone(), colour: *c, info, hit, row, at: at + 1 });
    }
    written(|| {
        let out = train(ns, &bs, &heads, &mut pairs, (&pairs0, t0), deep, use_, &nml_path, &colors, guesses.len(), &mut con)?;
        print_json(&out);
        Ok(())
    })
}

#[allow(clippy::too_many_arguments)]
fn train(ns: &Namespace, bs: &Bundles, heads: &Heads, pairs: &mut [Pair], (all, t0): (&[(String, i64)], Instant), deep: bool, use_: Option<&str>, nml_path: &Path,
         colors: &[(String, i64)], n_guesses: usize, con: &mut Con) -> Result<Json, Error> {
    let inst = &bs.inst;
    let (mut maest_count, mut instr_count, mut extra_count) = (0usize, 0usize, 0usize);
    let mut inputs: Vec<Vec<(&'static str, Vec<f32>)>> = vec![];
    // counted over every coloured scanned track, skipped ones too (Python's enumerate(pairs, 1))
    let np_ = all.len();
    for p in pairs.iter() {
        let t = p.hit.track(&p.info);
        maest_count += t.maest.is_some() as usize;
        let inst_ok = t.instruments.is_some_and(|i| i.truthy()) && !heads.inst_missing(t.instruments);
        instr_count += inst_ok as usize;
        extra_count += t.extra.is_some() as usize;
        inputs.push(color_inputs(&t, inst)?);
        let k = p.at;
        if k % 25 == 0 || k == np_ {
            let left = t0.elapsed().as_secs_f64() / k as f64 * (np_ - k) as f64;
            host::log(&format!("  [{k}/{np_}  ~{} left] loading your coloured tracks", fmt_time(left)));
        }
    }
    let y: Vec<i64> = pairs.iter().map(|p| p.colour).collect();
    let n = y.len();
    let counts: Vec<(&str, i64)> = (1..=NCOL as i64).map(|c| (COLOR_NAMES[c as usize - 1], y.iter().filter(|&&v| v == c).count() as i64)).collect();
    let mut used: Vec<i64> = y.clone();
    used.sort();
    used.dedup();
    let min_count = used.iter().map(|c| y.iter().filter(|v| *v == c).count()).min().unwrap_or(0);
    if used.len() < 2 || min_count < 2 {
        return exit(format!("Need at least 2 tracks in each colour you use. Counts: {{{}}}",
                            counts.iter().map(|(k, v)| format!("'{k}': {v}")).collect::<Vec<_>>().join(", ")));
    }
    let folds = min_count.clamp(2, 5);
    let xs: Vec<(&str, Vec<f64>, usize)> = FEATURE_SETS.iter().map(|fs| {
        let mut x = vec![];
        let mut cols = 0;
        for inp in &inputs {
            let f = color_features(inp, fs)?;
            cols = f.len();
            x.extend(f.into_iter().map(f64::from));
        }
        Ok((*fs, x, cols))
    }).collect::<Result<_, Error>>()?;
    let yf: Vec<f64> = y.iter().map(|&c| c as f64).collect();
    let med = library::tempo::np_median(&yf);
    let mi = med.round_ties_even() as i64;
    let baseline = metrics(&vec![med; n], &y, &vec![mi; n]);
    host::log(&format!("  baseline, always guess {}: {}", COLOR_NAMES[mi as usize - 1], mrepr(&baseline)));
    let have_maest = maest_count as f64 >= 0.95 * n as f64;
    if deep && !have_maest {
        host::log(&format!("  MAEST features available for {maest_count}/{n} tracks (missing for some tracks); skipping MAEST models"));
    }
    let have_instr = deep && !inst.is_empty() && instr_count as f64 >= 0.95 * n as f64;
    if deep && !have_instr {
        host::log(&format!("  instrument scores available for {instr_count}/{n} tracks; skipping instrument models"));
    }
    let have_extra = deep && extra_count as f64 >= 0.95 * n as f64;
    let tries: Vec<_> = CANDIDATES.iter().filter(|(_, fs, _, _)| {
        let b = feature_set(fs).unwrap();
        !(fs.contains("maest") && !have_maest) && !(b.contains(&"instruments") && !have_instr) && !(b.contains(&"arc") && !have_extra)
    }).collect();
    let weights = |fs: &str| -> Option<Vec<f64>> {
        (fs == "maest+sound+descriptors").then(|| feature_set(fs).unwrap().iter().flat_map(|b| {
            let len = inputs[0].iter().find(|(n, _)| n == b).unwrap().1.len();
            std::iter::repeat_n(if *b == "maest" || *b == "sound" { 1.0 } else { 10.0 }, len)
        }).collect())
    };
    let x_of = |fs: &str| xs.iter().find(|x| x.0 == fs).unwrap();
    let mut results: Vec<Tried> = vec![];
    let t0 = Instant::now();
    for (k, (name, fs, kind, cal)) in tries.iter().enumerate() {
        let left = if k > 0 { format!("  ~{} left", fmt_time(t0.elapsed().as_secs_f64() / k as f64 * (tries.len() - k) as f64)) } else { String::new() };
        host::log(&format!("  [{}/{}{left}] testing model: {name}", k + 1, tries.len()));
        let (_, x, cols) = x_of(fs);
        let w = weights(fs);
        match ml::train::colour_cv(x, n, *cols, &yf, Kind::parse(kind).map_err(Error::Unsupported)?, w.as_deref(), *cal, folds, NCOL) {
            Err(e) => {
                host::log(&format!("  {name}: failed ({e})"));
                continue;
            }
            Ok((pos, hard)) => {
                let hard: Vec<i64> = hard.iter().map(|&h| h as i64).collect();
                let m = metrics(&pos, &y, &hard);
                host::log(&format!("  {name}: {}", mrepr(&m)));
                results.push((name, pos, hard, m));
            }
        }
    }
    if results.is_empty() {
        return bad_value(); // min() of nothing: ValueError
    }
    let mut bi = 0;
    for i in 1..results.len() {
        if lt(mkey(&results[i].3), mkey(&results[bi].3)) {
            bi = i;
        }
    }
    let (best, pos, hard, m_best) = results[bi].clone();
    let (_, fs, kind, calibrate) = *CANDIDATES.iter().find(|c| c.0 == best).unwrap();
    let per_colour: Vec<(String, Json)> = used.iter().map(|&c| {
        let idx: Vec<usize> = (0..n).filter(|&i| y[i] == c).collect();
        let k = idx.len() as f64;
        (COLOR_NAMES[c as usize - 1].to_string(), obj(vec![
            ("exact", r(idx.iter().filter(|&&i| hard[i] == c).count() as f64 / k, 2)),
            ("within_one", r(idx.iter().filter(|&&i| (hard[i] - c).abs() <= 1).count() as f64 / k, 2))]))
    }).collect();
    let dis = disagreements(&pairs.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), &y, &pos);
    // the scale check
    let mut sanity: Vec<(String, Json)> = vec![];
    for &c in &used {
        let rs: Vec<&HashMap<String, Value>> = (0..n).filter(|&i| y[i] == c).map(|i| &pairs[i].row).collect();
        let avg = |k: &str| -> Result<Json, Error> {
            let v: Vec<f64> = rs.iter().filter_map(|r| vnum_(r.get(k).unwrap_or(&Value::Null)).transpose()).collect::<Result<_, _>>()?;
            Ok(if v.is_empty() { Json::Null } else { r(library::tempo::np_mean(&v), 2) })
        };
        let minor: Vec<String> = rs.iter().filter_map(|r| match r.get("key") { Some(Value::Text(s)) if !s.is_empty() => Some(s.clone()), _ => None }).collect();
        sanity.push((COLOR_NAMES[c as usize - 1].into(), obj(vec![
            ("tracks", Json::Int(rs.len() as i64)), ("avg_bpm", avg("bpm")?), ("avg_lufs", avg("lufs")?),
            ("avg_aggressive", avg("mood_aggressive")?), ("avg_happy", avg("mood_happy")?),
            ("minor_key_share", if minor.is_empty() { Json::Null } else { r(minor.iter().filter(|k| k.ends_with("minor")).count() as f64 / minor.len() as f64, 2) }),
        ])));
    }
    let icheck = if have_instr {
        let rows: Vec<Option<&Json>> = pairs.iter().map(|p| p.hit.deep.as_ref().and_then(|d| d.2.as_ref())).collect();
        Some(instrument_check(&rows, &y, &used, inst)?)
    } else {
        None
    };
    let switch = measure_switch(bs, pairs, &y, &pos)?;
    host::log(&format!("  best: {best}. Fitting it on all {n} tracks..."));
    let (_, x, cols) = x_of(fs);
    let w = weights(fs);
    let k = Kind::parse(kind).map_err(Error::Unsupported)?;
    let spec = ml::train::colour_fit(x, n, *cols, &yf, k, w.as_deref()).map_err(Error::Unsupported)?;
    let model = model_json(&spec, (kind == "classes").then_some(&used[..]))?;
    let cal = if calibrate {
        model_json(&ml::train::colour_calibrator(x, n, *cols, &yf, k, w.as_deref(), NCOL).map_err(Error::Unsupported)?, None)?
    } else {
        Json::Null
    };
    let paths: Vec<Json> = pairs.iter().map(|p| Json::Str(p.path.clone())).collect();
    let mut bundle: Vec<(String, Json)> = vec![
        ("model".into(), model), ("calibrator".into(), cal), ("kind".into(), Json::Str(kind.into())),
        ("feature_set".into(), Json::Str(fs.into())), ("name".into(), Json::Str(best.into())),
        ("instruments".into(), if feature_set(fs).unwrap().contains(&"instruments") { Json::List(inst.iter().cloned().map(Json::Str).collect()) } else { Json::Null }),
        ("trained_at".into(), Json::Str(colledit::now(false)?)), ("tracks".into(), Json::Int(n as i64)),
        ("counts".into(), obj(counts.iter().map(|(k, v)| (*k, Json::Int(*v))).collect())),
        ("metrics".into(), mjson(&m_best)), ("baseline".into(), mjson(&baseline)),
        ("disagreements".into(), Json::List(dis.iter().take(100).cloned().collect())),
        ("cv".into(), obj(vec![("position", Json::List(pos.iter().map(|&v| r(v, 3)).collect())),
                               ("truth", Json::List(y.iter().map(|&v| Json::Int(v)).collect())), ("paths", Json::List(paths))])),
        ("labels".into(), Json::Object(all.iter().map(|(p, c)| (p.clone(), Json::Int(*c))).collect())),
        ("collection".into(), Json::Str(nml_path.display().to_string())),
    ];
    if let Some(s) = &switch {
        bundle.push(("switch".into(), s.clone()));
    }
    std::fs::create_dir_all(host::home())?;
    let saved_to = save(Json::Object(bundle))?;
    if let Some(u) = use_ {
        check_mode(u, &Bundles::read()?)?;
        save_mode(u)?;
    }
    let bs = Bundles::read()?;
    let updated = refresh_predictions(con, &bs, &mut Cache::normal(), Some(colors), Some(&db_path().with_file_name("collection.csv")), None)?;
    let views = refresh_all_views(&bs)?;
    let mut out: Vec<(String, Json)> = vec![
        ("trained_on".into(), Json::Int(n as i64)),
        ("tracks_per_colour".into(), obj(counts.iter().map(|(k, v)| (*k, Json::Int(*v))).collect())),
    ];
    if n_guesses > 0 {
        out.push(("guessed_colours_left_out".into(), Json::Int(n_guesses as i64)));
    }
    out.push(("colour_scale_check".into(), Json::Object(sanity)));
    if let Some(ic) = icheck {
        out.push(("instruments_vs_colour".into(), ic));
    }
    out.push(("baseline_always_guess_middle".into(), mjson(&baseline)));
    out.push(("chosen_by".into(), Json::Str("average_error_per_colour (each colour weighs the same)".into())));
    out.push(("all_models".into(), Json::Object(results.iter().map(|r| (r.0.to_string(), mjson(&r.3))).collect())));
    out.push(("chosen_model".into(), Json::Str(best.into())));
    out.push(("accuracy_cross_validated".into(), mjson(&m_best)));
    out.push(("accuracy_per_colour".into(), Json::Object(per_colour)));
    out.push(("maest_features".into(), Json::Str(if deep { format!("{maest_count}/{n} tracks") } else { "off (--no-deep)".into() })));
    out.push(("instrument_features".into(), Json::Str(if deep { format!("{instr_count}/{n} tracks") } else { "off (--no-deep)".into() })));
    out.push(("biggest_disagreements".into(), Json::List(dis.iter().take(10).map(|d| obj(["file", "your_colour", "sounds_like", "position"].iter()
        .map(|k| (*k, jkey(d, k).cloned().unwrap_or(Json::Null))).collect())).collect())));
    if let Some(Json::Object(s)) = &switch {
        out.push(("switch".into(), Json::Object(s.iter().filter(|(k, _)| k != "starter_position").cloned().collect())));
    }
    out.push(("model_in_use".into(), Json::Str(bs.mode.clone())));
    out.push(("predictions_updated".into(), Json::Int(updated)));
    out.push(("saved_to".into(), Json::Str(saved_to.display().to_string())));
    if !views.is_empty() {
        out.push(("tempo_views_refreshed".into(), Json::List(views.into_iter().map(Json::Str).collect())));
    }
    if truthy(ns, "refresh_views") {
        let mut vs = super::views()?;
        vs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
        for (k, (_, bpm)) in vs.iter().enumerate() {
            host::log(&format!("[{}/{}] refreshing the {} BPM tempo view with the new model", k + 1, vs.len(), tt::fmt_g(*bpm)));
            refresh_view(*bpm, &bs)?;
        }
        out.push(("views_refreshed".into(), Json::List(vs.iter().map(|v| Json::Float(v.1)).collect())));
    }
    Ok(Json::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(v: &'a Json, k: &str) -> &'a Json {
        jkey(v, k).unwrap_or_else(|| panic!("no {k} in {}", store::pyjson::dumps(v)))
    }

    /// test_model_switches.py's _colour_case: n tracks of colours 1..7 in turn, the starter placing colour c at
    /// starter_at(c), its learned_from as given; the hash is the path (as the test's track_hash).
    fn case(n: usize, starter_at: fn(i64) -> f64, learned: &[String], mine: impl Fn(usize, i64) -> f64) -> Json {
        let paths: Vec<String> = (0..n).map(|i| format!("/music/t{i}.mp3")).collect();
        let y: Vec<i64> = (0..n).map(|i| 1 + i as i64 % 7).collect();
        let sb = Cb::new(obj(vec![("starter", Json::Bool(true)), ("trained_at", Json::Str("s".into())),
                                  ("learned_from", Json::List(learned.iter().map(|s| Json::Str(s.clone())).collect()))])).unwrap();
        let sp = y.iter().map(|&c| Some(starter_at(c))).collect();
        let mine: Vec<f64> = y.iter().enumerate().map(|(i, &c)| mine(i, c)).collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        measured(&sb, &refs, sp, &y, &mine, |p| p.to_string()).unwrap().unwrap()
    }

    #[test]
    fn colour_measurement_picks_the_starter_when_it_knows_your_habits() {
        let sw = case(70, |c| c as f64, &["/music/t0.mp3".into()],
                      |i, c| (c as f64 + if i % 2 == 1 { 1.2 } else { -1.2 }).clamp(1.0, 7.0));
        assert_eq!(get(&sw, "measured_on"), &Json::Int(69)); // the track it learned from: left out
        assert_eq!(get(&sw, "starter_learned_from_these"), &Json::Int(1));
        assert_eq!(get(&sw, "auto"), &Json::Str("starter".into()));
        assert_eq!(jnum(get(get(get(&sw, "errors"), "starter"), "average_error_per_colour")), Some(0.0));
        assert_eq!(get(&sw, "both_weight"), &Json::Float(0.25));
        assert!(matches!(get(&sw, "starter_position"), Json::List(l) if l.len() == 70));
    }

    #[test]
    fn colour_measurement_picks_yours_when_the_starter_reads_the_scale_backwards() {
        let sw = case(70, |c| (8 - c) as f64, &[], |_, c| c as f64);
        // a starter without its list can't be judged fairly
        assert!(get(&sw, "errors") == &Json::Null && get(&sw, "auto") == &Json::Str("mine".into()));
        assert!(matches!(get(&sw, "note"), Json::Str(n) if n.contains("doesn't list")));
        let sw = case(70, |c| (8 - c) as f64, &["x".into()], |_, c| (c as f64 + 0.4).clamp(1.0, 7.0));
        assert_eq!(get(&sw, "auto"), &Json::Str("mine".into()));
        assert_eq!(get(&sw, "both_weight"), &Json::Float(0.75));
    }

    #[test]
    fn colour_measurement_falls_back_to_yours_when_the_starter_learned_from_your_tracks() {
        let learned: Vec<String> = (0..50).map(|i| format!("/music/t{i}.mp3")).collect();
        let sw = case(70, |c| c as f64, &learned, |_, c| c as f64);
        assert_eq!(get(&sw, "measured_on"), &Json::Int(20));
        assert!(get(&sw, "errors") == &Json::Null && get(&sw, "auto") == &Json::Str("mine".into()));
        let Json::Str(note) = get(&sw, "note") else { panic!() };
        assert!(note.contains("learned from 50 of your 70") && note.contains("needs 30"), "{note}");
    }

    /// test_model_switches.py's disagreements_are_plain_numbers: Python's gap was a numpy float, saved tagged as one.
    #[test]
    fn disagreements_are_plain_numbers() {
        let d = disagreements(&["/a.mp3", "/b.mp3", "/c.mp3"], &[1, 7, 4], &[4.6, 5.2, 4.2]);
        assert_eq!(d.iter().map(|x| get(x, "file").clone()).collect::<Vec<_>>(), [Json::Str("a.mp3".into()), Json::Str("b.mp3".into())]);
        assert_eq!(d.iter().map(|x| get(x, "gap").clone()).collect::<Vec<_>>(), [Json::Float(3.6), Json::Float(1.8)]);
        assert!(d.iter().all(|x| matches!(get(x, "position"), Json::Float(_))));
        assert!(!store::pyjson::dumps(&Json::List(d)).contains("__np__"));
    }
}
