//! Finding the DJ app's library (docs/RUST.md stage 13-1): library.py's app choice, traktor.py's search of the
//! Documents folders for Native Instruments/Traktor*/collection.nml and its Recordings and settings folders,
//! rekordbox.py's master.db, and the choices remembered in data/settings.json, with Python 3.11's pathlib, glob and
//! re rules (crate::pathpy, crate::py).

use crate::pathpy::{self as pp, expanduser, path_str};
use crate::py;
use crate::traktor::{Error, Result};
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use store::pyjson::Json;
use store::settings;

const WIN: bool = cfg!(windows);

fn py_err(kind: &str, m: impl std::fmt::Display) -> Error {
    Error::Py(format!("{kind}: {m}"))
}

fn setting_str(file: &Path, key: &str) -> Result<Option<String>> {
    settings::get_str(file, key).map_err(set_err)
}

fn set_err(e: settings::Error) -> Error {
    match e {
        settings::Error::Unrepresentable => Error::Unsupported("settings.json holds what Json can't".into()),
        settings::Error::Io(e) => Error::Io(e),
    }
}

fn save(file: &Path, key: &str, v: Option<String>) -> Result<()> {
    settings::save(file, key, v.map(Json::Str)).map_err(set_err)
}

// ---- the DJ app ------------------------------------------------------------------------------------------------

pub const APP_SETTING: &str = "dj_app";
const APPS: [(&str, &str); 2] = [("traktor", "Traktor"), ("rekordbox", "Rekordbox")];

/// `library.app()`.
pub fn app(file: &Path) -> Result<String> {
    Ok(match setting_str(file, APP_SETTING)? {
        Some(a) if APPS.iter().any(|x| x.0 == a) => a,
        _ => "traktor".into(),
    })
}

/// `repr(s)` of a str (tags::util::py_repr_str: Python 3.11's printable table).
pub(crate) fn repr(s: &str) -> Result<String> {
    Ok(tags::util::py_repr_str(s))
}

/// `library.choose_app(name)`.
pub fn choose_app(file: &Path, name: &str) -> Result<String> {
    if !APPS.iter().any(|x| x.0 == name) {
        return Err(py_err("ValueError", format!("Unknown DJ app {}: choose one of Traktor, Rekordbox.", repr(name)?)));
    }
    save(file, APP_SETTING, (name != "traktor").then(|| name.to_owned()))?;
    app(file)
}

// ---- Traktor ---------------------------------------------------------------------------------------------------

pub const COLLECTION_SETTING: &str = "traktor_collection";

/// Windows' Documents folder (FOLDERID_Documents, KF_FLAG_DONT_VERIFY), or None if Windows can't say.
#[cfg(windows)]
fn known_documents() -> Result<Option<String>> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, out: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut c_void);
    }
    let id = Guid(0xFDD39AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
    let mut out: *mut u16 = std::ptr::null_mut();
    // SAFETY: the documented call; `out` is freed with CoTaskMemFree on every path (NULL is fine)
    unsafe {
        let hr = SHGetKnownFolderPath(&id, 0x4000, std::ptr::null_mut(), &mut out);
        let r = if hr != 0 || out.is_null() {
            Ok(None)
        } else {
            let mut n = 0;
            while *out.add(n) != 0 {
                n += 1;
            }
            let w = std::slice::from_raw_parts(out, n);
            // a lone surrogate: Python carries it on; the binary stops with the name (as 15-4b's Traktor folder)
            String::from_utf16(w).map(Some).or_else(|_| {
                use std::os::windows::ffi::OsStringExt;
                pp::not_utf8(&OsString::from_wide(w))
            })
        };
        CoTaskMemFree(out as *mut c_void);
        r
    }
}

#[cfg(not(windows))]
fn known_documents() -> Result<Option<String>> {
    Ok(None)
}

