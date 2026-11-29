# Rewriting the track analyzer in Rust

The plan for moving everything that is still Python into Rust, and the log of each stage as it is done.
The DSP (loudness, resampling, mel bands, key, BPM) is already Rust (`dsp/`, the `track_analyzer_dsp` wheel;
history in [WINDOWS.md](WINDOWS.md)). What is left is about 21,000 lines of Python in 37 modules under
`src/dj_track_analyzer/`, and the Python-only libraries they use: TensorFlow 2.15, scikit-learn, librosa,
scipy, PyAV, mutagen, pyrekordbox, Starlette, the MCP SDK and Demucs (PyTorch).

**Goal:** one Rust program per platform. No uv, no Python, no 400 MB install. The data folder, the web page,
the CLI commands and options, and the MCP tools stay the same, and results are as good as or better than today's.

## Decisions (November 2026)
- **Module by module**, the way the DSP was ported. Each Python module moves into Rust and is called through
  PyO3, so the app keeps working and the pytest suite stays the safety net. The last stage swaps the shell
  (CLI, web server, MCP) for one Rust binary and removes Python.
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

## Layout
A Cargo workspace at `track-analyzer/Cargo.toml`. `dsp/` stays where it is, so its docs, tools and `check.py`
keep their paths. New crates go in `crates/`.
- `dsp`: the DSP, a plain Rust library (no PyO3).
- `crates/py`: the single PyO3 module, still named `track_analyzer_dsp`, so `dsp-wheels.yml` and the uv index
  keep working while Python is the shell. Each stage adds the bindings for what it ports, and the Python
  module it replaces becomes a thin wrapper. The wheel is still built from `dsp/pyproject.toml`
  (`manifest-path`).
- Added per stage: `nets` (TF C API through the `tensorflow` crate; `ort` for Demucs), `audio` (decoding
  with `ffmpeg-next`), `tags` (own code: mutagen's tag layouts byte for byte, which lofty can't give), `features` (librosa's CQT, STFT, HPSS and chroma, KeyCNN, the
  groove-genre window features; plain Rust, so in every build), `ml` (scaler, PCA, logistic
  and ridge regression with CV, KNN, isotonic, HistGradientBoosting, folds, rank statistics, NNLS, Butterworth
  SOS filters; models saved as JSON), `store` (`cache.db`, `collection.db`, `settings.json` in the same schemas
  and files, so an existing data folder carries over with no rescan; see the stage 4 plan for its SQLite),
  `library` (Traktor NML byte for byte, Rekordbox master.db through SQLCipher plus ANLZ, Lexicon, sync,
  trackfiles), `analysis` (the analysis pipeline, then colours, hype, set plans, cues, grids, tempo, mixes,
  genres, names, keys, edit).
- `crates/app` (last stage): the `dj-track-analyzer` binary. It has the `clap` CLI, `axum` on 127.0.0.1:8766
  serving the unchanged `web/` folder and the same `/api/...` routes, the `rmcp` MCP server (stdio when no
  command is given), jobs (threads and rayon instead of multiprocessing), and updates from release binaries.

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
| 14 | The Rust shell: CLI, web, MCP, update, launchers, CI, tests ported; the user Docker image dropped | `doc_drift.py` finds no lost option; every route's JSON matches the Python server on the same data; same MCP tools |
| 15 | Remove Python (`src/`, `pyproject.toml`, `uv.lock`, `crates/py`) and update the docs | fresh install on macOS arm64, Linux x86_64 (native binary; CI ubuntu and the test container) and Windows (CI); an existing data folder opens with no rescan |
| 16 | **2.0.0**: usability and visual pass (list below), then the version bump PR (docs/RELEASING.md) | each change shown as screenshots (light, dark, phone width) before it counts as done |

### 2.0.0: easier to use
The page and CLI stay exactly as they are until stage 14 has proven that the Rust shell gives the same answers.
Only then does stage 16 change what users see, so a port bug can't hide behind a design change. Ideas are
collected here as the stages go:
- First start: one download, no installer window; the Setup tab walks through models, library and first scan.
- Simpler by default, everything still there: a **Simple / Full** switch (stored in `settings.json`, so the page,
  CLI and MCP agree; new data folders start on Simple). Simple shows the everyday path: scan, then genres, colours,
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
    stand-ins) or python=True is joblib's. analysis._load_color, my_genre_bundle, cues._load and the MCP genre list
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
