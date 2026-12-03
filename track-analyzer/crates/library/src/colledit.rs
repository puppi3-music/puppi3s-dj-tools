//! collection.py beyond the scan (docs/RUST.md stage 13-3): holds, values set by hand, the feedback log, the colour
//! guesses, writing results into the files' tags and putting them back, the summary, search and mix suggestions.
//! The SQL goes through store's [`Sql`] on the connection Python opened (Python keeps each `with sqlite3.connect()`
//! as it was: its commit at the end). `Error::Unsupported` is returned before anything is written: Python's code
//! runs then.

use crate::collection::{multi_genre_with, stat, under};
use crate::pathpy;
use crate::py;
use crate::traktor::{Error, Result};
use std::collections::HashSet;
use store::pyjson::{dumps_utf8, loads, Json};
use store::{BoxError, Sql, Value};

const WIN: bool = cfg!(windows);

fn sql_err(e: BoxError) -> Error {
    Error::Raised(e)
}

fn unsup<T>(m: &str) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}

fn q(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<Vec<Vec<Value>>> {
    sql.query(s, p).map_err(sql_err)
}

fn x(sql: &mut dyn Sql, s: &str, p: &[Value]) -> Result<()> {
    sql.execute(s, p).map_err(sql_err)
}

fn text(v: &Value) -> Result<Option<String>> {
    match v {
        Value::Null => Ok(None),
        Value::Text(s) => Ok(Some(s.clone())),
        _ => unsup("a value that isn't text"),
    }
}

fn t(s: &str) -> Value {
    Value::Text(s.to_owned())
}

/// Python's truth value of an SQL value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Int(i) => *i != 0,
        Value::Real(f) => *f != 0.0,
        Value::Text(s) => !s.is_empty(),
        Value::Blob(b) => !b.is_empty(),
    }
}

/// Python's `==` of two SQL values (1 == 1.0).
pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(i), Value::Real(f)) | (Value::Real(f), Value::Int(i)) => (*i as f64) == *f && f.fract() == 0.0,
        _ => a == b,
    }
}

pub fn to_json(v: &Value) -> Result<Json> {
    Ok(match v {
        Value::Null => Json::Null,
        Value::Int(i) => Json::Int(*i),
        Value::Real(f) => Json::Float(*f),
        Value::Text(s) => Json::Str(s.clone()),
        Value::Blob(_) => return unsup("a blob"),
    })
}

fn from_json(j: &Json) -> Result<Value> {
    Ok(match j {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Int(*b as i64),
        Json::Int(i) => Value::Int(*i),
        Json::Float(f) if f.is_nan() => Value::Null, // sqlite3 binds NaN as NULL
        Json::Float(f) => Value::Real(*f),
        Json::Str(s) => Value::Text(s.clone()),
        _ => return unsup("a list in manual.was"),
    })
}

/// `time.strftime(fmt)` in local time: "%Y-%m-%d %H:%M" or, `seconds`, "%Y-%m-%d %H:%M:%S".
pub fn now(seconds: bool) -> Result<String> {
    let [y, mo, d, h, mi, s] = crate::localtime::local_now();
    let m = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}");
    Ok(if seconds { format!("{m}:{s:02}") } else { m })
}

/// A row by column name (`dict(sqlite3.Row)`), in the table's order.
#[derive(Clone, Debug, Default)]
pub struct Row(pub Vec<(String, Value)>);

impl Row {
    pub fn get(&self, k: &str) -> Value {
        self.0.iter().find(|c| c.0 == k).map_or(Value::Null, |c| c.1.clone())
    }

    pub fn set(&mut self, k: &str, v: Value) {
        match self.0.iter_mut().find(|c| c.0 == k) {
            Some(c) => c.1 = v,
            None => self.0.push((k.to_owned(), v)),
        }
    }

    /// `a or b or ...`: the first true value, else the last.
    fn or(&self, ks: &[&str]) -> Value {
        let mut v = Value::Null;
        for k in ks {
            v = self.get(k);
            if truthy(&v) {
                break;
            }
        }
        v
    }
}

