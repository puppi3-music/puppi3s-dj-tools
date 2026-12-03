//! web.py's read-only routes (docs/RUST.md stage 14-4a), each as its function in web.py does it. A child of native.rs:
//! its helpers (db, view_db, the colour and hype bodies) are used as they are. `library(lib)`'s swap of
//! collection.DB is a connection to the view's database here, under the same lock.

use super::*;
use crate::web::{Ctx, Doing, Query, py_float, py_int, py_repr};
use std::sync::Mutex;
use library::pathpy::WIN;

type J = Result<Json, Error>;

/// web._lock: one request at a time works in a library.
static LIB: Mutex<()> = Mutex::new(());

pub(super) fn lib_lock() -> std::sync::MutexGuard<'static, ()> {
    LIB.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn obj(v: Vec<(&str, Json)>) -> Json {
    Json::Object(v.into_iter().map(|(k, x)| (k.to_string(), x)).collect())
}

pub(super) fn s(x: impl Into<String>) -> Json {
    Json::Str(x.into())
}

fn opt_s(x: Option<String>) -> Json {
    x.map_or(Json::Null, Json::Str)
}

/// q.get("lib", "native").
fn q_lib(q: &Query) -> String {
    q.get("lib").unwrap_or("native").to_string()
}

fn is_view(lib: &str) -> bool {
    !lib.is_empty() && lib != "native"
}

/// web.library(lib)'s database: the normal one, or the view's (made ready as tempo.view_db makes it).
fn lib_con(lib: &str) -> Result<Con, Error> {
    if is_view(lib) {
        view_db(py_float(lib.strip_prefix("at-").unwrap_or(lib))?)
    } else {
        db()
    }
}

/// json.loads(path.read_text()) where the file exists, else None.
fn read_state(p: &Path) -> Result<Option<Json>, Error> {
    if !p.exists() {
        return Ok(None);
    }
    let t = std::fs::read_to_string(p)?;
    pyjson::loads(&t).map(Some).map_err(|m| Error::Py(format!("JSONDecodeError: {m}")))
}

fn jfield<'a>(v: &'a Option<Json>, k: &str) -> Option<&'a Json> {
    match v {
        Some(Json::Object(o)) => o.iter().find(|(n, _)| n == k).map(|(_, x)| x),
        _ => None,
    }
}

fn truthy_opt(v: &Option<Json>) -> bool {
    v.as_ref().is_some_and(|x| x.truthy())
}

/// lexicon.LIBRARY.
pub(crate) fn lexicon_library() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if cfg!(windows) {
        let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| home.join("AppData").join("Roaming"));
        base.join("lexicon").join("main.db")
    } else {
        home.join("Library/Application Support/lexicon/main.db")
    }
}

/// library.APPS.get(app, "Traktor").
fn app_label(app: Option<&Json>) -> &'static str {
    match app {
        Some(Json::Str(a)) if a == "rekordbox" => "Rekordbox",
        _ => "Traktor",
    }
}

/// tempo.status().
pub(super) fn tempo_status_json() -> J {
    let home = host::home();
    let mut out = vec![("loaded_in_traktor".into(), Json::Str(state_line(&home.join(tk::TEMPO_STATE))?)),
                       ("loaded_in_lexicon".into(), Json::Str(state_line(&home.join(LEXICON_STATE))?))];
    // HOME.glob("at-*"): nothing where the data folder isn't there yet (a fresh install's first page load)
    let names: Vec<String> = at_dirs()?.into_iter().map(|(n, _)| n).collect();
    let mut views = vec![];
    for n in names {
        let d = home.join(&n);
        let db = d.join("collection.db");
        let rest = &n[3..];
        let num = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let ok = match rest.split_once('.') { Some((a, b)) => num(a) && num(b), None => num(rest) };
        if !db.exists() || !ok {
            continue;
        }
        let r = Con::open(&db).map_err(sql)?.query("SELECT COUNT(*) FROM tracks", &[]).map_err(sql)?;
        let Some(Value::Int(c)) = r.first().and_then(|r| r.first()).cloned() else { return bad_value() };
        views.push((n.clone(), Json::Object(vec![("tracks".into(), Json::Int(c)), ("folder".into(), Json::Str(d.display().to_string()))])));
    }
    out.push(("views".into(), Json::Object(views)));
    Ok(Json::Object(out))
}

/// The at-* folders of HOME, sorted as sorted(HOME.glob("at-*")).
fn at_dirs() -> Result<Vec<(String, PathBuf)>, Error> {
    let home = host::home();
    let Ok(rd) = std::fs::read_dir(&home) else { return Ok(vec![]) };
    let mut v: Vec<(String, PathBuf)> = rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("at-")).map(|n| (n.clone(), home.join(&n))).collect();
    v.sort();
    Ok(v)
}

// ---- /api/libraries, /api/lexicon/missing -------------------------------------------------------------------------

/// web.libraries().
pub fn libraries(_: &Ctx, _: &Query) -> J {
    let mut libs = vec![obj(vec![("id", s("native")), ("label", s("Normal (each track at its own tempo)")), ("bpm", Json::Null)])];
    for (name, d) in at_dirs()? {
        if !d.join("collection.db").exists() {
            continue;
        }
        let Ok(bpm) = py_float(&name[3..]) else { continue };
        libs.push(obj(vec![("id", s(name.clone())), ("label", s(format!("{} BPM tempo view", tt::fmt_g(bpm)))),
                           ("bpm", Json::Float(bpm))]));
    }
    let home = host::home();
    let st = read_state(&home.join(tk::TEMPO_STATE))?;
    let lx = read_state(&home.join(LEXICON_STATE))?;
    let status = tempo_status_json()?;
    let app = tk::app()?;
    Ok(obj(vec![
        ("libraries", Json::List(libs)),
        ("loaded_view", if truthy_opt(&st) { jfield(&st, "bpm").cloned().unwrap_or(Json::Null) } else { Json::Null }),
        ("status", status),
        ("lexicon", Json::Bool(lx.is_some() || lexicon_library().exists())),
        ("lexicon_view", if truthy_opt(&lx) { jfield(&lx, "bpm").cloned().unwrap_or(Json::Null) } else { Json::Null }),
        ("loaded_app", if truthy_opt(&st) { s(app_label(jfield(&st, "app"))) } else { Json::Null }),
        ("home", s(home.display().to_string())),
        ("colours", Json::List(COLOR_NAMES.iter().map(|c| s(*c)).collect())),
        ("app", s(app.clone())),
        ("app_name", s(if app == "rekordbox" { "Rekordbox" } else { "Traktor" })),
    ]))
}

/// web.lexicon_missing().
pub fn lexicon_missing(_: &Ctx, _: &Query) -> J {
    if tk::app()? != "traktor" || !lexicon_library().exists() {
        return Ok(obj(vec![("missing", Json::List(vec![])), ("count", Json::Int(0))]));
    }
    let r = (|| -> Result<(Vec<String>, usize), Error> {
        let rec: Vec<String> = library::find::recording_dirs(&tk::settings(), None,
            &["Browser.Dir.Recordings".into(), "Browser.Dir.Loops".into()])?.into_iter().map(|d| sep_end(&d)).collect();
        let mut exts: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
        exts.sort();
        let (files, _) = library::traktor::collection_tracks(&tk::find_collection(None)?, &exts)?;
        let mut files: Vec<String> = files.iter().map(|f| library::pathpy::path_str(f, WIN)).collect::<Result<_, _>>()?;
        library::collection::sort_paths(&mut files, WIN)?;
        let files: Vec<String> = files.into_iter().filter(|f| !rec.iter().any(|d| f.starts_with(d.as_str()))).collect();
        let known = lexicon_known(&lexicon_library())?;
        let miss: Vec<String> = files.into_iter().filter(|f| !known.contains(&library::text::nfc(f))).collect();
        Ok((miss.iter().take(5).map(|m| library::pathpy::basename(m, WIN).to_string()).collect(), miss.len()))
    })();
    match r {
        Ok((miss, n)) => {
            let lx = read_state(&host::home().join(LEXICON_STATE))?;
            let view = if truthy_opt(&lx) { jfield(&lx, "bpm").cloned().unwrap_or(Json::Null) } else { Json::Null };
            Ok(obj(vec![("missing", Json::List(miss.into_iter().map(s).collect())), ("count", Json::Int(n as i64)),
                        ("lexicon_view", view)]))
        }
        Err(e) if system_exit(&e).is_some() || matches!(e, Error::Io(_) | Error::Raised(_)) =>
            Ok(obj(vec![("missing", Json::List(vec![])), ("count", Json::Int(0))])),
        Err(e) => Err(e),
    }
}

/// os.path.join(d, ""): the folder with one separator at its end (none after a bare Windows drive).
fn sep_end(d: &str) -> String {
    library::pathpy::os_join(d, &[""], WIN)
}

/// lexicon.known_paths(db): every file Lexicon's library holds, as our databases write paths (read-only).
fn lexicon_known(db: &Path) -> Result<std::collections::HashSet<String>, Error> {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| Error::Raised(e.into()))?;
    let mut con = Con(c);
    let mut out = std::collections::HashSet::new();
    for r in con.query("SELECT location FROM Track", &[]).map_err(sql)? {
        let loc = match &r[0] { Value::Text(t) => Some(t.as_str()), Value::Null => None, _ => return bad_value() };
        out.extend(library::lexicon::paths(loc));
    }
    Ok(out)
}

// ---- /api/stats, /api/suggest, /api/hype ---------------------------------------------------------------------------

/// web.colour_sync(): colors.sync_traktor_colours(), named for the page.
fn colour_sync() -> Result<(), Error> {
    let name = if tk::app()? == "rekordbox" { "Rekordbox" } else { "Traktor" };
    let _d = Doing::new(&format!("Reading your colours from {name}"));
    colors::sync_traktor_colours(None)
}

/// tempo.view_colours(con): your colour per track moved by the view's shift (a held colour stays yours).
fn view_colours(view: &mut Con) -> Result<HashMap<String, String>, Error> {
    let mut native = db()?;
    let mut yours: HashMap<String, String> = HashMap::new();
    for r in native.query("SELECT path, traktor_color FROM tracks WHERE traktor_color IS NOT NULL", &[]).map_err(sql)? {
        if let (Value::Text(p), Value::Text(c)) = (&r[0], &r[1]) {
            yours.insert(p.clone(), c.clone());
        }
    }
    let mut hc = hold_db()?; // collection.held("colour"): the normal library's table, made if not there yet
    let held: std::collections::HashSet<String> = colledit::held(&mut hc, "colour")?.into_iter()
        .filter_map(|v| if let Value::Text(p) = v { Some(p) } else { None }).collect();
    hc.commit().map_err(sql)?;
    drop(native);
    let mut out = HashMap::new();
    for r in view.query("SELECT path, color_position, native_color_position FROM tracks", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { continue };
        let Some(y) = yours.get(p) else { continue };
        let at = if held.contains(p) { None } else {
            tt::shifted_colour(tt::colour_index(Some(y)), vnum(&r[1])?, vnum(&r[2])?).map_err(Error::Py)?
        };
        out.insert(p.clone(), match at { Some(i) if i >= 1 => COLOR_NAMES[(i - 1) as usize].to_string(), _ => y.clone() });
    }
    Ok(out)
}

/// web.stats(lib).
pub fn stats(_: &Ctx, q: &Query) -> J {
    let lib = q_lib(q);
    colour_sync()?;
    let _l = lib_lock();
    let mut con = lib_con(&lib)?;
    let mut out = colledit::summary(&mut con, &colors())?;
    if is_view(&lib) {
        let vc = view_colours(&mut con)?;
        let mut n: HashMap<String, i64> = HashMap::new();
        for r in con.query("SELECT path, color FROM tracks", &[]).map_err(sql)? {
            let c = match (&r[0], &r[1]) {
                (Value::Text(p), c) => vc.get(p).cloned().or_else(|| if let Value::Text(c) = c { Some(c.clone()) } else { None }),
                _ => None,
            };
            if let Some(c) = c {
                *n.entry(c).or_default() += 1;
            }
        }
        let cols = Json::Object(COLOR_NAMES.iter().filter(|c| n.get(**c).copied().unwrap_or(0) > 0)
            .map(|c| (c.to_string(), Json::Int(n[*c]))).collect());
        if let Json::Object(o) = &mut out {
            tk::put(o, "colours", cols);
        }
    }
    Ok(out)
}

/// web.suggest(lib, path, tolerance, same_genre, limit).
pub fn suggest(_: &Ctx, q: &Query) -> J {
    let lib = q_lib(q);
    let path = q.need("path")?.to_string();
    let tol = q.num("tolerance", Some(4.0))?.unwrap_or(4.0);
    let same = q.get("same_genre").unwrap_or("1") == "1";
    let limit = py_int(q.num("limit", Some(30.0))?.unwrap_or(30.0))?;
    let _l = lib_lock();
    let mut con = lib_con(&lib)?;
    colledit::mix_suggestions(&mut con, &path, tol, same, limit, &colors())
}

/// web.hype(lib, **filters): hype.find(rescore=False, colours=the library's own).
pub fn hype(_: &Ctx, q: &Query) -> J {
    let lib = q_lib(q);
    let a = HypeArgs {
        nml: None,
        least: q.get("least") == Some("1"),
        colour: q.get("colour").filter(|c| !c.is_empty()).map(String::from),
        bpm: q.num("bpm", None)?,
        tol: q.num("tolerance", Some(4.0))?.unwrap_or(4.0),
        key: q.get("key").filter(|c| !c.is_empty()).map(String::from),
        gems: q.get("gems") == Some("1"),
        limit: py_int(q.num("limit", Some(100.0))?.unwrap_or(100.0))?,
    };
    let _l = lib_lock();
    let mut con = lib_con(&lib)?;
    let colours = if is_view(&lib) { view_colours(&mut con)? } else {
        let mut m = HashMap::new();
        for r in con.query("SELECT path, traktor_color FROM tracks WHERE traktor_color IS NOT NULL", &[]).map_err(sql)? {
            if let (Value::Text(p), Value::Text(c)) = (&r[0], &r[1]) {
                m.insert(p.clone(), c.clone());
            }
        }
        m
    };
    hype_find_with(&mut con, &a, false, Some(&colours))
}

// ---- colours -----------------------------------------------------------------------------------------------------

/// The colour bodies' own checks before they run (colors(): no database: Python's).
fn colour_checks() -> Result<(), Error> {
    if !db_path().exists() {
        return bad_value();
    }
    Ok(())
}

/// web.colour_review(limit).
pub fn colour_review(_: &Ctx, q: &Query) -> J {
    let limit = py_int(q.num("limit", Some(200.0))?.unwrap_or(200.0))?;
    let _l = lib_lock();
    colour_checks()?;
    let b = colors::review_bundle()?;
    colors::review(&b, colors::ReviewOpts { apply: false, dry: false, min_gap: 2.5, min_conf: 0.75, nml: None, ask: false,
                                            only: None, planned: false, limit })
}

/// web.colour_explain(): colors.explain(extract=False).
pub fn colour_explain(_: &Ctx, _: &Query) -> J {
    let _l = lib_lock();
    colour_checks()?;
    colors::explain_json(None)
}

/// web.colour_kept().
pub fn colour_kept(_: &Ctx, _: &Query) -> J {
    let _l = lib_lock();
    colour_checks()?;
    colors::kept(None, None, None)
}

// ---- /api/tempo/report -------------------------------------------------------------------------------------------

/// web.tempo_report(bpm, limit).
pub fn tempo_report(_: &Ctx, q: &Query) -> J {
    let bpm = q.num("bpm", Some(145.0))?.unwrap_or(145.0);
    let limit = py_int(q.num("limit", Some(25.0))?.unwrap_or(25.0))?;
    if !view_home(bpm).join("collection.db").exists() {
        return tk::exit(format!("No {} BPM tempo view yet: scan it on the Setup tab (Tempo view step).", tt::fmt_g(bpm)));
    }
    let _l = lib_lock();
    let mut con = view_db(bpm)?;
    let rows = joined_rows(&mut con)?;
    let c = tt::compare(bpm, &rows).map_err(Error::Unsupported)?;
    let Some(r) = tt::report(&c, limit.max(0) as usize).map_err(Error::Unsupported)? else { return no_view(&tt::fmt_g(bpm)) };
    Ok(report_json(&Json::Float(bpm), &r))
}

