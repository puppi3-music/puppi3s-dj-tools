//! colors.extract_deep (docs/RUST.md stage 15-4e): the deep listening pass. Every track given that lacks something the
//! downloaded heads can add (MAEST, moods, instruments, extras) gets analysis.deep_features, in worker processes of
//! this binary (DJTA_WORKER=deep, analyze.rs's `deep_job`), with Python's progress lines. A child of colors.rs.

use super::colortrain::Heads;
use super::*;

/// extract_deep(paths, workers, progress): its lines on stderr; Ctrl-C ends it as KeyboardInterrupt (what's done
/// stays cached: a re-run goes on from there).
pub(super) fn extract_deep(paths: &[String], workers: Option<i64>, cache: &mut Cache) -> Result<(), Error> {
    if !(head_present(INSTRUMENT_MODEL) && !instrument_classes()?.is_empty()) || !head_present(VOICE_MODEL) {
        host::log("  instrument/vocals model not available (not downloaded; run setup)");
    }
    // files deleted since the scan still have a row in collection.db; the cache lookup would stat them
    let heads = Heads::now()?;
    let mut todo = vec![];
    for p in paths {
        if Path::new(p).exists() && heads.missing(cache.deep(p)?.as_ref()) {
            todo.push(p.clone());
        }
    }
    if todo.is_empty() {
        return Ok(());
    }
    pass(&todo, workers)
}

/// The pass over `todo` (not empty).
#[cfg(feature = "tf")]
fn pass(todo: &[String], workers: Option<i64>) -> Result<(), Error> {
    let n = todo.len();
    let w = workers.unwrap_or_else(|| library::memory::fit_workers(super::analyze::pool_workers()) as i64).min(n as i64).max(1) as usize;
    host::log(&format!("Deep listening pass: {n} tracks, {w} workers. Runs once; Ctrl-C is safe, re-run to continue."));
    crate::workers::STOP.store(false, std::sync::atomic::Ordering::SeqCst);
    crate::workers::catch_ctrl_c();
    let jobs: Vec<Json> = todo.iter().map(|p| Json::Str(p.clone())).collect();
    let t0 = std::time::Instant::now();
    let mut done = 0usize;
    let finished = crate::workers::imap_unordered("deep", &jobs, w, |_r| -> Result<(), Error> {
        done += 1;
        if done.is_multiple_of(10) || done == n {
            let rate = done as f64 / t0.elapsed().as_secs_f64().max(1e-6);
            host::log(&format!("  [{done}/{n}  ~{} left]", super::colortrain::fmt_time((n - done) as f64 / rate)));
        }
        Ok(())
    });
    // Ctrl-C ends the run again from here (as Python's, where only the pool's `finally` ran)
    crate::workers::release_ctrl_c();
    if !finished? || crate::workers::stopped() {
        return Err(Error::Raised(Box::new(super::scanhost::Interrupted)));
    }
    Ok(())
}

#[cfg(not(feature = "tf"))]
fn pass(_todo: &[String], _workers: Option<i64>) -> Result<(), Error> {
    not_built("TensorFlow")
}
