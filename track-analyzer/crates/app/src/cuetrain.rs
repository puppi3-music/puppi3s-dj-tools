//! cues.py's `cues train` (docs/RUST.md stage 14-3b-1): learn your cue points and loops from the tracks you cued
//! (cues.train): the bars measured as `cues scan` does, features and labels per bar, the cue and loop models
//! cross-validated by track (GroupKFold, the folds on threads) and fitted by crates/ml's HistGradientBoosting, the
//! picks and loop ideas scored as Python does, the loop lengths (train_lengths), the switch measured against the
//! starter (measure_switch, with analysis.track_hash), and the bundle written as ml.save writes it (ml.to_json:
//! compact JSON, numpy values tagged, the out-of-fold scores as float16). A child of cues.rs.

use super::*;
use ml::boost::Params;

const MIN_CUES: usize = 3;
const LOOP_LENGTHS: [i64; 4] = [1, 2, 4, 8];

/// A fold's out-of-fold cue and loop scores.
type Scores = (Vec<f64>, Vec<f64>);

/// cues.CUE_HGB
fn cue_hgb() -> Params {
    Params { max_iter: 300, learning_rate: 0.05, max_leaf_nodes: Some(31), l2_regularization: 1.0, random_state: 0, ..Params::default() }
}

/// cues.LENGTH_HGB
fn length_hgb() -> Params {
    Params { max_depth: Some(3), max_iter: 100, learning_rate: 0.05, random_state: 0, ..Params::default() }
}

fn un(e: String) -> Error {
    Error::Py(e)
}

fn r(x: f64, n: usize) -> Json {
    Json::Float(np::py_round(x, n))
}

// ---- the fits ----------------------------------------------------------------------------------------------------

/// A fitted HistGradientBoostingClassifier: ml.from_spec(ml.hgb_spec(spec), classes)'s spec (as the bundle holds
/// it) and the model.
struct Hgb {
    spec: Json,
    model: ml::Model,
    classes: Vec<i64>,
}

/// ml.hgb_spec: the fields predicting needs, the thresholds' -0.0 as 0.0.
fn hgb_spec(text: &str) -> Result<Json, Error> {
    let d = crate::fail::loads(text)?;
    let need = |k: &str| jkey(&d, k).cloned().ok_or_else(|| Error::Unsupported(format!("hgb spec: {k}")));
    let Some(Json::List(its)) = jkey(&d, "trees") else { return Err(Error::Unsupported("hgb spec: trees".into())) };
    let mut trees = vec![];
    for it in its {
        let Json::List(ts) = it else { return Err(Error::Unsupported("hgb spec: tree".into())) };
        let mut row = vec![];
        for t in ts {
            let mut node = vec![];
            for k in ["feature", "threshold", "missing_left", "left", "right", "leaf", "value"] {
                let v = jkey(t, k).cloned().ok_or_else(|| Error::Unsupported(format!("hgb node: {k}")))?;
                let v = if k == "threshold" {
                    match v {
                        Json::List(l) => Json::List(l.into_iter().map(|x| match x {
                            Json::Float(f) => Json::Float(f + 0.0),
                            Json::Int(i) => Json::Float(i as f64),
                            x => x,
                        }).collect()),
                        x => x,
                    }
                } else {
                    v
                };
                node.push((k.to_string(), v));
            }
            row.push(Json::Object(node));
        }
        trees.push(Json::List(row));
    }
    Ok(Json::Object(vec![
        ("type".into(), Json::Str("hgb".into())),
        ("n_classes".into(), need("n_classes")?),
        ("n_features".into(), need("n_features")?),
        ("baseline".into(), need("baseline")?),
        ("trees".into(), Json::List(trees)),
    ]))
}

/// cues._fit(X, y, settings): HistGradientBoostingClassifier(**settings).fit(X, y) on crates/ml.
fn fit(x: &[f64], rows: usize, y: &[i64], p: &Params) -> Result<Hgb, Error> {
    let mut classes: Vec<i64> = y.to_vec();
    classes.sort_unstable();
    classes.dedup();
    let codes: Vec<f64> = y.iter().map(|v| classes.binary_search(v).unwrap_or(0) as f64).collect();
    let text = ml::boost::fit(x, rows, &codes, classes.len(), p).and_then(|f| f.spec()).map_err(un)?;
    let mut spec = hgb_spec(&text)?;
    if let Json::Object(o) = &mut spec {
        o.push(("classes".into(), int_array(&classes)));
    }
    let model = ml::Model::from_json(&pyjson::dumps(&spec)).map_err(Error::Unsupported)?;
    Ok(Hgb { spec, model, classes })
}

impl Hgb {
    /// predict_proba(X)[:, 1]
    fn p1(&self, x: &[f64], rows: usize) -> Result<Vec<f64>, Error> {
        if self.classes.len() < 2 {
            return bad_value(); // IndexError: one class only
        }
        proba1(&self.model, x, rows)
    }

