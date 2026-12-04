//! data/settings.json (docs/RUST.md stage 13-1): the choices made on the page (which DJ app, where its library is),
//! read and written as analysis.py's `app_setting` and `save_app_setting` do: json.loads / json.dumps(indent=2,
//! ensure_ascii=False), written to `settings.json.part` first and moved over the old file.

use crate::pyjson::{self, Json, UNREPRESENTABLE};
use std::io;
use std::path::{Path, PathBuf};

/// Python reads a value `Json` can't hold (an int past i64, a lone surrogate): the caller lets Python do it.
#[derive(Debug)]
pub enum Error {
    Unrepresentable,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// The whole file as json.loads reads it: None where Python's read gives up (missing or unreadable file, not
/// UTF-8, not JSON; a UTF-8 BOM is not JSON to Python either).
fn load(path: &Path) -> Result<Option<Json>, Error> {
    let Ok(bytes) = std::fs::read(path) else { return Ok(None) };
    let Ok(text) = String::from_utf8(bytes) else { return Ok(None) };
    // read_text's universal newlines: "\r" only differs inside a string, where JSON refuses it either way
    match pyjson::loads(&text) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.starts_with(UNREPRESENTABLE) => Err(Error::Unrepresentable),
        Err(_) => Ok(None),
    }
}

/// `app_setting(key)`: the value, or None (Python's default) when the file can't be read or isn't an object.
pub fn get(path: &Path, key: &str) -> Result<Option<Json>, Error> {
    Ok(match load(path)? {
        Some(Json::Object(items)) => items.into_iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    })
}

/// A setting that is a non-empty string (a chosen path, the DJ app). Anything else counts as not chosen: Python
/// crashed on a number or a list there before 13-1 (docs/notes/bugs.md).
pub fn get_str(path: &Path, key: &str) -> Result<Option<String>, Error> {
    Ok(match get(path, key)? {
        Some(Json::Str(s)) if !s.is_empty() => Some(s),
        _ => None,
    })
}

/// `save_app_setting(key, value)`: set (None: remove) one setting, keeping the others in their order.
pub fn save(path: &Path, key: &str, value: Option<Json>) -> Result<(), Error> {
    let mut items = match load(path)? {
        Some(Json::Object(items)) => items,
        _ => Vec::new(),
    };
    match value {
        None => items.retain(|(k, _)| k != key),
        Some(v) => match items.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = v,
            None => items.push((key.to_owned(), v)),
        },
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = pyjson::dumps_indent(&Json::Object(items), false);
    if cfg!(windows) {
        text = text.replace('\n', "\r\n"); // write_text in text mode
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    let tmp: PathBuf = path.with_file_name(name);
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_and_save() {
        let d = std::env::temp_dir().join(format!("settings-test-{}", std::process::id()));
        let p = d.join("sub").join("settings.json");
        assert!(get(&p, "a").unwrap().is_none());
        save(&p, "a", Some(Json::Str("é".into()))).unwrap();
        save(&p, "b", Some(Json::Str("x".into()))).unwrap();
        save(&p, "a", Some(Json::Str("y".into()))).unwrap();
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(std::fs::read_to_string(&p).unwrap(), format!("{{{nl}  \"a\": \"y\",{nl}  \"b\": \"x\"{nl}}}"));
        save(&p, "a", None).unwrap();
        assert_eq!(get_str(&p, "b").unwrap().as_deref(), Some("x"));
        std::fs::write(&p, "[1]").unwrap();
        assert!(get(&p, "b").unwrap().is_none());
        std::fs::write(&p, "{\"b\": 5}").unwrap();
        assert!(get_str(&p, "b").unwrap().is_none());
        std::fs::write(&p, "\u{feff}{\"b\": \"x\"}").unwrap();
        assert!(get(&p, "b").unwrap().is_none());
        std::fs::write(&p, "{\"b\": 123456789012345678901234567890}").unwrap();
        assert!(matches!(get(&p, "b"), Err(Error::Unrepresentable)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
