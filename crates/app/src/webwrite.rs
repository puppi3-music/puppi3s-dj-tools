//! web.py's write routes (docs/RUST.md stage 14-4b), each as its function in web.py does it: holds, edits, colour
//! marks, cue and grid approvals and writes, undo, the Setup tab's choices, saved samples, the file manager and the
//! system's file dialog. A child of native.rs, next to webread.rs (whose helpers it shares). Where web.py refuses while a
//! page job runs (`jobs.busy()`), so does each here (webjobs.rs).

use super::webread::{self as wr, body, obj, py_int_of, py_str, s};
use super::*;
use crate::web::{Ctx, py_float, py_repr};

type J = Result<Json, Error>;
type Body = [(String, Json)];

// ---- Python's view of a JSON value ---------------------------------------------------------------------------------

pub(super) fn type_name(v: &Json) -> &'static str {
    match v {
        Json::Null => "NoneType",
        Json::Bool(_) => "bool",
        Json::Int(_) => "int",
        Json::Float(_) => "float",
        Json::Str(_) => "str",
        Json::List(_) => "list",
        Json::Object(_) => "dict",
    }
}

/// repr(v) of the value json.loads made.
pub(super) fn pyrepr(v: &Json) -> String {
    match v {
        Json::Str(x) => py_repr(x),
        Json::List(l) => format!("[{}]", l.iter().map(pyrepr).collect::<Vec<_>>().join(", ")),
        Json::Object(o) => format!("{{{}}}", dict(o).iter().map(|(k, v)| format!("{}: {}", py_repr(k), pyrepr(v))).collect::<Vec<_>>().join(", ")),
        other => py_str(other),
    }
}

/// str(v).
pub(super) fn pystr(v: &Json) -> String {
    match v {
        Json::List(_) | Json::Object(_) => pyrepr(v),
        other => py_str(other),
    }
}

/// A JSON object as json.loads makes it a dict: a repeated key keeps its first place and its last value.
fn dict(o: &[(String, Json)]) -> Vec<(String, Json)> {
    let mut out: Vec<(String, Json)> = vec![];
    for (k, v) in o {
        match out.iter_mut().find(|x| x.0 == *k) {
            Some(x) => x.1 = v.clone(),
            None => out.push((k.clone(), v.clone())),
        }
    }
    out
}

/// float(v).
pub(super) fn pyfloat(v: &Json) -> Result<f64, Error> {
    match v {
        Json::Float(f) => Ok(*f),
        Json::Int(i) => Ok(*i as f64),
        Json::Bool(b) => Ok(*b as i64 as f64),
        Json::Str(x) => py_float(x),
        other => Err(Error::Py(format!("TypeError: float() argument must be a string or a real number, not '{}'", type_name(other)))),
    }
}

/// b.get(k), the last value of a repeated key.
pub(super) fn get<'a>(b: &'a Body, k: &str) -> Option<&'a Json> {
    b.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v)
}

/// x[k] of a value the page sent: KeyError, or the TypeError for a value that isn't a dict.
fn index<'a>(x: &'a Json, k: &str) -> Result<&'a Json, Error> {
    match x {
        Json::Object(o) => o.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v).ok_or_else(|| Error::Py(format!("KeyError: {}", py_repr(k)))),
        Json::Str(_) => Err(Error::Py("TypeError: string indices must be integers, not 'str'".into())),
        Json::List(_) => Err(Error::Py("TypeError: list indices must be integers or slices, not str".into())),
        other => Err(Error::Py(format!("TypeError: '{}' object is not subscriptable", type_name(other)))),
    }
}

/// x.get(k): None where missing; AttributeError for a value that isn't a dict.
pub(super) fn dget<'a>(x: &'a Json, k: &str) -> Result<Option<&'a Json>, Error> {
    match x {
        Json::Object(o) => Ok(o.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v)),
        other => Err(Error::Py(format!("AttributeError: '{}' object has no attribute 'get'", type_name(other)))),
    }
}

/// Iterating a value: a list's items, a string's characters, a dict's keys.
pub(super) fn items(v: &Json) -> Result<Vec<Json>, Error> {
    match v {
        Json::List(l) => Ok(l.clone()),
        Json::Str(x) => Ok(x.chars().map(|c| Json::Str(c.to_string())).collect()),
        Json::Object(o) => Ok(dict(o).into_iter().map(|(k, _)| Json::Str(k)).collect()),
        other => Err(Error::Py(format!("TypeError: '{}' object is not iterable", type_name(other)))),
    }
}

/// [str(p) for p in v]
fn strs(v: &Json) -> Result<Vec<String>, Error> {
    Ok(items(v)?.iter().map(pystr).collect())
}

/// (x or default): a falsy value gives the default.
fn or<'a>(x: Option<&'a Json>, default: &'a Json) -> &'a Json {
    x.filter(|v| v.truthy()).unwrap_or(default)
}

pub(super) fn value_err<T>(m: impl std::fmt::Display) -> Result<T, Error> {
    Err(Error::Py(format!("ValueError: {m}")))
}

/// `except SystemExit as e: raise ValueError(str(e))` (a ConfirmClosed passes through: the page asks).
fn exit_as_value(e: Error) -> Error {
    match e {
        Error::Py(m) if m.starts_with("SystemExit: ") => Error::Py(format!("ValueError: {}", &m["SystemExit: ".len()..])),
        e => e,
    }
}

fn running_now() -> Result<bool, Error> {
    Ok(if tk::app()? == "rekordbox" { rbsync::running() } else { tk::running_state() } == Some(true))
}

/// cue_grids().get(path), else web.py's ValueError.
fn grid_of(path: &str) -> Result<std::rc::Rc<rbsync::TkTrack>, Error> {
    let g = cues::cue_grids(None)?;
    match g.iter().find(|(p, _)| p == path) {
        Some((_, d)) => Ok(d.clone()),
        None => value_err(format!("{} has no beat grid for this track", wr::dj_name()?)),
    }
}

/// web.playable(path): only files in the scanned library.
pub(super) fn playable(path: &str) -> Result<PathBuf, Error> {
    let mut con = Con::open(&db_path()).map_err(sql)?;
    let ok = !con.query("SELECT 1 FROM tracks WHERE path=?", &[Value::Text(path.into())]).map_err(sql)?.is_empty();
    drop(con);
    if !ok || !Path::new(path).is_file() {
        return value_err("not a track in your scanned library");
    }
    Ok(PathBuf::from(path))
}

// ---- small ones ------------------------------------------------------------------------------------------------------

/// POST /api/saved-file/delete: web.delete_saved(dirs, id): into the folder's deleted/.
pub fn delete_saved(c: &Ctx, b: &Body) -> J {
    let f = wr::saved_path(&c.dirs, &pystr(body(b, "id")?))?;
    let bin = f.parent().unwrap_or(Path::new("/")).join("deleted");
    match std::fs::create_dir(&bin) {
        Err(e) if !(e.kind() == std::io::ErrorKind::AlreadyExists && bin.is_dir()) => return Err(e.into()),
        _ => {}
    }
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (stem, suffix) = (wr::path_stem(&name).to_string(), wr::path_suffix(&name));
    let (mut to, mut n) = (bin.join(&name), 2);
    while to.exists() {
        to = bin.join(format!("{stem} ({n}){suffix}"));
        n += 1;
    }
    std::fs::rename(&f, &to)?;
    host::log(&format!("Moved {name} to {}", to.display()));
    Ok(obj(vec![("moved_to", s(to.display().to_string()))]))
}

/// web._show(p, select): the system's file manager on a folder, or on a file's folder with the file selected.
pub(super) fn show(p: &Path, select: bool) {
    let p = p.as_os_str();
    let _ = if cfg!(target_os = "macos") {
        if select { std::process::Command::new("open").arg("-R").arg(p).status() } else { std::process::Command::new("open").arg(p).status() }
    } else if cfg!(windows) {
        let mut a = std::ffi::OsString::from(if select { "/select," } else { "" });
        a.push(p);
        std::process::Command::new("explorer").arg(a).status()
    } else {
        let pp = Path::new(p);
        std::process::Command::new("xdg-open").arg(if select { pp.parent().unwrap_or(pp) } else { pp }).status()
    };
}

/// Path(x).resolve() (not strict).
pub(super) fn resolve(p: &Path) -> Result<PathBuf, Error> {
    Ok(PathBuf::from(library::pathpy::resolve(&p.to_string_lossy())?))
}