// ---- saved files and recordings ----------------------------------------------------------------------------------

/// os.stat's st_mtime as Python's float.
fn mtime(m: &std::fs::Metadata) -> f64 {
    library::pathpy::st_mtime(m).unwrap_or(0.0)
}

/// web._json_in(path): the JSON object in a saved run output.
pub(super) fn json_in(p: &Path) -> Result<Option<Json>, Error> {
    let text = String::from_utf8_lossy(&std::fs::read(p)?).into_owned();
    let Some(i) = text.find('{') else { return Ok(None) };
    Ok(pyjson::raw_decode(&text[i..]).ok())
}

/// Path(x).name on this system.
pub(super) fn path_name(x: &str) -> &str {
    library::write::path_name(x)
}

/// Path(x).stem.
pub(super) fn path_stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

pub(super) fn path_suffix(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i..].to_string(),
        _ => String::new(),
    }
}

/// sorted(d.glob("*")): the folder's entries (hidden ones too), sorted by path.
fn entries(d: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(d) else { return vec![] };
    let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    v.sort();
    v
}

/// web.saved_files(dirs).
fn saved_files(dirs: &[PathBuf]) -> Result<Vec<Json>, Error> {
    let mut out: Vec<(f64, Json)> = vec![];
    for (n, d) in dirs.iter().enumerate() {
        for f in entries(d) {
            let name = f.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let suf = path_suffix(&name).to_lowercase();
            if !(suf == ".json" || suf == ".txt") || !f.is_file() {
                continue;
            }
            let Some(Json::Object(data)) = json_in(&f)? else { continue };
            let get = |k: &str| data.iter().find(|(n, _)| n == k).map(|(_, v)| v);
            let kind = if get("type") == Some(&s("dj_mix")) { "mix" }
                else if get("bpm").is_some() && get("dj_genre").is_some() { "track" }
                else if get("trained_on").is_some() { "colour model" } else { "other" };
            let m = mtime(&std::fs::metadata(&f)?);
            let rec = match get("file") {
                Some(v) if v.truthy() => match v {
                    Json::Str(x) => s(path_name(x)),
                    _ => return Err(Error::Py("TypeError: expected str, bytes or os.PathLike object".into())),
                },
                _ => Json::Null,
            };
            out.push((m, obj(vec![("id", s(format!("{n}/{name}"))), ("name", s(name.clone())), ("folder", s(d.display().to_string())),
                                  ("kind", s(kind)), ("modified", Json::Float(m)), ("duration", get("duration").cloned().unwrap_or(Json::Null)),
                                  ("recording", rec)])));
        }
    }
    out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out.into_iter().map(|x| x.1).collect())
}

/// /api/saved.
pub fn saved(c: &Ctx, _: &Query) -> J {
    Ok(obj(vec![("files", Json::List(saved_files(&c.dirs)?)),
                ("folders", Json::List(c.dirs.iter().map(|d| s(d.display().to_string())).collect()))]))
}

/// web._saved_path(dirs, ident).
pub(super) fn saved_path(dirs: &[PathBuf], ident: &str) -> Result<PathBuf, Error> {
    let unknown = || Error::Py("ValueError: unknown file".into());
    let (i, name) = ident.split_once('/').unwrap_or((ident, ""));
    if i.is_empty() || !i.bytes().all(|b| b.is_ascii_digit()) {
        return Err(unknown());
    }
    let i: usize = i.parse().map_err(|_| unknown())?;
    if i >= dirs.len() || path_name(name) != name || name.contains('\\') || name.starts_with('.') {
        return Err(unknown());
    }
    let f = dirs[i].join(name);
    if !f.is_file() {
        return Err(unknown());
    }
    Ok(f)
}

/// web.played_tracks(tracks): {track number: {hype, colour, guessed}} from the normal library, by path, else
/// artist + title (lower-cased); a track with none of hype or a colour is left out.
fn played_tracks(tracks: &Json) -> J {
    let db = db_path();
    if !db.exists() {
        return Ok(Json::Object(vec![]));
    }
    let mut con = Con::open(&db).map_err(sql)?;
    let rows = con.query("SELECT path, lower(coalesce(artist, '')), lower(coalesce(title, '')), hype, traktor_color, color FROM tracks", &[]).map_err(sql)?;
    drop(con);
    let text = |v: &Value| if let Value::Text(t) = v { t.clone() } else { String::new() };
    let mut by_path: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<(String, String), usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by_path.insert(text(&r[0]), i);
        by_name.insert((text(&r[1]), text(&r[2])), i);
    }
    let Json::List(ts) = tracks else { return bad_value() };
    let mut out: Vec<(String, Json)> = vec![];
    for t in ts {
        let g = |k: &str| match jkey(t, k) { Some(Json::Str(x)) => x.clone(), _ => String::new() };
        let hit = by_path.get(&g("path")).or_else(|| by_name.get(&(py_lower(&g("artist")), py_lower(&g("title")))));
        let Some(r) = hit.map(|i| &rows[*i]) else { continue };
        let yours = r[4] != Value::Null && !text(&r[4]).is_empty();
        if r[3] != Value::Null || yours || (r[5] != Value::Null && !text(&r[5]).is_empty()) {
            let n = match jkey(t, "n") { Some(Json::Int(n)) => n.to_string(), Some(Json::Str(n)) => n.clone(), _ => return bad_value() };
            let colour = if yours { value_json(&r[4]) } else { value_json(&r[5]) };
            tk::put(&mut out, &n, obj(vec![("hype", value_json(&r[3])), ("colour", colour), ("guessed", Json::Bool(!yours))]));
        }
    }
    Ok(Json::Object(out))
}

/// web.saved_file(dirs, ident).
pub fn saved_file(c: &Ctx, q: &Query) -> J {
    let f = saved_path(&c.dirs, q.need("id")?)?;
    let mut data = json_in(&f)?.unwrap_or(Json::Null);
    if let Json::Object(o) = &mut data
        && o.iter().any(|(k, v)| k == "type" && *v == s("dj_mix"))
    {
        if !o.iter().any(|(k, _)| k == "analysed_at") {
            let m = std::fs::metadata(&f)?;
            o.push(("analysed_at".into(), s(gm_stamp(library::pathpy::mtime_parts(&m)?.0))));
        }
        let tracks = o.iter().find(|(k, _)| k == "tracklist").and_then(|(_, t)| match t {
            Json::Object(t) => t.iter().find(|(k, _)| k == "tracks").map(|(_, v)| v.clone()),
            _ => None,
        });
        if let Some(t) = tracks.filter(|t| t.truthy()) {
            colour_sync()?;
            let lib = played_tracks(&t)?;
            tk::put(o, "library", lib);
        }
    }
    Ok(data)
}

/// time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t)).
fn gm_stamp(t: i64) -> String {
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    // civil from days (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// web.mixreport.report(log_dirs) for /api/mixes-report.
pub fn mixes_report(c: &Ctx, _: &Query) -> J {
    let dirs: Vec<String> = c.dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
    let db = db_path();
    let rows = if db.exists() {
        let mut con = Con::open(&db).map_err(sql)?;
        Some(con.query("SELECT path, lower(coalesce(artist, '')), lower(coalesce(title, '')), hype, traktor_color, \
                        color FROM tracks", &[]).map_err(sql)?)
    } else { None };
    let moods: Vec<String> = library::model_files::MOODS.iter().map(|s| s.to_string()).collect();
    let mut cb = |t: &Json| played(&rows, t);
    library::mixtools::report(&dirs, Some(&db.to_string_lossy()), &moods, &mut cb).map_err(un)
}

/// traktor.recording_dirs(settings=("Browser.Dir.Recordings",)).
fn recording_folders() -> Result<Vec<String>, Error> {
    library::find::recording_dirs(&tk::settings(), None, &["Browser.Dir.Recordings".to_string()])
}

/// Path(d).rglob("*")'s files, in its order (each folder's entries, then its subfolders', links followed).
fn rglob(d: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let ents: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    out.extend(ents.iter().cloned());
    if depth > 40 {
        return;
    }
    for e in ents {
        if e.is_dir() {
            rglob(&e, out, depth + 1);
        }
    }
}

const REC_FORMATS: [&str; 4] = [".wav", ".aiff", ".aif", ".flac"];

fn mix_threshold() -> f64 {
    std::env::var("TRACK_ANALYZER_MIX_THRESHOLD").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(720.0)
}

/// (path, size, mtime) → length in seconds.
type Lengths = HashMap<(String, u64, u64), Option<f64>>;
static REC_LEN: Mutex<Option<Lengths>> = Mutex::new(None);

/// web.recordings(dirs).
pub fn recordings(c: &Ctx, _: &Query) -> J {
    let mut done: Vec<(String, Vec<Json>)> = vec![];
    for f in saved_files(&c.dirs)? {
        let Json::Object(o) = &f else { continue };
        let get = |k: &str| o.iter().find(|(n, _)| n == k).map(|(_, v)| v);
        if get("kind") == Some(&s("mix"))
            && let Some(Json::Str(r)) = get("recording")
            && !r.is_empty()
        {
            let stem = path_stem(path_name(r)).to_string();
            let id = get("id").cloned().unwrap_or(Json::Null);
            match done.iter_mut().find(|x| x.0 == stem) {
                Some(x) => x.1.push(id),
                None => done.push((stem, vec![id])),
            }
        }
    }
    let folders = recording_folders()?;
    let rank = |f: &str| {
        let suf = path_suffix(path_name(f)).to_lowercase();
        REC_FORMATS.iter().position(|x| *x == suf).unwrap_or(REC_FORMATS.len())
    };
    let mut best: Vec<(String, PathBuf)> = vec![];
    for d in &folders {
        let mut all = vec![];
        rglob(Path::new(d), &mut all, 0);
        for f in all {
            let name = f.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            let suf = path_suffix(&name).to_lowercase();
            if !crate::media::AUDIO_EXTS.contains(&suf.as_str()) || name.starts_with('.') || !f.is_file() {
                continue;
            }
            let stem = path_stem(&name).to_string();
            let fs = f.to_string_lossy().into_owned();
            match best.iter_mut().find(|x| x.0 == stem) {
                Some(x) => {
                    if rank(&fs) < rank(&x.1.to_string_lossy()) {
                        x.1 = f;
                    }
                }
                None => best.push((stem, f)),
            }
        }
    }
    let mut out: Vec<(f64, Json)> = vec![];
    for (stem, f) in best {
        let m = std::fs::metadata(&f)?;
        let (mt, mn) = library::pathpy::mtime_parts(&m)?;
        let key = (f.to_string_lossy().into_owned(), m.len(), mn as u64 ^ (mt as u64) << 30);
        let secs = {
            let mut g = REC_LEN.lock().unwrap_or_else(|e| e.into_inner());
            let map = g.get_or_insert_with(HashMap::new);
            *map.entry(key).or_insert_with(|| tags::audio_length(&f))
        };
        if secs.is_some_and(|x| x <= mix_threshold()) {
            continue;
        }
        let mt = mtime(&m);
        let saved = done.iter().find(|x| x.0 == stem).map(|x| x.1.clone()).unwrap_or_default();
        out.push((mt, obj(vec![("path", s(f.display().to_string())),
                               ("name", s(f.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default())),
                               ("folder", s(f.parent().map(|p| p.display().to_string()).unwrap_or_default())),
                               ("modified", Json::Float(mt)), ("seconds", secs.map_or(Json::Null, Json::Float)),
                               ("saved", Json::List(saved))])));
    }
    out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(obj(vec![("folders", Json::List(folders.into_iter().map(s).collect())),
                ("recordings", Json::List(out.into_iter().map(|x| x.1).collect()))]))
}

/// str(x) of a JSON value.
pub(super) fn py_str(v: &Json) -> String {
    match v {
        Json::Str(x) => x.clone(),
        Json::Null => "None".into(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => pyjson::float_repr(*f),
        other => pyjson::dumps(other),
    }
}

/// int(x) of a JSON value.
pub(super) fn py_int_of(v: &Json) -> Result<i64, Error> {
    match v {
        Json::Int(i) => Ok(*i),
        Json::Bool(b) => Ok(*b as i64),
        Json::Float(f) => py_int(*f),
        Json::Str(x) => x.trim().parse::<i64>().map_err(|_| Error::Py(format!("ValueError: invalid literal for int() with base 10: {}", py_repr(x)))),
        Json::Null => Err(Error::Py("TypeError: int() argument must be a string, a bytes-like object or a real number, not 'NoneType'".into())),
        Json::List(_) => Err(Error::Py("TypeError: int() argument must be a string, a bytes-like object or a real number, not 'list'".into())),
        Json::Object(_) => Err(Error::Py("TypeError: int() argument must be a string, a bytes-like object or a real number, not 'dict'".into())),
    }
}

pub(super) fn body<'a>(b: &'a [(String, Json)], k: &str) -> Result<&'a Json, Error> {
    b.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v).ok_or_else(|| Error::Py(format!("KeyError: {}", py_repr(k))))
}

/// POST /api/recordings/find: web.find_recording(name, size).
pub fn find_recording(_: &Ctx, b: &[(String, Json)]) -> J {
    let name = py_str(body(b, "name")?);
    let size = py_int_of(body(b, "size")?)?;
    for d in recording_folders()? {
        let want = path_name(&name);
        if want.is_empty() {
            return Ok(obj(vec![("path", Json::Null)]));
        }
        let mut all = vec![];
        rglob(Path::new(&d), &mut all, 0);
        for f in all {
            if f.file_name().is_some_and(|n| n.to_string_lossy() == want) && f.is_file()
                && std::fs::metadata(&f).is_ok_and(|m| m.len() as i64 == size)
            {
                return Ok(obj(vec![("path", s(f.display().to_string()))]));
            }
        }
    }
    Ok(obj(vec![("path", Json::Null)]))
}

// ---- small ones --------------------------------------------------------------------------------------------------

/// /api/app-running: {"running": the chosen DJ app's running_state() is True}.
pub fn app_running(_: &Ctx, _: &Query) -> J {
    let r = if tk::app()? == "rekordbox" { rbsync::running() } else { tk::running_state() };
    Ok(obj(vec![("running", Json::Bool(r == Some(true)))]))
}

pub(super) const LOOPS_FOLDER: &str = "Track Analyzer loops";

/// web.FILE_MANAGER.
pub(crate) fn file_manager() -> &'static str {
    if cfg!(target_os = "macos") { "Finder" } else if cfg!(windows) { "Explorer" } else { "file manager" }
}

/// web.sample_folders().
pub fn sample_folders(_: &Ctx, _: &Query) -> J {
    let root = sample_root()?;
    let mut folders: Vec<String> = vec![];
    if root.is_dir() {
        for e in std::fs::read_dir(&root)?.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && !n.starts_with('.') {
                folders.push(n);
            }
        }
    }
    folders.push(LOOPS_FOLDER.into());
    folders.sort();
    folders.dedup();
    Ok(obj(vec![("root", s(root.display().to_string())), ("folders", Json::List(folders.into_iter().map(s).collect())),
                ("default", s(LOOPS_FOLDER)), ("file_manager", s(file_manager())), ("app", s(tk::app()?))]))
}

/// web.my_genres_preview(mode): mygenres.preview(mode).
pub fn genres_preview(_: &Ctx, q: &Query) -> J {
    let mode = q.get("mode").unwrap_or("both").to_string();
    if mode != "both" && mode != "mine" {
        return Err(Error::Py("ValueError: preview mode must be both or mine".into()));
    }
    let _l = lib_lock();
    let mut con = db()?;
    let hand: std::collections::HashSet<String> = edit_manual(&mut con)?.into_iter()
        .filter(|(_, f)| f.iter().any(|(k, _)| k == "genre")).map(|(p, _)| p).collect();
    library::scanloop::my_genres_preview(&mut con, &mode, 500, &hand)
}

// ---- still to come in 14-4a --------------------------------------------------------------------------------------

const TRACK_COLS: [&str; 46] = ["path", "artist", "title", "filename", "album", "folder", "type", "duration_sec", "bpm",
    "traktor_bpm", "key", "camelot", "cnn_key", "cnn_camelot", "traktor_camelot", "lufs", "loudness_range", "genre",
    "genre_score", "genre_2", "genre_2_score", "genre_3", "genre_3_score", "my_genre", "my_genre_confidence",
    "trained_genre", "trained_genre_confidence", "nearest_genre", "nearest_genre_confidence", "tag_genre", "styles",
    "traktor_color", "color", "color_position", "color_confidence", "mood_aggressive", "mood_happy", "mood_party",
    "mood_relaxed", "mood_sad", "instruments", "approachability", "hype", "error", "scanned_at", "source_bpm"];