    /// predict(X): the classes
    fn predict(&self, x: &[f64], rows: usize) -> Result<Vec<i64>, Error> {
        let codes = self.model.predict(x, rows).map_err(|e| Error::Unsupported(format!("{e:?}")))?;
        Ok(codes.iter().map(|&c| self.classes[c as usize]).collect())
    }

    fn json(&self) -> Json {
        obj(vec![("__model__", self.spec.clone())])
    }
}

/// X[idx]: the rows of a row-major matrix.
fn take_rows(x: &[f64], ncol: usize, idx: &[usize]) -> Vec<f64> {
    let mut out = Vec::with_capacity(idx.len() * ncol);
    for &i in idx {
        out.extend_from_slice(&x[i * ncol..(i + 1) * ncol]);
    }
    out
}

// ---- the rows ------------------------------------------------------------------------------------------------------

/// One cued track as train() reads it: (p, X, yc, yl, lens, grid_ms, starts, bpm, F, kick_on, cues), with the
/// similarity and levels loop_ideas needs.
#[cfg_attr(test, derive(Default))]
struct Row {
    path: String,
    yc: Vec<i64>,
    yl: Vec<i64>,
    lens: Vec<f64>,
    grid_ms: f64,
    starts: Vec<f64>,
    bpm: f64,
    nb: usize,
    s: Vec<f32>,
    loud_raw: Vec<f32>,
    kick_on: Vec<bool>,
    cues: Vec<rbsync::TkCue>,
}

impl Row {
    /// int(np.argmin(np.abs(starts - grid_ms / 1000)))
    fn zero(&self) -> usize {
        let g = self.grid_ms / 1000.0;
        cb::argmin(&self.starts.iter().map(|s| (s - g).abs()).collect::<Vec<_>>())
    }

    fn truth_c(&self) -> Vec<usize> {
        (0..self.nb).filter(|&i| self.yc[i] != 0).collect()
    }

    fn truth_l(&self) -> Vec<usize> {
        (0..self.nb).filter(|&i| self.yl[i] != 0).collect()
    }

    fn has_loop(&self) -> bool {
        self.yl.iter().any(|&v| v != 0)
    }

    /// the bar nearest t (s), if it's within a beat of it
    fn bar_of(&self, ms: f64) -> Option<usize> {
        let t = ms / 1000.0;
        let i = cb::argmin(&self.starts.iter().map(|s| (s - t).abs()).collect::<Vec<_>>());
        ((self.starts[i] - t).abs() <= 60.0 / self.bpm * 1.01).then_some(i)
    }
}

/// cues.labels(starts, bpm, cues): (yc, yl, lens)
fn labels(row: &mut Row) {
    for k in 0..row.cues.len() {
        let (ms, lp, _, _, bars) = row.cues[k].clone();
        if let Some(i) = row.bar_of(ms) {
            if lp {
                row.yl[i] = 1;
                if let Some(b) = bars.filter(|b| *b != 0.0) {
                    row.lens.push(b);
                }
            } else {
                row.yc[i] = 1;
            }
        }
    }
}

// ---- the scores ----------------------------------------------------------------------------------------------------

/// cues._prf(pred_truth, tol)
fn prf(pairs: &[(Vec<usize>, Vec<usize>)], tol: usize) -> Json {
    let (mut hp, mut np_, mut ht, mut nt) = (0usize, 0usize, 0usize, 0usize);
    for (pred, truth) in pairs {
        hp += pred.iter().filter(|p| truth.iter().any(|t| t.abs_diff(**p) <= tol)).count();
        ht += truth.iter().filter(|t| pred.iter().any(|p| p.abs_diff(**t) <= tol)).count();
        np_ += pred.len();
        nt += truth.len();
    }
    let p = hp as f64 / np_.max(1) as f64;
    let rr = ht as f64 / nt.max(1) as f64;
    obj(vec![
        ("precision", r(p, 3)),
        ("recall", r(rr, 3)),
        ("f1", r(2.0 * p * rr / (p + rr).max(1e-9), 3)),
        ("cues_per_track", r(np_ as f64 / pairs.len().max(1) as f64, 1)),
    ])
}

fn f1_of(m: &Json) -> f64 {
    jkey(m, "cue_points_exact_bar").and_then(|c| jkey(c, "f1")).and_then(jnum).unwrap_or(f64::NAN)
}

/// The best loop bar not on a suggested cue point (as suggest), its distance to your nearest loop.
fn loop_dist(pl: &[f64], picks: &[usize], truth: &[usize]) -> usize {
    let mut p = pl.to_vec();
    for &j in picks {
        for v in p.iter_mut().take(j + 2).skip(j.saturating_sub(1)) {
            *v = 0.0;
        }
    }
    let guess = cb::argmax(&p);
    truth.iter().map(|t| t.abs_diff(guess)).min().unwrap_or(0)
}

/// Counter.most_common(): by count, the first seen first among equals.
fn most_common(v: &[i64]) -> Vec<(i64, usize)> {
    let mut out: Vec<(i64, usize)> = vec![];
    for &x in v {
        match out.iter_mut().find(|(k, _)| *k == x) {
            Some(e) => e.1 += 1,
            None => out.push((x, 1)),
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.1));
    out
}