/// web.mix_audio(dirs, ident): the recording a saved mix analysis was made from (only the file that analysis names,
/// and only while it's still there), as its str().
pub(super) fn mix_audio_of(dirs: &[PathBuf], ident: &str) -> Result<String, Error> {
    let data = wr::json_in(&wr::saved_path(dirs, ident)?)?;
    let rec = match &data {
        Some(d @ Json::Object(_)) if jkey(d, "type") == Some(&s("dj_mix")) => {
            let f = jkey(d, "file").filter(|v| v.truthy()).map(pystr).unwrap_or_default();
            Some(library::pathpy::path_str(&f, cfg!(windows))?)
        }
        _ => None,
    };
    let Some(rec) = rec else { return value_err("not a mix analysis") };
    let suf = wr::path_suffix(wr::path_name(&rec)).to_lowercase();
    if !crate::media::AUDIO_EXTS.contains(&suf.as_str()) || !Path::new(&rec).is_file() {
        return value_err(format!("the recording isn't at {rec} any more: use Reanalyse… to point to where it is now"));
    }
    Ok(rec)
}

/// POST /api/standalone/reveal: web.reveal_piece(dirs, id, file).
pub fn reveal_piece(c: &Ctx, b: &Body) -> J {
    let ident = pystr(body(b, "id")?);
    let file = pystr(body(b, "file")?);
    let rec = mix_audio_of(&c.dirs, &ident)?;
    let name = wr::path_name(&rec).to_string();
    let parent = Path::new(&rec).parent().unwrap_or(Path::new("."));
    let folder = resolve(&parent.join(format!("{} pieces", wr::path_stem(&name))))?;
    let p = resolve(&folder.join(wr::path_name(&file)))?;
    if p.parent() != Some(folder.as_path()) || !p.is_file() {
        return value_err("that piece isn't exported (any more)");
    }
    show(&p, true);
    Ok(obj(vec![("shown", s(p.display().to_string()))]))
}

/// POST /api/hold: web.hold(paths, kind, on).
pub fn hold(_: &Ctx, b: &Body) -> J {
    let paths = items(body(b, "paths")?)?;
    let kind = body(b, "kind")?;
    let on = body(b, "on")?.truthy();
    let kind = match kind {
        Json::Str(k) if k == "genre" || k == "colour" => k.clone(),
        Json::List(_) | Json::Object(_) => return Err(Error::Py(format!("TypeError: unhashable type: '{}'", type_name(kind)))),
        other => return value_err(format!("kind is genre or colour, not {}", pyrepr(other))),
    };
    let _l = wr::lib_lock();
    let mut con = db()?;
    let vals: Vec<Value> = paths.iter().map(|p| match p {
        Json::Str(x) => Ok(Value::Text(x.clone())),
        Json::Int(i) => Ok(Value::Int(*i)),
        Json::Float(f) => Ok(Value::Real(*f)),
        Json::Bool(x) => Ok(Value::Int(*x as i64)),
        Json::Null => Ok(Value::Null),
        _ => Err(Error::Py("ProgrammingError: Error binding parameter: type 'list' is not supported".into())),
    }).collect::<Result<_, _>>()?;
    let q = vec!["?"; vals.len()].join(",");
    let rows = con.query(&format!("SELECT path, tag_genre, traktor_color FROM tracks WHERE path IN ({q})"), &vals).map_err(sql)?;
    con.commit().map_err(sql)?;
    drop(con);
    drop(_l);
    let mut values: Vec<(Value, Value)> = vec![];
    for r in rows {
        let v = if kind == "genre" { r[1].clone() } else { r[2].clone() };
        match values.iter_mut().find(|x| x.0 == r[0]) {
            Some(x) => x.1 = v,
            None => values.push((r[0].clone(), v)),
        }
    }
    let mut want: Vec<&Json> = vec![];
    for p in &paths {
        if !want.contains(&p) {
            want.push(p);
        }
    }
    if values.len() != want.len() {
        return value_err("some of these tracks aren't scanned");
    }
    let mut hc = hold_db()?;
    colledit::set_hold(&mut hc, &kind, &values, on)?;
    hc.commit().map_err(sql)?;
    let mut fc = Con::open(&db_path()).map_err(sql)?;
    colledit::log_feedback(&mut fc, "hold", &colledit::hold_feedback(&kind, &values, on)?)?;
    fc.commit().map_err(sql)?;
    let held = colledit::held(&mut hc, &kind)?.len();
    hc.commit().map_err(sql)?;
    Ok(obj(vec![("kind", s(kind)), ("on", Json::Bool(on)), ("tracks", Json::Int(values.len() as i64)), ("held", Json::Int(held as i64))]))
}

/// POST /api/track/edit: web.edit_track(path, changes, clear, traktor_genre): edit.edit, into the DJ app too.
pub fn edit_track(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    super::webjobs::refuse_busy("Wait for it to finish first.")?;
    let empty_o = Json::Object(vec![]);
    let empty_l = Json::List(vec![]);
    let changes = or(get(b, "changes"), &empty_o);
    let clear = or(get(b, "clear"), &empty_l);
    let traktor_genre = get(b, "traktor_genre");
    let (Json::Object(changes), Json::List(clear)) = (changes, clear) else { return value_err("changes is an object, clear a list") };
    let clear: Vec<String> = clear.iter().map(pystr).collect();
    let traktor_genre = match traktor_genre {
        None | Some(Json::Null) => None,
        Some(v) => Some(pystr(v)),
    };
    // edit._plan: {f: parse(f, v) for f, v in changes.items() if v is not None and v != ""}, parse taking str(v)
    let changes: Vec<(String, String)> = dict(changes).into_iter()
        .filter(|(_, v)| !matches!(v, Json::Null) && *v != s(""))
        .map(|(f, v)| (f, pystr(&v))).collect();
    let _l = wr::lib_lock();
    edit_json(&path, &changes, &clear, false, true, traktor_genre)?.map_err(exit_as_value)
}

/// POST /api/colours/accept: web.accept_colours(paths).
pub fn accept_colours(_: &Ctx, b: &Body) -> J {
    let paths = strs(body(b, "paths")?)?;
    let n = if paths.is_empty() || !db_path().exists() {
        0
    } else {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        let n = colledit::accept_guesses(&mut con, &paths.iter().map(|p| Value::Text(p.clone())).collect::<Vec<_>>())?;
        con.commit().map_err(sql)?;
        n
    };
    Ok(obj(vec![("accepted", Json::Int(n)), ("still_guessed", Json::Int(wr::colour_guesses()?.len() as i64))]))
}

/// POST /api/colours/forget: web.colour_forget(paths): colors.kept(forget_paths=paths).
pub fn colour_forget(_: &Ctx, b: &Body) -> J {
    let paths = strs(body(b, "paths")?)?;
    let _l = wr::lib_lock();
    colors::kept_with(None, &paths, None, None)
}

/// POST /api/colours/mark: web.colour_mark(paths, action): colors.set_plan.
pub fn colour_mark(_: &Ctx, b: &Body) -> J {
    let paths = strs(body(b, "paths")?)?;
    let action = match get(b, "action") {
        None | Some(Json::Null) => None,
        Some(Json::Str(a)) if a == "approve" || a == "keep" => Some(a.clone()),
        Some(v @ (Json::List(_) | Json::Object(_))) => return value_err(format!("action is approve, keep or none, not {}", pyrepr(v))),
        Some(v) => return value_err(format!("action is approve, keep or none, not {}", pyrepr(v))),
    };
    colors::set_plan(&paths, action.as_deref())
}

// ---- cues --------------------------------------------------------------------------------------------------------------

/// POST /api/cues/use: web.set_cue_mode(mode): cues.set_mode.
pub fn cue_mode(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy_exit("switching where cue points come from")?;
    let mode = get(b, "mode").map(pystr).unwrap_or_default();
    cues::switch(Some(&mode))
}

const CUE_TYPES: [&str; 6] = ["cue", "fade-in", "fade-out", "load", "grid", "loop"];

/// Python's str(x)[:n]: the first n characters.
pub(super) fn chars(x: &str, n: usize) -> String {
    x.chars().take(n).collect()
}