/// `SELECT * FROM table ...` as rows by name.
fn select_all(sql: &mut dyn Sql, table: &str, rest: &str, p: &[Value]) -> Result<Vec<Row>> {
    let names: Vec<String> = q(sql, &format!("PRAGMA table_info({table})"), &[])?.into_iter()
        .map(|r| text(&r[1]).map(|s| s.unwrap_or_default())).collect::<Result<_>>()?;
    if names.is_empty() {
        return Err(Error::Py(format!("sqlite3.Error: no such table: {table}")));
    }
    let rows = q(sql, &format!("SELECT {} FROM {table} {rest}", names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ")), p)?;
    Ok(rows.into_iter().map(|r| Row(names.iter().cloned().zip(r).collect())).collect())
}

fn total_changes(sql: &mut dyn Sql) -> Result<i64> {
    match q(sql, "SELECT total_changes()", &[])?.first().and_then(|r| r.first()) {
        Some(Value::Int(n)) => Ok(*n),
        _ => unsup("total_changes"),
    }
}

// ---- holds ------------------------------------------------------------------------------------------------------

pub const HOLDS: [(&str, &str, &str); 2] = [("genre", "genre_keep", "genre"), ("colour", "color_keep", "colour")];

fn hold(kind: &str) -> Result<(&'static str, &'static str)> {
    HOLDS.iter().find(|h| h.0 == kind).map(|h| (h.1, h.2)).map_or_else(|| unsup("a hold kind that isn't one"), Ok)
}

/// _hold_db's tables.
pub fn hold_tables(sql: &mut dyn Sql) -> Result<()> {
    for (_, table, col) in HOLDS {
        x(sql, &format!("CREATE TABLE IF NOT EXISTS {table} (path TEXT PRIMARY KEY, {col} TEXT, at TEXT)"), &[])?;
    }
    Ok(())
}

/// held(kind)'s paths (on _hold_db's connection).
pub fn held(sql: &mut dyn Sql, kind: &str) -> Result<Vec<Value>> {
    let (table, _) = hold(kind)?;
    Ok(q(sql, &format!("SELECT path FROM {table}"), &[])?.into_iter().map(|mut r| r.remove(0)).collect())
}

/// set_hold's writes (the feedback is logged after, on its own connection): con.total_changes.
pub fn set_hold(sql: &mut dyn Sql, kind: &str, values: &[(Value, Value)], on: bool) -> Result<i64> {
    let (table, _) = hold(kind)?;
    if on {
        let now = now(false)?;
        for (p, v) in values {
            x(sql, &format!("INSERT OR IGNORE INTO {table} VALUES (?, ?, ?)"), &[p.clone(), v.clone(), t(&now)])?;
        }
    } else {
        for (p, _) in values {
            x(sql, &format!("DELETE FROM {table} WHERE path=?"), &[p.clone()])?;
        }
    }
    total_changes(sql)
}

/// set_hold's feedback items: (path, {"what", "on", "value"}).
pub fn hold_feedback(kind: &str, values: &[(Value, Value)], on: bool) -> Result<Vec<(Value, Json)>> {
    values.iter().map(|(p, v)| Ok((p.clone(), Json::Object(vec![
        ("what".into(), Json::Str(kind.into())), ("on".into(), Json::Bool(on)), ("value".into(), to_json(v)?)]))))
        .collect()
}

/// holds_list (on _hold_db's connection): {kind: [{file, kind, since, path}]}.
pub fn holds_list(sql: &mut dyn Sql) -> Result<Json> {
    let mut out = Vec::new();
    for (kind, table, col) in HOLDS {
        let mut l = Vec::new();
        for r in q(sql, &format!("SELECT path, {col}, at FROM {table} ORDER BY at, path"), &[])? {
            let Some(p) = text(&r[0])? else { return unsup("a NULL path") };
            l.push(Json::Object(vec![("file".into(), Json::Str(pathpy::name(&p, WIN)?)), (kind.into(), to_json(&r[1])?),
                                     ("since".into(), to_json(&r[2])?), ("path".into(), Json::Str(p))]));
        }
        out.push((kind.to_owned(), Json::List(l)));
    }
    Ok(Json::Object(out))
}

/// hold_matching's values: on, the scanned tracks whose path has `text` (any case) with their tag genre / Traktor
/// colour (`sql` on NATIVE_DB); off, the held ones (`sql` on _hold_db). Python's errors where there are none or
/// more than 10.
pub fn hold_matching(sql: &mut dyn Sql, kind: &str, txt: &str, on: bool) -> Result<Vec<(Value, Value)>> {
    hold(kind)?;
    let tl = txt.to_lowercase();
    let has = |p: &Value| -> Result<bool> {
        match p {
            Value::Text(s) => Ok(s.to_lowercase().contains(&tl)),
            _ => unsup("a path that isn't text"),
        }
    };
    let mut values: Vec<(Value, Value)> = Vec::new();
    if on {
        for r in q(sql, "SELECT path, tag_genre, traktor_color FROM tracks", &[])? {
            if has(&r[0])? {
                let v = if kind == "genre" { r[1].clone() } else { r[2].clone() };
                match values.iter_mut().find(|e| e.0 == r[0]) {
                    Some(e) => e.1 = v,
                    None => values.push((r[0].clone(), v)),
                }
            }
        }
    } else {
        let mut seen = HashSet::new();
        for p in held(sql, kind)? {
            if has(&p)? && seen.insert(format!("{p:?}")) {
                values.push((p, Value::Null));
            }
        }
    }
    if values.is_empty() {
        return Err(Error::Py(format!("SystemExit: No {} track has \"{txt}\" in its path.", if on { "scanned" } else { "held" })));
    }
    if values.len() > 10 {
        return Err(Error::Py(format!("SystemExit: \"{txt}\" matches {} tracks; use more of the name.", values.len())));
    }
    Ok(values)
}

/// hold_matching's answer: {"held"/"released": the file names sorted, "kind"}.
pub fn hold_matching_result(kind: &str, values: &[(Value, Value)], on: bool) -> Result<Json> {
    let mut names = values.iter().map(|(p, _)| match p {
        Value::Text(s) => pathpy::name(s, WIN),
        _ => unsup("a path that isn't text"),
    }).collect::<Result<Vec<_>>>()?;
    names.sort();
    Ok(Json::Object(vec![((if on { "held" } else { "released" }).into(), Json::List(names.into_iter().map(Json::Str).collect())),
                         ("kind".into(), Json::Str(kind.into()))]))
}

// ---- values set by hand ---------------------------------------------------------------------------------------

/// MANUAL: field -> the columns a hand value replaces.
fn manual_cols_of(field: &str) -> Result<&'static [&'static str]> {
    match field {
        "genre" => Ok(&["genre", "my_genre"]),
        "hype" => Ok(&["hype"]),
        "bpm" => Ok(&["traktor_bpm"]),
        _ => unsup("a manual field that isn't one"),
    }
}

pub fn manual_table(sql: &mut dyn Sql) -> Result<()> {
    x(sql, "CREATE TABLE IF NOT EXISTS manual (path TEXT, field TEXT, value TEXT, was TEXT, at TEXT, PRIMARY KEY (path, field))", &[])
}

/// _manual_cols(field, value): the column values; Python's ValueError where int()/float() refuse the text.
fn manual_vals(field: &str, value: &str) -> Result<Vec<Value>> {
    Ok(match field {
        "genre" => vec![t(value), t(value)],
        "hype" => match py::int(value) {
            Some(i) if i64::try_from(i).is_ok() && value.is_ascii() => vec![Value::Int(i as i64)],
            Some(_) => return unsup("int() past i64 or of other digits"),
            None => return Err(Error::Py(format!("ValueError: invalid literal for int() with base 10: {}", tags::util::py_repr_str(value)))),
        },
        _ => match py::float(value) {
            Some(f) if f.is_nan() => vec![Value::Null],
            Some(f) => vec![Value::Real(f)],
            None => return Err(Error::Py(format!("ValueError: could not convert string to float: {}", tags::util::py_repr_str(value)))),
        },
    })
}

/// manual(): [(path, field, value)] in the table's order (Python folds them into {path: {field: value}}).
pub fn manual_rows(sql: &mut dyn Sql) -> Result<Vec<Vec<Value>>> {
    manual_table(sql)?;
    q(sql, "SELECT path, field, value FROM manual", &[])
}

/// _is_native: the connection's file is NATIVE_DB.
pub fn is_native(sql: &mut dyn Sql, native_db: &str) -> Result<bool> {
    let f = match q(sql, "PRAGMA database_list", &[])?.first().map(|r| r[2].clone()) {
        Some(Value::Text(f)) => f,
        Some(Value::Null) => return Ok(false),
        _ => return unsup("database_list"),
    };
    if f.is_empty() {
        return Ok(false);
    }
    // Path == Path: on Windows the parts compared through str.lower
    let fold = |p: String| if WIN { crate::py::lower(&p) } else { p };
    Ok(fold(pathpy::resolve(&f)?) == fold(pathpy::resolve(native_db)?))
}

/// apply_manual(con): how many rows got their hand values back.
pub fn apply_manual(sql: &mut dyn Sql, native_db: &str) -> Result<i64> {
    if !is_native(sql, native_db)? {
        return Ok(0);
    }
    manual_table(sql)?;
    let rows = q(sql, "SELECT path, field, value, was FROM manual", &[])?;
    // everything that could make Python raise half way is checked before the first write
    let mut plan = Vec::new();
    for r in &rows {
        let Some(field) = text(&r[1])? else { return unsup("a NULL field") };
        let cols = manual_cols_of(&field)?;
        let Some(value) = text(&r[2])? else { return unsup("a NULL manual value") };
        let want = manual_vals(&field, &value).or_else(|e| if matches!(e, Error::Py(_)) { unsup("a hand value Python can't read") } else { Err(e) })?;
        let Some(was) = text(&r[3])? else { return unsup("a NULL was") };
        let Ok(Json::List(was)) = loads(&was) else { return unsup("was that isn't a JSON list") };
        let was = was.iter().map(from_json).collect::<Result<Vec<_>>>()?;
        plan.push((r[0].clone(), field, cols, want, was));
    }
    let mut n = 0;
    for (p, field, cols, want, was) in plan {
        let cur = q(sql, &format!("SELECT {} FROM tracks WHERE path=?", cols.join(", ")), &[p.clone()])?;
        let Some(cur) = cur.into_iter().next() else { continue };
        if cur.len() == want.len() && cur.iter().zip(&want).all(|(a, b)| py_eq(a, b)) {
            continue;
        }
        let was: Vec<Json> = cur.iter().zip(&want).zip(&was)
            .map(|((c, w), o)| to_json(if !py_eq(c, w) { c } else { o })).collect::<Result<_>>()?;
        x(sql, "UPDATE manual SET was=? WHERE path=? AND field=?", &[t(&dumps_utf8_ascii(&Json::List(was))), p.clone(), t(&field)])?;
        let mut args = want.clone();
        args.push(p);
        x(sql, &format!("UPDATE tracks SET {} WHERE path=?", cols.iter().map(|c| format!("{c}=?")).collect::<Vec<_>>().join(", ")), &args)?;
        n += 1;
    }
    sql.commit().map_err(sql_err)?;
    Ok(n)
}

/// json.dumps with its defaults (ensure_ascii).
fn dumps_utf8_ascii(j: &Json) -> String {
    store::pyjson::dumps(j)
}

/// set_manual(path, field, value) on NATIVE_DB's connection (the feedback is logged after, by Python's caller).
pub fn set_manual(sql: &mut dyn Sql, path: &str, field: &str, value: Option<&str>) -> Result<()> {
    let cols = manual_cols_of(field)?;
    let now = now(false)?;
    let want = match value {
        Some(v) => Some(manual_vals(field, v)?),
        None => None,
    };
    manual_table(sql)?;
    let set = cols.iter().map(|c| format!("{c}=?")).collect::<Vec<_>>().join(", ");
    let had = q(sql, "SELECT was FROM manual WHERE path=? AND field=?", &[t(path), t(field)])?;
    match want {
        None => {
            if let Some(h) = had.first() {
                let Some(was) = text(&h[0])? else { return unsup("a NULL was") };
                let Ok(Json::List(was)) = loads(&was) else { return unsup("was that isn't a JSON list") };
                if was.len() != cols.len() {
                    return unsup("was of another length");
                }
                let mut args = was.iter().map(from_json).collect::<Result<Vec<_>>>()?;
                args.push(t(path));
                x(sql, &format!("UPDATE tracks SET {set} WHERE path=?"), &args)?;
                x(sql, "DELETE FROM manual WHERE path=? AND field=?", &[t(path), t(field)])?;
            }
        }
        Some(want) => {
            if had.is_empty() {
                let cur = q(sql, &format!("SELECT {} FROM tracks WHERE path=?", cols.join(", ")), &[t(path)])?;
                let Some(cur) = cur.into_iter().next() else {
                    return Err(Error::Py(format!("ValueError: {path} is not in the collection; scan it first")));
                };
                let was = Json::List(cur.iter().map(to_json).collect::<Result<_>>()?);
                x(sql, "INSERT INTO manual VALUES (?, ?, ?, ?, ?)", &[t(path), t(field), Value::Null, t(&dumps_utf8_ascii(&was)), t(&now)])?;
            }
            x(sql, "UPDATE manual SET value=?, at=? WHERE path=? AND field=?", &[t(value.unwrap()), t(&now), t(path), t(field)])?;
            let mut args = want;
            args.push(t(path));
            x(sql, &format!("UPDATE tracks SET {set} WHERE path=?"), &args)?;
        }
    }
    Ok(())
}

// ---- the feedback log, the colour guesses ----------------------------------------------------------------------

/// _feedback_table: the log, the first time with the answers given before it existed.
pub fn feedback_table(sql: &mut dyn Sql) -> Result<()> {
    if !q(sql, "SELECT 1 FROM sqlite_master WHERE name='feedback'", &[])?.is_empty() {
        return Ok(());
    }
    x(sql, "CREATE TABLE feedback (at TEXT, kind TEXT, path TEXT, data TEXT)", &[])?;
    let have: HashSet<String> = q(sql, "SELECT name FROM sqlite_master WHERE type='table'", &[])?.into_iter()
        .filter_map(|r| text(&r[0]).ok().flatten()).collect();
    let mut rows: Vec<[Value; 4]> = Vec::new();
    for (kind, table, col) in HOLDS {
        if have.contains(table) {
            for r in q(sql, &format!("SELECT path, {col}, at FROM {table}"), &[])? {
                let d = Json::Object(vec![("what".into(), Json::Str(kind.into())), ("on".into(), Json::Bool(true)),
                                          ("value".into(), to_json(&r[1])?)]);
                rows.push([r[2].clone(), t("hold"), r[0].clone(), t(&dumps_utf8(&d))]);
            }
        }
    }
    let num = |v: &Value| -> Result<Json> {
        match v {
            Value::Text(_) | Value::Blob(_) => unsup("a number column with text"),
            _ => to_json(v),
        }
    };
    if have.contains("cue_ignore") {
        for r in q(sql, "SELECT path, hotcue, from_ms, to_ms, at FROM cue_ignore", &[])? {
            let d = Json::Object(vec![("hotcue".into(), num(&r[1])?), ("from_ms".into(), num(&r[2])?), ("to_ms".into(), num(&r[3])?),
                                      ("on".into(), Json::Bool(true))]);
            rows.push([r[4].clone(), t("cue_ignore"), r[0].clone(), t(&store::pyjson::dumps(&d))]);
        }
    }
    if have.contains("grid_ignore") {
        for r in q(sql, "SELECT path, bpm, grid_ms, at FROM grid_ignore", &[])? {
            let d = Json::Object(vec![("bpm".into(), num(&r[1])?), ("grid_ms".into(), num(&r[2])?), ("on".into(), Json::Bool(true))]);
            rows.push([r[3].clone(), t("grid_ignore"), r[0].clone(), t(&store::pyjson::dumps(&d))]);
        }
    }
    for r in rows {
        x(sql, "INSERT INTO feedback VALUES (?, ?, ?, ?)", &r)?;
    }
    Ok(())
}

/// log_feedback(kind, items) on NATIVE_DB's connection.
pub fn log_feedback(sql: &mut dyn Sql, kind: &str, items: &[(Value, Json)]) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let now = now(true)?;
    feedback_table(sql)?;
    for (p, d) in items {
        x(sql, "INSERT INTO feedback VALUES (?, ?, ?, ?)", &[t(&now), t(kind), p.clone(), t(&dumps_utf8(d))])?;
    }
    Ok(())
}