/// `traktor.documents_dirs()` as str(Path): ~/Documents, and on Windows the real Documents folder and OneDrive's.
pub fn documents_dirs() -> Result<Vec<String>> {
    // (the str normcase sees, the Path kept): _windows_documents' str goes in as it came
    let mut dirs: Vec<(String, String)> = Vec::new();
    let home_docs = path_str(&expanduser("~/Documents", WIN)?, WIN)?;
    dirs.push((home_docs.clone(), home_docs));
    if WIN {
        if let Some(k) = known_documents()? {
            if !k.is_empty() {
                dirs.push((k.clone(), path_str(&k, WIN)?));
            }
        }
        for k in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
            if let Some(v) = std::env::var_os(k).filter(|v| !v.is_empty()) {
                let v = v.into_string().or_else(|v| pp::not_utf8(&v))?;
                let p = pp::path_join(&v, "Documents", WIN)?;
                dirs.push((p.clone(), p));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    Ok(dirs.into_iter().filter(|(k, _)| seen.insert(pp::normcase(k, WIN))).map(|(_, p)| p).collect())
}

/// glob's `_iterdir`: the names in `dir` (only folders with `dironly`), none on an error. Names that aren't UTF-8
/// are kept, as Python keeps them (surrogateescape).
fn list_dir(dir: &OsStr, dironly: bool) -> Vec<OsString> {
    let Ok(rd) = std::fs::read_dir(if dir.is_empty() { OsStr::new(".") } else { dir }) else { return vec![] };
    let mut out = Vec::new();
    for e in rd {
        let Ok(e) = e else { break };
        if !dironly || std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false) {
            out.push(e.file_name());
        }
    }
    out
}

/// fnmatch with `*` (any run, none too) as the only wildcard: "Traktor*", "*.tsi", "history_*.nml" (case as
/// `os.path.normcase` makes it).
fn fnmatch(name: &str, pattern: &str) -> bool {
    let (n, p) = (pp::normcase(name, WIN), pp::normcase(pattern, WIN));
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return n == p;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !n.starts_with(first) || n.len() < first.len() + last.len() || !n.ends_with(last) {
        return false;
    }
    let mut rest = &n[first.len()..n.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

/// `glob.glob(os.path.join(glob.escape(dir), pattern))` for one level: a name ("Recordings") or "*.tsi". A name
/// that isn't UTF-8 matches as Python's surrogates do (`*` takes them, a literal part never).
fn glob_one_os(dir: &OsStr, pattern: &str, dironly: bool) -> Vec<OsString> {
    if !pattern.contains('*') {
        let p = pp::os_join_os(dir, OsStr::new(pattern));
        return if std::fs::symlink_metadata(&p).is_ok() { vec![p] } else { vec![] };
    }
    list_dir(dir, dironly)
        .into_iter()
        .filter(|n| !n.as_encoded_bytes().starts_with(b".") && fnmatch(&n.to_string_lossy(), pattern))
        .map(|n| pp::os_join_os(dir, &n))
        .collect()
}

/// [`glob_one_os`] where the matches are used as text: one that isn't UTF-8 stops with [`pp::not_utf8`].
fn glob_one(dir: &str, pattern: &str, dironly: bool) -> Result<Vec<String>> {
    texts(glob_one_os(OsStr::new(dir), pattern, dironly))
}

fn texts(v: Vec<OsString>) -> Result<Vec<String>> {
    v.into_iter().map(|p| p.into_string().or_else(|p| pp::not_utf8(&p))).collect()
}

/// The folders `glob.escape(d)` stands for as glob walks it: `d` itself, but on Windows each name in it with `*`,
/// `?` or `[` is matched against its parent's folders (fnmatch through normcase: without case), so it comes back
/// spelled as on the disk, or not at all. The names before the first such one stay as given.
fn escaped_dirs(d: &str) -> Vec<String> {
    if !WIN || !d.contains(['*', '?', '[']) {
        return vec![d.to_owned()];
    }
    let (drive, rest) = pp::nt_splitdrive(d);
    let body = rest.trim_start_matches(['\\', '/']);
    let mut dirs = vec![format!("{drive}{}", &rest[..rest.len() - body.len()])];
    for seg in body.split(['\\', '/']).filter(|s| !s.is_empty()) {
        if !seg.contains(['*', '?', '[']) {
            dirs = dirs.iter().map(|d| pp::os_join(d, &[seg], WIN)).collect();
            continue;
        }
        let want = pp::normcase(seg, WIN);
        dirs = dirs.iter().flat_map(|d| {
            list_dir(OsStr::new(d), true).into_iter()
                .filter_map(|n| n.into_string().ok())
                .filter(|n| pp::normcase(n, WIN) == want)
                .map(|n| pp::os_join(d, &[&n], WIN))
                .collect::<Vec<_>>()
        }).collect();
    }
    dirs
}

/// `traktor.traktor_glob(rest)`: Native Instruments/Traktor*/<rest> in every Documents folder. A match that isn't
/// UTF-8 (Traktor's folder, a history file) stops with [`pp::not_utf8`]: Python carries it on (user's choice, stage
/// 15-4b); names that don't match are left out, as Python leaves them.
pub fn traktor_glob(rest: &str) -> Result<Vec<String>> {
    texts(traktor_glob_os(rest)?)
}

/// [`traktor_glob`] with the matches as OS names (a .tsi that isn't UTF-8 is read as Python reads it).
fn traktor_glob_os(rest: &str) -> Result<Vec<OsString>> {
    traktor_glob_os_in(&documents_dirs()?, rest)
}

/// [`traktor_glob_os`] in these Documents folders.
fn traktor_glob_os_in(docs: &[String], rest: &str) -> Result<Vec<OsString>> {
    let mut out = Vec::new();
    for d in docs.iter().flat_map(|d| escaped_dirs(d)) {
        let ni = pp::os_join(&d, &["Native Instruments"], WIN);
        for t in glob_one_os(OsStr::new(&ni), "Traktor*", true) {
            // rest may span folders ("History/history_*.nml"): a literal folder is joined as glob does, a
            // wildcard one listed (folders only), the last part matched
            let parts: Vec<&str> = rest.split('/').collect();
            let mut dirs = vec![t];
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                let mut next = vec![];
                for d in &dirs {
                    if !last && !part.contains('*') {
                        next.push(pp::os_join_os(d, OsStr::new(part)));
                    } else {
                        next.extend(glob_one_os(d, part, !last));
                    }
                }
                dirs = next;
            }
            out.extend(dirs);
        }
    }
    Ok(out)
}

/// A version as int() reads each number: digits without leading zeros, compared by length then digit.
type Version = Vec<String>;

fn cmp_version(a: &Version, b: &Version) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let o = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

fn number(chars: &[char]) -> String {
    let s: String = chars.iter().map(|&c| char::from_digit(py::decimal(c).unwrap_or(0), 10).unwrap_or('0')).collect();
    let t = s.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}

/// (the numbers, where the version ends) at `chars[i..]`: `\d+(?:\.\d+)*`.
fn version_at(c: &[char], mut i: usize) -> Option<(Version, usize)> {
    let digits = |i: usize| c[i..].iter().take_while(|&&x| py::decimal(x).is_some()).count();
    let n = digits(i);
    if n == 0 {
        return None;
    }
    let mut v = vec![number(&c[i..i + n])];
    i += n;
    while i < c.len() && c[i] == '.' {
        let n = digits(i + 1);
        if n == 0 {
            break;
        }
        v.push(number(&c[i + 1..i + 1 + n]));
        i += 1 + n;
    }
    Some((v, i))
}

/// `traktor._folder_version(folder)`: `re.search(r"Traktor\D*(\d+(?:\.\d+)*)")`.
pub fn folder_version(folder: &str) -> Option<Version> {
    let c: Vec<char> = folder.chars().collect();
    let t: Vec<char> = "Traktor".chars().collect();
    let start = (0..c.len()).find(|&i| c[i..].starts_with(&t))? + t.len();
    let i = start + c[start..].iter().take_while(|&&x| py::decimal(x).is_none()).count();
    version_at(&c, i).map(|x| x.0)
}

/// `re.fullmatch(r"Traktor\s*\d+(?:\.\d+)*", name)`.
fn plain_name(name: &str) -> bool {
    let c: Vec<char> = name.chars().collect();
    let t: Vec<char> = "Traktor".chars().collect();
    if !c.starts_with(&t) {
        return false;
    }
    let i = t.len() + c[t.len()..].iter().take_while(|&&x| py::is_space(x)).count();
    matches!(version_at(&c, i), Some((_, e)) if e == c.len())
}

/// `os.path.getmtime(p)`: st_mtime as Python makes the float.
fn mtime(p: &str) -> Result<f64> {
    let m = std::fs::metadata(p).map_err(Error::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9)
    }
    #[cfg(not(unix))]
    {
        let d = m.modified().map_err(Error::Io)?.duration_since(std::time::UNIX_EPOCH).map_err(|e| Error::Unsupported(e.to_string()))?;
        Ok(d.as_secs() as f64 + d.subsec_nanos() as f64 * 1e-9)
    }
}

/// `traktor._version_key(p)`.
fn version_key(p: &str) -> Result<(Version, bool, f64)> {
    let name = pp::name(&pp::parent(p, WIN)?, WIN)?;
    Ok((folder_version(&name).unwrap_or_else(|| vec!["0".into()]), plain_name(&name), mtime(p)?))
}

fn cmp_key(a: &(Version, bool, f64), b: &(Version, bool, f64)) -> Ordering {
    cmp_version(&a.0, &b.0).then(a.1.cmp(&b.1)).then(a.2.partial_cmp(&b.2).unwrap_or(Ordering::Equal))
}

/// `traktor.auto_collection()`: the newest Traktor version's collection.nml, as str(Path). Only files count: a
/// folder or a broken link named collection.nml was taken (or crashed getmtime) before 13-1 (docs/notes/bugs.md).
pub fn auto_collection() -> Result<Option<String>> {
    auto_collection_in(&documents_dirs()?)
}

/// [`auto_collection`] in these Documents folders (`documents_dirs()`'s, which tests give their own).
pub fn auto_collection_in(docs: &[String]) -> Result<Option<String>> {
    let mut best: Option<(String, (Version, bool, f64))> = None;
    for c in texts(traktor_glob_os_in(docs, "collection.nml")?)? {
        if !pp::os_exists(&c) || !std::fs::metadata(&c).map(|m| m.is_file()).unwrap_or(false) {
            continue;
        }
        let k = version_key(&c)?;
        if best.as_ref().is_none_or(|(_, b)| cmp_key(&k, b) == Ordering::Greater) {
            best = Some((c, k));
        }
    }
    best.map(|(c, _)| path_str(&c, WIN)).transpose()
}

/// `traktor.chosen_collection()`.
pub fn chosen_collection(file: &Path) -> Result<Option<String>> {
    setting_str(file, COLLECTION_SETTING)?.map(|p| path_str(&p, WIN)).transpose()
}

/// `path.strip().strip('"').strip("'").strip()` then expanduser, as str(Path).
fn typed_path(path: &str) -> Result<String> {
    let s = py::strip(py::strip(path).trim_matches('"').trim_matches('\''));
    path_str(&expanduser(s, WIN)?, WIN)
}

/// The first 4096 bytes have "<NML" in them.
fn has_nml(p: &str) -> Result<bool> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(4096);
    std::fs::File::open(p).map_err(Error::Io)?.take(4096).read_to_end(&mut buf).map_err(Error::Io)?;
    Ok(buf.windows(4).any(|w| w == b"<NML"))
}

