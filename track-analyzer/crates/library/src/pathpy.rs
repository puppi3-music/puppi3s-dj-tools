//! Python 3.11's path rules where finding the library leans on them (docs/RUST.md stage 13-1): `str(Path(s))`,
//! `.parent`, `.name`, `os.path.expanduser`, `posixpath.normpath`, `ntpath.normpath`, `os.path.normcase`,
//! `posixpath.realpath`, `os.path.join`, and the tests `exists` / `is_file` / `is_dir` with pathlib's errors.
//! `windows` picks the flavour, so both are tested on every OS.

use crate::traktor::{Error, Result};
use std::io;
use std::path::Path;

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
    let s = s.replace('/', "\\");
    if s.starts_with("\\\\?\\") || s.starts_with("\\\\.\\") {
        return Err(Error::Unsupported("a \\\\?\\ or \\\\.\\ path".into()));
    }
    let (drive, rest) = nt_splitdrive(&s);
    let root = if rest.starts_with('\\') { "\\" } else if drive.starts_with("\\\\") && !drive.is_empty() { "\\" } else { "" };
    let parts = rest.split('\\').filter(|p| !p.is_empty() && *p != ".").map(str::to_owned).collect();
    Ok((drive.to_owned(), root.to_owned(), parts))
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

/// `ntpath.splitdrive` (3.11).
pub fn nt_splitdrive(p: &str) -> (&str, &str) {
    let c: Vec<(usize, char)> = p.char_indices().collect();
    if c.len() >= 2 {
        let n = |i: usize| c.get(i).map(|x| if x.1 == '/' { '\\' } else { x.1 });
        let at = |i: usize| c.get(i).map_or(p.len(), |x| x.0);
        if n(0) == Some('\\') && n(1) == Some('\\') && n(2) != Some('\\') {
            let Some(index) = (2..c.len()).find(|&i| n(i) == Some('\\')) else { return ("", p) };
            let index2 = (index + 1..c.len()).find(|&i| n(i) == Some('\\'));
            if index2 == Some(index + 1) {
                return ("", p);
            }
            let e = index2.map_or(p.len(), at);
            return (&p[..e], &p[e..]);
        }
        if n(1) == Some(':') {
            return (&p[..at(2)], &p[at(2)..]);
        }
    }
    ("", p)
}

/// `ntpath.normpath` (3.11).
pub fn nt_normpath(path: &str) -> String {
    if path.starts_with("\\\\.\\") || path.starts_with("\\\\?\\") {
        return path.to_owned();
    }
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

/// `os.path.normcase`: Windows lowers the case and turns "/" into "\\"; elsewhere it's the path itself.
pub fn normcase(s: &str, windows: bool) -> String {
    if windows { s.replace('/', "\\").to_lowercase() } else { s.to_owned() }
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

/// The home folder as expanduser finds it ("~user" and a missing HOME, the password database: Python's).
fn home(windows: bool) -> Result<String> {
    if windows {
        if let Some(h) = env("USERPROFILE") {
            return Ok(h);
        }
        let Some(hp) = env("HOMEPATH") else { return Err(Error::Unsupported("no USERPROFILE or HOMEPATH".into())) };
        return Ok(os_join(&env("HOMEDRIVE").unwrap_or_default(), &[&hp], true));
    }
    env("HOME").ok_or_else(|| Error::Unsupported("HOME isn't set".into()))
}

/// `os.path.expanduser`.
pub fn expanduser(path: &str, windows: bool) -> Result<String> {
    if !path.starts_with('~') {
        return Ok(path.to_owned());
    }
    let i = path.char_indices().skip(1).find(|&(_, c)| is_sep(c, windows)).map_or(path.len(), |x| x.0);
    if i != 1 {
        return Err(Error::Unsupported("~user".into()));
    }
    let h = home(windows)?;
    if windows {
        return Ok(h + &path[i..]);
    }
    let h = h.trim_end_matches('/');
    let out = format!("{h}{}", &path[i..]);
    Ok(if out.is_empty() { "/".into() } else { out })
}

/// `Path.home()`.
pub fn path_home(windows: bool) -> Result<String> {
    path_str(&expanduser("~", windows)?, windows)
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

fn posix_split(p: &str) -> (String, String) {
    let i = p.rfind('/').map_or(0, |i| i + 1);
    let (head, tail) = (&p[..i], &p[i..]);
    let head = if !head.is_empty() && head.chars().any(|c| c != '/') { head.trim_end_matches('/') } else { head };
    (head.to_owned(), tail.to_owned())
}

/// `posixpath.realpath(p)` (not strict): each name looked up with lstat, links followed, the case as given.
pub fn posix_realpath(p: &str) -> Result<String> {
    fn join_real(mut path: String, rest: &str, seen: &mut std::collections::HashMap<String, Option<String>>)
        -> Result<(String, bool)> {
        let mut rest = rest.to_owned();
        if rest.starts_with('/') {
            rest.remove(0);
            path = "/".into();
        }
        while !rest.is_empty() {
            let (name, r) = match rest.split_once('/') {
                Some((a, b)) => (a.to_owned(), b.to_owned()),
                None => (rest.clone(), String::new()),
            };
            rest = r;
            if name.is_empty() || name == "." {
                continue;
            }
            if name == ".." {
                if !path.is_empty() {
                    let (h, n) = posix_split(&path);
                    path = if n == ".." { os_join(&h, &["..", ".."], false) } else { h };
                } else {
                    path = "..".into();
                }
                continue;
            }
            let newpath = os_join(&path, &[&name], false);
            let is_link = std::fs::symlink_metadata(&newpath).map(|m| m.file_type().is_symlink()).unwrap_or(false);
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
                    None => return Ok((os_join(&newpath, &[&rest], false), false)),
                }
            }
            seen.insert(newpath.clone(), None);
            let target = std::fs::read_link(&newpath).map_err(Error::Io)?;
            let target = target.to_str().ok_or_else(|| Error::Unsupported("a link that isn't UTF-8".into()))?.to_owned();
            let (np, ok) = join_real(path, &target, seen)?;
            if !ok {
                return Ok((os_join(&np, &[&rest], false), false));
            }
            path = np;
            seen.insert(newpath, Some(path.clone()));
        }
        Ok((path, true))
    }
    let (path, _) = join_real(String::new(), p, &mut Default::default())?;
    let abs = if path.starts_with('/') {
        path
    } else {
        let cwd = std::env::current_dir().map_err(Error::Io)?;
        let cwd = cwd.to_str().ok_or_else(|| Error::Unsupported("a working folder that isn't UTF-8".into()))?;
        os_join(cwd, &[&path], false)
    };
    Ok(posix_normpath(&abs))
}

/// `str(Path(p).resolve())` of a file that is there.
pub fn resolve(p: &str) -> Result<String> {
    if cfg!(windows) {
        let c = std::fs::canonicalize(Path::new(p)).map_err(Error::Io)?;
        let s = c.to_str().ok_or_else(|| Error::Unsupported("not UTF-8".into()))?;
        let s = if let Some(r) = s.strip_prefix("\\\\?\\UNC\\") { format!("\\\\{r}") } else { s.trim_start_matches("\\\\?\\").to_owned() };
        return path_str(&s, true);
    }
    path_str(&posix_realpath(p)?, false)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
