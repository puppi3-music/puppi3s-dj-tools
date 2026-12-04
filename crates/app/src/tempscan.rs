//! tempo.scan and tempo.refresh (docs/RUST.md stage 15-4f): a tempo view's analysis. Every track of the normal scan
//! is stretched from its BPM (Traktor's where it has one) to the view's with Rubber Band (R2, analysis.STRETCH_ANALYSIS)
//! and analysed into the view's cache and database by worker processes of this binary (DJTA_WORKER=tempo, analyze.rs's
//! tempo-view run); then the view is refreshed (colors.rs `refresh_view`). A child of native.rs.

use super::*;
use std::collections::HashMap;

/// `tempo refresh`: tempo.refresh(bpm) and main's answer.
pub(super) fn refresh(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    say();
    let bs = colors::Bundles::read()?;
    colors::refresh_view(bpm, &bs)?;
    Ok(Json::Object(vec![("bpm".into(), get(ns, "bpm").clone()),
                         ("refreshed".into(), Json::Str(view_home(bpm).display().to_string()))]))
}

/// A view row's (size, mtime, source_bpm), as scan's `known` holds them.
struct Known {
    size: Option<f64>,
    mtime: Option<f64>,
    source_bpm: Option<f64>,
}

/// tempo.scan's default: max(1, min(5, (os.cpu_count() or 4) // 2)).
fn pool_workers() -> usize {
    (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).clamp(1, 5)
}

/// scan's line on the tempo change: "N tracks, played at B BPM: tempo change +a% to +b% (median +m%). <left>". With
/// no track to stretch, without the change (Python's min() of nothing raised ValueError: docs/notes/bugs.md).
fn tempo_line(bpm: f64, src: &[i64], left: &str) -> String {
    let g = tt::fmt_g(bpm);
    if src.is_empty() {
        return format!("0 tracks, played at {g} BPM. {left}");
    }
    let pct: Vec<f64> = src.iter().map(|b| 100.0 * (bpm / *b as f64 - 1.0)).collect();
    let (lo, hi) = pct.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, z), x| (a.min(*x), z.max(*x)));
    format!("{} tracks, played at {g} BPM: tempo change {}% to {}% (median {}%). {left}", src.len(), signed0(lo), signed0(hi),
            signed0(median(&pct)))
}

/// A worker's job: [path, source BPM, view BPM, own BPM, the ratio the cache's recovery divides the file's length by].
/// The ratio is this run's stretch, view BPM / source BPM (Python's in-process run used the view's previous source
/// BPM, so a file whose tags and Traktor BPM both changed got its old tempo's analysis back: docs/notes/bugs.md).
fn job(p: &str, src: i64, bpm: f64, own: Json) -> Json {
    Json::List(vec![Json::Str(p.into()), Json::Int(src), Json::Float(bpm), own, Json::Float(bpm / src as f64)])
}

/// `{x:+.0f}`
fn signed0(x: f64) -> String {
    format!("{x:+.0}")
}

/// np.median of a list that isn't empty.
fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) / 2.0 }
}

/// str() of a row value in the progress line.
fn shown(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) => pyjson::float_repr(*f),
        Value::Text(s) => s.clone(),
        _ => String::new(),
    }
}

