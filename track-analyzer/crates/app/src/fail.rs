//! How the binary words an error (docs/RUST.md stage 15-3): one line, as the last line of the traceback Python
//! printed for the same case ("ValueError: …", "FileNotFoundError: [Errno 2] …", "sqlite3.OperationalError: …"),
//! with no traceback. The CLI prints it and exits 1 (native::run); the page shows it as its JSON error (web::failed).
//! Only a class C case ([`library::GAP`]) still goes to the Python app, until stage 15-4.

use library::traktor::Error;
use std::panic::Location;

/// What an error comes to.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// A case the binary doesn't do yet: the Python app runs the command.
    Gap,
    /// raise SystemExit(msg): msg alone.
    Exit(String),
    /// An exception: its traceback's last line.
    Line(String),
    /// KeyboardInterrupt (Ctrl-C, Stop on the page).
    Interrupted,
}

fn at(l: &Location) -> String {
    format!("{}:{}", l.file().replace('\\', "/"), l.line()) // the same text on Windows
}

/// A stored value of another type or shape (settings.json, collection.db, cache.db, a model, the page's request):
/// the TypeError/KeyError/ValueError Python raised there.
#[track_caller]
pub fn bad_value<T>() -> Result<T, Error> {
    Err(Error::Unsupported(format!("ValueError: a stored value of a type or shape this version doesn't write ({})",
                                   at(Location::caller()))))
}

/// Stored arrays of another length or shape (embeddings, a model's coefficients): numpy's ValueError.
#[track_caller]
pub fn shape<T>() -> Result<T, Error> {
    Err(Error::Unsupported(format!("ValueError: stored arrays of another length or shape ({})", at(Location::caller()))))
}

/// NaN or infinity where Python's code raises on it (sklearn's check_array, int(nan)).
#[track_caller]
pub fn nan<T>() -> Result<T, Error> {
    Err(Error::Unsupported(format!("ValueError: NaN or infinity in stored data ({})", at(Location::caller()))))
}

/// A case argparse's types or a check made earlier keep out: reaching it is a bug.
#[track_caller]
pub fn internal<T>() -> Result<T, Error> {
    Err(Error::Unsupported(internal_line(Location::caller())))
}

fn internal_line(l: &Location) -> String {
    format!("internal error at {}: a case the checks before it keep out (a bug: please report it)", at(l))
}

/// A class C case: the Python app runs the command (stage 15-4 moves these).
pub fn gap<T>(what: &str) -> Result<T, Error> {
    Err(Error::Unsupported(library::gap(what)))
}

/// json.loads(text): the value, or Python's JSONDecodeError ("Expecting ',' delimiter: line 1 column 23 (char 22)").
pub fn loads(text: &str) -> Result<store::pyjson::Json, Error> {
    store::pyjson::loads(text).map_err(|e| Error::Py(format!("json.decoder.JSONDecodeError: {}", crate::web::json_error(text, &e))))
}

/// "Name: text" where Name is an exception's (dotted) type name.
fn has_type(m: &str) -> bool {
    let Some((ty, _)) = m.split_once(": ") else { return false };
    let last = ty.rsplit('.').next().unwrap_or(ty);
    !ty.is_empty() && ty.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        && (last.ends_with("Error") || last.ends_with("Exception") || last.ends_with("Interrupt"))
}

/// An `Unsupported` message as its line: as it is when it names its type, else Python's ValueError.
fn unsupported_line(m: &str) -> String {
    if has_type(m) || m.starts_with("internal error at ") {
        m.to_string()
    } else {
        format!("ValueError: {m}")
    }
}

/// str(OSError) without its filename: "[Errno 2] No such file or directory".
pub fn os_text(e: &std::io::Error) -> String {
    match py_errno(e) {
        Some((n, s)) => format!("[Errno {n}] {s}"),
        None => e.to_string(),
    }
}

