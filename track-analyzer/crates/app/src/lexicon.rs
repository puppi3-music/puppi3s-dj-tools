//! lexicon.py's Local API side (docs/RUST.md stage 15-4f): `_call` over plain HTTP/1.1 to localhost:48624 as urllib
//! makes it (the busy retries, its errors in Python's words), `tracks`, `backup` (SQLite's backup API on a read-only
//! connection), `load` and `unload`, and tempo.load_with_lexicon / unload_with_lexicon around native.rs's Traktor and
//! Rekordbox load. The pure parts (paths, the diff, the restore plan, the smartlist rule) are crates/library's
//! lexicon.rs. A child of native.rs.

use super::*;
use library::lexicon::{self as lx, Val};
use std::io::{Read, Write};
use std::time::Duration;

const API_HOST: &str = "localhost";
const API_PORT: u16 = 48624;
const KEEP_BACKUPS: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(30);

fn state_path() -> PathBuf {
    host::home().join(LEXICON_STATE)
}

/// lexicon.loaded()
fn loaded() -> Result<Option<Json>, Error> {
    let p = state_path();
    if !p.exists() {
        return Ok(None);
    }
    Ok(Some(crate::fail::loads(&std::fs::read_to_string(p)?)?))
}

// ---- the Local API ------------------------------------------------------------------------------------------------

/// `str(OSError)` of an errno: "[Errno n] <strerror>".
fn os_text(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => {
            // SAFETY: strerror gives a NUL-terminated message for any errno
            let m = unsafe { std::ffi::CStr::from_ptr(libc::strerror(n)) }.to_string_lossy().into_owned();
            format!("[Errno {n}] {m}")
        }
        None if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => "timed out".into(),
        None => e.to_string(),
    }
}

/// One request as urllib.request.urlopen(req, timeout=30) sends it: (status, reason, body), or the error's str() as
/// _call's `except (URLError, ConnectionError, TimeoutError)` shows it (connecting: a URLError around the OSError).
fn exchange(method: &str, target: &str, body: Option<&str>) -> Result<(u16, String, Vec<u8>), String> {
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = (API_HOST, API_PORT).to_socket_addrs().map_err(|e| format!("<urlopen error {}>", os_text(&e)))?.collect();
    let mut last = None;
    let mut sock = None;
    for a in addrs {
        match std::net::TcpStream::connect_timeout(&a, TIMEOUT) {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(e) => last = Some(e), // create_connection raises the last address's error
        }
    }
    let Some(mut s) = sock else {
        return Err(format!("<urlopen error {}>", last.map_or_else(|| "[Errno 8] nodename nor servname provided, or not known".into(), |e| os_text(&e))));
    };
    let _ = s.set_read_timeout(Some(TIMEOUT));
    let _ = s.set_write_timeout(Some(TIMEOUT));
    let mut req = format!("{method} {target} HTTP/1.1\r\nAccept-Encoding: identity\r\nHost: {API_HOST}:{API_PORT}\r\n\
                           User-Agent: Python-urllib/3.11\r\n");
    if let Some(b) = body {
        req += &format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len());
    }
    req += "Connection: close\r\n\r\n";
    req += body.unwrap_or("");
    s.write_all(req.as_bytes()).map_err(|e| format!("<urlopen error {}>", os_text(&e)))?;
    let mut raw = vec![];
    if let Err(e) = s.read_to_end(&mut raw)
        && raw.is_empty()
    {
        return Err(os_text(&e));
    }
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("Remote end closed connection without response".into()); // http.client.RemoteDisconnected
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("");
    let mut parts = status.splitn(3, ' ');
    let _version = parts.next();
    let Some(code) = parts.next().and_then(|c| c.parse::<u16>().ok()) else {
        return Err(format!("{status:?}")); // http.client.BadStatusLine, a ConnectionError neither: rare
    };
    let reason = parts.next().unwrap_or("").trim().to_string();
    let mut chunked = false;
    let mut length = None;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "transfer-encoding" && v.eq_ignore_ascii_case("chunked") {
                chunked = true;
            } else if k == "content-length" {
                length = v.parse::<usize>().ok();
            }
        }
    }
    let mut b = raw[end + 4..].to_vec();
    if chunked {
        let mut out = vec![];
        let mut i = 0;
        while let Some(nl) = b[i..].windows(2).position(|w| w == b"\r\n") {
            let size_s = String::from_utf8_lossy(&b[i..i + nl]).split(';').next().unwrap_or("").trim().to_string();
            let Ok(n) = usize::from_str_radix(&size_s, 16) else { break };
            i += nl + 2;
            if n == 0 || i + n > b.len() {
                break;
            }
            out.extend_from_slice(&b[i..i + n]);
            i += n + 2;
        }
        b = out;
    } else if let Some(n) = length {
        b.truncate(n);
    }
    Ok((code, reason, b))
}