type Row = Vec<(String, Json)>;

fn rget<'a>(r: &'a Row, k: &str) -> Option<&'a Json> {
    r.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

/// r.get(k), None and missing alike.
fn rtext(r: &Row, k: &str) -> Option<String> {
    match rget(r, k) {
        Some(Json::Str(x)) => Some(x.clone()),
        _ => None,
    }
}

fn rnum(r: &Row, k: &str) -> Option<f64> {
    match rget(r, k) {
        Some(Json::Float(x)) => Some(*x),
        Some(Json::Int(i)) => Some(*i as f64),
        _ => None,
    }
}

/// `a or b` of two row values.
fn or_json(a: Option<&Json>, b: Option<&Json>) -> Json {
    match a {
        Some(x) if x.truthy() => x.clone(),
        _ => b.cloned().unwrap_or(Json::Null),
    }
}

/// colors.unbiased_positions(): {path: cross-validated position} per the switch.
fn unbiased_positions(bs: &colors::Bundles) -> Result<HashMap<String, f64>, Error> {
    let Some(own) = bs.own.as_ref() else { return Ok(HashMap::new()) };
    let cv = match own.get("cv").map(bundle::plain).transpose()? { Some(c) if c.truthy() => c, _ => return Ok(HashMap::new()) };
    if own.truthy("starter") || bs.mode == "starter" {
        return Ok(HashMap::new());
    }
    let nums = |j: Option<&Json>| -> Option<Vec<Option<f64>>> {
        match j {
            Some(Json::List(l)) => Some(l.iter().map(|x| match x { Json::Float(f) => Some(*f), Json::Int(i) => Some(*i as f64), _ => None }).collect()),
            _ => None,
        }
    };
    let Some(pos) = nums(jkey(&cv, "position")) else { return bad_value() };
    let mut pos: Vec<f64> = pos.into_iter().map(|x| x.unwrap_or(f64::NAN)).collect();
    if bs.mode == "both" {
        let sw = own.get("switch").map(bundle::plain).transpose()?;
        let sp = sw.as_ref().and_then(|s| nums(jkey(s, "starter_position")));
        let Some(sp) = sp.filter(|v| !v.is_empty() && v.len() == pos.len()) else { return Ok(HashMap::new()) };
        let w = bundle::switch_weight(&own.b)?;
        pos = pos.iter().zip(&sp).map(|(p, s)| match s { Some(s) => w * p + (1.0 - w) * s, None => *p }).collect();
    }
    match jkey(&cv, "paths") {
        Some(Json::List(ps)) if !ps.is_empty() => Ok(ps.iter().zip(pos).filter_map(|(p, x)| match p { Json::Str(p) => Some((p.clone(), x)), _ => None }).collect()),
        _ => {
            // bundles from before the paths were stored: the labels are in training order, unless a track was
            // dropped on the way
            let labels = match own.get("labels").map(bundle::plain).transpose()? {
                Some(Json::Object(o)) => o,
                Some(l) if !l.truthy() => vec![],
                None => vec![],
                Some(_) => return bad_value(),
            };
            if labels.len() != pos.len() {
                return Ok(HashMap::new());
            }
            let truth = match jkey(&cv, "truth") {
                Some(Json::List(t)) => t.clone(),
                _ => return bad_value(),
            };
            for ((_, c), t) in labels.iter().zip(&truth) {
                // int(c) != t
                let c = match c {
                    Json::Int(i) => *i as f64,
                    Json::Bool(b) => *b as i64 as f64,
                    Json::Float(f) if f.is_finite() => f.trunc(),
                    _ => return bad_value(),
                };
                let same = match t {
                    Json::Int(i) => *i as f64 == c,
                    Json::Bool(b) => *b as i64 as f64 == c,
                    Json::Float(f) => *f == c,
                    _ => false,
                };
                if !same {
                    return Ok(HashMap::new());
                }
            }
            Ok(labels.into_iter().map(|(p, _)| p).zip(pos).collect())
        }
    }
}

/// web._unbiased_colours(rows).
fn unbiased_colours(rows: &mut [Row]) -> Result<(), Error> {
    let bs = colors::Bundles::read()?;
    let up = unbiased_positions(&bs)?;
    let cv = bs.confidence_cv()?;
    let has_b = bs.mode == "starter" && bs.starter.is_some() || bs.mode != "starter" && (bs.own.is_some() || cv.is_some());
    let conf = |pos: f64, v: i64, within: i64| cv.as_ref().map_or(Json::Null, |c| Json::Float(colors::color_confidence(c, pos, v, within)));
    for r in rows.iter_mut() {
        let p = rtext(r, "path").unwrap_or_default();
        if let Some(mut pos) = up.get(&p).copied() {
            if let (Some(n), Some(c)) = (rnum(r, "native_color_position"), rnum(r, "color_position")) {
                pos += c - n;
            }
            let d = colors::describe_position(pos);
            tk::put(r, "color", s(d.color));
            tk::put(r, "color_position", Json::Float(d.position));
            tk::put(r, "colour_unbiased", Json::Bool(true));
            tk::put(r, "color_confidence", conf(d.position, d.value, 0));
        }
        if has_b && let Some(cp) = rnum(r, "color_position") {
            let d = colors::describe_position(cp);
            tk::put(r, "color_confidence_near", conf(d.position, d.value, 1));
        }
    }
    Ok(())
}

/// colors.review_marks(colour_now).
fn review_marks(colour_now: &HashMap<String, Option<String>>) -> Result<HashMap<String, Json>, Error> {
    let bs = colors::Bundles::read()?;
    let Some(b) = bs.model() else { return Ok(HashMap::new()) };
    if b.truthy("starter") || b.get("kind") == Some(&s("classes")) || !b.truthy("cv") {
        return Ok(HashMap::new());
    }
    let Some(cv) = b.cv.as_ref() else { return Ok(HashMap::new()) };
    let keep = colors::kept_forever()?;
    let plan: HashMap<String, String> = colors::plans()?.into_iter().collect();
    let mut out = HashMap::new();
    let Some(Json::List(dis)) = b.get("disagreements").map(bundle::plain).transpose()? else { return Ok(out) };
    for d in dis {
        let Some(Json::Str(p)) = jkey(&d, "path").cloned() else { return bad_value() };
        let (Some(Json::Str(sl)), Some(Json::Str(yc))) = (jkey(&d, "sounds_like").cloned(), jkey(&d, "your_colour").cloned()) else { return bad_value() };
        let now = colour_now.get(&p).cloned().flatten();
        if keep.contains(&p) || now.as_ref().is_some_and(|c| *c != yc) {
            continue;
        }
        let Some(pos) = jkey(&d, "position").and_then(jnum) else { return bad_value() };
        let Some(i) = COLOR_NAMES.iter().position(|c| *c == sl) else { return bad_value() };
        let mut r = vec![("sounds_like".to_string(), s(sl)), ("your_colour".into(), s(yc)),
                         ("confidence_exact".into(), Json::Float(colors::color_confidence(cv, pos, i as i64 + 1, 0)))];
        if let Some(a) = plan.get(&p) {
            r.push(("marked".into(), s(a.clone())));
        }
        out.insert(p, Json::Object(r));
    }
    Ok(out)
}

/// web.colour_guesses(): the app's guessed colours nobody has checked (empty where the DJ app can't be read).
pub(super) fn colour_guesses() -> Result<std::collections::HashSet<String>, Error> {
    let r = (|| -> Result<Vec<(String, i64)>, Error> {
        let (_f, colours, _n) = colors::read_traktor_colors(None)?;
        colors::unchecked_guesses(&colours)
    })();
    match r {
        Ok(v) => Ok(v.into_iter().map(|x| x.0).collect()),
        Err(Error::Io(_)) => Ok(Default::default()),
        Err(e) if system_exit(&e).is_some() => Ok(Default::default()),
        Err(e) => Err(e),
    }
}

/// cues.plans(): {path: (grid, plan, at)}.
fn cue_plans() -> Result<HashMap<String, (Json, Json, Json)>, Error> {
    let mut con = db()?;
    cue_tables(&mut con)?;
    let mut out = HashMap::new();
    for r in con.query("SELECT * FROM cue_plan", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let plan = match &r[2] { Value::Text(t) => pyjson::loads(t).map_err(|m| Error::Py(format!("JSONDecodeError: {m}")))?, _ => return bad_value() };
        out.insert(p.clone(), (value_json(&r[1]), plan, value_json(&r[3])));
    }
    con.commit().map_err(sql)?;
    Ok(out)
}

/// gridfix.plans() and ignored(): {path: [bpm, grid_ms, shift_ms]}.
fn grid_rows(table: &str) -> Result<HashMap<String, Vec<Option<f64>>>, Error> {
    let mut con = db()?;
    grid_tables(&mut con)?;
    let mut out = HashMap::new();
    for r in con.query(&format!("SELECT * FROM {table}"), &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        out.insert(p.clone(), r[1..].iter().map(|v| vnum(v).ok().flatten()).collect());
    }
    con.commit().map_err(sql)?;
    Ok(out)
}

/// gridfix.same(a, bpm, grid_ms).
fn grid_same(a: &[Option<f64>], bpm: f64, grid_ms: f64) -> bool {
    matches!((a.first(), a.get(1)), (Some(Some(b)), Some(Some(g))) if (b - bpm).abs() < 1e-3 && (g - grid_ms).abs() < 1e-3)
}

/// web.dj_meta(): the DJ app's browser fields per path ({} and a log line where they can't be read).
fn dj_meta() -> Result<HashMap<String, Json>, Error> {
    let r = (|| -> Result<Vec<(String, library::traktor::Meta)>, Error> {
        if tk::app()? == "rekordbox" {
            return Err(Error::Unsupported(String::new())); // its own reader below
        }
        library::traktor::track_meta(&tk::find_collection(None)?)
    })();
    let r = match r {
        Err(Error::Unsupported(m)) if m.is_empty() => match rb_meta() {
            Ok(v) => return Ok(v),
            Err(e) => Err(e),
        },
        Ok(v) => Ok(v.into_iter().map(|(p, m)| (p, Json::Object(m.into_iter().map(|(k, v)| (k.to_string(), tval_json(&v))).collect()))).collect()),
        Err(e) => Err(e),
    };
    match r {
        Ok(v) => Ok(v),
        Err(e) => match system_exit(&e) {
            Some(m) => {
                host::log(&format!("(the DJ app's track fields not read: {m})"));
                Ok(HashMap::new())
            }
            None => match e {
                Error::Io(io) => {
                    host::log(&format!("(the DJ app's track fields not read: {})", crate::web::py_os_error(&io)));
                    Ok(HashMap::new())
                }
                e => Err(e),
            },
        },
    }
}

/// rekordbox.track_meta(): {file path: Rekordbox's browser fields} with library.META_FIELDS' names, empty ones left out.
fn rb_meta() -> Result<HashMap<String, Json>, Error> {
    let path = rbsync::find(None)?;
    let rows = library::rekordbox::meta_rows(&path).map_err(|m| Error::Py(format!("ValueError: {m}")))?;
    rb_meta_of(&rows)
}

/// rb_meta's fields from master.db's rows.
fn rb_meta_of(rows: &[library::rekordbox::Row]) -> Result<HashMap<String, Json>, Error> {
    use library::rekordbox::Val;
    let pyval = |v: &Val| -> Result<Json, Error> {
        Ok(match v {
            Val::Null => Json::Null,
            Val::Int(i) => Json::Int(*i),
            Val::Real(f) => Json::Float(*f),
            Val::Text(t) => Json::Str(t.clone()),
            Val::Blob(_) => return bad_value(),
        })
    };
    // num(v): float(v) when str(v or "") without one "." is all digits, else None
    let num = |v: &Val| -> Result<Option<f64>, Error> {
        let t = match v {
            v if !v.truthy() => return Ok(None),
            Val::Int(i) => i.to_string(),
            Val::Real(f) => pyjson::float_repr(*f),
            Val::Text(t) => t.clone(),
            Val::Null | Val::Blob(_) => return bad_value(),
        };
        let d = t.replacen('.', "", 1);
        if d.is_empty() || !d.chars().all(|c| c.is_numeric()) {
            return Ok(None);
        }
        if !d.chars().all(|c| c.is_ascii_digit()) {
            return bad_value(); // str.isdigit() says yes, float() says no
        }
        Ok(Some(t.parse::<f64>().map_err(|_| Error::Unsupported("a number".into()))?))
    };
    let or_none = |x: Option<f64>| x.filter(|v| *v != 0.0);
    let mut out: HashMap<String, Json> = HashMap::new();
    for r in rows {
        let get = |k: &str| r.iter().find(|x| x.0 == k).map(|x| &x.1).unwrap_or(&Val::Null);
        let p = match get("path") { Val::Text(p) => p.clone(), v if !v.truthy() => continue, _ => return bad_value() };
        if p.is_empty() {
            continue;
        }
        let mut m: Vec<(String, Json)> = vec![];
        for (k, v) in r {
            let j = match *k {
                "plays" => num(v)?.map_or(Json::Null, Json::Float),
                "track_no" | "bitrate" | "sample_rate" | "rating" => or_none(num(v)?).map_or(Json::Null, Json::Float),
                "released" => match v {
                    v if !v.truthy() => Json::Null,
                    Val::Int(i) => s(i.to_string()),
                    Val::Real(f) => s(pyjson::float_repr(*f)),
                    Val::Text(t) => s(t.clone()),
                    _ => return bad_value(),
                },
                "added" => match v {
                    v if !v.truthy() => Json::Null,
                    Val::Text(t) => s(t.chars().take(10).collect::<String>()),
                    _ => return bad_value(), // a slice of a number: Python's TypeError
                },
                "path" | "size" => continue,
                _ => pyval(v)?,
            };
            m.push((k.to_string(), j));
        }
        m.push(("size_mb".into(), num(get("size"))?.filter(|x| *x != 0.0).map_or(Json::Null, |x| Json::Float(x / 1048576.0))));
        m.retain(|(_, v)| !matches!(v, Json::Null) && *v != s(""));
        out.insert(rbsync::norm(&p), Json::Object(m));
    }
    Ok(out)
}

/// A Traktor attribute value as track_meta's dict holds it.
fn tval_json(v: &library::traktor::Val) -> Json {
    use library::traktor::Val;
    match v {
        Val::Int(i) => Json::Int(*i),
        Val::Float(f) => Json::Float(*f),
        Val::Str(t) => Json::Str(t.clone()),
    }
}

/// A cue as cues.grids writes it: {ms, type, bars, hotcue, name}.
fn cue_dict(c: &rbsync::TkCue) -> Json {
    obj(vec![("ms", Json::Float(c.0)), ("type", s(if c.1 { "loop" } else { "cue" })),
             ("bars", c.4.map_or(Json::Null, Json::Float)), ("hotcue", Json::Int(c.2)), ("name", opt_s(c.3.clone()))])
}

// ---- correction_counts: proposed corrections of your cues, counted in the background ----------------------------

pub(super) struct Fixes {
    key: Option<String>,
    key0: Option<Json>,
    counts: Option<Vec<(String, i64)>>,
    sigs: HashMap<String, String>,
    busy: bool,
}

static FIXES: std::sync::LazyLock<Mutex<Fixes>> =
    std::sync::LazyLock::new(|| Mutex::new(Fixes { key: None, key0: None, counts: None, sigs: HashMap::new(), busy: false }));
const FIXES_SYNC: usize = 30;

pub(super) fn fixes() -> std::sync::MutexGuard<'static, Fixes> {
    FIXES.lock().unwrap_or_else(|e| e.into_inner())
}

/// web._fix_sig(d): sha1 of json.dumps([bpm, grid_ms, cues], sort_keys=True, default=str).
fn fix_sig(bpm: f64, grid_ms: f64, cues: &[rbsync::TkCue]) -> String {
    let sorted = |c: &rbsync::TkCue| {
        let Json::Object(mut o) = cue_dict(c) else { unreachable!() };
        o.sort_by(|a, b| a.0.cmp(&b.0));
        Json::Object(o)
    };
    let v = Json::List(vec![Json::Float(bpm), Json::Float(grid_ms), Json::List(cues.iter().map(sorted).collect())]);
    let mut h = sha1_smol::Sha1::new();
    h.update(pyjson::dumps(&v).as_bytes());
    h.digest().to_string()
}

