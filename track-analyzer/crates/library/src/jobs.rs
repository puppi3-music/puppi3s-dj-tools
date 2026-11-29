//! jobs.py's pure parts (docs/RUST.md stage 13-5): the page's job options checked and turned into CLI arguments
//! (`ACTIONS`' builders), `command_line`, and the leaf reads of `setup_status` (collection.db's counts with the
//! stat of each scanned file, the coloured INFO tags in collection.nml, the tempo views, the newest Traktor backup,
//! `_sync_undoable`). The subprocesses, the job table, `state`, `app_label` and the orchestration stay Python until
//! stage 14. Windows: Python's (the path rules there are another flavour). Options are the page's JSON; a value
//! whose `str()` or iteration Python would do differently from here (a float, a list where a str goes) is
//! Unsupported, so Python's own code answers.

use crate::find::repr;
use crate::pathpy as pp;
use crate::py;
use crate::traktor::{Error, Result};
use store::pyjson::{self, Json};
use store::{Sql, Value};

fn uns<T>(what: &str) -> Result<T> {
    Err(Error::Unsupported(what.into()))
}

fn value_err<T>(m: String) -> Result<T> {
    Err(Error::Py(format!("ValueError: {m}")))
}

/// Python's truth value of a JSON value.
fn truthy(v: &Json) -> bool {
    match v {
        Json::Null => false,
        Json::Bool(b) => *b,
        Json::Int(i) => *i != 0,
        Json::Float(x) => *x != 0.0,
        Json::Str(s) => !s.is_empty(),
        Json::List(l) => !l.is_empty(),
        Json::Object(o) => !o.is_empty(),
    }
}

const NONE: Json = Json::Null;

/// `o.get(key)`.
fn get<'a>(o: &'a [(String, Json)], key: &str) -> &'a Json {
    o.iter().rev().find(|(k, _)| k == key).map_or(&NONE, |(_, v)| v)
}

/// `o.get(key, True)` as a truth value.
fn get_true(o: &[(String, Json)], key: &str) -> bool {
    o.iter().rev().find(|(k, _)| k == key).map_or(true, |(_, v)| truthy(v))
}

fn is_true(v: &Json) -> bool {
    matches!(v, Json::Bool(true))
}

/// `str(v)` (also `f"{v}"`) for the values whose text is simple.
fn pystr(v: &Json) -> Result<String> {
    Ok(match v {
        Json::Null => "None".into(),
        Json::Bool(b) => (if *b { "True" } else { "False" }).into(),
        Json::Int(i) => i.to_string(),
        Json::Str(s) => s.clone(),
        _ => return uns("str() of a float, list or dict"),
    })
}

/// `str(o.get(key) or "")`.
fn str_or_empty(o: &[(String, Json)], key: &str) -> Result<String> {
    let v = get(o, key);
    if truthy(v) { pystr(v) } else { Ok(String::new()) }
}

/// `for x in v` of a truthy value: a list's items, a str's characters, a dict's keys.
fn iterate(v: &Json) -> Result<Vec<Json>> {
    Ok(match v {
        Json::List(l) => l.clone(),
        Json::Str(s) => s.chars().map(|c| Json::Str(c.to_string())).collect(),
        Json::Object(o) => o.iter().map(|(k, _)| Json::Str(k.clone())).collect(),
        _ => return uns("iterating a number"),
    })
}

/// `str(Path(s).expanduser())`.
fn expand(s: &str) -> Result<String> {
    let p = pp::path_str(s, false)?;
    if !p.starts_with('~') {
        return Ok(p);
    }
    pp::path_str(&pp::expanduser(&p, false)?, false)
}

fn is_abs(p: &str) -> bool {
    p.starts_with('/')
}

/// pathlib's `name`, `suffix` and `stem` of a `str(Path)`.
fn name(p: &str) -> &str {
    if p == "/" || p == "." { "" } else { p.rsplit('/').next().unwrap_or("") }
}

fn suffix_at(n: &str) -> Option<usize> {
    let i = n.rfind('.')?;
    (i > 0 && i < n.len() - 1).then_some(i)
}

fn suffix(p: &str) -> &str {
    let n = name(p);
    suffix_at(n).map_or("", |i| &n[i..])
}

fn stem(p: &str) -> &str {
    let n = name(p);
    suffix_at(n).map_or(n, |i| &n[..i])
}