/// cues.clean_plan(plan): an approval from the page as it's saved, only the fields resolve() and apply use.
fn clean_plan(plan: &Json) -> J {
    let empty = Json::Object(vec![]);
    let plan = if plan.truthy() { plan } else { &empty };
    let list = |k: &str| -> Result<Vec<Json>, Error> {
        match dget(plan, k)? {
            None => Ok(vec![]),
            Some(v) => items(v),
        }
    };
    let (add, mv, rm) = (list("add")?, list("move")?, list("remove")?);
    let mut adds = vec![];
    for a in &add {
        let ms = pyfloat(index(a, "ms")?)?;
        let name = chars(&pystr(index(a, "name")?), 40);
        let kind = if dget(a, "type")? == Some(&s("loop")) { "loop" } else { "cue" };
        let zero = Json::Int(0);
        let len_ms = pyfloat(or(dget(a, "len_ms")?, &zero))?;
        let mut o = vec![("ms", Json::Float(ms)), ("name", s(name)), ("type", s(kind)), ("len_ms", Json::Float(len_ms))];
        if dget(a, "hand")?.is_some_and(|h| h.truthy()) {
            o.push(("hand", Json::Bool(true)));
        }
        if dget(a, "slot")?.is_some_and(|v| *v != Json::Null) {
            let slot = py_int_of(index(a, "slot")?)?;
            if (0..=7).contains(&slot) {
                o.push(("slot", Json::Int(py_int_of(index(a, "slot")?)?)));
            }
        }
        adds.push(obj(o));
    }
    let mut moves = vec![];
    for m in &mv {
        let (f, t, h) = (pyfloat(index(m, "from_ms")?)?, pyfloat(index(m, "to_ms")?)?, py_int_of(index(m, "hotcue")?)?);
        let none = s("");
        let name = pystr(or(dget(m, "name")?, &none));
        moves.push(obj(vec![("from_ms", Json::Float(f)), ("to_ms", Json::Float(t)), ("hotcue", Json::Int(h)), ("name", s(name))]));
    }
    let mut removes = vec![];
    for r in &rm {
        let ty = dget(r, "type")?;
        let tys = ty.map_or("None".to_string(), pystr);
        if !CUE_TYPES.contains(&tys.as_str()) || ty == Some(&s("grid")) {
            continue;
        }
        let (ms, h, t) = (pyfloat(index(r, "ms")?)?, py_int_of(index(r, "hotcue")?)?, pystr(index(r, "type")?));
        let none = s("");
        let name = pystr(or(dget(r, "name")?, &none));
        removes.push(obj(vec![("ms", Json::Float(ms)), ("hotcue", Json::Int(h)), ("type", s(t)), ("name", s(name))]));
    }
    let mut out = vec![("add", Json::List(adds)), ("move", Json::List(moves)), ("remove", Json::List(removes))];
    if dget(plan, "renumber")?.is_some_and(|v| v.truthy()) {
        out.push(("renumber", Json::Bool(true)));
    }
    Ok(obj(out))
}

/// len(x) of a list the page sent (a string's characters, a dict's keys).
pub(super) fn py_len(v: Option<&Json>) -> Result<i64, Error> {
    Ok(match v {
        None => 0,
        Some(Json::List(l)) => l.len() as i64,
        Some(Json::Str(x)) => x.chars().count() as i64,
        Some(Json::Object(o)) => dict(o).len() as i64,
        Some(other) => return Err(Error::Py(format!("TypeError: object of type '{}' has no len()", type_name(other)))),
    })
}

/// POST /api/cues/approve: web.approve_cues(path, plan): cues.set_plan, then the track's corrections counted again.
pub fn approve_cues(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let null = Json::Null;
    let plan = get(b, "plan").unwrap_or(&null);
    let d = grid_of(&path)?;
    let empty = Json::Object(vec![]);
    let p = if plan.truthy() { plan } else { &empty };
    let (add, mv, rm) = (dget(p, "add")?, dget(p, "move")?, dget(p, "remove")?);
    let renumber = dget(p, "renumber")?.is_some_and(|v| v.truthy());
    let none = |v: Option<&Json>| !v.is_some_and(|x| x.truthy());
    let mut con = db()?;
    cue_tables(&mut con)?;
    con.commit().map_err(sql)?;
    let out = if none(add) && none(mv) && none(rm) && !renumber {
        exec(&mut con, "DELETE FROM cue_plan WHERE path=?", &[Value::Text(path.clone())])?;
        con.commit().map_err(sql)?;
        obj(vec![("approved", Json::Int(0))])
    } else {
        let clean = clean_plan(plan)?;
        exec(&mut con, "INSERT OR REPLACE INTO cue_plan VALUES (?,?,?,?)", &[Value::Text(path.clone()),
             Value::Text(cues::grid_key(d.bpm, d.grid_ms)), Value::Text(pyjson::dumps(&clean)), Value::Text(crate::web::local_now())])?;
        con.commit().map_err(sql)?;
        let n = py_len(add)? + py_len(mv)? + py_len(rm)? + renumber as i64;
        obj(vec![("approved", Json::Int(n))])
    };
    drop(con);
    let Json::Object(mut o) = out else { unreachable!() };
    o.push(("corrections".into(), Json::Int(wr::recount(&path)?)));
    Ok(Json::Object(o))
}

/// POST /api/cues/slots: web.slot_preview(path, plan): the slot each ticked new cue would get.
pub fn cue_slots(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let plan = body(b, "plan")?;
    let d = grid_of(&path)?;
    let clean = clean_plan(plan)?;
    let Some(pp) = plain_plan(&clean) else { return bad_value() };
    let every: Vec<library::cues::Cue> = d.every.iter().map(|c| library::cues::Cue { ms: c.0, kind: c.1.clone(), hotcue: c.2 }).collect();
    let r = library::cues::resolve(&every, &pp, d.bpm)?;
    let adds = match jkey(&clean, "add") { Some(Json::List(l)) => l.clone(), _ => vec![] };
    let new: Vec<Json> = r.adds.iter().map(|&(i, slot)| obj(vec![("ms", jkey(&adds[i], "ms").cloned().unwrap_or(Json::Null)), ("slot", Json::Int(slot))])).collect();
    let up: Vec<Json> = r.renum.iter().map(|(h, _ms, to)| obj(vec![("was", Json::Int(*h)), ("to", Json::Int(*to))])).collect();
    Ok(obj(vec![("new", Json::List(new)), ("moved_up", Json::List(up)), ("skipped", Json::List(r.skipped.iter().map(|x| s(x.clone())).collect()))]))
}

/// POST /api/cues/ignore: web.ignore_correction(path, fix, on): cues.set_ignore, then counted again.
pub fn cue_ignore(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let f = body(b, "fix")?;
    let on = get(b, "on").is_none_or(|v| v.truthy());
    let (h, from, to) = (py_int_of(index(f, "hotcue")?)?, pyfloat(index(f, "from_ms")?)?, pyfloat(index(f, "to_ms")?)?);
    let mut con = db()?;
    cue_tables(&mut con)?;
    exec(&mut con, "DELETE FROM cue_ignore WHERE path=? AND hotcue=? AND ABS(from_ms-?)<1 AND ABS(to_ms-?)<1",
         &[Value::Text(path.clone()), Value::Int(h), Value::Real(from), Value::Real(to)])?;
    if on {
        exec(&mut con, "INSERT INTO cue_ignore VALUES (?,?,?,?,?)", &[Value::Text(path.clone()), Value::Int(h), Value::Real(from),
             Value::Real(to), Value::Text(crate::web::local_now())])?;
    }
    con.commit().map_err(sql)?;
    let item = obj(vec![("hotcue", Json::Int(h)), ("from_ms", Json::Float(from)), ("to_ms", Json::Float(to)), ("on", Json::Bool(on))]);
    colledit::log_feedback(&mut con, "cue_ignore", &[(Value::Text(path.clone()), item)])?;
    con.commit().map_err(sql)?;
    drop(con);
    Ok(obj(vec![("corrections", Json::Int(wr::recount(&path)?))]))
}

/// POST /api/cues/rescan: web.rescan_track(path): the track's audio measured again.
pub fn cue_rescan(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    playable(&path)?;
    let d = grid_of(&path)?;
    {
        let _l = wr::lib_lock();
        cues::forget_track(&path).map_err(Error::Py)?;
        cues::bars(&path, d.bpm, d.grid_ms).map_err(Error::Py)?;
    }
    Ok(obj(vec![("rescanned", Json::Bool(true)), ("corrections", Json::Int(wr::recount(&path)?))]))
}

