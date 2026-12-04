//! Python 3.11's path rules where finding the library leans on them (docs/RUST.md stage 13-1): `str(Path(s))`,
//! `.parent`, `.name`, `os.path.expanduser`, `posixpath.normpath`, `ntpath.normpath`, `os.path.normcase`,
//! `posixpath.realpath`, `os.path.join`, and the tests `exists` / `is_file` / `is_dir` with pathlib's errors.
//! `windows` picks the flavour, so both are tested on every OS.

use crate::traktor::{Error, Result};
use std::io;

/// `os.stat`'s (st_mtime seconds, nanoseconds) as CPython splits them: on Windows FILETIME's 100 ns ticks since
/// 1601 divided down (`FILE_TIME_to_time_t_nsec`), so the seconds are floored and the nanoseconds never negative.
pub fn mtime_parts(m: &std::fs::Metadata) -> io::Result<(i64, i64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((m.mtime(), m.mtime_nsec()))
    }
    #[cfg(not(unix))]
    {
        Ok(match m.modified()?.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, d.subsec_nanos() as i64),
            Err(e) => {
                let d = e.duration();
                let n = d.subsec_nanos() as i64;
                (-(d.as_secs() as i64) - (n > 0) as i64, if n > 0 { 1_000_000_000 - n } else { 0 })
            }
        })
    }
}

/// `os.stat(p).st_mtime`: seconds + nanoseconds * 1e-9 as a double, as CPython's `fill_time` makes it.
pub fn st_mtime(m: &std::fs::Metadata) -> io::Result<f64> {
    let (s, n) = mtime_parts(m)?;
    Ok(s as f64 + n as f64 * 1e-9)
}

/// `os.stat(p).st_mtime_ns`.
pub fn st_mtime_ns(m: &std::fs::Metadata) -> io::Result<i64> {
    let (s, n) = mtime_parts(m)?;
    Ok(s * 1_000_000_000 + n)
}

/// A file name as Python's `os.fsdecode` makes it (UTF-8, each byte that isn't decoded as U+DC80+byte, the
/// surrogateescape rule; on Windows the UTF-16 name, a lone surrogate kept as itself), as code points: Python
/// sorts and compares names by these.
pub fn py_key(name: &std::ffi::OsStr) -> Vec<u32> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        char::decode_utf16(name.encode_wide()).map(|c| c.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from)).collect()
    }
    #[cfg(not(windows))]
    {
        let mut out = Vec::new();
        for c in name.as_encoded_bytes().utf8_chunks() {
            out.extend(c.valid().chars().map(u32::from));
            out.extend(c.invalid().iter().map(|&b| 0xDC00 + u32::from(b)));
        }
        out
    }
}

/// A path as text, each surrogate (a byte that isn't UTF-8; on Windows a lone UTF-16 surrogate) written as Python's
/// repr writes it (`\udce9`).
pub fn py_show(p: &std::ffi::OsStr) -> String {
    py_key(p).into_iter().map(|c| match char::from_u32(c) {
        Some(ch) => ch.to_string(),
        None => format!("\\u{c:04x}"),
    }).collect()
}

/// Python's UnicodeEncodeError text for `str(p)` going into UTF-8 (SQLite, a Rust function, the page's JSON): its
/// first run of surrogates ("'utf-8' codec can't encode character '\udce9' in position 8: surrogates not allowed").
pub fn encode_error(p: &std::ffi::OsStr) -> Option<String> {
    encode_error_in(&py_key(p), 0)
}

/// [`encode_error`] of text whose code points are `k`, `before` code points into the string Python encodes.
pub fn encode_error_in(k: &[u32], before: usize) -> Option<String> {
    let i = k.iter().position(|c| (0xD800..=0xDFFF).contains(c))?;
    let n = k[i..].iter().take_while(|c| (0xD800..=0xDFFF).contains(*c)).count();
    let at = before + i;
    Some(if n == 1 {
        format!("'utf-8' codec can't encode character '\\u{:04x}' in position {at}: surrogates not allowed", k[i])
    } else {
        format!("'utf-8' codec can't encode characters in position {at}-{}: surrogates not allowed", at + n - 1)
    })
}

/// A name that isn't UTF-8 where Python's run carries it on and fails later (storing it in collection.db, the
/// page's JSON) or where this binary doesn't carry it (Traktor's own folder, a genre's name): the run stops here
/// with Python's UnicodeEncodeError and names the file.
pub fn not_utf8<T>(p: &std::ffi::OsStr) -> Result<T> {
    not_utf8_why(p, encode_error(p).unwrap_or_else(|| "'utf-8' codec can't encode it: surrogates not allowed".into()))
}

/// [`not_utf8`] with Python's error text for where it encoded the name (inside a longer text).
pub fn not_utf8_why<T>(p: &std::ffi::OsStr, why: String) -> Result<T> {
    Err(Error::Py(format!("UnicodeEncodeError: {why} ({}: a name that isn't UTF-8; rename it to use it)", py_show(p))))
}

/// `str(Path(p).resolve())` as an OS name: a link's target or the working folder that isn't UTF-8 carried on
/// (POSIX; on Windows [`resolve`]).
pub fn resolve_os(p: &str) -> Result<std::ffi::OsString> {
    if cfg!(windows) {
        return Ok(resolve(p)?.into());
    }
    match String::from_utf8(realpath_bytes(p.as_bytes())?) {
        Ok(s) => Ok(path_str(&s, false)?.into()),
        Err(e) => Ok(os(e.into_bytes())),
    }
}

fn sep(windows: bool) -> char {
    if windows { '\\' } else { '/' }
}

fn is_sep(c: char, windows: bool) -> bool {
    c == '/' || (windows && c == '\\')
}

/// (drive, root, parts) as 3.11's pathlib parses a path.
pub fn parse(s: &str, windows: bool) -> Result<(String, String, Vec<String>)> {
    if !windows {
        let root = if s.starts_with("//") && !s.starts_with("///") { "//" } else if s.starts_with('/') { "/" } else { "" };
        let parts = s.split('/').filter(|p| !p.is_empty() && *p != ".").map(str::to_owned).collect();
        return Ok((String::new(), root.to_owned(), parts));
    }
    let (drive, root, rel) = pl_splitroot(&s.replace('/', "\\"));
    let parts = rel.split('\\').filter(|p| !p.is_empty() && *p != ".").map(str::to_owned).collect();
    Ok((drive, root, parts))
}

/// pathlib 3.11's `_WindowsFlavour.splitroot` of a part whose "/" are already "\\": (drive, root, rest).
fn pl_splitroot(part: &str) -> (String, String, String) {
    let mut prefix = String::new();
    let mut part: Vec<char> = part.chars().collect();
    let at = |v: &[char], i: usize| v.get(i).copied();
    if at(&part, 0) == Some('\\') && at(&part, 1) == Some('\\') && part.starts_with(&['\\', '\\', '?', '\\']) {
        // _split_extended_path
        prefix = "\\\\?\\".into();
        part.drain(..4);
        if part.starts_with(&['U', 'N', 'C', '\\']) {
            prefix.push_str("UNC");
            part.drain(..3);
            part.insert(0, '\\');
        }
    }
    let (first, second, third) = (at(&part, 0), at(&part, 1), at(&part, 2));
    if second == Some('\\') && first == Some('\\') && third != Some('\\') {
        if let Some(index) = (2..part.len()).find(|&i| part[i] == '\\') {
            let index2 = (index + 1..part.len()).find(|&i| part[i] == '\\');
            if index2 != Some(index + 1) {
                let index2 = index2.unwrap_or(part.len());
                let rest: String = part.get(index2 + 1..).unwrap_or_default().iter().collect();
                let drv: String = if prefix.is_empty() { part[..index2].iter().collect() } else { prefix + &part[1..index2].iter().collect::<String>() };
                return (drv, "\\".into(), rest);
            }
        }
    }
    let (mut drv, mut root) = (String::new(), String::new());
    let mut first = first;
    let mut rest: &[char] = &part;
    if second == Some(':') && first.is_some_and(|c| c.is_ascii_alphabetic()) {
        drv = part[..2].iter().collect();
        rest = &part[2..];
        first = third;
    }
    if first == Some('\\') {
        root.push('\\');
        while rest.first() == Some(&'\\') {
            rest = &rest[1..];
        }
    }
    (prefix + &drv, root, rest.iter().collect())
}