fn digits(s: &str, min: usize, max: usize) -> bool {
    let n = s.chars().count();
    n >= min && n <= max && s.chars().all(|c| py::decimal(c).is_some())
}

/// `re.fullmatch(r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d(:\d\d)?", s)` (Unicode `\d`).
fn is_start(s: &str) -> bool {
    let c: Vec<char> = s.chars().collect();
    let d = |i: usize| py::decimal(c[i]).is_some();
    if c.len() != 16 && c.len() != 19 {
        return false;
    }
    let base = (0..4).all(d) && c[4] == '-' && d(5) && d(6) && c[7] == '-' && d(8) && d(9)
        && (c[10] == 'T' || c[10] == ' ') && d(11) && d(12) && c[13] == ':' && d(14) && d(15);
    base && (c.len() == 16 || (c[16] == ':' && d(17) && d(18)))
}

/// `re.fullmatch(r"\d+(:\d{1,2}){0,2}(\.\d+)?", s)`: each digit run reaches the next ':' or '.', so no
/// backtracking choice changes the answer.
fn is_clock(s: &str) -> bool {
    let (head, tail) = match s.split_once('.') {
        Some((h, t)) => (h, Some(t)),
        None => (s, None),
    };
    if let Some(t) = tail {
        if !digits(t, 1, usize::MAX) {
            return false;
        }
    }
    let parts: Vec<&str> = head.split(':').collect();
    parts.len() <= 3 && digits(parts[0], 1, usize::MAX) && parts[1..].iter().all(|p| digits(p, 1, 2))
}

/// What jobs.py reads from its module and the chosen app (the Python side passes them).
pub struct Ctx {
    pub app_name: String,
    pub brew: Option<String>,
    pub audio_exts: Vec<String>,
    pub mix_dir: String,
    /// analysis.install_hint(tool) for ffmpeg and rubberband
    pub hints: Vec<(String, String)>,
}

fn bpm(o: &[(String, Json)]) -> Result<String> {
    let v = get(o, "bpm");
    let x = if !truthy(v) {
        145.0
    } else {
        match v {
            Json::Bool(b) => f64::from(u8::from(*b)),
            Json::Int(i) => *i as f64,
            Json::Float(x) => *x,
            Json::Str(s) => py::float(s).ok_or_else(|| Error::Unsupported("float() of a bad str: Python's message".into()))?,
            _ => return uns("float() of a list"),
        }
    };
    if !(60.0..=250.0).contains(&x) {
        return value_err("BPM must be between 60 and 250".into());
    }
    Ok(crate::tempo::fmt_g(x))
}

fn folders(o: &[(String, Json)]) -> Result<Vec<String>> {
    let v = get(o, "folders");
    let items = if truthy(v) { iterate(v)? } else { vec![] };
    let mut out = vec![];
    for f in &items {
        let raw = pystr(f)?;
        let p = expand(py::strip(&raw))?;
        if py::strip(&raw).is_empty() {
            continue;
        }
        if !is_abs(&p) || !pp::exists(&p)? {
            return value_err(format!("No such folder: {raw} (give the full path, e.g. ~/Music/Tracks)"));
        }
        out.push(pp::resolve(&p)?);
    }
    Ok(out)
}

fn scan(o: &[(String, Json)], ctx: &Ctx) -> Result<Vec<String>> {
    let mut a = vec!["scan".to_string()];
    if truthy(get(o, "traktor")) {
        a.push("--traktor".into());
    }
    a.extend(folders(o)?);
    if a.len() == 1 {
        return value_err(format!("Pick {}'s library, a folder, or both", ctx.app_name));
    }
    if is_true(get(o, "rescan")) {
        a.push("--rescan".into());
    }
    Ok(a)
}

fn model_mode(o: &[(String, Json)]) -> Result<String> {
    let m = str_or_empty(o, "mode")?;
    if !["starter", "both", "mine", "auto"].contains(&m.as_str()) {
        return value_err("mode must be starter, both, mine or auto".into());
    }
    Ok(m)
}