/// (st_mtime_ns, st_size) as the saved key's first part.
fn stamp(p: &Path) -> std::io::Result<Json> {
    let m = std::fs::metadata(p)?;
    Ok(Json::List(vec![Json::Int(library::pathpy::st_mtime_ns(&m)?), Json::Int(m.len() as i64)]))
}

fn fixes_file() -> PathBuf {
    host::home().join("cue-corrections.json")
}

/// cues.pending_corrections(path, fixes): neither ignored nor settled by an approved move or removal.
fn pending(path: &str, fixes: &[Json], plans: &HashMap<String, (Json, Json, Json)>) -> Result<usize, Error> {
    let mut con = db()?;
    cue_tables(&mut con)?;
    let ign = con.query("SELECT hotcue, from_ms, to_ms FROM cue_ignore WHERE path=?", &[Value::Text(path.into())]).map_err(sql)?;
    con.commit().map_err(sql)?;
    let ign: Vec<(Value, Option<f64>, Option<f64>)> = ign.into_iter().map(|r| (r[0].clone(), vnum(&r[1]).ok().flatten(), vnum(&r[2]).ok().flatten())).collect();
    let pl = plans.get(path).map(|x| &x.1);
    let list = |k: &str| -> Vec<Json> { match pl.and_then(|p| jkey(p, k)) { Some(Json::List(l)) => l.clone(), _ => vec![] } };
    let (moves, gone) = (list("move"), list("remove"));
    let n = |j: &Json, k: &str| jkey(j, k).and_then(jnum);
    let hot = |j: &Json| jkey(j, "hotcue").cloned();
    Ok(fixes.iter().filter(|f| {
        let ignored = ign.iter().any(|(h, a, b)| Some(colledit::to_json(h).unwrap_or(Json::Null)) == hot(f)
            && a.zip(n(f, "from_ms")).is_some_and(|(a, x)| (x - a).abs() < 1.0) && b.zip(n(f, "to_ms")).is_some_and(|(b, x)| (x - b).abs() < 1.0));
        let moved = moves.iter().any(|m| hot(f) == hot(m) && n(f, "from_ms").zip(n(m, "from_ms")).is_some_and(|(a, b)| (a - b).abs() < 1.0));
        let removed = gone.iter().any(|r| hot(f) == hot(r) && n(f, "from_ms").zip(n(r, "ms")).is_some_and(|(a, b)| (a - b).abs() < 1.0));
        !ignored && !moved && !removed
    }).count())
}

/// web._count_one(p, d).
pub(super) fn count_one(p: &str, d: &rbsync::TkTrack) -> Result<i64, Error> {
    if d.cues.is_empty() {
        return Ok(0);
    }
    let _l = lib_lock();
    let Some(a) = cues::active()? else { return Ok(0) };
    let out = match cues::suggest(&a, p, d.bpm, d.grid_ms, false, &d.cues) {
        Ok(o) => o,
        Err(e) if system_exit(&e).is_some() => return Ok(0),
        Err(e) => return Err(e),
    };
    let fixes = match jkey(&out, "corrections") { Some(Json::List(l)) => l.clone(), _ => vec![] };
    Ok(pending(p, &fixes, &cue_plans()?)? as i64)
}

pub(super) fn save_fixes(f: &Fixes, key_list: &Json) {
    let counts = Json::Object(f.counts.clone().unwrap_or_default().into_iter().map(|(p, n)| (p, Json::Int(n))).collect());
    let mut sigs: Vec<(String, Json)> = f.sigs.iter().map(|(p, x)| (p.clone(), s(x.clone()))).collect();
    sigs.sort_by(|a, b| a.0.cmp(&b.0));
    let v = obj(vec![("key", key_list.clone()), ("counts", counts), ("sigs", Json::Object(sigs))]);
    let _ = std::fs::write(fixes_file(), pyjson::dumps(&v));
}

/// The counting key: (cue model stamp, mode, starter stamp, app, library file, its change time).
fn fixes_key() -> Result<(String, Json, Json), Error> {
    let f = tk::find_collection(None)?;
    let model = bundle::saved(&host::home().join("my_cues.joblib"))?.unwrap_or_else(|| host::home().join("my_cues.joblib"));
    let k0 = stamp(&model)?;
    let (mode, starter) = cues::mode_and_starter()?;
    let st = match &starter { Some(p) => stamp(p)?, None => Json::Null };
    let ch = stamp(&f)?;
    let app = tk::app()?;
    let list = Json::List(vec![k0.clone(), s(mode), st, s(app), s(f.display().to_string()), ch]);
    Ok((pyjson::dumps(&list), k0, list))
}

/// web.correction_counts(): {path: proposed corrections}, None while a thread counts them.
fn correction_counts() -> Result<Option<HashMap<String, i64>>, Error> {
    let got = (|| -> Result<_, Error> {
        let k = fixes_key()?;
        let g = cues::cue_grids(None)?;
        Ok((k, g))
    })();
    let ((key, k0, key_list), g) = match got {
        Ok(x) => x,
        Err(Error::Io(_)) => return Ok(Some(HashMap::new())),
        Err(e) if system_exit(&e).is_some() => return Ok(Some(HashMap::new())),
        Err(e) => return Err(e),
    };
    {
        let mut f = fixes();
        if f.key.as_deref() == Some(&key) {
            return Ok(f.counts.as_ref().map(|c| c.iter().cloned().collect()));
        }
        if f.busy {
            return Ok(None);
        }
        f.busy = true;
        if f.counts.is_none() {  // counted before, by an earlier run of the server
            if let Ok(t) = std::fs::read_to_string(fixes_file())
                && let Ok(saved) = pyjson::loads(&t)
                && let Some(Json::List(sk)) = jkey(&saved, "key")
                && sk.first() == Some(&k0)
                && let Some(Json::Object(c)) = jkey(&saved, "counts")
            {
                f.counts = Some(c.iter().filter_map(|(p, n)| match n { Json::Int(n) => Some((p.clone(), *n)), _ => None }).collect());
                f.sigs = match jkey(&saved, "sigs") {
                    Some(Json::Object(o)) => o.iter().filter_map(|(p, x)| match x { Json::Str(x) => Some((p.clone(), x.clone())), _ => None }).collect(),
                    _ => HashMap::new(),
                };
            }
        } else if f.key0.as_ref().is_some_and(|x| *x != k0) {  // a new cue model: every count again
            f.counts = None;
            f.sigs.clear();
        }
    }
    let each: Vec<(String, std::rc::Rc<rbsync::TkTrack>)> = cues::one_path_each(&g);
    let sigs: HashMap<String, String> = each.iter().map(|(p, d)| (p.clone(), fix_sig(d.bpm, d.grid_ms, &d.cues))).collect();
    let (old_counts, old_sigs) = {
        let f = fixes();
        let oc: HashMap<String, i64> = f.counts.clone().unwrap_or_default().into_iter().collect();
        let os = if f.counts.is_some() { f.sigs.clone() } else { HashMap::new() };
        (oc, os)
    };
    let todo: Vec<String> = each.iter().map(|x| x.0.clone()).filter(|p| old_sigs.get(p) != sigs.get(p) || !old_counts.contains_key(p)).collect();
    let order: Vec<String> = each.iter().map(|x| x.0.clone()).collect();
    let finish = move |fresh: Vec<(String, i64)>| {
        let mut f = fixes();
        let fresh_map: HashMap<String, i64> = fresh.iter().cloned().collect();
        let mut counts: Vec<(String, i64)> = order.iter().filter(|p| !fresh_map.contains_key(*p))
            .filter_map(|p| old_counts.get(p).map(|n| (p.clone(), *n))).collect();
        counts.extend(fresh);
        f.sigs = counts.iter().filter_map(|(p, _)| sigs.get(p).map(|x| (p.clone(), x.clone()))).collect();
        f.counts = Some(counts);
        f.key = Some(key.clone());
        f.key0 = Some(k0.clone());
        save_fixes(&f, &key_list);
        f.busy = false;
    };
    let tracks: HashMap<String, (f64, f64, Vec<rbsync::TkCue>)> = each.iter().filter(|(p, _)| todo.contains(p))
        .map(|(p, d)| (p.clone(), (d.bpm, d.grid_ms, d.cues.clone()))).collect();
    let n = tracks.len();
    let work = move |say: &dyn Fn(usize)| {
        let mut fresh = vec![];
        for (i, p) in todo.iter().enumerate() {
            say(i);
            let (bpm, grid_ms, cues) = &tracks[p];
            let d = rbsync::TkTrack { bpm: *bpm, grid_ms: *grid_ms, cues: cues.clone(), held: vec![], every: vec![], marks: vec![] };
            match count_one(p, &d) {
                Ok(n) => fresh.push((p.clone(), n)),
                Err(e) => host::log(&format!("Counting cue corrections skipped {}: {}", path_name(p), err_text(&e))),
            }
        }
        fresh
    };
    if n <= FIXES_SYNC {
        let d = Doing::new("Counting proposed corrections of your cues");
        let fresh = work(&|_| {});
        drop(d);
        finish(fresh);
        return Ok(fixes().counts.as_ref().map(|c| c.iter().cloned().collect()));
    }
    std::thread::spawn(move || {
        let d = Doing::new("Counting proposed corrections of your cues");
        let fresh = work(&|i| d.say(&format!("Counting proposed corrections of your cues: {i} of {n} tracks")));
        drop(d);
        finish(fresh);
    });
    Ok(None)
}

/// web.recount(path): one track's pending corrections again (after approving, ignoring or a rescan), kept in the saved
/// counts (saved only while a counting key is known, as Python's list(None) skips the write).
pub(super) fn recount(path: &str) -> Result<i64, Error> {
    let g = cues::cue_grids(None)?;
    let d = g.iter().find(|(p, _)| p == path).map(|x| x.1.clone());
    let n = match &d { Some(d) => count_one(path, d)?, None => 0 };
    let mut f = fixes();
    if let Some(c) = f.counts.as_mut() {
        match c.iter_mut().find(|x| x.0 == path) {
            Some(x) => x.1 = n,
            None => c.push((path.to_string(), n)),
        }
        if let Some(d) = &d {
            f.sigs.insert(path.to_string(), fix_sig(d.bpm, d.grid_ms, &d.cues));
        }
        if let Some(k) = f.key.as_deref().and_then(|k| pyjson::loads(k).ok()) {
            save_fixes(&f, &k);
        }
    }
    Ok(n)
}

/// Forget the counting key (web.py's `_fixes["key"] = None` when another collection or app is chosen).
pub(super) fn forget_fixes_key() {
    fixes().key = None;
}

/// "Type: message" of an error, as the log lines print an exception.
fn err_text(e: &Error) -> String {
    match e {
        Error::Py(m) => m.strip_prefix("SystemExit: ").map(|x| format!("SystemExit: {x}")).unwrap_or_else(|| m.clone()),
        Error::Io(io) => crate::web::py_os_error(io),
        other => format!("{other:?}"),
    }
}

/// serve()'s correction_counts() at start.
pub fn correction_counts_start() {
    let _ = correction_counts();
}

/// web.tracks(lib).
pub fn tracks(_: &Ctx, q: &Query) -> J {
    let lib = q_lib(q);
    colour_sync()?;
    let mut view_missing = 0i64;
    let mut rows: Vec<Row> = {
        let _l = lib_lock();
        let mut con = lib_con(&lib)?;
        let have: Vec<String> = con.query("PRAGMA table_info(tracks)", &[]).map_err(sql)?.into_iter()
            .filter_map(|r| if let Value::Text(n) = &r[1] { Some(n.clone()) } else { None }).collect();
        let cols: Vec<&str> = TRACK_COLS.iter().copied().chain(["native_color_position"]).filter(|c| have.iter().any(|h| h == c)).collect();
        let raw = con.query(&format!("SELECT {} FROM tracks ORDER BY artist, title", cols.join(", ")), &[]).map_err(sql)?;
        let mut rows: Vec<Row> = raw.iter().map(|r| cols.iter().zip(r).filter(|(_, v)| **v != Value::Null)
            .map(|(c, v)| (c.to_string(), value_json(v))).collect()).collect();
        if is_view(&lib) {
            let vc = view_colours(&mut con)?;
            let mut yours: HashMap<String, String> = HashMap::new();
            for r in db()?.query("SELECT path, traktor_color FROM tracks WHERE traktor_color IS NOT NULL", &[]).map_err(sql)? {
                if let (Value::Text(p), Value::Text(c)) = (&r[0], &r[1]) {
                    yours.insert(p.clone(), c.clone());
                }
            }
            let in_view: std::collections::HashSet<String> = rows.iter().filter_map(|r| rtext(r, "path")).collect();
            for r in rows.iter_mut() {
                r.retain(|(k, _)| k != "traktor_color");
                let p = rtext(r, "path").unwrap_or_default();
                if let Some(c) = vc.get(&p) {
                    r.push(("traktor_color".into(), s(c.clone())));
                    r.push(("your_colour".into(), s(yours[&p].clone())));
                }
            }
            // _view_missing: tracks of the normal scan the view has no row for, with a BPM and the file there
            for r in db()?.query("SELECT path, traktor_bpm, bpm FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%')", &[]).map_err(sql)? {
                let Value::Text(p) = &r[0] else { continue };
                let bpm_ok = vnum(&r[1])?.is_some_and(|x| x != 0.0) || vnum(&r[2])?.is_some_and(|x| x != 0.0);
                if !in_view.contains(p) && bpm_ok && Path::new(p).exists() {
                    view_missing += 1;
                }
            }
        }
        rows
    };
    unbiased_colours(&mut rows)?;
    let mut con = db()?;
    let set = |v: Vec<Value>| -> std::collections::HashSet<String> { v.into_iter().filter_map(|x| if let Value::Text(p) = x { Some(p) } else { None }).collect() };
    // collection.held(): the normal library's tables (also while a tempo view is in use), made if not there yet; a
    // library scanned by the binary had none, and the Tracks tab failed (docs/notes/bugs.md)
    let mut hc = hold_db()?;
    let genre_held = set(colledit::held(&mut hc, "genre")?);
    let colour_held = set(colledit::held(&mut hc, "colour")?);
    hc.commit().map_err(sql)?;
    colledit::manual_table(&mut con)?;
    let by_hand: HashMap<String, Json> = edit_manual(&mut con)?.into_iter().map(|(p, f)| (p, Json::Object(f))).collect();
    drop(con);
    let guessed = colour_guesses()?;
    let review = if is_view(&lib) { HashMap::new() } else {
        let now: HashMap<String, Option<String>> = rows.iter().filter_map(|r| rtext(r, "path").map(|p| (p, rtext(r, "traktor_color")))).collect();
        review_marks(&now)?
    };
    let approved = cue_plans()?;
    let fixes = correction_counts()?;
    let g: HashMap<String, std::rc::Rc<rbsync::TkTrack>> = match cues::cue_grids(None) {
        Ok(g) => g.into_iter().collect(),
        Err(e) if system_exit(&e).is_some() => HashMap::new(),
        Err(e) => return Err(e),
    };
    let grid_res: HashMap<String, Json> = if g.is_empty() { HashMap::new() } else { grids::results(None)?.into_iter().collect() };
    let (grid_plans, grid_ign) = (grid_rows("grid_plan")?, grid_rows("grid_ignore")?);
    let meta = dj_meta()?;
    for r in rows.iter_mut() {
        let p = rtext(r, "path").unwrap_or_default();
        if let Some(dj) = meta.get(&p) {
            r.push(("dj".into(), dj.clone()));
            if !(rget(r, "artist").is_some_and(|v| v.truthy()) && rget(r, "title").is_some_and(|v| v.truthy())) {
                let field = |k: &str| match jkey(dj, k) { Some(Json::Str(x)) => Some(x.as_str()), _ => None };
                let pairs = [("artist", field("artist")), ("title", field("title"))];
                let fill: Vec<(&str, String)> = library::names::usable(&p, &pairs)?.into_iter()
                    .filter(|(k, _)| !rget(r, k).is_some_and(|v| v.truthy())).collect();
                if !fill.is_empty() {
                    let names: Vec<Json> = fill.iter().map(|(k, _)| s(*k)).collect();
                    for (k, v) in fill {
                        tk::put(r, k, s(v));
                    }
                    r.push(("names_from_dj".into(), Json::List(names)));
                }
            }
        }
        if let (Some(gr), Some(d)) = (grid_res.get(&p), g.get(&p)) {
            let state = jkey(gr, "state").cloned();
            if let Some(pl) = grid_plans.get(&p).filter(|pl| grid_same(pl, d.bpm, d.grid_ms)) {
                r.push(("grid_approved".into(), pl.get(2).copied().flatten().map_or(Json::Null, Json::Float)));
            } else if state == Some(s("off")) && !grid_ign.get(&p).is_some_and(|i| grid_same(i, d.bpm, d.grid_ms)) {
                r.push(("grid_off".into(), jkey(gr, "offset_ms").cloned().unwrap_or(Json::Null)));
            } else if state == Some(s("drift")) {
                r.push(("grid_drift".into(), Json::Bool(true)));
            }
        }
        if let Some((_, pl, _)) = approved.get(&p) {
            let len = |k: &str| Json::Int(match jkey(pl, k) { Some(Json::List(l)) => l.len() as i64, _ => 0 });
            let mut o = vec![("add".to_string(), len("add")), ("move".into(), len("move")), ("remove".into(), len("remove"))];
            if jkey(pl, "renumber").is_some_and(|v| v.truthy()) {
                o.push(("renumber".into(), Json::Int(1)));
            }
            r.push(("cues_approved".into(), Json::Object(o)));
        }
        if let Some(n) = fixes.as_ref().and_then(|f| f.get(&p)).filter(|n| **n != 0) {
            r.push(("corrections".into(), Json::Int(*n)));
        }
        if let Some(d) = g.get(&p) {
            r.push(("own_cues".into(), Json::Int(d.cues.len() as i64)));
        }
        let mb = or_json(rget(r, "traktor_bpm"), rget(r, "bpm"));
        let mb = match mb { Json::Float(f) => Some(f), Json::Int(i) => Some(i as f64), _ => None };
        tk::put(r, "mix_bpm", analysis::round_bpm(mb).map_or(Json::Null, Json::Int));
        let key = or_json(rget(r, "cnn_key"), rget(r, "key"));
        let cam = or_json(rget(r, "cnn_camelot"), rget(r, "camelot"));
        tk::put(r, "key", key);
        tk::put(r, "camelot", cam);
        let mc = or_json(rget(r, "traktor_camelot"), rget(r, "camelot"));
        tk::put(r, "mix_camelot", mc);
        if genre_held.contains(&p) {
            r.push(("held_genre".into(), Json::Bool(true)));
        }
        if colour_held.contains(&p) {
            r.push(("held_colour".into(), Json::Bool(true)));
        }
        if let Some(h) = by_hand.get(&p) {
            r.push(("by_hand".into(), h.clone()));
        }
        if guessed.contains(&p) {
            r.push(("colour_guess".into(), Json::Bool(true)));
        }
        if let Some(m) = review.get(&p) {
            r.push(("colour_review".into(), m.clone()));
        }
    }
    let mut out = vec![("tracks".to_string(), Json::List(rows.into_iter().map(Json::Object).collect()))];
    if fixes.is_none() {
        out.push(("corrections_pending".into(), Json::Bool(true)));
    }
    if is_view(&lib) && view_missing > 0 {
        out.push(("view_missing".into(), Json::Int(view_missing)));
    }
    Ok(Json::Object(out))
}