/// feedback_counts: (kind, tracks) per kind.
pub fn feedback_counts(sql: &mut dyn Sql) -> Result<Vec<(Value, Value)>> {
    feedback_table(sql)?;
    Ok(q(sql, "SELECT kind, COUNT(DISTINCT path) FROM feedback GROUP BY kind", &[])?.into_iter().map(|r| (r[0].clone(), r[1].clone())).collect())
}

pub fn guess_table(sql: &mut dyn Sql) -> Result<()> {
    x(sql, "CREATE TABLE IF NOT EXISTS color_guess (path TEXT PRIMARY KEY, color INTEGER, at TEXT)", &[])
}

pub fn add_guesses(sql: &mut dyn Sql, guesses: &[(Value, Value)]) -> Result<()> {
    if guesses.is_empty() {
        return Ok(());
    }
    let now = now(false)?;
    guess_table(sql)?;
    for (p, c) in guesses {
        x(sql, "INSERT OR REPLACE INTO color_guess VALUES (?, ?, ?)", &[p.clone(), c.clone(), t(&now)])?;
    }
    Ok(())
}

/// unchecked_guesses: the guesses whose colour Traktor still has (`colors`: {path: COLOR} as read now).
pub fn unchecked_guesses(sql: &mut dyn Sql, colors: &[(Value, Value)]) -> Result<Vec<(Value, Value)>> {
    guess_table(sql)?;
    let mut out: Vec<(Value, Value)> = Vec::new();
    for r in q(sql, "SELECT path, color FROM color_guess", &[])? {
        if colors.iter().rev().find(|(p, _)| *p == r[0]).is_some_and(|(_, c)| py_eq(c, &r[1])) {
            out.push((r[0].clone(), r[1].clone()));
        }
    }
    Ok(out)
}