/// str() of a value of Lexicon's JSON, as an f-string shows it.
fn py_str(v: &Json) -> String {
    match v {
        Json::Null => "None".into(),
        Json::Bool(b) => if *b { "True" } else { "False" }.into(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => pyjson::float_repr(*f),
        Json::Str(s) => s.clone(),
        other => pyjson::dumps(other),
    }
}

/// lexicon._call(method, path, body, query): the reply's JSON ({} for an empty one); a busy library (errorCode 2) is
/// asked again up to 19 times, a little later each time; anything else stops as LexiconError (a SystemExit).
fn call(method: &str, path: &str, body: Option<&Json>, query: &str) -> Result<Json, Error> {
    let data = body.map(pyjson::dumps);
    for attempt in 0..20u32 {
        match exchange(method, &format!("/v1{path}{query}"), data.as_deref()) {
            Err(e) => {
                return tk::exit(format!("Can't reach Lexicon's Local API on localhost:48624. Open Lexicon and turn on \
                                         Settings → Integrations → Local API. ({e})"));
            }
            Ok((code, _, raw)) if (200..300).contains(&code) => {
                if raw.is_empty() {
                    return Ok(Json::Object(vec![]));
                }
                let t = String::from_utf8(raw).map_err(|e| Error::Py(format!("UnicodeDecodeError: {e}")))?;
                return pyjson::loads(&t).map_err(|e| Error::Py(format!("JSONDecodeError: {e}")));
            }
            Ok((code, reason, raw)) => {
                let err = match std::str::from_utf8(&raw).ok().and_then(|t| pyjson::loads(t).ok()) {
                    Some(Json::Object(o)) => o,
                    Some(_) => return bad_value(), // err.get on a list: AttributeError
                    None => vec![],
                };
                let field = |k: &str| err.iter().find(|(n, _)| n == k).map_or(Json::Null, |(_, v)| v.clone());
                let ec = field("errorCode");
                if matches!(ec, Json::Int(2)) || matches!(ec, Json::Float(f) if f == 2.0) {
                    if attempt < 19 {
                        std::thread::sleep(Duration::from_secs_f64(0.25 * (attempt + 1) as f64)); // other edits waiting
                        continue;
                    }
                }
                let m = field("message");
                let m = if m.truthy() { py_str(&m) } else { format!("HTTP Error {code}: {reason}") };
                return tk::exit(format!("Lexicon API {method} {path}: {m} (code {})", py_str(&ec)));
            }
        }
    }
    tk::exit(format!("Lexicon stayed busy for {method} {path}"))
}

/// lexicon.tracks(): every non-archived track with the fields the view switches, a thousand at a time.
fn tracks() -> Result<Vec<Json>, Error> {
    let fields: String = ["id", "location", "title"].iter().chain(lx::FIELDS.iter()).map(|f| format!("&fields={f}")).collect();
    let (mut out, mut offset) = (vec![], 0i64);
    loop {
        let r = call("GET", "/tracks", None, &format!("?limit=1000&offset={offset}&source=non-archived{fields}"))?;
        let Some(d) = jget(&r, "data") else { return bad_value() };
        let Some(Json::List(t)) = jget(d, "tracks") else { return bad_value() };
        let Some(total) = jget(d, "total").and_then(jnum) else { return bad_value() };
        offset += t.len() as i64;
        let last = t.is_empty() || offset as f64 >= total;
        out.extend(t.iter().cloned());
        if last {
            return Ok(out);
        }
    }
}

fn val(v: Option<&Json>) -> Result<Val, Error> {
    Ok(match v {
        None | Some(Json::Null) => Val::Nil,
        Some(Json::Int(i)) => Val::Int(*i),
        Some(Json::Float(f)) => Val::Float(*f),
        Some(Json::Str(s)) => Val::Str(s.clone()),
        _ => return bad_value(), // a bool or a list: the binding's TypeError (Python's own code then)
    })
}

fn val_json(v: &Val) -> Json {
    match v {
        Val::Nil => Json::Null,
        Val::Int(i) => Json::Int(*i),
        Val::Float(f) => Json::Float(*f),
        Val::Str(s) => Json::Str(s.clone()),
    }
}

/// A track of tracks() as lexicon.rs takes it.
fn track(t: &Json) -> Result<lx::Track, Error> {
    let id = match val(jget(t, "id"))? {
        Val::Int(i) => i.to_string(),
        Val::Str(s) => s,
        _ => return bad_value(),
    };
    let title = match val(jget(t, "title"))? {
        Val::Nil => None,
        Val::Str(s) => Some(s),
        _ => return bad_value(),
    };
    let location = match val(jget(t, "location"))? {
        Val::Nil => None,
        Val::Str(s) => Some(s),
        _ => return bad_value(),
    };
    Ok(lx::Track { id, location, title, genre: val(jget(t, "genre"))?, color: val(jget(t, "color"))?,
                   comment: val(jget(t, "comment"))?, energy: val(jget(t, "energy"))? })
}

/// lexicon._edit(id, edits)
fn edit(tid: &str, edits: Vec<(String, Json)>) -> Result<(), Error> {
    let Ok(id) = tid.trim().parse::<i64>() else { return bad_value() }; // int(tid)
    call("PATCH", "/track", Some(&Json::Object(vec![("id".into(), Json::Int(id)), ("edits".into(), Json::Object(edits))])), "")?;
    Ok(())
}

/// lexicon._each's progress: "[i/n  ~m:ss left] what" about twice a second and for the last item.
struct Each {
    n: usize,
    t0: std::time::Instant,
    last: std::time::Instant,
}

impl Each {
    fn new(n: usize) -> Each {
        let t = std::time::Instant::now();
        Each { n, t0: t, last: t }
    }

    /// After item i (from 1).
    fn done(&mut self, i: usize, label: &str) {
        let now = std::time::Instant::now();
        if (now - self.last).as_secs_f64() >= 0.5 || i == self.n {
            self.last = now;
            let left = (self.n - i) as f64 * (now - self.t0).as_secs_f64() / i as f64;
            host::log(&format!("[{i}/{}  ~{} left] {label}", self.n, analysis::fmt_time(left)));
        }
    }
}

/// lexicon.smartlist(genre)
fn smartlist(genre: &str) -> Json {
    Json::Object(vec![("matchAll".into(), Json::Bool(true)), ("rules".into(), Json::List(vec![Json::Object(vec![
        ("field".into(), Json::Str("genre".into())), ("operator".into(), Json::Str("StringRegExpMatch".into())),
        ("values".into(), Json::List(vec![Json::Str(lx::smartlist_rule(genre))])), ("or".into(), Json::Bool(false))])]))])
}

fn rsql(e: rusqlite::Error) -> Error {
    sql(Box::new(e))
}

// ---- the backup ---------------------------------------------------------------------------------------------------

/// lexicon.backup(tag): a consistent copy of Lexicon's main.db (SQLite's backup API on a read-only connection, so
/// pending WAL writes are in it), checked, the KEEP_BACKUPS newest kept: "<copy> (<n> tracks)".
fn backup(tag: &str) -> Result<String, Error> {
    let lib = webread::lexicon_library();
    if !lib.exists() {
        return tk::exit(format!("Lexicon's library isn't at {}; not changing anything without a backup.", lib.display()));
    }
    let dir = host::home().join("lexicon-backups");
    std::fs::create_dir_all(&dir)?;
    let stamp = library::write::local_stamp()?;
    let dest = dir.join(format!("main.db.{tag}-{stamp}"));
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let src = rusqlite::Connection::open_with_flags(&lib, flags).map_err(rsql)?;
    src.backup(rusqlite::MAIN_DB, &dest, None).map_err(rsql)?;
    drop(src);
    let out = rusqlite::Connection::open(&dest).map_err(rsql)?;
    let ok: String = out.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(rsql)?;
    let n: i64 = out.query_row("SELECT COUNT(*) FROM Track", [], |r| r.get(0)).map_err(rsql)?;
    drop(out);
    if ok != "ok" {
        return tk::exit(format!("Backup of Lexicon's library failed its integrity check ({ok}); nothing changed."));
    }
    // by timestamp: sorted(BACKUPS.glob("main.db.*"), key=lambda f: f.name[-15:])[:-KEEP_BACKUPS]
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).filter(|(n, _)| n.starts_with("main.db.")).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let tail = |n: &str| { let c: Vec<char> = n.chars().collect(); c[c.len().saturating_sub(15)..].iter().collect::<String>() };
    all.sort_by_cached_key(|(n, _)| tail(n));
    let cut = all.len().saturating_sub(KEEP_BACKUPS);
    for (_, p) in &all[..cut] {
        std::fs::remove_file(p)?;
    }
    Ok(format!("{} ({n} tracks)", dest.display()))
}

