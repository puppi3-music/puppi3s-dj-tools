//! traktor.py's writers (docs/RUST.md stage 9b): the text passes over the COLLECTION's ENTRYs, `_save`'s check and
//! file I/O (backup as shutil.copy2, tmp + replace, text-mode line ends, the `.written-sha1` mark), `undo`,
//! `set_setting` on Traktor Settings.tsi and `running_state`. Python keeps the DB, the prompts and log(): it passes
//! plain values in and gets the new text and the counts back.

use crate::py;
use crate::traktor::{self as tk, Error, Result, attrs, esc, get, search_tag, set_attr};
use std::path::{Path, PathBuf};

pub const WRITTEN_SUFFIX: &str = ".written-sha1";

fn exit(m: String) -> Error {
    Error::Py(format!("SystemExit: {m}"))
}

/// `Path(p).name` on this system: the last name, "." parts left out; on Windows "\\" ends a name too and a drive
/// ("C:", "\\\\server\\share") is never one. Always a slice of `p`.
pub fn path_name(p: &str) -> &str {
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let last = p.split(seps).rfind(|c| !c.is_empty() && *c != ".").unwrap_or("");
    if cfg!(windows) {
        // pathlib's own drive rules; the name is the end of the last part ("C:x" names "x")
        let n = crate::pathpy::name(p, true).unwrap_or_default();
        return if last.ends_with(n.as_str()) { &last[last.len() - n.len()..] } else { "" };
    }
    last
}

/// `_set_info_attr(entry, name, value)`: (entry, old value).
pub fn set_info_attr(entry: &str, name: &str, value: &str) -> Result<(String, Option<String>)> {
    if let Some((s, e)) = search_tag(entry, "INFO", 0) {
        let old = get(&attrs(&entry[s..e]), name).map(str::to_string);
        return Ok((format!("{}{}{}", &entry[..s], set_attr(&entry[s..e], name, value)?, &entry[e..]), old));
    }
    let Some((_, le)) = search_tag(entry, "LOCATION", 0) else {
        return Err(Error::Py("AttributeError: 'NoneType' object has no attribute 'end'".into()));
    };
    let at = match entry[le..].find("</LOCATION>") {
        Some(k) => le + k + "</LOCATION>".len(),
        None => le,
    };
    Ok((format!("{}\n<INFO {name}=\"{}\"></INFO>{}", &entry[..at], esc(value), &entry[at..]), None))
}

/// The COLLECTION part of the text: (c0, c1) as the writers find it, or None (they raise SystemExit then).
fn collection_span(t: &str) -> Option<(usize, usize)> {
    let c0 = t.find("<COLLECTION")?;
    let c1 = c0 + t[c0..].find("</COLLECTION>")?;
    Some((c0, c1))
}

/// `re.sub(r"<ENTRY\b.*?</ENTRY>", fix, t[c0:c1], flags=re.S)` on the whole text; None without a COLLECTION.
pub(crate) fn each_entry(t: &str, mut fix: impl FnMut(&str) -> Result<String>) -> Result<Option<String>> {
    let Some((c0, c1)) = collection_span(t) else { return Ok(None) };
    let body = &t[c0..c1];
    let mut out = String::with_capacity(t.len() + 1024);
    out.push_str(&t[..c0]);
    let mut at = 0;
    while let Some(k) = body[at..].find("<ENTRY") {
        let s = at + k;
        if py::boundary_at(body, s + 6)
            && let Some(e) = body[s + 6..].find("</ENTRY>")
        {
            let end = s + 6 + e + 8;
            out.push_str(&body[at..s]);
            out.push_str(&fix(&body[s..end])?);
            at = end;
            continue;
        }
        if !py::boundary_at(body, s + 6) {
            out.push_str(&body[at..s + 1]);
            at = s + 1;
            continue;
        }
        break; // no closing tag left: no more matches
    }
    out.push_str(&body[at..]);
    out.push_str(&t[c1..]);
    Ok(Some(out))
}

fn entry_paths(entry: &str) -> Option<Vec<String>> {
    let (s, e) = search_tag(entry, "LOCATION", 0)?;
    Some(tk::location_paths(&attrs(&entry[s..e])))
}

fn info_get(entry: &str, name: &str) -> Option<String> {
    search_tag(entry, "INFO", 0).and_then(|(s, e)| get(&attrs(&entry[s..e]), name).map(str::to_string))
}

/// Python's `names[i - 1]` for a colour number (negative indexes from the end; out of range: Python's code answers).
fn colour_name(names: &[String], i: i64) -> Result<&str> {
    let k = i - 1;
    let k = if k < 0 { k + names.len() as i64 } else { k };
    names.get(usize::try_from(k).map_err(|_| Error::Unsupported("colour index".into()))?)
        .map(String::as_str)
        .ok_or_else(|| Error::Unsupported("colour index".into()))
}

