//! model_files.py's pure parts (docs/RUST.md stage 13-7): the model tables, which files `download` has to fetch,
//! and `_fetch`'s curl commands. The download itself (curl subprocesses, urllib) stays Python, except Demucs'
//! ONNX file (stage 14-3c-3b): pinned to a GitHub release asset and its sha256, fetched by `demucs_fetch`.

use std::path::Path;

pub const MODEL_BASE: &str = "https://essentia.upf.edu/models";
pub const MOODS: [&str; 5] = ["aggressive", "happy", "party", "relaxed", "sad"];
pub const INSTRUMENT_MODEL: &str = "mtg_jamendo_instrument-discogs-effnet-1";
pub const VOICE_MODEL: &str = "voice_instrumental-discogs-effnet-1";
pub const EXTRA_HEADS: [&str; 2] = ["approachability", "engagement"];

pub type Table = Vec<(String, String)>;

/// MODEL_FILES, MAEST_FILES, MOOD_FILES, INSTRUMENT_FILES, EXTRA_HEAD_FILES in Python's dict order.
pub fn tables() -> [Table; 5] {
    let b = MODEL_BASE;
    let e = |n: &str, u: String| (n.to_string(), u);
    let model = vec![
        e("discogs-effnet-bs64-1.pb", format!("{b}/feature-extractors/discogs-effnet/discogs-effnet-bs64-1.pb")),
        e("genre_discogs400-discogs-effnet-1.pb", format!("{b}/classification-heads/genre_discogs400/genre_discogs400-discogs-effnet-1.pb")),
        e("genre_discogs400-discogs-effnet-1.json", format!("{b}/classification-heads/genre_discogs400/genre_discogs400-discogs-effnet-1.json")),
    ];
    let maest = vec![
        e("discogs-maest-30s-pw-519l-2.pb", format!("{b}/feature-extractors/maest/discogs-maest-30s-pw-519l-2.pb")),
        e("discogs-maest-30s-pw-519l-2.json", format!("{b}/feature-extractors/maest/discogs-maest-30s-pw-519l-2.json")),
    ];
    let mut mood = vec![];
    for m in MOODS {
        for ext in ["pb", "json"] {
            mood.push((format!("mood_{m}-discogs-effnet-1.{ext}"),
                       format!("{b}/classification-heads/mood_{m}/mood_{m}-discogs-effnet-1.{ext}")));
        }
    }
    let mut inst = vec![];
    for (head, name) in [("mtg_jamendo_instrument", INSTRUMENT_MODEL), ("voice_instrumental", VOICE_MODEL)] {
        for ext in ["pb", "json"] {
            inst.push((format!("{name}.{ext}"), format!("{b}/classification-heads/{head}/{name}.{ext}")));
        }
    }
    let mut extra = vec![];
    for h in EXTRA_HEADS {
        for ext in ["pb", "json"] {
            extra.push((format!("{h}_regression-discogs-effnet-1.{ext}"),
                        format!("{b}/classification-heads/{h}/{h}_regression-discogs-effnet-1.{ext}")));
        }
    }
    [model, maest, mood, inst, extra]
}

/// `dest.exists() and dest.stat().st_size > 0` (both follow links).
fn have(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false)
}

/// What `download(folder, maest)` does per file, in its order: ("ok" | "get" | "opt", name, url). "ok" only for the
/// required ones (an optional file already there is silent); "opt" is an optional one to fetch.
pub fn plan(folder: &Path, maest: bool) -> Vec<(&'static str, String, String)> {
    let [model, maest_t, mood, inst, extra] = tables();
    let mut out = vec![];
    let mut req = model;
    if maest {
        req.extend(maest_t);
    }
    for (n, u) in req {
        out.push((if have(&folder.join(&n)) { "ok" } else { "get" }, n, u));
    }
    // {**MOOD_FILES, **INSTRUMENT_FILES, **EXTRA_HEAD_FILES}: later keys win, first position kept
    let mut opt: Table = vec![];
    for (n, u) in mood.into_iter().chain(inst).chain(extra) {
        match opt.iter_mut().find(|(k, _)| *k == n) {
            Some(x) => x.1 = u,
            None => opt.push((n, u)),
        }
    }
    for (n, u) in opt {
        if !have(&folder.join(&n)) {
            out.push(("opt", n, u));
        }
    }
    out
}

