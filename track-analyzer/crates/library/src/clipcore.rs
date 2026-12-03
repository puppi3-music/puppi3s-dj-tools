//! clips.py's and clipdesc.py's parts that need no Python (docs/RUST.md stages 12b-6/7, 14-3d): finding ffmpeg as
//! `shutil.which` does, `Path / name`, text=True's newlines, the movement of ffmpeg's raw frames, preview names, the
//! clip files of a folder, the decode argv and its f32le output, and `Recording.match`. Used by the binary (crates/app's clips.rs;
//! until stage 15-9 also by crates/py, Python's host).

use crate::mixes::{np_sum, round_to};
use crate::py as pyrules;
use realfft::num_complex::Complex;
use realfft::RealFftPlanner;
use std::path::{Path, MAIN_SEPARATOR};

pub const PREVIEW_HEIGHT: i64 = 720;
pub const PREVIEW_BITRATE: &str = "4M";
pub const MOTION_W: usize = 64;
pub const MOTION_H: usize = 36;
pub const MOTION_FPS: i64 = 2;
pub const MATCH_SR: usize = 2000;
pub const VIDEO_EXTS: [&str; 6] = [".avi", ".m4v", ".mkv", ".mov", ".mp4", ".webm"]; // sorted, as the message lists them

/// `Path(dir) / name` as pathlib prints it.
pub fn join(dir: &str, name: &str) -> String {
    if dir == "." {
        name.to_string()
    } else if dir.ends_with(MAIN_SEPARATOR) || dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}{MAIN_SEPARATOR}{name}")
    }
}

fn executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().map(|m| !m.is_dir() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.metadata().map(|m| !m.is_dir()).unwrap_or(false)
    }
}

/// shutil.which over one search path (os.pathsep-separated).
pub fn which_in(name: &str, path: &str) -> Option<String> {
    let sep = if cfg!(windows) { ';' } else { ':' };
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        return executable(Path::new(name)).then(|| name.to_string());
    }
    let mut dirs: Vec<String> = vec![];
    if cfg!(windows) {
        dirs.push(".".into());
    }
    for d in path.split(sep) {
        if !dirs.iter().any(|x| x == d) {
            dirs.push(d.to_string());
        }
    }
    let names: Vec<String> = if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".into());
        let exts: Vec<String> = exts.split(';').filter(|e| !e.is_empty()).map(|e| e.to_lowercase()).collect();
        if exts.iter().any(|e| name.to_lowercase().ends_with(e.as_str())) {
            vec![name.to_string()]
        } else {
            exts.iter().map(|e| format!("{name}{e}")).collect()
        }
    } else {
        vec![name.to_string()]
    };
    for d in &dirs {
        for n in &names {
            let f = if d.is_empty() { n.clone() } else { join(d, n) };
            if executable(Path::new(&f)) {
                return Some(f);
            }
        }
    }
    None
}

/// analysis.TOOL_DIRS (Homebrew's folders; winget's links and the analyzer's own Rubber Band on Windows).
pub fn tool_dirs(home: &Path) -> Vec<String> {
    if cfg!(windows) {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        vec![join(&join(&join(&local, "Microsoft"), "WinGet"), "Links"),
             join(&join(&home.to_string_lossy(), "tools"), "rubberband")]
    } else {
        vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/home/linuxbrew/.linuxbrew/bin".into()]
    }
}

/// analysis.find_tool: on PATH (os.defpath when it isn't set), then in `dirs`.
pub fn find_tool(name: &str, dirs: &[String]) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_else(|_| if cfg!(windows) { ".;C:\\bin".into() } else { "/bin:/usr/bin".into() });
    let sep = if cfg!(windows) { ";" } else { ":" };
    which_in(name, &path).or_else(|| which_in(name, &dirs.join(sep)))
}