// ---- load and unload --------------------------------------------------------------------------------------------------

/// lexicon.load(bpm, folder, view_db(bpm), shifted_colour, dry_run): its stats.
fn load(bpm: f64, bpm_j: &Json, folder: &str, dry: bool) -> Result<Json, Error> {
    if let Some(st) = loaded()? {
        return tk::exit(format!("The {} BPM view is already loaded in Lexicon (since {}). Switch back first: uv run \
                                 dj-track-analyzer tempo native --lexicon", tk::g(jget(&st, "bpm").unwrap_or(&Json::Null))?,
                                py_str(jget(&st, "loaded_at").unwrap_or(&Json::Null))));
    }
    // build
    let g = tt::fmt_g(bpm);
    let mut con = view_db(bpm)?;
    let v = Rows::read(&mut con, OK_TRACKS)?;
    drop(con);
    if v.rows.is_empty() {
        return no_view(&g);
    }
    let (genre_held, colour_held) = (held_paths("genre")?, held_paths("colour")?);
    host::log("Lexicon: reading your tracks…");
    let lex = tracks()?.iter().map(track).collect::<Result<Vec<_>, _>>()?;
    let mut view = vec![];
    for i in 0..v.rows.len() {
        let Some(path) = v.s(i, "path")? else { return bad_value() };
        view.push(lx::ViewRow { path, genres_multi: v.multi(i)?, color_position: v.f(i, "color_position")?,
                                native_color_position: v.f(i, "native_color_position")?, hype: v.int(i, "hype")? });
    }
    let b = lx::build(&lex, &view, &genre_held, &colour_held).or_else(|_| bad_value())?;
    let mut stats: Vec<(String, Json)> = b.stats.iter().map(|(k, n)| (k.to_string(), Json::Int(*n))).collect();
    stats.push(("examples".into(), Json::List(b.examples.iter().cloned().map(Json::Str).collect())));
    let changes: Vec<(String, Json)> = b.changes.iter().map(|c| {
        let mut d = vec![("title".to_string(), Json::Str(c.title.clone()))];
        d.extend(c.fields.iter().map(|(f, cur, to)| (f.to_string(), Json::List(vec![val_json(cur), val_json(to)]))));
        (c.id.clone(), Json::Object(d))
    }).collect();
    // known = {g.lower(): g for g in traktor.known_genres()}: the DJ genre wins a tie (native.rs's tempo view does so)
    let mut known: HashMap<String, String> = HashMap::new();
    for r in known_genres()? {
        known.entry(py_lower(&r)).or_insert(r);
    }
    let lists: Vec<String> = b.genres.iter().filter_map(|s| known.get(&py_lower(s)).cloned()).collect();
    stats.push(("smartlists".into(), Json::Str(format!("{folder} ({} genres)", lists.len()))));
    let in_view = b.stats.iter().find(|(k, _)| *k == "in_view").map_or(0, |x| x.1);
    host::log(&format!("Lexicon: {} of {in_view} tracks get the view's values", changes.len()));
    if dry {
        return Ok(Json::Object(stats));
    }
    host::log("Lexicon: backing up its library…");
    stats.push(("backup".into(), Json::Str(backup("before-tempo-view")?)));
    // remembered before writing, so an interrupted load can still be switched back
    let mut state = vec![("bpm".to_string(), bpm_j.clone()), ("loaded_at".into(), Json::Str(library::collection::now_minute()?)),
                         ("folder_id".into(), Json::Null), ("tracks".into(), Json::Object(changes.clone()))];
    std::fs::write(state_path(), pyjson::dumps_utf8(&Json::Object(state.clone())))?;
    host::log(&format!("Lexicon: changing {} tracks, one at a time…", changes.len()));
    let mut each = Each::new(b.changes.len());
    for (i, c) in b.changes.iter().enumerate() {
        edit(&c.id, c.fields.iter().map(|(f, _, to)| (f.to_string(), val_json(to))).collect())?;
        each.done(i + 1, &c.title.chars().take(60).collect::<String>());
    }
    host::log(&format!("Lexicon: adding the smartlist folder {folder} ({} genres)…", lists.len()));
    let r = call("POST", "/playlist", Some(&Json::Object(vec![("name".into(), Json::Str(folder.into())), ("type".into(), Json::Str("1".into()))])), "")?;
    let Some(fid) = jget(&r, "data").and_then(|d| jget(d, "id")).cloned() else { return bad_value() };
    state[2].1 = fid.clone();
    std::fs::write(state_path(), pyjson::dumps_utf8(&Json::Object(state)))?;
    for g in &lists {
        call("POST", "/playlist", Some(&Json::Object(vec![("name".into(), Json::Str(g.clone())), ("type".into(), Json::Str("3".into())),
                                                         ("parentId".into(), fid.clone()), ("smartlist".into(), smartlist(g))])), "")?;
    }
    stats.push(("now_loaded".into(), Json::Str(format!("{g} BPM view in Lexicon. Back to normal: uv run dj-track-analyzer tempo native --lexicon"))));
    stats.push(("note".into(), Json::Str("While it's loaded, don't sync Lexicon → Traktor or import from Traktor into Lexicon. \
        Syncing to your USB is fine; sync again after `tempo native --lexicon` to put your normal values back on the USB.".into())));
    Ok(Json::Object(stats))
}