/// `_fetch`'s curl attempts: the normal one, then IPv4 only. A transfer slower than 1 KB/s for 30 s is dropped and
/// retried, resuming the `.part` (Python's had no stall limit: a server that connected and then sent nothing hung
/// `setup` for good; docs/notes/bugs.md).
pub fn curl_attempts(curl: &str, tmp: &str, url: &str) -> Vec<Vec<String>> {
    let base: Vec<String> = [curl, "-fL", "--retry", "3", "--retry-delay", "3", "--connect-timeout", "20",
                             "--speed-limit", "1024", "--speed-time", "30", "-C", "-", "-o", tmp, url]
        .iter().map(|s| s.to_string()).collect();
    let mut v4 = vec![base[0].clone(), "-4".to_string()];
    v4.extend(base[1..].iter().cloned());
    vec![base, v4]
}

/// Whether a curl attempt that failed with `code` means its host can't be reached: the name didn't resolve (6), the
/// connection failed (7), or it timed out (28) with nothing new in the `.part`. `setup` then skips that host's other
/// files, which would each wait out the same ~3 minutes of retries (a down essentia.upf.edu hung CI for 50 minutes).
pub fn curl_unreachable(code: Option<i32>, part_grew: bool) -> bool {
    matches!(code, Some(6) | Some(7)) || (code == Some(28) && !part_grew)
}

/// The host part of an `https://host/path` URL.
pub fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Demucs htdemucs as ONNX (dsp/demucs_export.py), for cues' loop parts and `--standalone-separate`: the file in the
/// models folder, the release asset it comes from (a fixed tag) and its sha256.
pub const DEMUCS_FILE: &str = "htdemucs.onnx";
pub const DEMUCS_TAG: &str = "models-demucs-1";
pub const DEMUCS_URL: &str = "https://github.com/puppi3-music/puppi3s-track-analyzer/releases/download/models-demucs-1/htdemucs.onnx";
pub const DEMUCS_SHA256: &str = "c5f0a93e5602ebe965d91a44d473d96f756cc08c1a2e72d4711c528d221c86ce";

/// The file's sha256 as lowercase hex.
pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    use sha2::Digest;
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The Demucs model in `folder` is there and is the pinned file.
pub fn demucs_ok(folder: &Path) -> bool {
    sha256_file(&folder.join(DEMUCS_FILE)).is_ok_and(|h| h == DEMUCS_SHA256)
}

/// Fetches the Demucs model into `folder` (curl, then curl over IPv4, resuming a `.part`), checks its sha256 and only
/// then puts it in place. A file that doesn't match is deleted, so the next try starts over.
pub fn demucs_fetch(folder: &Path, log: &dyn Fn(&str)) -> Result<std::path::PathBuf, String> {
    let dest = folder.join(DEMUCS_FILE);
    if demucs_ok(folder) {
        return Ok(dest);
    }
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let tmp = folder.join(format!("{DEMUCS_FILE}.part"));
    log(&format!("  download  {DEMUCS_FILE} (Demucs, about 175 MB, once)"));
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    for cmd in curl_attempts(curl, &tmp.to_string_lossy(), DEMUCS_URL) {
        let ok = std::process::Command::new(&cmd[0]).args(&cmd[1..]).status().is_ok_and(|s| s.success());
        if !ok || !tmp.is_file() {
            log(&format!("    {} failed, trying another way...", if cmd.iter().any(|a| a == "-4") { "curl -4" } else { "curl" }));
            continue;
        }
        let h = sha256_file(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        if h != DEMUCS_SHA256 {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("the downloaded {DEMUCS_FILE} isn't the expected file (sha256 {h}); deleted, try again"));
        }
        std::fs::rename(&tmp, &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        return Ok(dest);
    }
    Err(format!("couldn't download {DEMUCS_FILE} from {DEMUCS_URL}"))
}

// ---- TensorFlow's library (docs/RUST.md stage 15-5b) ----------------------------------------------------------------

/// The version the models are checked against (analyze.rs's `session`).
pub const TF_VERSION: &str = "2.15.0";
/// The folder in the models folder the library is unpacked into (renamed from `<it>.part` once every file is out).
pub const TF_FOLDER: &str = "tensorflow-2.15.0";

/// How a download is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pack {
    Zip,
    TarGz,
}

