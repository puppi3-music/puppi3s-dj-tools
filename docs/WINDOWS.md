# Windows: the port

**Done (2026-11-02):** Puppi3's Track Analyzer runs natively on Windows 10/11 x64, Traktor and Lexicon included,
checked on a real Windows PC with Traktor Pro 4 and by the tests on GitHub's Windows runners. The notes below were
written as the plan (October 2026) and are kept with what each step found. Items still marked **verify** were not
seen on a real install (OneDrive Documents, network drives, MODIFIED seconds).

**2.0 (December 2026):** on Windows too the app is one Rust binary, with no Python, uv or .venv. The release zip's
`bin/windows-x86_64/` holds `dj-track-analyzer.exe`, FFmpeg's DLLs (PyAV's build) and the Visual C++ 2015-2022
runtime; TensorFlow is Google's C library 2.15.0, downloaded by `setup` into the data folder (docs/RUST.md stage
15-5). The `.bat` runs the binary. The Python-era steps below (uv, wheels, `.venv`) are kept as history.

The plan is a **native Windows** port. WSL2 is described at the end as a stopgap, with its downsides.

## The blocker: Essentia (removed, stage 7)

Solved on 2026-11-02: the analyzer no longer uses Essentia (stage 7 below). The rest of this section is how it got there.

`essentia-tensorflow` has pip wheels for macOS (arm64, x86_64) and Linux x86_64 only, so `uv sync` failed on
Windows and nothing ran. Essentia doesn't support native Windows builds with TensorFlow. Building it ourselves
(MinGW/MSYS2 against TensorFlow's Windows C library, then a wheel per Python and TF version) would keep results
identical but means owning a fragile build forever. Not planned.

The plan is to **replace Essentia on every platform**, not only on Windows: two engines would give the same file
a different BPM or key on different machines. The replacement can be built and checked on a Mac against
Essentia before any Windows machine is involved.

### The plan: replace Essentia one piece at a time, without changing any result

Loudness and resampling are already done this way (below): a Rust copy of Essentia's own code, bit-identical on
the whole test collection. That changed the picture. A float32 algorithm ported operation for operation,
including where Essentia's arm64 build fuses multiply-adds, gives Essentia's exact bits, so BPM and key can be
ported **exactly**, not "close". Libraries that compute something similar (librosa, madmom, `samplerate`,
`rubato`, `symphonia`) are ruled out: they change results.

One exception, decided in November 2026: **accuracy to the real result comes before Essentia's bits**. Where
Essentia's macOS build calls a float libm function that is a float step off on some inputs (`log10f`, `logf`,
`exp10f`, `sinf`, `cosf`, `expf`, `atan2f`), the Rust code computes it in double with the `libm` crate (a port of
musl's) and rounds to float: the nearest float, the same bits on every platform (`dsp/src/math.rs`). Those steps
then differ from Essentia by a float step on some values, and `dsp/check.py` passes them within a tolerance
(`TOL`; the BPM within its gate) and counts them as "close". Everything else stays bit for bit, as the check that
the port has no bugs.

What Essentia bundles, and what each piece needs (versions read from the macOS wheel, `essentia/.dylibs`):

| Job | Essentia now | Replacement | Accuracy target |
|---|---|---|---|
| Loudness | `LoudnessEBUR128` | Rust (`dsp/`) | **done**, bit-identical |
| Resample to 44.1 kHz | `Resample(quality=1)`, libsamplerate 0.2.2 | Rust | **done**, bit-identical |
| Mono mix | `MonoMixer` | Rust | bit-identical |
| Resample to 16 kHz | `Resample(quality=4)` (libsamplerate linear) | Rust | bit-identical |
| Decode | `AudioLoader`: FFmpeg 2.8 (libavcodec 56, 2015) + libswresample 1.2 | PyAV (current FFmpeg, wheels for every platform) | **done**: bit-identical on 507 of 508 files, the other measured (stage 2) |
| Mel front end | `TensorflowInputMusiCNN`, `FrameGenerator`; FFTW 3.3.10 float, `FFTW_ESTIMATE` | Rust, with FFTW's own codelets ported | **done**: bit-identical but a more exact `log10` (stage 3) |
| Neural nets | `TensorflowPredict*` on TensorFlow 2.15.0 | plain `tensorflow==2.15.0` (onnxruntime tried: not identical) | **done**: bit-identical (stage 4) |
| Key | `KeyExtractor(profileType="edma")` | Rust port, FFTW's codelets for its sizes | **done**: bit-identical but more exact libm (stage 5) |
| BPM | `RhythmExtractor2013(method="multifeature")` | Rust port, FFTW's plans for every power of two to 2^22 | **done**: bit-identical but more exact libm (stage 6) |

Essentia is AGPL-3.0, and so is this repo, so porting its code line by line is fine. FFTW (GPL-2.0+) can be
linked into an AGPL program too.

**The rule for every stage.** Each replacement goes in behind the same switch as loudness and resampling: the
Rust or Python copy is used when it's installed, Essentia otherwise. Essentia stays installed as the reference
until the last stage. `dsp/check.py` grows a check per stage and runs on test signals, every track of the test
collection and the mix recordings, comparing per track, never averages. A stage ships only when it passes. If
it passes only within a tolerance, `CACHE_VERSION` is bumped and the collection re-analysed. Otherwise nothing
changes for anyone. Compare on a Mac: the Rust code follows the Mac build's maths (see loudness below).
Every stage also times the old and the new step on the same files (on mains power, warm file cache, first
track dropped as warm-up) and adds a row to the speed table below. A stage that is slower says so there.

**Speed, step by step** (M1 Pro, mains power; per step, not the whole analysis):

| Step | Essentia | Replacement | Change | Measured on |
|---|---|---|---|---|
| Loudness | 1.4 s per track, 18.4 s per 65-min mix | Rust: 0.2 s, 2.5 s | 6.5–7.5x faster | 469 tracks, 3 mixes |
| Resample to 44.1 kHz (48 kHz files) | 19.7 s per 65-min mix | Rust: 3.8 s | 5.1x faster | 34 files |
| Mono mix | 0.010 s per 6-min track, 0.12 s per mix | numpy: 0.008 s, 0.09 s | 1.3x faster (tiny) | 10 tracks, 1 mix as FLAC and MP3 |
| Resample to 16 kHz (models) | 0.055 s per 6-min track, 0.60 s per mix | Rust: 0.055 s, 0.61 s | same (one sequential walk) | same files |
| EffNet with its mel input | 1.15 s per 6-min track, 9.2 s per mix | Rust mels: 0.74 s, 7.7 s | 1.2-1.8x faster | same files |
| MAEST's mel input (90 s of audio) | 0.043 s | Rust: 0.002 s | 20x faster (tiny) | same files |
| Decode | 80 ms per minute of audio (0.47 s per 6-min track, 4.7–5.5 s per mix) | PyAV: 58 ms (0.42 s; 2.0 s FLAC mix, 4.8 s MP3 mix) | MP3 1.15x, FLAC 2.4x faster; mix peak memory 5.6 → 1.8 GB | 10 tracks, 1 mix as FLAC and MP3 |
| EffNet | 0.74 s per track (median) | TF 2.15: 0.76 s; onnxruntime: 0.72 s | same | 58 tracks |
| Heads (10) | 0.01 s | TF 2.15: 0.01 s; onnxruntime: 0.02 s | same | 58 tracks |
| MAEST | 2.64 s per track | TF 2.15: 2.64 s; onnxruntime: 3.08 s | same; onnxruntime 17% slower | 58 tracks |
| Model loading | 0.1 s | TF 2.15: 0.3 s; onnxruntime: 0.3 s | same | |
| Key | 0.10–0.19 s per 5–8-min track, 1.49 s per 63-min mix | Rust: 0.016–0.029 s, 0.24 s | 5.5–8x faster | 5 tracks, 1 mix |

Stage 0's PyAV decode was 12% slower than Essentia because of its Python side (a numpy array per frame, then a join
and a conversion). Stage 2 copies each frame's raw bytes and converts about a million samples at a time into one
array, and lets FLAC and ALAC decode on several threads (same bits). Now it's faster than Essentia on every file.

