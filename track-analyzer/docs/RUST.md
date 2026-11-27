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

## Layout
A Cargo workspace at `track-analyzer/Cargo.toml`. `dsp/` stays where it is, so its docs, tools and `check.py`
keep their paths. New crates go in `crates/`.
- `dsp`: the DSP, a plain Rust library (no PyO3).
- `crates/py`: the single PyO3 module, still named `track_analyzer_dsp`, so `dsp-wheels.yml` and the uv index
  keep working while Python is the shell. Each stage adds the bindings for what it ports, and the Python
  module it replaces becomes a thin wrapper. The wheel is still built from `dsp/pyproject.toml`
  (`manifest-path`).
- Added per stage: `nets` (TF C API through the `tensorflow` crate; `ort` for Demucs), `audio` (decoding
  with `ffmpeg-next`, tags with `lofty`, KeyCNN's CQT, groove-genre features), `ml` (scaler, PCA, logistic
  and ridge regression with CV, KNN, isotonic, HistGradientBoosting, folds, rank statistics, NNLS, Butterworth
  SOS filters; models saved as JSON), `store` (`cache.db`, `collection.db`, `settings.json` in the same schemas
  and files, so an existing data folder carries over with no rescan), `library` (Traktor NML byte for byte,
  Rekordbox master.db through SQLCipher plus ANLZ, Lexicon, sync, trackfiles), `features` (the analysis
  pipeline, colours, hype, set plans, cues, grids, tempo, mixes, genres, names, keys, edit).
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
| 4 | `analyze_file` and caches (the rest of `analysis.py` except training) | the whole output identical on every track and mix segment; no `CACHE_VERSION` bump |
| 5 | Tags (mutagen to lofty: `tag`, `untag`, comments) | tag bytes identical on the test library and on copies of real files |
| 6 | The `ml` crate, plus a one-off export of the joblib models (starter and personal) to JSON | each algorithm against sklearn on fixtures; CV scores as good or better |
| 7 | Colours, hype, set plans, genre training, own genres | CV scores as good or better; Starter/Both/Mine switch unchanged |
| 8 | Cues and grids (HistGradientBoosting). 8b: Demucs as ONNX for loop parts. 8c (optional): Beat This! trial | cue hit rate as good or better; grids check identical; loop-parts scores; 8c adopted only if it measures better |
| 9 | Traktor (NML read/write, the Traktor-running refusal) | NML write byte for byte on a collection copy; undo restores byte for byte |
| 10 | Rekordbox and sync (`rekordbox.py`, `library.py`, `sync.py`, `trackfiles.py`) | identical master.db rows and ANLZ bytes on a copy; undo |
| 11 | Tempo and Lexicon | identical reports; Lexicon dry-run diff |
| 12 | Mixes (clips, mix report, tracklist, clip descriptions, standalone) | identical tracklists, clips and picks on recorded mixes |
| 13 | Scan, jobs and the small modules | a full scan gives the same `collection.db` and CSV |
| 14 | The Rust shell: CLI, web, MCP, update, launchers, Docker, CI, tests ported | `doc_drift.py` finds no lost option; every route's JSON matches the Python server on the same data; same MCP tools |
| 15 | Remove Python (`src/`, `pyproject.toml`, `uv.lock`, `crates/py`) and update the docs | fresh install on macOS arm64, Linux (Docker) and Windows (CI); an existing data folder opens with no rescan |
| 16 | **2.0.0**: usability and visual pass (list below), then the version bump PR (docs/RELEASING.md) | each change shown as screenshots (light, dark, phone width) before it counts as done |

### 2.0.0: easier to use
The page and CLI stay exactly as they are until stage 14 has proven that the Rust shell gives the same answers.
Only then does stage 16 change what users see, so a port bug can't hide behind a design change. Ideas are
collected here as the stages go:
- First start: one download, no installer window; the Setup tab walks through models, library and first scan.
- (add more as they come up)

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

## Risks
- The Apple Silicon build of libtensorflow. Probe B showed that the `tensorflow-macos` 2.15.0 wheel's own
  library works and is bit-identical. Still open: ship it as is (about 610 MB on disk) or build a smaller one
  from source in CI, which would need probe B run again.
- HistGradientBoosting written from scratch (stage 8).
- Rekordbox's SQLCipher key and ANLZ writes (stage 10), and NML written byte for byte (stage 9).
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
- **Stage 0, probe C:** not started.
