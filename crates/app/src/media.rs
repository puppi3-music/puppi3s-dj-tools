//! The audio side the commands' workers run (docs/RUST.md stage 14-3): analysis.load_audio's decode, mono mix
//! and 44.1 kHz resampling, and keycnn's KeyNet read from starter/keynet.npz. The decoder links FFmpeg, so the
//! binary has it only when built with the `ffmpeg` feature (scripts/dsp-rust-mac.sh); without it these commands
//! are handed to Python.

use crate::host;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use store::pyjson::Json;

/// analysis.AUDIO_EXTS
pub const AUDIO_EXTS: [&str; 9] = [".mp3", ".wav", ".flac", ".aiff", ".aif", ".m4a", ".ogg", ".opus", ".wma"];

/// `f"{type(err).__name__}: {err}"` of what Python raised.
pub type PyErr = String;

/// analysis.resolve_audio(path): (expanded, stripped, symlinks resolved) or Python's error.
/// Path.resolve() (strict=False): symlinks resolved as far as the path exists, the rest appended as given
/// (a missing file under /var reads /private/var/…, as Python says it).
pub fn resolve_lax(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = p.to_path_buf();
    loop {
        if let Some(c) = library::pathpy::canonical(&base) {
            return rest.iter().rev().fold(c, |acc: PathBuf, n: &std::ffi::OsString| acc.join(n));
        }
        match (base.file_name().map(|n| n.to_os_string()), base.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                base = parent.to_path_buf();
            }
            _ => return p.to_path_buf(),
        }
    }
}

pub fn resolve_audio(path: &str) -> Result<PathBuf, PyErr> {
    let s = path.trim().trim_matches('"').trim_matches('\'');
    let p = PathBuf::from(crate::py_path(s.trim()));
    let p = std::path::absolute(&p).unwrap_or(p);
    // Python's resolve() is posixpath.realpath here: links followed, each name spelled as given. canonicalize() is
    // realpath(3), which on macOS spells names as the disk stores them (decomposed accents), so the cache keys of
    // accented files differed from Python's and from every lookup by collection.db's composed path (bugs.md).
    #[cfg(not(windows))]
    let p = match p.to_str().map(library::pathpy::posix_realpath) {
        Some(Ok(r)) => PathBuf::from(r),
        _ => resolve_lax(&p),
    };
    #[cfg(windows)]
    let p = resolve_lax(&p);
    if !p.exists() {
        return Err(format!("FileNotFoundError: No such file: {}", p.display()));
    }
    if p.is_dir() {
        return Err(format!("IsADirectoryError: {} is a folder; use analyze_folder for folders", p.display()));
    }
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
    if !ext.as_deref().is_some_and(|e| AUDIO_EXTS.contains(&e)) {
        let mut all = AUDIO_EXTS.to_vec();
        all.sort();
        return Err(format!("ValueError: {name} is not an audio file this tool reads ({})", all.join(", ")));
    }
    Ok(p)
}

/// load_audio's mono 44.1 kHz signal: decode, MonoMixer, Resample(quality=1) unless the file is at 44.1 kHz.
pub fn mono44(p: &Path) -> Result<Vec<f32>, PyErr> {
    let (mono, sr) = mono_native(p)?;
    to44(mono, sr)
}

/// `analysis.mono_mix(*analysis.decode(p))` and the file's rate: the mono signal at the file's own rate.
#[cfg(feature = "ffmpeg")]
pub fn mono_native(p: &Path) -> Result<(Vec<f32>, f64), PyErr> {
    let d = audio::decode(p).map_err(|e| match e {
        audio::Error::NotFound(s) => format!("FileNotFoundError: {s}"),
        audio::Error::Other(s) => format!("ValueError: {s}"),
    })?;
    let mono: Vec<f32> = if d.channels == 1 {
        d.stereo.as_chunks::<2>().0.iter().map(|c| c[0]).collect()
    } else {
        d.stereo.as_chunks::<2>().0.iter().map(|c| (c[0] + c[1]) * 0.5f32).collect()
    };
    Ok((mono, d.sample_rate as f64))
}

#[cfg(not(feature = "ffmpeg"))]
pub fn mono_native(_p: &Path) -> Result<(Vec<f32>, f64), PyErr> {
    Err("RuntimeError: built without the decoder".into())
}

/// `analysis.resample_medium(mono, sr, 44100)` unless sr is 44100.
pub fn to44(mono: Vec<f32>, sr: f64) -> Result<Vec<f32>, PyErr> {
    if sr == 44100.0 {
        return Ok(mono);
    }
    let mut out = vec![0f32; dsp::resample::max_output_len(mono.len(), sr, 44100.0)];
    let n = dsp::resample::sinc_medium(&mono, &mut out, sr, 44100.0, dsp::resample::Fused { icoeff: false, acc: false })
        .map_err(|e| format!("ValueError: {e}"))?;
    out.truncate(n);
    Ok(out)
}