/// s[:n], in characters.
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `tempo scan`: tempo.scan(bpm, workers, rescan, nml) and its answer.
pub(super) fn scan(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    say();
    if !models_present() {
        return tk::exit("Style models missing. Run `dj-track-analyzer setup` first.");
    }
    let use_maest = !matches!(std::env::var("TRACK_ANALYZER_MAEST").as_deref(), Ok("0" | "false" | "no"));
    if use_maest && !maest_present() {
        host::log("MAEST isn't downloaded, so genres will use the EffNet model only (less accurate). \
                   Run `dj-track-analyzer setup` to add it, or set TRACK_ANALYZER_MAEST=0 to silence this.");
    }
    webmedia::rubberband()?; // installed and new enough, before any work
    let rescan = truthy(ns, "rescan");
    let workers_arg = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
    let (nr, by) = native_rows()?;
    // Traktor's BPM (maybe corrected by hand) wins, as in `scan`
    let (info, note) = scanhost::traktor_info(&mut Con::open(&db_path()).map_err(sql)?, opt_str(ns, "nml")?.as_deref())?;
    if let Some(m) = note {
        host::log(&m);
    }
    let tk_info: HashMap<String, (Value, Value)> = info.into_iter().map(|(p, b, c)| (p, (b, c))).collect();
    let mut src: Vec<(String, i64)> = vec![];
    for (p, &i) in &by {
        let tb = tk_info.get(p).map_or(Value::Null, |x| x.0.clone());
        let mut b = None;
        for v in [tb, nr.at(i, "traktor_bpm"), nr.at(i, "bpm")] {
            if truthy_v(&v) {
                b = vnum(&v)?;
                break;
            }
        }
        if let Some(b) = b {
            let Some(r) = library::tempo::round_bpm(Some(b)) else { return bad_value() };
            src.push((p.clone(), r));
        }
    }
    src.sort_by(|a, b| a.0.cmp(&b.0));
    let src_of: HashMap<&str, i64> = src.iter().map(|(p, b)| (p.as_str(), *b)).collect();
    let mut con = view_db(bpm)?;
    let mut known: HashMap<String, Known> = HashMap::new();
    for r in con.query("SELECT path, size, mtime, source_bpm FROM tracks WHERE error IS NULL OR error LIKE 'tags:%'", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        known.insert(p.clone(), Known { size: vnum(&r[1])?, mtime: vnum(&r[2])?, source_bpm: vnum(&r[3])? });
    }
    let mut gone = vec![];
    for r in con.query("SELECT path FROM tracks", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        if !src_of.contains_key(p.as_str()) {
            gone.push(p.clone());
        }
    }
    if !gone.is_empty() {
        for p in &gone {
            con.execute("DELETE FROM tracks WHERE path=?", &[Value::Text(p.clone())]).map_err(sql)?;
        }
        con.commit().map_err(sql)?;
        host::log(&format!("Removed {} tracks that are no longer in your normal scan", gone.len()));
    }
    let mut cache = colors::Cache::view(bpm, colors::view_stretch(&mut con, bpm)?);
    let (mut todo, mut retempo, mut recovered) = (vec![], vec![], 0);
    for (p, b) in &src {
        let Ok((size_i, mtime_i)) = library::collection::stat(p) else { continue };
        let (size, mtime) = (size_i as f64, mtime_i as f64);
        let k = known.get(p);
        let stat_changed = k.is_some_and(|k| (k.size, k.mtime) != (Some(size), Some(mtime)));
        let same_bpm = k.and_then(|k| k.source_bpm).is_some_and(|s| s != 0.0 && (s - *b as f64).abs() <= 0.05);
        if stat_changed && !rescan && same_bpm && cache.emb(p)?.is_some() {
            // same audio, only tags/sync touched the file
            con.execute("UPDATE tracks SET size=?, mtime=? WHERE path=?", &[Value::Int(size_i), Value::Int(mtime_i),
                                                                                Value::Text(p.clone())]).map_err(sql)?;
            recovered += 1;
        } else if rescan || k.is_none() || stat_changed {
            todo.push(p.clone());
        } else if k.and_then(|k| k.source_bpm).is_none_or(|s| (s - *b as f64).abs() > 0.05) {
            todo.push(p.clone());
            retempo.push(p.clone());
        }
    }
    con.commit().map_err(sql)?;
    if recovered > 0 {
        host::log(&format!("{recovered} files changed on disk (tags or sync) but have the same audio; kept their analysis"));
    }
    let pruned = cache.prune()?; // the view's cache; before the workers start
    if pruned > 0 {
        host::log(&format!("Dropped {pruned} view cache entries nothing can use any more (old versions, gone files, replaced keys)"));
    }
    if rescan {
        retempo = todo.clone();
    }
    if !retempo.is_empty() {
        cache.forget(&retempo)?;
    }
    drop(cache);
    let left = format!("{} already analysed, {} to go{}", src.len() - todo.len(), todo.len(),
                       if !retempo.is_empty() && !rescan { format!(" ({} because their BPM changed)", retempo.len()) } else { String::new() });
    host::log(&tempo_line(bpm, &src.iter().map(|x| x.1).collect::<Vec<_>>(), &left));
    let t0 = std::time::Instant::now();
    let (mut done, mut errors) = (0i64, 0i64);
    if !todo.is_empty() {
        let w = workers_arg.unwrap_or_else(|| library::memory::fit_workers(pool_workers()) as i64).min(todo.len() as i64).max(1) as usize;
        host::log(&format!("Using {w} worker{}. Ctrl-C stops safely; run the same command to resume.\n", if w > 1 { "s" } else { "" }));
        // Longest first: a long track started last would leave the other workers idle at the end
        let dur = |p: &String| by.get(p).and_then(|&i| vnum(&nr.at(i, "duration_sec")).ok().flatten()).filter(|d| *d != 0.0).unwrap_or(0.0);
        todo.sort_by(|a, b| dur(b).total_cmp(&dur(a)));
        let jobs: Vec<Json> = todo.iter().map(|p| {
            let s = src_of[p.as_str()];
            let own = by.get(p).map_or(Json::Null, |&i| match nr.at(i, "bpm") {
                Value::Int(n) => Json::Int(n),
                Value::Real(f) => Json::Float(f),
                _ => Json::Null,
            });
            job(p, s, bpm, own)
        }).collect();
        let mut base = colors::Cache::normal();
        let mut vc = colors::Cache::view(bpm, HashMap::new());
        let rules = dj_rules()?;
        let mut classes: colors::Classes = None;
        let n = todo.len();
        crate::workers::STOP.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::workers::catch_ctrl_c();
        let finished = pool(&jobs, w, |j| -> Result<(), Error> {
            if let Some(Json::Str(m)) = jget(&j, "fatal") {
                return tk::exit(m);
            }
            let mut row = scanhost::row_of(&j)?;
            done += 1;
            let path = match row.get("path") { Value::Text(p) => p, _ => return bad_value() };
            if !truthy_v(&row.get("error"))
                && let Some(cols) = colors::view_genres(&mut vc, &mut base, &path, bpm, &rules, &mut classes)?
            {
                for (c, v) in cols {
                    match row.0.iter_mut().find(|x| x.0 == c) {
                        Some(x) => x.1 = v,
                        None => row.0.push((c.into(), v)),
                    }
                }
            }
            let ni = by.get(&path).copied();
            let camelot = tk_info.get(&path).map(|x| x.1.clone()).filter(truthy_v)
                .unwrap_or_else(|| ni.map_or(Value::Null, |i| nr.at(i, "traktor_camelot")));
            let colour = ni.map_or(Value::Null, |i| nr.at(i, "traktor_color"));
            for (c, v) in [("traktor_bpm", Value::Real(bpm)), ("traktor_camelot", camelot), ("traktor_color", colour)] {
                match row.0.iter_mut().find(|x| x.0 == c) {
                    Some(x) => x.1 = v,
                    None => row.0.push((c.into(), v)),
                }
            }
            let source_bpm = row.get("source_bpm");
            let mut cols: Vec<(String, Value)> = row.0.iter().filter(|x| x.0 != "source_bpm").cloned().collect();
            library::collection::save_row(&mut con, &mut cols).map_err(|e| Error::Py(format!("{e:?}")))?;
            con.execute("UPDATE tracks SET source_bpm=? WHERE path=?", &[source_bpm.clone(), Value::Text(path.clone())]).map_err(sql)?;
            con.commit().map_err(sql)?;
            let err = row.get("error");
            if truthy_v(&err) {
                errors += 1;
            }
            let rate = done as f64 / t0.elapsed().as_secs_f64().max(1e-6);
            let eta = if rate != 0.0 { (n as f64 - done as f64) / rate } else { 0.0 };
            let was = match ni {
                Some(i) if truthy_v(&nr.at(i, "genre")) => library::collection::multi_genre(&|c| nr.at(i, c))?.unwrap_or_default(),
                _ => "-".into(),
            };
            let now = if truthy_v(&row.get("genre")) {
                library::collection::multi_genre(&|c| row.get(c))?.unwrap_or_default()
            } else if truthy_v(&err) {
                shown(&err)
            } else {
                "-".into()
            };
            let b = row.get("bpm");
            let name = Path::new(&path).file_name().map_or(String::new(), |x| x.to_string_lossy().into_owned());
            host::log(&format!("[{done}/{n}  ~{} left] {:40} {:>6} → {:>5}  {:24} → {}", analysis::fmt_time(eta), cut(&name, 40),
                               shown(&source_bpm), if truthy_v(&b) { shown(&b) } else { "-".into() }, cut(&was, 24), cut(&now, 40)));
            Ok(())
        });
        // Ctrl-C ends the run again from here (as Python's, past its pool)
        crate::workers::release_ctrl_c();
        if !finished? {
            host::log(&format!("\nStopped. {done} tracks saved; run the same command to continue."));
        }
    }
    drop(con);
    let bs = colors::Bundles::read()?;
    colors::refresh_view(bpm, &bs)?;
    let mut con = view_db(bpm)?;
    let total = match con.query("SELECT COUNT(*) FROM tracks", &[]).map_err(sql)?.first().map(|r| r[0].clone()) {
        Some(Value::Int(n)) => n,
        _ => return bad_value(),
    };
    let mut out = vec![("bpm".into(), get(ns, "bpm").clone()), ("tracks".into(), Json::Int(total)),
                       ("data".into(), Json::Str(view_home(bpm).display().to_string()))];
    if !todo.is_empty() {
        let minutes = analysis::np::py_round(t0.elapsed().as_secs_f64() / 60.0, 1);
        out.push(("this_run".into(), Json::Object(vec![("analysed".into(), Json::Int(done)), ("errors".into(), Json::Int(errors)),
                                                        ("minutes".into(), Json::Float(minutes))])));
    }
    Ok(Json::Object(out))
}