fn genres_train(o: &[(String, Json)]) -> Result<Vec<String>> {
    for (key, flag, what) in [("playlists", "--traktor-playlist", "playlists"), ("genres", "--traktor-genre", "genres")] {
        let v = get(o, key);
        if truthy(v) {
            let mut names = vec![];
            if let Json::List(l) = v {
                for g in l {
                    let s = pystr(g)?;
                    let s = py::strip(&s);
                    if !s.is_empty() {
                        names.push(s.to_string());
                    }
                }
            }
            if names.len() < 2 {
                return value_err(format!("Tick at least 2 {what}"));
            }
            let mut a = vec!["train".to_string()];
            for n in names {
                a.push(flag.into());
                a.push(n);
            }
            return Ok(a);
        }
    }
    let folder = py::strip(&str_or_empty(o, "folder")?).to_string();
    if folder.is_empty() {
        return value_err("Choose the folder with your example tracks (one subfolder or playlist per genre)".into());
    }
    let p = expand(&folder)?;
    if !pp::is_dir(&p)? {
        return value_err(format!("Not a folder: {folder}"));
    }
    let mut a = vec!["train".to_string(), p];
    if is_true(get(o, "by_tag")) {
        a.push("--by-tag".into());
    }
    Ok(a)
}

fn analyze_mix(o: &[(String, Json)], ctx: &Ctx) -> Result<Vec<String>> {
    if py::strip(&str_or_empty(o, "file")?).is_empty() {
        return value_err("Pick a recording".into());
    }
    let p = expand(py::strip(&pystr(get(o, "file"))?))?;
    if !is_abs(&p) || !pp::is_file(&p)? {
        return value_err(format!("No such file: {} (give the full path)", pystr(get(o, "file"))?));
    }
    if !ctx.audio_exts.iter().any(|e| *e == suffix(&p).to_lowercase()) {
        return value_err(format!("{} isn't an audio file", name(&p)));
    }
    std::fs::create_dir_all(&ctx.mix_dir).map_err(Error::Io)?;
    let out = format!("{}/{}.json", ctx.mix_dir.trim_end_matches('/'), stem(&p));
    let start = py::strip(&str_or_empty(o, "start")?).to_string();
    if !start.is_empty() && !is_start(&start) {
        return value_err(format!("Start time as YYYY-MM-DD HH:MM(:SS), not {}", repr(&start)?));
    }
    let tl = get_true(o, "tracklist");
    let sa = get_true(o, "standalone");
    let mut a = vec!["analyze".to_string(), pp::resolve(&p)?];
    if tl {
        a.push("--tracklist".into());
        if !start.is_empty() {
            a.extend(["--start".into(), start]);
        }
    }
    if get_true(o, "highlights") {
        a.push("--highlights".into());
    }
    if tl && !sa {
        a.push("--no-standalone".into());
    }
    if tl && sa && !get_true(o, "standalone_solo") {
        a.push("--no-solo-rework".into());
    }
    if tl && sa && truthy(get(o, "standalone_separate")) {
        a.push("--standalone-separate".into());
    }
    if tl && sa && matches!(get(o, "standalone_style"), Json::Str(s) if s == "clean") {
        a.extend(["--standalone-style".into(), "clean".into()]);
    }
    a.extend(["--json-only".into(), "--out".into(), out]);
    Ok(a)
}

/// `re.split(r"[\r\n]+", s)`.
fn split_lines(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = s;
    loop {
        match rest.find(['\r', '\n']) {
            None => {
                out.push(rest);
                return out;
            }
            Some(i) => {
                out.push(&rest[..i]);
                rest = rest[i..].trim_start_matches(['\r', '\n']);
            }
        }
    }
}

fn clips_describe(o: &[(String, Json)]) -> Result<Vec<String>> {
    let a = expand(py::strip(&str_or_empty(o, "analysis")?))?;
    if !is_abs(&a) || suffix(&a).to_lowercase() != ".json" || !pp::is_file(&a)? {
        return value_err(format!("No saved analysis at {}", pystr(get(o, "analysis"))?));
    }
    let clips = str_or_empty(o, "clips")?;
    let items: Vec<String> = split_lines(&clips).into_iter().filter(|x| !py::strip(x).is_empty())
        .map(|x| py::strip(x).trim_matches('"').to_string()).collect();
    if items.is_empty() {
        return value_err("Give the folder with the clips, or the clip files (full paths, one per line)".into());
    }
    for x in &items {
        let p = expand(x)?;
        if !is_abs(&p) || !pp::exists(&p)? {
            return value_err(format!("Not found: {x} (give the full path)"));
        }
    }
    let offset = py::strip(&str_or_empty(o, "offset")?).to_string();
    if !offset.is_empty() && !is_clock(&offset) {
        return value_err(format!("Video offset as M:SS, not {}", repr(&offset)?));
    }
    let mut at = vec![];
    let v = get(o, "at");
    if truthy(v) {
        let Json::Object(m) = v else { return uns(".items() of a non-dict") };
        for (n, t) in m {
            let t = py::strip(&pystr(t)?).to_string();
            if !t.is_empty() && !is_clock(&t) {
                return value_err(format!("Clip {n}'s time as M:SS, not {}", repr(&t)?));
            }
            if !t.is_empty() && py::isdigit(n) {
                let i = py::int(n).ok_or_else(|| Error::Unsupported("int() of a digit Python's int refuses".into()))?;
                at.extend(["--at".to_string(), format!("{i}={t}")]);
            }
        }
    }
    let mut out = vec!["clips".to_string(), "describe".into(), a];
    out.extend(items);
    out.push("--save".into());
    if !offset.is_empty() {
        out.extend(["--offset".into(), offset]);
    }
    out.extend(at);
    Ok(out)
}