/// crates/audio's probe for traktor._probe: (sample rate, start_time or the first packet's pts_time).
#[cfg(feature = "ffmpeg")]
pub fn probe_offset(p: &Path, packet: bool) -> Option<(i64, String)> {
    audio::probe_offset(p, packet)
}

#[cfg(not(feature = "ffmpeg"))]
pub fn probe_offset(_p: &Path, _packet: bool) -> Option<(i64, String)> {
    None
}

/// Whether this binary decodes audio itself (the `ffmpeg` feature).
pub const HAS_DECODER: bool = cfg!(feature = "ffmpeg");

// ---- keynet.npz ------------------------------------------------------------------------------------------------

fn u16le(b: &[u8], i: usize) -> usize {
    u16::from_le_bytes([b[i], b[i + 1]]) as usize
}

fn u32le(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize
}

fn u64le(b: &[u8], i: usize) -> usize {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) as usize
}

/// The members of a .npz (a zip file, stored or deflated, zip64 sizes too): {name: bytes}.
pub fn read_zip(b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bad = || "not a zip file this reader knows".to_string();
    let eocd = (0..b.len().saturating_sub(21)).rev().find(|&i| b[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(bad)?;
    let (mut count, mut at) = (u16le(b, eocd + 10), u32le(b, eocd + 16));
    if count == 0xffff || at == 0xffff_ffff {
        // zip64 end of central directory, found through its locator just before
        let loc = eocd.checked_sub(20).filter(|&l| b[l..l + 4] == [0x50, 0x4b, 0x06, 0x07]).ok_or_else(bad)?;
        let z = u64le(b, loc + 8);
        if z + 56 > b.len() || b[z..z + 4] != [0x50, 0x4b, 0x06, 0x06] {
            return Err(bad());
        }
        count = u64le(b, z + 32);
        at = u64le(b, z + 48);
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if at + 46 > b.len() || b[at..at + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(bad());
        }
        let method = u16le(b, at + 10);
        let (mut csize, mut usize_, mut off) = (u32le(b, at + 20), u32le(b, at + 24), u32le(b, at + 42));
        let (nlen, xlen, clen) = (u16le(b, at + 28), u16le(b, at + 30), u16le(b, at + 32));
        let name = String::from_utf8_lossy(&b[at + 46..at + 46 + nlen]).into_owned();
        // zip64 extra field: the sizes and offset that are 0xffffffff, in that order
        let mut x = at + 46 + nlen;
        let xend = x + xlen;
        while x + 4 <= xend {
            let (id, len) = (u16le(b, x), u16le(b, x + 2));
            if id == 1 {
                let mut k = x + 4;
                for v in [&mut usize_, &mut csize, &mut off] {
                    if *v == 0xffff_ffff {
                        *v = u64le(b, k);
                        k += 8;
                    }
                }
            }
            x += 4 + len;
        }
        if off + 30 > b.len() || b[off..off + 4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(bad());
        }
        let data = off + 30 + u16le(b, off + 26) + u16le(b, off + 28);
        let raw = b.get(data..data + csize).ok_or_else(bad)?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(usize_);
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut v).map_err(|e| e.to_string())?;
                v
            }
            m => return Err(format!("{name}: zip compression {m} isn't read")),
        };
        out.push((name, bytes));
        at += 46 + nlen + xlen + clen;
    }
    Ok(out)
}

/// A .npy array of little-endian float32: (shape, values).
pub fn read_npy_f32(b: &[u8]) -> Result<(Vec<usize>, Vec<f32>), String> {
    if b.len() < 10 || &b[..6] != b"\x93NUMPY" {
        return Err("not a .npy array".into());
    }
    let (hlen, start) = if b[6] == 1 { (u16le(b, 8), 10) } else { (u32le(b, 8), 12) };
    let head = std::str::from_utf8(&b[start..start + hlen]).map_err(|e| e.to_string())?;
    if !head.contains("'descr': '<f4'") || !head.contains("'fortran_order': False") {
        return Err(format!("a float32 C-order array is needed, the header says {head}"));
    }
    let shape = head.split("'shape': (").nth(1).and_then(|s| s.split(')').next()).ok_or("no shape")?;
    let shape: Vec<usize> = shape.split(',').map(str::trim).filter(|s| !s.is_empty())
        .map(|s| s.parse::<usize>().map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    let n: usize = shape.iter().product();
    let data = &b[start + hlen..];
    if data.len() != n * 4 {
        return Err("the array's data doesn't fit its shape".into());
    }
    Ok((shape, data.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()))
}

/// keycnn._rust_net(): KeyNet from the package's starter/keynet.npz (conv1..conv9's w, scale, shift).
pub fn keynet() -> Result<&'static features::keycnn::KeyNet, String> {
    static NET: OnceLock<Result<features::keycnn::KeyNet, String>> = OnceLock::new();
    NET.get_or_init(|| {
        let path = host::resources().join("starter").join("keynet.npz");
        let b = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let members = read_zip(&b)?;
        let arr = |n: &str| -> Result<(Vec<usize>, Vec<f32>), String> {
            let (_, v) = members.iter().find(|(m, _)| m == &format!("{n}.npy")).ok_or(format!("keynet.npz has no {n}"))?;
            read_npy_f32(v)
        };
        let mut layers = vec![];
        for i in 1..=9 {
            let (shape, w) = arr(&format!("conv{i}.w"))?;
            layers.push((shape, w, arr(&format!("conv{i}.scale"))?.1, arr(&format!("conv{i}.shift"))?.1));
        }
        features::keycnn::KeyNet::new(layers)
    }).as_ref().map_err(|e| e.clone())
}