/// lexicon.unload(dry_run): its stats.
fn unload(dry: bool) -> Result<Json, Error> {
    let Some(st) = loaded()? else { return tk::exit("No tempo view is loaded in Lexicon.") };
    host::log("Lexicon: reading your tracks…");
    let mut now: HashMap<String, lx::Track> = HashMap::new();
    for t in tracks()? {
        let t = track(&t)?;
        now.insert(t.id.clone(), t);
    }
    let Some(Json::Object(remembered)) = jget(&st, "tracks") else { return bad_value() };
    let mut stats: Vec<(String, Json)> = vec![("bpm".into(), jget(&st, "bpm").cloned().unwrap_or(Json::Null)),
        ("restored".into(), Json::Int(0)), ("kept_your_changes".into(), Json::Int(0)), ("gone_from_lexicon".into(), Json::Int(0))];
    if !dry {
        host::log("Lexicon: backing up its library…");
        stats.push(("backup".into(), Json::Str(backup("before-tempo-native")?)));
        host::log(&format!("Lexicon: putting your values back on {} tracks, one at a time…", remembered.len()));
    }
    let mut plan: Vec<lx::Remembered> = vec![];
    let mut titles: HashMap<String, String> = HashMap::new();
    for (tid, ch) in remembered {
        let Some(Json::Str(title)) = jget(ch, "title") else { return bad_value() };
        let mut fields = vec![];
        for f in lx::FIELDS {
            match jget(ch, f) {
                None => {}
                Some(Json::List(p)) if p.len() == 2 => fields.push((f.to_string(), val(Some(&p[0]))?, val(Some(&p[1]))?)),
                Some(_) => return bad_value(),
            }
        }
        titles.insert(tid.clone(), title.clone());
        plan.push((tid.clone(), title.clone(), fields));
    }
    let r = lx::restore(&plan, &now);
    for (k, n) in [("restored", r.restored), ("kept_your_changes", r.kept_your_changes), ("gone_from_lexicon", r.gone_from_lexicon)] {
        if let Some(x) = stats.iter_mut().find(|x| x.0 == k) {
            x.1 = Json::Int(n);
        }
    }
    if !dry {
        let mut each = Each::new(r.edits.len());
        for (i, (tid, e)) in r.edits.iter().enumerate() {
            if !e.is_empty() {
                edit(tid, e.iter().map(|(f, v)| (f.clone(), val_json(v))).collect())?;
            }
            each.done(i + 1, &titles.get(tid).map_or(String::new(), |t| t.chars().take(60).collect()));
        }
    }
    stats.push(("kept".into(), Json::List(r.kept.into_iter().map(Json::Str).collect())));
    match jget(&st, "folder_id") {
        None | Some(Json::Null) => {}
        Some(fid) => {
            stats.push(("smartlists".into(), Json::Str("folder removed".into())));
            if !dry {
                host::log("Lexicon: removing the smartlist folder…");
                let body = Json::Object(vec![("ids".into(), Json::List(vec![fid.clone()]))]);
                match call("DELETE", "/playlists", Some(&body), "") {
                    Ok(_) => {}
                    Err(Error::Py(m)) if m.starts_with("SystemExit: ") && m.contains("code 101") => {} // already deleted by hand
                    Err(e) => return Err(e),
                }
            }
        }
    }
    if !dry {
        std::fs::remove_file(state_path())?;
        stats.push(("now_loaded".into(), Json::Str("your normal genres, colours, comments and energy in Lexicon".into())));
    }
    Ok(Json::Object(stats))
}