/// web.track_cues(path): your cues in the DJ app, the approval and how it'll look, saved samples, the suggestions.
pub fn track_cues(_: &Ctx, q: &Query) -> J {
    let path = q.need("path")?.to_string();
    track_cues_of(&path)
}

fn track_cues_of(path: &str) -> J {
    let g = cues::cue_grids(None)?;
    let Some(d) = g.iter().find(|(p, _)| p == path).map(|x| x.1.clone()) else {
        let n = dj_name()?;
        return tk::exit(format!("{n} has no beat grid for this track: load it in {n} once so it gets analysed."));
    };
    let all: Vec<Json> = d.every.iter().map(every_dict).collect();
    let mut held: Vec<i64> = d.every.iter().map(|c| c.2).filter(|h| *h != -1).collect();
    held.sort_unstable();
    held.dedup();
    let mut free = 8 - held.len() as i64;
    let mut out: Row = vec![("path".into(), s(path)), ("yours".into(), Json::List(d.cues.iter().map(cue_dict).collect())),
                            ("marks".into(), Json::List(d.marks.iter().map(mark_dict).collect())),
                            ("grid_ms".into(), Json::Float(d.grid_ms)), ("bpm".into(), Json::Float(d.bpm))];
    let plans = cue_plans()?;
    let pl = plans.get(path);
    if let Some((_, plan, _)) = pl {
        let mut gone: Vec<f64> = vec![];
        for r in plist(plan, "remove") {
            let h = jkey(&r, "hotcue").and_then(jnum).ok_or(Error::Unsupported("a removal's slot".into()))?;
            if h >= 0.0 && all.iter().any(|c| same_cue(c, &r)) && !gone.contains(&h) {
                gone.push(h);
            }
        }
        free += gone.len() as i64;
    }
    out.push(("free_slots".into(), Json::Int(free)));
    out.push(("file_manager".into(), s(file_manager())));
    if let Some((grid, plan, at)) = pl {
        let Json::Str(key) = grid else { return bad_value() };
        let changed = !cues_same_grid(key, d.bpm, d.grid_ms);
        let Json::Object(mut a) = plan.clone() else { return bad_value() };
        tk::put(&mut a, "at", at.clone());
        tk::put(&mut a, "grid_changed", Json::Bool(changed));
        out.push(("approved".into(), Json::Object(a)));
        if !changed {
            out.push(("approved_view".into(), cue_preview(&d, plan)?));
        }
    }
    let _l = lib_lock();
    let saved = match saved_samples(path) {
        Ok(v) => v,
        Err(Error::Io(_)) => vec![],
        Err(e) => return Err(e),
    };
    out.push(("saved_samples".into(), Json::List(saved)));
    let sug = match cues::active()? {
        None => tk::exit("No cue model yet. Run: uv run dj-track-analyzer cues train"),
        Some(a) => cues::suggest(&a, path, d.bpm, d.grid_ms, false, &d.cues),
    };
    match sug {
        Ok(Json::Object(o)) => {
            for (k, v) in o {
                tk::put(&mut out, &k, v);
            }
        }
        Ok(_) => return bad_value(),
        Err(e) => match system_exit(&e) {
            Some(m) => tk::put(&mut out, "note", s(m)),
            None => return Err(e),
        },
    }
    Ok(Json::Object(out))
}

/// cues.same_grid(key, bpm, grid_ms): the stored grid key (any BARS_VERSION) is the grid as it is now.
fn cues_same_grid(key: &str, bpm: f64, grid_ms: f64) -> bool {
    let k = key.split_once('|').map_or(key, |(_, r)| r);
    let now = cues::grid_key(bpm, grid_ms);
    k == now.split_once('|').map_or(now.as_str(), |(_, r)| r)
}

/// An all_cues entry: {ms, type, hotcue}.
fn every_dict(c: &(f64, Option<String>, i64)) -> Json {
    obj(vec![("ms", Json::Float(c.0)), ("type", opt_s(c.1.clone())), ("hotcue", Json::Int(c.2))])
}

/// A marker as cues.grids lists it: {ms, type, bars: None, hotcue, name}.
fn mark_dict(m: &(f64, String, i64, Option<String>)) -> Json {
    obj(vec![("ms", Json::Float(m.0)), ("type", s(m.1.clone())), ("bars", Json::Null), ("hotcue", Json::Int(m.2)),
             ("name", opt_s(m.3.clone()))])
}

/// plan.get(k, []) as a list.
fn plist(plan: &Json, k: &str) -> Vec<Json> {
    match jkey(plan, k) {
        Some(Json::List(l)) => l.clone(),
        _ => vec![],
    }
}

/// Python's == of two JSON values (1 == 1.0).
fn py_eq(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Int(_) | Json::Float(_) | Json::Bool(_), Json::Int(_) | Json::Float(_) | Json::Bool(_)) => num_of(a) == num_of(b),
        (Json::List(x), Json::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| py_eq(a, b)),
        (Json::Object(x), Json::Object(y)) => x.len() == y.len()
            && x.iter().all(|(k, v)| y.iter().any(|(k2, v2)| k == k2 && py_eq(v, v2))),
        _ => a == b,
    }
}

fn num_of(v: &Json) -> Option<f64> {
    match v {
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        v => jnum(v),
    }
}

/// cues.same_cue(a, b): the same slot, kind and place (to the millisecond).
fn same_cue(a: &Json, b: &Json) -> bool {
    let n = |j: &Json, k: &str| jkey(j, k).and_then(num_of);
    let (ha, hb) = (jkey(a, "hotcue"), jkey(b, "hotcue"));
    ha.zip(hb).is_some_and(|(x, y)| py_eq(x, y))
        && jkey(a, "type").unwrap_or(&Json::Null) == jkey(b, "type").unwrap_or(&Json::Null)
        && n(a, "ms").zip(n(b, "ms")).is_some_and(|(x, y)| (x - y).abs() < 1.0)
}

/// cues.preview(d, plan): your cues and markers as they'll be once the approval is written.
fn cue_preview(d: &rbsync::TkTrack, plan: &Json) -> J {
    let Some(pp) = plain_plan(plan) else { return shape() }; // a plan of another shape: Python's resolve
    let every: Vec<library::cues::Cue> = d.every.iter().map(|c| library::cues::Cue { ms: c.0, kind: c.1.clone(), hotcue: c.2 }).collect();
    let r = library::cues::resolve(&every, &pp, d.bpm)?;
    let (adds_p, moves_p, removes_p) = (plist(plan, "add"), plist(plan, "move"), plist(plan, "remove"));
    let moves: Vec<Json> = r.moves.iter().map(|&i| moves_p[i].clone()).collect();
    let removes: Vec<Json> = r.removes.iter().map(|&i| removes_p[i].clone()).collect();
    let adds: Vec<(Json, i64)> = r.adds.iter().map(|&(i, slot)| (adds_p[i].clone(), slot)).collect();
    let n = |j: &Json, k: &str| jkey(j, k).and_then(num_of);
    let mut out: Vec<Json> = vec![];
    let mine: Vec<Json> = d.cues.iter().map(cue_dict).chain(d.marks.iter().map(mark_dict)).collect();
    for c in &mine {
        let Json::Object(co) = c else { unreachable!() };
        let mut co = co.clone();
        if removes.iter().any(|r| same_cue(c, r)) {
            co.push(("status".into(), s("deleted")));
            out.push(Json::Object(co));
            continue;
        }
        let (ch, cms) = (n(c, "hotcue"), n(c, "ms"));
        let mv = moves.iter().find(|m| n(m, "hotcue") == ch && n(m, "from_ms").zip(cms).is_some_and(|(a, b)| (a - b).abs() < 1.0));
        let mut y = co.clone();
        match mv {
            Some(m) => {
                tk::put(&mut y, "ms", jkey(m, "to_ms").cloned().unwrap_or(Json::Null));
                y.push(("status".into(), s("moved")));
                y.push(("from_ms".into(), jkey(c, "ms").cloned().unwrap_or(Json::Null)));
            }
            None => y.push(("status".into(), s("yours"))),
        }
        let yms = n(&Json::Object(y.clone()), "ms");
        let rn = r.renum.iter().find(|x| Some(x.0 as f64) == ch && yms.is_some_and(|m| (x.1 - m).abs() < 1.0));
        if let Some(x) = rn {
            tk::put(&mut y, "hotcue", Json::Int(x.2));
            tk::put(&mut y, "was_hotcue", jkey(c, "hotcue").cloned().unwrap_or(Json::Null));
        }
        out.push(Json::Object(y));
    }
    let beat_ms = 60000.0 / d.bpm;
    for (a, slot) in &adds {
        let lp = jkey(a, "type") == Some(&s("loop"));
        let bars = if lp { Json::Float(analysis::np::py_round(n(a, "len_ms").unwrap_or(0.0) / beat_ms / 4.0, 2)) } else { Json::Null };
        out.push(obj(vec![("ms", jkey(a, "ms").cloned().unwrap_or(Json::Null)), ("type", jkey(a, "type").cloned().unwrap_or(Json::Null)),
                          ("bars", bars), ("hotcue", Json::Int(*slot)), ("name", jkey(a, "name").cloned().unwrap_or(Json::Null)),
                          ("status", s("new"))]));
    }
    let placed: Vec<f64> = adds.iter().filter_map(|(a, _)| n(a, "ms")).collect();
    let mut left: Vec<Json> = vec![];
    for a in &adds_p {
        let m = n(a, "ms").unwrap_or(f64::NAN);
        if !placed.iter().any(|p| (m - p).abs() < 1.0) {
            left.push(jkey(a, "ms").cloned().unwrap_or(Json::Null));
        }
    }
    left.extend(moves_p.iter().filter(|m| !moves.iter().any(|x| py_eq(x, m))).map(|m| jkey(m, "from_ms").cloned().unwrap_or(Json::Null)));
    left.extend(removes_p.iter().filter(|r| !removes.iter().any(|x| py_eq(x, r))).map(|r| jkey(r, "ms").cloned().unwrap_or(Json::Null)));
    out.sort_by(|a, b| n(a, "ms").partial_cmp(&n(b, "ms")).unwrap_or(std::cmp::Ordering::Equal));
    Ok(obj(vec![("cues", Json::List(out)), ("skipped", Json::List(r.skipped.into_iter().map(s).collect())),
                ("skipped_ms", Json::List(left))]))
}

// ---- saved samples: web._saved_db and saved_samples ---------------------------------------------------------------

pub(super) const SAMPLE_FORMAT: i64 = 3;
/// web._roots_walked, web._samples_read: sample folders searched and files whose comment was read this run
static ROOTS_WALKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static SAMPLES_READ: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// web._saved_db(): saved_sample with its columns, samples saved before it existed found by their comment.
pub(super) fn saved_db() -> Result<Con, Error> {
    let mut con = db()?;
    con.execute("CREATE TABLE IF NOT EXISTS saved_sample (file TEXT PRIMARY KEY, src_name TEXT, start REAL, len REAL)", &[]).map_err(sql)?;
    let cols: Vec<String> = con.query("PRAGMA table_info(saved_sample)", &[]).map_err(sql)?.into_iter()
        .filter_map(|r| if let Value::Text(t) = &r[1] { Some(t.clone()) } else { None }).collect();
    if !cols.iter().any(|c| c == "smooth") {
        con.execute("ALTER TABLE saved_sample ADD COLUMN smooth INTEGER DEFAULT 0", &[]).map_err(sql)?;
    }
    if !cols.iter().any(|c| c == "format") {
        con.execute("ALTER TABLE saved_sample ADD COLUMN format INTEGER DEFAULT 1", &[]).map_err(sql)?;
    }
    let root = sample_root()?;
    let known: Vec<String> = con.query("SELECT file FROM saved_sample", &[]).map_err(sql)?.into_iter()
        .filter_map(|r| if let Value::Text(t) = &r[0] { Some(t.clone()) } else { None }).collect();
    let mut found = vec![];
    {
        let mut walked = ROOTS_WALKED.lock().unwrap_or_else(|e| e.into_inner());
        if !walked.contains(&root) && root.is_dir() {
            saved_sample_files(&root, &mut found);
        }
        if !walked.contains(&root) {
            walked.push(root.clone());
        }
    }
    for f in found {
        let fp = PathBuf::from(&f);
        {
            let mut read = SAMPLES_READ.lock().unwrap_or_else(|e| e.into_inner());
            if known.contains(&f) || read.contains(&fp) {
                continue;
            }
            read.push(fp);
        }
        let probe = library::clipcore::find_tool("ffprobe", &library::clipcore::tool_dirs(&host::home())).unwrap_or("ffprobe".into());
        let o = std::process::Command::new(probe)
            .args(["-v", "error", "-show_entries", "format_tags=comment", "-of", "default=nw=1:nk=1", &f]).output()?;
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        if let Some(m) = sample_note(text.trim_matches(|c: char| c.is_whitespace())) {
            let fl = |x: &str| library::py::float(x).ok_or_else(|| Error::Py(format!("ValueError: could not convert string to float: {}", py_repr(x))));
            con.execute("INSERT OR REPLACE INTO saved_sample VALUES (?,?,?,?,?,?)", &[Value::Text(f.clone()), Value::Text(m.0),
                Value::Real(fl(&m.1)?), Value::Real(fl(&m.2)?), Value::Int(m.3 as i64),
                Value::Int(if m.5 { 3 } else if m.4 { 2 } else { 1 })]).map_err(sql)?;
        }
    }
    con.commit().map_err(sql)?;
    Ok(con)
}