pub fn accept_guesses(sql: &mut dyn Sql, paths: &[Value]) -> Result<i64> {
    guess_table(sql)?;
    for p in paths {
        x(sql, "DELETE FROM color_guess WHERE path=?", &[p.clone()])?;
    }
    total_changes(sql)
}

// ---- tags -----------------------------------------------------------------------------------------------------

const PITCH_NAMES: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
// analysis.CAMELOT_MINOR / CAMELOT_MAJOR: pitch class -> Camelot number
const CAMELOT_MINOR: [i128; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
const CAMELOT_MAJOR: [i128; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
pub const TAG_KEYS: [&str; 3] = ["genre", "bpm", "initialkey"];

/// camelot_to_key: '8A' -> 'Am', '8B' -> 'C'; None for anything that isn't a Camelot code.
pub fn camelot_to_key(code: &str) -> Result<Option<String>> {
    let Some(last) = code.chars().last() else { return Ok(None) };
    let head = &code[..code.len() - last.len_utf8()];
    if !head.is_ascii() {
        return unsup("int() of other digits");
    }
    let Some(num) = py::int(head) else { return Ok(None) };
    let minor = match last.to_uppercase().collect::<String>().as_str() {
        "A" => true,
        "B" => false,
        _ => return Ok(None),
    };
    let table = if minor { CAMELOT_MINOR } else { CAMELOT_MAJOR };
    Ok(table.iter().position(|n| *n == num).map(|pc| format!("{}{}", PITCH_NAMES[pc], if minor { "m" } else { "" })))
}

/// analysis.round_bpm of a true value, as text.
fn bpm_text(v: &Value) -> Result<String> {
    let f = match v {
        Value::Int(i) => *i as f64,
        Value::Real(f) if f.is_finite() => *f,
        _ => return unsup("a BPM that isn't a finite number"),
    };
    Ok(format!("{}", (f + 0.5).floor() as i64))
}

/// _wanted(row, fields): the tags to write, in genre, bpm, initialkey order. `genre_held`: the row's genre is held.
pub fn wanted(row: &Row, fields: &[String], genre_held: bool) -> Result<Vec<(&'static str, String)>> {
    let has = |f: &str| fields.iter().any(|x| x == f);
    let mut w: Vec<(&'static str, String)> = Vec::new();
    let put = |k: &'static str, v: String, w: &mut Vec<(&'static str, String)>| match w.iter_mut().find(|e| e.0 == k) {
        Some(e) => e.1 = v,
        None => w.push((k, v)),
    };
    let our = row.or(&["cnn_key", "key"]);
    let bpm = row.or(&["traktor_bpm", "bpm"]);
    let cam = row.or(&["traktor_camelot", "cnn_camelot", "camelot"]);
    if has("genre") && truthy(&row.get("genre")) && !genre_held {
        let Some(g) = text(&row.get("genre"))? else { unreachable!() };
        put("genre", g, &mut w);
    }
    if has("bpm") && truthy(&bpm) {
        put("bpm", bpm_text(&bpm)?, &mut w);
    }
    if has("key") {
        let tc = row.get("traktor_camelot");
        if truthy(&tc) {
            let Some(tc) = text(&tc)? else { unreachable!() };
            if let Some(k) = camelot_to_key(&tc)? {
                put("initialkey", k, &mut w);
            }
        } else if truthy(&our) {
            let Some(our) = text(&our)? else { unreachable!() };
            // a key without a scale ("A"): no key tag (Python raised here before 13-3, docs/notes/bugs.md)
            if let Some((k, scale)) = our.split_once(' ') {
                put("initialkey", format!("{k}{}", match scale { "major" => "", "minor" => "m", _ => "" }), &mut w);
            }
        }
    }
    if has("camelot") && truthy(&cam) {
        let Some(c) = text(&cam)? else { unreachable!() };
        put("initialkey", c, &mut w);
    }
    Ok(w)
}

/// `str()` of the exception the Python app's tags binding (crates/py, until 15-9) raised for a tags error.
pub fn tag_err_text(e: &tags::Error) -> String {
    match e {
        tags::Error::Io(e) => e.to_string(),
        tags::Error::Unsupported(k) => format!("{k} files are not supported"),
        tags::Error::Format(m) => match m.strip_prefix("KeyError: ") {
            Some(k) => tags::util::py_repr_str(k),
            None => m.clone(),
        },
    }
}

/// _open_tags(p) with crates/tags (tags added where the file has none).
fn open_tags(p: &str) -> std::result::Result<tags::TagFile, String> {
    match tags::TagFile::open(std::path::Path::new(p), true) {
        Ok(Some(mut f)) => {
            if !f.has_tags() {
                f.add_tags();
            }
            Ok(f)
        }
        Ok(None) => Err("unsupported file type for tags".into()),
        Err(e) => Err(tag_err_text(&e)),
    }
}

/// What a write needs from Python: analysis.CACHE_VERSION, the cache's re-key (_rekey_rows: old key, new key) and
/// `str()` of a database error.
pub struct Ctx<'a> {
    pub version: &'a str,
    pub rekey: &'a mut dyn FnMut(&str, &str),
    pub errtext: &'a dyn Fn(&BoxError) -> String,
    pub log: &'a mut dyn FnMut(&str),
}

/// _rekey_cache: the cached analysis follows the file's new size/date (errors ignored).
fn rekey_cache(cx: &mut Ctx<'_>, old: &str, p: &str) {
    if let Ok(new) = store::cache_key(p, cx.version) {
        if new != old {
            (cx.rekey)(old, &new);
        }
    }
}

/// write_tags(p, row, fields, con): None, "no <fields> field in this format", or the error's text.
pub fn write_tags(sql: &mut dyn Sql, cx: &mut Ctx<'_>, p: &str, row: &Row, fields: &[String], genre_held: bool) -> Result<Option<String>> {
    let w = wanted(row, fields, genre_held)?; // Python works this out after the backup; nothing it checks is written
    let old = match store::cache_key(p, cx.version) {
        Ok(k) => k,
        Err(e) => return Ok(Some(e.to_string())),
    };
    let mut f = match open_tags(p) {
        Ok(f) => f,
        Err(e) => return Ok(Some(e)),
    };
    if let Err(e) = backup_originals(sql, p, &f) {
        return Ok(Some((cx.errtext)(&e)));
    }
    let mut skipped = Vec::new();
    for (k, v) in &w {
        match f.set(k, Some(v)) {
            Ok(()) => {}
            Err(tags::Error::Io(e)) => return Ok(Some(e.to_string())),
            Err(_) => skipped.push(*k),
        }
    }
    if let Err(e) = f.save(std::path::Path::new(p)) {
        return Ok(Some(tag_err_text(&e)));
    }
    rekey_cache(cx, &old, p);
    Ok(if skipped.is_empty() { None } else { Some(format!("no {} field in this format", skipped.join(", "))) })
}

const ORIGINAL_TAGS: &str = "CREATE TABLE IF NOT EXISTS original_tags (path TEXT PRIMARY KEY, genre TEXT, bpm TEXT, initialkey TEXT, saved_at TEXT)";

/// _backup_originals: the file's tags before we first change them.
fn backup_originals(sql: &mut dyn Sql, p: &str, f: &tags::TagFile) -> std::result::Result<(), BoxError> {
    sql.execute(ORIGINAL_TAGS, &[])?;
    if !sql.query("SELECT 1 FROM original_tags WHERE path=?", &[t(p)])?.is_empty() {
        return Ok(());
    }
    let now = now(false).map_err(|e| -> BoxError { format!("{e:?}").into() })?;
    let mut args = vec![t(p)];
    args.extend(TAG_KEYS.iter().map(|k| f.get(k).map_or(Value::Null, Value::Text)));
    args.push(t(&now));
    sql.execute("INSERT INTO original_tags VALUES (?,?,?,?,?)", &args)?;
    sql.commit()
}

/// The roots as tag_from_db and untag take them: `str(Path(os.path.expanduser(r)).resolve())`.
fn roots_abs(roots: Option<&[String]>) -> Result<Option<Vec<String>>> {
    match roots {
        Some(r) if !r.is_empty() => {
            Ok(Some(r.iter().map(|r| pathpy::resolve(&pathpy::expanduser(r, WIN)?)).collect::<Result<_>>()?))
        }
        _ => Ok(None),
    }
}

fn under_any(p: &Value, roots: &Option<Vec<String>>) -> Result<bool> {
    let Some(roots) = roots else { return Ok(true) };
    let Value::Text(p) = p else { return unsup("a path that isn't text") };
    Ok(roots.iter().any(|r| under(p, r, WIN)))
}

/// _refresh_stat: the row's size and date after a tag write.
fn refresh_stat(sql: &mut dyn Sql, p: &str) -> Result<()> {
    let (size, mtime) = stat(p)?;
    x(sql, "UPDATE tracks SET size=?, mtime=? WHERE path=?", &[Value::Int(size), Value::Int(mtime), t(p)])
}

/// names._set_tags: set (None: remove) the fields in the file's tags; its cached analysis and collection row follow.
/// Err: the text Python's `except Exception as err` logs.
pub fn set_tags(sql: &mut dyn Sql, cx: &mut Ctx<'_>, p: &str, fields: &[(&str, Option<&str>)]) -> std::result::Result<(), String> {
    let old = store::cache_key(p, cx.version).map_err(|e| e.to_string())?;
    let mut f = open_tags(p)?;
    for (k, v) in fields {
        match f.set(k, *v) {
            Ok(()) => {}
            Err(tags::Error::Io(e)) => return Err(e.to_string()),
            Err(e) => return Err(tag_err_text(&e)),
        }
    }
    f.save(std::path::Path::new(p)).map_err(|e| tag_err_text(&e))?;
    rekey_cache(cx, &old, p);
    let et = |e: BoxError| (cx.errtext)(&e);
    for (k, v) in fields {
        sql.execute(&format!("UPDATE tracks SET {k}=? WHERE path=?"), &[v.map_or(Value::Null, t), t(p)]).map_err(et)?;
    }
    if !sql.query("SELECT 1 FROM tracks WHERE path=?", &[t(p)]).map_err(et)?.is_empty() {
        let (size, mtime) = stat(p).map_err(|e| match e { Error::Io(e) => e.to_string(), e => format!("{e:?}") })?;
        sql.execute("UPDATE tracks SET size=?, mtime=? WHERE path=?", &[Value::Int(size), Value::Int(mtime), t(p)]).map_err(et)?;
    }
    sql.commit().map_err(et)
}

struct Stats(Vec<(String, i64)>);

impl Stats {
    fn add(&mut self, k: &str) {
        match self.0.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 += 1,
            None => self.0.push((k.into(), 1)),
        }
    }

    fn get(&self, k: &str) -> i64 {
        self.0.iter().find(|e| e.0 == k).map_or(0, |e| e.1)
    }
}

