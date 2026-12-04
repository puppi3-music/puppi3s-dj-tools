//! Stage 15-8: tag reads and writes pinned to mutagen's. tests/goldens/tags/files/ holds dsp/check_tags.py's
//! synthetic files (every format, made with ffmpeg and tagged by mutagen or by hand for the corners real files don't
//! reach) and cases.json mutagen's answers on each (written by the gate's last run with GOLDENS=1): the reads
//! (collection.read_tags, traktor.file_tags, the length, _open_tags' mode and _get_tag of each key), then the four
//! edits the app makes (write_tags, untag, names set and removed) with each one's result and the file's sha256 and
//! size after it, then the reads again. Here each file is copied and put through crates/tags and crates/library as
//! the binary does it, and every answer and every byte must be the same.

use std::path::Path;

use sha2::{Digest, Sha256};
use store::pyjson::{loads, Json};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens/tags");
const KEYS: [&str; 5] = ["genre", "bpm", "initialkey", "artist", "title"];

fn field<'a>(o: &'a Json, k: &str) -> Option<&'a Json> {
    match o {
        Json::Object(v) => v.iter().find(|e| e.0 == k).map(|e| &e.1),
        _ => panic!("not an object: {o:?}"),
    }
}

fn text(j: &Json) -> &str {
    match j {
        Json::Str(s) => s,
        _ => panic!("not a text: {j:?}"),
    }
}

fn opt(v: Option<String>) -> Json {
    v.map_or(Json::Null, Json::Str)
}

/// _open_tags(p) as the binary opens a file to write it (library::colledit): tags added where it has none.
fn open(p: &Path) -> Option<tags::TagFile> {
    match tags::TagFile::open(p, true) {
        Ok(Some(mut f)) => {
            if !f.has_tags() {
                f.add_tags();
            }
            Some(f)
        }
        _ => None,
    }
}

/// check_tags' `_reads` (but gridfix's stem index), as golden JSON.
fn reads(p: &Path) -> Json {
    let ps = p.to_str().unwrap();
    let rt = library::collection::read_tags(ps).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let ft = library::write::file_tags(ps).map_or(Json::Null, |v| Json::Object(v.into_iter().map(|(k, v)| (k.to_string(), opt(v))).collect()));
    let mut out = vec![("read_tags".to_string(), Json::Object(rt)), ("file_tags".into(), ft),
                       ("length".into(), tags::audio_length(p).map_or(Json::Null, Json::Float))];
    match open(p) {
        Some(f) => {
            out.push(("mode".into(), Json::Str(f.mode().into())));
            out.push(("get".into(), Json::Object(KEYS.iter().map(|k| (k.to_string(), opt(f.get(k)))).collect())));
        }
        None => out.push(("open".into(), Json::Str("error".into()))),
    }
    Json::Object(out)
}

/// check_tags' `_edit`: one open + set + save. "ok", "ok -key" for each key the format has no field for, or "error".
fn edit(p: &Path, values: &Json) -> String {
    let Some(mut f) = open(p) else { return "error".into() };
    let Json::Object(vs) = values else { panic!() };
    let mut skipped = String::new();
    for (k, v) in vs {
        let v = match v { Json::Null => None, j => Some(text(j)) };
        match f.set(k, v) {
            Ok(()) => {}
            Err(tags::Error::Io(_)) => return "error".into(),
            Err(_) => skipped += &format!(" -{k}"), // KeyError / ValueError, as mutagen raises them
        }
    }
    match f.save(p) {
        Ok(()) => format!("ok{skipped}"),
        Err(_) => "error".into(),
    }
}

#[test]
fn tags_read_and_written_as_mutagen() {
    let Json::List(cases) = loads(&std::fs::read_to_string(format!("{DIR}/cases.json")).unwrap()).unwrap() else { panic!() };
    let tmp = std::env::temp_dir().join(format!("djta-goldens-tags-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut bad = Vec::new();
    for c in &cases {
        let rel = text(field(c, "file").unwrap());
        let src = Path::new(DIR).join("files").join(rel);
        let p = tmp.join(src.file_name().unwrap());
        std::fs::copy(&src, &p).unwrap();
        let got = reads(&p);
        if &got != field(c, "reads").unwrap() {
            bad.push(format!("{rel}: reads\n  mutagen {}\n  rust    {}", store::pyjson::dumps(field(c, "reads").unwrap()),
                             store::pyjson::dumps(&got)));
            continue;
        }
        let Json::List(steps) = field(c, "steps").unwrap() else { panic!() };
        let mut ok = true;
        for st in steps {
            let r = edit(&p, field(st, "values").unwrap());
            let data = std::fs::read(&p).unwrap();
            let h: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
            let want = (text(field(st, "result").unwrap()), text(field(st, "sha256").unwrap()), field(st, "size").unwrap());
            if (r.as_str(), h.as_str(), &Json::Int(data.len() as i64)) != want {
                bad.push(format!("{rel}: {}: mutagen {want:?}, rust {:?}", text(field(st, "step").unwrap()), (r, h, data.len())));
                ok = false;
                break;
            }
        }
        if ok && &reads(&p) != field(c, "after").unwrap() {
            bad.push(format!("{rel}: reads after the edits\n  mutagen {}\n  rust    {}",
                             store::pyjson::dumps(field(c, "after").unwrap()), store::pyjson::dumps(&reads(&p))));
        }
        let _ = std::fs::remove_file(&p);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(bad.is_empty(), "{} of {} files differ from mutagen's:\n{}", bad.len(), cases.len(), bad.join("\n"));
}
