//! `train`: your own genres (docs/RUST.md stage 14-3c-4), as cli.py's branch runs mygenres.train (the examples from
//! a folder, its files' genre tags, Traktor playlists or Traktor's Genre field), analysis.train (the examples'
//! embeddings, "everything else" from the scanned collection, the cross-validated report, the fit, ml.save) and the
//! refresh of every scanned track (normal library and tempo views), then mygenres.set_mode for --use. A child of
//! native.rs. Handed to Python only before anything is printed: Rekordbox chosen with Traktor sources, a model
//! from before stage 7, a genre named like ml.py's tags, examples to decode without the `tf` feature.

use super::colors::{self, Cache};
use super::*;
use library::scanloop::Fit;

const BACKGROUND_MIN: usize = 30;
const BACKGROUND_MAX: usize = 1500;
const SAME_TRACK_COS: f32 = 0.995;
const OK_ROWS: &str = "SELECT path FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%')";

type Sets = Vec<(String, Vec<String>)>;

fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Object(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// Path(p).name
fn name_of(p: &str) -> &str {
    library::write::path_name(p)
}

/// Path(p).suffix
fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

fn audio(name: &str) -> bool {
    AUDIO_EXTS.contains(&py_lower(suffix(name)).as_str())
}

thread_local! {
    /// The examples listed whose path isn't UTF-8 (stage 15-4b): Python's str of each (`\udcXX` for a byte that isn't
    /// UTF-8) → the path. Python lists them, fails each one's cache lookup (UnicodeEncodeError, one of the report's
    /// skipped_files) and goes on; printing the report then raises.
    static NOT_UTF8: std::cell::RefCell<HashMap<String, std::ffi::OsString>> = Default::default();
    /// skipped_files' entries for those (the entry, the path).
    static SKIPPED: std::cell::RefCell<Vec<(String, std::ffi::OsString)>> = Default::default();
}

/// The file behind a listed example (one whose path isn't UTF-8 is listed as Python's str of it).
fn real(f: &str) -> PathBuf {
    NOT_UTF8.with(|m| m.borrow().get(f).map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(f))
}

fn not_utf8_of(f: &str) -> Option<std::ffi::OsString> {
    NOT_UTF8.with(|m| m.borrow().get(f).cloned())
}

/// `str(p)` of a path that may not be UTF-8; one that isn't is remembered for [`real`].
fn listed(p: PathBuf) -> String {
    match p.into_os_string().into_string() {
        Ok(s) => s,
        Err(p) => {
            let s = library::pathpy::py_show(&p);
            NOT_UTF8.with(|m| m.borrow_mut().insert(s.clone(), p));
            s
        }
    }
}

/// json.dumps(name + rest, ensure_ascii=False) where `name` holds bytes that aren't UTF-8: each written as itself,
/// as Python's surrogateescape stdout writes its surrogate.
fn json_bytes(name: &[u8], rest: &str) -> Vec<u8> {
    let inner = |t: &str| pyjson::dumps_utf8(&Json::Str(t.to_string())).trim_matches('"').to_string();
    let mut out = vec![b'"'];
    for c in name.utf8_chunks() {
        out.extend_from_slice(inner(c.valid()).as_bytes());
        out.extend_from_slice(c.invalid());
    }
    out.extend_from_slice(inner(rest).as_bytes());
    out.push(b'"');
    out
}

fn replace_bytes(hay: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if hay[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

/// Path(p).name as Python's str (`\udcXX` for a byte that isn't UTF-8).
fn py_name(p: &Path) -> String {
    p.file_name().map(library::pathpy::py_show).unwrap_or_default()
}

/// Path(p).resolve() of a path that may not be UTF-8.
fn resolve_path(p: &Path) -> Result<PathBuf, Error> {
    Ok(PathBuf::from(match p.to_str() {
        Some(t) => library::pathpy::resolve_os(t)?,
        None => library::pathpy::os(library::pathpy::realpath_bytes(p.as_os_str().as_encoded_bytes())?),
    }))
}

/// sorted(root.rglob("*")) as Python 3.11 lists it: every entry under `root` (not inside symlinked folders), sorted
/// as Paths compare (part by part; a name that isn't UTF-8 by its surrogates).
fn rglob(root: &Path) -> Result<Vec<String>, Error> {
    fn walk(dir: &Path, parts: &mut Vec<std::ffi::OsString>, out: &mut Vec<Vec<std::ffi::OsString>>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return }; // pathlib skips what it can't list
        for e in rd.flatten() {
            parts.push(e.file_name());
            out.push(parts.clone());
            let p = e.path();
            if p.is_dir() && !e.file_type().is_ok_and(|t| t.is_symlink()) {
                walk(&p, parts, out);
            }
            parts.pop();
        }
    }
    let mut out = vec![];
    walk(root, &mut vec![], &mut out);
    out.sort_by_cached_key(|parts| parts.iter().map(|n| library::pathpy::py_key(n)).collect::<Vec<_>>());
    Ok(out.into_iter().map(|parts| listed(parts.iter().fold(root.to_path_buf(), |p, n| p.join(n)))).collect())
}

/// Path(os.path.expanduser(folder)).resolve(), or NotADirectoryError's message.
fn folder_root(folder: &str) -> Result<PathBuf, Error> {
    let root = PathBuf::from(library::pathpy::resolve_os(&crate::py_path(folder))?);
    if !root.is_dir() {
        return tk::exit(format!("{} is not a folder", library::pathpy::py_show(root.as_os_str())));
    }
    Ok(root)
}

/// analysis.collect_training_set: one subfolder or .m3u/.m3u8 playlist per genre.
fn training_set(folder: &str) -> Result<Sets, Error> {
    let root = folder_root(folder)?;
    let mut raw: Vec<std::ffi::OsString> = std::fs::read_dir(&root)?.flatten().map(|e| e.file_name()).collect();
    raw.sort_by_cached_key(|n| library::pathpy::py_key(n));
    // a genre named with bytes that aren't UTF-8 (a folder or playlist that gives examples) isn't carried: its
    // name goes into the model and the tags (stage 15-4b, as Traktor's own folder)
    let subs: Vec<(String, std::ffi::OsString)> = raw.into_iter().map(|n| (n.to_string_lossy().into_owned(), n)).collect();
    let mut sets: Sets = vec![];
    let mut add = |g: String, files: Vec<String>| match sets.iter_mut().find(|s| s.0 == g) {
        Some(s) => s.1.extend(files),
        None => sets.push((g, files)),
    };
    for (n, raw) in subs {
        let sub = root.join(&raw);
        let genre = |g: String| if raw.to_str().is_some() { Ok(g) } else { library::pathpy::not_utf8(sub.as_os_str()) };
        if sub.is_dir() && !n.starts_with('.') {
            let files: Vec<String> = rglob(&sub)?.into_iter().filter(|f| audio(name_of(f)) && !name_of(f).starts_with("._")).collect();
            if !files.is_empty() {
                add(genre(n)?, files);
            }
        } else if [".m3u", ".m3u8"].contains(&py_lower(suffix(&n)).as_str()) {
            let text = String::from_utf8_lossy(&std::fs::read(&sub)?).into_owned();
            let mut files = vec![];
            for line in library::rbwrite::splitlines(&text) {
                let line = library::py::strip(line);
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let abs = if library::pathpy::WIN { library::pathpy::nt_isabs(line) } else { line.starts_with('/') }; // os.path.isabs
                let f = if abs { PathBuf::from(line) } else { root.join(line) };
                let f = match f.to_str() {
                    Some(t) => PathBuf::from(library::pathpy::path_str(t, library::pathpy::WIN)?),
                    None => f,
                };
                if f.exists() && audio(&py_name(&f)) {
                    files.push(listed(resolve_path(&f)?));
                }
            }
            if !files.is_empty() {
                add(genre(n[..n.len() - suffix(&n).len()].to_string())?, files);
            }
        }
    }
    Ok(sets)
}

/// analysis.collect_tagged_set: every audio file under `folder` by the first genre in its own tag.
fn tagged_set(folder: &str) -> Result<Sets, Error> {
    let root = folder_root(folder)?;
    let mut sets: Sets = vec![];
    for f in rglob(&root)? {
        let n = name_of(&f);
        if !audio(n) || n.starts_with("._") || n.starts_with('.') {
            continue;
        }
        let g = match tags::TagFile::open(&real(&f), true) {
            Ok(Some(t)) => t.easy_first("genre"),
            _ => None,
        };
        let Some(g) = g else { continue };
        let g = library::py::strip(&g);
        let g = library::py::strip(g.split(['/', ';']).next().unwrap_or(""));
        if g.is_empty() {
            continue;
        }
        match sets.iter_mut().find(|s| s.0 == g) {
            Some(s) => s.1.push(f.clone()),
            None => sets.push((g.to_string(), vec![f.clone()])),
        }
    }
    Ok(sets)
}

/// mygenres.traktor_sets: the ticked playlists or Genre-field values, and the source.
fn traktor_sets(playlists: &[String], genres: &[String]) -> Result<(Sets, Json), Error> {
    if tk::app()? == "rekordbox" {
        let strs = |v: &[String]| Json::List(v.iter().cloned().map(Json::Str).collect());
        if !playlists.is_empty() {
            let rb = rb_source_or_exit()?;
            let have: Vec<(String, String, Vec<String>)> = rb_playlists(&rb)?.into_iter().map(|p| (p.path, p.name, p.files)).collect();
            let sets = library::mygenres::playlist_sets(&have, playlists, "Rekordbox")?;
            return Ok((sets, obj(vec![("kind", Json::Str("traktor_playlists".into())), ("playlists", strs(playlists))])));
        }
        let state = host::home().join("tempo-loaded.json");
        if library::mygenres::tempo_view_loaded(&state.to_string_lossy(), "rekordbox") {
            return tk::exit("A tempo view is loaded in Rekordbox, so its Genre field holds the view's genres. Switch Rekordbox back to normal on the Tempo view tab first.");
        }
        let field = rb_genre_field(&rb_source_or_exit()?)?.0;
        let sets = library::mygenres::genre_sets(&field, genres, "Rekordbox")?;
        return Ok((sets, obj(vec![("kind", Json::Str("traktor_genres".into())), ("genres", strs(genres))])));
    }
    let mut exts: Vec<String> = AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
    exts.sort();
    let strs = |v: &[String]| Json::List(v.iter().cloned().map(Json::Str).collect());
    if !playlists.is_empty() {
        let nml = tk::find_collection(None)?;
        let have: Vec<(String, String, Vec<String>)> = library::traktor::playlists(&nml, &exts)?.into_iter().map(|p| (p.path, p.name, p.files)).collect();
        let sets = library::mygenres::playlist_sets(&have, playlists, "Traktor")?;
        return Ok((sets, obj(vec![("kind", Json::Str("traktor_playlists".into())), ("playlists", strs(playlists))])));
    }
    let state = host::home().join("tempo-loaded.json");
    if library::mygenres::tempo_view_loaded(&state.to_string_lossy(), "traktor") {
        return tk::exit("A tempo view is loaded in Traktor, so its Genre field holds the view's genres. Switch Traktor back to normal on the Tempo view tab first.");
    }
    let nml = tk::find_collection(None)?;
    let field = library::traktor::genre_field(&nml, &exts)?.0;
    let sets = library::mygenres::genre_sets(&field, genres, "Traktor")?;
    Ok((sets, obj(vec![("kind", Json::Str("traktor_genres".into())), ("genres", strs(genres))])))
}

/// my_genres_not_ready(b) for a model with `classes` and `counts`.
fn not_ready(classes: &[String], counts: &[(String, i64)]) -> Option<String> {
    if !classes.iter().any(|c| c == OTHER_GENRE) {
        return Some("Learned with an older version, which gave every track one of your genres: learn them again.".into());
    }
    let short: Vec<String> = counts.iter().filter(|c| (c.1 as f64) < MY_GENRES_MIN_EACH).map(|(g, n)| format!("{g} has {n}")).collect();
    let total: i64 = counts.iter().map(|c| c.1).sum();
    if (total as f64) < MY_GENRES_MIN_TOTAL || !short.is_empty() {
        let s = if short.is_empty() { String::new() } else { format!(": {}", short.join(", ")) };
        return Some(format!("Needs {} example tracks, at least {} in each genre (now {total}{s}).", MY_GENRES_MIN_TOTAL as i64, MY_GENRES_MIN_EACH as i64));
    }
    None
}

/// my_genres_not_ready() on the saved model.
pub(super) fn saved_not_ready() -> Result<Option<String>, Error> {
    let Some((_, classes, _)) = my_genre_model()? else { return Ok(Some("Learn your genres first.".into())) };
    let b = bundle::load(&host::home().join("my_genres.json"))?;
    let counts = match b.as_ref().and_then(|b| jkey(b, "counts")).map(bundle::plain).transpose()? {
        None | Some(Json::Null) => vec![],
        Some(Json::Object(o)) => o.iter().map(|(k, v)| match v {
            Json::Int(n) => Ok((k.clone(), *n)),
            _ => bad_value(),
        }).collect::<Result<_, _>>()?,
        Some(_) => return bad_value(),
    };
    Ok(not_ready(&classes, &counts))
}

/// collection.refresh_my_genres(con, predict) with `cache` as the active cache.
fn refresh_one(con: &mut Con, cache: &mut Cache, predict: bool) -> Result<Json, Error> {
    let model = my_genre_model()?;
    let mut fits: Option<Vec<Fit>> = None;
    if predict {
        let (mut paths, mut xs, mut width) = (vec![], vec![], None);
        for r in con.query(OK_ROWS, &[]).map_err(sql)? {
            let Value::Text(p) = &r[0] else { return bad_value() };
            if !Path::new(p).exists() {
                continue;
            }
            if let Some((e, _)) = cache.emb(p)? {
                if *width.get_or_insert(e.len()) != e.len() {
                    return shape(); // np.vstack raises
                }
                paths.push(p.clone());
                xs.extend(e.iter().map(|v| *v as f64));
            }
        }
        if let Some((m, classes, _)) = &model
            && !paths.is_empty()
        {
            fits = Some(genre_fits(m, classes, &xs, &paths.iter().collect::<Vec<_>>())?);
        }
    }
    let mode = my_genres_mode(model.as_ref().is_some_and(|m| m.2))?;
    library::scanloop::refresh_my_genres(con, predict, fits.as_deref(), &mode)?;
    colledit::apply_manual(con, &db_path().to_string_lossy())?;
    let n = match con.query("SELECT COUNT(*) FROM tracks WHERE trained_genre IS NOT NULL", &[]).map_err(sql)?.first().map(|r| r[0].clone()) {
        Some(Value::Int(n)) => n,
        _ => return bad_value(),
    };
    Ok(obj(vec![("tracks_with_your_genre", Json::Int(n)), ("mode", Json::Str(mode.clone())), ("in_use", Json::Bool(mode != "starter"))]))
}

/// mygenres.refresh(predict): the normal library, then every tempo view.
fn refresh(predict: bool) -> Result<Json, Error> {
    let mut con = db()?;
    let mut out = refresh_one(&mut con, &mut Cache::normal(), predict)?;
    drop(con);
    let mut done = vec![];
    for (name, bpm) in colors::views()? {
        host::log(&format!("Your genres in the tempo view {name}..."));
        let mut con = view_db(bpm)?;
        let stretch: HashMap<String, f64> = con.query("SELECT path, source_bpm FROM tracks WHERE source_bpm > 0", &[]).map_err(sql)?
            .into_iter().filter_map(|r| match (&r[0], &r[1]) {
                (Value::Text(p), Value::Real(b)) => Some((p.clone(), bpm / b)),
                (Value::Text(p), Value::Int(b)) => Some((p.clone(), bpm / *b as f64)),
                _ => None,
            }).collect();
        refresh_one(&mut con, &mut Cache::view(bpm, stretch), predict)?;
        done.push(Json::Str(name));
    }
    if !done.is_empty()
        && let Json::Object(o) = &mut out
    {
        o.push(("tempo_views".into(), Json::List(done)));
    }
    Ok(out)
}

/// mygenres.set_mode(mode)
pub(super) fn set_mode(mode: &str) -> Result<Json, Error> {
    if !["starter", "both", "mine"].contains(&mode) {
        return Err(Error::Py("ValueError: mode must be one of starter, both, mine".into()));
    }
    if mode != "starter"
        && let Some(why) = saved_not_ready()?
    {
        return tk::exit(why);
    }
    let v = if mode == "starter" { None } else { Some(Json::Str(mode.into())) };
    store::settings::save(&tk::settings(), "my_genres_mode", v).map_err(un)?;
    refresh(false)
}

/// numpy's float32 row norms as np.linalg.norm(a, axis=1) gives them, each row divided by max(norm, 1e-12).
fn unit_rows(a: &[f32], w: usize) -> Vec<f32> {
    a.chunks_exact(w).flat_map(|r| {
        let sq: Vec<f32> = r.iter().map(|v| v * v).collect();
        let n = analysis::np::pairwise_sum_f32(&sq).sqrt().max(1e-12f32);
        r.iter().map(move |v| v / n).collect::<Vec<f32>>()
    }).collect()
}

/// analysis.background_embeddings(examples, X): your other scanned tracks' cached embeddings (float32, row-major).
fn background(examples: &[String], x: &[f32], w: usize, cache: &mut Cache) -> Result<Vec<f32>, Error> {
    if !db_path().exists() {
        return Ok(vec![]);
    }
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let rows = con.query(&format!("{OK_ROWS} ORDER BY path"), &[]).map_err(sql)?;
    drop(con);
    let skip: std::collections::HashSet<String> = examples.iter().map(|p| library::text::nfc(p)).collect();
    let mut b: Vec<f32> = vec![];
    for r in rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        if skip.contains(&library::text::nfc(p)) || !Path::new(p).exists() {
            continue;
        }
        if let Some((e, _)) = cache.emb(p)?
            && e.len() == w
        {
            b.extend(e);
        }
    }
    if b.is_empty() {
        return Ok(b);
    }
    // (unit(B) @ unit(X).T).max(axis=1) < SAME_TRACK_COS: float32 values (each dot summed in f64, then rounded)
    let (ub, ux) = (unit_rows(&b, w), unit_rows(x, w));
    let mut kept = vec![];
    for row in ub.chunks_exact(w).enumerate() {
        let mut best = f32::NEG_INFINITY;
        let mut nan = false;
        for xr in ux.chunks_exact(w) {
            let d = row.1.iter().zip(xr).map(|(a, c)| *a as f64 * *c as f64).sum::<f64>() as f32;
            nan |= d.is_nan();
            best = best.max(d);
        }
        if nan {
            return crate::fail::nan(); // numpy's max propagates NaN
        }
        if best < SAME_TRACK_COS {
            kept.push(row.0);
        }
    }
    let n = kept.len();
    let pick: Vec<usize> = if n > BACKGROUND_MAX {
        ml::folds::Generator::new(0).choice_sorted(n, BACKGROUND_MAX).into_iter().map(|i| kept[i]).collect()
    } else {
        kept
    };
    Ok(pick.into_iter().flat_map(|i| b[i * w..(i + 1) * w].to_vec()).collect())
}

/// ml.save(GENRE_MODEL, bundle): HOME/my_genres.json, atomically; the .joblib it replaces removed.
fn save(bundle: Json) -> Result<PathBuf, Error> {
    let path = host::home().join("my_genres.json");
    std::fs::create_dir_all(host::home())?;
    let tmp = host::home().join(format!(".my_genres.json.{}.tmp", std::process::id()));
    let text = pyjson::dumps_compact(&obj(vec![("format", Json::Int(1)), ("bundle", bundle)]));
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path));
    let _ = std::fs::remove_file(&tmp);
    done?;
    let _ = std::fs::remove_file(host::home().join("my_genres.joblib"));
    Ok(path)
}

