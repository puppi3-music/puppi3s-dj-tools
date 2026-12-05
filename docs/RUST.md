# Rewriting the track analyzer in Rust

The plan for moving everything that is still Python into Rust, and the log of each stage as it is done.
The DSP (loudness, resampling, mel bands, key, BPM) is already Rust (`dsp/`, the `track_analyzer_dsp` wheel;
history in [WINDOWS.md](WINDOWS.md)). What is left is about 21,000 lines of Python in 37 modules under
`src/dj_track_analyzer/`, and the Python-only libraries they use: TensorFlow 2.15, scikit-learn, librosa,
scipy, PyAV, mutagen, pyrekordbox, Starlette and Demucs (PyTorch).

**Goal:** one Rust program per platform. No uv, no Python, no 400 MB install. The data folder, the web page,
and the CLI commands and options stay the same, and results are as good as or better than today's.

## Decisions (November 2026)
- **Module by module**, the way the DSP was ported. Each Python module moves into Rust and is called through
  PyO3, so the app keeps working and the pytest suite stays the safety net. The last stage swaps the shell
  (CLI, web server) for one Rust binary and removes Python.
- **The neural nets run on the TensorFlow 2.15 C library**: bit-identical with what runs today, so no rescan.
  Google publishes it for Linux x86_64, Intel macOS and Windows
  (`storage.googleapis.com/tensorflow/libtensorflow/libtensorflow-cpu-<os>-2.15.0.*`). There is no build for
  Apple Silicon, so CI builds that one from source once and attaches it to a release. onnxruntime was tried in
  WINDOWS.md stage 4 and was not identical.
- **Demucs is exported to ONNX** and run through onnxruntime (`ort`), with a gate on the loop-parts scores.
- **Beat This!** (a neural beat and downbeat tracker) gets an **optional trial** (stage 8c). It is adopted behind
  a flag only if it measures better. It is not expected to be faster than the DSP BPM.
- **Training bar: as good or better.** Rust training must match or beat the measured cross-validated scores
  (colour average error and within-one, cue hit rate, genre accuracy). Individual picks may change.
- **Docker: test machine only** (user, 2026-11-29). The user image (README "Docker (Linux)", `docker compose up`,
  `data-docker/`, the update card's Docker case) is dropped in stage 14: Linux users get the native binary. The
  test container (real Essentia models, real data read-only, `docker compose run --rm test`) stays.
- **Installers, unsigned** (user, 2026-12-01): a Windows `setup.exe`, a macOS `.dmg` and a Linux `.deb` next
  to the portable zip, from stage 15b. No paid signing: the README and GUIDE show how to get past SmartScreen
  ("More info → Run anyway") and Gatekeeper (right-click → Open, or System Settings → Privacy & Security → "Open
  Anyway"). The data folder moves out of the app folder to a per-user one, since installed apps can't write
  where they live.
- **One repo for the app** (user, 2026-12-02): `puppi3s-dj-tools` is renamed `puppi3s-track-analyzer` and
  `track-analyzer/` moves to the repo's root (part 15-9b). The binary keeps its name, `dj-track-analyzer`.
- **Beat This! is not in 2.0.0** (user, 2026-12-02): it changes beats and needs a rescan, which 2.0's "no rescan"
  promise rules out. Stage 8c stays a trial for a later release.
- **No "Go back" from 2.0 to 1.x on the update card** (user, 2026-12-02): 1.x can't find the per-user data folder
  (15b). The card and the GUIDE give the way back by hand instead: the 1.5.0 zip with the data folder copied into
  its `data/`. 15-2's conversion keeps the `.joblib` files for this (models trained in 2.0 aren't seen by 1.x).
- **TensorFlow comes from its original sources** (user, 2026-12-03, 15-5b): no archives of our own to upload. Each
  system's file is pinned by its sha256 in `library::model_files` and fetched by `setup` (the Setup tab's models
  step) into the data folder: macOS arm64 the tensorflow-macos wheel from PyPI (209 MB, Google publishes no C build
  for it), Linux and Windows Google's C library builds of 2.15.0 (114 and 79 MB, against 402 and 200 MB for the
  wheels' libraries). Linux's gives the wheel's emb and deep rows bit for bit (15-5b's probe). Windows' (no
  python311.dll needed, unlike tensorflow-intel's .pyd) stays only if Windows CI shows the nets groups identical
  (15-5d); else the .pyd with python311.dll from python.org's embeddable zip. Both need the VC++ runtime.
- **Intel Macs stay on 1.x** (user, 2026-12-03, 15-5d): 2.0 has no `x86_64-apple-darwin` binary. ort 2.0.0-rc.11
  has no ONNX Runtime build for it (stems would need Microsoft's dylib linked dynamically), TensorFlow ended Intel
  Mac support after 2.15 and GitHub's Intel runners end in 2027. 1.5 keeps working there. The 1.x update cards
  already shipped can't be changed, so 2.0 says it where it can: the launcher stops on a Mac without Apple silicon
  (`hw.optional.arm64`, so Rosetta's shell counts as Apple silicon) with the way to 1.5's zip, and 15-10's shim
  does the same for a 1.x launcher loop that updated into 2.0. README's system list follows in 15-11.
- **The VC++ 2015-2022 runtime ships beside the Windows binary** (user, 2026-12-03, 15-5d): `msvcp140.dll`,
  `vcruntime140.dll` and `vcruntime140_1.dll` from MSVC's redist folder go into `bin/windows-x86_64/` (Microsoft
  allows this app-local copy). The binary finds its VCRUNTIME140 there by itself; `crates/nets` loads the three by
  full path before TensorFlow, whose imports then use those already-loaded copies (tensorflow.dll lives in the data
  folder, where Windows wouldn't look for them). 15b's installer needs nothing more.
- **FFmpeg ships as PyAV's build, GPL-3.0 together with the app** (user confirmed 2026-12-03, 15-5d; see 15-5c and
  the Stage 15 Decisions): no LGPL-only build.
## Layout
A Cargo workspace at the repo's root (`Cargo.toml`; in `track-analyzer/` until 15-9b). `dsp/` stays where it is, so its docs, tools and `check.py`
keep their paths. New crates go in `crates/`.
- `dsp`: the DSP, a plain Rust library (no PyO3).
- `crates/py`: the single PyO3 module, still named `track_analyzer_dsp`, so `dsp-wheels.yml` and the uv index
  keep working while Python is the shell. Each stage adds the bindings for what it ports, and the Python
  module it replaces becomes a thin wrapper. The wheel is still built from `dsp/pyproject.toml`
  (`manifest-path`).
- Added per stage: `nets` (TF C API through the `tensorflow` crate), `demucs` (htdemucs's core as ONNX on `ort`, the STFT, chunking and resampling around it in Rust), `audio` (decoding
  with `ffmpeg-next`), `tags` (own code: mutagen's tag layouts byte for byte, which lofty can't give), `features` (librosa's CQT, STFT, HPSS and chroma, KeyCNN, the
  groove-genre window features; plain Rust, so in every build), `ml` (scaler, PCA, logistic
  and ridge regression with CV, KNN, isotonic, HistGradientBoosting, folds, rank statistics, NNLS, Butterworth
  SOS filters; models saved as JSON; `joblib.rs` turns a 1.x `.joblib` into that JSON), `store` (`cache.db`, `collection.db`, `settings.json` in the same schemas
  and files, so an existing data folder carries over with no rescan; see the stage 4 plan for its SQLite),
  `library` (Traktor NML byte for byte, Rekordbox master.db through SQLCipher plus ANLZ, Lexicon, sync,
  trackfiles), `analysis` (the analysis pipeline, then colours, hype, set plans, cues, grids, tempo, mixes,
  genres, names, keys, edit).
- `crates/app` (stage 14): the `dj-track-analyzer` binary. It has the CLI (its own port of Python 3.11's
  argparse, not `clap`: same parsing, help text and error messages character for character; the commands and
  options in `spec.rs`, generated by `scripts/gen_cli_spec.py` from cli.py's parser until stage 15), `axum` on 127.0.0.1:8766
  serving the unchanged `web/` folder and the same `/api/...` routes, jobs (threads and rayon instead of multiprocessing), and updates from release binaries.

## Stages
Each stage gets one session and one PR. Each stage:
- ports its modules and adds Rust tests;
- keeps pytest green through the bindings;
- runs its gate over the whole test collection (about 470 tracks plus mix recordings);
- updates the matching `docs/notes/*.md` file and the log below.

Read `docs/notes/bugs.md` and the module's notes first.

| # | Stage | Gate |
|---|---|---|
| 0 | Workspace (`dsp` as a plain library, `crates/py` for the bindings). Probes: A, TF 2.15 C on Linux against Python TF 2.15; B, TF 2.15 C built for macOS arm64 in CI (fallback: the C API exported by the `tensorflow-macos` wheel, which is in its `libtensorflow_cc.2.dylib`); C, `ffmpeg-next` decoding against PyAV 18.1 | wheel output unchanged; A to C bit-identical, or stop and rethink |
| 1 | Decoding (`analysis.decode`, the reads in `standalone`) | `check.py --steps decode` bit-identical on every file |
| 2 | Nets: EffNet, MAEST, moods, instruments, voice, extra heads | `check.py --steps nets` bit-identical on every track |
| 3 | KeyCNN and groove genre (librosa's CQT, STFT, HPSS and chroma in Rust) | KeyCNN key the same on every track, features within 1e-5 |
| 4a | Caches and the numeric glue: `crates/store` (cache.db) and the pure parts of `analysis.py` in `crates/analysis` (plan below) | `check.py --steps cache` identical on a copy of the real cache.db; `--steps glue` identical on every track and mix |
| 4b | `analyze_file` itself (the rest of `analysis.py` except training): `analyze_core` with hooks for what later stages port, the mix timeline on threads | `check.py --steps analyze`: the whole output identical on every track and mix segment; no `CACHE_VERSION` bump |
| 5 | Tags (mutagen to an own `crates/tags`: `tag`, `untag`, names, comments, audio length) in every format of `AUDIO_EXTS` | `check.py --steps tags`: whole files identical after write and untag on copies of the real files, the test library and synthetic files of each format; reads and lengths identical |
| 6 | The `ml` crate, plus a one-off export of the joblib models (starter and personal) to JSON | each algorithm against sklearn on fixtures; CV scores as good or better |
| 7 | Colours, hype, set plans, genre training, own genres | CV scores as good or better; Starter/Both/Mine switch unchanged |
| 8 | Cues and grids (HistGradientBoosting). 8b: Demucs as ONNX for loop parts. 8c (optional): Beat This! trial | cue hit rate as good or better; grids check identical; loop-parts scores; 8c adopted only if it measures better |
| 9 | Traktor (NML read/write, the Traktor-running refusal) | NML write byte for byte on a collection copy; undo restores byte for byte |
| 10 | Rekordbox and sync (`rekordbox.py`, `library.py`, `sync.py`, `trackfiles.py`) | identical master.db rows and ANLZ bytes on a copy; undo |
| 11 | Tempo and Lexicon | identical reports; Lexicon dry-run diff |
| 12 | Mixes (clips, mix report, tracklist, clip descriptions, standalone) | identical tracklists, clips and picks on recorded mixes |
| 13 | Scan, jobs and the small modules | a full scan gives the same `collection.db` and CSV |
| 14 | The Rust shell: CLI, web, update, launchers, CI, tests ported; the user Docker image dropped | `doc_drift.py` finds no lost option; every route's JSON matches the Python server on the same data; no MCP server (dropped 2026-12-01) |
| 15 | Remove Python (plan below; `src/`, `pyproject.toml`, `uv.lock`, `crates/py`) and update the docs | fresh install on macOS arm64, Linux x86_64 (native binary; CI ubuntu and the test container) and Windows (CI); an existing data folder opens with no rescan |
| 15b | Installers (plan below; split: 1 the per-user data folder, done: log "Stage 15b-1 and 15b-2"; 2 the starter and Quit, done: same; 3 the packages; 4 the update card per kind, done: log "Stage 15b-4"; 5 the gate, done: log "Stage 15b-5a", and docs): the per-user data folder with a move of the old `data/`, CI builds `setup.exe`, `.dmg` and `.deb` next to the zip, the update card per install kind, the README/GUIDE install and "unsigned" instructions | a fresh install and an update from the previous release on each of the three (CI for the builds, a real run on macOS arm64, Windows and Linux); an old in-app `data/` is moved and opens with no rescan; uninstall leaves the data folder |
| 16 | **2.0.0**: usability and visual pass (list below), then the version bump PR (docs/RELEASING.md) | each change shown as screenshots (light, dark, phone width) before it counts as done |

### 2.0.0: easier to use
The page and CLI stay exactly as they are until stage 14 has proven that the Rust shell gives the same answers.
Only then does stage 16 change what users see, so a port bug can't hide behind a design change. Ideas are
collected here as the stages go:
- First start: one download (stage 15b's installer, or the portable zip); the Setup tab walks through models,
  library and first scan.
- Simpler by default, everything still there: a **Simple / Full** switch (stored in `settings.json`, so the page
  and CLI agree; new data folders start on Simple). Simple shows the everyday path: scan, then genres, colours,
  hype and keys into the DJ app, then sync. Full is the page as it is today. Nothing is removed or turned off, and
  every feature stays reachable from the page.
  - Setup tab: "Get started" open; "Learn from your own work" and "Extra tools" folded under "More" in Simple.
  - Each tab gives its headline answer first; the deeper cards (colour profile, links to the scale, mood by fifth
    of the set, sub-mixes, genre changes at a tempo, ...) go under "Details", folded in Simple.
  - CLI: `--help` lists the handful of everyday commands; `help --all` lists all 30. Every command still works.
  - To settle at stage 16, from screenshots: which cards count as everyday, the switch's name and place, and
    whether Simple also hides options inside the cards it keeps.
- (add more as they come up)

### Stage 4: plan (November 2026)
- **`crates/store`**, plain Rust: cache.db in the same schema (`emb`, `deep`, `user_version` 1 and the column
  migration), keys (sha1 of `CACHE_VERSION|path|size|int(st_mtime)`, with `st_mtime` made as CPython makes it:
  seconds + nanoseconds × 1e-9 in a double, so a time just under a whole second rounds the same way), the float32
  blobs, the `moods`, `instruments` and `extra` JSON text as `json.dumps` writes it (`", "`, `": "`, Python's float
  repr such as `1e-05`, `NaN`, ASCII escapes), `_recover_key` and `prune_cache`. The cache file and version are
  arguments of every call: `tempo`, `mygenres`, `tracklist` and `web` swap `CACHE_DB` and `CACHE_VERSION` at run time.
  - **One SQLite per process.** Python's `sqlite3` is built into the uv interpreter with its SQLite symbols hidden,
    and cues, gridfix, traktor, tempo and collection open cache.db with it. A second SQLite copy in the same process
    on the same file loses POSIX locks when either copy closes the file, which can corrupt it while scan workers
    write (sqlite.org/howtocorrupt.html, 2.2.1). So the store runs its SQL through a small `Sql` trait: the bindings
    back it with Python's own connection while Python is the shell (so pytest tests it on real SQL); a `rusqlite`
    backend comes with the Rust shell (stage 14).
  - `_recover_key` needs mutagen's audio length: a callback, which since stage 5 runs crates/tags' `audio_length`.
- **`crates/analysis`**, the numeric glue in numpy's exact arithmetic: `window_energy_db`, `main_section_mask`
  (numpy's percentile interpolation), the pooled means (`mean(axis=0)` adds row by row in float32; a 1-D float32
  sum is numpy's pairwise sum of each 8192-value reduction buffer, the buffers added in turn), the mood, instrument, voice and extra reductions, `energy_arc`, `energy_curve`
  (`array_split`), `label_scores`, `dj_genre` and `bpm_fit`, `top_styles`, and `fold_bpm`, `round_bpm`, `camelot`,
  `fmt_time`, with Python's `round`. The Python functions keep their names and call Rust when the module has it;
  `python=True` runs the reference. 4b adds `analyze_core` here (needing `nets` and `audio`).
- **Fixed first, in Python:** `label_scores` looped over `set(e) | set(m)` and summed over a set. String hashes are
  random per process, so the ratio for MAEST-only styles changed in its last bits from run to run, and so did the
  order of exactly tied scores in `top_styles`. It now goes in a fixed order (EffNet's classes, then MAEST's), which
  Rust copies.
- **Stays in Python for now:** colour and my-genre prediction (sklearn; stages 6 and 7, through 4b's hooks), the
  mix steps after the timeline (groove summary, highlights, `tracklist.check`, standalone: stage 12, still on
  `AudioPool`), the tempo stretch (Rubber Band), model download and loading, `settings.json`, tools, training.
- **Gates:**
  - `cache` (4a, no audio): on a copy of the real cache.db, every row read by both paths; prune on two copies leaves
    the same rows; recover moves the same keys; every row written again by Rust into a fresh file gives the same
    bytes as Python's put, the JSON text included.
  - `glue` (4a): each file's nets run once, then both glue paths on the same arrays; identical results.
  - `analyze` (4b): both paths on every track and mix in the same process, each with its own fresh cache.db; the
    result's `json.dumps` text (key order included, `analysis_seconds` and `analysed_at` left out) and the cache
    rows identical; the Rust path again on the Python-written cache (the cached-MAEST route) gives the same
    output. Tracks get Traktor's BPM as `genre_bpm`, as `scan` passes it; mixes a timeline, highlights and, where
    there is a history file, a tracklist; about 20 tracks also through a tempo view.
  - A check of the check for each: a changed float, a reordered key and a changed JSON digit are all reported.

### Stage 8c: Beat This!
Not in 2.0.0 (see Decisions): a trial for a later release.

Beat This! comes from CPJKU (MIT code and weights). The final model is 78 MB and the small one 8 MB. It gives
beats and downbeats from 22 kHz mono and needs no DBN.

The trial:
1. Export `final0` and `small0` to ONNX (there is no official export, so probe this first) and run them
   through `ort`.
2. Measure on the test collection, against the Rust BPM and Traktor: whole-BPM agreement, beats against
   Traktor's grid, downbeats against the grid's downbeats and the hand-set cues, and time per track.
3. If it measures better, adopt it behind a flag, downbeats for grids and cues first. It replaces the BPM only
   through the BPM gate and a rescan. If it doesn't, log it in `docs/notes/tried.md`.

### Stage 12b: plan (November 2026)
After 12a, every pure function of tracklist.py, mixreport.py, clips.py, clipdesc.py and standalone.py runs in
Rust (`crates/library` mixes.rs, mixtools.rs, standalone.rs, standalone_find.rs). These still run in Python on the
app's routes, the `analyze --tracklist` job, the Mixes tab report and the `clips` / `clips describe` jobs:
- **tracklist.py, reading the history:** `recording_start`, `_key_name`, `_location_key`, `_local_path`,
  `_tracks_tail`, `_tracks_index`, `read_history`, `_overlap`, `find_history` and `prepare` (with
  `rekordbox.histories` for Rekordbox; `NoHistory`).
- **tracklist.py, `check`:** placing and the key picks are Rust, but the driver is Python: `pool.measure` (rhythm
  and KeyCNN on windows, in `AudioPool`'s processes), `_fit_keys`, `_sound_references` and `_in_view` (cache.db
  and the tempo view's cache, through analysis' globals), `_patch_mean`, `_overlap_share`, `_acts`, the per-track
  rows, `_rejudge_genres` and `summary` (the terminal text, with `_genres` and `_cut`).
- **Not in these four files, but on the same route:** `analysis._mix_steps`, meaning `groove_measure`, `_rounded`,
  `groove_headline` and groove_genre.py's mix side (`analyze`'s driver, `window_starts`, `find_breakdowns`,
  `summarize`, `_tempo_sections`, `_range_fit`, `_ramp`, `genre_evidence`, `why`). `_rejudge_genres` calls
  `groove_headline`. Stage 4 left these to stage 12. One window's features are Rust already (stage 3).
- **mixreport.py:** `load` (with web's `_json_in`), `_library_keys` and `report`, behind `/api/mixes-report` and
  the page data.
- **clips.py:** `suggestions`, `_tool`, `_encoder`, `_duration`, `_cut` (the ffmpeg runs and the movement measure)
  and `main`'s preview and pick flow.
- **clipdesc.py:** `decode`, `Recording.match` (FFT cross-correlation), `clip_files`, `_rise`, `own_sound`,
  `describe`, `save` and `main`'s printing.

These stay Python after 12b: argparse and `jobs.py`'s subprocesses (stages 13 and 14), `web.played_tracks`
(stage 14), `NoHistory` as the exception class the CLI catches (Rust returns its kind and message), and each
`python=True` reference. ffmpeg and ffprobe stay external tools. Rust runs them with the same argv.

Parts, in order. Each part has its own gate step, a plant and a spy, and runs pytest. Parts 1 to 4 need no
audio. Parts 5 and 7 decode recordings, so ask before running them.

| Part | What moves to Rust | Gate |
|---|---|---|
| 12b-1 | tracklist's history reads: the functions listed above, on stage 9's NML reader and `location_paths` (the `_tracks_index` collection read once), `find_history`'s ranking (overlap, not " copy", mtime), `prepare`'s choice and messages, and the Rekordbox branch on stage 10's `history_rows`. To check while porting: `read_history`'s `float(DURATION)`, `int(DECK)` and `float(BPM)` sit outside the `try`, and `find_history` catches only `ParseError`, so one bad attribute may stop the whole lookup. If so, fix it on both sides with a test. | step `tracklist-history`: every history file in a read-only copy of Traktor's History folder, read by both sides (plays identical, datetimes included); `find_history` for each saved mix's start, and shifted starts and lengths; `prepare` on named, unnamed and `--start` recordings, on a Rekordbox copy, and with no file; made-up NMLs (bad STARTDATE, missing or odd attributes, broken XML, non-ASCII paths, a history from another computer resolved through the Tracks index). |
| 12b-2 | mixreport's `load` (`_json_in`'s first-`{` raw decode, newest per recording by mtime, sorted by name), `_library_keys` (read-only URI, stage 9's NFC) and `report` end to end. | step `mixreport`: `report` on logs/ and on copies with teed stderr, broken JSON, non-mix files, equal mtimes, missing or NFD paths, and with no library: identical dicts. |
| 12b-3 | The groove of a mix: groove_genre's mix side (`analyze`'s driver with the windows on threads, plus the summary and evidence functions), `groove_measure`, `_rounded` and `groove_headline`. | step `groove`, with no audio: seeded window-feature dicts through `summarize` and the rest, and every saved mix's own `groove` and scores through `genre_evidence`, `why` and `groove_headline`: identical (floats by repr). The whole driver on real audio runs in 12b-5's gate. |
| 12b-4 | `check` from the measurements on: `_library`, `_sound_references` (cache rows through `crates/store`; the view's cache.db and its version passed in directly, not swapped into analysis' globals), `_patch_mean`, `_overlap_share`, `_acts`, the per-track rows, `_rejudge_genres` (with 12b-3's `groove_headline`) and `summary`. `pool.measure` stays a hook into Python here. | step `tracklist-check` on the 15 saved mixes with a history: one stand-in pool answering seeded BPMs and keys, one replaying the saved tracklist's played BPMs and heard keys; acts and moods seeded to each mix's length; the real library, cache.db and tempo-view rows read-only; edges (no model, empty acts, no view within 3 BPM, a view exactly 3 BPM off, a median speed at `SPEED_GENRE`, no BPMs). Result dict and summary text identical. |
| 12b-5 | The mix's measuring in Rust (the `core` build): `check`'s jobs (rhythm on windows through pipeline's `measure_spans`, KeyCNN on windows through its net) and the groove windows, on threads. `_mix_steps` runs in Rust. Without `core`, `AudioPool` stays. | step `tracklist-real` (slow, only when asked, `--mixes N`): every saved mix with its recording and history, decoded once for both sides. groove, groove_label/why, every dj_genre field, the tracklist dict, the timeline segments' tracks and genres, chapters and the summary text must be identical. Expect at least standalone-real's 13 min. |
| 12b-6 | clips: `suggestions`, `_tool`, `_encoder`, `_duration`, `_cut` (the same ffmpeg argv; movement as numpy's float32 pairwise mean of the frame differences), `main`'s previews (cut, rank, rename) and picks (names, clashes, `--force`, dry run, printed lines). | step `clips`: a stand-in ffmpeg/ffprobe on PATH that logs its argv and writes seeded frames, over each saved mix's highlights × (dry run, previews, picks with numbers and ranges, a clash, `--force`, a video shorter than the clips): argv, output text and the files made or renamed identical. Then one run on a 60 s synthetic video (testsrc plus a sine) with the real ffmpeg: movement identical, files byte for byte if two Python runs give the same bytes (VideoToolbox may not). |
| 12b-7 | clipdesc: `decode` (the same ffmpeg argv), `Recording.match` (float64 running sums as numpy's sequential cumsum; FFT through realfft), `clip_files`, `_rise` (Rust loudness), `own_sound` (analyze_core on the temp WAV), `describe`, `save` (`json.dumps` with indent 2 and `ensure_ascii=False`, atomic replace) and `main`'s lines. | step `clipdesc` (decodes recordings, so ask first): the mix that has `described_clips`, plus clips cut from 3 or 4 recordings at known offsets (at -6 dB, with a fade, one from another mix that must not match, one under 1 s, `--at` with and without an offset). Reports identical. `at` must match exactly, but the scores only after `round(…, 3)`, because realfft and pocketfft round differently (12a-2b-1's exactness rule). Saved JSON byte for byte. |

Stage 12 is done after one closing run: every 12a and 12b step, both real gates (`standalone-real`,
`tracklist-real`) and pytest, then docs/notes/tempo-lexicon-mixes.md updated. That run is stage 12's gate:
identical tracklists, clips and picks on the recorded mixes.

### Stage 13: plan (November 2026, written after 13-4)
Parts 13-1 to 13-4 are in the log. The rest, agreed 2026-11-29:

| Part | What moves to Rust | Stays Python |
|---|---|---|
| 13-5 (done) | `jobs.py`'s pure parts: every action's argument builder, `command_line`, and `setup_status`'s leaf reads (collection.db's counts with `_changed`, the coloured count, tempo views, newest backup, `_sync_undoable`) | the subprocesses, signals and reader threads, the job table and `state`, `app_label` (it reads tempo.loaded and sync.other_name) and the orchestration of `setup_status`/`dj_app_status`/`_new_labels` (it calls modules already in Rust) until stage 14 |
| 13-6 (done) | `names.py`, `keys.py`, `edit.py`, `mygenres.py` | hooks for anything their callers keep in Python |
| 13-7 (done) | `model_files.py`, `comments.py`, `_warnings.py` | the download itself (curl subprocesses, urllib), the warning's text and time stamp |

`update.py` moves with the shell in stage 14. Each part gets its own gate step, a plant, a spy, pytest and
bugs.md notes. Stage 13 closes with the full-scan gate (done 2026-11-29, `--steps fullscan`, dsp/check_fullscan.py): a full
rescan with 8 workers, each side in its own process on a copy of data/ (empty cache.db, no tag writes), the
Python side's workers inside `python_only()` too; the answer, the log lines, collection.db and the CSV identical
on 492 tracks (~30 min per side; clock values masked, progress lines compared as a set since workers finish in
any order). Plant `fullscan` caught.

### Stage 14: plan (November 2026)
Agreed 2026-11-29. The shell is a new binary crate, `crates/app` (`dj-track-analyzer`), linking the crates
directly (not through `crates/py`). Until a command's whole body is Rust, the binary hands it, with the same
arguments, to the Python app (`TRACK_ANALYZER_PYTHON`, default the project's `.venv`), so every command works from
14-1 on and each later part only replaces a hand-off.

| Part | What moves to Rust | Hand-off to Python until then |
|---|---|---|
| 14-1 | the CLI surface: argparse's parsing, help text (usage wrapping, textwrap with its hyphen rules, `COLUMNS`), its error messages and exit codes, the checks `cli.main` makes before starting work (`--chapters`, `train`'s sources, `tag --fields`, `colors`' option pairs, `hold`, `edit`), with the `Library:` note before them | every command's body |
| 14-2 | the host layer the crates' hooks need: `Sql` on rusqlite, `HOME` and settings, logging, the Traktor-running check; then the commands whose parts are all Rust (`styles`, `stats`, `export`, `hold`, `edit`, `names`, `tag`, `untag`, `regenre`, `mixes`, `traktor`, `hype`, `set`, `crates`, `tempo`, `sync`) | the analysis, training and job commands |
| 14-3 | `scan`, `keys`, `colors`, `cues`, `grids`, `train`, `analyze`, `clips` (workers as processes of the binary) | |
| 14-4 | `web` (every route's JSON equal to the Python server on the same data), jobs' subprocesses (split 14-4a..d below) | |
| 14-5 | `update`, `setup`, `install` (`serve`, the MCP server, was dropped 2026-12-01: not needed) (done: log "Stage 14-5") | |
| 14-6 | the Rekordbox hand-offs left by 14-5 (done: log "Stage 14-6a"); then launchers, CI, tests ported; the user Docker image dropped (split 14-6a..e below) | |

Stage 14-6's split, agreed 2026-12-01:

| Part | What |
|---|---|
| 14-6a | the last Rekordbox hand-offs (done) |
| 14-6b | CI builds the binary (`cargo build --release -p app --features tf`) on macOS, Linux and Windows against the .venv's PyAV FFmpeg and TF 2.15 libraries, runs `cargo test -p app`, and puts it in the release zip; shipping our own libraries waits for stage 15 (done: log "Stage 14-6b") |
| 14-6c | conftest's `cli()` and the 6 CLI-driving test files run the binary (done: log "Stage 14-6c") |
| 14-6d | the launchers run the binary (keeping `uv sync` and the exit-75 loop); tests.yml's launcher steps (done: log "Stage 14-6d") |
| 14-6e | the user Docker image dropped (compose's app service, data-docker/, the README section, the update card's Docker case); the test container stays (done: log "Stage 14-6e") |

Gate for each part: `check.py --steps cli` (dsp/check_cli.py) runs both CLIs on the same arguments: every
command's `--help` at several widths, parses (the parsed values dumped as JSON, `DJTA_PARSE_ONLY=1` on the Rust
side), argparse's errors, and the pre-work checks; output and exit codes identical. `doc_drift.py` reads the
options from both CLIs and must find no option one has and the other lacks (both until Python goes in stage 15).

Stage 14-3's split, agreed 2026-11-30:

| Part | What moves to Rust |
|---|---|
| 14-3a-1 | workers as processes of the binary (DJTA_WORKER=<kind>: jobs on stdin, a JSON line per result, any order, as `imap_unordered`), the binary built with the decoder (`ffmpeg` feature), `keys` |
| 14-3a-2 | `grids check/show/apply` (scipy's butter + sosfiltfilt ported exactly, measure, classify, the cache, find_stem) |
| 14-3a-3 | `cues switch/scan/show/apply` (the spectra, bars, wave, features, suggest with loop ideas, corrections, alternatives; `parts_available` = torch and demucs found in the venv's site-packages, no Python run) |
| 14-3b | `cues train` and `colors` (every action: train with the deep pass, review with its questions, explain, apply, guessed, kept, switch), split 2026-11-30: |
| 14-3b-1 | `cues train` (labels, the folds, picks and loop ideas scored, train_lengths, measure_switch with track_hash, the bundle as ml.save writes it) |
| 14-3b-2 | colour prediction (color_inputs, color_features, color_position, predict_color, color_confidence, describe_position, refresh_predictions), `colors switch`, `guessed`, `review` (`--kept`, `--ask`, `--planned`), `train` |
| 14-3b-3 | `colors explain` (done: log "Stage 14-3b-3") |
| 14-3b-4 | `colors apply` (done: log "Stage 14-3b-4") |
| 14-3c | `analyze`, `scan`, `train`, split 2026-11-30: |
| 14-3c-1 | `analyze` for a track (the TensorFlow models in the binary: `tf` feature; done: log "Stage 14-3c-1/2") |
| 14-3c-2 | `scan` (the scan loop's hooks, the `scan` worker kind; `colors apply` on the same host; done: log "Stage 14-3c-1/2") |
| 14-3c-3 | a mix: `analyze --tracklist`, the mix steps after the timeline (tracklist prepare/check, standalone, chapters, highlights, summary), the scan worker's mix rows (done: log "Stage 14-3c-3"; Demucs and Rekordbox's history still Python's) |
| 14-3c-3b | stage 8b: Demucs (htdemucs) as ONNX for `--standalone-separate` and cues' loop parts, so no Python is left there (user, 2026-11-30: a complete rewrite). Stage A: the export and its check; B1: `crates/demucs`; B2: the loop-parts measurements, the parts cache, the model download, the hand-off removed (both done: log "Stage 14-3c-3b") |
| 14-3c-3c | `analyze --tracklist` and `scan` with Rekordbox chosen (Rekordbox's History playlists; the scan's Rekordbox reads) (done: log "Stage 14-3c-3c") |
| 14-3c-4 | `train` (done: log "Stage 14-3c-4"; Rekordbox chosen with `--traktor-playlist`/`--traktor-genre` still Python's) |
| 14-3d | `clips` and `clips describe` in the binary (their pure parts moved in stage 12; ffmpeg's argv, the movement, `Recording.match` shared with crates/py through `library::clipcore`; a clip's own analysis on the binary's analyze_file, `tf` feature) (log "Stage 14-3d") |

Stage 14-4's split, agreed 2026-12-01 (`web` stayed handed to Python until 14-4d, the Rust server running with
`DJTA_WEB=rust` and a route not ported yet answering 501; since 14-4d `web` is the binary's own):

| Part | What moves to Rust |
|---|---|
| 14-4a | the server shell (axum on tokio, each handler on `spawn_blocking`, a cancel token set when the browser drops the request; the router, trusted hosts, the page and its included files, `/export` and `web --export`, `/api/doing` answered off the pool) and every read-only JSON route |
| 14-4b | the write routes (holds, edits, colour marks, cue and grid approvals and writes, undo, settings, samples) (done: log "Stage 14-4b") |
| 14-4c | the media routes (audio, mix audio, loops, the deck's stretch, the wave, loop parts, mix upload, standalone export) (done: log "Stage 14-4c") |
| 14-4d | jobs' subprocesses and the update routes (the gate reads GitHub's answer from a local fixture file); `web` no longer handed off (done: log "Stage 14-4d") |

Gate `webread` (dsp/check_native.py): both servers started at once on free ports, each on its own copy of a cut
data/ and HOME; one JSON case list sent to both; status, content type and JSON compared (clock times, ports and
temp paths masked), binary bodies by sha256. A route-coverage check (Starlette's `build_app().routes` against the
binary's `web --routes`) fails on a route missing from Rust or a ported route without a case.

The deep pass (MAEST, moods, instruments, extras) and `apply`'s scan need the TensorFlow models and analyze_file in the
binary, which come with `scan`/`analyze`: until then `colors train` and `apply` run natively only when nothing is
missing from the deep cache and the scan finds nothing new, and are otherwise handed to Python whole (agreed 2026-11-30).

Each gets a gate group per command in dsp/check_native.py on a mini library of real tracks; full-collection runs
only when asked for.

### Stage 15: plan (December 2026)
Agreed 2026-12-01. What still ties the binary to Python when stage 14 ends:
- **Hand-offs:** 399 `hand_off()` points in crates/app, plus about 120 `Unsupported` errors in crates/library and
  crates/tags that end in the same hand-off. Most are type or shape checks (a value that isn't the expected text, a
  JSON of another form) where Python would raise. A few are old data formats. Known whole-command ones, on no
  gate's path: `colors` with Rekordbox chosen (colors.rs, colorexplain.rs) and `train` with Rekordbox chosen and
  Traktor sources (genretrain.rs); 15-1 lists them, 15-4 ports them.
- **Old models:** 1.x saved trained models as `my_colors/my_cues/my_genres.joblib` (pickle), which only Python reads.
- **Libraries:** FFmpeg and TensorFlow come from the .venv's PyAV and tensorflow wheels (TF on macOS: 570 MB, 128 MB
  compressed); onnxruntime is linked statically by `ort`.
- **Files under `src/`:** the binary reads `web/`, `starter/`, `groove_genre/` and `dj_genres.json` there
  (`host::package()`); `spec.rs` is generated from cli.py.
- **Tests and gates:** 58 of the 63 pytest files, 26 `dsp/check_*.py` gates and the skills' scripts import
  `dj_track_analyzer`.
- **1.x updates:** a 1.x page that updates to 2.0 stops with exit 75, and its launcher loop (or, without one,
  web.py's `_start_again`) runs `uv sync --inexact` then `uv run dj-track-analyzer web` in the new folder.
  With no Python package there, it fails ("Couldn't install the analyzer's Python packages").

Decisions (2026-12-01):
- **TensorFlow is downloaded on first use**, like the models: the libraries of the pinned wheels (the same bits the
  gates ran on), one archive per system in a GitHub release asset with its sha256 in `model_files`, unpacked into
  the data folder. `crates/nets` loads it with dlopen/LoadLibrary (`libloading`, the 27 C functions it uses)
  instead of linking it, so the binary starts without it and the zip stays one small download for all systems.
- **FFmpeg ships in the zip** next to each binary in `bin/<system>/` (rpath `@executable_path` / `$ORIGIN`, the
  same folder on Windows), taken from the pinned PyAV wheels. Its licence is checked first (LGPL needs the notice
  and a pointer to the source; a GPL build would need another source). Checked at 15-5c: FFmpeg reports
  LGPL-3.0-or-later but links x264 and x265 (GPL-2.0-or-later). The app is AGPL-3.0 and already ships GPL code
  (the FFTW port), so the wheels' files ship as they are, under GPL-3.0 together, with the licence texts and each
  library's source in `licenses/ffmpeg/` (an LGPL-only build of our own was the alternative, not needed).
- **1.x `.joblib` models are read in Rust:** a small pickle reader (the protocol subset joblib writes, its
  `NumpyArrayWrapper` arrays, the classes in our bundles) turns each into the `.json` that `ml.save` writes, once,
  so nothing has to be trained again and the picks stay the same.
- **A compat shim for 1.x launcher loops:** the 2.0 zip keeps a stub `pyproject.toml` (no dependencies) and a
  few-line `dj_track_analyzer/cli.py` that execs the binary with the same arguments. Only an old launcher or
  `_start_again` reaches it; the new launchers run the binary directly. Removed in a later release.
- **Tests:** port only the behaviour tests nothing in Rust covers (approved for 14-6), and turn a last full gate run
  into golden files. Committed goldens come only from the made-up test library and synthetic files, never from a
  real collection. Goldens from real-data copies stay local (gitignored) for the developer's own runs. Dropped
  tests are listed in the log.
- **Confirmed when 15-3 started (2026-12-01):** Python is deleted at the end of this stage, so a Python bug found
  from 15-3 on (a traceback where the binary now gives a message) is fixed in Rust only, with a test and a bugs.md
  line.
- **Dev tools** may stay Python when they run on plain `python3` and don't import the app (`scripts/bench.py`,
  `ref_index.py`). The ones that only make sense with the Python app go: `gen_cli_spec.py` (spec.rs becomes the
  source), `export_models.py`, `convert_keynet.py` and `make_starter.py` (the starters stay as their JSON).

| Part | What |
|---|---|
| 15-1 | Inventory. The whole pytest suite and every gate group's Rust side run with `TRACK_ANALYZER_PYTHON=/nonexistent DJTA_WHY=1`: each failure is a hand-off reached on a tested path. Every hand-off point listed with file:line and its class: A, old data (joblib, bundles from before the paths were stored, approvals from before `cue_written`, `ml._enc`'s `__dict__` counts, formats the version can't read); B, Python's own error; C, a case Rust doesn't do yet. Table in the log (done: log "Stage 15-1"; table in docs/RUST-handoffs.md, removed in 15-9: git history) |
| 15-2 | Class A: the joblib reader (`crates/ml`) and the other old formats. Gate: the Rust conversion equals `ml.save`'s JSON byte for byte on the starters' `.joblib`, copies of real models and synthetic bundles of each kind; the old-format cases equal Python's result. The `.joblib` files are kept after the conversion (see Decisions: the way back to 1.x) (done: log "Stage 15-2") |
| 15-3 | Class B: each becomes a one-line message and exit 1 (CLI) or the JSON error the page shows (web), worded from Python's exception, without a traceback. Unit tests per kind (done: log "Stage 15-3") |
| 15-4 | Class C: whatever 15-1 finds, each with a gate case against Python. After this, `hand_off()` is reached by nothing a test or gate runs (split 15-4a..: a edge rows + repr, b non-UTF-8 names, c Windows rows, d the real rows that don't analyse, e the colours' deep pass and scan done; f `tempo scan/refresh` and `--lexicon`) |
| 15-5 | Libraries (split: a `crates/nets` on dlopen, done: log "Stage 15-5a"; b TF's download, done: log "Stage 15-5b"; c FFmpeg in `bin/<system>/`, done: log "Stage 15-5c"; d app-build.sh and CI without the .venv (`TRACK_ANALYZER_NO_VENV=1`), the Intel Mac choice, Windows' TF build checked on CI, and the VC++ 2015-2022 runtime on Windows: Google's tensorflow.dll imports MSVCP140, VCRUNTIME140 and VCRUNTIME140_1, the binary VCRUNTIME140; shipped beside them or installed by 15b's setup.exe; done: log "Stage 15-5d"): `crates/nets` on dlopen; TF downloaded from its original sources (Decisions) by `setup` (the Setup tab's models step), pinned in `model_files`; FFmpeg in `bin/<system>/`; app-build.sh and CI without the .venv; the Intel Mac choice settled here (see Decisions: an `x86_64-apple-darwin` build with these gates run on it, or Intel dropped with the 1.x update card saying so). Gate: the nets, decode and demucs groups identical with the downloaded TF and shipped FFmpeg, from a copy with no .venv (macOS here, the Linux container, Windows CI) |
| 15-6 | Files out of `src/`: `web/`, `starter/` (JSON only), `dj_genres.json` move to `resources/` beside `bin/`, which `host::resources()` finds in a zip and in a checkout; `spec.rs` becomes hand-edited (header says so). `groove_genre/` stays (Python imports it, Rust doesn't read it): it goes with `src/` at 15-9 (done: log "Stage 15-6") |
| 15-7 | Tests: map each pytest test to the Rust test or gate that covers it; port the rest as Rust unit tests or integration tests in `crates/app/tests/` on conftest's made-up library (its builder ported; a stand-in analysis behind a test-only switch, as `fake_analysis`). Split by test file when it starts. The map: docs/RUST-tests.md (split: a the map, the harness (`tests/common/`, the `stand-in` feature) and the Traktor/CLI end-to-end files, done: log "Stage 15-7a"; b Rekordbox (a master.db builder: b1 the builder, test_rekordbox.py and test_rekordbox_write.py, done: log "Stage 15-7b1"; b2 cues, grids, sets, done: log "Stage 15-7b2"); c sync and the writers' bookkeeping, done: log "Stage 15-7c"; d the page, done (d1 the jobs and Setup: log "Stage 15-7d1"; d2 model switches, your genres, update, standalone's page tests: log "Stage 15-7d2"); e pure units, done (e1 anlz_splice to jobs_rust: log "Stage 15-7e1"; e2 mixtools_rs to warnings: log "Stage 15-7e2"); f DSP and mix units, done: log "Stage 15-7f"; all of 15-7 done) |
| 15-8 | Goldens: a last full run of every gate group with a fresh Python side (`NATIVE_FRESH=1`, a heavy run: ask first); the chosen groups' outputs on test data saved as golden files the Rust tests compare against (CLI help/parse/errors, NML writer lines, web JSON, tag bytes on synthetic files). The real-data ones go in a gitignored folder (done: log "Stage 15-8") |
| 15-9 | Remove Python: `src/` (but the shim: `pyproject.toml` a stub that keeps the version, and `src/dj_track_analyzer/cli.py`, which runs the binary for a 1.x launcher; 15-10 tests it), `uv.lock`, `crates/py` (and `library/warnlog.rs`, which only it calls), `dsp/pyproject.toml`, `dsp-wheels.yml`, `tests/*.py`, the `dsp/check_*.py` gates and `*_side.py` (but `check_native.py` and the `check_rekordbox.py` and `check_traktor.py` it imports, kept for the real-data goldens' replay, `NATIVE_GOLDEN=1`, on the local .venv and the Python app frozen in `goldens-local/app/`: 15-8; and `check_windows_paths.py`, standard library only), the scripts above (but `dsp/demucs_export.py`, kept as `htdemucs.onnx`'s provenance; `readme_shots.py` starts the binary's `web`); in crates/app `hand_off`, `TRACK_ANALYZER_PYTHON`, `DJTA_WHY`, `DJTA_NATIVE` and the hand-off meaning of `Unsupported` (the variants stay, as worded errors); a build without TF or the decoder says so in one line; TensorFlow only from `TRACK_ANALYZER_TENSORFLOW` or the data folder's download (no .venv wheel, no wheel comparison); launchers without uv; the hints say `dj-track-analyzer …`; CI (tests.yml, app.yml, docker.yml; release.yml calls them) on cargo only (tests.yml also runs `ref_index.py --check`, which test_ref_index.py ran); the Docker test image on Rust; the skills' scripts on the binary or the Rust sources (`doc_drift.py` reads the binary's help) |
| 15-9b | The repo becomes the app's own (`puppi3s-track-analyzer`). The rename on GitHub is the user's step, taken when this part starts: GitHub then redirects the old name's git, API and release-download URLs, but not its Pages site (the guide's address changes). `track-analyzer/*` moves to the root with `git mv` (the untracked `data/`, `logs/`, `target/` and `*.local.md` follow by hand; if the local `dj-tools` folder is renamed too, Claude Code's project memory, kept under a path made from the folder's, moves with it); the two `.claude/skills` merge (the root copy lacks `post-mix`); the root README and `site/index.html` give way to the app's; CI's path filters, `working-directory` lines and release.yml's `HEAD:track-analyzer` follow; the shim's stub `pyproject.toml` is committed at the root (15-10 needs it there). URLs to the new name: `REPOS` with it first (webjobs.rs), `DEMUCS_URL`, the page's source and "report it" links, README, GUIDE, RELEASING; the Demucs asset (`models-demucs-1`) is uploaded under it (TF has none: it comes from PyPI and Google). No repo may ever be created under the old name: that ends the redirect 1.x's update check and its uv index (`releases/expanded_assets/dsp-v0.5.0` in 1.x's pyproject.toml) rely on, checked with curl after the rename; the `dsp-v…` releases stay while 1.x is in use. Gate: every workflow green from the new paths, `cargo test`, the app running from a fresh clone (done: log "Stage 15-9b") |
| 15-10 | The 1.x update path: the shim, and a check of what 1.x's `install_zip` does with files missing from the new zip. On an Intel Mac the shim stops with the launcher's message (Intel Macs stay on 1.5, Decisions) instead of failing to find a binary. Gate: a v1.5.0 zip install (temp folder, a copy of a data folder, its own HOME) updated from its page to the 2.0 candidate zip (release answer from a local fixture) ends with the binary serving the page, `scan` finding nothing new and the `.joblib` models converted (and kept); and a 1.x git clone updated from its page to the 2.0 candidate commit: its `data/`, `logs/` and own files follow the app to the root (`update._moved_to_root`, which looks for the root's `pyproject.toml`), and the page tells it to start from there: macOS here on a copy of real data; Linux and Windows in CI on made-up data (gate-1x.yml) (done: log "Stage 15-10") |
| 15-11 | (split: a the docs, done: log "Stage 15-11a"; b the gate, done: log "Stage 15-11b") Docs (README's install without uv, the first-start download, GUIDE, docs/commands, CLAUDE.md's file table as crates, notes/*.md's `.py` references, THIRD-PARTY.md: TF Apache-2.0, FFmpeg's licence and source, ORT MIT, the Rust crates, WINDOWS.md, RELEASING.md, CHANGELOG, the update-docs skill), then the stage gate: a fresh install from the CI zip with no .venv and no uv on PATH on macOS arm64, Linux x86_64 (CI and the test container) and Windows (CI); an existing data folder opens with no rescan |

15-1 to 15-4 come first, while Python can still be compared. 15-7 and 15-8 come before 15-9. 15-9b comes right after 15-9 (with `src/` gone there is less to move) and before 15-10, 15-11 and 15b, which would otherwise write the old paths and URLs into the update path, the docs and the installers. Uploading the release
assets (Demucs' `models-demucs-1`, still waiting; TF needs none, see Decisions) is a step the user takes or approves.

### Stage 15b: plan (December 2026)
Agreed 2026-12-01; details settled when the stage starts.
- **Data folder:** `home()` is `TRACK_ANALYZER_HOME`, else the per-user folder (`%LOCALAPPDATA%\Puppi3's Track
  Analyzer` on Windows, `~/Library/Application Support/Puppi3's Track Analyzer` on macOS, `$XDG_DATA_HOME` or
  `~/.local/share/puppi3s-track-analyzer` on Linux). No more fallback to the build machine's project folder
  (today `CARGO_MANIFEST_DIR`, fixed at compile time). On first start an app-folder `data/` (zip or checkout) is
  moved there once, with a note in the log; a git checkout keeps its own `data/` for development.
- **Packages** (built in release.yml, attached next to the zip):
  - Windows: Inno Setup, per-user into `%LOCALAPPDATA%\Programs` (no admin prompt), Start-menu entry, uninstaller.
  - macOS: an `.app` (the binary and its TF/FFmpeg libraries in `Contents/`) in a `.dmg`, ad-hoc signed only.
  - Linux: a `.deb` (`cargo-deb`), binary in `/usr/bin`, libraries in `/usr/lib/puppi3s-track-analyzer`, a
    `.desktop` entry.
  - The zip stays as the portable download and updates itself as today.
- **Starting:** an installed copy has no launcher script. The binary itself opens the page in the browser, and on
  an update restarts itself (or the installer restarts it) instead of the exit-75 loop.
- **Updates:** `install_kind()` gains `win-installer`, `mac-app` and `deb` beside `git` and `zip`. The release
  check, channels and `AFTER` steps are unchanged; what differs is the asset and the last step:
  - `win-installer`: download `setup.exe`, check its sha256, run it with `/SILENT`, quit; it starts the app again.
  - `mac-app`: download the `.dmg`, check it, swap the `.app` (old one kept in app-backups), start again. If
    `/Applications` isn't writable, the card links the download instead.
  - `deb`: the card links the new `.deb` with the `sudo apt install ./…deb` line; nothing is written under `/usr`.
  - Going back: "Go back to …" isn't offered for a 1.x backup (see Decisions); the card shows the way back by hand.
- **Unsigned:** downloads carry the quarantine flag on macOS and Mark-of-the-Web on Windows. The swap and the
  silent setup must still work with them (to check early in the stage); the first-install instructions go in
  the README, GUIDE and the release notes.

Settled when the stage started (user, 2026-12-05):
- **No window, Quit on the page:** an installed copy runs `web` in the background (no console, no Dock icon:
  `LSUIElement`); starting it again while it runs only opens the page; the page's Quit button stops it.
- **`logs/` goes into the data folder** (zip and installers; moved with `data/`). A git checkout keeps its own `data/`
  and `logs/`.
- **15b-3 (user, 2026-12-05):** a package names itself in a one-line `INSTALL_KIND` file in its app folder; the
  packages are built by app.yml on every push (artifact `package-<system>`), release.yml attaches them; the icon is the
  puppi3 puppy with an equalizer badge in the colour scale (`packaging/icon/`); Linux gets the `.deb` (a Flatpak is in
  IDEAS.md with its costs), with the starter and `dj-track-analyzer` both linked from `/usr/bin`.
- **15b-5 (user, 2026-12-05):** split in a (the gate, first) and b (the docs, written with what the gate found).
  The package gate updates between two packages of one build (2.0.0 and 2.0.1, `PACKAGE_VERSION`), since no
  earlier release has installers. A 1.x zip user who installs a package directly gets an empty app: docs only
  (update 1.x through its card first, whose 2.0 start moves `data/`, or copy it by hand), no new code. docs/commands
  defines "the data folder" once (the three places, and the Setup tab's footer) and the pages say "… in the data
  folder" instead of `data/…`.

| Part | What |
|---|---|
| 15b-1 | The per-user data folder: `host::user_home` (the three places above; `TRACK_ANALYZER_HOME` still wins), `default_home` (a checkout's `data/`; else the per-user folder, or the app folder's `data/` while it hasn't moved, so a failed move never shows an empty app), `settle_home` at every start but jobs' (a zip's `data/` renamed, or copied and removed across drives, into a missing or empty per-user folder; `logs/` files but `.gitkeep` into its `logs/`; a line on stderr; an already used per-user folder is never written over), `host::logs()` as the `--logs` default. The gates (gate_fresh_install.py, gate_1x_update.py) look for the data in the per-user folder under their own HOME and LOCALAPPDATA (done 2026-12-05) |
| 15b-2 | Starting without a launcher: `crates/starter` (`puppi3s-track-analyzer`, std only, beside the binary; the launchers' loop with no window, `<data>/logs/web.log`, a message box when the page stops with an error), `DJTA_PRINT_HOME`, POST /api/quit and the Setup tab's Quit button with a "stopped" card (done 2026-12-05) |
| 15b-3 | The packages, built in CI and attached by release.yml next to the zip: Inno Setup `setup.exe` (per-user, Start-menu entry on the starter, uninstaller that leaves the data folder), the `.app` in a `.dmg` (the starter as `CFBundleExecutable`, `LSUIElement`, ad-hoc signed), the `.deb` (cargo-deb; the binaries and libraries in `/usr/lib/puppi3s-track-analyzer`, the starter linked from `/usr/bin`, a `.desktop` entry). `install_kind()` tells them apart |
| 15b-4 | The update card per install kind (above), and the page's launcher wording ("close the analyzer's window", "double-click Start …") for installed copies (done 2026-12-05) |
| 15b-5 | (split: a the gate, `scripts/gate_packages.py` and gate-packages.yml, done 2026-12-05: log "Stage 15b-5a"; b the docs) Docs (README/GUIDE install, the data folder's place, the "unsigned" steps, the way back to 1.x by hand, docs/commands' `data/…` paths) and the gate: a fresh install and an update from the previous release with each package (CI for the builds, a real run on macOS arm64, Windows and Linux); an old in-app `data/` moved, opening with no rescan; uninstall leaving the data folder |

## Risks
- The Apple Silicon build of libtensorflow. Probe B showed that the `tensorflow-macos` 2.15.0 wheel's own
  library works and is bit-identical. Still open: ship it as is (about 610 MB on disk) or build a smaller one
  from source in CI, which would need probe B run again.
- The FFmpeg libraries to ship. Probe C ran on the PyAV wheel's own FFmpeg 8.1.2 build; one built by us must
  be checked with the probe again (float decoders can change in the last bits with the build).
- HistGradientBoosting written from scratch (stage 8).
- Rekordbox's SQLCipher key and ANLZ writes (stage 10), and NML written byte for byte (stage 9).
- SQLCipher's crypto differs per platform (stage 10a): CommonCrypto on macOS, the system libcrypto on Linux, a
  vendored OpenSSL on Windows. All three must open the same master.db (the key derivation is SQLCipher's own); the
  Linux and Windows builds are not checked against the real library yet, and a Linux machine needs libssl-dev to build.
- Install size: libtensorflow is about 100 MB, onnxruntime about 20 MB, plus the FFmpeg libraries. They are
  downloaded like the models, and the total is still far smaller than today's Python environment.

## Log
- **Stage 0, workspace (November 2026):** done.
  - `dsp` is a plain library. Loudness moved into `dsp/src/loudness.rs`, and the modules the bindings use
    are `pub`.
  - The bindings are in `crates/py`. `Cargo.lock` and the release profile moved to the workspace root.
    `dsp/pyproject.toml` builds the wheel through `manifest-path`.
  - The CI path filters include `crates/` and the workspace files.
  - Check: the old and new wheels were built side by side (Linux arm64, Docker) and every function was
    called on seeded test signals. That is 30 fingerprints, covering loudness in every contraction, both
    resamplers, mels, FFTs, key with its steps, and BPM with its parts. All identical.
- **Stage 0, probe A (November 2026): TF 2.15 C on Linux x86_64 is bit-identical with Python TF 2.15.**
  - Code: `scripts/probes/tf-c/` (`run.sh <tracks.txt> <work dir>`). It is its own Cargo workspace, outside the
    build. `dump.py` decodes each track as the app does, runs `analysis.Graph`/`Head` and records every tensor
    fed to a session and every tensor it returned. The Rust side (raw C API, about 20 `extern "C"` functions, no
    crate) imports the same `.pb` files with no prefix and default session options, feeds the same bytes and
    compares the outputs.
  - Setup: Docker linux/amd64 (emulated by Rosetta on Apple Silicon: AVX2, no AVX-512), 10 CPUs.
    `libtensorflow-cpu-linux-x86_64-2.15.0` from Google against the `tensorflow==2.15.0` wheel, numpy 1.26.4,
    PyAV 18.1, `track-analyzer-dsp` 0.5.0.
  - Result: 20 tracks of the test collection (3 to 8 min each) gave 292 session runs: 116 EffNet batches of 64
    patches (`discogs-effnet-bs64-1`), 116 style-head batches (`genre_discogs400`, 64 rows each except a shorter
    last one), and 60 MAEST patches with both outputs (predictions and layer-7 embeddings). Every output was identical in shape and bytes.
  - Time per track, inside the session run (emulated, so only the ratio counts): C 19.5 s, Python 20.1 s.
    EffNet took 2.3 s against 2.6 s, MAEST 17.2 s against 17.5 s, the style head 0.01 s. Loading the graphs
    took 0.2 s (EffNet) and 0.7 s (MAEST). Both libraries warn the same way about `grad_x`/`grad_y` attributes
    in MAEST's `BatchMatMulV2` nodes; the warning is harmless.
  - Not covered: real x86 hardware with AVX-512, where oneDNN may pick other kernels. Both libraries are TF 2.15
    and should pick the same kernels on the same CPU, but that is not checked. A rerun on a native Linux x86_64
    machine would settle it.
  - For stage 1: the raw C API was enough and small. The `tensorflow` crate is still an option for `nets`.
- **Stage 0, probe B (November 2026): TF 2.15 C on macOS arm64 is bit-identical with Python TF 2.15.** The fallback
  worked, so no source build was needed.
  - The library: in TF 2.15 the C API is not in `_pywrap_tensorflow_internal.so` (it exports no `TF_*`
    symbols). It is in the wheel's `libtensorflow_cc.2.dylib`, which exports 309 `TF_*` symbols, all 20 that the
    probe uses among them. That library needs only `libtensorflow_framework.2.dylib` next to it, libc++ and system
    frameworks. It has no Python dependency, so it can be unzipped from the wheel and shipped on its own. Size
    on disk: 570 MB plus 39 MB for the framework.
  - Code: `scripts/probes/tf-c/run-mac.sh <tracks.txt> <work dir>`, natively, with the app's own `.venv`. It links
    the wheel's dylibs into `<work>/lib` as `libtensorflow.dylib`, and `build.rs` adds an rpath on macOS. The
    same `dump.py` and `src/main.rs` as probe A.
  - Setup: MacBook Pro M1 Pro (8 performance and 2 efficiency cores), macOS 26. `tensorflow-macos==2.15.0`,
    numpy 1.26.4, Python 3.11, default session options on both sides.
  - Result: the same 20 tracks as probe A (5.6 min of audio on average) gave the same 292 session runs: 116
    EffNet, 116 style-head and 60 MAEST runs. Every output was identical in shape and bytes.
  - Time per track, inside the session run: C 5.3 s, Python 5.2 s. EffNet took 1.10 s against 1.08 s, MAEST
    4.17 s against 4.08 s, the style head under 0.01 s. That is a tie within noise; a 1-track run before had C
    ahead. Loading the graphs took 0.0 s (EffNet) and 0.2 s (MAEST). The whole probe (both halves, 20 tracks)
    took 4 minutes. Same harmless `grad_y` warning as probe A.
  - Across platforms (an aside, not a gate): for the first track, the Mac's mel inputs to EffNet and MAEST are
    byte-identical with probe A's Linux ones, but the outputs differ at float rounding: about 1e-6 of the
    largest value (EffNet, styles, MAEST predictions) and 3e-6 (MAEST embeddings). The CPU kernels differ, so
    Mac and Linux results were never bit-equal, today included. Each platform stays equal to its own Python.
- **Stage 0, probe C (November 2026): `ffmpeg-next` decoding is bit-identical with PyAV 18.1.**
  - The libraries: PyAV 18.1 bundles FFmpeg 8.1.2 (libavcodec 62.28.102); Homebrew's `ffmpeg` is 9.1
    (libavcodec 63) and its `ffmpeg@8` is 8.1.3, so neither could stand in. The probe links the wheel's own
    dylibs (`av/.dylibs`), so both halves run the same FFmpeg binaries. Building against them needs headers of
    the same major.minor: those of the `ffmpeg@8` bottle (62.28.103), unpacked without installing it. The wheel's
    dylibs keep delocate's placeholder install names (`/DLC/av/.dylibs/...`), which `run-mac.sh` swaps for
    the real paths with `install_name_tool`.
  - Code: `scripts/probes/ffmpeg/` (`run-mac.sh <tracks.txt> <work dir>`, natively, with the app's `.venv`).
    It is its own Cargo workspace, with `ffmpeg-next` 8.1.0 (`codec`, `format` and `filter` only) and `dsp` as a
    path dependency. `dump.py` runs `analysis.load_audio` and saves the stereo, 44.1 kHz and 16 kHz arrays.
    `src/main.rs` repeats `_av_decode` call for call: the fresh fixed-point `mp3` decoder; `flags2=+skip_manual`
    for AAC and Opus; frame and slice threads; PyAV's demux, with its empty packet at the end to drain; PyAV's
    decode error rules (a receive error after some frames keeps them); AudioResampler's libavfilter graph for u8,
    s64 and more than 2 channels; the s16/s32 scaling in float32; the Opus length cut. Then come `mono_mix` and
    `dsp`'s two resamplers with the bindings' defaults.
  - `make-formats.sh` cuts 45 s from two tracks into every format and layout `_av_decode` treats differently
    (encoded with Homebrew's ffmpeg 9.1; the encoder doesn't matter). That is FLAC 16-bit and 24-bit/96 kHz; WAV
    s16 at 48 kHz, s24, s32, f32, f64, u8, mono, mono at 8 kHz and 5.1; AIFF; ALAC 16 and 24-bit; AAC stereo and
    mono; AC-3 5.1; Opus stereo and mono; Vorbis; WMA; MP3 at 48 kHz, mono at 22.05 kHz and stream-copied; s64
    PCM in Matroska; and an MP3 damaged with 40 bursts of junk bytes.
  - Setup: MacBook Pro M1 Pro, macOS 26, Python 3.11, numpy 1.26.4, `track-analyzer-dsp` 0.5.0.
  - Result: 48 of 48 identical (stereo, 44.1 kHz and 16 kHz arrays, rate and channel count). That is the 20
    tracks of probes A and B (all MP3, 5.6 min on average), the test collection's only 2 WAVs (short samples)
    and the 26 format files. On the damaged MP3, 34 packets were skipped as invalid data on both sides.
  - Check of the check: with the float MP3 decoder swapped in (`PROBE_FLOAT_MP3=1`), both MP3s in a smoke run
    came out as different (almost every sample, by up to 0.03), and the other formats stayed identical.
  - Time per track (the 20 tracks): decode Rust 0.41 s against Python 0.43 s; all of `load_audio` 0.48 s against
    0.49 s. FFmpeg does the work on both sides, so this is a tie. The whole probe (both halves, 48 inputs) took
    26 s.
  - Not covered: FFmpeg built by us. The app would ship its own FFmpeg 8.1.2 libraries. Another build
    (configure flags, compiler, assembly on or off) could change float decoders' last bits (AAC, Opus, Vorbis,
    AC-3), so the build that ships must be checked with this probe. Linux and Windows are not run either; PyAV's
    wheels bundle the same version there, so the same probe should carry over.
  - For stage 1: `ffmpeg-next` 8.1 covers it, with raw `ffi` for the fields it doesn't wrap (`pkt_timebase`,
    `thread_type` with both kinds, `ch_layout`, `extended_data`).
- **Stage 1, decoding (November 2026): done. The Rust decoder is bit-identical with PyAV on every file.**
  - Code: `crates/audio` (ffmpeg-next 8.1.0), the probe C decoder as a library: `decode` is `analysis._av_decode`,
    and `decode_stems` is `standalone.decode_stems`. The stem reader takes streams 1 to 4 of a stem file through
    PyAV's AudioResampler graph to mono float at 44.1 kHz in one pass, with PyAV's default decoder threads
    (slice), and fails on invalid data as PyAV does. The crate is a workspace member but not a default member,
    so a plain `cargo build` or `cargo test` doesn't need FFmpeg.
  - Bindings: an optional `ffmpeg` feature of `crates/py` adds `decode_audio`, `decode_stems` and
    `ffmpeg_version`. Samples come back as a bytearray, which numpy wraps writable with no copy. Errors are
    FileNotFoundError for a missing file and ValueError otherwise.
  - Python: `analysis.decode` and `standalone.decode_stems` use the Rust decoder when the module has it, and
    PyAV otherwise. `analysis.decoder()` says which one is in use. The PyAV code stays as `_av_decode` and
    `av_decode_stems`, the reference.
  - Not switched on yet: the release wheels are built without the feature, so the app still decodes with PyAV.
    Switching on waits for the FFmpeg-to-ship decision (Risks). Linking against the PyAV wheel's own libraries
    in CI is possible for the transition: its dylibs on macOS, and `av.libs/` with hashed names on Linux and
    Windows.
  - Build on a Mac: `sh scripts/dsp-ffmpeg-mac.sh` builds the module into `.venv` on PyAV's FFmpeg 8.1.2 dylibs.
    It takes the headers from the `ffmpeg@8` bottle, checks that libavcodec's major.minor matches, and points
    the install names at `av/.dylibs` through `@loader_path`. `sh scripts/dsp-ffmpeg-mac.sh test` runs
    `cargo test -p audio`. Afterwards use `.venv/bin/python`: `uv run` or `uv sync` puts the release wheel
    back.
  - Checks:
    - `dsp/check.py --steps decode` now checks the app's decoder against Essentia. When that decoder is Rust,
      it also checks Rust against PyAV bit for bit. `--stems DIR` checks every stem file against PyAV.
    - A check of the check: one flipped bit in a track, and 1e-9 added to one stem, were both reported.
    - `tests/test_decode.py` covers 17 formats and layouts encoded with PyAV (s16, s32, f32, f64, u8, mono
      8 kHz, 5.1 and s64 PCM, FLAC 16 and 24-bit, ALAC, AIFF, MP3 stereo and mono, AAC, Opus, Vorbis), a
      damaged MP3, a missing and a junk file, and a made-up stem file. It is skipped without the decoder.
    - Rust tests decode hand-written WAVs (s16 scaling, mono, u8 through the resampler).
    - pytest: 274 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro, FFmpeg 8.1.2 from PyAV 18.1): `check.py --collection --files-from <53 mixes>
    --steps decode --stems <stems folder>` took 11.5 minutes.
    - 544 files (the collection, plus 53 recordings from the external drive, 42 of them over 12 minutes):
      543 identical and 1 close. The close one is the known MP3 whose LAME Info frame Essentia decodes as
      audio.
    - Rust against PyAV: bit-identical on all 544 files, and on the synthetic format files (the AAC, Vorbis and
      Opus ones differ from Essentia only as before).
    - 491 of 491 stem files identical.
  - Time:
    - Per track (20 tracks): Rust 0.36 s, PyAV 0.39 s.
    - An hour-long FLAC mix: 3.0 s against 3.5 s.
    - A stem file: 1.25 s against 1.86 s. PyAV builds a numpy array per frame there, which is where the
      difference comes from.
- **Stage 2, nets (November 2026): done. The graphs on TensorFlow 2.15 C are bit-identical with Python TF on every
  track.**
  - Code: `crates/nets`, the probe A/B code as a library: `Session::load(pb)` imports a frozen graph with no name
    prefix into a session with default options, as `analysis._session` does, and `run(feeds, outputs)` takes and
    gives float32 tensors. It calls the raw C API (24 `extern "C"` functions, no crate), frees what it allocates,
    and returns errors instead of panicking: a missing file, a graph TF can't import, an operation or output index
    the graph doesn't have, a shape that doesn't fit the data, a TF error in the run, an output that isn't float32.
    Like `crates/audio`, it is a workspace member but not a default member, so a plain `cargo build` doesn't need
    libtensorflow. It links `-ltensorflow` from `LIBTENSORFLOW`.
  - Bindings: an optional `tf` feature of `crates/py` adds the class `TfSession(pb)` with `run([(name, array)],
    [names])`, which gives (bytearray, shape) per output, and `tf_version()`. The run releases the GIL. Errors are
    FileNotFoundError for a missing file and RuntimeError otherwise.
  - Python: `analysis._session` uses `TfSession` when the module has it, and Python TF otherwise.
    `analysis.nets_runtime()` says which one is in use. Python TF is then never imported, so loading the models
    is quicker (Time, below). `Graph` and `Head` keep their reshaping and 64-row batching in Python for now (stage 4
    ports their callers), and `python_tf=True` forces Python TF, the reference.
  - The library on a Mac: the module links the `tensorflow-macos` wheel's `libtensorflow_cc.2.dylib` by its
    install name (`@rpath/libtensorflow_cc.2.dylib`), with an rpath to the wheel's folder
    (`@loader_path/../tensorflow`). Python TF loads the same file, so a process that has both (check.py) holds one
    copy of the library.
  - Build on a Mac: `sh scripts/dsp-rust-mac.sh` (it was `dsp-ffmpeg-mac.sh`) now builds the module with both
    optional features, `ffmpeg` and `tf`, since building with one would drop the other's functions.
    `sh scripts/dsp-rust-mac.sh test` runs `cargo test -p audio -p nets`.
  - Not switched on yet: the release wheels are built without the feature, so the app still runs the graphs on
    Python TF. Switching on waits for the libtensorflow-to-ship decision (Risks).
  - Checks:
    - `dsp/check.py --steps nets` compares each graph as the analyzer runs it with Essentia's copy, as before.
      When the analyzer runs on TF C, it also compares with a Python TF copy, bit for bit.
    - A check of the check: one style-head value moved by one float step was reported against both Essentia and
      Python TF.
    - `tests/test_nets.py` builds two small graphs with Python TF (a dense layer with a softmax and a second
      output, and a convolution on a 4-D input with two outputs, the way MAEST is fed) and compares Rust with
      Python TF on 1 to 300 rows, around the 64-row batch. It also checks the errors. It is skipped without the
      feature.
    - Rust tests run a GraphDef written out by hand (two placeholders, Square and AddV2) and the errors.
    - pytest: 284 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro, the tensorflow-macos 2.15.0 wheel's library): `check.py --collection --files-from
    <53 mixes> --steps nets` took 1 h 53 min, 2 processes for tracks and 1 for mixes.
    - Test signals: all 12 graphs identical with Essentia and with Python TF. That is EffNet, the style head, 6
      mood heads, instruments, vocals, approachability, engagement and MAEST, on 1 to 300 random rows and on
      5 s to 95 s of noise.
    - 544 of 544 files identical with both Essentia and Python TF, on every graph: EffNet on every patch, every
      head on its embeddings, and both MAEST outputs on every 30 s patch. That is 502 tracks (the collection and
      the 11 recordings under 12 minutes) and 42 mixes over 12 minutes.
  - Time (10 tracks of 4.7 min on average, the machine idle, each run twice in alternating order):
    - Running the graphs is a tie, as in probe B. EffNet plus the style head took 0.71 s per track on both, and
      MAEST 2.85 s against 2.84 s.
    - Loading EffNet, the style head and MAEST in a fresh process took 0.8 s, against 2.1 s for Python TF,
      including its import. Every scan worker and every check.py process saves that time.
- **Stage 3, KeyCNN and groove genre (November 2026): done. The same KeyCNN key on every track and mix segment, and
  every feature within 1e-5 of librosa's.**
  - Code: `crates/features`, librosa's steps for both in Rust: the CQT (`cqt.rs`), its 2:1 downsampling
    (`halve.rs`), the STFT (`spectral.rs`), HPSS (`hpss.rs`), chroma (`chroma.rs`), MusicalKeyCNN's KeyNet
    (`keycnn.rs`) and groove_genre's window features (`groove.rs`). It needs no C library, so it is a default
    workspace member and the release wheels have it.
    - soxr HQ 2:1, librosa's CQT downsampling, is one linear-phase FIR: a 389-tap Kaiser sinc, FC
      0.4784359125793032, β 13.040035743160127, window edge ±194.5, fitted to soxr's measured impulse responses
      (residual 2.5e-9 rms, 2.2e-8 max, which is soxr's own float32 noise). It runs as an f64 overlap-save FFT and
      is within 6e-7 of soxr on noise, edges and odd lengths included. At KeyCNN's settings there is no early
      downsampling, and two halvings: 44.1 to 22.05 to 11.025 kHz.
    - The filter banks are rounded where librosa rounds them (complex64 wavelets and the kept FFT entries); the
      signal path is f64.
    - KeyNet runs in f64: im2col in blocks of 2048 positions, then matrixmultiply 0.3.11's dgemm. FFTs: realfft
      3.5.0 on rustfft 6.4.1.
    - Under 8 frames (1.8 s), both paths raise ValueError, as before.
  - Bindings: `crates/py` adds the class `KeyNet([(w, scale, shift)])` (keynet.npz's float32 arrays, conv1 to
    conv9) with `logits(mono44)` (CQT and net) and `forward(spec)` (the net alone), plus `keycnn_spectrogram`,
    `groove_window(y, bpm_hint)` (the same dict as `analyze_window`), and for checks `_groove_spectra` (|STFT|,
    harmonic, percussive, chroma) and `_halve`.
  - Python: `keycnn.logits` and `groove_genre.analyze_window` use Rust when the module has it (a module built
    before stage 3 has none, and the Python path runs). `python=True` forces the librosa + numpy reference.
    `summarize` and `find_breakdowns` stay in Python.
  - Checks:
    - `dsp/check.py --steps keycnn groove` runs both paths on the analyzer's own decode and resampling: KeyCNN on
      the whole track (a mix: every 3-minute segment, as the timeline's keys), groove on every 30 s window of a mix
      and the first, middle and last window of a track. It reports a key that differs, a spectrogram more than
      1e-5 off and any groove feature more than 1e-5 off. `FEATURE_STATS=<file>` writes each file's largest
      differences as a JSON line.
    - A check of the check: a planted 2e-5 spectrogram change, a key flip and pump +2e-5 were all reported.
    - On the first 4 tracks: spectrogram 1.25e-6, logits 1.1e-6, groove profiles 3.2e-7, chroma 2e-6 relative
      (librosa's float32 product).
    - `tests/test_features.py` compares the halving with soxr, the spectrogram and key, the net alone, the groove
      window and its spectra with the reference on signals made there, plus too-short and silent audio and wrong
      weights. It is skipped on a module older than stage 3. Rust tests (16) check the pieces on their own.
    - pytest: 297 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro): `check.py --collection --files-from <53 mixes> --steps keycnn groove`, 8 processes
    for tracks and 8 for mixes, took about 1.5 h (the mixes slowed by memory pressure).
    - 544 of 544 files identical: 502 tracks (the collection and the 11 recordings under 12 minutes) and 42 mixes.
      KeyCNN ran on 1,345 parts (42 mixes in 3-minute segments), groove on 6,436 windows (4,963 of them in the
      recordings). No key differed.
    - Largest differences over all files: KeyCNN spectrogram 2.6e-6, logits 1.5e-6, confidence 3.5e-7. Groove:
      key_conf 4.5e-6, profiles 1.0e-6, hat_offbeat 9.5e-7, pump 5.6e-7, hat_16ths 3.5e-7, gallop 3.3e-7,
      kick_contrast 2.6e-7, kick_level 2.0e-7, melodic_ratio 1.3e-7, chroma_dist 1.0e-7, rumble 1.0e-7,
      bass_swell 6.0e-8; bpm, kick_ms, chord_change and minor exactly equal.
  - Time (the machine idle):
    - Groove: 1.84 to 1.94 s per window down to 0.38 to 0.40 s.
    - KeyCNN on a 5-minute track: the Rust CQT 0.27 s plus the net 0.26 s, against librosa's 0.2 to 0.47 s plus
      numpy's 0.18 s (Accelerate, float32). A tie or slightly slower, but with no librosa import, which costs
      1.66 s per process.
- **Stage 4a, caches and the numeric glue (November 2026): done. cache.db identical on a copy of the real file, the
  glue identical on 501 files.**
  - Code: `crates/store` (cache.db: keys, schema and migration, reads with key recovery, puts, prune; `pyjson`, Python's
    `json.dumps` and `json.loads` text) and `crates/analysis` (`np`: numpy's and Python's arithmetic; the glue). Both
    plain Rust, default workspace members.
    - The store runs its SQL through the `Sql` trait, backed by Python's own sqlite3 connection (`crates/py/src/glue.rs`):
      the uv interpreter has SQLite built in with its symbols hidden, so a Rust SQLite would be a second copy in the
      process on the same file (see the plan above).
    - numpy 1.26's 1-D float32 sum is a pairwise sum per 8192-value reduction buffer (np.getbufsize), the buffers
      added one after another. Found by the tests at 100,000 values; up to 8192 it is one pairwise sum.
    - Python's float repr: of two shortest digit strings that both read back, the one nearest the exact value
      (-1258510170586117.2, where Rust's shortest form gives .3); the store takes the digit count from the shortest
      form and the digits from exact formatting.
    - `st_mtime` as CPython builds it (seconds + nanoseconds × 1e-9 in a double) before `int()`, so a time just under
      a whole second keys the same.
  - Python: `_cache_key`, `_db`'s schema, `_recover_key`, `prune_cache`, `cache_get`/`cache_put`, `deep_get`/`deep_put`,
    `maest_cached`, `window_energy_db`, `main_section_mask`, the pooled means (`pool_effnet`, `masked_rows_mean`,
    `masked_mean`, `mean1d`), the mood, instrument, voice and extra means, `energy_arc`, `energy_curve`,
    `label_scores`, `top_styles` and `dj_genre` (`GenreRules`, read once per change of dj_genres.json) use Rust when the
    module has it; `python=True` runs the reference. `label_scores` goes in a fixed order (docs/notes/bugs.md).
  - Checks:
    - `dsp/check.py --steps cache` (no audio): keys of every path, every JSON text both ways, every read on two copies
      and the rows after them, prune on both, every row put again into two fresh files, and the app's own text of
      every current row. `--steps glue`: each file's EffNet outputs and loudness once, then both glue paths, unrounded
      means included, styles and genres at 18 BPMs, and every timeline segment (2 min in a mix, 30 s in a track).
    - A check of the check: 10 planted differences (mood keys reordered, a JSON digit, one blob bit, a read 1e-9 off,
      two more rows pruned, a mood mean one float step off, scores in another order, a pooled value a float step off,
      a genre dropped, the energy arc) were all reported. The first round missed the float step in a mood mean, which
      rounding to 3 places hid, so the unrounded means were added.
    - `tests/test_analysis_glue.py` and `tests/test_store.py`: the glue on random data (sums up to 1,000,003 values,
      silence, NaN, ties) and the store on temporary files (migration of an old file, recovery after a tag edit, NFD
      and conflict-copy paths, times just under a second); skipped on a module older than stage 4. Rust tests: 7.
    - pytest: 307 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro, about 12 min): `check.py --collection --files-from <the 10 latest mixes> --steps glue cache`.
    - cache: 515 paths' keys, 2,820 JSON texts, 515 paths read (494 hits), 913 rows pruned the same, 1,877 rows put
      the same, 493 of 493 current rows as the app wrote them.
    - glue: 501 of 501 files identical (491 tracks, 10 mixes of 26 to 66 minutes).
- **Stage 4b, `analyze_file` (November 2026): done. The whole result and the cache rows identical on 521 runs.**
  - Code: `crates/analysis/src/pipeline.rs` (its `core` feature: the decoder and the nets; `crates/py`'s `core` feature,
    built by `scripts/dsp-rust-mac.sh`) is `analyze_file` up to the highlights: decode, loudness, BPM, key, KeyCNN,
    EffNet and its heads, MAEST from the cache or run, the cache rows, styles, genres, moods, instruments, extras, and
    the timeline, its segments' BPM and key on a rayon pool of AudioPool's size (`_pool_workers()`).
    - Bindings (`crates/py/src/pipeline.rs`): `analyze_core(path, opts, models, rules, con, hooks)`, the work with the
      GIL released. `_core_models()` hands over the loaded `TfSession`s and tensor names (loading stays Python's);
      `_CoreHooks` is the way back, each hook taking the GIL: progress, the meter, key recovery's length, the cache's
      commits, MAEST loaded on first use and `_maest["why"]`, KeyCNN's Python reference for audio the net refuses, my
      genres, the colour, Rubber Band. What a hook returns goes into the result as the same Python object.
    - The result is an insertion-ordered value tree with ints apart from floats; a mix's timeline comes back apart, so
      Python puts the highlights before it, and with the arrays the steps after it need (`_mix_steps`,
      `_standalone_steps`, shared by both routes, still on AudioPool). A track needs no AudioPool any more.
    - Errors as in Python: one that Python raises as RuntimeError inside the style step (a net's error, "empty input",
      a hook's RuntimeError, a non-Python store error) becomes `styles_error` with the result so far; anything else
      propagates. MAEST catches everything per track, as `run_maest`.
    - Python's own arithmetic kept: EffNet's float32 patch count, `(frames - mean) / (2·std)` in float32, KeyCNN's
      softmax over numpy's pairwise float64 sum, `f"{score:.2f}"` (Rust's formatting is exact, ties to even), slices
      as Python clamps them. MAEST's block choice copies `np.argsort` with a stable sort: the same as numpy's for up
      to 16 blocks, where its sort is an insertion sort; exact ties past that (silent 30 s blocks among the top 3 of
      an 8-minute track) are not covered.
  - Checks:
    - `dsp/check.py --steps analyze` (not in the default steps): each file in one process through the Python route
      (`analyze_file(python=True)`) and `analyze_core`, each with its own fresh cache.db, then `analyze_core` again on
      the Python-written cache (MAEST from the cache); the `json.dumps` texts (analysis_seconds and analysed_at left
      out) and the two files' rows (before the third run, which replaces rows) must be identical. Tracks get Traktor's
      BPM as `genre_bpm` (as `scan`); 20 tracks also go through a tempo view at 145 (as `tempo scan`: its cache version,
      Rubber Band, `own_bpm`); mixes get a timeline, 2 highlights and their tracklist (`tracklist.prepare(..., "auto")`).
    - A check of the check (`--plant`): a float one step off, two keys swapped, a JSON digit, a cache row 1e-9 off
      were all reported.
    - Rust tests: 6 in crates/analysis with `core` (`sh scripts/dsp-rust-mac.sh test`); pytest: 307 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro, 1 h 52 min): `check.py --collection --files-from <the 10 latest mixes> --steps analyze`:
    521 of 521 runs identical (491 tracks, 20 of them also at 145, 10 mixes of 26 to 66 minutes, every one with its
    tracklist), the cached-MAEST route included. No `CACHE_VERSION` change.
- **Stage 5, tags, part 1 (November 2026): MP3, WAV/AIFF, FLAC and their lengths done; MP4, Ogg/Opus, ASF in part 2.**
  - Code: `crates/tags` (plain Rust, in every build; one dependency, `miniz_oxide` for zlib-compressed ID3 frames), a port
    of mutagen 1.48.1, not lofty (lofty can't give mutagen's bytes):
    - `id3/`: every frame class as mutagen's spec lists (table-driven, `frames.rs`), so each frame gets its HashKey and
      its v2.4 bytes: loading v2.2 to v2.4 (v2.2 classes upgraded, frame flags, unsynchronisation, the iTunes
      non-syncsafe sizes guess, extended headers), same-key merges (TextFrames join, APIC salts its key), the ID3v1
      merge, `update_to_v24` (TYER/TDAT/TIME to TDRC, TORY, IPLS, the dropped frames, TCON's genre parsing, APIC's
      PNG/JPG mimes); saving with mutagen's frame order (the 7-name list, then length, then HashKey; APIC last in file
      order), its default padding and the ID3v1 update (never added). Python's text codecs as mutagen calls them
      (`util.rs`: UTF-16 through the incremental decoder's rules, the fix-ups, latin-1 "replace").
    - `mp3.rs`: MPEGInfo's sync search (1 MB, 1500 syncs, sketchy frames), Xing/Info with LAME's delay and padding,
      VBRI, the CBR estimate. `iff.rs`: the "id3 "/"ID3 " chunk resized in place with the RIFF/FORM sizes as mutagen
      updates them; WAV's and AIFF's lengths. `flac.rs` + `vorbis.rs`: every block re-serialised from what it parsed
      (STREAMINFO, seek table, cue sheet, picture, raw), the first Vorbis comment as the tags, one padding block.
    - `lib.rs`: mutagen.File's type choice (each type's score, ties to the last name; Easy names with easy=True), and
      the app's uses: `_get_tag`/`_set_tag` in "easy" and "id3" (WAV/AIFF) modes, `read_tags`' emptiness (EasyID3's
      key list, with "initialkey" registered), `file_tags`, the audio length.
  - Bindings (`crates/py/src/tags.rs`): `tags_open(path, easy)` gives a `TagFile` (mode, has_tags, add_tags, easy_empty,
    easy_first, get, set, file_tags, save, length); `audio_length(path)`. NotImplementedError for a type not ported
    yet, which the Python side hands to mutagen. Python names kept, `python=True` is mutagen: `collection.read_tags`,
    `_open_tags`/`_get_tag`/`_set_tag` (so `write_tags`, `untag`, `names`, `traktor.file_genre` follow),
    `traktor.file_tags`, `analysis._audio_length` (so `_recover_length`), `analysis.collect_tagged_set`,
    `gridfix.find_stem`'s track read (its .stem.mp4 index stays mutagen until MP4).
  - Checks: `dsp/check.py --steps tags` (`dsp/check_tags.py`): two copies of each file, one per side; the reads, then
    four open + set + save edits (write_tags' genre/BPM/key, untag's originals back, names' artist/title, their
    removal), the whole files compared after each; 46 synthetic files (ffmpeg audio; tags by mutagen with every frame
    class, v2.3 and v2.4, or by hand: v2.2, unsynchronised, compressed, encrypted, grouped and unknown frames,
    extended headers, iTunes sizes, odd UTF-16, junk and merged frames, ID3v1 and APE combinations, errors; WAV and
    AIFF chunks; FLAC block mixes, invalid UTF-8, an ID3 tag before fLaC; the test library's PyAV FLACs).
    `--plant tag-byte` / `tag-read` were caught on every file. Rust tests: 5 (`cargo test -p tags`); pytest 307 passed,
    6 skipped (the collect_tagged_set test fakes mutagen.File, so it pins python=True).
  - Gate so far (MacBook Pro M1 Pro, 14 s): `check.py --collection --steps tags`: 537 of 537 identical (the 491 real
    MP3s, 468 ID3v2.4 + 23 v2.3, 421 with ID3v1, 84 with APE; and the synthetic files).
  - Left for part 2: MP4 (incl. .stem.mp4 reads for `find_stem`), Ogg Vorbis/Opus (mutagen's re-pagination), ASF;
    their synthetic files in the check; then `TAG_EXTS` in check_tags.py covers all of `AUDIO_EXTS`.
- **Stage 5, tags, part 2 (November 2026): MP4, Ogg Vorbis/Opus, ASF. Stage 5 done: every `AUDIO_EXTS` format and
  .stem.mp4 in crates/tags, no mutagen left on the app's routes (it stays as the `python=True` reference).**
  - `mp4.rs` (mutagen/mp4, easymp4): the atom tree (containers, 64-bit and zero lengths, meta's 4 bytes); MP4Tags'
    per-name parsers (text, implicit text, freeform with mean/name, pairs, gnre to ©gen with Python's negative index,
    integers of 1/2/3/4/8 bytes, bools, covers) and the atoms that fail them kept raw and written back unless the key
    is set; the save: items sorted by mutagen's key (the 17-name order, then `len(repr(value))`, then `repr(value)`,
    so `util.rs` has Python's `repr` of str and bytes and `printable.rs` the Python 3.11 `isprintable` table), the
    free atom beside the ilst as padding (`children[index - 1]` wrapping to the last child, as in mutagen), a new
    udta/meta/hdlr/ilst where there is none, the parents' sizes, stco/co64 offsets and the first moof's tfhd base
    offsets moved; a save mutagen fails half-way leaves the file as mutagen leaves it. MP4Info's length (mdhd of the
    first sound track, else mvhd), with the sample entry, esds descriptors, ALAC and AC-3 boxes and the AAC
    ProgramConfigElement parsed bit for bit only for their errors, which fail mutagen's load; MP4Chapters' checks too.
    EasyMP4's keys (text, freeform incl. `initialkey`, `bpm` as tmpo clamped to 16 bits, track/disc pairs).
  - `ogg.rs` (ogg, oggvorbis, oggopus): pages and the Ogg CRC, the comment packet's pages, `_from_packets_try_preserve`
    (page for page when the packet lengths stay, else `from_packets`' 4096/2048 paging), `replace` and `renumber` of
    the stream's later pages, `find_last` for the length; Opus' kept padding data.
  - `asf.rs` (asf/): the header objects mutagen registers (content description, extended content description, file
    and stream properties, codec list, header extension with metadata and metadata library), every attribute type;
    the save sorts each attribute into the object mutagen picks and rewrites the header with new padding. ASF has no
    Easy class, so the app's keys are attribute names as they are (`genre`, not `WM/Genre`), as with mutagen.
  - Bindings: `TagFile.kind`, `TagFile.raw_first(key)` (`gridfix._stem_names`, the .stem.mp4 index: MP4's ©ART/©nam
    without easy, `mutagen.File(f) or {}` falsy for a file whose tags have no keys). The NotImplementedError fallbacks
    to mutagen are gone: a type mutagen.File would pick that isn't one of AUDIO_EXTS' formats (Ogg FLAC, Speex,
    Theora, AAC/ADTS, AC-3, APEv2, ...) is now a ValueError, so such a file reads as unreadable (no tags, no length).
  - Checks: `TAG_EXTS` = `AUDIO_EXTS` + .mp4; the reads include the stem index's names. 48 more synthetic files:
    ffmpeg's M4A/MP4 (AAC, moov first, ALAC, fragmented, AC-3, mono 8 kHz, chapters, two audio tracks), mutagen's
    tags of every MP4 value type, odd ilst atoms written raw through mutagen's `_failed_atoms`, no udta/meta/ilst/free
    or sound track (atoms renamed in place), padding 0 and 80000; Ogg Vorbis (ffmpeg's native encoder) and Opus (also
    in .ogg) with a picture big enough to add pages, shrunk back, no padding, Opus padding data; WMA with every
    attribute type, streams, languages, a 70 kB value, repeated names, cleared tags. Progress line every 50 files.
    Rust tests: 7 (`cargo test -p tags`); pytest 307 passed, 6 skipped.
  - Gate (MacBook Pro M1 Pro): `check.py --collection --files-from <list> --steps tags`: 1122 of 1122 identical
    (94 synthetic, the 491 collection MP3s, 526 real Traktor .stem.mp4 files, 3 real M4A, 6 MP4 videos, 2 Ogg).
    `--plant tag-byte` and `tag-read` caught on all 1122. The full run takes about 2.5 min (copying the stems twice).
- **Stage 6, the ml crate, part a (November 2026): predicting every saved model in Rust; training in part b.**
  - The app's sklearn use (sklearn 1.9.1): genres `StandardScaler` → `LogisticRegression(C=0.5, balanced)` with
    `StratifiedKFold` + `cross_val_predict` (analysis.train); colours (colors._make) `StandardScaler`, `BlockWeights`,
    `RidgeCV`, `LogisticRegressionCV`, `PCA(32)` → `KNeighborsRegressor(15, distance)`, `IsotonicRegression` as the
    calibrator, `KFold`/`StratifiedKFold`; cues `HistGradientBoostingClassifier` (cue, loop, length) with `GroupKFold`
    and `StratifiedGroupKFold` (training: stage 8). hype.py and mygenres.py use none. Bundles: starter
    colors/cues.joblib, data/my_colors, my_cues, my_genres.joblib.
  - Code: `crates/ml` (plain Rust, no dependency, in every build): its own JSON reader (floats through Rust's
    correctly rounded parse, Python's NaN/Infinity accepted); the pipeline steps (scaler, block weights, PCA as
    sklearn 1.9's X·Cᵀ − mean·Cᵀ) and models (linear, logistic: expit for two classes, softmax for more; kNN uniform
    and distance with sklearn's zero-distance rule; isotonic: clip, then np.interp's rule; HistGradientBoosting: the
    trees walked on the raw values, NaN to the missing side, summed onto the baseline in sklearn's order). numpy's
    sum orders: a C-ordered row (the logistic decision) gets numpy's pairwise sum, the trees' Fortran-ordered raw
    scores a left-to-right one. Dot products are compensated sums.
    `crates/py/src/ml.rs`: `MlModel(spec)` with predict / predict_proba on float64 buffers.
    `ml.py`: `spec` (sklearn object → JSON spec), `to_json`/`from_json` for whole bundles (arrays keep dtype and
    shape, tuples, numpy scalars, non-string keys all tagged), `RustModel` (sklearn's predict, predict_proba,
    classes_; NaN refused as sklearn's check_array refuses it, except for the trees), `load`: the `.json` beside the
    `.joblib`, written on first read and again when the joblib is newer; a bundle with anything else (the tests'
    stand-ins) or python=True is joblib's. analysis._load_color, my_genre_bundle, cues._load and the old MCP genre list
    read through it, so the switches and training code are unchanged. Starter JSON shipped in `starter/` (written by
    make_starter.py from now on, checked for personal text); `scripts/export_models.py` is the one-off export.
  - One deliberate difference: kNN measures each distance directly. sklearn's brute search (|x|² + |y|² − 2x·y)
    puts a row that is a copy of a training row up to 1.7e-7 away from it, so the copy's weight is finite; Rust
    finds it at 0 (or ~1e-14 through the PCA) and gives the copy's own value. Only the "nearest neighbours" colour
    candidate uses kNN, and none of the saved models.
  - `dsp/check_ml.py` (`check.py --steps ml`): 18 fixtures trained on random data (every estimator and option above,
    PCA full and randomized, labels as str and int, rows outside the isotonic range and on its thresholds, NaN for
    the trees with splits sending missing either way) and every model in the saved bundles on rows drawn around its
    inputs (for trees: between, on and past each feature's thresholds, and NaN); each bundle's other contents must
    come back equal, types included; NaN refused on both sides; ml.load on copies writes and reads its JSON.
  - Gate (MacBook Pro M1 Pro, a few seconds): 23 of 23 models the same as sklearn: HistGradientBoosting (2 and 4
    classes, all 6 saved cue models) and isotonic bit for bit, linear/logistic/PCA/kNN within 1e-12 (seen: 6e-14),
    the same classes everywhere; the 4 saved bundles round-trip exactly. `--plant ml-value` caught on all 23,
    `ml-bit` on all 12 exact ones. Loading my_cues (2.9 MB of JSON) 0.67 s vs joblib's 0.79 s; 3000 bars predicted
    in 15 ms vs sklearn's 40 ms. pytest 310 passed, 6 skipped (tests/test_ml.py: round trip, re-export, stand-ins).
- **Stage 6, the ml crate, part b (November 2026): training. Part 1, the exact pieces.** Plan for 6b: 1, the
  exact pieces (below); 2, faer in: RidgeCV (sklearn's leave-one-out formulas; the Gram eigendecomposition when
  features outnumber rows, as on the colour sets), PCA by exact SVD with `svd_flip` (sklearn's `auto` picks the
  randomized solver at the colour shapes: decided to fit exactly, so the kNN candidate is judged on its CV score);
  3, scipy 1.17's L-BFGS-B ported from its C code (decided over an own optimiser), the logistic loss, then
  LogisticRegression and LogisticRegressionCV. Then the CV-score gate on the 17 colour candidates and the genres.
  - Code: `crates/ml/src/folds.rs`: numpy's legacy `RandomState(int)` (MT19937 `init_genrand`, `random_interval`'s
    masked rejection, `shuffle`), `KFold`, `StratifiedKFold` (classes by first appearance, sklearn's allocation,
    one generator shuffling each class's folds in turn), `cross_val_predict`; train and test rows ascending, as
    `BaseCrossValidator.split` gives them. `crates/ml/src/fit.rs`: `StandardScaler` fit (the corrected two-pass
    variance; NaN left out per column; `_is_constant_feature`), `IsotonicRegression` fit, `class_weight="balanced"`.
    Bindings `ml_mt_u32`, `ml_shuffle`, `ml_kfold`, `ml_stratified_kfold`, `ml_scaler_fit`, `ml_isotonic_fit`,
    `ml_balanced_weights` (for the check; stage 7 wires the trainers).
  - Found on the way: with scipy ≥ 1.12 sklearn's isotonic fit runs `scipy.optimize.isotonic_regression` (a C++
    PAVA, Busing 2022), not its own Cython PAV. Both scipy's PAVA and sklearn's `_make_unique` are built with FMA
    on macOS arm64 (clang's default contraction: 3 and 4 `fmadd` in the binaries), so the weighted sums are fused;
    Rust's `mul_add` gives those bits on every platform (and is the more exact form; an x86 build of scipy without
    FMA would differ from it by an ulp at times). numpy's `sum(axis=0)` adds rows one after another, except for a
    single column, which is contiguous and summed pairwise from its first element.
  - `dsp/check_train.py` (`check.py --steps train`): 12 seeds × 1500 draws and shuffles of 8 sizes; KFold on 46
    sizes × 2-10 splits × unshuffled and 3 seeds; StratifiedKFold on 47 label sets (the colour counts, genre sets
    with a big "other" class, random mixes with codes not 0..k, string labels) × 2-5 splits, refusals compared;
    the scaler on 12 shapes up to 469 × 2062 with constant, near-constant, offset, tiny and NaN columns; isotonic
    on 47 cases (ties, near-ties under and over 1e-15, zero weights, y_min/y_max, decreasing, inner-CV positions
    against colours 1..7); balanced weights on every label set.
  - Gate (M1 Pro, ~10 s): 1801 of 1801 identical (bit for bit, or the same indices). `--plant train-bit` caught on
    the scaler, isotonic and weights, `train-index` on the generator, shuffle and both fold kinds. pytest 310
    passed, 6 skipped.
- **Stage 6, the ml crate, part b, part 2: the decompositions.** faer 0.24.4 in `crates/ml` (no rayon: one thread,
  the same bits every run).
  - Code: `crates/ml/src/decomp.rs`. `ridge_cv_fit`: `_preprocess_data`'s centring (numpy's column means), then
    `_RidgeGCV` in the mode `gcv_mode="auto"` picks: the Gram matrix X Xᵀ and its eigendecomposition when rows ≤
    cols (the colour sets), else the covariance Xᵀ X; per alpha the leave-one-out errors with the intercept
    correction, the score `mean(-looe²)` (one pairwise sum), the first strictly best alpha; `coef_` (outs × cols)
    and `intercept_ = y_offset - X_offset·coef`. `pca_fit`: `_fit_full` (centre, thin SVD, singular values
    descending, `svd_flip(u_based_decision=False)`: each row of Vᵀ positive at its first largest |value|) and what
    `fit_transform` returns, U·S: in a pipeline that, not (X − mean)·Vᵀ, is what the kNN stores. `knn_fit`: the
    rows and targets kept, n_neighbors checked. Bindings `ml_ridge_cv_fit`, `ml_pca_fit`, `ml_knn_fit`.
  - faer's rounding is not LAPACK's (or the BLAS products'), so these match sklearn to a tolerance, not bit for
    bit: the gate is 1e-9 of the largest value; the choices (alpha, mode) exact. The PCA mean is bit for bit.
  - `dsp/check_train.py` part 2: RidgeCV on 9 shapes (469 × 2062 down to 2000 × 5, both modes) × the two alpha
    grids of `colors._make` (the first on block-weighted columns) × 3 targets (colours 1..7, continuous, 3
    outputs); PCA on 8 shapes and k (32, 1, all, rows − 1); the three colour pipelines (ridge + block weights,
    ridge, scaler + PCA 32 + kNN 15 by distance) on 3 widths: specs filled with the Rust fits, predicted by
    `MlModel` on 80 held-out rows against sklearn's `predict` (PCA with `svd_solver="full"`).
  - Gate (M1 Pro, ~6 s for the whole train step): 2124 of 2124 match (1801 part 1, 323 part 2); worst scaled error 3.3e-13 (PCA transform),
    coefficients 1.4e-13, predictions 1.1e-13. New plant `train-tol` (1e-8 off) caught on every decomposition
    output and the predictions, `train-index` on the alpha, `train-bit` on the PCA mean. pytest 310 passed, 6
    skipped.
- **Stage 6, the ml crate, part b, part 3: logistic regression.**
  - Code: `crates/ml/src/lbfgsb.rs`, scipy 1.17.1's L-BFGS-B (`__lbfgsb.c`) routine by routine for problems
    without bounds (all sklearn asks): `mainlb`'s loop, restarts and stops, `cauchy` as reached without bounds,
    `formk`, `formt`, `matupd`, `cmprlb` + `subsm`, `lnsrlb`, `dcsrch`/`dcstep`; `_minimize_lbfgsb`'s driver
    (maxiter checked at each new iterate before the convergence tests; ScalarFunction's cache, so nfev counts as
    scipy's). `a + b·c` in one C expression fused (clang's `-ffp-contract=on`). `crates/ml/src/logistic.rs`:
    `LinearModelLoss` over the multinomial and binomial kernels (sklearn's Cython ops, numpy's sum orders), the
    path over Cs with warm starts, `LogisticRegression` and `LogisticRegressionCV` (StratifiedKFold, accuracy, class
    weights from the whole y, the first best summed score, the refit from the folds' mean). The two products with X
    are eight-lane fused dot products and axpys, the same order on every platform: as fast as sklearn's multithreaded
    BLAS on one thread (the colour path 2.2 s vs 2.0 s). Bindings `ml_lbfgsb` (a Python objective), `ml_logistic_loss`,
    `ml_logistic_path`, `ml_logistic_fit`, `ml_logistic_cv_fit`.
  - Found: scipy's macOS wheel links Accelerate (ddot, dnrm2, dpotrf, dtrtrs) and numpy OpenBLAS, so the bits are
    the libraries'. And at the colour shapes (rows < cols) these fits are chaotic at tol=1e-4: sklearn against
    itself with one BLAS thread, or X one ulp off, moves coef_ by up to 9e-3 and the iteration count by tens. So the
    1e-9 coefficient gate was replaced (user's choice, 2026-11-28) by sklearn's own spread; the optimiser itself is
    gated bit for bit against scipy's C built here with a reference BLAS of the Rust algorithms (`dsp/lbfgsb_ref`:
    the sdist fetched once into target/, sha256 checked, only `__lbfgsb.c` used).
  - `dsp/check_train.py` part 3: the loss and gradient on 8 shapes × weights × 3 coefficient scales (every binomial
    branch) × l2, within 1e-12; L-BFGS-B on sklearn's loss (4 shapes) and Rosenbrock (n 2 to 1000; maxiter 5,
    maxcor 1 and 3, maxls 2 with its restarts and abnormal stop, far starts with tight tolerances) against the C
    build: x, f, nit, nfev and status identical; the path over the colour Cs on 4 shapes, LogisticRegression(C=0.5,
    balanced) on 3 genre-like sets (2, 4 and 6 classes, 1280 columns), LogisticRegressionCV as colors._make on 3:
    each rerun in sklearn with one thread and with X one ulp off, Rust within 3× that spread (at least 1e-9),
    objective no worse beyond it, n_iter equal wherever sklearn reproduces itself to 1e-9, C_ one sklearn picks,
    fold scores within sklearn's own difference plus one test row, MlModel's probabilities in the band and classes
    equal except where sklearn's top two are within it.
  - Gate (M1 Pro, ~50 s for the train step): 2414 of 2414 pass (1801 part 1, 323 part 2, 290 part 3), the optimiser
    24 of 24 bit for bit with the C; worst loss 3.3e-16, gradient 7.8e-16; Rust's errors at most 0.96× sklearn's own
    spread on the coefficients (2.1× on one intercept, within 3×). Against the wheel, for information: the same
    iterations in 14 of 24 runs. Plants: `train-bit` caught on the optimiser, `train-index` on its iteration count
    and C_, `train-tol` on the loss, gradient and reproducible fits. pytest 310 passed, 6 skipped.
  - Next: the CV-score gate (part 4, below).
- **Stage 6, the ml crate, part b, part 4: the CV-score gate on the real data.** `dsp/check_cv.py`
  (`check.py --steps cv`, only when asked for: it reads the NML, collection.db and the caches, writes nothing).
  - colors.train's candidates as `colors._cv` runs them (all 17 here: MAEST, instruments and arc on every track),
    once by sklearn (`colors._cv` itself) and once with the Rust fits: the outer `StratifiedKFold(5, shuffle, rs=0)`,
    `_calibrator`'s `KFold(4, shuffle, rs=1)` and the isotonic fit, the scaler, block weights, RidgeCV, LRCV, exact
    PCA + kNN, predicted by `MlModel`. analysis.train's genre LR (`StratifiedKFold(min(5, min_count), shuffle,
    rs=0)` cross_val_predict, then the fit on everything) on three sets: two of Traktor playlists (crates are moods:
    ~10% accuracy, a weak test) and the app's own top genres from collection.db (5 genres, up to 40 tracks each, 312
    others; 39%).
  - Found: the colour features are float32 (`color_inputs`), so on the app's path sklearn's scaler, ridge and PCA
    fit in float32. Rust fits in f64 (the more exact path; stage 7 hands it the features upcast). So sklearn's own
    band is three runs: as the app runs it, X one ulp up, X in f64 (and for kNN PCA's exact solver on both, since
    `auto` is randomized at these shapes). One BLAS thread gives sklearn's own bits here, so it adds nothing.
  - Gate: the folds identical; each candidate as good or better, judged as colors.train picks (user's choice,
    2026-11-28): the per-colour error within sklearn's band, and unless it is better beyond the band, the plain
    average too; exact and within-one not below the band; the same pick. Genres: CV accuracy not below sklearn's
    band, the other report numbers within it plus one row, the final fit's labels equal wherever sklearn agrees with
    itself. Plant `cv-worse` (positions +0.2, 5% of genre answers flipped).
  - Result (M1 Pro): 47 of 47 pass, the same pick (`scale, MAEST + sound, descriptors weighted`, 1.0804 per colour
    both). The 13 ridge candidates equal to 4 decimals (positions within 7e-5); LRCV within 2e-2 per track, scores
    equal or better ("classes, all": per colour 1.2243 vs 1.2244, the case the rule above was decided on; sklearn
    moves itself by up to 1e-4 there); kNN 1.3793 vs 1.3767, inside sklearn's own exact-vs-randomized band (0.0027).
    Genres: the final fits' labels identical on every row of all three sets, CV accuracy identical. Rust's LRCV is
    3-4x slower than sklearn's here (one thread vs sklearn's folds and Cs on every core: 9 s vs 2 s on "classes,
    all"); stage 7 can run the folds on threads. The plant caught on all 17 candidates and the built-in genres (not
    on the playlist sets, whose band is wide). pytest 310 passed, 6 skipped.
  - Stage 6 done; next: stage 7 (the trainers on the Rust fits).
- **Stage 7, the trainers on the Rust fits, parts 1-2 (November 2026).** `crates/ml` `train.rs`: `colour_fit`
  (colors._make's scale / weighted scale / classes / knn pipelines), `colour_calibrator` (KFold(4, shuffle, rs=1)
  cross_val_predict + isotonic), `colour_cv` (StratifiedKFold(folds, shuffle, rs=0), the folds and the inner folds
  on scoped threads), `genre_fit` and `genre_cv` (analysis.train's LR, a fold's own classes mapped back); each
  returns the JSON spec `Model` reads; bindings `ml_colour_fit/_calibrator/_cv`, `ml_genre_fit/_cv`.
  - colors.train and analysis.train (so own genres too) train on them, features upcast to f64, and save
    `my_colors.json` / `my_genres.json` (`ml.save`, atomic; it removes the `.joblib` it replaces). Older
    `.joblib` models still load (`ml.saved`: the `.json`, else a `.joblib` newer than it or never exported; `load`
    exports it as before). scikit-learn stays only as the reference: `colors._cv_sklearn` / `_fit_sklearn`
    (check_cv.py), cues (stage 8) and the cue starter. make_starter.py writes the colour starter as JSON only.
  - The trainer equals the stage-6 fits composed one by one in Python bit for bit, except "classes" positions:
    probabilities × colours summed in order vs numpy's `pr @ classes` (BLAS), up to 1.3e-15; hard colours equal.
    check_cv.py now runs the app's trainer, and checks it against that composition (positions to 1e-12).
  - pytest 310 passed, 6 skipped; then tests/test_ml.py (4) with the new test: old joblib loads, retrain saves JSON and removes it, CV within 1e-3 of sklearn.
  - Left: part 3, the gate on the real data (`check.py --steps cv`, then the Starter/Both/Mine switch).
- **Stage 8, HistGradientBoosting training, part 1: seeds, binning, loss (November 2026).** `crates/ml` `boost.rs`:
  `seeds` (HGB's `_random_seed` and feature seed: two `randint(2**32 - 1)` of RandomState(random_state)),
  `fit_bins` / `Bins::transform` (`_BinMapper`: distinct-value midpoints up to max_bins values, else numpy's
  `percentile(method="averaged_inverted_cdf")` on the sorted column; np.unique when edges repeat, NaN edges last
  as numpy's lerp gives them on infinite columns; the 1e300 clip; the 2e5-row subsample by `randint`; NaN to the
  last bin; sklearn's binary search, Fortran-ordered uint8), `Loss` (HalfBinomialLoss / HalfMultinomialLoss:
  `fit_intercept_only` and float32 `gradient_hessian`, the binomial kernel with the one FMA as `logistic.rs`).
  Bindings `ml_hgb_seeds`, `ml_hgb_bins`, `ml_hgb_loss`. No sample weights or categorical features (cues uses neither).
  - Gate `check.py --steps train`, part 4 (check_train.py `_part4_hgb`): seeds 5/5, bin edges, bins used and
    binned X 49/49 each (14 fixture columns at 256, 3 and 17 bins, the subsample at three sizes and at 204321
    rows, the real cue rows 85882 x 118 and loop-length rows 458), baseline / gradient / hessian 32/32 each (every
    binomial branch, 3/4/7 classes, the real cue, loop and length labels), all bit for bit; 12 fixture seeds all
    pass. One rule: bin edges count -0.0 and 0.0 as one value. numpy's sort leaves equal zeros in its own order,
    and an edge of either sign bins and predicts alike. Found on the way: scipy's gmean (the multinomial baseline)
    sums the logs left to right, not as numpy's first-value-plus-rest reduce. Plants `train-bit`/`train-index` caught.
  - Counts on the test collection (cache.db bars, as cues.train builds them): 486 tracks, 85882 cue rows (float32
    features, no NaN), 2843 cue points, 463 loops; 458 loop lengths {1: 27, 2: 142, 4: 203, 8: 86}. So
    **early_stopping="auto" is on** for the cue and loop models (> 10,000 rows; ~68.7k per GroupKFold fold): part 3
    needs the stratified 10% `train_test_split` (seeded by `_random_seed`), binning on the train part only, and the
    loss-based stop (n_iter_no_change 10, tol 1e-7). It is off for the length model (multinomial, 4 classes). The
    binning subsample never runs here.
  - pytest 311 passed, 6 skipped; cargo test -p ml 9 passed. Next: part 2, the tree builder (grower, histograms, splitter).
- **Stage 8, HistGradientBoosting training, part 2: the tree builder and the boosting loop (November 2026).** `boost.rs`:
  `Params`, `fit` (early_stopping=False) and `Fitted::spec` (the JSON `Model` reads, each tree also with sklearn's
  count, depth, gain and bin_threshold). The grower is TreeGrower as sklearn runs it: brute-force histograms (float32
  gradients summed in float64, samples in partition order, features on scoped threads above 2^17 bin updates),
  the larger child by subtraction from the parent, the root's sums as numpy's pairwise sum over feature 0's 256 bins,
  the splitter (left-to-right scan, right-to-left when the feature has missing values, gain = node loss minus each
  child's sum_gradient x value, l2 in the value, min_samples_leaf and min_hessian 1e-3 breaks, the first feature
  of the largest gain), the stable sample partition, missing values to the larger child on a feature without any,
  Python heapq's own sifts for the best-first order (so ties fall where sklearn's do), max_leaf_nodes finalizing the
  heap from its end, max_depth, leaf values x learning_rate, the predictor nodes depth first with an inf threshold
  for a split on the last non-missing bin, and the raw predictions updated per tree from the leaves' partition
  ranges (one gradient per iteration for every class's tree). Binding `ml_hgb_fit`. No categorical features,
  constraints, sample weights or max_features (cues uses none).
  - Gate `check.py --steps train`, part 4 (check_train.py `_part4_trees`): baseline, every predictor-node field and
    predict_proba 21/21 each, bit for bit: 18 fixtures (defaults, cues._model() and _length_model() settings,
    max_leaf_nodes 2, min_samples_leaf 1 without a leaf limit, max_bins 7, NaN in three features incl. a one-value
    column, duplicated columns, discrete 0..2 features, repeated rows, multinomial 3/4 classes with and without NaN,
    39/40/200 rows) and the real rows with the app's settings: cue and loop models 300 trees / 18,300 nodes each
    (Rust 5.2 s and 5.6 s, sklearn 6.3 s and 7.1 s), loop lengths 400 trees. Two facts found: sklearn's
    right-to-left scan runs no bins on a one-bin feature (its unsigned loop counter), and the root's sums are plain
    pairwise (not numpy's first-plus-rest row sum). Plants `train-bit`/`train-index` caught.
  - pytest 311 passed, 6 skipped; cargo test -p ml 10 passed (clippy not installed on this toolchain). Next: part 3,
    early stopping (the stratified 10% split, binning on the train part, the loss-based stop) and the CV folds.
- **Stage 8, HistGradientBoosting training, part 3: early stopping and the CV folds (November 2026).** `boost.rs`:
  `Params.early_stopping` (`EarlyStopping::Auto`, sklearn's default: on above 10,000 rows; `On`; `Off`) with
  `validation_fraction` (0.1; None scores the training loss alone), `n_iter_no_change` 10 and `tol` 1e-7, scoring
  "loss" as sklearn runs it: the stratified split by `_random_seed`, X_train and X_val in its shuffled order (the
  trees' sums run in it), the bins fitted on the training part and X_val binned with them, the scores (minus the
  mean log loss of sklearn's per-row kernels, log1pexp by its ranges) at the baseline and after every iteration,
  the validation raw predictions updated per tree by `_predict_one_binned`, and `_should_stop`. `Fitted` keeps
  `train_score`/`validation_score`; the spec carries them when early stopping ran. `folds.rs`: `permutation`,
  `_approximate_mode` (largest remainder, ties by a permutation's head as legacy `choice(replace=False)`),
  `stratified_shuffle_split` (train_test_split with stratify), `group_kfold` (GroupKFold, cues.train) and
  `stratified_group_kfold` (StratifiedGroupKFold with shuffle, cues.train_lengths: numpy's std per group and per
  class column, np.isclose ties). Bindings: `ml_hgb_fit(early_stopping=..., validation_fraction, n_iter_no_change,
  tol)`, `ml_stratified_shuffle_split`, `ml_group_kfold`, `ml_stratified_group_kfold`.
  - One fact found: numpy's sum of a contiguous 1-d array (np.mean of the per-row losses) is pairwise within
    8192-element buffers, the buffers added in order (`np_sum_1d` in lib.rs). Plain `pairwise` was 1 ulp off at the
    baseline on 10,800 rows. (The older `pairwise` callers in fit.rs/decomp.rs are only exact below 8192 values.)
  - Check pitfall: HGB's random_state=None draws a seed from np.random, so the check's fits now always pass a seed.
  - Gate, part 4 (`_part4_folds`, `_part4_trees`), all bit for bit / index for index: the validation split 79/79
    (2 to 7 classes, 20 to 12,345 rows, tied remainders, test_size 0.25, the real cue and loop labels and each
    GroupKFold fold's), GroupKFold 9/9 and StratifiedGroupKFold 27/27 (shuffle seeds 0 and 7, no shuffle; sparse
    group codes, 4 classes, equal groups; the real 486 tracks and 458 loop lengths), trees and predict_proba 35/35,
    train_score and validation_score 13/13: early stopping on 3000 rows (with NaN, on the training loss,
    n_iter_no_change 2 with tol 1e-3, multinomial 3/4 classes, 458 loop-length rows), "auto" on 12,000 rows and
    off at 10,000, and the real rows with cues._model(): cue model stops at 170 of 300 (Rust 3.2 s, sklearn 3.8 s),
    loop model at 56, CV fold 0 (68,671 rows) at 126 and 59, loop lengths with early stopping on at 58.
  - Plants `train-bit` (bin edges, baseline, gradient, trees, predict_proba, both scores) and `train-index` (seeds,
    binned X, validation split, GroupKFold, StratifiedGroupKFold, trees) caught. pytest 311 passed, 6 skipped;
    cargo test -p ml 10 passed. Next: part 4, cues.train and train_lengths on Rust, then the gate.
- **Stage 8, HistGradientBoosting training, part 4: cues.train on Rust (November 2026).** `cues.train` and
  `train_lengths` fit with `ml_hgb_fit` (`cues._fit`; `CUE_HGB` / `LENGTH_HGB` are the settings) and split with
  `ml_group_kfold` / `ml_stratified_group_kfold`. The 5 CV folds run on threads (the fit releases the GIL), and so
  do the final cue and loop models. The bundle is saved as `my_cues.json` (`ml.save`, which removes the `.joblib`),
  with the models as `ml.hgb_spec` (the predicting fields of the Rust spec, in `ml.spec`'s order). An older
  `my_cues.joblib` still loads (`ml.saved`, in `cues._load`, `_model_file`, web.py and jobs.py). `sklearn=True`
  (train, train_lengths, _fit) is the scikit-learn reference. make_starter.py now writes the cue starter as JSON
  only, too.
  - Found: sklearn fits y of one class (a CV fold whose training part has no loops) as a binary model (baseline
    logit(eps), two predict_proba columns). Rust refused it; now `Loss::new(1)` is binomial and `MlModel` counts an
    hgb spec of one class as two. Tree thresholds of -0.0 are saved as 0.0 on both paths (`ml.spec`, `hgb_spec`).
  - Fixed on the way: a starter shipped as JSON only (what make_starter.py writes since stage 7) counted as no
    starter in the colour switch and the status page (`STARTER_COLOR_MODEL.exists()`). These checks now use
    `ml.saved(...)`; cues has `has_starter()`.
  - Gate `check.py --steps train`, part 4 (`_part4_train`): `cues.train` run twice on the real rows (486 tracks,
    measuring off, saved to a temporary folder), with Rust and with sklearn=True. The saved bundle's JSON is the
    same text on all 12 keys (cue, loop and length models, metrics, out-of-fold scores, switch, labels; not
    trained_at), and the report is the same: CV exact bar F1 0.703. Time: Rust 26 s, sklearn 46 s. Three
    one-class fixtures were added to the tree gate (38/38 fits, scores included). Plant `train-bit` (one leaf
    value) was caught. The whole train step passes (3.5 min). pytest 314 passed, 6 skipped (new: test_ml's
    one/two/four-class cue fits, the same JSON as sklearn's); cargo test -p ml 10 passed.
  - Stage 8 done (8c, Beat This!, is the optional trial). sklearn is left only as the check reference, in cues'
    `sklearn=True` path and in colours' `_cv_sklearn`. One import remains: colors.py still imports sklearn at the
    top (`BlockWeights` subclasses `BaseEstimator`, for the old pickled colour models), so the package can't drop
    the dependency yet.
- **Stage 9, Traktor, part a: the NML text helpers and reads (November 2026).** Plan for stage 9: 9a, the text
  layer and the reads; 9b, the writers (`sync`, `write_hype`, `set_colors`, `set_genres`, `set_track`,
  `sync_tracks`, `set_setting`, the NML edits of `cues.write` and gridfix's write; setplan, sync and tempo build
  their text in Python on the Rust helpers), `_save` (the XML check as expat's, backup names, tmp + replace,
  `.written-sha1`, text-mode line ends), `undo`, the Traktor-running check, `audio_offset` without ffprobe (in the
  `ffmpeg` builds; identical on every MP3/m4a or it waits), with the gate on copies of the real collection.
  Finding the collection (`documents_dirs`, the Windows Known Folder, `auto_collection`, `check_collection`,
  `find_collection`, `recording_dirs`, `mac_path`) leans on pathlib's and glob's rules and settings.json: stage 13.
  - Code: `crates/library` (plain Rust, in every build; one dependency, `sha1_smol` for the smartlists' uuid5).
    `py.rs`: Python 3.11's rules where traktor.py leans on them: re's `\w`, `\s`, `\d` and `\b` on str, `strip()`,
    `isdigit()`, `int()` and `float()` of a str (other scripts' digits, "_" between digits), `round()` (ties to
    even, its NaN/infinity errors), slices with a failed `find`'s -1, `os.path.splitext`. Its tables
    (`pytables.rs`) and `html.unescape`'s (`html5.rs`: the 2231 HTML5 names, the invalid charrefs and code points)
    are generated by `scripts/gen_library_tables.py` from the venv's Python. `html.rs`: `html.unescape` (named
    references with and without ";", the longest known prefix, numeric ones with HTML5's replacements). `xml.rs`:
    the file as ElementTree sees it (expat's line ends and attribute normalisation, the five entities, character
    references, its well-formedness errors as ParseError); a DOCTYPE, another encoding, UTF-16, non-ASCII or
    namespaced names go back to Python. `traktor.rs`: every regex of traktor.py as a scanner (`<NAME\b(?:[^>"]|
    "[^"]*")*>`, `<ENTRY\b.*?</ENTRY>`, ATTR_RE, ROOT_RE, the NODE tokens) on byte offsets; `attrs`, `esc`,
    `location_paths`, `set_attr`, `query_term`, `smartlist_query`, `smartlist_folder`, `_node_span`,
    `_parent_subnodes`, `remove_root_folder`, `swap_root_folder`, `insert_root_node`, `install_smartlists`,
    `entry_stamp`, `set_entry_stamp`, `file_stamp` (time.gmtime's floor of CPython's st_mtime), `collection_version`,
    and the reads `collection_tracks`, `track_info`, `read_track` (read_text's universal newlines, strict UTF-8),
    `track_meta`, `playlists`, `genre_field` (on xml.rs).
  - Bindings (`crates/py/src/traktor.rs`): `traktor_<name>`, character indices at the boundary (`_node_span`), the
    Python exception each case raises (ValueError, AttributeError, OverflowError, ParseError, the real
    UnicodeDecodeError); NotImplementedError hands a case back to Python. traktor.py keeps its names: each
    function calls Rust through `_rs`, `python=True` is its own code, and `traktor.python_only()` makes every helper
    inside Python too (the check's reference side).
  - Gate `check.py --steps nml` (`dsp/check_traktor.py`, 13 s): 104082 of 104082 identical (repr of the result, or
    the exception's type) on a copy of the real collection.nml (994 tracks; every read, read_track and file_stamp
    on every track, attrs on every start tag, both stamps on every ENTRY, set_attr on every INFO/ENTRY/CUE_V2/TEMPO
    tag, every NODE's span, the folder edits for every folder, the smartlists) and 23 synthetic ones (CRLF and
    lone CR line ends, entities HTML knows and XML doesn't, raw tabs and newlines in values, \x1c, Python's digits
    in BPMs/keys/colours/dates, NaN/inf ratings, broken XML, duplicate attributes, a DOCTYPE, latin-1, a BOM,
    non-UTF-8 bytes, `<PLAYLISTS/>`, no tree, no INDEXING, no COLLECTION, a 300-deep folder tree, unbalanced
    NODEs), plus 3000 fuzzed attribute values. Plants `nml-read` and `nml-text` were caught. Found on the way:
    my first XML reader checked UTF-8 before the declared encoding (the latin-1 case; fixed). pytest 314 passed,
    6 skipped; cargo test -p library 4 passed.
- **Stage 9, part b-1 (first half): saving, undo, the .tsi, the running check, set_colors and set_genres
  (November 2026).** `crates/library/src/write.rs` (adds `libc`): `_set_info_attr`; the text passes of `set_colors`
  and `set_genres` (Python passes the changes as a list in the dict's order and the colour names; Rust returns the
  new text, or None without a COLLECTION, and the counts, examples and changed paths, so Python keeps building
  stats in its own key order and the DB calls); `_save`'s XML check on xml.rs (a ParseError is re-checked by ET,
  which gives the message and has the last word; Unsupported goes to ET) and its write (backup named by
  `localtime_r` as time.strftime, the `-n` loop, shutil.copy2: data without clonefile, atime/mtime in ns, mode, macOS
  st_flags; tmp + rename; text-mode line ends; `.written-sha1`); `undo` (names sorted, lower-cased on Windows,
  `.restored`/`.written-sha1` skipped, the same SystemExit messages; bindings map "SystemExit: " to it);
  `set_setting` (the `<Entry\s+Name=..[^>]*\sValue="` regex as a scanner, greedy); `running_state`'s decision
  (`running_from`: pgrep's exit code, tasklist's names; the call itself stays Python so the tests can fake it, and the
  container check too). Every function keeps `python=True`; non-int colours fall to Python.
  Not yet: Windows' local time (Unsupported, Python answers), Linux xattrs in copy2; tasklist's lines split as str.lines(), not splitlines().
  - Gate `check_traktor.check_writers` (in `check.py --steps nml`): each side in its own process on its own copy of
    the real collection.nml, Traktor Settings.tsi and collection.db; 34 steps (set_colors/set_genres with right,
    wrong, None/0 expectations, colours 8/-1/0, str values, dry runs, no-op; _save on 6 broken or unsupported texts;
    set_setting same/new/missing; undo, refused after a change, forced, without mark, until none left;
    running_state), the folder after each step (names, bytes, mode, flags, backup mtime = source's) and the DB's
    colour guesses: 251 of 251 log lines identical (backup names compared without their `-n`, which
    depends on which writes share a second; the bytes still say which backup undo took). Plants `nml-write`, `nml-backup` caught.
- **Stage 9, part b-1 (second half): sync, write_hype and set_track (November 2026).** `crates/library` now
  depends on `crates/tags`. `text.rs`: `unicodedata.normalize("NFC")` (decomposition, canonical order, composition,
  Hangul by formula) on `nfc.rs` (classes, canonical decompositions and primary composites, generated by
  `scripts/gen_library_tables.py` from the venv's unicodedata 14.0.0), and comments.py's `HYPE_RE` / `with_hype`.
  `write.rs`: `file_tags`, `file_genre` (crates/tags, every error = None as Python's `except`), `tags_match`,
  `_stamp_key` (a stamp int() would refuse goes to Python), `stamp_if_unchanged`, `_set_or_drop_info`, and the
  passes of `write_hype` (hype dict, remove, comment2_only; counts, examples, skipped names), `sync` (scanned set,
  the analysis genres or None for the files' genre tags, predicted colours, held genres/colours, the switches;
  counts, the held keys in the order the stats dict gets them, genres seen, Traktor's colours and the guesses in
  dict order) and `set_track` (Python passes the camelot's VALUE and Open Key, and tag_writing_on only when a hype
  is given; Rust returns the fields and the note keys in order). Python keeps the DB, the Smartlists step (on the
  Rust helpers), the tag-writing refusal and `_save`. Non-int colours/hypes, a bad camelot, a digit int() refuses:
  Python's code.
  - Gate `check_writers` grows to 822 steps: NFC of every code point and 4000+ strings (the collection's
    titles/artists/comments, Hangul, reordering cases, 3000 random mixes) and with_hype/HYPE_RE on 400; on a
    copy of the collection edited so every case is in it (old Hype in Comment 2, tags edited since read with an old
    stamp, a newer stamp, no key, no stamp, Hype already in Comment): stamp_if_unchanged, tags_match, file_tags,
    file_genre on 120 entries, `_set_or_drop_info`; write_hype dry/real/again/other/stale stamps/empty/remove/
    comment2_only, refused with tag writing on, dry, forced, str values; set_track on 30 tracks (colour, key with and
    without MUSICAL_KEY, genre "" and new, hype, all four, a bad camelot, tag writing on then off), missing, bool;
    sync dry with file genres and analysis, overwrite + min confidence, no colours, no genres (with and without
    analysis), no Smartlists, real, again, analysis, held genres/colours and released, undo. 8687 of 8687 lines
    identical, three runs in a row; plant `nml-hype` caught. pytest 314 passed, 6 skipped (the job stop test
    failed once while the gate ran alongside; passes alone).
  - Found on the way (the app's, Python and Rust alike, not changed): after `undo` renames backup `…-HHMMSS` to
    `.restored`, a write in the same second takes the freed name while `…-HHMMSS-2` is still there, so the newest
    backup sorts as older and the next undo restores the wrong one. It made the gate flaky (whichever side was
    faster hit it); the gate waited for the next second after each undo step. Fixed in 9b-2's second half (below),
    the wait gone.
  - Next (done in part, below): 9b-2 as planned (cues.write, gridfix's write, sync_tracks, audio_offset).
- **Stage 9, part b-2 (first half): the NML edits of cues.apply and gridfix.apply (November 2026).**
  `crates/library/src/cues.rs`: Python's `f"{x:.Nf}"`/`{x:+.Nf}` (`fixed`), float divmod and `_clock`; `resolve`
  (what an approval does to a track's cues: removes, moves, the gap after deleted cues, free slots, a chosen slot's
  chain, time order kept, renumber) by index into the plan's lists, so cues.resolve returns the plan's own dicts and
  the web preview, `_preview_pending` and Rekordbox's path use it too; `cues_write` (apply's pass: grid check,
  every cue, the deletes / moves / renumbers / new CUE_V2 tags as Python edits them, the stamp) and `grid_write`
  (gridfix's: the shift, the grid marker a bar later below 0, a cue below 0 skips the track; the new marker as
  written). Python keeps the plans, the DB, `_unticked`, `_preview_pending` and `_save`, and passes the plans only
  when their shape is the app's (`cues._plain_plan`: str names/types, int hotcues, numbers below 2**53); anything
  else, NaN times, a HOTCUE int() refuses, a cue not found: Python's code. `apply(..., python=True)` on both.
  - Gate `writers_9b2` (in check_writers): 1500 fuzzed `resolve` cases plus odd ones; cues.apply dry/real/again/odd
    shape on plans of every kind for every track of the real collection (right, wrong and no grid, slots, hand,
    source, renumber, restore, moves and removes that miss), gridfix.apply dry/real/again (shifts up and down, the
    marker below 0, cues below 0, a wrong BPM), undo. 10782 of 10782 lines identical (2335 steps); plant
    `nml-cues` caught. pytest 314 passed, 6 skipped.
  - Next (done, below): 9b-2 second half: sync_tracks, audio_offset without ffprobe (ffmpeg builds).
- **Stage 9, part b-2 (second half): sync_tracks, audio_offset, same-second backups (November 2026).**
  `crates/library/src/tracks.rs`: `sync_tracks`'s scan (present NFC paths with `os.path.isfile`'s answer, missing
  files with their INFO FILESIZE, `vols` in `setdefault` order; no COLLECTION or `</COLLECTION>` first: Python's
  code) and its edit after `trackfiles.plan` (`_location_for`, `_loc_tag`, the LOCATION swap and the playlists'
  KEYs, the added ENTRYs, `ENTRIES` as the greedy `re.sub` finds it, `\d` in any script). Python keeps the plan,
  the stats and `_save`, and passes the plan only when it is plain (`_plain_tracks`: str paths and names without
  lone surrogates, titles/artists str or None, sizes int below 2**63 or None). `_rs` also leaves a
  UnicodeEncodeError (a lone surrogate can't cross into Rust) to Python's code.
  `audio_offset`'s probe: `crates/audio::probe_offset` (the `ffmpeg` feature) gives what its ffprobe calls print
  for `a:0` (sample rate; `start_time`, or the first packet's `pts_time`, as `%f`/`N/A`); without it, ffprobe.
  `_probe` hands both to the same Python arithmetic. `warm_offsets`' threads now run in a copy of the caller's
  context, so `python_only()` reaches them.
  - Same-second backups, fixed in Python and Rust (user's call): a backup name whose `.restored` exists is skipped
    in the `-n` loop (`_save`, `set_setting`), and `undo` orders same-second backups by number (`_backup_order`:
    `-10` after `-9`, which the gate hit once the wait was gone: Rust writes 10+ backups a second). pytest
    `test_backup_names.py`.
  - Gate: `writers_tracks` in check_writers (moved files found by name and size on every 9th track of the real
    collection, ambiguous ones, 40 adds with odd titles, artists, sizes, volumes and names, an odd plan, a lone
    surrogate, 7 odd ENTRIES forms, no `</COLLECTION>`, writes and undos within one second) and `check_offsets`
    (both probe calls on each of the 495 MP3/m4a/mp4 files of the collection plus 4 odd files, against ffprobe):
    12315 of 12315 writer lines identical (2364 steps), 998 of 998 probes identical; plants `nml-tracks` and
    `nml-offset` caught. pytest 316 passed, 6 skipped.
  - Stage 9 is done: every NML writer and read in Rust; finding the collection stays for stage 13.
- **Stage 10, Rekordbox, part a: master.db opened in Rust, the reads (November 2026).** Plan for stage 10: 10a, the
  reads; 10b-1, the write basics (backup, undo, `_write`, `check_closed`, `running_state`) and the plain writers
  (`sync`, `set_colors`, `set_genres`, `write_hype`, `set_track`, `write_playlists`, `tempo_load`/`tempo_unload`);
  10b-2, `write_cues`, the ANLZ writers (`write_grids`, `shift_grids`) and `sync_tracks`; 10c, the pure parts of
  `sync.py`, `library.py` and `trackfiles.py`. The gate can't be bytes for master.db (SQLCipher pages carry a random
  IV): the decrypted tables dumped in a fixed order must match, ANLZ files and masterPlaylists6.xml byte for byte,
  undo byte for byte.
  - **rbox** 0.3.1 (GPL-3.0-only, by pyrekordbox's author; fits our AGPL-3.0-only) was the plan for all of it. Tried
    on the real library: its models sort playlists and songs (pyrekordbox keeps the database's order) and refuse
    NULLs the real rows have ("Unexpected null for non-null column"), its writes use `Utc::now()` and random IDs with
    no way to pass a clock, and its connection setup can change the journal mode. So `crates/library`
    `rekordbox.rs` opens master.db itself: rusqlite 0.40 with bundled SQLCipher (the same libsqlite3-sys 0.38
    rbox's diesel uses, so one SQLCipher build; its crypto per platform, see below), `PRAGMA key` with the key rbox and pyrekordbox
    derive, plain `SELECT *` in the database's own order, every value as SQLite stores it (`Val`: pyrekordbox's
    Integer/VARCHAR columns don't convert either). rbox is kept for the ANLZ files only (`anlz` feature; PQTZ reads
    now, the writes in 10b-2). One process holds Python's sqlite3, pyrekordbox's sqlcipher3 and ours with no clash.
    SQLCipher's crypto, per target in `crates/library/Cargo.toml`: macOS `bundled-sqlcipher` on Apple's
    CommonCrypto (libsqlite3-sys's Apple branch, `-DSQLCIPHER_CRYPTO_CC` + the Security framework; it takes that
    branch only when no `OPENSSL_DIR` / `OPENSSL_LIB_DIR` is set, so `scripts/dsp-rust-mac.sh` unsets them, and
    `otool -L` on the module shows Security.framework and no libcrypto), Linux `bundled-sqlcipher` on the system's
    libcrypto (not built here yet: needs libssl-dev on the Linux box), Windows `bundled-sqlcipher-vendored-openssl`.
    A clean build of `crates/library` now takes 32 s on the Mac (it was about 4.5 minutes with OpenSSL vendored).
  - Reads in Rust: `load` (`read`), `_meta_rows` (`track_meta`), `_grids`'s data (`grids`, ANLZ PQTZ through rbox,
    0.21 s against pyrekordbox's 0.55 s for the whole load), `histories`' rows (`_history_rows`; created_at goes back
    as stored and `_rb_datetime`, a copy of pyrekordbox 0.5.0's `string_to_datetime`, reads it). Python keeps the
    logic on the rows (`playlists`, `cues`, `colors`, `track_info`, ...). Where Python's rules differ from a plain
    reading (a colour ID or play count in other digits or with `_`, a number column holding text, text that isn't
    UTF-8), Rust raises NotImplementedError and pyrekordbox answers. `rekordbox._rs` / `python_only()` share
    traktor.py's switch. Bug fixed on both sides: two tracks with one path dropped the first's cues (its id still
    pointed at the replaced dict); now they share one entry with the cues of both, the later grid winning unless it
    has none (docs/notes/bugs.md; the gate's odd copy has three such rows with a cue each).
  - Gate `dsp/check.py --steps rb` (`dsp/check_rekordbox.py`): every read on a copy of the real master.db (share/
    linked, read only) and on a copy with odd values planted (30 djmdContent corners, playlists and cues with NULLs,
    History sessions with each created_at form pyrekordbox reads, a folder, a missing track): 22 of 22 identical;
    plant `rb-read` caught. The real History now has one session (3 plays): identical. pytest 316 passed, 6 skipped
    (`test_rekordbox_cues`'s fixture runs in `python_only()`: its ANLZ stand-in is Python's); `--steps nml` green.
- **Stage 10, part b-1: the write basics and the plain writers (November 2026).** `crates/library` `rbwrite.rs` +
  `crates/py` `rekordbox.rs`'s `RekordboxSession`. The writers' logic stays in Python: `change(master)` runs on
  `rekordbox._RsMaster`, a stand-in for pyrekordbox's MasterDatabase over the Rust session (only the writers that
  pass `_write(..., rs=True)`: sync, set_colors, set_genres, write_hype, set_track, write_playlists, tempo_load,
  tempo_unload; write_cues, the grid writers and sync_tracks stay on pyrekordbox until 10b-2).
  - What one pyrekordbox commit changes (probed on a copy of the real master.db, its registry traced): one USN step
    per tracked change (`c.ColorID =`, `c.Genre =`, an `add` = on_create, a playlist's Name after its create, each
    sibling Seq shifted by a create, one step per delete (+1 for a folder with children), one per moved song list),
    then every row a step names gets `rb_local_usn` = that step's number and `updated_at` = now, agentRegistry's
    localUpdateCount = the last; created rows: all columns given (ID from 4 random bytes >> 4, >= 100, unused;
    UUIDs uuid4; song ID and UUID both uuid4, UUID drawn first); delete cascades songs and sub-playlists;
    masterPlaylists6.xml: a NODE added per new playlist (Timestamp = int(now.timestamp() * 1000)), removed per
    deleted one, then every playlist's Timestamp set from its updated_at where they differ by more than 1 s, and the
    file saved as minidom's toprettyxml (4 spaces, "utf-8" declaration, blank lines dropped, text-mode line ends).
    Smart playlists' XML as SmartList.to_xml (ElementTree's escaping, &#N; past ASCII).
  - Clock and IDs injectable on both sides: `rekordbox.fixed(now, seed)`; one `now` per write (`write_clock`, never
    microsecond 0: pyrekordbox writes "... 1 +00:00" then); IDs from the OS or a shared splitmix64 stream
    (`_Ids` / `rbwrite::Ids`). Python patches pyrekordbox's `datetime`, `uuid4`, `secrets` per write and gives the
    models' default/onupdate columns one permanent `_column_now` (SQLAlchemy keeps the first callable it ran).
  - Anything the writers lean on that Rust reads otherwise (a non-text or non-digit ID or ParentID, a Seq or TrackNo
    that isn't a whole number, an updated_at pyrekordbox would parse differently or as local time, an XML node with
    other attributes, a non-ASCII or non-plain playlist file) is found when the session opens, before change()
    runs: NotImplementedError, and pyrekordbox does the write. Errors pyrekordbox raises (Seq out of range, a
    parent that isn't a folder, a genre that exists) come back as the same ValueError.
  - Backup, `_backups`, the written-sha1 mark, undo (a backup with ANLZ files is left to Python) and running_state's
    decision (`running_from`, str.splitlines rules) in Rust; check_closed stays Python. Backup names come from the
    write's clock.
  - Bugs found and fixed on both sides (docs/notes/bugs.md): `sync` failed on the real library (Rekordbox 7 leaves
    playlists out of masterPlaylists6.xml; pyrekordbox's remove raised), after which pyrekordbox's class-wide
    tracking stayed off for the rest of the process; the per-write clock swap only took on the first write;
    rusqlite's bundled SQLite had foreign keys on.
  - Gate `--steps rb` writers (`check_rekordbox.check_writers`): 53 steps per side, each side in its own process
    and temp home on its own copy (real, and the odd copy, whose NULL ParentID sends every write to pyrekordbox: it
    checks the fallback only): every table decrypted and hashed after each step, the XML's bytes, the backups
    (master.db by its tables), undo byte for byte, colour guesses: 3034 of 3034 lines identical on both; SmartList
    XML 9 of 9; plant `rb-write` caught. Reads still 22 of 22; `--steps nml` green; pytest 320 passed, 6 skipped.
- **Stage 10, part b-2a: write_cues on the session (November 2026).** `write_cues` passes `rs=True`. Probed in
  pyrekordbox: every attribute set on a cue is one USN step (also an unchanged value), `master.delete` one step,
  `master.add` one step (`create()` runs untracked; columns not given are left out of the INSERT, StatsFull's
  defaults 0 and now). The session adds `grids` (rb::grids_on, on its own connection; each entry carries the
  content ID and UUID it is for), `cues`, `set_cue` (InMsec, OutMsec, CueMicrosec, Kind), `delete_cue`, `add_cue`,
  `unused_id`, `uuid4`; `_RsMaster` stands in for get_cue / delete / add / generate_unused_id / flush. New cue UUIDs
  come from the write's ID source on both sides (write_cues used the stdlib's uuid4, which `fixed()` didn't reach).
  `open` also checks djmdCue: text IDs, InMsec/OutMsec/Kind whole numbers or NULL. Bug fixed both sides: a cue
  with no time on a planned track failed the write. Gate writers: write_cues steps (moves, removes, slot swaps,
  cue/loop/memory adds, a dry run, a missing cue, a NULL-time row planted).
  Left for 10b-2b: write_grids, shift_grids (ANLZ PQTZ through rbox, undo's anlz/files.json in Rust), sync_tracks
  (FolderPath moves, add_content).
- **Stage 10, part b-2b: write_grids, shift_grids and sync_tracks on the session (November 2026).** All three pass
  `rs=True`, so every Rekordbox writer runs on crates/library's session. ANLZ: pyrekordbox's parse + build gives
  back all 526 real .DAT and 501 .EXT files byte for byte, so crates/library's `anlz.rs` splices instead of
  modelling the sections (rbox's writer not needed): the first PQTZ swapped for the new one (24-byte header, the
  0x80000 mark), every PQT2 taken out of the .EXT, every other byte kept, the 28-byte file header with the new
  length. rekordbox.py splices the same way in pure Python (no more AnlzFile.build), and on the 526 real files the
  Rust splice, the Python splice and pyrekordbox's build agree. The .DAT path is share/ + AnalysisDataPath, .DAT, as
  `anlz_path` makes it. `save_anlz` (backup anlz/, files.json as json.dumps(indent=1) through store's pyjson) and
  undo's ANLZ part are in Rust. The session adds `content_anlz`, `content_paths`, `BPM` / `FolderPath` /
  `OrgFolderPath` / `FileNameL` in `set_content` (one step each), and `add_content`. Probed: its INSERT names
  all 78 model columns (NULL where not given), IDs from the write's source (ID, then rb_file_id checked on its own
  column, then uuid4), ContentLink = the TRACK menu item's rb_local_usn (.one()), DeviceID / MasterDBID from the
  first djmdDevice row, FileType by the suffix in capitals, FolderPath as str(Path(...)) with forward slashes,
  dates as 'YYYY-MM-DD' text. Bugs fixed both sides: the splice (a garbled PSSI unmasked, a long header raising
  mid-write) and the added tracks' date from the wall clock. Gate writers: write_grids and shift_grids steps (a
  dry run, tempo/beat-1 changes, not analysed, a grid changed since approval, a cue pushed before the start), the
  touched ANLZ files' bytes and the backups' anlz/ in every snapshot, sync_tracks (moves incl. OrgFolderPath, adds
  incl. a refused .txt, a .Mp3, a non-ASCII name, a `./` path); plant `rb-anlz`.
- **Stage 10, part c: the pure parts of sync.py, library.py and trackfiles.py (November 2026).** Pure, now in
  crates/library's `plans.rs`: `trackfiles.plan` (Python passes `(name, size)` and `(path, size)` lists; Rust hands
  back indexes, so the apps' own keys, Traktor's XML elements included, never cross), `trackfiles.stats`' examples
  (the old names resolved in Python first), `sync._sorted_out` on the folders Python finds (Traktor's settings, the
  sampler; POSIX only: Windows' `is_relative_to` folds case, so it stays on Python there), `sync._listed` and
  `sync.text`. Each has `python=True` for the reference; a size that isn't a whole number or a path that isn't
  UTF-8 falls back to the Python, which raises as it always did. Python's string rules copied: `str.casefold` from a
  new CASEFOLD table in pytables.rs (scripts/gen_library_tables.py; ß → ss, Σ/ς → σ, which Rust's `to_lowercase`
  doesn't do), NFC, `os.path.basename`, `PurePosixPath` parts (exactly two leading slashes keep "//", "." and empty
  parts dropped). Staying in Python: `trackfiles.known` (cache.db and the disk), all of library.py (it only routes
  on settings.json to the backend modules), sync's readers, writers, `run` and `undo`, and `_diff` (pure, but it
  compares untyped values: it goes when those reads are typed). Also: `rbwrite::Session` takes a NULL ParentID
  (`Playlist.parent` is an Option; pyrekordbox reads None), and `delete_playlist` renumbers siblings with
  `ParentID IS ?1`, as SQLAlchemy's `== None` makes `IS NULL`, so the odd copy's playlist writes run on Rust too.
  Gate: `check_plans` in dsp/check_rekordbox.py on the real library's paths (60 analysed tracks made to look moved,
  under other case, NFD and casefold names, sizes at and past the slack) and made-up ones (ß, Σ, two candidates, a
  duplicate key, a size as text, sampler/loops/recordings and root/"." paths); plant `rb-plan`. Tests:
  tests/test_plans.py.
- **Stage 11, Tempo and Lexicon, part a: the pure parts (November 2026).** Plan for stage 11: 11a, the pure parts
  of tempo.py and lexicon.py; 11b, the NML entry edits of `build_view` and `unload` on crates/library's traktor
  helpers. Left in Python on purpose: the view caches and scans (`view_db`, `scan`, `refresh`), file and NML I/O
  (`export`, `write_nml`, `load`, `unload`), Rekordbox (already on crates/library), Lexicon's HTTP (`_call`,
  `tracks`, `_edit`), its main.db (`backup`, `known_paths`, `missing`) and the state files. Now in `crates/library`
  `tempo.rs` (`shifted_colour`, `compare_rows` on the rows Python joins, `report`, `report_text`: Python's
  round-to-even, numpy's pairwise mean and median, `Counter.most_common`'s tie order, `:g`/`:+.Nf`/widths) and
  `lexicon.rs` (`_paths`, `smartlist`'s rule, `build`'s diff, and `unload`'s restore plan, now a pure `_restore`
  that `unload` applies; values as Lexicon's JSON, with Python's equality). Bindings in crates/py `tempo.rs`;
  each Python function takes `python=True` and falls back on a value Rust doesn't take (a bool, a colour that
  isn't text, no tempo change). Gate: step `tempo` (dsp/check_tempo.py), on a view made from the normal library's
  rows in memory (colour shifts with halves, genre swaps, hype moves, source BPMs of 0/None/126.71) at 145, 128 and
  99.5 BPM, and on made-up Lexicon tracks in Lexicon's forms (/Volumes/<disk>/…, C:/…, NFD, odd colours, energy
  as int, float, 0, None, held tracks, tracks gone): 79 of 79 identical. Plants `tempo-report` and `lex-plan`, both
  caught. No real view or running Lexicon needed. Tests: tests/test_tempo_lexicon_rs.py. No bugs found.
- **Stage 11, part b: the NML entry edits of `build_view` and `unload` (November 2026).** crates/library
  `tempo.rs` `build_view_pass` (fix_entry: `_loc_key`, `_info`, `_set_or_drop`, multi-genre, shifted colour,
  hype into the comment, old hype out of Comment 2, `stamp_if_unchanged`, the remembered changes, the examples)
  and `unload_pass` (your values back where the view's still are, the stamp put back unless Traktor moved it,
  the "kept your change" lines), on write.rs's `each_entry` / `set_info_attr` / new `drop_info_attr` and
  traktor.rs's stamps. Python keeps the view DB, `_collection_span`'s SystemExit, the stats dict, `multi_genre`
  (passed in, as 11a), `known_genres` and the Smartlist folder swap (already on traktor's Rust helpers).
  `unload`'s pass is now `tempo.unload_text`. Both take `python=True`; `_rs` also falls back on
  NotImplementedError (a NaN colour position, an entry with no paths). Gate: step `tempo` now also runs
  `build_view` at 145 and 99.5 BPM on the real collection.nml's text (read only) with the made-up view, and
  `unload_text` on the view as built and on a copy edited "in Traktor" (genres and colours by hand, colours
  0 / 8 / ٣, a moved stamp, a remembered key that isn't there): output text byte for byte, remembered changes,
  stats, kept lines; 93 of 93 identical (491 tracks, 767 restored, 71 kept). Plant `tempo-nml` caught; nml gate
  still green. One bug fixed on both sides (docs/notes/bugs.md: unload's colour names);
  tests/test_tempo_unload_colours.py.
- **Stage 12, Mixes, part a-1a: tracklist.py's pure key and placing parts (November 2026).** Plan for 12a: 12a-1a
  (this), 12a-1b (`_runs`, `chapters`, `parse_offset`, `anchor`, `to_video`, `mood_energy`, `highlights`,
  `describe_highlights`, `tracks_heard`), 12a-2 (mixreport/clips/clipdesc/standalone pure parts). Now in
  `crates/library` `mixes.rs`: `parse_start` (strptime's own patterns and priority, `\s+`, case-blind T, datetime's
  range checks; ASCII only), `place`, `slot`, `window` (builtin min/max), `key_relation`, `camelot_step` (int() on
  the number), `_speed`, `_off_key` (half-to-even round), `_library`'s reads (on Python's `file:…?mode=ro` URI; NFC
  stays Python's), `_pick_keylock` (the choosing half of `_fit_keys`, now its own function; `pool.measure` stays
  Python's), `_key_check` and `_key_summary` (the end of `check`, now their own functions), `corrected`'s psy/juke
  hold (float32 in and out) and `mixing_effect` (a stable argsort). Bindings in crates/py `mixes.rs`; each takes
  `python=True`, and a value Rust doesn't take (non-ASCII text, a bool, NaN, a code int() refuses, a non-float32
  array) falls back to Python. `check`, `_rejudge_genres` and the rest of the measuring stay Python. Gate: step
  `tracklist` (dsp/check_tracklist.py) on the 15 saved mixes in logs/ with a readable history: plays placed at the
  recording start and at shifted starts and lengths, every slot/window at each lag, the saved tracks' keys, BPMs and
  heard keys under both verdicts, the library and the tempo views' rows, 333 tracks' cached style scores (also with
  ties made on purpose), and made-up edges (odd Camelot codes and --start texts, inf/NaN/negative BPMs): 14872 of
  14872 identical in 3 s; a spy saw all 14 Rust functions run. Plant `tracklist-key` caught. Two bugs fixed on both
  sides (bugs.md): `_speed` hung on an inf or negative BPM, and `mixing_effect`'s ties came out in a build-dependent
  order. Tests: tests/test_tracklist_speed_ties.py.
- **Stage 12, Mixes, part a-1b: tracklist.py's chapters and clip picks (November 2026).** Now in `mixes.rs`:
  `_runs`, `parse_offset` (float() per part; past 13 parts, or a text Python exits on, Python runs), `anchor`,
  `to_video` (builtin max; int - int stays Python's, it is exact there), `chapters`, `mood_energy` (the heads' own
  dtype for the mean, then numpy's `interp` steps), `highlights` (numpy's pairwise sum for every `mean`, started
  from 0 as add.reduce does: checked on 3000 random lengths; Python's `round(x, n)` as Rust's exact `{:.n}`; the
  sort as Python's tuples, a NaN score falls back), `describe_highlights` (all worked out before anything is set,
  so a fallback sees the dict untouched) and `tracks_heard` (a stable sort), with `fmt_time` and `_seconds` as
  helpers (divmod's floor for negative times; int() per part). Gate step `tracklist` extended: the saved
  timelines, chapters and highlights of the 15 mixes and copies with the tracklist cut short, squeezed into 5 s
  plays, nameless or missing, offsets NaN/negative/int; tracks heard on sliding windows; mood heads and short-term
  loudness made from each timeline (seeded noise, NaN/-inf, silent ends, float32 and float64, 5 clip settings,
  energy weights): 19775 of 19775 identical in ~50 s (Python's own `highlights` is the slow half). A spy saw all 9
  run; the only fallbacks were the planned edges. Plant `highlight-rank` caught. No bugs found.
  Tests: tests/test_tracklist_clips_rs.py.
- **Stage 12, Mixes, part a-2a: the pure parts of mixreport, clips, clipdesc and standalone (November 2026).** Plan
  for the rest of 12a-2: 12a-2a (this), 12a-2b (standalone's `Mix`, `bands`, `_stretch`, `_db` and `find`'s core,
  with hooks back into Python for the audio; its gate needs the mix audio). Now in `crates/library` `mixtools.rs`,
  on the saved results as `Json` (store's ordered values, glue's converters; float repr as Python's): mixreport's
  `_secs`, `keys` (split around `_library_keys`, which stays Python's), `view`, `shape` (web.played_tracks stays
  Python's and is passed in per mix), `arc`, `report`'s rows and transitions (`report` = `load` + the new
  `summarise`) and `text`; clips' `parse_pick` (returns the suggestion itself), `rank_with_movement`, `_stamp`,
  `_label`, `_check_fits`; clipdesc's `confident`, `per_second` (float32 widened as np.where + astype do),
  `video_offset`, `parse_at`, `line`; standalone's `seconds`, `clock`, `_longest`, `_near`, `_near_bars`, `_plain`
  (the regex as a scan), `_credit`, `_date` (ASCII; a year before 1000 is Python's), `piece` and `summary_lines`.
  Python's rules kept: `x or {}`, `.get` defaults, `sum()` left to right (3.11, no compensated sum), numpy's
  pairwise mean and nanmean, `round(x, n)`, `max` / `Counter.most_common(1)` keeping the first of equals, list
  indexes that wrap, `str.splitlines`; only floats into numpy means (ints there fall back). Bindings in crates/py
  `mixtools.rs`; each Python function takes `python=True`, and anything Rust doesn't take runs Python
  (tracklist's `_rs` gained a `prefix`). I/O stays Python's: `load`, `_library_keys`, ffmpeg, Demucs, the cuts.
  Gate: step `mixtools` (dsp/check_mixtools.py) on the 18 saved mixes in logs/ (as the Mixes tab loads them) and
  copies with fields dropped, emptied, None, NaN, int or the wrong type, clips and clip lines made from each mix's
  highlights, odd --pick / --at texts, NaN/inf times, float32/float64 loudness, seeded level columns: 63419 of 63419
  identical; a spy saw all 28 Rust functions run. Plant `mixtools-text` caught. No bugs found (one first-run
  difference was the port's: `_date` on a non-dict). Tests: tests/test_mixtools_rs.py.

- **Stage 12, Mixes, part a-2b-1: standalone's numbers (November 2026).** 12a-2b is split in two: 12a-2b-1 (this)
  and 12a-2b-2 (`find`'s core, the callbacks for load/load_stems/split/grid/say, its threads). Now in
  `crates/library` `standalone.rs`: `bands` (realfft in float64 as numpy 1.26's pocketfft; the band sums float32
  per bin in order, as np.add.at does; frames on threads), `_stretch` (round half to even), the `Mix` class
  (`keep`, `M`, `W`: float32 means down the columns in turn; `logz` with numpy's pairwise row mean; `locate`, the
  complex band sum pairwise as numpy's; `line_up`, np.arange's start + i * delta and linspace's rules; `_frames`;
  `gains`) and scipy 1.17.1's `nnls` (its __nnls.c, Lawson-Hanson, with reference LAPACK's dlarfgp, dlarf and
  dlartgp). Bindings in crates/py `standalone.rs` (`standalone_*`, class `standalone_Mix`); `bands`, `_stretch`,
  `Mix(..., python=True)` and `_nnls` keep numpy/scipy as the reference, and input Rust doesn't take runs in Python.
  Exactness, as commonly accepted for a numeric port: values to float rounding, decisions equal. Gate step
  `standalone` (dsp/check_standalone.py, seconds, no real audio): three synthetic originals and a 5-minute mix
  blended from them at other speeds; the Python twin is given Rust's M and W so each step sees the same input.
  Bands within 1e-5 relative (edge lengths, float64 input); W exactly 1 / M.mean(0); every one of 237 lineup
  points at the same offset, match within 1e-6 relative (numpy's norm goes through float32 BLAS); the 3 line-ups'
  speed, offset, agree, span, ok equal, S byte for byte; gains within 1e-9; 600 random NNLS problems (rank-
  deficient, zero columns, negative b) within 3.5e-14 of scipy, the same ones raising. A spy saw every Mix method
  run in Rust. Plant `standalone-math` caught. `find` still fits with scipy and Python's loops (12a-2b-2). No bugs found.
- **Stage 12, Mixes, part a-2b-2: standalone's `find` (November 2026).** `crates/library` `standalone_find.rs`:
  `find` from the tracks on (`_place`, `reference`, `fit` with the Rust NNLS, `level`, `change`, `changed`,
  `solo_run`, `_db`, the out dict), on stage 12a-2b-1's `Mix`, calling mixtools' `longest`, `near_bars`, `piece`,
  `credit`, `date`, `clock`, `st_seconds` directly. load/load_stems/split/grid/say are a `Hooks` trait; the binding
  (`standalone_find` in crates/py `standalone.rs`) runs with the GIL released and takes it only for each hook call.
  Threads as Python's: a reader pool (`max(1, min(5, cpus // 2))`) reading each eligible track's original, then its
  stems, in tracklist order; a lock per track number (lined up once); one lock around Demucs; a pool of `workers`
  threads running the changes in order, then the solo reworks; the first error in change order re-raises, the jobs
  not started yet are dropped. A hook error is caught where Python's `except Exception` catches it (its `str()` in
  the same why/say text); a stop (KeyboardInterrupt, SystemExit) re-raises. MIN_BARS and MIN_SECONDS come from
  standalone.py (tests set their own); any other constant set differently returns NotImplemented and the Python
  runs, as does a mix too short for one band frame. `find(python=True)` is the Python reference, every helper in
  Python too. Output rows are lists where Python's are tuples (the same JSON in the cache). Gate step `standalone`
  now also runs `find` on its synthetic mix with stand-in hooks (a stem file, a band-split stand-in Demucs, a grid,
  a missing and an unreadable file) under 4 settings (default, multi off, clean 6 dB with 1 worker, solo and
  separation off): the whole out dict equal with floats within 0.1 dB (levels are rounded to 0.1), say lines equal;
  a say raising KeyboardInterrupt / RuntimeError re-raises on both sides; a spy saw Rust's find run. Plant
  `standalone-find` caught. Rust ~5 s vs Python ~7 s with the Python stand-in Demucs, 0.6 s vs 2.2 s without.
  The real-mix gate is step `standalone-real` (slow, only when asked; `--mixes N` for the first N): every saved
  mix in logs/ with a tracklist and its recording on disk, `find` with the app's own hooks (real decoding, stem
  files, the DJ app's grids, separate_missing off), the mix decoded once for both sides, compared as above; plant
  `standalone-find` applies. Run 2026-11-29: 14 of 15 mixes identical, every decision equal on all 15. The one
  miss is known and accepted, not a bug: Recording_2026-11-23_21h11m02s.wav, the bar at 2096.75 s
  (changes[13].bars[75][3], solos[11].bars[53][3]) reads -37.4 in Rust vs -37.2 in Python. It is a near-silent
  track in an ill-conditioned NNLS fit (cond 1e8, gain about 2e-5). The NNLS port matches scipy on the same inputs,
  and the 1e-5 band differences alone move Python's level from -37.32 to -37.07. Don't chase it again. No bugs found.
- **Stage 12, Mixes, part b: plan (November 2026).** What still runs in Python on the Mixes routes, and the split
  into 12b-1 to 12b-7 with a gate for each, is in "Stage 12b: plan" above. The plan adds the mix's groove steps
  (`groove_measure`, `groove_headline` and groove_genre's mix side) as 12b-3. No code ported yet.
- **Stage 12b-1: reading the history (November 2026).** `recording_start`, `_key_name`, `_tracks_tail`,
  `_tracks_index`, `read_history` (with `_local_path`), `_overlap` and `find_history` run in Rust (`crates/library`
  mixes.rs, on stage 9's XML reader and `location_paths`). Python's rules are kept: re's Unicode `\d` and `re.I`
  (the Kelvin sign and long s), int()/float(), and timedelta's half-to-even microseconds. `_tracks_index` is still
  read only when a track's file is missing (Rust asks for it). `prepare` stays a Python driver over these, because
  `resolve_audio`, `_audio_length`, `log` and `NoHistory` are Python. It takes `python=True`, and its Rekordbox
  branch runs on stage 10's `history_rows` through `rekordbox.histories`. Gate step `tracklist-history`: 610 of 610
  identical. It covers 174 real history files (only read), `find_history` and `_overlap` at 15 saved mixes' starts
  and shifted ones, `prepare` (named, unnamed, `--start`, no file, explicit files, a copy of master.db) and made-up
  NMLs. The plant `tracklist-history` is caught, and a spy fails the step if a Rust function never ran. Bug fixed on
  both sides: one bad attribute or file stopped the lookup (docs/notes/bugs.md).
- **Stage 12b-2: the Mixes report (November 2026).** mixreport's `load`, `_library_keys` and `report` run in Rust
  (`crates/library` mixtools.rs). `load` keeps web._json_in's rules: UTF-8 with errors="replace", `raw_decode` from
  the first `{` (`store::pyjson::raw_decode`), Path's suffix, name and sort rules, st_mtime as CPython builds the
  double (1 ns apart reads as equal), and the first of equal mtimes wins. JSON that Python reads but `Json` can't
  hold (an int past i64, a lone surrogate) makes the call fall back to Python. `_library_keys` opens the library
  read-only and looks paths up as `str(collection.nfc(p))`, which on POSIX normalises `//` and `/./`. On Windows,
  paths WindowsPath would rewrite fall back to Python. `report` runs the whole report in one call.
  `web.played_tracks` (stage 14) stays Python and is called back for shape. If it raises, the whole report runs in
  Python. Gate step `mixreport`: 28 of 28 identical, on logs/ and on copies (teed stderr, a stray `{`, broken JSON,
  non-mix files, odd names and `file` values, equal and 1 ns mtimes, two folders, NFD and unnormalised paths, bytes
  that aren't UTF-8, big ints, lone surrogates, no library, a library under `lib#1?x`). The plant `mixreport` is
  caught, and a spy fails the step if a Rust function never gave the answer. Two bugs fixed (docs/notes/bugs.md):
  `#`/`?` in the library's path (both sides), and `\u+041` accepted by Rust's JSON reader.
- **Stage 12b-3: the groove of a mix (November 2026).** groove_genre's mix side runs in Rust (`crates/analysis`
  groove.rs, bindings in crates/py groove.rs): `summarize` with `_tempo_sections` and `find_breakdowns` (scipy's
  `butter(4, [40, 110], fs=11025)` kept as its SOS doubles, `sosfilt` step for step, numpy's pairwise means),
  `window_starts`, `analyze`'s driver (`groove_analyze`: the windows on threads, a batch per thread count with
  progress after each), `genre_evidence` (the GENRES table, ALIASES, `_range_fit`, `_ramp` with np.clip's rules)
  and `why`, plus analysis' `groove_measure` (on `groove_analyze` instead of the pool) and `groove_headline` (with
  dj_genres.json's rules; nothing written to `result` before it is all worked out). Sorts follow CPython 3.11's
  (count_run then binary insertion for NaN keys under 64 items; longer NaN lists fall back to Python). One value is
  not bit for bit: `gallop_profile`'s 48-point FFT isn't pocketfft's (exact on 73 of 300 seeded cases, at most
  1 ulp off; equal after `_rounded`'s 3 places). Gate step `groove`: 1675 of 1675 identical: seeded windows
  through `summarize` with and without seeded audio, `find_breakdowns` (odd BPMs, 0, negative, empty), the driver
  against Python's loop over the same windows, and the 7 saved grooves plus 36 made-up ones (table edges, NaN, inf,
  ints, missing keys) × seeded score dicts (alias spellings, ties, 400 styles, ints) through `genre_evidence`,
  `why` and `groove_headline`. The plant `groove` is caught, and a spy fails the step if a Rust function never
  gave the answer. Bug fixed: a NaN score made `top_styles`/`dj_genre` panic (docs/notes/bugs.md).
- **Stage 12b-4: the tracklist check (November 2026).** `tracklist.check` after `place` runs in Rust
  (crates/py check.rs, `mixes_check`): `_library` (read-only, stage 9's NFC), `_sound_references` (cache rows through
  crates/store on Python's sqlite3 connection; the view's cache.db, version and stretch ratios passed in directly,
  no global swapped), the played tempo and `_fit_keys` (`pool.measure` stays a Python hook, the meters as Rust
  closures), `_patch_mean`, `_overlap_share`, `_acts`, the per-track rows and `_rejudge_genres` (np.average as numpy
  adds it, then 12b-3's Rust `groove_headline`, Python's on a value it doesn't take). Nothing is written to `result`
  before everything is worked out: a TypeError runs the Python (measuring again). `summary` is Rust too
  (summary.rs, `mixes_summary`; standalone's lines through `standalone.summary_lines`). Gate step `tracklist-check`:
  728 of 728 identical against a fully Python run (every `_rust` None) on the 15 saved mixes with a history × 8
  cases (seeded pool, the saved tracklist replayed, no model, empty acts, no BPMs, a view exactly 3 BPM off, none
  within 3, a median speed at `SPEED_GENRE`; float32 and float64 moods) on copies of the real library, cache.db and
  views, plus 8 made-up summaries; all 120 checks answered in Rust. The plant `tracklist-check` is caught, and a
  spy fails the step if `mixes_check` or `mixes_summary` never gave the answer. Bugs fixed (docs/notes/bugs.md): a
  view folder that isn't a number, a segment led by a play with no title and no path, "at None BPM", and
  `_in_view`'s STRETCH and collection.db side effects.
- **Stage 12b-5: the mix's measuring (November 2026).** On analyze_core's route a mix's steps after the timeline
  run in a `MixPool` (crates/py mixpool.rs) instead of `AudioPool`'s processes: `measure(jobs, meter)` takes
  `_measure`'s jobs on rayon threads with the same slices (Python's `int()` and slice rules), RhythmExtractor2013's
  BPM, Essentia's edma key or the KeyCNN camelot (the Rust net; under ~2 s keycnn's librosa fallback, as Python),
  the same errors and the same meter lines on `sys.stderr`; another `fn` is a TypeError. No mix copy goes to disk.
  `_mix_steps` (now with `python`) stays a six-line Python driver over steps that are all Rust: `groove_analyze`
  (12b-3, windows on threads), `groove_headline` and `mixes_check` (12b-4) measuring in the MixPool.
  `analysis._mix_pool` picks it; without one (or `python=True`) `AudioPool` stays. Gate step `tracklist-real`
  (slow, `--mixes N`): each saved mix with its recording and history decoded once by analyze_core on a copy of the
  home, then `_mix_steps` in Rust against python=True with AudioPool; the result dict, every measure call (jobs and
  answers), chapters, the summary text and the say lines compared. The plant `tracklist-real` (half a BPM on the
  first measured tempo) is caught; a spy fails a mix whose measuring wasn't MixPool's or whose groove_analyze,
  groove_headline or mixes_check didn't answer. pytest: tests/test_mix_pool.py (MixPool against `_measure`).
- **Stage 12b-6: clips (November 2026).** `clips.main` after the tool and video checks runs in Rust (crates/py
  clips.rs, `clips_main`): `suggestions`, `_tool` (PATH, then `TOOL_DIRS`, as shutil.which), `_encoder` (once per
  ffmpeg path; Python's `_encoder_of` now caches the same way), `_duration`, `_cut` with the same ffmpeg argv, the
  movement measure, the previews (stale ones removed, cut, ranked, renamed) and the picks (names, clashes, `--force`,
  dry run), printing through Python's `print` and raising the same SystemExit and OSError. Movement is numpy's
  float32 mean exactly: the reduction runs in buffers of 8192 values (the first starts from its element 0), a
  pairwise sum in each, then the float64 divide rounded to float32 (numpy 1.26). An analysis that isn't UTF-8 or
  that Rust's JSON can't hold raises TypeError before anything is printed: Python then reads it. Gate step `clips`:
  a stand-in ffmpeg/ffprobe over each saved mix (as saved, and with video = recording times) × 14 variants plus
  11 broken-input cases, 473 cases: argv, text, errors and files identical (2902 lines), the movement of every
  stand-in decode identical to numpy's; then the real ffmpeg on a 60 s testsrc + sine video (text identical; the
  file bytes only by name, since two Python runs with VideoToolbox differ). Plant `clips` (one row's spacing) is
  caught; a spy fails a case Rust didn't answer (or did, on the two files Python must read). Four bugs fixed on
  both sides (docs/notes/bugs.md). pytest: tests/test_clips_main.py.
- **Stage 12b-7: clips describe (November 2026).** `clipdesc.main` after the analysis check runs in Rust (crates/py
  clipdesc.rs, `clipdesc_main`): `decode` (the same ffmpeg argv), `Recording.match` (float64 running sums as numpy's
  sequential cumsum, `clip.mean()` as numpy's float32 pairwise sum over the whole array, with no 8192-value buffers
  on a 1-D array, unlike 12b-6's 2-D diff; the FFT through realfft), `_rise` and `own_sound`'s LUFS (Rust loudness),
  `describe`, `save` (`json.dumps(indent=2, ensure_ascii=False)` as `pyjson::dumps_indent`, then .tmp and rename)
  and `main`'s lines; `clip_files` too (`clipdesc_clip_files`). ffmpeg is found by Python's `_ffmpeg` (its
  SystemExit), and each clip's own analysis is Python's `analyze_file` on the temp WAV (analyze_core on the core
  build). TypeError means fall back to Python only before anything is printed or run; one raised later carries
  `rust_started` and Python raises it again instead of starting over. Gate step `clipdesc` (decodes recordings):
  copies of the mix with `described_clips` (its clips cut again where they were placed) and three more recordings
  (a plain clip, -6 dB with a fade-in, one from another recording, one under 1 s) × plain, --save, --json, --at
  with the offset and --at with none: text, stderr, report and saved JSON identical; each clip analysed once on a
  temp cache.db. Plant `clipdesc` (one line's spacing); a spy fails a run Rust didn't answer. pytest:
  tests/test_clipdesc_main.py (`clipdesc_match` against numpy on synthetic sound: at, score and next identical).
- **Stage 13-1: settings.json and finding the library (November 2026).** (The stage 13 plan was proposed in a
  session but never written here; 13-1 follows the task as given.) `crates/store` settings.rs: `app_setting` and
  `save_app_setting` (json.loads; a missing, unreadable, non-UTF-8, BOM-led or non-object file is the default;
  json.dumps(indent=2, ensure_ascii=False), "\r\n" on Windows as text mode writes, `.part` then rename; an int past
  i64 or a lone surrogate: Python's). `crates/library` pathpy.rs: Python 3.11's `str(Path)`, `.parent`, `.name`,
  `expanduser` ("~user" and no HOME: Python's), posix/nt `normpath`, `normcase`, `os.path.join`,
  `posixpath.realpath` (lstat per name, the case as typed; Windows: canonicalize without `\\?\`), and pathlib's
  `exists`/`is_file`/`is_dir` raising what 3.11 raises (EACCES) and answering no to the rest. find.rs:
  `library.app`/`choose_app` (repr of a non-ASCII name: Python's), traktor.py's `documents_dirs` (the Known Folder
  through shell32 on Windows), `traktor_glob` (glob's rules for the three patterns used: hidden names left out,
  "Traktor*" only folders, a literal last name by lexists, case as normcase; an escaped Windows folder with glob
  characters: Python's), `_folder_version`/`_version_key` (re's Unicode `\d`/`\D`/`\s`, int() of any length,
  st_mtime's float), `auto_`/`chosen_`/`check_`/`choose_`/`find_`/`newer_collection`, `mac_path`,
  `recording_dirs` (the Settings.tsi regex with `[^>]*`'s backtracking: the last `\sValue="…"` in the tag);
  rekordbox.py's `default_dirs`, `auto_`/`chosen_`/`check_`/`choose_database`, `find_collection`. Bindings in
  crates/py find.rs; the Python side passes analysis.SETTINGS each call (tests swap it). Two fixes on both sides
  (docs/notes/bugs.md). Gate step `find-library` (`dsp/check_find.py`, seconds): this computer read only, then a
  made-up home with odd Traktor folders, .tsi files, settings files, typed paths, mac_path values and the choose_*
  writes byte for byte; 364 of 364 identical. Plant `find` (drops a Recordings folder); a spy fails it if Rust
  answered nothing. pytest: `tests/test_find_library.py`.
- **Stage 13-2: collection.py's scan side (November 2026).** crates/library collection.rs, bindings crates/py
  collection.rs, wired in collection.py through `_rs` (traktor.python_only() and a mocked `collection.os`, the
  tests' Windows rules, run Python's code). In Rust: db()'s `tracks` table, ALTERs and indexes (the genre-switch
  migration of an old file stays Python's, called when Rust says the file needs it), `nfc` (the library's
  unicodedata-14 NFC), `sync_conflict`, `under`, `_missing_for_good` (pathlib's parts, `posixpath.ismount`),
  `find_audio` (os.walk's rules: links to folders listed but not entered, hidden folders and files and "._" left
  out, splitext's extension lower-cased; sorted as 3.11 sorts Paths, by parts, lower-cased on Windows; a non-UTF-8
  name: Python's), `to_row` (read_tags through crates/tags, st_mtime's float truncated, local strftime; Windows:
  Python's; any input where Python raises: Python's, which also gives the error), `save_row`, `store_traktor_info`
  (apply_manual stays Python's), `_drop_decomposed_duplicates`, and export_csv's text (csv.writer's QUOTE_MINIMAL,
  "\r\n", repr of floats, whole BPMs, multi_genre). The scan loop, its workers, write_tags, holds, manual edits and
  search stay Python's (13-3). No bugs found on either side. Gate step `collection` (`dsp/check_collection.py`,
  ~6 s, read only): find_audio over the real folders and a made-up tree, the path helpers on every path in
  collection.db plus odd ones, to_row on every real track (a result rebuilt from its row, each genre mode) and odd
  results, and on per-side copies of collection.db (real, old schema, new) db(), save_row, the decomposed-duplicate
  cleanup, store_traktor_info (the real DJ app's values and made-up ones) and export_csv byte for byte; 5437 of 5437
  identical, every real row through Rust (216 odd results Python's, all ones where Python raises). Plant
  `collection`; the step fails if any of the twelve Rust functions never answered. pytest:
  `tests/test_collection_rust.py` (a whole scan of the test library on both sides: same collection.db and CSV).
  Not run yet: stage 13's gate proper, a full real scan on both sides (long; asked first).
- **Stage 13-3: the rest of collection.py (November 2026).** crates/library colledit.rs, bindings crates/py
  colledit.rs, wired through `_rs` as 13-2 (each Python function keeps its own `sqlite3.connect`/`with` and hands the
  connection over; Rust answers NotImplementedError only before it writes anything). In Rust: holds (`_hold_db`'s
  tables, `held`, `set_hold` with `total_changes()`, `holds_list`, `hold_matching`'s values, its SystemExit messages
  and answer), hand values (`manual`, `apply_manual` with `_is_native` by `Path.resolve`, `set_manual`; int()/float()
  of the text: Python's ValueError), the feedback log (`_feedback_table` made from the old hold/cue/grid tables,
  `log_feedback` with json.dumps(ensure_ascii=False): numpy data Python's, `feedback_counts`), colour guesses, and
  the tags: `camelot_to_key`, `camelot_neighbors`, `_wanted`, `write_tags` (cache key from crates/store, crates/tags'
  file, the error text as the tags binding's exception gives it, the re-key through `collection._rekey_rows`),
  `tag_from_db` and `untag` (the roots resolved as Path.resolve; log lines through `log`), plus `summary`, `search`
  and `mix_suggestions` (find_one inside; `:g` of the tolerance). store's pyjson got `dumps_utf8`. Four fixes on both
  sides and one speed fix (docs/notes/bugs.md). Gate step `colledit` (`dsp/check_colledit.py`, ~2 s, read only):
  Camelot codes, `_wanted` on every real row × 7 field sets, then per side on a copy of collection.db and 24 real
  files plus a real clip as FLAC/WAV/AIFF/M4A/Ogg/Opus: summary, 17 searches, 76 mix suggestions, holds, hand values,
  feedback, guesses, 8 tag_from_db runs, write_tags, untag; answers, log lines, re-keys, the dumps (times masked) and
  the files byte for byte: 3617 of 3617 identical (32 files written and restored). Plant `colledit`; a spy fails the
  step if any of 25 Rust functions never answered. pytest: `tests/test_colledit_rust.py`. Left Python's: the scan
  loop and its workers, `regenre`/`refresh_my_genres`/`my_genres_preview`, `load_traktor_info`, `_score_hype`,
  `main_scan`, `_migrate_genre_switch` (13-4). Still not run: stage 13's full-scan gate (long; asked first).
- **Stage 13-4: collection.py's scan loop (November 2026).** crates/library scanloop.rs, bindings crates/py
  scanloop.rs, wired through `_rs`. In Rust: `scan` after its model check and db() (find_audio first, as it writes
  nothing, then the decomposed-duplicate cleanup, the DJ app's tracks merged and sorted as Paths, conflict copies,
  excluded and recording folders, todo by size/mtime, gone files, Traktor's values stored, the loop: Traktor's
  BPM/key on each result, `write_tags`, the stat, `save_row`, the error count and the progress line with Python's
  padding, `:.2f`, repr of floats, `fmt_time` and `multi_genre`; the stop message, `this_run`), `load_traktor_info`'s
  values after `library.track_info`, `regenre` (Counter.most_common's order), `refresh_my_genres`' writes,
  `my_genres_preview` (a negative limit as Python's slice), `_migrate_genre_switch`'s SQL, main_scan's `--write-tags`
  check. Hooks back into Python (`collection._ScanHooks`, `_GenreHooks`): the worker pool and `analyze_file` (process
  spawning needs the interpreter until stage 14), `library.all_collection_tracks`, `traktor.recording_dirs`,
  `prune_cache`, `hype.compute`, `log`, the CSV file, the cached genres and own-genre predictions. A hook's exception
  passes through with its own type (new `Error::Raised`, also used now for every SQLite error of collection.rs and
  colledit.rs); a KeyboardInterrupt stops the loop as Python's `except` does (terminate; anything else: close, join,
  re-raise). A result that can't cross (a bool, a numpy float32, a non-str key) runs Python's loop body
  (`_scan_step`, which Python's own loop uses too); a Unsupported write_tags, multi_genre, apply_manual or summary
  mid-scan calls the Python one. A DJ-app path Rust can't take (a lone surrogate) sends the scan to Python after the
  duplicate cleanup (idempotent). Windows: Python's. Four fixes (docs/notes/bugs.md). Gate step `scanloop`
  (`dsp/check_scanloop.py`, ~10 s, read only): per side copies of collection.db, cache.db and 16 real files, a
  stand-in analysis; 6 scans (tags + the real DJ app + an excluded folder, a folder not found, odd results, Ctrl-C
  at the 4th result, an exception at the 3rd, nothing to do), regenre, refresh (3 modes, predicting or not), 4
  previews, load_traktor_info with a hand BPM, the migration on an old file, 8 --write-tags texts: answers, log
  lines, dumps, CSV, files byte for byte, re-keys: 29 of 29 identical. Plant `scanloop`; a spy fails the step if any
  of 7 Rust functions never answered. pytest: `tests/test_scanloop_rust.py`. Not covered by the gate: the spawn pool
  itself (workers > 1; the stand-in can't cross into spawned processes), only by the full-scan gate. Still not run:
  stage 13's full-scan gate (long; asked first).
- **Stage 13-5: jobs.py's pure parts (November 2026).** crates/library jobs.rs, bindings crates/py jobs.rs, wired
  through `jobs._rs` (traktor._NO and python_only() as before). The stage 13 plan is written down now (section
  above). In Rust: `jobs.build(action, options)` for all 33 actions (the page's JSON with Python's truth values,
  `str()`, iteration of a str or dict, `float()`, `:g`, `Path(...).expanduser()`, `is_absolute`, `exists`/`is_file`/
  `is_dir` with 3.11's errors, `resolve`, `suffix`/`stem`/`name`, the start-time and M:SS regexes with Unicode `\d`,
  `re.split(r"[\r\n]+")`, `repr` of ASCII, `isdigit`/`int`; a float, list or dict where Python would print it:
  Python's), `command_line` (shlex.quote), `_scan_counts` (new helper: PRAGMA, the stat per row as `os.stat` and
  `int(st_mtime)`, Python's int/float equality, the COUNTs, on Python's connection), `_coloured` (new helper: the
  regex's greedy `[^>]*` backtracking), `_tempo_views`, `_latest_backup` (new helper: pathlib glob order) and
  `_sync_undoable`. `start` calls the new `build`. Stays Python: see the plan's row. Windows: Python's. Four fixes
  (docs/notes/bugs.md). Gate step `jobs` (`dsp/check_jobs.py`, seconds, read only): 459 option sets in a made-up
  folder with "~" there, 6 command lines, counts on a copy of the real collection.db and 3 made-up ones, the real
  collection.nml and 12 made-up texts, real and made-up tempo views, backups and sync records: 597 of 597 identical
  (Rust answered 434 of the 459 builds itself). Plant `jobs`; a spy fails the step if any of the 7 Rust functions
  never answered. pytest: `tests/test_jobs_rust.py`, 458 passed. Still not run: stage 13's full-scan gate.
- **Stage 13-6: names.py, keys.py, edit.py and mygenres.py's pure parts (November 2026).** crates/library names.rs,
  keys.rs, edit.rs, mygenres.rs, bindings crates/py edits.rs, wired through each module's `_rs` (traktor._NO and
  python_only() as before; Windows: Python's). In Rust: names' `usable` (NFC, Python's strip, `\w` boundaries at
  every start), `plan` (its SQL on Python's connection, the DJ app's names through a lookup into Python's dict,
  `isfile`, the file's tags) and `_stamp_text` (new: `_stamp`'s rewrite of the NML text, the ENTRY and LOCATION
  regexes; `traktor._save` stays Python); keys' `index_of`, `relation`, `compare` (Counter order in the weighted
  sum, Python's round), `report` and `report_text` (Python's format widths by code point); edit's `parse`,
  `find_track` and `_plan` (new: the parsed changes, the fields to clear and `undo`; Rust calls `current` back once
  the input is valid, as Python does); mygenres' playlist and genre sets and `_tempo_view_loaded`. Stays Python: the
  CNN backfill's worker pool, writing the tags and the record, what goes to Traktor/Rekordbox and the database
  writes, training and the refresh (they call code already in Rust). Five fixes (docs/notes/bugs.md). Gate step
  `edits` (`dsp/check_edits.py`, seconds, read only): odd names, a copy of the real collection.db with the real
  Traktor names and a made-up one, the real collection.nml and 7 made-up texts, all 576 key pairs, 80 parse inputs,
  64 plans, the real playlists and Genre field and made-up ones, 14 state files: 847 of 847 identical. Plant
  `edits`; a spy fails the step if any of the 14 Rust functions never answered. pytest: `tests/test_edits_rust.py`, 497
  passed (7 skipped).
- **Stage 13-7: comments.py, model_files.py and _warnings.py (November 2026).** crates/library model_files.rs and
  warnlog.rs, `with_hype` from text.rs (already there for the NML writers), bindings crates/py smalls.rs. Each module
  has its own small `_rs` that imports nothing from the package (model_files runs alone in the Docker image,
  _warnings loads before everything): it reads `traktor.python_only()` from sys.modules when traktor is loaded, and
  falls back to Python without the Rust module, on Windows, or on a lone surrogate. In Rust: `with_hype` (str
  comments, int/bool hypes; anything else is Python's), the five model tables, `download`'s plan (per file in its
  order: ok, get or optional, from the folder's files as `exists() and st_size > 0` sees them), `_fetch`'s curl
  commands, `route_warnings`' decision and the log append (mkdir -p, append, every I/O error swallowed). Stays
  Python: the curl subprocesses and urllib, `formatwarning` and the local time stamp. Two fixes (docs/notes/bugs.md).
  Gate step `smalls` (`dsp/check_smalls.py`, seconds, read only): 27 comments x 14 hypes, the tables, plans on 6
  made-up model folders (empty files, directories, dangling links), 9 faked downloads, 8 route settings, 20 appends
  (new, existing, directory, under a file, read-only folder; the file bytes after): 429 of 429 identical. Plant
  `smalls`; a spy fails the step if any of the 6 Rust functions never answered. pytest: `tests/test_smalls_rust.py`.
  Still not run: stage 13's full-scan gate.
- **Stage 14-1: the CLI (November 2026).** New binary crate crates/app (`dj-track-analyzer`): argparse.rs (Python
  3.11.17's argparse as cli.py uses it: the O/A pattern parse, abbreviations and ambiguity, `--opt=value`, `--`,
  nargs, int()/float() of the values, HelpFormatter with textwrap's hyphen breaks and `COLUMNS`, every error
  message), spec.rs (written by scripts/gen_cli_spec.py from cli.py's parser), main.rs (cli.main's checks before
  work with the `Library:` note, then the hand-off of every command body to the Python app through
  `TRACK_ANALYZER_PYTHON` or the project's .venv; `DJTA_PARSE_ONLY=1` dumps the parsed values, `DJTA_DUMP_SPEC=1`
  the options). Gate `--steps cli` (dsp/check_cli.py + cli_side.py): 155 help texts (every command at 80, 50, 140,
  30 and 24 columns) and 4002 parses and errors built from cli.py's own parser, 203 checks in 7 data folders (no
  view, loaded views 145, 145.5, 1e-7 and 0, a trailing slash, a path under ~), 5 hand-offs on the real data/:
  4365 of 4365 identical. Plant `cli`; spy: the Rust runs get a Python that doesn't exist, so a hand-off fails.
  doc_drift.py now also lists options one CLI has and the other lacks, or has with other choices, defaults or
  help: none. Bug fixed on both sides: -h listed the hidden `clips-describe` as "==SUPPRESS==" (bugs.md).
  pytest: `tests/test_cli.py`.
- **Stage 14-2, first part: the host layer and six commands (November 2026).** crates/app host.rs: store's `Sql` on
  rusqlite with Python sqlite3's transactions (an implicit BEGIN before INSERT/UPDATE/DELETE/REPLACE, rolled back
  when dropped without a commit), HOME, the package folder, `log`. native.rs runs `styles` (with check_rules'
  line), `stats`, `export`, `hold`, `tag` and `untag` itself (cache rows re-keyed after a tag write, as
  `_rekey_rows`); `DJTA_NATIVE=0` hands every command to Python. A command goes to Python, before anything is
  written or printed, whenever native.rs doesn't cover the case: a tempo view loaded (stats/export), a
  collection.db from before the genre switch, the genre switch on "both"/"mine" (tag: needs the model), a crate
  answering Unsupported, an SQL or file error before the first write. An error after a write is printed and fails
  the command (Python would write twice). Known gap (fixed in the second part): if tag/untag's crate call hands off after the `Library:` note,
  the note is printed twice. Gate `--steps native` (dsp/check_native.py): groups `collection` (17 commands on a
  copy of data/) and `tags` (16 commands on a mini library of 8 copied tracks, cache rows seeded under the copies'
  keys): stdout/stderr/exit code, every file byte for byte, every table (file times normalised), the cache rows
  following the files: 79 of 79 identical. Plant `native`; spy: the Rust runs get a Python that doesn't exist.
  `--steps cli` still 4365 of 4365. No bugs found on either side in this part. Left for 14-2: names, regenre,
  edit, mixes, traktor, hype, set, crates, tempo, sync, and the Traktor-running check they need.
- **Stage 14-2, second part: the Traktor glue and `names` (November 2026).** crates/app tk.rs: library.app(),
  find_collection, `running_state` (pgrep -i -x "traktor.*", tasklist on Windows, None in a container),
  `check_closed` (running: refused; can't tell: TRACK_ANALYZER_TRAKTOR_CLOSED=1 goes on, otherwise a hand-off so
  Python asks in the terminal or raises ConfirmClosed), `refuse_if_tempo_view` (a view loaded in a moved
  collection hands off: Python looks for its folder), `untested_note` and `_save` with its log lines. native.rs runs
  `names` and `names --undo` on Traktor (Rekordbox hands off before the note): crates' names::plan and stamp_text,
  colledit's new `set_tags` (names._set_tags), names-written.json at indent 1 (pyjson `dumps_indent_n`). The
  `Library:` note said twice on a late hand-off is fixed: the binary sets DJTA_NOTE_SAID for Python, whose
  pick_library then stays quiet (and pops it). Gate group `names` (22 commands: dry runs, writes, undo, Traktor
  running via a pgrep stand-in on PATH, can't tell with the env answer, a tempo view loaded, a name changed since)
  on the 8-track mini library with artist/title out of 5 copies and a copy of the Traktor collection pointed at
  them; stamps and backup times normalised: 46 of 46. All `--steps native` 125 of 125, `--steps cli` 4365 of 4365.
  Left for 14-2: edit, regenre, then mixes, hype, set, crates, tempo, traktor, sync.
- **Stage 14-2, third part: `edit` (November 2026).** native.rs runs `edit` itself: the listing (manual() sorted),
  `current` (SELECT * with mix_bpm/mix_camelot, by_hand, held), crates' edit::find_track and plan, the undo's
  traktor_genre (read_track), what Traktor gets (file_genre for a cleared hand genre, the hand hype's `was` for a
  cleared hype), traktor.set_track's glue (tempo-view refusal, check_closed "this edit", camelot_value/open_key,
  tag_writing_on from Traktor Settings.tsi, write::set_track's pass, tk::save), the hype-only branches (no Hype in
  Comment, a view loaded) and the database part in Python's order: set_hold and set_manual each with their own
  feedback rows (Python's collection functions log them; the crate's leave it to the caller), accept_guesses,
  log_feedback, and a cleared BPM's load_traktor_info (track_info + scanloop::traktor_info; no collection: its log
  line). Hands off before writing on Rekordbox, a BPM range from the environment that isn't a number, an old
  tracks table, no collection.db. Gate group `edit` (47 commands: list, show, bad values, dry runs, set, clear, set
  + clear, hype only with and without a Hype in Comment, Traktor writing tags, a tempo view, Traktor running /
  closed / unclear, --no-traktor, the collection moved away) on the names group's library and Traktor copy: 69 of
  69. NATIVE_SHOW=1 now also prints a differing table's rows and a differing file's diff. All `--steps native` 194
  of 194. No bug found in edit.py on the way. Left for 14-2: regenre, then mixes, hype, set, crates, tempo,
  traktor, sync.
- **Stage 14-2, fourth part: `regenre` (November 2026).** native.rs runs `regenre` itself: scanloop::regenre with
  GenreHooks answered from a first pass that writes nothing: dj_rules (data/dj_genres.json, else the shipped one;
  its "genres"), each track's cache hit (store::emb_get / maest_get on cache.db, made on first use as analysis._db
  does), label_scores and dj_genre from crates/analysis (app now depends on analysis without `core`, and on ml),
  and refresh_my_genres' predictions: my_genres.json read as ml.load does (ml::Model from the bundle's spec, its
  classes, my_genres_not_ready's counts), predict_proba on the float32 embeddings, np.argsort's order reversed
  (stable up to 16 classes), round(…, 3). Then refresh_my_genres' writes, apply_manual, export_csv's file and its
  `Spreadsheet:` line, the JSON and say_if_nothing. Hands off before writing on: a my_genres.joblib (joblib
  loads it), a bundle of another format or shape, a cache key to recover (Python measures the audio's length), a
  model file missing (style_models raises), class lists of another length, a NaN score or embedding, more than 16
  classes, an old tracks table. Gate group `regenre` (20 commands: the shipped and a user dj_genres.json, a model
  trained on the copies' embeddings in `both` and `mine`, too few examples, a hand-set genre put back, a file gone,
  the model removed) on the tags group's library: 39 of 39; all `--steps native` 233 (one rerun: an edit backup's
  stamp fell on another second once; pytest's test_recover_and_prune failed once in the full run, passes alone).
  No bug found in regenre on the way. Left for 14-2: mixes, hype, set, crates, tempo, traktor, sync.
- **Stage 14-2, fifth part: `mixes` (November 2026).** native.rs runs `mixes` itself: the `--logs` folders as
  Path(d).expanduser().resolve() (a folder that doesn't exist stays as its absolute path, as resolve() leaves it;
  `~user` hands off), default logs/, then crates' mixtools::report with web.played_tracks as its callback (now in
  native.rs: one read of collection.db's tracks, by path else lower artist + title with Python's per-character
  lower, the last match per track number in first-seen order, nothing without collection.db), and mixtools::text
  or the JSON. Any error from the report hands off (Python raises as it always did). Gate group `mixes` (11
  commands: the project's logs/, as JSON, a missing folder, an empty one, a copy of 3 saved mixes with an older save
  of one, a non-mix JSON and junk text, two folders, collection.db gone) on a copy of data/: 13 of 13. No bug found
  in mixreport on the way (the gate's own diff print failed on an exit code; fixed). Found for the next part:
  hype.compute (the score itself) was never ported, scanloop leaves it to a hook, so `hype` needs it in Rust
  first. Left for 14-2: hype, set, crates, tempo, traktor, sync.
- **Stage 14-2, sixth part: `hype` (November 2026).** hype.compute is in Rust now (crates/library `hype`): the
  same SELECT, the <20 SystemExit before the style labels are read, the labels' RAVE/DEEP indexes (split_style),
  each track's activations from cache.db (store's emb_get, the length for a moved key from crates/tags'
  audio_length), the two sums in float32 from 0 (numpy's loop for so few values: 800 of 800 equal, the other order
  610), scipy's rankdata with average ties, ceil(pct × 10) clamped to 1-10, the UPDATE writes, apply_manual and the
  hand hype on top, in Python's dict order. The scan still scores through its Python hook (scanloop's `hype`).
  native.rs runs `hype` itself: find (the filters, its sort, a negative --limit sliced as Python does, the BPM rule
  with `%g`) and find_text; _traktor_info from the NML (crates/library's xml, ET.parse's "no info" for a missing or
  broken file); `--traktor` with write_hype's checks taken first (a hand-off there writes nothing; a SystemExit
  there comes after the scoring, as in Python), write::write_hype's pass, _save, the CSV and the undo line;
  `--clean-comment2` without scoring. Rekordbox mode hands off before anything; a tempo view goes to Python already
  (VIEW_CMDS). A hand-off after the scoring (an NML the reader can't take) is safe: Python scores the same
  collection.db again to the same values. `DJTA_WHY=1` prints why a native command handed off. Gate group `hype`
  (42 commands on the whole collection with its cache and a copy of the Traktor collection: every find filter,
  --json, limits, --traktor dry run / write / again / --remove / --clean-comment2, Traktor running, tag writing
  refused / dry run / --force, a tempo view, hand hypes, the collection missing, too few cache hits): 58 of 58; the
  gate now compares every backup (several with one normalised name were one entry before). Bug found and fixed on
  both sides: a hand hype for a path gone from the library made find raise KeyError (bugs.md). Left for 14-2: set,
  crates, tempo, traktor, sync.
- **Stage 14-2, seventh part: `set` (November 2026).** setplan.py's pure parts are in Rust (crates/library
  `setplan`): the arcs, parse_arc (its regex by hand; non-ASCII arc or --bpm text hands off for re's Unicode digits
  and spaces), targets (np.linspace as `i × step + start`, last = stop; np.interp's formula, checked unfused against
  numpy on 20000 cases), _artist, transition_costs, bpm_bounds, the beam search, build's rows and means (numpy's
  pairwise mean), text, and the playlist edit (_playlist_node with the uuid5, _folder_children, _with_playlist on
  traktor's node_span / swap / remove / insert). The beam's `np.argpartition(v, 24)` is numpy 1.26's introselect
  ported step for step (median of 3, unguarded partition, the kth = last branch that takes the *last* of equal
  maxima), so tied costs keep the same tracks: 3000 of 3000 tie-heavy arrays equal to numpy (sizes 25-500); the
  median-of-medians fallback hands off (never reached on these sizes). numpy 2.x on x86 with AVX-512 uses another
  argselect, so a Linux box there could break ties differently from Python's own older numpy; not this Mac.
  native.rs runs `set` itself: library() (the native collection.db, the tempo view's rows with view_colours' shift
  and held colours, hype_traktor_info), --arc mine from the History next to the collection (read_history, the
  Tracks index only when needed), --start/--end/--exclude/--genre/--min-stars/--playlist (ET's playlist and entry
  keys in dict order), --traktor (to_traktor, _save, the log line, the default name from the local minute) and
  --remove. Every check and SystemExit comes in Python's order and before any write; Rekordbox mode hands off before
  anything. Gate group `set` (60 commands on the whole collection, a planted 40-entry playlist, a copy of History
  and the 145 BPM view: every arc form and its errors, filters, pins, a pool of exactly 25, too few tracks, the tempo
  view and a missing one, --arc mine without and with History, writes / replace / remove / remove again, Traktor
  running, the collection missing, no collection.db): 242 of 242; the gate masks set's planning time and the
  default name's minute. Plants: HYPE_STEP 1.5000001 makes 2 cases differ; argpartition's kth = last rule as `<=`
  passes the gate (with 25 tracks the element it moves is a used track at inf, dropped anyway, and the order it
  changes only shows on exactly tied costs, which this collection never gives), so that rule rests on the 3000-array
  check against numpy. No bug found in setplan.py. Left for 14-2: crates, tempo, traktor, sync.
- **Stage 14-2, eighth part: `crates` (November 2026).** native.rs runs setplan.main_crates itself: crates (the
  shared set_library, now carrying approachability, and set's pool filter pulled out as `set_filter`; the rules
  with Python's half-even round of the colour, the three sort keys stable on f64 tuples), crates_text, crates_to_traktor
  (each crate through sp::with_playlist, first=false, sp::playlist_node in CRATE_FOLDER; the undo with the view's
  %g tempo), remove_crates, and main_crates' log line. Rekordbox mode hands off before anything; every SystemExit
  comes before a write. Gate group `crates` (47 commands on the set group's setup: --limit 0 / negative / larger
  than the crates, the hype rules, every filter and its errors, the 145 BPM view, writes / again / remove per view
  / remove again, Traktor running, the collection or collection.db gone): 59 of 59. Plant `native`: 1 case differs.
  Bug fixed on both sides: a negative --limit (docs/notes/bugs.md). Left for 14-2: tempo, traktor, sync.
- **Stage 14-2, ninth part: `tempo` (November 2026).** native.rs runs tempo.main itself for status, report (text
  and --json), export, nml, load and native on Traktor, on crates/library's tempo.rs (compare, report, report_text,
  build_view_pass, unload_pass) and the NML folder helpers: view_db (the view's folder and database made ready,
  with source_bpm and native_color_position added, as Python makes an empty one for a view with no analysis), the
  smartlists of the view's genres in place of the normal folder, `_save` with the tempo backup prefix, Traktor's
  clock through the new write::setting / set_setting, tempo-loaded.json written and removed, the view's
  collection.nml kept. export's spreadsheet is collection::export_csv_extra (the normal columns, then the
  comparison). Handed to Python before anything is written or printed: scan and refresh (the analysis), --lexicon,
  Rekordbox (the app or a state loaded there), a view loaded into a collection that was moved, trained genres in
  use (known_genres), a state file with values of other types. main's `Library:` line is printed at the first output.
  Gate group `tempo` (47 commands on the whole collection, a copy of Traktor's collection and the 145 BPM view: a view
  with no analysis, every report form, export and nml with and without --out, load / again / native / again, the
  clock, writing tags refused / dry run / --force, Traktor running, --nml, the collection or collection.db gone).
  Bug fixed on both sides: `tempo report --limit` below 0 (docs/notes/bugs.md). Left for 14-2: traktor, sync.
- **Stage 14-2, tenth part: `traktor` (November 2026).** native.rs runs cli.main's traktor branch itself on
  Traktor: library.sync (traktor.sync: the scanned paths, --genres-from-analysis's genres with the ones set by hand,
  the predicted colours over --color-min-confidence, the holds, write::sync's pass, the Smartlists' genres from the
  files' tags with --smartlists-only, traktor_color remembered, install_smartlists, `_save`, the unchecked colours
  into color_guess) and library.undo (write::undo), with the stats in Python's key order and say_if_nothing.
  Handed to Python before anything is written or printed: Rekordbox, trained genres in use with Smartlists
  (known_genres), a collection.db from before the genre switch. Gate group `traktor` (40 commands on the whole
  collection and a copy of Traktor's collection: dry run, write, again, undo / none left / Traktor saved since /
  --force, the options' combinations, genres by hand, held genres and colours, 10 entries without a colour,
  --color-min-confidence, Traktor running, a tempo view loaded, --nml, the collection gone, collection.db gone and
  back so its tables are compared). The gate's plant now hits the first command at or after a group's middle (it
  missed when the middle case was an action). No new bugs found. Left for 14-2: sync.
- **Stage 14-2, eleventh part: `sync` (November 2026; the last 14-2 part).** native.rs section "sync" runs sync.run
  and sync.undo on Traktor, every step natively: tracks (traktor.sync_tracks: tracks.rs's scan and edit,
  plans.rs's plan and examples, trackfiles.known and stats; the moves a dict as Python's), genres (the `traktor`
  body, now `traktor_sync`), hype (hype_write), cues (cues.apply with restore: todo_plans read from cue_plan and
  cue_written, _plain_plan's shape check, cues_write, _preview_pending with resolve), grids (gridfix.apply:
  grid_write, then _after_write: grids-last-written.json, _shift_cue_rows, the plans dropped, the grid_written
  feedback), crates (crates_build with setplan.crates' defaults, crates_to_traktor) and samples (web._saved_db's
  table and walk, the gone ones forgotten, _add_samples through sync_tracks); "Sync: <step>" lines, a SystemExit as
  the step's skip, sync-last.json (indent 1) and the text through plans::text. sync.undo with gridfix.undo_write
  (the approvals put back). Handed to Python before any step writes: `--copy`, Rekordbox, trained genres with
  Smartlists, new cue approvals in a real write (_unticked asks the cue model), approvals saved only in
  cues-last-written.json, a saved-sample file not listed yet (_saved_db reads its comment with ffprobe), plans or
  rows in a shape of their own, a sync record or grids-last-written.json Python would raise on. A value of an
  unexpected type met inside a step after an earlier step wrote still hands off there (as in each command's own
  body). Gate group `sync` (51 commands on the whole collection: previews, writes, again, undo / none left /
  Traktor saved since / --force, an entry whose file moved, a gone and a new saved sample, two grid fixes (one on a
  changed grid) with a cue approval and an ignored fix that move with it, a written approval to restore, the tempo
  view, --nml, another app's and a broken sync record, the collection gone), with sync-last.json and
  grids-last-written.json compared too. Two bugs found, both fixed on both sides (bugs.md): the crates step's undo,
  and the text calling a cues or grids step "skipped". 14-2 is done.

- **Stage 14-2, twelfth part: `sync --copy` into Traktor (November 2026).** native.rs section "sync --copy":
  sync.run(copy=True) and undo(copy=True) with Traktor chosen, Rekordbox the source. master.db is read once before
  any step writes (rekordbox.load, `_live`, rekordbox.grids for the cues step, rekordbox.playlists): a database
  Python would fail to read is handed off there; one not found is each step's "Couldn't read …" skip. Steps:
  tracks and samples (plans::sorted_out, sync_tracks without relinking), genres and colours (sync._diff with
  Traktor's `_values` through ElementTree, write::set_genres / set_colors, accept_guesses), cues
  (other_app_plans on cues.grids(ungridded) as a regex read, then the sync's cue writer, its tables made only by a
  write), grids (always skipped on Traktor), playlists (with_playlist per playlist, _listed). copy-last.json and
  " --copy" in the undo; sync_finish shared with the plain sync. Copy into Rekordbox stays with Python (all of
  Rekordbox's sync does). Gate group `copy` (46 commands on the whole collection against the real master.db, read
  only: previews, writes, undo / none left / changed since / --force, colours filled, 5 tracks added with their
  cues and playlists previewed, a second collection with no hot cues via --nml, the tempo view, another app's
  record, a chosen master.db gone, the collection gone), copy-last.json compared too; the gate's backup listing
  now orders backups by stamp and "-n" (a plain sort put X-2.restored before X.restored when several fell in one
  second). One bug fixed on both sides (bugs.md): the copy's cues measured free slots on the chosen collection,
  not the --nml one.
- **Stage 14-2, thirteenth part: `sync` and `sync --copy` with Rekordbox chosen (November 2026).** crates/app's
  rbsync.rs (a child of native.rs) ports rekordbox.py's writers onto stage 10's write session (rbwrite):
  `_write` (find, check_closed with `pgrep -x rekordbox`, the backup before opening, commit or roll back, the
  written-sha1 mark, the log lines; a session crates/library can't open removes its backup and hands off),
  write_clock (now with no whole second, local stamp and day), sync (genres from the files' tags, predicted
  colours, the genre smart-list folder with SmartList.parse's check), set_colors, set_genres, write_hype,
  write_playlists, write_cues, write_grids and shift_grids (ANLZ through crates/library's anlz, saved into the
  backup), sync_tracks (moves and adds, add_content's ValueError as `not_added`), undo; and the steps calling them:
  cues._apply_rekordbox (plan_for, the preview's pending tracks, _mark_written), gridfix._apply_rekordbox with
  _after_write (now `grids_after_write`, shared with Traktor), crates into Rekordbox (hype._traktor_info reads
  master.db when Rekordbox is chosen), sync._samples / _add_samples (copies into the sampler folder), and the copy
  from Traktor (its values, grids, playlists read once up front; other_app_plans from Traktor's grids; the copy's
  grids step). sync_undo and sync_finish take the app. Before the first step writes: master.db is opened as a
  session and read (else Python's pyrekordbox would: a hand-off), new cue approvals and unlisted saved samples
  hand off as for Traktor. A test hook on both sides: TRACK_ANALYZER_REKORDBOX_CLOCK="<epoch s>,<seed>" sets the
  write clock and the ID seed (the k-th write in a process a second later, seed + k), so the gate's two sides
  write the same rows. Gate groups `rbsync` (46 commands) and `rbcopy` (35) on a writable copy of the real
  master.db with its ANLZ files and a HOME of their own: 1115 of 1115 and 1459 of 1459 identical, master.db's
  tables compared (SQLCipher's IVs make the bytes differ), every ANLZ and other file byte for byte; full native
  gate 3458 of 3458, check.py --steps rb all identical, pytest 520 passed. The gate's written-sha1 normalisation
  had only matched Traktor's `.written-sha1`. Two bugs fixed on both sides (bugs.md): the samples and copy steps
  reworded any SystemExit from sync_tracks (the library not found too) as "already in" (now only
  trackfiles.NothingToSync), and Rekordbox backups sorted by name put `-10` before `-2`.
- **Stage 14-2, fourteenth part: the other commands with Rekordbox chosen (November 2026).** What still handed off
  with Rekordbox chosen now runs natively on rbsync.rs's writers: `hype` (find through rbsync::info; --traktor with
  write_hype's remove and comment2_only), `set` and `crates` (write_playlists for writing and removing, their
  SystemExits when nothing was removed), `tempo load` and `tempo native` (new rekordbox.tempo_load and
  tempo_unload ports: the view's genre, shifted colour and hype per track, `[yours, view]` remembered in
  tempo-loaded.json, a field changed in Rekordbox meanwhile kept), `traktor` (genres_step grown into the whole
  rekordbox.sync with every option: --smartlists-only, --no-smartlists, --no-colors, --overwrite-colors,
  --color-min-confidence, --genres-from-analysis; analysed_genres and predicted_colours shared with traktor_sync;
  --undo through rbsync::undo), `names` (artist and title from master.db's meta rows, no stamps) and `edit`
  (rekordbox.set_track). rbsync::precheck finds what _write would hand off (Rekordbox's state unclear, a master.db
  the session can't open) before a command scores or says anything; its SystemExits come where Python raises
  them. Still Python's: `set --arc mine` with Rekordbox (its History's dates), --lexicon, trained genres with
  smart lists. Gate groups rbhype (27 commands), rbset (22), rbcrates (23), rbtempo (27), rbtraktor (33) on the
  rbsync home and clock, rbnames (16) and rbedit (27) on the mini library with a master.db copy whose rows point
  at the copies (`!rbmini`): 1076, 1091, 1092, 1079, 1092, 42 and 74 identical, none differing. One bug fixed on
  both sides (bugs.md): `--playlist` read Traktor's playlists with Rekordbox chosen.
- **Stage 14-3a-1: worker processes and `keys` (November 2026).** `crates/app` `workers.rs`: the binary started
  with DJTA_WORKER=<kind> is a worker (Ctrl-C ignored, as `_worker_init`; a job per stdin line, a JSON line per
  result); `imap_unordered` hands each of N workers one job at a time and gives the results in the order they
  finish, workers=1 runs them in the process (Python's map); Ctrl-C kills the workers and the command says
  "Stopped." as Python's KeyboardInterrupt branch; a worker that dies fails its job only. `media.rs`:
  load_audio's mono 44.1 kHz (crates/audio's decoder, MonoMixer, sinc_medium without FMA), resolve_audio's errors,
  KeyNet from starter/keynet.npz (a small zip reader: stored/deflate through flate2, zip64; .npy float32), key_cnn
  with numpy's pairwise sum (moved to `analysis::np`). Audio the net refuses (under 1.8 s) gets "ValueError: window
  shape cannot be larger than input array shape", which keycnn's librosa path raises at every such length
  (checked sample by sample around the cut), so no Python fallback is needed. `native.rs` `keys`: keys.backfill's
  query, worker count, progress lines, DB writes and answer, then the stage 13-6 report. The decoder links FFmpeg,
  so `crates/app` has an `ffmpeg` feature: scripts/dsp-rust-mac.sh builds the binary with it (`app` mode builds
  only that), pointing PyAV's dylibs' placeholder install names at the venv (build.rs gives the header room);
  check_native builds through it. Without the feature `keys` is handed to Python.
  - Gate group `keys` (12 commands on 20 real tracks: half keyless, --workers 1/2/3/4 and the default, --rescan,
    --json, --show 0/3/-2, a junk file, a 1 s sound, a folder, a file gone; with more than one worker the progress
    lines compared as a set, time left and minutes masked): 45 of 45 identical. Plant `native` caught.
  - One bug fixed on both sides (bugs.md): `keys --show -2` raised OverflowError in the 13-6 Rust hook.
- **Stage 14-3a-2: `grids check/show/apply` (November 2026).** `crates/app` `grids.rs` (gridfix.main's branch):
  the envelope (scipy's butter(4, band, output="sos") and sosfilt_zi kept as scipy's doubles, since the rate is always
  44.1 kHz, `tests/test_grids_rust.py` holding them to scipy; sosfiltfilt with its float32 odd extension and Cython
  loop; np.add.reduceat as the bin's first value plus numpy's pairwise sum of the rest), `_attack` (np.convolve's
  "same" ones(5)/5 as numpy computes it: full windows summed in order, the 4-value edges through OpenBLAS's ddot as two
  lanes, the 3-value edges as a chain of FMAs, checked bit for bit on 60951 values), `_whole`, `_sections` with
  cues.kick_on on the cached bars (float32 compares, as numpy casts a scalar against float32 columns) and
  `_fixed_sections` (numpy's linspace), `measure` on Traktor's timeline, `classify`, `_drift`, traktor.audio_offset
  with cache.db's audio_offset table (the MP3 Info frame, an m4a's priming; warm_offsets on threads), the gridcheck
  cache and its keys, `check` on worker processes (DJTA_WORKER=grids), `results`, `show`, `find_stem` (Traktor
  Settings.tsi's GeneratedStems, the stems' MP4 tags through crates/tags, NFKD names) and `stem_check` (ffmpeg's
  decode as Python runs it; the correlation's sums in float64, only its argmax used). `apply` is sync's grids step
  (`sync_grids`, rbsync's `grids_step`). One departure: `_drift`'s line is the closed-form least-squares line, where
  np.polyfit goes through LAPACK's SVD (equal to the last bits; thresholded and rounded to 0.1 ms). Without the
  `ffmpeg` feature `grids` is handed to Python; Ctrl-C during `check` ends as Python's uncaught KeyboardInterrupt
  (exit 130, the measured tracks kept in the cache).
  - Gate group `grids` (22 commands on 20 real tracks in a Traktor collection of their own, their cue bars seeded,
    one track's stem file copied with a .tsi pointing at it: show with and without a match, more than 10 matches,
    check with --workers 1/2/3/4 and the default, --rescan, cached runs, --nml missing; then a grid made 40 ms late,
    a BPM 0.03% off (drift), an m4a and a 48 kHz MP3 made with ffmpeg, a junk file, a file gone; two approvals, one
    on a grid changed since: apply --dry-run, Traktor running, apply, again; check and show after it), cache.db's
    gridcheck and audio_offset rows compared too: 64 of 64 identical. The stem check runs on both sides (stem found,
    0.0 ms, matches).
  - Gate group `rbgrids` (Rekordbox chosen: show measuring only the matches, --nml reading Traktor's, apply
    --dry-run and apply with nothing approved, no match): 1054 of 1054 identical. Plant `native` caught. pytest 524
    passed. No bugs found on either side.
- **Stage 14-3a-3: `cues switch/scan/show/apply` (November 2026).** `crates/app` `cuebars.rs` (cues.py's numbers)
  and `cues.rs` (cues.main's branch, all but `train`). The spectra: 2048-point frames every 441 samples on Traktor's
  timeline (`_on_traktor_time` with traktor.audio_offset), float32 frames × float32 Hann window, |rfft|² through
  hypot, the 6 bands as numpy's pairwise float64 sums and the 40 mels, both stored float32; `_wave` (reduceat's
  first value plus the pairwise rest, the float32 peak scaled in float32, np.add.at's order); `_bars_from_spectra`
  (Python's float floor division and round, the float32 means numpy takes, `_db` of a float32 scalar in float64 as
  numpy 1.26 promotes it); `features` (std/mean down the columns in float32, np.linalg.norm's pairwise row sums,
  `U @ U.T` as OpenBLAS's float32 FMA chain in k order, checked bit for bit on 90000 values; the 2-d block means
  as one pairwise sum over numpy's reduction buffer (corrected in 14-3b-1: first ported as row sums added in turn); vstack's float64 cumsum), `loopability`, `length_features`, `_pick`,
  `loop_ideas` (numpy 1.26's introsort argsort ported, so ties come out in numpy's order: unit test on a tie-heavy
  array, and 40 rows of 300 checked against numpy), `_idea`, `_kind`, `_name`, `corrections`, `alternatives`, the
  parts' shares and labels from cache.db's parts table, `length_model`'s pick. Two steps round differently in the
  last bits of a float64 and nowhere after: the FFT (realfft; numpy's pocketfft differs by 1-3 ulp) and `pw @ fb.T`
  (an FMA chain; OpenBLAS's dgemm); both are float64 sums stored as float32, so the stored bars come out the same
  (the gate compares them bit for bit on 10 tracks measured on both sides). The model bundles are read from their
  JSON (a newer .joblib or another format: Python's), predicted by crates/ml; `active()`, `switch_mode`,
  `switch_weight` and colors.switch_status for the switch (set_mode writes settings.json). `parts_available` is
  demucs found in the project's .venv site-packages (as Python's find_spec, no import). `scan` measures on worker
  processes (DJTA_WORKER=cues); `show` measures in process when needed. `apply` is sync's cues step with only the
  pending approvals, and `_unticked` now runs natively: sync's and apply's Traktor step and rbsync's cues step log
  the "cue_unticked" feedback themselves, so sync no longer hands new cue approvals to Python (only when the models
  can't be read here: `cues::models_ready`). `cues train` stayed Python's until 14-3b-1. Without the `ffmpeg` feature
  everything but `switch` is handed to Python. DJTA_CUES_SUGGEST=<file> makes `cues show` append the whole suggest
  answer (the web page's) there, for the gate.
  - Gate group `cues` (37 commands on 20 real tracks in a Traktor collection of their own, 10 with their bars and
    waveforms seeded: switch with no model, show with the starter, scan with 3 workers measuring the other 10 and
    cached, show's errors, --use misplaced, switch --use mine with no model, apply with nothing approved; then your
    model with its out-of-fold scores moved to the copies: switch, shows under mine / both / starter, every --use;
    approvals (two cues and a loop, one on a grid changed since, an ignored correction): apply --dry-run, Traktor
    running, apply with the unticked feedback, again; an m4a, a 48 kHz MP3, a junk .flac, a file gone: scan --rescan
    with 2 workers, shows on each, scan with 1 worker), cache.db's bars and wave tables compared bit for bit: 75 of
    75 identical; the full suggest answer for every track still there: 18 of 18 identical. One bug fixed on both
    sides (docs/notes/bugs.md: `cues show` on an undecodable file crashed; a junk .flac divided by zero).
- **Stage 14-3b-1: `cues train` (November 2026).** `crates/app` `cuetrain.rs` (a child of cues.rs): the tracks with
  3+ of your cue points, their bars measured as `scan` does (worker processes), `features` and `labels` per bar, the
  cue and loop models cross-validated by track (crates/ml's GroupKFold, the five folds on threads) and fitted by
  crates/ml's HistGradientBoosting with CUE_HGB, the picks, the loop guesses and the loop ideas on the 1/2/4-bar grids
  scored as Python does (`_prf`, the 8-bar phrase share, Counter.most_common's order), `train_lengths`
  (StratifiedGroupKFold, LENGTH_HGB), `measure_switch` against the starter (its `learned_from` hashes:
  analysis.track_hash with `_norm_ident` and SHA-256 written out, no new crate), and the bundle as ml.save writes it:
  ml.to_json's compact JSON (`pyjson::dumps_compact`), ml.hgb_spec's trees, numpy values tagged as ml._enc tags them
  (the int-keyed loop lengths as `__dict__`, the phrase share of your cues as a numpy float), the out-of-fold scores
  as float16 (numpy's one rounding, ties to even), then `--use` through the switch. `loop_ideas` takes n and peak now
  (train's are 5 and 0). One port error from 14-3a-3 fixed: numpy sums a strided 2-d block (`S[a:b, c:d].mean()`)
  with one pairwise sum over its reduction buffer, not row sums in turn; the features' novelty and loop-similarity
  columns were a float32 ulp off on about one bar in seven (suggest's scores didn't show it; training's bins did).
  Unit test on numpy's values.
  - Gate group `cuetrain` (7 commands on 36 real cued tracks in a Traktor collection of their own, bars and waves
    seeded for 33: train on a collection of 12 (refused), train with 2 workers measuring the other 3 (the starter
    learned from all 36: the switch not measured), switch, train --use both, switch, then 34 copies retitled so the
    starter's hashes miss them: train --use auto (the switch measured on 34), switch), each train's saved bundle
    compared too (trained_at masked), cache.db's bars and waves bit for bit: 65 of 65 identical; `cues` again 75 of
    75 and suggest 18 of 18.
- **Stage 14-3b-2: colour prediction, `colors switch / guessed / review / train` (November 2026).** `crates/app`
  `colors.rs` and `colortrain.rs` (children of native.rs), with `bundle.rs` holding what cues.rs, cuetrain.rs and
  colors.rs share (ml.saved / ml.load, ml._dec's plain values, a bundle's models, analysis.switch_weight,
  colors.switch_status, analysis.track_hash, float16, ml._enc's tags; moved out of cues.rs and cuetrain.rs). The
  colour bundles (yours and the starter, their models predicted by crates/ml), analysis.color_inputs (the extras as
  float64 then float32, as numpy does), color_features, color_position (the checks: MAEST, the instrument list as
  now, the arc, a mood measured by a head that's there), predict_color with the switch (Both's mix,
  confidence_bundle and both_cv), describe_position, color_confidence (np.dot as OpenBLAS's arm64 ddot sums it: one
  two-lane accumulator over the first n & ~3 values, the lanes added, the rest as fused multiply-adds, probed on 316
  random vectors), refresh_predictions with its spreadsheet, and tempo.refresh / refresh_all_views (each view's
  genres from its cache with the psy gate, colour predictions with the BPM measured at the track's own tempo, the
  native positions from the normal cache, hype on the view's cache, the view's spreadsheet; tempo_export split into
  view_export for it). `switch` (with --use: the predictions and every view redone), `guessed` (--accept),
  `review` (--kept with --keep / --forget, --apply with --track, --planned, --min-gap, --min-confidence, and
  --ask's questions on stderr when stdin is a terminal), `train` (the 17 candidates cross-validated by crates/ml's
  colour_cv as colors._cv calls it, the baseline, per-colour scores, disagreements, the scale check, the
  instruments against your colours (scipy's spearmanr: ranks, then np.corrcoef), measure_switch with track_hash,
  the fit and calibrator, the bundle as ml.save writes it, `--use`, the predictions, every view, --refresh-views).
  Train is native only when the deep listening pass has nothing to do (every scanned track's MAEST, moods,
  instruments and extras cached, the heads that are downloaded counted as loaded) and every coloured track's
  embedding is cached; otherwise the whole command goes to Python before anything is said (as agreed). Rekordbox
  chosen hands guessed / review / train to Python (its colours are read through rekordbox.py); `explain` and
  `apply` were 14-3b-3 and 14-3b-4. Once a command has written something, an error is said and the command fails
  instead of going to Python (`written`). One Python quirk fixed on both sides (docs/notes/bugs.md: the bundle saved
  each disagreement's gap as a numpy float). Unit tests on numpy's and scipy's values (the dot, describe_position,
  spearmanr, fmt_time).
  - Gate group `colors` (53 commands on the whole collection, its cache and a copy of the Traktor collection, the
    model files linked in: switch with the starter only (every track's prediction through the starter's calibrator),
    your model, --use both / mine / auto with the 145 and 165 BPM views and their caches refreshed (their
    spreadsheets compared byte for byte); guessed with 12 planted guesses, one changed since, one for a path gone,
    --accept (no match, a name, too many, " ALL "); review --kept (--keep: none, too many, a name; --forget); review
    plain, --apply --dry-run, --track without --apply / unknown / kept always, Traktor running, other thresholds,
    --apply (written) and again, marks from the page (two approved, one kept, one stale) with --planned --dry-run and
    --planned, --track twice, a tempo view loaded, a collection that isn't there): 80 of 80 identical.
  - Gate group `colortrain` (16 commands on 42 coloured tracks, 6 per colour, copied into a library of their own
    with their cache rows, in a Traktor collection pointing at the copies: too few (a collection of 12), --no-deep,
    train (the starter learned from 37: the switch not measured), --use both, then 34 copies retitled so the
    starter's hashes miss them: --use auto --refresh-views (the switch measured: the starter chosen), review
    --apply --dry-run, --use starter, guessed; each train's bundle compared, trained_at masked): 86 of 86
    identical; `tempo` 55 of 55, `cues` 75 of 75 + suggest 18 of 18, `cuetrain` 65 of 65 again (helpers moved, export
    split). `--ask` compared by hand over a pseudo-terminal (answers y/n/k/a with writes, n/x/k/c, none): the
    transcript, collection.nml, color_keep and feedback identical.
- **Stage 14-3b-3: `colors explain` (November 2026).** `crates/app` `colorexplain.rs` (a child of colors.rs):
  colors.explain and explain_text, PROFILE (the deep moods, instruments and extras, the scanned bpm / lufs / key /
  length, Traktor's PLAYCOUNT and "purchased" in COMMENT), np.nanmean (NaNs made 0, numpy's pairwise sum) and
  nanmedian per colour, the Spearman correlations (colortrain's spearman), the playlists (every PLAYLIST node's
  PRIMARYKEYs through _key_location, the file-name fallback for moved files, "stands out"), where in a set each colour
  is played (Traktor's History folder as pathlib's glob lists it, hidden files too; a broken file skipped), the
  artists (_artists' split, spread within an artist against 200 random groupings with numpy's
  `default_rng(0).permutation`), the text tables with Python's format rules. The NML and History files are read as
  ElementTree reads them (library::xml). crates/ml `folds::Generator`: numpy's Generator for an int seed
  (SeedSequence's mixing, PCG64 XSL-RR with its buffered 32-bit draws, `random_interval`, shuffle from the end),
  checked against numpy 1.26.4's state, raw draws and permutations. Native only when the deep listening pass has
  nothing to do (every existing coloured, scanned track's deep features cached, train's Heads); otherwise, with
  Rekordbox chosen, or with --nml not an .nml, the whole command goes to Python before anything is said. One Python
  bug fixed on both sides (docs/notes/bugs.md: History plays were placed by the history file's collection order,
  which has no times; they now come from the HISTORY playlist by start time, public plays only, as setplan's learned
  arc reads them). `Pred.leaning` stays unused: only predict_color's output (the web page) has it, not explain.
  - Gate group `colexplain` (10 commands on the whole collection, its cache and a copy of the Traktor collection:
    without the model files (no instrument line) and with them, text and --json; Traktor's History (174 files)
    with a broken file, one with no plays, an empty one, a hidden one and a .txt planted; the 40-entry crate and a
    playlist named with XML entities (a KEY twice, one unknown); --use ignored; a collection of 20 colours (too
    few); --nml gone): 218 of 218 identical, the plant caught (217 of 218). Unit tests: the permutation against
    numpy, _key_location, _artists, the NaN reductions, the History reading (on tests/test_colour_explain.py's file).
- **Stage 14-3b-4: `colors apply` (November 2026).** `crates/app` `colorapply.rs` (a child of colors.rs): colors.apply
  (no colour model, Traktor running, the style models missing, MAEST's warning), collection.scan with no folders and
  the DJ apps' tracks through crates/library's scan loop with its hooks answered in Rust (library.all_collection_tracks:
  Traktor's collection_tracks and Rekordbox's master.db through the stage 10 reads, "left out" when it can't be found;
  traktor.recording_dirs; load_traktor_info with the hand BPMs; prune_cache with store::prune; hype.compute; the
  spreadsheet), read_traktor_colors, extract_deep's line, refresh_predictions and library.sync with colours only
  (traktor_sync), the answer with `new_tracks_analyzed`, `uncoloured_tracks` and `undo`. Native only when the scan has
  nothing to analyse (crates/library `scanloop::todo_count`: the files it would find, against the rows left after its
  duplicate cleanup, read without writing) and the deep pass nothing to do for the uncoloured tracks (train's Heads,
  the rows the scan drops left out); every read the scan makes is done before it starts, so any case Rust doesn't cover
  goes to Python before anything is written, and a SystemExit is raised where Python raises it (a tempo view loaded:
  after the scan; the collection not found: in the scan, after its duplicate cleanup). Rekordbox chosen is Python's.
  No Python bug found. Noticed on the way: a scan finds a file rewritten since its scan as new even when only its
  mtime moved (412 of the test collection's files had one mtime the day of this stage), so `colors apply` then hands
  off to Python, which re-analyses them, as `scan` does.
  - Gate group `colapply` (13 commands on the whole collection, its cache and a copy of the Traktor collection, rows and
    cache keys moved to the files' current size and mtime first, 16 entries uncoloured (one COLOR="0", one "9"): dry
    runs, Traktor running (with and without --dry-run), --min-confidence 0.6 / 0.9 / 0, writes, again, the scan's
    cleanups (a Syncthing copy, a decomposed duplicate, a file gone for good, a hand BPM), the model files linked in
    (the deep check with every head), your model, a tempo view loaded, --nml gone, a style model missing): 43 of 43
    identical (outputs, 16 files, 14 tables). Unit test: todo_count (a file as scanned, rewritten, new, a Syncthing
    copy, one in a recordings folder, a decomposed duplicate row).
- **Stage 14-3c-1/2: `analyze` for a track, `scan` (November 2026).** The binary is built with the `tf` feature
  (crates/nets on TensorFlow C, analysis/core; `dsp-rust-mac.sh` adds the library's rpath). `crates/app` `analyze.rs`:
  analysis.py's model loading (style, mood, instrument, voice, extra heads, MAEST loaded lazily and switched off for the
  run on a failure, with Python's log lines), predict_my_genre, and analyze_file through `analysis::pipeline` with its
  hooks answered in Rust (cache.db's SQL, the colour from the saved bundles; key logits and stretching raise as Python
  does). `scanhost.rs`: the scan loop's hooks shared by `scan` and `colors apply` (the DJ apps' tracks, the hand BPMs,
  the spreadsheet; the pool: none, one worker run in place, or `imap_unordered` over `scan` workers of the binary);
  `scan_job` is the worker's job. Handed to Python: a mix (`--tracklist`, or tags at least the mix threshold minus 5 s
  long; one decoded longer than its tags said hands off after its progress lines, until 14-3c-3), Rekordbox chosen
  for `scan`. An exception Python leaves uncaught is said as its traceback's last line, exit code 1 (the gate compares
  Python's traceback by that line). `media::resolve_lax` resolves a missing file's path as Path.resolve() does
  (/var → /private/var). Python bug fixed on both sides: `analyze --out` into a new folder crashed (docs/notes/bugs.md).
  Mine fixed on the way: `--chapters` without `--tracklist` / `--offset` ran natively instead of stopping.
  - Gate infrastructure (agreed 2026-11-30 to cut testing time): Python's side cached in `target/gate-cache` keyed on its
    code, the binary's parser, check_native.py and every input's stat (`NATIVE_FRESH=1` skips it); both sides and up to
    `NATIVE_JOBS` groups at once; each command started on a new second (Traktor's stamps count seconds); only the first
    differing case printed (`NATIVE_SHOW` for all). Every run compares the real library's files before and after
    (`_real_files`; the `tags` group had been untagging the real files, docs/notes/bugs.md).
  - Gate group `analyze` (2 tracks: JSON, `--segments`, `--out` into a new folder, a missing file, junk, a 1.5 s clip,
    an m4a): 45 of 45 identical. Gate group `scan` (6 tracks; HOME moved so Rekordbox isn't found: no folders, a bad
    --write-tags, first scan, other formats with junk, a short clip, a Syncthing copy and a hidden file, unchanged, two
    touched with --workers 2 and --write-tags, --rescan with --csv, --traktor on a collection of the copies, a file gone,
    a style model missing): 55 of 55 identical (outputs, 28 files, 14 tables, the analysis cache rows). `colapply`
    rerun: 45 of 45. One track's analysis: Rust 5.1 s, Python 6.8 s.
- **Stage 14-3c-3: a DJ mix (November 2026).** `crates/app` `mix.rs`, over Json as crates/py's check.rs, summary.rs,
  groove.rs, mixpool.rs and standalone.rs do over Python's dicts (those go with Python in stage 15): tracklist.prepare
  (Traktor's history found by `find_history` or given, `--start`, the NoHistory cases kept as `tracklist_skipped`),
  then after analyze_core's timeline: the highlights, the groove windows on rayon threads with the meter, its headline,
  tracklist.check with MixPool's measuring on a pool of `_pool_workers()` threads (BPM, KeyCNN), the sound references
  from cache.db and a tempo view near the mix's tempo, the key fit, the per-track rows and _rejudge_genres; standalone.find
  on Rust hooks (decode, gridfix.find_stem + the stem decoder, cues.grids); chapters, describe_highlights and the
  summary. The scan worker analyses a mix itself now (the groove and its headline). The tags-length pre-check is gone:
  a mix runs natively whatever its tags say. Handed to Python: `--standalone-separate` with a tracklist (Demucs, until
  14-3c-3b) and `--tracklist auto` with Rekordbox chosen (14-3c-3c).
  - Found on the way: library::find's `traktor_glob` took one folder level and a single `*` at an end, so
    "History/history_*.nml" matched nothing (fnmatch now takes `*` anywhere, rest may span folders; unit test).
    Python bugs fixed on both sides (docs/notes/bugs.md): a tracklist with one track heard crashed after the whole
    analysis (`None.get`), and a bad `--offset` stopped the run only after the analysis (read first now).
  - Gate group `mix` (3 tracks played 6% fast with 15 s blends into a 250 s recording, made by `!mixrec`, mix threshold
    200 s; the session's Traktor history planted in HOME with a play before the recording, one not public and one of a
    file not in the collection): no tracklist, found with chapters and highlights with video times, given with every
    standalone option, a name without a start (skipped, then `--start`), `--chapters` without a history, a history
    gone, `--offset` and `--start` typos, a start no history covers, one the plays miss, one track heard, `scan` of the
    recordings on 1 and 2 workers: 40 of 40 identical (15 commands, 11 files, 14 tables). Standalone's "track i/n" and "change
    i/n" lines are compared as sets with their seconds masked (their order and times are the threads', on both
    sides; a run before the masking differed on 3 of 40 by that alone).
- **Stage 14-3c-3b: Demucs as ONNX, stages A, B1 and B2 (December 2026).** Decisions (2026-12-01): shifts=0 (Demucs' random
  0-0.5 s shift made the same loop give different stems on every run: fixed in Python too, `cues.demucs_stems`,
  docs/notes/bugs.md); the STFT, iSTFT and chunking outside the graph; runtime `ort`, fp32; CoreML on macOS and the
  CPU elsewhere; the ONNX file (174 MB) pinned as a GitHub release asset with its sha256, fetched on first use (B2).
  - Stage A: `dsp/demucs_export.py` exports HTDemucs.forward between `_magnitude` and `_mask` (inputs `mix` 2 x 343980
    and `spec` 4 x 2048 x 336; outputs `freq` and `time` per stem; torch 2.14.1 CPU, demucs 4.0.1, opset 17, the
    fused attention fast path off). Checked in Docker with numpy's STFT: stem SNR 67-92 dB against PyTorch, per-beat
    levels identical.
  - B1: `crates/demucs` (plain Rust plus `ort` 2.0.0-rc.11, ONNX Runtime 1.23 as a static library, telemetry off):
    `spec.rs` (_spec/_ispec: torch.stft's centre and reflect pads, periodic Hann, normalized, the Nyquist bin
    dropped, the two edge frames zero-padded back), `lib.rs` (`Separator`: apply_model's 7.8 s chunks at stride
    257985, TensorChunk.padded, center_trim, float32 triangle weights; demucs_stems's normalization by the mono
    mix's mean and unbiased std), `resample.rs` (julius.resample_frac: kernels in float32 as julius makes them,
    sums in f64). julius takes the output length through a float32 tensor, which can round a fraction just under a
    whole number up to one extra end sample; Rust takes the exact floor (the extra sample is never used:
    separate_parts slices inside the window). `TRACK_ANALYZER_DEMUCS_DEVICE=cpu|coreml` overrides the default.
  - `ort` 2.0.0-rc.15 (ONNX Runtime 1.31.0) was tried first: on an M1 its CPU path gave NaN for every output at
    every graph optimization level and took 20 s to load, while Python's onnxruntime 1.23.2 ran the same file
    cleanly (0.3 s). rc.15 also needs macOS 13.4 (clang's `__isPlatformVersionAtLeast`); rc.11 links for 11.0.
  - Gate `dsp/check_demucs.py` (made-up music only; `plant` scales the bass's first second by 1.05): a 5 s loop,
    exactly one chunk, 20 s over three chunks, 48 kHz and 22.05 kHz input, a mono file, each on cpu and coreml,
    against Python's `cues.demucs_stems` on the CPU. 17 of 17 pass: stem SNR 65-92 dB on the CPU, 95-124 dB
    with CoreML (bar 60), per-beat levels identical in all 468 beats per device; julius's resample within 7.4e-7 of
    the peak in five rate pairs, lengths equal. Plant: 16 of 17 (bass SNR 39 dB, 8 beats differ).
  - Speed on an M1 Pro, a 60 s clip (8 chunks): CPU 0.3 s load + 15.8 s; CoreML 11 s load (45 s on its first
    compile) + 6.3 s, about 2.5x faster per chunk. CoreML pays off from about a minute of audio per process, so
    B2 loads the session once per process (cues' loops in one scan, a whole mix for `--standalone-separate`).
  - B2: `crates/app/src/parts.rs` (crates/demucs in the binary with the `ffmpeg` feature): `separate_parts` (each idea
    ±4 s, the stems' mono mixes, per-beat dB against the loop, the drum stem's 30-150 Hz kick through scipy's butter(4)
    sections as doubles; float32 means as numpy's pairwise sums; values rounded as numpy's float64 `round`, rint(x * 10)
    / 10, which is not Python's: 0.35 gives 0.4), `store_parts` and `loop_parts` (web.loop_parts' flow, for 14-4's
    /api/cues/parts) in cues.rs, `standalone.separate` as mix.rs' `FindHooks::split`; `--standalone-separate` no longer
    handed to Python. `parts_available` = `models/htdemucs.onnx` there with the pinned sha256 (read once per process for
    each size and mtime), replacing the look for demucs in the venv. The model: `library::model_files::demucs_fetch`
    (curl, then curl -4, resuming a `.part`; sha256 checked before the rename, a wrong file deleted), on first use by
    `--standalone-separate` or a loop separation; URL = release asset `htdemucs.onnx` under tag `DEMUCS_TAG`. The
    separator opens once per process (OnceLock).
  - Gates (copied tracks only): `NATIVE_GROUPS=cues`: 97 of 97, with the new loop-parts step (`_cue_parts`: 3 tracks of
    the group's copy, web.loop_parts' flow on both sides through `cues show` with `DJTA_LOOP_PARTS`, Python's PyTorch on
    the CPU, Rust on CoreML): 4 of 4, all 1728 per-beat values of 18 ideas equal, kinds and labels equal (Python 101 s,
    Rust 102 s: CoreML's 11 s load in each of 3 processes). Plant (`native`; one track's cached audio offset 50 ms off on
    the Rust side): loop parts 2 of 4, 1380 of 1728. New group `mixsep` (the mix group's recording with
    `--standalone-separate`, apart so the mix group's cached Python side stays): 27 of 27, the JSON byte for byte
    (PyTorch's checkpoint download in the copy's HOME masked). The gate's `_cue_suggest` had compared nothing since
    stage 14-3a-3 (it read the copy's tracks under a home whose settings name the Rust copy's collection: "0 of 0");
    fixed, 18 of 18.
- **Stage 14-3c-3c: `analyze --tracklist` and `scan` with Rekordbox chosen (December 2026).** Both hand-offs removed.
  - `library::rekordbox`: `key_camelot` (djmdKey.ScaleName in Open Key, Camelot or classic notation, `\s` and strip()
    as Python's, re.I's folds), `norm_path`, `camelot_pitch`, `track_info` (from `load`'s rows, a dict by path).
    `library::rbwrite::rb_local`: pyrekordbox's string_to_datetime then `astimezone()`, as local wall time (zoned:
    localtime; zoneless: the wall time itself, a time the clocks skip handed off; Windows hands off for now).
    `library::mixes::rb_histories`: rekordbox.histories over stage 10's `history_rows` (plays in TrackNo order,
    each to the next start, the last 420 s, playlists by their first start).
  - `crates/app`: mix.rs `rb_prepare` (the History playlist covering most of the recording through `overlap`, the
    first on a tie; NoHistory when none; history `rekordbox-history/<name>` as str(Path)); scanhost.rs' `dj_tracks`
    follows the chosen app (the chosen one's SystemExit raised at the hook, the other left out with its line) and
    `traktor_info` reads Rekordbox's BPM and key with Rekordbox chosen ("(Rekordbox's BPM/key not used: ...)").
  - Python bugs fixed on both sides (docs/notes/bugs.md): `rekordbox.histories` gave a play 0 s when the next row
    had no created_at (lengths now set after those rows are left out); `key_camelot` read "Amİn" as major (re.I
    matched, `.lower()` didn't). Tests in tests/test_rekordbox_sets.py; Rust unit tests `rekordbox::key_tests`.
  - Gate group `rbmix` (new, apart so the mix group's cached Python side stays; the mix group's recording and 3
    copies, Traktor's collection cut to them, a copy of master.db holding only them (keys "Am", "8A", Open Key; a
    BPM 0; a file gone) with History playlists of its own: a folder, the session with a play before the recording,
    rows out of TrackNo order, one without created_at, one zoneless, one of a track not in the database; an unnamed
    one; one covering less; an empty one): the History found, the unnamed one by `--start`, none covering, `scan
    --traktor` on both apps, again after master.db changed, Traktor's collection gone, master.db gone (scan and
    tracklist), a folder scan: 47 of 47 identical (15 commands, 22 files, 14 tables), 1 min 12 s. Plant (`native`):
    46 of 47. `scan` rerun: 55 of 55. pytest 533 passed.
- **Stage 14-3c-4: `train`, your own genres (December 2026).** Handed off now only before anything is printed: Traktor
  sources with Rekordbox chosen (no Rekordbox Genre-field reader in Rust yet), a model from before stage 7, a genre
  named like one of ml.py's tags, examples to decode in a build without `tf`.
  - `crates/app` `genretrain.rs`: collect_training_set (Python 3.11's sorted rglob: part by part, not inside
    symlinked folders; playlists by splitlines, resolved), collect_tagged_set (crates/tags' easy genre, the first of
    "A / B"), traktor_sets (stage 13's playlist_sets / genre_sets), analysis.train (examples from the cache, else
    decoded; background_embeddings with numpy's float32 row norms; the CV report, genre_fit, ml.save's bundle with
    the labels as a `<U{n}` array), mygenres.refresh (normal library and every tempo view on its own cache) and
    set_mode. `genre_fits` (regenre's predictions) shared.
  - `crates/analysis` `pipeline::track_embedding` (load_audio's mono 16 kHz, pooled_effnet's means);
    `analyze::Embedder` loads only the style models, as run_style_model does. `crates/ml` `Generator::bounded` (Lemire)
    and `choice_sorted` (numpy's choice without replacement: Floyd, or the tail shuffle above 10000), unit test
    against numpy 1.26.4 on 5 sizes (both branches).
  - The copy check (`unit(B) @ unit(X).T < 0.995`) sums each dot in f64 and rounds to float32, where numpy uses
    float32 BLAS: only a pair within float32 rounding of the threshold could go the other way.
  - Python bug fixed on both sides (docs/notes/bugs.md): `train`'s ValueError / NotADirectoryError reached the
    terminal as a traceback; cli.py says the message and exits 1. Test in tests/test_mygenres.py.
  - Gate group `gtrain` (new): the whole collection and its cache, example symlinks beside the copy (three genres, a
    playlist of a fourth with a relative entry and a missing file, hidden, text, junk and broken-link files, two
    examples decoded), one genre only, not a folder, `--use` before training, after, with few examples (not ready),
    the 145 and 165 BPM views, `--by-tag`, Traktor's Genre field and playlists (one missing; a tempo view loaded),
    too few scanned tracks: 46 of 46 identical (21 commands; the bundle, the examples' cache rows and the views'
    genre columns compared too). First run: the missing example's text differed (Python's cache misses and the
    decoder says "No such file"); fixed. Plant (`native`): 45 of 46. regenre 39 of 39, analyze 45 of 45 rerun.
    pytest 534 passed.
- **Stage 14-3d: `clips` and `clips describe` (December 2026).** The last of stage 14-3. Handed off now only before
  anything is printed: an analysis Rust's JSON can't hold (not UTF-8, not JSON, odd types), `--at`/`--offset` typos
  whose repr isn't plain ASCII, a recording named with `~` in the JSON, and `clips describe` in a build without `tf`.
  - What the stage-12 bodies (crates/py) still took from Python: finding ffmpeg (os.environ, analysis.find_tool and
    install_hint), print, OSError texts, pathlib's str/name/stem/parent, anchor and video_offset on a dict, and each
    clip's own analysis (analyze_file on its WAV). ffmpeg/ffprobe were already Rust's subprocesses.
  - `crates/library` `clipcore.rs` (new, shared by crates/py and the binary): which/find_tool/install_hint/TOOL_DIRS,
    `Path / name`, text=True's newlines, the encoder pick, the cut / duration / decode argv and their readings, the
    movement (numpy's float32 pairwise mean), preview names, clip_files, `Recording.match`.
  - `crates/app` `clips.rs`: clips.main (previews with movement ranks, --pick) and clipdesc.main (place by sound or
    --at, rise, own LUFS/genre/moods/BPM on the binary's Analyzer, made once per run, --json, --save); errors Python
    leaves uncaught end with the traceback's last line, as `analyze`.
  - Python bug fixed on both sides (docs/notes/bugs.md): a clip with no sound (or a recording ffmpeg can't read)
    ended `clips describe` in a traceback; `SoundError` -> "clips describe: can't read the sound of …", exit 1.
    Test in tests/test_clipdesc_main.py.
  - Gate group `clips` (new; media made once into target/gate-cache/clips-media and linked beside the copy, the
    analyses written there, the real model files linked): previews (dry run, made, again over stray earlier ones),
    --pick (suggestions and own ranges, again, --force --dry-run, next to the video, every error), a clip past the
    video's end, older / malformed / recording-time analyses, none, missing files, a video ffprobe can't read;
    describe on a folder (found by sound twice, noise not found), --at, --json, --offset, --save (the saved analysis
    compared), no tracklist with --recording, not a mix, no recording, no clip(s), typos, a clip with no sound. Clips
    compared by ffprobe's streams. 65 of 65 identical (35 commands, 19 files); again against the cached
    Python side 65 of 65 (the media and movement repeat). First runs: the two sides made the media at once (a lock now),
    and the group lacked the model files (genre and moods unexercised); both gate fixes. Plant (`native`): 64 of 65.
    pytest 535 passed.
- **Stage 14-4a, part one: the server shell and most read routes (December 2026).** `web` stays Python's; the Rust
  server runs with `DJTA_WEB=rust` (`DJTA_WEB_ROUTES=1` prints its route table for the gate; a CLI option only the
  binary had would break the CLI gate and doc_drift).
  - `crates/app` `web.rs` (new): axum 0.8.4 on tokio 1.47.1, one fallback handler doing Starlette's routing (404,
    405 with Allow, GET also answering HEAD), TrustedHostMiddleware's check (400 "Invalid host header";
    web.allowed_hosts, the container's TRACK_ANALYZER_HOSTS), from_this_page for POSTs (403), each body on
    `spawn_blocking` (40 threads, as Starlette's pool) with a cancel flag set when the browser drops the request,
    `/api/doing` answered on the runtime, web.failed's statuses (409 SystemExit, 400 bad input and OSError's
    subclasses, 500 the rest), JSONResponse's bytes (pyjson `dumps_web`: compact, not ASCII; NaN refused as
    Starlette does), QueryParams (parse_qsl, last value wins), float()/int() with Python's messages, json's
    JSONDecodeError texts, page_html's includes, `/export` and `web --export` (the snapshot itself still to come).
  - `webread.rs` (new, a child of native.rs): libraries, lexicon/missing (no Lexicon library: the empty answer),
    stats, tracks (the view's colours, the unbiased colours, review marks, guessed colours, cue approvals, grid
    checks, the DJ app's fields and names, and correction_counts with its background thread, its saved
    cue-corrections.json and FIXES_SYNC as web.py), suggest, hype (hype_find split into hype_find_with: stored hype,
    the library's own colours), colours review (the list's limit now a parameter: 25 for the CLI, 200 for the page)
    / explain (colors.explain(extract=False): colorexplain::json) / kept, tempo/report, saved, saved-file
    (played_tracks as web.py's, not mixreport's), mixes-report, recordings (rglob's order, the lossless pick, the
    length cache), recordings/find, grid, app-running, to-learn, genres/traktor, genres/preview, samples/folders.
    The tempo views are a connection to the view's database under web._lock's mutex. `tempo status` now prints
    webread::tempo_status_json.
  - Gate group `webread` (dsp/check_native.py; NATIVE_GROUPS=webread): both servers started at once on free ports,
    each on its own copy (whole data/ with cache.db, a copy of Traktor's collection, the model files, your colour and
    cue models with the saved counts, the 145/165 views, 3 saved mixes and odd files, a Recordings folder of short
    tones and junk; HOME its own), the Python one inside traktor.python_only(); 86 requests (every ported route, its
    errors, refused origins and content types, bad JSON, a bad Host, 404, 405, HEAD) answered and compared (status,
    content type, Content-Disposition, Allow, JSON with the copy's folder as HOME, other bodies by sha256; the
    track list asked again until the corrections are counted); then the route coverage (Starlette's routes against
    the binary's table: 25 left for 14-4b, 8 for 14-4c, 6 for 14-4d). 80 of 87 identical, the 7 left the three
    routes still to port; plant (`native`) 79 of 87. First runs: /api/doing caught Python counting (asked after the
    track list now), saved files' times differed between the copies (set in the setup now). pytest 535 passed.
- **Stage 14-4a, part two: the last read routes (December 2026).** webread 87 of 87 identical with the route
  coverage complete; plant (`native`) 86 of 87; pytest 535 passed.
  - `/api/cues` (track_cues): cues.grids' `all_cues` and `marks` added to rbsync's TkTrack (`every`, `marks`; Rekordbox's
    tracks: its cues, no marks, as rekordbox.grids), the approval with `grid_changed` and cues.preview (resolve through
    crates/library on plain_plan, the moved/renumbered/deleted/new cues, `skipped_ms`), the slots an approved removal
    frees, web._saved_db (the sample folder walked once per run, a new `* from bar *.wav` read for its comment with
    ffprobe: _SAMPLE_NOTE's match, greedy as Python's) and saved_samples, cues.suggest or its note.
  - `/api/setup` (jobs.setup_status, Traktor chosen): app_label, UNDO, the models and tools, `_traktor_side`, the
    collection's version and newer copy, the "looked in" text, dj_app_status's other_found, scan counts, the colour and
    cue models' stamps and switches, mygenres.status, the new labels (to_learn's body, now `new_labels_pair`), the
    grid check counts, the newest backup, the tempo views, can_browse; the `say` steps and the splines joke's timer
    (web.rs `say_id`). With Rekordbox chosen still Python's (its database, counts and backups). `busy` is false: no job
    runs in the Rust server before 14-4b. models_present / maest_present / models_dir moved from analyze.rs (tf only)
    to native.rs.
  - The snapshot (`/export`, `web --export`): every tab's data as web.snapshot, web._try as `try_tab`, the server logging
    its progress lines as Python's does; `local_now` / `local_stamp` in web.rs for time.strftime.
  - lexicon/missing with a Lexicon library: lexicon.known_paths (read-only), the recordings and loops folders left
    out, Traktor's files in Path order.
  - Gate: `!webcues` (approvals on three tracks: adds, a removal, a stale move, a move with renumber, one on a grid
    changed since; saved samples of T0, two found by their comment; a Lexicon library missing a quarter of the
    collection) and `!demucs` (Python finds its Demucs package, the binary the ONNX file: `parts_pending`). First runs:
    the first cued track has one cue (the setup spread over three tracks), app_label's last replace ("smart playlists")
    missed, and `Allow` came back "HEAD, GET" from Python: Starlette joins a set, so its order follows the process's
    string hashing; the gate compares the methods sorted now. No Python bug found in these routes.
- **Stage 14-4b: the write routes (December 2026).** webwrite 153 of 153 identical (140 requests, 13 states of the
  copy), webread 87 of 87 with the route coverage (0 left for 14-4b, 8 for 14-4c, 6 for 14-4d); plant (`native`)
  caught in both; pytest 536 passed; `cargo test -p app` 31 passed.
  - `crates/app` `webwrite.rs` (new, a child of native.rs next to webread.rs): saved-file/delete, standalone/reveal,
    hold, track/edit, colours accept/forget/mark, cues use/approve/slots/ignore/rescan/write/undo, grid
    approve/ignore/write/undo, traktor/collection, dj-app, rekordbox/database, genres use/browse, samples save/reveal.
    Python's handling of the page's JSON as web.py meets it: str()/float()/int() of any value, a dict's repeated key,
    iterating a string or a dict, x[k] and x.get on a value that isn't a dict, each with Python's message;
    cues.clean_plan and set_plan; gridfix set_plan/set_ignore; recount's saved counts (webread `recount`). No job runs
    in the Rust server before 14-4d, so web.py's jobs.busy() refusals never apply.
  - Shared with the CLI: `edit` is native.rs `edit_json` now (the page's traktor_genre for a cleared genre; ValueError
    raised as Python's edit does, the CLI making it SystemExit as before); colors `set_plan` and `kept_with`
    (forget_paths); cues `apply`, `bars`, `forget_track`; grids `apply`; genretrain `set_mode` (its mode checked);
    native `undo_write_n` (how many approvals came back).
  - traktor.ConfirmClosed: tk.rs `page_answer` (a thread-local for the request, web.answered's `traktor_closed`),
    `closed_confirmed`, `confirm_closed`; where the state is unclear the page gets 409 {error, confirm:
    "traktor_closed", why} (web.rs failed()), the CLI still hands off; rbsync.check_closed the same for Rekordbox.
  - samples/save: web._render_loop (ffprobe, Traktor's offset, PRE_ROLL cut, the crossfade and EDGE_FADE in float32,
    ffmpeg fed on stdin), _wav_codec, the name rules. The crossfade's weights use numpy's float32 cos: its SIMD loop
    (Cody-Waite reduction, two polynomials with FMA) differs from a correctly rounded cos in about one value of six, so
    `np_cos_f32` is that algorithm (unit test on 221 values numpy 1.26 gave); the saved WAVs are identical by sha256.
  - Python bug fixed on both sides: the page's cue Undo restored Traktor's collection.nml with Rekordbox chosen
    (docs/notes/bugs.md).
  - Gate group `webwrite` (dsp/check_native.py): webread's machinery with the cases run in order on each server's copy,
    "!actions" between them (pgrep's answer from the copy's pgrep-exit file, the file dialog's answer, a copy of
    master.db), fakes first on PATH for `open`/`xdg-open` and `osascript` writing what they were asked into the copy,
    Rekordbox's write clock fixed per server, and "@state" (collection.db's tables, the collection and its backups in
    their real order, master.db's tables, settings, the last-written notes, the saved samples, the fakes' logs).
    Clock times and backup stamps are masked when comparing. First runs: only stamps and a minute boundary differed
    (gate normalising), and Rekordbox's write times until the clock was set for the servers.
- **Stage 14-4c: the media routes (December 2026).** webmedia 120 of 120 identical on the first run (116 requests, 4
  states of the copy), webread 87 of 87 with the route coverage (0 left for 14-4c, 6 for 14-4d), webwrite
  153 of 153, cues 75 of 75 with suggest 18 of 18 and loop parts 4 of 4 (Demucs with the cancel in place); pytest 536 passed; `cargo test -p app` 33 passed.
  - `crates/app` `webmedia.rs` (new, a child of native.rs next to webread.rs and webwrite.rs): /api/audio (web.deck_audio:
    the track itself, or for one Traktor times with an offset a FLAC with it in front, kept for the last 6 played with
    the same sha1 names as Python's, so both servers share deck-audio/; web.deck_stretched: source_bpm, Rubber Band R3
    in 15 s pieces 8 at once (each a float WAV in a temporary folder, the process killed on cancel), the equal-power
    crossfade with numpy's float32 sin and cos (`np_sin_f32` beside `np_cos_f32`: the same SIMD loop, the quadrant not
    moved on), Traktor's offset scaled), /api/deck/stretch, /api/loop (render_loop shared with samples/save, stretched
    with ?bpm), /api/wave (cues.WaveSource: cues.rs `traktor_time`, the band powers as cuebars' spectra makes them, the
    cumulative band sums, _edges/_levels/cut with numpy's linspace, ceil/round/clip and reduceat; the last 2 tracks
    kept), /api/cues/parts (cues.rs `loop_parts`, now with a cancel checked before the model, before each idea and
    inside Demucs' chunks), /api/mix-audio (webwrite `mix_audio_of`, shared with standalone/reveal),
    /api/standalone/export (piece_bounds, the title and file name rules, ffmpeg with the fades and tags), the upload's
    name rules.
  - `web.rs`: route kinds `Gone` (JSON; analysis.Cancelled answered 499 as web.py's gone()), `File` (Starlette 1.9's
    FileResponse: mimetypes' type (Python 3.11's own table, then the system's mime.types files it reads), Accept-Ranges,
    Content-Length, Last-Modified (formatdate), the ETag (md5 of the float mtime's repr and the size), Range and
    If-Range with its parsing (Python's int(), merged ranges, multipart/byteranges with a random boundary, 400 and 416
    answers), the file streamed in 64 KiB pieces), `Wav` (audio/wav, no-store) and `Upload` (the custom header and
    Origin check, the body streamed into `<name>.part`, then renamed; the uploads folder cleared on a failure). tokio's
    fs/io-util/sync features and futures-core (already in the tree through axum) for the streaming.
  - Gate group `webmedia` (dsp/check_native.py; NATIVE_GROUPS=webmedia): webwrite's machinery, `!webmedia` making a
    40 s recording and an MP3 one inside the copy with saved mixes naming them (pieces of 8 and 4 bars, none, odd
    values, a missing recording, bad piece lists), {A0} an MP3 Traktor times with an offset, {A1} one served as it is;
    FileResponse's headers compared too (a made file's ETag and time masked, a multipart boundary masked), "@state" the
    made files by sha256 (deck-audio, the pieces, the uploads) and what the file manager was asked to show. The cued
    sample tracks have no loop ideas left to separate, so Demucs itself stays covered by the cue-parts check (cues
    group). No Python bug found in these routes.
- **Stage 14-4d: the page's jobs and the update card; `web` is the binary's own (December 2026).** webjobs 58 of 58
  identical (55 requests, 2 states, the restart's exit code), webread 87 of 87 with the route coverage complete (no
  route left in Python), webwrite 153 of 153, webmedia 120 of 120; plant (`native`) caught; pytest 537 passed;
  `cargo test -p app` 35 passed.
  - `crates/app` `webjobs.rs` (new, a child of native.rs next to webread.rs): jobs.py's runner (start with its checks,
    labels and analyze_mix's queue; the job is this binary with the same arguments and `DJTA_JOB=1`, or brew/winget
    as they are, in its own session; the stderr reader with jobs.py's meter (`live`), progress and stage lines and the
    marked message; stdout's JSON result; the end with its error, the ended list, web._after_job (the wave sources,
    the analysed upload, the cue corrections after cues_train) and the next queued mix; stop as Ctrl-C to the group,
    SIGTERM after 20 s; state(since); busy() and web.py's two refusal texts), web.py's update card on update.py's
    check (the release list through curl, or the gate's TRACK_ANALYZER_RELEASES folder, the two repo names in turn,
    the dev build, pick, the git clone's blockers, pending steps with mark_seen, the version to go back to, the six-hour
    cache), update/settings and restart (the server stops after the answer; under a launcher the exit code 75, else
    `uv sync --inexact` and the binary started again in its place).
  - The binary as a job: host.rs `exit_message` (a SystemExit's message as jobs.py's marked line), `exit_interrupted`
    and a SIGINT handler giving jobs.py's "Stopped." and 130; a command still Python's goes through
    `python -m dj_track_analyzer.jobs`. Every web.py `jobs.busy()` refusal now applies (track edit, cue and grid
    write/undo, the cue and genre switches, the collection, DJ app and Rekordbox database choices, the mix upload,
    restart); /api/setup's `busy` is the runner's. web.rs: the Pending route kind and `DJTA_WEB` gone, a shutdown
    signal for restart, uvicorn's one-second graceful stop, jobs.stop_on_exit when the server stops.
  - Bugs: Python's `_launch` recorded the job before starting its process, so a program that couldn't start left the
    page busy until restarted (fixed on both sides, test in tests/test_jobs.py); the binary's `analyze` reported the
    decoder's "can't open" as a Rust debug string instead of Python's ValueError (docs/notes/bugs.md).
  - Gate group `webjobs` (dsp/check_native.py; NATIVE_GROUPS=webjobs): the update card on a fixture release list (the
    first repo without an answer, then GitHub's rate-limit answer, then none), the channel switch, auto off, seen; a
    fake brew first on PATH that waits for the copy's go-files, holding a job running for every busy refusal, its
    meter and Stop; then real children (`hype`, `sync --undo` ending with its marked message, two queued mixes that
    aren't audio, the uploads cleared after), and restart's exit 75 under a launcher. Clock times masked, Python's
    traceback lines dropped (the binary prints an uncaught error's last line). `_web_fill` now fills a list's {X}:
    before, 14 webwrite cases (holds, colour accept/mark/forget) sent the placeholder itself on both sides; webwrite
    is 153 of 153 with real tracks there.
- **Stage 14-5: `update`, `setup`, `install`; the page with Rekordbox chosen (December 2026).** New gate group
  `appcmds` 85 of 85 identical (65 commands, the stand-in app's files and modes, the updates' records, the clone's
  log and status); webread 87 of 87 (coverage complete), webwrite 157 of 157 (4 Rekordbox cases added), webmedia
  120 of 120, webjobs 58 of 58; plant (`native`) caught; pytest 537 passed; `cargo test -p app` 36 passed; clippy:
  nothing new.
  - `crates/app` `appcmds.rs` (new, a child of native.rs): `setup` (model_files.download: the plan, curl's two tries,
    the missing-models message and exit 1; check_rules, now its own function shared with `styles`), `install`
    (elsewhere than Windows Install Rubber Band's hint; on Windows the download, its SHA-256 and the unpacked files in
    data/tools/rubberband, then analysis.rubberband's check), `update` (--check through webjobs.rs' check; a release
    zip: _download with its SHA-256, read_zip's refusals, plan, install_zip with its backup, the failure halfway put
    back, Ctrl-C caught the same way, _prune; a git clone: the blockers, fetch, the ancestor check, the fast-forward,
    its record, _moved_to_root; undo of both; after_steps; the restart line). Errors Python leaves uncaught print
    their traceback's last line and exit 1 (never a hand-off: something may be written). `zipread.rs` (new): a zip
    read as zipfile reads it (central directory order, UTF-8 or cp437 names, stored and deflated entries, the CRC
    checked) on the flate2 the binary already had, no new crate.
  - One difference kept: model_files._fetch and update._download try Python's urllib after curl fails; the binary
    has no HTTP client and stops after curl's two tries (curl ships with macOS, Windows 10 and later and the Linux
    systems the app supports). The gate drops Python's urllib lines (sent to a closed port, so no network).
  - Gate hook `TRACK_ANALYZER_APP` (update.APP and webjobs.rs `app_dir`): the app folder to update, a stand-in in the
    gate; the release list's zips are file:// URLs that curl reads. The fixtures: a fake curl first on PATH
    (FAKECURL=ok/fail, else the real one), a folder made read-only for the failure halfway, zips with two top
    folders, an unsafe path, no app, not a zip, a wrong SHA-256, none listed; then the app as a git clone with a bare
    origin in the copy (deterministic commits): on another branch, with changes, the pull, already up to date, undo,
    a commit of its own, and the pull that moves the app to the clone's top.
  - /api/setup with Rekordbox chosen is the binary's (jobs.dj_app_status' Rekordbox part: chosen, database, tracks,
    missing, coloured, cued; _rekordbox_files for the scan counts; its master.db for the colour, cue and grid counts;
    rekordbox.latest_backup), and `other_found` looks for the other app's library (it always looked for Rekordbox's).
    /api/to-learn (jobs.to_learn) and the Tracks tab's DJ-app columns (rekordbox.track_meta on
    `library::rekordbox::meta_rows`) with Rekordbox chosen no longer answer 501.
  - Bug (binary only): the colour reader ignored Rekordbox chosen, so the page's guessed-colour marks came from
    Traktor's colours (docs/notes/bugs.md).
  - Still Python's with Rekordbox chosen (all moved in 14-6a): `colors` (every action but switch), `colors explain`, `train` from
    Rekordbox's playlists or Genre field and the page's matching route (/api/genres/traktor answers 501).
- **Stage 14-6a: the last Rekordbox hand-offs (December 2026).** Gates: colors 1120 of 1120, colexplain 1249 of 1249,
  colapply 1078 of 1078, gtrain 1080 of 1080, webwrite 160 of 160 (Rekordbox cases added to each); pytest 537 passed;
  `cargo test -p app` 36 passed; clippy: nothing new.
  - `colors` with Rekordbox chosen is the binary's for every action: the colour read was already app-aware
    (rb_colours); now library.check_closed (`lib_check_closed`), library.set_colors (rbsync::set_colors) and
    sync_traktor_colours (master.db's change, not a Traktor collection) follow the chosen app, and `colors apply`
    ends in rekordbox.sync (rbsync::sync_lib, colours only).
  - `colors explain` with Rekordbox: an empty NML parsed as Python does, master.db's play counts and comments by
    path, rekordbox.playlists (native.rs `rb_playlists`) and the History playlists (mixes::rb_histories), matched by
    path only, as Python does. The web routes /api/colours/review and /api/colours/explain follow.
  - `train --traktor-playlist/--traktor-genre` and /api/genres/traktor with Rekordbox: `rb_playlists` and the new
    `rb_genre_field` (rekordbox.genre_field: live tracks, "A; B" counted as multi, sorted), the tempo-view check
    against Rekordbox's state. No Rekordbox hand-off is left.
  - Gate: colors and colapply run both sides on TRACK_ANALYZER_REKORDBOX_CLOCK (master.db's stamps), and review
    --kept's `kept_since` is masked (a minute could pass between the sides: a flake, not a difference).
  - Not gated with Rekordbox: `colors train` (its group's library of its own has no master.db; it reads colours
    through the same app-aware read).
- **Stage 14-6b: CI builds the binary (December 2026).** New workflow `.github/workflows/app.yml` (pushes and PRs
  touching the Rust code, the build scripts or uv.lock; also called by release.yml): on macos-latest, ubuntu-latest
  and windows-latest, `uv sync --frozen`, then `sh scripts/app-build.sh test`, which builds `-p app --features tf`
  and runs `cargo test --release -p app --features tf`; the binary is kept as artifact `app-<system>`.
  release.yml waits for it and adds the binaries to the zip as `bin/<system>/dj-track-analyzer[.exe]`.
  - `scripts/app-build.sh`: on macOS it is `dsp-rust-mac.sh app` (plus the tests). On Linux it links the PyAV
    wheel's `av.libs/` (auditwheel's hashed names, symlinked as libavcodec.so etc.) and the tensorflow wheel's
    `libtensorflow_cc.so.2` (as libtensorflow.so), with rpaths to both folders. On Windows (Git Bash in an MSVC
    environment) it makes import libraries from the wheels' DLLs (`dumpbin -exports` into a .def, `lib /def`): PyAV's
    `av.libs/avcodec-62-<hash>.dll` etc. and tensorflow-intel's `_pywrap_tensorflow_internal.pyd` as tensorflow.lib;
    the binary then needs both folders on PATH (`app-build.sh env` prints the line). FFmpeg 8.1 headers on both come
    from BtbN's shared builds (headers only), checked against PyAV's libavcodec major.minor as the Mac script does.
  - Checked here: the macOS path (`app-build.sh test`: 36 passed). Linux and Windows are checked only by the first
    CI run: unverified are the TF C API being exported by the Linux libtensorflow_cc.so.2 (probe A used the
    official C tarball) and by the Windows .pyd.
  - The binaries still load FFmpeg and TensorFlow from the install's .venv, and the macOS and Linux ones point at
    the CI runner's .venv path: 14-6d's launchers must repoint them (install_name_tool / LD_LIBRARY_PATH; the
    hashed names match since uv.lock pins the same wheels) until stage 15 ships our own libraries.
- **Stage 14-6c: the CLI tests run the binary (December 2026).** tests/conftest.py's `cli()` runs
  `target/release/dj-track-analyzer[.exe]` (`DJTA_APP` names another build; a missing one fails with the build
  line) with `TRACK_ANALYZER_PYTHON` set to the test's Python, so what it still hands off runs in the same .venv.
  The files driving it: test_traktor_write, test_names, test_model_switches, test_rekordbox_write, test_sync (and
  test_cli, in-process through cli.main): 63 passed, 2 skipped (Windows-only), unchanged. Full pytest 537 passed,
  7 skipped; `cargo test --release -p app` 36 passed. tests.yml now builds the binary before pytest
  (`app-build.sh`, rust-cache, MSVC on Windows with the .venv's FFmpeg/TF folders put on PATH from `app-build.sh
  env`), no longer skips pushes touching crates/ or Cargo.*, and has 60 minutes; checked only by its first CI run.
  No bugs found. test_jobs' and test_clips_main's `sys.executable` are stand-ins for a job's and ffmpeg's process,
  not the CLI: they stay.
- **Stage 14-6d: the launchers run the binary (December 2026).** Both launchers keep `uv sync --inexact` (the .venv
  holds the FFmpeg and TF libraries and the Python app for what is still handed off) and the exit-75 loop, then run
  `bin/<system>/dj-track-analyzer` (the release zip) or else `target/release/` (a checkout's build), with
  `TRACK_ANALYZER_PYTHON` set to the .venv's Python; with neither they run `uv run dj-track-analyzer` as before.
  - Libraries: through the library path instead of install_name_tool, which needs Xcode's tools and breaks
    the ad hoc signature. DYLD_LIBRARY_PATH (`av/.dylibs`, `tensorflow`) on macOS: dyld looks there first by file
    name, absolute install names included. Checked here with a copy pointed at /nowhere: aborts (134) without, runs
    with. LD_LIBRARY_PATH (`av.libs`, `tensorflow`) on Linux; PATH (`av.libs`, `tensorflow\python`) on Windows.
    The .command also clears the zip's quarantine flag on `bin/` (an unsigned binary from a download is blocked).
  - The .bat stays under 1800 bytes (1782): comments trimmed.
  - tests.yml's launcher steps also fail unless the page came from `target/release/dj-track-analyzer` (pgrep
    on Linux, Win32_Process on Windows). Checked only by the first CI run.
  - Bug found, fixed on both sides: an update couldn't replace the running Windows binary (bugs.md).
  - Checked: pytest 539 passed, 7 skipped (2 new); `cargo test --release -p app` 36 passed (the new test is Windows-only).
- **Stage 14-6e: the user Docker image dropped (December 2026).** compose.yaml keeps only the `test` and `dev`
  services (the test environment, `docker compose run --rm test`, and docker.yml's `smoke` build); the Dockerfile's
  `app` stage is now `code`, with no `EXPOSE`/`CMD` (nothing runs the page from it). The local `data-docker/` (two
  empty mount points) is gone; its .gitignore/.dockerignore lines and update's PROTECTED entry stay, so an old
  install's data there is never committed, copied into an image or replaced by an update.
  - Gone on both sides: the update card's `container` kind (`install_kind`, `check`'s why_not, `update`'s refusal,
    the card's "(Docker)"), the "Docker is experimental" banner (`#dockernote`, status's `container` field) and the
    web log line. `TRACK_ANALYZER_CONTAINER` stays: the test image sets it so Traktor writes ask "is it closed?",
    and the page listens on 0.0.0.0 for Docker's port forwarding there. A container now updates as a zip install.
  - Checked: pytest 540 passed, 7 skipped (1 new: a container updates as a zip); `cargo test --release -p app` 36 passed.
  - Docs: README's "Docker (Linux)" section, the update lines in README, GUIDE and docs/commands/app.html,
    CLAUDE.md, notes/web.md and notes/colours-hype-set.md; CHANGELOG under Unreleased.
- **The 2.0 benchmark (December 2026).** `scripts/bench.py` times v1.5.0 (installed from its tag with its own
  `uv sync`) against the binary on the whole test collection: first scan, a scan with nothing new, `keys --rescan`,
  `cues scan`, `grids check`, `colors train`, a 68-minute mix with `--tracklist`. Each side gets its own copy of
  HOME (collection.nml, Traktor's settings and History) and an empty data folder with the models linked; the music
  is only read. The binary runs with `TRACK_ANALYZER_PYTHON=/nonexistent`, so a hand-off fails instead of timing
  Python. Wall time, CPU time and the biggest process's peak RSS per run; both collection.db files compared column
  by column afterwards. `--report` remakes the table from results.json, `--doc` writes it into docs/SPEED.md.
  - Result (M1 Pro, one run each, alternating order): everything 1 h 29 min → 43.9 min (2.0×); `cues scan` 17×,
    keys 5.3×, the mix 4.7×, colours 2.5×, grids 1.6×, the first scan 1.2× (the TF graphs are a tie, as in
    stage 2); a scan with nothing new 0.4 s → 0.8 s. After the fixes below, 492 of 492 tracks equal on every
    compared column (BPM, key, Camelot, LUFS, three genres, styles, CNN key, colour, hype); cue bars and waves
    497 of 497 byte for byte.
  - It found two port bugs, both binary only (docs/notes/bugs.md): `cues` read cache.db's `bars` before making it
    (a fresh data folder's `cues scan` went to Python; `grids::with_bars_db` now, test
    tests/test_cues_scan_fresh.py), and `media::resolve_audio` used `canonicalize()`, which on macOS spells
    accented names decomposed, so the scan cached 12 tracks under keys no lookup used (hype missed them, `colors
    train` went to Python; `pathpy::posix_realpath` now, test media.rs `resolve_audio_keeps_the_spelling_given`).
    Their two rows were measured again after the fixes on a copy of the binary's data. Data folders scanned by the
    binary before this fix keep stale decomposed rows for accented files; they are analysed again once.
  - `hand_off()` now says where it was called (`#[track_caller]`), so `DJTA_WHY=1` names the line. About 430 such
    points remain in crates/app; most hand Python's own error messages back to Python and go in stage 15.
  - Docs: docs/SPEED.md (new), README's top note, CHANGELOG under Unreleased.
  - Checked: pytest 541 passed, 7 skipped (1 new); `cargo test --release -p app` 37 passed (1 new).
- **Stage 15-1: the hand-off inventory (December 2026).** Every point where the binary gives a command to Python,
  with file:line and class, is in docs/RUST-handoffs.md (removed in 15-9: git history; generated by a local script; regenerate, don't edit). It
  counts more than the plan's ~520: `hand_off()` in crates/app, the `Unsupported` errors and their helpers
  (`unsup`, `uns`, `un`, `not_here`) in crates/app, crates/library and crates/tags, clips' `Stop::Hand`, and the
  `Error::Py` exceptions other than SystemExit outside web*.rs (the CLI hands those off; the page already shows
  them as its error JSON). `native::run` also hands off on any `Io` or `Raised` (SQLite) error.

  | Class | Points | Reached |
  |---|---|---|
  | A, old data | 12 | 0 |
  | B, Python's error: a value, file or shape Python raises on | 621 | 0 |
  | B, unreachable: argparse's types or a check made earlier keep it out | 53 | 0 |
  | C, real (a user reaches it) | 21 | 1 |
  | C, edge (rare input) | 23 | 0 |
  | C, Windows only | 16 | 0 |
  | C, names that aren't UTF-8 (Linux) | 10 | 0 |
  | build without the decoder or TF (none ships) | 7 | 0 |
  | all | 763 | 1 |

  - Reached, run with `TRACK_ANALYZER_PYTHON=/nonexistent DJTA_WHY=1` (pytest through `DJTA_APP` set to a wrapper,
    since conftest's `cli()` sets the Python itself; every check_native.py group's Rust side, Python sides
    recomputed): pytest 540 passed, 7 skipped, 1 failed, and that one is the only hand-off a test reaches:
    `tempo native` with the view's collection moved (`test_switch_back_after_the_collection_moved`, native.rs:3334).
    The gates reach none (they already run the Rust side with no Python); their 257 differing cases are 253
    `DJTA_WHY` lines on SystemExit messages, 1 such line in a job's log, and 3 stamps a minute apart. Only 42
    pytest calls go through the binary; most tests call the Python code, so the B rows are untested on the Rust
    side.
  - A (12): the 1.x `.joblib` models (native.rs:1172, bundle.rs:18); bundle formats this version can't read
    (native.rs:1180, bundle.rs:28); `ml._enc`'s `__dict__` counts (native.rs:1202, bundle.rs:47,
    genretrain.rs:413); collection.db without `trained_genre`, which Python adds (native.rs:210 and 2974,
    genretrain.rs:257); cue approvals from before `cue_written` (native.rs:3889); colour bundles from before the
    paths were stored (webread.rs:818).
  - C real (21 points, 10 cases): own genres in use (`my_genres_mode` mine/both/auto) in `sync`'s genres step
    (native.rs:341 and 4486, rbsync.rs:1815) and in `tempo`/`traktor`'s known genres (native.rs:3504, 3568);
    `hype`/`stats`/`export` with a tempo view loaded and no `--native` (main.rs:306); `tempo scan`/`refresh` and
    `tempo --lexicon load`/`native` (native.rs:3501); `set --arc mine` with Rekordbox (native.rs:2685); a tempo
    view whose collection moved (native.rs:3237 and 3334, tk.rs:161); `colors apply`/`explain`/`train` with tracks
    left to analyse or the deep pass to run (colorapply.rs:55 and 75, colorexplain.rs:232, colortrain.rs:360 and
    368); `repr()` of non-ASCII text in a message, e.g. an accented track name (find.rs:51, mix.rs:153,
    native.rs:2153); Traktor's running state unclear in a terminal, where Python asks (tk.rs:94); saved samples on
    disk the database doesn't know (native.rs:4257).
  - C Windows only (16): `scan` itself (scanloop.rs:189), strftime, `Path.resolve`, local time, realpath, glob's
    case rules, `\\?\` paths, HOMEPATH and APPDATA, two jobs.rs steps, rbsync.rs's clock. Today Windows CI passes
    because these go to Python; with Python gone (15-9) Windows loses `scan`.
  - Proposed for 15-2 (A): the joblib reader as planned; Rust adds the `trained_genre` column the way Python's
    `db()` does; reads the `__dict__` counts; moves old cue approvals into `cue_written`; the old colour bundles'
    label order. A bundle format no version can read becomes a 15-3 message.
  - Proposed for 15-3 (B, 674): one change in the plumbing, not 674 edits. `hand_off()` and `Unsupported` become
    an error that prints one line and exits 1 (CLI) or the page's JSON error (web, which shows "not in Rust yet"
    today). The B rows say what was wrong ("collection.db: tracks.path isn't text", "cue_written.json isn't a JSON
    object"), worded from Python's exception. The 39 `Error::Py` rows already carry it (printed, not handed off).
    `Io`/`Raised` errors in `native::run` are printed the same way. The 53 unreachable rows become an internal
    error naming file:line. Unit tests: one per kind (value, shape, file, I/O, SQLite, internal).
  - Proposed for 15-4 (C): the 10 real cases each ported with a gate case against Python. The Windows 16 also
    move here, with Windows CI's pytest run with `TRACK_ANALYZER_PYTHON=/nonexistent` as their gate, since 15b's
    installers need them. UTF-8 (10): carry names as bytes where Python uses surrogateescape, else a message
    naming the file. Edge (23): port the cheap ones (`~user`, `&` and entities, Unicode digits, more than 16
    genre classes, non-ASCII `--fields`/`--arc`/`--bpm`); the XML Python reads and Rust doesn't (namespaces,
    UTF-16, DOCTYPE) and numpy's own fallback answers become 15-3 messages. The 7 build rows go with 15-9.
  - Note for later gate runs: `DJTA_WHY=1` adds a stderr line to every SystemExit, so the gates can't compare
    with it on; the hand-offs are read from `NATIVE_DUMP`'s Rust files instead.
  - Confirmed with the user (December 2026): 15-3 as one plumbing change; the Windows-only points in 15-4.
- **Stage 15-2: class A, old data (December 2026).** The 12 A points of docs/RUST-handoffs.md (removed in 15-9), but the two
  "format this version can't read" rows (Python raises; a 15-3 message).
  - **The joblib reader** (crates/ml `joblib.rs`, `ml::joblib::to_json`): the file plain or as joblib's zlib /
    gzip; a pickle VM for protocols 2 to 5 that never imports a class (an instance is its class name, arguments and
    state); joblib's `NumpyArrayWrapper` (the padding byte, raw data in C or Fortran order, a nested pickle for
    object arrays, big-endian data made native as `ensure_native_byte_order` does); numpy's `dtype` (plain kinds,
    Unicode, structured), `scalar`, `_reconstruct`, `_frombuffer`; protocol 2's `_codecs.encode` bytes; ints past
    i64 kept opaque (HistGradientBoosting's random state holds some) and refused only if `_enc` meets one. Then
    `ml._enc` and `ml.spec` ported on the result. `Error::Unsupported` where Python's `ml.Unsupported` keeps
    joblib's objects, `Error::Invalid` where joblib raises: both still hand off (15-3 words them).
  - crates/app: `bundle::saved` returns the `.joblib` as `ml.saved` does (callers stamp it), `bundle::load`
    converts it and writes the `.json` beside it as `ml.write_json` (atomic, a read-only folder ignored); the
    genre model (`my_genre_model`, `saved_not_ready`) reads through `bundle::load` too. `/api/setup` stamps your
    colour model before `mode_status` loads it, as jobs.py does (the stamp was the new `.json`'s otherwise).
  - **`trained_genre`**: `db()` and `view_db()` share `tracks_db`, Python's `db()`: `ensure_tracks`, then for a
    file from before the genre switch `migrate_genre_switch` and `apply_manual`, then the indexes. genretrain's
    `check_dbs` (a pre-check so the hand-off came before any output) is gone.
  - **`__dict__` counts**: `bundle::plain` decodes `{"__dict__": [[k, v]]}` with string keys to an object (other
    keys still hand off); training writes `counts` and the report's `genres` / `accuracy_per_genre` as one
    (`bundle::enc_dict`) when a genre is named like one of ml's tags.
  - **Old cue approvals**: `cue_todo` moves cues-last-written.json's plans into `cue_written` (INSERT OR IGNORE,
    committed) when the table is empty; a file Python only logs about, or would raise on, still hands off.
  - **Old colour bundles**: `unbiased_positions` without `cv.paths` takes the labels in training order when they
    line up with `cv.truth`, else nothing (colors.py's rule).
  - Gate: `dsp/check_joblib.py` (new; `track_analyzer_dsp.ml_joblib_json`): 300 of 300 identical byte for byte:
    the 6 real files (both starters, v1.5.0's under logs/bench, data/my_cues.joblib and its .before-kick-body copy,
    the bench's my_colors.joblib), synthetic colour, 1.x colour, 1.x genre, tag-named genre and cue bundles, every
    check_ml model alone, every value kind `_enc` writes and 7 it refuses, each plain, zlib, gzip and protocols
    2-4; Unsupported on both sides for Python's 42. check_native.py: regenre +7 cases (collection.db without the
    genre columns, a 1.x `.joblib` genre model, a genre named `__tuple__`), sync +2 (approvals only in
    cues-last-written.json, one non-ASCII and one for a path gone), gtrain +3 (training a `__tuple__` genre), new
    group `webold` (13: the page on .joblib colour, cue and genre models with the written `.json` compared, a 1.x
    colour bundle whose labels line up and one whose don't, an old collection.db and its tables): regenre 46/46,
    sync 77/77, gtrain 1082/1082, webold 13/13, all with no Python on the Rust side; tempo, cues, colors and
    webread re-run, 2439 of 2439.
  - Tests: crates/ml `tests/joblib.rs` (a synthetic bundle zlib/protocol 5 and plain/protocol 2 against its JSON
    from Python, two non-joblib files) and 3 unit tests in joblib.rs. pytest 541 passed, 7 skipped;
    `cargo test --release -p app` 37 passed. No Python bugs found.
- **Stage 15-3: class B, Python's own errors (December 2026).** The bug rule confirmed first: Python bugs found
  from here are fixed in Rust only. One plumbing change: every error the binary meets is worded once, in
  crates/app `fail.rs`, as the last line of the traceback Python printed for the same case, with no traceback. The
  CLI prints it and exits 1 (`native::run`); the page shows it as its JSON error (`web::failed`: a ValueError or
  OSError 400, anything else 500 with the bug note). A class C or build case still goes to Python until 15-4: its
  `Unsupported` message starts with `library::GAP` ("not in Rust yet: "), found with `contains` so a gap wrapped in
  another error's text still counts; on the page it stays the 501.
  - **Kinds** (`fail::said`): a stored value of another type or shape, `bad_value()` (was `hand_off()`, 342
    sites), "ValueError: a stored value of a type or shape this version doesn't write (file:line)"; arrays of
    another shape, `shape()` (14); NaN or infinity, `nan()` (6 in crates/app; the library's NaN rows keep their own
    words); a case argparse or an earlier check keeps out, `internal()` (51, scanhost's `not_here` too), "internal
    error at file:line: … (a bug: please report it)"; `Error::Py` as it is; `Error::Io` as Python's OSError subclass
    and "[Errno n] text"; `Error::Decode` as UnicodeDecodeError with Python's reason; `Error::Xml` as ElementTree's
    ParseError; `Error::Raised`: rusqlite's as sqlite3.OperationalError / IntegrityError / DatabaseError, the scan's
    Interrupted as KeyboardInterrupt (exit 130). Any other `Unsupported` text is "ValueError: <text>" unless it
    names its type. JSON a file holds that doesn't parse: `fail::loads`, Python's JSONDecodeError text (13 sites).
  - **Gaps**: 78 sites say `gap(…)` (38 in crates/app with clips' `Stop::Gap`, 40 in crates/library via
    `library::gap`), matching the inventory's 77 C and build rows. genretrain gained one (its three no-TF hand-offs).
    The places that caught an inner `Unsupported` and raised their own (XML, the history reader, the Rekordbox
    session, `finish`, mix's `tracks_index`) pass its message on, so a gap stays a gap. The "Python says why" hand-offs
    now say what failed: "ValueError: Couldn't read Rekordbox's database/grids: …", `shifted_colour`'s ValueError,
    an NML that doesn't parse as ParseError.
  - **The two "format this version can't read" rows** (bundle.rs `load`, native.rs `my_genre_model`) and
    ml::joblib's Unsupported/Invalid: ml.load's "ValueError: <name>.json is in a format this version can't read;
    train it again", the joblib cases with what the reader found in brackets.
  - Gate: check_native.py, every group that doesn't decode audio plus the five web groups, 14142 of 14143. The one
    difference was `tempo status`'s minute (21:51 against 21:52); re-run fresh, tempo 55/55 and collection 37/37.
    Not run: keys, scan, analyze, mix, mixsep, rbmix, cuetrain, colortrain, gtrain (they listen to tracks).
  - Tests: fail.rs, one unit test per kind (value, shape, file, I/O, SQLite, internal, gaps). `cargo test --release
    -p app` 44 passed; pytest 541 passed, 7 skipped. A broken models file in a scratch home: `styles` prints
    "ValueError: … (crates/app/src/native.rs:122)" and exits 1, with no Python.
  - Python bug (Rust only, docs/notes/bugs.md): stored data of another shape gave a traceback.
- **Stage 15-4a: class C, the edge cases and repr (December 2026).** 15-4 split in parts: 15-4a the edge rows and
  the three `repr()` rows (33 of the 78 gap sites), 15-4b the UTF-8 rows, 15-4c the Windows rows (one Windows CI
  push), then the other real rows. 49 sites remain (`gap(` in crates/app, `crate::gap(` in crates/library).
  - **Ported** (Python 3.11's rules exactly):
    - `repr()`: every copy (find.rs, mix.rs, web.rs, argparse.rs) is now `tags::util::py_repr_str`, which uses
      Python's printable table. The web.rs copy left non-printable text past ASCII unescaped, and the argparse.rs
      copy missed unassigned code points.
    - `py::lower` (`str.lower`): pytables.rs gains `LOWER` and, for CPython's final-sigma rule, `CASE_IGNORABLE`
      and `CASED`, read off CPython's own answers by scripts/gen_library_tables.py. scan's `--write-tags` uses it,
      and so do traktor.rs's and colors.rs's `lower()` (Rust's `to_lowercase` follows a newer Unicode).
    - `py::splitlines` (moved from rbwrite.rs).
    - `--arc` and `--bpm` take other scripts' digits and spaces (re's `\d` and `\s`, `float()`).
    - Traktor's `COLOR` as Unicode digits: `int()`'s value, or its ValueError for a digit like `²`.
    - check_rules iterates "needs" as Python does (a string's characters, a dict's keys), with Python's
      TypeErrors; `styles` prints its list before a rules error.
    - The .tsi setting read as traktor.setting's regex (greedy `[^>]*`: the last `Value="` wins; html.unescape).
    - The genre fit's argsort is `cuebars::argsort` (numpy's introsort, NaN last) for any class count.
    - pathpy's expanduser: `~user` through the password database, no HOME through getpwuid, ntpath's `~user`
      rule and its unchanged path when no home is set, `Path.home()`'s RuntimeError. `mixes --logs ~user` uses it.
    - `clips describe` keeps a `~` path as `Path()` does (`pure_path`).
    - rbwrite's masterPlaylists6.xml reader as expat reads it: non-ASCII text; character references checked
      the way expat checks them; comments and PIs dropped; CDATA; `>` inside attribute values; a declared
      encoding. The pretty print drops blank lines with Python's `splitlines`/`strip`.
    - setplan's `argpartition`: numpy 1.26's median-of-medians fallback (`median5_`, `median_of_median5_`).
      Checked against numpy on inputs McIlroy's antiqsort adversary builds to reach it.
    - `targets`: np.interp's fix-ups for NaN and infinity.
  - **Messages instead of hand-offs:** XML that ElementTree reads but this reader doesn't (DOCTYPE, namespaces,
    UTF-16, another encoding, a declaration without version first); an arc whose positions don't increase (an
    internal error: no caller makes one).
  - **Python bugs, fixed in Rust only** (docs/notes/bugs.md): `cues train` raised IndexError when the most common
    loop was under half a bar (now 1 bar); masterPlaylists6.xml was saved in the locale's encoding on Windows (now
    UTF-8).
  - Gate: new group `c15` (47 cases: the rules shapes, Unicode `--arc`/`--bpm`/`--write-tags`, repr messages,
    Unicode COLOR, the .tsi, `~user`, a `~` mix file), 47 of 47; RBSET gains an odd masterPlaylists6.xml. Every
    group that doesn't decode audio, plus the web groups: 14314 of 14322. The 8 differences: `hold`'s "since"
    minute (the clock), and copy case 22, where Rust's real `pgrep` saw a Traktor process for a moment (the
    rerun gave 67 of 67). Not run: the audio groups.
  - Tests: `cargo test --release` app 45, library 44: Unicode helpers, the playlist XML (expected output from
    pyrekordbox's pretty_xml), argpartition, interp, loop lengths. pytest 541 passed, 7 skipped.
- **Stage 15-4b: class C, names that aren't UTF-8 (December 2026).** Linux only: macOS (APFS) can't make such names.
  Of the 10 rows, find.rs's OneDrive value and pathpy.rs's `resolve` run on Windows only and moved to 15-4c; the
  collection.nml read as UTF-8 (jobs.rs) is about content and is ported. Python 3.11 decodes a name with
  surrogateescape (a byte that isn't UTF-8 becomes U+DC80+byte) and goes on until something encodes it. What it does,
  measured in a container (below), and what the binary does:
  - **Carried, as Python does:** pathpy.rs's `realpath_bytes` (realpath on bytes: a link's target or the working
    folder that isn't UTF-8), `resolve_os`, `os_is`, `os_join_os`; `py_key` (Python's order: the surrogates' code
    points) and `py_show` (Python's text, `\udcXX`, as stderr's backslashreplace prints it). The scan's walk skips
    such names where Python does (not audio, hidden), walks such folders, and keeps a file that isn't UTF-8 in the
    list as Python's text through the filters (`--exclude`, recordings, Syncthing copies), so the counts match.
    The Traktor globs list such names and leave out the ones that don't match; a .tsi named so is read. Tempo views
    leave such a name out (`at-[\d.]+` never takes a surrogate). `train` lists such an example, prints its progress
    line and makes it one of the report's `skipped_files` with Python's text (its cache lookup can't encode the path).
  - **Python fails later, the binary stops with Python's last line and the file's name** (`pathpy::not_utf8`:
    "UnicodeEncodeError: 'utf-8' codec can't encode character '\udce9' in position 42: surrogates not allowed
    (…/d\udce9/x.mp3: a name that isn't UTF-8; rename it to use it)"): a scanned audio file (Python analyses it and
    fails storing it; the binary stops after the same lines, before the first analysis), the newest Traktor backup
    on the Setup tab (the page's JSON), `train`'s report printed in a locale whose stdout is strict (after the model
    is saved, as Python). In a C / POSIX / C.UTF-8 locale Python's stdout is surrogateescape and the report goes out
    with the name's bytes: so does the binary's (`host::py_stdout_escapes`, setlocale as CPython reads it).
  - **Not carried (the user's choice, December 2026):** Traktor's own folder or a history file that isn't UTF-8,
    and a genre folder or playlist named so, stop with the same message; Python goes on with them (the collection
    path would have to be bytes through every Traktor reader and writer).
  - **Also fixed:** `py::utf8_error`, Python's UnicodeDecodeError text including "bytes in position 3-4" (fail.rs's
    copy missed it; the Setup tab and the page said "the file isn't UTF-8"); native.rs's `written`/`written_out`
    printed `error: Py(…)` instead of fail.rs's line, and scanhost.rs's `kept` turned any read error before the scan
    into the stored-value ValueError (both left from 15-3).
  - **Fixed:** the binary read its arguments with `to_string_lossy` (main.rs), so an argument that isn't UTF-8
    became a different path (U+FFFD) in Rust and in the hand-off to Python. It now refuses it: exit 2 and a line
    naming the argument. Test: main.rs `non_utf8_argument_refused_not_mangled`.
  - Gate: dsp/check_native_linux.py (group `u15`, 18 cases, made-up homes, no real data), run by
    `sh scripts/linux-gate.sh` in a linux/amd64 container (Debian Trixie, the .venv from uv sync, the binary from
    scripts/app-build.sh, the current Python module beside it: the Python side keeps the published wheel and takes
    only its ml_*/cache_* parts, so its path code runs as Python). 18 of 18. Unit tests: library 47 (Linux 48),
    app 45: py.rs `utf8_errors_like_python`, pathpy.rs `surrogateescape_like_python`, `realpath_bytes_as_text`,
    `link_target_not_utf8` (Linux).
  - Mac: every group that doesn't decode audio, plus the web groups, 14319 of 14322 at NATIVE_JOBS=6 in 17 min (19 at
    3: 6 kept). The 3: "Traktor is running" seen by one side's pgrep for a moment (names case 18 on Python's side,
    traktor case 37 on Rust's); rerun, names 52 of 52 (a fresh Python side) and traktor 57 of 57. pytest 541 passed,
    7 skipped. Not run: the audio groups (scan's walk is in `scan`: its Linux cases are the container's).
- **Stage 15-4c: class C, the Windows rows (December 2026).** The 16 Windows-only rows plus the two moved from 15-4b
  (find.rs's OneDrive value, pathpy.rs's `resolve`); 27 gap sites remain, none Windows. Nothing here had run on
  Windows before: the binary didn't build there (stage 14's `stat` fields and `localtime_r` are POSIX only).
  Checked here first with `cargo check --target x86_64-pc-windows-gnu` (mingw-w64; for `--features tf`, mingw's
  headers through BINDGEN_EXTRA_CLANG_ARGS, FFMPEG_DIR=target/ffmpeg-8.1 and an empty ORT_LIB_LOCATION), then
  one Windows CI run.
  - **Builds on Windows:** `pathpy::mtime_parts` / `st_mtime` / `st_mtime_ns` (os.stat's split: on Windows
    FILETIME's ticks floored, as CPython's `FILE_TIME_to_time_t_nsec`) in place of `MetadataExt` in grids.rs,
    webread.rs, webmedia.rs, web.rs, jobs.rs and collection.rs; grids.rs's `find_tool` is clipcore's (PATHEXT,
    winget's folder). New `library::localtime` (`localtime_r`/`gmtime_r`/`mktime`, the CRT's
    `_localtime64_s`/`_gmtime64_s`/`_mktime64` on Windows, what CPython calls) for every clock: rbsync.rs, write.rs,
    colledit.rs, collection.rs, appcmds.rs, web.rs, mix.rs and rbwrite.rs's `wall`.
  - **Path rules** (pathpy.rs), against Python 3.11.17: `nt_splitdrive` is now 3.11.17's (`\\?\UNC\` counted, a
    server alone is a drive: the older algorithm was ported before); `parse` is pathlib's own `splitroot` (`\\?\`
    paths, ASCII drive letters only); `nt_normpath` is the C `nt._path_normpath` on Windows (`nt_normpath_c`, a
    step-by-step port of `_Py_normpath_and_size`) and ntpath.py's elsewhere (`nt_normpath_py`, without the old
    `\\?\` shortcut); `nt_isabs`, the full `nt_join`; `normcase` through LCMapStringEx on Windows (3.11's), Python's
    `str.lower` elsewhere; `nt_realpath`, ntpath.realpath's non-strict walk (`_getfinalpathname`,
    `_getfinalpathname_nonstrict`, `_readlink_deep`, the `\\?\` taken off only when it resolves the same) over an
    `NtFs` (Windows: CreateFileW + GetFinalPathNameByHandleW, FSCTL_GET_REPARSE_POINT as `nt.readlink` reads it);
    `resolve` adds pathlib's loop check. `py_key`/`py_show` read a Windows name's UTF-16 (a lone surrogate is one
    `\udXXX`, as Python shows it). Checked on 40000 random inputs against Python's ntpath/PureWindowsPath and, for
    realpath, ntpath's own code run on the same made-up Windows (pathpy.rs `nt_rules_dump`, ignored), and the C
    normpath built from CPython's source: identical.
  - **The rows:** strftime and local time (the clock above); `Path.resolve` (colledit.rs `is_native`, comparing
    as Windows Paths do, through `str.lower`; `roots_abs`); realpath (find.rs `mac_path`); glob's case rules on an
    escaped Documents folder (find.rs `escaped_dirs`: a name with `*?[` is matched in its parent's listing through
    normcase, so it comes back as the disk spells it); `\\?\` paths; the Documents path, OneDrive values and APPDATA
    that aren't UTF-8 (a lone surrogate) stop with 15-4b's message, as Traktor's own folder does; jobs.rs `build`
    (pathlib's Windows `is_absolute`, `name`, `suffix`, `stem`, `expanduser`, `MIX_DIR / name`; winget's and Rubber
    Band's install arguments: `jobs::Ctx` gains `winget`; the Python module's `jobs_build` leaves `install` to
    Python on Windows, since jobs.py doesn't pass WINGET) and `scan_counts`; `sync_undoable` (UTF-8: a Python bug,
    docs/notes/bugs.md); `scan` itself: os.walk enters junctions and checks only symbolic links (`pathpy::islink`,
    `entry_is_dir`: the listing's attributes, a link looked through), `sorted(set(files) | set(tk_files))` keeps
    one of two Paths equal but for case (`collection::path_union`), paths sorted through `str.lower`; Ctrl-C, and
    in a job Ctrl-Break, through SetConsoleCtrlHandler (workers.rs, host.rs), as jobs.child_signals has it.
  - Gate (Windows CI, tests.yml): `dsp/check_windows_paths.py` (pathpy's rules on a real folder tree with a
    junction, symbolic links, case and missing parts against the runner's Python: `nt_rules_dump` with NT_REAL=1),
    then pytest again with `DJTA_TEST_PYTHON` (tests/conftest.py's `cli()`) set to a Python that isn't there, so any
    hand-off fails its test. tests.yml's `workflow_dispatch` takes `os` for a Windows-only run.
  - Tests: library `nt_realpath_like_python`, `nt_rules_like_python_3_11_17`, `path_union_as_windows_paths`,
    `sync_record_read_as_utf8`, localtime `utc_fields`. `cargo test --release`: app 45, library 52.
  - Mac: every group that doesn't decode audio, plus the web groups, 14292 of 14323 at NATIVE_JOBS=6 in 17 min; the
    31 were "Traktor is running" seen for a moment by Rust's pgrep in names, edit and sync, which on a rerun gave
    52 of 52, 87 of 87 and 77 of 77. pytest 541 passed, 7 skipped.
  - Mac audio groups (after the above): keys 45, cuetrain 65, colortrain 86, scan 55, analyze 45, mix 40, mixsep 27,
    rbmix 47, gtrain 1082: 1492 of 1492 identical. Two masks added to dsp/check_native.py's `_norm_case`, both
    clocks: scan's `this_run.minutes` (0.0 or 0.1 by which side is quicker) and the `trained_at` that `colors
    review` prints (a cached Python side trained earlier).
  - **Windows CI** (tests.yml, `workflow_dispatch` on windows-latest, a throwaway branch per run): seven runs.
    - Building on the runner, all Git Bash's doing or the toolchain's: its `/usr/bin/link` (coreutils) came before
      MSVC's `link.exe` (app-build.sh names the linker, tests.yml puts it in `$GITHUB_ENV` for the later cargo
      steps); its `perl` lacks the modules the vendored OpenSSL's Configure needs (`OPENSSL_SRC_PERL`, Strawberry
      Perl); its `unzip` stops `*` at `/`, so `*/include/*` took only the empty folder (the FFmpeg headers come out
      through the .venv's Python `zipfile`, and a missing `version.h` now stops with the folder's listing); the
      import library made from dumpbin's export list lacked every `TF_` function (the tensorflow-intel wheel ships
      `_pywrap_tensorflow_internal.lib`, now copied as `tensorflow.lib`); Rust 1.100 builds into
      `target/<profile>/build/<pkg>/<hash>/out`, one folder deeper, and ort-sys rc.11's `copy-dylibs` then copied into
      a folder that isn't there.
    - ort's `copy-dylibs` is off (crates/demucs): on macOS and Linux ONNX Runtime is linked statically and it
      copied nothing; on Windows it copied `DirectML.dll`, which ort's prebuilt links for its DirectML provider. We
      run on the CPU only, so crates/app/build.rs delay-loads DirectML.dll, d3d12.dll, dxgi.dll and dxcore.dll (as
      ONNX Runtime's own DirectML builds do): the binary starts without DirectML.dll beside it and nothing more
      ships. app-build.sh fails a Windows build where `dumpbin -dependents` still lists DirectML.dll as loaded at
      start (a runner's System32 has one, so the tests alone wouldn't tell). Moving to ort rc.14+ (the first that
      knows the new layout) means ONNX Runtime 1.31 instead of 1.23.2, with the demucs gate rerun.
    - The binary needs `python311.dll` to start on Windows: tensorflow-intel's `.pyd`, which it links for the TF C
      API, imports it. `app-build.sh env` puts Python's own folder on PATH (and the build's `test` run does too).
      For the installers (15-5) that DLL ships beside the TF library. A test that sees 0xC0000135 says it's a DLL.
    - The tests run the Python module built from the checkout (`maturin develop` in tests.yml, every system, and
      `uv run --no-sync` so uv doesn't put the published wheel back): the branch's Python calls what the branch
      added to it (`ml_*`, `MlModel`, `collection_*`).
    - Port bugs found: (1) the Mixes tab's path rules were POSIX on every system (check.rs's keys and stems,
      summary.rs's and mix.rs's names, mix.rs's keys; `nfc_key` and `library_keys` left a Windows key as given):
      `mixtools::path_key` / `path_name` are `str(Path(p))` / `Path(p).name` of this system (posix_str as before
      elsewhere, pathpy's Windows rules on Windows), and `rec_name` no longer leaves a Windows path to Python;
      (2) `std::fs::canonicalize` gives `\\?\C:\…` on Windows, which Python's `resolve()` never shows: a backup's
      `source` (rbwrite.rs: each side then saw only its own backups), the analysis cache key of a file
      (media.rs `resolve_lax`, so the two sides' caches didn't meet), log folders, the project and data folders.
      `pathpy::canonical` is pathlib's resolve on Windows, std's canonicalize elsewhere, for all six; test
      `canonical_as_python_resolves` (run in the Windows path-rules step); (3) a Python child's exit code was cut
      to `u8` on Windows (main.rs `exec`: 0xC0000005 came out as 5); (4) not Windows's own: `tempo status` and the
      page's `/api/libraries` read the data folder for `at-*` views with `read_dir(...)?`, so before the folder
      exists (a fresh install's first page load) the page answered 400 FileNotFoundError where Python's
      `HOME.glob` finds nothing; the launcher check found it (test `test_tempo_status_before_the_data_folder_exists`).
    - Tests that assumed POSIX or one machine: `?` and `nul` as names (Windows refuses both), expected keys
      written `/a.mp3` where both sides give `str(Path)` (`\a.mp3`), `rsplit("/")` on a path; two compare doubles
      exactly where only the Mac's libraries make them (grids.rs's Butterworth constants are the Mac scipy's, and
      Rust's `exp` is the C runtime's while scipy's expit is its own build's: exact on macOS, 1e-12 / 1e-15
      elsewhere); two depended on the clock (test_store's tag edit gave keys with `int(st_mtime)` of two different
      seconds; test_model_switches rewrote a `.joblib` within one tick of Windows' ~16 ms file clock, so `ml.saved`
      saw it as not newer than its export); test_scanloop_rust deleted a folder whose collection.db 3.11's sqlite3
      still held (a connection sits in a cycle with its statement cache until the collector runs).
    - **The path sweep** (after run 10): the page's, the scan's and the sync's own path rules were POSIX on every
      system, as the Mixes tab's were. Now this system's, through `pathpy::WIN`, so macOS and Linux are unchanged:
      `write::path_name` is pathlib's `Path.name` (on Windows "\\" ends a name and a drive is never one; "." parts
      left out on every system), and webread.rs's `path_name`, clips.rs, genretrain.rs, colors.rs and bundle.rs's
      names go through it; new `pathpy::basename` (`os.path.basename`, plans.rs's and tracks.rs's too) and
      `pathpy::is_relative_to` (3.11's, through `str.lower` on Windows: rbsync.rs `in_sampler`, plans.rs
      `sorted_out`, which the Rust CLI calls on Windows too); main.rs `py_path` / `pure_path` (45 callers) are
      `str(Path(p).expanduser())` of this system, and `home()`, the library note and the tempo state join through
      `sub_path`; `path_str` / `name` / `sync_conflict` / `under` with this system's flavour in webread.rs
      (`lexicon_missing`, `traktor_side`), scanhost.rs, genretrain.rs (its `.m3u` lines through `ntpath.isabs`),
      native.rs, edit.rs, keys.rs and names.rs; sorted Paths through `collection::sort_paths` (webread.rs, the saved
      samples on both apps); Rekordbox's sampler folder is `Path.home() / "Music/rekordbox/Sampler"` of this system,
      its copies joined with "\\", `Path(new).as_posix()` reads a Windows path, the relinked file's name is
      ntpath's `basename`; `mixes`' logs folders take pathlib's Windows `expanduser`; the "looked in" folders of the
      Setup tab are joined with "\\". Left as they are: URLs, zip member names, NML's `/:` folders, rbwrite.rs's
      `posix_path` (pyrekordbox's own forward slashes), mimetypes' `posixpath.splitext` (Python's own on Windows
      too). Test `name_rules_like_python` (against 3.11's ntpath, posixpath and the Pure paths; run in the
      Windows path-rules step too, where `write::path_name` takes the Windows rules). Checked here with `cargo
      check --target x86_64-pc-windows-gnu` (app, track_analyzer_dsp, library's tests).
    - Left for the gap rows: `tempo native` with a view whose collection moved was a `gap(` (Python looks for the
      folder), which the no-Python run reports as a failed hand-off; ported in 15-4d.
    - Result (run 10): Tests 495 passed, 54 skipped; the path rules and `canonical_as_python_resolves` pass; Tests
      without Python 494 passed, the one failure the `tempo native` gap above; the launcher opens the page from
      `target\release\dj-track-analyzer.exe`. The launcher steps now run after a failed test step (`!cancelled()`:
      they need only the build) and, when the page doesn't answer, print its last answer and who holds the port.
    - Result (run 11, the path sweep): Tests 495 passed, 54 skipped; the path-rules step's `canonical_as_python_resolves`
      and `name_rules_like_python` pass with the Windows rules; Tests without Python 494 passed, the one failure
      again `test_switch_back_after_the_collection_moved` (the `tempo native` gap, ported in 15-4d); the launcher
      opens the page. The sweep changed nothing else on Windows.
- **Stage 15-4d: class C, the real rows that don't analyse (December 2026).** Two sessions. 14 `gap(` sites remain:
  8 build rows (a build without the decoder or TF: native.rs, grids.rs, scanhost.rs, genretrain.rs ×3, cues.rs ×2;
  for 15-9) and 6 real ones left for 15-4e/f: `colors apply/explain/train` with tracks to analyse or the deep
  pass to run (colorapply.rs ×2, colortrain.rs ×2, colorexplain.rs: `deep_features`/`extract_deep` on
  crates/analysis's pipeline, and `colors apply`'s scan), and `tempo scan` / `refresh` and `tempo --lexicon load` /
  `native` (native.rs `tempo`: Rubber Band and the analysis per view; Lexicon's Local API).
  - **Ported:**
    - A tempo view whose collection moved (tk.rs `tempo_view_in`, native.rs `view_collection`): the view found
      through the collection chosen on the Setup tab when the view's folder is in it, as Python looks.
    - Saved samples the database doesn't know (saved before the list existed): both apps' `sync` samples steps open
      through `webread::saved_db` (web._saved_db, read by their RIFF INFO comment); the pre-check is gone.
    - `set --arc mine` with Rekordbox: `set_learned` reads Rekordbox's History (`rekordbox.histories()`).
    - hype / stats / export with a tempo view loaded and no `--native` (cli.pick_library): main.rs `library_note`
      gives Python's note and the BPM; `native::use_view` makes the view's database at once (as `tempo.view_db`
      does), and from then `db()`, the default spreadsheet and hype's cache (`colors::Cache::view`, its lengths
      through the view's stretch) are the view's. `db_path()` stays the normal collection.db (Python's NATIVE_DB).
    - Own genres in use (the Setup tab's switch on Both or Mine): `use_my_genres` is analysis.use_my_genres (the
      bundle loaded, and a broken one raising, whenever the setting is a switch value or unset, as
      my_genres_mode does); new `known_genres` (traktor.known_genres: the DJ genres, then your trained ones while in
      use) for the Smartlists of `traktor`, `sync`'s genres step (both apps) and the tempo view (`tempo nml/load`);
      the smartlist folder's universe stays dj_rules, as Python's. Python's known_genres is a set, so for two names
      equal but for case its pick follows the string hash; here the DJ genre wins. The tempo view's lookup is
      `py_lower` now (it was `to_lowercase`).
    - Traktor's or Rekordbox's state unclear (pgrep failing, a container): Traktor asks in a terminal on stdin
      ("… Is Traktor closed? [y/N]" on stderr, `strip().lower()` in y/yes, a yes holding for the run through a flag
      `closed_confirmed` reads), else ConfirmClosed; Rekordbox never asks (rekordbox.check_closed). In the CLI
      ConfirmClosed prints its message and exits 1 (fail.rs reads the `CONFIRM` prefix as a SystemExit).
    - `regenre`'s cache lookup recovers a moved key through the audio's length (`tags::audio_length`), which
      was an error reading "the audio's length: Python's", not a gap: the gap15d gate found it.
  - **Order fixed with the hand-offs gone:** `hype --traktor` scored after Traktor's checks (they ran first so a
    hand-off came before any output); now Python's order, scored first and then write_hype's checks, so the
    terminal question comes after "Hype scored". `rbsync::precheck` (hype and the tempo view's load and unload
    with Rekordbox) is gone: it turned any non-SystemExit error, ConfirmClosed among them, into a ValueError.
  - **Python bug, fixed in Rust only** (docs/notes/bugs.md): an answer to "Is Traktor closed?" that isn't UTF-8
    raised UnicodeDecodeError; it's a no. Test: tk.rs `closed_answer_like_python`.
  - Gate: groups `gap15d` (92 cases: the moved view, unknown samples, view-loaded hype/stats/export, own genres on
    Both / Mine / too few, Traktor's state unclear with and without a terminal) and `rbgap15d` (25 commands:
    `set --arc mine`, samples, own genres, Rekordbox's ConfirmClosed for sync, hype and the tempo view). A case's
    env can carry `TTY`: stdin is then a pseudo-terminal with that text typed ahead. 92 of 92 and 1085 of 1085.
    sync, crates, rbtraktor identical, tempo 54 of 55 (`tempo status`'s minute). The other session's full
    non-audio run before the own-genre code: 15411 of 15428, flakes but sync case 4, which came from a binary built
    mid-edit (77 of 77 on the rerun). Tests: `cargo test --release -p app` 47; pytest 542 passed, 7 skipped.
- **Stage 15-4e: the colours' deep pass and scan (December 2026).** The 6 real colour rows are gone; 12 `gap(` sites
  remain: 11 build rows (the 8 before, and `colors apply` / `train` / the deep pass in a build without TF) and
  native.rs `tempo` (15-4f).
  - **crates/analysis pipeline.rs:** `run_heads` (mood_patches + run_moods, run_instruments, run_extras: a head
    failing on a track logged and left out) shared by analyze's style step and the new `deep_features`
    (analysis.deep_features after its cache lookup: load_audio, pooled_effnet, cache_put through a callback, the heads,
    the short-term loudness for the energy arc, run_maest only when asked, maest_model() asked for when it runs).
  - **crates/app:** analyze.rs `Deeper` and `deep_job` (colors._deep_one in a worker, DJTA_WORKER=deep: the models
    loaded once per process, deep_missing from the heads that process loaded, deep_put keeping the cached MAEST
    when it isn't rerun, run_maest's failure line). colordeep.rs `extract_deep` (a child of colors.rs): the
    instrument line, the tracks that exist and lack something, "Deep listening pass: N tracks, W workers. …", every
    tenth "  [n/N  ~T left]", Ctrl-C as KeyboardInterrupt, Ctrl-C back to Python's after it
    (`workers::release_ctrl_c`). Callers: `colors train` (after the "N coloured tracks" line, over every scanned
    track), `explain` and `apply` (the uncoloured tracks, after the scan). `colors train` decodes a track without a
    cached embedding (`Embedder`) and skips with Python's "  skip <name>: <error>" (a file gone: a cache miss, then
    the decoder's "No such file: <path>"); its progress counts the skipped tracks, as enumerate(pairs) does, and `labels`
    keeps them. `colors apply`'s scan analyses (the scan's pool), and now passes `--workers` (Rust ignored it: the
    scan always took the default).
  - **Order:** the `Library:` note now comes before the deep pass in train and explain (Python's: before anything).
  - Gate: group `coldeep` (real models, the colortrain setup: a copy gone, embeddings and deep rows missing in
    every way deep_missing checks, workers 1 and 2, apply's scan analysing 2 new tracks twice; its own HOME, so
    Rekordbox's real library stays out of the scan): 82 of 82 identical, cache.db's emb and deep rows bit for bit
    (Python's TensorFlow and TF C agree). The gate now streams every step (a line per case and side, each command's
    stderr as it comes, a heartbeat every 30 s) and takes NATIVE_UPTO=k (each group's first k cases: a smoke run).
    Run it with .venv/bin/python: `uv run` put the dsp release wheel back over the local build (rebuilt).
    Tests: `cargo test --release -p app` 47.
- **Stage 15-4f: the tempo view's scan and refresh, Lexicon (December 2026).** native.rs `tempo` has no gap left; 12
  `gap(` sites remain, all build rows (15-9): the 11 before and tempscan.rs's pool in a build without TF.
  - **tempscan.rs** (new, a child of native.rs): `tempo scan` (tempo.scan: the style models and Rubber Band checked
    first, the source BPMs from Traktor's info (scanhost.rs `traktor_info`, hand BPMs included), then the row's
    traktor_bpm or bpm; rows gone from the normal scan dropped, a touched file with the same BPM and a cached analysis
    recovered, a BPM change forgotten in the view's cache, the view's cache pruned, the tempo-change line, longest
    first on `--workers` (default min(5, cpus/2)), each row's view genres, Traktor's BPM/key/colour, save_row and
    source_bpm, the progress line; Ctrl-C keeps what's done; then refresh and the answer) and `tempo refresh`
    (colors.rs `refresh_view`, already there for `colors train`).
  - **analyze.rs:** `analyze_view` (tempo._scan_one's analyze_file: the view's cache.db and version, `tempo=(src,
    bpm)`, `own_bpm`, genre_bpm = the view's), the `stretch` hook on webmedia.rs's Rubber Band runner (`rb_run`, now
    shared: R3 for the player, R2 `-2 -c 6 --centre-focus` for the analysis, waited for without polling). Workers:
    DJTA_WORKER=tempo (`tempo_job`: the row and its source_bpm, or `fatal` when Rubber Band can't run). scanhost.rs's
    job split into `analysed` / `job_row`, shared with `scan`. colors.rs: `view_genres` (out of `refresh_view`),
    `view_version`, `view_stretch`, Cache `prune` / `forget`.
  - **lexicon.rs** (new, a child of native.rs): `_call` on a plain HTTP/1.1 connection to localhost:48624 as urllib
    makes it (2xx JSON, {} for an empty body; errorCode 2 retried 19 times after 0.25 s × n; other answers "Lexicon API
    M P: <message or HTTP Error n: reason> (code c)"; connecting "<urlopen error [Errno n] …>", after that the plain
    error), `tracks` (pages until total), `backup` (rusqlite's backup API, now the `backup` feature, on a read-only
    connection; integrity check, 10 kept by stamp), `load` / `unload` on crates/library's lexicon.rs, and
    `load_with` / `unload_with` (tempo.load_with_lexicon / unload_with_lexicon). native.rs's four load/unload bodies
    return their stats now (`load_any`, `tempo_switch`: main prints, says "nothing to change", adds Lexicon's note).
  - **Python bugs, fixed in Rust only** (docs/notes/bugs.md): with one worker, a file whose tags and Traktor BPM both
    changed got its old tempo's analysis back (the key recovery used the view's previous ratio; the job carries this
    run's); no BPM anywhere made the tempo-change line raise ValueError. Tests: tempscan.rs
    `recovery_ratio_is_this_runs_stretch`, `tempo_line_like_python_and_without_tracks`.
  - Gate: groups `tscan` (real models and Rubber Band on 4 copies in a Traktor collection of their own: the 145 view
    on 1 worker, nothing new, a Traktor BPM changed and a file touched on 2 workers, refresh, report, a row gone and a
    file deleted, the 150 view refreshed before it exists and scanned with --rescan, the style models missing; the
    views' databases and caches compared, emb and deep rows bit for bit): 49 of 49. `lexicon` (a stand-in Local API on
    48624 in the gate, its two sides one after the other; every request logged in the side's folder and compared, the
    backups by their rows, both state files): 65 of 65. Tests: `cargo test --release -p app` 49.
  - Mac, after 15-4f: every group that doesn't decode audio, plus the web groups (39), every Python side re-run,
    15537 of 15564 at NATIVE_JOBS=6 in 17 min; cues' suggest 18 of 18, loop parts 4 of 4. The 27: `hold`'s
    `since` minute (collection) and "Traktor/Rekordbox is running" in sync, rbset and colapply. The second came from
    the gate, not pgrep: `_pgrep()` rewrote the shared fake pgrep in place before every command, and a group running
    beside it could run it while empty (exit 0, "running"), the flakes of 15-4a..c too. dsp/check_native.py: the fake
    written once and swapped in whole, `hold`'s `since` masked. Rerun: collection, sync, rbset, colapply 2291 of 2291.
- **Stage 15-5a: TensorFlow opened at run time (December 2026).** Nothing links libtensorflow any more: the binary and
  the py module start without it, and only loading a model needs it.
  - **crates/nets:** the 27 C functions are a table of pointers looked up by name (`libloading` 0.8, already in the
    lock for `ort`) in the file `nets::load(path)` opens, once per process and never closed; build.rs and
    `LIBTENSORFLOW` are gone. `LIBRARY` names the file per system (the pinned wheels': `libtensorflow_cc.2.dylib`,
    `libtensorflow_cc.so.2`, tensorflow-intel's `_pywrap_tensorflow_internal.pyd`), `venv_library(venv)` finds it
    in a virtual environment, `loaded()` says which one is open. `version()` and `Session::from_graph_def` give
    `Error::NotLoaded` before a load. Unix: `RTLD_LAZY | RTLD_GLOBAL`, as a linked library is loaded: with
    RTLD_LOCAL, Python TF imported after it (test_nets.py) failed on macOS (`_pywrap_tfe.so`: a weak-def xla
    symbol not found). Windows: `LOAD_WITH_ALTERED_SEARCH_PATH` (the .pyd's folder first, then PATH for
    python311.dll, which the binary no longer needs to start). macOS: the wheel's dylib has `@loader_path/` in its
    rpath, so libtensorflow_framework.2.dylib beside it loads by itself.
  - **Where it is looked for:** the binary (analyze.rs `tensorflow()`, before the version check of `session()`):
    `TRACK_ANALYZER_TENSORFLOW` (the file), else the checkout's .venv wheel (the same `CARGO_MANIFEST_DIR` path as
    `hand_off`, gone in 15-9); 15-5b adds the data folder's download. The py module: `TRACK_ANALYZER_TENSORFLOW`,
    else the installed `tensorflow` package's folder (`importlib.util.find_spec`, not imported), the file Python TF
    loads too. Not there: "RuntimeError: TensorFlow's library <path>: no such file" (or "...isn't there: none in
    <venv>"), exit 1, at the first model; the version mismatch now says "is loaded", not "is built in".
  - scripts/dsp-rust-mac.sh and app-build.sh: no `target/tf-2.15` links, no TF rpath (binary and module), no
    Windows `tensorflow.lib`; `otool -L` of both shows no libtensorflow.
  - Checks: `cargo test -p nets` 3, `-p audio`, `-p analysis --features core` 9, `-p app --features tf` 49;
    tests/test_nets.py 10 of 10; `analyze` of a track in a temp HOME and data folder from the .venv's TF (8.5 s)
    and with `TRACK_ANALYZER_TENSORFLOW` pointing nowhere (the message, exit 1). Linux and Windows: not run here;
    they come with 15-5d's CI.
  - Gate: every group that loads the models, Python sides re-run, NATIVE_JOBS=6: coldeep 82, scan 55, tscan 49,
    analyze 45, mix 40, mixsep 27, rbmix 47: 345 of 345 identical in 9 min (emb and deep rows bit for bit).
- **Stage 15-5b: TensorFlow downloaded (December 2026).** `setup` (the Setup tab's "Download the models") fetches
  this system's TensorFlow when none is found, from its original source (Decisions): nothing to upload.
  - **library::model_files:** `TF_VERSION`, `TF_FOLDER` (`tensorflow-2.15.0`), `TfSource` (URL, sha256, size, zip or
    tar.gz, the files taken out: path in the download → name; the first is the library), `TF_MACOS_ARM64` (the
    tensorflow-macos wheel from PyPI: the two dylibs and LICENSE), `TF_LINUX_X64` and `TF_WINDOWS_X64` (Google's
    `libtensorflow-cpu-*-2.15.0` builds: `libtensorflow.so.2` + framework under their sonames, `tensorflow.dll`, both
    with LICENSE and THIRD_PARTY_TF_C_LICENSES), `tf_source()` (this system's; none on Intel Macs until 15-5d),
    `tf_library(models)`.
  - **crates/app tflib.rs:** `find()` (`TRACK_ANALYZER_TENSORFLOW`, then `<data>/models/tensorflow-2.15.0/`, then the
    checkout's .venv unless `TRACK_ANALYZER_NO_VENV=1`, which stands for an install without one), `found()` (the
    Setup tab's "models ready" now needs one too), `missing()` ("TensorFlow 2.15.0 isn't downloaded yet: run
    “Download the models” in the page's Setup tab (or `dj-track-analyzer setup`)", exit 1 at the first model),
    `ensure()` for `setup`: curl as the models (resuming a `.part`), the sha256 checked (a wrong file deleted), the
    files unpacked into `tensorflow-2.15.0.part/`, renamed once all are out, the download deleted. A checkout finds
    the .venv's, so `setup` says nothing more there (the appcmds gate's output is unchanged). Unpacking: zipread's new
    `extract_to` streams an entry to disk (CRC and size checked; a 570 MB library is never held whole) and a small
    tar.gz reader on flate2 (ustar, GNU long names; symlinks skipped). No new crates. analyze.rs `tensorflow()` uses
    `find()`.
  - **Probe (Linux container, 4 tracks):** `analyze` with the wheel's `libtensorflow_cc.so.2` and with Google's
    `libtensorflow.so.2`: emb and deep rows identical, the JSON only differing in `analysis_seconds`/`analysed_at`.
    The first Linux run of 15-5a's dlopen too. Google's Windows `tensorflow.dll` imports MSVCP140, VCRUNTIME140 and
    VCRUNTIME140_1 (read from its PE imports); the wheel ships no DLLs: 15-5d.
  - Checks: `cargo test -p app tflib zipread` (the tar.gz reader, extract_to with a bad CRC) and the ignored
    `real_downloads_unpack` (`TF_ARCHIVES=<folder>`: all three real downloads, their sha256 and every file; 0.6-1.2 s
    each; Linux's libraries byte for byte what `tar` gives). macOS end to end with `TRACK_ANALYZER_NO_VENV=1`: `setup
    --no-maest` in a temp data folder downloaded and unpacked in 25 s (the dylibs byte for byte the .venv's), `analyze`
    ran from them, a second `setup` was quiet; models there but no TF: the message, exit 1.
  - Gate (Python sides from the cache, NATIVE_JOBS=6): scan 55, analyze 45, appcmds 90, webread 87, webjobs 58: 335
    of 335 identical in 5 min. Linux and Windows downloads: unpacked here; loaded with 15-5d's CI (Windows' build
    checked against tensorflow-intel's there).
- **Stage 15-5c: FFmpeg beside the binary (December 2026).** The binary loads FFmpeg from its own folder: the release
  zip's `bin/<system>/`, or a checkout's `target/release/`. It no longer takes it from the .venv's PyAV.
  - **Builds:** the FFmpeg files are PyAV 18.1.0's, copied unchanged (19 dylibs on macOS, 33 .so on Linux, 25 DLLs on
    Windows, with what FFmpeg links); the bits the gates ran on. dsp-rust-mac.sh `build_app`: the binary's
    `/DLC/av/.dylibs/<name>` (or a pre-15-5c build's .venv path) becomes `@rpath/<name>`, rpath `@executable_path`,
    re-signed ad hoc; the dylibs keep their own `@loader_path` and signatures. app-build.sh: Linux rpath `$ORIGIN`
    (was the .venv's `av.libs`), Windows the DLLs in the exe's folder; `env` no longer lists `av.libs`. A changed
    library is replaced through a rename (a running binary keeps its copy; Windows can rename a loaded DLL).
    `target/app-dist/` = the binary and its libraries: app.yml's artifact, so release.yml's `bin/<system>/` gets them.
    cargo's test binaries in `deps/` still use the library path the scripts set. The Python module keeps the
    .venv's (gone in 15-9).
  - **Launchers:** the `av` folders are off `DYLD_LIBRARY_PATH`/`LD_LIBRARY_PATH`/`PATH`. dyld looks there first by
    file name, so they would win over the copies. The tensorflow entries stay until 15-5d. The .bat is 1769 bytes.
  - **Licence** (Decisions): FFmpeg LGPL-3.0-or-later with x264/x265 GPL-2.0-or-later, so GPL-3.0 together, which
    the AGPL allows. Linux adds GnuTLS, Nettle, GMP, libunistring, ALSA, oneVPL, libxcb, libXau and libdrm; Windows
    adds oneVPL, GCC's runtime, winpthreads, libiconv and zlib (read from the wheels). `licenses/ffmpeg/README.md`
    lists every library with its version, licence and source archive (pyav-ffmpeg's recipe at `cf545d99347e`: its
    `8.1.2-1` release has since been deleted). FFmpeg's COPYING.LGPLv3 and COPYING.GPLv3 and the permissive
    libraries' own licence files sit beside it. THIRD-PARTY.md has a new section, and PyAV's FFmpeg is corrected
    there to LGPL-3.0-or-later.
  - Checks (macOS): `otool -L` shows only `@rpath/libav*`. A copy of `target/app-dist/` in a temp folder loads all 18
    FFmpeg libraries it uses from there (`DYLD_PRINT_LIBRARIES`; libavdevice is shipped but not loaded); the binary
    alone stops with dyld's "Library not loaded" (134). tests/test_update.py: the launchers keep the av folders off
    the path. The binary-driven pytest files: 78 passed, 2 skipped.
  - Gate (no library path, Python sides from the cache, NATIVE_JOBS=6): keys 45, cues 75 (suggest 18, loop parts 4),
    scan 55, analyze 45, mixsep 27, webmedia 120: 389 of 389 identical in 5 min. Linux and Windows run first on
    CI (15-5d), as does the zip's layout.
- **Stage 15-5d: the app with no .venv (December 2026).** app-build.sh, app.yml and tests.yml no longer need uv or a
  .venv; the launchers run the binary with no library path at all.
  - **Builds:** app-build.sh downloads PyAV 18.1.0's pinned wheel for this system (sha256 checked, and checked to be
    still the one uv.lock pins) into `target/pyav-18.1.0/<os>/`, and copies FFmpeg from there; macOS's 19 dylibs are
    byte for byte the .venv's. dsp-rust-mac.sh `app` takes them through `AV_DYLIBS`. Its `env` mode and the
    tensorflow and av entries of tests.yml's PATH are gone. Windows: Visual Studio's VC++ 2015-2022 runtime
    (`msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`, from `$VCToolsRedistDir`) goes into `target/app-dist/`
    (Decisions). `crates/nets` loads those three from the exe's folder first, by full path, so a different copy
    already loaded under the same name can't win; for tensorflow-intel's `.pyd` (a checkout's .venv) it also loads
    the venv's `python311.dll` from `pyvenv.cfg`'s `home`. The `-q` of the scripts' cargo and maturin calls is gone
    (their logs stayed empty for minutes).
  - **Launchers:** the tensorflow entries of `DYLD_LIBRARY_PATH`/`LD_LIBRARY_PATH`/`PATH` are gone (the binary finds
    TF in the data folder, else the .venv). The .command stops on an Intel Mac with a message pointing at 1.5
    (Decisions: Intel Macs stay on 1.x). The .bat is 1688 bytes.
  - **`scripts/tf-check.sh`** (app.yml, after the artifact upload, on `target/app-dist/`): a fresh data folder, no
    .venv (`TRACK_ANALYZER_NO_VENV=1`), no Python to hand a command to; three synthetic 60 s tracks made with Python's
    standard library; `setup --no-maest` downloads the models and this system's TF, then `analyze` on each. With
    `wheel` on Linux and Windows the same tracks again with the pinned tensorflow wheel's library (the gates' TF:
    `libtensorflow_cc.so.2` on Linux; tensorflow-intel's `.pyd` in a fake venv with the runner's Python 3.11 on
    Windows): the analyze JSON but its timings and the cache's emb and deep rows must be identical, or the job fails
    (then Windows switches to the `.pyd` with the embeddable python311.dll). macOS's download is the wheel already.
  - **Fixed in Rust only:** a stalled download (essentia.upf.edu sent nothing for minutes) hung `setup` for good:
    curl now gets `--speed-limit 1024 --speed-time 30`, so a stall is a timeout `--retry` repeats (bugs.md; the
    smalls gate's Python side gets the same flags).
  - Checks (macOS): tf-check.sh on `target/app-dist/`: TF 2.15.0 downloaded (209 MB), analyze 7, 1 and 2 s, 124 and
    140 BPM read as such, 3 emb and 3 deep rows, no hand-off. Gate with `TRACK_ANALYZER_NO_VENV=1` and the downloaded
    TF (Python sides from the cache, NATIVE_JOBS=6): smalls 429 of 429; keys 45, cues 75, scan 55, analyze 45,
    mixsep 27, webmedia 120, suggest 18 of 18; loop parts 3 of 4 (1700 of 1728 per-beat values) with mixsep's
    Demucs on CoreML's GPU at the same time, 4 of 4 (1728 of 1728) with the cues group alone: CoreML's GPU results
    can change under load (15-5c's same run was 4 of 4). Open: Demucs on the CPU when results must repeat
    exactly. tests/test_update.py 35 passed.
  - CI (app.yml, the first runs on Linux and Windows): tf-check.sh 5 of 5 identical on both, so Google's C builds
    give the wheels' results (Linux `libtensorflow_cc.so.2` of the tensorflow wheel; Windows tensorflow.dll against
    tensorflow-intel's `.pyd` with python311.dll: the switch to the `.pyd` isn't needed); the app's unit tests 50 of 50 on all
    three. tests.yml green on Linux and
    Windows. The first runs found: app-build.sh's library copy stopped silently under dash's `set -e` on a fresh
    checkout (the `mv` of an old copy that isn't there); the mix check queried a collection.db with nothing to look
    up (bugs.md); Windows' OS errors worded as Rust's, now as Python's open() words them (`fail::py_errno`: the C
    runtime's `_dosmaperr` and MSVC's texts; `io_type` by it); source locations with `\` on Windows. Open: clips.rs,
    lexicon.rs and webread.rs word errno themselves (POSIX numbers and texts): on Windows through `py_errno` too.
- **Stage 15-6: the shipped files in `resources/` (December 2026).** `git mv` of `src/dj_track_analyzer/web/`,
  `dj_genres.json` and the starters' `colors.json`, `cues.json`, `keynet.npz` and `keynet.LICENSE` to `resources/`
  (beside `bin/` in the zip, which takes it from `git archive`; beside `target/` in a checkout).
  - **Kept in `src/` until 15-9:** the starters' `.joblib` (check_joblib.py's inputs; make_starter.py still writes
    one there, its JSON to `resources/starter/`). With the JSON in another folder, a `.joblib` newer than it in a
    fresh checkout can no longer be picked first. `groove_genre/` too: a Python package `analysis.py` imports; Rust
    never reads it (ported into `crates/features` and `crates/analysis`), so it goes with `src/`.
  - **Rust:** `host::project()` is the app folder found from the binary (`app_of`: the nearest of the exe's 3 parent
    folders with `resources/dj_genres.json`; `bin/<system>/..` or `target/<profile>/..`), the build's
    `CARGO_MANIFEST_DIR` only as the fallback (test binaries in `deps/`, another `CARGO_TARGET_DIR`). `package()` is
    `resources()`. The default data folder (no `TRACK_ANALYZER_HOME`), `logs/` and the jobs' working folder follow it:
    before, a CI-built binary in the zip pointed at the runner's checkout for all of these (bugs.md). An update now
    also removes files the new version dropped from `resources/` (`appcmds::gone`).
  - **Python:** `analysis.RESOURCES` (`parents[2] / "resources"`): `STARTER_DIR`, `dj_rules()`'s fallback, `web.PAGE`,
    `keycnn.WEIGHTS`; tests, check_native.py's two `!rules` cases, guide_labels.py, convert_keynet.py, the Dockerfile
    (`COPY resources`) and `.ignore` follow.
  - **spec.rs** is edited by hand; its header says so. `scripts/gen_cli_spec.py` writes nothing now: it prints a diff
    against what cli.py's parser gives and exits 1 if they differ (matches today), until 15-9 removes both.
  - Checks: `cargo test --release -p app --features tf` 52 (new: `the_app_folder_is_found_from_the_binary`,
    `files_the_new_version_dropped_are_removed`); pytest 542 passed, 7 skipped
    (test_rekordbox_grids.py read tracks.js beside web.py: now `web.PAGE`'s folder); the release binary copied
    with its dylibs into a temp `bin/macos-arm64/` beside a copy of `resources/`, no `TRACK_ANALYZER_HOME`: the page
    whole (every include filled in), `/api/setup`'s `home` the copy's own `data/`, both starters found.
- **Stage 15-7a: the test map and the harness (December 2026).** docs/RUST-tests.md maps every pytest test to the
  Rust test or gate group that covers it, to where it gets ported (U: a unit test beside the code; I: an integration
  test in `crates/app/tests/`), or drops it with the reason (mostly the "Rust equals Python" proofs of a port, whose
  outputs 15-8's goldens keep; a bug case inside one is still ported). The rest of 15-7 is split by that map (b-f).
  - **Harness** (`crates/app/tests/common/`, conftest.py ported): a temp folder per test with `home/`, `data/` and
    `music/`; the made-up library (three tracks with accents and Japanese names plus Traktor's recording, as FLAC
    from a small writer of uncompressed VERBATIM frames, no PyAV), collection.nml and Settings.tsi as conftest
    writes them; `Lib::cli`/`run` start the binary (`CARGO_BIN_EXE_…`) with that HOME, `TRACK_ANALYZER_HOME` and
    `TRACK_ANALYZER_PYTHON` at a path that isn't there (a hand-off fails the test); `Lib::web` serves the page on a
    free port, with a small HTTP client; `FakeTraktor` (a link to `sleep` named "Traktor Pro 4"; ping.exe on
    Windows) under a lock no other test of the binary holds meanwhile; tags read and written with `crates/tags`.
  - **The `stand-in` feature** (test-only, `stand-in = ["tf"]`): with DJTA_STAND_IN naming a JSON file {file name:
    [genres, colour]}, `scanhost::analysed` and `analyze` return fake_analysis's result and `models_present()` is
    true (native.rs `stand_in`). Release builds (`--features tf`) have none of it. Each test file is a `[[test]]`
    with `required-features = ["stand-in"]`: `FFMPEG_DIR=$PWD/target/ffmpeg-8.1 cargo test --release -p app
    --features tf,stand-in`. That build replaces `target/release/dj-track-analyzer` without the install-name fix of
    `scripts/dsp-rust-mac.sh app` (the harness sets DYLD_LIBRARY_PATH to the binary's folder); run the script
    again before pytest.
  - **Ported:** test_traktor_write.py (5 + the Windows-only unplugged drive), test_names.py, and five CLI cases
    (`tests/cli.rs`). first_scan_scores_hype checks the scorer's "(hype not scored: …)" line (three tracks are under
    its 20) where pytest counted calls of a stand-in; genres_only_in_traktor sets the hand genre as `set_manual`
    does (`edit --genre` also holds it). Python's injected KeyboardInterrupt (scan_stops_on_ctrl_c_as_python) moves to
    part d, as a real Ctrl-C into a scan of slow stand-ins beside the Stop button's test.
  - **Bug found (Rust only):** the Tracks tab answered 500 ("no such table: genre_keep") and a second scan would stop
    on a library only the binary had scanned: the hold tables were read on a plain connection where Python's
    `_hold_db` makes them first. `webread` and `scanhost` read them through `hold_db()` now (bugs.md).

- **Stage 15-7b1: Rekordbox's master.db in the tests (December 2026).** `tests/common/rekordbox.rs` builds
  conftest.make_master_db's database: an empty file opened with `library::rekordbox::open` (Rekordbox's key), the
  tables from `tests/fixtures/master-schema.sql` (pyrekordbox 0.5.0's models dumped once with SQLAlchemy, every column
  nullable but the key), and rows filled as pyrekordbox's models fill them (dates, rb_* zero). `Lib::choose_rekordbox`
  picks the app and the database as the Setup tab does; `FakeTraktor::rekordbox` is a running "rekordbox" for the
  refusals. Ported: test_rekordbox.py (one page test for the app switch, the database check and the Setup counts;
  the plain-rows cases as unit tests beside the code: `rb_from` split out of native.rs `rb_source` and
  `rb_meta_of` out of webread.rs `rb_meta` so rows can be given) and test_rekordbox_write.py (10 tests). rekordbox.cues
  dropped: nothing calls it. `hype --traktor` scores 20 tracks or none, so the undo chains write hype with `edit
  --hype`. No Python bug found on the way. Left for b2: test_rekordbox_cues.py, _grids.py (an ANLZ writer), _sets.py.
- **Stage 15-7b2: Rekordbox's cues, grids and sets in the tests (December 2026).** `tests/common/rekordbox.rs`
  writes test_rekordbox_grids._dat's ANLZ file (PMAI header + one PQTZ grid, `write_dat`) and points a djmdContent
  row at it (`rb_anlz`: AnalysisDataPath from share/, Length 30; `grid_all` grids every track), since the Rust
  reader finds grids in the real files where pytest stood in for `first_downbeat`. Ported through the CLI and the
  page: test_rekordbox_cues.py (`tests/rekordbox_cues.rs`, 9: `cues.set_plan` is `/api/cues/approve`, `cues.apply`
  is `cues apply`, `restore=True` a `sync --only cues`, `other=True` a `sync --copy --only cues` on a collection.nml
  with hot cues; the grids cache test became "the page sees master.db change", the page reads it on every request;
  `shift_ms` split out of `library::rekordbox::grids_on` for mp3_times_move_one_frame), test_rekordbox_grids.py
  (`tests/rekordbox_grids.rs`, 4: `/api/grid/approve`, `grids apply`, `/api/grid/write`, `/api/grid/undo`,
  `/api/cues/undo`; "approved on another grid" is the .DAT rewritten after approving), test_rekordbox_sets.py
  (`tests/rekordbox_sets.rs`, 6: `set --traktor --name`, `set --remove`, `crates --traktor`, `set --playlist`,
  `tempo load` / `native` on the scanned view with known values written into at-145/collection.db; colours and hype
  edited by hand, as scoring hype needs 20 tracks; the History tests call `history_rows` + `rb_histories` on a
  built master.db, as no command shows play lengths). Test helpers `num`, `qs`, `body` in `tests/common/mod.rs`.
  No Python bug found on the way. Row 15-7's b is done.
- **Stage 15-7c: sync and the writers' bookkeeping in the tests (December 2026).** Ported through the CLI and the
  page: test_sync.py (`tests/sync.rs`, 17: every step of `sync` and `sync --copy` on Traktor and Rekordbox, the one
  undo, samples, moved and added tracks, Traktor's grid and cues into Rekordbox and the other way, `scan --traktor`
  reading both apps), test_backup_names.py (`tests/backups.rs`), test_offset_cache.py (`tests/offsets.rs`: MP3
  frames written by the test, cache.db's audio_offset rows as the evidence of a probe), test_stamp.py
  (`tests/stamp.rs`, through `edit --colour`), test_sync_page.py (`tests/page_sync.rs`: /api/jobs's command lines,
  /api/setup's labels and undo flags), test_view_missing.py (`tests/page_tracks.rs`). Where pytest faked something
  the binary can't be told: hype set in collection.db (3 tracks are too few to score), so a sync's second write is
  the crates step's; the clock not frozen but every second of the next minute's names taken. Unit tests:
  `library::plans::steps_of` (split out of native.rs's sync text) for text_tells_a_step…, `rbwrite::backup` order,
  `write::stamp_key`. No Python bug found on the way. Row 15-7's c is done.
- **Stage 15-7d1: the page's jobs and Setup tab in the tests (December 2026).** d split at a file boundary (d2:
  model_switches, mygenres, update, standalone's page tests). Ported through the page: test_doing.py
  (`tests/page_doing.rs`; the guards as `web.rs` unit tests), test_jobs.py (`tests/page_jobs.rs`),
  test_colour_kept.py (`tests/page_colours.rs`), test_collection_choice.py's page tests and test_tools.py's
  (`tests/page_setup.rs`), scanloop's Ctrl-C and clipdesc's page_job_arguments (`tests/page_jobs.rs`). Where pytest
  monkeypatched, the binary is given something real: a stand-in track that takes seconds (a third element in the
  stand-in's table), a `brew` on the page's PATH whose interpreter is gone (a job that can't start), an
  `osascript`/`zenity` on its PATH that answers or cancels (Browse…). The Stop test now stops a real scan: a scan
  catches its Ctrl-C, saves what it has and exits 0, as Python's did (pytest's stood-in job exited 130). Two Python
  behaviours the port had missed, now in Rust: Windows' below-normal priority for every command but `web`
  (`host::lower_priority`, cli.lower_priority), and the job log reader's Windows mode, where "\r\n" is a line end
  even split across reads (a winget line was shown only as the live meter, then dropped). Split out for unit tests:
  `appcmds::unpack_rubberband`, `webread::installer`. new_labels' cache test dropped (the page keeps no cache of
  those counts); the two real Rubber Band installs on Windows dropped (unpack_rubberband's test checks the download;
  the installers' smoke test, 15b, installs one). No Python bug found on the way.
- **Stage 15-7d2: model switches, your genres, update and the mix page in the tests (December 2026).** Row 15-7's d
  done (d1 + d2). Ported: test_model_switches.py, test_mygenres.py, test_update.py whole and test_standalone.py's
  three page tests (map: docs/RUST-tests.md). Where Python monkeypatched a model or a path, the Rust function now
  takes what Python's did: `bundle::switch_mode` (colours' and cues' copies of analysis.switch_mode, one function now;
  the setting read only where it was), `bundle::hash_of`, `cues::scores` (Both's per-bar mix), `Bundles::predict_with`,
  `colortrain::measured`/`disagreements`, `cuetrain::measured` (the starter's scores from a closure, Python's `Const`),
  `appcmds::install_zip_with`/`undo_at`/`git_update` (the app and backups folders, the file writer),
  `webjobs::releases_with`/`check_at`/`steps_in`/`install_kind_at`/`installed_commit_at`/`git_blocker_at` (the unused
  app_dir() `git_blocker` dropped). Integration tests: `tests/switches.rs`, `tests/mygenres.rs` (made-up embeddings
  written into cache.db with store's own `emb_put`, through a small `common::Sqlite`), `tests/update.rs` (the binary
  on a made-up app with TRACK_ANALYZER_APP and GitHub's answers in TRACK_ANALYZER_RELEASES), `tests/page_mix.rs`.
  Two asserts changed with the destination: traktor.known_genres() is seen as the Setup status's `in_use` (both
  follow my_genres_in_use()), and the pre-switch database is moved over by the binary's `db()` on the native file,
  so the hand-set genre is put back there (pytest read a copy apply_manual leaves alone). The app suite: 192 tests.
  No Python bug found on the way.
- **Stage 15-7e1: the pure units, anlz_splice to jobs_rust (December 2026).** e split at a file boundary (e2:
  mixtools_rs to warnings). Ported as unit tests beside the code, with Python's answers written in: the e rows of
  anlz_splice, collection_choice, collection_rust, colledit_rust, dj_genres, edits_rust, find_library, history_find
  and jobs_rust (map: docs/RUST-tests.md). Where Python monkeypatched, the function takes what Python's did:
  `find::auto_collection_in` and `find_collection_in` (the Documents folders; find_collection still asks for them
  only when nothing chosen answers), `find::newer_collection_with` (the collection found), `webread::label_with`
  (the chosen app's name, the tempo view's state), `native::rules_of` (dj_genres.json's text: crates/analysis can't
  read JSON without `core`, so the genre rules are checked in crates/app on the shipped file). The library's tests
  use an in-memory SQLite (`library::testsql::Mem`). Dropped: jobs_rust's rekordbox_caches_apart (Rust has no such
  cache); collection_choice's Windows dialog test was already ported in d1. One difference kept, not fixed: a
  settings.json holding an int past 64 bits, which Python read and kept, is a ValueError in the binary and the file
  is left as it was (`settings_bigint_is_refused_and_kept`). Tests: library 90, the app suite 202. No Python bug
  found on the way.
- **Stage 15-7e2: the pure units, mixtools_rs to warnings (December 2026).** Ported as unit tests beside the code,
  with Python's answers written in: mixtools_rs, paths, ref_index, ro_uri, scanloop_rust's e part, smalls_rust,
  store, tempo_lexicon_rs's e part, tempo_unload_colours, tracklist_check, tracklist_clips_rs, tracklist_speed_ties,
  traktor_write's e part and warnings (map: docs/RUST-tests.md). Where Python monkeypatched, the function takes what
  Python's did: `collection::win_missing_for_good` (Windows' folder check), `tk::check_closed_with` (the running
  state), `mix::rejudged_basis` (the genre basis text, out of `rejudge`). crates/store's tests run in crates/library
  (`store_tests.rs` on `testsql::Mem`): crates/store has no SQLite of its own. Chapters, describe_highlights and
  _runs are tested on crates/app's versions over the saved result (crates/py's go at 15-9); tracklist.check in its
  parts (the view folders, the untitled play's name, no "at None BPM", the summary's line), as `check` measures
  real audio (gate group `mix`). Dropped: the warnings tests and smalls_rust's lone surrogate (the binary has no
  Python warnings; `library/warnlog.rs` is called only by crates/py, so it can go with it at 15-9), the urllib size
  check (no urllib fallback in the binary). ref_index's check is the script's own `--check` on plain python3; 15-9
  runs it in CI. Tests: library 121, the app suite 211 (mygenres' train_gives_your_genre… once
  reset its page connection, then passed five runs in a row), pytest 542. No Python bug found on the way.
- **Stage 15-7f: the DSP and mix units (December 2026).** Ported as unit tests beside the code, with Python's
  answers written in: the f rows of cli, clipdesc, clipdesc_main, clips_main, decode, demucs, features, grids_rust,
  groove_rust, ml and standalone (map: docs/RUST-tests.md), and rekordbox_write's write_hype counts left over from
  b1 (through `hype --traktor --remove`: `hype` scores 20 tracks or none). grids_rust compared the envelope filters'
  constants with scipy's; without scipy the test checks what makes them butter's (-3 dB at both band edges, 0 dB in
  the middle, zi a step's steady state). standalone's 14 measuring tests run `standalone_find::find` in crates/library
  (`standalone_tests.rs`) with a test `Hooks` on synthetic tracks (a plain generator, not numpy's; MIN_BARS and
  MIN_SECONDS 32 through `FindOpts`, as the fixture set them). Two of its assertions are left out: a cut of two of
  A's three loud stems, measured on the whole track under the clean rule, reads 6-7 dB down, on the rule's edge
  (Python's draw: a fade, 24 bars; this one: lower but steady, 35), so the side it falls on is the audio's; pytest
  runs this find on Python's audio until 15-9. Split out: `mix::standalone_steps` (_standalone_steps). The demucs
  test is `#[ignore]` (the model isn't in the repo: `TRACK_ANALYZER_DEMUCS_MODEL=<file>`), compiled but not run here
  (no model on this Mac). New integration test file `tests/clips.rs` (clips' and describe's messages). Bug fixed:
  `clips` on an analysis that isn't UTF-8 or isn't JSON stopped with "ValueError: a stored value of a type or shape
  this version doesn't write" where Python said "Couldn't read the analysis <path>: <why>"; now Python's message
  (`clips::read_json_why`, docs/notes/bugs.md). A NaN among the style scores themselves is still refused with a message (CPython's NaN
  sort order isn't reproduced); a NaN groove BPM gives Python's headline. Tests run: library 142, the app's unit
  tests 112, features and analysis 27, audio 6, demucs 3 (+1 ignored), tests/clips 4, mygenres 12, rekordbox_write
  11 (the whole app suite not rerun, to keep the run light beside the parallel sessions). No Python bug found on the
  way. Row 15-7 is done.
- **Stage 15-8: the goldens (December 2026).** The gates' last fresh run, its Python answers kept as golden files.
  - **Committed, on made-up input only** (`GOLDENS=1` makes the gate write them; Python's answers, never Rust's):
    `crates/app/tests/goldens/cli.json.gz` (check_cli: 4286 cases, every command's -h at five widths, the parser's
    cases and the checks before work in seven data folders; the real-data hand-offs left out) for
    `tests/goldens_cli.rs`, which runs each through the binary; `crates/library/tests/goldens/nml/` (check_traktor's 21
    made-up collections as read_text gave them and 50,488 calls on them: attrs and its fuzz, location_paths, the
    stamps, set_attr on every tag, node spans, the root-folder edits, smartlists, query terms; a long argument is kept
    as its place in the text, a long answer as its sha256) for `tests/goldens_nml.rs`, calling crates/library as
    crates/py's bindings did; `crates/library/tests/goldens/tags/` (check_tags' 94 synthetic files, 7 MB, and
    mutagen's reads, each edit's result and the file's sha256 after it) for `tests/goldens_tags.rs`, through
    crates/tags as the binary opens and saves. All three pass.
  - **Real data, gitignored** (`goldens-local/`, 7.8 GB: each group's copy is kept whole): a frozen copy of the inputs
    was the first plan, dropped: the groups read the real collection.nml (settings.json), the real tracks (symlinks,
    lengths, offsets) and cache.db's keys hash the real paths, so a copy elsewhere answers differently and putting it
    back means writing over the library. Instead `NATIVE_GOLDEN_SAVE=1` keeps every check_native group's Python side
    (51 files), the Python app frozen (`goldens-local/app/`: src/, pyproject.toml, uv.lock; the groups' setup imports
    it) and the size and mtime of every input (data/, Traktor's folder, master.db, each track: 8226).
    `NATIVE_GOLDEN=1 .venv/bin/python dsp/check_native.py` compares the Rust side with them, no Python app run,
    after naming the inputs that changed since (a difference may then be the data's). The loop-parts check isn't
    replayed (its Python side is PyTorch's demucs). 15-9 keeps check_native.py and check_rekordbox.py for it (row
    edited). Replay checked: tempo 55/55, rbtempo 1079/1079 from the goldens. tempo status's "view since <minute>"
    is masked when comparing (`_unclocked`): an answer from another time differed only there.
  - **The fresh run** (NATIVE_FRESH=1, NATIVE_JOBS=4, one process per check.py step, ~75 min with the reruns):
    cache identical; tags 585/585 (94 synthetic, 491 given); ml 14/14; train identical; nml 104,082/104,082, writers
    12,315/12,315 lines, audio_offset 998/998; rb 22/22, plans 16/16, smart_xml 9/9, writers 4677/4677 and
    4749/4749; find-library 364/364; collection 5437/5437; scanloop 29/29; jobs 597/597; edits 847/847; smalls
    429/429; tempo + lexicon 93/93; clipdesc 301/301; tracklist 19,775/19,775 (15 mixes), tracklist-history 610/610, tracklist-check 728/728, mixtools 63,887/63,887 (18 mixes), mixreport 28/28, clips 2876/2876 lines (32 mixes), standalone identical (these and clipdesc run again: the worktree's logs/ had been cloned one folder down, so the first pass found no saved mix and native's `!mixlogs` stopped); cli 4289/4291; native 17,176/17,187 (cues
    suggest 18/18, loop parts 4/4). glue and groove (per-file DSP over every track) not run. What differs is the
    worktree's, none of it Rust's: cli's two hand-offs and webjobs' 7 (the .venv runs the main checkout's code, which
    names its own data/ and branch), webread's page and /export (the main checkout's uncommitted page edits), tempo
    and rbtempo's view minute (their Python side cached 20 minutes earlier: masked now); colledit 3616/3617, its
    cache re-key count, which hangs on whether two writes fall in the same second (Rust 33 vs Python 50, then 63 vs
    51: the same rule both sides, `rekey_cache`). rb's writers once met "Rekordbox is running" (another session's
    tests run a stand-in named rekordbox; check_rekordbox looks at the real processes) and were identical alone.
  - **Gate fixes on the way:** check_ml loaded the JSON models with joblib since 15-6 (only `.joblib` bundles now);
    importing tests/conftest.py in check_tags set HOME and TRACK_ANALYZER_HOME for every later step of the same
    check.py run (put back now); check_cli built quietly (`-q` dropped).
  - **Python bug found, fixed in Rust:** a playlist with a backslash in its name, written into a collection with
    `<PLAYLISTS />`, stopped on re.error (Python's re.sub read the node as a template); the Rust code handed that case
    to Python and now puts the node in as it is (bugs.md; `backslash_node_goes_in_as_it_is`).
  - Tests: library 122 + the two goldens, the app suite 211 + goldens_cli (4286 cases through the binary, 113 s).
    page_setup lost a request to "Connection reset by peer" in 2 of 4 runs (a different test each time, load
    average 11 with another session's builds; nothing in crates/app changed here): the test client's read after
    the server closed, to look at when the machine is quiet.
- **Stage 15-9: Python removed (December 2026).** A commit per step (d87645f..), the plan's decisions D1-D9 settled
  with the user first (docs/RUST-15-9-checklist.md, untracked).
  - **Before the removal:** ml's test data and the FFmpeg licence texts were never in git (the unanchored `data/` and
    `*.txt` rules): added, so a fresh clone builds `cargo test -p ml` and the zip ships the licences (1).
    colorexplain's History test read `tests/test_colour_explain.py` at compile time: it holds its NML itself (2).
    Two hand-offs no row listed: no command (now the parser's help, exit 0) and a `tempo-loaded.json` that can't be
    read (now Python's error line, or a line saying its bpm isn't a tempo), with unit tests (3).
  - **Rust (4, 5):** `hand_off`, the gap path, `DJTA_NATIVE`, `DJTA_WHY`, `DJTA_NOTE_SAID` and
    `TRACK_ANALYZER_PYTHON` gone. `Unsupported` keeps its variants as worded errors (D1). `fail::gap` is
    `fail::not_built(what)`: a build without TF or the decoder exits with one line naming scripts/app-build.sh (D5).
    TensorFlow comes only from `TRACK_ANALYZER_TENSORFLOW` or the data folder's download; tf-check's wheel mode,
    `venv_python_dll` and app.yml's setup-python went (D4). A restart after an update runs no `uv sync`.
    crates/py and warnlog left the workspace, pyo3 and numpy left Cargo.lock. dsp's two FFTW-plan doctests had never
    run: fenced as text.
  - **Files (6):** the list in row 15-9. The shim is a stub `pyproject.toml` (the version, which appcmds.rs,
    release.yml and dev.yml read) and a `cli.py` that execs `bin/<system>/dj-track-analyzer`, else
    `target/release/…` (D6). `dsp-rust-mac.sh` builds only the binary. The `{bpm,key,musicnn}_tables.rs` headers say
    they're frozen (their generators imported the app).
  - **Launchers (7):** no uv install, no `uv sync`, no `TRACK_ANALYZER_PYTHON`; no binary is a plain message. The
    .bat keeps `PYTHONUTF8=1`, which the binary reads for its stdout (`host::py_stdout_escapes`).
  - **Skills (8):** every script runs on plain `python3`. update-docs reads the CLI through `cli_spec.py`
    (`DJTA_DUMP_SPEC`, `DJTA_PARSE_ONLY`: D7 keeps the latter). audit-analysis reads the models, dj_genres.json and
    the databases itself, read-only (the old `cache` check re-keyed rows through Python's cache_get), and times the
    binary's analyze in a temp data folder. audit-web and `readme_shots.py` start the binary's `web` (D3).
    `readme_shots.mjs` was already broken: "Beat grid" is a `details.fold` now (15-11).
  - **CI and Docker (9):** tests.yml runs `scripts/app-build.sh suite`: the build, then crates/app's tests with the
    stand-in and every other crate's in the build's environment (FFmpeg's libraries found, the same RUSTFLAGS, so
    only the stand-in binary is rebuilt; target/app-dist/ keeps the plain one). crates/nets' tests get TensorFlow
    from the binary's `setup` into a cached folder; the app's tests drop `TRACK_ANALYZER_TENSORFLOW`, so a
    developer's own never reaches them. nets' `LIBRARY` still named the wheels' files (`libtensorflow_cc.so.2`,
    `_pywrap_tensorflow_internal.pyd`), so two of its tests would have failed on Linux and Windows against the
    download: they compare the loaded path with the variable now. `ref_index.py --check` runs on Linux;
    check_windows_paths.py runs on Python 3.11 from setup-python (it checks 1.x's rules, and 3.13 changed
    `ntpath.isabs`). The Dockerfile builds the binary in a `rust:1.99.1-slim-trixie` stage (Debian 13: ort's ONNX Runtime needs glibc
    2.38, so bookworm's 2.36 failed; step 12) with app-build.sh and
    lays it out as a zip does (`/app/bin/linux-x86_64/`, `/app/resources/`, a link on PATH); `setup` downloads the
    models and TensorFlow (a build cache on the machine; their times fixed so the layer is the same bytes); the
    fixtures are on numpy 1.26.4, as 1.x's uv.lock pinned. docker.yml and app.yml paths follow.
  - **Hints (10, D2):** every `uv run dj-track-analyzer …` is `dj-track-analyzer …`: crates/app, library's
    `jobs::command_line` (the page shows it), clipcore, hype, dj_genres.json's note (`dj-track-analyzer styles`),
    the 84 in `goldens/cli.json.gz`. core.js's swap matches the new text and now also takes the Lexicon hint's
    ` --lexicon`, which it left behind before. The real-data goldens hold Python's wording (268 hints in 39 answer
    files): check_native.py's replay rewords them as it loads (`_hints_now`).
  - Tests: `sh scripts/app-build.sh suite` on this Mac after steps 9 and 10: 438 passed, 0 failed, 3 ignored
    (goldens_cli's 4286 cases in 103 s).
  - **CI (11-19):** tests.yml's first nine runs, and what they found. Test fixes: Rubber Band installed for the
    tempo view's tests; the Stop test waits for the workers, gives each track 10 s and reads the worker count; sync's
    library-gone test expects Linux's wording; bundle's bad .joblib set newer, as Windows' file times can tie; the
    tests' temp folder without std's `\\?\` prefix (`pathpy::canonical`); the tests' library joined
    "Música/House" as one part, so its Windows paths kept a "/" no scan writes, and goldens_cli puts "/" back under
    `{tmp}` and `{~}`; goldens_cli sets `USERPROFILE` with `HOME`; `.gitattributes` checks text out with LF, as the
    NML goldens compare bytes; `traktor_write.rs` renamed `collection_write.rs`, as its test binary was "Traktor" to
    pgrep and tasklist; page_doing asks until it sees the step or 30 s pass (a fast macOS runner ended
    /api/libraries between 50 polls; after run 9). Real fixes on Windows: the program's name is `dj-track-analyzer` without
    `.exe`, as 1.x's launcher gave it; page_html reads a CRLF copy as Python's text mode did (it had no scripts);
    Stop sends Ctrl-Break to the job's own process group, as `jobs._interrupt` did; scan, colours and colour apply
    gave `missing_for_good` Rust's "windows" where it checks Python's "win32", so a scan dropped an unplugged
    drive's tracks (`collection::sys_platform`); the NML and .tsi writes keep Traktor's "\n" (Python's text mode
    wrote "\r\n"); webjobs' meter reads "\r\n" as Mac and Linux do. app-build.sh: the cached `include/` emptied
    first; `suite` runs every test file with `--no-fail-fast`; on Windows link.exe drops LNK4099 and LNK4199, 16,000
    of the log's 18,000 lines (19, with nets' and the tests' other warnings). Runs: 47267092336 (Windows, 55b1b24)
    green; 47337469504 (all three, 55b1b24): Ubuntu and Windows green, macOS failed only page_doing's timing;
    47341459442 (all three, 0e711cf) green in 38 minutes (Windows built cold after 19's RUSTFLAGS). app.yml
    47341448982 (0e711cf) green on all three; the Windows build without a warning.
  - **setup (20):** a host that can't be reached (curl's 6 or 7, or 28 with nothing new in the `.part`) is tried
    once; its other files are skipped into the "download these in the browser" list. A down essentia.upf.edu held
    app.yml's macOS TensorFlow step for 50 minutes: about 3 minutes of retries for each of 17 files.
    README's Linux minimum is glibc 2.38 (Ubuntu 24.04, Debian 13, Fedora 39), for ort.
  - **Workers and memory (22):** the Docker test (`docker compose run --rm test`, 0e711cf, on this Mac: a 16 GB
    VM, 10 cores) lost one track a scan: "RuntimeError: the worker process stopped", a different track each run.
    The kernel's out-of-memory killer ended a worker: each scan worker peaks near 3.9 GB (the models), and the CPU
    rule's 4 workers reached 15.6 GB (cgroup `memory.peak`, `oom_kill 1`); with `--workers 1`, 4.6 GB and no
    error. CI's docker.yml passed, its runners giving fewer workers. library's `memory::fit_workers` caps the
    default count of the pools that load the models (scan, deep, tempo) at the memory ÷ 4 GiB, one at least:
    Linux's MemAvailable (and a cgroup v2 limit), macOS's whole memory (it compresses and swaps rather than kill),
    Windows' free physical memory. `--workers` given stays as given. A worker ended by SIGKILL now says "(the
    system ended it, most likely for lack of memory)", another signal "(signal N)". Docker test again (0e711cf
    with step 22): all passed in 5 minutes, every fixture's BPM and key as made.
- **Stage 15-9b: the repo becomes the app's (December 2026).** The user renamed `puppi3s-dj-tools` to
  `puppi3s-track-analyzer` on GitHub; the old name's git, API and release-download URLs answer 301 to the new one
  (1.x's update check and its uv index `releases/expanded_assets/dsp-v0.5.0` follow it), and no repo may be created
  under the old name. Steps in docs/RUST-15-9-checklist.md (untracked).
  - **The move (6f5405a, b359636):** the root's "DJ tools" README, its .gitignore and the site/ landing page went in a
    commit of their own, so the move is `git mv` only: 427 renames, every one R100, and `git log --follow` carries
    through, README.md and .gitignore included. The untracked data/, target/, goldens-local/, .venv/ and `*.local.md`
    moved by hand (on one disk a rename); `git mv .claude` took the untracked post-mix skill with it
    (.git/info/exclude follows). Uncommitted work of other sessions stayed uncommitted at the new paths.
  - **Paths and URLs (6fa50af):** CI runs from the root (no `working-directory`, rust-cache workspace `.`, path
    filters without the prefix; docker's context `.`, whose .dockerignore already lists only what the image needs).
    release.yml and dev.yml zip `git archive HEAD`: LICENSE is in the tree now, and `.gitattributes` keeps `.github`
    and `.ignore` out, so the zip holds what it held plus puppi3-icon.png (README's icon). pages.yml puts the guide
    at the site's root; it deploys from main only, so the new address serves it when 2.0 lands there (GitHub doesn't
    redirect Pages: the old `…/puppi3s-dj-tools/track-analyzer/` is a 404 since the rename). `REPOS` asks the new name
    first and the old one second; `DEMUCS_URL`, the page's footer and "report it" links, the macOS launcher's Intel
    message, README, GUIDE, THIRD-PARTY and RELEASING (root paths, `AFTER` in webjobs.rs, no uv lock) use the new
    name. Left on purpose: the 1.x-layout code and tests (appcmds.rs' move from `track-analyzer/`, bench.py's 1.x
    install, check_native.py's 1.x fixtures), CHANGELOG and older notes.
  - **Demucs:** `models-demucs-1` uploaded under the new name (a prerelease, not Latest, so 1.x's `releases/latest`
    still answers v1.5.0); `DEMUCS_URL` gives 200 and the download's SHA-256 is `DEMUCS_SHA256`.
  - **Moving target/:** the first build failed to link: ffmpeg-sys-next, libsqlite3-sys, openssl-sys and nets keep
    the old folder in their build scripts' output, and cargo doesn't re-run them (their sources didn't change).
    `cargo clean -p` of those four per profile fixed it.
  - **Every build on every core (2aabaad, a27036e, f4ee8dd):** `release` had one codegen unit and whole-program LTO,
    so the app crate compiled and every binary linked on one core. Timed on the same commit, a scan of 24 tracks (3
    runs each, alternating, fresh data folders): CPU 748.5 s with LTO, 751.4 s without, wall time the same (103 s),
    all 50 columns of every track identical but `scanned_at`; a full build 1 min 29 s instead of 2 min 33 s, the
    binary 46 MB instead of 38. So `release` is now 16 units without LTO, and `release-test` is `release` with
    incremental builds: CI's tests, app.yml and the Docker image build it (`APP_PROFILE`, app.yml's `profile` input,
    a rust-cache per profile), release.yml asks app.yml for `release`. goldens_cli runs its 4,286 cases on a pool of
    one worker per core, no more than the memory holds (`library::memory::fit_workers_of`, 64 MB a case where the
    binary peaks at 14-18 MB), each worker with its own temp, home and data folders, and the 203 that run a command
    in the golden's order on worker 0: 104 s to 14 s on a 10-core Mac.
  - **The tests' page (eef6f00):** `common::web_with` counted a page as up on a bare TCP connect; CI's Ubuntu then
    sent update.rs' first request to no page ("Connection reset by peer"). It now waits for an HTTP answer while the
    page's process runs, restarts a page that ended on another port and never gives a port twice in a binary.
  - **Checks:** `app-build.sh suite` green but for nets' 3 tests (no TensorFlow library on the Mac) and goldens_cli,
    whose 108 failing cases were stage 16's uncommitted Simple mode (`page_mode()` picks Simple in a fresh data
    folder: the goldens need Full). Fresh clone of the new name at 6fa50af: `app-build.sh` (3 min), `cargo test
    --release -p ml` (P1's data in git), the macOS launcher with a temp HOME opened the page in 8 s. CI at eef6f00: tests (Ubuntu 6 min, macOS 12,
    Windows 31 with a cold cache) and docker green (47380204981, 47380209859); app at f4ee8dd green on all three
    (47383123980), after eef6f00's macOS app job got no runner (GitHub's arm64 capacity). Left: renaming the local
    folder (D9, by hand with every session closed); the Pages address serves the guide when 2.0 reaches main.
- **Stage 15-10: the 1.x update path (December 2026).** Plan and decisions in docs/RUST-15-10-plan.md (untracked):
  Q1 on an Intel Mac the shim only says so (no automatic way back to 1.5), Q2 main's 1.5.0 merged inside this
  stage, Q3 2.0's update removes 1.x's leftovers, Q4 the full gate on macOS on a copy of real data and the
  mechanics on Linux and Windows on made-up data, Q5 a copy of a 1.5 install's data folder, Q6 the candidate is the
  working tree (stage 16's Simple / Full in it, to show which mode an updated 1.x user lands in).
  - **1.5.0 merged (217b023, a15e628):** main (v1.5.0, #89 and #90) merged, so a 1.x clone on main fast-forwards to
    2.0 and 2.0 can land on main; every Python file the branch deleted stays deleted, the shim's pyproject.toml says
    1.5.0. #89 in Rust: a scan with the DJ apps forgets a track that's in none of them and under no scanned folder
    (`ScanOpts::forget_unlisted`, off for colors apply's folderless scan), unless an app that's here couldn't be
    read; a Rekordbox whose master.db can't be read is left out, as Python does (it failed the whole scan).
  - **The shim (b3d28a9):** before starting anything it tells an Intel Mac (no `hw.optional.arm64`) to keep using
    1.5 and Linux on ARM that there's no build, and exits 1, so a 1.x launcher's loop stops (it restarts only on
    75). update.rs runs it with python3: a stand-in binary gets the same arguments and its exit code, 75 included,
    passes through (cmd.exe on Windows); a fake sysctl without arm64 gets the Intel message.
  - **The Windows launcher (44903b3):** an update replaces a running 1.x .bat; when its page exits with 75, cmd.exe
    looks `:run` up in the file as it is now, so 1.x's loop went on in 2.0's .bat with only 1.x's variables and
    `%APP% web` was just `web`. 2.0's .bat sets APP and its message below `:run` (update.rs'
    windows_launcher_runs_from_its_label). The .command needs nothing: bash keeps reading the old file.
  - **1.x's leftovers (fd45c4d):** 1.x's update removed only what it found missing under src/, so the same 41 files
    of every release from 1.0.0 to 1.5.0 stayed (its Python tests, uv.lock, dsp's pyproject, locks, check.py and
    tools, two scripts). `LEFT_FROM_1X` (appcmds.rs) joins 2.0's update plan's removals, backed up and undone like
    any other file, kept when the new zip has it again; the folders they leave empty go too.
  - **TensorFlow (528ed81):** 1.x's was in .venv; `AFTER` has 2.0.0 → models, so after the update the page lists
    Download the new analysis models (else the first new track's scan stops with "TensorFlow 2.15.0 isn't
    downloaded yet").
  - **The gate (b07b910, 8bda597):** `scripts/gate_1x_update.py` (plain python3, output in logs/gate-1x-update/).
    The candidate is the working tree as a commit on HEAD (`git stash create` + `commit-tree`: no ref) and a zip of
    it as release.yml makes one (2.0.0, the binary from app-build.sh). zip: v1.5.0's real release zip, an APFS
    clone of a 1.5 data folder (each .joblib's .json twin removed), its own HOME (Traktor's collection copied in,
    `open` and BROWSER no-ops), GitHub's release list from a fixture (`DJTA_GATE_RELEASES` through a .pth hook for
    1.5, `TRACK_ANALYZER_RELEASES` for 2.0); 1.5 scans, its real launcher starts the page, the update and restart
    go through the page's API. clone: a bare copy with main at origin/main, a 1.x clone on main moved to the
    candidate by 1.5's update. A scan stopped from outside ("Stopped.", exit 0) fails the gate: the first full run
    was one, a SIGINT at ~13:55.
  - **macOS (4 December):** candidate 528ed81 + the working tree. zip 12/12 in 33 min (most of it 1.5's scan): 1.5
    analysed 412 tracks whose file dates had moved, the page came back from `dj-track-analyzer` at 2.0.0,
    `my_cues.json` made beside the kept .joblib, 2.0's scan found 490 already scanned and 0 to analyze, every track
    kept, 53 removed in 1.x's backup record, exactly the 41 left, uv.lock relocked, mode Full. clone 7/7 (106 s):
    data/, logs/ and `*.local.md` followed the app to the top, track-analyzer/.venv left, the note says to start
    from there. `--made-up-data` 8/8 (16 s, mode Simple).
  - **Linux and Windows:** `.github/workflows/gate-1x.yml`: app.yml's builds (its `systems` input: Linux and
    Windows only), then the gate with `--made-up-data` (no real data or Traktor, so no scans or cue model; on
    Windows the .bat launch and taskkill, and 2.0's .bat runs the binary, so uv.lock stays). It runs on a push to
    rust-rewrite that changes the gate (GitHub dispatches only a workflow on the default branch or one that has run
    before) or by hand, `-f macos=true` adding macOS arm64 (off by default: its runners queued for long). The first
    run failed on Linux: a process's name there is the script its shebang ran, cut to 15 characters, so 1.5's
    Python page and the binary were both `dj-track-analyz`; the gate now reads `/proc/PID/exe` (32c5862). Run
    47417051804 (463e90f) green: Windows 17/17 in 37 s (the 1.x .bat's restart lands in 2.0's .bat,
    `dj-track-analyzer.exe` serves the page), Linux 17/17 in 23 s (uv sync, the shim, the binary); mode None there,
    as CI's candidate has no stage 16.
- **Stage 15-11a: the docs for 2.0 (December 2026).** Decided with the user: the command stays `dj-track-analyzer`
  (renaming it to the repo's name would touch ~60 files, the shim and the CLI goldens); docs write
  `dj-track-analyzer …`, and README's "Running a command" puts `bin/<system>/` on PATH once (zsh, bash, PowerShell);
  the release zip is the install, a clone is "Build from source" (rustup, `sh scripts/app-build.sh`).
  - **README:** install without uv (nothing to install; Apple silicon only), "What the first start downloads" (the
    models ~360 MB, TensorFlow 209/114/79 MB, Demucs 174 MB on first use, each pinned by SHA-256), "From 1.x",
    "Running a command", "Build from source", requirements, how it measures (one Rust program), Demucs built in,
    `TRACK_ANALYZER_TENSORFLOW` in Settings, the project layout as crates, licences. All 289 `uv run
    dj-track-analyzer` in README, GUIDE and docs/commands became `dj-track-analyzer` (trailing comments kept aligned).
  - **GUIDE:** start (no install; Intel Macs stay on 1.5), the models step's sizes, updating (no package step; a clone
    builds again; from 1.x), `models/` holds TensorFlow, the "TensorFlow 2.15.0 isn't downloaded yet" row, the
    command line's PATH note. docs/commands: running a command, `update` without `uv sync`, `my_colors.json`.
  - **CLAUDE.md:** the file table by area and crate, tests as `cargo test` / `app-build.sh suite`, and the rule for
    1.x's Python names: a Rust function names the one it ports in its doc comment, so grep finds it. The notes keep
    their Python names (headers say 1.x, with that rule); dsp.md's check.py and wheel steps, web.md's launcher and
    restart, and the Docker note are 2.0's now. WINDOWS.md gets a 2.0 note (the rest is history), RELEASING.md the
    three-system build and the `models-demucs-1` / `dsp-v…` releases.
  - **THIRD-PARTY.md:** the binary's 276 crates (`scripts/gen_third_party.py`, moved from dsp/tools and widened to
    `cargo tree -p app --features tf -e normal,build --target all`; `licenses/THIRD-PARTY-RUST.md`, with SQLCipher's
    and OpenSSL's own texts from inside their crates; 23 crates ship no licence file and are named with their
    repository), rbox GPL-3.0, SQLCipher, OpenSSL 3 (Windows), ONNX Runtime MIT, TensorFlow Apache-2.0 and Demucs as
    downloads; the Python packages table became one line (1.x only). CHANGELOG's Unreleased says what 2.0 changes
    for an install.
  - **Found, not changed:** `update` in a clone pulls but doesn't rebuild or say so (the launcher then starts the old
    binary with the new resources/); `--standalone-separate`'s help still says "needs the stems extra" (spec.rs,
    and the CLI goldens); a bare `cargo build` leaves `target/release/dj-track-analyzer` on delocate's
    `/DLC/av/.dylibs/` install names, which the macOS launcher's fallback can't start (app-build.sh fixes them).
- **Stage 15-11b: the fresh-install gate (4 December 2026).** `scripts/gate_fresh_install.py` (plain python3, on
  gate_1x_update.py's helpers: the candidate is the working tree as an unreferenced commit on HEAD and a zip as
  release.yml makes one, version 2.0.0; HOME is the work folder's, data folders are copies, GitHub's release list a
  fixture). Stand-ins for uv, python and python3 go first on PATH and note any call.
  - **fresh:** the zip unpacked as a user would (macOS: ditto with the quarantine flag a browser's download leaves,
    which the launcher must clear from bin/), the real launcher started. The page answers from the binary at 2.0.0
    and sends a new user to Setup; the Setup tab's own jobs work (`setup` without MAEST: the models and TensorFlow
    into data/models/; `scan` of 3 synthetic tracks into collection.db); nothing called uv or Python, no .venv, the
    install folder is the zip's files unchanged plus data/.
  - **reuse:** a second fresh unzip with a copy of the first part's data folder (and on a Mac, with `--data`, a copy
    of a real one and Traktor's collection in the gate's HOME). Setup is ready with no download, no job starts by
    itself, a scan finds nothing to analyse, every track the folder had is still in collection.db. "No rescan" on
    real data means every track unchanged on disk (size, whole-second mtime) is already scanned; the ones changed or
    gone are listed with their reason (f9e68a0). A folder without `tensorflow-2.15.0` (1.x kept it in .venv) must
    have Setup ask for it, so a track to analyse fails fast. The gate waits for its own job (47ffc87: api/jobs'
    `ended` lists every ended job, so after Setup the scan read as ended at once).
  - **--no-curl-first:** in a plain Debian container (python:3.11-slim-trixie, no curl, no build tools) Setup must
    fail with an error that names curl; the gate then installs it (apt-get) and goes on.
  - **Mac (local):** fresh and synthetic reuse PASS (266 s, 233 of them Setup's downloads). With a copy of the
    repo's data/: PASS (13 s): 78 of 78 unchanged tracks already scanned; the 412 to analyse are files whose mtime
    was bumped on 30 November, after data/'s last scan (1.x would rescan them too); 1 track gone from disk dropped.
  - **CI:** `.github/workflows/gate-fresh.yml`: app.yml's builds, then the gate on Linux and Windows (macOS with
    `-f macos=true`), and Linux's job again in the plain container. Run 47424749271 (47ffc87): Linux and Windows
    PASS; the container failed: CI's Linux binary was built on ubuntu-latest, now Ubuntu 26.04, so it needed glibc
    2.43 and wouldn't start on Debian 13 (2.41) or Ubuntu 24.04 (2.39), where README promises 2.38 or newer. Fixed
    in e69236e: app.yml builds Linux on ubuntu-24.04 (glibc 2.39), and the gate checks that no file in
    bin/linux-x86_64/ needs a newer glibc than README's line. Run 47434251393 (7ff4a21): Linux failed only that
    check, wrongly: Rust's std links pidfd_spawnp and pidfd_getpid weakly, so the binary's GLIBC_2.39 need is
    flagged weak (ld.so starts it on 2.38, where std falls back to posix_spawn) and its hard floor is 2.38
    (`__isoc23_strtol`); the check reads each file's .gnu.version_r and skips weak needs (ccaf290). Run 47527909051
    (ccaf290): the container stopped at "the page answers": it has no `ss`, so gate_1x_update.py's `listener()`
    reads /proc (08ab557). Run 47529128486 (08ab557): all PASS but Setup's no-curl error, which said only "couldn't
    download TensorFlow 2.15.0 from …": appcmds.rs's `no_curl` now words it for TensorFlow, the models and the
    update ("curl isn't installed, and Setup downloads with it. Install it (Debian or Ubuntu: sudo apt install curl;
    Fedora: sudo dnf install curl), then press Download on the Setup tab again."; cac55c2). gate-1x (runs
    47426634148, 47529128974) found 2.0's update leaving dsp/licenses/THIRD-PARTY-RUST.md and
    dsp/tools/gen_third_party.py: in every 1.x zip from 1.2.0 on and gone since 15-11a, so `LEFT_FROM_1X` has 43
    files (cac55c2). **Run 47530392547 (cac55c2): PASS** on Linux (47 s), Windows (53 s) and the plain container
    (45 s: Setup fails naming curl, then passes after apt-get); gate-1x 47530395337 PASS on Linux and Windows
    (exactly the 43 left); app 47530392801 green on all three systems.
  - **The models' mirror:** run 47426634170 (e69236e)'s Linux build failed twice in tf-check.sh's `setup`:
    essentia.upf.edu couldn't be reached (timeouts here too: MAEST took 4 minutes, three small files failed). Agreed
    with the user: every model file `setup` fetches is copied unchanged, with Essentia's LICENSE, to the prerelease
    `models-essentia-1` (24 assets, 375 MB; each byte-identical to the copies in use since October), tried first,
    essentia.upf.edu second; each download is checked against model_files.rs's `MODEL_SHA256` under
    `<name>.download` and deleted when it doesn't match (files already there aren't hashed again). When neither host
    answers, Setup names both and lists the GitHub addresses. app.yml keeps the model files between runs
    (actions/cache keyed by model_files.rs, fed to tf-check.sh's TF_CHECK_MODELS), so its check downloads only
    TensorFlow; the gates still download them. Hugging Face has no copy (MTG's MAEST there is the PyTorch one; no
    EffNet heads), nor has Zenodo.
  - **Fixed from 15-11a's "found":** `update` in a clone says to build again (appcmds.rs's BUILD_NOTE: `sh
    scripts/app-build.sh`, then quit and start) instead of restarting into the old binary, and the 1.x clone's move
    note says so too; the restart note lost 1.x's "installs new packages". `--standalone-separate`'s help says
    Demucs's model is downloaded, not "the stems extra"; the 8 `analyze -h` goldens re-pinned (e7c5fc4, after run
    47423817555's goldens_cli). A bare `cargo build` starts beside FFmpeg's libraries: dsp-rust-mac.sh links against
    copies named `@rpath/<file>` and crates/app/build.rs adds the rpath on macOS and Linux (no longer app-build.sh's
    RUSTFLAGS). The launchers check that target/release's fallback starts (the .bat checks either binary) and say
    to run `sh scripts/app-build.sh` when it doesn't.
- **Stage 15b-1 and 15b-2: the per-user data folder, the starter and Quit (5 December 2026).** Settled first with
  the user: installed copies run with no window and stop from the page's Quit button; `logs/` goes into the data
  folder; 15b is split in five parts (plan "Stage 15b").
  - **15b-1:** `host::user_home` (`%LOCALAPPDATA%\Puppi3's Track Analyzer`, else `%USERPROFILE%\AppData\Local\…`;
    `~/Library/Application Support/Puppi3's Track Analyzer`; an absolute `$XDG_DATA_HOME`, else
    `~/.local/share`, `/puppi3s-track-analyzer`). `main::home()`: `TRACK_ANALYZER_HOME`, else `host::default_home`: a
    checkout's (`.git` in the app folder or its parent) `data/`, else the per-user folder, but the app folder's
    `data/` while it hasn't moved (a failed move never shows an empty app). `host::settle_home` runs at each start but
    jobs' and the workers': a zip's `data/` goes to a missing or empty per-user folder (a rename, else a copy into
    `<folder>.moving` renamed when whole, then the old one removed), then each `logs/` entry but `.gitkeep` into its
    `logs/` unless one of that name is there; a line on stderr says what moved, or that the app folder's `data/`
    isn't used when the per-user folder already has files (never written over). `host::logs()` (a checkout's
    `logs/`, else the data folder's) is `web`'s and `mixes`' `--logs` default. Unit tests: each system's folder from
    its variables, a move into a missing and an empty folder (data, nested files, app-backups, logs without
    .gitkeep), a used folder left alone, the cross-drive copy (links kept). A made-up zip folder here: the first
    `-h` moved both and said so, the second had nothing to do, `stats` read the new folder. gate_fresh_install.py
    and gate_1x_update.py set LOCALAPPDATA under their HOME, drop XDG_DATA_HOME and look for the data there; the
    reuse part puts the copy in the zip's `data/` (1.x's place), so it now also checks the move.
  - **15b-2:** `crates/starter` builds `puppi3s-track-analyzer` (std only, 0.5 MB; app-build.sh's `dist` builds it
    into `target/app-dist/`, so app.yml's artifact and release.yml's `bin/<system>/` carry it). The page answering on
    8766 → it opens it and exits; else it asks the binary for the data folder (`DJTA_PRINT_HOME=1`, after the move,
    whose note starts the log), runs `web` with `TRACK_ANALYZER_LAUNCHER=1` (and CREATE_NO_WINDOW on Windows; it is
    built for the "windows" subsystem) into `<data>/logs/web.log` (the last run's kept as web-previous.log), loops on
    75 with `--no-open`, and ends quietly on 0, a signal or Windows' 0xC000013A. Another code: the page answering now
    (two starts at once) → opened; else a message box (MessageBoxW, osascript, zenity/kdialog/notify-send) with the
    log's last 12 lines. POST /api/quit (`webjobs::quit`, refused while a job runs) stops the server with 0. The
    Setup tab's footer has "Quit the analyzer" after the data folder (`quitApp` in jobs-update.js); then the page shows
    "The analyzer has stopped" with the tabs hidden (screenshots light, dark and at 400 px). Run here on the made-up
    zip with a stand-in `open`: the first start opened the page once, a second start opened it in 18 ms and exited,
    /api/restart came back as `web --no-open`, /api/quit ended the starter with 0, web.log had every line. Not run
    here: the message box (it would show on this screen) and Windows (15b-3's CI).
- **Stage 15b-3: the packages (5 December 2026).** Settled with the user first (plan "Stage 15b").
  `scripts/package.sh` makes this system's installer from `target/app-dist/` into `target/packages/`; each holds the
  binaries and an app folder of the checked-in files the binary reads (`resources/`, `pyproject.toml` for the version,
  LICENSE, THIRD-PARTY.md, `licenses/`) plus `INSTALL_KIND`. Nothing writes into an installed app folder (checked:
  `host::resources()` is only read), so `/usr/lib` and a sealed `.app` are fine.
  - **macOS:** `Puppi3's Track Analyzer.app` (`party.puppi3.track-analyzer`, `LSUIElement`, minimum macOS 14: FFmpeg's
    libraries are built for 14.0): the binaries and libraries in `Contents/MacOS/`, the app folder in
    `Contents/Resources/` (`host::app_of` now looks there from a `Contents/MacOS` binary), each Mach-O then the bundle
    signed ad-hoc, in a UDZO `.dmg` with an Applications link. Found here: while the program an `.app` started still
    runs, a second double-click only activates it (LaunchServices starts no second copy; checked with an LSUIElement
    test bundle), so the starter could never open the page. On macOS it now hands its loop to a copy of itself in its
    own process group and ends (`DJTA_STARTER_DETACHED`); then each double-click starts it again. Run here with a
    temporary HOME and a stand-in `open`: the first start returned and the page answered, `/api/update` said
    `mac-app` 1.5.0, a second start opened the page, Quit left nothing running, `web.log` was in the per-user folder.
    Gatekeeper rejects it (`spctl`), as an unsigned app: 15b-5's "Open Anyway" steps.
  - **Windows:** `packaging/windows/setup.iss` (Inno Setup 6; app.yml installs it with Chocolatey when the runner lacks
    it): per user into `%LOCALAPPDATA%\Programs\Puppi3's Track Analyzer` with no admin prompt, `bin\` (binaries, FFmpeg,
    the VC++ runtime) and the app folder, a Start-menu entry on the starter (a desktop one optional), a fixed AppId,
    an older version's `bin`, `resources` and `licenses` removed first, `CloseApplications=force` (no window to ask),
    the starter run after install, silent ones too (15b-4's update). The data folder isn't touched by the uninstaller.
  - **Linux:** `puppi3s-track-analyzer_<version>_amd64.deb` (a PEP 440 pre-release as `~rc1`), built with `dpkg-deb`
    rather than cargo-deb: the files are built and placed by app-build.sh already, so cargo-deb would only add an install
    step and asset paths fixed in a Cargo.toml. `/usr/lib/puppi3s-track-analyzer/` (`bin/` and the app folder), both
    programs linked from `/usr/bin`, a `.desktop` entry and a 256 px icon; depends on `libc6 (>= 2.38)`, `curl`
    (Setup's downloads) and `xdg-utils` (the page).
  - `webjobs::install_kind` reads `INSTALL_KIND` (`win-installer`, `mac-app`, `deb`; anything else is a zip's).
    Until 15b-4 the update check refuses those with "This copy was installed from …: download release …'s and install
    it over this one", so nothing unpacks a zip over a package. Unit tests: the kinds, the `.app`'s app folder, that
    refusal. The icon: `packaging/icon/make.py` (rsvg-convert, iconutil) writes the checked-in `.ico`, `.icns` and
    PNGs; `packaging/` is export-ignored from the zip. IDEAS.md: Flatpak with its costs.
- **Stage 15b-4: the update card per install kind (5 December 2026).** Settled with the user first: the .deb is
  linked with its apt line (installing a package may need the terminal; the app's own commands may not), "Go back to …"
  on all three, an installed copy stays on Stable (the dev build has no installers: IDEAS.md), `/SILENT`, and the dev
  zip gets its binaries.
  - A release lists each kind's asset (`webjobs::ASSETS`: `zip`, `setup` = `…-setup.exe`, `dmg` =
    `…-macos-arm64.dmg`, `deb` = `…_amd64.deb`, scripts/package.sh's names); `check` says why not per kind ("Release
    v… has no Windows setup to install.") and gives a package its `download`. `channel()` is stable for a package.
  - **Windows:** the `update` job downloads the setup, checks its SHA-256, writes an update record (no files) and
    `updates/install.json` (`setup`, `sha256`, `from`, `to`). The page's restart then stops the server, which checks the
    file again and starts `setup.exe /SILENT /SUPPRESSMSGBOXES /NORESTART /starterargs=--no-open` detached and ends
    with 0 (so the starter ends too); `install.json` only counts while the installed version is its `from`, so an old
    one never runs. setup.iss passes `{param:starterargs|}` to the starter, which takes `--no-open` (the page reloads
    itself, no second tab). Going back runs the earlier release's setup the same way.
  - **macOS:** the job mounts the checked `.dmg` read-only and hidden (`hdiutil attach -nobrowse`), copies its app with
    ditto to `.<name>.app.new` beside this one, checks its version, moves this app into `app-backups/<from>-to-<to>-…/`
    (only the newest kept app stays: an app is large) and the new one into place; the old one goes back if that fails.
    The starter runs the binary by its path, so the restart runs the new one. Going back swaps the kept app in again.
    A copy macOS runs from a temporary place (App Translocation) or a folder it can't write to gets a why-not and the
    `.dmg`'s link. curl sets no quarantine flag (nor Mark-of-the-Web on Windows), so neither the swap nor the silent
    setup meets Gatekeeper or SmartScreen.
  - **.deb:** the card links the `.deb` with `sudo apt install ./…deb` and a Copy button. The page remembers the
    version it started with (`running` when the one on disk differs: "Version … is installed, but this page still runs
    …" with Restart) and, for going back, the version before (settings `version_ran`, `version_before`): the card
    links that release with the same apt line.
  - The page says how this copy starts (`INSTALL_KIND`, written into core.js by `page_html`): the Start menu,
    Applications or the apps menu instead of the launcher in the stopped card, the "can't reach" error and the restart
    dialog, which no longer says 1.x's "installing its packages first".
  - dev.yml calls app.yml as release.yml does and puts `bin/<system>/` in the dev zip: it was `git archive` only, so
    once 2.0 is on main a Dev update would have kept the old binary (bugs.md).
  - Checked here: unit tests (each kind's check, a release's assets, the app swap and going back, and on macOS a real
    `.dmg` update and undo through hdiutil); the `update` and `page_setup` end-to-end tests; the card as a `.deb` copy
    in Chrome at 1100 and 390 px (overflow check: none) before and after a stand-in install; `cargo check` for
    Windows. Not yet: a real setup.exe run on Windows and a real Linux install, 15b-5's gate.
- **Stage 15b-5a: the package gate (5 December 2026).** `scripts/gate_packages.py` (gate-packages.yml: Linux and
  Windows on a push that changes the gate, macOS by hand) builds two packages of one build with package.sh's
  `PACKAGE_VERSION` (2.0.0 and 2.0.1, as no release has installers yet) and, on the system they're for: installs
  2.0.0 as a user would and starts it as its menu entry does; runs Setup and a scan of 3 synthetic tracks; updates to
  2.0.1 (Windows: the page's Update job and Restart, setup.exe `/SILENT`; macOS: the `.app` swap; Linux: the Update
  job refuses, the card's `sudo apt install ./….deb` line, the card's "still runs 2.0.0" and Restart); goes back to
  2.0.0 (Linux: the card's line again, a downgrade apt asks about, answered y); quits and uninstalls (the data folder
  as it was); installs 2.0.1 again over that data folder (Setup ready, nothing to analyse).
  - Green: the Mac locally (logs/gate-packages-mac.log, 28 checks); CI gate-packages 47546911543 on Linux and
    Windows, with app 47546911419 on all three, gate-1x 47547823744 and gate-fresh 47547823756 on the same code.
  - Fixed on the way: Windows unit tests that built POSIX paths (host.rs's XDG check now `has_root`; webjobs'
    AppTranslocation check by path component). The zip's data move on Windows (bugs.md): the launcher's hidden `-h`
    ran it, and a failed rename left half the old `data/` behind with an "isn't used" line; now `-h` doesn't move, a
    file in use is retried for about 5 s, and a leftover after a whole copy is removed at the next start
    (`.moved-from`). What held the files in gate-fresh was the gate itself: Python's `with sqlite3.connect()` doesn't
    close, so gate_fresh_install.py and gate_1x_update.py now use `contextlib.closing`. The gate's own mistakes:
    GitHub's runners set `APT::Get::Assume-Yes`, which turns the typed line's downgrade into "-y was used without
    --allow-downgrades" (the gate switches it off: a user's apt asks); setup.exe follows `%USERPROFILE%`, which the
    gate points at its work home, so the install is found by its uninstall entry (HKCU `InstallLocation`); the
    uninstaller removes its own `unins000.exe` a moment after the rest, so the gate waits for that before
    installing again; the Update job's refusal is in the job's `error`, not its lines.
  - Not covered: a real user's Gatekeeper and SmartScreen prompts (the gate's downloads carry no quarantine flag or
    Mark-of-the-Web, as the app's own downloads don't); a 1.x zip's data met by a package (15b-5b's docs).