fn tool_install(o: &[(String, Json)], ctx: &Ctx) -> Result<Vec<String>> {
    let tool = match get(o, "tool") {
        Json::Str(s) if s == "ffmpeg" || s == "rubberband" => s.clone(),
        _ => return value_err("unknown tool".into()),
    };
    if let Some(b) = &ctx.brew {
        return Ok(vec![b.clone(), "install".into(), tool]);
    }
    let hint = ctx.hints.iter().find(|(t, _)| *t == tool).map(|(_, h)| h.clone())
        .ok_or_else(|| Error::Unsupported("no install hint given".into()))?;
    value_err(format!("Homebrew isn't installed. In a terminal: {hint}"))
}

/// `",".join(v)`.
fn join(v: &Json) -> Result<String> {
    let mut out = vec![];
    for x in iterate(v)? {
        let Json::Str(s) = x else { return uns("join of a non-str") };
        out.push(s);
    }
    Ok(out.join(","))
}

/// The page's action names with their labels and whether they write (jobs.ACTIONS).
pub const ACTIONS: &[(&str, &str, bool)] = &[
    ("setup", "Download the models", false),
    ("scan", "Scan your music", false),
    ("hype", "Score hype", false),
    ("colors_train", "Learn your colours", false),
    ("cues_train", "Learn your cue points", false),
    ("colors_switch", "Switch where your colours come from", false),
    ("genres_train", "Learn your genres", false),
    ("cues_scan", "Listen to the other tracks for cues", false),
    ("grids_check", "Check the beat grids", false),
    ("tempo_scan", "Scan the tempo view", false),
    ("regenre", "Genres again from the saved scores", false),
    ("analyze_mix", "Analyse a mix", false),
    ("clips_describe", "Describe your editor's clips", false),
    ("install", "Install a tool", false),
    ("tag", "Write genres into your files' tags", true),
    ("untag", "Put your files' original tags back", true),
    ("traktor", "Genres, colours and Smartlists into Traktor", true),
    ("traktor_undo", "Undo the last change to Traktor", true),
    ("hype_traktor", "Hype into Traktor's Comment", true),
    ("hype_remove", "Take hype out of Comment", true),
    ("colors_apply", "Colour new and uncoloured tracks in Traktor", true),
    ("colors_recolour", "Recolour the clearest disagreements in Traktor", true),
    ("colors_write_marked", "Write the colours you marked", true),
    ("tempo_load", "Switch Traktor to the tempo view", true),
    ("tempo_native", "Switch Traktor back to normal", true),
    ("sync", "Sync everything into Traktor", true),
    ("sync_undo", "Undo the last sync to Traktor", true),
    ("copy", "Copy the other DJ app into Traktor", true),
    ("copy_undo", "Undo the last copy into Traktor", true),
    ("names", "Write Traktor's artist and title into files without them", true),
    ("names_undo", "Take the names out of those files again", true),
    ("update", "Update the app", true),
    ("update_undo", "Go back to the version before", true),
];

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// `ACTIONS[action][1](options)`: the CLI arguments of a job, or the ValueError the page shows.
pub fn build(action: &str, o: &Json, ctx: &Ctx) -> Result<Vec<String>> {
    if cfg!(windows) {
        return uns("Windows: Python's");
    }
    let Json::Object(o) = o else { return uns("options that aren't a dict") };
    let o = o.as_slice();
    let flag = |key: &str, f: &str| if truthy(get(o, key)) { vec![f.to_string()] } else { vec![] };
    let force = |mut a: Vec<String>| {
        if is_true(get(o, "force")) {
            a.push("--force".into());
        }
        a
    };
    let only = |mut a: Vec<String>| -> Result<Vec<String>> {
        let v = get(o, "only");
        if truthy(v) {
            a.extend(["--only".into(), join(v)?]);
        }
        Ok(a)
    };
    Ok(match action {
        "setup" => [s(&["setup"]), flag("no_maest", "--no-maest")].concat(),
        "scan" => scan(o, ctx)?,
        "hype" => s(&["hype", "--limit", "1", "--json", "--native"]),
        "colors_train" => [s(&["colors", "train"]), flag("views", "--refresh-views")].concat(),
        "cues_train" => s(&["cues", "train"]),
        "colors_switch" => vec!["colors".into(), "switch".into(), "--use".into(), model_mode(o)?],
        "genres_train" => genres_train(o)?,
        "cues_scan" => s(&["cues", "scan"]),
        "grids_check" => s(&["grids", "check"]),
        "tempo_scan" => vec!["tempo".into(), "scan".into(), "--bpm".into(), bpm(o)?],
        "regenre" => s(&["regenre"]),
        "analyze_mix" => analyze_mix(o, ctx)?,
        "clips_describe" => clips_describe(o)?,
        "install" => tool_install(o, ctx)?,
        "tag" => [s(&["tag"]), if get_true(o, "multi") { s(&["--multi"]) } else { vec![] }].concat(),
        "untag" => s(&["untag"]),
        "traktor" => [s(&["traktor"]), if get_true(o, "colours") { vec![] } else { s(&["--no-colors"]) },
                      if is_true(get(o, "only_traktor")) { s(&["--genres-from-analysis"]) } else { vec![] }].concat(),
        "traktor_undo" => force(s(&["traktor", "--undo"])),
        "hype_traktor" => s(&["hype", "--traktor", "--native"]),
        "hype_remove" => s(&["hype", "--traktor", "--remove", "--native"]),
        "colors_apply" => s(&["colors", "apply"]),
        "colors_recolour" => s(&["colors", "review", "--apply", "--yes"]),
        "colors_write_marked" => s(&["colors", "review", "--apply", "--yes", "--planned"]),
        "tempo_load" => [vec!["tempo".into(), "load".into(), "--bpm".into(), bpm(o)?], flag("lexicon", "--lexicon")].concat(),
        "tempo_native" => [s(&["tempo", "native"]), flag("lexicon", "--lexicon")].concat(),
        "sync" => only(s(&["sync", "--json"]))?,
        "sync_undo" => force(s(&["sync", "--undo"])),
        "copy" => only(s(&["sync", "--copy", "--json"]))?,
        "copy_undo" => force(s(&["sync", "--copy", "--undo"])),
        "names" => s(&["names"]),
        "names_undo" => s(&["names", "--undo"]),
        "update" => s(&["update"]),
        "update_undo" => s(&["update", "--undo"]),
        _ => return uns("not an action"),
    })
}