/// tag_from_db's options.
pub struct TagOpts<'a> {
    pub roots: Option<&'a [String]>,
    pub fields: &'a [String],
    pub min_score: f64,
    pub use_my_genre: bool,
    pub dry_run: bool,
    pub multi: bool,
    pub multi_ratio: f64,
    pub max_genres: usize,
    /// held("genre") (only asked for when "genre" is in fields)
    pub genre_held: &'a HashSet<String>,
    /// analysis.use_my_genres()
    pub use_mine: bool,
}

fn num_or0(v: &Value) -> Result<f64> {
    match v {
        _ if !truthy(v) => Ok(0.0),
        Value::Int(i) => Ok(*i as f64),
        Value::Real(f) => Ok(*f),
        _ => unsup("a score that isn't a number"),
    }
}

/// tag_from_db: the scanned results into the files (no re-analysis).
pub fn tag_from_db(sql: &mut dyn Sql, cx: &mut Ctx<'_>, o: &TagOpts<'_>) -> Result<Json> {
    let roots = roots_abs(o.roots)?;
    let mut rows = Vec::new();
    for r in select_all(sql, "tracks", "WHERE error IS NULL OR error LIKE 'tags:%' ORDER BY path", &[])? {
        if under_any(&r.get("path"), &roots)? {
            rows.push(r);
        }
    }
    // what Python could raise on half way through, checked before anything is written
    for r in &rows {
        for c in ["genre", "genre_2", "genre_3", "my_genre", "trained_genre", "cnn_key", "key", "traktor_camelot", "cnn_camelot", "camelot", "path"] {
            text(&r.get(c))?;
        }
        if !matches!(r.get("path"), Value::Text(_)) {
            return unsup("a NULL path");
        }
        for c in ["genre_score", "genre_2_score", "genre_3_score"] {
            num_or0(&r.get(c))?;
        }
        for c in ["traktor_bpm", "bpm"] {
            if truthy(&r.get(c)) {
                bpm_text(&r.get(c))?;
            }
        }
        if let Value::Text(c) = r.get("traktor_camelot") {
            camelot_to_key(&c)?;
        }
    }
    let mut st = Stats(["written", "unchanged", "skipped_low_score", "skipped_changed_since_scan", "missing", "errors"]
        .iter().map(|k| (k.to_string(), 0)).collect());
    let mut examples = Vec::new();
    let has_genre = o.fields.iter().any(|f| f == "genre");
    let is_held = |p: &str| has_genre && o.genre_held.contains(p);
    if has_genre && !o.genre_held.is_empty() {
        let n = rows.iter().filter(|r| matches!(r.get("path"), Value::Text(p) if o.genre_held.contains(&p))).count();
        st.0.push(("genre_held".into(), n as i64));
    }
    for mut r in rows {
        let Value::Text(p) = r.get("path") else { unreachable!() };
        if !pathpy::exists(&p)? {
            st.add("missing");
            continue;
        }
        let (size, mtime) = stat(&p)?;
        if !(py_eq(&Value::Int(size), &r.get("size")) && py_eq(&Value::Int(mtime), &r.get("mtime"))) {
            st.add("skipped_changed_since_scan");
            continue;
        }
        let mine = if o.use_mine { r.get("my_genre") } else if o.use_my_genre { r.or(&["my_genre", "trained_genre"]) } else { Value::Null };
        if truthy(&mine) {
            r.set("genre", mine);
        } else if has_genre && num_or0(&r.get("genre_score"))? < o.min_score {
            st.add("skipped_low_score");
            continue;
        } else if o.multi {
            if truthy(&r.get("genre_2")) && r.get("genre_2_score") == Value::Null {
                st.add("single_genre_needs_rescan");
            }
            let g = multi_genre_with(&|c: &str| r.get(c), o.multi_ratio, o.max_genres)?;
            if g.as_deref().is_some_and(|g| g.contains("; ")) {
                st.add("multi_genre_tracks");
            }
            r.set("genre", g.map_or(Value::Null, Value::Text));
        }
        let w = wanted(&r, o.fields, is_held(&p))?;
        if w.is_empty() {
            st.add("unchanged");
            continue;
        }
        let current: Vec<Option<String>> = match open_tags(&p) {
            Ok(f) => w.iter().map(|(k, _)| f.get(k)).collect(),
            Err(_) => vec![None; w.len()],
        };
        if w.iter().zip(&current).all(|((_, v), c)| c.as_deref() == Some(v.as_str())) {
            st.add("unchanged");
            continue;
        }
        if examples.len() < 15 {
            let mut e = vec![("file".to_string(), Json::Str(pathpy::name(&p, WIN)?))];
            for ((k, v), c) in w.iter().zip(&current) {
                let c = c.as_deref().filter(|c| !c.is_empty()).unwrap_or("(empty)");
                e.push((k.to_string(), Json::Str(format!("{c} → {v}"))));
            }
            examples.push(Json::Object(e));
        }
        if o.dry_run {
            st.add("written");
            continue;
        }
        let err = write_tags(sql, cx, &p, &r, o.fields, is_held(&p))?;
        if let Some(e) = err.filter(|e| !e.starts_with("no ")) {
            st.add("errors");
            (cx.log)(&format!("  {}: {e}", pathpy::name(&p, WIN)?));
            continue;
        }
        refresh_stat(sql, &p)?;
        sql.commit().map_err(sql_err)?;
        st.add("written");
        if st.get("written") % 100 == 0 {
            (cx.log)(&format!("  {} files tagged...", st.get("written")));
        }
    }
    if o.dry_run {
        let i = st.0.iter().position(|e| e.0 == "written").unwrap();
        let (_, n) = st.0.remove(i);
        st.0.push(("would_write".into(), n));
    }
    let mut out = vec![("dry_run".to_string(), Json::Bool(o.dry_run)),
                       ("fields".to_string(), Json::List(o.fields.iter().map(|f| Json::Str(f.clone())).collect()))];
    out.extend(st.0.into_iter().map(|(k, n)| (k, Json::Int(n))));
    out.push(("examples".into(), Json::List(examples)));
    Ok(Json::Object(out))
}