/// The errno Python's open() reports for an OS error, with its strerror text. On Windows the C runtime's
/// `_dosmaperr` turns the Windows error code into one (ERROR_PATH_NOT_FOUND: ENOENT, a folder or a file in use:
/// EACCES) and the texts are MSVC's; elsewhere the error is the errno.
pub fn py_errno(e: &std::io::Error) -> Option<(i32, String)> {
    let n = e.raw_os_error()?;
    if cfg!(windows) {
        let no = match n {
            2 | 3 | 15 | 18 | 53 | 67 | 161 | 206 => 2,
            5 | 16 | 19..=36 | 65 | 82 | 83 | 108 | 132 | 158 | 167 => 13,
            80 | 183 => 17,
            4 => 24,
            6 | 114 | 130 => 9,
            7..=9 | 1816 => 12,
            17 => 18,
            89 | 164 | 215 => 11,
            109 => 32,
            112 => 28,
            145 => 41,
            _ => 22,
        };
        let text = match no {
            2 => "No such file or directory",
            13 => "Permission denied",
            17 => "File exists",
            24 => "Too many open files",
            9 => "Bad file descriptor",
            12 => "Not enough space",
            18 => "Improper link",
            11 => "Resource temporarily unavailable",
            32 => "Broken pipe",
            28 => "No space left on device",
            41 => "Directory not empty",
            _ => "Invalid argument",
        };
        return Some((no, text.to_string()));
    }
    let s = e.to_string();
    Some((n, s.strip_suffix(&format!(" (os error {n})")).unwrap_or(&s).to_string()))
}

/// Python's UnicodeDecodeError for bytes whose first bad byte is at `off`.
pub fn decode_line(b: &[u8], off: usize) -> String {
    match library::py::utf8_error(b) {
        Some(m) => format!("UnicodeDecodeError: {m}"),
        None => format!("UnicodeDecodeError: 'utf-8' codec can't decode the file (position {off})"),
    }
}

/// Python's sqlite3 exception for one of rusqlite's.
fn sqlite_line(e: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode as C;
    match e {
        rusqlite::Error::SqliteFailure(f, msg) => {
            let ty = match f.code {
                C::ConstraintViolation => "IntegrityError",
                C::DatabaseCorrupt | C::NotADatabase => "DatabaseError",
                _ => "OperationalError",
            };
            let text = msg.clone().unwrap_or_else(|| f.to_string());
            format!("sqlite3.{ty}: {text}")
        }
        // a statement SQLite can't prepare: "near \"x\": syntax error"
        rusqlite::Error::SqlInputError { msg, .. } => format!("sqlite3.OperationalError: {msg}"),
        _ => format!("sqlite3.InterfaceError: {e}"),
    }
}