/// keycnn.camelot_of(i)
pub fn camelot_of(i: usize) -> String {
    format!("{}{}", i % 12 + 1, if i < 12 { 'A' } else { 'B' })
}

/// keycnn.key_name(i)
pub fn key_name(i: usize) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
    // Camelot 1A = Ab minor, 1B = B major; each step a fifth up (keycnn.CAMELOT_MINOR / CAMELOT_MAJOR)
    let start = if i < 12 { 8 } else { 11 };
    let pc = (start + 7 * (i % 12)) % 12;
    format!("{} {}", NAMES[pc], if i < 12 { "minor" } else { "major" })
}

/// analysis.key_cnn(mono44): cnn_key, cnn_camelot, cnn_confidence (the winner's softmax, 3 places). Audio the
/// Rust net refuses (under 1.8 s) gets the error keycnn's numpy path raised at every such length.
pub fn key_cnn(mono44: &[f32]) -> Result<(String, String, f64), PyErr> {
    let net = keynet().map_err(|e| format!("ValueError: {e}"))?;
    let z = net.logits(mono44).map_err(|_| "ValueError: window shape cannot be larger than input array shape".to_string())?;
    let top = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let probs: Vec<f64> = z.iter().map(|v| (v - top).exp()).collect();
    let sum = analysis::np::pairwise_sum_f64(&probs);
    let i = z.iter().enumerate().fold(0, |best, (k, v)| if *v > z[best] { k } else { best });
    Ok((key_name(i), camelot_of(i), analysis::np::py_round(probs[i] / sum, 3)))
}

/// keys._one(path), the worker's job: {"path", "cnn_key", "cnn_camelot", "cnn_confidence"} or {"path", "error"}.
pub fn keys_one(path: &str) -> Json {
    let r = resolve_audio(path).and_then(|p| mono44(&p)).and_then(|x| key_cnn(&x));
    let mut o = vec![("path".to_string(), Json::Str(path.to_string()))];
    match r {
        Ok((key, cam, conf)) => {
            o.push(("cnn_key".into(), Json::Str(key)));
            o.push(("cnn_camelot".into(), Json::Str(cam)));
            o.push(("cnn_confidence".into(), Json::Float(conf)));
        }
        Err(e) => o.push(("error".into(), Json::Str(e))),
    }
    Json::Object(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file stored with a decomposed name, asked for by its composed one: the path keeps the spelling given (as
    /// Python's resolve() does), so its cache key is the one collection.db's composed path looks up.
    #[cfg(target_os = "macos")]
    #[test]
    fn resolve_audio_keeps_the_spelling_given() {
        let d = std::env::temp_dir().join(format!("djta-nfc-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Ja\u{308}ger.mp3"), b"").unwrap();  // as macOS stores "Jäger"
        let got = resolve_audio(&d.join("J\u{e4}ger.mp3").to_string_lossy()).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(got.file_name().unwrap().to_string_lossy(), "J\u{e4}ger.mp3");
        assert!(got.is_absolute() && !got.starts_with("/var"), "{got:?}");  // /var's link followed, as Python does
    }

    #[test]
    fn key_names_follow_the_camelot_wheel() {
        assert_eq!((key_name(0), camelot_of(0)), ("Ab minor".to_string(), "1A".to_string()));
        assert_eq!((key_name(7), camelot_of(7)), ("A minor".to_string(), "8A".to_string()));
        assert_eq!((key_name(12), camelot_of(12)), ("B major".to_string(), "1B".to_string()));
        assert_eq!((key_name(19), camelot_of(19)), ("C major".to_string(), "8B".to_string()));
    }
}