/// cues.plans() as web.py keeps them for an undo: {path: {grid, plan, at}} in the table's order.
fn cue_plans_json() -> J {
    let mut con = db()?;
    cue_tables(&mut con)?;
    let rows = con.query("SELECT * FROM cue_plan", &[]).map_err(sql)?;
    con.commit().map_err(sql)?;
    let mut out: Vec<(String, Json)> = vec![];
    for r in rows {
        let Value::Text(p) = &r[0] else { return bad_value() };
        let plan = match &r[2] {
            Value::Text(t) => pyjson::loads(t).map_err(|m| Error::Py(format!("JSONDecodeError: {m}")))?,
            _ => return bad_value(),
        };
        let v = obj(vec![("grid", value_json(&r[1])), ("plan", plan), ("at", value_json(&r[3]))]);
        match out.iter_mut().find(|x| x.0 == *p) {
            Some(x) => x.1 = v,
            None => out.push((p.clone(), v)),
        }
    }
    Ok(Json::Object(out))
}

const WRITTEN_PLANS: &str = "cues-last-written.json";

/// POST /api/cues/write: web.write_cues(dry_run): `cues apply` from the page.
pub fn write_cues(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy("Wait for it to finish first.")?;
    let dry = get(b, "dry_run").is_none_or(|v| v.truthy());
    let _l = wr::lib_lock();
    let before = cue_plans_json()?;
    let Json::Object(bp) = &before else { unreachable!() };
    if bp.is_empty() {
        return Ok(obj(vec![("changed", Json::Bool(false)), ("nothing_approved", Json::Bool(true)), ("traktor_running", Json::Bool(running_now()?))]));
    }
    let n = bp.len();
    let out = cues::apply(None, dry).map_err(exit_as_value)?;
    drop(_l);
    let Json::Object(mut o) = out else { return bad_value() };
    tk::put(&mut o, "traktor_running", Json::Bool(running_now()?));
    tk::put(&mut o, "approved_tracks", Json::Int(n as i64));
    let changed = o.iter().any(|(k, v)| k == "changed" && v.truthy());
    if !dry && changed {
        let backup = o.iter().find(|x| x.0 == "backup").map(|x| x.1.clone()).ok_or_else(|| Error::Py("KeyError: 'backup'".into()))?;
        std::fs::write(host::home().join(WRITTEN_PLANS), pyjson::dumps(&obj(vec![("backup", backup), ("plans", before)])))?;
    }
    Ok(Json::Object(o))
}

/// traktor.undo() / rekordbox.undo(): {restored_from, collection}.
fn app_undo() -> J {
    let (rf, coll) = if tk::app()? == "rekordbox" {
        let rf = rbsync::undo(None, false)?;
        (rf, rbsync::find(None)?.display().to_string())
    } else {
        (traktor_undo(None, false, tk::BACKUP_PREFIX)?, tk::find_collection(None)?.display().to_string())
    };
    Ok(obj(vec![("restored_from", s(rf)), ("collection", s(coll))]))
}

/// POST /api/cues/undo: web.undo_write(): the library from before the last write and the approvals it used.
pub fn undo_cues(_: &Ctx, _: &Body) -> J {
    super::webjobs::refuse_busy("Wait for it to finish first.")?;
    let out = app_undo().map_err(exit_as_value)?;
    let Json::Object(mut o) = out else { unreachable!() };
    let f = host::home().join(WRITTEN_PLANS);
    let saved = std::fs::read_to_string(&f).ok().and_then(|t| pyjson::loads(&t).ok());
    let rf = o.iter().find(|x| x.0 == "restored_from").map(|x| x.1.clone());
    if let Some(saved) = saved.filter(|v| v.truthy())
        && let Json::Object(_) = saved
        && jkey(&saved, "backup").cloned() == rf
    {
        let Some(Json::Object(plans)) = jkey(&saved, "plans") else { return bad_value() };
        let _l = wr::lib_lock();
        let mut con = db()?;
        cue_tables(&mut con)?;
        for (p, v) in dict(plans) {
            let field = |k: &str| index(&v, k).cloned();
            let (g, plan, at) = (field("grid")?, field("plan")?, field("at")?);
            let val = |j: &Json| json_value(j).map_or_else(bad_value, Ok);
            exec(&mut con, "INSERT OR REPLACE INTO cue_plan VALUES (?,?,?,?)", &[Value::Text(p.clone()), val(&g)?,
                 Value::Text(pyjson::dumps(&plan)), val(&at)?])?;
        }
        con.commit().map_err(sql)?;
        let _ = std::fs::remove_file(&f);
        o.push(("approvals_restored".into(), Json::Int(dict(plans).len() as i64)));
    }
    Ok(Json::Object(o))
}

// ---- grids -----------------------------------------------------------------------------------------------------------

/// gridfix.set_plan(path, bpm, grid_ms, shift_ms): approve moving the grid; None takes it back.
fn grid_set_plan(con: &mut Con, path: &str, bpm: f64, grid_ms: f64, shift: Option<f64>) -> Result<(), Error> {
    if shift.is_some_and(|x| !(-500.0..=500.0).contains(&x) || x == 0.0) {
        return value_err("The shift must be between -500 and 500 ms, and not 0"); // Python's DELETE rolled back with it
    }
    exec(con, "DELETE FROM grid_plan WHERE path=?", &[Value::Text(path.into())])?;
    if let Some(x) = shift {
        exec(con, "INSERT INTO grid_plan VALUES (?,?,?,?,?)", &[Value::Text(path.into()), Value::Real(bpm), Value::Real(grid_ms),
             Value::Real(x), Value::Text(crate::web::local_now())])?;
    }
    con.commit().map_err(sql)
}

/// gridfix.set_ignore(path, bpm, grid_ms, on, reading): the grid is right as it is, and the feedback row.
fn grid_set_ignore(con: &mut Con, path: &str, bpm: f64, grid_ms: f64, on: bool, reading: Option<&Json>) -> Result<(), Error> {
    exec(con, "DELETE FROM grid_ignore WHERE path=?", &[Value::Text(path.into())])?;
    if on {
        exec(con, "INSERT INTO grid_ignore VALUES (?,?,?,?)", &[Value::Text(path.into()), Value::Real(bpm), Value::Real(grid_ms),
             Value::Text(crate::web::local_now())])?;
    }
    con.commit().map_err(sql)?;
    let mut item = vec![("bpm", Json::Float(bpm)), ("grid_ms", Json::Float(grid_ms)), ("on", Json::Bool(on))];
    if let Some(r) = reading {
        for k in ["state", "offset_ms", "drift_ms", "stretches"] {
            item.push((k, jkey(r, k).cloned().unwrap_or(Json::Null)));
        }
    }
    colledit::log_feedback(con, "grid_ignore", &[(Value::Text(path.into()), obj(item))])?;
    con.commit().map_err(sql)
}

fn grid_con() -> Result<Con, Error> {
    let mut con = db()?;
    grid_tables(&mut con)?;
    con.commit().map_err(sql)?;
    Ok(con)
}

/// POST /api/grid/approve: web.approve_grid(path, shift_ms).
pub fn approve_grid(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let shift = get(b, "shift_ms");
    let d = grid_of(&path)?;
    let shift = match shift {
        None | Some(Json::Null) => None,
        Some(v) => Some(pyfloat(v)?),
    };
    let mut con = grid_con()?;
    grid_set_plan(&mut con, &path, d.bpm, d.grid_ms, shift)?;
    if shift.is_some() {
        grid_set_ignore(&mut con, &path, d.bpm, d.grid_ms, false, None)?;
    }
    drop(con);
    wr::grid_info_of(&path)
}

/// POST /api/grid/ignore: web.ignore_grid(path, on).
pub fn ignore_grid(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let on = get(b, "on").is_none_or(|v| v.truthy());
    let d = grid_of(&path)?;
    let reading = if on { Some(grids::check_one(&path, d.bpm, d.grid_ms, false).map_err(Error::Py)?) } else { None };
    let mut con = grid_con()?;
    grid_set_ignore(&mut con, &path, d.bpm, d.grid_ms, on, reading.as_ref())?;
    if on {
        grid_set_plan(&mut con, &path, d.bpm, d.grid_ms, None)?;
    }
    drop(con);
    wr::grid_info_of(&path)
}