/// The jobs on `w` worker processes (one: here, in order), each answer to `each`; Ok(false) when Ctrl-C stopped it.
#[cfg(feature = "tf")]
fn pool(jobs: &[Json], w: usize, each: impl FnMut(Json) -> Result<(), Error>) -> Result<bool, Error> {
    crate::workers::imap_unordered("tempo", jobs, w, each).map(|f| f && !crate::workers::stopped())
}

#[cfg(not(feature = "tf"))]
fn pool(_jobs: &[Json], _w: usize, _each: impl FnMut(Json) -> Result<(), Error>) -> Result<bool, Error> {
    not_built("TensorFlow")
}

/// tempo._scan_one(job), the worker's job: [path, source BPM, view BPM, own BPM or None, the recovery's ratio] → the
/// row with its source_bpm, or {path, fatal} when Rubber Band can't run at all (the same for every track).
#[cfg(feature = "tf")]
pub fn tempo_job(j: &Json) -> Json {
    let (path, src, bpm, own, ratio) = match j {
        Json::List(l) if l.len() == 5 => (match &l[0] { Json::Str(s) => s.clone(), _ => String::new() }, jnum(&l[1]).unwrap_or(0.0),
                                          jnum(&l[2]).unwrap_or(0.0), jnum(&l[3]), jnum(&l[4]).unwrap_or(1.0)),
        _ => (String::new(), 0.0, 0.0, None, 1.0),
    };
    let v = super::analyze::View { bpm, src, own: own.filter(|b| *b != 0.0), ratio };
    let got = scanhost::analysed(&path, Some(bpm), Some(&v));
    if let Err(m) = &got
        && let Some(m) = m.strip_prefix("SystemExit: ")
    {
        return Json::Object(vec![("path".into(), Json::Str(path)), ("fatal".into(), Json::Str(m.into()))]);
    }
    let mut row = scanhost::job_row(&path, &got);
    if let Json::Object(o) = &mut row {
        o.push(("source_bpm".into(), match &j { Json::List(l) => l[1].clone(), _ => Json::Null }));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_line_like_python_and_without_tracks() {
        // Python: f"{x:+.0f}" rounds the exact binary value half to even; np.median averages the middle two
        assert_eq!((signed0(2.5), signed0(3.5), signed0(-0.4), signed0(0.0)), ("+2".into(), "+4".into(), "-0".into(), "+0".into()));
        assert_eq!(tempo_line(145.0, &[126, 130, 145, 140], "4 already analysed, 0 to go"),
                   "4 tracks, played at 145 BPM: tempo change +0% to +15% (median +8%). 4 already analysed, 0 to go");
        // Python raised ValueError (min() of an empty list) when no track had a BPM
        assert_eq!(tempo_line(145.0, &[], "0 already analysed, 0 to go"), "0 tracks, played at 145 BPM. 0 already analysed, 0 to go");
    }

    #[test]
    fn recovery_ratio_is_this_runs_stretch() {
        // a track whose BPM moved 126 → 128: its view analysis may only come back for a 145/128 stretch, never 145/126
        let j = job("/m/a.mp3", 128, 145.0, Json::Int(127));
        let Json::List(l) = j else { panic!() };
        assert_eq!(l[4], Json::Float(145.0 / 128.0));
        assert_eq!(l[1], Json::Int(128));
    }
}