/// `shlex.quote(a)`.
pub fn shlex_quote(a: &str) -> String {
    if a.is_empty() {
        return "''".into();
    }
    if a.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c)) {
        return a.into();
    }
    format!("'{}'", a.replace('\'', "'\"'\"'"))
}

/// `jobs.command_line(args)`.
pub fn command_line(args: &[String], brew: Option<&str>, winget: Option<&str>) -> String {
    if let Some(first) = args.first() {
        if Some(first.as_str()) == brew || Some(first.as_str()) == winget {
            let tool = if Some(first.as_str()) == brew { "brew" } else { "winget" };
            return std::iter::once(tool).chain(args[1..].iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        }
    }
    let q: Vec<String> = args.iter().map(|a| shlex_quote(a)).collect();
    format!("uv run dj-track-analyzer {}", q.join(" "))
}

/// collection.db's numbers for the Setup tab: the scanned paths, how many changed on disk since their scan
/// (`_changed`), with hype, with an error that isn't a tag error, with a colour, and the files with original tags.
pub struct ScanCounts {
    pub scanned: Vec<String>,
    pub changed: i64,
    pub hyped: i64,
    pub errors: i64,
    pub predicted: i64,
    pub tagged: i64,
}

fn raised(e: store::BoxError) -> Error {
    Error::Raised(e)
}

fn count(sql: &mut dyn Sql, q: &str) -> Result<i64> {
    match sql.query(q, &[]).map_err(raised)?.first().and_then(|r| r.first()) {
        Some(Value::Int(i)) => Ok(*i),
        _ => uns("COUNT(*) that isn't an int"),
    }
}

/// Python's `x == y` of a stored value and an int.
fn eq_int(v: &Value, i: i64) -> bool {
    match v {
        Value::Int(x) => *x == i,
        Value::Real(x) => *x == i as f64 && (i as f64) as i64 == i,
        _ => false,
    }
}

/// `jobs._changed(path, size, mtime)`: os.stat follows links; st_mtime is sec + nsec * 1e-9 as a double, then int().
fn changed(path: &str, size: &Value, mtime: &Value) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    if path.contains('\0') {
        return uns("a NUL in a path: Python raises ValueError");
    }
    let Ok(m) = std::fs::metadata(path) else { return Ok(false) };
    let st_mtime = m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9;
    let mt = st_mtime.trunc();
    if !(-9.2e18..9.2e18).contains(&mt) {
        return uns("an mtime past i64");
    }
    Ok(!(eq_int(size, m.size() as i64) && eq_int(mtime, mt as i64)))
}