/// cues.train_lengths(rows): (model or None, metrics)
fn train_lengths(rows: &[Row]) -> Result<(Option<Hgb>, Json), Error> {
    let (mut x, mut y, mut grp) = (vec![], vec![], vec![]);
    for (k, row) in rows.iter().enumerate() {
        for c in &row.cues {
            let Some(b) = c.4.filter(|b| c.1 && *b != 0.0) else { continue };
            if !LOOP_LENGTHS.contains(&np::py_round_int(b)) {
                continue;
            }
            if let Some(i) = row.bar_of(c.0) {
                x.extend(cb::length_features(row.nb, &row.s, &row.loud_raw, &[i], row.bpm));
                y.push(np::py_round_int(b));
                grp.push(k);
            }
        }
    }
    let n = most_common(&y);
    if y.len() < 50 || n.len() < 2 || n.iter().map(|e| e.1).min().unwrap_or(0) < 5 {
        return Ok((None, obj(vec![("loops", Json::Int(y.len() as i64)), ("used", Json::Bool(false)),
                                  ("why", Json::Str("too few loops of more than one length".into()))])));
    }
    let ncol = x.len() / y.len();
    let (common, base) = (n[0].0, n[0].1 as f64 / y.len() as f64);
    let mut classes = y.clone();
    classes.sort_unstable();
    classes.dedup();
    let codes: Vec<usize> = y.iter().map(|v| classes.binary_search(v).unwrap_or(0)).collect();
    let folds = ml::folds::stratified_group_kfold(&codes, &grp, 5, true, Some(0)).map_err(un)?;
    let mut pred = vec![0i64; y.len()];
    for (tr, te) in &folds {
        let ytr: Vec<i64> = tr.iter().map(|&i| y[i]).collect();
        let m = fit(&take_rows(&x, ncol, tr), tr.len(), &ytr, &length_hgb())?;
        for (&i, v) in te.iter().zip(m.predict(&take_rows(&x, ncol, te), te.len())?) {
            pred[i] = v;
        }
    }
    let acc = pred.iter().zip(&y).filter(|(a, b)| a == b).count() as f64 / y.len() as f64;
    let used = acc > base;
    let mut per = vec![];
    for l in LOOP_LENGTHS {
        let total = y.iter().filter(|&&v| v == l).count();
        if total > 0 {
            let found = pred.iter().zip(&y).filter(|(a, b)| **a == l && **b == l).count();
            per.push((l.to_string(), Json::Str(format!("{found}/{total}"))));
        }
    }
    let model = if used { Some(fit(&x, y.len(), &y, &length_hgb())?) } else { None };
    Ok((model, Json::Object(vec![
        ("loops".into(), Json::Int(y.len() as i64)),
        ("exact".into(), r(acc, 3)),
        (format!("always_{common}_bars"), r(base, 3)),
        ("used".into(), Json::Bool(used)),
        ("per_length_found".into(), Json::Object(per)),
    ])))
}

// ---- the switch ------------------------------------------------------------------------------------------------------

/// cues.measure_switch(rows, X, off, Pc, Pl, threshold, max_cues)
#[allow(clippy::too_many_arguments)]
fn measure_switch(bs: &Bundles, rows: &[Row], x: &[f64], ncol: usize, off: &[usize], pc: &[f64], pl: &[f64], threshold: f64,
                  max_cues: usize) -> Result<Option<Json>, Error> {
    let Some(sb) = bs.starter() else { return Ok(None) };
    let starter_p = |xi: &[f64], n: usize| -> Result<(Vec<f64>, Option<Vec<f64>>), Error> {
        let st = Ready::new(sb)?;
        Ok((proba1(&st.cue, xi, n)?, st.loop_.as_ref().map(|m| proba1(m, xi, n)).transpose()?))
    };
    measured(sb, rows, x, ncol, off, pc, pl, threshold, max_cues, track_hash, starter_p)
}