/// web._SAMPLE_NOTE.match(text): "Loop from (.+) at ([\d.]+) s, ([\d.]+) s(?:, (\d+) ms crossfade)?(, edge fades)?(, Traktor
/// time)?" as (source name, start, length, crossfade, edge fades, Traktor time).
fn sample_note(text: &str) -> Option<(String, String, String, bool, bool, bool)> {
    let line = text.split('\n').next().unwrap_or(""); // `.` stops at a newline
    let rest = line.strip_prefix("Loop from ")?;
    let num = |t: &str| -> usize { t.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count() };
    // (.+) is greedy: the last " at " after which the rest matches
    let mut i = rest.len();
    while let Some(k) = rest[..i].rfind(" at ") {
        i = k;
        if k == 0 {
            break;
        }
        let t = &rest[k + 4..];
        let a = num(t);
        if a == 0 || !t[a..].starts_with(" s, ") {
            continue;
        }
        let u = &t[a + 4..];
        let b = num(u);
        if b == 0 || !u[b..].starts_with(" s") {
            continue;
        }
        let mut tail = &u[b + 2..];
        let mut cross = false;
        if let Some(x) = tail.strip_prefix(", ") {
            let d = x.bytes().take_while(|c| c.is_ascii_digit()).count();
            if d > 0 && x[d..].starts_with(" ms crossfade") {
                cross = true;
                tail = &x[d + 13..];
            }
        }
        let edge = tail.starts_with(", edge fades");
        if edge {
            tail = &tail[12..];
        }
        let tk = tail.starts_with(", Traktor time");
        return Some((rest[..k].to_string(), t[..a].to_string(), u[..b].to_string(), cross, edge, tk));
    }
    None
}

/// web.saved_samples(path): this track's loops already saved as samples (files that still exist).
pub(super) fn saved_samples(path: &str) -> Result<Vec<Json>, Error> {
    let mut con = saved_db()?;
    let rows = con.query("SELECT file, start, len, smooth FROM saved_sample WHERE src_name=? AND format=?",
                         &[Value::Text(path_name(path).to_string()), Value::Int(SAMPLE_FORMAT)]).map_err(sql)?;
    let mut out = vec![];
    for r in rows {
        let Value::Text(f) = &r[0] else { return bad_value() };
        if !Path::new(f).is_file() {
            continue;
        }
        let folder = Path::new(f).parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let smooth = match &r[3] { Value::Null => false, Value::Int(i) => *i != 0, Value::Real(x) => *x != 0.0, _ => return bad_value() };
        out.push(obj(vec![("file", s(f.clone())), ("folder", s(folder)), ("start", value_json(&r[1])), ("len", value_json(&r[2])),
                          ("smooth", Json::Bool(smooth))]));
    }
    Ok(out)
}

/// jobs.app_label(action, label): a job's name with the chosen DJ app in it ("Hype into Rekordbox's Comment").
pub(super) fn action_label(action: &str, label: &str) -> Result<String, Error> {
    label_with(action, label, dj_name()?, &|| read_state(&host::home().join(tk::TEMPO_STATE)))
}

/// [`action_label`] with the chosen app's name and `view` reading the tempo view's state (asked for tempo_native
/// only), which tests give their own as Python's monkeypatched library.app.
fn label_with(action: &str, label: &str, app_name: &'static str, view: &dyn Fn() -> Result<Option<Json>, Error>)
              -> Result<String, Error> {
    Ok(match action {
        "tempo_native" => {  // the app holding the view, which may not be the one chosen now
            let st = view()?;
            label.replace("Traktor", if truthy_opt(&st) { app_label(jfield(&st, "app")) } else { app_name })
        }
        // the chosen app first: the other's name may be "Traktor" too (sync.other_name)
        "copy" | "copy_undo" => label.replace("into Traktor", &format!("into {app_name}"))
            .replace("the other DJ app", if app_name == "Rekordbox" { "Traktor" } else { "Rekordbox" }),
        _ => label.replace("Traktor", app_name).replace("Smartlists", "smart playlists"),
    })
}

/// The DJ app's name, as library.app_name().
pub(super) fn dj_name() -> Result<&'static str, Error> {
    Ok(if tk::app()? == "rekordbox" { "Rekordbox" } else { "Traktor" })
}

const LEAD_IN_MS: f64 = 2257.0 / 44.1;

/// (path, stem file, its mtime) → stem_check's answer.
type StemChecks = HashMap<(String, String, i64), Json>;
static STEMS: Mutex<Option<StemChecks>> = Mutex::new(None);

/// web.grid_info(path).
pub fn grid_info(_: &Ctx, q: &Query) -> J {
    grid_info_of(q.need("path")?)
}

pub(super) fn grid_info_of(path: &str) -> J {
    let path = path.to_string();
    let g = cues::cue_grids(None)?;
    let Some(d) = g.iter().find(|(p, _)| *p == path).map(|x| x.1.clone()) else {
        return Err(Error::Py(format!("ValueError: {} has no beat grid for this track", dj_name()?)));
    };
    let r = grids::check_one(&path, d.bpm, d.grid_ms, false).map_err(Error::Py)?;
    let (plans, ign) = (grid_rows("grid_plan")?, grid_rows("grid_ignore")?);
    let Json::Object(mut out) = r else { return bad_value() };
    out.push(("bpm".into(), Json::Float(d.bpm)));
    out.push(("grid_ms".into(), Json::Float(d.grid_ms)));
    out.push(("propose_ms".into(), Json::Float(grids::PROPOSE_MS)));
    let pl = plans.get(&path).filter(|v| grid_same(v, d.bpm, d.grid_ms));
    out.push(("approved".into(), pl.and_then(|v| v.get(2).copied().flatten()).map_or(Json::Null, Json::Float)));
    out.push(("ignored".into(), Json::Bool(ign.get(&path).is_some_and(|v| grid_same(v, d.bpm, d.grid_ms)))));
    let off = out.iter().any(|(k, v)| k == "state" && *v == s("off"));
    if off {
        let offset = out.iter().find(|(k, _)| k == "offset_ms").map(|x| x.1.clone()).unwrap_or(Json::Null);
        tk::put(&mut out, "suggested_ms", offset.clone());
        let o = jnum(&offset).unwrap_or(f64::NAN);
        if grids::audio_offset(&crate::py_path(&path)).map_err(Error::Py)? == 2257 && (o - LEAD_IN_MS).abs() <= 5.0 {
            tk::put(&mut out, "suggested_ms", Json::Float(analysis::np::py_round(LEAD_IN_MS, 1)));
            out.push(("lead_in".into(), Json::Bool(true)));
        }
        if let Some(stem) = grids::find_stem(&crate::py_path(&path))? {
            let m = std::fs::metadata(&stem)?;
            let k = (path.clone(), stem.display().to_string(), library::pathpy::st_mtime_ns(&m)?);
            let hit = STEMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&k).cloned();
            let v = match hit {
                Some(v) => v,
                None => {
                    let v = grids::stem_check(&crate::py_path(&path))?;
                    STEMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(k, v.clone());
                    v
                }
            };
            out.push(("stem".into(), v));
        }
    }
    Ok(Json::Object(out))
}

/// colors.new_labels(colours) / cues.new_labels(grids): {added, changed, removed, trained_at}, None with the starter.
fn new_labels(b: Option<&Json>, now: &[(String, Json)]) -> Json {
    let Some(b) = b.filter(|b| !jkey(b, "starter").is_some_and(|v| v.truthy())) else { return Json::Null };
    let Some(Json::Object(then)) = jkey(b, "labels") else { return Json::Null };
    let tget = |p: &str| then.iter().find(|(k, _)| k == p).map(|x| &x.1);
    let added = now.iter().filter(|(p, _)| tget(p).is_none()).count();
    let changed = now.iter().filter(|(p, k)| tget(p).is_some_and(|t| t != k)).count();
    let removed = then.iter().filter(|(p, _)| !now.iter().any(|(n, _)| n == p)).count();
    obj(vec![("added", Json::Int(added as i64)), ("changed", Json::Int(changed as i64)), ("removed", Json::Int(removed as i64)),
             ("trained_at", jkey(b, "trained_at").cloned().unwrap_or(Json::Null))])
}

/// web.to_learn(): jobs.to_learn().
pub fn to_learn(_: &Ctx, _: &Query) -> J {
    let r = (|| -> Result<(Json, Json), Error> {
        // library.find_collection(None): the chosen DJ app's library
        let lib = if tk::app()? == "rekordbox" { super::rbsync::find(None)? } else { tk::find_collection(None)? };
        new_labels_pair(&lib)
    })();
    match r {
        Ok((a, b)) => Ok(obj(vec![("colours", a), ("cues", b)])),
        Err(e) => {
            let m = match &e {
                Error::Io(io) => Some(crate::web::py_os_error(io)),
                Error::Py(m) if m.starts_with("ValueError") => Some(m.clone()),
                e => system_exit(e),
            };
            let Some(m) = m else { return Err(e) };
            if !m.contains("BPM view is loaded") {
                host::log(&format!("New-labels count skipped: {m}"));
            }
            Ok(obj(vec![("colours", Json::Null), ("cues", Json::Null)]))
        }
    }
}

/// (colours, cues): jobs._new_labels(nml), what retraining your own models would learn (to_learn's two answers).
/// With Rekordbox chosen `nml` is its master.db: the colours and cues are read from the chosen app.
fn new_labels_pair(nml: &Path) -> Result<(Json, Json), Error> {
    let rb = tk::app()? == "rekordbox";
    let (_f, tk_colours, _n) = colors::read_traktor_colors(Some(&nml.display().to_string()))?;
    // colors.usable_labels: scanned tracks, unchecked guesses left out
    let mut con = db()?;
    let ok: std::collections::HashSet<String> = con.query("SELECT path FROM tracks WHERE (error IS NULL OR error LIKE 'tags:%') AND type='track'", &[])
        .map_err(sql)?.into_iter().filter_map(|r| if let Value::Text(p) = &r[0] { Some(p.clone()) } else { None }).collect();
    drop(con);
    let guesses: std::collections::HashSet<String> = colors::unchecked_guesses(&tk_colours)?.into_iter().map(|x| x.0).collect();
    let now: Vec<(String, Json)> = tk_colours.iter().filter(|(p, _)| ok.contains(p) && !guesses.contains(p)).map(|(p, c)| (p.clone(), Json::Int(*c))).collect();
    let bs = colors::Bundles::read()?;
    let cb = bs.model().map(|b| b.b.clone());
    let colours = new_labels(cb.as_ref(), &now);
    // a path given is always Traktor's; None = the chosen app's
    let g = cues::cue_grids(if rb { None } else { Some(nml.display().to_string()) }.as_deref())?;
    let each = cues::one_path_each(&g);
    let now: Vec<(String, Json)> = each.iter().filter(|(_, d)| d.cues.iter().filter(|c| !c.1).count() >= 3)
        .map(|(p, d)| (p.clone(), cues::cuetrain::label_key(d))).collect();
    let cm = cues::model_json()?;
    Ok((colours, new_labels(cm.as_ref(), &now)))
}

/// jobs.dj_app_status()'s Rekordbox part: (its row: chosen, database, tracks, missing, coloured, cued; or why not),
/// and the database found.
fn rb_status() -> Result<(Row, Option<String>), Error> {
    let chosen = library::find::chosen_database(&tk::settings())?;
    let mut rb: Row = vec![("chosen".into(), opt_s(chosen))];
    let path = match rbsync::find(None) {
        Ok(p) => p,
        Err(e) => {
            let why = match system_exit(&e) {
                Some(m) => m,
                None => format!("Couldn't read Rekordbox's database: {}", str_of(&e)),
            };
            rb.push(("database".into(), Json::Null));
            rb.push(("why".into(), s(why)));
            return Ok((rb, None));
        }
    };
    let counted = (|| -> Result<(usize, i64), Error> {
        let rows = rb_rows(&path)?;
        let live = rb_live(&rows);
        let files: std::collections::HashSet<String> = live.values().filter(|p| !rbsync::in_sampler(p, &rbsync::sampler().unwrap_or_default())).cloned().collect();
        let missing = rows.tracks.iter().filter(|t| {
            let id = rb_text(t, "id");
            !live.contains_key(&id) && !rb_text(t, "path").is_empty()
        }).count() as i64;
        Ok((files.len(), missing))
    })();
    let (n, missing) = match counted {
        Ok(x) => x,
        Err(e) => {
            rb.push(("database".into(), Json::Null));
            rb.push(("why".into(), s(format!("Couldn't read Rekordbox's database: {}", str_of(&e)))));
            return Ok((rb, None));
        }
    };
    let db = path.display().to_string();
    rb.push(("database".into(), s(&db)));
    rb.push(("tracks".into(), Json::Int(n as i64)));
    rb.push(("missing".into(), Json::Int(missing)));
    // counted as the Traktor side counts them; a failed count only hides the colour/cue steps' numbers
    let more = (|| -> Result<(i64, i64), Error> {
        let each = cues::one_path_each(&cues::cue_grids(None)?);
        let coloured = colors::rb_colours()?.2;
        let cued = each.iter().filter(|(_, d)| d.cues.iter().filter(|c| !c.1).count() >= 3).count() as i64;
        Ok((coloured, cued))
    })();
    match more {
        Ok((c, q)) => {
            rb.push(("coloured".into(), Json::Int(c)));
            rb.push(("cued".into(), Json::Int(q)));
        }
        Err(e) => host::log(&format!("Rekordbox colour/cue counts skipped: {}", err_text(&e))),
    }
    Ok((rb, Some(db)))
}

/// rekordbox.read(db): master.db's rows (its errors as the ValueErrors crates/py turned them into until 15-9).
fn rb_rows(p: &Path) -> Result<library::rekordbox::Rows, Error> {
    library::rekordbox::load(p).map_err(|m| Error::Py(format!("ValueError: {m}")))
}

/// str(e): an exception's message without its type.
fn str_of(e: &Error) -> String {
    match e {
        Error::Io(io) => os_error_str(io),
        Error::Py(m) => m.split_once(": ").map_or(m.clone(), |x| x.1.to_string()),
        other => format!("{other:?}"),
    }
}

fn rb_text(t: &library::rekordbox::Row, k: &str) -> String {
    match t.iter().find(|x| x.0 == k).map(|x| &x.1) {
        Some(library::rekordbox::Val::Text(v)) => v.clone(),
        _ => String::new(),
    }
}

/// rekordbox._live(rows): {track ID: audio file on disk} (normalised paths of files that are there).
fn rb_live(rows: &library::rekordbox::Rows) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for t in &rows.tracks {
        let p = rbsync::norm(&rb_text(t, "path"));
        let ext = library::py::splitext_ext(&p).to_lowercase();
        if !p.is_empty() && Path::new(&p).is_file() && crate::media::AUDIO_EXTS.contains(&ext.as_str()) {
            out.insert(rb_text(t, "id"), p);
        }
    }
    out
}

/// jobs._rekordbox_files(db): Rekordbox's tracks on disk, Syncthing's conflict copies left out.
fn rb_files(db: &str) -> Result<std::collections::HashSet<String>, Error> {
    let rows = rb_rows(Path::new(db))?;
    let sampler = rbsync::sampler()?;
    let mut out = std::collections::HashSet::new();
    for p in rb_live(&rows).into_values() {
        if !rbsync::in_sampler(&p, &sampler) && !library::collection::sync_conflict(&p, cfg!(windows))? {
            out.insert(p);
        }
    }
    Ok(out)
}

/// jobs._installer(tool): the Setup tab's install button for a missing tool, None where the page shows the command.
fn installer(t: &str, brew: bool, winget: bool) -> Json {
    if brew {
        s("Install with Homebrew")
    } else if cfg!(windows) && t == "rubberband" {
        s("Install")
    } else if cfg!(windows) && winget {
        s("Install with winget")
    } else {
        Json::Null
    }
}