/// Where this system's TensorFlow comes from: the file at its original source, pinned by its sha256, and the files
/// taken out of it (path in the download → name in the folder; the first is the library the binary opens).
pub struct TfSource {
    pub url: &'static str,
    pub sha256: &'static str,
    pub mb: u32,
    pub pack: Pack,
    pub files: &'static [(&'static str, &'static str)],
}

/// macOS arm64: the pinned tensorflow-macos wheel from PyPI (uv.lock's file and hash), the same library 1.x loads
/// (Google publishes no C build for it). libtensorflow_cc finds the framework beside it (`@loader_path/` in its rpath).
pub const TF_MACOS_ARM64: TfSource = TfSource {
    url: "https://files.pythonhosted.org/packages/eb/9f/0759e2fea4a3c48f070b64811c2c57036b46353ba87263afc810b8f4188a/tensorflow_macos-2.15.0-cp311-cp311-macosx_12_0_arm64.whl",
    sha256: "6933b6a298bcce3b302fa55c6943a2e2caba44601d0e5d0a86cae248fd90da8f",
    mb: 209,
    pack: Pack::Zip,
    files: &[("tensorflow/libtensorflow_cc.2.dylib", "libtensorflow_cc.2.dylib"),
             ("tensorflow/libtensorflow_framework.2.dylib", "libtensorflow_framework.2.dylib"),
             ("tensorflow_macos-2.15.0.dist-info/LICENSE", "LICENSE")],
};

/// Linux x86_64: Google's C library build of 2.15.0 (114 MB; the tensorflow wheel's libtensorflow_cc is 402 MB
/// zipped). Its emb and deep rows are the wheel's bit for bit (15-5b's probe). The framework keeps its soname, found
/// beside it through the library's `$ORIGIN` runpath.
pub const TF_LINUX_X64: TfSource = TfSource {
    url: "https://storage.googleapis.com/tensorflow/libtensorflow/libtensorflow-cpu-linux-x86_64-2.15.0.tar.gz",
    sha256: "f0fd1eb5db9e4e0603f10aec289574d1decb54f73b675f0ce476fea1f05838c8",
    mb: 114,
    pack: Pack::TarGz,
    files: &[("lib/libtensorflow.so.2.15.0", "libtensorflow.so.2"),
             ("lib/libtensorflow_framework.so.2.15.0", "libtensorflow_framework.so.2"), ("LICENSE", "LICENSE"),
             ("THIRD_PARTY_TF_C_LICENSES", "THIRD_PARTY_TF_C_LICENSES")],
};

/// Windows x64: Google's C library build of 2.15.0 (79 MB; no Python in it, unlike tensorflow-intel's .pyd, which
/// imports python311.dll). Kept only if Windows CI shows the nets groups identical (15-5d). It needs the VC++
/// 2015-2022 runtime (MSVCP140, VCRUNTIME140, VCRUNTIME140_1).
pub const TF_WINDOWS_X64: TfSource = TfSource {
    url: "https://storage.googleapis.com/tensorflow/libtensorflow/libtensorflow-cpu-windows-x86_64-2.15.0.zip",
    sha256: "b0ba631308922083701d8d6b845b6647a264ad2a4a728b026932a93d52532941",
    mb: 79,
    pack: Pack::Zip,
    files: &[("lib/tensorflow.dll", "tensorflow.dll"), ("LICENSE", "LICENSE"),
             ("THIRD_PARTY_TF_C_LICENSES", "THIRD_PARTY_TF_C_LICENSES")],
};