/// POST /api/grid/write: web.write_grids(dry_run): `grids apply` from the page.
pub fn write_grids(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy("Wait for it to finish first.")?;
    let dry = get(b, "dry_run").is_none_or(|v| v.truthy());
    let mut con = grid_con()?;
    let n = con.query("SELECT path FROM grid_plan", &[]).map_err(sql)?.len();
    con.commit().map_err(sql)?;
    drop(con);
    if n == 0 {
        return Ok(obj(vec![("changed", Json::Bool(false)), ("nothing_approved", Json::Bool(true)), ("traktor_running", Json::Bool(running_now()?))]));
    }
    let out = grids::apply(None, dry).map_err(exit_as_value)?;
    let Json::Object(mut o) = out else { return bad_value() };
    tk::put(&mut o, "traktor_running", Json::Bool(running_now()?));
    Ok(Json::Object(o))
}

/// POST /api/grid/undo: web.undo_grids(): gridfix.undo_write().
pub fn undo_grids(_: &Ctx, _: &Body) -> J {
    super::webjobs::refuse_busy("Wait for it to finish first.")?;
    let rb = tk::app()? == "rekordbox";
    let (rf, n) = undo_write_n(None, rb).map_err(exit_as_value)?;
    let coll = if rb { rbsync::find(None)?.display().to_string() } else { tk::find_collection(None)?.display().to_string() };
    let mut o = vec![("restored_from", s(rf)), ("collection", s(coll))];
    if let Some(n) = n {
        o.push(("approvals_restored", Json::Int(n as i64)));
    }
    Ok(obj(o))
}

// ---- the Setup tab's choices --------------------------------------------------------------------------------------

const PICK_TITLE: &str = "Choose Traktor's collection.nml";
const PS_PICK: &str = r#"
Add-Type -AssemblyName System.Windows.Forms
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$owner = New-Object System.Windows.Forms.Form -Property @{TopMost = $true; ShowInTaskbar = $false}
if ($env:TA_PICK_FOLDER) {
  $d = New-Object System.Windows.Forms.FolderBrowserDialog
  $d.Description = $env:TA_PICK_TITLE
  if ($env:TA_PICK_DIR) { $d.SelectedPath = $env:TA_PICK_DIR }
  if ($d.ShowDialog($owner) -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.SelectedPath) }
} else {
  $d = New-Object System.Windows.Forms.OpenFileDialog
  $d.Title = $env:TA_PICK_TITLE
  $d.Filter = "Traktor collection (collection.nml)|collection.nml|All files (*.*)|*.*"
  if ($env:TA_PICK_DIR) { $d.InitialDirectory = $env:TA_PICK_DIR }
  if ($d.ShowDialog($owner) -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.FileName) }
}
"#;