/// The collection.db part of `setup_status` (the connection Python opened on collection.NATIVE_DB).
pub fn scan_counts(sql: &mut dyn Sql) -> Result<ScanCounts> {
    if cfg!(windows) {
        return uns("Windows: Python's");
    }
    let mut c = ScanCounts { scanned: vec![], changed: 0, hyped: 0, errors: 0, predicted: 0, tagged: 0 };
    let cols = sql.query("PRAGMA table_info(tracks)", &[]).map_err(raised)?;
    if cols.iter().any(|r| matches!(r.get(1), Some(Value::Text(n)) if n == "path")) {
        let rows = sql.query("SELECT path, size, mtime FROM tracks", &[]).map_err(raised)?;
        let mut seen = std::collections::HashSet::new();
        for r in &rows {
            let Some(Value::Text(p)) = r.first() else { return uns("a path that isn't text") };
            if changed(p, &r[1], &r[2])? {
                c.changed += 1;
            }
            if seen.insert(p.clone()) {
                c.scanned.push(p.clone());
            }
        }
        c.hyped = count(sql, "SELECT COUNT(*) FROM tracks WHERE hype IS NOT NULL")?;
        c.errors = count(sql, "SELECT COUNT(*) FROM tracks WHERE error IS NOT NULL AND error NOT LIKE 'tags:%'")?;
        c.predicted = count(sql, "SELECT COUNT(*) FROM tracks WHERE color IS NOT NULL")?;
    }
    if !sql.query("SELECT 1 FROM sqlite_master WHERE name='original_tags'", &[]).map_err(raised)?.is_empty() {
        c.tagged = count(sql, "SELECT COUNT(*) FROM original_tags")?;
    }
    Ok(c)
}

/// `len(re.findall(r'<INFO\b[^>]*\sCOLOR="[1-7]"', text))`: from each `<INFO` (a word boundary after it) the
/// greedy `[^>]*` takes the last `\sCOLOR="d"` before the next '>'; the search goes on after that match, or one
/// character on where there is none.
pub fn coloured(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut n, mut i) = (0, 0);
    while let Some(k) = text[i..].find("<INFO") {
        let start = i + k;
        let after = start + 5;
        let boundary = text[after..].chars().next().is_none_or(|c| !py::is_word(c));
        if !boundary {
            i = start + 1;
            continue;
        }
        let end = text[after..].find('>').map_or(text.len(), |g| after + g);
        let mut hit = None;
        let mut j = after;
        while let Some(q) = text[j..end].find("COLOR=\"") {
            let at = j + q;
            let ws = text[after..at].chars().next_back().is_some_and(py::is_space);
            let v = at + 7;
            if ws && v + 1 < b.len() && (b'1'..=b'7').contains(&b[v]) && b[v + 1] == b'"' && v + 1 < end {
                hit = Some(v + 2);
            }
            j = at + 1;
        }
        match hit {
            Some(e) => {
                n += 1;
                i = e;
            }
            None => i = start + 1,
        }
    }
    n
}