/// ml.from_spec(spec, labels): {"__model__": spec}, the labels (a '<U{n}' array) as the last step's classes.
fn model_json(spec: &str, labels: &[String]) -> Result<Json, Error> {
    let mut s = crate::fail::loads(spec)?;
    let width = labels.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(1);
    let arr = obj(vec![("__ndarray__", obj(vec![("dtype", Json::Str(format!("<U{width}"))), ("shape", Json::List(vec![Json::Int(labels.len() as i64)])),
                                               ("data", Json::List(labels.iter().cloned().map(Json::Str).collect()))]))]);
    let Json::Object(o) = &mut s else { return bad_value() };
    let pipeline = o.iter().any(|(k, v)| k == "type" && *v == Json::Str("pipeline".into()));
    let last = if pipeline {
        match o.iter_mut().find(|(k, _)| k == "steps") {
            Some((_, Json::List(st))) if !st.is_empty() => st.last_mut().unwrap(),
            _ => return bad_value(),
        }
    } else {
        return bad_value();
    };
    let Json::Object(lo) = last else { return bad_value() };
    match lo.iter_mut().find(|(k, _)| k == "classes") {
        Some((_, v)) => *v = arr,
        None => lo.push(("classes".into(), arr)),
    }
    Ok(obj(vec![("__model__", s)]))
}