/// `traktor.check_collection(path)`.
pub fn check_collection(path: &str) -> Result<String> {
    let mut p = typed_path(path)?;
    if py::strip(path).is_empty() {
        return Err(py_err("ValueError", "Give the path of Traktor's collection.nml."));
    }
    if pp::is_dir(&p)? {
        p = pp::path_join(&p, "collection.nml", WIN)?;
    }
    if !pp::is_file(&p)? {
        return Err(py_err("ValueError", format!("{p} isn't there.")));
    }
    let name = pp::name(&p, WIN)?;
    if name.to_lowercase() != "collection.nml" {
        return Err(py_err("ValueError", format!("{name} isn't Traktor's collection: choose the file named collection.nml \
            in the Traktor folder (not a History playlist or a backup).")));
    }
    if !has_nml(&p)? {
        return Err(py_err("ValueError", format!("{p} doesn't look like a Traktor collection (no <NML> at the start).")));
    }
    pp::resolve(&p)
}

/// `traktor.choose_collection(path)`: remember it (None or "": find it automatically again); what's used now.
pub fn choose_collection(file: &Path, path: Option<&str>) -> Result<Option<String>> {
    let v = match path.filter(|p| !p.is_empty()) {
        Some(p) => Some(check_collection(p)?),
        None => None,
    };
    save(file, COLLECTION_SETTING, v)?;
    match chosen_collection(file)? {
        Some(c) => Ok(Some(c)),
        None => auto_collection(),
    }
}

