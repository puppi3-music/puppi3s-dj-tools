//! TensorFlow's library (docs/RUST.md stage 15-5b): where the binary finds it, and the download `setup` (the Setup
//! tab's models step) makes when it finds none. Looked for in this order: `TRACK_ANALYZER_TENSORFLOW` (the file),
//! the models folder's `tensorflow-2.15.0/` (this system's pinned download, library::model_files::tf_source, unpacked
//! there), then the checkout's .venv wheel (until 15-9; `TRACK_ANALYZER_NO_VENV=1` skips it, as an install has none).
//! A child of native.rs.

use super::*;
use library::model_files::{self as mf, Pack, TF_FOLDER, TF_VERSION};
use std::io::Read;

fn models() -> PathBuf {
    host::home().join("models")
}

/// The checkout's .venv wheel's library, unless TRACK_ANALYZER_NO_VENV=1.
fn venv_library() -> Option<PathBuf> {
    if std::env::var_os("TRACK_ANALYZER_NO_VENV").is_some_and(|v| v == "1") {
        return None;
    }
    #[cfg(feature = "tf")]
    return nets::venv_library(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.venv"));
    #[cfg(not(feature = "tf"))]
    None
}

/// The library the binary opens: TRACK_ANALYZER_TENSORFLOW as given (even when it isn't there: loading says so), else
/// the data folder's, else the .venv's; None when there's none.
pub(crate) fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TRACK_ANALYZER_TENSORFLOW") {
        return Some(PathBuf::from(p));
    }
    mf::tf_library(&models()).or_else(venv_library)
}

/// A library is there to open (the Setup tab's "models ready" needs one).
pub(crate) fn found() -> bool {
    find().is_some_and(|p| p.is_file())
}

/// What a model load says when there's none.
pub(crate) fn missing() -> String {
    format!("TensorFlow {TF_VERSION} isn't downloaded yet: run \u{201c}Download the models\u{201d} in the page's Setup tab \
             (or `dj-track-analyzer setup`)")
}

/// For `setup`: when no library is found, this system's pinned download fetched into the models folder (curl, its
/// sha256 checked), its files unpacked into `tensorflow-2.15.0.part/`, which is renamed only once all are out, and the
/// download deleted. Ok(false): there was one already; Err: the reason, nothing half-done left in use.
pub(super) fn ensure(log: &dyn Fn(&str)) -> Result<bool, String> {
    if found() {
        return Ok(false);
    }
    let Some(src) = mf::tf_source() else {
        return Err(format!("there's no TensorFlow {TF_VERSION} download for this system"));
    };
    let folder = models();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let name = src.url.rsplit('/').next().unwrap_or("tensorflow");
    let archive = folder.join(name);
    log(&format!("  download  TensorFlow {TF_VERSION} (about {} MB, once)", src.mb));
    if !mf::sha256_file(&archive).is_ok_and(|h| h == src.sha256) {
        if !super::appcmds::fetch(src.url, &archive) {
            return Err(format!("couldn't download TensorFlow {TF_VERSION} from {}", src.url));
        }
        let h = mf::sha256_file(&archive).map_err(|e| format!("{}: {e}", archive.display()))?;
        if h != src.sha256 {
            let _ = std::fs::remove_file(&archive);
            return Err(format!("the TensorFlow download isn't the expected file (sha256 {h}); deleted, try again"));
        }
    }
    log(&format!("  unpack    {name}"));
    let part = folder.join(format!("{TF_FOLDER}.part"));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let res = unpack(src.pack, src.files, &archive, &part).and_then(|()| {
        let dest = folder.join(TF_FOLDER);
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&part, &dest).map_err(|e| format!("{}: {e}", dest.display()))
    });
    if res.is_err() {
        let _ = std::fs::remove_dir_all(&part);
    }
    res?;
    let _ = std::fs::remove_file(&archive);
    Ok(true)
}