/// web._pick_command(start, folder, title): the system's own open-file (or choose-folder) dialog; None where there's
/// none (a container, Linux without zenity/kdialog).
fn pick_command(start: Option<&Path>, folder: bool, title: &str) -> Option<std::process::Command> {
    if std::env::var("TRACK_ANALYZER_CONTAINER").as_deref() == Ok("1") {
        return None;
    }
    let st = start.map(|p| p.display().to_string());
    let env = |c: &mut std::process::Command| {
        c.env("TA_PICK_TITLE", title).env("TA_PICK_DIR", st.clone().unwrap_or_default()).env("TA_PICK_FOLDER", if folder { "1" } else { "" });
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let mut c = if cfg!(target_os = "macos") {
        let where_ = match &st { Some(p) if !p.contains('"') => format!(" default location (POSIX file \"{p}\")"), _ => String::new() };
        let what = if folder { "folder" } else { "file" };
        let mut c = std::process::Command::new("osascript");
        c.arg("-e").arg(format!("POSIX path of (choose {what} with prompt \"{title}\"{where_})"));
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-STA", "-Command", PS_PICK]);
        c
    } else if library::clipcore::which_in("zenity", &path).is_some() {
        let mut c = std::process::Command::new("zenity");
        c.arg("--file-selection").arg(format!("--title={title}"));
        c.arg(if folder { "--directory" } else { "--file-filter=collection.nml | *.nml" });
        if let Some(p) = &st {
            c.arg(format!("--filename={p}/"));
        }
        c
    } else if library::clipcore::which_in("kdialog", &path).is_some() {
        let home = std::env::var("HOME").unwrap_or_default();
        let mut c = std::process::Command::new("kdialog");
        c.args(["--title", title]);
        if folder {
            c.args(["--getexistingdirectory", st.as_deref().unwrap_or(&home)]);
        } else {
            c.args(["--getopenfilename", st.as_deref().unwrap_or(&home), "*.nml"]);
        }
        c
    } else {
        return None;
    };
    env(&mut c);
    Some(c)
}

/// web._pick_start(): the current collection's folder, else the first Native Instruments (or Documents) folder.
fn pick_start() -> Result<Option<PathBuf>, Error> {
    match tk::find_collection(None) {
        Ok(c) => return Ok(c.parent().map(Path::to_path_buf)),
        Err(e) if system_exit(&e).is_some() => {}
        Err(e) => return Err(e),
    }
    let dirs: Vec<PathBuf> = library::find::documents_dirs()?.into_iter().map(PathBuf::from).collect();
    Ok(dirs.iter().map(|d| d.join("Native Instruments")).find(|d| d.is_dir()).or_else(|| dirs.iter().find(|d| d.is_dir()).cloned()))
}

/// web.pick_file(folder, start, title, what): the path chosen in the system's dialog, None when cancelled.
fn pick_file(folder: bool, start: Option<PathBuf>, title: &str, what: &str) -> Result<Option<String>, Error> {
    let start = if folder || start.is_some() { start } else { pick_start()? };
    let kind = if folder { "folder" } else { "file" };
    let Some(mut c) = pick_command(start.as_deref(), folder, title) else {
        return value_err(format!("No {kind} dialog here: paste the path of {what} instead."));
    };
    let out = match c.stdin(std::process::Stdio::null()).output() {
        Ok(o) => o,
        Err(e) => return value_err(format!("The {kind} dialog didn't open ({}): paste the path of {what} instead.", crate::web::py_os_error(&e))),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut path = text.trim().to_string();
    if folder && path.chars().count() > 1 {
        path = path.trim_end_matches(['/', '\\']).to_string(); // osascript ends a folder with /
    }
    Ok(if out.status.success() && !path.is_empty() { Some(path) } else { None })
}

/// The settings that read the library again (web.py's `_guesses["key"] = _grids["mtime"] = _fixes["key"] = None`).
fn library_changed() {
    wr::forget_fixes_key();
}

/// POST /api/traktor/collection: web.set_collection(b): {browse}, {path} or {auto}.
pub fn set_collection(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy_exit("changing Traktor's collection")?;
    let path = if get(b, "auto").is_some_and(|v| v.truthy()) {
        None
    } else if get(b, "browse").is_some_and(|v| v.truthy()) {
        match pick_file(false, None, PICK_TITLE, "collection.nml")? {
            Some(p) => Some(p),
            None => return Ok(obj(vec![("cancelled", Json::Bool(true))])),
        }
    } else {
        let empty = s("");
        let p = pystr(or(get(b, "path"), &empty));
        if p.trim().is_empty() {
            return value_err("Give the path of Traktor's collection.nml.");
        }
        Some(p)
    };
    let now = library::find::choose_collection(&tk::settings(), path.as_deref())?;
    library_changed();
    Ok(obj(vec![("collection", now.map_or(Json::Null, s))]))
}

/// POST /api/dj-app: web.set_dj_app(b): {app}.
pub fn set_dj_app(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy_exit("changing the DJ app")?;
    let empty = s("");
    let now = library::find::choose_app(&tk::settings(), &pystr(or(get(b, "app"), &empty)))?;
    library_changed();
    Ok(obj(vec![("app", s(now))]))
}

/// POST /api/rekordbox/database: web.set_rekordbox_database(b), as set_collection for Rekordbox's master.db.
pub fn set_rekordbox_database(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy_exit("changing Rekordbox's database")?;
    let path = if get(b, "auto").is_some_and(|v| v.truthy()) {
        None
    } else if get(b, "browse").is_some_and(|v| v.truthy()) {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
        let start = library::find::default_dirs()?.into_iter().map(PathBuf::from).find(|d| d.is_dir()).unwrap_or(home);
        match pick_file(false, Some(start), "Choose Rekordbox's database (master.db)", "master.db")? {
            Some(p) => Some(p),
            None => return Ok(obj(vec![("cancelled", Json::Bool(true))])),
        }
    } else {
        let empty = s("");
        let p = pystr(or(get(b, "path"), &empty));
        if p.trim().is_empty() {
            return value_err("Give the path of Rekordbox's master.db (or the rekordbox folder holding it).");
        }
        Some(p)
    };
    let now = library::find::choose_database(&tk::settings(), path.as_deref())?;
    library_changed();
    Ok(obj(vec![("database", now.map_or(Json::Null, s))]))
}

/// POST /api/genres/use: web.set_genre_mode(mode): mygenres.set_mode.
pub fn genre_mode(_: &Ctx, b: &Body) -> J {
    super::webjobs::refuse_busy_exit("switching your genres on or off")?;
    let mode = get(b, "mode").map(pystr).unwrap_or_default();
    let _l = wr::lib_lock();
    genretrain::set_mode(&mode)
}

/// POST /api/genres/browse: web.pick_genre_folder(): the folder of example tracks.
pub fn genre_browse(_: &Ctx, _: &Body) -> J {
    let last = match bundle::load(&host::home().join("my_genres.json"))? {
        Some(b) => match jkey(&b, "source").map(bundle::plain).transpose()? {
            Some(v) if v.truthy() => pystr(&v),
            _ => String::new(),
        },
        None => String::new(),
    };
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let start = if !last.is_empty() && Path::new(&last).is_dir() { PathBuf::from(&last) }
        else if home.join("Music").is_dir() { home.join("Music") } else { home };
    match pick_file(true, Some(start), "Choose the folder with your example tracks (one subfolder per genre)",
                    "the folder with your example tracks")? {
        None => Ok(obj(vec![("cancelled", Json::Bool(true))])),
        Some(p) => Ok(obj(vec![("path", s(p))])),
    }
}

// ---- samples ----------------------------------------------------------------------------------------------------------

/// POST /api/samples/reveal: web.reveal_sample(file, folder): only inside the DJ app's sample folder.
pub fn reveal_sample(_: &Ctx, b: &Body) -> J {
    let (file, folder) = (get(b, "file"), get(b, "folder"));
    let root = resolve(&sample_root()?)?;
    let p = if let Some(f) = file.filter(|f| f.truthy()) {
        let Json::Str(f) = f else {
            return Err(Error::Py(format!("TypeError: expected str, bytes or os.PathLike object, not {}", type_name(f))));
        };
        let p = resolve(Path::new(&crate::py_path(f)))?;
        if !p.starts_with(&root) || p == root || !p.is_file() {
            return value_err("not a saved sample");
        }
        show(&p, true);
        p
    } else {
        let name = match folder.filter(|f| f.truthy()) {
            Some(Json::Str(f)) => f.clone(),
            Some(f) => return Err(Error::Py(format!("TypeError: unsupported operand type(s) for /: 'PosixPath' and '{}'", type_name(f)))),
            None => wr::LOOPS_FOLDER.to_string(),
        };
        let p = resolve(&root.join(name))?;
        if p != root && !p.starts_with(&root) {
            return value_err("not a sample folder");
        }
        show(if p.is_dir() { &p } else { &root }, false);
        p
    };
    Ok(obj(vec![("shown", s(p.display().to_string()))]))
}

const SMOOTH_MS: f64 = 5.0;
const EDGE_FADE: usize = 64;
const PRE_ROLL: f64 = 0.5;

pub(super) fn ffmpeg() -> Result<String, Error> {
    match library::clipcore::find_tool("ffmpeg", &library::clipcore::tool_dirs(&host::home())) {
        Some(t) => Ok(t),
        None => value_err(format!("ffmpeg isn't installed ({})", library::clipcore::install_hint("ffmpeg"))),
    }
}

pub(super) fn ffprobe() -> String {
    library::clipcore::find_tool("ffprobe", &library::clipcore::tool_dirs(&host::home())).unwrap_or_else(|| "ffprobe".into())
}

/// web._cut(src, start, length): decoding from PRE_ROLL earlier, the extra cut off after decoding.
fn cut_args(src: &Path, start: f64, length: f64) -> Vec<std::ffi::OsString> {
    let a = (start - PRE_ROLL).max(0.0);
    vec!["-ss".into(), format!("{a:.6}").into(), "-i".into(), src.as_os_str().into(), "-ss".into(), format!("{:.6}", start - a).into(),
         "-t".into(), format!("{length:.6}").into()]
}

/// numpy's float32 cos (its SIMD loop: Cody-Waite reduction and the two polynomials, with fused multiply-adds),
/// so the crossfade's weights are numpy's to the bit.
pub(super) fn np_cos_f32(x: f32) -> f32 {
    np_sincos_f32(x, true)
}

/// numpy's float32 sin: np_cos_f32's loop with the quadrant not moved on by one.
pub(super) fn np_sin_f32(x: f32) -> f32 {
    np_sincos_f32(x, false)
}

fn np_sincos_f32(x: f32, cos: bool) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    if x.abs() > 71_476.06 { // 71476.0625 as float32
        return if cos { (x as f64).cos() as f32 } else { (x as f64).sin() as f32 }; // numpy calls the C library there
    }
    let q = x * f32::from_bits(0x3F22F983); // 2/pi: 0x1.45f306p-1
    let magic = f32::from_bits(0x4B400000); // 0x1.8p+23
    let q = (q + magic) - magic;
    let mut r = q.mul_add(f32::from_bits(0xBFC90FD8), x); // -0x1.921fb0p+00
    r = q.mul_add(f32::from_bits(0xB4A8885A), r); // -0x1.5110b4p-22
    r = q.mul_add(f32::from_bits(0xA7C234C4), r); // -0x1.846988p-48
    let r2 = r * r;
    let mut c = f32::from_bits(0x37CC730B).mul_add(r2, f32::from_bits(0xBAB6036E)); // 0x1.98e616p-16, -0x1.6c06dcp-10
    c = c.mul_add(r2, f32::from_bits(0x3D2AAA9E)); // 0x1.55553cp-05
    c = c.mul_add(r2, -0.5);
    c = c.mul_add(r2, 1.0);
    let mut sn = f32::from_bits(0x363E9DDE).mul_add(r2, f32::from_bits(0xB95035DD)); // 0x1.7d3bbcp-19, -0x1.a06bbap-13
    sn = sn.mul_add(r2, f32::from_bits(0x3C0888CD)); // 0x1.11119ap-07
    sn = sn.mul_add(r2, f32::from_bits(0xBE2AAAAB)); // -0x1.555556p-03
    sn = sn.mul_add(r2, 0.0);
    sn = sn.mul_add(r, r);
    let iq = (q as i32).wrapping_add(cos as i32);
    let v = if iq & 1 == 0 { sn } else { c };
    if iq & 2 != 0 { 0.0 - v } else { v }
}

/// web._render_loop(src, start, length, smooth, out_args): ffmpeg writes the loop [start, start + length) with
/// out_args, the track's exact samples with Traktor's EDGE_FADE at both ends (and, smooth, the last SMOOTH_MS faded
/// into the audio before the start). start is in Traktor's time. (status ok, stdout, stderr) of the last ffmpeg.
pub(super) fn render_loop(src: &Path, start: f64, length: f64, smooth: bool, out_args: &[std::ffi::OsString]) -> Result<(bool, Vec<u8>, Vec<u8>), Error> {
    use std::io::Write;
    let exe = ffmpeg()?;
    let info = std::process::Command::new(ffprobe()).args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=sample_rate,channels",
        "-of", "csv=p=0"]).arg(src).output()?;
    let info = String::from_utf8_lossy(&info.stdout).trim().to_string();
    let parts: Vec<&str> = info.split(',').collect();
    let int = |x: Option<&&str>| -> Result<i64, Error> {
        let x = x.copied().unwrap_or("");
        x.trim().parse::<i64>().map_err(|_| Error::Py(format!("ValueError: invalid literal for int() with base 10: {}", py_repr(x))))
    };
    let (sr, ch) = (int(parts.first())?, int(parts.get(1))?);
    if parts.len() < 2 {
        return Err(Error::Py("IndexError: list index out of range".into()));
    }
    let off = grids::audio_offset(&src.to_string_lossy()).map_err(Error::Py)?;
    let srf = sr as f64;
    let start = (start - off as f64 / srf).max(0.0);
    let pre = if smooth { ((SMOOTH_MS / 1000.0 * srf).round_ties_even() as i64).min((start * srf) as i64) } else { 0 };
    let mut args = vec!["-v".into(), "error".into()];
    args.extend(cut_args(src, start - pre as f64 / srf, length + pre as f64 / srf));
    args.extend(["-map", "0:a:0", "-f", "f32le", "-acodec", "pcm_f32le", "-"].map(std::ffi::OsString::from));
    let raw = std::process::Command::new(&exe).args(&args).output()?;
    if !raw.status.success() || raw.stdout.is_empty() {
        return Ok((false, raw.stdout, raw.stderr));
    }
    let chn = ch.max(1) as usize;
    let x: Vec<f32> = raw.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let frames = x.len() / chn;
    let pre = pre as usize;
    let mut y: Vec<f32> = x[pre.min(frames) * chn..frames * chn].to_vec();
    let ny = y.len() / chn;
    let n = pre.min(ny / 2);
    if n > 0 {
        // np.linspace(0, pi, n, dtype=float32): in float64, the last point pi, then float32
        let step = std::f64::consts::PI / (n as f64 - 1.0);
        let fade: Vec<f32> = (0..n).map(|i| {
            let t = if n == 1 { 0.0 } else if i == n - 1 { std::f64::consts::PI } else { i as f64 * step };
            0.5f32 - 0.5f32 * np_cos_f32(t as f32)
        }).collect();
        for (k, w) in fade.iter().enumerate() {
            let (yi, xi) = (ny - n + k, pre - n + k);
            for c in 0..chn {
                y[yi * chn + c] = y[yi * chn + c] * (1.0 - w) + x[xi * chn + c] * w;
            }
        }
    }
    let e = EDGE_FADE.min(ny / 4);
    for i in 0..e {
        let g = (i as f32 / EDGE_FADE as f32).sqrt();
        for c in 0..chn {
            y[i * chn + c] *= g;
            y[(ny - 1 - i) * chn + c] *= g;
        }
    }
    let mut child = std::process::Command::new(&exe).args(["-v", "error", "-f", "f32le", "-ar", &sr.to_string(), "-ac", &ch.to_string(), "-i", "pipe:0"])
        .args(out_args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn()?;
    let data: Vec<u8> = y.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut stdin = child.stdin.take().expect("piped");
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child.wait_with_output()?;
    let _ = writer.join();
    Ok((out.status.success(), out.stdout, out.stderr))
}

