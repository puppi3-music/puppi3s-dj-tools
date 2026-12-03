//! The commands the binary runs itself (docs/RUST.md stage 14-2), each as cli.main's branch does it. `run` returns
//! None to hand the command to the Python app instead: in every case it doesn't cover (a tempo view loaded, an old
//! file to migrate, a step a crate leaves to Python), and only before anything was written or printed.

use crate::host::{self, Con};
use crate::tk;
use crate::{get, text, truthy};
use crate::argparse::Namespace;
use library::colledit;
use library::pathpy::WIN;
use library::traktor::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use store::pyjson::{self, Json};
use store::{Sql, Value};

pub const COLOR_NAMES: [&str; 7] = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Magenta"];

/// The `Library:` note was printed: a hand-off after it tells Python not to say it again (DJTA_NOTE_SAID).
pub static NOTE_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn say_note(note: &dyn Fn()) {
    note()
}

/// What a command's run came to.
pub enum Done {
    /// Finished (the exit code).
    Code(ExitCode),
}

type R = Result<Done, Error>;

pub(crate) use crate::fail::{bad_value, gap, internal, nan, shape, Said};

fn sql(e: store::BoxError) -> Error {
    Error::Raised(e)
}

fn print_json(v: &Json) {
    println!("{}", pyjson::dumps_indent(v, false));
}

/// Runs `cmd` here, or None for the hand-off. `note`: the `Library:` line pick_library prints first (None for a
/// command without one).
pub fn run(cmd: &str, ns: &Namespace, note: Option<&str>) -> Option<ExitCode> {
    let say_note = || if let Some(n) = note {
        host::log(n);
        NOTE_SAID.store(true, std::sync::atomic::Ordering::Relaxed);
    };
    let r = match cmd {
        "styles" => styles(),
        "stats" => stats(&say_note),
        "export" => export(ns, &say_note),
        "hold" => hold(ns),
        "tag" => tag(ns, &say_note),
        "untag" => untag(ns, &say_note),
        "names" => names(ns, &say_note),
        "edit" => edit(ns),
        "regenre" => regenre(&say_note),
        "mixes" => mixes(ns),
        "hype" => hype(ns, &say_note),
        "set" => set(ns, &say_note),
        "crates" => crates(ns, &say_note),
        "tempo" => tempo(ns),
        "traktor" => traktor(ns, &say_note),
        "sync" => sync(ns, &say_note),
        "keys" => keys(ns, &say_note),
        "grids" => grids::grids(ns),
        "cues" => cues::cues(ns),
        "colors" => colors::colors(ns, &say_note),
        "train" => genretrain::train(ns),
        "clips" => clips::clips(ns),
        "setup" => appcmds::setup(ns),
        "install" => appcmds::install(ns),
        "update" => appcmds::update(ns),
        #[cfg(feature = "tf")]
        "clips-describe" => clips::describe(ns),
        #[cfg(feature = "tf")]
        "analyze" => analyze_cmd(ns, &say_note),
        #[cfg(feature = "tf")]
        "scan" => scan_cmd(ns, &say_note),
        _ => return None,
    };
    if let Err(e) = &r
        && std::env::var("DJTA_WHY").is_ok_and(|v| v == "1")
    {
        eprintln!("native: {e:?}");
    }
    match r {
        Ok(Done::Code(c)) => Some(c),
        Err(e) => said_exit(&e),
    }
}

/// An error said (fail.rs) and the exit code 1, or None for a class C case (the hand-off).
pub fn said_exit(e: &Error) -> Option<ExitCode> {
    match crate::fail::said(e) {
        Said::Gap => None,
        Said::Exit(msg) | Said::Line(msg) => {
            host::exit_message(&msg);
            Some(ExitCode::from(1))
        }
        Said::Interrupted => host::exit_interrupted(),
    }
}

// ---- styles -----------------------------------------------------------------------------------------------------

fn read_json(p: &Path) -> Result<Json, Error> {
    let t = std::fs::read_to_string(p)?;
    crate::fail::loads(&t)
}

fn field<'a>(v: &'a Json, k: &str) -> Option<&'a Json> {
    match v {
        Json::Object(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v),
        _ => None,
    }
}

fn strs(v: Option<&Json>) -> Result<Vec<String>, Error> {
    match v {
        Some(Json::List(l)) => l.iter().map(|s| match s {
            Json::Str(s) => Ok(s.clone()),
            _ => bad_value(),
        }).collect(),
        _ => bad_value(),
    }
}

/// analysis.split_style's style part.
fn style_of(label: &str) -> &str {
    label.split_once("---").map_or(label, |(_, s)| s)
}

/// `styles`: the Discogs style names, then check_rules' line.
fn styles() -> R {
    let models = host::home().join("models");
    let classes = strs(field(&read_json(&models.join("genre_discogs400-discogs-effnet-1.json"))?, "classes"))?;
    let mut names: Vec<&str> = classes.iter().map(|c| style_of(c)).collect();
    names.sort();
    names.dedup();
    println!("{}", names.join("\n"));
    if let Some(l) = check_rules()? {
        host::log(&l);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// analysis.check_rules()'s line: style names in dj_genres.json the Discogs models don't have (None without models).
fn check_rules() -> Result<Option<String>, Error> {
    let models = host::home().join("models");
    let present = |fs: &[&str]| fs.iter().all(|f| models.join(f).exists());
    let effnet = ["discogs-effnet-bs64-1.pb", "genre_discogs400-discogs-effnet-1.pb", "genre_discogs400-discogs-effnet-1.json"];
    let maest = ["discogs-maest-30s-pw-519l-2.pb", "discogs-maest-30s-pw-519l-2.json"];
    if !present(&effnet) {
        return Ok(None);
    }
    let mut labels = strs(field(&read_json(&models.join("genre_discogs400-discogs-effnet-1.json"))?, "classes"))?;
    if present(&maest) {
        labels.extend(strs(field(&read_json(&models.join("discogs-maest-30s-pw-519l-2.json"))?, "classes"))?);
    }
    let known: std::collections::HashSet<&str> =
        labels.iter().filter(|c| c.starts_with("Electronic---")).map(|c| style_of(c)).collect();
    let user = host::home().join("dj_genres.json");
    let path = if user.exists() { user } else { host::resources().join("dj_genres.json") };
    let rules = if path.exists() {
        match field(&read_json(&path)?, "genres") {
            Some(Json::Object(o)) => o.clone(),
            _ => return bad_value(),
        }
    } else {
        vec![]
    };
    // {s for r in rules.values() for g in r.get("needs", []) for s in g if s not in known}: Python iterates whatever
    // is there (a string's characters, a dict's keys)
    let mut bad: Vec<String> = vec![];
    let mut odd: Option<&'static str> = None; // a number, bool or null among them: sorted() or join() raises
    for (_, r) in &rules {
        let Json::Object(_) = r else {
            return Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", webwrite::type_name(r))));
        };
        let Some(needs) = field(r, "needs") else { continue };
        for g in webwrite::items(needs)? {
            for v in webwrite::items(&g)? {
                match v {
                    Json::Str(s) => {
                        if !known.contains(s.as_str()) && !bad.contains(&s) {
                            bad.push(s);
                        }
                    }
                    Json::List(_) | Json::Object(_) => {
                        return Err(Error::Py(format!("TypeError: unhashable type: '{}'", webwrite::type_name(&v))));
                    }
                    other => odd = odd.or(Some(webwrite::type_name(&other))),
                }
            }
        }
    }
    if let Some(t) = odd {
        return Err(Error::Py(if bad.is_empty() {
            format!("TypeError: sequence item 0: expected str instance, {t} found")
        } else {
            format!("TypeError: '<' not supported between instances of '{t}' and 'str'") // the pair's order is the set's
        }));
    }
    bad.sort();
    Ok(Some(if bad.is_empty() {
        format!("dj_genres.json: {} DJ genres, all style names valid", rules.len())
    } else {
        format!("dj_genres.json: these style names aren't Discogs styles and are ignored: {}", bad.join(", "))
    }))
}

// ---- the collection ---------------------------------------------------------------------------------------------

/// collection.NATIVE_DB: the normal library's database (held tracks, hand-set values: never a view's).
fn db_path() -> PathBuf {
    host::home().join("collection.db")
}

/// The tempo view cli.pick_library switched hype/stats/export to (tempo.use_view), for this run.
static VIEW: std::sync::OnceLock<f64> = std::sync::OnceLock::new();

/// tempo.view_db(bpm) as cli.pick_library calls it: collection.db(), the default spreadsheet and the analysis cache
/// are the view's from now on.
pub fn use_view(bpm: f64) {
    let _ = VIEW.set(bpm);
    let _ = view_db(bpm); // pick_library's tempo.view_db(bpm).close(): the folder and its database made at once
}

/// collection.db(): the file and its tables made ready (the view's, once use_view switched to it).
fn db() -> Result<Con, Error> {
    if let Some(&bpm) = VIEW.get() {
        return view_db(bpm);
    }
    std::fs::create_dir_all(host::home())?;
    tracks_db(&db_path())
}

/// collection.db() on `f`: the tracks table with every column, a file from before the genre switch moved over
/// (_migrate_genre_switch: its trained genres kept as trained_genre, then the hand-set values put back), the indexes.
fn tracks_db(f: &Path) -> Result<Con, Error> {
    let mut con = Con::open(f).map_err(sql)?;
    if library::collection::ensure_tracks(&mut con)? {
        library::scanloop::migrate_genre_switch(&mut con)?;
        colledit::apply_manual(&mut con, &db_path().to_string_lossy())?;
    }
    library::collection::tracks_indexes(&mut con)?;
    Ok(con)
}

fn colors() -> Vec<String> {
    COLOR_NAMES.iter().map(|s| s.to_string()).collect()
}

/// `stats`: collection.summary().
fn stats(note: &dyn Fn()) -> R {
    let mut con = db()?;
    let out = colledit::summary(&mut con, &colors())?;
    note();
    print_json(&out);
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// `export`: collection.export_csv(--out or HOME/collection.csv).
fn export(ns: &Namespace, note: &dyn Fn()) -> R {
    let path = match get(ns, "out") {
        Json::Str(s) if !s.is_empty() => PathBuf::from(crate::py_path(s)),
        _ => match VIEW.get() {
            Some(&bpm) => view_home(bpm).join("collection.csv"), // collection.DEFAULT_CSV after use_view
            None => db_path().with_file_name("collection.csv"),
        },
    };
    let mut con = db()?;
    let csv = library::collection::export_csv_text(&mut con)?;
    note();
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&path, csv)?;
    host::log(&format!("Spreadsheet: {}", path.display()));
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// collection._hold_db().
fn hold_db() -> Result<Con, Error> {
    let mut con = Con::open(&db_path()).map_err(sql)?;
    colledit::hold_tables(&mut con)?;
    Ok(con)
}

/// `hold`: the list, or hold/release the tracks matching --genre/--colour.
fn hold(ns: &Namespace) -> R {
    let (genre, colour) = (truthy(ns, "genre"), truthy(ns, "colour"));
    if !(genre || colour) {
        let out = colledit::holds_list(&mut hold_db()?)?;
        print_json(&out);
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let kind = if genre { "genre" } else { "colour" };
    let txt = text(ns, kind);
    let on = !truthy(ns, "release");
    if !on && !db_path().exists() {
        return Err(Error::Py(format!("SystemExit: No held track has \"{txt}\" in its path.")));
    }
    let values = if on {
        colledit::hold_matching(&mut Con::open(&db_path()).map_err(sql)?, kind, txt, on)?
    } else {
        colledit::hold_matching(&mut hold_db()?, kind, txt, on)?
    };
    let out = colledit::hold_matching_result(kind, &values, on)?;
    let feedback = colledit::hold_feedback(kind, &values, on)?;
    written(|| {
        let mut con = hold_db()?;
        colledit::set_hold(&mut con, kind, &values, on)?;
        con.commit().map_err(sql)?;
        if !feedback.is_empty() {
            let mut con = Con::open(&db_path()).map_err(sql)?;
            colledit::log_feedback(&mut con, "hold", &feedback)?;
            con.commit().map_err(sql)?;
        }
        print_json(&out);
        Ok(())
    })
}

/// The part of a command that writes: an error there can't go to Python any more (it would write twice), so it is
/// said and the command fails.
fn written(f: impl FnOnce() -> Result<(), Error>) -> R {
    match f() {
        Ok(()) => Ok(Done::Code(ExitCode::SUCCESS)),
        // said as any error is (fail.rs); only a class C case can't go to Python here
        Err(e) if crate::fail::said(&e) == Said::Gap => {
            host::log(&format!("error: {e:?}"));
            Ok(Done::Code(ExitCode::from(1)))
        }
        Err(e) => Err(e),
    }
}


// ---- tags in the files ------------------------------------------------------------------------------------------

pub const CACHE_VERSION: &str = "effnet-bs64-1/v2-main";

/// cli.say_if_nothing.
fn say_if_nothing(out: &Json, dry_run: bool) {
    let Json::Object(o) = out else { return };
    let parts: Vec<&Json> = if o.iter().any(|(k, _)| k == "changed") {
        vec![out]
    } else {
        o.iter().map(|(_, v)| v).filter(|v| matches!(v, Json::Object(_))).collect()
    };
    let flags: Vec<&Json> = parts.iter().filter_map(|d| field(d, "changed")).collect();
    let counts: Vec<&Json> = ["written", "would_write", "restored", "would_restore", "top_genre_changed"]
        .iter().filter_map(|k| field(out, k)).collect();
    if (!flags.is_empty() && !flags.iter().any(|f| f.truthy())) || (flags.is_empty() && !counts.is_empty() && !counts.iter().any(|c| c.truthy())) {
        host::log(if dry_run { "Nothing would change." } else { "Nothing to change: everything is already up to date." });
    }
}

/// collection._rekey_rows: the cache rows under the old key move to the new one (errors ignored).
fn rekey_rows(old: &str, new: &str) {
    let _ = (|| -> Result<(), store::BoxError> {
        let mut c = Con::open(&host::home().join("cache.db"))?;
        c.0.busy_timeout(std::time::Duration::from_secs(60))?;
        store::ensure_schema(&mut c, CACHE_VERSION).map_err(|e| e.to_string())?;
        for t in ["emb", "deep"] {
            c.execute(&format!("UPDATE OR REPLACE {t} SET k=? WHERE k=?"), &[Value::Text(new.into()), Value::Text(old.into())])?;
        }
        c.commit()
    })();
}

/// analysis.use_my_genres(): my_genres_mode() isn't "starter".
pub(super) fn use_my_genres() -> Result<bool, Error> {
    Ok(my_genres_in_use()?.is_some())
}

/// Your trained genres (the bundle's `counts` keys) while the switch uses them (analysis.use_my_genres()), else
/// None. Like Python's my_genres_mode, the bundle is loaded (and a broken one raises) whenever the setting is one
/// of the switch's values or unset; any other value is "starter" without it.
fn my_genres_in_use() -> Result<Option<Vec<String>>, Error> {
    let v = store::settings::get(&host::home().join("settings.json"), "my_genres_mode").map_err(un)?;
    if !matches!(&v, None | Some(Json::Str(_))) || matches!(&v, Some(Json::Str(m)) if !["starter", "both", "mine"].contains(&m.as_str())) {
        return Ok(None);
    }
    let Some((_, _, ready, names)) = my_genre_state()? else { return Ok(None) };
    Ok((my_genres_mode(ready)? != "starter").then_some(names))
}

/// traktor.known_genres(): the DJ genres of dj_genres.json, then your trained genres while the switch uses them.
/// Python's is a set; callers map `g.lower()` to a name, so its order matters only for two names equal but for
/// case, where Python's pick follows the string hash (random per run): here the DJ genre wins.
pub(super) fn known_genres() -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = dj_rules()?.into_iter().map(|r| r.name).collect();
    names.extend(my_genres_in_use()?.unwrap_or_default());
    Ok(names)
}

fn strings(ns: &Namespace, k: &str) -> Vec<String> {
    match get(ns, k) {
        Json::List(l) => l.iter().filter_map(|v| if let Json::Str(s) = v { Some(s.clone()) } else { None }).collect(),
        _ => vec![],
    }
}

fn num(ns: &Namespace, k: &str) -> f64 {
    match get(ns, k) {
        Json::Int(i) => *i as f64,
        Json::Float(f) => *f,
        _ => 0.0,
    }
}

fn with_cx<T>(f: impl FnOnce(&mut colledit::Ctx<'_>) -> T) -> T {
    let mut rk = |a: &str, b: &str| rekey_rows(a, b);
    let mut lg = |m: &str| host::log(m);
    let et = |b: &store::BoxError| b.to_string();
    let mut cx = colledit::Ctx { version: CACHE_VERSION, rekey: &mut rk, errtext: &et, log: &mut lg };
    f(&mut cx)
}

/// `tag`: collection.tag_from_db.
fn tag(ns: &Namespace, note: &dyn Fn()) -> R {
    let fields: Vec<String> = text(ns, "fields").split(',').map(|f| library::py::strip(f).to_lowercase()).filter(|f| !f.is_empty()).collect();
    let folders = strings(ns, "folders");
    let use_mine = use_my_genres()?;
    let mut con = db()?;
    let genre_held: std::collections::HashSet<String> = if fields.iter().any(|f| f == "genre") && db_path().exists() {
        colledit::held(&mut hold_db()?, "genre")?.into_iter().filter_map(|v| if let Value::Text(s) = v { Some(s) } else { None }).collect()
    } else {
        Default::default()
    };
    let dry = truthy(ns, "dry_run");
    let max_genres = match get(ns, "max_genres") { Json::Int(i) if *i >= 0 => *i as usize, _ => return internal() };
    let o = colledit::TagOpts {
        roots: if folders.is_empty() { None } else { Some(&folders) }, fields: &fields, min_score: num(ns, "min_score"),
        use_my_genre: truthy(ns, "use_my_genre"), dry_run: dry, multi: truthy(ns, "multi"),
        multi_ratio: num(ns, "multi_ratio"), max_genres, genre_held: &genre_held, use_mine,
    };
    note();
    let out = with_cx(|cx| colledit::tag_from_db(&mut con, cx, &o));
    finish(con, out, dry)
}

/// The end of a command whose crate function wrote: its commit, its JSON, say_if_nothing.
fn finish(mut con: Con, out: Result<Json, Error>, dry: bool) -> R {
    let out = match out {
        Ok(o) => o,
        Err(Error::Unsupported(m)) => return Err(Error::Unsupported(m)),  // returned before anything is written
        Err(e) => return Err(e),
    };
    con.commit().map_err(sql)?;
    print_json(&out);
    say_if_nothing(&out, dry);
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// `untag`: collection.untag.
fn untag(ns: &Namespace, note: &dyn Fn()) -> R {
    let folders = strings(ns, "folders");
    let dry = truthy(ns, "dry_run");
    let mut con = db()?;
    note();
    let out = with_cx(|cx| colledit::untag(&mut con, cx, if folders.is_empty() { None } else { Some(&folders) }, dry));
    finish(con, out, dry)
}

// ---- names ------------------------------------------------------------------------------------------------------

const NAME_FIELDS: [&str; 2] = ["artist", "title"];


fn record_path() -> PathBuf {
    host::home().join("names-written.json")
}

/// names._record: {path: {"artist": …, "title": …, "at": …}}; {} when unreadable. Hands off for a record that isn't
/// a dict of dicts of text (Python would fail somewhere of its own).
fn names_record() -> Result<Vec<(String, Vec<(String, Json)>)>, Error> {
    let Ok(t) = std::fs::read_to_string(record_path()) else { return Ok(vec![]) };
    let Ok(v) = pyjson::loads(&t) else { return Ok(vec![]) };
    let Json::Object(o) = v else { return bad_value() };
    o.into_iter().map(|(p, w)| match w {
        Json::Object(w) if w.iter().all(|(_, x)| matches!(x, Json::Str(_))) => Ok((p, w)),
        _ => bad_value(),
    }).collect()
}

/// names._save_record (tmp + replace; no file for an empty record).
fn save_names_record(rec: &[(String, Vec<(String, Json)>)]) -> Result<(), Error> {
    let p = record_path();
    if rec.is_empty() {
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Ok(()),
        }
    }
    let v = Json::Object(rec.iter().map(|(k, w)| (k.clone(), Json::Object(w.clone()))).collect());
    let tmp = p.with_file_name("names-written.json.tmp");
    std::fs::write(&tmp, pyjson::dumps_indent_n(&v, false, 1))?;
    std::fs::rename(&tmp, &p)?;
    Ok(())
}

fn wstr<'a>(w: &'a [(String, Json)], k: &str) -> Option<&'a str> {
    w.iter().find(|(n, _)| n == k).and_then(|(_, v)| if let Json::Str(s) = v { Some(s.as_str()) } else { None })
}

/// names._example.
fn names_example(path: &str, fields: &[(String, Json)]) -> Result<Json, Error> {
    let name = library::pathpy::name(path, WIN)?;
    let parts: Vec<&str> = NAME_FIELDS.iter().filter_map(|k| wstr(fields, k).filter(|v| !v.is_empty())).collect();
    Ok(Json::Str(format!("{name}: {}", parts.join(" – "))))
}

/// names._before_writing on Traktor (the only app run here): the collection, after the tempo-view and running checks.
fn names_before_writing(dry: bool) -> Result<Option<PathBuf>, Error> {
    if tk::app()? != "traktor" {
        return Ok(None);
    }
    let nml = tk::find_collection(None)?;
    tk::refuse_if_tempo_view(&nml)?;
    tk::check_closed(dry, "the marks that stop it reading these files' tags again")?;
    Ok(Some(nml))
}

/// library.track_meta()'s artist and title: {path: [artist, title]}, empty values as None.
fn names_meta() -> Result<HashMap<String, [Option<String>; 2]>, Error> {
    let text = |v: Option<String>| v.filter(|s| !s.is_empty());
    if tk::app()? == "rekordbox" {
        use library::rekordbox::Val;
        let rows = library::rekordbox::meta_rows(&rbsync::find(None)?).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e}")))?;
        let mut out = HashMap::new();
        for r in rows {
            let path = match rb_val(&r, "path") { Val::Text(p) if !p.is_empty() => p.clone(), Val::Text(_) | Val::Null => continue, _ => return bad_value() };
            let f = |k: &str| match rb_val(&r, k) { Val::Null => Ok(None), Val::Text(t) => Ok(text(Some(t.clone()))), _ => bad_value() };
            out.insert(rbsync::norm(&path), [f("artist")?, f("title")?]);
        }
        return Ok(out);
    }
    let meta = library::traktor::track_meta(&tk::find_collection(None)?)?;
    Ok(meta.into_iter().map(|(p, m)| {
        let f = |k: &str| m.iter().find(|(n, _)| *n == k).and_then(|(_, v)| match v {
            library::traktor::Val::Str(s) => Some(s.clone()),
            _ => None,
        });
        (p, [f("artist"), f("title")])
    }).collect())
}

/// names._stamp.
fn names_stamp(nml: &Path, done: &[String], stats: &mut Vec<(String, Json)>) -> Result<(), Error> {
    let text = library::traktor::read_text(nml)?;
    let mut paths = done.to_vec();
    paths.sort();
    let (new, stamped, not) = library::names::stamp_text(&text, &paths, &nml.display().to_string())?;
    tk::put(stats, "stamped_in_traktor", Json::Int(stamped as i64));
    tk::put(stats, "not_stamped", Json::Int(not as i64));
    if not > 0 {
        tk::put(stats, "warning", Json::Str(format!("{not} of these files had other tags (album or comment) changed \
            since Traktor last read them, so Traktor will read their tags again when you load them.")));
    }
    let mut out = vec![];
    tk::save(nml, &text, &new, &mut out, false, tk::BACKUP_PREFIX)?;
    if let Some((_, b)) = out.into_iter().find(|(k, _)| k == "backup") {
        tk::put(stats, "backup", b);
    }
    Ok(())
}

fn set_name_tags(con: &mut Con, path: &str, fields: &[(&str, Option<&str>)]) -> Result<(), String> {
    let mut rk = |a: &str, b: &str| rekey_rows(a, b);
    let mut lg = |m: &str| host::log(m);
    let et = |b: &store::BoxError| b.to_string();
    let mut cx = colledit::Ctx { version: CACHE_VERSION, rekey: &mut rk, errtext: &et, log: &mut lg };
    colledit::set_tags(con, &mut cx, path, fields)
}

/// library.app_name().
fn app_name() -> Result<&'static str, Error> {
    Ok(if tk::app()? == "rekordbox" { "Rekordbox" } else { "Traktor" })
}

/// `names`: names.write / names.undo (Rekordbox: its artist and title, no stamps).
fn names(ns: &Namespace, note: &dyn Fn()) -> R {
    let dry = truthy(ns, "dry_run");
    let rec = names_record()?;
    let mut con = db()?;
    say_note(note);
    let out = if truthy(ns, "undo") { names_undo(&mut con, rec, dry)? } else { names_write(&mut con, rec, dry)? };
    let out = match out {
        Ok(o) => o,
        Err(code) => return Ok(Done::Code(code)),
    };
    print_json(&out);
    say_if_nothing(&out, dry);
    Ok(Done::Code(ExitCode::SUCCESS))
}

type Out = Result<Json, ExitCode>;

fn names_write(con: &mut Con, mut rec: Vec<(String, Vec<(String, Json)>)>, dry: bool) -> Result<Out, Error> {
    let meta = names_meta()?;
    let todo = library::names::plan(con, &mut |p| Ok(meta.get(p).cloned()))?;
    let todo: Vec<(String, Vec<(String, Json)>)> = todo.into_iter()
        .map(|(p, w)| (p, w.into_iter().map(|(k, v)| (k.to_string(), Json::Str(v))).collect())).collect();
    let mut stats = vec![("dj_app".to_string(), Json::Str(app_name()?.into())), ("dry_run".into(), Json::Bool(dry))];
    let examples = Json::List(todo.iter().take(15).map(|(p, f)| names_example(p, f)).collect::<Result<_, _>>()?);
    if dry || todo.is_empty() {
        if !todo.is_empty() {
            names_before_writing(true)?;
        }
        tk::put(&mut stats, if dry { "would_write" } else { "written" }, Json::Int(todo.len() as i64));
        tk::put(&mut stats, "examples", examples);
        return Ok(Ok(Json::Object(stats)));
    }
    let nml = names_before_writing(false)?;
    let r = written_out(|| {
        let (mut done, mut errors) = (vec![], 0);
        for (path, fields) in &todo {
            let f: Vec<(&str, Option<&str>)> = fields.iter().map(|(k, v)| (k.as_str(), if let Json::Str(s) = v { Some(s.as_str()) } else { None })).collect();
            if let Err(e) = set_name_tags(con, path, &f) {
                errors += 1;
                host::log(&format!("  {}: {e}", library::pathpy::name(path, WIN)?));
                continue;
            }
            let at = colledit::now(false)?;
            let i = match rec.iter().position(|(p, _)| p == path) {
                Some(i) => i,
                None => { rec.push((path.clone(), vec![])); rec.len() - 1 }
            };
            for (k, v) in fields {
                tk::put(&mut rec[i].1, k, v.clone());
            }
            tk::put(&mut rec[i].1, "at", Json::Str(at));
            done.push(path.clone());
            save_names_record(&rec)?;
        }
        tk::put(&mut stats, "written", Json::Int(done.len() as i64));
        tk::put(&mut stats, "errors", Json::Int(errors));
        tk::put(&mut stats, "examples", examples);
        if let Some(nml) = &nml
            && !done.is_empty()
        {
            names_stamp(nml, &done, &mut stats)?;
        }
        Ok(Json::Object(stats))
    });
    Ok(r)
}

fn names_undo(con: &mut Con, rec: Vec<(String, Vec<(String, Json)>)>, dry: bool) -> Result<Out, Error> {
    let (mut back, mut changed, mut gone, mut examples) = (vec![], vec![], 0, vec![]);
    for (path, wrote) in &rec {
        let tags = if library::pathpy::is_file(path)? { library::write::file_tags(path) } else { None };
        let Some(tags) = tags else {
            gone += 1;
            continue;
        };
        let has = |k: &str| tags.iter().find(|(f, _)| *f == k).and_then(|(_, v)| v.clone()).unwrap_or_default();
        let clear: Vec<&str> = NAME_FIELDS.iter().copied()
            .filter(|k| wstr(wrote, k).is_some_and(|w| !w.is_empty() && has(k) == w)).collect();
        if clear.is_empty() {
            changed.push(path.clone());
        } else {
            if examples.len() < 15 {
                examples.push(names_example(path, wrote)?);
            }
            back.push((path.clone(), clear));
        }
    }
    let mut stats = vec![("dj_app".to_string(), Json::Str(app_name()?.into())), ("dry_run".into(), Json::Bool(dry)),
                         ("missing".into(), Json::Int(gone)), ("changed_since".into(), Json::Int(changed.len() as i64))];
    if dry || back.is_empty() {
        if !back.is_empty() {
            names_before_writing(true)?;
        }
        tk::put(&mut stats, if dry { "would_restore" } else { "restored" }, Json::Int(back.len() as i64));
        tk::put(&mut stats, "examples", Json::List(examples));
        return Ok(Ok(Json::Object(stats)));
    }
    let nml = names_before_writing(false)?;
    Ok(written_out(|| {
        let (mut done, mut errors) = (vec![], 0);
        for (path, clear) in &back {
            let f: Vec<(&str, Option<&str>)> = clear.iter().map(|k| (*k, None)).collect();
            if let Err(e) = set_name_tags(con, path, &f) {
                errors += 1;
                host::log(&format!("  {}: {e}", library::pathpy::name(path, WIN)?));
                continue;
            }
            done.push(path.clone());
        }
        let keep: Vec<_> = rec.iter().filter(|(p, _)| !done.contains(p) && !changed.contains(p)).cloned().collect();
        save_names_record(&keep)?;
        tk::put(&mut stats, "restored", Json::Int(done.len() as i64));
        tk::put(&mut stats, "errors", Json::Int(errors));
        tk::put(&mut stats, "examples", Json::List(examples));
        if let Some(nml) = &nml
            && !done.is_empty()
        {
            names_stamp(nml, &done, &mut stats)?;
        }
        Ok(Json::Object(stats))
    }))
}

/// `written` for a part that returns its JSON: Err(exit code) once the error was said.
fn written_out(f: impl FnOnce() -> Result<Json, Error>) -> Out {
    match f() {
        Ok(j) => Ok(j),
        Err(e) => match crate::fail::said(&e) {
            Said::Exit(m) | Said::Line(m) => {
                host::exit_message(&m);
                Err(ExitCode::from(1))
            }
            Said::Interrupted => host::exit_interrupted(),
            Said::Gap => {
                host::log(&format!("error: {e:?}"));
                Err(ExitCode::from(1))
            }
        },
    }
}


// ---- edit (edit.py) -----------------------------------------------------------------------------------------------

/// ValueError(m) as cli.py's edit branch turns it into SystemExit(m).
fn value_exit(e: Error) -> Error {
    match e {
        Error::Py(m) if m.starts_with("ValueError: ") => Error::Py(format!("SystemExit: {}", &m["ValueError: ".len()..])),
        e => e,
    }
}

fn q(con: &mut Con, s: &str, p: &[Value]) -> Result<Vec<Vec<Value>>, Error> {
    con.query(s, p).map_err(sql)
}

/// collection.manual() as [(path, [(field, value)])] in the table's order.
fn edit_manual(con: &mut Con) -> Result<Vec<(String, Vec<(String, Json)>)>, Error> {
    let mut out: Vec<(String, Vec<(String, Json)>)> = vec![];
    for r in colledit::manual_rows(con)? {
        let (Value::Text(p), Value::Text(f)) = (&r[0], &r[1]) else { return bad_value() };
        let v = colledit::to_json(&r[2])?;
        match out.iter_mut().find(|x| &x.0 == p) {
            Some(x) => tk::put(&mut x.1, f, v),
            None => out.push((p.clone(), vec![(f.clone(), v)])),
        }
    }
    Ok(out)
}

fn truthy_v(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Int(i) => *i != 0,
        Value::Real(f) => *f != 0.0,
        Value::Text(s) => !s.is_empty(),
        Value::Blob(b) => !b.is_empty(),
    }
}