/// measure_switch with `hash` for the tracks the starter learned from and `starter_p` for its cue and loop scores of
/// the rows of X given.
#[allow(clippy::too_many_arguments)]
fn measured(sb: &Json, rows: &[Row], x: &[f64], ncol: usize, off: &[usize], pc: &[f64], pl: &[f64], threshold: f64, max_cues: usize,
            hash: impl Fn(&str) -> String, starter_p: impl Fn(&[f64], usize) -> Result<(Vec<f64>, Option<Vec<f64>>), Error>)
            -> Result<Option<Json>, Error> {
    let learned: Vec<String> = match jkey(sb, "learned_from").map(plain).transpose()? {
        Some(Json::List(l)) => l.into_iter().filter_map(|v| if let Json::Str(s) = v { Some(s) } else { None }).collect(),
        _ => vec![],
    };
    let seen: Vec<bool> = if learned.is_empty() {
        vec![true; rows.len()]
    } else {
        rows.iter().map(|r| learned.contains(&hash(&r.path))).collect()
    };
    let fair: Vec<usize> = (0..rows.len()).filter(|&i| !seen[i]).collect();
    let n_seen = seen.iter().filter(|&&s| s).count();
    let mut out = vec![
        ("starter_trained_at".to_string(), jkey(sb, "trained_at").map(plain).transpose()?.unwrap_or(Json::Null)),
        ("tracks".into(), Json::Int(rows.len() as i64)),
        ("measured_on".into(), Json::Int(fair.len() as i64)),
        ("starter_learned_from_these".into(), if learned.is_empty() { Json::Null } else { Json::Int(n_seen as i64) }),
    ];
    if fair.len() < SWITCH_MIN_FAIR {
        let why = if learned.is_empty() {
            "this starter doesn't list the tracks it learned from".to_string()
        } else {
            format!("the starter learned from {n_seen} of your {} cued tracks", rows.len())
        };
        let note = format!("Starter and Both not measured: {why}, which leaves {} (needs {SWITCH_MIN_FAIR}). Mine only is used \
                            unless you choose otherwise.", fair.len());
        host::log(&format!("  switch: {note}"));
        out.push(("auto".into(), Json::Str("mine".into())));
        out.push(("errors".into(), Json::Null));
        out.push(("note".into(), Json::Str(note)));
        return Ok(Some(Json::Object(out)));
    }
    let idx: Vec<usize> = fair.iter().flat_map(|&i| off[i]..off[i + 1]).collect();
    let xi = take_rows(x, ncol, &idx);
    let (scs, sls) = starter_p(&xi, idx.len())?;
    let mut sc = vec![0.0; pc.len()];
    for (&i, v) in idx.iter().zip(scs) {
        sc[i] = v;
    }
    let sl = sls.map(|ps| {
        let mut v = vec![0.0; pl.len()];
        for (&i, p) in idx.iter().zip(ps) {
            v[i] = p;
        }
        v
    });
    let score = |pc: &[f64], pl: &[f64], thr: f64, k: usize| -> Json {
        let picks: Vec<Vec<usize>> = fair.iter().map(|&i| cb::pick(&pc[off[i]..off[i + 1]], k, thr)).collect();
        let cue = prf(&fair.iter().zip(&picks).map(|(&i, p)| (p.clone(), rows[i].truth_c())).collect::<Vec<_>>(), 0);
        let mut with_loop = 0usize;
        let mut hits = 0usize;
        for (&i, p) in fair.iter().zip(&picks) {
            if rows[i].has_loop() {
                with_loop += 1;
                hits += usize::from(loop_dist(&pl[off[i]..off[i + 1]], p, &rows[i].truth_l()) <= 4);
            }
        }
        obj(vec![("cue_points_exact_bar", cue), ("loop_within_4_bars", r(hits as f64 / with_loop.max(1) as f64, 3))])
    };
    let mix = |a: &[f64], b: &[f64], w: f64| -> Vec<f64> { a.iter().zip(b).map(|(a, b)| w * a + (1.0 - w) * b).collect() };
    let both: Vec<(f64, Json)> = SWITCH_WEIGHTS.iter().map(|&w| {
        let l = match &sl { None => pl.to_vec(), Some(s) => mix(pl, s, w) };
        (w, score(&mix(pc, &sc, w), &l, threshold, max_cues))
    }).collect();
    let mut best = 0;
    for k in 1..both.len() {
        if -f1_of(&both[k].1) < -f1_of(&both[best].1) {
            best = k;
        }
    }
    let w = both[best].0;
    let s_thr = match jkey(sb, "threshold") { Some(v) => jnum(v).map_or_else(bad_value, Ok)?, None => threshold };
    let s_max = match jkey(sb, "max_cues") { Some(v) => jnum(v).map_or_else(bad_value, Ok)?.max(0.0) as usize, None => max_cues };
    let errors = vec![
        ("mine", score(pc, pl, threshold, max_cues)),
        ("both", both[best].1.clone()),
        ("starter", score(&sc, sl.as_deref().unwrap_or(pl), s_thr, s_max)),
    ];
    let mut auto = 0;
    for k in 1..3 {
        if -f1_of(&errors[k].1) < -f1_of(&errors[auto].1) {
            auto = k;
        }
    }
    let auto = errors[auto].0;
    let f1s = |k: usize| pyjson::float_repr(f1_of(&errors[k].1));
    host::log(&format!("  switch, cue points on the exact bar (F1) on {} of your tracks the starter didn't learn from: starter {}, \
                        Both ({}% yours) {}, Mine only {} → {auto}", fair.len(), f1s(2), np::py_round_int(w * 100.0), f1s(1), f1s(0)));
    out.push(("errors".into(), obj(errors)));
    out.push(("both_weight".into(), Json::Float(w)));
    out.push(("both_tried".into(), Json::Object(both.into_iter().map(|(w, v)| (pyjson::float_repr(w), v)).collect())));
    out.push(("auto".into(), Json::Str(auto.into())));
    out.push(("chosen_by".into(), Json::Str("F1 of your cue points on the exact bar, on the tracks the starter didn't learn from".into())));
    Ok(Some(Json::Object(out)))
}

// ---- the bundle --------------------------------------------------------------------------------------------------------