/// --nml / --db given: that path, if it's there.
fn given(p: &str) -> Result<String> {
    let p = path_str(&expanduser(p, WIN)?, WIN)?;
    if !pp::exists(&p)? {
        return Err(py_err("SystemExit", format!("{p} does not exist")));
    }
    Ok(p)
}

/// `traktor.find_collection(nml)`.
pub fn find_collection(file: &Path, nml: Option<&str>) -> Result<String> {
    find_collection_in(file, nml, &documents_dirs)
}

/// [`find_collection`] with `docs` as documents_dirs() (asked only when the chosen paths don't answer, as Python).
pub fn find_collection_in(file: &Path, nml: Option<&str>, docs: &dyn Fn() -> Result<Vec<String>>) -> Result<String> {
    if let Some(n) = nml.filter(|n| !n.is_empty()) {
        return given(n);
    }
    if let Some(c) = chosen_collection(file)? {
        if pp::exists(&c)? {
            return Ok(c);
        }
        return Err(py_err("SystemExit", format!("The Traktor collection chosen in Setup, {c}, isn't there any more \
            (moved, or on a drive that isn't connected). Choose it again on the Setup tab, or let it be found automatically.")));
    }
    if let Some(f) = auto_collection_in(&docs()?)? {
        return Ok(f);
    }
    if cfg!(target_os = "linux") {
        return Err(py_err("SystemExit", "Traktor doesn't run on Linux, so the Traktor steps are skipped. Everything \
            else works on your music folders."));
    }
    let looked = docs()?
        .iter()
        .map(|d| pp::path_join(d, "Native Instruments", WIN))
        .collect::<Result<Vec<_>>>()?
        .join(", ");
    Err(py_err("SystemExit", format!("Couldn't find Traktor's collection.nml (looked in {looked}). Choose it on the \
        Setup tab (Browse…), or pass --nml /path/to/collection.nml")))
}

/// `traktor.newer_collection()`.
pub fn newer_collection(file: &Path) -> Result<Option<String>> {
    newer_collection_with(file, auto_collection()?)
}

/// [`newer_collection`] with `found` as what auto_collection() finds.
pub fn newer_collection_with(file: &Path, found: Option<String>) -> Result<Option<String>> {
    let (Some(chosen), Some(found)) = (chosen_collection(file)?, found) else { return Ok(None) };
    if !pp::exists(&chosen)? {
        return Ok(None);
    }
    let v = |p: &str| -> Result<Version> {
        Ok(folder_version(&pp::name(&pp::parent(p, WIN)?, WIN)?).unwrap_or_else(|| vec!["0".into()]))
    };
    Ok((cmp_version(&v(&found)?, &v(&chosen)?) == Ordering::Greater).then_some(found))
}