/// This system's TensorFlow download, if it has one (Intel Macs: settled in 15-5d).
pub fn tf_source() -> Option<&'static TfSource> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(&TF_MACOS_ARM64)
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(&TF_LINUX_X64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(&TF_WINDOWS_X64)
    } else {
        None
    }
}

/// The unpacked library in the models folder, if it's there.
pub fn tf_library(models: &Path) -> Option<std::path::PathBuf> {
    let p = models.join(TF_FOLDER).join(tf_source()?.files[0].1);
    p.is_file().then_some(p)
}

#[cfg(test)]
mod demucs_tests {
    use super::*;

    /// test_tools.py's model_download_reports_missing_required_models, as `setup` plans it: required models to
    /// get (a failed one is reported missing), optional ones to try (a failed one skipped); what's there is kept,
    /// and --no-maest leaves MAEST out.
    #[test]
    fn model_download_plan() {
        let d = std::env::temp_dir().join(format!("djta-models-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let [model, maest, mood, ..] = tables();
        let p = plan(&d, true);
        let names = |what: &str, p: &[(&str, String, String)]| p.iter().filter(|x| x.0 == what).map(|x| x.1.clone()).collect::<Vec<_>>();
        let req: Vec<String> = model.iter().chain(&maest).map(|x| x.0.clone()).collect();
        assert_eq!(names("get", &p), req);
        assert!(names("opt", &p).contains(&mood[0].0) && !names("opt", &p).iter().any(|n| req.contains(n)));
        for (n, _) in model.iter().chain(&mood) {
            std::fs::write(d.join(n), b"model").unwrap();
        }
        let p = plan(&d, false);
        assert_eq!(names("ok", &p), model.iter().map(|x| x.0.clone()).collect::<Vec<_>>());
        assert!(names("get", &p).is_empty()); // MAEST left out, the rest there: nothing fetched again
        assert!(!names("opt", &p).contains(&mood[0].0));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// curl's exit codes that mark a host as down for `setup`'s other files, and the host of a URL.
    #[test]
    fn unreachable_host() {
        assert!(curl_unreachable(Some(6), false) && curl_unreachable(Some(7), true));
        assert!(curl_unreachable(Some(28), false) && !curl_unreachable(Some(28), true));  // a stall after data: retry
        assert!(!curl_unreachable(Some(22), false) && !curl_unreachable(None, false));  // HTTP error, killed
        assert_eq!(url_host("https://essentia.upf.edu/models/x.pb"), "essentia.upf.edu");
        assert_eq!(url_host("https://h:8080?q"), "h:8080");
    }

    /// tests/test_smalls_rust.py's plan_order (docs/RUST-tests.md, 15-7e2): with the feature extractor and one mood
    /// head there, the required files left to fetch are the genre head's two, in that order.
    #[test]
    fn plan_order() {
        let d = std::env::temp_dir().join(format!("djta-plan-order-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("discogs-effnet-bs64-1.pb"), b"x").unwrap();
        std::fs::write(d.join("mood_sad-discogs-effnet-1.pb"), b"x").unwrap();
        let gets: Vec<String> = plan(&d, false).into_iter().filter(|x| x.0 == "get").map(|x| x.1).collect();
        assert_eq!(gets, ["genre_discogs400-discogs-effnet-1.pb", "genre_discogs400-discogs-effnet-1.json"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn curl_drops_a_stalled_download() {
        for cmd in curl_attempts("curl", "/t/x.part", "https://x/y.pb") {
            let i = cmd.iter().position(|a| a == "--speed-limit").expect("a stall limit");
            assert_eq!(cmd[i..i + 4], ["--speed-limit", "1024", "--speed-time", "30"]);
            assert!(cmd.iter().any(|a| a == "--retry") && cmd.iter().any(|a| a == "-C"));  // retried, resumed
        }
    }

    #[test]
    fn sha256_known() {
        let d = std::env::temp_dir().join(format!("djta-sha-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a"), b"abc").unwrap();
        assert_eq!(sha256_file(&d.join("a")).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::write(d.join(DEMUCS_FILE), b"not the model").unwrap();
        assert!(!demucs_ok(&d));
        assert!(!demucs_ok(&d.join("nowhere")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