/// The wanted files (path in the archive → name in `into`) taken out of `archive`; every one must be there.
fn unpack(pack: Pack, files: &[(&str, &str)], archive: &Path, into: &Path) -> Result<(), String> {
    let mut left: Vec<&(&str, &str)> = files.iter().collect();
    match pack {
        Pack::Zip => {
            let zip = super::zipread::Zip::open(archive)?;
            for info in &zip.infos {
                if let Some(i) = left.iter().position(|(from, _)| *from == info.filename) {
                    zip.extract_to(info, &into.join(left[i].1))?;
                    left.remove(i);
                }
            }
        }
        Pack::TarGz => {
            let f = std::fs::File::open(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
            tar_each(flate2::read::GzDecoder::new(std::io::BufReader::new(f)), &mut |name: &str, body: &mut dyn Read| {
                match left.iter().position(|(from, _)| *from == name) {
                    Some(i) => {
                        let dest = into.join(left[i].1);
                        let mut out = std::fs::File::create(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
                        std::io::copy(body, &mut out).map_err(|e| format!("{}: {e}", dest.display()))?;
                        left.remove(i);
                        Ok(())
                    }
                    None => Ok(()),
                }
            })?;
        }
    }
    match left.first() {
        None => Ok(()),
        Some((from, _)) => Err(format!("{from} isn't in {}", archive.display())),
    }
}

/// Each regular file of a tar stream (ustar, with GNU long names): `f(name, its body)`, a leading `./` dropped. A
/// body `f` doesn't read is skipped.
fn tar_each(mut r: impl Read, f: &mut dyn FnMut(&str, &mut dyn Read) -> Result<(), String>) -> Result<(), String> {
    let io = |e: std::io::Error| format!("the TensorFlow archive: {e}");
    let mut long: Option<String> = None;
    loop {
        let mut h = [0u8; 512];
        if let Err(e) = r.read_exact(&mut h) {
            return if e.kind() == std::io::ErrorKind::UnexpectedEof { Ok(()) } else { Err(io(e)) };
        }
        if h.iter().all(|&b| b == 0) {
            return Ok(());
        }
        let field = |a: usize, b: usize| {
            let s = &h[a..b];
            String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned()
        };
        let size = u64::from_str_radix(field(124, 136).trim(), 8).map_err(|_| "the TensorFlow archive: a bad tar header".to_string())?;
        let pad = (512 - size % 512) % 512;
        let kind = h[156];
        let mut body = (&mut r).take(size);
        if kind == b'L' {
            let mut n = vec![];
            body.read_to_end(&mut n).map_err(io)?;
            long = Some(String::from_utf8_lossy(&n).trim_end_matches('\0').to_string());
        } else {
            let name = long.take().unwrap_or_else(|| {
                let (prefix, name) = (field(345, 500), field(0, 100));
                if &h[257..262] == b"ustar" && !prefix.is_empty() { format!("{prefix}/{name}") } else { name }
            });
            if kind == b'0' || kind == 0 {
                f(name.strip_prefix("./").unwrap_or(&name), &mut body)?;
            }
            std::io::copy(&mut body, &mut std::io::sink()).map_err(io)?;
        }
        std::io::copy(&mut (&mut r).take(pad), &mut std::io::sink()).map_err(io)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn header(name: &str, size: usize, kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        h[156] = kind;
        h[257..263].copy_from_slice(b"ustar\0");
        h
    }

    fn entry(t: &mut Vec<u8>, name: &str, body: &[u8], kind: u8) {
        t.extend(header(name, body.len(), kind));
        t.extend(body);
        t.extend(vec![0u8; (512 - body.len() % 512) % 512]);
    }

    /// Every system's real download, from a folder of them named as their URLs end (TF_ARCHIVES=<folder>; run with
    /// --ignored): its sha256 the pinned one, every wanted file unpacked whole.
    #[test]
    #[ignore]
    fn real_downloads_unpack() {
        let dir = PathBuf::from(std::env::var("TF_ARCHIVES").expect("TF_ARCHIVES=<folder with the downloads>"));
        for src in [&mf::TF_MACOS_ARM64, &mf::TF_LINUX_X64, &mf::TF_WINDOWS_X64] {
            let a = dir.join(src.url.rsplit('/').next().unwrap());
            assert_eq!(mf::sha256_file(&a).unwrap(), src.sha256, "{}", a.display());
            let out = dir.join(format!("out-{}", src.sha256));
            let _ = std::fs::remove_dir_all(&out);
            std::fs::create_dir_all(&out).unwrap();
            let t = std::time::Instant::now();
            unpack(src.pack, src.files, &a, &out).unwrap();
            for (_, name) in src.files {
                let n = std::fs::metadata(out.join(name)).unwrap().len();
                eprintln!("{:>11} {name}", n);
                assert!(n > 10_000, "{name}");
            }
            eprintln!("unpacked {} in {:.1} s", a.display(), t.elapsed().as_secs_f64());
        }
    }

    #[test]
    fn tar_gz_unpacks_the_wanted_files() {
        let mut t = vec![];
        entry(&mut t, "./lib/", b"", b'5');
        entry(&mut t, "./lib/libtensorflow.so.2", b"", b'2'); // a symlink: skipped
        entry(&mut t, "./lib/libtensorflow.so.2.15.0", &vec![7u8; 1500], b'0');
        let long = format!("./{}/LICENSE", "x".repeat(120));
        entry(&mut t, "././@LongLink", long.as_bytes(), b'L');
        entry(&mut t, "cut", b"apache", b'0');
        t.extend(vec![0u8; 1024]);
        let d = std::env::temp_dir().join(format!("djta-tf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        gz.write_all(&t).unwrap();
        std::fs::write(d.join("a.tgz"), gz.finish().unwrap()).unwrap();
        let lic = format!("{}/LICENSE", "x".repeat(120));
        let files = [("lib/libtensorflow.so.2.15.0", "libtensorflow.so.2"), (lic.as_str(), "LICENSE")];
        unpack(Pack::TarGz, &files, &d.join("a.tgz"), &d).unwrap();
        assert_eq!(std::fs::read(d.join("libtensorflow.so.2")).unwrap(), vec![7u8; 1500]);
        assert_eq!(std::fs::read(d.join("LICENSE")).unwrap(), b"apache");
        let err = unpack(Pack::TarGz, &[("lib/nope", "x")], &d.join("a.tgz"), &d).unwrap_err();
        assert!(err.starts_with("lib/nope isn't in "), "{err}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