/// `str(Path(s))`.
pub fn path_str(s: &str, windows: bool) -> Result<String> {
    let (d, r, p) = parse(s, windows)?;
    let out = format!("{d}{r}{}", p.join(&sep(windows).to_string()));
    Ok(if out.is_empty() { ".".into() } else { out })
}

/// `str(Path(s).parent)`.
pub fn parent(s: &str, windows: bool) -> Result<String> {
    let (d, r, mut p) = parse(s, windows)?;
    p.pop();
    let out = format!("{d}{r}{}", p.join(&sep(windows).to_string()));
    Ok(if out.is_empty() { ".".into() } else { out })
}

/// `Path(s).name`.
pub fn name(s: &str, windows: bool) -> Result<String> {
    let (_, _, p) = parse(s, windows)?;
    Ok(p.last().cloned().unwrap_or_default())
}

/// `str(Path(a) / b)` for a relative, plain `b` (one or more names).
pub fn path_join(a: &str, b: &str, windows: bool) -> Result<String> {
    path_str(&format!("{a}{}{b}", sep(windows)), windows)
}

/// This system's flavour, for the `windows` arguments above and below.
pub const WIN: bool = cfg!(windows);

/// `os.path.basename`: after the last separator ("/", and on Windows "\\" too, after the drive).
pub fn basename(p: &str, windows: bool) -> &str {
    let rest = if windows { nt_splitdrive(p).1 } else { p };
    rest.rsplit(|c| is_sep(c, windows)).next().unwrap_or("")
}

/// `Path(p).is_relative_to(d)` (3.11: the anchored parts compared, through `str.lower` on Windows; an empty `d`
/// takes only a path with neither drive nor root).
pub fn is_relative_to(p: &str, d: &str, windows: bool) -> bool {
    let abs = |s: &str| -> Option<(bool, Vec<String>)> {
        let (drv, root, names) = parse(s, windows).ok()?;
        let anchored = !drv.is_empty() || !root.is_empty();
        let mut v = vec![];
        if !root.is_empty() {
            v.extend([drv, root]);
        } else if !drv.is_empty() {
            v.push(drv);
        }
        v.extend(names);
        Some((anchored, if windows { v.iter().map(|x| crate::py::lower(x)).collect() } else { v }))
    };
    let (Some((anchored, a)), Some((_, b))) = (abs(p), abs(d)) else { return false };
    if b.is_empty() { !anchored } else { a.len() >= b.len() && a[..b.len()] == b[..] }
}

/// `ntpath.splitdrive` (3.11.17: `\\?\UNC\` counted, a share alone is a drive).
pub fn nt_splitdrive(p: &str) -> (&str, &str) {
    let b = p.as_bytes(); // "\\", "/" and ":" are ASCII: byte positions are char boundaries
    if p.chars().nth(1).is_none() {
        return ("", p);
    }
    let sep = |i: usize| matches!(b.get(i), Some(b'\\' | b'/'));
    if sep(0) && sep(1) {
        let first8: String = p.chars().take(8).map(|c| if c == '/' { '\\' } else { c.to_ascii_uppercase() }).collect();
        let start = if first8 == "\\\\?\\UNC\\" { 8 } else { 2 };
        let Some(index) = (start..b.len()).find(|&i| sep(i)) else { return (p, "") };
        let Some(index2) = (index + 1..b.len()).find(|&i| sep(i)) else { return (p, "") };
        return (&p[..index2], &p[index2..]);
    }
    let second = p.char_indices().nth(1).unwrap();
    if second.1 == ':' {
        let e = second.0 + 1;
        return (&p[..e], &p[e..]);
    }
    ("", p)
}

/// `ntpath.normpath` as this machine's Python 3.11 runs it: the C `_Py_normpath` on Windows, else ntpath's own.
pub fn nt_normpath(path: &str) -> String {
    if cfg!(windows) { nt_normpath_c(path) } else { nt_normpath_py(path) }
}

