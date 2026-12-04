//! The Mixes tab's standalone pieces on the page: the mix job's ticks, the recording a saved mix plays, and a piece
//! cut out of it (tests/test_standalone.py's page tests ported, docs/RUST-tests.md; the measuring is part f).

mod common;
use common::*;
use std::path::{Path, PathBuf};

/// A folder of saved analyses the page lists (`web --logs`), and the page on it.
fn page(lib: &Lib) -> (PathBuf, Web) {
    let logs = lib.tmp.0.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let web = lib.web_with(&["--logs", logs.to_str().unwrap()], &[]);
    (logs, web)
}

fn saved(logs: &Path, name: &str, v: Json) {
    std::fs::write(logs.join(name), store::pyjson::dumps(&v)).unwrap();
}

fn mix(file: &Path, extra: Vec<(&str, Json)>) -> Json {
    let mut o = vec![("type".to_string(), Json::Str("dj_mix".into())), ("file".to_string(), Json::Str(file.display().to_string()))];
    o.extend(extra.into_iter().map(|(k, v)| (k.to_string(), v)));
    Json::Object(o)
}

/// A mono 16-bit WAV of a constant level.
fn write_wav(path: &Path, seconds: usize, rate: u32, level: f64) {
    let n = seconds * rate as usize;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + 2 * n as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes());
    b.extend(rate.to_le_bytes());
    b.extend((rate * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((2 * n as u32).to_le_bytes());
    let v = (level * 32767.0) as i16;
    for _ in 0..n {
        b.extend(v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// A WAV's length in seconds, from its fmt and data chunks.
fn wav_seconds(path: &Path) -> f64 {
    let b = std::fs::read(path).unwrap();
    let (mut i, mut rate_bytes, mut data) = (12, 0u32, 0u32);
    while i + 8 <= b.len() {
        let size = u32::from_le_bytes(b[i + 4..i + 8].try_into().unwrap());
        match &b[i..i + 4] {
            b"fmt " => rate_bytes = u32::from_le_bytes(b[i + 16..i + 20].try_into().unwrap()),
            b"data" => data = size,
            _ => {}
        }
        i += 8 + size as usize + size as usize % 2;
    }
    data as f64 / rate_bytes as f64
}

#[test]
fn mix_job_passes_the_standalone_ticks() {
    let lib = library();
    let web = lib.web();
    let f = lib.tmp.0.join("mix.wav");
    std::fs::write(&f, b"").unwrap();
    let args = |extra: Vec<(&str, Json)>| -> String {
        let mut o = vec![("file".to_string(), Json::Str(f.display().to_string())), ("tracklist".to_string(), Json::Bool(true))];
        for (k, v) in extra {
            o.retain(|x| x.0 != k);
            o.push((k.to_string(), v));
        }
        str_of(at(&job(&web, "analyze_mix", Json::Object(o), false), "command")).to_string()
    };
    let (t, no, clean) = (Json::Bool(true), Json::Bool(false), Json::Str("clean".into()));
    let base = args(vec![]);
    assert!(!base.contains("--no-standalone") && !base.contains("--standalone-separate"), "{base}");
    assert!(args(vec![("standalone", no.clone())]).contains("--no-standalone"));
    assert!(args(vec![("standalone_separate", t.clone())]).contains("--standalone-separate"));
    assert!(!args(vec![("standalone", no.clone()), ("standalone_separate", t.clone())]).contains("--standalone-separate"));
    assert!(!args(vec![("tracklist", no.clone()), ("standalone", no.clone())]).contains("--no-standalone"));
    assert!(!base.contains("--standalone-style")); // blend: the CLI's default
    assert!(!args(vec![("standalone_style", Json::Str("blend".into()))]).contains("--standalone-style"));
    assert!(args(vec![("standalone_style", clean.clone())]).contains("--standalone-style clean"));
    assert!(!args(vec![("standalone", no), ("standalone_style", clean)]).contains("--standalone-style"));
}

#[test]
fn preview_plays_only_the_recording_a_saved_mix_names() {
    let lib = library();
    let (logs, web) = page(&lib);
    let rec = logs.join("Recording_2026-10-27_14h57m24s.wav");
    std::fs::write(&rec, b"RIFF").unwrap();
    saved(&logs, "mix.json", mix(&rec, vec![]));
    saved(&logs, "other.json", Json::Object(vec![("type".into(), Json::Str("track".into())),
                                                  ("file".into(), Json::Str(rec.display().to_string()))]));
    let audio = |id: &str| web.request("GET", &format!("/api/mix-audio?id={}", qs(id)), None);
    assert_eq!(audio("0/mix.json"), (200, "RIFF".to_string()));
    for (id, why) in [("0/other.json", "not a mix"), ("0/../mix.json", "unknown file")] {
        let (st, b) = audio(id);
        assert!(st >= 400 && b.contains(why), "{id}: {st} {b}");
    }
    std::fs::remove_file(&rec).unwrap();
    let (st, b) = audio("0/mix.json");
    assert!(st >= 400 && b.contains("Reanalyse"), "{st} {b}");
}

/// Export: the run moved by whole bars, a WAV in '<recording> pieces/' with the title as file name and tags; a piece
/// shorter than 8 bars is refused; Show only finds files in that folder.
#[test]
fn export_cuts_the_piece_as_adjusted_with_tags() {
    if std::process::Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("skipped: no ffmpeg");
        return;
    }
    let lib = library();
    let (logs, web) = page(&lib);
    let rec = logs.join("Recording.wav");
    write_wav(&rec, 120, 8000, 0.1);
    let bars = Json::List((0..40).map(|i| Json::List(vec![Json::Float(10.0 + 2.0 * i as f64), Json::Float(0.0), Json::Float(0.0)])).collect());
    let run = Json::Object(vec![("bars".into(), Json::Int(16)), ("from".into(), Json::Str("0:20".into())), ("to".into(), Json::Str("0:52".into()))]);
    let change = Json::Object(vec![("at".into(), Json::Str("1:00".into())), ("bars".into(), bars), ("run".into(), run)]);
    let standalone = Json::Object(vec![("changes".into(), Json::List(vec![change]))]);
    saved(&logs, "mix.json", mix(&rec, vec![("standalone", standalone)]));
    let export = |lead: i64, tail: i64| web.post("/api/standalone/export", &body(vec![
        ("id", Json::Str("0/mix.json".into())), ("at", Json::Str("1:00".into())), ("lead", Json::Int(lead)), ("tail", Json::Int(tail)),
        ("fade", Json::Bool(false)), ("title", Json::Str("A / B (Edit)".into())), ("credits", Json::Str("Originals:\n• A".into()))]));
    let (st, d) = export(4, 8);
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&d));
    let out = logs.join("Recording pieces").join("A _ B (Edit).wav");
    assert_eq!(str_of(at(&d, "saved")), out.to_str().unwrap());
    assert_eq!((str_of(at(&d, "from")), str_of(at(&d, "to")), int(at(&d, "bars"))), ("0:12", "1:08", 28));
    assert!((wav_seconds(&out) - 56.0).abs() < 0.01, "{}", wav_seconds(&out));
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.windows(12).any(|w| w == b"A / B (Edit)")); // the title tag
    // the run as piece_bounds moves it: 8 bars earlier, 4 bars shorter at the end
    let (st, d) = export(8, -4);
    assert_eq!(st, 200, "{}", store::pyjson::dumps(&d));
    assert_eq!((str_of(at(&d, "from")), str_of(at(&d, "to"))), ("0:04", "0:44"));
    let (st, d) = export(0, -9);
    assert!(st >= 400 && store::pyjson::dumps(&d).contains("8 bars"), "{st}");
    let (st, d) = web.post("/api/standalone/reveal", &body(vec![("id", Json::Str("0/mix.json".into())), ("file", Json::Str("../mix.json".into()))]));
    assert!(st >= 400 && store::pyjson::dumps(&d).contains("isn't exported"), "{st}");
}