pub struct Pass {
    pub text: Option<String>,
    pub changed: usize,
    pub skipped: usize,
    pub done: usize,
    pub examples: Vec<String>,
    pub paths: Vec<String>,
}

/// `set_colors`'s pass: changes = [(path, expected colour or None/0, new colour)] in the dict's order.
pub fn set_colors(t: &str, changes: &[(String, Option<i64>, i64)], names: &[String]) -> Result<Pass> {
    let mut p = Pass { text: None, changed: 0, skipped: 0, done: 0, examples: vec![], paths: vec![] };
    let mut done = std::collections::HashSet::new();
    let text = each_entry(t, |entry| {
        let Some(paths) = entry_paths(entry) else { return Ok(entry.to_string()) };
        let Some((path, expect, want)) = paths.iter().find_map(|c| changes.iter().find(|x| &x.0 == c)) else {
            return Ok(entry.to_string());
        };
        done.insert(path.clone());
        let cur = info_get(entry, "COLOR");
        let cur = cur.filter(|c| c != "" && c != "0");
        let exp = expect.filter(|&e| e != 0).map(|e| e.to_string());
        if cur != exp {
            p.skipped += 1;
            return Ok(entry.to_string());
        }
        let was = match expect.filter(|&e| e != 0) {
            Some(e) => colour_name(names, e)?.to_string(),
            None => "(none)".into(),
        };
        let new = format!("{}: {was} → {}", path_name(path), colour_name(names, *want)?);
        let (e, _) = set_info_attr(entry, "COLOR", &want.to_string())?;
        p.changed += 1;
        p.paths.push(path.clone());
        p.examples.push(new);
        Ok(e)
    })?;
    p.text = text;
    p.done = done.len();
    Ok(p)
}

/// `set_genres`'s pass: changes = [(path, expected genre or None, new genre)].
pub fn set_genres(t: &str, changes: &[(String, Option<String>, String)]) -> Result<Pass> {
    let mut p = Pass { text: None, changed: 0, skipped: 0, done: 0, examples: vec![], paths: vec![] };
    let mut done = std::collections::HashSet::new();
    let text = each_entry(t, |entry| {
        let Some(paths) = entry_paths(entry) else { return Ok(entry.to_string()) };
        let Some((path, expect, want)) = paths.iter().find_map(|c| changes.iter().find(|x| &x.0 == c)) else {
            return Ok(entry.to_string());
        };
        done.insert(path.clone());
        let cur = search_tag(entry, "INFO", 0).and_then(|(s, e)| {
            let g = get(&attrs(&entry[s..e]), "GENRE").unwrap_or("").to_string();
            let g = py::strip(&g).to_string();
            (!g.is_empty()).then_some(g)
        });
        if cur != *expect {
            p.skipped += 1;
            return Ok(entry.to_string());
        }
        let (e, _) = set_info_attr(entry, "GENRE", want)?;
        p.changed += 1;
        p.examples.push(format!("{}: {} → {want}", path_name(path), expect.as_deref().unwrap_or("(none)")));
        Ok(e)
    })?;
    p.text = text;
    p.done = done.len();
    Ok(p)
}

// ---------------------------------------------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------------------------------------------