/// web._wav_codec(src): the source's resolution kept (32-bit float for decoded lossy files).
pub(super) fn wav_codec(src: &Path) -> Result<&'static str, Error> {
    let out = std::process::Command::new(ffprobe()).args(["-v", "error", "-select_streams", "a:0", "-show_entries",
        "stream=codec_name,sample_fmt,bits_per_raw_sample,bits_per_sample", "-of", "json"]).arg(src).output()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v = pyjson::loads(if text.is_empty() { "{}" } else { &text }).map_err(|m| Error::Py(format!("JSONDecodeError: {m}")))?;
    let st = match jkey(&v, "streams") {
        Some(Json::List(l)) if !l.is_empty() => l[0].clone(),
        _ => Json::Object(vec![]),
    };
    let st_s = |k: &str| match jkey(&st, k) { Some(Json::Str(x)) => x.clone(), _ => String::new() };
    let codec = st_s("codec_name");
    let lossless = codec.starts_with("pcm_") || ["flac", "alac", "wavpack", "ape"].contains(&codec.as_str());
    let raw = jkey(&st, "bits_per_raw_sample").filter(|v| v.truthy());
    let bits = match raw.or_else(|| jkey(&st, "bits_per_sample").filter(|v| v.truthy())) {
        None => 0,
        Some(v) => py_int_of(v)?,
    };
    let fmt = st_s("sample_fmt");
    Ok(if lossless && fmt.starts_with("flt") { "pcm_f32le" }
       else if lossless && bits == 16 { "pcm_s16le" }
       else if lossless && bits == 32 && fmt.starts_with("s32") && raw.is_none() { "pcm_s32le" }
       else if lossless { "pcm_s24le" } else { "pcm_f32le" })
}