/// ntpath.py's `normpath` (3.11.17), what Python uses where `nt._path_normpath` is missing.
pub fn nt_normpath_py(path: &str) -> String {
    let path = path.replace('/', "\\");
    let (prefix, rest) = nt_splitdrive(&path);
    let mut prefix = prefix.to_owned();
    let mut rest = rest;
    if rest.starts_with('\\') {
        prefix.push('\\');
        rest = rest.trim_start_matches('\\');
    }
    let mut comps: Vec<&str> = rest.split('\\').collect();
    let mut i = 0;
    while i < comps.len() {
        if comps[i].is_empty() || comps[i] == "." {
            comps.remove(i);
        } else if comps[i] == ".." {
            if i > 0 && comps[i - 1] != ".." {
                comps.drain(i - 1..=i);
                i -= 1;
            } else if i == 0 && prefix.ends_with('\\') {
                comps.remove(i);
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if prefix.is_empty() && comps.is_empty() {
        comps.push(".");
    }
    prefix + &comps.join("\\")
}

/// `nt._path_normpath` (CPython 3.11.17's `_Py_normpath_and_size` built for Windows, then `or "."`), step by step
/// on the same in-place buffer.
pub fn nt_normpath_c(path: &str) -> String {
    let mut b: Vec<char> = path.chars().collect();
    let end = b.len();
    if end == 0 {
        return ".".into();
    }
    b.push('\0');
    let at = |b: &[char], i: usize| b.get(i).copied().unwrap_or('\0');
    let is_sep = |c: char| c == '\\' || c == '/';
    let sep_or_end = |b: &[char], i: usize| i >= end || is_sep(at(b, i));
    let (mut start, mut p1, mut p2, mut min, mut last) = (0usize, 0usize, 0usize, 0usize, '\0');
    if b[0] == '.' && is_sep(at(&b, 1)) {
        start = 2;
        while is_sep(at(&b, start)) && start < end {
            start += 1;
        }
        (p1, p2, min, last) = (start, start, start, '\\');
    } else if b[0] != '\0' && at(&b, 1) == ':' {
        p1 = 2;
        p2 = 2;
        min = 2;
        last = ':';
    } else if is_sep(b[0]) && is_sep(at(&b, 1)) {
        let mut seps = 2;
        b[0] = '\\';
        b[1] = '\\';
        (p1, p2) = (2, 2);
        while p1 < end && seps > 0 {
            last = if is_sep(b[p1]) { seps -= 1; '\\' } else { b[p1] };
            b[p2] = last;
            p2 += 1;
            p1 += 1;
        }
        min = p2 - 1;
    }
    while p1 < end {
        let c = if b[p1] == '/' { '\\' } else { b[p1] };
        if last == '\\' && c == '.' {
            let s1 = sep_or_end(&b, p1 + 1);
            let s2 = !s1 && sep_or_end(&b, p1 + 2);
            if s2 && at(&b, p1 + 1) == '.' {
                let mut p3 = p2;
                while p3 != min {
                    p3 -= 1;
                    if b[p3] != '\\' {
                        break;
                    }
                }
                while p3 != min && b[p3 - 1] != '\\' {
                    p3 -= 1;
                }
                if p2 == min || (b[p3] == '.' && at(&b, p3 + 1) == '.' && is_sep(at(&b, p3 + 2))) {
                    b[p2] = '.';
                    b[p2 + 1] = '.';
                    p2 += 2;
                    last = '.';
                } else if b[p3] == '\\' {
                    p2 = p3 + 1;
                } else {
                    p2 = p3;
                }
                p1 += 1;
            } else if !s1 {
                b[p2] = c;
                p2 += 1;
                last = c;
            }
        } else if !(last == '\\' && c == '\\') {
            b[p2] = c;
            p2 += 1;
            last = c;
        }
        p1 += 1;
    }
    let len = if p2 != min {
        let mut q = p2;
        loop {
            q -= 1;
            if q == min || b[q] != '\\' {
                break;
            }
        }
        q + 1 - start
    } else {
        min - start
    };
    let out: String = b[start..start + len].iter().collect();
    if out.is_empty() { ".".into() } else { out }
}

/// `ntpath.isabs` (3.11): a root, or a drive and a root, in the first three characters.
pub fn nt_isabs(s: &str) -> bool {
    let c: Vec<char> = s.chars().take(3).map(|c| if c == '/' { '\\' } else { c }).collect();
    c.first() == Some(&'\\') || (c.get(1) == Some(&':') && c.get(2) == Some(&'\\'))
}

/// `ntpath.join(path, *paths)` (3.11.17).
pub fn nt_join(path: &str, paths: &[&str]) -> String {
    let seps = |c: Option<char>| matches!(c, Some('\\' | '/'));
    let (d, p) = nt_splitdrive(path);
    let (mut rd, mut rp) = (d.to_owned(), p.to_owned());
    for q in paths {
        let (pd, pp) = nt_splitdrive(q);
        if seps(pp.chars().next()) {
            if !pd.is_empty() || rd.is_empty() {
                rd = pd.to_owned();
            }
            rp = pp.to_owned();
            continue;
        } else if !pd.is_empty() && pd != rd {
            if crate::py::lower(pd) != crate::py::lower(&rd) {
                rd = pd.to_owned();
                rp = pp.to_owned();
                continue;
            }
            rd = pd.to_owned();
        }
        if !rp.is_empty() && !seps(rp.chars().last()) {
            rp.push('\\');
        }
        rp.push_str(pp);
    }
    if !rp.is_empty() && !seps(rp.chars().next()) && !rd.is_empty() && !rd.ends_with(':') {
        return format!("{rd}\\{rp}");
    }
    rd + &rp
}

/// `posixpath.normpath`.
pub fn posix_normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let initial = if path.starts_with("//") && !path.starts_with("///") { 2 } else if path.starts_with('/') { 1 } else { 0 };
    let mut comps: Vec<&str> = Vec::new();
    for c in path.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (initial == 0 && comps.is_empty()) || comps.last() == Some(&"..") {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let out = "/".repeat(initial) + &comps.join("/");
    if out.is_empty() { ".".into() } else { out }
}

/// `os.path.normpath` of this OS.
pub fn normpath(path: &str) -> String {
    if cfg!(windows) { nt_normpath(path) } else { posix_normpath(path) }
}

/// `os.path.normcase`: Windows lowers the case and turns "/" into "\\" (on Windows itself through
/// LCMapStringEx's invariant lowercase, as 3.11 does; ntpath's `str.lower` elsewhere); POSIX keeps the path.
pub fn normcase(s: &str, windows: bool) -> String {
    if !windows {
        return s.to_owned();
    }
    let s = s.replace('/', "\\");
    #[cfg(windows)]
    if let Some(l) = win::lcmap_lower(&s) {
        return l;
    }
    crate::py::lower(&s)
}

/// `os.path.join(a, *rest)`.
pub fn os_join(a: &str, rest: &[&str], windows: bool) -> String {
    let mut path = a.to_owned();
    for b in rest {
        if windows {
            // ntpath.join for the plain names used here: a drive or a rooted name starts over
            let (bd, bp) = nt_splitdrive(b);
            if !bd.is_empty() || bp.starts_with(['\\', '/']) {
                path = (*b).to_owned();
                continue;
            }
            if !path.is_empty() && !path.ends_with(['\\', '/']) && !(path.chars().count() == 2 && path.ends_with(':')) {
                path.push('\\');
            }
            path.push_str(b);
        } else if b.starts_with('/') {
            path = (*b).to_owned();
        } else if path.is_empty() || path.ends_with('/') {
            path.push_str(b);
        } else {
            path.push('/');
            path.push_str(b);
        }
    }
    path
}

fn env(k: &str) -> Option<String> {
    std::env::var_os(k).map(|v| v.to_string_lossy().into_owned())
}

/// The home folder as expanduser finds it, or None where Python returns the path unchanged.
fn home(windows: bool) -> Option<String> {
    if windows {
        if let Some(h) = env("USERPROFILE") {
            return Some(h);
        }
        let hp = env("HOMEPATH")?;
        return Some(os_join(&env("HOMEDRIVE").unwrap_or_default(), &[&hp], true));
    }
    env("HOME").or_else(|| pw_dir(None))
}

/// The password database's home folder of a user (None: the current one), or None where pwd raises KeyError.
#[cfg(unix)]
fn pw_dir(name: Option<&std::ffi::CStr>) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: getpwnam/getpwuid return a pointer into libc's static buffer (or null), read before any other call
    unsafe {
        let pw = match name {
            Some(n) => libc::getpwnam(n.as_ptr()),
            None => libc::getpwuid(libc::getuid()),
        };
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return None;
        }
        let d = std::ffi::CStr::from_ptr((*pw).pw_dir);
        // pwd decodes with surrogateescape; a folder that isn't UTF-8 is 15-4b's (lossy here)
        Some(std::ffi::OsStr::from_bytes(d.to_bytes()).to_string_lossy().into_owned())
    }
}

#[cfg(not(unix))]
fn pw_dir(_name: Option<&std::ffi::CStr>) -> Option<String> {
    None
}

/// ntpath.split.
fn nt_split(p: &str) -> (String, String) {
    let (d, p) = nt_splitdrive(p);
    let i = p.char_indices().rev().find(|&(_, c)| is_sep(c, true)).map_or(0, |(i, c)| i + c.len_utf8());
    let (head, tail) = (&p[..i], &p[i..]);
    let h = head.trim_end_matches(|c| is_sep(c, true));
    (format!("{d}{}", if h.is_empty() { head } else { h }), tail.to_owned())
}

/// `os.path.expanduser` (Python 3.11's posixpath / ntpath).
pub fn expanduser(path: &str, windows: bool) -> Result<String> {
    if !path.starts_with('~') {
        return Ok(path.to_owned());
    }
    let i = path.char_indices().skip(1).find(|&(_, c)| is_sep(c, windows)).map_or(path.len(), |x| x.0);
    if windows {
        let Some(mut h) = home(true) else { return Ok(path.to_owned()) };
        if i != 1 {
            let target = &path[1..i];
            let current = env("USERNAME");
            if current.as_deref() != Some(target) {
                let (dir, base) = nt_split(&h);
                if current.as_deref() != Some(base.as_str()) {
                    return Ok(path.to_owned());
                }
                h = os_join(&dir, &[target], true);
            }
        }
        return Ok(h + &path[i..]);
    }
    let h = if i == 1 {
        home(false)
    } else {
        let name = std::ffi::CString::new(&path[1..i]).map_err(|_| Error::Unsupported("ValueError: embedded null byte".into()))?;
        pw_dir(Some(&name))
    };
    let Some(h) = h else { return Ok(path.to_owned()) };
    let h = h.trim_end_matches('/');
    let out = format!("{h}{}", &path[i..]);
    Ok(if out.is_empty() { "/".into() } else { out })
}

/// `Path.home()` (Path("~").expanduser(): RuntimeError when no home is found).
pub fn path_home(windows: bool) -> Result<String> {
    let h = expanduser("~", windows)?;
    if h.starts_with('~') {
        return Err(Error::Unsupported("RuntimeError: Could not determine home directory.".into()));
    }
    path_str(&h, windows)
}

/// The errors pathlib's `exists` / `is_file` / `is_dir` take for "no" (3.11 `_ignore_error`); other errors are
/// raised, as Python does (a folder it may not look in).
fn ignored(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::InvalidInput {
        return true; // an embedded NUL: ValueError, also "no"
    }
    match e.raw_os_error() {
        Some(c) => {
            if cfg!(windows) {
                matches!(c, 2 | 3 | 21 | 123 | 1921) // ERROR_FILE/PATH_NOT_FOUND, NOT_READY, INVALID_NAME, CANT_RESOLVE_FILENAME
            } else {
                c == libc::ENOENT || c == libc::ENOTDIR || c == libc::EBADF || c == libc::ELOOP
            }
        }
        None => e.kind() == io::ErrorKind::NotFound,
    }
}

fn stat_test(p: &str, f: impl Fn(&std::fs::Metadata) -> bool) -> Result<bool> {
    if p.contains('\0') {
        return Ok(false);
    }
    match std::fs::metadata(p) {
        Ok(m) => Ok(f(&m)),
        Err(e) if ignored(&e) => Ok(false),
        Err(e) => Err(Error::Io(e)),
    }
}

/// `Path(p).is_file()` / `.is_dir()` of a name that may not be UTF-8 (`dir`: is_dir).
pub fn os_is(p: &std::ffi::OsStr, dir: bool) -> Result<bool> {
    if p.as_encoded_bytes().contains(&0) {
        return Ok(false);
    }
    match std::fs::metadata(p) {
        Ok(m) => Ok(if dir { m.is_dir() } else { m.is_file() }),
        Err(e) if ignored(&e) => Ok(false),
        Err(e) => Err(Error::Io(e)),
    }
}

/// os.path.join(a, b) of names that may not be UTF-8 (POSIX: a Windows name is always text).
pub fn os_join_os(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> std::ffi::OsString {
    let (x, y) = (a.as_encoded_bytes(), b.as_encoded_bytes());
    if let (Ok(x), Ok(y)) = (std::str::from_utf8(x), std::str::from_utf8(y)) {
        return os_join(x, &[y], cfg!(windows)).into();
    }
    let mut out = if y.starts_with(b"/") { Vec::new() } else { x.to_vec() };
    if !out.is_empty() && !out.ends_with(b"/") {
        out.push(b'/');
    }
    out.extend_from_slice(y);
    os(out)
}

/// `Path(p).exists()`.
pub fn exists(p: &str) -> Result<bool> {
    stat_test(p, |_| true)
}

/// `Path(p).is_file()`.
pub fn is_file(p: &str) -> Result<bool> {
    stat_test(p, |m| m.is_file())
}

/// `Path(p).is_dir()`.
pub fn is_dir(p: &str) -> Result<bool> {
    stat_test(p, |m| m.is_dir())
}

/// `os.path.exists` / `isdir`: every error is "no".
pub fn os_exists(p: &str) -> bool {
    !p.contains('\0') && std::fs::metadata(p).is_ok()
}

/// `os.path.lexists`.
pub fn lexists(p: &str) -> bool {
    !p.contains('\0') && std::fs::symlink_metadata(p).is_ok()
}

/// `posixpath.realpath(p)` (not strict): each name looked up with lstat, links followed, the case as given. A
/// result that isn't UTF-8 (a link's target, the working folder): the name isn't UTF-8 message.
pub fn posix_realpath(p: &str) -> Result<String> {
    let b = realpath_bytes(p.as_bytes())?;
    String::from_utf8(b).or_else(|e| not_utf8(&os(e.into_bytes())))
}

#[cfg(unix)]
pub fn os(b: Vec<u8>) -> std::ffi::OsString {
    std::os::unix::ffi::OsStringExt::from_vec(b)
}

#[cfg(not(unix))]
pub fn os(b: Vec<u8>) -> std::ffi::OsString {
    String::from_utf8_lossy(&b).into_owned().into()
}

/// [`posix_realpath`] on bytes, as Python's runs on names with surrogates (os.fsdecode's surrogateescape): a link's
/// target or the working folder that isn't UTF-8 is carried on.
pub fn realpath_bytes(p: &[u8]) -> Result<Vec<u8>> {
    fn split(p: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let i = p.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
        let (head, tail) = (&p[..i], &p[i..]);
        let head = if !head.is_empty() && head.iter().any(|&c| c != b'/') {
            &head[..head.iter().rposition(|&c| c != b'/').map_or(0, |k| k + 1)]
        } else {
            head
        };
        (head.to_vec(), tail.to_vec())
    }
    fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
        if b.starts_with(b"/") {
            return b.to_vec();
        }
        let mut out = a.to_vec();
        if !out.is_empty() && !out.ends_with(b"/") {
            out.push(b'/');
        }
        out.extend_from_slice(b);
        out
    }
    fn link_meta(p: &[u8]) -> Option<std::fs::Metadata> {
        std::fs::symlink_metadata(os(p.to_vec())).ok()
    }
    fn join_real(mut path: Vec<u8>, rest: &[u8], seen: &mut std::collections::HashMap<Vec<u8>, Option<Vec<u8>>>)
        -> Result<(Vec<u8>, bool)> {
        let mut rest = rest.to_vec();
        if rest.starts_with(b"/") {
            rest.remove(0);
            path = b"/".to_vec();
        }
        while !rest.is_empty() {
            let (name, r) = match rest.iter().position(|&c| c == b'/') {
                Some(k) => (rest[..k].to_vec(), rest[k + 1..].to_vec()),
                None => (rest.clone(), Vec::new()),
            };
            rest = r;
            if name.is_empty() || name == b"." {
                continue;
            }
            if name == b".." {
                if !path.is_empty() {
                    let (h, n) = split(&path);
                    path = if n == b".." { join(&join(&h, b".."), b"..") } else { h };
                } else {
                    path = b"..".to_vec();
                }
                continue;
            }
            let newpath = join(&path, &name);
            let is_link = link_meta(&newpath).map(|m| m.file_type().is_symlink()).unwrap_or(false);
            if !is_link {
                path = newpath;
                continue;
            }
            if let Some(v) = seen.get(&newpath) {
                match v {
                    Some(v) => {
                        path = v.clone();
                        continue;
                    }
                    None => return Ok((join(&newpath, &rest), false)),
                }
            }
            seen.insert(newpath.clone(), None);
            let target = std::fs::read_link(os(newpath.clone())).map_err(Error::Io)?;
            let (np, ok) = join_real(path, target.as_os_str().as_encoded_bytes(), seen)?;
            if !ok {
                return Ok((join(&np, &rest), false));
            }
            path = np;
            seen.insert(newpath, Some(path.clone()));
        }
        Ok((path, true))
    }
    let (path, _) = join_real(Vec::new(), p, &mut Default::default())?;
    let abs = if path.starts_with(b"/") {
        path
    } else {
        let cwd = std::env::current_dir().map_err(Error::Io)?;
        join(cwd.as_os_str().as_encoded_bytes(), &path)
    };
    Ok(normpath_bytes(&abs))
}

/// `posixpath.normpath` on bytes.
fn normpath_bytes(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return b".".to_vec();
    }
    let initial = if path.starts_with(b"//") && !path.starts_with(b"///") { 2 } else if path.starts_with(b"/") { 1 } else { 0 };
    let mut comps: Vec<&[u8]> = Vec::new();
    for c in path.split(|&c| c == b'/') {
        if c.is_empty() || c == b"." {
            continue;
        }
        if c != b".." || (initial == 0 && comps.is_empty()) || comps.last() == Some(&&b".."[..]) {
            comps.push(c);
        } else if !comps.is_empty() {
            comps.pop();
        }
    }
    let mut out = vec![b'/'; initial];
    out.extend_from_slice(&comps.join(&b'/'));
    if out.is_empty() { b".".to_vec() } else { out }
}