/// `time.strftime("%Y%m%d-%H%M%S")` in local time.
pub fn local_stamp() -> Result<String> {
    let Some(tm) = crate::localtime::local(crate::localtime::now()) else { return Err(Error::Unsupported("localtime".into())) };
    let [y, mo, d, h, mi, s] = crate::localtime::fields(&tm);
    Ok(format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"))
}

/// A free backup name: prefix + stamp, then "-2", "-3"... (two writes within the same second). A name undo freed
/// (now `.restored`) is skipped too, or a newer backup would sort before an older "-n" one.
fn backup_name(dir: &Path, prefix: &str) -> Result<PathBuf> {
    let restored = |b: &Path| {
        let mut r = b.as_os_str().to_owned();
        r.push(".restored");
        PathBuf::from(r).exists()
    };
    let mut b = dir.join(format!("{prefix}{}", local_stamp()?));
    let mut n = 1;
    while b.exists() || restored(&b) {
        n += 1;
        b = dir.join(format!("{prefix}{}-{n}", local_stamp()?));
    }
    Ok(b)
}

/// `shutil.copy2(src, dst)`: the data (no clone, so no xattrs on macOS), then copystat: atime/mtime in ns, mode, and
/// macOS's st_flags. (Linux's xattrs: not copied; the app's backups never had any.)
pub fn copy2(src: &Path, dst: &Path) -> Result<()> {
    {
        let mut r = std::fs::File::open(src)?;
        let mut w = std::fs::File::create(dst)?;
        std::io::copy(&mut r, &mut w)?;
    }
    let m = std::fs::metadata(src)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let c = std::ffi::CString::new(dst.as_os_str().as_bytes()).map_err(|e| Error::Py(format!("ValueError: {e}")))?;
        let ts = [libc::timespec { tv_sec: m.atime() as _, tv_nsec: m.atime_nsec() as _ },
                  libc::timespec { tv_sec: m.mtime() as _, tv_nsec: m.mtime_nsec() as _ }];
        if unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), ts.as_ptr(), 0) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        std::fs::set_permissions(dst, std::fs::Permissions::from_mode(m.mode() & 0o7777))?;
        #[cfg(target_os = "macos")]
        {
            use std::os::macos::fs::MetadataExt as _;
            let fl = m.st_flags();
            if fl != 0 && unsafe { libc::chflags(c.as_ptr(), fl as _) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() != Some(libc::ENOTSUP) && e.raw_os_error() != Some(libc::EOPNOTSUPP) {
                    return Err(e.into());
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let f = std::fs::OpenOptions::new().write(true).open(dst)?;
        f.set_times(std::fs::FileTimes::new().set_accessed(m.accessed()?).set_modified(m.modified()?))?;
        drop(f);
        std::fs::set_permissions(dst, m.permissions())?;
    }
    Ok(())
}

/// `write_text(s, encoding="utf-8")`, with its line ends as they are: Python's text mode made them "\r\n" on Windows,
/// where Traktor writes "\n" (docs/WINDOWS.md "Line endings"), so every write changed every line of the collection.
fn write_text(p: &Path, s: &str) -> Result<()> {
    std::fs::write(p, s)?;
    Ok(())
}

pub fn sha1_file(p: &Path) -> Result<String> {
    Ok(sha1_smol::Sha1::from(std::fs::read(p)?).digest().to_string())
}

fn written(b: &Path) -> PathBuf {
    let mut n = b.as_os_str().to_owned();
    n.push(WRITTEN_SUFFIX);
    PathBuf::from(n)
}

/// `_save`'s XML check: `ET.fromstring(new_text.encode("utf-8"))`.
pub fn check_xml(new_text: &str) -> Result<()> {
    crate::xml::parse(new_text.as_bytes())?;
    Ok(())
}

/// `_save`'s write: backup (copy2), tmp + replace, the `.written-sha1` mark. Returns the backup's path.
pub fn save(path: &Path, new_text: &str, prefix: &str) -> Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let backup = backup_name(dir, prefix)?;
    copy2(path, &backup)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".track-analyzer-tmp");
    let tmp = PathBuf::from(tmp);
    write_text(&tmp, new_text)?;
    std::fs::rename(&tmp, path)?;
    write_text(&written(&backup), &sha1_file(path)?)?;
    Ok(backup)
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `_backup_order`: (name, the same-second "-n" as a number: its digit count and digits without leading zeros),
/// n = 1 for a name without one.
fn backup_order(name: String) -> (String, usize, String) {
    let stamp = |h: &str| {
        let b = h.as_bytes();
        b.len() >= 15 && b[b.len() - 7] == b'-'
            && b[b.len() - 15..b.len() - 7].iter().chain(&b[b.len() - 6..]).all(u8::is_ascii_digit)
    };
    if let Some((head, tail)) = name.rsplit_once('-')
        && !tail.is_empty() && tail.bytes().all(|c| c.is_ascii_digit()) && stamp(head)
    {
        let d = tail.trim_start_matches('0');
        let d = if d.is_empty() { "0" } else { d };
        return (head.to_string(), d.len(), d.to_string());
    }
    (name, 1, "1".into())
}

/// `undo`'s restore after find_collection/check_closed: (restored_from).
pub fn undo(path: &Path, force: bool, prefix: &str) -> Result<PathBuf> {
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut backups: Vec<((String, usize, String), PathBuf)> = Vec::new();
    let rd = match std::fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { dir }) {
        Ok(r) => r,
        Err(_) => return Err(exit(format!("No Puppi3's Track Analyzer backups next to {}", path.display()))),
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let starts = if cfg!(windows) { n.to_lowercase().starts_with(&prefix.to_lowercase()) } else { n.starts_with(prefix) };
        if starts && !n.ends_with(".restored") && !n.ends_with(WRITTEN_SUFFIX) {
            let key = if cfg!(windows) { n.to_lowercase() } else { n.clone() };
            backups.push((backup_order(key), dir.join(&n)));
        }
    }
    backups.sort();
    let Some((_, latest)) = backups.pop() else {
        return Err(exit(format!("No Puppi3's Track Analyzer backups next to {}", path.display())));
    };
    let mark = written(&latest);
    let (pn, ln) = (name_of(path), name_of(&latest));
    if !force {
        if !mark.exists() {
            return Err(exit(format!(
                "Can't check whether Traktor changed {pn} since {ln} was made (that backup is from an older version). \
                 Restoring would lose anything Traktor saved since then. Run again with --force to restore anyway.")));
        }
        let m = std::fs::read_to_string(&mark)?;
        if py::strip(&m) != sha1_file(path)? {
            return Err(exit(format!(
                "{pn} has changed since Puppi3's Track Analyzer wrote it (Traktor saved plays, cues or edits). \
                 Restoring {ln} would lose those. Run again with --force to restore anyway.")));
        }
    }
    copy2(&latest, path)?;
    let mut r = latest.as_os_str().to_owned();
    r.push(".restored");
    std::fs::rename(&latest, PathBuf::from(r))?;
    if mark.exists() {
        std::fs::remove_file(&mark)?;
    }
    Ok(latest)
}