/// web.setup_status(): jobs.setup_status with the page's Browse… check.
pub fn setup(_: &Ctx, _: &Query) -> J {
    let _l = lib_lock();
    let d = Doing::new("Getting the Setup checks");
    let steps = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let say = |part: &str| {
        steps.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        d.say(&format!("Setup checks: {part}"));
    };
    let home = host::home();
    let mut st: Row = vec![];
    st.push(("home".into(), s(home.display().to_string())));
    st.push(("busy".into(), Json::Bool(super::webjobs::busy())));
    let dirs = library::clipcore::tool_dirs(&home);
    let tool = |n: &str| library::clipcore::find_tool(n, &dirs);
    let brew = tool("brew");
    st.push(("brew".into(), Json::Bool(brew.is_some())));
    st.push(("traktor_running".into(), Json::Bool(tk::running_state() == Some(true))));
    let tempo_st = read_state(&home.join(tk::TEMPO_STATE))?;
    let app_name = dj_name()?;
    let actions: Row = library::jobs::ACTIONS.iter().map(|(k, label, _)| Ok((k.to_string(), s(action_label(k, label)?))))
        .collect::<Result<_, Error>>()?;
    st.push(("actions".into(), Json::Object(actions)));
    st.push(("undo".into(), Json::Object(UNDO.iter().map(|(a, b)| (a.to_string(), s(*b))).collect())));
    let app = tk::app()?;
    st.push(("sync_undo".into(), Json::Bool(library::jobs::sync_undoable(&home.join("sync-last.json").display().to_string(), &app)?)));
    st.push(("copy_undo".into(), Json::Bool(library::jobs::sync_undoable(&home.join("copy-last.json").display().to_string(), &app)?)));
    st.push(("models".into(), obj(vec![("ready", Json::Bool(models_present() && super::tflib::found())), ("maest", Json::Bool(maest_present())),
                                       ("folder", s(models_dir().display().to_string()))])));
    let tools = ["ffmpeg", "rubberband"];
    st.push(("tools".into(), obj(tools.iter().map(|t| (*t, Json::Bool(tool(t).is_some()))).collect())));
    st.push(("mac".into(), Json::Bool(cfg!(target_os = "macos"))));
    let container = std::env::var("TRACK_ANALYZER_CONTAINER").as_deref() == Ok("1");
    st.push(("install_hint".into(), obj(tools.iter().map(|t| (*t, s(library::clipcore::install_hint(t)))).collect())));
    let winget = if cfg!(windows) { tool("winget") } else { None };
    let installer = |t: &str| installer(t, brew.is_some(), winget.is_some());
    st.push(("install".into(), obj(tools.iter().map(|t| (*t, installer(t))).collect())));

    say("reading Traktor's collection");
    let settings = tk::settings();
    let chosen = library::find::chosen_collection(&settings)?;
    let (mut tk_row, tk_files): (Row, Vec<String>) = match (|| -> Result<(Row, Vec<String>), Error> {
        let nml = tk::find_collection(None)?;
        let side = traktor_side(&nml)?;
        let mut r: Row = vec![("collection".into(), s(nml.display().to_string()))];
        r.extend(side.1);
        r.push(("newer".into(), opt_s(library::find::newer_collection(&settings)?)));
        let v = library::traktor::collection_version(&nml);
        let tested = library::traktor::TESTED_TRAKTOR.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(".");
        r.push(("version".into(), obj(vec![("traktor", opt_s(v.traktor)), ("format", opt_s(v.format)),
            ("untested", opt_s(v.untested.map(String::from))), ("tested_traktor", s(tested)),
            ("tested_formats", Json::List(library::traktor::TESTED_FORMATS.iter().map(|f| s(*f)).collect()))])));
        Ok((r, side.0))
    })() {
        Ok(x) => x,
        Err(e) => {
            let why = match (&e, system_exit(&e)) {
                (_, Some(m)) => {
                    if chosen.is_none() && !cfg!(target_os = "linux") {
                        let looked: Vec<String> = library::find::documents_dirs()?.iter().map(|d| crate::sub_path(d, "Native Instruments")).collect();
                        format!("Couldn't find it automatically (looked in {}). Choose it with Browse…, or paste its path.", looked.join(", "))
                    } else {
                        m
                    }
                }
                (Error::Io(io), _) => format!("Couldn't read Traktor's collection: {}", os_error_str(io)),
                (Error::Py(m), _) if m.starts_with("ValueError: ") || m.starts_with("UnicodeDecodeError: ") =>
                    format!("Couldn't read Traktor's collection: {}", m.split_once(": ").map_or("", |x| x.1)),
                _ => return Err(e),
            };
            (vec![("collection".into(), Json::Null), ("why".into(), s(why))], vec![])
        }
    };
    tk_row.push(("chosen".into(), opt_s(chosen)));

    say("looking for your DJ apps");
    // the other DJ app's library, for the sync's "from the other app" steps
    let other = if app == "rekordbox" { tk::find_collection(None) } else { rbsync::find(None) };
    let other_found = match other {
        Ok(_) => true,
        Err(e) if system_exit(&e).is_some() || matches!(e, Error::Io(_)) => false,
        Err(Error::Py(m)) if m.starts_with("ValueError") => false,
        Err(e) => return Err(e),
    };
    st.push(("traktor".into(), Json::Null)); // its place in the dict; filled in below
    st.push(("dj_app".into(), obj(vec![("app", s(app.clone())), ("name", s(app_name)),
        ("apps", obj(vec![("traktor", s("Traktor")), ("rekordbox", s("Rekordbox"))])), ("other_found", Json::Bool(other_found))])));
    let rb_db = if app == "rekordbox" {
        let (row, db) = rb_status()?;
        if let Some((_, Json::Object(o))) = st.iter_mut().find(|x| x.0 == "dj_app") {
            o.push(("rekordbox".into(), Json::Object(row)));
        }
        db
    } else {
        None
    };
    let native = home.join("collection.db");
    let mut counts = library::jobs::ScanCounts::default();
    if native.exists() {
        say("checking which tracks changed since their scan");
        let mut con = Con::open(&native).map_err(sql)?;
        counts = library::jobs::scan_counts(&mut con)?;
    }
    let scanned: std::collections::HashSet<&String> = counts.scanned.iter().collect();
    let tk_set: std::collections::HashSet<&String> = tk_files.iter().collect();
    let mut app_set: std::collections::HashSet<String> = tk_set.iter().map(|f| f.to_string()).collect();
    if let Some(db) = &rb_db {
        say("counting Rekordbox's tracks");
        app_set = match rb_files(db) {
            Ok(f) => f,
            Err(e) => {
                // e.g. master.db locked by a write: skip this poll's count
                host::log(&format!("Rekordbox track count skipped: {}", err_text(&e)));
                Default::default()
            }
        };
    }
    let not_scanned = tk_set.iter().filter(|f| !scanned.contains(*f)).count() as i64;
    let app_not = app_set.iter().filter(|f| !scanned.contains(f)).count() as i64;
    st.push(("scan".into(), obj(vec![("tracks", Json::Int(scanned.len() as i64)), ("errors", Json::Int(counts.errors)),
        ("hype", Json::Int(counts.hyped)), ("traktor_not_scanned", Json::Int(not_scanned)), ("app_not_scanned", Json::Int(app_not)),
        ("app_tracks", Json::Int(app_set.len() as i64)), ("changed_since_scan", Json::Int(counts.changed)),
        ("traktor_tracks", Json::Int(tk_set.len() as i64))])));
    let stamp = |p: &Path| -> Json {
        std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(Json::Null, |d| s(crate::web::local_stamp(d.as_secs() as i64)))
    };
    // the model's file stamped before mode_status loads it (a 1.x .joblib then gets its .json)
    let own_c = bundle::saved(&colors::own_base())?.unwrap_or_else(colors::own_base);
    let (model_stamp, starter) = (stamp(&own_c), bundle::saved(&host::resources().join("starter/colors.joblib"))?.is_some());
    let cbs = colors::Bundles::read()?;
    let mut colours = vec![("model".to_string(), model_stamp), ("starter".into(), Json::Bool(starter)),
                           ("predicted".into(), Json::Int(counts.predicted)), ("switch".into(), colors::mode_status(&cbs)?)];
    let own_q = bundle::saved(&home.join("my_cues.json"))?.unwrap_or_else(|| home.join("my_cues.json"));
    let approved = if native.exists() { cue_plans()?.len() as i64 } else { 0 };
    let mut cues_st = vec![("model".to_string(), stamp(&own_q)),
                           ("starter".into(), Json::Bool(bundle::saved(&host::resources().join("starter/cues.joblib"))?.is_some())),
                           ("approved".into(), Json::Int(approved)), ("switch".into(), cues::switch(None)?)];

    say("your genre model");
    let genres = genre_status(&native)?;
    let mut grids_st = obj(vec![("checked", Json::Int(0)), ("off", Json::Int(0)), ("drift", Json::Int(0)), ("approved", Json::Int(0))]);
    // the chosen DJ app's library (cues.grids and the label counts read that one)
    let lib = if app == "rekordbox" { opt_s(rb_db.clone()) } else { jkey(&Json::Object(tk_row.clone()), "collection").cloned().unwrap_or(Json::Null) };
    if let Json::Str(lib) = &lib {
        say("counting your new colours and cues");
        match new_labels_pair(Path::new(lib)) {
            Ok((a, b)) => {
                colours.push(("new".into(), a));
                cues_st.push(("new".into(), b));
            }
            Err(e) => {
                let m = match &e {
                    Error::Io(io) => os_error_str(io),
                    other => match system_exit(other) { Some(m) => m, None => return Err(e) },
                };
                if !m.contains("BPM view is loaded") {
                    host::log(&format!("New-labels count skipped: {m}"));
                }
            }
        }
        say("reticulating splines"); // a joke over the slowest real step: its true label takes over after 1.5 s
        let joke = steps.load(std::sync::atomic::Ordering::SeqCst);
        let (st2, id) = (steps.clone(), d.id());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            if st2.load(std::sync::atomic::Ordering::SeqCst) == joke {
                crate::web::say_id(id, "checking the beat grids");
            }
        });
        let r = (|| -> Result<Json, Error> {
            let g = cues::cue_grids(None)?;
            let res = grids::results(None)?;
            let state = |w: &str| res.iter().filter(|(_, r)| jkey(r, "state") == Some(&s(w))).count() as i64;
            let approved = if native.exists() { grid_rows("grid_plan")?.len() as i64 } else { 0 };
            Ok(obj(vec![("tracks", Json::Int(cues::one_path_each(&g).len() as i64)), ("checked", Json::Int(res.len() as i64)),
                        ("off", Json::Int(state("off"))), ("drift", Json::Int(state("drift"))), ("approved", Json::Int(approved))]))
        })();
        match r {
            Ok(v) => grids_st = v,
            Err(e @ Error::Unsupported(_)) => return Err(e),
            Err(e) => host::log(&format!("Beat grid check status skipped: {}", err_text(&e))),
        }
    }
    say("finishing up");
    tk_row.push(("can_browse".into(), Json::Bool(can_browse(container))));
    let tk_coll = jkey(&Json::Object(tk_row.clone()), "collection").cloned().unwrap_or(Json::Null);
    let backup = match &tk_coll {
        _ if app == "rekordbox" => opt_s(rbsync::latest_backup()?),
        Json::Str(c) => {
            let folder = Path::new(c).parent().map(|p| p.display().to_string()).unwrap_or_default();
            opt_s(library::jobs::latest_backup(&folder, tk::BACKUP_PREFIX, &[".restored", library::write::WRITTEN_SUFFIX])?)
        }
        _ => Json::Null,
    };
    tk::put(&mut st, "traktor", Json::Object(tk_row));
    st.push(("colours".into(), Json::Object(colours)));
    st.push(("cues".into(), Json::Object(cues_st)));
    st.push(("genres".into(), genres));
    st.push(("grids".into(), grids_st));
    st.push(("tags".into(), obj(vec![("tagged_files", Json::Int(counts.tagged))])));
    st.push(("traktor_backup".into(), backup));
    let views = library::jobs::tempo_views(&home.display().to_string())?;
    let lx = read_state(&home.join(LEXICON_STATE))?;
    st.push(("tempo".into(), obj(vec![("views", Json::List(views.into_iter().map(Json::Float).collect())),
        ("loaded", if truthy_opt(&tempo_st) { jfield(&tempo_st, "bpm").cloned().unwrap_or(Json::Null) } else { Json::Null }),
        ("loaded_app", if truthy_opt(&tempo_st) { s(app_label(jfield(&tempo_st, "app"))) } else { Json::Null }),
        ("lexicon_loaded", Json::Bool(truthy_opt(&lx)))])));
    Ok(Json::Object(st))
}

/// jobs.UNDO.
pub(super) const UNDO: [(&str, &str); 11] = [("update", "update_undo"), ("tag", "untag"), ("traktor", "traktor_undo"), ("hype_traktor", "traktor_undo"),
    ("colors_apply", "traktor_undo"), ("colors_recolour", "traktor_undo"), ("colors_write_marked", "traktor_undo"),
    ("tempo_load", "tempo_native"), ("sync", "sync_undo"), ("copy", "copy_undo"), ("names", "names_undo")];

/// str(OSError): "[Errno 2] No such file or directory: '…'" as Rust words it (the message without the type).
fn os_error_str(e: &std::io::Error) -> String {
    let t = crate::web::py_os_error(e);
    t.split_once(": ").map_or(t.clone(), |x| x.1.to_string())
}

/// web.can_browse(): the system has an open-file dialog (not in a container; Linux needs zenity or kdialog).
fn can_browse(container: bool) -> bool {
    if container {
        return false;
    }
    if cfg!(target_os = "macos") || cfg!(windows) {
        return true;
    }
    let path = std::env::var("PATH").unwrap_or_default();
    ["zenity", "kdialog"].iter().any(|t| library::clipcore::which_in(t, &path).is_some())
}

/// jobs._traktor_side(nml): (the collection's files on disk, {missing, coloured, with_grid, cued}).
fn traktor_side(nml: &Path) -> Result<(Vec<String>, Row), Error> {
    let mut exts: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
    exts.sort();
    let (files, missing) = library::traktor::collection_tracks(nml, &exts)?;
    let n = nml.display().to_string();
    let skip = library::find::recording_dirs(&tk::settings(), Some(&n), &["Browser.Dir.Recordings".into(), "Browser.Dir.Loops".into()])?;
    let mut out = vec![];
    for f in files {
        let f = library::pathpy::path_str(&f, WIN)?;
        if !library::collection::sync_conflict(&f, WIN)? && !skip.iter().any(|d| library::collection::under(&f, d, WIN)) {
            out.push(f);
        }
    }
    let coloured = library::jobs::coloured_file(&n)?;
    let g = cues::cue_grids(Some(&n))?;
    let each = cues::one_path_each(&g);
    let cued = each.iter().filter(|(_, d)| d.cues.iter().filter(|c| !c.1).count() >= 3).count();
    Ok((out, vec![("missing".into(), Json::Int(missing as i64)), ("coloured".into(), Json::Int(coloured as i64)),
                  ("with_grid".into(), Json::Int(each.len() as i64)), ("cued".into(), Json::Int(cued as i64))]))
}