/// `traktor.mac_path(value)`: Traktor's settings-file paths ("Macintosh HD:Users:me:Music:") as normal ones.
pub fn mac_path(value: &str) -> Result<Option<String>> {
    let un = crate::html::unescape(value);
    let v = py::strip(&un);
    if v.is_empty() {
        return Ok(None);
    }
    if v.starts_with('/') {
        let t = v.trim_end_matches('/');
        return Ok(Some(if t.is_empty() { "/".into() } else { t.into() }));
    }
    let c: Vec<char> = v.chars().take(3).collect();
    let drive = c.len() >= 2 && c[0].is_ascii_alphabetic() && c[1] == ':';
    if drive && matches!(c.get(2), Some('\\' | '/')) || v.starts_with("\\\\") {
        return Ok(Some(pp::nt_normpath(v)));
    }
    let parts: Vec<&str> = v.split(':').filter(|x| !x.is_empty()).collect();
    if parts.len() < 2 {
        return Ok(None);
    }
    let (volume, rest) = (parts[0], parts[1..].join("/"));
    let on_boot = format!("/{rest}");
    let other = format!("/Volumes/{volume}/{rest}");
    let vol = format!("/Volumes/{volume}");
    if pp::os_exists(&vol) {
        let real = pp::realpath(&vol)?;
        return Ok(Some(if real == "/" { on_boot } else { other }));
    }
    Ok(Some(if volume == "Macintosh HD" { on_boot } else { other }))
}