fn ratio(hits: usize, n: usize) -> Json {
    Json::Float(analysis::np::py_round(hits as f64 / n as f64, 3))
}

/// analysis.train(...) after the sets are known, then mygenres.train's refresh: the report.
fn train_sets(sets: Sets, source: Json, place: &str) -> Result<Vec<(String, Json)>, Error> {
    let sets: Sets = sets.into_iter().filter(|s| !s.1.is_empty()).collect();
    if sets.len() < 2 {
        let found = if sets.is_empty() { "nothing".to_string() } else { format!("[{}]", sets.iter().map(|s| crate::argparse::py_repr(&s.0)).collect::<Vec<_>>().join(", ")) };
        return tk::exit(format!("Need at least 2 genres. Make one subfolder per genre (or one .m3u8 playlist per genre) {place}. Found: {found}"));
    }
    let mut cache = Cache::normal();
    // the examples to decode: the models loaded first (an error loading them is Python's to raise)
    let mut missing = false;
    for (_, files) in &sets {
        for f in files {
            if not_utf8_of(f).is_none() && cache.emb(f)?.is_none() {
                missing = true;
            }
        }
    }
    #[cfg(feature = "tf")]
    let embedder = if missing { Some(analyze::Embedder::new()?) } else { None };
    #[cfg(not(feature = "tf"))]
    if missing {
        return gap("a build without TF");
    }

    let (mut x, mut y, mut used, mut failed): (Vec<f32>, Vec<usize>, Vec<String>, Vec<String>) = (vec![], vec![], vec![], vec![]);
    let mut width: Option<usize> = None;
    let total: usize = sets.iter().map(|s| s.1.len()).sum();
    let mut done = 0;
    for (gi, (_, files)) in sets.iter().enumerate() {
        for f in files {
            done += 1;
            host::log(&format!("[{done}/{total}] listening to the examples: {}", name_of(f)));
            // cache_get(p) raises first: str(p) can't go into UTF-8
            let bad = not_utf8_of(f).map(|p| library::pathpy::encode_error(&p).unwrap_or_default());
            let got: Result<Vec<f32>, String> = if let Some(m) = bad { Err(m) } else { match cache.emb(f)? {
                Some((e, _)) => Ok(e),
                None => {
                    #[cfg(feature = "tf")]
                    {
                        match embedder.as_ref().map(|m| m.embed(f)) {
                            Some(Ok((d, e, a))) => {
                                cache.put_emb(f, d, &e, &a)?;
                                Ok(e)
                            }
                            Some(Err(m)) => Err(m),
                            None => return gap("a build without TF"),
                        }
                    }
                    #[cfg(not(feature = "tf"))]
                    return gap("a build without TF");
                }
            } };
            match got {
                Ok(e) => {
                    if *width.get_or_insert(e.len()) != e.len() {
                        return shape(); // np.vstack raises
                    }
                    x.extend(e);
                    y.push(gi);
                    used.push(f.clone());
                }
                Err(m) => {
                    failed.push(format!("{}: {m}", name_of(f)));
                    if let Some(p) = not_utf8_of(f) {
                        SKIPPED.with(|v| v.borrow_mut().push((failed[failed.len() - 1].clone(), p)));
                    }
                }
            }
        }
    }
    if x.is_empty() {
        return tk::exit(format!("None of the example tracks {place} could be read."));
    }
    let w = width.unwrap();
    let counts: Vec<(String, i64)> = sets.iter().enumerate().map(|(gi, s)| (s.0.clone(), y.iter().filter(|&&g| g == gi).count() as i64)).collect();

    host::log("Learning what the rest of your music sounds like...");
    let b = background(&used, &x, w, &mut cache)?;
    let nb = b.len() / w;
    if nb < BACKGROUND_MIN {
        return tk::exit(format!("Needs at least {BACKGROUND_MIN} scanned tracks besides the examples, to learn what the rest of your music sounds like (found {nb}). Scan your collection first, then learn your genres again."));
    }
    // labels: np.unique(ya), the genres and OTHER_GENRE in code point order
    let names: Vec<&str> = y.iter().map(|&g| sets[g].0.as_str()).chain(std::iter::repeat_n(OTHER_GENRE, nb)).collect();
    let mut labels: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    labels.sort();
    labels.dedup();
    let codes: Vec<usize> = names.iter().map(|n| labels.iter().position(|l| l == n).unwrap()).collect();
    let xf: Vec<f64> = x.iter().chain(b.iter()).map(|v| *v as f64).collect();
    let rows = y.len() + nb;

    let mut report: Vec<(String, Json)> = vec![
        ("genres".into(), Json::Object(counts.iter().map(|(g, n)| (g.clone(), Json::Int(*n))).collect())),
        ("tracks_used".into(), Json::Int(y.len() as i64)), ("everything_else".into(), Json::Int(nb as i64)),
    ];
    let min_count = counts.iter().map(|c| c.1).min().unwrap();
    if min_count >= 3 {
        let folds = min_count.min(5) as usize;
        host::log("Measuring how well it tells them apart...");
        let pred = ml::train::genre_cv(&xf, rows, w, &codes, folds).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
        let ex: Vec<&str> = pred[..y.len()].iter().map(|&c| labels[c].as_str()).collect();
        let rest = &pred[y.len()..];
        let truth: Vec<&str> = y.iter().map(|&g| sets[g].0.as_str()).collect();
        let right = ex.iter().zip(&truth).filter(|(a, b)| a == b).count();
        report.push(("cross_validated_accuracy".into(), ratio(right, y.len())));
        report.push(("accuracy_per_genre".into(), Json::Object(counts.iter().map(|(g, n)| {
            let hit = ex.iter().zip(&truth).filter(|(a, t)| *t == g && *a == g).count();
            (g.clone(), ratio(hit, *n as usize))
        }).collect())));
        report.push(("kept_built_in".into(), ratio(ex.iter().filter(|a| **a == OTHER_GENRE).count(), y.len())));
        report.push(("others_given_yours".into(), ratio(rest.iter().filter(|&&c| labels[c] != OTHER_GENRE).count(), rest.len())));
        let mut conf: Vec<(String, i64)> = vec![];
        for (t, p) in truth.iter().zip(&ex) {
            if t != p {
                let k = format!("{t} → {}", if *p == OTHER_GENRE { "built-in genre" } else { p });
                match conf.iter_mut().find(|c| c.0 == k) {
                    Some(c) => c.1 += 1,
                    None => conf.push((k, 1)),
                }
            }
        }
        conf.sort_by_key(|c| std::cmp::Reverse(c.1)); // sorted(key=-count): stable
        conf.truncate(6);
        report.push(("most_confused".into(), Json::Object(conf.into_iter().map(|(k, n)| (k, Json::Int(n))).collect())));
    } else {
        report.push(("cross_validated_accuracy".into(), Json::Null));
        report.push(("note".into(), Json::Str("Add at least 3 tracks per genre to get an accuracy estimate (20+ is better).".into())));
    }

    let spec = ml::train::genre_fit(&xf, rows, w, &codes, labels.len()).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
    let folder_kind = matches!(jkey(&source, "kind"), Some(Json::Str(k)) if k == "folder" || k == "folder_tags");
    let bundle = obj(vec![
        ("model", model_json(&spec, &labels)?),
        ("counts", bundle::enc_dict(counts.iter().map(|(g, n)| (g.clone(), Json::Int(*n))).collect())),
        ("trained_at", Json::Str(colledit::now(false)?)),
        ("source", if folder_kind { jkey(&source, "folder").cloned().unwrap_or(Json::Null) } else { Json::Null }),
        ("source_kind", source.clone()), ("report", Json::Object(report.iter().map(|(k, v)| match (k.as_str(), v) {
            // ml._enc: genre-keyed dicts as __dict__ when a genre is named like one of its tags
            ("genres" | "accuracy_per_genre", Json::Object(o)) => (k.clone(), bundle::enc_dict(o.clone())),
            _ => (k.clone(), v.clone()),
        }).collect())),
        ("examples", Json::List(used.iter().cloned().map(Json::Str).collect())),
    ]);
    let saved = save(bundle)?;
    report.push(("saved_to".into(), Json::Str(saved.to_string_lossy().into_owned())));
    if !failed.is_empty() {
        report.push(("skipped_files".into(), Json::List(failed.into_iter().take(20).map(Json::Str).collect())));
    }
    if let Some(why) = not_ready(&labels, &counts) {
        report.push(("not_usable_yet".into(), Json::Str(why)));
    }
    let small: Vec<&str> = counts.iter().filter(|c| c.1 < 15).map(|c| c.0.as_str()).collect();
    if !small.is_empty() {
        report.push(("tip".into(), Json::Str(format!("These genres have few examples and will be less reliable: {}", small.join(", ")))));
    }
    host::log("Giving your scanned tracks their genre...");
    report.push(("collection".into(), refresh(true)?));
    Ok(report)
}