/// `str(Path(p).resolve())`.
pub fn resolve(p: &str) -> Result<String> {
    #[cfg(windows)]
    {
        let s = nt_realpath(p, &win::Real)?;
        let out = path_str(&s, true)?;
        // pathlib's stat afterwards: only a link loop raises (RuntimeError)
        if let Err(e) = std::fs::metadata(&out) {
            if e.raw_os_error() == Some(1921) {
                return Err(Error::Py(format!("RuntimeError: Symlink loop from {}", tags::util::py_repr_str(&out))));
            }
        }
        return Ok(out);
    }
    #[cfg(not(windows))]
    path_str(&posix_realpath(p)?, false)
}

/// `Path(p).resolve()` for a path that exists, as a PathBuf. On Windows pathlib's own (`resolve` above): std's
/// canonicalize gives the verbatim `\\?\C:\…`, which Python never shows, so a backup's "source" or a cache key
/// differed from Python's. Elsewhere std's canonicalize (realpath(3)). None where it can't (a missing path on POSIX, a
/// name that isn't UTF-8 on Windows).
pub fn canonical(p: &std::path::Path) -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    return p.to_str().and_then(|s| resolve(s).ok()).map(std::path::PathBuf::from).filter(|r| r.exists());
    #[cfg(not(windows))]
    p.canonicalize().ok()
}