/// edit.current(path).
fn edit_current(path: &str) -> Result<Json, Error> {
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let cols: Vec<String> = q(&mut con, "PRAGMA table_info(tracks)", &[])?.into_iter()
        .filter_map(|r| if let Some(Value::Text(c)) = r.get(1) { Some(c.clone()) } else { None }).collect();
    let rows = q(&mut con, "SELECT * FROM tracks WHERE path=?", &[Value::Text(path.into())])?;
    let Some(r) = rows.into_iter().next() else {
        return Err(Error::Py(format!("SystemExit: {path} isn't scanned")));
    };
    let col = |k: &str| -> Result<Value, Error> {
        cols.iter().position(|c| c == k).map(|i| r[i].clone()).map_or_else(bad_value, Ok)
    };
    let or = |a: Value, b: Value| if truthy_v(&a) { a } else { b };
    let bpm = or(col("traktor_bpm")?, col("bpm")?);
    let bpm = match bpm {
        Value::Null | Value::Int(0) => Json::Null,
        Value::Int(i) => Json::Int(i),
        Value::Real(f) if f == 0.0 => Json::Null,
        Value::Real(f) if f.is_finite() => Json::Int(library::tempo::round_bpm(Some(f)).unwrap()),
        _ => return bad_value(),
    };
    let key = or(col("traktor_camelot")?, or(col("cnn_camelot")?, col("camelot")?));
    let genre = or(col("my_genre")?, col("genre")?);
    let by_hand = edit_manual(&mut con)?.into_iter().find(|x| x.0 == path).map(|x| x.1).unwrap_or_default();
    con.commit().map_err(sql)?;
    let mut hc = hold_db()?;
    let mut held = vec![];
    for (k, _, _) in colledit::HOLDS {
        if colledit::held(&mut hc, k)?.iter().any(|v| v == &Value::Text(path.into())) {
            held.push(Json::Str(k.into()));
        }
    }
    hc.commit().map_err(sql)?;
    held.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    Ok(Json::Object(vec![
        ("path".into(), Json::Str(path.into())), ("colour".into(), colledit::to_json(&col("traktor_color")?)?),
        ("key".into(), colledit::to_json(&key)?), ("genre".into(), colledit::to_json(&genre)?),
        ("hype".into(), colledit::to_json(&col("hype")?)?), ("bpm".into(), bpm),
        ("by_hand".into(), Json::Object(by_hand)), ("held".into(), Json::List(held)),
    ]))
}

fn jget<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v),
        _ => None,
    }
}