/// untag: the genre/BPM/key tags put back as they were before this tool first changed them.
pub fn untag(sql: &mut dyn Sql, cx: &mut Ctx<'_>, roots: Option<&[String]>, dry_run: bool) -> Result<Json> {
    let roots = roots_abs(roots)?;
    x(sql, ORIGINAL_TAGS, &[])?;
    let mut rows = Vec::new();
    for r in select_all(sql, "original_tags", "ORDER BY path", &[])? {
        if under_any(&r.get("path"), &roots)? {
            for k in TAG_KEYS {
                text(&r.get(k))?;
            }
            rows.push(r);
        }
    }
    let (mut done, mut missing, mut errors, mut examples) = (0, 0, 0, Vec::new());
    for r in rows {
        let Value::Text(p) = r.get("path") else { unreachable!() };
        if !pathpy::exists(&p)? {
            missing += 1;
            continue;
        }
        let name = pathpy::name(&p, WIN)?;
        if examples.len() < 15 {
            let g = text(&r.get("genre"))?.filter(|g| !g.is_empty()).unwrap_or_else(|| "(empty)".into());
            examples.push(Json::Object(vec![("file".into(), Json::Str(name.clone())), ("genre".into(), Json::Str(g))]));
        }
        if dry_run {
            done += 1;
            continue;
        }
        let res = (|| -> std::result::Result<(), String> {
            let old = store::cache_key(&p, cx.version).map_err(|e| e.to_string())?;
            let mut f = open_tags(&p)?;
            for k in TAG_KEYS {
                let v = text(&r.get(k)).ok().flatten();
                match f.set(k, v.as_deref()) {
                    Err(tags::Error::Io(e)) => return Err(e.to_string()),
                    _ => {}
                }
            }
            f.save(std::path::Path::new(&p)).map_err(|e| tag_err_text(&e))?;
            rekey_cache(cx, &old, &p);
            let et = |e: BoxError| (cx.errtext)(&e);
            sql.execute("DELETE FROM original_tags WHERE path=?", &[t(&p)]).map_err(et)?;
            if !sql.query("SELECT 1 FROM tracks WHERE path=?", &[t(&p)]).map_err(et)?.is_empty() {
                let (size, mtime) = stat(&p).map_err(|e| match e { Error::Io(e) => e.to_string(), e => format!("{e:?}") })?;
                sql.execute("UPDATE tracks SET size=?, mtime=? WHERE path=?", &[Value::Int(size), Value::Int(mtime), t(&p)]).map_err(et)?;
            }
            sql.commit().map_err(et)
        })();
        match res {
            Ok(()) => done += 1,
            Err(e) => {
                errors += 1;
                (cx.log)(&format!("  {name}: {e}"));
            }
        }
    }
    Ok(Json::Object(vec![
        ("dry_run".into(), Json::Bool(dry_run)),
        ((if dry_run { "would_restore" } else { "restored" }).into(), Json::Int(done)),
        ("missing".into(), Json::Int(missing)), ("errors".into(), Json::Int(errors)), ("examples".into(), Json::List(examples)),
    ]))
}

// ---- summary, search, mix suggestions ------------------------------------------------------------------------

const BPM_SQL: &str = "COALESCE(traktor_bpm, bpm)";
const CAMELOT_SQL: &str = "COALESCE(traktor_camelot, cnn_camelot, camelot)";
pub const SHOW: [&str; 14] = ["artist", "title", "filename", "bpm", "camelot", "key", "genre", "genre_2", "my_genre",
                               "traktor_color", "color", "lufs", "duration_sec", "path"];

fn key_json(v: &Value) -> Result<String> {
    Ok(match v {
        Value::Text(s) => s.clone(),
        Value::Null => return unsup("a NULL key"), // json can't key on None the same way: Python's
        Value::Int(i) => i.to_string(),
        _ => return unsup("a key that isn't text"),
    })
}