/// cli.py's `train` branch.
pub(super) fn train(ns: &Namespace) -> R {
    NOT_UTF8.with(|m| m.borrow_mut().clear());
    SKIPPED.with(|m| m.borrow_mut().clear());
    let folder = text(ns, "folder").to_string();
    let (playlists, genres) = (strings(ns, "traktor_playlist"), strings(ns, "traktor_genre"));
    let use_ = text(ns, "use").to_string();
    let mut out: Vec<(String, Json)> = vec![];
    if !folder.is_empty() || !playlists.is_empty() || !genres.is_empty() {
        out = if !folder.is_empty() && truthy(ns, "by_tag") {
            let sets = tagged_set(&folder)?;
            let found: Vec<String> = sets.iter().map(|(g, v)| format!("{g} ({})", v.len())).collect();
            host::log(&format!("Genres found in the tags: {}", if found.is_empty() { "none".into() } else { found.join(", ") }));
            let f = crate::py_path(&folder);
            let place = format!("in the genre tags inside {f}");
            train_sets(sets, obj(vec![("kind", Json::Str("folder_tags".into())), ("folder", Json::Str(f))]), &place)?
        } else if !folder.is_empty() {
            let sets = training_set(&folder)?;
            train_sets(sets, obj(vec![("kind", Json::Str("folder".into())), ("folder", Json::Str(crate::py_path(&folder)))]), &format!("inside {folder}"))?
        } else {
            let (sets, source) = traktor_sets(&playlists, &genres)?;
            let sets = sets.into_iter().map(|(g, fs)| Ok((g, fs.iter().map(|f| library::pathpy::path_str(f, library::pathpy::WIN)).collect::<Result<_, _>>()?))).collect::<Result<Sets, Error>>()?;
            train_sets(sets, source, "in what you picked")?
        };
    }
    if !use_.is_empty() {
        if !["starter", "both", "mine"].contains(&use_.as_str()) {
            return internal(); // ValueError (argparse's choices keep it out)
        }
        out.push(("use".into(), set_mode(&use_)?));
    }
    // print(json.dumps(out, ensure_ascii=False)) with a skipped file's surrogates: Python's stdout writes them as the
    // name's bytes in a C / POSIX / C.UTF-8 locale (surrogateescape) and raises UnicodeEncodeError in any other
    let out = Json::Object(out);
    let text = pyjson::dumps_indent(&out, false);
    let bad: Vec<(String, std::ffi::OsString)> = match &out {
        Json::Object(o) => match o.iter().find(|(k, _)| k == "skipped_files").map(|x| &x.1) {
            Some(Json::List(skipped)) => SKIPPED.with(|m| m.borrow().clone()).into_iter()
                .filter(|(e, _)| skipped.contains(&Json::Str(e.clone()))).collect(),
            _ => vec![],
        },
        _ => vec![],
    };
    if bad.is_empty() {
        println!("{text}");
    } else if !host::py_stdout_escapes() {
        // the first surrogate in the printed text: its position counts the text's code points before it
        let (at, (_, p)) = bad.iter().filter_map(|x| text.find(&pyjson::dumps_utf8(&Json::Str(x.0.clone()))).map(|i| (i, x)))
            .min_by_key(|x| x.0).unwrap_or((0, &bad[0]));
        let name = Path::new(p).file_name().unwrap_or_default();
        let why = library::pathpy::encode_error_in(&library::pathpy::py_key(name), text[..at].chars().count() + 1);
        return library::pathpy::not_utf8_why(p, why.unwrap_or_default());
    } else {
        let mut b = text.into_bytes();
        for (e, p) in &bad {
            let name = Path::new(p).file_name().unwrap_or_default();
            let shown = library::pathpy::py_show(name);
            let raw = json_bytes(name.as_encoded_bytes(), &e[shown.len()..]);
            b = replace_bytes(&b, pyjson::dumps_utf8(&Json::Str(e.clone())).as_bytes(), &raw);
        }
        b.push(b'\n');
        use std::io::Write;
        let _ = std::io::stdout().write_all(&b);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}