/// The value span of `<Entry\s+Name="NAME"[^>]*\sValue="([^"]*)"` in the .tsi text.
fn setting_span(t: &str, name: &str) -> Option<(usize, usize)> {
    let mut at = 0;
    while let Some(k) = t[at..].find("<Entry") {
        let s = at + k;
        at = s + 1;
        let mut i = s + 6;
        let sp0 = i;
        while let Some(c) = t[i..].chars().next().filter(|&c| py::is_space(c)) {
            i += c.len_utf8();
        }
        if i == sp0 {
            continue;
        }
        // \s+ is greedy but "Name" can't start with a space, so no backtracking matters
        let head = format!("Name=\"{name}\"");
        if !t[i..].starts_with(&head) {
            continue;
        }
        let r0 = i + head.len();
        let gt = t[r0..].find('>').map_or(t.len(), |g| r0 + g);
        // the last \s before the first '>' that is followed by Value="...": greedy [^>]*
        let mut cands: Vec<usize> = t[r0..gt].char_indices().filter(|(_, c)| py::is_space(*c)).map(|(k, c)| r0 + k + c.len_utf8()).collect();
        cands.reverse();
        for v in cands {
            if t[v..].starts_with("Value=\"") {
                let v0 = v + 7;
                if let Some(q) = t[v0..].find('"') {
                    return Some((v0, v0 + q));
                }
            }
        }
    }
    None
}

/// `setting(collection, name)`: one value from Traktor Settings.tsi next to the collection (None if missing; the file
/// read with errors="replace").
pub fn setting(collection: &Path, name: &str) -> Option<String> {
    let b = std::fs::read(collection.with_file_name("Traktor Settings.tsi")).ok()?;
    let t = String::from_utf8_lossy(&b);
    let (a, e) = setting_span(&t, name)?;
    Some(crate::html::unescape(&t[a..e]))
}

/// `set_setting(collection, name, value, backup_tag)`: the old value, or None (nothing written).
pub fn set_setting(collection: &Path, name: &str, value: &str, backup_tag: &str) -> Result<Option<String>> {
    let tsi = collection.with_file_name("Traktor Settings.tsi");
    let t = tk::read_text(&tsi)?;
    let Some((a, b)) = setting_span(&t, name) else { return Ok(None) };
    let v = esc(value);
    if t[a..b] != v {
        let dir = tsi.parent().unwrap_or(Path::new(""));
        let backup = backup_name(dir, &format!("Traktor Settings.tsi.{backup_tag}"))?;
        copy2(&tsi, &backup)?;
        let mut tmp = tsi.as_os_str().to_owned();
        tmp.push(".track-analyzer-tmp");
        let tmp = PathBuf::from(tmp);
        write_text(&tmp, &format!("{}{v}{}", &t[..a], &t[b..]))?;
        std::fs::rename(&tmp, &tsi)?;
    }
    Ok(Some(crate::html::unescape(&t[a..b])))
}