/// summary(con): the collection's numbers for the page. `color_names`: analysis.COLOR_NAMES.
pub fn summary(sql: &mut dyn Sql, color_names: &[String]) -> Result<Json> {
    let one = |sql: &mut dyn Sql, s: &str| -> Result<Value> { Ok(q(sql, s, &[])?.into_iter().next().map_or(Value::Null, |mut r| r.remove(0))) };
    let total = one(sql, "SELECT COUNT(*) FROM tracks")?;
    let errors = one(sql, "SELECT COUNT(*) FROM tracks WHERE error IS NOT NULL AND error NOT LIKE 'tags:%'")?;
    let genres = q(sql, &format!("SELECT genre, COUNT(*) n, CAST(ROUND(AVG({BPM_SQL})) AS INTEGER) avg_bpm FROM tracks WHERE genre IS NOT NULL GROUP BY genre ORDER BY n DESC"), &[])?;
    let keys = q(sql, &format!("SELECT {CAMELOT_SQL} camelot, COUNT(*) n FROM tracks WHERE {CAMELOT_SQL} IS NOT NULL GROUP BY 1 ORDER BY n DESC LIMIT 8"), &[])?;
    let bpm = q(sql, &format!("SELECT CAST(ROUND({BPM_SQL})/5 AS INT)*5 b, COUNT(*) n FROM tracks WHERE {BPM_SQL} > 0 GROUP BY b ORDER BY b"), &[])?;
    let last = one(sql, "SELECT MAX(scanned_at) FROM tracks")?;
    let mut cols = q(sql, "SELECT COALESCE(traktor_color, color) c, COUNT(*) n FROM tracks WHERE COALESCE(traktor_color, color) IS NOT NULL GROUP BY c", &[])?;
    let obj = |rows: &[Vec<Value>], f: &dyn Fn(&Vec<Value>) -> Result<Json>| -> Result<Json> {
        let mut o: Vec<(String, Json)> = Vec::new();
        for r in rows {
            let (k, v) = (key_json(&r[0])?, f(r)?);
            match o.iter_mut().find(|e| e.0 == k) {
                Some(e) => e.1 = v,
                None => o.push((k, v)),
            }
        }
        Ok(Json::Object(o))
    };
    let genres = obj(&genres, &|r| Ok(Json::Object(vec![("tracks".into(), to_json(&r[1])?), ("avg_bpm".into(), to_json(&r[2])?)])))?;
    let keys = obj(&keys, &|r| to_json(&r[1]))?;
    // _bpm_bins: 5-BPM bins from the lowest to the highest, empty ones as 0
    let mut bins: Vec<(i64, Value)> = Vec::new();
    for r in &bpm {
        let Value::Int(b) = r[0] else { return unsup("a bin that isn't an int") };
        match bins.iter_mut().find(|e| e.0 == b) {
            Some(e) => e.1 = r[1].clone(),
            None => bins.push((b, r[1].clone())),
        }
    }
    let mut hist = Vec::new();
    if let (Some(lo), Some(hi)) = (bins.iter().map(|e| e.0).min(), bins.iter().map(|e| e.0).max()) {
        let mut b = lo;
        while b <= hi {
            let n = bins.iter().find(|e| e.0 == b).map_or(Ok(Json::Int(0)), |e| to_json(&e.1))?;
            hist.push((format!("{b}-{}", b + 4), n));
            b += 5;
        }
    }
    let order = |v: &Value| match v {
        Value::Text(s) => color_names.iter().position(|n| n == s).unwrap_or(99),
        _ => 99,
    };
    cols.sort_by_key(|r| order(&r[0]));
    let colours = obj(&cols, &|r| to_json(&r[1]))?;
    Ok(Json::Object(vec![
        ("tracks".into(), to_json(&total)?), ("errors".into(), to_json(&errors)?), ("last_scan".into(), to_json(&last)?),
        ("genres".into(), genres), ("top_camelot_keys".into(), keys), ("bpm_histogram".into(), Json::Object(hist)),
        ("colours".into(), colours),
    ]))
}

/// camelot_neighbors: same key, ±1 on the wheel, relative major/minor. Unsupported where Python raises.
pub fn camelot_neighbors(code: &str) -> Result<Vec<String>> {
    let code = py::strip(code).to_uppercase();
    let Some(last) = code.chars().last() else { return unsup("an empty Camelot code") };
    let head = &code[..code.len() - last.len_utf8()];
    let Some(num) = py::int(head).filter(|n| n.abs() < 1 << 100 && head.is_ascii()) else { return unsup("not a Camelot number") };
    let letter = last.to_string();
    let other = if letter == "A" { "B" } else { "A" };
    let wrap = |n: i128| (n - 1).rem_euclid(12) + 1;
    Ok(vec![format!("{num}{letter}"), format!("{}{letter}", wrap(num - 1)), format!("{}{letter}", wrap(num + 1)), format!("{num}{other}")])
}

/// search's filters (the Python keyword arguments, None as None).
pub struct Search {
    pub genre: Option<String>,
    pub bpm_min: Option<Value>,
    pub bpm_max: Option<Value>,
    pub camelot: Option<String>,
    pub harmonic: bool,
    pub text: Option<String>,
    pub track_type: Option<String>,
    pub limit: Value,
    pub order: String,
    pub color: Option<String>,
    pub exact_genre: Option<String>,
}

impl Default for Search {
    fn default() -> Self {
        Search { genre: None, bpm_min: None, bpm_max: None, camelot: None, harmonic: false, text: None,
                 track_type: Some("track".into()), limit: Value::Int(50), order: "bpm".into(), color: None, exact_genre: None }
    }
}

fn show_sql() -> Vec<String> {
    SHOW.iter().map(|c| match *c {
        "bpm" => format!("CAST(ROUND({BPM_SQL}) AS INTEGER) AS bpm"),
        "camelot" => format!("{CAMELOT_SQL} AS camelot"),
        "key" => "COALESCE(cnn_key, key) AS key".into(),
        c => c.into(),
    }).collect()
}

fn shown(r: &[Value]) -> Result<Json> {
    let mut o = Vec::new();
    for (k, v) in SHOW.iter().zip(r) {
        if *v != Value::Null {
            o.push((k.to_string(), to_json(v)?));
        }
    }
    Ok(Json::Object(o))
}

/// search(...): {"matches", "showing", "tracks"}.
pub fn search(sql: &mut dyn Sql, s: &Search, color_names: &[String]) -> Result<Json> {
    let some = |o: &Option<String>| o.as_deref().filter(|x| !x.is_empty()).map(str::to_owned);
    let mut wh = vec!["error IS NULL OR error LIKE 'tags:%'".to_string()];
    let mut args: Vec<Value> = Vec::new();
    if let Some(g) = some(&s.exact_genre) {
        wh.push("LOWER(?) IN (LOWER(genre), LOWER(genre_2), LOWER(my_genre))".into());
        args.push(t(&g));
    }
    if let Some(g) = some(&s.genre) {
        wh.push("(genre LIKE ? OR genre_2 LIKE ? OR my_genre LIKE ? OR styles LIKE ? OR tag_genre LIKE ?)".into());
        args.extend(std::iter::repeat_n(t(&format!("%{g}%")), 5));
    }
    if let Some(b) = &s.bpm_min {
        wh.push(format!("{BPM_SQL} >= ?"));
        args.push(b.clone());
    }
    if let Some(b) = &s.bpm_max {
        wh.push(format!("{BPM_SQL} <= ?"));
        args.push(b.clone());
    }
    if let Some(c) = some(&s.camelot) {
        let keys = if s.harmonic { camelot_neighbors(&c)? } else { vec![py::strip(&c).to_uppercase()] };
        wh.push(format!("{CAMELOT_SQL} IN ({})", vec!["?"; keys.len()].join(",")));
        args.extend(keys.iter().map(|k| t(k)));
    }
    if let Some(x) = some(&s.text) {
        wh.push("(artist LIKE ? OR title LIKE ? OR filename LIKE ? OR folder LIKE ? OR album LIKE ?)".into());
        args.extend(std::iter::repeat_n(t(&format!("%{x}%")), 5));
    }
    if let Some(x) = some(&s.track_type) {
        wh.push("type = ?".into());
        args.push(t(&x));
    }
    if let Some(c) = some(&s.color) {
        wh.push("LOWER(COALESCE(traktor_color, color)) = LOWER(?)".into());
        args.push(t(py::strip(&c)));
    }
    let color_order = format!("COALESCE(CASE traktor_color {} END, color_position)",
        color_names.iter().enumerate().map(|(i, n)| format!("WHEN '{n}' THEN {}", i + 1)).collect::<Vec<_>>().join(" "));
    let order = match s.order.as_str() {
        "genre" => format!("genre, {BPM_SQL}"),
        "key" => format!("{CAMELOT_SQL}, {BPM_SQL}"),
        "loudness" => "lufs DESC".into(),
        "artist" => "artist, title".into(),
        "recent" => "scanned_at DESC".into(),
        "color" => format!("{color_order} IS NULL, {color_order}, {BPM_SQL}"),
        _ => BPM_SQL.into(),
    };
    let sel = format!("SELECT {} FROM tracks WHERE ({}) ORDER BY {order}", show_sql().join(", "), wh.join(") AND ("));
    let count = q(sql, &format!("SELECT COUNT(*) FROM ({sel})"), &args)?.into_iter().next().map_or(Value::Null, |mut r| r.remove(0));
    let mut a2 = args.clone();
    a2.push(s.limit.clone());
    let rows = q(sql, &format!("{sel} LIMIT ?"), &a2)?;
    let tracks = rows.iter().map(|r| shown(r)).collect::<Result<Vec<_>>>()?;
    Ok(Json::Object(vec![("matches".into(), to_json(&count)?), ("showing".into(), Json::Int(tracks.len() as i64)),
                         ("tracks".into(), Json::List(tracks))]))
}

