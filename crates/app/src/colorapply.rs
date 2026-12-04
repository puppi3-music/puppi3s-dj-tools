//! colors.py's `colors apply` (docs/RUST.md stage 14-3b-4): the scan of new tracks (collection.scan with no folders
//! and the DJ apps' tracks, through crates/library's scan loop with its hooks answered here), read_traktor_colors,
//! extract_deep of the uncoloured tracks (colordeep.rs), refresh_predictions and library.sync with colours only.
//! Everything the scan reads is read first, so a SystemExit there comes before anything is written. A child of
//! colors.rs.

use super::*;
use crate::native::scanhost::{self, kept, Hooks, Reads};
use library::scanloop::{self, ScanOpts};

const WHAT: &str = "the colours. (Or use --dry-run to preview.)";

/// The uncoloured scanned tracks: (error-free or tags-only) tracks Traktor has no colour for.
fn uncoloured(con: &mut Con, colours: &[(String, i64)]) -> Result<Vec<String>, Error> {
    let have: HashSet<&str> = colours.iter().map(|c| c.0.as_str()).collect();
    let mut out = vec![];
    for r in con.query(&format!("SELECT path FROM tracks WHERE {OK}"), &[]).map_err(sql)? {
        let Value::Text(p) = &r[0] else { return bad_value() };
        if !have.contains(p.as_str()) {
            out.push(p.clone());
        }
    }
    Ok(out)
}