/// tempo.load_with_lexicon(bpm, nml, dry_run, force): Traktor (or Rekordbox) and Lexicon together; with the view
/// already in the DJ app, only Lexicon is switched.
pub(super) fn load_with(ns: &Namespace, bpm: f64, say: &dyn Fn()) -> Result<Json, Error> {
    say();
    let dry = truthy(ns, "dry_run");
    tracks()?; // reachable? Checked before the DJ app is touched
    let st = tk::tempo_state()?;
    let g = tt::fmt_g(bpm);
    if let Some(st) = &st
        && jget(st, "bpm").and_then(jnum) != Some(bpm)
    {
        let was = tk::g(jget(st, "bpm").unwrap_or(&Json::Null))?;
        return tk::exit(format!("Traktor has the {was} BPM view loaded. Use --bpm {was}, or switch back first: uv run \
                                 dj-track-analyzer tempo native"));
    }
    let traktor = match st {
        Some(_) => Json::Str(format!("{g} BPM view already loaded, left as is")),
        None => load_any(ns, bpm, say)?,
    };
    if !dry {
        host::log("Traktor: done");
    }
    let lexicon = load(bpm, get(ns, "bpm"), &folder_name(&g), dry)?;
    Ok(Json::Object(vec![("traktor".into(), traktor), ("lexicon".into(), lexicon)]))
}

/// tempo.unload_with_lexicon(nml, dry_run)
pub(super) fn unload_with(ns: &Namespace, say: &dyn Fn()) -> Result<Json, Error> {
    say();
    let dry = truthy(ns, "dry_run");
    tracks()?;
    let traktor = if tk::tempo_state()?.is_some() {
        host::log("Traktor: putting your own genres, colours and hype back…");
        tempo_native(ns, say)?
    } else {
        Json::Str("already normal".into())
    };
    let lexicon = if loaded()?.is_some() { unload(dry)? } else { Json::Str("already normal".into()) };
    Ok(Json::Object(vec![("traktor".into(), traktor), ("lexicon".into(), lexicon)]))
}