/// re.sub(r'[/:\\\x00-\x1f]+', "-", t).strip()
fn clean_name(t: &str) -> String {
    let mut out = String::new();
    let mut run = false;
    for c in t.chars() {
        if c == '/' || c == ':' || c == '\\' || (c as u32) < 0x20 {
            if !run {
                out.push('-');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out.trim().to_string()
}

/// s[:n] with Python's negative n.
fn py_slice(x: &str, n: i64) -> String {
    let len = x.chars().count() as i64;
    let end = if n < 0 { (len + n).max(0) } else { n.min(len) };
    x.chars().take(end as usize).collect()
}

/// POST /api/samples/save: web.save_loop(path, start, len, folder, bar, kind, smooth): a WAV sample in the DJ app's
/// sample folder, never overwriting; one already saved isn't saved again.
pub fn save_loop(_: &Ctx, b: &Body) -> J {
    let path = pystr(body(b, "path")?);
    let start = pyfloat(body(b, "start")?)?;
    let length = pyfloat(body(b, "len")?)?;
    let folder = pystr(body(b, "folder")?);
    let zero = Json::Int(0);
    let bar = py_int_of(get(b, "bar").unwrap_or(&zero))?;
    let kind = chars(&get(b, "kind").map_or("loop".to_string(), pystr), 40);
    let smooth = get(b, "smooth").is_some_and(|v| v.truthy());
    let src = playable(&path)?;
    if !((0.0..3600.0).contains(&start) && length > 0.0 && length <= 120.0) {
        return value_err("start / length out of range");
    }
    for had in wr::saved_samples(&path)? {
        let n = |k: &str| jkey(&had, k).and_then(jnum).unwrap_or(f64::NAN);
        if (n("start") - start).abs() < 0.002 && (n("len") - length).abs() < 0.002 && jkey(&had, "smooth") == Some(&Json::Bool(smooth)) {
            let file = jkey(&had, "file").cloned().unwrap_or(Json::Null);
            let name = match &file { Json::Str(f) => wr::path_name(f).to_string(), _ => String::new() };
            return Ok(obj(vec![("saved", file), ("folder", jkey(&had, "folder").cloned().unwrap_or(Json::Null)), ("file", s(name)),
                               ("already", Json::Bool(true))]));
        }
    }
    let root = sample_root()?;
    let mut folders: Vec<String> = vec![wr::LOOPS_FOLDER.into()];
    if root.is_dir() {
        for e in std::fs::read_dir(&root)?.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && !n.starts_with('.') {
                folders.push(n);
            }
        }
    }
    if !folders.contains(&folder) {
        return value_err("unknown sample folder");
    }
    ffmpeg()?;
    let (artist, title, bpm) = {
        let mut con = Con::open(&db_path()).map_err(sql)?;
        let r = con.query("SELECT artist, COALESCE(title, filename), COALESCE(traktor_bpm, bpm) FROM tracks WHERE path=?", &[Value::Text(path.clone())])
            .map_err(sql)?;
        let r = r.into_iter().next().ok_or_else(|| Error::Py("TypeError: cannot unpack non-iterable NoneType object".into()))?;
        let txt = |v: &Value| match v { Value::Text(t) => Some(t.clone()), Value::Null => None, other => Some(py_str(&value_json(other))) };
        let bpm = match &r[2] { Value::Real(x) => Some(*x), Value::Int(i) => Some(*i as f64), _ => None };
        (txt(&r[0]).filter(|a| !a.is_empty()), txt(&r[1]).unwrap_or_else(|| "None".into()), bpm.filter(|b| *b != 0.0))
    };
    let bars = bpm.map(|b| (length / (4.0 * 60.0 / b)).round_ties_even() as i64).filter(|b| *b != 0);
    let tail = clean_name(&format!(" - loop {} bars from bar {bar} ({kind}{}){}", bars.map_or(String::new(), |b| b.to_string()),
        if smooth { ", smooth" } else { "" }, bpm.map_or(String::new(), |b| format!(" {} BPM", (b + 0.5).floor() as i64))));
    let head = clean_name(&format!("{}{title}", artist.as_ref().map_or(String::new(), |a| format!("{a} - "))));
    let name = format!("{} {}", py_slice(&head, 150 - tail.chars().count() as i64).trim_end_matches([' ', '-']), tail.trim_start());
    let out_dir = root.join(&folder);
    std::fs::create_dir_all(&out_dir)?;
    let (mut out, mut n) = (out_dir.join(format!("{name}.wav")), 1);
    while out.exists() {
        n += 1;
        out = out_dir.join(format!("{name} ({n}).wav"));
    }
    let src_name = wr::path_name(&path).to_string();
    let note = format!("Loop from {src_name} at {start:.3} s, {length:.3} s{}, edge fades, Traktor time, saved by Track Analyzer",
                       if smooth { format!(", {} ms crossfade", SMOOTH_MS as i64) } else { String::new() });
    let args: Vec<std::ffi::OsString> = vec!["-map".into(), "0:a:0".into(), "-map_metadata".into(), "-1".into(), "-c:a".into(), wav_codec(&src)?.into(),
        "-metadata".into(), format!("title={} (loop, bar {bar})", clean_name(&title)).into(), "-metadata".into(),
        format!("artist={}", clean_name(artist.as_deref().unwrap_or(""))).into(), "-metadata".into(), format!("comment={note}").into(),
        "-n".into(), out.as_os_str().into()];
    let (ok, _o, err) = render_loop(&src, start, length, smooth, &args)?;
    if !ok || !out.exists() {
        return value_err(format!("ffmpeg couldn't save the loop: {}", chars(&String::from_utf8_lossy(&err), 200)));
    }
    let mut con = wr::saved_db()?;
    con.execute("INSERT OR REPLACE INTO saved_sample VALUES (?,?,?,?,?,?)", &[Value::Text(out.display().to_string()), Value::Text(src_name),
        Value::Real(analysis::np::py_round(start, 3)), Value::Real(analysis::np::py_round(length, 3)), Value::Int(smooth as i64),
        Value::Int(wr::SAMPLE_FORMAT)]).map_err(sql)?;
    con.commit().map_err(sql)?;
    host::log(&format!("Saved loop: {}", out.display()));
    Ok(obj(vec![("saved", s(out.display().to_string())), ("folder", s(folder)),
                ("file", s(out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// test_collection_choice.py's windows_dialog_script_parses: CI can't click a dialog, but PowerShell can check
    /// the script without running it.
    #[cfg(windows)]
    #[test]
    fn windows_dialog_script_parses() {
        let check = "$e = $null; [System.Management.Automation.Language.Parser]::ParseInput($env:TA_SCRIPT, [ref]$null, [ref]$e) \
                     | Out-Null; if ($e.Count) { $e | ForEach-Object { $_.Message }; exit 1 }";
        let r = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", check])
            .env("TA_SCRIPT", PS_PICK).output().unwrap();
        assert!(r.status.success(), "{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
        assert!(pick_command(None, false, PICK_TITLE).is_some());
    }

    #[test]
    fn cos_as_numpy() {
        // np.cos(np.linspace(0, np.pi, 221, dtype=np.float32)).view(np.uint32) from numpy 1.26 (its SIMD loop): a
        // correctly rounded cos differs in about one value of six
        const WANT: [u32; 221] = [0x3f800000,0x3f7ff951,0x3f7fe546,0x3f7fc3df,0x3f7f951e,0x3f7f5906,0x3f7f0f99,0x3f7eb8db,0x3f7e54d2,0x3f7de381,0x3f7d64f0,0x3f7cd925,0x3f7c4026,0x3f7b99fd,0x3f7ae6b1,0x3f7a264c,0x3f7958d8,0x3f787e60,0x3f7796f0,0x3f76a292,0x3f75a155,0x3f749345,0x3f737871,0x3f7250e7,0x3f711cb6,0x3f6fdbf0,0x3f6e8ea4,0x3f6d34e4,0x3f6bcec2,0x3f6a5c51,0x3f68dda5,0x3f6752d0,0x3f65bbe7,0x3f641901,0x3f626a32,0x3f60af92,0x3f5ee937,0x3f5d1739,0x3f5b39b1,0x3f5950b6,0x3f575c64,0x3f555cd4,0x3f535220,0x3f513c64,0x3f4f1bbd,0x3f4cf045,0x3f4aba1b,0x3f48795b,0x3f462e25,0x3f43d896,0x3f4178ce,0x3f3f0eec,0x3f3c9b12,0x3f3a1d5e,0x3f3795f3,0x3f3504f3,0x3f326a80,0x3f2fc6bc,0x3f2d19cc,0x3f2a63d2,0x3f27a4f4,0x3f24dd55,0x3f220d1b,0x3f1f346b,0x3f1c536b,0x3f196a43,0x3f167918,0x3f138012,0x3f107f59,0x3f0d7716,0x3f0a676f,0x3f075090,0x3f0432a0,0x3f010dc9,0x3efbc46b,0x3ef56020,0x3eeeef06,0x3ee87173,0x3ee1e7bd,0x3edb523c,0x3ed4b149,0x3ece053b,0x3ec74e6b,0x3ec08d35,0x3eb9c1ed,0x3eb2ecf7,0x3eac0eaa,0x3ea52761,0x3e9e3779,0x3e973f4f,0x3e903f40,0x3e8937a9,0x3e8228e8,0x3e7626b6,0x3e67eec4,0x3e59aab7,0x3e4b5b4d,0x3e3d0145,0x3e2e9d60,0x3e20305d,0x3e11bafd,0x3e033e01,0x3de97459,0x3dcc607f,0x3daf41f9,0x3d921a4e,0x3d69d604,0x3d2f6b17,0x3ce9ee45,0x3c69f448,0xb33bbd2e,0xbc69f4a6,0xbce9ee73,0xbd2f6b2f,0xbd69d5fc,0xbd921a4a,0xbdaf41f5,0xbdcc607b,0xbde97455,0xbe033dff,0xbe11bafb,0xbe20305b,0xbe2e9d5e,0xbe3d0143,0xbe4b5b4b,0xbe59aab5,0xbe67eec2,0xbe7626b4,0xbe8228e6,0xbe8937a7,0xbe903f3e,0xbe973f51,0xbe9e377b,0xbea52763,0xbeac0eab,0xbeb2ecf9,0xbeb9c1ef,0xbec08d33,0xbec74e6a,0xbece0539,0xbed4b147,0xbedb5237,0xbee1e7bb,0xbee87174,0xbeeeef04,0xbef56022,0xbefbc46b,0xbf010dcb,0xbf0432a0,0xbf075091,0xbf0a676f,0xbf0d7717,0xbf107f59,0xbf138014,0xbf167918,0xbf196a44,0xbf1c536b,0xbf1f346c,0xbf220d1a,0xbf24dd56,0xbf27a4f3,0xbf2a63d3,0xbf2d19cb,0xbf2fc6bd,0xbf326a7f,0xbf3504f3,0xbf3795f1,0xbf3a1d5d,0xbf3c9b12,0xbf3f0eeb,0xbf4178cf,0xbf43d895,0xbf462e26,0xbf48795b,0xbf4aba1b,0xbf4cf045,0xbf4f1bbd,0xbf513c64,0xbf535221,0xbf555cd3,0xbf575c64,0xbf5950b6,0xbf5b39b1,0xbf5d1738,0xbf5ee937,0xbf60af91,0xbf626a33,0xbf641900,0xbf65bbe7,0xbf6752cf,0xbf68dda5,0xbf6a5c52,0xbf6bcec2,0xbf6d34e5,0xbf6e8ea4,0xbf6fdbf0,0xbf711cb6,0xbf7250e7,0xbf737870,0xbf749345,0xbf75a155,0xbf76a293,0xbf7796ef,0xbf787e61,0xbf7958d8,0xbf7a264c,0xbf7ae6b1,0xbf7b99fd,0xbf7c4026,0xbf7cd925,0xbf7d64f0,0xbf7de381,0xbf7e54d1,0xbf7eb8db,0xbf7f0f99,0xbf7f5906,0xbf7f951e,0xbf7fc3df,0xbf7fe546,0xbf7ff951,0xbf800000];
        let step = std::f64::consts::PI / 220.0;
        for (i, w) in WANT.iter().enumerate() {
            let x = if i == 220 { std::f64::consts::PI } else { i as f64 * step } as f32;
            assert_eq!(np_cos_f32(x).to_bits(), *w, "at {i}");
        }
    }

    #[test]
    fn names_cleaned_as_python() {
        assert_eq!(clean_name(" a/b:c\\\\d\u{1}\u{2}e "), "a-b-c-d-e");
        assert_eq!(py_slice("abcdef", -2), "abcd");
        assert_eq!(py_slice("abc", 10), "abc");
        assert_eq!(pyrepr(&Json::Object(vec![("a".into(), Json::List(vec![Json::Null, Json::Bool(true), Json::Str("x'".into())]))])),
                   "{'a': [None, True, \"x'\"]}");
    }
}