/// mygenres.status(): what was learned, how well, whether it can be used and whether it is.
fn genre_status(native: &Path) -> J {
    let b = bundle::load(&host::home().join("my_genres.json"))?;
    let nr = genretrain::saved_not_ready()?;
    let mode = my_genres_mode(nr.is_none())?;
    let chosen = bundle::setting("my_genres_mode")?.filter(|v| v.truthy()).unwrap_or(s("starter"));
    let mut out: Row = vec![("trained".into(), Json::Bool(b.is_some())), ("mode".into(), s(mode.clone())), ("chosen".into(), chosen),
        ("in_use".into(), Json::Bool(mode != "starter")), ("not_ready".into(), opt_s(nr)),
        ("min_total".into(), Json::Int(MY_GENRES_MIN_TOTAL as i64)), ("min_each".into(), Json::Int(MY_GENRES_MIN_EACH as i64)),
        ("tracks_with_yours".into(), Json::Int(0))];
    let Some(b) = b else { return Ok(Json::Object(out)) };
    let get = |k: &str| -> Result<Json, Error> { jkey(&b, k).map(bundle::plain).transpose().map(|v| v.unwrap_or(Json::Null)) };
    let source = get("source")?;
    out.push(("trained_at".into(), get("trained_at")?));
    out.push(("source".into(), source.clone()));
    let counts = get("counts")?;
    out.push(("counts".into(), if counts.truthy() { counts } else { Json::Object(vec![]) }));
    let kind = get("source_kind")?;
    out.push(("source_kind".into(), if kind.truthy() { kind } else if source.truthy() {
        obj(vec![("kind", s("folder")), ("folder", source.clone())])
    } else { Json::Null }));
    let report = match get("report")? {
        Json::Object(o) => o.into_iter().filter(|(k, _)| k != "saved_to").collect(),
        Json::Null => vec![],
        r if !r.truthy() => vec![],
        _ => return bad_value(),
    };
    out.push(("report".into(), Json::Object(report)));
    if native.exists() {
        let mut con = Con::open(native).map_err(sql)?;
        let have: Vec<String> = con.query("PRAGMA table_info(tracks)", &[]).map_err(sql)?.into_iter()
            .filter_map(|r| if let Value::Text(t) = &r[1] { Some(t.clone()) } else { None }).collect();
        if have.iter().any(|c| c == "trained_genre") {
            let r = con.query("SELECT COUNT(*) FROM tracks WHERE trained_genre IS NOT NULL", &[]).map_err(sql)?;
            tk::put(&mut out, "tracks_with_yours", value_json(&r[0][0]));
        }
    }
    Ok(Json::Object(out))
}

/// web.genres_from_traktor(): mygenres.traktor_choices(): Traktor's playlists and Genre field with track counts.
pub fn genres_traktor(_: &Ctx, _: &Query) -> J {
    let app = tk::app()?;
    let built: std::collections::HashSet<String> = dj_rules()?.into_iter().map(|r| r.name.to_lowercase()).collect();
    let (field, lists) = if app == "rekordbox" {
        let rb = rb_source_or_exit()?;
        let f = rb_genre_field(&rb)?;
        (f, rb_playlists(&rb)?.into_iter().map(|p| (p.path, p.name, p.files)).collect::<Vec<_>>())
    } else {
        let mut exts: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect();
        exts.sort();
        let nml = tk::find_collection(None)?;
        let (g, m) = library::traktor::genre_field(&nml, &exts)?;
        let l = library::traktor::playlists(&nml, &exts)?.into_iter().map(|p| (p.path, p.name, p.files)).collect::<Vec<_>>();
        (( g.into_iter().collect::<Vec<_>>(), m as i64), l)
    };
    let state = host::home().join(tk::TEMPO_STATE);
    Ok(obj(vec![
        ("playlists", Json::List(lists.into_iter().map(|(path, name, files)| obj(vec![("path", s(path)), ("name", s(name)),
                                                                     ("tracks", Json::Int(files.len() as i64))])).collect())),
        ("genres", Json::List(field.0.into_iter().map(|(g, v)| {
            let b = built.contains(&g.to_lowercase());
            obj(vec![("genre", s(g)), ("tracks", Json::Int(v.len() as i64)), ("built_in", Json::Bool(b))])
        }).collect())),
        ("multi", Json::Int(field.1)),
        ("tempo_view_loaded", Json::Bool(library::mygenres::tempo_view_loaded(&state.to_string_lossy(), &app))),
        ("min_each", Json::Int(10)),
    ]))
}

/// web._try(fn): a tab's data, or the advice it would show ({error}) on SystemExit, ValueError, OSError or KeyError.
fn try_tab(r: J) -> J {
    match r {
        Ok(v) => Ok(v),
        Err(e) => {
            let m = match &e {
                Error::Io(io) => crate::web::py_os_error(io),
                Error::Decode(b, off) => crate::fail::decode_line(b, *off),
                Error::Py(m) => match m.strip_prefix("SystemExit: ") {
                    Some(x) => x.to_string(),
                    None => {
                        let ty = m.split(':').next().unwrap_or("");
                        if ty == "TypeError" || ty == "AttributeError" || !crate::web::caught_by_try(ty) {
                            return Err(e);
                        }
                        m.clone()
                    }
                },
                _ => return Err(e),
            };
            Ok(obj(vec![("error", s(m))]))
        }
    }
}

fn has_error(v: &Json) -> bool {
    jkey(v, "error").is_some()
}

fn q(v: &[(&str, &str)]) -> Query {
    Query(v.iter().map(|(k, x)| (k.to_string(), x.to_string())).collect())
}

/// web.snapshot(dirs, progress): the page with every tab's data inside, a self-contained read-only file.
pub fn snapshot(dirs: &[PathBuf], progress: &dyn Fn(&str)) -> Result<String, Error> {
    let ctx = Ctx { dirs: dirs.to_vec(), cancel: Default::default() };
    let libs = libraries(&ctx, &q(&[]))?;
    let ids: Vec<(String, Json)> = match jkey(&libs, "libraries") {
        Some(Json::List(l)) => l.iter().map(|x| (match jkey(x, "id") { Some(Json::Str(i)) => i.clone(), _ => String::new() },
                                                  jkey(x, "bpm").cloned().unwrap_or(Json::Null))).collect(),
        _ => vec![],
    };
    let (mut stats_d, mut tracks_d, mut hype_d, mut sugg_d) = (vec![], vec![], vec![], vec![]);
    for (lib, _) in &ids {
        progress(&format!("  snapshot: {lib}"));
        stats_d.push((lib.clone(), try_tab(stats(&ctx, &q(&[("lib", lib)])))?));
        let t = try_tab(tracks(&ctx, &q(&[("lib", lib)])))?;
        let mut h = vec![];
        for (k, kw) in [("most", None), ("least", Some("least")), ("gems", Some("gems"))] {
            let mut a = vec![("lib", lib.as_str()), ("limit", "100000")];
            if let Some(k) = kw {
                a.push((k, "1"));
            }
            h.push((k.to_string(), try_tab(hype(&ctx, &q(&a)))?));
        }
        hype_d.push((lib.clone(), Json::Object(h)));
        let mut sugg = vec![];
        {
            let _l = lib_lock();
            let mut con = lib_con(lib)?;
            for x in plist(&t, "tracks") {
                if jkey(&x, "type") != Some(&s("track")) {
                    continue;
                }
                let Some(Json::Str(p)) = jkey(&x, "path") else { continue };
                let r = try_tab(colledit::mix_suggestions(&mut con, p, 4.0, true, 30, &colors()))?;
                let v = if has_error(&r) { r } else {
                    let paths = plist(&r, "tracks").iter().map(|x| jkey(x, "path").cloned().unwrap_or(Json::Null)).collect();
                    obj(vec![("rule", jkey(&r, "rule").cloned().unwrap_or(Json::Null)), ("matches", jkey(&r, "matches").cloned().unwrap_or(Json::Null)),
                             ("paths", Json::List(paths))])
                };
                sugg.push((p.clone(), v));
            }
        }
        sugg_d.push((lib.clone(), Json::Object(sugg)));
        tracks_d.push((lib.clone(), t));
    }
    let mut tempo_d = vec![];
    for (_, bpm) in &ids {
        if let Some(b) = jnum(bpm).filter(|b| *b != 0.0) {
            let bs = format!("{b}");
            tempo_d.push((tt::fmt_g(b), try_tab(tempo_report(&ctx, &q(&[("bpm", &bs)])))?));
        }
    }
    let mut saved_d = vec![];
    let mut files_d = vec![];
    for f in saved_files(dirs)? {
        if jkey(&f, "kind") == Some(&s("mix")) {
            let id = match jkey(&f, "id") { Some(Json::Str(i)) => i.clone(), _ => return bad_value() };
            files_d.push((id.clone(), saved_file(&ctx, &q(&[("id", &id)]))?));
            saved_d.push(f);
        }
    }
    let review = try_tab(colour_review(&ctx, &q(&[])))?;
    let explain = try_tab(colour_explain(&ctx, &q(&[])))?;
    let kept = try_tab(colour_kept(&ctx, &q(&[])))?;
    let mut cues_d = vec![];
    if let Some((_, t)) = tracks_d.iter().find(|(l, _)| l == "native") {
        for x in plist(t, "tracks") {
            if jkey(&x, "type") != Some(&s("track")) {
                continue;
            }
            let Some(Json::Str(p)) = jkey(&x, "path") else { continue };
            let r = try_tab(track_cues_of(p))?;
            if !has_error(&r) {
                cues_d.push((p.clone(), r));
            }
        }
    }
    let report = try_tab(mixes_report(&ctx, &q(&[])))?;
    let data = obj(vec![("made", s(crate::web::local_now())), ("libraries", libs), ("stats", Json::Object(stats_d)),
        ("tracks", Json::Object(tracks_d)), ("hype", Json::Object(hype_d)), ("suggest", Json::Object(sugg_d)),
        ("tempo", Json::Object(tempo_d)), ("saved", Json::List(saved_d)), ("files", Json::Object(files_d)),
        ("review", review), ("explain", explain), ("kept", kept), ("cues", Json::Object(cues_d)), ("mixes_report", report)]);
    let blob = pyjson::dumps_web(&data).replace("</", "<\\/");
    let page = crate::web::page_html()?;
    let at = "<script>\n\"use strict\";";
    Ok(page.replacen(at, &format!("<script>window.SNAPSHOT = {blob};</script>\n{at}"), 1))
}


#[cfg(test)]
mod tests {
    use super::*;

    /// tests/test_paths.py's lexicon_missing (docs/RUST-tests.md, 15-7e2): the files Lexicon has, as our databases
    /// write paths, so a Traktor file Lexicon lists in its own form isn't "missing" (web.rs's /api/lexicon/missing).
    #[test]
    fn lexicon_missing_reads_lexicons_forms() {
        let d = std::env::temp_dir().join(format!("djta-lexicon-missing-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("main.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch("CREATE TABLE Track (location TEXT)").unwrap();
        // each in the form Lexicon really writes there
        let have = if cfg!(windows) { "C:/Users/me/Have.mp3" } else { "/Volumes/Macintosh HD/Users/me/Have.mp3" };
        c.execute("INSERT INTO Track VALUES (?)", [have]).unwrap();
        drop(c);
        let root = if cfg!(windows) { "C:\\Users\\me\\" } else { "/Users/me/" };
        let known = lexicon_known(&db).unwrap();
        let files = [format!("{root}Have.mp3"), format!("{root}Freestyler.m4a")];
        let miss: Vec<&String> = files.iter().filter(|f| !known.contains(&library::text::nfc(f))).collect();
        assert_eq!(miss, [&files[1]]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// test_jobs_rust.py's app_label and test_rekordbox_write.py's jobs_say_the_app: a job's name says the chosen
    /// app; Switch back names the app holding the view (none loaded: the chosen one).
    #[test]
    fn jobs_say_the_app() {
        let label = |a: &str| library::jobs::ACTIONS.iter().find(|x| x.0 == a).unwrap().1;
        let none = || Ok(None);
        let lab = |a: &str, app, view: &dyn Fn() -> Result<Option<Json>, Error>| label_with(a, label(a), app, view).unwrap();
        assert_eq!(lab("traktor", "Traktor", &none), "Genres, colours and smart playlists into Traktor"); // as Python
        assert_eq!(lab("traktor", "Rekordbox", &none), "Genres, colours and smart playlists into Rekordbox");
        assert_eq!(lab("hype_traktor", "Rekordbox", &none), "Hype into Rekordbox's Comment");
        assert_eq!(lab("tempo_native", "Rekordbox", &none), "Switch Rekordbox back to normal");
        let held = || Ok(Some(pyjson::loads(r#"{"app": "traktor", "collection": "/c.nml"}"#).unwrap()));
        assert_eq!(lab("tempo_native", "Rekordbox", &held), "Switch Traktor back to normal");
        assert_eq!(lab("copy", "Rekordbox", &none), "Copy Traktor into Rekordbox");
    }

    /// test_tools.py's install_buttons, the button half (the job's command: library/jobs.rs's install_jobs).
    #[test]
    fn install_buttons() {
        assert_eq!(installer("ffmpeg", true, false), s("Install with Homebrew"));
        let win = |x: &str| if cfg!(windows) { s(x) } else { Json::Null };
        assert_eq!(installer("ffmpeg", false, true), win("Install with winget"));
        assert_eq!(installer("rubberband", false, true), win("Install"));
        assert_eq!(installer("rubberband", false, false), win("Install"));
        assert_eq!(installer("ffmpeg", false, false), Json::Null); // the page shows the command instead
    }

    #[test]
    fn rekordbox_track_meta_rows() {
        // the optional columns' fields: numbers parsed, size in MB, date added cut to the day, empties dropped
        use library::rekordbox::Val;
        let t = |s: &str| Val::Text(s.into());
        let rows = vec![
            vec![("path", t("/m/a.mp3")), ("album", t("Alb")), ("genre", Val::Null), ("label", t("Lab")),
                 ("remixer", Val::Null), ("producer", Val::Null), ("org_artist", Val::Null), ("lyricist", Val::Null),
                 ("mix", t("")), ("comment", t("hi")), ("rating", Val::Int(4)), ("plays", t("12")),
                 ("added", t("2025-08-16 10:00:00")), ("released", Val::Int(2021)), ("track_no", Val::Int(3)),
                 ("bitrate", Val::Int(320)), ("sample_rate", Val::Int(44100)), ("size", Val::Int(2097152))],
            vec![("path", t("")), ("album", t("gone"))],
        ];
        let m = rb_meta_of(&rows).unwrap();
        let k = rbsync::norm("/m/a.mp3");
        assert_eq!(m.keys().collect::<Vec<_>>(), vec![&k]);
        let Json::Object(got) = &m[&k] else { panic!() };
        let mut got = got.clone();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        let f = Json::Float;
        let mut want = vec![("album", s("Alb")), ("label", s("Lab")), ("comment", s("hi")), ("rating", f(4.0)),
                            ("plays", f(12.0)), ("added", s("2025-08-16")), ("released", s("2021")), ("track_no", f(3.0)),
                            ("bitrate", f(320.0)), ("sample_rate", f(44100.0)), ("size_mb", f(2.0))]
            .into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Vec<_>>();
        want.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, want);
    }

    #[test]
    fn gmtime_stamps() {
        assert_eq!(gm_stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(gm_stamp(1764514800), "2025-11-30T15:00:00Z");
    }

    #[test]
    fn sample_notes() {
        let n = |t: &str| sample_note(t).map(|m| (m.0, m.1, m.2, m.3, m.4, m.5));
        assert_eq!(n("Loop from A at 1 s.mp3 at 12.5 s, 7.5 s, 20 ms crossfade, edge fades, Traktor time"),
                   Some(("A at 1 s.mp3".into(), "12.5".into(), "7.5".into(), true, true, true)));
        assert_eq!(n("Loop from B.mp3 at 1 s, 2 s, edge fades"), Some(("B.mp3".into(), "1".into(), "2".into(), false, true, false)));
        assert_eq!(n("Loop from C.mp3 at 1 s, 2 s, Traktor time"), Some(("C.mp3".into(), "1".into(), "2".into(), false, false, true)));
        assert_eq!(n("Loop from D.mp3 at 1 s, 2 sx"), Some(("D.mp3".into(), "1".into(), "2".into(), false, false, false)));
        assert_eq!(n("Loop from  at 1 s, 2 s"), None);
        assert_eq!(n("Loop from E.mp3 at x s, 2 s"), None);
        assert_eq!(n("Loop from F\n.mp3 at 1 s, 2 s"), None);
        assert_eq!(n("loop from G.mp3 at 1 s, 2 s"), None);
    }

    #[test]
    fn paths_in_path_order() {
        let mut v: Vec<String> = ["/a/b", "/a b/c", "/a/a", "/A/z"].map(String::from).to_vec();
        library::collection::sort_paths(&mut v, false).unwrap();
        assert_eq!(v, ["/A/z", "/a/a", "/a/b", "/a b/c"]);
    }

    #[test]
    fn path_parts() {
        assert_eq!(path_name("/a/b/c.wav"), "c.wav");
        assert_eq!(path_name("a/"), "a");
        assert_eq!(path_stem("Mix.1.wav"), "Mix.1");
        assert_eq!(path_stem(".hidden"), ".hidden");
        assert_eq!(path_suffix("x.WAV"), ".WAV");
    }
}