/// `os.path.realpath(p)` (not strict) of this OS.
pub fn realpath(p: &str) -> Result<String> {
    #[cfg(windows)]
    return nt_realpath(p, &win::Real);
    #[cfg(not(windows))]
    posix_realpath(p)
}

/// `os.path.islink(p)`: on Windows only a symbolic link (reparse tag SYMLINK), not a junction, as 3.11's lstat says.
pub fn islink(p: &std::ffi::OsStr) -> bool {
    #[cfg(windows)]
    return win::reparse_tag(p) == Some(win::TAG_SYMLINK);
    #[cfg(not(windows))]
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// os.walk's `entry.is_dir()` (scandir's DirEntry, following a link): on Windows the listing's directory attribute,
/// looked through only for a symbolic link (a junction is a folder even when its target is gone).
pub fn entry_is_dir(e: &std::fs::DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let Ok(m) = e.metadata() else { return false };
        if m.file_attributes() & 0x400 != 0 && win::reparse_tag(e.path().as_os_str()) == Some(win::TAG_SYMLINK) {
            return std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
        }
        m.file_attributes() & 0x10 != 0
    }
    #[cfg(not(windows))]
    std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir())
}

/// What `ntpath.realpath` asks Windows (tests fake it).
pub trait NtFs {
    /// `nt._getfinalpathname`: Err(Some(winerror)), or Err(None) for its ValueError (a NUL). The outer error: a
    /// name Rust can't carry (a lone surrogate).
    fn final_path(&self, p: &str) -> Result<std::result::Result<String, Option<i32>>>;
    /// `nt.readlink`: (target, whether it's a symlink rather than a junction); Err(None) for "not a symbolic link".
    fn readlink(&self, p: &str) -> Result<std::result::Result<(String, bool), Option<i32>>>;
    fn cwd(&self) -> Result<String>;
}

fn win_err(code: i32, p: &str) -> Error {
    let _ = p;
    Error::Io(io::Error::from_raw_os_error(code))
}

/// ntpath's `_readlink_deep` (3.11.17).
fn nt_readlink_deep(path: &str, fs: &dyn NtFs) -> Result<String> {
    const ALLOWED: [i32; 12] = [1, 2, 3, 5, 21, 32, 50, 67, 87, 4390, 4392, 4393];
    let mut path = path.to_owned();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(normcase(&path, true)) {
        let old = path.clone();
        match fs.readlink(&path)? {
            Ok((t, is_link)) => {
                path = t;
                if !nt_isabs(&path) {
                    if !is_link {
                        path = old;
                        break;
                    }
                    path = nt_normpath(&nt_join(&nt_split(&old).0, &[&path]));
                }
            }
            Err(Some(c)) if ALLOWED.contains(&c) => break,
            Err(Some(c)) => return Err(win_err(c, &path)),
            Err(None) => break,
        }
    }
    Ok(path)
}

/// ntpath's `_getfinalpathname_nonstrict` (3.11.17).
fn nt_final_nonstrict(path: &str, fs: &dyn NtFs) -> Result<String> {
    const ALLOWED: [i32; 15] = [1, 2, 3, 5, 21, 32, 50, 53, 65, 67, 87, 123, 161, 1920, 1921];
    let mut path = path.to_owned();
    let mut tail = String::new();
    while !path.is_empty() {
        match fs.final_path(&path)? {
            Ok(p) => return Ok(if tail.is_empty() { p } else { nt_join(&p, &[&tail]) }),
            Err(Some(c)) if !ALLOWED.contains(&c) => return Err(win_err(c, &path)),
            Err(None) => return Err(Error::Py("ValueError: embedded null character".into())),
            Err(Some(_)) => {}
        }
        match nt_readlink_deep(&path, fs) {
            Ok(new) if new != path => return Ok(if tail.is_empty() { new } else { nt_join(&new, &[&tail]) }),
            Ok(_) | Err(Error::Io(_)) => {}
            Err(e) => return Err(e),
        }
        let (head, name) = nt_split(&path);
        if !head.is_empty() && name.is_empty() {
            return Ok(head + &tail);
        }
        tail = if tail.is_empty() { name } else { nt_join(&name, &[&tail]) };
        path = head;
    }
    Ok(tail)
}

/// `ntpath.realpath(path)` (3.11.17, not strict), the Windows `Path.resolve` before pathlib parses it.
pub fn nt_realpath(path: &str, fs: &dyn NtFs) -> Result<String> {
    const PREFIX: &str = "\\\\?\\";
    let mut path = nt_normpath(path);
    if normcase(&path, true) == normcase("nul", true) {
        return Ok("\\\\.\\NUL".into());
    }
    let had_prefix = path.starts_with(PREFIX);
    if !had_prefix && !nt_isabs(&path) {
        path = nt_join(&fs.cwd()?, &[&path]);
    }
    let mut initial = 0;
    match fs.final_path(&path)? {
        Ok(p) => path = p,
        Err(None) => path = nt_normpath(&path),
        Err(Some(c)) => {
            initial = c;
            path = nt_final_nonstrict(&path, fs)?;
        }
    }
    if !had_prefix && path.starts_with(PREFIX) {
        let spath = match path.strip_prefix("\\\\?\\UNC\\") {
            Some(r) => format!("\\\\{r}"),
            None => path[PREFIX.len()..].to_owned(),
        };
        match fs.final_path(&spath)? {
            Ok(f) if f == path => path = spath,
            Err(Some(c)) if c == initial => path = spath,
            _ => {}
        }
    }
    Ok(path)
}