/// cli.main's `colors apply`: colors.apply, its JSON and say_if_nothing.
pub(super) fn run(ns: &Namespace, nml: Option<&str>, note: &dyn Fn()) -> R {
    let dry = truthy(ns, "dry_run");
    let min_conf = match get(ns, "min_confidence") {
        Json::Null => 0.0,
        j => match jnum(j) { Some(x) if x != 0.0 => x, Some(_) => 0.0, None => return bad_value() },
    };
    let bs = Bundles::read()?;
    if bs.model().is_none() {
        note();
        return exit("No colour model yet. Run: dj-track-analyzer colors train");
    }
    if let Err(e) = kept(lib_check_closed(dry, WHAT))? {
        note();
        return Err(e);
    }
    // collection.scan([], use_traktor=True): its checks, then everything it reads
    if !library::model_files::tables()[0].iter().all(|(n, _)| models_dir().join(n).exists()) {
        note();
        return exit("Style models missing. Run `dj-track-analyzer setup` first.");
    }
    let mut con = db()?;
    let (dj, left_out) = scanhost::dj_tracks(nml)?;
    let rec = kept(library::find::recording_dirs(&tk::settings(), nml, &["Browser.Dir.Recordings".into(), "Browser.Dir.Loops".into()]))?;
    let Ok(rec) = rec else { return bad_value() };
    // a build without the models can't analyse: what the scan would have to is said before anything is written
    #[cfg(not(feature = "tf"))]
    if let Ok((_, files, _, _)) = &dj
        && scanloop::todo_count(&mut con, files, &rec, false).or_else(|_| bad_value())? > 0
    {
        return not_built("TensorFlow");
    }
    let workers = workers(ns)?;
    let (info, info_log) = scanhost::traktor_info(&mut con, nml)?;
    let colours = kept(read_traktor_colors(nml))?;
    let mut cache = Cache::normal();
    note();
    crate::workers::catch_ctrl_c();
    let use_maest = !matches!(std::env::var("TRACK_ANALYZER_MAEST").unwrap_or("1".into()).as_str(), "0" | "false" | "no");
    if use_maest && !["discogs-maest-30s-pw-519l-2.pb", "discogs-maest-30s-pw-519l-2.json"].iter().all(|f| models_dir().join(f).exists()) {
        host::log("MAEST isn't downloaded, so genres will use the EffNet model only (less accurate). \
                   Run `dj-track-analyzer setup` to add it, or set TRACK_ANALYZER_MAEST=0 to silence this.");
    }
    written(|| {
        let names: Vec<String> = COLOR_NAMES.iter().map(|s| s.to_string()).collect();
        let exts: Vec<String> = { let mut e: Vec<String> = crate::media::AUDIO_EXTS.iter().map(|s| s.to_string()).collect(); e.sort(); e };
        let native_db = db_path().to_string_lossy().to_string();
        let platform = library::collection::sys_platform().to_string();
        let o = ScanOpts {
            roots: &[], workers, rescan: false, tag_fields: &[], use_traktor: true,
            forget_unlisted: false, // no folders given here: tracks from your folders stay
            exclude: &[],
            include_recordings: false, exts: &exts, native_db: &native_db, color_names: &names, platform: &platform,
            cpu_count: std::thread::available_parallelism().ok().map(|n| n.get() as i64),
        };
        let cp: *mut Con = &mut con;
        let mut h = Hooks::new(cp, Reads { dj, left_out, rec, info, info_log }, Some(db_path().with_file_name("collection.csv")), true);
        let scan = with_cx(|cx| scanloop::scan(unsafe { &mut *cp }, cx, &mut h, &o));
        crate::workers::release_ctrl_c(); // the scan's `except KeyboardInterrupt` ends with it
        let scan = scan?;
        let (_, colours, _) = colours?;
        // tracks without a colour that were scanned earlier (e.g. before training) may still lack the deep features
        let todo = uncoloured(&mut con, &colours)?;
        if !todo.is_empty() {
            super::colordeep::extract_deep(&todo, workers, &mut cache)?;
        }
        refresh_predictions(&mut con, &bs, &mut cache, Some(&colours), Some(&db_path().with_file_name("collection.csv")), None)?;
        drop(con);
        let mut out = if tk::app()? == "rekordbox" {
            let o = super::rbsync::SyncOpts { update_genres: false, make_smartlists: false, colors: true, overwrite: false, min_conf, analysed: None };
            Json::Object(super::rbsync::sync_lib(dry, &o)?)
        } else {
            traktor_sync(nml, dry, false, false, true, false, false, min_conf)?
        };
        let analysed = match &scan {
            Json::Object(o) => o.iter().find(|(k, _)| k == "this_run").and_then(|(_, r)| jkey(r, "analyzed").cloned()),
            _ => None,
        };
        let Json::Object(v) = &mut out else { return bad_value() };
        v.push(("new_tracks_analyzed".into(), analysed.unwrap_or(Json::Int(0))));
        v.push(("uncoloured_tracks".into(), Json::Int(todo.len() as i64)));
        if !dry && v.iter().any(|(k, x)| k == "changed" && x.truthy()) {
            v.push(("undo".into(), Json::Str("dj-track-analyzer traktor --undo   (undoes the last change in your DJ app)".into())));
        }
        print_json(&out);
        say_if_nothing(&out, dry);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// todo_count: a known file as it is, one rewritten since, a new one, a Syncthing copy, one in a recordings folder,
    /// and a decomposed duplicate row (dropped by the scan first) beside its composed one.
    #[test]
    fn nothing_new_as_the_scan_counts() {
        let dir = std::env::temp_dir().join(format!("colorapply-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("rec")).unwrap();
        let f = |n: &str| dir.join(n).to_string_lossy().to_string();
        for n in ["same.flac", "changed.flac", "new.flac", "x.sync-conflict-20260101-000000-ABC.flac", "rec/r.flac", "caf\u{e9}.flac"] {
            std::fs::write(f(n), b"audio").unwrap();
        }
        let mut con = Con::open(&dir.join("collection.db")).unwrap();
        library::collection::ensure_tracks(&mut con).unwrap();
        let st = |n: &str| library::collection::stat(&f(n)).unwrap();
        for (p, (size, m)) in [(f("same.flac"), st("same.flac")), (f("changed.flac"), (5, st("changed.flac").1 - 60)),
                               (f("caf\u{e9}.flac"), st("caf\u{e9}.flac")), (f("cafe\u{301}.flac"), (5, 0))] {
            con.execute("INSERT INTO tracks (path, size, mtime) VALUES (?, ?, ?)", &[Value::Text(p), Value::Int(size), Value::Int(m)]).unwrap();
        }
        con.commit().unwrap();
        let rec = vec![f("rec")];
        let files: Vec<String> = ["same.flac", "caf\u{e9}.flac", "x.sync-conflict-20260101-000000-ABC.flac", "rec/r.flac", "gone.flac"]
            .iter().map(|n| f(n)).collect();
        assert_eq!(scanloop::todo_count(&mut con, &files, &rec, false).unwrap(), 0);
        assert_eq!(scanloop::todo_count(&mut con, &files, &rec, true).unwrap(), 2);
        let more: Vec<String> = files.iter().cloned().chain([f("changed.flac"), f("new.flac"), f("new.flac")]).collect();
        assert_eq!(scanloop::todo_count(&mut con, &more, &rec, false).unwrap(), 2);
        drop(con); // Windows doesn't delete an open file
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