/// `re.search(rf'<Entry\s+Name="{name}"[^>]*\sValue="([^"]*)"', text)`'s group.
pub fn entry_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = format!("Name=\"{name}\"");
    let mut from = 0;
    while let Some(i) = text[from..].find("<Entry").map(|i| i + from) {
        from = i + 1;
        let after = &text[i + 6..];
        let sp: usize = after.chars().take_while(|&c| py::is_space(c)).map(char::len_utf8).sum();
        if sp == 0 || !after[sp..].starts_with(&head) {
            continue;
        }
        let a = i + 6 + sp + head.len();
        let g = text[a..].find('>').map_or(text.len(), |x| x + a);
        // the last \sValue="…" whose [^"]* closes, the space between a and g (greedy [^>]* backtracking)
        let mut best = None;
        for (j, c) in text[a..g].char_indices() {
            let j = a + j;
            if !py::is_space(c) {
                continue;
            }
            let v = j + c.len_utf8();
            if let Some(body) = text[v..].strip_prefix("Value=\"") {
                if let Some(e) = body.find('"') {
                    best = Some(&body[..e]);
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// A whole drive ("C:" or "C:\\"): never skipped as a folder.
fn whole_drive(d: &str) -> bool {
    let b = d.as_bytes();
    (b.len() == 2 || (b.len() == 3 && b[2] == b'\\')) && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// `traktor.recording_dirs(nml, settings)`.
pub fn recording_dirs(file: &Path, nml: Option<&str>, names: &[String]) -> Result<Vec<String>> {
    let mut dirs: Vec<String> = Vec::new();
    let mut tsis: Vec<OsString> = Vec::new();
    fn add<T: PartialEq>(v: &mut Vec<T>, x: T) {
        if !v.contains(&x) {
            v.push(x);
        }
    }
    for d in traktor_glob("Recordings")? {
        add(&mut dirs, d);
    }
    for t in traktor_glob_os("*.tsi")? {
        add(&mut tsis, t);
    }
    let given = nml.filter(|n| !n.is_empty()).map(|n| expanduser(n, WIN).and_then(|e| path_str(&e, WIN))).transpose()?;
    for c in [given, chosen_collection(file)?].into_iter().flatten() {
        for parent in escaped_dirs(&pp::parent(&c, WIN)?) {
            for d in glob_one(&parent, "Recordings", false)? {
                add(&mut dirs, d);
            }
            for t in glob_one_os(OsStr::new(&parent), "*.tsi", false) {
                add(&mut tsis, t);
            }
        }
    }
    for tsi in &tsis {
        let Ok(bytes) = std::fs::read(tsi) else { continue };
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n");
        for name in names {
            let Some(v) = entry_value(&text, name) else { continue };
            if let Some(d) = mac_path(v)? {
                if d != "/" && !whole_drive(&d) {
                    add(&mut dirs, d);
                }
            }
        }
    }
    let mut out: Vec<String> = dirs.iter().map(|d| pp::normpath(d)).collect();
    out.sort();
    Ok(out)
}

// ---- Rekordbox -------------------------------------------------------------------------------------------------

pub const DB_SETTING: &str = "rekordbox_database";

/// `rekordbox.default_dirs()`.
pub fn default_dirs() -> Result<Vec<String>> {
    if WIN {
        return Ok(match std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            Some(a) => {
                let a = a.into_string().or_else(|a| pp::not_utf8(&a))?;
                vec![pp::path_join(&a, "Pioneer\\rekordbox", true)?]
            }
            None => vec![],
        });
    }
    Ok(vec![pp::path_join(&pp::path_home(false)?, "Library/Pioneer/rekordbox", false)?])
}

/// `rekordbox.auto_database()`.
pub fn auto_database() -> Result<Option<String>> {
    for d in default_dirs()? {
        let p = pp::path_join(&d, "master.db", WIN)?;
        if pp::is_file(&p)? {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// `rekordbox.chosen_database()`.
pub fn chosen_database(file: &Path) -> Result<Option<String>> {
    setting_str(file, DB_SETTING)?.map(|p| path_str(&p, WIN)).transpose()
}

/// `rekordbox.check_database(path)`.
pub fn check_database(path: &str) -> Result<String> {
    if py::strip(path).is_empty() {
        return Err(py_err("ValueError", "Give the path of Rekordbox's master.db."));
    }
    let mut p = typed_path(path)?;
    if pp::is_dir(&p)? {
        p = pp::path_join(&p, "master.db", WIN)?;
    }
    if !pp::is_file(&p)? {
        return Err(py_err("ValueError", format!("{p} isn't there.")));
    }
    let name = pp::name(&p, WIN)?;
    if name.to_lowercase() != "master.db" {
        return Err(py_err("ValueError", format!("{name} isn't Rekordbox's database: choose the file named master.db in \
            the rekordbox folder (not a backup).")));
    }
    pp::resolve(&p)
}

/// `rekordbox.choose_database(path)`.
pub fn choose_database(file: &Path, path: Option<&str>) -> Result<Option<String>> {
    let v = match path.filter(|p| !p.is_empty()) {
        Some(p) => Some(check_database(p)?),
        None => None,
    };
    save(file, DB_SETTING, v)?;
    match chosen_database(file)? {
        Some(c) => Ok(Some(c)),
        None => auto_database(),
    }
}

/// `rekordbox.find_collection(db)`.
pub fn find_database(file: &Path, db: Option<&str>) -> Result<String> {
    if let Some(d) = db.filter(|d| !d.is_empty()) {
        return given(d);
    }
    if let Some(c) = chosen_database(file)? {
        if pp::exists(&c)? {
            return Ok(c);
        }
        return Err(py_err("SystemExit", format!("The Rekordbox database chosen in Setup, {c}, isn't there any more. \
            Choose it again on the Setup tab, or let it be found automatically.")));
    }
    if let Some(f) = auto_database()? {
        return Ok(f);
    }
    if cfg!(target_os = "linux") {
        return Err(py_err("SystemExit", "Rekordbox doesn't run on Linux, so the Rekordbox steps are skipped. \
            Everything else works on your music folders."));
    }
    let looked = default_dirs()?.join(", ");
    Err(py_err("SystemExit", format!("Couldn't find Rekordbox's master.db (looked in {looked}). Choose it on the \
        Setup tab (Browse…).")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnmatch_takes_a_star_anywhere() {
        // "history_*.nml" (a star between two literals) never matched, so analyze --tracklist found no history
        assert!(fnmatch("history_2026y10m12d_17h00m00s.nml", "history_*.nml"));
        assert!(fnmatch("history_.nml", "history_*.nml") && !fnmatch("history.nml", "history_*.nml"));
        assert!(fnmatch("Traktor 4.5.0", "Traktor*") && fnmatch("a.tsi", "*.tsi") && fnmatch("abc", "a*b*c"));
        assert!(!fnmatch("abx", "a*b*c") && !fnmatch("ab", "ab*b") && fnmatch("x", "x"));
    }

    #[test]
    fn versions_and_entries() {
        assert_eq!(folder_version("Traktor 4.5.0"), Some(vec!["4".into(), "5".into(), "0".into()]));
        assert_eq!(folder_version("Traktor Pro 3.10.1 copy"), Some(vec!["3".into(), "10".into(), "1".into()]));
        assert_eq!(folder_version("Traktor ٤.05"), Some(vec!["4".into(), "5".into()]));
        assert_eq!(folder_version("Traktor"), None);
        assert!(plain_name("Traktor 4.5.0") && plain_name("Traktor4") && !plain_name("Traktor 4.5.0 copy"));
        assert_eq!(cmp_version(&vec!["10".into()], &vec!["9".into(), "9".into()]), Ordering::Greater);
        let t = r#"<Entry Name="A" Type="3" Value="x"><Entry  Name="B" Value="1" Other=" Value="2">"#;
        assert_eq!(entry_value(t, "A"), Some("x"));
        assert_eq!(entry_value(t, "B"), Some("2"));
        assert_eq!(entry_value(t, "C"), None);
        assert_eq!(mac_path("/a/b/").unwrap().as_deref(), Some("/a/b"));
        assert_eq!(mac_path("C:\\x\\..\\y\\").unwrap().as_deref(), Some("C:\\y"));
        assert_eq!(mac_path("Nowhere Disk:Music:").unwrap().as_deref(), Some("/Volumes/Nowhere Disk/Music"));
        assert_eq!(mac_path("x").unwrap(), None);
        assert!(whole_drive("C:") && whole_drive("c:\\") && !whole_drive("C:\\x"));
        assert_eq!(repr("a'b").unwrap(), "\"a'b\"");
        assert_eq!(repr("Café\u{200b}\u{378}").unwrap(), "'Café\\u200b\\u0378'"); // Python 3.11: printable é, Cf, unassigned
    }

    fn home(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("find-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// home/Documents/Native Instruments/<name>, made.
    fn traktor(home: &Path, name: &str) -> std::path::PathBuf {
        let d = home.join("Documents").join("Native Instruments").join(name);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn docs(home: &Path) -> Vec<String> {
        vec![home.join("Documents").to_str().unwrap().to_string()]
    }

    /// test_find_library.py's wrong_types_in_settings_count_as_not_chosen: a list as dj_app crashed `in APPS`
    /// (TypeError), a number as a chosen path crashed Path().
    #[test]
    fn wrong_types_in_settings_count_as_not_chosen() {
        let h = home("types");
        let f = h.join("settings.json");
        for content in [r#"{"dj_app": ["x"], "traktor_collection": 5, "rekordbox_database": 1.5}"#,
                        r#"{"dj_app": {}, "traktor_collection": [], "rekordbox_database": true}"#] {
            std::fs::write(&f, content).unwrap();
            assert_eq!(app(&f).unwrap(), "traktor");
            assert_eq!(chosen_collection(&f).unwrap(), None);
            assert_eq!(chosen_database(&f).unwrap(), None);
        }
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_find_library.py's auto_collection_takes_only_files: a folder or a broken link named collection.nml in a
    /// newer Traktor folder was taken, or crashed getmtime.
    #[cfg(unix)]
    #[test]
    fn auto_collection_takes_only_files() {
        let h = home("files");
        let good = traktor(&h, "Traktor 4.5.0").join("collection.nml");
        std::fs::write(&good, "<NML></NML>").unwrap();
        std::fs::create_dir(traktor(&h, "Traktor 5.0").join("collection.nml")).unwrap();
        std::os::unix::fs::symlink(h.join("gone.nml"), traktor(&h, "Traktor 6.0").join("collection.nml")).unwrap();
        assert_eq!(auto_collection_in(&docs(&h)).unwrap().as_deref(), good.to_str());
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_find_library.py's traktor_folder_beats_its_copy_in_rust (and test_collection_choice.py's): the copy
    /// saved later still loses.
    #[test]
    fn traktor_folder_beats_its_copy() {
        let h = home("copy");
        let real = traktor(&h, "Traktor 4.5.0").join("collection.nml");
        let copy = traktor(&h, "Traktor 4.5.0 copy").join("collection.nml");
        std::fs::write(&copy, "<NML></NML>").unwrap();
        std::fs::write(&real, "<NML></NML>").unwrap();
        let later = std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000_000);
        std::fs::File::options().write(true).open(&copy).unwrap().set_modified(later).unwrap();
        assert_eq!(auto_collection_in(&docs(&h)).unwrap().as_deref(), real.to_str());
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_find_library.py's choose_writes_the_same_file, Python's bytes written in: the other settings kept as
    /// UTF-8, the chosen collection resolved, choosing Traktor (the default) takes dj_app out.
    #[test]
    fn choose_writes_settings_as_python() {
        let h = home("choose");
        let folder = traktor(&h, "Traktor 4.5.0");
        std::fs::write(folder.join("collection.nml"), "<NML></NML>").unwrap();
        let f = h.join("data").join("settings.json");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "{\"keep\": \"é\", \"dj_app\": \"rekordbox\"}").unwrap();
        let got = choose_collection(&f, Some(folder.to_str().unwrap())).unwrap().unwrap();
        let real = crate::pathpy::canonical(&folder.join("collection.nml")).unwrap().to_str().unwrap().to_string();
        assert_eq!(got, real);
        assert_eq!(choose_app(&f, "traktor").unwrap(), "traktor");
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(std::fs::read_to_string(&f).unwrap(),
                   format!("{{{nl}  \"keep\": \"é\",{nl}  \"traktor_collection\": {}{nl}}}",
                           store::pyjson::dumps(&Json::Str(real.clone()))));
        assert!(choose_app(&f, "x").is_err());
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_collection_choice.py's newer_traktor_version_is_offered: `found` stands in for auto_collection(), as
    /// Python's monkeypatch did.
    #[test]
    fn newer_traktor_version_is_offered() {
        let h = home("newer");
        let f = h.join("settings.json");
        let (old, new) = (traktor(&h, "Traktor 4.5.0"), traktor(&h, "Traktor 4.10.0"));
        for d in [&old, &new] {
            std::fs::write(d.join("collection.nml"), "<NML VERSION=\"20\"></NML>").unwrap();
        }
        let new_nml = new.join("collection.nml").canonicalize().unwrap().to_str().unwrap().to_string();
        choose_collection(&f, Some(old.to_str().unwrap())).unwrap();
        assert_eq!(newer_collection_with(&f, Some(new_nml.clone())).unwrap(), Some(new_nml.clone()));
        choose_collection(&f, Some(new.to_str().unwrap())).unwrap();
        assert_eq!(newer_collection_with(&f, Some(new_nml)).unwrap(), None);
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_find_library.py's linux_message (and where it looked, elsewhere): no Traktor anywhere.
    #[test]
    fn nothing_found_says_why() {
        let h = home("none");
        let f = h.join("settings.json");
        let e = find_collection_in(&f, None, &|| Ok(docs(&h))).unwrap_err();
        let Error::Py(m) = e else { panic!("{e:?}") };
        if cfg!(target_os = "linux") {
            assert!(m.starts_with("SystemExit: Traktor doesn't run on Linux"), "{m}");
        } else {
            let ni = pp::path_join(&docs(&h)[0], "Native Instruments", WIN).unwrap();
            assert!(m.contains(&format!("(looked in {ni})")), "{m}");
        }
        // a path given is used as it is, without looking
        let given_one = h.join("c.nml");
        std::fs::write(&given_one, "<NML>").unwrap();
        assert_eq!(find_collection_in(&f, given_one.to_str(), &|| panic!("looked")).unwrap(), given_one.to_str().unwrap());
        std::fs::remove_dir_all(&h).unwrap();
    }

    /// test_find_library.py's settings_bigint_falls_back. Python read an int past 64 bits and kept it; the binary
    /// can't hold one, so it says so (a ValueError naming settings.json) and leaves the file as it was.
    #[test]
    fn settings_bigint_is_refused_and_kept() {
        let h = home("bigint");
        let f = h.join("settings.json");
        let text = "{\"n\": 123456789012345678901234567890}";
        std::fs::write(&f, text).unwrap();
        assert!(matches!(app(&f), Err(Error::Unsupported(m)) if m.contains("settings.json")));
        assert!(choose_app(&f, "rekordbox").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
        assert!(!h.join("settings.json.part").exists());
        std::fs::remove_dir_all(&h).unwrap();
    }

}

#[cfg(test)]
mod tests_paths {
    /// tests/test_paths.py's settings_paths (docs/RUST-tests.md, 15-7e2): Traktor's settings-file paths.
    #[test]
    fn settings_paths() {
        for (value, want) in [("C:\\Users\\me\\Music\\Traktor\\Samples", Some("C:\\Users\\me\\Music\\Traktor\\Samples")),
                              ("D:\\DJing\\Recordings\\Audio-Recordings\\", Some("D:\\DJing\\Recordings\\Audio-Recordings")),
                              ("C:/Users/x/", Some("C:\\Users\\x")), ("\\\\nas\\music\\DJ\\", Some("\\\\nas\\music\\DJ")),
                              ("D:\\", Some("D:\\")), ("Macintosh HD:Users:Shared:Traktor:Samples:", Some("/Users/Shared/Traktor/Samples")),
                              ("/Users/x/", Some("/Users/x")), ("", None)] {
            assert_eq!(super::mac_path(value).unwrap().as_deref(), want, "{value}");
        }
    }

    /// tests/test_traktor_write.py's collection_found_in_moved_documents (docs/RUST-tests.md, 15-7e2): Windows'
    /// Documents moved (OneDrive backup, another drive), Traktor's folder there and none in ~/Documents. The
    /// Documents folders as documents_dirs() gives them on Windows (Python monkeypatched _windows_documents).
    #[test]
    fn collection_found_in_moved_documents() {
        let root = std::env::temp_dir().join(format!("find-moved-{}", std::process::id()));
        let moved = root.join("OneDrive").join("Documents");
        for v in ["4.1.0", "4.10.2"] {
            let d = moved.join("Native Instruments").join(format!("Traktor {v}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("collection.nml"), "<NML/>").unwrap();
        }
        let docs = vec![root.join("nobody").join("Documents").to_str().unwrap().to_string(), moved.to_str().unwrap().to_string()];
        let got = super::find_collection_in(&root.join("settings.json"), None, &|| Ok(docs.clone())).unwrap();
        assert_eq!(got, moved.join("Native Instruments").join("Traktor 4.10.2").join("collection.nml").to_str().unwrap());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// test_traktor_write.py's windows_knows_its_documents_folder: asks Windows itself (CI shows its error).
    #[cfg(windows)]
    #[test]
    fn windows_knows_its_documents_folder() {
        let known = super::known_documents().unwrap().filter(|d| !d.is_empty()).unwrap();
        // one entry where it's ~/Documents (CI's runner), as the list keeps one of two equal folders
        let dirs = super::documents_dirs().unwrap();
        let nc = |p: &str| crate::pathpy::normcase(p, true);
        assert!(dirs.iter().any(|d| nc(d) == nc(&known)), "{known} not in {dirs:?}");
    }
}