fn jstr(v: Option<&Json>) -> Option<String> {
    match v {
        Some(Json::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

/// traktor.camelot_value(cam): MUSICAL_KEY VALUE (0-11 = C..B major, 12-23 = C..B minor).
fn camelot_value(cam: &str) -> Option<i64> {
    const MINOR: [i64; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
    const MAJOR: [i64; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
    let n: i64 = cam.get(..cam.len().checked_sub(1)?)?.parse().ok()?;
    let minor = cam.ends_with(['A', 'a']);
    let pc = (if minor { MINOR } else { MAJOR }).iter().position(|&c| c == n)? as i64;
    Some(if minor { pc + 12 } else { pc })
}

/// traktor.open_key(cam): '6A' → '11m'.
fn open_key(cam: &str) -> Option<String> {
    let n: i64 = cam.get(..cam.len().checked_sub(1)?)?.parse().ok()?;
    Some(format!("{}{}", (n + 4).rem_euclid(12) + 1, if cam.ends_with(['A', 'a']) { "m" } else { "d" }))
}

/// traktor.tag_writing_on(collection): Traktor Settings.tsi's FileAccess.TagsSerialization isn't "0".
fn tag_writing_on(nml: &Path) -> Result<bool, Error> {
    let Ok(b) = std::fs::read(nml.with_file_name("Traktor Settings.tsi")) else { return Ok(false) };
    Ok(tsi_setting(&String::from_utf8_lossy(&b), "FileAccess.TagsSerialization").is_some_and(|v| v != "0"))
}

/// traktor.setting's search in the .tsi's text: re.search(rf'<Entry\s+Name="{name}"[^>]*\sValue="([^"]*)"'), then
/// html.unescape. `[^>]*` is greedy, so the last `\sValue="` before the tag's `>` that has a closing quote wins (the
/// value itself may run past the `>`).
fn tsi_setting(t: &str, name: &str) -> Option<String> {
    let pat = format!("Name=\"{name}\"");
    let mut at = 0;
    while let Some(i) = t[at..].find("<Entry") {
        at += i + 6;
        let rest = &t[at..];
        let ws = rest.len() - rest.trim_start_matches(library::py::is_space).len();
        if ws == 0 || !rest[ws..].starts_with(&pat) {
            continue;
        }
        let tail = &rest[ws + pat.len()..];
        let tag = &tail[..tail.find('>').unwrap_or(tail.len())];
        let mut ks: Vec<usize> = tag.match_indices("Value=\"").map(|(j, _)| j).collect();
        ks.reverse();
        for j in ks {
            if !tag[..j].chars().next_back().is_some_and(library::py::is_space) {
                continue;
            }
            let v = &tail[j + 7..];
            if let Some(e) = v.find('"') {
                return Some(library::html::unescape(&v[..e]));
            }
        }
    }
    None
}

/// traktor.set_track(path, ...) for the edit: find, refuse a view, check closed, the pass, _save.
fn edit_set_track(path: &str, colour: Option<i64>, cam: Option<&str>, genre: Option<String>, hype: Option<i64>,
                  dry: bool, nml: &Path) -> Result<Json, Error> {
    let text = library::traktor::read_text(nml)?;
    let mut stats = vec![("collection".to_string(), Json::Str(nml.display().to_string())), ("changed_fields".into(), Json::List(vec![]))];
    let key = match cam {
        None => None,
        Some(c) => Some((camelot_value(c).map_or_else(bad_value, Ok)?.to_string(), open_key(c).map_or_else(bad_value, Ok)?)),
    };
    let tw = hype.is_some() && tag_writing_on(nml)?;
    let a = library::write::TrackIn { path: path.into(), colour, key, genre, hype, tag_writing: tw };
    let pass = library::write::set_track(&text, &a)?;
    let Some(new) = pass.text else {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", nml.display()));
    };
    tk::put(&mut stats, "changed_fields", Json::List(pass.changed_fields.iter().map(|f| Json::Str(f.to_string())).collect()));
    for k in pass.notes {
        tk::put(&mut stats, k, Json::Str(if k == "hype_comment_skipped" {
            "Traktor writes tags into your files, so the Hype in Comment wasn't changed (it would go into the file's comment)".into()
        } else {
            "This file's tags changed since Traktor read them: when Traktor reads them again, the file's genre/colour/comment may replace what was set here".into()
        }));
    }
    if pass.found == 0 {
        tk::put(&mut stats, "not_in_collection", Json::Bool(true));
        tk::put(&mut stats, "changed", Json::Bool(false));
        return Ok(Json::Object(stats));
    }
    tk::save(nml, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    Ok(Json::Object(stats))
}

/// `_traktor_file()`: the collection, None where find_collection raises SystemExit.
fn traktor_file() -> Result<Option<PathBuf>, Error> {
    match tk::find_collection(None) {
        Ok(p) => Ok(Some(p)),
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => Ok(None),
        Err(e) => Err(e),
    }
}

fn edit(ns: &Namespace) -> R {
    let changes: Vec<(String, String)> = library::edit::FIELDS.iter().filter_map(|f| match get(ns, f) {
        Json::Str(s) => Some((f.to_string(), s.clone())),
        _ => None,
    }).collect();
    let clear = strings(ns, "clear");
    let track = match get(ns, "track") {
        Json::Str(s) => s.clone(),
        _ => String::new(),
    };
    if track.is_empty() {
        if !changes.is_empty() || !clear.is_empty() {
            return tk::exit("Name the track: uv run dj-track-analyzer edit TEXT --colour Red");
        }
        // edit.listing()
        let man = if db_path().exists() {
            let mut con = Con::open(&db_path()).map_err(sql)?;
            let m = edit_manual(&mut con)?;
            con.commit().map_err(sql)?;
            m
        } else {
            vec![]
        };
        let mut man = man;
        man.sort_by(|a, b| a.0.cmp(&b.0));
        let out = man.into_iter().map(|(p, f)| -> Result<Json, Error> {
            let mut o = vec![("file".to_string(), Json::Str(library::pathpy::name(&p, WIN)?)), ("path".into(), Json::Str(p))];
            for (k, v) in f {
                tk::put(&mut o, &k, v);
            }
            Ok(Json::Object(o))
        }).collect::<Result<Vec<_>, _>>()?;
        print_json(&Json::List(out));
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    if !db_path().exists() {
        return bad_value();
    }
    let path = {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        library::edit::find_track(&mut con, &track)?
    };
    let changes: Vec<(String, String)> = changes.into_iter().filter(|(_, v)| !v.is_empty()).collect();
    if changes.is_empty() && clear.is_empty() {
        print_json(&edit_current(&path).map_err(value_exit)?);
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let dry = truthy(ns, "dry_run");
    let to_traktor = !truthy(ns, "no_traktor");
    match edit_json(&path, &changes, &clear, dry, to_traktor, None).map_err(value_exit)? {
        Ok(o) => {
            print_json(&o);
            Ok(Done::Code(ExitCode::SUCCESS))
        }
        Err(e) => match written_out(|| Err(e)) {
            Ok(_) => unreachable!(),
            Err(c) => Ok(Done::Code(c)),
        },
    }
}

/// edit.edit(path, changes, clear, dry_run, to_traktor, traktor_genre): the answer, or the error before anything is
/// written (Err: ValueError as Python raises it; the CLI makes it SystemExit) or while writing (Ok(Err)).
pub(super) fn edit_json(path: &str, changes: &[(String, String)], clear: &[String], dry: bool, to_traktor: bool,
                        traktor_genre: Option<String>) -> Result<Result<Json, Error>, Error> {
    let path = path.to_string();
    let as_value = |e: Error| match e {
        Error::Py(m) if m.starts_with("SystemExit: ") => Error::Py(format!("ValueError: {}", &m["SystemExit: ".len()..])),
        e => e,
    };
    let plan = library::edit::plan(changes, clear, &mut || {
        let n = edit_current(&path).map_err(as_value)?;
        Ok(library::edit::Now {
            colour: jstr(jget(&n, "colour")), key: jstr(jget(&n, "key")),
            by_hand: match jget(&n, "by_hand") { Some(Json::Object(o)) => o.clone(), _ => vec![] },
            held: match jget(&n, "held") { Some(Json::List(l)) => l.iter().filter_map(|v| jstr(Some(v))).collect(), _ => vec![] },
        })
    })?;
    let (ch, clear, mut undo) = (plan.changes, plan.clear, plan.undo);
    let now = edit_current(&path).map_err(as_value)?;
    let by_hand = match jget(&now, "by_hand") { Some(Json::Object(o)) => o.clone(), _ => vec![] };
    let in_hand = |f: &str| by_hand.iter().any(|x| x.0 == f);
    let got = |f: &str| ch.iter().find(|x| x.0 == f).map(|x| &x.1);
    let cleared = |f: &str| clear.iter().any(|c| c == f);
    // the edit goes to the chosen DJ app (the "traktor" keys name either)
    let rb = tk::app()? == "rekordbox";
    let nml = if to_traktor && !rb { traktor_file()? } else { None };
    if got("genre").is_some() && !in_hand("genre") && to_traktor && !rb
        && let Some(n) = &nml
    {
        let g = library::traktor::read_track(&path, n)?.and_then(|t| t.genre).unwrap_or_default();
        if let Json::Object(u) = &mut undo {
            tk::put(u, "traktor_genre", Json::Str(g));
        }
    }
    // what Traktor gets
    let colour = match got("colour") {
        Some(Json::Str(c)) => Some(COLOR_NAMES.iter().position(|n| n == c).map_or_else(bad_value, Ok)? as i64 + 1),
        _ => None,
    };
    let cam = jstr(got("key"));
    let mut genre = jstr(got("genre"));
    if genre.is_none() && cleared("genre") && in_hand("genre") {
        // the genre before (an undo), else the file's tag as `traktor` writes
        genre = traktor_genre.or_else(|| library::write::file_genre(&path));
    }
    let mut hype = None;
    let mut hype_set = false;
    if let Some(h) = got("hype") {
        let Json::Int(h) = h else { return bad_value() };
        hype = Some(*h);
        hype_set = true;
    } else if cleared("hype") && in_hand("hype") {
        hype_set = true;
        let mut con = Con::open(&db_path()).map_err(sql)?;
        colledit::manual_table(&mut con)?;
        let r = q(&mut con, "SELECT was FROM manual WHERE path=? AND field=?", &[Value::Text(path.clone()), Value::Text("hype".into())])?;
        con.commit().map_err(sql)?;
        hype = match r.first().map(|r| &r[0]) {
            Some(Value::Text(w)) if !w.is_empty() => match crate::fail::loads(w)? {
                Json::List(l) => match l.first() {
                    Some(Json::Int(i)) => Some(*i),
                    Some(Json::Null) => None,
                    _ => return bad_value(),
                },
                _ => return bad_value(),
            },
            Some(Value::Text(_)) | Some(Value::Null) | None => None,
            _ => return bad_value(),
        };
    }
    let has_tk = colour.is_some() || cam.is_some() || genre.is_some() || hype_set;
    let needs = colour.is_some() || cam.is_some() || genre.is_some();
    let traktor_out = if !to_traktor {
        Json::Str("not written (--no-traktor)".into())
    } else if !has_tk {
        Json::Str("nothing for Traktor (BPM stays in the analyzer: Traktor's BPM goes with its beat grid)".into())
    } else if rb {
        if colour.is_none() && genre.is_none() && !hype_set {
            Json::Str("nothing for Rekordbox (the key stays in the analyzer)".into())
        } else {
            let mut o = rbsync::set_track(&path, colour, genre.clone(), hype, dry)?;
            if cam.is_some() {
                o.push(("key".into(), Json::Str("not written to Rekordbox: kept in the analyzer".into())));
            }
            Json::Object(o)
        }
    } else if let Some(n) = &nml {
        let hype_only = !needs;
        let comment = if hype_only { library::traktor::read_track(&path, n)?.and_then(|t| t.comment) } else { None };
        if hype_only && library::text::hype_at(comment.as_deref().unwrap_or("")).is_none() {
            Json::Str("Traktor's Comment has no Hype (hype --traktor puts one there): not written".into())
        } else if hype_only && tk::tempo_state()?.is_some_and(|s| s.truthy()) {
            Json::Str("a tempo view is loaded: Traktor's Comment holds the view's hype, not written".into())
        } else {
            tk::refuse_if_tempo_view(n)?;
            tk::check_closed(dry, "this edit")?;
            // the write itself is the last step that can hand off; after it everything runs here
            edit_set_track(&path, colour, cam.as_deref(), genre.clone(), hype, dry, n)?
        }
    } else {
        Json::Str("no Traktor collection found: saved in the analyzer only".into())
    };
    let mut out = vec![
        ("path".to_string(), Json::Str(path.clone())), ("set".into(), Json::Object(ch.clone())),
        ("cleared".into(), Json::List(clear.iter().map(|c| Json::Str(c.clone())).collect())),
        ("dry_run".into(), Json::Bool(dry)), ("undo".into(), undo), ("traktor".into(), traktor_out),
    ];
    if dry {
        return Ok(Ok(Json::Object(out)));
    }
    Ok((|| {
        edit_writes(&path, &ch, &clear)?;
        tk::put(&mut out, "now", edit_current(&path)?);
        Ok(Json::Object(out))
    })())
}

/// edit()'s database part, after Traktor.
fn edit_writes(path: &str, ch: &[(String, Json)], clear: &[String]) -> Result<(), Error> {
    let got = |f: &str| ch.iter().find(|x| x.0 == f).map(|x| &x.1);
    let cleared = |f: &str| clear.iter().any(|c| c == f);
    let p = || Value::Text(path.into());
    let s = |v: &Json| -> Result<String, Error> {
        match v {
            Json::Str(s) => Ok(s.clone()),
            Json::Int(i) => Ok(i.to_string()),
            _ => bad_value(),
        }
    };
    let mut con = Con::open(&db_path()).map_err(sql)?;
    if let Some(c) = got("colour") {
        con.execute("UPDATE tracks SET traktor_color=? WHERE path=?", &[Value::Text(s(c)?), p()]).map_err(sql)?;
    }
    if let Some(k) = got("key") {
        con.execute("UPDATE tracks SET traktor_camelot=? WHERE path=?", &[Value::Text(s(k)?), p()]).map_err(sql)?;
    }
    con.commit().map_err(sql)?;
    let mut hc = hold_db()?;
    // collection.set_hold: the hold, then its "hold" feedback rows
    let hold = |con: &mut Con, hc: &mut Con, kind: &str, v: Value, on: bool| -> Result<(), Error> {
        let values = [(p(), v)];
        colledit::set_hold(hc, kind, &values, on)?;
        hc.commit().map_err(sql)?;
        colledit::log_feedback(con, "hold", &colledit::hold_feedback(kind, &values, on)?)?;
        con.commit().map_err(sql)
    };
    if let Some(c) = got("colour") {
        colledit::accept_guesses(&mut con, &[p()])?;
        con.commit().map_err(sql)?;
        if !cleared("colour") {
            hold(&mut con, &mut hc, "colour", Value::Text(s(c)?), true)?;
        }
    }
    if cleared("colour") {
        hold(&mut con, &mut hc, "colour", Value::Null, false)?;
    }
    for f in ["genre", "hype", "bpm"] {
        // collection.set_manual: the value, then its "manual" feedback row
        let v = match got(f) {
            Some(v) => Some(s(v)?),
            None if cleared(f) => None,
            None => continue,
        };
        colledit::set_manual(&mut con, path, f, v.as_deref())?;
        con.commit().map_err(sql)?;
        let item = Json::Object(vec![("field".into(), Json::Str(f.into())), ("value".into(), v.map_or(Json::Null, Json::Str))]);
        colledit::log_feedback(&mut con, "manual", &[(p(), item)])?;
        con.commit().map_err(sql)?;
    }
    if let Some(g) = got("genre") {
        hold(&mut con, &mut hc, "genre", Value::Text(s(g)?), true)?;
    } else if cleared("genre") {
        hold(&mut con, &mut hc, "genre", Value::Null, false)?;
    }
    for f in ["key", "colour"] {
        if let Some(v) = got(f) {
            let item = Json::Object(vec![("field".into(), Json::Str(f.into())), ("value".into(), v.clone())]);
            colledit::log_feedback(&mut con, "manual", &[(p(), item)])?;
            con.commit().map_err(sql)?;
        }
    }
    if cleared("bpm") {
        // collection.load_traktor_info(): Traktor's BPM again, as it is now
        let info = match tk::find_collection(None) {
            Ok(n) => library::traktor::track_info(&n)?,
            Err(Error::Py(m)) if m.starts_with("SystemExit: ") => {
                host::log(&format!("(Traktor's BPM/key not used: {})", &m["SystemExit: ".len()..]));
                vec![]
            }
            Err(e) => return Err(e),
        };
        if !info.is_empty() {
            let info: Vec<(String, Value, Value)> = info.into_iter().map(|(p, (b, c))| {
                (p, b.map_or(Value::Null, Value::Real), c.map_or(Value::Null, Value::Text))
            }).collect();
            let hand: Vec<(String, String)> = edit_manual(&mut con)?.into_iter()
                .filter_map(|(p, f)| f.into_iter().find(|x| x.0 == "bpm").and_then(|(_, v)| jstr(Some(&v))).map(|v| (p, v))).collect();
            let out = library::scanloop::traktor_info(&info, &hand, bpm_env("TRACK_ANALYZER_BPM_MIN", 85.0)?, bpm_env("TRACK_ANALYZER_BPM_MAX", 220.0)?)?;
            if let Some((_, b, _)) = out.into_iter().find(|x| x.0 == path) {
                con.execute("UPDATE tracks SET traktor_bpm=? WHERE path=?", &[b, p()]).map_err(sql)?;
            }
            con.commit().map_err(sql)?;
        }
    }
    Ok(())
}

fn bpm_env(k: &str, d: f64) -> Result<f64, Error> {
    match std::env::var(k) {
        Err(_) => Ok(d),
        Ok(v) => v.trim().parse().map_or_else(|_| bad_value(), Ok),
    }
}

// ---- regenre (collection.regenre) -------------------------------------------------------------------------------
// Everything Python could raise on, or that needs Python (a .joblib model, a cache key to recover from the audio's
// length), is found in a first pass that writes nothing: the genres, the cached embeddings and the predictions.

const OTHER_GENRE: &str = "∅ everything else";
const MY_GENRES_MIN_TOTAL: f64 = 30.0;
const MY_GENRES_MIN_EACH: f64 = 10.0;
const MAEST_WEIGHT: f64 = 0.6;

fn un<E: std::fmt::Debug>(e: E) -> Error {
    Error::Unsupported(format!("{e:?}"))
}

fn jkey<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
    match j {
        Json::Object(o) => o.iter().find(|(a, _)| a == k).map(|(_, v)| v),
        _ => None,
    }
}

/// A model file's `classes` list (ml._dec of a list or a 1-d str/object array), only strings.
fn str_list(j: &Json) -> Result<Vec<String>, Error> {
    let items = match j {
        Json::List(v) => v,
        Json::Object(_) => match jkey(j, "__ndarray__").and_then(|a| jkey(a, "data")) {
            Some(Json::List(v)) => v,
            _ => return bad_value(),
        },
        _ => return bad_value(),
    };
    items.iter().map(|x| match x { Json::Str(s) => Ok(s.clone()), _ => bad_value() }).collect()
}

/// A plain number of a bundle (an int, a float, or ml._enc's {"__np__", "value"}).
fn jnum(j: &Json) -> Option<f64> {
    match j {
        Json::Int(i) => Some(*i as f64),
        Json::Float(f) => Some(*f),
        Json::Object(o) if o.len() == 2 && jkey(j, "__np__").is_some() => jnum(jkey(j, "value")?),
        _ => None,
    }
}

/// analysis.my_genre_bundle's model and its classes, and whether my_genres_not_ready is None. None: no model.
fn my_genre_model() -> Result<Option<(ml::Model, Vec<String>, bool)>, Error> {
    Ok(my_genre_state()?.map(|(m, c, r, _)| (m, c, r)))
}

/// my_genre_model's, and the bundle's `counts` keys (your genres) when it's ready.
fn my_genre_state() -> Result<Option<(ml::Model, Vec<String>, bool, Vec<String>)>, Error> {
    let Some(bd) = bundle::load(&host::home().join("my_genres.json"))? else { return Ok(None) };
    let b = &bd;
    let spec = jkey(b, "model").and_then(|m| jkey(m, "__model__")).ok_or(Error::Unsupported("model".into()))?;
    let last = match jkey(spec, "type") {
        Some(Json::Str(t)) if t == "pipeline" => match jkey(spec, "steps") {
            Some(Json::List(v)) if !v.is_empty() => &v[v.len() - 1],
            _ => return bad_value(),
        },
        _ => spec,
    };
    let classes = str_list(jkey(last, "classes").ok_or(Error::Unsupported("classes".into()))?)?;
    let model = ml::Model::from_json(&pyjson::dumps(spec)).map_err(|_| Error::Py(bundle::cant_read(&host::home().join("my_genres.json"))))?;
    if model.n_classes() != Some(classes.len()) {
        return bad_value();
    }
    let mut ready = classes.iter().any(|c| c == OTHER_GENRE);
    let mut names = vec![];
    if ready {
        let counts: Vec<f64> = match jkey(b, "counts").map(bundle::plain).transpose()? {
            None | Some(Json::Null) => vec![],
            Some(Json::Object(o)) => {
                names = o.iter().map(|(k, _)| k.clone()).collect();
                o.iter().map(|(_, v)| jnum(v).ok_or(Error::Unsupported("count".into()))).collect::<Result<_, _>>()?
            }
            Some(_) => return bad_value(),
        };
        let total: f64 = counts.iter().sum();
        ready = total >= MY_GENRES_MIN_TOTAL && !counts.iter().any(|n| *n < MY_GENRES_MIN_EACH);
    }
    Ok(Some((model, classes, ready, names)))
}

/// refresh_my_genres' rows from predict_my_genres(X, top=1) and its `nearest` twin: (trained genre, confidence,
/// nearest genre, confidence, path) per row of `xs` (one per path in `paths`).
fn genre_fits(m: &ml::Model, classes: &[String], xs: &[f64], paths: &[&String]) -> Result<Vec<library::scanloop::Fit>, Error> {
    if xs.iter().any(|v| !v.is_finite()) {
        return nan(); // sklearn's check_array raises
    }
    let probs = m.predict_proba(xs, paths.len()).map_err(Error::Unsupported)?;
    let k = classes.len();
    let mut out = vec![];
    for (j, p) in paths.iter().enumerate() {
        let pr = &probs[j * k..(j + 1) * k];
        // np.argsort(p)[::-1]: numpy 1.26's introsort (its order of ties, NaN last), reversed
        let mut idx = crate::cuebars::argsort(pr);
        idx.reverse();
        let first = idx.iter().find(|&&i| classes[i] != OTHER_GENRE);
        let cell = |i: usize| (Value::Text(classes[i].clone()), Value::Real(analysis::np::py_round(pr[i], 3)));
        let (tg, tc) = if classes[idx[0]] == OTHER_GENRE { (Value::Null, Value::Null) } else { first.map_or((Value::Null, Value::Null), |&i| cell(i)) };
        let (ng, nc) = first.map_or((Value::Null, Value::Null), |&i| cell(i));
        out.push((tg, tc, ng, nc, (*p).clone()));
    }
    Ok(out)
}

const MODEL_FILES: [&str; 3] = ["discogs-effnet-bs64-1.pb", "genre_discogs400-discogs-effnet-1.pb", "genre_discogs400-discogs-effnet-1.json"];
const MAEST_PB: &str = "discogs-maest-30s-pw-519l-2.pb";
const MAEST_JSON: &str = "discogs-maest-30s-pw-519l-2.json";

/// analysis.MODELS_DIR.
fn models_dir() -> PathBuf {
    host::home().join("models")
}

/// analysis.models_present()
fn models_present() -> bool {
    if stand_in_on() {
        return true;
    }
    MODEL_FILES.iter().all(|f| models_dir().join(f).exists())
}

/// The stand-in analysis for crates/app/tests (conftest.py's `fake_analysis`): only in a build with the test-only
/// `stand-in` feature, and only while DJTA_STAND_IN names a JSON file {file name: ["genre; runner-up", "colour"]}
/// (a third element, a float: the seconds that track takes).
/// The models then count as there and each track scanned gets that genre and colour (a name not listed: House, Red)
/// instead of running them. A release build (`--features tf`) has none of this.
fn stand_in_on() -> bool {
    cfg!(feature = "stand-in") && std::env::var_os("DJTA_STAND_IN").is_some()
}

/// The stand-in's analyze_file result for `path`, as fake_analysis gave it; None without the stand-in.
pub(crate) fn stand_in(path: &str) -> Option<Json> {
    if !stand_in_on() {
        return None;
    }
    let file = std::env::var_os("DJTA_STAND_IN")?;
    let table = pyjson::loads(&std::fs::read_to_string(file).ok()?).ok()?;
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (mut genre, mut colour) = ("House".to_string(), "Red".to_string());
    if let Json::Object(o) = &table
        && let Some((_, Json::List(l))) = o.iter().find(|(k, _)| *k == name)
        && let [Json::Str(g), Json::Str(c), rest @ ..] = l.as_slice()
    {
        (genre, colour) = (g.clone(), c.clone());
        // a third element: the seconds this track takes (a scan still running when the test stops it)
        if let [Json::Float(t)] = rest {
            std::thread::sleep(std::time::Duration::from_secs_f64(*t));
        }
    }
    let s = |x: &str| Json::Str(x.into());
    let o = |v: Vec<(&str, Json)>| Json::Object(v.into_iter().map(|(k, x)| (k.to_string(), x)).collect());
    let genres = genre.split("; ").enumerate()
        .map(|(i, g)| o(vec![("genre", s(g)), ("score", Json::Float(0.8 - 0.05 * i as f64))])).collect();
    Some(o(vec![("type", s("track")), ("duration", s("0:03")), ("bpm", Json::Float(124.0)),
                ("bpm_confidence", Json::Float(3.0)),
                ("loudness", o(vec![("integrated_lufs", Json::Float(-9.0)), ("loudness_range_lu", Json::Float(4.0))])),
                ("dj_genre", Json::List(genres)),
                ("color", o(vec![("color", s(&colour)), ("position", Json::Float(0.5)), ("confidence", Json::Float(0.9))]))]))
}

/// analysis.maest_present()
fn maest_present() -> bool {
    [MAEST_PB, MAEST_JSON].iter().all(|f| models_dir().join(f).exists())
}

/// analysis.my_genres_mode.
fn my_genres_mode(ready: bool) -> Result<String, Error> {
    let v = store::settings::get(&host::home().join("settings.json"), "my_genres_mode").map_err(un)?;
    Ok(match v {
        Some(Json::Str(m)) if ready && ["starter", "both", "mine"].contains(&m.as_str()) => m,
        None if ready => "starter".into(),
        _ => "starter".into(),
    })
}

/// analysis.dj_rules: data/dj_genres.json, else the shipped one.
fn dj_rules() -> Result<Vec<analysis::Rule>, Error> {
    let user = host::home().join("dj_genres.json");
    let path = if user.exists() { user } else { host::resources().join("dj_genres.json") };
    if !path.exists() {
        return Ok(vec![]);
    }
    rules_of(&std::fs::read_to_string(path).map_err(un)?)
}

/// dj_genres.json's text as rules.
pub(crate) fn rules_of(text: &str) -> Result<Vec<analysis::Rule>, Error> {
    let d = crate::fail::loads(text)?;
    let Some(Json::Object(o)) = jkey(&d, "genres").cloned() else { return bad_value() };
    o.into_iter().map(|(name, r)| {
        let needs = match jkey(&r, "needs") {
            None => vec![],
            Some(Json::List(gs)) => gs.iter().map(str_list).collect::<Result<_, _>>()?,
            _ => return bad_value(),
        };
        let bpm = match jkey(&r, "bpm") {
            None => (0.0, 1000.0),
            Some(Json::List(v)) if v.len() == 2 => match (jnum(&v[0]), jnum(&v[1])) {
                (Some(a), Some(b)) => (a, b),
                _ => return bad_value(),
            },
            _ => return bad_value(),
        };
        Ok(analysis::Rule { name, needs, bpm })
    }).collect()
}

fn f32s(b: &[u8]) -> Result<Vec<f64>, Error> {
    if b.len() % 4 != 0 {
        return shape();
    }
    Ok(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect())
}

fn model_classes(name: &str) -> Result<Vec<String>, Error> {
    let t = std::fs::read_to_string(host::home().join("models").join(name)).map_err(un)?;
    str_list(jkey(&crate::fail::loads(&t)?, "classes").ok_or(Error::Unsupported("classes".into()))?)
}

struct Memo {
    genres: std::collections::HashMap<String, Option<Vec<(Value, Value)>>>,
    fits: Option<Vec<library::scanloop::Fit>>,
    mode: String,
    con: *mut Con,
}

impl library::scanloop::GenreHooks for Memo {
    fn genres(&mut self, path: &str, _bpm: &Value) -> Result<Option<Vec<(Value, Value)>>, Error> {
        Ok(self.genres.get(path).cloned().flatten())
    }

    fn refresh(&mut self) -> Result<(), Error> {
        let con = unsafe { &mut *self.con };
        library::scanloop::refresh_my_genres(con, true, self.fits.as_deref(), &self.mode)?;
        colledit::apply_manual(con, &db_path().to_string_lossy())?;
        Ok(())
    }

    fn export_csv(&mut self) -> Result<(), Error> {
        let con = unsafe { &mut *self.con };
        let csv = library::collection::export_csv_text(con)?;
        let path = host::home().join("collection.csv");
        std::fs::write(&path, csv)?;
        host::log(&format!("Spreadsheet: {}", path.display()));
        Ok(())
    }
}

/// `regenre`: collection.regenre(), its JSON, say_if_nothing.
/// `keys` (cli.py's branch, keys.run): KeyCNN's key for the scanned tracks without one (all with --rescan), on
/// worker processes of this binary, then the report.
fn keys(ns: &Namespace, note: &dyn Fn()) -> R {
    if !crate::media::HAS_DECODER {
        return gap("a build without the decoder"); // built without the decoder
    }
    let show = match get(ns, "show") { Json::Int(i) => *i, _ => return internal() };
    let workers = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
    note();
    let mut con = db()?;
    let this_run = keys_backfill(&mut con, truthy(ns, "rescan"), workers)?;
    let show = show.max(0) as usize; // a negative --show lists none (it raised OverflowError: bugs.md)
    let Json::Object(report) = library::keys::report(&mut con, show)? else { return bad_value() };
    let out = Json::Object([vec![("this_run".to_string(), this_run)], report].concat());
    if truthy(ns, "json") {
        print_json(&out);
    } else {
        println!("{}", library::keys::report_text(&out)?);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// keys.backfill: the CNN key for scanned tracks without one (all of them with rescan).
fn keys_backfill(con: &mut Con, rescan: bool, workers: Option<i64>) -> Result<Json, Error> {
    let q = format!("SELECT path FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%'){} ORDER BY path",
                    if rescan { "" } else { " AND cnn_camelot IS NULL" });
    let rows = con.query(&q, &[]).map_err(sql)?;
    let mut todo: Vec<Json> = vec![];
    for r in &rows {
        let Some(Value::Text(p)) = r.first() else { return bad_value() };
        if Path::new(p).exists() {
            todo.push(Json::Str(p.clone()));
        }
    }
    let missing = rows.len() - todo.len();
    host::log(&format!("{} tracks need the CNN key{}", todo.len(),
                       if missing > 0 { format!(" ({missing} more aren't on disk)") } else { String::new() }));
    let int = |n: usize| Json::Int(n as i64);
    if todo.is_empty() {
        return Ok(Json::Object(vec![("analyzed".into(), int(0)), ("errors".into(), int(0)), ("not_on_disk".into(), int(missing))]));
    }
    // no TensorFlow models in these workers, so more of them fit than in `scan`
    let cpus = std::thread::available_parallelism().map_or(4, |n| n.get() as i64);
    let workers = workers.unwrap_or((cpus - 2).max(1)).min(todo.len() as i64).max(1) as usize;
    let t0 = std::time::Instant::now();
    let (mut done, mut errors) = (0usize, 0usize);
    let n = todo.len();
    crate::workers::catch_ctrl_c();
    let finished = crate::workers::imap_unordered("keys", &todo, workers, |r| -> Result<(), Error> {
        done += 1;
        let path = match field(&r, "path") { Some(Json::Str(p)) => p.clone(), _ => String::new() };
        let info = if let Some(Json::Str(e)) = field(&r, "error") {
            errors += 1;
            e.clone()
        } else {
            let s = |k: &str| match field(&r, k) { Some(Json::Str(v)) => v.clone(), _ => String::new() };
            let conf = match field(&r, "cnn_confidence") { Some(Json::Float(f)) => *f, Some(Json::Int(i)) => *i as f64, _ => f64::NAN };
            con.execute("UPDATE tracks SET cnn_key=?, cnn_camelot=?, cnn_confidence=? WHERE path=?",
                        &[Value::Text(s("cnn_key")), Value::Text(s("cnn_camelot")), Value::Real(conf), Value::Text(path.clone())])
                .map_err(sql)?;
            con.commit().map_err(sql)?;
            format!("{:>3} {}", s("cnn_camelot"), library::cues::fixed(conf, 2, false))
        };
        let rate = done as f64 / t0.elapsed().as_secs_f64().max(1e-6);
        let name: String = Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
            .chars().take(50).collect();
        host::log(&format!("[{done}/{n}  ~{} left] {name:<50} {info}", analysis::fmt_time((n - done) as f64 / rate)));
        Ok(())
    })?;
    if !finished {
        host::log(&format!("\nStopped. {done} tracks saved; run the same command to continue."));
    }
    Ok(Json::Object(vec![("analyzed".into(), int(done - errors)), ("errors".into(), int(errors)),
                         ("not_on_disk".into(), int(missing)),
                         ("minutes".into(), Json::Float(analysis::np::py_round(t0.elapsed().as_secs_f64() / 60.0, 1)))]))
}

fn regenre(note: &dyn Fn()) -> R {
    let mut con = db()?;
    let bpm_sql = "COALESCE(traktor_bpm, bpm)";
    let rows = con.query(&format!("SELECT path, {bpm_sql} FROM tracks WHERE type='track' \
                                   AND (error IS NULL OR error LIKE 'tags:%')"), &[]).map_err(sql)?;
    let rules = dj_rules()?;
    let model = my_genre_model()?;
    let mut cache: Option<Con> = None;
    let (mut effnet, mut maest): (Option<Vec<String>>, Option<Vec<String>>) = (None, None);
    let mut genres = std::collections::HashMap::new();
    let (mut paths, mut x): (Vec<String>, Vec<f64>) = (vec![], vec![]);
    for r in &rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        if genres.contains_key(p) {
            continue; // the same row twice: Python reads the cache again and gets the same
        }
        if !Path::new(p).exists() {
            genres.insert(p.clone(), None);
            continue;
        }
        if cache.is_none() {
            let mut c = Con::open(&host::home().join("cache.db")).map_err(sql)?;
            store::ensure_schema(&mut c, CACHE_VERSION).map_err(un)?;
            cache = Some(c);
        }
        let c = cache.as_mut().unwrap();
        // analysis._recover_length (the normal cache: no stretch)
        let mut len = || -> Result<Option<f64>, store::BoxError> { Ok(tags::audio_length(Path::new(p))) };
        let Some((_d, emb, styles)) = store::emb_get(c, p, CACHE_VERSION, &mut len).map_err(un)? else {
            genres.insert(p.clone(), None);
            continue;
        };
        let m = store::maest_get(c, p, CACHE_VERSION, &mut len).map_err(un)?;
        // style_models() raises without every model file; label_scores' lengths must match
        if !library::model_files::tables()[0].iter().all(|(n, _)| host::home().join("models").join(n).exists()) {
            return shape();
        }
        if effnet.is_none() {
            effnet = Some(model_classes("genre_discogs400-discogs-effnet-1.json")?);
        }
        let ev = f32s(&styles)?;
        let ec = effnet.as_ref().unwrap();
        if ev.len() != ec.len() {
            return shape();
        }
        let mv = match &m {
            Some((s, _)) => Some(f32s(s)?),
            None => None,
        };
        if mv.is_some() && maest.is_none() {
            maest = Some(model_classes("discogs-maest-30s-pw-519l-2.json")?);
        }
        let ms = match &mv {
            Some(v) if v.len() == maest.as_ref().unwrap().len() => Some(analysis::Scores { classes: maest.as_ref().unwrap(), values: v }),
            Some(_) => return bad_value(),
            None => None,
        };
        let sc = analysis::label_scores(&analysis::Scores { classes: ec, values: &ev }, ms.as_ref(), MAEST_WEIGHT);
        if analysis::has_nan(&sc) {
            return nan();
        }
        let bpm = match &r[1] {
            Value::Null => None,
            Value::Int(i) => Some(*i as f64),
            Value::Real(f) => Some(*f),
            _ => return bad_value(),
        };
        let g = analysis::dj_genre(&sc, bpm, &rules, 3);
        genres.insert(p.clone(), Some(g.into_iter().map(|g| (Value::Text(g.genre), Value::Real(g.score))).collect()));
        paths.push(p.clone());
        x.extend(f32s(&emb)?);
    }
    // refresh_my_genres' predictions: the same rows, the same cache hits (paths in the query's order)
    let mut fits = None;
    let mode = my_genres_mode(model.as_ref().is_some_and(|m| m.2))?;
    if let Some((m, classes, _)) = &model {
        let order: Vec<&String> = rows.iter().filter_map(|r| match &r[0] { Value::Text(p) => Some(p), _ => None }).collect();
        let w = if paths.is_empty() { 0 } else { x.len() / paths.len() };
        let at: std::collections::HashMap<&str, usize> = paths.iter().enumerate().map(|(i, p)| (p.as_str(), i)).collect();
        let hits: Vec<&String> = order.into_iter().filter(|p| at.contains_key(p.as_str())).collect();
        if !hits.is_empty() {
            let mut xs = Vec::with_capacity(hits.len() * w);
            for p in &hits {
                let i = at[p.as_str()];
                xs.extend_from_slice(&x[i * w..(i + 1) * w]);
            }
            if xs.iter().any(|v| !v.is_finite()) {
                return bad_value(); // sklearn's check_array raises
            }
            fits = Some(genre_fits(m, classes, &xs, &hits)?);
        }
    }
    note();
    let cp: *mut Con = &mut con;
    let mut memo = Memo { genres, fits, mode, con: cp };
    let out = library::scanloop::regenre(unsafe { &mut *cp }, &mut memo, bpm_sql)?;
    print_json(&out);
    say_if_nothing(&out, false);
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- mixes ------------------------------------------------------------------------------------------------------

/// Python's str.lower: each character's full lower case on its own (no final-sigma context, as Rust's str method).
fn py_lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

fn value_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Int(i) => Json::Int(*i),
        Value::Real(f) => Json::Float(*f),
        Value::Text(s) => Json::Str(s.clone()),
        Value::Blob(_) => Json::Null,
    }
}

/// web.played_tracks as mixreport.report's callback gives it: [[n, {"hype", "colour"}], ...] in dict order.
/// `rows`: the library's (path, lower artist, lower title, hype, traktor_color, color), None without collection.db.
fn played(rows: &Option<Vec<Vec<Value>>>, tracks: &Json) -> Result<Json, String> {
    let Some(rows) = rows else { return Ok(Json::List(vec![])) };
    fn text(v: &Value) -> Option<&str> { if let Value::Text(s) = v { Some(s.as_str()) } else { None } }
    let mut by_path = std::collections::HashMap::new();
    let mut by_name = std::collections::HashMap::new();
    for r in rows {
        if r.iter().any(|v| matches!(v, Value::Blob(_))) || r.len() != 6 {
            return Err("blob".into());
        }
        if let Some(p) = text(&r[0]) { by_path.insert(p.to_string(), r); }
        by_name.insert((text(&r[1]).unwrap_or("").to_string(), text(&r[2]).unwrap_or("").to_string()), r);
    }
    let Json::List(ts) = tracks else { return Err("tracks".into()) };
    let s = |t: &Json, k: &str| -> Result<String, String> {
        match field(t, k) {
            None | Some(Json::Null) => Ok(String::new()),
            Some(Json::Str(x)) => Ok(x.clone()),
            Some(v) if !v.truthy() => Ok(String::new()),
            _ => Err("not a string".into()),
        }
    };
    let mut out: Vec<(Json, Json)> = vec![];
    for t in ts {
        if !matches!(t, Json::Object(_)) { return Err("track".into()); }
        let p = s(t, "path")?;
        let r = by_path.get(&p).copied().or_else(|| {
            let a = s(t, "artist").ok()?;
            let ti = s(t, "title").ok()?;
            by_name.get(&(py_lower(&a), py_lower(&ti))).copied()
        });
        let Some(r) = r else { continue };
        let tc = text(&r[4]).filter(|x| !x.is_empty());
        let c = text(&r[5]).filter(|x| !x.is_empty());
        if r[3] != Value::Null || tc.is_some() || c.is_some() {
            if !matches!(&r[4], Value::Null | Value::Text(_)) || !matches!(&r[5], Value::Null | Value::Text(_)) {
                return Err("colour type".into());
            }
            let n = field(t, "n").ok_or("KeyError: 'n'")?;
            if !matches!(n, Json::Int(_) | Json::Str(_)) { return Err("n".into()); }
            let colour = value_json(if tc.is_some() { &r[4] } else { &r[5] });
            let l = Json::Object(vec![("hype".into(), value_json(&r[3])), ("colour".into(), colour)]);
            match out.iter_mut().find(|(k, _)| k == n) {
                Some(e) => e.1 = l,
                None => out.push((n.clone(), l)),
            }
        }
    }
    Ok(Json::List(out.into_iter().map(|(n, l)| Json::List(vec![n, l])).collect()))
}

/// `mixes`: mixreport.report on the logs folders, as JSON or mixreport.text. Any error hands off (Python raises).
fn mixes(ns: &Namespace) -> R {
    let mut dirs = vec![];
    for d in strings(ns, "logs") {
        // Path(d).expanduser(): the first part through os.path.expanduser; still "~…" is a RuntimeError
        let d = if WIN {
            // pathlib's Windows expanduser: the first part ("~" or "~name") through ntpath's, "/" read as "\\"
            let s = library::pathpy::path_str(&d, true)?;
            let e = if s.starts_with('~') { library::pathpy::expanduser(&s, true)? } else { s };
            if e.starts_with('~') {
                return Err(Error::Py("RuntimeError: Could not determine home directory.".into()));
            }
            e
        } else { d };
        let d = match d.strip_prefix('~').map(|_| d.split_once('/').unwrap_or((&d, ""))) {
            Some((first, rest)) => {
                let h = library::pathpy::expanduser(first, false)?;
                if h.starts_with('~') {
                    return Err(Error::Py("RuntimeError: Could not determine home directory.".into()));
                }
                format!("{}/{rest}", h.trim_end_matches('/'))
            }
            None => d,
        };
        let d = PathBuf::from(crate::py_path(&d));
        // Path.resolve(): links followed where the folder exists, otherwise the plain absolute path
        let d = library::pathpy::canonical(&d).unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join(&d));
        dirs.push(d.to_string_lossy().into_owned());
    }
    if dirs.is_empty() {
        dirs.push(host::project().join("logs").to_string_lossy().into_owned());
    }
    let db = db_path();
    let rows = if db.exists() {
        let mut con = Con::open(&db).map_err(sql)?;
        Some(con.query("SELECT path, lower(coalesce(artist, '')), lower(coalesce(title, '')), hype, traktor_color, \
                        color FROM tracks", &[]).map_err(sql)?)
    } else { None };
    let moods: Vec<String> = library::model_files::MOODS.iter().map(|s| s.to_string()).collect();
    let mut cb = |t: &Json| played(&rows, t);
    let r = library::mixtools::report(&dirs, Some(&db.to_string_lossy()), &moods, &mut cb).map_err(un)?;
    if truthy(ns, "json") {
        print_json(&r);
    } else {
        println!("{}", library::mixtools::text(&r).map_err(un)?);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- hype -------------------------------------------------------------------------------------------------------

struct HypeCx {
    cache: colors::Cache,
}

impl HypeCx {
    /// analysis's cache as it stands: the view's (its version, and lengths recovered through STRETCH) once
    /// use_view switched to it
    fn new() -> HypeCx {
        let cache = match VIEW.get() {
            Some(&bpm) => colors::Cache::view(bpm, library::mixes::view_stretch(&view_home(bpm).join("collection.db"), bpm)),
            None => colors::Cache::normal(),
        };
        HypeCx { cache }
    }
}

impl library::hype::HypeHooks for HypeCx {
    fn classes(&mut self) -> Result<Vec<String>, Error> {
        model_classes("genre_discogs400-discogs-effnet-1.json")
    }

    fn acts(&mut self, path: &str) -> Result<Option<Vec<f32>>, Error> {
        Ok(self.cache.emb(path)?.map(|(_, styles)| styles)) // cache_get's style activations; never re-analyses
    }

    fn log(&mut self, m: &str) {
        host::log(m);
    }
}

/// hype.compute(con) on collection.db.
fn hype_compute(con: &mut Con) -> Result<Vec<(String, i64)>, Error> {
    library::hype::compute(con, &mut HypeCx::new(), &db_path().to_string_lossy())
}

/// What hype._traktor_info keeps per path: stars, plays, colour.
struct TkInfo {
    stars: Option<i64>,
    plays: i64,
    colour: Option<String>,
}

fn nml_int(v: Option<&str>) -> Result<i64, Error> {
    match v.filter(|s| !s.is_empty()) {
        None => Ok(0),
        Some(s) => library::py::int(s).filter(|n| n.abs() < 1 << 62).map(|n| n as i64).map_or_else(bad_value, Ok),
    }
}

/// `int(s)` of an `s.isdigit()` text: its value (capped past u64), or None where int() raises (a digit that isn't
/// decimal, like ²).
fn py_int_digits(s: &str) -> Option<u64> {
    s.chars().try_fold(0u64, |n, c| library::py::decimal(c).map(|d| n.saturating_mul(10).saturating_add(d as u64)))
}

/// hype._traktor_info(nml) for Traktor (Rekordbox was handed off before): an unreadable collection is no info.
fn hype_traktor_info(nml: Option<&str>) -> Result<std::collections::HashMap<String, TkInfo>, Error> {
    use library::xml;
    if tk::app()? == "rekordbox" {
        return rbsync::info();
    }
    let mut out = std::collections::HashMap::new();
    let path = match tk::find_collection(nml) {
        Ok(p) => p,
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => return Ok(out),
        Err(Error::Io(_)) => return Ok(out),
        Err(e) => return Err(e),
    };
    let Ok(bytes) = std::fs::read(&path) else { return Ok(out) };
    let d = match xml::parse(&bytes) {
        Ok(d) => d,
        Err(xml::XmlError::Parse(_)) => return Ok(out),
        Err(xml::XmlError::Unsupported(m)) => return Err(Error::Unsupported(m)),
    };
    let Some(c) = d.find(d.root, "COLLECTION") else { return bad_value() }; // Python: None.iter raises
    for e in d.iter(c, "ENTRY") {
        let (Some(loc), Some(info)) = (d.find(e, "LOCATION"), d.find(e, "INFO")) else { continue };
        let info = &d.els[info];
        let stars = match nml_int(info.get("RANKING"))? {
            51 => Some(1), 102 => Some(2), 153 => Some(3), 204 => Some(4), 255 => Some(5),
            _ => None,
        };
        let plays = nml_int(info.get("PLAYCOUNT"))?;
        let colour = match info.get("COLOR").filter(|s| !s.is_empty()) {
            None => None,
            Some(s) if library::py::isdigit(s) => match py_int_digits(s) {
                Some(n @ 1..=7) => Some(COLOR_NAMES[n as usize - 1].to_string()),
                Some(_) => None,
                // isdigit takes ² and other non-decimal digits; int() then raises
                None => return Err(Error::Py(format!("ValueError: invalid literal for int() with base 10: {}", crate::web::py_repr(s)))),
            },
            Some(_) => None,
        };
        for p in library::traktor::location_paths(&d.els[loc].attrs) {
            out.insert(p, TkInfo { stars, plays, colour: colour.clone() });
        }
    }
    Ok(out)
}

fn opt_f(ns: &Namespace, k: &str) -> Result<Option<f64>, Error> {
    match get(ns, k) {
        Json::Null => Ok(None),
        Json::Int(i) => Ok(Some(*i as f64)),
        Json::Float(f) => Ok(Some(*f)),
        _ => bad_value(),
    }
}

fn vtext(v: &Value) -> Option<&str> {
    match v {
        Value::Text(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

fn vnum(v: &Value) -> Result<Option<f64>, Error> {
    match v {
        Value::Null => Ok(None),
        Value::Int(i) => Ok(Some(*i as f64)),
        Value::Real(f) => Ok(Some(*f)),
        _ => bad_value(),
    }
}

/// hype.find(nml, ...): the scored tracks with the filters, as its dict.
fn hype_find(ns: &Namespace, con: &mut Con) -> Result<Json, Error> {
    let a = HypeArgs {
        nml: match get(ns, "nml") { Json::Str(s) => Some(s.clone()), _ => None },
        least: truthy(ns, "least"),
        colour: match get(ns, "colour") { Json::Str(s) if !s.is_empty() => Some(s.clone()), _ => None },
        bpm: opt_f(ns, "bpm")?,
        tol: opt_f(ns, "bpm_tolerance")?.unwrap_or(4.0),
        key: match get(ns, "key") { Json::Str(s) if !s.is_empty() => Some(s.clone()), _ => None },
        gems: truthy(ns, "gems"),
        limit: match get(ns, "limit") { Json::Int(i) => *i, _ => return internal() },
    };
    hype_find_with(con, &a, true, None)
}

/// hype.find's arguments.
pub(crate) struct HypeArgs {
    pub nml: Option<String>,
    pub least: bool,
    pub colour: Option<String>,
    pub bpm: Option<f64>,
    pub tol: f64,
    pub key: Option<String>,
    pub gems: bool,
    pub limit: i64,
}

/// hype.find(..., rescore, colours): rescore=False reads the stored hype; colours (the web page's, per library)
/// stand before Traktor's.
fn hype_find_with(con: &mut Con, a: &HypeArgs, rescore: bool, colours: Option<&HashMap<String, String>>) -> Result<Json, Error> {
    let (nml, least, colour, tol, key, gems, limit) = (a.nml.as_deref(), a.least, a.colour.clone(), a.tol, a.key.clone(), a.gems, a.limit);
    let bpm = a.bpm.filter(|b| *b != 0.0);
    let hype = if rescore { hype_compute(con)? } else {
        let mut out = vec![];
        for r in con.query("SELECT path, hype FROM tracks WHERE hype IS NOT NULL", &[]).map_err(sql)? {
            let (Value::Text(p), Value::Int(h)) = (&r[0], &r[1]) else { return bad_value() };
            out.push((p.clone(), *h));
        }
        out
    };
    let tkinfo = hype_traktor_info(nml)?;
    let rows = con.query("SELECT path, artist, title, filename, COALESCE(traktor_bpm, bpm) AS bpm, \
        COALESCE(traktor_camelot, cnn_camelot, camelot) AS camelot, traktor_color, color FROM tracks WHERE hype IS NOT NULL", &[]).map_err(sql)?;
    let mut by: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
    for r in rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        by.insert(p.clone(), r);
    }
    let keys = match &key { Some(k) => Some(colledit::camelot_neighbors(k)?), None => None };
    let want = colour.as_deref().map(|c| py_lower(library::py::strip(c)));
    struct Pick { hype: i64, stars: Option<i64>, plays: Option<i64>, json: Json }
    let mut picked = vec![];
    for (p, h) in &hype {
        let Some(r) = by.get(p) else { return bad_value() }; // Python: KeyError
        let t = tkinfo.get(p);
        let mine = match colours {
            Some(c) => c.get(p).cloned(),
            None => t.and_then(|t| t.colour.clone()).or_else(|| vtext(&r[6]).map(String::from)),
        };
        let col = mine.clone().or_else(|| vtext(&r[7]).map(String::from));
        if let Some(w) = &want
            && py_lower(col.as_deref().unwrap_or("")) != *w
        {
            continue;
        }
        let rb = vnum(&r[4])?;
        if let Some(b) = bpm
            && !rb.is_some_and(|x| x != 0.0 && (x - b).abs() <= b * tol / 100.0)
        {
            continue;
        }
        if let Some(ks) = &keys
            && !matches!(&r[5], Value::Text(c) if ks.contains(c))
        {
            continue;
        }
        let stars = t.and_then(|t| t.stars);
        let plays = t.map(|t| t.plays);
        if gems && !(*h >= 8 && (stars.unwrap_or(0) <= 4 || plays.unwrap_or(0) <= 1)) {
            continue;
        }
        let title = if vtext(&r[2]).is_some() || !matches!(r[2], Value::Null | Value::Text(_)) { &r[2] } else { &r[3] };
        let oj = |v: Option<i64>| v.map_or(Json::Null, Json::Int);
        let json = Json::Object(vec![
            ("hype".into(), Json::Int(*h)), ("artist".into(), value_json(&r[1])), ("title".into(), value_json(title)),
            ("bpm".into(), oj(analysis::round_bpm(rb))), ("camelot".into(), value_json(&r[5])),
            ("colour".into(), col.map_or(Json::Null, Json::Str)), ("colour_is_yours".into(), Json::Bool(mine.is_some())),
            ("stars".into(), oj(stars)), ("plays".into(), oj(plays)), ("path".into(), Json::Str(p.clone())),
        ]);
        picked.push(Pick { hype: *h, stars, plays, json });
    }
    if gems {
        picked.sort_by_key(|d| (-d.hype, d.stars.unwrap_or(0), d.plays.unwrap_or(0)));
    } else if least {
        picked.sort_by_key(|d| (d.hype, -d.stars.unwrap_or(0)));
    } else {
        picked.sort_by_key(|d| (-d.hype, -d.stars.unwrap_or(0)));
    }
    let n = picked.len() as i64;
    let end = if limit < 0 { (n + limit).max(0) } else { limit.min(n) } as usize;
    let mut filters = vec![];
    if let Some(c) = &colour {
        filters.push(format!("colour {c}"));
    }
    if let Some(b) = bpm {
        filters.push(format!("BPM {} ±{}%", library::tempo::fmt_g(b), library::tempo::fmt_g(tol)));
    }
    if let Some(ks) = &keys {
        filters.push(format!("Camelot {}", ks.join(", ")));
    }
    if gems {
        filters.push("gems: hype 8+ but 4 stars or fewer, or played at most once".into());
    }
    if filters.is_empty() {
        filters.push("none".into());
    }
    Ok(Json::Object(vec![
        ("scored".into(), Json::Int(hype.len() as i64)), ("matches".into(), Json::Int(n)),
        ("showing".into(), Json::Int(limit.min(n))),
        ("order".into(), Json::Str(if least { "least hype first" } else { "most hype first" }.into())),
        ("filters".into(), Json::List(filters.into_iter().map(Json::Str).collect())),
        ("tracks".into(), Json::List(picked.into_iter().take(end).map(|p| p.json).collect())),
    ]))
}

/// Python's str() of a value find puts in its dict.
fn jtext(v: Option<&Json>) -> String {
    match v {
        None | Some(Json::Null) => "None".into(),
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Int(i)) => i.to_string(),
        Some(Json::Bool(b)) => (if *b { "True" } else { "False" }).into(),
        Some(j) => pyjson::dumps(j),
    }
}

fn jtruthy(v: Option<&Json>) -> bool {
    v.is_some_and(|v| v.truthy())
}

/// hype.find_text(d).
fn hype_text(d: &Json) -> String {
    let filters: Vec<String> = match jget(d, "filters") { Some(Json::List(l)) => l.iter().map(|f| jtext(Some(f))).collect(), _ => vec![] };
    let mut out = vec![format!("{} of {} tracks match ({}); {}", jtext(jget(d, "matches")), jtext(jget(d, "scored")),
                               filters.join(", "), jtext(jget(d, "order"))), String::new()];
    out.push(format!("  {:>4}  {:5} {:>5}  {:8} {:>5} {:>4}  track", "hype", "stars", "plays", "colour", "bpm", "key"));
    if let Some(Json::List(ts)) = jget(d, "tracks") {
        for t in ts {
            let stars = match jget(t, "stars") { Some(Json::Int(n)) if *n > 0 => "★".repeat(*n as usize), _ => "-".into() };
            let colour = jget(t, "colour");
            let col = if jtruthy(colour) { jtext(colour) } else { "-".into() }
                + if jtruthy(jget(t, "colour_is_yours")) || !jtruthy(colour) { "" } else { "?" };
            let name = if jtruthy(jget(t, "artist")) {
                format!("{} - {}", jtext(jget(t, "artist")), jtext(jget(t, "title")))
            } else {
                jtext(jget(t, "title"))
            };
            let plays = match jget(t, "plays") { None | Some(Json::Null) => "-".into(), p => jtext(p) };
            let or_dash = |k: &str| if jtruthy(jget(t, k)) { jtext(jget(t, k)) } else { "-".into() };
            out.push(format!("  {:>4}  {:5} {:>5}  {:8} {:>5} {:>4}  {}", jtext(jget(t, "hype")), stars, plays, col,
                             or_dash("bpm"), or_dash("camelot"), name.chars().take(70).collect::<String>()));
        }
    }
    out.extend([String::new(), "hype: 10 = more hype than 90% of your tracks. colour '?' = predicted, not set by you.".into()]);
    out.join("\n")
}

/// traktor.write_hype(hype, nml, ...): its checks (before anything is scored: a hand-off there writes nothing),
/// then the pass and _save. `score`: None for {} (remove, comment2_only), else compute's.
fn hype_write(con: &mut Con, nml: Option<&str>, dry: bool, remove: bool, comment2_only: bool, force: bool, score: bool) -> Result<Json, Error> {
    // Python scores first, then write_hype's checks in its order (check_closed may ask in the terminal)
    let hype: std::collections::HashMap<String, i64> = if score { hype_compute(con)?.into_iter().collect() } else { Default::default() };
    let checks = (|| -> Result<(PathBuf, Option<String>, String), Error> {
        let path = tk::find_collection(nml)?;
        tk::refuse_if_tempo_view(&path)?;
        tk::check_closed(dry, "these changes")?;
        let mut warn = None;
        if !comment2_only && tag_writing_on(&path)? {
            let w = "Traktor is set to write tags to your files (Preferences → File Management), so it would write 'Hype NN' \
                     into your files' comment tags. Turn that off first, or pass --force.";
            if !dry && !force {
                return tk::exit(w);
            }
            warn = Some(w.to_string());
        }
        let text = library::traktor::read_text(&path)?;
        Ok((path, warn, text))
    })();
    let (path, warn, text) = checks?;
    let pass = library::write::write_hype(&text, &hype, remove, comment2_only)?;
    let Some(new) = pass.text else {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    };
    let mut stats = vec![("collection".to_string(), Json::Str(path.display().to_string()))];
    for (k, v) in ["comment_updated", "already_up_to_date", "kept_your_text", "moved_out_of_comment2", "restamped",
                   "skipped_file_tags_changed"].iter().zip(pass.counts) {
        stats.push((k.to_string(), Json::Int(v as i64)));
    }
    let strs = |v: Vec<String>| Json::List(v.into_iter().map(Json::Str).collect());
    stats.push(("examples".into(), strs(pass.examples)));
    if !pass.skipped.is_empty() {
        stats.push(("skipped_examples".into(), strs(pass.skipped)));
        stats.push(("skipped_why".into(), Json::Str("These files' tags (title, artist, album or comment) were edited since Traktor read \
            them. Open Traktor, load them or run Check Consistency so it reads the new tags, quit, and run this again.".into())));
    }
    if let Some(w) = warn {
        stats.push(("warning".into(), Json::Str(w)));
    }
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    Ok(Json::Object(stats))
}

/// `hype`: find and its table (or JSON), or --traktor (hype.to_traktor).
fn hype(ns: &Namespace, note: &dyn Fn()) -> R {
    note();
    let mut con = db()?;
    if !truthy(ns, "traktor") {
        let out = hype_find(ns, &mut con)?;
        if truthy(ns, "json") {
            print_json(&out);
        } else {
            println!("{}", hype_text(&out));
        }
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let nml = match get(ns, "nml") { Json::Str(s) => Some(s.clone()), _ => None };
    let (dry, remove, c2, force) = (truthy(ns, "dry_run"), truthy(ns, "remove"), truthy(ns, "clean_comment2"), truthy(ns, "force"));
    let mut out = if tk::app()? == "rekordbox" {
        let hype: std::collections::HashMap<String, i64> = if c2 || remove { Default::default() } else { hype_compute(&mut con)?.into_iter().collect() };
        Json::Object(rbsync::write_hype(&hype, dry, remove && !c2, c2)?)
    } else if c2 {
        hype_write(&mut con, nml.as_deref(), dry, false, true, false, false)?
    } else {
        hype_write(&mut con, nml.as_deref(), dry, remove, false, force, !remove)?
    };
    if !c2 {
        if !remove {
            let csv = library::collection::export_csv_text(&mut con)?;
            let path = host::home().join("collection.csv");
            std::fs::write(&path, csv)?;
            host::log(&format!("Spreadsheet: {}", path.display()));
        }
        if let Json::Object(o) = &mut out {
            o.push(("undo".into(), Json::Str("uv run dj-track-analyzer traktor --undo   (or: uv run dj-track-analyzer hype --traktor --remove)".into())));
        }
    }
    print_json(&out);
    say_if_nothing(&out, dry);
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- set ----------------------------------------------------------------------------------------------------------

use library::setplan::{self as sp, Track as SpTrack};
use std::collections::HashMap;

#[path = "rbsync.rs"]
mod rbsync;

#[path = "grids.rs"]
mod grids;

#[path = "bundle.rs"]
pub(crate) mod bundle;

#[path = "parts.rs"]
mod parts;

#[path = "cues.rs"]
mod cues;

#[path = "colors.rs"]
mod colors;

#[path = "genretrain.rs"]
mod genretrain;

#[path = "clips.rs"]
pub(crate) mod clips;

#[path = "webread.rs"]
pub(crate) mod webread;
#[path = "webwrite.rs"]
pub(crate) mod webwrite;
#[path = "webmedia.rs"]
pub(crate) mod webmedia;
#[path = "webjobs.rs"]
pub(crate) mod webjobs;
#[path = "appcmds.rs"]
pub(crate) mod appcmds;
#[path = "zipread.rs"]
pub(crate) mod zipread;
#[path = "tflib.rs"]
pub(crate) mod tflib;

#[path = "scanhost.rs"]
pub(crate) mod scanhost;

#[path = "tempscan.rs"]
pub(crate) mod tempscan;

#[path = "lexicon.rs"]
mod lexicon;

#[cfg(feature = "tf")]
#[path = "analyze.rs"]
mod analyze;
#[cfg(feature = "tf")]
pub(crate) use analyze::deep_job;

#[cfg(feature = "tf")]
#[path = "mix.rs"]
mod mix;

/// collection.main_scan: the --write-tags fields, the folders or --traktor, then collection.scan and its JSON.
#[cfg(feature = "tf")]
fn scan_cmd(ns: &Namespace, note: &dyn Fn()) -> R {
    let wt = match get(ns, "write_tags") { Json::Str(s) => s.clone(), _ => String::new() };
    let fields = if wt.is_empty() { vec![] } else {
        match library::scanloop::scan_fields(&wt) {
            Ok(f) => f,
            Err(e) if system_exit(&e).is_some() => {
                note();
                return Err(e);
            }
            Err(_) => return bad_value(),
        }
    };
    let folders = strings(ns, "folders");
    let use_traktor = truthy(ns, "traktor");
    if folders.is_empty() && !use_traktor {
        note();
        return Err(Error::Py("SystemExit: Tell scan what to analyze: one or more folders, and/or --traktor for every track \
                              in your Traktor collection.\n  uv run dj-track-analyzer scan ~/Music/Collection\n  \
                              uv run dj-track-analyzer scan --traktor".into()));
    }
    if !models_present() {
        note();
        return Err(Error::Py("SystemExit: Style models missing. Run `uv run dj-track-analyzer setup` first.".into()));
    }
    let workers = match get(ns, "workers") { Json::Null => None, Json::Int(i) => Some(*i), _ => return internal() };
    let exclude = strings(ns, "exclude");
    let nml = match get(ns, "nml") { Json::Str(s) => Some(s.clone()), _ => None };
    let csv = match get(ns, "csv") {
        Json::Str(s) if !s.is_empty() => PathBuf::from(crate::py_path(s)),
        _ => host::home().join("collection.csv"),
    };
    let exts: Vec<String> = { let mut e: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect(); e.sort(); e };
    // what the scan reads, before it writes anything: a name Rust can't take, my genres' model, the DJ apps
    if !folders.is_empty() {
        library::collection::find_audio_os(&folders, &exts, cfg!(target_os = "macos"), cfg!(windows))?;
    }
    my_genre_model()?;
    let mut con = db()?;
    let read = scanhost::reads(&mut con, nml.as_deref(), use_traktor, truthy(ns, "include_recordings"))?;
    note();
    if analyze::use_maest() && !["discogs-maest-30s-pw-519l-2.pb", "discogs-maest-30s-pw-519l-2.json"].iter()
        .all(|f| host::home().join("models").join(f).exists()) {
        host::log("MAEST isn't downloaded, so genres will use the EffNet model only (less accurate). \
                   Run `uv run dj-track-analyzer setup` to add it, or set TRACK_ANALYZER_MAEST=0 to silence this.");
    }
    crate::workers::catch_ctrl_c();
    written(|| {
        let names: Vec<String> = COLOR_NAMES.iter().map(|s| s.to_string()).collect();
        let native_db = db_path().to_string_lossy().to_string();
        let platform = std::env::consts::OS.replace("macos", "darwin");
        let o = library::scanloop::ScanOpts {
            roots: &folders, workers, rescan: truthy(ns, "rescan"), tag_fields: &fields, use_traktor, exclude: &exclude,
            include_recordings: truthy(ns, "include_recordings"), exts: &exts, native_db: &native_db, color_names: &names,
            platform: &platform, cpu_count: std::thread::available_parallelism().ok().map(|n| n.get() as i64),
        };
        let cp: *mut Con = &mut con;
        let mut h = scanhost::Hooks::new(cp, read, Some(csv), true);
        let out = with_cx(|cx| library::scanloop::scan(unsafe { &mut *cp }, cx, &mut h, &o))?;
        print_json(&out);
        Ok(())
    })
}

/// An exception Python leaves uncaught: its traceback's last line on stderr, exit code 1.
#[cfg(feature = "tf")]
fn uncaught(line: &str) -> R {
    host::log(line);
    Ok(Done::Code(ExitCode::from(1)))
}

/// cli.main's `analyze` branch: a track, or a mix with its steps after the timeline (mix.rs), its tracklist read
/// first (Traktor's history, or Rekordbox's History playlists with Rekordbox chosen).
#[cfg(feature = "tf")]
fn analyze_cmd(ns: &Namespace, note: &dyn Fn()) -> R {
    let chapters = *get(ns, "chapters") == Json::Bool(true);
    let history = match get(ns, "tracklist") { Json::Null => None, Json::Str(h) => Some(h.clone()), _ => return internal() };
    if chapters && history.is_none() {
        return Err(Error::Py("SystemExit: --chapters needs --tracklist (the chapters are the tracks you played)".into()));
    }
    if chapters && *get(ns, "offset") == Json::Null {
        return Err(Error::Py("SystemExit: --chapters needs --offset: how many seconds into the finished video the first \
                              track starts (check it in your video editor), e.g. --offset 0:14".into()));
    }
    let file = text(ns, "file").to_string();
    let num = |k: &str| match get(ns, k) { Json::Int(i) => Ok(*i as f64), Json::Float(f) => Ok(*f), _ => internal() };
    let highlights = match get(ns, "highlights") { Json::Int(i) => *i, _ => return internal() };
    let (clip_seconds, clip_mood) = (num("clip_length")?, num("clip_mood")?);
    let near_db = match get(ns, "standalone_style") { Json::Str(st) if st == "clean" => 6.0, Json::Str(st) if st == "blend" => 12.0, _ => return internal() };
    let start_text = match get(ns, "start") { Json::Str(st) => Some(st.clone()), Json::Null => None, _ => return internal() };
    note();
    // --offset read before the analysis, so a typo stops at once rather than after it (docs/notes/bugs.md)
    let offset = match get(ns, "offset") {
        Json::Null => None,
        Json::Str(o) => match library::mixes::parse_offset(Some(o)) {
            Ok(v) => Some(v),
            Err(e) if e == "SystemExit" => {
                return Err(Error::Py(format!("SystemExit: --offset takes seconds (14) or m:ss (0:14), not {}", crate::web::py_repr(o))));
            }
            Err(_) => return bad_value(),
        },
        _ => return bad_value(),
    };
    let p = match crate::media::resolve_audio(&file) {
        Ok(p) => p,
        Err(e) => return uncaught(&e), // Python's traceback ends with this line
    };
    let (mut tracklist, mut skipped) = (None, None);
    if let Some(h) = &history {
        match mix::prepare(&p, h, start_text.as_deref())? {
            Ok(tl) => tracklist = Some(tl),
            Err(nh) => {
                if chapters || h != "auto" { // the chapters need it; a file given has to work
                    return Err(Error::Py(format!("SystemExit: {}", nh.msg)));
                }
                host::log(&format!("No tracklist check: {}", nh.msg));
                skipped = Some(nh.skipped());
            }
        }
    }
    let segments = match get(ns, "segments") { Json::Null => None, j => Some(jnum(j).map_or_else(bad_value, Ok)?) };
    let mut result = match stand_in(&file) {
        Some(r) => r,
        None => {
            let a = analyze::Analyzer::new()?;
            match a.analyze(&file, segments, true, None, true)? {
                Ok(analyze::Analysed::Done(r)) => r,
                Ok(analyze::Analysed::Mix(mx)) => {
                    let t0 = mx.t0;
                    let say = move |m: &str| host::log(&format!("[{:5.1}s] {m}", library::scanloop::now() - t0));
                    let args = mix::Args { tracklist, highlights, clip_seconds, clip_mood, standalone: !truthy(ns, "no_standalone"), separate: truthy(ns, "standalone_separate"),
                                           multi: !truthy(ns, "standalone_pairs_only"), solo: !truthy(ns, "no_solo_rework"), near_db };
                    mix::steps(&a, *mx, &args, &say)?
                }
                Err(analyze::Raised(t, m)) => return uncaught(&format!("{t}: {m}")),
            }
        }
    };
    let is_mix = matches!(&result, Json::Object(o) if o.iter().any(|(k, v)| k == "type" && *v == Json::Str("dj_mix".into())));
    if let (true, Json::Object(o)) = (is_mix, &mut result) {
        for (k, v) in skipped.into_iter().flatten() {
            match o.iter_mut().find(|(x, _)| *x == k) { Some(e) => e.1 = v, None => o.push((k, v)) }
        }
        if chapters {
            let ch = mix::chapters(o, offset.unwrap_or(0.0))?;
            o.push(("chapters".into(), Json::List(ch.into_iter().map(Json::Str).collect())));
            // the same list counted from the audio's start (no --offset), for SoundCloud
            let sc = mix::chapters(o, 0.0)?;
            o.push(("soundcloud".into(), Json::List(sc.into_iter().map(Json::Str).collect())));
        }
        mix::describe_highlights(o, offset)?;
    }
    let text_out = pyjson::dumps_indent(&result, false);
    match get(ns, "out") {
        Json::Str(o) => {
            let out = PathBuf::from(crate::py_path(o));
            let name = out.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d)?; // a new folder is made, not a crash (docs/notes/bugs.md)
            }
            let tmp = out.with_file_name(format!(".{name}.part")); // a run that fails or is stopped leaves the old file alone
            std::fs::write(&tmp, format!("{text_out}\n"))?;
            std::fs::rename(&tmp, &out)?;
            host::log(&format!("Saved: {o}"));
        }
        _ => println!("{text_out}"),
    }
    if let (true, Json::Object(o)) = (is_mix, &result) && !truthy(ns, "json_only") {
        let _ = std::io::Write::flush(&mut std::io::stdout());
        host::log(&format!("\n{}", mix::summary(o)?));
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// A `cues scan` worker's job (DJTA_WORKER=cues).
pub fn cues_job(j: &Json) -> Json {
    cues::job(j)
}

/// A `grids check` worker's job (DJTA_WORKER=grids).
pub fn grids_job(j: &Json) -> Json {
    grids::job(j)
}

fn opt_str(ns: &Namespace, k: &str) -> Result<Option<String>, Error> {
    match get(ns, k) {
        Json::Null => Ok(None),
        Json::Str(s) if s.is_empty() => Ok(None),
        Json::Str(s) => Ok(Some(s.clone())),
        _ => bad_value(),
    }
}

fn vstr(v: &Value) -> Result<Option<String>, Error> {
    match v {
        Value::Null => Ok(None),
        Value::Text(s) => Ok(Some(s.clone())),
        _ => bad_value(),
    }
}

fn nfc(p: &str) -> Result<String, Error> {
    library::collection::nfc(p, cfg!(target_os = "macos"), cfg!(windows))
}

/// _view_rows(bpm): colour, hype and stretch ratio per path in the tempo view.
#[allow(clippy::type_complexity)]
fn set_view_rows(bpm: f64) -> Result<(HashMap<String, f64>, HashMap<String, Value>, HashMap<String, f64>), Error> {
    let g = library::tempo::fmt_g(bpm);
    let path = host::home().join(format!("at-{g}")).join("collection.db");
    if !path.exists() {
        return tk::exit(format!("No {g} BPM tempo view yet. Make one with: uv run dj-track-analyzer tempo scan --bpm {g}\
            \n  (or plan without --tempo: colours and hype at each track's own tempo)"));
    }
    let mut con = Con::open(&path).map_err(sql)?;
    // tempo.view_colours(con)
    let base = db_path();
    if !base.exists() {
        return tk::exit("Nothing scanned yet. Run `uv run dj-track-analyzer scan --traktor` first.");
    }
    let mut yours_db: HashMap<String, String> = HashMap::new();
    for r in Con::open(&base).map_err(sql)?.query("SELECT path, traktor_color FROM tracks WHERE traktor_color IS NOT NULL", &[]).map_err(sql)? {
        let (Value::Text(p), Value::Text(c)) = (&r[0], &r[1]) else { return bad_value() };
        yours_db.insert(p.clone(), c.clone());
    }
    let held: std::collections::HashSet<String> = {
        let mut h = hold_db()?;
        colledit::held(&mut h, "colour")?.into_iter().filter_map(|v| if let Value::Text(s) = v { Some(s) } else { None }).collect()
    };
    let mut yours: HashMap<String, String> = HashMap::new();
    for r in con.query("SELECT path, color_position, native_color_position FROM tracks", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let Some(y) = yours_db.get(p) else { continue };
        let at = if held.contains(p) {
            None
        } else {
            library::tempo::shifted_colour(library::tempo::colour_index(Some(y)), vnum(&r[1])?, vnum(&r[2])?).map_err(|e| Error::Py(format!("ValueError: {e}")))?
        };
        yours.insert(p.clone(), at.map_or(y.clone(), |a| COLOR_NAMES[a as usize - 1].to_string()));
    }
    let (mut colour, mut hype, mut ratio) = (HashMap::new(), HashMap::new(), HashMap::new());
    for r in con.query("SELECT path, color_position, hype, source_bpm FROM tracks WHERE type='track'", &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let c = match sp::colour_of(yours.get(p).map(String::as_str)) { Some(c) => Some(c as f64), None => vnum(&r[1])? };
        if let Some(c) = c {
            colour.insert(p.clone(), c);
        }
        if !matches!(r[2], Value::Null) {
            hype.insert(p.clone(), r[2].clone());
        }
        if let Some(s) = vnum(&r[3])?.filter(|s| *s != 0.0) {
            ratio.insert(p.clone(), bpm / s);
        }
    }
    Ok((colour, hype, ratio))
}

/// library(tempo_bpm, nml).
fn set_library(tempo: Option<f64>, nml: Option<&str>) -> Result<Vec<SpTrack>, Error> {
    let base = db_path();
    if !base.exists() {
        return tk::exit("Nothing scanned yet. Run `uv run dj-track-analyzer scan --traktor` first.");
    }
    let rows = Con::open(&base).map_err(sql)?.query(
        "SELECT path, artist, title, filename, COALESCE(traktor_bpm, bpm) AS mix_bpm, \
         COALESCE(traktor_camelot, cnn_camelot, camelot) AS mix_key, traktor_color, color_position, hype, approachability, \
         duration_sec, my_genre, genre, genre_2 FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%')", &[]).map_err(sql)?;
    let view = match tempo { Some(b) => Some(set_view_rows(b)?), None => None };
    let tkinfo = hype_traktor_info(nml)?;
    let mut out = vec![];
    for r in rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let yours = sp::colour_of(match &r[6] { Value::Text(s) => Some(s.as_str()), _ => None });
        let (col, hy) = match &view {
            Some(v) => (v.0.get(p).copied(), v.1.get(p).cloned().unwrap_or(Value::Null)),
            None => (match yours { Some(y) => Some(y as f64), None => vnum(&r[7])? }, r[8].clone()),
        };
        let hy = match hy {
            Value::Null => None,
            Value::Int(i) => Some(i),
            Value::Real(f) if f.is_finite() && f.abs() < 1e15 => Some(f.trunc() as i64),
            _ => return bad_value(),
        };
        let (Some(col), Some(hy)) = (col, hy) else { continue };
        let mut dur = vnum(&r[10])?;
        if let (Some(v), Some(d)) = (&view, dur)
            && d != 0.0
            && let Some(q) = v.2.get(p)
        {
            dur = Some(d / q);
        }
        let t = tkinfo.get(p);
        let artist = vstr(&r[1])?;
        let title = match vstr(&r[2])? { Some(s) if !s.is_empty() => Some(s), _ => vstr(&r[3])? };
        let mut genres = vec![];
        for g in &r[11..14] {
            if let Some(g) = vstr(g)?.filter(|g| !g.is_empty()) {
                genres.push(g);
            }
        }
        let key = sp::artist_key(&py_lower(artist.as_deref().unwrap_or("")));
        out.push(SpTrack {
            path: p.clone(), artist, title, bpm: analysis::round_bpm(vnum(&r[4])?), camelot: vstr(&r[5])?, colour: col,
            colour_is_yours: yours.is_some(), hype: hy, stars: t.and_then(|t| t.stars), seconds: dur, genres, artist_key: key,
            approachability: vnum(&r[9])?,
        });
    }
    Ok(out)
}

/// learned_arc(tracks, nml): (points, sessions).
fn set_learned(tracks: &[SpTrack], nml: Option<&str>) -> Result<(sp::Arc, i64), Error> {
    use library::mixes::{self, HistErr};
    let by: HashMap<&str, usize> = tracks.iter().enumerate().map(|(i, t)| (t.path.as_str(), i)).collect();
    // Rekordbox: rekordbox.histories(), every play public; Traktor: the History folder's .nml files
    let (hist, rb_found, files) = if tk::app()? == "rekordbox" {
        let db = rbsync::find(None)?;
        let Ok(rows) = library::rekordbox::history_rows(&db) else { return bad_value() };
        let Ok(hs) = mixes::rb_histories(&rows, cfg!(windows)) else { return bad_value() };
        ("Rekordbox's History".to_string(), Some(hs.into_iter().map(|(_, p)| p).collect::<Vec<_>>()), vec![])
    } else {
        let hist = tk::find_collection(nml)?.parent().map(|p| p.join("History")).unwrap_or_else(|| PathBuf::from("History"));
        let mut files: Vec<String> = match std::fs::read_dir(&hist) {
            Ok(rd) => rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".nml")).collect(),
            Err(_) => vec![],
        };
        files.sort();
        (hist.display().to_string(), None, files.into_iter().map(|f| hist.join(f)).collect::<Vec<_>>())
    };
    let mut index: Option<HashMap<String, String>> = None;
    let (mut col, mut hy): (Vec<Vec<f64>>, Vec<Vec<f64>>) = (vec![vec![]; 5], vec![vec![]; 5]);
    let mut sessions = 0i64;
    let mut found: Vec<Vec<mixes::HPlay>> = rb_found.unwrap_or_default();
    for fp in files {
        let plays = match mixes::read_history(&fp, None) {
            Ok(Some(p)) => p,
            Ok(None) => {
                if index.is_none() {
                    index = Some(match tk::find_collection(None) {
                        Ok(n) => match mixes::tracks_index(&n) {
                            Ok(ix) => ix,
                            Err(HistErr::Unsupported(m)) => return Err(Error::Unsupported(m)),
                            Err(_) => HashMap::new(),
                        },
                        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => HashMap::new(),
                        Err(Error::Io(_)) => HashMap::new(),
                        Err(_) => return bad_value(),
                    });
                }
                match mixes::read_history(&fp, index.as_ref()) {
                    Ok(p) => p.unwrap_or_default(),
                    Err(HistErr::Unsupported(m)) => return Err(Error::Unsupported(m)),
                    Err(_) => continue,
                }
            }
            Err(HistErr::Unsupported(m)) => return Err(Error::Unsupported(m)),
            Err(_) => continue,
        };
        found.push(plays);
    }
    for plays in found {
        let mut seq: Vec<usize> = vec![];
        for p in plays.iter().filter(|p| p.public) {
            let Some(path) = &p.path else { return bad_value() };
            if let Some(&t) = by.get(nfc(path)?.as_str())
                && seq.last() != Some(&t)
            {
                seq.push(t);
            }
        }
        if seq.len() < 8 {
            continue;
        }
        sessions += 1;
        for (i, &t) in seq.iter().enumerate() {
            let b = ((i as f64 / seq.len() as f64 * 5.0) as usize).min(4);
            col[b].push(tracks[t].colour);
            hy[b].push(tracks[t].hype as f64);
        }
    }
    if sessions < 3 {
        return tk::exit(format!("--arc mine needs at least 3 sessions of 8+ known tracks in {hist} (found {sessions})."));
    }
    Ok(((0..5).map(|b| ((b as f64 + 0.5) / 5.0, library::tempo::np_mean(&col[b]), library::tempo::np_mean(&hy[b]))).collect(), sessions))
}

/// _find(tracks, text, what).
fn set_find(tracks: &[SpTrack], text: &str, what: &str) -> Result<usize, Error> {
    let t = py_lower(text);
    let hits: Vec<usize> = (0..tracks.len()).filter(|&i| {
        let x = &tracks[i];
        py_lower(&format!("{} - {} {}", x.artist.as_deref().unwrap_or(""), x.title.as_deref().unwrap_or(""), x.path)).contains(&t)
    }).collect();
    if hits.is_empty() {
        return tk::exit(format!("{what}: no track matches '{text}'"));
    }
    if hits.len() > 1 {
        let none = |s: &Option<String>| s.clone().unwrap_or_else(|| "None".into());
        let names: Vec<String> = hits.iter().take(8).map(|&i| format!("{} - {}", none(&tracks[i].artist), none(&tracks[i].title))).collect();
        return tk::exit(format!("{what}: '{text}' matches {} tracks, be more specific:\n  {}", hits.len(), names.join("\n  ")));
    }
    Ok(hits[0])
}

/// _entry_paths(root) of a parsed collection: (playlist key, nfc'd paths) in the dict's order.
fn set_entry_paths(d: &library::xml::Doc) -> Result<Vec<(String, Vec<String>)>, Error> {
    let Some(c) = d.find(d.root, "COLLECTION") else { return bad_value() };
    let mut out: Vec<(String, Vec<String>)> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for e in d.iter(c, "ENTRY") {
        let Some(loc) = d.find(e, "LOCATION") else { continue };
        let el = &d.els[loc];
        let key = format!("{}{}{}", el.get("VOLUME").unwrap_or(""), el.get("DIR").unwrap_or(""), el.get("FILE").unwrap_or(""));
        let paths = library::traktor::location_paths(&el.attrs).iter().map(|p| nfc(p)).collect::<Result<Vec<_>, _>>()?;
        match at.get(&key) {
            Some(&i) => out[i].1 = paths,
            None => {
                at.insert(key.clone(), out.len());
                out.push((key, paths));
            }
        }
    }
    Ok(out)
}

fn parse_nml(bytes: &[u8]) -> Result<library::xml::Doc, Error> {
    library::xml::parse(bytes).map_err(Error::from)
}

/// playlist_paths(name, nml).
fn set_playlist_paths(name: &str, nml: Option<&str>) -> Result<std::collections::HashSet<String>, Error> {
    if tk::app()? == "rekordbox" {
        // Rekordbox's playlists (rekordbox.playlists: not this app's own folders, not empty ones)
        let rb = match rb_source(None)? {
            Ok(rb) => rb,
            Err(m) => return tk::exit(m),
        };
        let want = py_lower(name);
        let found: Vec<RbList> = rb_playlists(&rb)?.into_iter().filter(|p| py_lower(&p.name) == want).collect();
        if found.is_empty() {
            return tk::exit(format!("No Rekordbox playlist called '{name}'"));
        }
        return Ok(found.into_iter().flat_map(|p| p.files).collect());
    }
    let path = tk::find_collection(nml)?;
    let d = parse_nml(&std::fs::read(&path)?)?;
    let keys: HashMap<String, Vec<String>> = set_entry_paths(&d)?.into_iter().collect();
    let want = py_lower(name);
    let found: Vec<usize> = d.iter(d.root, "NODE").into_iter()
        .filter(|&n| d.els[n].get("TYPE") == Some("PLAYLIST") && py_lower(d.els[n].get("NAME").unwrap_or("")) == want).collect();
    if found.is_empty() {
        return tk::exit(format!("No Traktor playlist called '{name}'"));
    }
    let mut out = std::collections::HashSet::new();
    for n in found {
        for pk in d.iter(n, "PRIMARYKEY") {
            if let Some(ps) = d.els[pk].get("KEY").and_then(|k| keys.get(k)) {
                out.extend(ps.iter().cloned());
            }
        }
    }
    Ok(out)
}

fn ojson(s: &Option<String>) -> Json {
    s.clone().map_or(Json::Null, Json::Str)
}

fn oint(v: Option<i64>) -> Json {
    v.map_or(Json::Null, Json::Int)
}

/// build(...) as its dict's parts.
/// filtered(tracks, ...): the pool filters (bpm_bounds already read); pinned paths always pass.
fn set_filter(tracks: &mut Vec<SpTrack>, ns: &Namespace, nml: Option<&str>, bounds: Option<(f64, f64)>,
              pinned: &std::collections::HashSet<String>) -> Result<(), Error> {
    let keep = match opt_str(ns, "playlist")? { Some(pl) => Some(set_playlist_paths(&pl, nml)?), None => None };
    let genre = opt_str(ns, "genre")?.map(|g| py_lower(&g));
    let min_stars = match get(ns, "min_stars") { Json::Null | Json::Int(0) => None, Json::Int(i) => Some(*i), _ => return internal() };
    let exclude: Vec<String> = strings(ns, "exclude").iter().map(|x| py_lower(x)).collect();
    tracks.retain(|t| {
        if pinned.contains(&t.path) {
            return true;
        }
        if keep.as_ref().is_some_and(|k| !k.contains(&t.path)) {
            return false;
        }
        if let Some((lo, hi)) = bounds
            && !t.bpm.filter(|b| *b != 0).is_some_and(|b| lo - 0.5 <= b as f64 && b as f64 <= hi + 0.5)
        {
            return false;
        }
        if let Some(g) = &genre
            && !t.genres.iter().any(|x| py_lower(x) == *g)
        {
            return false;
        }
        if let Some(m) = min_stars
            && t.stars.unwrap_or(0) < m
        {
            return false;
        }
        let name = py_lower(&format!("{} - {} {}", t.artist.as_deref().unwrap_or(""), t.title.as_deref().unwrap_or(""), t.path));
        !exclude.iter().any(|x| name.contains(x.as_str()))
    });
    Ok(())
}

fn set_build(ns: &Namespace, nml: Option<&str>) -> Result<sp::Built, Error> {
    let n = match get(ns, "tracks") { Json::Int(i) => *i, _ => return internal() };
    if n < 1 {
        return tk::exit("--tracks: at least 1");
    }
    let tempo = opt_f(ns, "tempo")?.filter(|b| *b != 0.0);
    let bpm_step = opt_f(ns, "bpm_step")?.filter(|b| *b != 0.0);
    let mut tracks = set_library(tempo, nml)?;
    if tracks.is_empty() {
        return tk::exit("Nothing scanned with colour and hype yet. Run `uv run dj-track-analyzer scan --traktor`.");
    }
    let arc = match get(ns, "arc") { Json::Str(s) => s.clone(), _ => return internal() };
    let (points, sessions) = if arc == sp::LEARNED {
        let (p, s) = set_learned(&tracks, nml)?;
        (p, Some(s))
    } else {
        (match sp::named_arc(&arc) { Some(a) => a, None => sp::parse_arc(&arc)? }, None)
    };
    let bounds = match opt_str(ns, "bpm")? { Some(b) => Some(sp::bpm_bounds(&b)?), None => None };
    let (start, end) = (opt_str(ns, "start")?, opt_str(ns, "end")?);
    let mut pinned = std::collections::HashSet::new();
    for p in [&start, &end].into_iter().flatten() {
        let what = if Some(p) == start.as_ref() { "--start" } else { "--end" };
        pinned.insert(tracks[set_find(&tracks, p, what)?].path.clone());
    }
    set_filter(&mut tracks, ns, nml, bounds, &pinned)?;
    if (tracks.len() as i64) < n {
        return tk::exit(format!("Only {} tracks fit the filters, fewer than --tracks {n}.", tracks.len()));
    }
    let n = n as usize;
    let (tc, th) = sp::targets(&points, n)?;
    let bt = match (bpm_step, bounds) { (Some(_), Some((lo, hi))) if hi > lo => Some(sp::linspace(lo, hi, n)), _ => None };
    let first = match &start { Some(s) => Some(set_find(&tracks, s, "--start")?), None => None };
    let last = match &end { Some(s) => Some(set_find(&tracks, s, "--end")?), None => None };
    if let (Some(f), Some(l)) = (first, last)
        && (f == l || n == 1)
    {
        return tk::exit("--start and --end need two different tracks and --tracks 2 or more.");
    }
    let t0 = std::time::Instant::now();
    let nb = |k: &str| colledit::camelot_neighbors(k);
    let trans = sp::transition_costs(&tracks, bpm_step, &nb)?;
    let (seq, cost) = sp::plan(&tracks, &tc, &th, &trans, bt.as_deref(), first, last)?;
    host::log(&format!("Planned {n} tracks from {} in {:.1} s", tracks.len(), t0.elapsed().as_secs_f64()));
    let (rows, clashes, colour_off, hype_off, minutes) = sp::rows(&tracks, &seq, &tc, &th, &nb)?;
    Ok(sp::Built {
        arc, points, sessions, pool: tracks.len(), rows, clashes, cost: sp::r(cost, 2), colour_off, hype_off, minutes,
        library: match tempo { Some(b) => format!("{} BPM tempo view", library::tempo::fmt_g(b)), None => "each track at its own tempo".into() },
    })
}

fn set_json(d: &sp::Built) -> Vec<(String, Json)> {
    let pts = d.points.iter().map(|p| Json::Object(vec![
        ("at".into(), Json::Float(sp::r(p.0, 2))), ("colour".into(), Json::Float(sp::r(p.1, 2))), ("hype".into(), Json::Float(sp::r(p.2, 1))),
    ])).collect();
    let rows = d.rows.iter().map(|r| Json::Object(vec![
        ("slot".into(), Json::Int(r.slot as i64)), ("target_colour".into(), Json::Float(r.target_colour)),
        ("target_hype".into(), Json::Float(r.target_hype)), ("colour".into(), Json::Str(r.colour.into())),
        ("colour_position".into(), Json::Float(r.colour_position)), ("colour_is_yours".into(), Json::Bool(r.colour_is_yours)),
        ("hype".into(), Json::Int(r.hype)), ("camelot".into(), ojson(&r.camelot)),
        ("key_mixes".into(), r.key_mixes.map_or(Json::Null, Json::Bool)), ("bpm".into(), oint(r.bpm)), ("stars".into(), oint(r.stars)),
        ("artist".into(), ojson(&r.artist)), ("title".into(), ojson(&r.title)), ("path".into(), Json::Str(r.path.clone())),
    ])).collect();
    vec![
        ("arc".into(), Json::Str(d.arc.clone())), ("arc_points".into(), Json::List(pts)),
        ("learned_from_sessions".into(), oint(d.sessions)), ("library".into(), Json::Str(d.library.clone())),
        ("pool".into(), Json::Int(d.pool as i64)), ("tracks".into(), Json::List(rows)), ("key_clashes".into(), Json::Int(d.clashes)),
        ("cost".into(), Json::Float(d.cost)), ("colour_off".into(), Json::Float(d.colour_off)), ("hype_off".into(), Json::Float(d.hype_off)),
        ("full_length_minutes".into(), oint(d.minutes)),
    ]
}

/// to_traktor(d, name, nml, dry_run) for Traktor.
fn set_to_traktor(d: &sp::Built, name: &str, nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" {
        let paths: Vec<String> = d.rows.iter().map(|r| r.path.clone()).collect();
        let mut out = rbsync::write_playlists(&[(name.to_string(), Some(paths))], sp::FOLDER, None, dry, true, "the set playlist")?;
        let missing: std::collections::HashSet<String> = match jget(&Json::Object(out.clone()), "missing") {
            Some(Json::List(l)) => l.iter().filter_map(|v| jstr(Some(v))).collect(),
            _ => Default::default(),
        };
        let n = match jget(&Json::Object(out.clone()), "playlists") {
            Some(Json::Object(o)) => o.iter().find(|x| x.0 == name).map_or(Json::Int(0), |x| x.1.clone()),
            _ => Json::Int(0),
        };
        tk::put(&mut out, "playlist", Json::Str(format!("{} / {name}", sp::FOLDER)));
        tk::put(&mut out, "tracks", n);
        tk::put(&mut out, "not_in_traktor", Json::List(d.rows.iter().filter(|r| missing.contains(&r.path)).map(|r| ojson(&r.title)).collect()));
        tk::put(&mut out, "undo", Json::Str(format!("uv run dj-track-analyzer set --remove \"{name}\"")));
        return Ok(Json::Object(out));
    }
    let path = tk::find_collection(nml)?;
    tk::check_closed(dry, "the set playlist")?;
    let text = library::traktor::read_text(&path)?;
    let doc = parse_nml(text.as_bytes())?;
    let mut by_path: HashMap<String, String> = HashMap::new();
    for (k, ps) in set_entry_paths(&doc)? {
        for p in ps {
            by_path.insert(p, k.clone());
        }
    }
    let keys: Vec<Option<&String>> = d.rows.iter().map(|r| by_path.get(&r.path)).collect();
    let missing: Vec<Json> = d.rows.iter().zip(&keys).filter(|(_, k)| k.is_none()).map(|(r, _)| ojson(&r.title)).collect();
    let got: Vec<String> = keys.iter().flatten().map(|k| k.to_string()).collect();
    let (new, replaced) = sp::with_playlist(&text, name, Some(&sp::playlist_node(name, &got, sp::FOLDER)), sp::FOLDER, true)?;
    let mut stats = vec![
        ("playlist".to_string(), Json::Str(format!("{} / {name}", sp::FOLDER))), ("tracks".into(), Json::Int(got.len() as i64)),
        ("replaced".into(), Json::Bool(replaced)), ("not_in_traktor".into(), Json::List(missing)),
    ];
    tk::save(&path, &text, &new, &mut stats, dry, sp::BACKUP_PREFIX)?;
    stats.push(("undo".into(), Json::Str(format!("uv run dj-track-analyzer set --remove \"{name}\""))));
    Ok(Json::Object(stats))
}

/// remove(name, nml, dry_run) for Traktor.
fn set_remove(name: &str, nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" {
        let out = rbsync::write_playlists(&[(name.to_string(), None)], sp::FOLDER, None, dry, true, "removing the playlist")?;
        if matches!(jget(&Json::Object(out.clone()), "removed"), Some(Json::List(l)) if l.is_empty()) {
            return tk::exit(format!("No playlist '{name}' in Rekordbox's '{}' folder", sp::FOLDER));
        }
        return Ok(Json::Object(out));
    }
    let path = tk::find_collection(nml)?;
    tk::check_closed(dry, "removing the playlist")?;
    let text = library::traktor::read_text(&path)?;
    let (new, had) = sp::with_playlist(&text, name, None, sp::FOLDER, true)?;
    if !had {
        return tk::exit(format!("No playlist '{name}' in Traktor's '{}' folder", sp::FOLDER));
    }
    let mut stats = vec![("removed".to_string(), Json::Str(format!("{} / {name}", sp::FOLDER)))];
    tk::save(&path, &text, &new, &mut stats, dry, sp::BACKUP_PREFIX)?;
    Ok(Json::Object(stats))
}

/// `set`: setplan.main.
fn set(ns: &Namespace, note: &dyn Fn()) -> R {
    note();
    let nml = opt_str(ns, "nml")?;
    let dry = truthy(ns, "dry_run");
    if let Some(name) = opt_str(ns, "remove")? {
        print_json(&set_remove(&name, nml.as_deref(), dry)?);
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let d = set_build(ns, nml.as_deref())?;
    let mut out = set_json(&d);
    let traktor = truthy(ns, "traktor");
    if traktor {
        let name = match opt_str(ns, "name")? {
            Some(n) => n,
            None => format!("Set {} {}", colledit::now(false)?.replace(':', "."), d.arc),
        };
        out.push(("traktor".into(), set_to_traktor(&d, &name, nml.as_deref(), dry)?));
    }
    let json = truthy(ns, "json");
    if json {
        print_json(&Json::Object(out.clone()));
    } else {
        println!("{}", sp::text(&d));
    }
    if traktor && !json {
        let t = &out.last().unwrap().1;
        let dry = jtruthy(jget(t, "dry_run"));
        let mut m = format!("{} playlist '{}' ({} tracks", if dry { "Would write" } else { "Wrote" }, jtext(jget(t, "playlist")), jtext(jget(t, "tracks")));
        if let Some(Json::List(l)) = jget(t, "not_in_traktor")
            && !l.is_empty()
        {
            m += &format!(", {} not in Traktor's collection", l.len());
        }
        m.push(')');
        if !dry && jtruthy(jget(t, "changed")) {
            m += &format!(". Undo: {}", jtext(jget(t, "undo")));
        }
        host::log(&m);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- crates -------------------------------------------------------------------------------------------------------

const CRATES: [(&str, (i64, i64), &str); 3] = [
    ("Warm-up", (4, 7), "most approachable first"),
    ("Peak", (1, 3), "most hype first, hardest first"),
    ("Closing", (5, 7), "most hype first, prettiest first"),
];
const CRATE_FOLDER: &str = "Crates (Track Analyzer)";

fn crate_name(name: &str, tempo: Option<f64>) -> String {
    match tempo { Some(b) => format!("{name} @{}", library::tempo::fmt_g(b)), None => name.to_string() }
}

struct Crate {
    name: String,
    rule: String,
    order: &'static str,
    tracks: Vec<SpTrack>,
}

/// crates(...): (library text, pool, crates).
fn crates_build(ns: &Namespace, tempo: Option<f64>, nml: Option<&str>) -> Result<(String, usize, Vec<Crate>), Error> {
    let int = |k: &str| match get(ns, k) { Json::Int(i) => Ok(*i), _ => internal() };
    let (wmax, pmin, cmin) = (int("warmup_max_hype")?, int("peak_min_hype")?, int("closing_min_hype")?);
    let mut tracks = set_library(tempo, nml)?;
    let bounds = match opt_str(ns, "bpm")? { Some(b) => Some(sp::bpm_bounds(&b)?), None => None };
    set_filter(&mut tracks, ns, nml, bounds, &Default::default())?;
    if tracks.is_empty() {
        return tk::exit("No scanned tracks with colour and hype fit. Run `uv run dj-track-analyzer scan --traktor`.");
    }
    let cmp = |a: &[f64], b: &[f64]| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    let mut out = vec![];
    for (name, (c0, c1), order) in CRATES {
        let (h0, h1) = match name { "Warm-up" => (1, wmax), "Peak" => (pmin, 10), _ => (cmin, 10) };
        let mut got: Vec<SpTrack> = tracks.iter().filter(|t| {
            let c = t.colour.round_ties_even();
            c0 as f64 <= c && c <= c1 as f64 && h0 <= t.hype && t.hype <= h1
        }).cloned().collect();
        let key = |t: &SpTrack| -> Vec<f64> {
            let st = -(t.stars.unwrap_or(0) as f64);
            match name {
                "Warm-up" => vec![-t.approachability.unwrap_or(-9.0), t.hype as f64],
                "Peak" => vec![-(t.hype as f64), t.colour, st],
                _ => vec![-(t.hype as f64), -t.colour, st],
            }
        };
        got.sort_by(|a, b| cmp(&key(a), &key(b)));
        out.push(Crate {
            name: crate_name(name, tempo), order, tracks: got,
            rule: format!("{}…{}, hype {h0}-{h1}", COLOR_NAMES[c0 as usize - 1], COLOR_NAMES[c1 as usize - 1]),
        });
    }
    let lib = match tempo { Some(b) => format!("{} BPM tempo view", library::tempo::fmt_g(b)), None => "each track at its own tempo".into() };
    Ok((lib, tracks.len(), out))
}

fn crates_json(lib: &str, pool: usize, cs: &[Crate]) -> Vec<(String, Json)> {
    let in_any: std::collections::HashSet<&str> = cs.iter().flat_map(|c| c.tracks.iter().map(|t| t.path.as_str())).collect();
    let list = cs.iter().map(|c| Json::Object(vec![
        ("crate".into(), Json::Str(c.name.clone())), ("rule".into(), Json::Str(c.rule.clone())),
        ("order".into(), Json::Str(c.order.into())), ("count".into(), Json::Int(c.tracks.len() as i64)),
        ("tracks".into(), Json::List(c.tracks.iter().map(|t| Json::Object(vec![
            ("colour".into(), Json::Str(sp::colour_name(t.colour).into())), ("colour_is_yours".into(), Json::Bool(t.colour_is_yours)),
            ("hype".into(), Json::Int(t.hype)),
            ("approachability".into(), t.approachability.map_or(Json::Null, |a| Json::Float(sp::r(a, 3)))),
            ("camelot".into(), ojson(&t.camelot)), ("bpm".into(), oint(t.bpm)), ("stars".into(), oint(t.stars)),
            ("artist".into(), ojson(&t.artist)), ("title".into(), ojson(&t.title)), ("path".into(), Json::Str(t.path.clone())),
        ])).collect())),
    ])).collect();
    vec![
        ("library".into(), Json::Str(lib.into())), ("pool".into(), Json::Int(pool as i64)),
        ("in_a_crate".into(), Json::Int(in_any.len() as i64)), ("crates".into(), Json::List(list)),
    ]
}

/// crates_text(d, limit).
fn crates_text(lib: &str, pool: usize, in_any: i64, cs: &[Crate], limit: i64) -> String {
    let mut out = vec![format!("Crates from {pool} tracks ({lib}); {in_any} are in at least one")];
    for c in cs {
        out.push(String::new());
        out.push(format!("{}: {} tracks ({}; {})", c.name, c.tracks.len(), c.rule, c.order));
        out.push(format!("  {:8} {:>4} {:>5}  {:>4} {:>4} {:5}  track", "colour", "hype", "appr", "key", "bpm", "stars"));
        let shown = &c.tracks[..(limit.max(0) as usize).min(c.tracks.len())];
        for t in shown {
            let col = format!("{}{}", sp::colour_name(t.colour), if t.colour_is_yours { "" } else { "?" });
            let ap = t.approachability.map_or("-".to_string(), |a| format!("{:.2}", sp::r(a, 3)));
            let stars = match t.stars { Some(n) if n != 0 => "★".repeat(n.max(0) as usize), _ => "-".into() };
            let name = match t.artist.as_deref() {
                Some(a) if !a.is_empty() => format!("{a} - {}", t.title.as_deref().unwrap_or("None")),
                _ => t.title.clone().unwrap_or("None".into()),
            };
            let key = t.camelot.as_deref().filter(|k| !k.is_empty()).unwrap_or("-");
            let bpm = t.bpm.filter(|b| *b != 0).map_or("-".to_string(), |b| b.to_string());
            out.push(format!("  {col:8} {:>4} {ap:>5}  {key:>4} {bpm:>4} {stars:5}  {}", t.hype, name.chars().take(64).collect::<String>()));
        }
        if c.tracks.len() > shown.len() {
            out.push(format!("  … and {} more", c.tracks.len() - shown.len()));
        }
    }
    out.push(String::new());
    out.push("appr = approachability (higher = easier to get into). colour ? = predicted, not set by you.".into());
    out.join("\n")
}

fn crates_undo(tempo: Option<f64>) -> String {
    format!("uv run dj-track-analyzer crates --remove{}", tempo.map_or(String::new(), |b| format!(" --tempo {}", library::tempo::fmt_g(b))))
}

/// crates_to_traktor(d, nml, dry_run) for Traktor.
fn crates_to_traktor(cs: &[Crate], tempo: Option<f64>, nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" {
        let lists = cs.iter().map(|c| (c.name.clone(), Some(c.tracks.iter().map(|t| t.path.clone()).collect()))).collect();
        let mut out = rbsync::write_playlists(&rbsync::dedup(lists), CRATE_FOLDER, None, dry, false, "the crate playlists")?;
        let n = jget(&Json::Object(out.clone()), "not_in_rekordbox").cloned().unwrap_or(Json::Int(0));
        tk::put(&mut out, "not_in_traktor", n);
        tk::put(&mut out, "undo", Json::Str(crates_undo(tempo)));
        return Ok(Json::Object(out));
    }
    let path = tk::find_collection(nml)?;
    tk::check_closed(dry, "the crate playlists")?;
    let text = library::traktor::read_text(&path)?;
    let doc = parse_nml(text.as_bytes())?;
    let mut by_path: HashMap<String, String> = HashMap::new();
    for (k, ps) in set_entry_paths(&doc)? {
        for p in ps {
            by_path.insert(p, k.clone());
        }
    }
    let (mut new, mut written, mut missing) = (text.clone(), vec![], 0i64);
    for c in cs {
        let got: Vec<String> = c.tracks.iter().filter_map(|t| by_path.get(&t.path).cloned()).collect();
        missing += (c.tracks.len() - got.len()) as i64;
        new = sp::with_playlist(&new, &c.name, Some(&sp::playlist_node(&c.name, &got, CRATE_FOLDER)), CRATE_FOLDER, false)?.0;
        written.push((c.name.clone(), Json::Int(got.len() as i64)));
    }
    let mut stats = vec![
        ("folder".to_string(), Json::Str(CRATE_FOLDER.into())), ("playlists".into(), Json::Object(written)),
        ("not_in_traktor".into(), Json::Int(missing)),
    ];
    tk::save(&path, &text, &new, &mut stats, dry, sp::BACKUP_PREFIX)?;
    stats.push(("undo".into(), Json::Str(crates_undo(tempo))));
    Ok(Json::Object(stats))
}

/// remove_crates(tempo, nml, dry_run) for Traktor.
fn crates_remove(tempo: Option<f64>, nml: Option<&str>, dry: bool) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" {
        let lists = rbsync::dedup(CRATES.iter().map(|(n, _, _)| (crate_name(n, tempo), None)).collect());
        let out = rbsync::write_playlists(&lists, CRATE_FOLDER, None, dry, true, "removing the crates")?;
        if matches!(jget(&Json::Object(out.clone()), "removed"), Some(Json::List(l)) if l.is_empty()) {
            return tk::exit(format!("No crate playlists for this library in Rekordbox's '{CRATE_FOLDER}' folder"));
        }
        return Ok(Json::Object(out));
    }
    let path = tk::find_collection(nml)?;
    tk::check_closed(dry, "removing the crates")?;
    let text = library::traktor::read_text(&path)?;
    let (mut new, mut gone) = (text.clone(), vec![]);
    for (name, _, _) in CRATES {
        let n = crate_name(name, tempo);
        let (t, had) = sp::with_playlist(&new, &n, None, CRATE_FOLDER, true)?;
        new = t;
        if had {
            gone.push(Json::Str(n));
        }
    }
    if gone.is_empty() {
        return tk::exit(format!("No crate playlists for this library in Traktor's '{CRATE_FOLDER}' folder"));
    }
    let mut stats = vec![("removed".to_string(), Json::List(gone))];
    tk::save(&path, &text, &new, &mut stats, dry, sp::BACKUP_PREFIX)?;
    Ok(Json::Object(stats))
}

/// `crates`: setplan.main_crates.
fn crates(ns: &Namespace, note: &dyn Fn()) -> R {
    let limit = match get(ns, "limit") { Json::Int(i) => *i, _ => return internal() };
    note();
    let nml = opt_str(ns, "nml")?;
    let dry = truthy(ns, "dry_run");
    let tempo = opt_f(ns, "tempo")?.filter(|b| *b != 0.0);
    if truthy(ns, "remove") {
        print_json(&crates_remove(tempo, nml.as_deref(), dry)?);
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let (lib, pool, cs) = crates_build(ns, tempo, nml.as_deref())?;
    let mut out = crates_json(&lib, pool, &cs);
    let traktor = truthy(ns, "traktor");
    if traktor {
        out.push(("traktor".into(), crates_to_traktor(&cs, tempo, nml.as_deref(), dry)?));
    }
    let json = truthy(ns, "json");
    if json {
        print_json(&Json::Object(out.clone()));
    } else {
        let Json::Int(in_any) = out[2].1 else { return bad_value() };
        println!("{}", crates_text(&lib, pool, in_any, &cs, limit));
    }
    if traktor && !json {
        let t = &out.last().unwrap().1;
        let dry = jtruthy(jget(t, "dry_run"));
        let lists = match jget(t, "playlists") {
            Some(Json::Object(o)) => o.iter().map(|(k, v)| format!("{k} ({})", jtext(Some(v)))).collect::<Vec<_>>().join(", "),
            _ => return bad_value(),
        };
        let mut m = format!("{} into '{CRATE_FOLDER}': {lists}", if dry { "Would write" } else { "Wrote" });
        let miss = jtext(jget(t, "not_in_traktor"));
        if miss != "0" {
            m += &format!("; {miss} tracks not in Traktor's collection");
        }
        if !dry && jtruthy(jget(t, "changed")) {
            m += &format!(". Undo: {}", jtext(jget(t, "undo")));
        }
        host::log(&m);
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- tempo ------------------------------------------------------------------------------------------------------

use library::tempo as tt;

const TEMPO_BACKUP_PREFIX: &str = "collection.nml.before-tempo-view-";
const MASTER_TEMPO: &str = "Status.Master Tempo";
const GENRE_FOLDER: &str = "Genres (Track Analyzer)";
const LEXICON_STATE: &str = "tempo-loaded-lexicon.json";

fn view_home(bpm: f64) -> PathBuf {
    host::home().join(format!("at-{}", tt::fmt_g(bpm)))
}

fn folder_name(g: &str) -> String {
    format!("Genres @{g} (Track Analyzer)")
}

fn no_view<T>(g: &str) -> Result<T, Error> {
    tk::exit(format!("No {g} BPM analysis yet. Run: uv run dj-track-analyzer tempo scan --bpm {g}"))
}

/// tempo.view_db(bpm): the view's folder and database made ready, with its two extra columns.
fn view_db(bpm: f64) -> Result<Con, Error> {
    let vh = view_home(bpm);
    std::fs::create_dir_all(&vh)?;
    let mut con = tracks_db(&vh.join("collection.db"))?;
    let have: Vec<Value> = con.query("PRAGMA table_info(tracks)", &[]).map_err(sql)?.into_iter().map(|r| r[1].clone()).collect();
    for c in ["source_bpm", "native_color_position"] {
        if !have.contains(&Value::Text(c.into())) {
            con.execute(&format!("ALTER TABLE tracks ADD COLUMN {c} REAL"), &[]).map_err(sql)?;
        }
    }
    Ok(con)
}

/// A table's rows by column name (SELECT *).
struct Rows {
    cols: Vec<String>,
    rows: Vec<Vec<Value>>,
}

impl Rows {
    fn read(con: &mut Con, filter: &str) -> Result<Rows, Error> {
        let cols = con.query("PRAGMA table_info(tracks)", &[]).map_err(sql)?.into_iter()
            .map(|r| match &r[1] { Value::Text(s) => s.clone(), _ => String::new() }).collect();
        let rows = con.query(&format!("SELECT * FROM tracks {filter}"), &[]).map_err(sql)?;
        Ok(Rows { cols, rows })
    }

    fn at(&self, i: usize, c: &str) -> Value {
        self.cols.iter().position(|n| n == c).map_or(Value::Null, |k| self.rows[i][k].clone())
    }

    fn s(&self, i: usize, c: &str) -> Result<Option<String>, Error> {
        vstr(&self.at(i, c))
    }

    fn f(&self, i: usize, c: &str) -> Result<Option<f64>, Error> {
        vnum(&self.at(i, c))
    }

    fn int(&self, i: usize, c: &str) -> Result<Option<i64>, Error> {
        match self.at(i, c) {
            Value::Null => Ok(None),
            Value::Int(n) => Ok(Some(n)),
            _ => bad_value(),
        }
    }

    /// multi_genre(r) if r["genre"] else None.
    fn multi(&self, i: usize) -> Result<Option<String>, Error> {
        if !truthy_v(&self.at(i, "genre")) {
            return Ok(None);
        }
        library::collection::multi_genre(&|c| self.at(i, c))
    }
}

const OK_TRACKS: &str = "WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%')";

/// tempo.native_rows().
fn native_rows() -> Result<(Rows, HashMap<String, usize>), Error> {
    if !db_path().exists() {
        return tk::exit("Nothing scanned yet. Run `uv run dj-track-analyzer scan --traktor` first.");
    }
    let r = Rows::read(&mut Con::open(&db_path()).map_err(sql)?, OK_TRACKS)?;
    let mut by = HashMap::new();
    for i in 0..r.rows.len() {
        let Some(p) = r.s(i, "path")? else { return bad_value() };
        by.insert(p, i);
    }
    Ok((r, by))
}

/// collection.held(kind) (the normal library's holds; none without its database).
fn held_paths(kind: &str) -> Result<std::collections::HashSet<String>, Error> {
    if !db_path().exists() {
        return Ok(Default::default());
    }
    Ok(colledit::held(&mut hold_db()?, kind)?.into_iter().filter_map(|v| if let Value::Text(s) = v { Some(s) } else { None }).collect())
}

/// _joined(_view_rows(bpm, con)).
fn joined_rows(con: &mut Con) -> Result<Vec<tt::Joined>, Error> {
    let v = Rows::read(con, OK_TRACKS)?;
    let (n, by) = native_rows()?;
    let mut out = vec![];
    for i in 0..v.rows.len() {
        let Some(path) = v.s(i, "path")? else { return bad_value() };
        let Some(&k) = by.get(&path) else { continue };
        out.push(tt::Joined {
            path, artist: v.s(i, "artist")?, title: v.s(i, "title")?, filename: v.s(i, "filename")?,
            source_bpm: v.f(i, "source_bpm")?, genre: v.s(i, "genre")?, genres_multi: v.multi(i)?,
            color_position: v.f(i, "color_position")?, native_color_position: v.f(i, "native_color_position")?,
            hype: v.int(i, "hype")?, native_genre: n.s(k, "genre")?, native_genres_multi: n.multi(k)?,
            traktor_color: n.s(k, "traktor_color")?, native_hype: n.int(k, "hype")?,
        });
    }
    Ok(out)
}

fn ostr(s: &Option<String>) -> Json {
    s.clone().map_or(Json::Null, Json::Str)
}

fn oflt(n: Option<f64>) -> Json {
    n.map_or(Json::Null, Json::Float)
}

fn counts_json(c: &[(String, i64)]) -> Json {
    Json::Object(c.iter().map(|(k, n)| (k.clone(), Json::Int(*n))).collect())
}

fn briefs_json(b: &[tt::Brief]) -> Json {
    Json::List(b.iter().map(|r| Json::Object(vec![
        ("track".into(), Json::Str(r.track.clone())), ("bpm".into(), oint(r.bpm)), ("genres".into(), Json::Str(r.genres.clone())),
        ("colour".into(), ostr(&r.colour)), ("hype".into(), Json::Str(r.hype.clone())),
    ])).collect())
}

fn report_json(bpm: &Json, r: &tt::Report) -> Json {
    let o = |v: Vec<(&str, Json)>| Json::Object(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect());
    o(vec![
        ("bpm", bpm.clone()), ("tracks", Json::Int(r.tracks)),
        ("tempo_change", o(vec![("min_pct", Json::Float(r.min_pct)), ("median_pct", Json::Float(r.median_pct)), ("max_pct", Json::Float(r.max_pct))])),
        ("genres_native", counts_json(&r.genres_native)), ("genres_at_bpm", counts_json(&r.genres_at_bpm)),
        ("genre_changed", Json::Int(r.genre_changed)),
        ("genre_flips", Json::List(r.genre_flips.iter().map(|(a, b, n)| o(vec![("from", Json::Str(a.clone())), ("to", Json::Str(b.clone())), ("tracks", Json::Int(*n))])).collect())),
        ("colour_mean_shift", oflt(r.colour_mean_shift)), ("colour_changed", Json::Int(r.colour_changed)),
        ("colours_coloured_tracks", Json::Int(r.colours_coloured_tracks)),
        ("colours_native", counts_json(&r.colours_native)), ("colours_at_bpm", counts_json(&r.colours_at_bpm)),
        ("by_your_colour", Json::Object(r.by_your_colour.iter().map(|c| (c.name.clone(), o(vec![
            ("tracks", Json::Int(c.tracks)), ("mean_shift", Json::Float(c.mean_shift)), ("now", counts_json(&c.now))]))).collect())),
        ("hardest_turns", briefs_json(&r.hardest_turns)), ("prettiest_turns", briefs_json(&r.prettiest_turns)),
        ("most_hype", briefs_json(&r.most_hype)), ("hype_risers", briefs_json(&r.hype_risers)),
    ])
}

/// tempo.report(bpm, limit) and its text.
fn tempo_report(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> R {
    let limit = match get(ns, "limit") { Json::Int(i) => *i, _ => return internal() };
    let limit = limit.max(0); // below 0 shows none (docs/notes/bugs.md)
    let mut con = view_db(bpm)?;
    let rows = joined_rows(&mut con)?;
    let c = tt::compare(bpm, &rows).map_err(|e| Error::Unsupported(e))?;
    let Some(r) = tt::report(&c, limit as usize).map_err(|e| Error::Unsupported(e))? else { return no_view(&tt::fmt_g(bpm)) };
    say();
    if truthy(ns, "json") {
        print_json(&report_json(get(ns, "bpm"), &r));
    } else {
        println!("{}", tt::report_text(bpm, &r));
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// tempo.export(bpm, out).
fn tempo_export(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> R {
    let mut con = view_db(bpm)?;
    let path = match opt_str(ns, "out")? {
        Some(o) => PathBuf::from(crate::py_path(&o)),
        None => view_home(bpm).join("collection.csv"),
    };
    view_export(&mut con, bpm, &path, say)?;
    print_json(&Json::Object(vec![("csv".into(), Json::Str(path.display().to_string()))]));
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// tempo.export(bpm, path, con): the view's spreadsheet (`say`: before anything is written).
fn view_export(con: &mut Con, bpm: f64, path: &Path, say: &dyn Fn()) -> Result<(), Error> {
    let rows = joined_rows(con)?;
    let cmp: HashMap<String, tt::Compared> = tt::compare(bpm, &rows).map_err(Error::Unsupported)?
        .into_iter().map(|c| (c.path.clone(), c)).collect();
    let head = ["source_bpm", "tempo_change_pct", "native_genres", "your_colour", "colour_shift", "colour_at_bpm", "native_hype"];
    let fs = |v: Option<f64>| v.map_or(String::new(), pyjson::float_repr);
    let csv = library::collection::export_csv_extra(con, &head, &mut |p, sb| {
        let mut v = vec![library::collection::csv_field("source_bpm", sb)?];
        match cmp.get(p) {
            None => v.extend(std::iter::repeat_n(String::new(), 6)),
            Some(c) => v.extend([fs(c.tempo_change_pct), c.native_genres.clone().unwrap_or_default(),
                                 c.your_colour.clone().unwrap_or_default(), fs(c.colour_shift),
                                 c.colour_at_bpm.clone().unwrap_or_default(), c.native_hype.map_or(String::new(), |h| h.to_string())]),
        }
        Ok(v)
    })?;
    say();
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, csv)?;
    host::log(&format!("Spreadsheet: {}", path.display()));
    Ok(())
}

/// tempo.build_view(text, bpm, path): (text, remembered tracks, native_folder, stats). `bpm_j`: the --bpm value as given.
#[allow(clippy::type_complexity)]
fn build_view(text: &str, bpm: f64, bpm_j: &Json, path: &Path) -> Result<(String, Vec<(String, Json)>, Option<String>, Vec<(String, Json)>), Error> {
    let g = tt::fmt_g(bpm);
    let mut con = view_db(bpm)?;
    let v = Rows::read(&mut con, OK_TRACKS)?;
    let mut view = HashMap::new();
    for i in 0..v.rows.len() {
        let Some(p) = v.s(i, "path")? else { return bad_value() };
        view.insert(p.clone(), tt::ViewEntry { path: p, genres_multi: v.multi(i)?, color_position: v.f(i, "color_position")?,
                                               native_color_position: v.f(i, "native_color_position")?, hype: v.int(i, "hype")? });
    }
    if view.is_empty() {
        return no_view(&g);
    }
    let (genre_held, colour_held) = (held_paths("genre")?, held_paths("colour")?);
    if !(text.find("<COLLECTION").is_some_and(|c0| text[c0..].contains("</COLLECTION>"))) {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    }
    let p = tt::build_view_pass(text, &view, &genre_held, &colour_held)?;
    let mut remembered: Vec<(String, Json)> = vec![];
    for (k, ch) in &p.remembered {
        let d = Json::Object(ch.iter().map(|(f, a, b)| (f.clone(), Json::List(vec![ostr(a), ostr(b)]))).collect());
        tk::put(&mut remembered, k, d);
    }
    let rules: Vec<String> = dj_rules()?.into_iter().map(|r| r.name).collect(); // smartlist_folder's universe
    let mut known: HashMap<String, String> = HashMap::new();
    for r in known_genres()? {
        known.entry(py_lower(&r)).or_insert(r);
    }
    let mut lists: Vec<String> = p.genres_seen.iter().filter_map(|s| known.get(&py_lower(s)).cloned()).collect();
    lists.sort();
    lists.dedup();
    lists.sort_by_cached_key(|s| s.to_lowercase());
    let fname = folder_name(&g);
    let (mut new_text, native_folder) = library::traktor::swap_root_folder(&p.text, GENRE_FOLDER,
        &library::traktor::smartlist_folder(&lists, &rules, &fname))?;
    if native_folder.is_none() {
        new_text = library::traktor::install_smartlists(&new_text, &lists, &rules, &fname)?.0;
    }
    let mut stats: Vec<(String, Json)> = vec![("collection".into(), Json::Str(path.display().to_string())), ("bpm".into(), bpm_j.clone())];
    for (k, n) in ["tracks_in_view", "genres_set", "colours_moved", "colours_same", "hype_set", "genre_held", "colour_held",
                   "old_hype_out_of_comment2", "not_stamped_file_tags_changed"].iter().zip(p.counts) {
        stats.push((k.to_string(), Json::Int(n)));
    }
    stats.push(("smartlists".into(), Json::Str(format!("{fname} ({} genres)", lists.len())
        + if native_folder.is_some() { ", replacing Genres (Track Analyzer) while loaded" } else { "" })));
    stats.push(("examples".into(), Json::List(p.examples.iter().cloned().map(Json::Str).collect())));
    Ok((new_text, remembered, native_folder, stats))
}

/// tempo.write_nml(bpm, nml, out).
fn tempo_nml(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> R {
    let path = tk::find_collection(opt_str(ns, "nml")?.as_deref())?;
    if let Some(st) = tk::tempo_view_in(&path)? {
        return tk::exit(format!("The {} BPM view is loaded in Traktor right now; its collection.nml already is the view.",
                                tk::g(jget(&st, "bpm").unwrap_or(&Json::Null))?));
    }
    let text = library::traktor::read_text(&path)?;
    let (new_text, _, _, mut stats) = build_view(&text, bpm, get(ns, "bpm"), &path)?;
    let dest = match opt_str(ns, "out")? {
        Some(o) => PathBuf::from(crate::py_path(&o)),
        None => view_home(bpm).join("collection.nml"),
    };
    say();
    std::fs::write(&dest, &new_text)?;
    stats.push(("written".into(), Json::Str(dest.display().to_string())));
    print_json(&Json::Object(stats));
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// tempo.load(bpm, nml, dry_run, force) on Traktor.
fn tempo_load(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    let dry = truthy(ns, "dry_run");
    let path = tk::find_collection(opt_str(ns, "nml")?.as_deref())?;
    tk::check_closed(dry, "these changes")?;
    let warning = "Traktor is set to write tags to your files (Preferences → File Management). While the view is loaded \
        it could write the view's genres into the files, and `tempo native` only restores collection.nml. Turn that off \
        first, or pass --force.";
    let tag_warning = tag_writing_on(&path)?;
    if tag_warning && !dry && !truthy(ns, "force") {
        return tk::exit(warning);
    }
    if let Some(st) = tk::tempo_state()? {
        return tk::exit(format!("The {} BPM view is already loaded ({}). Switch back first: uv run dj-track-analyzer tempo native",
                                tk::g(jget(&st, "bpm").unwrap_or(&Json::Null))?, jtext(jget(&st, "collection"))));
    }
    let g = tt::fmt_g(bpm);
    let text = library::traktor::read_text(&path)?;
    say();
    host::log(&format!("Traktor: putting the {g} BPM view's genres, colours and hype into {}…",
                       path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    let (new_text, tracks, native_folder, mut stats) = build_view(&text, bpm, get(ns, "bpm"), &path)?;
    if tag_warning {
        stats.push(("warning".into(), Json::Str(warning.into())));
    }
    tk::save(&path, &text, &new_text, &mut stats, dry, TEMPO_BACKUP_PREFIX)?;
    let yours = library::write::setting(&path, MASTER_TEMPO);
    if let Some(y) = &yours {
        stats.push(("clock".into(), Json::Str(format!("{y} → {g} BPM"))));
    }
    let mut state: Vec<(String, Json)> = vec![("bpm".into(), get(ns, "bpm").clone()), ("collection".into(), Json::Str(path.display().to_string())),
        ("loaded_at".into(), Json::Str(library::collection::now_minute()?)), ("tracks".into(), Json::Object(tracks)),
        ("native_folder".into(), ostr(&native_folder))];
    if !dry && jtruthy(jget(&Json::Object(stats.clone()), "changed")) {
        if let Some(y) = &yours {
            library::write::set_setting(&path, MASTER_TEMPO, &g, "before-tempo-view-")?;
            state.push(("clock".into(), Json::List(vec![Json::Str(y.clone()), Json::Str(g.clone())])));
        }
        std::fs::write(host::home().join(tk::TEMPO_STATE), pyjson::dumps_utf8(&Json::Object(state)))?;
        std::fs::write(view_home(bpm).join("collection.nml"), &new_text)?;
        stats.push(("now_loaded".into(), Json::Str(format!("{g} BPM view. Back to normal: uv run dj-track-analyzer tempo native"))));
    }
    Ok(Json::Object(stats))
}

fn change_list(v: &Json) -> Result<Vec<tt::Change>, Error> {
    let Json::Object(o) = v else { return bad_value() };
    o.iter().map(|(f, p)| match p {
        Json::List(l) if l.len() == 2 => {
            let s = |j: &Json| match j { Json::Null => Ok(None), Json::Str(s) => Ok(Some(s.clone())), _ => bad_value() };
            Ok((f.clone(), s(&l[0])?, s(&l[1])?))
        }
        _ => bad_value(),
    }).collect()
}

/// tempo.view_collection(st) without --nml: the one the view was loaded into, else (that one was moved or copied
/// elsewhere) the collection chosen now, if the view's folder is in it.
fn view_collection(st: &Json) -> Result<PathBuf, Error> {
    let Some(Json::Str(coll)) = jget(st, "collection") else { return bad_value() };
    if coll.is_empty() || library::pathpy::exists(coll)? {
        return tk::find_collection(Some(coll)); // Path("") is "." and there; find_collection("") finds one itself
    }
    let found = match tk::find_collection(None) {
        Ok(p) => Some(p),
        Err(Error::Py(m)) if m.starts_with("SystemExit: ") => None,
        Err(e) => return Err(e),
    };
    if let Some(p) = found {
        if tk::tempo_view_in(&p)?.is_some() {
            return Ok(p);
        }
    }
    tk::exit(format!("The {} BPM view was loaded into {coll}, which isn't there any more. If you moved that \
        collection, choose its new place on the Setup tab (Traktor's collection → Change…) and switch back again.",
        tk::g(jget(st, "bpm").unwrap_or(&Json::Null))?))
}

/// tempo.unload(nml, dry_run) on Traktor, and main's note on Lexicon.
fn tempo_native(ns: &Namespace, say: &dyn Fn()) -> Result<Json, Error> {
    let dry = truthy(ns, "dry_run");
    let Some(st) = tk::tempo_state()? else {
        return tk::exit("No tempo view is loaded; your DJ app already has your normal values.");
    };
    match jget(&st, "app") {
        None => {}
        Some(Json::Str(a)) if a == "traktor" => {}
        Some(Json::Str(a)) if a == "rekordbox" => return tempo_native_rb(&st, dry, say),
        _ => return bad_value(), // a state Python reads its own way
    }
    let path = match opt_str(ns, "nml")?.filter(|n| !n.is_empty()) {
        Some(n) => tk::find_collection(Some(&n))?,
        None => view_collection(&st)?,
    };
    tk::check_closed(dry, "these changes")?;
    let bpm_j = jget(&st, "bpm").cloned().unwrap_or(Json::Null);
    let g = tk::g(&bpm_j)?;
    let Some(Json::Object(tr)) = jget(&st, "tracks") else { return bad_value() };
    let mut tracks = HashMap::new();
    for (k, v) in tr {
        tracks.insert(k.clone(), change_list(v)?);
    }
    let native_folder = match jget(&st, "native_folder") {
        None | Some(Json::Null) => None,
        Some(Json::Str(s)) => Some(s.clone()).filter(|s| !s.is_empty()),
        _ => return bad_value(),
    };
    let clock = match jget(&st, "clock") {
        None | Some(Json::Null) => None,
        Some(Json::List(l)) if !l.is_empty() => match &l[0] { Json::Str(s) => Some(s.clone()), _ => return bad_value() },
        Some(Json::List(_)) => None,
        _ => return bad_value(),
    };
    say();
    let text = library::traktor::read_text(&path)?;
    if !(text.find("<COLLECTION").is_some_and(|c0| text[c0..].contains("</COLLECTION>"))) {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    }
    let p = tt::unload_pass(&text, &tracks)?;
    let mut new_text = p.text;
    let fname = folder_name(&g);
    if let Some(nf) = native_folder.as_deref().filter(|_| !new_text.contains(&format!("NAME=\"{}\"", library::traktor::esc(GENRE_FOLDER)))) {
        let (t, swapped) = library::traktor::swap_root_folder(&new_text, &fname, nf)?;
        new_text = if swapped.is_none() { library::traktor::insert_root_node(&t, nf)? } else { t };
    } else {
        new_text = library::traktor::remove_root_folder(&new_text, &fname)?.0;
    }
    let mut stats: Vec<(String, Json)> = vec![("collection".into(), Json::Str(path.display().to_string())), ("bpm".into(), bpm_j.clone()),
        ("restored".into(), Json::Int(p.restored)), ("kept_your_changes".into(), Json::Int(p.kept_your_changes)),
        ("kept".into(), Json::List(p.kept.into_iter().map(Json::Str).collect()))];
    if !dry {
        // the view as you left it (the folder is gone if the data folder was copied without it)
        let vh = host::home().join(format!("at-{g}"));
        std::fs::create_dir_all(&vh)?;
        std::fs::write(vh.join("collection.nml"), &text)?;
    }
    tk::save(&path, &text, &new_text, &mut stats, dry, TEMPO_BACKUP_PREFIX)?;
    if let Some(y) = clock {
        let now = library::write::setting(&path, MASTER_TEMPO).unwrap_or_else(|| "None".into());
        stats.push(("clock".into(), Json::Str(format!("{now} → {y} BPM"))));
        if !dry {
            library::write::set_setting(&path, MASTER_TEMPO, &y, "before-tempo-view-")?;
        }
    }
    if !dry {
        std::fs::remove_file(host::home().join(tk::TEMPO_STATE))?;
        stats.push(("now_loaded".into(), Json::Str("your normal genres, colours and hype".into())));
    }
    Ok(Json::Object(stats))
}

/// tempo.load_rekordbox(bpm, dry_run): the view's genres, colours (yours moved by the model's shift) and hype into
/// master.db, what they replace remembered in tempo-loaded.json.
fn tempo_load_rb(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    let dry = truthy(ns, "dry_run");
    if let Some(st) = tk::tempo_state()? {
        return tk::exit(format!("The {} BPM view is already loaded ({}). Switch back first: uv run dj-track-analyzer tempo native",
                                tk::g(jget(&st, "bpm").unwrap_or(&Json::Null))?, jtext(jget(&st, "collection"))));
    }
    let g = tt::fmt_g(bpm);
    let mut con = view_db(bpm)?;
    let v = Rows::read(&mut con, OK_TRACKS)?;
    if v.rows.is_empty() {
        return no_view(&g);
    }
    let (genre_held, colour_held) = (held_paths("genre")?, held_paths("colour")?);
    let mut view = HashMap::new();
    for i in 0..v.rows.len() {
        let Some(p) = v.s(i, "path")? else { return bad_value() };
        let genre = if genre_held.contains(&p) { None } else { v.multi(i)? };
        let colour = if colour_held.contains(&p) { None } else { Some((v.f(i, "color_position")?, v.f(i, "native_color_position")?)) };
        view.insert(p, rbsync::ViewRb { genre, colour, hype: v.int(i, "hype")? });
    }
    say();
    host::log(&format!("Rekordbox: putting the {g} BPM view's genres, colours and hype into master.db…"));
    let (mut stats, remembered) = rbsync::tempo_load(&view, dry)?;
    stats.push(("bpm".into(), get(ns, "bpm").clone()));
    if !dry && jtruthy(jget(&Json::Object(stats.clone()), "changed")) {
        let state = vec![("bpm".to_string(), get(ns, "bpm").clone()), ("app".into(), Json::Str("rekordbox".into())),
            ("collection".into(), jget(&Json::Object(stats.clone()), "collection").cloned().unwrap_or(Json::Null)),
            ("loaded_at".into(), Json::Str(library::collection::now_minute()?)), ("tracks".into(), Json::Object(remembered))];
        std::fs::write(host::home().join(tk::TEMPO_STATE), pyjson::dumps_utf8(&Json::Object(state)))?;
        stats.push(("now_loaded".into(), Json::Str(format!("{g} BPM view. Back to normal: uv run dj-track-analyzer tempo native"))));
    }
    Ok(Json::Object(stats))
}

/// tempo.unload with the view loaded in Rekordbox: rekordbox.tempo_unload, then main's note on Lexicon.
fn tempo_native_rb(st: &Json, dry: bool, say: &dyn Fn()) -> Result<Json, Error> {
    let Some(Json::Object(tr)) = jget(st, "tracks") else { return bad_value() };
    let mut tracks = HashMap::new();
    for (k, v) in tr {
        tracks.insert(k.clone(), change_list(v)?);
    }
    let bpm = jget(st, "bpm").cloned().unwrap_or(Json::Null);
    say();
    let mut stats = rbsync::tempo_unload(&tracks, dry)?;
    stats.push(("bpm".into(), bpm));
    if !dry {
        std::fs::remove_file(host::home().join(tk::TEMPO_STATE))?;
        stats.push(("now_loaded".into(), Json::Str("your normal genres, colours and hype".into())));
    }
    Ok(Json::Object(stats))
}

/// "{bpm:g} BPM view since {loaded_at} ({len(tracks)} tracks changed)" of a state file, or the normal line.
fn state_line(p: &Path) -> Result<String, Error> {
    if !p.exists() {
        return Ok("normal (no tempo view)".into());
    }
    let st = read_json(p)?;
    let n = match jget(&st, "tracks") { Some(Json::Object(o)) => o.len(), Some(Json::List(l)) => l.len(), _ => return bad_value() };
    let Some(Json::Str(at)) = jget(&st, "loaded_at") else { return bad_value() };
    Ok(format!("{} BPM view since {at} ({n} tracks changed)", tk::g(jget(&st, "bpm").unwrap_or(&Json::Null))?))
}

/// tempo.status().
fn tempo_status(say: &dyn Fn()) -> R {
    let out = webread::tempo_status_json()?;
    say();
    print_json(&out);
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// tempo.load(bpm, nml, dry_run, force): Rekordbox's when it is the DJ app chosen, else Traktor's.
fn load_any(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    if tk::app()? == "rekordbox" { tempo_load_rb(ns, bpm, say) } else { tempo_load(ns, bpm, say) }
}

/// main's load / native: the stats (with --lexicon, the DJ app's and Lexicon's), main's note when Lexicon still has
/// the view.
fn tempo_switch(ns: &Namespace, action: &str, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    let lex = truthy(ns, "lexicon");
    if action == "load" {
        return if lex { lexicon::load_with(ns, bpm, say) } else { load_any(ns, bpm, say) };
    }
    if lex {
        return lexicon::unload_with(ns, say);
    }
    let mut out = tempo_native(ns, say)?;
    if host::home().join(LEXICON_STATE).exists()
        && let Json::Object(o) = &mut out
    {
        o.push(("note".into(), Json::Str("Lexicon still has the view. Switch it back: uv run dj-track-analyzer tempo native --lexicon".into())));
    }
    Ok(out)
}

/// `tempo`: tempo.main; main's `Library:` line printed at the first output.
fn tempo(ns: &Namespace) -> R {
    let action = text(ns, "action").to_string();
    let bpm = match opt_f(ns, "bpm")? { Some(b) if b.is_finite() => b, _ => return internal() };
    let said = std::cell::Cell::new(false);
    let line = format!("Library: tempo view, every track stretched to {} BPM ({})", tt::fmt_g(bpm), view_home(bpm).display());
    let say = || if !said.replace(true) {
        host::log(&line);
    };
    let r = match action.as_str() {
        "report" => tempo_report(ns, bpm, &say),
        "export" => tempo_export(ns, bpm, &say),
        "nml" => tempo_nml(ns, bpm, &say),
        "refresh" => tempscan::refresh(ns, bpm, &say).map(|o| {
            print_json(&o);
            Done::Code(ExitCode::SUCCESS)
        }),
        "scan" => tempscan::scan(ns, bpm, &say).map(|o| {
            print_json(&o);
            Done::Code(ExitCode::SUCCESS)
        }),
        "load" | "native" => tempo_switch(ns, &action, bpm, &say).map(|o| {
            print_json(&o);
            say_if_nothing(&o, truthy(ns, "dry_run"));
            Done::Code(ExitCode::SUCCESS)
        }),
        _ => tempo_status(&say),
    };
    if let Err(Error::Py(m)) = &r
        && m.starts_with("SystemExit: ")
    {
        say();
    }
    r
}

// ---- traktor ----------------------------------------------------------------------------------------------------

/// `traktor`: library.sync / library.undo on Traktor (traktor.sync, traktor.undo). Rekordbox, trained genres in use
/// (known_genres) and a database to migrate are Python's; every hand-off comes before anything is written.
fn traktor(ns: &Namespace, note: &dyn Fn()) -> R {
    let rb = tk::app()? == "rekordbox";
    let nml = opt_str(ns, "nml")?;
    if truthy(ns, "undo") && rb {
        note();
        let b = rbsync::undo(None, truthy(ns, "force"))?;
        print_json(&Json::Object(vec![
            ("restored_from".into(), Json::Str(b)),
            ("collection".into(), Json::Str(rbsync::find(None)?.display().to_string())),
        ]));
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    if truthy(ns, "undo") {
        note();
        let path = tk::find_collection(nml.as_deref())?;
        tk::refuse_if_tempo_view(&path)?;
        tk::check_closed(false, "these changes")?;
        let b = library::write::undo(&path, truthy(ns, "force"), tk::BACKUP_PREFIX)?;
        print_json(&Json::Object(vec![
            ("restored_from".into(), Json::Str(b.display().to_string())),
            ("collection".into(), Json::Str(path.display().to_string())),
        ]));
        return Ok(Done::Code(ExitCode::SUCCESS));
    }
    let dry = truthy(ns, "dry_run");
    let update_genres = !truthy(ns, "smartlists_only");
    let make_smartlists = !truthy(ns, "no_smartlists");
    let colors_on = !truthy(ns, "no_colors");
    let overwrite = truthy(ns, "overwrite_colors");
    let from_analysis = truthy(ns, "genres_from_analysis");
    let min_conf = match get(ns, "color_min_confidence") {
        Json::Float(f) => *f,
        Json::Int(i) => *i as f64,
        _ => return internal(),
    };
    note();
    let out = if rb {
        let analysed = if from_analysis { Some(analysed_genres(&mut db()?)?) } else { None };
        let o = rbsync::SyncOpts { update_genres, make_smartlists, colors: colors_on, overwrite, min_conf, analysed };
        Json::Object(rbsync::sync_lib(dry, &o)?)
    } else {
        traktor_sync(nml.as_deref(), dry, update_genres, make_smartlists, colors_on, overwrite, from_analysis, min_conf)?
    };
    print_json(&out);
    say_if_nothing(&out, dry);
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// sync's genres with genres_from_analysis: {path: the hand genre, else my_genre, else multi_genre} of the tracks
/// without an error (or only a tags one).
fn analysed_genres(con: &mut Con) -> Result<HashMap<String, String>, Error> {
    let mut analysed: HashMap<String, String> = HashMap::new();
    let mut hand: HashMap<String, String> = HashMap::new();
    for (p, f) in edit_manual(con)? {
        if let Some((_, v)) = f.iter().find(|(k, _)| k == "genre") {
            match v {
                Json::Str(s) => { hand.insert(p, s.clone()); }
                Json::Null => {}
                _ => return bad_value(),
            }
        }
    }
    let rows = Rows::read(con, "WHERE error IS NULL OR error LIKE 'tags:%'")?;
    for i in 0..rows.rows.len() {
        let Some(p) = rows.s(i, "path")? else { return bad_value() };
        let g = match hand.get(&p).filter(|g| !g.is_empty()) {
            Some(g) => Some(g.clone()),
            None => match rows.s(i, "my_genre")?.filter(|g| !g.is_empty()) {
                Some(g) => Some(g),
                None => library::collection::multi_genre(&|c| rows.at(i, c))?,
            },
        };
        if let Some(g) = g.filter(|g| !g.is_empty()) {
            analysed.insert(p, g);
        }
    }
    Ok(analysed)
}

/// sync's predicted colours: {path: our 1-7} where the model's confidence is at least min_conf.
fn predicted_colours(con: &mut Con, min_conf: f64) -> Result<Vec<(String, i64)>, Error> {
    let mut predicted = vec![];
    for r in con.query("SELECT path, color, color_confidence FROM tracks WHERE color IS NOT NULL", &[]).map_err(sql)? {
        let (Value::Text(p), c) = (&r[0], &r[1]) else { return bad_value() };
        let Value::Text(c) = c else { continue };
        let conf = vnum(&r[2])?.unwrap_or(0.0);
        if let Some(k) = COLOR_NAMES.iter().position(|n| n == c)
            && conf >= min_conf
        {
            predicted.push((p.clone(), k as i64 + 1));
        }
    }
    Ok(predicted)
}

/// library.sync on Traktor (traktor.sync): its stats.
#[allow(clippy::too_many_arguments)]
fn traktor_sync(nml: Option<&str>, dry: bool, update_genres: bool, make_smartlists: bool, colors_on: bool, overwrite: bool,
                from_analysis: bool, min_conf: f64) -> Result<Json, Error> {
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    let text = library::traktor::read_text(&path)?;
    let mut con = db()?;
    let mut scanned = std::collections::HashSet::new();
    for r in con.query("SELECT path FROM tracks", &[]).map_err(sql)? {
        match &r[0] {
            Value::Text(s) => { scanned.insert(s.clone()); }
            _ => return bad_value(),
        }
    }
    if scanned.is_empty() {
        return tk::exit("Nothing scanned yet. Run `uv run dj-track-analyzer scan <music folder>` and `tag` first.");
    }
    let analysed = if from_analysis { analysed_genres(&mut con)? } else { HashMap::new() };
    let predicted: HashMap<String, i64> = if colors_on { predicted_colours(&mut con, min_conf)?.into_iter().collect() } else { HashMap::new() };
    let no_genre = if from_analysis { "no_genre_from_analysis" } else { "no_genre_tag_in_file" };
    let mut stats: Vec<(String, Json)> = vec![("collection".into(), Json::Str(path.display().to_string()))];
    let mut keys: Vec<&str> = vec!["traktor_tracks", "matched_scanned_tracks"];
    if update_genres {
        keys.extend(["genres_updated", "already_up_to_date"]);
    }
    for k in &keys {
        stats.push((k.to_string(), Json::Int(0)));
    }
    if update_genres {
        if from_analysis {
            stats.push(("genres_from".into(), Json::Str("the analysis (files' tags left as they are)".into())));
        }
        stats.push((no_genre.into(), Json::Int(0)));
    }
    if colors_on {
        for k in ["colours_set", "colours_kept", "no_colour_prediction"] {
            stats.push((k.into(), Json::Int(0)));
        }
    }
    let (genre_held, colour_held) = (held_paths("genre")?, held_paths("colour")?);
    let mut examples: Vec<String> = vec![];
    let mut seen: Vec<String> = vec![];
    let mut traktor_colors: Vec<(String, i64)> = vec![];
    let mut guessed: Vec<(String, i64)> = vec![];
    let new_text = if update_genres || colors_on {
        let a = library::write::SyncIn {
            scanned: scanned.clone(), analysed: if from_analysis { Some(analysed.clone()) } else { None }, predicted,
            genre_held, colour_held, update_genres, colors: colors_on, overwrite_colors: overwrite, names: colors(),
        };
        let p = library::write::sync(&text, &a)?;
        let Some(t) = p.text else {
            return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
        };
        let names = ["traktor_tracks", "matched_scanned_tracks", "genres_updated", "already_up_to_date", no_genre,
                     "colours_set", "colours_kept", "no_colour_prediction"];
        for (k, n) in names.iter().zip(p.counts) {
            if let Some(e) = stats.iter_mut().find(|(x, _)| x == k) {
                e.1 = Json::Int(n as i64);
            }
        }
        for k in &p.held_order {
            tk::put(&mut stats, k, Json::Int(p.counts[if *k == "genre_held" { 8 } else { 9 }] as i64));
        }
        examples = p.examples;
        seen = p.genres_seen;
        traktor_colors = p.traktor_colors;
        guessed = p.guessed;
        t
    } else {
        text.clone()
    };
    if !update_genres && make_smartlists {
        for p in &scanned {
            let g = if from_analysis { analysed.get(p).cloned() } else if Path::new(p).exists() { library::write::file_genre(p) } else { None };
            if let Some(g) = g {
                for x in g.split(';') {
                    let x = library::py::strip(x);
                    if !x.is_empty() && !seen.iter().any(|s| s == x) {
                        seen.push(x.to_string());
                    }
                }
            }
        }
    }
    if colors_on && !dry {
        for (p, c) in &traktor_colors {
            con.execute("UPDATE tracks SET traktor_color=? WHERE path=?",
                        &[Value::Text(COLOR_NAMES[*c as usize - 1].into()), Value::Text(p.clone())]).map_err(sql)?;
        }
        con.commit().map_err(sql)?;
    }
    let mut new_text = new_text;
    if make_smartlists {
        let rules: Vec<String> = dj_rules()?.into_iter().map(|r| r.name).collect(); // smartlist_folder's universe
        let mut known: HashMap<String, String> = HashMap::new();
        for r in known_genres()? {
            known.entry(py_lower(&r)).or_insert(r);
        }
        let mut other: Vec<&String> = seen.iter().filter(|g| !known.contains_key(&py_lower(g))).collect();
        other.dedup();
        let mut lists: Vec<String> = seen.iter().filter_map(|g| known.get(&py_lower(g)).cloned()).collect();
        lists.sort();
        lists.dedup();
        if !other.is_empty() {
            stats.push(("genre_tags_without_smartlist".into(), Json::Int(other.len() as i64)));
        }
        if !lists.is_empty() {
            let (t, replaced) = library::traktor::install_smartlists(&new_text, &lists, &rules, GENRE_FOLDER)?;
            new_text = t;
            let mut shown = lists.clone();
            shown.sort_by_cached_key(|s| py_lower(s));
            stats.push(("smartlists".into(), Json::List(shown.into_iter().map(Json::Str).collect())));
            stats.push(("smartlist_folder".into(), Json::Str(format!("{} ({})", GENRE_FOLDER, if replaced { "replaced" } else { "added" }))));
        } else {
            stats.push(("smartlists".into(), Json::List(vec![])));
            stats.push(("note".into(), Json::Str("No genre tags found in the scanned files yet. Run `uv run dj-track-analyzer tag` first.".into())));
        }
    }
    stats.push(("examples".into(), Json::List(examples.into_iter().map(Json::Str).collect())));
    tk::save(&path, &text, &new_text, &mut stats, dry, tk::BACKUP_PREFIX)?;
    let changed = stats.iter().any(|(k, v)| k == "changed" && v.truthy());
    if changed && !dry && !guessed.is_empty() {
        let mut g = Con::open(&db_path()).map_err(sql)?;
        let rows: Vec<(Value, Value)> = guessed.iter().map(|(p, c)| (Value::Text(p.clone()), Value::Int(*c))).collect();
        colledit::add_guesses(&mut g, &rows)?;
        g.commit().map_err(sql)?;
    }
    Ok(Json::Object(stats))
}

// ---- sync -------------------------------------------------------------------------------------------------------

const SYNC_STEPS: [&str; 7] = ["tracks", "genres", "hype", "cues", "grids", "crates", "samples"];
const SYNC_LAST: &str = "sync-last.json";
const GRIDS_WRITTEN: &str = "grids-last-written.json";
const COPY_STEPS: [&str; 7] = ["tracks", "genres", "colours", "cues", "grids", "playlists", "samples"];
const COPY_LAST: &str = "copy-last.json";
const TRAKTOR_UNDO: &str = "uv run dj-track-analyzer traktor --undo";

fn system_exit(e: &Error) -> Option<String> {
    match e {
        Error::Py(m) => m.strip_prefix("SystemExit: ").map(str::to_string),
        _ => None,
    }
}

/// trackfiles.NothingToSync: sync_tracks found nothing to add or relink (the samples and copy steps word it their own way;
/// any other SystemExit, such as the library not found, passes through as it is).
fn nothing_to_sync(e: &Error) -> bool {
    system_exit(e).is_some_and(|m| m.starts_with("every analysed track is in ") && m.ends_with(" and no moved files were found"))
}

fn table_exists(con: &mut Con, t: &str) -> Result<bool, Error> {
    Ok(!con.query("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", &[Value::Text(t.into())]).map_err(sql)?.is_empty())
}

fn exec(con: &mut Con, s: &str, p: &[Value]) -> Result<(), Error> {
    con.execute(s, p).map_err(sql)
}

/// cues._plan_db()'s tables.
fn cue_tables(con: &mut Con) -> Result<(), Error> {
    exec(con, "CREATE TABLE IF NOT EXISTS cue_plan (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)", &[])?;
    exec(con, "CREATE TABLE IF NOT EXISTS cue_written (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)", &[])?;
    exec(con, "CREATE TABLE IF NOT EXISTS cue_ignore (path TEXT, hotcue INTEGER, from_ms REAL, to_ms REAL, at TEXT)", &[])
}

/// gridfix._plan_db()'s tables.
fn grid_tables(con: &mut Con) -> Result<(), Error> {
    exec(con, "CREATE TABLE IF NOT EXISTS grid_plan (path TEXT PRIMARY KEY, bpm REAL, grid_ms REAL, shift_ms REAL, at TEXT)", &[])?;
    exec(con, "CREATE TABLE IF NOT EXISTS grid_ignore (path TEXT PRIMARY KEY, bpm REAL, grid_ms REAL, at TEXT)", &[])
}

/// cues._num: a float, or an int below 2**53.
fn js_num(v: Option<&Json>) -> Option<f64> {
    match v? {
        Json::Float(f) => Some(*f),
        Json::Int(i) if i.unsigned_abs() < 1 << 53 => Some(*i as f64),
        _ => None,
    }
}

/// cues._hot: an int that fits i64 (below 2**63 - 1).
fn js_hot(v: Option<&Json>) -> Option<i64> {
    match v? {
        Json::Int(i) if *i < i64::MAX => Some(*i),
        _ => None,
    }
}

fn js_list<'a>(o: &'a Json, k: &str) -> Option<&'a [Json]> {
    match jget(o, k) {
        None => Some(&[]),
        Some(Json::List(l)) => Some(l),
        _ => None,
    }
}

/// cues._plain_plan: the plan as crates/library takes it, or None where Python's own code would answer.
fn plain_plan(plan: &Json) -> Option<library::cues::Plan> {
    use library::cues::{Add, Move, Plan, Remove};
    if !matches!(plan, Json::Object(_)) {
        return None;
    }
    let s = |v: Option<&Json>| match v { Some(Json::Str(s)) => Some(s.clone()), _ => None };
    let mut out = Plan::default();
    for a in js_list(plan, "add")? {
        if !matches!(a, Json::Object(_)) {
            return None;
        }
        let slot = match jget(a, "slot") { None | Some(Json::Null) => None, v => Some(js_hot(v)?) };
        let source = match jget(a, "source") {
            Some(v) if v.truthy() => Some(s(Some(v))?),
            _ => None,
        };
        out.add.push(Add { name: s(jget(a, "name"))?, kind: s(jget(a, "type"))?, ms: js_num(jget(a, "ms"))?,
                           len_ms: js_num(jget(a, "len_ms"))?, slot, hand: jget(a, "hand").is_some_and(|h| h.truthy()), source });
    }
    for m in js_list(plan, "move")? {
        if !matches!(m, Json::Object(_)) {
            return None;
        }
        out.moves.push(Move { hotcue: js_hot(jget(m, "hotcue"))?, from_ms: js_num(jget(m, "from_ms"))?, to_ms: js_num(jget(m, "to_ms"))? });
    }
    for r in js_list(plan, "remove")? {
        if !matches!(r, Json::Object(_)) {
            return None;
        }
        let name = match jget(r, "name")? { Json::Null => None, Json::Str(n) => Some(n.clone()), _ => return None };
        out.remove.push(Remove { hotcue: js_hot(jget(r, "hotcue"))?, kind: s(jget(r, "type"))?, ms: js_num(jget(r, "ms"))?, name });
    }
    out.renumber = jget(plan, "renumber").is_some_and(|v| v.truthy());
    Some(out)
}

/// todo_plans' move of cues-last-written.json's {"plans": {path: {grid, plan, at}}} into cue_written (INSERT OR
/// IGNORE, committed). A file Python only logs about (unreadable, not JSON, a key missing) or one it would raise on
/// is Python's.
fn old_written(con: &mut Con, last: &Path) -> Result<(), Error> {
    let Ok(text) = std::fs::read_to_string(last) else { return bad_value() };
    let Ok(d) = pyjson::loads(&text) else { return bad_value() };
    let Some(Json::Object(plans)) = jkey(&d, "plans") else { return bad_value() };
    let cell = |v: Option<&Json>| -> Result<Value, Error> {
        Ok(match v {
            Some(Json::Str(s)) => Value::Text(s.clone()),
            Some(Json::Int(i)) => Value::Int(*i),
            Some(Json::Bool(b)) => Value::Int(*b as i64),
            Some(Json::Float(f)) => Value::Real(*f),
            Some(Json::Null) => Value::Null,
            _ => return bad_value(),
        })
    };
    let mut rows = vec![];
    for (p, t) in plans {
        let (Json::Object(_), Some(plan)) = (t, jkey(t, "plan")) else { return bad_value() };
        rows.push([Value::Text(p.clone()), cell(jkey(t, "grid"))?, Value::Text(pyjson::dumps(plan)), cell(jkey(t, "at"))?]);
    }
    cue_tables(con)?;
    for r in rows {
        exec(con, "INSERT OR IGNORE INTO cue_written VALUES (?,?,?,?)", &r)?;
    }
    con.commit().map_err(sql)
}

/// cues.todo_plans(restore=True): (path, todo) in plans()'s order, then the written approvals' new cues; and whether
/// cue_plan has rows. Every plan in a shape crates/library takes (else Python's).
fn cue_todo(con: &mut Con) -> Result<(Vec<(String, library::cues::Todo)>, bool), Error> {
    use library::cues::Todo;
    let mut out: Vec<(String, Todo)> = vec![];
    let row = |r: &[Value]| -> Result<(String, String, Json), Error> {
        let (Value::Text(p), Value::Text(g), Value::Text(pl)) = (&r[0], &r[1], &r[2]) else { return bad_value() };
        Ok((p.clone(), g.clone(), crate::fail::loads(pl)?))
    };
    let mut pending = false;
    if table_exists(con, "cue_plan")? {
        for r in con.query("SELECT * FROM cue_plan", &[]).map_err(sql)? {
            let (p, grid, plan) = row(&r)?;
            let Some(plan) = plain_plan(&plan) else { return bad_value() };
            pending = true;
            out.retain(|(x, _)| *x != p);
            out.push((p, Todo { grid, plan, bpm: None, restore: false }));
        }
    }
    let written = table_exists(con, "cue_written")?;
    let rows = if written { con.query("SELECT * FROM cue_written", &[]).map_err(sql)? } else { vec![] };
    let last = host::home().join("cues-last-written.json");
    let rows = if rows.is_empty() && last.exists() {
        // once: the approvals written before cue_written existed, moved in
        old_written(con, &last)?;
        con.query("SELECT * FROM cue_written", &[]).map_err(sql)?
    } else {
        rows
    };
    for r in rows {
        let (p, grid, plan) = row(&r)?;
        if !matches!(plan, Json::Object(_)) {
            return bad_value();
        }
        let add = jget(&plan, "add").cloned().unwrap_or(Json::List(vec![]));
        if out.iter().any(|(x, _)| *x == p) || !add.truthy() {
            continue;
        }
        let Some(plan) = plain_plan(&Json::Object(vec![("add".into(), add)])) else { return bad_value() };
        out.push((p, Todo { grid, plan, bpm: None, restore: true }));
    }
    Ok((out, pending))
}

/// gridfix.plans(): (path, bpm, grid_ms, shift_ms, at) with the numbers as Python's pass takes them.
type GridRow = (String, f64, f64, f64, Value);

fn grid_todo(con: &mut Con) -> Result<Vec<GridRow>, Error> {
    if !table_exists(con, "grid_plan")? {
        return Ok(vec![]);
    }
    let mut out: Vec<GridRow> = vec![];
    for r in con.query("SELECT * FROM grid_plan", &[]).map_err(sql)? {
        let n = |v: &Value| match v { Value::Real(f) => Ok(*f), Value::Int(i) if i.unsigned_abs() < 1 << 53 => Ok(*i as f64), _ => bad_value() };
        let Value::Text(p) = &r[0] else { return bad_value() };
        out.push((p.clone(), n(&r[1])?, n(&r[2])?, n(&r[3])?, r[4].clone()));
    }
    Ok(out)
}

/// An analysed track or a sample for sync_tracks: (path, title, artist, size).
struct Known {
    path: String,
    title: Option<String>,
    artist: Option<String>,
    size: Option<i64>,
}

/// trackfiles.known(): analysed tracks (no error) whose file is on disk.
fn known_tracks(con: &mut Con) -> Result<Vec<Known>, Error> {
    let mut out = vec![];
    for r in con.query("SELECT path, size, artist, title FROM tracks WHERE error IS NULL", &[]).map_err(sql)? {
        let t = |v: &Value| match v { Value::Text(s) => Ok(Some(s.clone())), Value::Null => Ok(None), _ => bad_value() };
        let Value::Text(p) = &r[0] else { return bad_value() };
        let size = match &r[1] { Value::Int(i) => Some(*i), Value::Null => None, _ => return bad_value() };
        let (artist, title) = (t(&r[2])?, t(&r[3])?);
        if Path::new(p).is_file() {
            out.push(Known { path: library::text::nfc(p), title, artist, size });
        }
    }
    Ok(out)
}

/// traktor.sync_tracks(nml, dry_run, tracks, relink).
fn sync_tracks(nml: Option<&str>, dry: bool, tracks: &[Known], relink: bool) -> Result<Vec<(String, Json)>, Error> {
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    let text = library::traktor::read_text(&path)?;
    let sc = library::tracks::scan(&text)?;
    let present: std::collections::HashSet<String> = sc.present.iter().cloned().collect();
    let missing = if relink { sc.missing } else { vec![] };
    let mut miss_in = vec![];
    for (_, n, z) in &missing {
        miss_in.push((n.clone(), match z { Some(z) => Some(i64::try_from(*z).map_err(un)?), None => None }));
    }
    let tr: Vec<(String, Option<i64>)> = tracks.iter().map(|t| (t.path.clone(), t.size)).collect();
    let p = library::plans::plan(&present, &miss_in, &tr);
    let mut moves: Vec<(String, String)> = vec![]; // a dict: a key seen again keeps its place, takes the new path
    for &(m, t) in &p.moves {
        let (k, v) = (missing[m].0.clone(), tracks[t].path.clone());
        match moves.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = v,
            None => moves.push((k, v)),
        }
    }
    let adds: Vec<&Known> = p.adds.iter().map(|&i| &tracks[i]).collect();
    let file = |tag: &str| library::traktor::get(&library::traktor::attrs(tag), "FILE").unwrap_or("").to_string();
    let ex_moves: Vec<(String, String)> = moves.iter().take(10).map(|(k, v)| (file(k), v.clone())).collect();
    let add_paths: Vec<String> = adds.iter().map(|t| t.path.clone()).collect();
    let strs = |v: &[String]| Json::List(v.iter().cloned().map(Json::Str).collect());
    let mut stats: Vec<(String, Json)> = vec![
        ("collection".into(), Json::Str(path.display().to_string())),
        ("relinked".into(), Json::Int(moves.len() as i64)),
        ("added".into(), Json::Int(adds.len() as i64)),
        ("examples".into(), strs(&library::plans::examples(&ex_moves, &add_paths))),
        ("add_paths".into(), strs(&add_paths)),
    ];
    if !p.ambiguous.is_empty() {
        stats.push(("moved_but_ambiguous".into(), strs(&p.ambiguous[..p.ambiguous.len().min(20)])));
    }
    let ladds: Vec<library::tracks::Add> = adds.iter().map(|t| library::tracks::Add {
        path: t.path.clone(), title: t.title.clone(), artist: t.artist.clone(), size: t.size.map(i128::from),
    }).collect();
    let e = library::tracks::edit(&text, &moves, &ladds, &sc.vols)?;
    if !e.no_volume.is_empty() {
        stats.push(("left_for_traktor".into(),
                    Json::Str(format!("{} on a drive Traktor has no tracks from yet: add them in Traktor", e.no_volume.len()))));
        let n = moves.len() - e.no_volume.iter().filter(|x| moves.iter().any(|(_, v)| v == *x)).count();
        tk::put(&mut stats, "relinked", Json::Int(n as i64));
        tk::put(&mut stats, "added", Json::Int(e.added as i64));
    }
    if moves.is_empty() && adds.is_empty() {
        return tk::exit("every analysed track is in Traktor and no moved files were found");
    }
    tk::save(&path, &text, &e.text, &mut stats, dry, tk::BACKUP_PREFIX)?;
    Ok(stats)
}

fn has_collection(text: &str) -> bool {
    text.find("<COLLECTION").is_some_and(|c0| text[c0..].contains("</COLLECTION>"))
}

/// cues.apply(nml, dry_run, restore=True) on Traktor, with the plans read up front (cue_todo). pending: the tracks
/// the sync's preview adds (cues.PENDING_TRACKS).
/// restore: cues.apply(restore=True), which opens the plans' tables up front; without it (the copy's other="only")
/// they're made only by a write.
fn sync_cues(nml: Option<&str>, dry: bool, todo: Vec<(String, library::cues::Todo)>, pending: &[String], restore: bool) -> Result<Vec<(String, Json)>, Error> {
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    if restore {
        let mut con = db()?;
        cue_tables(&mut con)?;
        con.commit().map_err(sql)?;
    }
    if todo.is_empty() {
        return tk::exit("Nothing to write: every approved cue is in place.");
    }
    let text = library::traktor::read_text(&path)?;
    let n_new = todo.iter().filter(|(_, t)| !t.restore).count() as i64;
    let map: HashMap<String, library::cues::Todo> = todo.into_iter().collect();
    if !has_collection(&text) {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    }
    let pass = library::cues::cues_write(&text, &map)?;
    let Some(new) = pass.text else { return bad_value() };
    let mut c = pass.counts.map(|n| n as i64);
    let mut examples = pass.examples;
    let mut done: Vec<String> = vec![];
    for d in pass.done {
        if !done.contains(&d) {
            done.push(d);
        }
    }
    if dry {
        for p in pending {
            let Some(t) = map.get(p) else { continue };
            let r = library::cues::resolve(&[], &t.plan, t.bpm.unwrap_or(120.0))?;
            for &(i, slot) in &r.adds {
                let a = &t.plan.add[i];
                examples.push(format!("{}: + {} at {} in slot {}{} (track added by this sync)", library::write::path_name(p), a.name,
                                      library::cues::clock(a.ms / 1000.0)?, slot + 1,
                                      a.source.as_ref().map(|s| format!(" (from {s})")).unwrap_or_default()));
            }
            c[1] += r.adds.len() as i64;
            c[0] += !r.adds.is_empty() as i64;
        }
    }
    let regridded = pass.skipped.iter().filter(|s| s.contains("beat grid changed")).count() as i64;
    let mut stats: Vec<(String, Json)> = vec![("collection".into(), Json::Str(path.display().to_string()))];
    for (k, v) in ["tracks", "cues_added", "cues_moved", "cues_renumbered", "cues_deleted"].iter().zip(c) {
        stats.push((k.to_string(), Json::Int(v)));
    }
    stats.push(("skipped".into(), Json::List(pass.skipped.into_iter().map(Json::Str).collect())));
    stats.push(("not_in_collection".into(), Json::Int(n_new - done.len() as i64 - regridded)));
    stats.push(("changes".into(), Json::List(examples.into_iter().map(Json::Str).collect())));
    let mut unticked = vec![];
    if !dry && !done.is_empty() {
        // what you left unticked, from the cues as they are before this write (never in the way of the write)
        let todo: Vec<(String, String, Vec<f64>)> = done.iter().map(|p| (p.clone(), map[p].grid.clone(), map[p].plan.add.iter().map(|a| a.ms).collect())).collect();
        match rbsync::tk_grids(&path).and_then(|g| cues::unticked(&todo, &g)) {
            Ok(u) => unticked = u,
            Err(Error::Py(m)) if !m.starts_with("SystemExit: ") => host::log(&format!("Unticked suggestions not recorded: {}", m.split_once(": ").map_or(m.as_str(), |x| x.1))),
            Err(e) => return Err(e),
        }
    }
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    let changed = stats.iter().any(|(k, v)| k == "changed" && v.truthy()) || (dry && c[1] > 0);
    tk::put(&mut stats, "changed", Json::Bool(changed));
    if !dry && changed {
        let mut con = db()?;
        cue_tables(&mut con)?;
        for p in &done {
            exec(&mut con, "INSERT OR REPLACE INTO cue_written SELECT * FROM cue_plan WHERE path=?", &[Value::Text(p.clone())])?;
            exec(&mut con, "DELETE FROM cue_plan WHERE path=?", &[Value::Text(p.clone())])?;
        }
        con.commit().map_err(sql)?;
        colledit::log_feedback(&mut con, "cue_unticked", &unticked)?;
        con.commit().map_err(sql)?;
        stats.push(("undo".into(), Json::Str(TRAKTOR_UNDO.into())));
    }
    Ok(stats)
}

/// cues._grid_key(bpm, grid_ms).
fn grid_key(bpm: f64, grid_ms: f64) -> String {
    format!("bars-3|{bpm:.4}|{grid_ms:.3}")
}

fn shift_ms_in(o: &mut Json, k: &str, shift: f64) -> Result<(), Error> {
    if let Json::Object(f) = o
        && let Some((_, v)) = f.iter_mut().find(|(n, _)| n == k)
    {
        let x = js_num(Some(v)).ok_or(Error::Unsupported("ms".into()))?;
        *v = Json::Float(library::tempo::py_round(x + shift, 3));
        return Ok(());
    }
    bad_value()
}

/// gridfix._shift_cue_rows: the track's cue approval and ignored corrections moved with its grid.
fn shift_cue_rows(con: &mut Con, path: &str, shift: f64, bpm: f64, new_grid: f64) -> Result<(), Error> {
    let rows = con.query("SELECT grid, plan FROM cue_plan WHERE path=?", &[Value::Text(path.into())]).map_err(sql)?;
    if let Some(r) = rows.first() {
        let Value::Text(pl) = &r[1] else { return bad_value() };
        let mut pl = crate::fail::loads(pl)?;
        if let Json::Object(f) = &mut pl {
            for (k, v) in f.iter_mut() {
                match (k.as_str(), v) {
                    ("add" | "remove", Json::List(l)) => for a in l { shift_ms_in(a, "ms", shift)? },
                    ("move", Json::List(l)) => for m in l {
                        shift_ms_in(m, "from_ms", shift)?;
                        shift_ms_in(m, "to_ms", shift)?;
                    },
                    _ => {}
                }
            }
        }
        exec(con, "UPDATE cue_plan SET grid=?, plan=? WHERE path=?",
             &[Value::Text(grid_key(bpm, new_grid)), Value::Text(pyjson::dumps(&pl)), Value::Text(path.into())])?;
    }
    exec(con, "UPDATE cue_ignore SET from_ms=from_ms+?, to_ms=to_ms+? WHERE path=?",
         &[Value::Real(shift), Value::Real(shift), Value::Text(path.into())])
}

/// gridfix.apply(nml, dry_run) on Traktor, with its _after_write.
fn sync_grids(nml: Option<&str>, dry: bool, todo: &[GridRow]) -> Result<Vec<(String, Json)>, Error> {
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    let mut con = db()?;
    grid_tables(&mut con)?;
    con.commit().map_err(sql)?;
    if todo.is_empty() {
        return tk::exit("Nothing approved yet: approve grid fixes in the web page (uv run dj-track-analyzer web).");
    }
    let text = library::traktor::read_text(&path)?;
    if !has_collection(&text) {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    }
    let map: HashMap<String, (f64, f64, f64)> = todo.iter().map(|(p, b, g, s, _)| (p.clone(), (*b, *g, *s))).collect();
    let pass = library::cues::grid_write(&text, &map)?;
    let Some(new) = pass.text else { return bad_value() };
    let strs = |v: Vec<String>| Json::List(v.into_iter().map(Json::Str).collect());
    let mut stats: Vec<(String, Json)> = vec![
        ("collection".into(), Json::Str(path.display().to_string())),
        ("tracks".into(), Json::Int(pass.counts[0] as i64)), ("cues_moved".into(), Json::Int(pass.counts[1] as i64)),
        ("skipped".into(), strs(pass.skipped)), ("changes".into(), strs(pass.examples)),
    ];
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    let changed = stats.iter().any(|(k, v)| k == "changed" && v.truthy());
    if dry || !changed {
        return Ok(stats);
    }
    // _after_write: (path, shift, bpm, new grid) in the order written, a path once
    let mut done: Vec<(String, f64, f64, f64)> = vec![];
    for (p, bpm, g) in pass.done {
        let shift = map[&p].2;
        match done.iter_mut().find(|d| d.0 == p) {
            Some(d) => *d = (p, shift, bpm, g),
            None => done.push((p, shift, bpm, g)),
        }
    }
    let backup = stats.iter().find(|(k, _)| k == "backup").map(|(_, v)| v.clone()).unwrap_or(Json::Null);
    let done: Vec<(String, Json, f64, f64)> = done.into_iter().map(|(p, s, b, g)| (p, Json::Float(s), b, g)).collect();
    grids_after_write(&mut con, todo, &done, backup)?;
    stats.push(("undo".into(), Json::Str(TRAKTOR_UNDO.into())));
    Ok(stats)
}

/// gridfix._after_write: the approvals remembered for an undo, your cue approvals moved along, the plans dropped.
/// done: (path, shift as the writer made it, bpm, new grid) in the order written.
fn grids_after_write(con: &mut Con, todo: &[GridRow], done: &[(String, Json, f64, f64)], backup: Json) -> Result<(), Error> {
    let con = &mut *con;
    cue_tables(con)?;
    let ps: Vec<Value> = done.iter().map(|d| Value::Text(d.0.clone())).collect();
    let q = vec!["?"; ps.len()].join(",");
    let rows = |con: &mut Con, t: &str| -> Result<Json, Error> {
        Ok(Json::List(con.query(&format!("SELECT * FROM {t} WHERE path IN ({q})"), &ps).map_err(sql)?.iter()
            .map(|r| Json::List(r.iter().map(value_json).collect())).collect()))
    };
    let plans: Vec<(String, Json)> = done.iter().map(|d| {
        let r = todo.iter().find(|t| t.0 == d.0).expect("a written track is one of the plans");
        (d.0.clone(), Json::Object(vec![("bpm".into(), Json::Float(r.1)), ("grid_ms".into(), Json::Float(r.2)),
                                         ("shift_ms".into(), Json::Float(r.3)), ("at".into(), value_json(&r.4))]))
    }).collect();
    let before = Json::Object(vec![("backup".into(), backup), ("plans".into(), Json::Object(plans)),
                                   ("cue_plan".into(), rows(con, "cue_plan")?), ("cue_ignore".into(), rows(con, "cue_ignore")?)]);
    std::fs::write(host::home().join(GRIDS_WRITTEN), pyjson::dumps(&before))?;
    for (p, shift, bpm, g) in done {
        let sh = match shift { Json::Int(i) => *i as f64, Json::Float(f) => *f, _ => return bad_value() };
        shift_cue_rows(con, p, sh, *bpm, *g)?;
    }
    con.commit().map_err(sql)?;
    for d in done {
        exec(con, "DELETE FROM grid_plan WHERE path=?", &[Value::Text(d.0.clone())])?;
    }
    con.commit().map_err(sql)?;
    let items: Vec<(Value, Json)> = done.iter().map(|(p, shift, _, _)| {
        let r = todo.iter().find(|t| t.0 == *p).expect("a written track is one of the plans");
        (Value::Text(p.clone()), Json::Object(vec![("bpm".into(), Json::Float(r.1)), ("grid_ms".into(), Json::Float(r.2)),
                                                   ("shift_ms".into(), shift.clone())]))
    }).collect();
    colledit::log_feedback(con, "grid_written", &items)?;
    con.commit().map_err(sql)
}

/// web.sample_root() with Traktor chosen.
fn sample_root() -> Result<PathBuf, Error> {
    if tk::app()? == "rekordbox" {
        return rbsync::sample_root();
    }
    let p = match tk::find_collection(None) {
        Ok(c) => match library::write::setting(&c, "Browser.Dir.Loops") {
            Some(v) if !v.is_empty() => library::find::mac_path(&v)?,
            _ => None,
        },
        Err(e) if system_exit(&e).is_some() => None,
        Err(e) => return Err(e),
    };
    Ok(match p.filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var("HOME").map_err(un)?).join("Music").join("Traktor Samples"),
    })
}

/// The files `root.rglob("* from bar *.wav")` yields (symlinked folders not followed).
fn saved_sample_files(root: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.ends_with(".wav") && n[..n.len() - 4].contains(" from bar ") {
            out.push(e.path().display().to_string());
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            saved_sample_files(&e.path(), out);
        }
    }
}

fn path_stem(p: &str) -> String {
    let n = library::write::path_name(p);
    match n.rfind('.') {
        Some(i) if i > 0 && i < n.len() - 1 => n[..i].to_string(),
        _ => n.to_string(),
    }
}

/// sync._samples on Traktor.
fn sync_samples(nml: Option<&str>, dry: bool) -> Result<Vec<(String, Json)>, Error> {
    let mut con = webread::saved_db()?; // web._saved_db(): new samples read by their comment
    let mut rows = vec![];
    for r in con.query("SELECT file, src_name FROM saved_sample", &[]).map_err(sql)? {
        let Value::Text(f) = &r[0] else { return bad_value() };
        rows.push(f.clone());
    }
    let gone: Vec<&String> = rows.iter().filter(|f| !Path::new(f.as_str()).is_file()).collect();
    if !gone.is_empty() && !dry {
        for f in &gone {
            exec(&mut con, "DELETE FROM saved_sample WHERE file=?", &[Value::Text((*f).clone())])?;
        }
        con.commit().map_err(sql)?;
    }
    let mut files: Vec<String> = rows.iter().filter(|f| Path::new(f.as_str()).is_file()).cloned().collect();
    library::collection::sort_paths(&mut files, WIN)?;
    let mut out: Vec<(String, Json)> = vec![
        ("forgotten".into(), Json::Int(gone.len() as i64)),
        ("forgotten_examples".into(), Json::List(gone.iter().take(10).map(|f| Json::Str(library::write::path_name(f).into())).collect())),
    ];
    if files.is_empty() {
        let why = if gone.is_empty() { String::new() } else { format!(" ({} saved earlier no longer exist on disk, so they're forgotten)", gone.len()) };
        return tk::exit(format!("no loops saved on the page to add{why}. Samples already in the other DJ app aren't copied by this step"));
    }
    let mut tracks = vec![];
    for f in &files {
        let size = std::fs::metadata(f)?.len();
        tracks.push(Known { path: f.clone(), title: Some(path_stem(f)), artist: None, size: Some(i64::try_from(size).map_err(un)?) });
    }
    match sync_tracks(nml, dry, &tracks, false) {
        Ok(r) => {
            out.extend(r);
            Ok(out)
        }
        Err(e) if nothing_to_sync(&e) => tk::exit(format!("every saved sample is already in Traktor{}",
            if gone.is_empty() { String::new() } else { format!("; {} gone, forgotten", gone.len()) })),
        Err(e) => Err(e),
    }
}

/// traktor.undo(nml, force) with this backup prefix: the backup restored.
fn traktor_undo(nml: Option<&str>, force: bool, prefix: &str) -> Result<String, Error> {
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(false, "these changes")?;
    Ok(library::write::undo(&path, force, prefix)?.display().to_string())
}

/// grids-last-written.json as gridfix.undo_write reads it: None where it's missing or not JSON; a shape Python would
/// raise on is a hand-off (checked before the undo restores anything).
fn grids_written() -> Result<Option<Json>, Error> {
    let Ok(t) = std::fs::read_to_string(host::home().join(GRIDS_WRITTEN)) else { return Ok(None) };
    let Ok(v) = pyjson::loads(&t) else { return Ok(None) };
    let ok = matches!(v, Json::Object(_)) && (match jget(&v, "plans") {
        Some(Json::Object(ps)) => ps.iter().all(|(_, p)| ["bpm", "grid_ms", "shift_ms", "at"].iter().all(|k| jget(p, k).is_some_and(|x| json_value(x).is_some()))),
        _ => false,
    }) && ["cue_plan", "cue_ignore"].iter().all(|k| match jget(&v, k) {
        Some(Json::List(rows)) => rows.iter().all(|r| matches!(r, Json::List(c) if c.iter().all(|x| json_value(x).is_some()))),
        _ => false,
    });
    if !ok {
        return bad_value();
    }
    Ok(Some(v))
}

fn json_value(v: &Json) -> Option<Value> {
    Some(match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Int(*b as i64),
        Json::Int(i) => Value::Int(*i),
        Json::Float(f) => Value::Real(*f),
        Json::Str(s) => Value::Text(s.clone()),
        _ => return None,
    })
}

/// gridfix.undo_write(nml) on Traktor: the backup restored.
fn undo_write(nml: Option<&str>, rekordbox: bool) -> Result<String, Error> {
    Ok(undo_write_n(nml, rekordbox)?.0)
}

/// gridfix.undo_write(nml): the backup restored and how many grid approvals came back (None: none were saved for it).
fn undo_write_n(nml: Option<&str>, rekordbox: bool) -> Result<(String, Option<usize>), Error> {
    let rf = if rekordbox { rbsync::undo(None, false)? } else { traktor_undo(nml, false, tk::BACKUP_PREFIX)? };
    let Some(saved) = grids_written()? else { return Ok((rf, None)) };
    if jget(&saved, "backup") != Some(&Json::Str(rf.clone())) {
        return Ok((rf, None));
    }
    let Some(Json::Object(plans)) = jget(&saved, "plans") else { return bad_value() };
    let mut con = db()?;
    grid_tables(&mut con)?;
    for (p, v) in plans {
        let f = |k: &str| json_value(jget(v, k).expect("checked")).expect("checked");
        exec(&mut con, "INSERT OR REPLACE INTO grid_plan VALUES (?,?,?,?,?)",
             &[Value::Text(p.clone()), f("bpm"), f("grid_ms"), f("shift_ms"), f("at")])?;
    }
    con.commit().map_err(sql)?;
    cue_tables(&mut con)?;
    let ps: Vec<Value> = plans.iter().map(|(p, _)| Value::Text(p.clone())).collect();
    let q = vec!["?"; ps.len()].join(",");
    exec(&mut con, &format!("DELETE FROM cue_plan WHERE path IN ({q})"), &ps)?;
    exec(&mut con, &format!("DELETE FROM cue_ignore WHERE path IN ({q})"), &ps)?;
    for (t, qs) in [("cue_plan", "?,?,?,?"), ("cue_ignore", "?,?,?,?,?")] {
        let Some(Json::List(rows)) = jget(&saved, t) else { return bad_value() };
        for r in rows {
            let Json::List(c) = r else { return bad_value() };
            let vals: Vec<Value> = c.iter().map(|x| json_value(x).expect("checked")).collect();
            exec(&mut con, &format!("INSERT INTO {t} VALUES ({qs})"), &vals)?;
        }
    }
    con.commit().map_err(sql)?;
    let _ = std::fs::remove_file(host::home().join(GRIDS_WRITTEN));
    Ok((rf, Some(plans.len())))
}

/// sync.undo. On Traktor the crates step's backup is setplan's (collection.nml.before-set-…); on Rekordbox every
/// step's is master.db's.
fn sync_undo(nml: Option<&str>, force: bool, copy: bool) -> R {
    let app = tk::app()?;
    let rb = app == "rekordbox";
    let app_name = if rb { "Rekordbox" } else { "Traktor" };
    let f = host::home().join(if copy { COPY_LAST } else { SYNC_LAST });
    let last = match std::fs::read_to_string(&f).ok().map(|t| pyjson::loads(&t)) {
        Some(Ok(v)) => v,
        _ => return tk::exit(if copy { "No copy to undo." } else { "No sync to undo." }),
    };
    if !matches!(last, Json::Object(_)) {
        return bad_value();
    }
    match jget(&last, "app") {
        Some(Json::Str(a)) if *a == app => {}
        Some(Json::Str(a)) => return tk::exit(format!("The last sync wrote to {}; choose it on the Setup tab to undo it.",
                                                     match a.as_str() { "rekordbox" => "Rekordbox", "traktor" => "Traktor", a => a })),
        None | Some(Json::Null) => return tk::exit("The last sync wrote to None; choose it on the Setup tab to undo it."),
        _ => return bad_value(),
    }
    let Some(Json::List(steps)) = jget(&last, "steps") else { return bad_value() };
    let mut all: Vec<(String, String)> = vec![];
    for w in steps {
        let (Some(Json::Str(s)), Some(Json::Str(b))) = (jget(w, "step"), jget(w, "backup")) else { return bad_value() };
        all.push((s.clone(), b.clone()));
    }
    let todo: Vec<&(String, String)> = all.iter().rev().filter(|(_, b)| !Path::new(&format!("{b}.restored")).exists()).collect();
    if !copy && todo.iter().any(|(s, _)| s == "grids") {
        grids_written()?;
    }
    let forced = |i: usize| force || i > 0 || todo.len() < all.len();
    let mut restored: Vec<Json> = vec![];
    for (i, (s, b)) in todo.iter().enumerate() {
        let rf = if s == "grids" && !copy {
            undo_write(nml, rb)?
        } else if rb {
            rbsync::undo(None, forced(i))?
        } else {
            let prefix = if s == "crates" { sp::BACKUP_PREFIX } else { tk::BACKUP_PREFIX };
            traktor_undo(nml, forced(i), prefix)?
        };
        if rf != *b {
            return tk::exit(format!("Undo stopped: restored {rf}, expected the sync's {b} (another write happened since). \
                                     Restored so far: {}.", restored.len() + 1));
        }
        restored.push(Json::Str(s.clone()));
    }
    std::fs::remove_file(&f)?;
    print_json(&Json::Object(vec![("undone".into(), Json::List(restored)), ("app".into(), Json::Str(app_name.into()))]));
    Ok(Done::Code(ExitCode::SUCCESS))
}

/// `sync` (sync.run / sync.undo): Traktor here, Rekordbox in rbsync, --copy into Traktor in sync_copy. What a step would hand to Python
/// (trained genres with Smartlists, the cue model for new approvals, a saved sample not listed yet, plans in a shape
/// of their own) is found before the first step writes.
fn sync(ns: &Namespace, note: &dyn Fn()) -> R {
    let rb = tk::app()? == "rekordbox";
    note();
    let nml = opt_str(ns, "nml")?;
    let nml = nml.as_deref();
    let copy = truthy(ns, "copy");
    if truthy(ns, "undo") {
        return sync_undo(nml, truthy(ns, "force"), copy);
    }
    let dry = truthy(ns, "dry_run");
    if copy && !rb {
        return sync_copy(ns, nml, dry);
    }
    let names: &[&str] = if copy { &COPY_STEPS } else { &SYNC_STEPS };
    let steps: Vec<String> = match get(ns, "only") {
        Json::Str(s) if !s.is_empty() => s.split(',').map(str::to_string).collect(),
        Json::Str(_) | Json::Null => names.iter().map(|s| s.to_string()).collect(),
        _ => return internal(),
    };
    let bad: Vec<&str> = steps.iter().map(String::as_str).filter(|s| !names.contains(s)).collect();
    if !bad.is_empty() {
        return tk::exit(format!("Unknown step(s) {}: choose from {}.", bad.join(", "), names.join(", ")));
    }
    if rb {
        return if copy { rbsync::copy(ns, nml, dry, &steps) } else { rbsync::sync(ns, nml, dry, &steps) };
    }
    tk::check_closed(dry, "the sync")?;
    let has = |s: &str| steps.iter().any(|x| x == s);
    let mut con = db()?;
    let known = if has("tracks") { known_tracks(&mut con)? } else { vec![] };
    let (mut cue_plans, pending_plans) = if has("cues") || has("grids") { cue_todo(&mut con)? } else { (vec![], false) };
    if has("cues") && !dry && pending_plans {
        cues::models_ready()?; // new approvals: _unticked asks the cue model what was left unticked
    }
    let grids = if has("grids") { grid_todo(&mut con)? } else { vec![] };
    drop(con);
    let mut out_steps: Vec<(String, Json)> = vec![];
    let mut changed = false;
    let mut written: Vec<(String, String)> = vec![];
    let mut pending: Vec<String> = vec![];
    let res = (|| -> Result<(), Error> {
        for s in &steps {
            host::log(&format!("Sync: {s}{}", if dry { " (preview)" } else { "" }));
            let r = match s.as_str() {
                "tracks" => sync_tracks(nml, dry, &known, true),
                "genres" => traktor_sync(nml, dry, true, true, true, false, false, 0.0).map(|j| match j {
                    Json::Object(o) => o,
                    _ => vec![],
                }),
                "hype" => db().and_then(|mut c| hype_write(&mut c, nml, dry, false, false, false, true)).map(|j| match j {
                    Json::Object(o) => o,
                    _ => vec![],
                }),
                "cues" => sync_cues(nml, dry, std::mem::take(&mut cue_plans), &pending, true),
                "grids" => sync_grids(nml, dry, &grids),
                "crates" => {
                    let ns2: Namespace = vec![("warmup_max_hype".into(), Json::Int(5)), ("peak_min_hype".into(), Json::Int(8)),
                                              ("closing_min_hype".into(), Json::Int(6))];
                    crates_build(&ns2, None, nml).and_then(|(_, _, cs)| crates_to_traktor(&cs, None, nml, dry)).map(|j| match j {
                        Json::Object(o) => o,
                        _ => vec![],
                    })
                }
                _ => sync_samples(nml, dry),
            };
            let mut r = match r {
                Ok(r) => r,
                Err(e) => match system_exit(&e) {
                    Some(m) => {
                        tk::put(&mut out_steps, s, Json::Object(vec![("skipped".into(), Json::Str(m))]));
                        continue;
                    }
                    None => return Err(e),
                },
            };
            r.retain(|(k, _)| k != "undo");
            if let Some((_, Json::List(a))) = r.iter().find(|(k, _)| k == "add_paths")
                && dry
                && !a.is_empty()
            {
                pending = a.iter().filter_map(|x| match x { Json::Str(s) => Some(s.clone()), _ => None }).collect();
            }
            r.retain(|(k, _)| k != "add_paths");
            changed |= r.iter().any(|(k, v)| k == "changed" && v.truthy());
            if let Some((_, b)) = r.iter().find(|(k, _)| k == "backup")
                && b.truthy()
            {
                let Json::Str(b) = b else { return bad_value() };
                written.push((s.clone(), b.clone()));
            }
            tk::put(&mut out_steps, s, Json::Object(r));
        }
        Ok(())
    })();
    sync_finish(ns, dry, false, res, out_steps, changed, &written, "traktor")
}

/// The end of sync.run: the record for the undo (sync-last.json or copy-last.json), then the report.
#[allow(clippy::too_many_arguments)]
fn sync_finish(ns: &Namespace, dry: bool, copy: bool, res: Result<(), Error>, out_steps: Vec<(String, Json)>, changed: bool,
               written: &[(String, String)], app: &str) -> R {
    let (name, other) = if app == "rekordbox" { ("Rekordbox", "Traktor") } else { ("Traktor", "Rekordbox") };
    let mut undo = None;
    if !written.is_empty() {
        let rec = Json::Object(vec![("app".into(), Json::Str(app.into())), ("steps".into(), Json::List(
            written.iter().map(|(s, b)| Json::Object(vec![("step".into(), Json::Str(s.clone())), ("backup".into(), Json::Str(b.clone()))])).collect()))]);
        std::fs::write(host::home().join(if copy { COPY_LAST } else { SYNC_LAST }), pyjson::dumps_indent_n(&rec, true, 1))?;
        undo = Some(format!("uv run dj-track-analyzer sync --undo{}", if copy { " --copy" } else { "" }));
    }
    res?;
    let from = copy.then_some(other);
    if truthy(ns, "json") {
        let mut o = vec![("app".to_string(), Json::Str(name.into())), ("dry_run".into(), Json::Bool(dry)),
                         ("steps".into(), Json::Object(out_steps)), ("changed".into(), Json::Bool(changed))];
        if let Some(f) = from {
            o.push(("from".into(), Json::Str(f.into())));
        }
        if let Some(u) = undo {
            o.push(("undo".into(), Json::Str(u)));
        }
        print_json(&Json::Object(o));
    } else {
        println!("{}", library::plans::text(name, from, dry, &library::plans::steps_of(&out_steps), undo.as_deref()));
    }
    Ok(Done::Code(ExitCode::SUCCESS))
}

// ---- sync --copy: Rekordbox's library into Traktor --------------------------------------------------------------

/// rekordbox.RB_TO_OUR: Rekordbox's colour ID on our 1-7 scale.
fn rb_to_our(c: i64) -> Option<i64> {
    Some(match c { 2 => 1, 3 => 2, 4 => 3, 5 | 6 => 4 + (c == 6) as i64, 7 => 5, 8 => 6, 1 => 7, _ => return None })
}

const AUDIO_EXTS: [&str; 9] = [".mp3", ".wav", ".flac", ".aiff", ".aif", ".m4a", ".ogg", ".opus", ".wma"];

/// What sync._source and rekordbox.playlists read from Rekordbox, read once (master.db doesn't change while a copy
/// writes Traktor). Err: the SystemExit message finding master.db raised.
struct RbSource {
    path: PathBuf,
    rows: library::rekordbox::Rows,
    /// rekordbox._live: (track ID, file on disk, index in rows.tracks), a dict by ID
    live: Vec<(String, String, usize)>,
}

fn rb_val<'a>(r: &'a library::rekordbox::Row, k: &str) -> &'a library::rekordbox::Val {
    r.iter().find(|(n, _)| *n == k).map(|(_, v)| v).unwrap_or(&library::rekordbox::Val::Null)
}

fn rb_text(v: &library::rekordbox::Val) -> Result<String, Error> {
    match v {
        library::rekordbox::Val::Text(s) => Ok(s.clone()),
        _ => bad_value(),
    }
}

fn rb_source(db: Option<&str>) -> Result<Result<RbSource, String>, Error> {
    let path = match library::find::find_database(&tk::settings(), db) {
        Ok(p) => PathBuf::from(p),
        Err(e) => return match system_exit(&e) { Some(m) => Ok(Err(m)), None => bad_value() },
    };
    let rows = library::rekordbox::load(&path).map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's database: {e}")))?;
    rb_from(path, rows).map(Ok)
}

/// rekordbox._live over master.db's rows.
fn rb_from(path: PathBuf, rows: library::rekordbox::Rows) -> Result<RbSource, Error> {
    let mut live: Vec<(String, String, usize)> = vec![];
    for (i, t) in rows.tracks.iter().enumerate() {
        let id = rb_text(rb_val(t, "id"))?;
        let p = library::text::nfc(&rb_text(rb_val(t, "path"))?);
        let ext = library::py::splitext_ext(&p).to_lowercase();
        if !p.is_empty() && Path::new(&p).is_file() && AUDIO_EXTS.contains(&ext.as_str()) {
            match live.iter_mut().find(|x| x.0 == id) {
                Some(x) => (x.1, x.2) = (p, i),
                None => live.push((id, p, i)),
            }
        }
    }
    Ok(RbSource { path, rows, live })
}

/// (key, raw path, genre, colour) per track, a dict by key: sync._values.
type Values = Vec<(String, String, Option<String>, Option<i64>)>;

fn values_put(out: &mut Values, at: &mut HashMap<String, usize>, v: (String, String, Option<String>, Option<i64>)) {
    match at.get(&v.0) {
        Some(&i) => out[i] = v,
        None => {
            at.insert(v.0.clone(), out.len());
            out.push(v);
        }
    }
}

/// sync._source: Rekordbox's values.
fn rb_values(src: &Result<RbSource, String>) -> Result<Values, Error> {
    let rb = match src {
        Ok(rb) => rb,
        Err(m) => return tk::exit(format!("Couldn't read Rekordbox: {m}")),
    };
    let (mut out, mut at) = (vec![], HashMap::new());
    for (_, p, i) in &rb.live {
        let t = &rb.rows.tracks[*i];
        let genre = match rb_val(t, "genre") {
            library::rekordbox::Val::Null => None,
            v => Some(library::py::strip(&rb_text(v)?).to_string()).filter(|g| !g.is_empty()),
        };
        let colour = match rb_val(t, "color") {
            library::rekordbox::Val::Int(c) => rb_to_our(*c),
            _ => return bad_value(),
        };
        values_put(&mut out, &mut at, (library::text::nfc(p), p.clone(), genre, colour));
    }
    Ok(out)
}

/// sync._values("traktor", nml): through ElementTree, as Python reads it.
fn tk_values(nml: Option<&str>) -> Result<Values, Error> {
    let path = tk::find_collection(nml)?;
    let doc = parse_nml(&std::fs::read(&path)?)?;
    let Some(c) = doc.find(doc.root, "COLLECTION") else { return bad_value() };
    let (mut out, mut at) = (vec![], HashMap::new());
    for e in doc.iter(c, "ENTRY") {
        let Some(loc) = doc.find(e, "LOCATION") else { continue };
        let Some(raw) = library::traktor::location_paths(&doc.els[loc].attrs).into_iter().find(|p| Path::new(p).is_file()) else { continue };
        let info = doc.find(e, "INFO").map(|i| &doc.els[i]);
        let genre = info.and_then(|i| i.get("GENRE")).map(|g| library::py::strip(g).to_string()).filter(|g| !g.is_empty());
        let c = info.and_then(|i| i.get("COLOR")).unwrap_or("");
        let colour = if library::py::isdigit(c) {
            let Some(n) = library::py::int(c) else { return bad_value() };
            (1..=7).contains(&n).then_some(n as i64)
        } else {
            None
        };
        values_put(&mut out, &mut at, (library::text::nfc(&raw), raw, genre, colour));
    }
    Ok(out)
}

/// sync._sorted_out on Rekordbox's files: (tracks, samples, recordings left out).
fn rb_sorted_out(src: &Values) -> Result<(Vec<String>, Vec<String>, usize), Error> {
    let one = |n: &str| library::find::recording_dirs(&tk::settings(), None, &[n.to_string()]);
    let rec = one("Browser.Dir.Recordings")?;
    let loops: Vec<String> = one("Browser.Dir.Loops")?.into_iter().filter(|d| !rec.contains(d)).collect();
    let sampler = rbsync::sampler()?;
    let keys: Vec<String> = src.iter().map(|v| v.0.clone()).collect();
    Ok(library::plans::sorted_out(&keys, &rec, &loops, &sampler))
}

fn stem_known(files: &[String]) -> Result<Vec<Known>, Error> {
    files.iter().map(|p| Ok(Known { path: p.clone(), title: Some(path_stem(p)), artist: None,
                                     size: Some(i64::try_from(std::fs::metadata(p)?.len()).map_err(un)?) })).collect()
}

fn copy_tracks(nml: Option<&str>, dry: bool, src: &Result<RbSource, String>) -> Result<Vec<(String, Json)>, Error> {
    let (files, _, n_rec) = rb_sorted_out(&rb_values(src)?)?;
    let tracks = stem_known(&files)?;
    match sync_tracks(nml, dry, &tracks, false) {
        Ok(mut r) => {
            if n_rec > 0 {
                r.push(("recordings_left_out".into(), Json::Int(n_rec as i64)));
            }
            Ok(r)
        }
        Err(e) if nothing_to_sync(&e) => tk::exit(format!("every track in Rekordbox is already in Traktor{}",
            if n_rec > 0 { format!(" ({n_rec} recordings left out)") } else { String::new() })),
        Err(e) => Err(e),
    }
}

fn copy_samples(nml: Option<&str>, dry: bool, src: &Result<RbSource, String>) -> Result<Vec<(String, Json)>, Error> {
    let (_, samples, _) = rb_sorted_out(&rb_values(src)?)?;
    if samples.is_empty() {
        return tk::exit("Rekordbox has no samples in its collection");
    }
    let tracks = stem_known(&samples)?;
    match sync_tracks(nml, dry, &tracks, false) {
        Err(e) if nothing_to_sync(&e) => tk::exit("every sample in Rekordbox is already in Traktor"),
        r => r,
    }
}

/// traktor.set_genres / set_colors (genres: true / false) with sync._diff's changes.
fn copy_field(nml: Option<&str>, dry: bool, src: &Result<RbSource, String>, genres: bool) -> Result<Vec<(String, Json)>, Error> {
    let s = rb_values(src)?;
    let t = tk_values(nml)?;
    let by: HashMap<&str, usize> = s.iter().enumerate().map(|(i, v)| (v.0.as_str(), i)).collect();
    let mut gch: Vec<(String, Option<String>, String)> = vec![];
    let mut cch: Vec<(String, Option<i64>, i64)> = vec![];
    for (k, raw, g, c) in &t {
        let Some(&i) = by.get(k.as_str()) else { continue };
        if genres {
            if let Some(n) = &s[i].2 && Some(n) != g.as_ref() {
                gch.push((raw.clone(), g.clone(), n.clone()));
            }
        } else if let Some(n) = s[i].3 && Some(n) != *c {
            cch.push((raw.clone(), *c, n));
        }
    }
    let (what, n) = if genres { ("genre", gch.len()) } else { ("colour", cch.len()) };
    if n == 0 {
        return tk::exit(format!("every track has Rekordbox's {what} already (or Rekordbox has none)"));
    }
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    let text = library::traktor::read_text(&path)?;
    let pass = if genres { library::write::set_genres(&text, &gch)? } else {
        let names: Vec<String> = COLOR_NAMES.iter().map(|s| s.to_string()).collect();
        library::write::set_colors(&text, &cch, &names)?
    };
    let Some(new) = pass.text else {
        return tk::exit(format!("{} doesn't look like a Traktor collection (no COLLECTION section).", path.display()));
    };
    let key = if genres { "genres_changed" } else { "colours_changed" };
    let mut stats: Vec<(String, Json)> = vec![
        ("collection".into(), Json::Str(path.display().to_string())), (key.into(), Json::Int(pass.changed as i64)),
        ("skipped_changed_since".into(), Json::Int(pass.skipped as i64)),
        ("not_in_collection".into(), Json::Int(n as i64 - pass.done as i64)),
        ("changes".into(), Json::List(pass.examples.into_iter().map(Json::Str).collect())),
    ];
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    let changed = stats.iter().any(|(k, v)| k == "changed" && v.truthy());
    if !genres && changed && !dry && !pass.paths.is_empty() && db_path().exists() {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        let ps: Vec<Value> = pass.paths.into_iter().map(Value::Text).collect();
        colledit::accept_guesses(&mut con, &ps)?;
        con.commit().map_err(sql)?;
    }
    Ok(stats)
}

/// One Traktor track as cues.grids(nml, ungridded=True) has it, for other_app_plans: (nogrid, bpm, grid_ms, held slots).
type TkGrid = (bool, f64, f64, Vec<i64>);

fn tk_grids_ungridded(text: &str) -> Result<Vec<(String, std::rc::Rc<TkGrid>)>, Error> {
    let (Some(c0), Some(c1)) = (text.find("<COLLECTION"), text.find("</COLLECTION>")) else { return bad_value() };
    let body = if c1 >= c0 { &text[c0..c1] } else { "" };
    let mut out: Vec<(String, std::rc::Rc<TkGrid>)> = vec![];
    let num = |v: Option<&str>| library::py::float(v.unwrap_or("")).map_or_else(bad_value, Ok);
    for e in library::traktor::entries(body) {
        let tag = |n: &str| library::traktor::search_tag(e, n, 0).map(|(a, b)| library::traktor::attrs(&e[a..b]));
        let (Some(loc), Some(tm)) = (tag("LOCATION"), tag("TEMPO")) else { continue };
        let cues: Vec<library::traktor::Attrs> = library::traktor::findall_tags(e, "CUE_V2").into_iter().map(library::traktor::attrs).collect();
        let get = |a: &library::traktor::Attrs, k: &str| library::traktor::get(a, k).map(str::to_string);
        let b = get(&tm, "BPM").filter(|b| !b.is_empty()).unwrap_or("0".into());
        let Some(bpm) = library::py::float(&b) else { continue };
        let mut held = vec![];
        for c in &cues {
            let t = get(c, "TYPE");
            if t.as_deref() == Some("4") {
                continue;
            }
            num(library::traktor::get(c, "START"))?;
            if matches!(t.as_deref(), Some("5")) {
                num(Some(library::traktor::get(c, "LEN").filter(|l| !l.is_empty()).unwrap_or("0")))?;
            }
            let h = match library::traktor::get(c, "HOTCUE") {
                None => -1,
                Some(h) => i64::try_from(library::py::int(h).map_or_else(bad_value, Ok)?).map_err(un)?,
            };
            held.push(h);
        }
        let g = cues.iter().find(|c| library::traktor::get(c, "TYPE") == Some("4"));
        let d = match g {
            Some(g) if bpm > 0.0 => (false, bpm, num(library::traktor::get(g, "START"))?, held),
            _ => (true, bpm.max(0.0), 0.0, held),
        };
        let d = std::rc::Rc::new(d);
        for p in library::traktor::location_paths(&loc) {
            match out.iter_mut().find(|x| x.0 == p) {
                Some(x) => x.1 = d.clone(),
                None => out.push((p, d.clone())),
            }
        }
    }
    Ok(out)
}

/// cues.apply(nml, dry_run, other="only") on Traktor: Rekordbox's hot cues into free slots.
fn copy_cues(nml: Option<&str>, dry: bool, rb: &Result<Vec<(String, library::rekordbox::Grid)>, String>, pending: &[String]) -> Result<Vec<(String, Json)>, Error> {
    use library::cues::{Add, Plan, Todo};
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    tk::check_closed(dry, "these changes")?;
    let src = match rb {
        Ok(g) => g,
        Err(m) => return tk::exit(format!("Couldn't read the other app's cues: {m}")),
    };
    let mut dst = tk_grids_ungridded(&library::traktor::read_text(&path)?)?;
    for p in pending {
        if !dst.iter().any(|x| x.0 == *p) {
            dst.push((p.clone(), std::rc::Rc::new((true, 0.0, 0.0, vec![]))));
        }
    }
    let mut todo: Vec<(String, Todo)> = vec![];
    for (p, d) in &dst {
        let Some((_, s)) = src.iter().find(|x| x.0 == *p) else { continue };
        let mut cues: Vec<&library::rekordbox::GridCue> = s.cues.iter().collect();
        cues.sort_by(|a, b| a.ms.partial_cmp(&b.ms).unwrap_or(std::cmp::Ordering::Equal));
        let mut add = vec![];
        for c in cues {
            if !(0..=7).contains(&c.hotcue) || d.3.iter().any(|h| *h >= 0 && *h == c.hotcue) {
                continue;
            }
            let name = match &c.name {
                library::rekordbox::Val::Null => String::new(),
                library::rekordbox::Val::Text(n) if library::py::strip(n).to_lowercase() == "n.n." => String::new(),
                library::rekordbox::Val::Text(n) => n.clone(),
                _ => return bad_value(),
            };
            add.push(Add { name, kind: if c.loop_ { "loop" } else { "cue" }.into(), ms: c.ms,
                           len_ms: c.bars.unwrap_or(0.0) * 4.0 * 60000.0 / s.bpm, slot: Some(c.hotcue), hand: true,
                           source: Some("Rekordbox".into()) });
        }
        if !add.is_empty() {
            let grid = if d.0 { "nogrid".to_string() } else { grid_key(d.1, d.2) };
            todo.push((p.clone(), Todo { grid, plan: Plan { add, ..Plan::default() }, bpm: (s.bpm != 0.0).then_some(s.bpm), restore: true }));
        }
    }
    sync_cues(nml, dry, todo, pending, false)
}

#[derive(Clone)]
struct RbList {
    path: String,
    name: String,
    files: Vec<String>,
}

type GenreField = (Vec<(String, Vec<String>)>, i64);

/// rekordbox.genre_field: ({genre: sorted files}, sorted by genre; tracks with several genres ("A; B") counted).
fn rb_genre_field(rb: &RbSource) -> Result<GenreField, Error> {
    let several = regex::Regex::new(r"[;,]| / ").map_err(un)?;
    let mut genres: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> = Default::default();
    let mut multi = 0;
    for (_, p, i) in &rb.live {
        let g = match rb_val(&rb.rows.tracks[*i], "genre") {
            v if !v.truthy() => String::new(),
            library::rekordbox::Val::Text(t) => library::py::strip(t).to_string(),
            _ => return bad_value(),
        };
        if g.is_empty() {
            continue;
        }
        if several.is_match(&g) {
            multi += 1;
            continue;
        }
        genres.entry(g).or_default().insert(p.clone());
    }
    Ok((genres.into_iter().map(|(g, v)| (g, v.into_iter().collect())).collect(), multi))
}

/// rb_source(None), its "not found" raised as Python's SystemExit.
fn rb_source_or_exit() -> Result<RbSource, Error> {
    match rb_source(None)? {
        Ok(rb) => Ok(rb),
        Err(m) => tk::exit(m),
    }
}

/// rekordbox.playlists: every playlist with tracks on disk, this app's own folders left out.
fn rb_playlists(rb: &RbSource) -> Result<Vec<RbList>, Error> {
    use library::rekordbox::Val;
    let int = |v: &Val| match v { Val::Int(i) => Ok(*i), _ => bad_value() };
    let live: HashMap<&str, &str> = rb.live.iter().map(|(id, p, _)| (id.as_str(), p.as_str())).collect();
    let mut children: Vec<(String, Vec<usize>)> = vec![];
    for (i, p) in rb.rows.playlists.iter().enumerate() {
        let parent = rb_text(rb_val(p, "parent"))?;
        match children.iter_mut().find(|x| x.0 == parent) {
            Some(x) => x.1.push(i),
            None => children.push((parent, vec![i])),
        }
    }
    let mut songs: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    for s in &rb.rows.songs {
        songs.entry(rb_text(rb_val(s, "playlist"))?).or_default().push((int(rb_val(s, "no"))?, rb_text(rb_val(s, "track"))?));
    }
    const OWN: [&str; 3] = ["Genres (Track Analyzer)", "Sets (Track Analyzer)", "Crates (Track Analyzer)"];
    fn walk(rb: &RbSource, children: &[(String, Vec<usize>)], songs: &HashMap<String, Vec<(i64, String)>>, live: &HashMap<&str, &str>,
            parent: &str, path: &mut Vec<String>, out: &mut Vec<RbList>) -> Result<(), Error> {
        let Some((_, kids)) = children.iter().find(|x| x.0 == parent) else { return Ok(()) };
        let mut kids: Vec<(i64, usize)> = kids.iter().map(|&i| match rb_val(&rb.rows.playlists[i], "seq") {
            library::rekordbox::Val::Int(s) => Ok((*s, i)),
            _ => bad_value(),
        }).collect::<Result<_, _>>()?;
        kids.sort_by_key(|k| k.0);
        for (_, i) in kids {
            let p = &rb.rows.playlists[i];
            let name = rb_text(rb_val(p, "name"))?;
            let attr = match rb_val(p, "attribute") { library::rekordbox::Val::Int(a) => Some(*a), _ => None };
            if attr == Some(1) && !OWN.contains(&name.as_str()) {
                path.push(name);
                walk(rb, children, songs, live, &rb_text(rb_val(p, "id"))?, path, out)?;
                path.pop();
            } else if attr == Some(0) {
                let mut ss = songs.get(&rb_text(rb_val(p, "id"))?).cloned().unwrap_or_default();
                ss.sort_by_key(|s| s.0);
                let mut found: Vec<String> = vec![];
                for (_, t) in ss {
                    if let Some(f) = live.get(t.as_str()) && !found.iter().any(|x| x == f) {
                        found.push(f.to_string());
                    }
                }
                if !found.is_empty() {
                    let mut full = path.clone();
                    full.push(name.clone());
                    out.push(RbList { path: full.join(" / "), name, files: found });
                }
            }
        }
        Ok(())
    }
    let mut out = vec![];
    walk(rb, &children, &songs, &live, "root", &mut vec![], &mut out)?;
    Ok(out)
}

/// sync._copy_playlists into Traktor, with _listed.
fn copy_playlists(nml: Option<&str>, dry: bool, src: &Result<RbSource, String>, pending: &[String]) -> Result<Vec<(String, Json)>, Error> {
    let rb = match src {
        Ok(rb) => rb,
        Err(m) => return tk::exit(format!("Couldn't read Rekordbox's playlists: {m}")),
    };
    let lists: Vec<RbList> = rb_playlists(rb)?.into_iter().filter(|p| !p.path.starts_with("From ")).collect();
    if lists.is_empty() {
        return tk::exit("Rekordbox has no playlists with tracks on disk");
    }
    let folder = "From Rekordbox (Track Analyzer)";
    let pend: std::collections::HashSet<String> = pending.iter().map(|p| library::text::nfc(p)).collect();
    let path = tk::find_collection(nml)?;
    tk::refuse_if_tempo_view(&path)?;
    let text = library::traktor::read_text(&path)?;
    let doc = parse_nml(text.as_bytes())?;
    let mut by_path: HashMap<String, String> = HashMap::new();
    for (k, ps) in set_entry_paths(&doc)? {
        for p in ps {
            by_path.insert(library::text::nfc(&p), k.clone());
        }
    }
    let (mut new, mut written, mut missing) = (text.clone(), vec![], 0i64);
    for p in &lists {
        let keys: Vec<Option<&String>> = p.files.iter().map(|f| by_path.get(&library::text::nfc(f))).collect();
        missing += keys.iter().filter(|k| k.is_none()).count() as i64;
        let keys: Vec<String> = keys.into_iter().flatten().cloned().collect();
        new = sp::with_playlist(&new, &p.path, Some(&sp::playlist_node(&p.path, &keys, folder)), folder, false)?.0;
        let later = p.files.iter().filter(|f| { let n = library::text::nfc(f); pend.contains(&n) && !by_path.contains_key(&n) }).count() as i64;
        tk::put(&mut written, &p.path, Json::Int(keys.len() as i64 + later));
        missing -= later;
    }
    let items: Vec<(String, i64)> = written.iter().map(|(n, v)| (n.clone(), match v { Json::Int(i) => *i, _ => 0 })).collect();
    let mut stats = vec![("folder".to_string(), Json::Str(folder.into())), ("playlists".into(), Json::Object(written)),
                         ("not_in_this_app".into(), Json::Int(missing))];
    tk::save(&path, &text, &new, &mut stats, dry, tk::BACKUP_PREFIX)?;
    stats.push(("playlists_copied".into(), Json::Int(items.len() as i64)));
    stats.push(("changes".into(), Json::List(library::plans::listed(folder, &items).into_iter().map(Json::Str).collect())));
    Ok(stats)
}

/// sync.run(copy=True) into Traktor: Rekordbox's library. Rekordbox is read before the first step writes (a
/// master.db Python would read otherwise is handed off there).
fn sync_copy(ns: &Namespace, nml: Option<&str>, dry: bool) -> R {
    let steps: Vec<String> = match get(ns, "only") {
        Json::Str(s) if !s.is_empty() => s.split(',').map(str::to_string).collect(),
        Json::Str(_) | Json::Null => COPY_STEPS.iter().map(|s| s.to_string()).collect(),
        _ => return internal(),
    };
    let bad: Vec<&str> = steps.iter().map(String::as_str).filter(|s| !COPY_STEPS.contains(s)).collect();
    if !bad.is_empty() {
        return tk::exit(format!("Unknown step(s) {}: choose from {}.", bad.join(", "), COPY_STEPS.join(", ")));
    }
    tk::check_closed(dry, "the copy")?;
    let has = |s: &str| steps.iter().any(|x| x == s);
    let src = rb_source(None)?;
    let rb_grids = if has("cues") {
        match &src {
            Ok(rb) => Ok(library::rekordbox::grids(&rb.path, false, library::text::nfc)
                .map_err(|e| Error::Py(format!("ValueError: Couldn't read Rekordbox's grids: {e}")))?),
            Err(m) => Err(m.clone()),
        }
    } else {
        Ok(vec![])
    };
    if has("playlists") && let Ok(rb) = &src {
        rb_playlists(rb)?;
    }
    let mut out_steps: Vec<(String, Json)> = vec![];
    let mut changed = false;
    let mut written: Vec<(String, String)> = vec![];
    let mut pending: Vec<String> = vec![];
    let res = (|| -> Result<(), Error> {
        for s in &steps {
            host::log(&format!("Sync: {s}{}", if dry { " (preview)" } else { "" }));
            let r = match s.as_str() {
                "tracks" => copy_tracks(nml, dry, &src),
                "genres" => copy_field(nml, dry, &src, true),
                "colours" => copy_field(nml, dry, &src, false),
                "cues" => copy_cues(nml, dry, &rb_grids, &pending),
                "grids" => tk::exit("Rekordbox's beat grids into Traktor aren't copied yet: only Traktor's into Rekordbox"),
                "playlists" => copy_playlists(nml, dry, &src, &pending),
                _ => copy_samples(nml, dry, &src),
            };
            let mut r = match r {
                Ok(r) => r,
                Err(e) => match system_exit(&e) {
                    Some(m) => {
                        tk::put(&mut out_steps, s, Json::Object(vec![("skipped".into(), Json::Str(m))]));
                        continue;
                    }
                    None => return Err(e),
                },
            };
            r.retain(|(k, _)| k != "undo");
            if let Some((_, Json::List(a))) = r.iter().find(|(k, _)| k == "add_paths")
                && dry
                && !a.is_empty()
            {
                pending = a.iter().filter_map(|x| match x { Json::Str(s) => Some(s.clone()), _ => None }).collect();
            }
            r.retain(|(k, _)| k != "add_paths");
            changed |= r.iter().any(|(k, v)| k == "changed" && v.truthy());
            if let Some((_, b)) = r.iter().find(|(k, _)| k == "backup")
                && b.truthy()
            {
                let Json::Str(b) = b else { return bad_value() };
                written.push((s.clone(), b.clone()));
            }
            tk::put(&mut out_steps, s, Json::Object(r));
        }
        Ok(())
    })();
    sync_finish(ns, dry, true, res, out_steps, changed, &written, "traktor")
}

#[cfg(test)]
mod rb_rows_tests {
    //! tests/test_rekordbox.py's plain-rows cases (docs/RUST-tests.md): rekordbox.playlists and genre_field.
    use super::*;
    use library::rekordbox::{Rows, Val};

    fn t(s: &str) -> Val {
        Val::Text(s.into())
    }

    fn rows(dir: &Path) -> (Rows, [String; 3]) {
        let f = ["a", "b", "c"].map(|n| dir.join(format!("{n}.flac")).display().to_string());
        std::fs::write(&f[0], b"").unwrap();
        std::fs::write(&f[1], b"").unwrap(); // c.flac isn't on disk
        let track = |id: &str, p: &str, genre: Option<&str>| vec![("id", t(id)), ("path", t(p)), ("bpm", Val::Null), ("key", Val::Null),
            ("genre", genre.map_or(Val::Null, t)), ("color", Val::Int(0)), ("comment", Val::Null), ("rating", Val::Int(0))];
        let pl = |id: &str, name: &str, attr: i64, parent: &str, seq: i64| vec![("id", t(id)), ("name", t(name)),
            ("attribute", Val::Int(attr)), ("parent", t(parent)), ("seq", Val::Int(seq))];
        let song = |pl: &str, tr: &str, no: i64| vec![("playlist", t(pl)), ("track", t(tr)), ("no", Val::Int(no))];
        let rows = Rows {
            tracks: vec![track("1", &f[0], Some("Techno")), track("2", &f[1], Some("A; B")), track("3", &f[2], None)],
            playlists: vec![pl("10", "DJ", 1, "root", 1), pl("11", "Peak", 0, "10", 1), pl("12", "Smart", 4, "root", 2),
                            pl("13", "Gone", 0, "root", 3), pl("14", "Genres (Track Analyzer)", 1, "root", 4),
                            pl("15", "Techno", 0, "14", 1)],
            songs: vec![song("11", "2", 1), song("11", "1", 2), song("13", "3", 1), song("15", "1", 1)],
            cues: vec![],
        };
        (rows, f)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rb-rows-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn playlists_skip_smart_empty_and_own() {
        let d = tmp("playlists");
        let (r, f) = rows(&d);
        let rb = rb_from(d.join("master.db"), r).unwrap();
        let got: Vec<(String, String, Vec<String>)> =
            rb_playlists(&rb).unwrap().into_iter().map(|p| (p.path, p.name, p.files)).collect();
        assert_eq!(got, vec![("DJ / Peak".to_string(), "Peak".to_string(), vec![f[1].clone(), f[0].clone()])]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn genre_field() {
        let d = tmp("genres");
        let (r, f) = rows(&d);
        let rb = rb_from(d.join("master.db"), r).unwrap();
        assert_eq!(rb_genre_field(&rb).unwrap(), (vec![("Techno".to_string(), vec![f[0].clone()])], 1));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod dj_genre_tests {
    //! tests/test_dj_genres.py: the shipped dj_genres.json (read by `rules_of`, as dj_rules reads it) on made-up
    //! Discogs scores shaped like real tracks from the 2026-11-11 genre audit, so a rule edit that brings back an
    //! old mistake fails here.
    use super::*;

    fn genres(styles: &[(&str, f64)], bpm: Option<f64>) -> Vec<analysis::Genre> {
        let rules = rules_of(include_str!("../../../resources/dj_genres.json")).unwrap();
        let scores: Vec<(String, f64)> = styles.iter().map(|(s, v)| (format!("Electronic---{s}"), *v)).collect();
        analysis::dj_genre(&scores, bpm, &rules, 3)
    }

    fn names(styles: &[(&str, f64)], bpm: f64) -> Vec<String> {
        genres(styles, Some(bpm)).into_iter().map(|g| g.genre).collect()
    }

    #[test]
    fn neo_trance_is_melodic_house_not_trance() {
        // MAEST's Neo Trance on top of modern melodic house (Keinemusik, Adriatique): never Trance
        let got = names(&[("Neo Trance", 0.72), ("Deep Techno", 0.45), ("Progressive House", 0.3)], 124.0);
        assert!(got[0] == "Melodic House & Techno" && !got.iter().any(|g| g == "Trance"), "{got:?}");
        let got = names(&[("Neo Trance", 0.85), ("Deep House", 0.63), ("Progressive House", 0.47), ("Deep Techno", 0.29)], 120.0);
        assert!(got[0] == "Deep House" && !got.iter().any(|g| g == "Trance"), "{got:?}");
    }

    #[test]
    fn trance_style_still_makes_trance() {
        assert_eq!(names(&[("Trance", 0.6), ("Progressive House", 0.2)], 138.0)[0], "Trance");
    }

    #[test]
    fn ambient_has_no_tempo() {
        // a film score read at 124 BPM: Ambient, not left without a genre by a tempo range
        let s = [("Ambient", 0.07), ("Modern Classical", 0.06)];
        assert_eq!(names(&s, 124.0), ["Ambient"]);
        assert_eq!(genres(&s, None).into_iter().map(|g| g.genre).collect::<Vec<_>>(), ["Ambient"]);
    }

    #[test]
    fn downtempo_keeps_its_range() {
        assert_eq!(names(&[("Downtempo", 0.4), ("Trip Hop", 0.2)], 90.0)[0], "Downtempo");
        assert!(genres(&[("Downtempo", 0.4)], Some(130.0))[0].bpm_outside);
    }

    #[test]
    fn psy_split_by_tempo() {
        let psy = [("Psy-Trance", 0.8), ("Goa Trance", 0.3)];
        assert_eq!(names(&psy, 142.0)[0], "Psytrance");
        assert_eq!(names(&psy, 158.0)[0], "Darkpsy");
        assert_eq!(names(&psy, 175.0)[0], "Hi-Tech");
    }

    #[test]
    fn fast_breakbeat_is_drum_and_bass() {
        // the model's top style leads; tempo picks its form: breakbeat at 164 is DnB, not the runner-up Happy Hardcore
        assert_eq!(names(&[("Breakbeat", 0.25), ("Happy Hardcore", 0.20), ("Drum n Bass", 0.19)], 164.0)[0], "Drum and Bass");
        assert_eq!(names(&[("Breakbeat", 0.25), ("Happy Hardcore", 0.20)], 135.0)[0], "Breaks");
    }

    #[test]
    fn fast_techno_is_hard_techno() {
        assert_eq!(names(&[("Techno", 0.4), ("Trance", 0.3)], 150.0)[0], "Hard Techno");
        assert_eq!(names(&[("Techno", 0.4), ("Trance", 0.3)], 130.0)[0], "Techno");
    }

    /// mix_headline_judged_at_timeline_bpm: a whole mix was judged with bpm=None, so bpm_fit let "Psytrance /
    /// Hi-Tech / Darkpsy" through at 145. The timeline's median BPM itself: analysis's pipeline.rs::small_steps.
    #[test]
    fn mix_headline_judged_at_timeline_bpm() {
        let psy = [("Psy-Trance", 0.8), ("Goa Trance", 0.3)];
        let no_bpm = genres(&psy, None);
        assert!(no_bpm.len() > 1 && no_bpm.iter().all(|g| g.score == no_bpm[0].score)); // tempo ignored: a tie
        let at_mix = genres(&psy, Some(145.0));
        assert!(at_mix[0].genre == "Psytrance" && at_mix[1..].iter().all(|g| g.score < at_mix[0].score), "{at_mix:?}");
    }
}

#[cfg(test)]
mod crates_text_tests {
    use super::*;

    /// tests/test_traktor_write.py's crates_text_negative_limit_shows_none (docs/RUST-tests.md, 15-7e2): crates
    /// --limit -3 sliced from the end in Python (all but 3 shown), then said "… and count+3 more".
    #[test]
    fn crates_text_negative_limit_shows_none() {
        let t = SpTrack { path: "/x".into(), artist: Some("A".into()), title: Some("T".into()), bpm: Some(126), camelot: Some("8A".into()),
                          colour: sp::colour_of(Some("Red")).unwrap() as f64, colour_is_yours: true, hype: 9, stars: Some(4),
                          seconds: None, genres: vec![], approachability: Some(0.5), artist_key: "a".into() };
        let cs = [Crate { name: "Peak".into(), rule: "r".into(), order: "o", tracks: (0..5).map(|_| t.clone()).collect() }];
        let text = |limit| crates_text("each track at its own tempo", 5, 5, &cs, limit);
        let neg = text(-3);
        assert!(!neg.contains("A - T") && neg.contains("… and 5 more"), "{neg}");
        let two = text(2);
        assert!(two.matches("A - T").count() == 2 && two.contains("… and 3 more"), "{two}");
        assert!(!text(9).contains("more"));
    }
}