/// What `e` comes to.
pub fn said(e: &Error) -> Said {
    match e {
        Error::Unsupported(m) if library::is_gap(m) => Said::Gap,
        Error::Unsupported(m) => Said::Line(unsupported_line(m)),
        Error::Py(m) => match m.strip_prefix("SystemExit: ") {
            Some(msg) => Said::Exit(msg.to_string()),
            // traktor.ConfirmClosed, a SystemExit: its message (web.rs's failed() reads the "why" first)
            None if m.starts_with(crate::tk::CONFIRM) && m.contains('\u{1}') => Said::Exit(m.split_once('\u{1}').map_or("", |x| x.1).to_string()),
            None if library::is_gap(m) => Said::Gap,
            None => Said::Line(m.clone()),
        },
        Error::Io(e) => Said::Line(format!("{}: {}", crate::web::io_type(e), os_text(e))),
        Error::Decode(b, off) => Said::Line(decode_line(b, *off)),
        Error::Xml(m) => Said::Line(format!("xml.etree.ElementTree.ParseError: {m}")),
        Error::Raised(b) => {
            if b.downcast_ref::<crate::native::scanhost::Interrupted>().is_some() {
                Said::Interrupted
            } else if let Some(s) = b.downcast_ref::<rusqlite::Error>() {
                Said::Line(sqlite_line(s))
            } else {
                let m = b.to_string();
                if library::is_gap(&m) {
                    Said::Gap
                } else if has_type(&m) {
                    Said::Line(m)
                } else {
                    Said::Line(format!("RuntimeError: {m}"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(e: Error) -> String {
        match said(&e) {
            Said::Line(l) => l,
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn value() {
        let l = line(bad_value::<()>().unwrap_err());
        assert!(l.starts_with("ValueError: a stored value of a type or shape this version doesn't write (crates/app/src/fail.rs:"), "{l}");
        assert_eq!(line(Error::Unsupported("hgb spec: trees".into())), "ValueError: hgb spec: trees");
        assert_eq!(line(Error::Py("KeyError: 'bpm'".into())), "KeyError: 'bpm'");
        assert_eq!(line(Error::Unsupported("TypeError: 'int' object is not iterable".into())), "TypeError: 'int' object is not iterable");
        assert_eq!(line(loads("{\"classes\": [1]").unwrap_err()),
                   "json.decoder.JSONDecodeError: Expecting ',' delimiter: line 1 column 16 (char 15)");
        assert!(line(nan::<()>().unwrap_err()).starts_with("ValueError: NaN or infinity in stored data ("));
        assert_eq!(said(&Error::Py("SystemExit: Nothing to do".into())), Said::Exit("Nothing to do".into()));
    }

    #[test]
    fn shape_kind() {
        let l = line(shape::<()>().unwrap_err());
        assert!(l.starts_with("ValueError: stored arrays of another length or shape (crates/app/src/fail.rs:"), "{l}");
    }

    #[test]
    fn file() {
        let d = std::env::temp_dir().join("djta-fail-test-missing/x.json");
        let e = std::fs::read(&d).unwrap_err();
        assert_eq!(line(Error::Io(e)), "FileNotFoundError: [Errno 2] No such file or directory");
        assert_eq!(line(Error::Decode(b"ab\xffc".to_vec(), 2)),
                   "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 2: invalid start byte");
        assert_eq!(line(Error::Decode(b"ab\xc3".to_vec(), 2)),
                   "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xc3 in position 2: unexpected end of data");
        assert_eq!(line(Error::Xml("no element found: line 1, column 0".into())),
                   "xml.etree.ElementTree.ParseError: no element found: line 1, column 0");
    }

    #[test]
    fn io() {
        // a folder (no trailing separator: Windows' temp_dir() ends in one, and "…\Temp\" opens as path not found);
        // Windows' open() refuses a folder as access denied
        let d = std::env::temp_dir().join("djta-fail-test-folder");
        std::fs::create_dir_all(&d).unwrap();
        let e = std::fs::read_to_string(&d).unwrap_err();
        let want = if cfg!(windows) { "PermissionError: [Errno 13] Permission denied" } else { "IsADirectoryError: [Errno 21] Is a directory" };
        assert_eq!(line(Error::Io(e)), want);
        let e = std::io::Error::new(std::io::ErrorKind::Other, "pipe closed");
        assert_eq!(line(Error::Io(e)), "OSError: pipe closed");
    }

    #[test]
    fn sqlite() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        let e = c.execute("SELECT * FROM missing", []).unwrap_err();
        assert_eq!(line(Error::Raised(Box::new(e))), "sqlite3.OperationalError: no such table: missing");
        let e = c.execute("SELEC 1", []).unwrap_err();
        assert_eq!(line(Error::Raised(Box::new(e))), "sqlite3.OperationalError: near \"SELEC\": syntax error");
        c.execute_batch("CREATE TABLE t (k TEXT PRIMARY KEY); INSERT INTO t VALUES ('a')").unwrap();
        let e = c.execute("INSERT INTO t VALUES ('a')", []).unwrap_err();
        assert_eq!(line(Error::Raised(Box::new(e))), "sqlite3.IntegrityError: UNIQUE constraint failed: t.k");
        let i: store::BoxError = Box::new(crate::native::scanhost::Interrupted);
        assert_eq!(said(&Error::Raised(i)), Said::Interrupted);
    }

    #[test]
    fn internal_kind() {
        let l = line(internal::<()>().unwrap_err());
        assert!(l.starts_with("internal error at crates/app/src/fail.rs:"), "{l}");
        assert!(l.ends_with("(a bug: please report it)"), "{l}");
    }

    #[test]
    fn gaps_still_go_to_python() {
        assert_eq!(said(&gap::<()>("tempo scan").unwrap_err()), Said::Gap);
        // wrapped in another error's text (a {e:?} of the crate's error)
        assert_eq!(said(&Error::Unsupported(format!("{:?}", Error::Unsupported(library::gap("UTF-16"))))), Said::Gap);
    }
}