/// `running_state()`'s answer from the process list Python got: tasklist's (windows) or pgrep's exit code and output.
pub fn running_from(windows: bool, code: i64, stdout: &str) -> Option<bool> {
    if windows {
        // str.splitlines() on text-mode output (line ends already "\n"), then the lines that start with '"'
        let names: Vec<&str> = stdout.lines().filter(|l| l.starts_with('"'))
            .map(|l| l.split("\",\"").next().unwrap_or("").trim_matches('"')).collect();
        if code != 0 || names.is_empty() {
            return None;
        }
        // re.fullmatch(r"traktor.*\.exe", n, re.I): "." doesn't match "\n"
        return Some(names.iter().any(|n| {
            let l = n.to_lowercase();
            l.len() >= 11 && l.starts_with("traktor") && l.ends_with(".exe") && !n.contains('\n')
        }));
    }
    match code {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// File tags, stamps, Hype: what sync, write_hype and set_track lean on
// ---------------------------------------------------------------------------------------------------------------

use crate::text::{hype_at, hype_sub, nfc, with_hype};
use std::collections::{HashMap, HashSet};

/// `file_tags(path)`: [(title, artist, album, comment)] as traktor.file_tags reads them; None where it can't be read,
/// Some(empty) without tags.
pub fn file_tags(path: &str) -> Option<Vec<(&'static str, Option<String>)>> {
    let f = tags::TagFile::open(Path::new(path), false).ok()??;
    Some(match f.file_tags() {
        Some(v) => ["title", "artist", "album", "comment"].into_iter().zip(v).collect(),
        None => vec![],
    })
}

/// `file_genre(path)`.
pub fn file_genre(path: &str) -> Option<String> {
    let mut f = tags::TagFile::open(Path::new(path), true).ok()??;
    if !f.has_tags() {
        f.add_tags();
    }
    f.get("genre")
}

fn norm(s: Option<&str>) -> String {
    py::strip(&nfc(hype_sub(s.unwrap_or("")))).to_string()
}

/// `tags_match(entry, path)`.
pub fn tags_match(entry: &str, path: &str) -> bool {
    let Some(tags) = file_tags(path) else { return true };
    let e = tk::match_tag(entry, "ENTRY").map(|k| attrs(&entry[..k])).unwrap_or_default();
    let album = search_tag(entry, "ALBUM", 0).and_then(|(s, k)| get(&attrs(&entry[s..k]), "TITLE").map(str::to_string));
    let comment = info_get(entry, "COMMENT");
    tags.iter().all(|(k, v)| {
        let n = norm(v.as_deref());
        if n.is_empty() {
            return true;
        }
        let ours = match *k {
            "title" => get(&e, "TITLE").map(str::to_string),
            "artist" => get(&e, "ARTIST").map(str::to_string),
            "album" => album.clone(),
            _ => comment.clone(),
        };
        n == norm(ours.as_deref())
    })
}

/// `_stamp_key(stamp)`; a stamp Python's int() or unpacking would fail on goes back to Python.
fn stamp_key(s: &str) -> Result<Vec<i128>> {
    let bad = || Error::Unsupported("stamp".into());
    let parts: Vec<&str> = s.split(' ').collect();
    if parts.len() != 2 {
        return Err(bad());
    }
    let mut k = parts[0].split('/').map(|x| py::int(x).ok_or_else(bad)).collect::<Result<Vec<_>>>()?;
    k.push(py::int(parts[1]).ok_or_else(bad)?);
    Ok(k)
}

/// `stamp_if_unchanged(entry, paths)`: (entry, "" | "stamped" | "tags_changed").
pub fn stamp_if_unchanged(entry: &str, paths: &[String]) -> Result<(String, &'static str)> {
    let Some((p, stamp)) = paths.iter().find_map(|p| tk::file_stamp(p).map(|s| (p, s))) else {
        return Ok((entry.to_string(), ""));
    };
    let old = tk::entry_stamp(entry);
    if old.as_deref() == Some(stamp.as_str()) {
        return Ok((entry.to_string(), ""));
    }
    let newer = match &old {
        Some(o) => stamp_key(o)? > stamp_key(&stamp)?,
        None => false,
    };
    if !newer && !tags_match(entry, p) {
        return Ok((entry.to_string(), "tags_changed"));
    }
    Ok((tk::set_entry_stamp(entry, Some(&stamp))?, "stamped"))
}

/// `_set_or_drop_info(entry, name, value)`.
pub fn set_or_drop_info(entry: &str, name: &str, value: &str) -> Result<String> {
    if !value.is_empty() {
        return Ok(set_info_attr(entry, name, value)?.0);
    }
    Ok(drop_info_attr(entry, name))
}

/// The INFO tag without `name`: `re.sub(rf'\s{name}="[^"]*"', "", info)` (the entry as it is without an INFO).
pub fn drop_info_attr(entry: &str, name: &str) -> String {
    let Some((s, e)) = search_tag(entry, "INFO", 0) else { return entry.to_string() };
    let tag = &entry[s..e];
    // re.sub(rf'\s{name}="[^"]*"', "", tag)
    let pat = format!("{name}=\"");
    let (mut out, mut i, mut last) = (String::new(), 0, 0);
    while i < tag.len() {
        let c = tag[i..].chars().next().unwrap();
        let n = i + c.len_utf8();
        if py::is_space(c) && tag[n..].starts_with(&pat)
            && let Some(q) = tag[n + pat.len()..].find('"')
        {
            out.push_str(&tag[last..i]);
            i = n + pat.len() + q + 1;
            last = i;
            continue;
        }
        i = n;
    }
    out.push_str(&tag[last..]);
    format!("{}{out}{}", &entry[..s], &entry[e..])
}

fn first_name(paths: &[String]) -> Result<&str> {
    paths.first().map(|p| path_name(p)).ok_or_else(|| Error::Unsupported("entry without paths".into()))
}

/// A dict's assignments in Python's order: the first assignment fixes the place, later ones the value.
#[derive(Default)]
pub struct Ordered(pub Vec<(String, i64)>, HashMap<String, usize>);

impl Ordered {
    fn set(&mut self, k: &str, v: i64) {
        match self.1.get(k) {
            Some(&i) => self.0[i].1 = v,
            None => {
                self.1.insert(k.to_string(), self.0.len());
                self.0.push((k.to_string(), v));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// write_hype
// ---------------------------------------------------------------------------------------------------------------

pub struct HypePass {
    pub text: Option<String>,
    /// comment_updated, already_up_to_date, kept_your_text, moved_out_of_comment2, restamped,
    /// skipped_file_tags_changed
    pub counts: [usize; 6],
    pub examples: Vec<String>,
    pub skipped: Vec<String>,
}

/// `write_hype`'s pass.
pub fn write_hype(t: &str, hype: &HashMap<String, i64>, remove: bool, comment2_only: bool) -> Result<HypePass> {
    let mut c = [0usize; 6];
    let (mut examples, mut skipped) = (vec![], vec![]);
    let text = each_entry(t, |entry| {
        let Some(paths) = entry_paths(entry) else { return Ok(entry.to_string()) };
        let want = if remove { None } else { paths.iter().find_map(|p| hype.get(p).copied()) };
        let info = search_tag(entry, "INFO", 0).map(|(s, e)| attrs(&entry[s..e])).unwrap_or_default();
        let mut entry = entry.to_string();
        if let Some(old2) = get(&info, "RATING").filter(|v| !v.is_empty())
            && hype_at(old2).is_some()
        {
            entry = set_or_drop_info(&entry, "RATING", &with_hype(Some(old2), None))?;
            c[3] += 1;
        }
        if comment2_only || (want.is_none() && !remove) {
            return Ok(entry);
        }
        let cur = get(&info, "COMMENT");
        let new = with_hype(cur, want);
        if new == cur.unwrap_or("") && want.is_none() {
            return Ok(entry);
        }
        let (stamped, how) = stamp_if_unchanged(&entry, &paths)?;
        if how == "tags_changed" && !remove {
            c[5] += 1;
            if skipped.len() < 15 {
                skipped.push(first_name(&paths)?.to_string());
            }
            return Ok(entry);
        }
        if new == cur.unwrap_or("") {
            c[1] += 1;
            c[4] += usize::from(how == "stamped");
            return Ok(stamped);
        }
        let e = set_or_drop_info(&stamped, "COMMENT", &new)?;
        c[0] += 1;
        c[2] += usize::from(!py::strip(hype_sub(cur.unwrap_or(""))).is_empty());
        if examples.len() < 15 {
            let cur = cur.filter(|v| !v.is_empty()).unwrap_or("(empty)");
            let shown = if new.is_empty() { "(empty)" } else { &new };
            examples.push(format!("{}: {cur} → {shown}", first_name(&paths)?));
        }
        Ok(e)
    })?;
    Ok(HypePass { text, counts: c, examples, skipped })
}

// ---------------------------------------------------------------------------------------------------------------
// sync
// ---------------------------------------------------------------------------------------------------------------

pub struct SyncIn {
    pub scanned: HashSet<String>,
    /// genres_from_analysis's genres; None: the files' genre tags (file_genre)
    pub analysed: Option<HashMap<String, String>>,
    pub predicted: HashMap<String, i64>,
    pub genre_held: HashSet<String>,
    pub colour_held: HashSet<String>,
    pub update_genres: bool,
    pub colors: bool,
    pub overwrite_colors: bool,
    pub names: Vec<String>,
}

pub struct SyncPass {
    pub text: Option<String>,
    /// traktor_tracks, matched_scanned_tracks, genres_updated, already_up_to_date, no genre, colours_set,
    /// colours_kept, no_colour_prediction, genre_held, colour_held
    pub counts: [usize; 10],
    /// "genre_held" / "colour_held" in the order the stats dict gets them
    pub held_order: Vec<&'static str>,
    pub examples: Vec<String>,
    pub genres_seen: Vec<String>,
    pub traktor_colors: Vec<(String, i64)>,
    pub guessed: Vec<(String, i64)>,
}

fn seen_add(seen: &mut Vec<String>, set: &mut HashSet<String>, g: &str) {
    for x in g.split(';') {
        let x = py::strip(x);
        if !x.is_empty() && set.insert(x.to_string()) {
            seen.push(x.to_string());
        }
    }
}

/// `sync`'s pass over the COLLECTION (update_genres or colors).
pub fn sync(t: &str, a: &SyncIn) -> Result<SyncPass> {
    let mut c = [0usize; 10];
    let mut held_order = vec![];
    let (mut examples, mut seen, mut seen_set) = (vec![], vec![], HashSet::new());
    let (mut tc, mut guessed) = (Ordered::default(), Ordered::default());
    let n = a.names.len() as i128;
    let text = each_entry(t, |entry| {
        c[0] += 1;
        let Some(paths) = entry_paths(entry) else { return Ok(entry.to_string()) };
        let Some(p) = paths.iter().find(|x| a.scanned.contains(*x)) else { return Ok(entry.to_string()) };
        c[1] += 1;
        let mut entry = entry.to_string();
        if a.update_genres && a.genre_held.contains(p) {
            if c[8] == 0 {
                held_order.push("genre_held");
            }
            c[8] += 1;
            if let Some(g) = info_get(&entry, "GENRE").filter(|g| !g.is_empty()) {
                seen_add(&mut seen, &mut seen_set, &g);
            }
        } else if a.update_genres {
            let g = match &a.analysed {
                Some(m) => m.get(p).cloned(),
                None => file_genre(p),
            };
            match g.filter(|g| !g.is_empty()) {
                None => c[4] += 1,
                Some(g) => {
                    seen_add(&mut seen, &mut seen_set, &g);
                    let has_info = search_tag(&entry, "INFO", 0).is_some();
                    if has_info && info_get(&entry, "GENRE").as_deref() == Some(g.as_str()) {
                        c[3] += 1;
                    } else {
                        let (e, old) = set_info_attr(&entry, "GENRE", &g)?;
                        entry = e;
                        c[2] += 1;
                        if examples.len() < 15 {
                            let old = old.filter(|o| !o.is_empty()).unwrap_or_else(|| "(empty)".into());
                            examples.push(format!("{}: {old} → {g}", path_name(p)));
                        }
                    }
                }
            }
        }
        if a.colors {
            let cur = info_get(&entry, "COLOR");
            let cur_n = match cur.as_deref() {
                Some(s) if !s.is_empty() && py::isdigit(s) => {
                    Some(py::int(s).ok_or_else(|| Error::Unsupported("int() of a digit that isn't decimal".into()))?)
                }
                _ => None,
            };
            let has = matches!(cur_n, Some(k) if 1 <= k && k <= n);
            if has {
                tc.set(p, cur_n.unwrap() as i64);
            }
            let want = a.predicted.get(p).copied();
            if a.colour_held.contains(p) {
                if c[9] == 0 {
                    held_order.push("colour_held");
                }
                c[9] += 1;
            } else if let Some(w) = want {
                if has && !a.overwrite_colors {
                    c[6] += 1;
                } else if !has || cur_n != Some(w as i128) {
                    entry = set_info_attr(&entry, "COLOR", &w.to_string())?.0;
                    c[5] += 1;
                    tc.set(p, w);
                    guessed.set(p, w);
                    if examples.len() < 30 {
                        let was = if has { colour_name(&a.names, cur_n.unwrap() as i64)?.to_string() } else { "no colour".into() };
                        examples.push(format!("{}: {was} → {}", path_name(p), colour_name(&a.names, w)?));
                    }
                }
            } else if !has {
                c[7] += 1;
            }
        }
        Ok(entry)
    })?;
    Ok(SyncPass { text, counts: c, held_order, examples, genres_seen: seen, traktor_colors: tc.0, guessed: guessed.0 })
}

// ---------------------------------------------------------------------------------------------------------------
// set_track
// ---------------------------------------------------------------------------------------------------------------

pub struct TrackIn {
    pub path: String,
    pub colour: Option<i64>,
    /// (str(camelot_value(camelot)), open_key(camelot))
    pub key: Option<(String, String)>,
    pub genre: Option<String>,
    pub hype: Option<i64>,
    pub tag_writing: bool,
}

pub struct TrackPass {
    pub text: Option<String>,
    pub found: usize,
    pub changed_fields: Vec<&'static str>,
    /// "hype_comment_skipped" / "warning" in the order the stats dict gets them
    pub notes: Vec<&'static str>,
}

/// After LOUDNESS, else TEMPO, else INFO (`<T\b...>.*?</T>`), else before `</ENTRY>`.
fn key_place(entry: &str) -> usize {
    for t in ["LOUDNESS", "TEMPO", "INFO"] {
        if let Some((_, e)) = search_tag(entry, t, 0)
            && let Some(k) = entry[e..].find(&format!("</{t}>"))
        {
            return e + k + t.len() + 3;
        }
    }
    entry.rfind("</ENTRY>").unwrap_or(entry.len())
}

/// `set_track`'s pass.
pub fn set_track(t: &str, a: &TrackIn) -> Result<TrackPass> {
    let (mut found, mut ch, mut notes) = (0, Vec::<&'static str>::new(), Vec::<&'static str>::new());
    let text = each_entry(t, |entry| {
        let Some(paths) = entry_paths(entry) else { return Ok(entry.to_string()) };
        if !paths.contains(&a.path) {
            return Ok(entry.to_string());
        }
        found += 1;
        let info = search_tag(entry, "INFO", 0).map(|(s, e)| attrs(&entry[s..e])).unwrap_or_default();
        let mut entry = entry.to_string();
        if let Some(col) = a.colour {
            let v = col.to_string();
            if get(&info, "COLOR") != Some(v.as_str()) {
                entry = set_info_attr(&entry, "COLOR", &v)?.0;
                ch.push("colour");
            }
        }
        if let Some(g) = &a.genre
            && get(&info, "GENRE").unwrap_or("") != g
        {
            entry = set_or_drop_info(&entry, "GENRE", g)?;
            ch.push("genre");
        }
        if let Some((v, ok)) = &a.key {
            let key_m = search_tag(&entry, "MUSICAL_KEY", 0);
            if key_m.is_none_or(|(s, e)| get(&attrs(&entry[s..e]), "VALUE") != Some(v.as_str())) {
                entry = match key_m {
                    Some((s, e)) => format!("{}{}{}", &entry[..s], set_attr(&entry[s..e], "VALUE", v)?, &entry[e..]),
                    None => {
                        let at = key_place(&entry);
                        format!("{}\n<MUSICAL_KEY VALUE=\"{v}\"></MUSICAL_KEY>{}", &entry[..at], &entry[at..])
                    }
                };
                ch.push("key");
            }
            if get(&info, "KEY") != Some(ok.as_str()) {
                entry = set_info_attr(&entry, "KEY", ok)?.0;
                if !ch.contains(&"key") {
                    ch.push("key");
                }
            }
        }
        if let Some(h) = a.hype {
            let cur = get(&info, "COMMENT");
            let new = with_hype(cur, Some(h));
            if hype_at(cur.unwrap_or("")).is_some() && Some(new.as_str()) != cur {
                if a.tag_writing {
                    if !notes.contains(&"hype_comment_skipped") {
                        notes.push("hype_comment_skipped");
                    }
                } else {
                    entry = set_info_attr(&entry, "COMMENT", &new)?.0;
                    ch.push("hype comment");
                }
            }
        }
        if !ch.is_empty() {
            let (e, how) = stamp_if_unchanged(&entry, &paths)?;
            entry = e;
            if how == "tags_changed" && !notes.contains(&"warning") {
                notes.push("warning");
            }
        }
        Ok(entry)
    })?;
    Ok(TrackPass { text, found, changed_fields: ch, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tests/test_stamp.py: a later day beats an earlier day's later second (the stamps compared as numbers).
    #[test]
    fn stamp_key_orders_by_time() {
        assert!(stamp_key("2026/11/25 100").unwrap() > stamp_key("2026/11/3 86000").unwrap());
    }
}

#[cfg(test)]
mod tests_running {
    //! tests/test_paths.py's running_state (docs/RUST-tests.md, 15-7e2): tasklist's and pgrep's answers read. A
    //! tasklist or pgrep that can't start is None in tk::running_state (`output().ok()?`).
    use super::running_from;

    const TASKLIST: &str = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\n\"explorer.exe\",\"12\",\"Console\",\"1\",\"9 K\"\n";

    #[test]
    fn running_state() {
        let tk = format!("{TASKLIST}\"Traktor Pro 4.exe\",\"13344\",\"Console\",\"1\",\"1,730,992 K\"\n");
        assert_eq!(running_from(true, 0, &tk), Some(true));
        assert_eq!(running_from(true, 0, TASKLIST), Some(false));
        assert_eq!(running_from(true, 1, ""), None);
        assert_eq!(running_from(true, 0, "ERROR: Access denied\n"), None);
        assert_eq!(running_from(false, 0, "123\n"), Some(true));
        assert_eq!(running_from(false, 1, ""), Some(false));
        assert_eq!(running_from(false, 3, ""), None); // pgrep itself failed
    }
}

#[cfg(test)]
mod tests_info_attr {
    /// tests/test_traktor_write.py's info_attr_with_raw_gt_in_comment (docs/RUST-tests.md, 15-7e2): a '>' inside an
    /// attribute value is legal XML and must not cut the <INFO> tag short (a second GENRE).
    #[test]
    fn info_attr_with_raw_gt_in_comment() {
        let entry = r#"<ENTRY><INFO COMMENT="&lt;p>text&lt;/p>" GENRE="Old"></INFO></ENTRY>"#;
        let (new, old) = super::set_info_attr(entry, "GENRE", "House").unwrap();
        assert_eq!(old.as_deref(), Some("Old"));
        assert_eq!(new, r#"<ENTRY><INFO COMMENT="&lt;p>text&lt;/p>" GENRE="House"></INFO></ENTRY>"#);
    }
}
