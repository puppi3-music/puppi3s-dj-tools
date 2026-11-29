//! _warnings.py's pure parts (docs/RUST.md stage 13-7): whether to route warnings, and appending one line to the log.

use std::io::Write;
use std::path::Path;

/// `not (sys.warnoptions or os.environ.get("PYTHONWARNINGS"))`.
pub fn route(warnoptions: bool, env: Option<&str>) -> bool {
    !(warnoptions || env.is_some_and(|s| !s.is_empty()))
}

/// mkdir -p the parent, append `line` (UTF-8); any I/O error is swallowed (a read-only logs folder never breaks a run).
pub fn append(target: &Path, line: &str) {
    let _ = (|| -> std::io::Result<()> {
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::OpenOptions::new().append(true).create(true).open(target)?.write_all(line.as_bytes())
    })();
}