**Stage 0: two probes before any code. Done (October 2026), both passed.**
- *Decoding*: PyAV 18.1 (FFmpeg 8) against `AudioLoader`, sample for sample, on the whole test collection, 38
  mix recordings and 39 made-up files in other formats. What `AudioLoader` really does, found on the way:
  - **MP3 goes through FFmpeg's fixed-point decoder** (`mp3`, not `mp3float`): 16-bit samples, clipped at full
    scale. Current FFmpeg's fixed-point decoder gives the same bits; its float decoder does not (not on the
    16-bit grid, peaks above 1.0).
  - **Mono files come out as left = signal, right = silence**, not copied to both channels. `MonoMixer` then
    takes the left channel, but loudness measures a silent right channel: a mono file reads about 3 dB quieter
    than the same audio as stereo. Keep it (results must not change); fixing it is a separate decision.
  - AAC and Opus keep the encoder's priming samples (FFmpeg 2.8 didn't trim them): decode with
    `flags2=+skip_manual`; Opus then also needs its end trimmed to Essentia's length (trimmed length + 312).
  - A damaged packet is skipped, as FFmpeg does, and decoding goes on.

  Results: **468 of the 469 collection tracks, all 38 mixes, and every WAV, AIFF, FLAC, ALAC and MP3 test file
  (16/24/32-bit float, 48 kHz, mono) bit-identical**, with the same length and start. The exception is one MP3
  with about 1 KB of junk after its cover art: FFmpeg 2.8 decodes one extra 1152-sample frame (26 ms) from it,
  current FFmpeg skips it; every sample after that frame is identical. AAC, Vorbis and Opus: same length,
  about half the values differ in the last bit (at most 3.6e-7, about -130 dB), from the rewritten decoders.
  The 5.1 FLAC was left out (`AudioLoader` refuses it; it goes through the ffmpeg CLI already).
- *Neural nets*: Python `tensorflow==2.15.0`, fed the exact tensors Essentia's TensorFlow got, on 59 tracks
  (every 8th of the collection): **EffNet, all 10 heads (genre, 5 moods, approachability, engagement,
  instruments, voice) and MAEST (predictions and embeddings) bit-identical**, about 267 million values. One
  graph run per tensor, as the analyzer does. TF 2.15 has wheels for macOS arm64 (macOS 12+) and x86_64,
  Linux x86_64 and aarch64, and Windows x86_64, for Python 3.9-3.11 only.

**Stage 1: mono mix and the 16 kHz resample. Done (October 2026).** `analysis.mono_mix` is numpy:
`(L+R)*0.5` in float32 gives the same bits as `MonoMixer`'s `0.5*(L+R)` in double (mono files: the left channel).
`track_analyzer_dsp.resample_linear` is libsamplerate 0.2.2's linear converter as `Resample(quality=4)` calls
it, used by `analysis.resample_linear` for the models' 16 kHz input. It needs the fused multiply-add in
`x0 + t*(x1 - x0)`, as Essentia's arm64 build has it: the plain form passed every test signal but was 1 sample
off (7e-15) in 62.9 million on a 65-minute 48 kHz mix. Bit-identical on the test signals and on all 469
tracks and 39 mix recordings (`dsp/check.py`). Same speed as Essentia (speed table). After this,
`load_audio` only calls Essentia to decode.

**Stage 2: decoding** with PyAV. **Done (October 2026)**: `analysis.decode` (PyAV 18.1, FFmpeg 8) when PyAV is
installed, `AudioLoader` otherwise. PyAV is an opt-in extra (`uv sync --extra decode`) until stage 7, because its
Apple Silicon wheels need macOS 14 (Python 3.11+; 3.10 keeps Essentia). `decode` is used by `load_audio`, the cue code, and to read `stretch()`'s
Rubber Band output. `dsp/check.py --steps decode` checks it on test files made with the ffmpeg command (8/16/24/32-bit
and float WAV, AIFF, FLAC up to 96 kHz, ALAC, MP3 with and without a Xing frame, mono, 5.1) and on every file given.
- **507 of 508 files bit-identical**: every collection track but one, the 31 mix recordings, and the 5.1 FLAC (PyAV's
  downmix gives the same bits as the `ffmpeg -ac 2` the Essentia path uses). Also every test file except AAC,
  Vorbis and Opus (last-bit differences as in stage 0; FFmpeg's own Vorbis encoder's files also come out 768
  samples shorter: current FFmpeg trims the end padding, the start lines up).
- **The exception**, one MP3: FFmpeg 2.8 decodes the file's LAME Info header frame as 1152 samples of audio;
  current FFmpeg (and the ffmpeg command) treats it as a header. Essentia's samples are PyAV's with 1152 in front,
  bit for bit. So on this track Essentia's audio sat 26 ms late on Traktor's timeline (`traktor.audio_offset`
  assumes the header frame isn't decoded, and was checked with the ffmpeg command's decode). Full analysis both
  ways: BPM, key, top 3 genres in order, colour (position 4.34) the same; genre scores ±0.02, LUFS -9.6 → -9.7,
  BPM confidence 2.52 → 2.49. Cue suggestions moved: the kick pulse (on-beat vs between beats) reads about +30 dB in
  the intro where Essentia's read +21, and turns positive in the groove, so the grid now lines up with the kicks;
  one cue added (bar 24), one dropped (bar 64), names changed. The analyses of AAC, Vorbis and Opus test files
  (9 files) differ in at most one rounded value each.