/// The Windows calls behind `nt._getfinalpathname`, `nt.readlink`, `os.getcwd` and `_winapi.LCMapStringEx`.
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    type Handle = *mut c_void;
    const INVALID: Handle = -1isize as Handle;
    const OPEN_EXISTING: u32 = 3;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00A8;
    pub const TAG_SYMLINK: u32 = 0xA000_000C;
    const TAG_MOUNT_POINT: u32 = 0xA000_0003;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, sa: *mut c_void, disp: u32, flags: u32, t: Handle) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn GetLastError() -> u32;
        fn GetFinalPathNameByHandleW(h: Handle, buf: *mut u16, n: u32, flags: u32) -> u32;
        fn DeviceIoControl(h: Handle, code: u32, inb: *mut c_void, inn: u32, outb: *mut c_void, outn: u32, got: *mut u32,
                           ov: *mut c_void) -> i32;
        fn GetFileInformationByHandleEx(h: Handle, class: u32, info: *mut c_void, n: u32) -> i32;
        fn LCMapStringEx(locale: *const u16, flags: u32, src: *const u16, n: i32, dst: *mut u16, m: i32, v: *mut c_void,
                         r: *mut c_void, h: isize) -> i32;
    }

    /// Python's str of a wide name; a lone surrogate (which Python would carry on with) is the not-UTF-8 message.
    fn text(w: &[u16]) -> super::Result<String> {
        String::from_utf16(w).or_else(|_| super::not_utf8(&std::ffi::OsString::from_wide(w)))
    }

    fn wide(s: &str) -> Option<Vec<u16>> {
        let w: Vec<u16> = std::ffi::OsStr::new(s).encode_wide().collect();
        (!w.contains(&0)).then(|| w.into_iter().chain([0]).collect())
    }

    fn open(p: &str, flags: u32) -> Result<Handle, Option<i32>> {
        let w = wide(p).ok_or(None)?;
        // SAFETY: a NUL-terminated wide name; the handle is closed by the caller
        let h = unsafe { CreateFileW(w.as_ptr(), 0, 0, std::ptr::null_mut(), OPEN_EXISTING, flags, std::ptr::null_mut()) };
        if h == INVALID { Err(Some(unsafe { GetLastError() } as i32)) } else { Ok(h) }
    }

    /// The reparse tag of `p` itself (lstat's), or None when it isn't a reparse point or can't be opened.
    pub fn reparse_tag(p: &std::ffi::OsStr) -> Option<u32> {
        let w: Vec<u16> = p.encode_wide().chain([0]).collect();
        if w[..w.len() - 1].contains(&0) {
            return None;
        }
        // SAFETY: a NUL-terminated wide name; the handle is closed before returning
        unsafe {
            let h = CreateFileW(w.as_ptr(), 0, 0, std::ptr::null_mut(), OPEN_EXISTING, OPEN_REPARSE_POINT | BACKUP_SEMANTICS,
                                std::ptr::null_mut());
            if h == INVALID {
                return None;
            }
            let mut info = [0u32; 2]; // FILE_ATTRIBUTE_TAG_INFO: attributes, tag
            let ok = GetFileInformationByHandleEx(h, 9, info.as_mut_ptr() as *mut c_void, 8);
            CloseHandle(h);
            (ok != 0 && info[0] & 0x400 != 0).then_some(info[1])
        }
    }

    pub struct Real;

    impl super::NtFs for Real {
        fn final_path(&self, p: &str) -> super::Result<Result<String, Option<i32>>> {
            let h = match open(p, BACKUP_SEMANTICS) {
                Ok(h) => h,
                Err(e) => return Ok(Err(e)),
            };
            let mut buf = vec![0u16; 512];
            // SAFETY: buf holds buf.len() wide chars; a bigger need is retried with that size
            let r = loop {
                let n = unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
                if n == 0 {
                    break Err(Some(unsafe { GetLastError() } as i32));
                }
                if n < buf.len() {
                    break Ok(buf[..n].to_vec());
                }
                buf = vec![0u16; n + 1];
            };
            unsafe { CloseHandle(h) };
            match r {
                Ok(w) => Ok(Ok(text(&w)?)),
                Err(e) => Ok(Err(e)),
            }
        }

        fn readlink(&self, p: &str) -> super::Result<Result<(String, bool), Option<i32>>> {
            let h = match open(p, OPEN_REPARSE_POINT | BACKUP_SEMANTICS) {
                Ok(h) => h,
                Err(e) => return Ok(Err(e)),
            };
            let mut buf = vec![0u8; 16 * 1024];
            let mut got = 0u32;
            // SAFETY: buf is the documented maximum reparse buffer size
            let ok = unsafe {
                DeviceIoControl(h, FSCTL_GET_REPARSE_POINT, std::ptr::null_mut(), 0, buf.as_mut_ptr() as *mut c_void,
                                buf.len() as u32, &mut got, std::ptr::null_mut())
            };
            let err = unsafe { GetLastError() } as i32;
            unsafe { CloseHandle(h) };
            if ok == 0 {
                return Ok(Err(Some(err)));
            }
            let u16_at = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]) as usize;
            let tag = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            let (off, len, base) = match tag {
                TAG_SYMLINK => (u16_at(8), u16_at(10), 20),
                TAG_MOUNT_POINT => (u16_at(8), u16_at(10), 16),
                _ => return Ok(Err(None)),
            };
            let start = (base + off).min(buf.len());
            let bytes = &buf[start..(start + len).min(buf.len())];
            let mut w: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if w.len() > 4 && w[..4] == [92, 63, 63, 92] {
                w[1] = 92; // \??\ → \\?\
            }
            Ok(Ok((text(&w)?, tag == TAG_SYMLINK)))
        }

        fn cwd(&self) -> super::Result<String> {
            let d = std::env::current_dir().map_err(super::Error::Io)?;
            let w: Vec<u16> = d.as_os_str().encode_wide().collect();
            text(&w)
        }
    }

    /// `_winapi.LCMapStringEx(LOCALE_NAME_INVARIANT, LCMAP_LOWERCASE, s)`.
    pub fn lcmap_lower(s: &str) -> Option<String> {
        if s.is_empty() {
            return Some(String::new());
        }
        let src: Vec<u16> = s.encode_utf16().collect();
        let empty = [0u16];
        // SAFETY: the first call asks for the size, the second fills a buffer of it
        unsafe {
            let n = LCMapStringEx(empty.as_ptr(), 0x100, src.as_ptr(), src.len() as i32, std::ptr::null_mut(), 0,
                                  std::ptr::null_mut(), std::ptr::null_mut(), 0);
            if n <= 0 {
                return None;
            }
            let mut dst = vec![0u16; n as usize];
            let m = LCMapStringEx(empty.as_ptr(), 0x100, src.as_ptr(), src.len() as i32, dst.as_mut_ptr(), n,
                                  std::ptr::null_mut(), std::ptr::null_mut(), 0);
            (m > 0).then(|| String::from_utf16_lossy(&dst[..m as usize]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up Windows for ntpath.realpath, the same rule as scripts/probes' Python copy: answers picked by the sum
    /// of the name's code units.
    struct Fake;
    fn sum(p: &str) -> u32 {
        p.encode_utf16().map(u32::from).sum()
    }
    impl NtFs for Fake {
        fn final_path(&self, p: &str) -> Result<std::result::Result<String, Option<i32>>> {
            if p.contains('\0') {
                return Ok(Err(None));
            }
            Ok(match sum(p) % 9 {
                0 | 7 => Ok(format!("\\\\?\\{}", p.to_uppercase())),
                1 => Ok(format!("\\\\?\\UNC\\{}", p.trim_start_matches('\\'))),
                2 | 8 => Err(Some(2)),
                3 => Err(Some(5)),
                4 => Err(Some(1921)),
                5 => Err(Some(3)),
                _ => Err(Some(if p.len() > 12 { 2 } else { 999 })),
            })
        }
        fn readlink(&self, p: &str) -> Result<std::result::Result<(String, bool), Option<i32>>> {
            Ok(match sum(p) % 6 {
                0 => Ok((format!("\\\\?\\C:\\t{}", p.len() % 4), false)),
                1 => Ok((format!("rel{}", p.len() % 3), true)),
                2 => Ok(("..\\up".into(), false)),
                3 => Err(None),
                4 => Err(Some(4390)),
                _ => Err(Some(if p.len() % 2 == 0 { 5 } else { 777 })),
            })
        }
        fn cwd(&self) -> Result<String> {
            Ok("C:\\work\\dir".into())
        }
    }

    /// A made-up Windows with a few files and a symlink: the cases ntpath.realpath is used for.
    struct MapFs;
    impl NtFs for MapFs {
        fn final_path(&self, p: &str) -> Result<std::result::Result<String, Option<i32>>> {
            Ok(match p.to_lowercase().as_str() {
                "c:\\music" => Ok("\\\\?\\C:\\Music".into()),
                "c:\\music\\x.mp3" => Ok("\\\\?\\C:\\Music\\X.mp3".into()),
                "c:\\work" => Ok("\\\\?\\C:\\work".into()),
                "c:\\link" => Err(Some(2)), // dangling
                "\\\\srv\\sh\\a" => Ok("\\\\?\\UNC\\srv\\sh\\a".into()),
                "c:\\" => Ok("\\\\?\\C:\\".into()),
                _ => Err(Some(2)),
            })
        }
        fn readlink(&self, p: &str) -> Result<std::result::Result<(String, bool), Option<i32>>> {
            Ok(if p.eq_ignore_ascii_case("c:\\link") { Ok(("..\\gone".into(), true)) } else { Err(Some(4390)) })
        }
        fn cwd(&self) -> Result<String> {
            Ok("C:\\work".into())
        }
    }

    /// basename, is_relative_to and Path.name of both flavours, as Python 3.11's ntpath / posixpath /
    /// PureWindowsPath / PurePosixPath give them (the page's and the scan's path rules, stage 15-4c's sweep).
    #[test]
    fn name_rules_like_python() {
        for (p, nt, posix) in [("C:\\a\\b.mp3", "b.mp3", "C:\\a\\b.mp3"), ("C:/a/b.mp3", "b.mp3", "b.mp3"),
                               ("C:b.mp3", "b.mp3", "C:b.mp3"), ("C:", "", "C:"), ("\\\\srv\\share", "", "\\\\srv\\share"),
                               ("\\\\srv\\share\\x.wav", "x.wav", "\\\\srv\\share\\x.wav"), ("a/b/", "", ""), ("/a/b", "b", "b"),
                               ("x", "x", "x")] {
            assert_eq!((basename(p, true), basename(p, false)), (nt, posix), "{p}");
        }
        let smp = "C:\\Users\\X\\Music\\rekordbox\\Sampler";
        for (p, d, nt, posix) in [("C:\\Users\\X\\Music\\rekordbox\\Sampler\\a.wav", "C:\\Users\\x\\music\\Rekordbox\\Sampler", true, false),
                                  ("C:/Users/X/Music/rekordbox/Sampler/a.wav", smp, true, false),
                                  ("D:\\Users\\X\\Music\\rekordbox\\Sampler\\a.wav", smp, false, false),
                                  ("C:\\Users\\X\\Music\\rekordbox\\SamplerX\\a.wav", smp, false, false),
                                  ("\\a\\b", "C:\\a", false, false), ("C:a\\b", "C:", true, false), ("C:\\a", "C:", true, false),
                                  ("a\\b", "", true, true), ("C:a", "", false, true), ("\\a", "", false, true),
                                  ("/a/./b", "/a", true, true), ("//a/b", "/a", false, false)] {
            assert_eq!((is_relative_to(p, d, true), is_relative_to(p, d, false)), (nt, posix), "{p} {d}");
        }
        for (p, n) in [("C:\\x\\y.mp3", "y.mp3"), ("C:x", "x"), ("C:\\", ""), ("\\\\srv\\share\\", ""),
                       ("\\\\srv\\share\\a\\.", "a"), ("a/./", "a"), ("\\\\?\\C:\\m\\t.wav", "t.wav")] {
            assert_eq!(name(p, true).unwrap(), n, "{p}");
        }
        // write::path_name is this system's Path.name, always a slice of the path
        for p in ["/a/b/c.wav", "a/", "a/./", "/", "", "C:\\x\\y.mp3", "C:x", "\\\\srv\\share\\a\\."] {
            assert_eq!(crate::write::path_name(p), name(p, WIN).unwrap(), "{p}");
        }
    }

    #[test]
    fn canonical_as_python_resolves() {
        let d = std::env::temp_dir().join(format!("pathpy-canonical-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        let got = super::canonical(&d.join("a").join("..").join("a")).unwrap();
        let s = got.to_string_lossy().into_owned();
        assert!(!s.starts_with(r"\\?\"), "{s}"); // Python's resolve never shows the verbatim prefix
        assert!(s.ends_with(&format!("pathpy-canonical-{}{}a", std::process::id(), std::path::MAIN_SEPARATOR)), "{s}");
        assert_eq!(super::canonical(&d.join("missing")).is_none(), true);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nt_realpath_like_python() {
        let r = |p: &str| nt_realpath(p, &MapFs).unwrap();
        assert_eq!(r("c:/music/./x.mp3"), "C:\\Music\\X.mp3"); // the disk's case, the \\?\ taken off
        assert_eq!(r("C:\\Music\\new\\y.mp3"), "C:\\Music\\new\\y.mp3"); // missing: the part that's there, then the rest
        assert_eq!(r("x.mp3"), "C:\\work\\x.mp3");
        assert_eq!(r("\\\\srv\\sh\\a"), "\\\\srv\\sh\\a");
        assert_eq!(r("C:\\link\\t"), "C:\\gone\\t"); // a dangling link followed by hand
        assert_eq!(r("nul"), "\\\\.\\NUL");
        assert_eq!(r("\\\\?\\C:\\Music"), "\\\\?\\C:\\Music"); // asked with the prefix: kept
    }

    #[test]
    fn nt_rules_like_python_3_11_17() {
        // ntpath.splitdrive (3.11.17)
        assert_eq!(nt_splitdrive("\\\\server"), ("\\\\server", ""));
        assert_eq!(nt_splitdrive("\\\\a\\\\b"), ("\\\\a\\", "\\b"));
        assert_eq!(nt_splitdrive("//?/UNC/srv/share/x"), ("//?/UNC/srv/share", "/x"));
        assert_eq!(nt_splitdrive("C:"), ("C:", ""));
        // str(PureWindowsPath), .parent, .name
        assert_eq!(path_str("\\\\?\\C:\\a", true).unwrap(), "\\\\?\\C:\\a");
        assert_eq!(parent("\\\\?\\UNC\\srv\\sh\\x", true).unwrap(), "\\\\?\\UNC\\srv\\sh\\");
        assert_eq!(parent("\\\\.\\pipe\\x", true).unwrap(), "\\\\.\\pipe\\");
        assert_eq!(path_str("1:\\x", true).unwrap(), "1:\\x");
        assert_eq!(path_str("\\\\a\\\\b", true).unwrap(), "\\a\\b");
        // ntpath.join
        assert_eq!(nt_join("C:\\a", &["c:x"]), "c:\\a\\x");
        assert_eq!(nt_join("\\\\srv\\sh", &["x"]), "\\\\srv\\sh\\x");
        assert_eq!(nt_join("C:", &["x"]), "C:x");
        assert_eq!(nt_join("a", &["D:\\b"]), "D:\\b");
        // nt._path_normpath (the C one Windows' Python uses), checked against CPython's code built here
        let c = |p: &str| nt_normpath_c(p).replace('\\', "/");
        assert_eq!(c("\\\\?\\C:\\a\\..\\b"), "//?/C:/b");
        assert_eq!(c(".\\\\a\\..\\..\\b"), "../b");
        assert_eq!(c("C:..\\a\\.\\"), "C:../a");
        assert_eq!(c("\\\\srv\\sh\\..\\..\\x"), "//srv/sh/x");
        assert_eq!(c("//?/c:/a/./b//"), "//?/c:/a/b");
        assert_eq!(c("a\\b\\..\\..\\.."), "..");
        assert_eq!(c(""), ".");
    }

    /// Run with NT_CASES=<file of inputs, one per line, "\t" between a pair> NT_OUT=<file>: every ntpath / pathlib
    /// answer, for dsp/probes' comparison against Python 3.11.
    #[test]
    #[ignore]
    fn nt_rules_dump() {
        let (Ok(cases), Ok(out)) = (std::env::var("NT_CASES"), std::env::var("NT_OUT")) else { return };
        let text = std::fs::read_to_string(cases).unwrap();
        let mut o = String::new();
        let e = |r: Result<String>| match r {
            Ok(s) => s,
            Err(Error::Io(e)) => format!("ERR{}", e.raw_os_error().unwrap_or(0)),
            Err(e) => format!("ERR {e:?}"),
        };
        for line in text.lines() {
            let (a, b) = line.split_once('\t').unwrap_or((line, "x"));
            let (d, r) = nt_splitdrive(a);
            let (h, t) = nt_split(a);
            // NT_REAL=1 (dsp/check_windows_paths.py on Windows): this machine's realpath, normcase and resolve
            let real = std::env::var("NT_REAL").as_deref() == Ok("1");
            let rp = if real { e(realpath(a)) } else { e(nt_realpath(a, &Fake)) };
            let mut row = vec![d.to_string(), r.to_string(), nt_normpath_py(a), nt_normpath_c(a), nt_join(a, &[b]),
                               nt_isabs(a).to_string(), h, t, e(path_str(a, true)), e(parent(a, true)), e(name(a, true)), rp];
            if real {
                row.extend([normcase(a, true), e(resolve(a))]);
            }
            o += &row.iter().map(|x| x.replace('\\', "/").replace('\n', "\\n").replace('\t', "\\t")).collect::<Vec<_>>().join("\t");
            o.push('\n');
        }
        std::fs::write(out, o).unwrap();
    }

    #[test]
    fn paths() {
        assert_eq!(path_str("a//b/./c/", false).unwrap(), "a/b/c");
        assert_eq!(path_str("//a", false).unwrap(), "//a");
        assert_eq!(path_str("///a", false).unwrap(), "/a");
        assert_eq!(path_str("", false).unwrap(), ".");
        assert_eq!(path_str("a/../b", false).unwrap(), "a/../b");
        assert_eq!(path_str("C:/x//y", true).unwrap(), "C:\\x\\y");
        assert_eq!(path_str("\\\\srv\\share\\x", true).unwrap(), "\\\\srv\\share\\x");
        assert_eq!(parent("/a/b", false).unwrap(), "/a");
        assert_eq!(parent("/", false).unwrap(), "/");
        assert_eq!(parent("b", false).unwrap(), ".");
        assert_eq!(name("/a/b.nml", false).unwrap(), "b.nml");
        assert_eq!(nt_normpath("C:/a/../b\\.\\c"), "C:\\b\\c");
        assert_eq!(nt_normpath("\\\\srv\\sh\\..\\x"), "\\\\srv\\sh\\x");
        assert_eq!(nt_normpath("..\\a"), "..\\a");
        assert_eq!(posix_normpath("/../a//b/../c"), "/a/c");
        assert_eq!(posix_normpath("//a"), "//a");
        assert_eq!(posix_normpath("../.."), "../..");
        assert_eq!(os_join("C:", &["x"], true), "C:x");
        assert_eq!(os_join("/a/", &["b", "c"], false), "/a/b/c");
    }

    /// POSIX only: Windows names are UTF-16, never bytes to escape (`os` there is a lossy stand-in).
    #[cfg(unix)]
    #[test]
    fn surrogateescape_like_python() {
        // os.fsdecode(b"/t/d\xe9/x\xff\xfe.mp3"): each byte that isn't UTF-8 as U+DC00+byte
        let p = os(b"/t/d\xe9/x\xff\xfe.mp3".to_vec());
        assert_eq!(py_show(&p), "/t/d\\udce9/x\\udcff\\udcfe.mp3");
        let k = py_key(&p);
        assert_eq!(k[4], 0xDCE9);
        assert!(py_key(&os(b"\xc3\xa9".to_vec())) < py_key(&os(b"\xe9".to_vec()))); // 'é' < '\udce9'
        assert!(py_key(&os(b"\xe9".to_vec())) < py_key(&os("\u{e000}".as_bytes().to_vec()))); // < U+E000
        // str(p).encode(): Python 3.11's text
        assert_eq!(encode_error(&p).unwrap(), "'utf-8' codec can't encode character '\\udce9' in position 4: surrogates not allowed");
        assert_eq!(encode_error(&os(b"ab\xff\xfe".to_vec())).unwrap(),
                   "'utf-8' codec can't encode characters in position 2-3: surrogates not allowed");
        assert_eq!(encode_error(&os("é".as_bytes().to_vec())), None);
        let Err(Error::Py(m)) = not_utf8::<()>(&p) else { panic!() };
        assert!(m.starts_with("UnicodeEncodeError: 'utf-8' codec can't encode character '\\udce9' in position 4"), "{m}");
        assert!(m.ends_with("(/t/d\\udce9/x\\udcff\\udcfe.mp3: a name that isn't UTF-8; rename it to use it)"), "{m}");
    }

    #[test]
    fn realpath_bytes_as_text() {
        // posixpath.realpath's answers (Python 3.11); a relative one under the working folder
        let cwd = std::env::current_dir().unwrap().to_str().unwrap().to_string();
        for (p, want) in [("/a/b/../c", "/a/c".to_string()), ("/a/./b//", "/a/b".into()), ("//x/y", "/x/y".into()),
                          ("rel/../x", format!("{cwd}/x")), ("/..", "/".into()), ("", cwd.clone())] {
            assert_eq!(String::from_utf8(realpath_bytes(p.as_bytes()).unwrap()).unwrap(), want, "{p}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn link_target_not_utf8() {
        // a link whose target isn't UTF-8 (only Linux makes such names): carried in bytes, a message as text
        let d = std::env::temp_dir().join(format!("djta-pathpy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let real = d.join(os(b"d\xe9".to_vec()));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, d.join("link")).unwrap();
        let link = format!("{}/link", d.to_str().unwrap());
        assert_eq!(realpath_bytes(link.as_bytes()).unwrap(), real.as_os_str().as_encoded_bytes());
        assert_eq!(resolve_os(&link).unwrap(), real.as_os_str());
        let Err(Error::Py(m)) = posix_realpath(&link) else { panic!() };
        assert!(m.contains("d\\udce9: a name that isn't UTF-8"), "{m}");
        assert!(os_is(real.as_os_str(), true).unwrap() && !os_is(real.as_os_str(), false).unwrap());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