fn tuple(v: Vec<Json>) -> Json {
    obj(vec![("__tuple__", Json::List(v))])
}

/// cues._label_key(d): the grid and your cues as training reads them, as ml._enc writes the tuple.
pub(crate) fn label_key(d: &rbsync::TkTrack) -> Json {
    let cues = d.cues.iter().map(|c| tuple(vec![
        Json::Str(if c.1 { "loop" } else { "cue" }.into()),
        Json::Int(np::py_round_int(c.0)),
        c.4.map_or(Json::Null, Json::Float),
    ])).collect();
    tuple(vec![Json::Str(grid_key(d.bpm, d.grid_ms)), tuple(cues)])
}

/// ml.save(MODEL, bundle): the JSON beside it, atomically; the .joblib it replaces removed.
fn save(bundle: Json) -> Result<PathBuf, Error> {
    let path = host::home().join("my_cues.json");
    let tmp = host::home().join(format!(".my_cues.json.{}.tmp", std::process::id()));
    let text = pyjson::dumps_compact(&obj(vec![("format", Json::Int(1)), ("bundle", bundle)]));
    let done = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &path));
    let _ = std::fs::remove_file(&tmp);
    done?;
    let _ = std::fs::remove_file(host::home().join("my_cues.joblib"));
    Ok(path)
}

// ---- train -------------------------------------------------------------------------------------------------------------