- Speed and memory: speed table above.

What was planned for this stage: copy `AudioLoader`'s behaviour as stage 0 found it: float32 stereo at the
file's own rate, MP3 through the fixed-point decoder, mono in the left channel only, AAC/Opus untrimmed,
damaged packets skipped. The >2-channel files already go through the ffmpeg CLI (`_load_downmixed`);
PyAV's libswresample can do the same downmix, checked against the CLI. Also covers the Rubber Band output that
`stretch()` reads back.

Current FFmpeg is the target even where stage 0 found differences (one MP3; AAC, Vorbis and Opus). A newer decoder isn't more accurate to the
music: MP3 decoding is fixed by the standard, and versions differ by about one part in 10 million, far below
hearing. But FFmpeg 2.8 has years of known decoder vulnerabilities and nobody maintains it. So:
- Identical files (the whole test collection but one, all mixes): nothing to decide.
- Different files: run the full analysis with both decoders on the whole collection and the mixes, and compare per
  track: BPM, key, genre, colour, hype, and cue/loop/waveform positions. If nothing a user would see changes,
  switch, bump `CACHE_VERSION` and re-analyse once. If something does, list those tracks and decide before
  anything ships.
- Watch the MP3 start and end above all. Newer FFmpeg trims the encoder delay and padding more exactly, which
  moves the audio by up to about a thousand samples. The reference there is Traktor, not FFmpeg: the cue, loop
  and waveform code lines MP3s up with Traktor's timeline (`traktor.audio_offset`), measured with Essentia's
  decoding. If the start moves, re-measure that alignment against the Remix Deck captures, to the sample.
Building FFmpeg 2.8's decoders ourselves is the last resort, not the fallback.

**Stage 3: the mel front end. Done (October 2026).** `track_analyzer_dsp.musicnn_mels` is `TensorflowInputMusiCNN`
on every frame (`analysis.musicnn_mels`, used for MAEST's patches), and `analysis.effnet_embeddings` builds
EffNet's input as `TensorflowPredictEffnetDiscogs` does and runs the graph alone through `TensorflowPredict`.
Without the Rust module, Essentia does both as before.
- **The FFT without building FFTW.** The plan was to build FFTW 3.3.10 in CI with Essentia's options. Instead, the
  512-point real FFT is FFTW's own code ported: `fftwf_sprint_plan` shows the plan `FFTW_ESTIMATE` picks (a radix-32
  step over four generated codelets, `r2cf_16`, `r2cf_32`, `r2cfII_32`, `hc2cf_32`), and `dsp/tools/gen_fftw_codelets.py`
  translates those from FFTW's source. Essentia's FFTW was built with gcc -O3 without FFTW's FMA option, so it runs
  the codelets' plain variant and gcc fuses multiply-adds by itself, across statements; the generator models where
  (each product whose results only feed adds, taken in order) with explicit `mul_add`. The wheel's library still
  has the codelets as local symbols, so each was called directly and compared: identical on 2,000 random inputs
  each, and the whole FFT against `fftwf_execute` on 20,000. Being Rust, it gives the same bits on every platform,
  with no C compiler in CI. The twiddle factors (FFTW's split table in double, rounded to float) are a table.
- **The rest of a frame:** Hann window (zero-phase), `sqrt(re*re + im*im)`, 96 Slaney mel bands summed bin by bin,
  `x*10000 + 1`, `log10f`. Essentia's arm64 build fuses the magnitude and the band sums but not the scale and
  shift (clang's default: within one expression); the same here. The window and filter weights are read off
  Essentia (`dsp/tools/gen_musicnn_tables.py`). macOS's `log10f` isn't correctly rounded: it differs from `log10`
  in double rounded to float on 249 of the 1.07 billion floats ≥ 1 (an exhaustive scan). These were first copied
  from a table; since November 2026 the mels take the more exact `log10` (`dsp/src/math.rs`), a float step from
  Essentia's on those inputs (17 of 180,000 values on 30 s of noise; EffNet's embeddings then move by about 2e-7).
- **EffNet's input:** the signal zero-padded so the last batch of 64 patches is full (`padSignal`'s float maths),
  patches of 128 frames every 62, an incomplete last batch dropped, the padding's outputs removed. Its frames come
  from the *streaming* `FrameCutter`, whose default `silentFrames="noise"` does two things to a frame below about
  -100 dBFS: adds noise of about 1e-10 (unseeded, but it vanishes in `log10(1 + 10000·x)`, so EffNet's output is the
  same on every run), and copies the frame shifted by its left zero-padding, so a silent *first* frame loses its
  samples. That happens on 109 of the 469 collection tracks (a few samples near 1e-5 in the first 16 ms);
  reproduced (`musicnn_mels(..., streaming=True)`). MAEST's frames come from `FrameGenerator`, which does neither.
- **Checked** (`dsp/check.py --steps mel effnet`): every frame of every collection track and mix recording against
  `TensorflowInputMusiCNN`, and every track's EffNet embeddings against `TensorflowPredictEffnetDiscogs`, plus test
  signals (lengths around every patch and batch boundary, a near-silent first frame).
  **Mel frames: all 508 files bit-identical** (469 tracks, 39 mix recordings). **EffNet: bit-identical on 492**; the
  other 16 differ only in patches holding near-silent frames, by up to 2e-7, and there Essentia isn't
  reproducible itself: its noise tips roundings, so it gives a different result on each run (19 different results
  in 20 runs on one track). Ours is the noise-free one, which Essentia also gives on some runs (9 of the 16
  matched exactly when Essentia ran again). The check counts these separately. `analyze_file`'s whole output is byte-identical to the previous version on 4 tracks and a mix.
- The key and BPM ports need FFTs of other sizes: each size has its own plan and codelets, found and ported the
  same way.