/// find_one(query): the track at this path, else the shortest file name with the text in its title, file name or
/// "artist - title".
pub fn find_one(sql: &mut dyn Sql, query: &str) -> Result<Option<Row>> {
    let p = pathpy::expanduser(query, WIN)?;
    if let Some(r) = select_all(sql, "tracks", "WHERE path = ?", &[t(&p)])?.into_iter().next() {
        return Ok(Some(r));
    }
    let like = t(&format!("%{query}%"));
    Ok(select_all(sql, "tracks", "WHERE title LIKE ? OR filename LIKE ? OR (artist || ' - ' || title) LIKE ? ORDER BY LENGTH(filename) LIMIT 1",
                  &[like.clone(), like.clone(), like])?.into_iter().next())
}

fn fnum(v: &Value) -> Result<f64> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Real(f) => Ok(*f),
        _ => unsup("a BPM that isn't a number"),
    }
}

/// mix_suggestions(query, ...): tracks that mix with the one found (BPM, harmonic key, same genre).
pub fn mix_suggestions(sql: &mut dyn Sql, query: &str, pct: f64, same_genre: bool, limit: i64, color_names: &[String]) -> Result<Json> {
    let Some(seed) = find_one(sql, query)? else {
        return Err(Error::Py(format!("ValueError: No scanned track matches '{query}'. Use search_collection to find it first.")));
    };
    let (sb, sc) = (seed.or(&["traktor_bpm", "bpm"]), seed.or(&["traktor_camelot", "cnn_camelot", "camelot"]));
    if sb == Value::Null || sc == Value::Null {
        let f = match seed.get("filename") { Value::Text(f) => f, Value::Null => "None".into(), _ => return unsup("a file name that isn't text") };
        return Err(Error::Py(format!("ValueError: {f} has no BPM/key (maybe a mix or a failed analysis).")));
    }
    let (sb, Value::Text(sc)) = (fnum(&sb)?, sc) else { return unsup("a Camelot code that isn't text") };
    let tol = sb * pct / 100.0;
    let genre = seed.or(&["my_genre", "genre"]);
    let genre_s = match &genre { Value::Text(g) => g.clone(), Value::Null => "None".into(), _ => return unsup("a genre that isn't text") };
    let s = Search {
        exact_genre: if same_genre { text(&genre)? } else { None },
        bpm_min: Some(Value::Real(sb - tol)), bpm_max: Some(Value::Real(sb + tol)),
        camelot: Some(sc.clone()), harmonic: true, limit: Value::Int(limit + 1), order: "bpm".into(),
        track_type: Some("track".into()), ..Default::default()
    };
    let Json::Object(mut res) = search(sql, &s, color_names)? else { unreachable!() };
    let path = seed.get("path");
    let (Json::Int(mut matches), Json::List(tracks)) = (res[0].1.clone(), res[2].1.clone()) else { unreachable!() };
    let before = tracks.len();
    let pj = to_json(&path)?;
    let mut kept: Vec<Json> = tracks.into_iter().filter(|tr| match tr {
        Json::Object(o) => o.iter().find(|e| e.0 == "path").map(|e| &e.1) != Some(&pj),
        _ => true,
    }).collect();
    kept.truncate(limit.max(0) as usize);
    if kept.len() < before {
        matches -= 1;
    }
    res[0].1 = Json::Int(matches);
    res[1].1 = Json::Int(kept.len() as i64);
    res[2].1 = Json::List(kept);
    // the seed as the results show a track: our key (the CNN's where measured), as search shows it (docs/notes/bugs.md)
    let mut sd = Vec::new();
    for k in SHOW {
        let v = if k == "key" { seed.or(&["cnn_key", "key"]) } else { seed.get(k) };
        if v != Value::Null {
            sd.push((k.to_string(), to_json(&v)?));
        }
    }
    let bpm = if sb != 0.0 { Json::Int((sb + 0.5).floor() as i64) } else { Json::Null };
    for (k, v) in [("bpm", bpm), ("camelot", Json::Str(sc.clone()))] {
        match sd.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = v,
            None => sd.push((k.into(), v)),
        }
    }
    res.push(("seed".into(), Json::Object(sd)));
    let mut rule = format!("BPM within ±{}%, Camelot {}", crate::mixes::fmt_g(pct), camelot_neighbors(&sc)?.join(", "));
    if same_genre {
        rule.push_str(&format!(", genre {genre_s}"));
    }
    res.push(("rule".into(), Json::Str(rule)));
    Ok(Json::Object(res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(camelot_to_key("8A").unwrap().as_deref(), Some("Am"));
        assert_eq!(camelot_to_key("8b").unwrap().as_deref(), Some("C"));
        assert_eq!(camelot_to_key("8C").unwrap(), None);
        assert_eq!(camelot_to_key("").unwrap(), None);
        assert_eq!(camelot_neighbors(" 1a ").unwrap(), ["1A", "12A", "2A", "1B"]);
        let row = Row(vec![("cnn_key".into(), t("A")), ("bpm".into(), Value::Real(127.5))]);
        let w = wanted(&row, &["key".into(), "bpm".into()], false).unwrap();
        assert_eq!(w, [("bpm", "128".to_string())]);
        assert!(py_eq(&Value::Int(5), &Value::Real(5.0)));
    }

    /// test_colledit_rust.py's fixed_bugs, the third: a hand value for a track not scanned is a ValueError that says
    /// so (Python's was a TypeError).
    #[test]
    fn hand_value_for_a_track_not_scanned() {
        let mut con = crate::testsql::Mem::new("CREATE TABLE tracks (path TEXT PRIMARY KEY, hype, genre)");
        let e = set_manual(&mut con, "/no/such.mp3", "hype", Some("5")).unwrap_err();
        assert!(matches!(&e, Error::Py(m) if m == "ValueError: /no/such.mp3 is not in the collection; scan it first"), "{e:?}");
    }
}