/// cues.train(nml, workers, use=use) with threshold 0.25 and max_cues 7.
pub(super) fn train(nml: Option<&str>, workers: Option<i64>, use_: Option<&str>) -> Result<Json, Error> {
    let (threshold, max_cues) = (0.25, 7usize);
    if let Some(u) = use_
        && !MODEL_MODES.contains(&u) && u != "auto"
    {
        return internal(); // ValueError (argparse's choices keep it out)
    }
    let g = cue_grids(nml)?;
    let tracks: Vec<(String, Rc<rbsync::TkTrack>)> = one_path_each(&g).into_iter()
        .filter(|(_, d)| d.cues.iter().filter(|c| !c.1).count() >= MIN_CUES).collect();
    if tracks.len() < 30 {
        return tk::exit(format!("Need at least 30 tracks with {MIN_CUES}+ of your own cue points in Traktor (found {}).", tracks.len()));
    }
    let jobs: Vec<(String, f64, f64)> = tracks.iter().map(|(p, d)| (p.clone(), d.bpm, d.grid_ms)).collect();
    let measuring = Json::Object(measure(&jobs, workers)?);
    let (mut rows, mut xs) = (vec![], vec![]);
    let mut ncol = 0;
    for (p, d) in &tracks {
        let Some(bs) = bars_get(&crate::py_path(p), d.bpm, d.grid_ms).map_err(py)? else { continue };
        let nb = bs.starts.len();
        if nb < 24 {
            continue;
        }
        if bs.cols != cb::COLS {
            return shape(); // bars of another shape: numpy's own errors
        }
        let fm = cb::Fm { f: &bs.f, nb, cols: bs.cols };
        let s = cb::similarity(&fm);
        let (x, nc, info) = cb::features(&bs.starts, &fm, &s, d.grid_ms, grids::kick_on);
        ncol = nc;
        let mut row = Row { path: p.clone(), yc: vec![0; nb], yl: vec![0; nb], lens: vec![], grid_ms: d.grid_ms, starts: bs.starts.clone(),
                            bpm: d.bpm, nb, loud_raw: cb::loudness(&fm), s, kick_on: info.kick_on, cues: d.cues.clone() };
        labels(&mut row);
        rows.push(row);
        xs.push(x);
    }
    if rows.is_empty() {
        return shape(); // np.vstack of nothing: ValueError
    }
    let n_c: i64 = rows.iter().map(|r| r.yc.iter().sum::<i64>()).sum();
    let n_l: i64 = rows.iter().map(|r| r.yl.iter().sum::<i64>()).sum();
    host::log(&format!("Learning from {} tracks: {n_c} cue points, {n_l} loops", rows.len()));
    let x: Vec<f64> = xs.concat();
    let yc: Vec<i64> = rows.iter().flat_map(|r| r.yc.iter().copied()).collect();
    let yl: Vec<i64> = rows.iter().flat_map(|r| r.yl.iter().copied()).collect();
    let grp: Vec<usize> = rows.iter().enumerate().flat_map(|(i, r)| std::iter::repeat_n(i, r.nb)).collect();
    let mut off = vec![0usize];
    for r in &rows {
        off.push(off[off.len() - 1] + r.nb);
    }
    let t_learn = std::time::Instant::now();
    let steps = 10;
    let mut done = 0;
    let mut step = |what: &str| {
        done += 1;
        let rate = done as f64 / t_learn.elapsed().as_secs_f64().max(1e-6);
        host::log(&format!("  [{done}/{steps}  ~{} left] {what}", analysis::fmt_time((steps - done) as f64 / rate)));
    };

    let folds = ml::folds::group_kfold(&grp, 5).map_err(un)?;
    let fold = |tr: &Vec<usize>, te: &Vec<usize>| -> Result<Scores, Error> {
        let xtr = take_rows(&x, ncol, tr);
        let xte = take_rows(&x, ncol, te);
        let pick = |y: &[i64]| tr.iter().map(|&i| y[i]).collect::<Vec<i64>>();
        let pc = fit(&xtr, tr.len(), &pick(&yc), &cue_hgb())?.p1(&xte, te.len())?;
        let pl = fit(&xtr, tr.len(), &pick(&yl), &cue_hgb())?.p1(&xte, te.len())?;
        Ok((pc, pl))
    };
    let got: Vec<Result<Scores, Error>> = std::thread::scope(|sc| {
        let hs: Vec<_> = folds.iter().map(|(tr, te)| sc.spawn(|| fold(tr, te))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| internal())).collect()
    });
    let (mut pc, mut pl) = (vec![0.0; yc.len()], vec![0.0; yl.len()]);
    for (k, ((_tr, te), res)) in folds.iter().zip(got).enumerate() {
        let (a, b) = res?;
        for ((&i, a), b) in te.iter().zip(a).zip(b) {
            pc[i] = a;
            pl[i] = b;
        }
        step(&format!("cross-checking on tracks it hasn't seen, {} of 5", k + 1));
    }
    let seg = |v: &[f64], i: usize| v[off[i]..off[i + 1]].to_vec();
    let cue_pt: Vec<(Vec<usize>, Vec<usize>)> = (0..rows.len()).map(|i| (cb::pick(&seg(&pc, i), max_cues, threshold), rows[i].truth_c())).collect();
    let grid16: Vec<(Vec<usize>, Vec<usize>)> = rows.iter().map(|r| ((r.zero()..r.nb).step_by(16).take(max_cues).collect(), r.truth_c())).collect();
    let with_loop: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].has_loop()).collect();
    let (mut exact, mut within) = (0usize, 0usize);
    for &i in &with_loop {
        let dist = loop_dist(&seg(&pl, i), &cue_pt[i].0, &rows[i].truth_l());
        exact += usize::from(dist == 0);
        within += usize::from(dist <= 4);
    }
    // the share of cues on the 8-bar phrase grid from the grid marker; "yours" sums numpy bools (a numpy float)
    let on_phrase = |bars_of: &dyn Fn(usize) -> Vec<usize>| -> (f64, bool) {
        let (mut hits, mut n, mut numpy) = (0usize, 0usize, false);
        for (i, r) in rows.iter().enumerate() {
            let z = r.zero() as i64;
            let b = bars_of(i);
            numpy |= !b.is_empty();
            hits += b.iter().filter(|&&x| (x as i64 - z).rem_euclid(8) == 0).count();
            n += b.len();
        }
        (np::py_round(hits as f64 / n.max(1) as f64, 3), numpy)
    };
    let (suggested, _) = on_phrase(&|i| cue_pt[i].0.clone());
    let (yours, yours_np) = on_phrase(&|i| rows[i].truth_c());
    // a loop under half a bar counts as 1 bar: Python's round() made it 0, and loopability(F, 0) raised IndexError
    // (docs/notes/bugs.md)
    let lens = most_common(&loop_lengths(&rows.iter().flat_map(|r| r.lens.iter().copied()).collect::<Vec<_>>()));
    let loop_bars = lens.first().map_or(4, |e| e.0);
    let l = loop_bars as usize;
    let mut by_align: Vec<(i64, f64, f64)> = vec![];
    for align in [1i64, 2, 4] {
        let (mut ex, mut w4) = (0usize, 0usize);
        for &i in &with_loop {
            let row = &rows[i];
            let lp = cb::loopability(row.nb, &row.s, &row.loud_raw, l);
            let idx: Vec<usize> = cb::loop_ideas(&seg(&pl, i), &lp, &row.loud_raw, &row.kick_on, &cue_pt[i].0, l, row.zero(), align, 5, 0)
                .into_iter().map(|(k, _)| k).collect();
            let dist = row.truth_l().iter().flat_map(|t| idx.iter().map(move |k| t.abs_diff(*k))).min().unwrap_or(99);
            ex += usize::from(dist == 0);
            w4 += usize::from(dist <= 4);
        }
        let d = with_loop.len().max(1) as f64;
        by_align.push((align, np::py_round(ex as f64 / d, 3), np::py_round(w4 as f64 / d, 3)));
        step(&format!("loop ideas on a {align}-bar grid"));
    }
    let mut best = 0;
    for k in 1..by_align.len() {
        let key = |e: &(i64, f64, f64)| (e.1 + e.2, e.0);
        if key(&by_align[k]).partial_cmp(&key(&by_align[best])) == Some(std::cmp::Ordering::Greater) {
            best = k;
        }
    }
    let loop_align = by_align[best].0;
    let (length_model, length_cv) = train_lengths(&rows)?;
    step("your loop lengths");

    let align_json = |e: &(i64, f64, f64)| obj(vec![("exact", Json::Float(e.1)), ("within_4_bars", Json::Float(e.2))]);
    let d = with_loop.len().max(1) as f64;
    // the metrics; `enc`: as ml._enc writes them into the bundle (an int-keyed dict, a numpy float)
    let metrics = |enc: bool, switch: &Option<Json>| -> Json {
        let lens_json = if enc {
            obj(vec![("__dict__", Json::List(lens.iter().map(|(k, n)| Json::List(vec![Json::Int(*k), Json::Int(*n as i64)])).collect()))])
        } else {
            Json::Object(lens.iter().map(|(k, n)| (k.to_string(), Json::Int(*n as i64))).collect())
        };
        let yours_json = if enc && yours_np { obj(vec![("__np__", Json::Str("<f8".into())), ("value", Json::Float(yours))]) } else { Json::Float(yours) };
        let mut m = vec![
            ("trained_on", Json::Int(rows.len() as i64)),
            ("cue_points_cross_validated", obj(vec![("exact_bar", prf(&cue_pt, 0)), ("within_1_bar", prf(&cue_pt, 1))])),
            ("on_8_bar_phrase_grid", obj(vec![("suggested", Json::Float(suggested)), ("yours", yours_json)])),
            ("baseline_every_16_bars", obj(vec![("exact_bar", prf(&grid16, 0)), ("within_1_bar", prf(&grid16, 1))])),
            ("loop_cross_validated", obj(vec![
                ("tracks_with_loop", Json::Int(with_loop.len() as i64)),
                ("exact_bar", r(exact as f64 / d, 3)),
                ("within_4_bars", r(within as f64 / d, 3)),
                ("your_loop_lengths_bars", lens_json),
                ("suggested_length_bars", Json::Int(loop_bars)),
                ("yours_among_5_ideas", align_json(&by_align[best])),
                ("clean_loop_grid_bars", obj(vec![
                    ("chosen", Json::Int(loop_align)),
                    ("tried", Json::Object(by_align.iter().map(|e| (e.0.to_string(), align_json(e))).collect())),
                ])),
                ("length_cross_validated", length_cv.clone()),
            ])),
        ];
        if let Some(s) = switch {
            m.push(("switch", s.clone()));
        }
        obj(m)
    };
    let oof = Json::Object(rows.iter().enumerate().map(|(i, r)| {
        (r.path.clone(), obj(vec![("grid", Json::Str(grid_key(r.bpm, r.grid_ms))), ("p", f16_array(&seg(&pc, i)))]))
    }).collect());
    let bs = Bundles::read()?;
    let switch = measure_switch(&bs, &rows, &x, ncol, &off, &pc, &pl, threshold, max_cues)?;
    let n = yc.len();
    let (cue_model, loop_model) = std::thread::scope(|sc| {
        let lj = yl.iter().any(|&v| v != 0).then(|| sc.spawn(|| fit(&x, n, &yl, &cue_hgb())));
        let cm = fit(&x, n, &yc, &cue_hgb());
        (cm, lj.map(|h| h.join().unwrap_or_else(|_| internal())))
    });
    let (cue_model, loop_model) = (cue_model?, loop_model.transpose()?);
    step("the final models");
    let bundle = obj(vec![
        ("oof", oof),
        ("cue_model", cue_model.json()),
        ("loop_model", loop_model.as_ref().map_or(Json::Null, Hgb::json)),
        ("threshold", Json::Float(threshold)),
        ("loop_align", Json::Int(loop_align)),
        ("max_cues", Json::Int(max_cues as i64)),
        ("loop_bars", Json::Int(loop_bars)),
        ("length_model", length_model.as_ref().map_or(Json::Null, Hgb::json)),
        ("trained_at", Json::Str(library::collection::now_minute().map_err(|e| Error::Unsupported(format!("{e:?}")))?)),
        ("metrics", metrics(true, &switch)),
        ("version", Json::Str("bars-3".into())),
    ]);
    let Json::Object(mut b) = bundle else { unreachable!() };
    if let Some(s) = &switch {
        b.push(("switch".into(), s.clone()));
    }
    b.push(("labels".into(), Json::Object(tracks.iter().map(|(p, d)| (p.clone(), label_key(d))).collect())));
    let saved_to = save(Json::Object(b))?;
    if let Some(u) = use_ {
        super::switch(Some(u))?;
    }
    let Json::Object(mut out) = metrics(false, &switch) else { unreachable!() };
    out.insert(0, ("measuring".into(), measuring));
    out.push(("saved_to".into(), Json::Str(saved_to.to_string_lossy().into_owned())));
    out.push(("model_in_use".into(), Json::Str(Bundles::read()?.mode()?)));
    out.push(("note".into(), Json::Str("exact_bar: share of suggested cues on a bar you cued (precision) and of your cues that were suggested \
        (recall), for tracks the model never saw. Many misses are 8 or 16 bars off: a phrase boundary, but not the one you chose.".into())));
    Ok(Json::Object(out))
}