/// collection.nml's coloured INFO tags, read as `read_text(encoding="utf-8")` (not UTF-8: Python's error).
pub fn coloured_file(path: &str) -> Result<usize> {
    let Ok(bytes) = std::fs::read(path) else { return uns("an error opening it: Python's own text") };
    let text = String::from_utf8(bytes).map_err(|_| Error::Unsupported("not UTF-8: Python's UnicodeDecodeError".into()))?;
    Ok(coloured(&text))
}

/// The names in `folder` that `glob(prefix + "*")` gives, sorted (Path order = the names' code points).
fn glob_prefix(folder: &str, prefix: &str) -> Result<Vec<String>> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Ok(vec![]) };
    let mut out = vec![];
    for e in rd.flatten() {
        let n = e.file_name();
        match n.to_str() {
            Some(s) if s.starts_with(prefix) => out.push(s.to_string()),
            Some(_) => {}
            None => return uns("a name that isn't UTF-8"),
        }
    }
    out.sort();
    Ok(out)
}

/// `setup_status`'s tempo views: `float(d.name[3:])` of each `at-*` folder in HOME with a collection.db, a name of
/// digits and dots only. A name `float` can't read ("at-1.2.3", "at-.") is left out (it raised before 13-5).
pub fn tempo_views(home: &str) -> Result<Vec<f64>> {
    let mut out = vec![];
    for n in glob_prefix(home, "at-")? {
        if !pp::exists(&format!("{}/{n}/collection.db", home.trim_end_matches('/')))? {
            continue;
        }
        let rest = &n[3..];
        if rest.is_empty() || !rest.chars().all(|c| c == '.' || py::decimal(c).is_some()) {
            continue;
        }
        if let Some(x) = py::float(rest) {
            out.push(x);
        }
    }
    Ok(out)
}

/// The newest Traktor backup's name next to collection.nml (`setup_status`'s traktor_backup), or None.
pub fn latest_backup(folder: &str, prefix: &str, skip: &[&str]) -> Result<Option<String>> {
    Ok(glob_prefix(folder, prefix)?.into_iter().filter(|n| !skip.iter().any(|s| n.ends_with(s))).next_back())
}

/// `jobs._sync_undoable`: the sync record's "app" is the chosen app. A file that can't be read or isn't JSON is
/// no; so is JSON that isn't an object (that raised AttributeError before 13-5).
pub fn sync_undoable(file: &str, app: &str) -> Result<bool> {
    if cfg!(windows) {
        return uns("Windows: the locale's encoding");
    }
    let Ok(bytes) = std::fs::read(file) else { return Ok(false) };
    let Ok(text) = String::from_utf8(bytes) else { return Ok(false) };
    Ok(match pyjson::loads(&text) {
        Ok(Json::Object(o)) => matches!(get(&o, "app"), Json::Str(s) if s == app),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regexes() {
        assert!(is_start("2026-11-29 21:00") && is_start("2026-11-29T21:00:05") && !is_start("2026-11-29 21:0"));
        assert!(is_clock("1:05") && is_clock("1:2:3.5") && is_clock("٣") && !is_clock("1:234") && !is_clock("1:2:3:4"));
        assert!(!is_clock("1.") && !is_clock(".5") && !is_clock("1::2"));
        assert_eq!(split_lines("a\r\n\nb\n"), vec!["a", "b", ""]);
    }

    #[test]
    fn colour_count() {
        assert_eq!(coloured(r#"<INFO COLOR="3"><INFO a COLOR="9"><INFOX COLOR="1"><INFO x COLOR="2" y COLOR="5">"#), 2);
        assert_eq!(coloured("<INFO\nCOLOR=\"7\""), 1);
        assert_eq!(coloured(r#"<INFO <INFO COLOR="1">"#), 1);
    }

    #[test]
    fn quoting() {
        assert_eq!(shlex_quote("a b'c"), "'a b'\"'\"'c'");
        assert_eq!(shlex_quote("é"), "'é'");
        assert_eq!(command_line(&["scan".into(), "".into()], None, None), "uv run dj-track-analyzer scan ''");
    }

    #[test]
    fn paths() {
        assert_eq!((name("/a/b.tar.gz"), suffix("/a/b.tar.gz"), stem("/a/b.tar.gz")), ("b.tar.gz", ".gz", "b.tar"));
        assert_eq!((suffix("/a/.flac"), stem("/a/.flac"), suffix("/a/x.")), ("", ".flac", ""));
    }
}