/// analysis.install_hint(name).
pub fn install_hint(name: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("brew install {name}")
    } else if cfg!(windows) {
        if name == "rubberband" { "uv run dj-track-analyzer install rubberband".into() } else { "winget install Gyan.FFmpeg".into() }
    } else {
        let apt = if name == "rubberband" { "rubberband-cli" } else { name };
        format!("sudo apt install {apt} (or your distribution's package manager)")
    }
}

/// text=True's universal newlines (errors="replace", see docs/notes/bugs.md).
pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).replace("\r\n", "\n").replace('\r', "\n")
}

/// The encoder arguments `ffmpeg -hide_banner -encoders` offers: hardware H.264 (VideoToolbox), else software x264.
pub fn encoder_args(encoders: &str) -> Vec<String> {
    if encoders.contains("h264_videotoolbox") {
        vec!["-c:v".into(), "h264_videotoolbox".into()]
    } else {
        vec!["-c:v".into(), "libx264".into(), "-preset".into(), "fast".into()]
    }
}

/// clips._cut's ffmpeg argv: [start, end) of the video to dest; with measure, the tiny greyscale copy on stdout too.
#[allow(clippy::too_many_arguments)]
pub fn cut_argv(ffmpeg: &str, video: &str, encoder: &[String], start: f64, end: f64, dest: &str, height: i64,
                bitrate: &str, audio: &str, measure: bool) -> Vec<String> {
    let mut clip: Vec<String> = vec!["-c:a".into(), "aac".into(), "-b:a".into(), audio.into()];
    clip.extend(encoder.iter().cloned());
    clip.extend(["-b:v".into(), bitrate.into(), "-movflags".into(), "+faststart".into(), dest.into()]);
    let mut cmd: Vec<String> = vec![ffmpeg.into(), "-v".into(), "error".into(), "-y".into(), "-ss".into(),
        crate::mixtools::fmt_f(start, 3, false), "-t".into(), crate::mixtools::fmt_f(end - start, 3, false)];
    if cfg!(target_os = "macos") {
        cmd.extend(["-hwaccel".into(), "videotoolbox".into()]);
    }
    cmd.extend(["-i".into(), video.into()]);
    if measure {
        let graph = format!("[0:v]split[a][b];[a]scale=-2:{height},fps=30[v];\
                             [b]fps={MOTION_FPS},scale={MOTION_W}:{MOTION_H}:flags=area,format=gray[m]");
        cmd.extend(["-filter_complex".into(), graph, "-map".into(), "[v]".into(), "-map".into(), "0:a?".into()]);
        cmd.extend(clip);
        cmd.extend(["-map".into(), "[m]".into(), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
    } else {
        cmd.extend(["-vf".into(), format!("scale=-2:{height},fps=30")]);
        cmd.extend(clip);
    }
    cmd
}

/// clips._duration's ffprobe argv.
pub fn duration_argv(ffprobe: &str, video: &str) -> Vec<String> {
    [ffprobe, "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video].iter().map(|s| s.to_string()).collect()
}

/// clips._duration's reading of ffprobe's output: a finite float, else None ("no duration", docs/notes/bugs.md).
pub fn duration_of(stdout: &[u8]) -> Option<f64> {
    pyrules::float(pyrules::strip(&text(stdout))).filter(|x| x.is_finite())
}

/// clips._movement: numpy's `np.abs(np.diff(frames, axis=0)).mean()` over float32 frames (whole frames only):
/// the first difference plus the pairwise sum of the rest in float32, divided in float64, rounded to float32.
pub fn movement(raw: &[u8]) -> f64 {
    let fs = MOTION_W * MOTION_H;
    let n = raw.len() / fs;
    if n < 2 {
        return 0.0;
    }
    let d: Vec<f32> = (fs..n * fs).map(|i| (raw[i] as f32 - raw[i - fs] as f32).abs()).collect();
    // numpy's reduction runs in buffers of 8192: the first starts from its element 0, the rest are added in turn
    let mut s = d[0] + pairwise32(&d[1..d.len().min(8192)]);
    for c in d[d.len().min(8192)..].chunks(8192) {
        s += pairwise32(c);
    }
    ((s as f64) / (d.len() as f64)) as f32 as f64
}

/// numpy's pairwise sum of float32 (add.reduce on a contiguous 1-D array, blocks of 128, eight accumulators).
pub fn pairwise32(a: &[f32]) -> f32 {
    let n = a.len();
    if n < 8 {
        let mut r = -0.0f32;
        for &x in a {
            r += x;
        }
        r
    } else if n <= 128 {
        let mut r = [0f32; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - n % 8 {
            for k in 0..8 {
                r[k] += a[i + k];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for &x in &a[i..] {
            res += x;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise32(&a[..n2]) + pairwise32(&a[n2..])
    }
}

/// clips.PREVIEW_NAME.fullmatch: `(#\d+ )?\.?clip-\d+.*\.mp4`.
pub fn preview_name(s: &str) -> bool {
    let dig = |c: char| pyrules::decimal(c).is_some();
    let mut r = s;
    if let Some(x) = r.strip_prefix('#') {
        let k = x.find(|c: char| !dig(c)).unwrap_or(x.len());
        if k > 0 && x[k..].starts_with(' ') {
            r = &x[k + 1..];
        }
    }
    let r = r.strip_prefix('.').unwrap_or(r);
    let Some(r) = r.strip_prefix("clip-") else { return false };
    let mut ch = r.chars();
    match ch.next() {
        Some(c) if dig(c) => {}
        _ => return false,
    }
    let rest = ch.as_str();
    rest.ends_with(".mp4") && !rest.contains('\n')
}

/// Path(x).suffix (Python 3.11): from the last dot, unless the name starts or ends there.
pub fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i..],
        _ => "",
    }
}

/// Why clip_files stopped: a SystemExit message, or something Python would read differently (a TypeError: Python
/// runs it).
#[derive(Debug)]
pub enum Fail {
    Exit(String),
    Other(String),
}

/// clipdesc.clip_files on paths already expanded (`str(Path(item).expanduser())`): video files, or folders of them
/// (in name order).
pub fn clip_files(items: &[String]) -> Result<Vec<String>, Fail> {
    let mut out = vec![];
    for p in items {
        let path = Path::new(p);
        if path.is_dir() {
            let mut names = vec![];
            for e in std::fs::read_dir(path).map_err(|e| Fail::Other(e.to_string()))? {
                let e = e.map_err(|e| Fail::Other(e.to_string()))?;
                let name = e.file_name().into_string().map_err(|_| Fail::Other("a name that isn't UTF-8".into()))?;
                // a folder named like a video isn't a clip (docs/notes/bugs.md); is_file follows links, as Python's
                if VIDEO_EXTS.contains(&suffix(&name).to_lowercase().as_str()) && !name.starts_with('.')
                    && e.path().is_file() {
                    names.push(name);
                }
            }
            names.sort();
            out.extend(names.iter().map(|n| join(p, n)));
        } else if path.is_file() {
            out.push(p.clone());
        } else {
            return Err(Fail::Exit(format!("No clip at {p}")));
        }
    }
    if out.is_empty() {
        return Err(Fail::Exit(format!("No clips found (video files: {})", VIDEO_EXTS.join(", "))));
    }
    Ok(out)
}

/// clipdesc.decode's ffmpeg argv: the sound of a file as f32le at `sr`, `channels` interleaved.
pub fn decode_argv(ffmpeg: &str, path: &str, sr: usize, channels: usize, start: Option<f64>, length: Option<f64>) -> Vec<String> {
    let mut argv = vec![ffmpeg.to_string(), "-v".into(), "error".into()];
    if let Some(s) = start.filter(|s| *s != 0.0) {
        argv.extend(["-ss".into(), format!("{s:.3}")]);
    }
    argv.extend(["-i".into(), path.into()]);
    if let Some(l) = length.filter(|l| *l != 0.0) {
        argv.extend(["-t".into(), format!("{l:.3}")]);
    }
    argv.extend(["-map", "0:a:0", "-ac"].map(String::from));
    argv.extend([channels.to_string(), "-ar".into(), sr.to_string(), "-f".into(), "f32le".into(), "pipe:1".into()]);
    argv
}

/// clipdesc.decode's reading of ffmpeg's answer: Err(the ValueError's message) when it failed or the bytes don't make
/// whole samples / frames, as numpy says it.
pub fn decode_result(name: &str, code: Option<i32>, stdout: &[u8], stderr: &[u8], channels: usize) -> Result<Vec<f32>, String> {
    if code != Some(0) {
        let err = String::from_utf8_lossy(stderr);
        let err: Vec<char> = pyrules::strip(&err).chars().collect();
        let tail: String = err[err.len().saturating_sub(200)..].iter().collect();
        return Err(format!("can't read the sound of {name}: {tail}"));
    }
    if !stdout.len().is_multiple_of(4) {
        return Err("buffer size must be a multiple of element size".into());
    }
    let y: Vec<f32> = stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    if channels > 1 && !y.len().is_multiple_of(channels) {
        return Err(format!("cannot reshape array of size {} into shape ({channels})", y.len()));
    }
    Ok(y)
}

/// A recording's sound (mono at MATCH_SR) to find clips in; its FFT kept for the next clip of the same size.
pub struct Recording {
    r: Vec<f64>,
    cs: Vec<f64>,
    cs2: Vec<f64>,
    fft: Option<(usize, Vec<Complex<f64>>)>,
}

pub struct Match {
    pub at: Option<f64>,
    pub score: f64,
    pub next: f64,
}

impl Recording {
    pub fn new(y: &[f32]) -> Self {
        let r: Vec<f64> = y.iter().map(|&x| x as f64).collect();
        let (mut cs, mut cs2) = (Vec::with_capacity(r.len() + 1), Vec::with_capacity(r.len() + 1));
        let (mut a, mut b) = (0.0f64, 0.0f64);
        cs.push(0.0);
        cs2.push(0.0);
        for &x in &r {
            a += x; // np.cumsum: one running sum, in order
            b += x * x;
            cs.push(a);
            cs2.push(b);
        }
        Recording { r, cs, cs2, fft: None }
    }

    fn rfft(x: &[f64], n: usize) -> Vec<Complex<f64>> {
        let plan = RealFftPlanner::<f64>::new().plan_fft_forward(n);
        let mut buf = vec![0.0; n];
        buf[..x.len()].copy_from_slice(x);
        let mut out = plan.make_output_vec();
        plan.process(&mut buf, &mut out).expect("rfft");
        out
    }

    /// Recording.match: normalised cross-correlation at every offset, by FFT.
    #[allow(clippy::needless_range_loop, clippy::neg_cmp_op_on_partial_ord)] // numpy's order and NaN rules
    pub fn find(&mut self, clip: &[f32]) -> Match {
        let (sr, mlen, rl) = (MATCH_SR, clip.len(), self.r.len());
        let none = Match { at: None, score: 0.0, next: 0.0 };
        if mlen < sr || rl < mlen {
            return none;
        }
        let mean = (pairwise32(clip) as f64 / mlen as f64) as f32 as f64; // clip.mean(): float32
        let c: Vec<f64> = clip.iter().map(|&x| x as f64 - mean).collect();
        let c_norm = np_sum(&c.iter().map(|x| x * x).collect::<Vec<_>>()).sqrt();
        if c_norm == 0.0 {
            return none;
        }
        let n = (rl + mlen).next_power_of_two();
        if self.fft.as_ref().is_none_or(|f| f.0 != n) {
            self.fft = Some((n, Self::rfft(&self.r, n)));
        }
        let rf = &self.fft.as_ref().unwrap().1;
        let cf = Self::rfft(&c, n);
        let mut prod: Vec<Complex<f64>> = rf.iter().zip(&cf).map(|(a, b)| a * b.conj()).collect();
        prod[0].im = 0.0;
        let last = prod.len() - 1;
        prod[last].im = 0.0;
        let plan = RealFftPlanner::<f64>::new().plan_fft_inverse(n);
        let mut corr = plan.make_output_vec();
        plan.process(&mut prod, &mut corr).expect("irfft");
        let k = rl - mlen + 1;
        let mf = mlen as f64;
        let mut score = Vec::with_capacity(k);
        for i in 0..k {
            let s = self.cs[i + mlen] - self.cs[i];
            let s2 = self.cs2[i + mlen] - self.cs2[i];
            let energy = (s2 - s * s / mf).max(0.0);
            score.push(if energy < 1e-6 * mf { 0.0 } else { (corr[i] / n as f64) / (c_norm * energy.sqrt()) });
        }
        let mut best = 0;
        for (i, &v) in score.iter().enumerate() {
            if v > score[best] {
                best = i;
            }
        }
        let (lo, hi) = (best.saturating_sub(sr), (best + sr).min(k));
        let nxt = score[..lo].iter().chain(&score[hi..]).copied().fold(None, |a: Option<f64>, x| Some(match a {
            Some(b) if !(x > b) => b,
            _ => x,
        }));
        Match { at: Some(best as f64 / sr as f64), score: round_to(score[best], 3),
                next: round_to(nxt.unwrap_or(0.0).max(0.0), 3) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_names() {
        assert!(preview_name("#2 clip-4 7m35s.mp4") && preview_name(".clip-4.mp4") && preview_name("clip-1.mp4"));
        assert!(!preview_name("clip-.mp4") && !preview_name("#x clip-1.mp4x") && !preview_name("other.mp4"));
    }

    #[test]
    fn suffixes() {
        assert_eq!((suffix("a.mp4"), suffix(".mp4"), suffix("a."), suffix("a")), (".mp4", "", "", ""));
    }

    /// test_clipdesc.py's _music: noise with a changing tone colour (no two stretches alike, like a mix): Gaussian
    /// noise through np.hanning(9) ("same"), times 0.05. The generator is a plain one, not numpy's.
    fn music(seconds: f64, seed: u64) -> Vec<f32> {
        let n = (seconds * MATCH_SR as f64) as usize;
        let mut st = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
        let mut uni = move || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            ((st >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        let y: Vec<f64> = (0..n).map(|_| (-2.0 * uni().ln()).sqrt() * (2.0 * std::f64::consts::PI * uni()).cos()).collect();
        let h: Vec<f64> = (0..9).map(|k| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * k as f64 / 8.0).cos()).collect();
        (0..n).map(|i| {
            let v: f64 = (0..9).filter_map(|k| (i + 4).checked_sub(k).filter(|&j| j < n).map(|j| y[j] * h[k])).sum();
            (v * 0.05) as f32
        }).collect()
    }

    fn found(rec: &[f32], clip: &[f32]) -> (Match, bool) {
        let m = Recording::new(rec).find(clip);
        let j = store::pyjson::loads(&format!(r#"{{"at": {}, "score": {}, "next": {}}}"#,
                                                m.at.map_or("null".into(), |a| a.to_string()), m.score, m.next)).unwrap();
        let ok = crate::mixtools::confident(&j).unwrap();
        (m, ok)
    }

    /// test_clipdesc.py's finds_a_clip_through_volume_and_noise: turned down and re-encoded, still found to the sample.
    #[test]
    fn finds_a_clip_through_volume_and_noise() {
        let rec = music(600.0, 1);
        let (start, sr) = (321.37, MATCH_SR as f64);
        let mut noise = music(40.0, 2).into_iter();
        let clip: Vec<f32> = rec[(start * sr) as usize..((start + 40.0) * sr) as usize].iter()
            .map(|x| x * 0.4 + noise.next().unwrap() * 0.06).collect(); // re-encoding's noise (~0.005 RMS; Python's 0.003)
        let (m, ok) = found(&rec, &clip);
        assert!((m.at.unwrap() - start).abs() <= 1.0 / sr, "{:?}", m.at);
        assert!(ok && m.score > 0.9, "{}", m.score);
    }

    /// test_clipdesc.py's a_foreign_clip_is_not_placed and a_repeated_stretch_is_not_confident.
    #[test]
    fn foreign_and_repeated_clips_are_not_confident() {
        let (m, ok) = found(&music(600.0, 1), &music(40.0, 9));
        assert!(!ok && m.score < 0.2, "{}", m.score);
        let part = music(40.0, 1);
        let rec: Vec<f32> = [music(100.0, 3), part.clone(), music(100.0, 4), part.clone(), music(100.0, 5)].concat();
        let (m, ok) = found(&rec, &part);
        assert!(m.score > 0.9 && m.next > 0.9 && !ok, "{} {}", m.score, m.next);
    }

    /// test_clipdesc.py's silence_and_short_clips: silence matches nothing; under a second isn't looked for.
    #[test]
    fn silence_and_short_clips() {
        let rec: Vec<f32> = [vec![0.0; 60 * MATCH_SR], music(120.0, 1)].concat();
        assert!(!found(&rec, &vec![0.0; 40 * MATCH_SR]).1);
        assert_eq!(found(&rec, &music(0.5, 1)).0.at, None);
    }

    /// test_clipdesc.py's clip_files and test_clipdesc_main.py's clip_files_order: video files by name (byte order:
    /// capitals first), any case of the suffix; hidden files, other files and a folder named like a video left out.
    #[test]
    fn clip_files_in_name_order() {
        let d = std::env::temp_dir().join(format!("clipcore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old.mov")).unwrap();
        for n in ["B.MP4", "a.mkv", "c.webm", ".x.mp4", "d.wav", "Z.avi", "e.", "a.MOV", "notes.txt"] {
            std::fs::write(d.join(n), b"").unwrap();
        }
        let dir = d.to_str().unwrap().to_string();
        let names: Vec<String> = match clip_files(std::slice::from_ref(&dir)) {
            Ok(v) => v.iter().map(|p| p.rsplit(MAIN_SEPARATOR).next().unwrap().to_string()).collect(),
            Err(_) => panic!(),
        };
        assert_eq!(names, ["B.MP4", "Z.avi", "a.MOV", "a.mkv", "c.webm"]); // no b.mp4 beside B.MP4: one file on a Mac
        let missing = d.join("missing.mp4").to_str().unwrap().to_string();
        assert!(matches!(clip_files(&[missing.clone()]), Err(Fail::Exit(m)) if m == format!("No clip at {missing}")));
        let empty = d.join("old.mov").to_str().unwrap().to_string();
        assert!(matches!(clip_files(&[empty]), Err(Fail::Exit(m)) if m.starts_with("No clips found (video files: .avi, ")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// test_clips_main.py's cut_drops_a_partial_frame and duration_nan_is_no_duration.
    #[test]
    fn partial_frames_and_nan_durations() {
        let fs = MOTION_W * MOTION_H;
        assert_eq!(movement(&vec![0u8; fs * 3 + 5]), 0.0);
        let mut two = vec![0u8; fs];
        two.extend(vec![1u8; fs + 99]); // a partial third frame of ones: left out
        assert_eq!(movement(&two), 1.0);
        assert_eq!(duration_of(b"nan\n"), None);
        assert_eq!(duration_of(b"inf"), None);
        assert_eq!(duration_of(b" 12.5\n"), Some(12.5));
    }

    #[test]
    fn found_where_cut() {
        let y: Vec<f32> = (0..40_000).map(|i| (((i * 7919) % 1000) as f32 / 500.0 - 1.0) * (1.0 + (i as f32 / 3000.0).sin())).collect();
        let m = Recording::new(&y).find(&y[10_000..14_000]);
        assert_eq!((m.at, m.score), (Some(5.0), 1.0));
    }
}
