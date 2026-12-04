//! `clips` and `clips describe` stopping with a message (tests/test_clips_main.py's broken_analyses_stop_cleanly
//! and stale_preview_folder_is_kept, test_clipdesc_main.py's errors_agree and a_clip_with_no_sound_is_a_message,
//! docs/RUST-tests.md 15-7f): Python's messages written in. Finding a clip by its sound, the lines and the times
//! are unit tests (library's clipcore.rs and mixtools.rs, the app's clips.rs).

mod common;
use common::*;
use std::path::Path;
use std::process::Command;

fn has_ffmpeg() -> bool {
    let ok = Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("no ffmpeg on PATH: skipped");
    }
    ok
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// A mix's analysis of the made-up library's recording.
fn mix(lib: &Lib) -> std::path::PathBuf {
    let a = lib.tmp.0.join("mix.json");
    std::fs::write(&a, format!(r#"{{"type": "dj_mix", "file": {}, "first_sound_seconds": 0.0,
        "tracklist": {{"tracks": [{{"start": "0:01", "artist": "One", "title": "First"}}]}},
        "highlights": [{{"start": "0:01", "end": "0:03", "video": "0:01-0:03"}}]}}"#, store::pyjson::dumps(&Json::Str(s(&lib.recording).into())))).unwrap();
    a
}

/// The message and exit 1 a SystemExit gives, nothing on stdout.
fn exits(r: &Out, want: &str) {
    assert_eq!((r.code, r.out.as_str(), r.err.trim_end()), (1, "", want), "{}", r.both());
}

#[test]
fn describe_errors_as_python() {
    let lib = library();
    let a = mix(&lib);
    let t = &lib.tmp.0;
    let nothing = t.join("nothing");
    exits(&lib.run(&["clips", "describe", s(&a), s(&nothing)]), &format!("No clip at {}", s(&nothing)));
    let clips = t.join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    std::fs::write(clips.join("c.mp4"), b"").unwrap();
    std::fs::write(clips.join(".hidden.mp4"), b"").unwrap();
    std::fs::write(clips.join("notes.txt"), b"x").unwrap();
    std::fs::write(t.join("track.json"), r#"{"type": "track"}"#).unwrap();
    exits(&lib.run(&["clips", "describe", s(&t.join("track.json")), s(&clips)]), "track.json isn't a mix's analysis");
    std::fs::write(t.join("gone.json"), r#"{"type": "dj_mix", "file": "/nowhere/x.wav"}"#).unwrap();
    exits(&lib.run(&["clips", "describe", s(&t.join("gone.json")), s(&clips)]),
          &format!("No recording at {} (give it with --recording)", // str(Path(…)) of this OS
                   if WINDOWS { "\\nowhere\\x.wav" } else { "/nowhere/x.wav" }));
    let empty = t.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    exits(&lib.run(&["clips", "describe", s(&a), s(&empty)]),
          "No clips found (video files: .avi, .m4v, .mkv, .mov, .mp4, .webm)");
}

/// A clip with no audio track ended in a traceback (ffmpeg's ValueError, docs/notes/bugs.md); a message and exit 1.
#[test]
fn a_clip_with_no_sound_is_a_message() {
    if !has_ffmpeg() {
        return;
    }
    let lib = library();
    let a = mix(&lib);
    let mute = lib.tmp.0.join("mute");
    std::fs::create_dir_all(&mute).unwrap();
    let ok = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x36:r=10", "-t", "2"])
        .arg(mute.join("v.mp4")).status().unwrap();
    assert!(ok.success());
    let r = lib.run(&["clips", "describe", s(&a), s(&mute)]);
    assert!(r.code == 1 && r.out.is_empty(), "{}", r.both());
    // the message, then ffmpeg's own lines
    assert!(r.err.lines().any(|l| l.starts_with("clips describe: can't read the sound of v.mp4: ")), "{}", r.err);
}

/// Not a dict, bad suggestions, odd clip times, bytes that aren't UTF-8: a message naming the analysis, never a
/// traceback (`--dry-run`: nothing is cut).
#[test]
fn broken_analyses_stop_cleanly() {
    if !has_ffmpeg() {
        return;
    }
    let lib = library();
    let t = &lib.tmp.0;
    let v = t.join("v.mp4");
    std::fs::write(&v, b"v").unwrap();
    let older = "is from an older analyze without ranked suggestions";
    for (i, (body, want)) in [
        (&b"[1]"[..], "has no clip suggestions: run analyze with --highlights 5 --offset M:SS"),
        (br#"{"highlights": {"a": 1}}"#, "has clip suggestions this version can't read: run analyze again"),
        (br#"{"highlights": [{"video": "1:00"}]}"#, "has clip suggestions this version can't read: run analyze again"),
        (br#"{"highlights": [{"video": "1:x-2:00"}]}"#, "has clip suggestions this version can't read: run analyze again"),
        (br#"{"highlights": [3]}"#, "has clip suggestions this version can't read: run analyze again"),
        (b"{\"highlights\": \"\xff\"}", ""),
    ].into_iter().enumerate() {
        let a = t.join(format!("a{i}.json"));
        std::fs::write(&a, body).unwrap();
        let r = lib.run(&["clips", s(&a), "--video", s(&v), "--previews", s(&t.join("p")), "--dry-run"]);
        let last = r.err.trim_end().lines().last().unwrap_or_default().to_string();
        let want = if want.is_empty() {
            format!("Couldn't read the analysis {}: 'utf-8' codec can't decode byte 0xff in position 16: invalid start byte", s(&a))
        } else {
            format!("{} {want}", s(&a))
        };
        assert!(r.code == 1 && r.out.is_empty() && last == want, "{i}: {}", r.both());
        // the note on suggestions without a rank comes first where the times are read
        assert_eq!(r.err.contains(older), i == 2 || i == 3, "{i}: {}", r.err);
    }
}

/// A folder named like a preview (clip-1.mp4) isn't a preview: the cleanup of old previews leaves it.
#[test]
fn stale_preview_folder_is_kept() {
    if !has_ffmpeg() {
        return;
    }
    let lib = library();
    let t = &lib.tmp.0;
    let (previews, folder) = (t.join("p"), t.join("p").join("a")); // previews/<the analysis' name>
    std::fs::create_dir_all(folder.join("clip-1.mp4")).unwrap();
    std::fs::write(folder.join("clip-2.mp4"), b"old").unwrap();
    let v = t.join("v.mp4");
    let ok = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x36:r=10", "-t", "4"])
        .arg(&v).status().unwrap();
    assert!(ok.success());
    let a = t.join("a.json");
    std::fs::write(&a, r#"{"highlights": [{"rank": 1, "video": "0:01-0:03"}]}"#).unwrap();
    let r = lib.run(&["clips", s(&a), "--video", s(&v), "--previews", s(&previews)]);
    assert_eq!(r.code, 0, "{}", r.both());
    assert!(folder.join("clip-1.mp4").is_dir(), "{}", r.both());
    assert!(!folder.join("clip-2.mp4").exists(), "{}", r.both()); // an earlier preview: removed
}