**Stage 4: neural nets. Done (November 2026)**: `analysis.Graph` (= `TensorflowPredict`) and `analysis.Head`
(= `TensorflowPredict2D`) run every graph on Python TensorFlow 2.15 when it's installed, Essentia otherwise. It is an
opt-in extra (`uv sync --inexact --extra nets`) until stage 7, as PyAV is. Three things Essentia does had to be copied
to get its bits: the heads run **64 rows at a time**, the last batch shorter (one batch for the whole track differs by
up to 2e-6); `TensorflowPredict` drops an input's size-1 axes after the batch (EffNet's patches go in as
(64, 128, 96)) and pads every output to 4 axes. On Apple Silicon and Windows the `tensorflow` package is empty and
pulls in `tensorflow-macos` / `tensorflow-intel`, which uv's lock misses, so the extra names them. Both TensorFlows
load in one process without trouble. `dsp/check.py --steps nets` runs each of the 12 graphs both ways (the heads on
random embeddings of 1-300 rows and on each file's embeddings, EffNet and MAEST on the file's patches): bit-identical
on the test signals and on all 469 tracks of the test collection. `analyze_file`'s whole output is identical on 4 tracks
(one 5.1 FLAC) and a mix. Memory: one track's analysis peaks at 2.3 GB vs 2.0 GB with Essentia alone (Essentia's own
TensorFlow still loads, for key and BPM, until stage 7). The check holds every model twice per process (~5 GB), so
it runs 2 at a time.
With stages 1–3, the nets get bit-identical input, so any difference comes from the runtime alone.
- First choice: Python `tensorflow` 2.15, the same version Essentia bundles: bit-identical in stage 0. Costs:
  Python stays at 3.10-3.11 (no 3.12), and Apple Silicon needs macOS 12 (Essentia's pinned build runs on 11).
- onnxruntime 1.31 (graphs converted with `tf2onnx` 1.17, opset 17, CPU only) was tried on the same 59 tracks:
  **not identical** (with or without its graph optimisations). EffNet differs by up to 5e-6, the heads by up to
  4e-7, MAEST's predictions by up to 3e-6 and its embeddings by up to 5e-4 (fails the 1e-5 gate). Not faster
  either: MAEST 17% slower. Not used. Revisit only if TF 2.15 has to go (Python 3.12+, macOS 11), and then
  through the gate below with a re-analysis.
- Gate: every embedding and score within 1e-5 of Essentia's, and every result built from them identical on every
  track: top genre, top-5 styles in order, moods and instruments as stored (3 decimals), colour prediction, hype.
  Bit-identical needs no rescan; within the gate means bumping `CACHE_VERSION` and re-analysing (models
  retrained on the new numbers if the colour or genre models change).
- On a different CPU (Windows and Linux on x86_64) the nets' last bits differ from the Mac's whatever runtime
  is used. That's already true of Essentia on Linux today. The DSP stages don't have this problem.

**Stage 5: key. Done (November 2026)**: `track_analyzer_dsp.key_edma` (dsp/src/key.rs) is KeyExtractor(profileType
"edma") of Essentia 2.1b6.dev1177 (commit 1d1cc983, the wheel's: 1177 commits after v2.1_beta5), used by
`analysis.key_of` when installed. Streaming FrameCutter 4096/4096 (frames start at -2048 + 4096k while inside the
signal), Hann window (normalized, zero-phase; read off Essentia), the 4096-point FFT (FFTW's plan with `r2cf_128` in
place of `r2cf_16`, checked against the wheel's `fftwf_execute` on 20,000 frames), SpectralPeaks, SpectralWhitening,
HPCP (12 bins, 4 harmonics), and the streaming Key's mean HPCP against the edma profiles. Found on the way:
- clang turned `pow(10, x)` into `exp10f` and `pow(2, x)` into `exp2`, and Essentia's own `log2` is `logf(x) / ln 2`
  in double; the Rust code calls the same functions.
- SpectralWhitening's envelope loop was vectorised (4 floats x 4) with in-order sums: inside whole blocks of 16 the
  product is rounded before it's added, the scalar tail fuses `wavg += energy*weight`. Key's std sums unfused,
  its correlation fused. Each was found from the data (hundreds to thousands of frames) and then held on all of them.
- The streaming FrameCutter adds unseeded noise to silent frames, but such a frame's spectrum stays under SpectralPeaks'
  1e-4 threshold (|X| <= ||x|| * ||w|| < 5e-5, noise included), so it has no peaks and the noise can't reach the key.

`dsp/check.py --steps key`: bit-identical key, scale and strength on 63 test signals and on all 469 tracks and 41 mix
recordings, every 2-minute segment of the 34 over 12 minutes included. 5.5–8x faster (speed table).

The libm functions it needs (`logf` in `log2`, `log10f`, `cos` in HPCP's weights, `exp10f`) were first macOS's,
from tables (dsp 0.4.0: 13,590 inputs for `logf`, 506 for `log10f`, 6 for `cos`, and 1.1 million for `exp10f`, whose
`powf(10, x)` is one float step off on 0.1% of inputs). Since November 2026 they are computed in double with the
`libm` crate and rounded (`dsp/src/math.rs`), and `log2` is `log2` itself: more exact, the same bits everywhere, and a
little faster. On 63 test signals the key and scale stay Essentia's and the strength moves by at most 3e-7. The
constants (HPCP's harmonic table and its `exp2` factors) are stored as Python computes them.
Gate (decided): key and scale identical on every track and every mix timeline segment, and strength within
0.01, matching the BPM rule; the aim is bit-identical.

**Stage 6: BPM. Done (November 2026)**: `track_analyzer_dsp.rhythm_multifeature` (dsp/src/bpm.rs) is
RhythmExtractor2013(method "multifeature") of the same Essentia build, used by `analysis.rhythm` when installed: five
onset functions (RMS, complex, mel flux, beat emphasis, information gain), five TempoTapDegara trackers,
TempoTapMaxAgreement, and the BPM from the beat intervals. Found on the way:
- The trackers' autocorrelations (Essentia's unbiased AutoCorrelation: zero-padded to the next power of two of
  twice the length, r2c, |X|², c2r, divided by the size, then by size − lag) go through FFTs as long as the whole
  track's onset function. A direct sum in double is not FFTW's rounding and moved the confidence on short files and
  one track. So `dsp/src/fftw.rs` ports FFTW 3.3.10's `FFTW_ESTIMATE` plans for every power of two from 2 to 2^22
  (about 3 h 20 min of audio), r2c and c2r, read off the wheel's FFTW with `fftwf_sprint_plan`: direct codelets to
  128 points, `rdft2-ct-dit` / `rdft-ct-dit/dif` with radix 16 or 32 above, a complex DFT (radix 2 or 4,
  `dft-ct-dit` with `dftw-genericbuf` for the large radices) from 2^20. The twiddles come from FFTW's own sqrt(n)
  trig table (macOS libm's doubles, `dsp/tools/gen_bpm_tables.py`). Every size is bit-identical to the wheel's
  `fftwf_execute` on random inputs, and `dsp/check.py --steps bpm` checks every size again before the files.
  Longer audio falls back to a direct sum (not bit for bit; the app never gets there).
- The five trackers draw from the process's `rand()` (seed 1 at the start of each call), and Essentia's scheduler
  runs them in the order information gain, beat emphasis, mel flux, RMS, complex. On test signals any order gives
  the same result; on real recordings exactly one of the 120 orders matched.
- Essentia can't analyse a long mix as a whole (a 127-min one stops with "OnsetDetectionGlobal: output buffer is
  full"); the app never asks it to (files over 12 min get only the 2-min segments), so the check compares segments.

`dsp/check.py --steps bpm`: bit-identical BPM, beats and confidence on the test signals and on all 469 tracks and 41
mix recordings (every 2-minute segment of those over 12 minutes). 5.5–7x faster (speed table). Gate (decided): the
whole-number BPM equal on every track and every mix segment, and confidence within 0.01; the aim was bit-identical.

The libm calls were first macOS's, from tables too (`sinf` and `cosf` on [-8, 8] for libc++'s `std::polar`, `expf`
on [-104, 0] for the trackers' HMM), except `atan2f` (the FFT phase): macOS's is one float step off on about 13% of
inputs, takes two floats and can't be tabulated. Since November 2026 all of them are computed in double with the
`libm` crate and rounded (`dsp/src/math.rs`), on every platform: more exact than Essentia's, and the same bits on
macOS, Linux and Windows, at the same speed. `hypotf` is `sqrt(x*x + y*y)` in double, as macOS computes it. The
Rayleigh and Gaussian weights are stored as Python's `exp` gives them. On the test signals 5 of 15 differ from
Essentia in bits, all with the same beats and BPM, the confidence at most 1e-6 off. Real recordings (check of
2026-11-02, all 476 tracks and 34 mixes): the same whole-number BPM on every track and every mix segment but one.
The two misses are both a mix's short last segment, where the set ends: VDJ- (1).mp3 segment 23 (63 s), 149.99
against Essentia's 150.82, with the set at 149.97 and 150.03 in the two segments before; and VDJ-.mp3 segment 29
(21 s), the same 48 beats and BPM, confidence 2.979 against 2.989. Both come from libm alone: with macOS's float
libm in math.rs instead, bpm.rs gives Essentia's result bit for bit on both. One float step in an onset function
tips a tracker's close call either way; where it tipped, ours is the BPM the set was playing.

**Stage 7: drop Essentia. Done (2026-11-02).** `track-analyzer-dsp` (prebuilt wheels), PyAV and TensorFlow
2.15 are required dependencies; `essentia-tensorflow` is only in the `check` dependency group (`uv sync --inexact
--group check`), which nothing but `dsp/check.py` uses. `analysis.es()` and every Essentia fallback are gone (the
"Essentia otherwise" in the stages above is history). The `check` group stays as the reference the Rust code is
checked against whenever `dsp/` changes; a normal install never downloads it.

End-to-end check: `analyze_file`'s whole output, new code against the code before stage 7 with the Rust module,
PyAV and TensorFlow hidden (so Essentia did every step), on all 469 tracks and 41 recordings (mix timelines
included), each in its own empty cache. 502 of 510 files identical. The other 8:
- *Chris Lake "Savana"*: the MP3 whose second Info frame FFmpeg 2.8 decoded as audio (stage 2); ours starts where
  Traktor's timeline does. Style scores up to 0.025, colour position 0.03, same BPM and key.
- *VDJ- (1).mp3, segment 23*: 150 against 151, the libm tip of stage 6 (ours is the set's tempo).
- *Two short VDJ recordings (15-17 s) and 5 tracks*: a different BPM on the recordings (113 against 136, 125
  against 123) and BPM confidence on the tracks (0.01-0.04). Essentia's `RhythmExtractor2013` gives its result
  only on the first call in a process; later calls carry state over and drift (ten calls on one of the recordings:
  80 to 172 BPM; on whole tracks the same BPM, confidence 1.146 then 1.11). Ours gives that first call's result
  bit for bit on every call, so ours doesn't depend on which files a worker analysed before.

Analysis time over the 510 files, both passes run side by side with 2 workers each: Essentia 13,374 s, ours
9,672 s (28% less). `uv sync` now works on Windows; the rest of this file (Traktor, paths, launcher) is the
Windows work.

**What changes for users.** On macOS: nothing in the results; analysis gets faster (below). On Linux: the DSP
numbers become the Mac's. Essentia's Linux build doesn't fuse multiply-adds, so its loudness already differs
from the Mac's by up to ~0.1 LU (and BPM/key may differ in rare cases); the Rust code gives the same numbers on
every platform. The install swaps Essentia (with its own TensorFlow and FFmpeg 2.8, about 460 MB) for Python
TensorFlow 2.15 (about 950 MB on Apple Silicon) and PyAV: about twice the size. Apple Silicon then needs macOS 14 (PyAV 16 and newer; TF alone would need 12), and Python 3.11 (PyAV 18 has no 3.10 wheels; TF 2.15 none for 3.12).

**Risks, biggest first.**
1. *Decoder differences*: one MP3 in the test collection (its header frame, now decoded as Traktor's timeline
   assumes), plus last bits of AAC, Vorbis and Opus (stage 2).
2. *TF runtime bits*: none with TF 2.15 (stage 0). onnxruntime differs (stage 4) and isn't used.
3. *FFTW*: no longer a build risk (stage 3 ports FFTW's codelets instead of building FFTW). The key and BPM
   ports need the plans for their FFT sizes, each checked against the wheel's FFTW.
4. *Size of the BPM port.* Done (stage 6): the check found every slip, down to the trackers' `rand()` order.

### Rust for the parts that get rewritten

Where the time goes now, on an M1 Pro on mains power (each step timed alone, models loaded and warmed up;
7 tracks of 3–8.5 min from the test collection, and one 65-minute 48 kHz FLAC mix):

| Step | 3-min track | 5.5-min track | 8.5-min track | 65-min mix | What it is |
|---|---|---|---|---|---|
| BPM (`RhythmExtractor2013`) | 1.7 s | 3.1 s | 4.8 s | (per segment) | DSP, single-threaded C++; Rust 0.5-0.7 s (stage 6) |
| MAEST | 2.7 s | 2.7 s | 2.7 s | 2.7 s | neural net, always 3 patches of 30 s; cached, so rescans skip it |
| Loudness (`LoudnessEBUR128`) | 0.8 s | 1.4 s | 2.2 s | 18.4 s | DSP, two IIR filters and windowed means |
| EffNet + styles | 0.8 s | 1.2 s | 1.5 s | 9.5 s | neural net |
| Decode + resample | 0.3 s | 0.6 s | 0.9 s | 26.0 s | FFmpeg, libsamplerate (a 48 kHz file is resampled twice) |
| Key | 0.07 s | 0.13 s | 0.20 s | (per segment) | DSP |
| Mood, instrument and extra heads | 0.07 s | 0.08 s | 0.09 s | 0.34 s | small neural nets on the embeddings |
| Timeline: BPM + key per 2-min segment | | | | 9.7 s | 33 segments over 5 processes |
| Cue bars + waveform (`cues._spectra`, `cues scan` only) | 0.6 s | 1.0 s | 1.6 s | | its own decode + numpy FFTs |

BPM grows with the track's length (about 0.55 s per minute of audio), loudness about 0.27 s per minute,
EffNet about 0.2 s per minute; MAEST is fixed. On a typical track the DSP (BPM, loudness, key) is about half of
the analysis and the neural nets a little less. On a mix, decoding, resampling and loudness are two thirds.

Rust doesn't make the neural nets faster: TensorFlow is already optimised C++ (and onnxruntime, which Rust's
`ort` crate wraps, was no faster here; stage 4). The DSP is where Rust helps, and the rewrite needs new code for most of it anyway. Rust is
the natural language for that code: it runs as fast as C++, and PyO3 + maturin build one wheel per platform
(Windows, macOS, Linux) from one source, in CI, without the build pains that rule out Essentia on Windows.

Candidates, best first:
- **BPM port: done** (stage 6). Bit-identical, 6.4-6.9x faster on tracks (5 min: 2.76 s → 0.41 s; 8 min:
  4.56 s → 0.71 s) and 5.5x on a 63-min mix as a whole (36 s → 6.5 s). Mixes gain the most: the rhythm runs
  again for every 2-minute timeline segment.
- **Loudness: done** (`dsp/`, `track_analyzer_dsp.loudness_ebur128`, used by `analysis.loudness()`). A line-by-line
  copy of Essentia's LoudnessEBUR128: the same float32 4th-order IIR, frame cutting and in-order sums, with the
  3 s / 400 ms windows computed in parallel. Bit-identical to Essentia on all 469 tracks of the test collection
  and 3 mixes at 48 kHz (every short-term value, integrated and range); 6.5–7.5x faster (1.4 s → 0.2 s per track,
  18 s → 2.5 s per mix). Without the module, Essentia does it.
  The match needs fused multiply-adds where Essentia's arm64 build has them (the filter coefficients and
  `b*x - a*y` in the filter loop); the plain-maths version is off by up to 0.12 LU, because the float32
  4th-order filter is that sensitive. So Essentia's own Linux x86_64 build (no FMA) likely differs from the Mac
  by that much already; the Rust module gives the Mac's numbers on every platform (`mul_add` is exact
  everywhere; on x86_64 it may call the C library's `fmaf`, check its speed in CI).
- **Key port** (0.17 s). Already fast; Rust only so it sits with the BPM code (shared spectral peaks).
- **The mel front end: done** (stage 3), for the FFT the key and BPM ports share. Speed: table above.
- **Resampling: done** (`track_analyzer_dsp.resample_sinc_medium`, used by `analysis.resample_medium()` for the
  44.1 kHz copy in `load_audio` and the cue code). A port of libsamplerate 0.2.2's medium sinc as Essentia calls
  it (`src_simple`, the whole signal at once). libsamplerate walks the input once through a ring buffer; that
  walk is replayed step for step (positions only) on one thread while the output samples, each a dot product
  that depends only on its position, run on the other cores. Bit-identical to Essentia on every 48 kHz file
  (a track and the mix recordings) and on test signals at 8-192 kHz, up and down, 1 sample to 37 s. A 65-min mix:
  19.7 s → 3.8 s. Fused or plain multiply-adds give the same output here (the sums are double, rounded to float
  at the end), so the plain form is used. The 16 kHz copy for the models (linear, 0.6 s on a mix) stays Essentia's.
- **Cue spectra** (1.0 s). Mostly the second decode and FFTs; decoding once and sharing the audio with the
  analysis saves more than Rust would (plain Python change). `realfft` in Rust would only make the FFTs faster.

Don't use Rust for these:
- **Decoding** with `symphonia`: its MP3 decoder and gapless handling aren't ffmpeg's, so samples and the
  Traktor timeline offsets would change. Keep ffmpeg.
- **Resampling** with `rubato`: different filters from libsamplerate, so the models get different input.
  libsamplerate's own algorithm is copied instead (above).

Wins that need no Rust, with Python TensorFlow (stage 4); each checked for identical results before use:
- **One model copy per scan.** Each `scan` worker is a process holding its own models (1.5–2.5 GB with MAEST),
  which is why the worker count is capped at 5. A TensorFlow session can be shared by threads in one process
  (`Session.run` releases the GIL), and the Rust DSP code runs outside the GIL too. Then the models load once
  and more tracks run at a time on the same RAM. **Verify** the outputs stay bit-identical with runs in parallel.
- **MAEST in one batch** isn't possible with this graph (batch size fixed at 1); the 3 patches stay one after
  another. onnxruntime could re-export it with a free batch size, but it isn't identical (stage 4).
- **Not** GPU / Neural Engine back ends (Metal, Core ML, DirectML): they may compute in float16 and change the
  scores.

Rules, as for every speed-up here: results identical to before, or within float rounding and checked over the
whole test collection (BPM and key exactly equal per track; LUFS and scores within float tolerance). A
different summation order can tip a peak pick in rare cases, so compare per track, not averages. Nobody needs
Rust to install: `.github/workflows/dsp-wheels.yml` builds wheels for macOS (arm64, x86_64), Linux x86_64 and
Windows x86_64 and attaches them to a release on a `dsp-v*` tag; `pyproject.toml` installs those (the `dsp` index).

## Traktor

Traktor runs on Windows (not on Linux), so the Traktor half of the tool is what a port really adds.

- **Collection location.** `traktor.find_collection()`: `--nml`, else the one chosen on the Setup tab
  (`data/settings.json` → `traktor_collection`; Browse… opens the system's file dialog from the server, since a browser
  never gives a page a file's path), else the newest `Native Instruments/Traktor*/collection.nml` in every
  `traktor.documents_dirs()`: `~/Documents`, and on Windows the real Documents folder (`SHGetKnownFolderPath`, which
  follows OneDrive backup and Properties → Location) and `%OneDrive%\Documents` (seen 2026-11-02:
  `C:\Users\<user>\Documents\Native Instruments\Traktor 4.4.2`; still open: OneDrive may keep files as online-only
  placeholders). History files (`traktor.traktor_glob`) use the same folders; recordings (`traktor.recording_dirs()`) come from the .tsi.
- **Track paths.** `traktor.location_paths()` turns an NML `LOCATION` (`VOLUME`, `DIR="/:Users/:me/:Music/:"`, `FILE`)
  into `/Users/…` or `/Volumes/<VOLUME>/…`. On Windows `VOLUME` is the drive letter with its colon (seen 2026-11-02 in a
  Traktor Pro 4 collection: `VOLUME="C:" VOLUMEID="f21b7ddb"`, `DIR` in the same `/:` form as on the Mac), so the
  path is `C:\Users\me\Music\x.mp3`. A playlist's `PRIMARYKEY KEY` is VOLUME + DIR + FILE, as on the Mac:
  `C:/:Users/:me/:Music/:x.mp3`. Every lookup between Traktor's entries
  and `collection.db` paths goes through this. **Done** (2026-11-02): a drive-letter `VOLUME` gives the Windows
  path (decided by the VOLUME, not the platform, so a Mac reads a Windows collection the same way); playlists follow,
  as their keys are looked up through the collection's own entries. All 417 tracks and every playlist entry of the
  Windows collection map to their `C:\` paths, and the Mac's results are unchanged (old and new code on the Mac
  collection: identical). Still open: network drives (`\\server\share`); their `VOLUME` form is unknown.
- **Case.** Windows paths ignore case. Folder checks (`collection.under()`: excluded folders, recordings, the
  scan's "gone" check, the page's skip list) ignore case and accept `/` or `\` on Windows (done 2026-11-02). Single
  tracks are still matched as exact strings: both sides come from the file system's own spelling (Traktor's import,
  the scan's `os.walk` under a `resolve()`d folder), so they agree. A folder renamed only in case after Traktor
  imported it would not match until Traktor relocates it.
- **Settings paths.** `traktor.mac_path()` converts the `.tsi`'s colon paths (`Macintosh HD:Users:Shared:…`). Windows
  Traktor writes plain Windows paths (seen 2026-11-02: `C:\Users\me\Music\Traktor\Samples`, sometimes with a
  trailing `\`; Recordings on `D:\DJing\…`). **Done** (2026-11-02): `mac_path` returns them as they are (trailing
  `\` dropped), and `recording_dirs` never skips a whole drive. The list
  entry `Browser.Dir.Music` (Type 7) separates its parts with a literal `\b` (`C:\bUsers\bme…`); we don't read it. Used for
  the sample folder (`web.sample_root()`) and the folders `scan --traktor` skips.
- **Is Traktor running?** **Done** (2026-11-02): `traktor.running_state()` reads `tasklist /FO CSV /NH` on Windows
  (any image named `traktor*.exe`; Traktor Pro 4's is `Traktor Pro 4.exe`, seen in Task Manager 2026-11-02) and `pgrep` elsewhere. When the check fails (no process list, an error) it returns None, and
  `check_closed` treats that like the container: it asks in the terminal or on the page, or needs
  `TRACK_ANALYZER_TRAKTOR_CLOSED=1`, and refuses otherwise. Before, a failed check meant "closed", so on Windows
  every writer would have edited `collection.nml` under a running Traktor, which overwrites it on quit.
- **NML text.** Python on Windows defaults to the ANSI code page, so accented names would be garbled or the
  write would fail. **Done**: every NML and `.tsi` read and write passes `encoding="utf-8"`, and so do the tempo
  view's and Lexicon's state files (which hold paths); jobs started from the page run with `PYTHONUTF8=1`, so
  their output reaches the page as the UTF-8 it's read as. The launcher should set `PYTHONUTF8=1` too.
- **Line endings.** `read_text()` turns `\r\n` into `\n` and writing puts `\n` back. Windows Traktor Pro 4 writes LF
  (seen 2026-11-02 in the collection and the `.tsi`; UTF-8, no BOM), so this is safe as it is. Had it been CRLF, every write would change every line ending and the backup/undo SHA-1 check (`.written-sha1`) would
  report every file as changed. Read and write with `newline=""` so the edits stay surgical.
- **Replacing files.** `os.replace` (the `.tsi` write, `traktor.py`) fails on Windows if another program holds the
  file open without delete sharing: antivirus, OneDrive, maybe Traktor itself. Test with Traktor closed and open;
  a failed replace must leave the original untouched and say why.
- **MODIFIED stamps.** `traktor.file_stamp()` uses the file's mtime; NTFS mtimes are fine (**verify** that the
  seconds match what Traktor writes).

## Paths inside the code

Paths are stored as `str(Path)` strings and compared as strings. On Windows that means backslashes:

- Folder matching (`_under`, the scan's exclude list, the "gone" check, `jobs.py`'s skip check) assumed `/`.
  **Done** (2026-11-02): all go through `collection.under()`.
- `collection._missing_for_good()` knows macOS `/Volumes/<disk>` and Linux `/media`, `/run/media`, `/mnt` for
  unplugged drives. **Done**: on Windows a missing drive letter or network share means unplugged, not deleted.
- `collection.nfc()` composes accented names only where a file has that name (NTFS doesn't normalise),
  so it already behaves on Windows.
- `clips.py` puts previews in `/tmp` when it exists, else the system temp folder: fine.
- Paths over 260 characters need long-path support turned on in Windows.

## The web page's Setup tab

- **Stopping a job.** **Done** (2026-11-02): on Windows each job starts with `CREATE_NEW_PROCESS_GROUP` and Stop
  sends its group `CTRL_BREAK_EVENT` (`jobs._interrupt`); the job turns SIGBREAK into KeyboardInterrupt
  (`jobs.child_signals`), so a scan saves what it has as with Ctrl-C, and pool workers ignore it as they ignore
  SIGINT. The hard stop after 20 s is `taskkill /T /F` (the job and everything it started); also the fallback when
  Ctrl-Break can't be sent (no console). macOS/Linux unchanged: own session, SIGINT, then SIGTERM.
  `tests/test_jobs.py` checks it on both.
- **Installing tools.** The Setup tab installs ffmpeg and rubberband with Homebrew; without it, it shows
  `analysis.install_hint()`. **Done:** the Windows hint (`winget install Gyan.FFmpeg`; Rubber Band's Windows build
  from breakfastquay.com/rubberband, 3.0+ for the R3 engine, on PATH), and `analysis.find_tool()` also looks in
  winget's command links (`%LOCALAPPDATA%\Microsoft\WinGet\Links`). **Done** (2026-11-02): the Setup tab's buttons
  run `winget install Gyan.FFmpeg` (ffmpeg 9.0.2, as Homebrew's) and `dj-track-analyzer install rubberband`, which
  downloads Rubber Band's own Windows build (4.0.0, as Homebrew's; winget doesn't have it), checks its SHA-256 and
  unpacks it into `data/tools/rubberband`, where `find_tool` looks. Every ffmpeg/ffprobe call goes through
  `find_tool`, `clips.py` included.
- **Job logs.** Windows ends lines with `\r\n`; the log reader took the `\r` for a progress meter's update, so on
  Windows every log line would only have flashed by as the "live" line and the page's log stayed empty. Fixed
  (2026-11-02, found by the Windows test run): on Windows `\r\n` is a plain line end.
- **Show in Explorer** (`web._show`) already uses `explorer /select,` on Windows.

## Launcher

`Start Puppi3's Track Analyzer.command` is bash. **Done** (2026-11-02, not yet run on Windows):
`Start Puppi3's Track Analyzer.bat` does the same: opens the page if 8766 already answers, installs uv if missing
(`irm https://astral.sh/uv/install.ps1 | iex`), `uv sync --inexact`, `uv run dj-track-analyzer web`, with
`PYTHONUTF8=1`. On Windows on Arm it asks uv for x64 Python (`UV_PYTHON`), as the dsp wheel and TensorFlow have
x64 builds only. `.gitattributes` checks `.bat` files out with CRLF.

## Lexicon

Lexicon has a Windows version. `lexicon.py` needs:
- its database path for the backup before each load: `%APPDATA%\lexicon\main.db` on Windows (seen on a
  Windows install 2026-11-02; done), `~/Library/Application Support/lexicon/main.db` on a Mac;
- its track locations matched to `collection.db` paths: Windows Lexicon sends `C:/Users/…` with forward slashes
  (seen 2026-11-02 from its Local API); `lexicon._paths` turns them into `C:\Users\…` (done).
The Local API itself (localhost:48624) is the same.

## Using the computer while it scans

Each scan worker runs TensorFlow and the Rust code on every core, so a scan takes the whole CPU. On Windows every
command except `web` runs at below-normal priority (`cli.lower_priority`; its workers inherit it), so
whatever you're doing comes first and the scan gets the rest. Results don't change. Measured 2026-11-02 on two
tracks: the analysis is bit-identical with TensorFlow and Rust on 1 thread or on all 10 (only the time differs), so
giving each worker its share of the cores is safe too. Measured on a 10-core M1 Pro (10 tracks, real scan workers):
5 workers on all cores 60 s, 5 workers x 2 threads 58 s, 10 workers x 1 thread 81 s, results identical in all
three. No real gain, so not done. On Windows the gain would have to be measured on the PC itself.
No GPU: TensorFlow 2.15 has no GPU support on Windows and none for Vulkan anywhere; a GPU runtime (ONNX Runtime
with DirectML, TensorFlow's old DirectML plugin) gives results that aren't bit-identical, so it isn't used.

## Order of work

Testing without a Windows PC (2026-11-02): `tests/` runs on GitHub's Windows runners on every push
(`.github/workflows/tests.yml`): scan, tag, the Traktor write and undo on a collection in Windows Traktor's form,
the Traktor-running refusal, unplugged drive letters, UTF-8 output through pipes, and the `.bat` launcher opening
the page. What it can't check is real Traktor reading what we wrote; that stays a check on the PC before a release.

1. **Replace Essentia, on the Mac** (done 2026-11-02), in the stages above: probes, mono mix and 16 kHz resample, decoding, mel
   front end, neural nets, key, BPM, then drop Essentia. Each checked against Essentia over the whole test
   collection and the mixes before it ships. Ship on macOS and Linux before Windows, so there is one engine
   everywhere.
2. **Traktor-running check that fails closed** (`tasklist`), before anything writes on Windows (done 2026-11-02).
3. On a Windows machine with Traktor: copy `collection.nml` and `Traktor Settings.tsi` and note the `LOCATION`,
   `Browser.Dir.*` forms and line endings. Settle every **verify** above from real files. (Done 2026-11-02 from a
   Traktor Pro 4.4.2 install; still open: OneDrive Documents, network drives, MODIFIED seconds.)
4. Path mapping (`location_paths`, `mac_path`, collection search), case-insensitive matching, the `/` assumptions,
   drive letters for unplugged drives, UTF-8 and `newline=""` on every NML read and write. (Done 2026-11-02;
   `newline=""` not needed, Traktor writes LF. Tested on the Mac with the Windows files and Windows' path rules;
   a run on Windows itself is step 5.)
5. Run `traktor --dry-run`, then a real write + `traktor --undo` on a copy of the collection, with Traktor closed
   and then open (it must refuse). (Done 2026-11-02 on a Windows PC with Traktor Pro 4.4.2.)
6. Setup tab (job stop, tool installs), launcher, Lexicon. (All done 2026-11-02.)

## Stopgap: WSL2

Ubuntu under WSL2 runs the Linux build with Essentia unchanged, so the analysis results are identical and
nothing in "The blocker" is needed. It is not harder for Traktor than native: the same path mapping, with
`/mnt/c/…` in place of `C:\…`. But it has costs:

- **Reaching the Windows side.** The collection is under `/mnt/c/Users/<windows user>/Documents/Native Instruments/`
  (user name from `cmd.exe /c echo %USERNAME%` or `wslvar USERNAME`), not `~`. `pgrep` sees only Linux processes,
  so the Traktor check must call `tasklist.exe`; Show in Explorer needs `explorer.exe` with `wslpath -w`. The case,
  line-ending and `os.replace` points above apply too.
- **Slow file access.** `/mnt/c` is a network-style share into the VM: many times slower than the Linux disk for
  listing and checking files, and Windows antivirus scans each read. `scan` (stat on every file) gets clearly
  slower on a big library; analysis barely notices (one read against 10–15 s of compute).
- **Drives.** Fixed drives appear as `/mnt/<letter>`; a USB drive plugged in after WSL started may need
  `sudo mount -t drvfs E: /mnt/e`, and network shares always need mounting. An unmounted drive looks unplugged,
  so its tracks are kept (safe, but confusing). A helper that mounts every drive letter before a scan would hide this.
- **Setup.** Turning on WSL needs admin rights and a reboot, sometimes virtualization in the BIOS; some work PCs
  block it. Ubuntu 24.04 or newer (22.04's Rubber Band is older than 3.0). The launcher is a `.bat` calling
  `wsl -- ./"Start Puppi3's Track Analyzer.command"`, and errors show in a Linux terminal.
- **Resources.** WSL2 gets half the RAM by default (`.wslconfig` changes it): tight on 8 GB with Traktor open.
  The distro's disk image grows to several GB and doesn't shrink on its own.
- **MCP.** Claude Desktop on Windows would start the server as `wsl.exe -- uv run …`; works, one more layer to fail.
- **Clock.** After sleep, WSL's clock can lag Windows' for a while; the NML-changed checks and MODIFIED stamps use it.
- The web page on 127.0.0.1:8766 opens in the Windows browser (WSL2 forwards localhost), and the Lexicon API is
  reachable on localhost.