/// Your loops' lengths in whole bars for the most common one: round(), but never under 1 bar.
fn loop_lengths(bars: &[f64]) -> Vec<i64> {
    bars.iter().map(|&b| np::py_round_int(b).max(1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(v: &'a Json, k: &str) -> &'a Json {
        jkey(v, k).unwrap_or_else(|| panic!("no {k} in {}", pyjson::dumps(v)))
    }

    /// test_model_switches.py's _cue_rows: n tracks of 32 bars, your cues on bars 8 and 24, a loop on 16; X's one
    /// column says where (0.91 on a cue bar, 0.01 elsewhere). (rows, X, off)
    fn cue_rows(n: usize) -> (Vec<Row>, Vec<f64>, Vec<usize>) {
        let (bars, at) = (32, 8);
        let (mut rows, mut x) = (vec![], vec![]);
        for i in 0..n {
            let (mut yc, mut yl) = (vec![0i64; bars], vec![0i64; bars]);
            yc[at] = 1;
            yc[at + 16] = 1;
            yl[at + 8] = 1;
            x.extend(yc.iter().map(|&v| v as f64 * 0.9 + 0.01));
            rows.push(Row { path: format!("/music/c{i}.mp3"), yc, yl, nb: bars, ..Default::default() });
        }
        (rows, x, (0..=n).map(|i| i * bars).collect())
    }

    /// Python's Const(scale, shift): column 0 of the rows given, rolled by `shift` and scaled; no loop model.
    fn konst(shift: usize) -> impl Fn(&[f64], usize) -> Result<(Vec<f64>, Option<Vec<f64>>), Error> {
        move |x: &[f64], n: usize| {
            Ok(((0..n).map(|i| x[(i + n - shift % n.max(1)) % n].clamp(0.0, 1.0)).collect(), None))
        }
    }

    fn starter(learned: &[String]) -> Json {
        obj(vec![("starter", Json::Bool(true)), ("version", Json::Str("bars-3".into())), ("trained_at", Json::Str("s".into())),
                 ("threshold", Json::Float(0.25)), ("max_cues", Json::Int(7)),
                 ("learned_from", Json::List(learned.iter().map(|s| Json::Str(s.clone())).collect()))])
    }

    #[test]
    fn cue_measurement_judges_the_starter_only_on_tracks_it_didnt_learn_from() {
        let (rows, x, off) = cue_rows(40);
        let pc = x.clone(); // yours: right on your bars
        let pl: Vec<f64> = rows.iter().flat_map(|r| r.yl.iter().map(|&v| v as f64 * 0.9)).collect();
        let sb = starter(&["/music/c0.mp3".into(), "/music/c1.mp3".into()]);
        let sw = measured(&sb, &rows, &x, 1, &off, &pc, &pl, 0.25, 7, |p| p.to_string(), konst(1)).unwrap().unwrap();
        assert_eq!(get(&sw, "measured_on"), &Json::Int(38));
        assert_eq!(get(&sw, "starter_learned_from_these"), &Json::Int(2));
        let errors = get(&sw, "errors");
        let f1 = |who: &str| jnum(get(get(get(errors, who), "cue_points_exact_bar"), "f1")).unwrap();
        assert_eq!(f1("starter"), 0.0); // one bar late, every time
        assert_eq!(f1("mine"), 1.0);
        assert_eq!(get(&sw, "auto"), &Json::Str("mine".into()));
        assert_eq!(jnum(get(get(errors, "mine"), "loop_within_4_bars")), Some(1.0));
    }

    #[test]
    fn cue_measurement_too_few_fair_tracks() {
        let (rows, x, off) = cue_rows(40);
        let sb = starter(&rows[..35].iter().map(|r| r.path.clone()).collect::<Vec<_>>());
        let sw = measured(&sb, &rows, &x, 1, &off, &x, &x, 0.25, 7, |p| p.to_string(), konst(0)).unwrap().unwrap();
        assert!(get(&sw, "auto") == &Json::Str("mine".into()) && get(&sw, "errors") == &Json::Null);
        assert_eq!(get(&sw, "measured_on"), &Json::Int(5));
    }

    #[test]
    fn loops_under_half_a_bar_count_as_one() {
        // Python: round(0.25) = 0, then loopability(F, 0) raised IndexError (docs/notes/bugs.md)
        assert_eq!(loop_lengths(&[0.25, 0.5, 1.5, 2.5, 4.0]), [1, 1, 2, 2, 4]);
    }

    #[test]
    fn sha256_known() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(sha256_hex(&[b'a'; 1000]), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn norm_ident_like_python() {
        assert_eq!(norm_ident("Café Del Mar (Original Mix)"), "cafe del mar");
        assert_eq!(norm_ident("Song - Extended Mix!"), "song");
        assert_eq!(norm_ident("Original Mixes"), "original mixes");
        assert_eq!(norm_ident("A (extended)"), "a");
    }

    #[test]
    fn f16_rounds_once() {
        assert_eq!(f16(0.1), 0.0999755859375);
        assert_eq!(f16(1.0 / 3.0), 0.333251953125);
        assert_eq!(f16(1e-6), 1.0132789611816406e-06);
        assert_eq!(f16(0.99999), 1.0);
    }
}
