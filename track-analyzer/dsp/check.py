"""Check the Rust module, PyAV decoding, the EffNet input and the models on Python TensorFlow against Essentia.
The analyzer no longer uses Essentia; it stays the reference here, installed with `uv sync --group check` (macOS
and Linux x86_64). Run after any change to dsp/, decode or the model graphs:

    uv run python dsp/check.py                 # test signals: resampling (sinc, linear) at 8-192 kHz, loudness, mono mix,
                                               # decoding test files in each format (made with the ffmpeg command),
                                               # the models' mel frames, EffNet's patches and batches,
                                               # every model graph on Python TensorFlow,
                                               # the key (KeyExtractor edma; mixes: every 2-minute segment too),
                                               # the BPM (RhythmExtractor2013 multifeature; the same segments)
    uv run python dsp/check.py --collection    # also every scanned track and every file given with --files
    uv run python dsp/check.py --files-from mixes.txt   # files listed one per line (names with spaces are fine)
    uv run python dsp/check.py --collection --steps linear   # only the step you changed: much faster
    .venv/bin/python dsp/check.py --collection --steps decode nets --stems <stems folder>
                                               # after scripts/dsp-rust-mac.sh: the Rust decoder against
                                               # Essentia and PyAV, the stem reader against PyAV, and the
                                               # graphs on TensorFlow C against Essentia and Python TensorFlow
                                               # (not `uv run`, which would put the release wheel back)
    .venv/bin/python dsp/check.py --collection --files-from mixes.txt --steps keycnn groove
                                               # KeyCNN and groove_genre in Rust (crates/features) against
                                               # their librosa + numpy reference, on the app's own decode
    .venv/bin/python dsp/check.py --steps cache            # cache.db through the Rust store (crates/store) against
                                               # analysis.py's sqlite3 code, on copies of the real cache.db
    .venv/bin/python dsp/check.py --collection --files-from mixes.txt --steps glue
                                               # the analysis glue in Rust (crates/analysis) against numpy,
                                               # on each file's own model outputs (docs/RUST.md stage 4a)
    .venv/bin/python dsp/check.py --collection --steps tags   # tags (crates/tags) against mutagen: copies of each
                                               # file written and untagged both ways, whole files compared,
                                               # plus synthetic files of every format (docs/RUST.md stage 5)
    .venv/bin/python dsp/check.py --steps nml   # Traktor's NML (crates/library) against traktor.py: a copy of the
                                                # real collection.nml and synthetic ones (docs/RUST.md stage 9)
    .venv/bin/python dsp/check.py --steps find-library   # settings.json and finding the library (stage 13-1)
    .venv/bin/python dsp/check.py --steps jobs           # jobs.py's options, command lines, Setup counts (stage 13-5)
    .venv/bin/python dsp/check.py --steps edits          # names, keys, edit, mygenres' pure parts (stage 13-6)
    .venv/bin/python dsp/check.py --steps smalls         # with_hype, model_files, _warnings (stage 13-7)
    .venv/bin/python dsp/check.py --steps collection     # collection.py's scan side (stage 13-2)
    .venv/bin/python dsp/check.py --steps cli            # the Rust CLI (crates/app) against cli.py (stage 14-1)
    .venv/bin/python dsp/check.py --steps native         # commands run by the Rust binary against Python (14-2)
    .venv/bin/python dsp/check.py --steps fullscan       # stage 13's closing gate: a full rescan, 8 workers, on copies
                                                         # (slow: ~40 min; --fullscan-root DIR for a smoke run)
    .venv/bin/python dsp/check.py --steps rb   # Rekordbox (crates/library) against rekordbox.py on pyrekordbox:
                                               # a copy of the real master.db and one with odd values (stage 10)
    .venv/bin/python dsp/check.py --steps ml   # the saved models (crates/ml) against sklearn: fixtures of
                                               # every estimator, the starters and yours (stage 6)
    .venv/bin/python dsp/check.py --collection --files-from mixes.txt --steps analyze
                                               # analyze_file through analyze_core (crates/analysis's pipeline)
                                               # against its Python route: the whole result and the cache rows
                                               # (docs/RUST.md stage 4b; hours, so not in the default steps)

Each step is compared bit for bit, except where ours computes libm calls more exactly than Essentia's macOS build (the
mel's log10, the key's and the BPM's: math.rs): those may differ by a float step there, so they pass within a
tolerance (TOL; the BPM within the user's gate) and are counted as "close". Prints one line per difference and exits 1
if there is any. A Rust step only replaces Essentia's while this passes on the whole test collection; run every step (the default) before a release. Most of the time goes
into Essentia's own slow steps (about a minute per hour-long mix), so check only what changed while working.
Tracks run --workers at a time; files over 12 minutes (mixes, ~1.3 GB each in memory) --mix-workers. With nets each
process holds every model twice (~5 GB; three times with TensorFlow C), so fewer run at once. Compare on a Mac: Essentia's arm64 build fuses multiply-adds that its
Linux x86_64 build doesn't, and the Rust loudness follows the Mac's (docs/WINDOWS.md).
"""

import argparse
import sqlite3
import sys
from concurrent.futures import ProcessPoolExecutor
from functools import partial
from pathlib import Path

import numpy as np

# Within these, a step whose libm calls are more exact than Essentia's passes (it differs by up to ~3e-7 on test
# signals): the mels in float steps, EffNet's embeddings and the key's strength in absolute value.
TOL = {"mel": 1, "effnet": 1e-5, "key": 1e-5}
STEPS = ("loudness", "mono", "resample", "linear", "decode", "mel", "effnet", "nets", "key", "bpm", "keycnn", "groove",
         "glue", "cache", "analyze", "tags", "ml", "train", "cv", "nml", "rb", "find-library", "collection", "colledit", "scanloop", "jobs", "edits", "smalls", "tempo", "tracklist", "tracklist-history", "tracklist-check", "tracklist-real", "mixtools", "mixreport", "clips", "clipdesc", "groove", "standalone", "standalone-real", "fullscan", "cli", "native")
# keycnn / groove (docs/RUST.md stage 3): the Rust spectrogram and every groove feature within FEAT_TOL of the reference
# (relative above 1), the same KeyCNN key. FEATURE_STATS=<file> appends each file's largest differences as JSON lines.
FEAT_TOL = 1e-5
FEATURE_STEPS = {"keycnn", "groove", "glue"}
# glue / cache (docs/RUST.md stage 4a): identical, no tolerance. cache needs no audio and runs once, in this process.
STAGE4_STEPS = {"glue", "cache", "analyze", "tags", "ml", "train", "cv", "nml", "rb", "find-library", "collection", "colledit", "scanloop", "jobs", "edits", "smalls", "tempo", "tracklist", "tracklist-history", "tracklist-check", "tracklist-real", "mixtools", "mixreport", "clips", "clipdesc", "groove", "standalone", "standalone-real", "fullscan", "cli", "native"}  # no test signals here (tags makes its own files)
SLOW_STEPS = {"analyze", "cv", "standalone-real", "tracklist-real", "fullscan"}  # only when asked for: analyze runs the whole analysis three times per file;
# standalone-real standalone.find twice on every saved mix (minutes each); cv
# (dsp/check_cv.py) the colour candidates and genre training on the real data, minutes
# Test files for decoding: (name, ffmpeg output options, rate, channels). AAC, Vorbis and Opus come out of
# current FFmpeg's rewritten decoders about 1 in 10 million different (stage 0): printed, not counted.
CODECS = [(f"{c}.wav", ["-c:a", c], sr, 2) for c in ("pcm_u8", "pcm_s16le", "pcm_s24le", "pcm_s32le", "pcm_f32le", "pcm_f64le")
          for sr in (44100, 48000)] + [
    ("s16.aiff", ["-c:a", "pcm_s16be"], 44100, 2), ("s24.aiff", ["-c:a", "pcm_s24be"], 96000, 2),
    ("s16.flac", ["-c:a", "flac", "-sample_fmt", "s16"], 44100, 2),
    ("s24.flac", ["-c:a", "flac", "-sample_fmt", "s32"], 48000, 2), ("s24-96k.flac", ["-c:a", "flac", "-sample_fmt", "s32"], 96000, 2),
    ("mono.flac", ["-c:a", "flac"], 44100, 1), ("mono.wav", ["-c:a", "pcm_s16le"], 48000, 1),
    ("5.1.flac", ["-c:a", "flac", "-sample_fmt", "s32"], 48000, 6),
    ("alac.m4a", ["-c:a", "alac"], 44100, 2),
    ("320k.mp3", ["-c:a", "libmp3lame", "-b:a", "320k"], 44100, 2), ("48k.mp3", ["-c:a", "libmp3lame", "-q:a", "2"], 48000, 2),
    ("mono.mp3", ["-c:a", "libmp3lame", "-b:a", "128k"], 44100, 1), ("cbr-noxing.mp3", ["-c:a", "libmp3lame", "-b:a", "192k", "-write_xing", "0"], 44100, 2),
]
_es = None


def es():
    """essentia.standard, quiet: the reference every step is compared against."""
    global _es
    if _es is None:
        import essentia

        essentia.log.infoActive = False
        essentia.log.warningActive = False
        import essentia.standard as standard

        _es = standard
    return _es


class EssentiaGraph:
    """analysis.Graph on Essentia's TensorflowPredict (Essentia's bundled TensorFlow)."""

    def __init__(self, pb, inputs: list[str], outputs: list[str]):
        self.outputs = list(outputs)
        self._es = es().TensorflowPredict(graphFilename=str(pb), inputs=list(inputs), outputs=self.outputs)

    def run(self, feeds: dict) -> dict:
        from essentia import Pool

        pool = Pool()
        for k, v in feeds.items():
            pool.set(k, v)
        out = self._es(pool)
        return {o: out[o] for o in self.outputs}


class EssentiaHead:
    """analysis.Head on Essentia's TensorflowPredict2D."""

    def __init__(self, pb, input: str, output: str):
        self._es = es().TensorflowPredict2D(graphFilename=str(pb), input=input, output=output)

    def __call__(self, x: np.ndarray) -> np.ndarray:
        return np.asarray(self._es(x), dtype=np.float32)


def _essentia_copy(m):
    from dj_track_analyzer import analysis as a

    return (EssentiaGraph if isinstance(m, a.Graph) else EssentiaHead)(*m.args)


LOSSY = [("aac.m4a", ["-c:a", "aac", "-b:a", "256k"], 44100, 2), ("vorbis.ogg", ["-c:a", "vorbis", "-strict", "-2"], 44100, 2),
         ("opus.opus", ["-c:a", "libopus", "-b:a", "160k"], 48000, 2)]

def _same_resample(e, dsp, x, sr, out_sr, linear=False) -> bool:
    ref = np.asarray(e.Resample(inputSampleRate=sr, outputSampleRate=out_sr, quality=4 if linear else 1)(x), np.float32)
    out = np.empty(dsp.resample_max_len(len(x), sr, out_sr), np.float32)
    k = (dsp.resample_linear if linear else dsp.resample_sinc_medium)(np.ascontiguousarray(x, np.float32), out, sr, out_sr)
    return k == len(ref) and np.array_equal(out[:k], ref)


def _same_mono(e, stereo, nch) -> bool:
    from dj_track_analyzer import analysis as a

    return np.array_equal(a.mono_mix(stereo, nch), np.asarray(e.MonoMixer()(stereo, nch), np.float32))


def _essentia_decode(e, path: str):
    """AudioLoader's (stereo, rate, channels). It refuses more than 2 channels (5.1 FLACs), so those are mixed down
    to stereo by the ffmpeg command (its standard downmix, at the file's own rate, as float) and read from that, as
    the analyzer did before PyAV."""
    import shutil
    import subprocess
    import tempfile

    try:
        stereo, sr, nch, *_ = e.AudioLoader(filename=path)()
    except RuntimeError as err:
        if "more than 2 channels" not in str(err):
            raise
        if not shutil.which("ffmpeg"):
            raise RuntimeError(f"{Path(path).name} has more than 2 channels: the ffmpeg command is needed") from err
        with tempfile.TemporaryDirectory(prefix="dsp-check-") as tmp:
            out = Path(tmp) / "stereo.wav"
            done = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-map", "0:a:0", "-ac", "2", "-c:a", "pcm_f32le",
                                   str(out)], capture_output=True, text=True)
            if done.returncode:
                raise RuntimeError(f"ffmpeg couldn't mix {Path(path).name} down to stereo: {done.stderr.strip()}") from err
            stereo, sr, nch, *_ = e.AudioLoader(filename=str(out))()
    return np.asarray(stereo, np.float32), float(sr), int(nch)


def _decode_diff(ref, path: str) -> str | None:
    """None if PyAV's decode matches Essentia's (ref) bit for bit, "header" if Essentia's is PyAV's with one MP3 frame
    in front (FFmpeg 2.8 decodes a second LAME Info header frame as audio; ours is right: docs/WINDOWS.md stage 2),
    else what differs."""
    from dj_track_analyzer import analysis as a

    x, sr, nch = a.decode(Path(path))  # the app's decoder: Rust when the module has it, else PyAV
    if hasattr(a.dsp(), "decode_audio") and (diff := _rust_vs_pyav(a, path, x, sr, nch)):
        return diff
    if (sr, nch) != ref[1:]:
        return f"rate/channels {sr:g}/{nch} vs {ref[1]:g}/{ref[2]}"
    if len(ref[0]) == len(x) + 1152 and path.lower().endswith(".mp3") and np.array_equal(x, ref[0][1152:]):
        return "header"
    if x.shape != ref[0].shape:
        return f"length {len(x)} vs {len(ref[0])}"
    if not np.array_equal(x, ref[0]):
        d = np.abs(x.astype(np.float64) - ref[0])
        return f"{int((d > 0).sum())} values differ, at most {d.max():.2g}"
    return None


def _same_bits(x, y) -> bool:
    x, y = np.ascontiguousarray(x, np.float32), np.ascontiguousarray(y, np.float32)
    return x.shape == y.shape and np.array_equal(x.view(np.uint32), y.view(np.uint32))


def _rust_vs_pyav(a, path: str, x, sr, nch) -> str | None:
    """None if the Rust decoder's output (x, sr, nch) is PyAV's bit for bit (stage 1 of docs/RUST.md), else what
    differs."""
    y, sr2, nch2 = a._av_decode(a.pyav(), Path(path))
    if (sr, nch) != (sr2, nch2):
        return f"Rust vs PyAV: rate/channels {sr:g}/{nch} vs {sr2:g}/{nch2}"
    if x.shape != y.shape:
        return f"Rust vs PyAV: length {len(x)} vs {len(y)}"
    if not _same_bits(x, y):
        d = np.abs(x.astype(np.float64) - y)
        return f"Rust vs PyAV: {int((x.view(np.uint32) != y.view(np.uint32)).sum())} values differ, at most {d.max():.2g}"
    return None


def _check_stems(path: str) -> str | None:
    """None if the Rust decoder reads the stem file as standalone's PyAV reader does, bit for bit."""
    from dj_track_analyzer import analysis as a, standalone

    try:
        mine = standalone.decode_stems(Path(path))
    except Exception as err:
        try:
            standalone.av_decode_stems(a.pyav(), Path(path))
        except Exception as err2:
            return f"both fail (Rust: {err}; PyAV: {err2}): {path}"
        return f"DIFFERENT (Rust failed: {err}): {path}"
    ref = standalone.av_decode_stems(a.pyav(), Path(path))
    if (mine is None) != (ref is None):
        return f"DIFFERENT (stems found by {'PyAV' if mine is None else 'Rust'} only): {path}"
    bad = [i for i, (x, y) in enumerate(zip(mine or [], ref or [])) if not _same_bits(x, y)]
    if bad:
        return f"DIFFERENT (stems {', '.join(str(i + 1) for i in bad)}): {path}"
    return None


def stems(root: str, workers: int) -> int:
    """Every *.stem.mp4 under root, read by the Rust decoder and by PyAV."""
    from dj_track_analyzer import analysis as a

    if not hasattr(a.dsp(), "decode_stems"):
        print("stems: skipped (this track_analyzer_dsp has no Rust decoder: scripts/dsp-rust-mac.sh builds one)")
        return 0
    paths = sorted(str(p) for p in Path(root).rglob("*.stem.mp4"))
    print(f"stems: {len(paths)} files, {workers} at a time", flush=True)
    bad = 0
    with ProcessPoolExecutor(workers) as ex:
        for i, msg in enumerate(ex.map(_check_stems, paths), 1):
            if msg:
                print(msg, flush=True)
                bad += msg.startswith("DIFFERENT")
            if i % 25 == 0 or i == len(paths):
                print(f"[{i}/{len(paths)}] stem files checked", flush=True)
    print(f"stems: {len(paths) - bad} of {len(paths)} identical" + (f", {bad} different" if bad else ""))
    return bad


def test_files(e) -> int:
    """Encodes a noise + sine test signal in each format with the ffmpeg command, decodes both ways."""
    import shutil
    import subprocess
    import tempfile

    from dj_track_analyzer import analysis as a

    if not shutil.which("ffmpeg"):
        print("decode test files: skipped (no ffmpeg command to make them)")
        return 0
    rng = np.random.default_rng(2)
    bad = 0
    with tempfile.TemporaryDirectory(prefix="dsp-check-") as tmp:
        for name, opts, sr, ch in CODECS + LOSSY:
            n = int(sr * 20.3)
            t = np.arange(n) / sr
            x = (0.25 * rng.standard_normal((n, ch)) + 0.6 * np.sin(2 * np.pi * 440 * t)[:, None]).astype(np.float32)
            x[n // 2: n // 2 + 500] *= 2.2  # peaks over full scale: MP3's clipping, float formats' >1.0
            src, out = Path(tmp) / f"{name}.src.wav", Path(tmp) / name
            a._write_float_wav(src, x, sr)
            made = subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), *opts, str(out)],
                                  capture_output=True, text=True)
            if made.returncode:  # an encoder this ffmpeg build lacks
                print(f"decode {name}: skipped (ffmpeg couldn't make it: {made.stderr.strip().splitlines()[-1]})")
                continue
            diff = _decode_diff(_essentia_decode(e, str(out)), str(out))
            if diff and (name, opts, sr, ch) in LOSSY:
                print(f"decode {name}: {diff} (newer decoder, expected)")
            elif diff:
                bad += 1
                print(f"decode DIFFERENT: {name} ({diff})")
    print(f"decode test files: {'all identical' if not bad else f'{bad} different'}")
    return bad


def _essentia_mels(e, x):
    tf = e.TensorflowInputMusiCNN()
    return np.array([tf(f) for f in e.FrameGenerator(x, frameSize=512, hopSize=256, startFromZero=False)],
                    np.float32).reshape(-1, 96)


def _float_steps(mine, ref) -> int:
    """How many floats apart two float32 arrays of one shape are, at most (0: the same bits)."""
    def order(v):
        i = np.asarray(v, np.float32).view(np.int32).astype(np.int64)
        return np.where(i < 0, -(i & 0x7FFFFFFF), i)
    return int(np.abs(order(mine) - order(ref)).max()) if np.size(mine) else 0


def _mels_diff(e, dsp, x) -> str | None:
    """track_analyzer_dsp.musicnn_mels vs TensorflowInputMusiCNN on every FrameGenerator frame: None if the same bits,
    "close" within TOL, else what differs."""
    x = np.ascontiguousarray(x, np.float32)
    out = np.empty((dsp.musicnn_frame_count(len(x)), 96), np.float32)
    ref = _essentia_mels(e, x)
    if dsp.musicnn_mels(x, out) != len(out) or out.shape != ref.shape:
        return f"{len(out)} vs {len(ref)} frames"
    n = _float_steps(out, ref)
    return None if n == 0 else "close" if n <= TOL["mel"] else f"up to {n} float steps apart"


_effnet = {}


def _effnet_ref(e):
    from dj_track_analyzer import analysis as a

    if not _effnet:
        _effnet["ref"] = e.TensorflowPredictEffnetDiscogs(graphFilename=str(a.MODELS_DIR / "discogs-effnet-bs64-1.pb"),
                                                          output=a.EFFNET_OUTPUT)
    return _effnet["ref"]


def _same_effnet(e, x):
    """analysis.effnet_embeddings (Rust mels, own patches and batches, plain TensorflowPredict) vs
    TensorflowPredictEffnetDiscogs: True, False, or "noise". Essentia's streaming FrameCutter adds unseeded noise
    (NoiseAdder, seeded from the clock) to frames below isSilent's cutoff; usually it vanishes in the mel's log, but on
    some tracks it tips roundings, and Essentia's own output then changes from run to run (19 different results in
    20 runs on one track), only in patches holding such frames. Ours is the noise-free result. "noise": every
    differing patch holds a near-silent frame and differs by under 1e-5; "close": differs by under TOL (our mels' log10
    is more exact); anything else is a difference."""
    from dj_track_analyzer import analysis as a

    x = np.ascontiguousarray(x, np.float32)
    mine = a.effnet_embeddings(x)
    ref = np.asarray(_effnet_ref(e)(x), np.float32)
    if mine.shape != ref.shape:
        return False
    d = np.abs(mine - ref).max(axis=1) if mine.ndim == 2 else np.abs(mine - ref)
    if not d.any():
        return True
    frames = np.array(list(e.FrameGenerator(x, frameSize=512, hopSize=256, startFromZero=False)), np.float32)
    silent = np.flatnonzero((frames.astype(np.float64) ** 2).mean(axis=1) < 1e-10)
    noisy = {k for f in silent for k in range(max(0, (f - a.EFFNET_PATCH) // a.EFFNET_PATCH_HOP), f // a.EFFNET_PATCH_HOP + 1)
             if k * a.EFFNET_PATCH_HOP <= f < k * a.EFFNET_PATCH_HOP + a.EFFNET_PATCH}
    bad = set(np.flatnonzero(d > 0).tolist())
    return "noise" if bad <= noisy and d.max() < 1e-5 else "close" if d.max() < TOL["effnet"] else False

_nets = {}


def _net_pairs():
    """(name, the analyzer's model as it loads it, Essentia's copy, a Python TensorFlow copy or None) for every
    downloaded graph. The analyzer's run on the TensorFlow C library when the module has it (then also compared with
    Python TensorFlow, what ran them before), otherwise on Python TensorFlow (analysis.Graph / Head)."""
    from dj_track_analyzer import analysis as a

    if not _nets:
        ours = [("effnet", a.style_models()["embed"]), ("styles", a.style_models()["styles"])]
        ours += [(f"mood {m}", h) for m, (h, _i) in a.mood_models().items()]
        ours += [("instruments", a.instrument_model()), ("vocals", (a.voice_model() or (None,))[0])]
        ours += [(h, m) for h, m in a.extra_heads().items()]
        ours.append(("maest", (a.maest_model() or {}).get("model")))
        rust = "Rust" in a.nets_runtime()
        _nets["pairs"] = [(n, m, _essentia_copy(m), type(m)(*m.args, python_tf=True) if rust else None)
                          for n, m in ours if m is not None]
    return _nets["pairs"]


def _diff(name, mine, ref) -> str | None:
    mine, ref = np.asarray(mine, np.float32), np.asarray(ref, np.float32)
    if mine.shape != ref.shape:
        return f"{name} shape {mine.shape} vs {ref.shape}"
    if not np.array_equal(mine.view(np.uint32), ref.view(np.uint32)):
        return f"{name} {int((mine != ref).sum())} values differ, at most {np.abs(mine - ref).max():.2g}"
    return None


def _nets_diff(mono16, emb=None) -> list[str]:
    """Each graph as the analyzer runs it vs Essentia's TensorFlow (and vs Python TensorFlow when the analyzer's run
    on TensorFlow C), on the same input: EffNet on mono16's patches, the heads on Essentia's embeddings (or emb),
    MAEST on its 30 s patches. Lists what differs."""
    from dj_track_analyzer import analysis as a

    out = []
    for name, mine, ref, py in _net_pairs():
        refs = [("", ref)] + ([(" (vs Python TF)", py)] if py is not None else [])
        if name == "effnet":
            if mono16 is None:
                continue
            got = a.effnet_embeddings(mono16, model=mine)
            emb = a.effnet_embeddings(mono16, model=ref)
            out += [_diff(name + say, got, emb if r is ref else a.effnet_embeddings(mono16, model=r)) for say, r in refs]
        elif name == "maest":
            if mono16 is None:
                continue
            m = a.maest_model()
            for k, patch in enumerate(a._maest_patches(a._maest_audio(mono16))):
                feed = {m["input"]: patch[None, None, :, :].copy()}
                got = mine.run(feed)
                for say, r in refs:
                    want = r.run(feed)
                    out += [_diff(f"maest patch {k} {o}{say}", got[o], want[o]) for o in mine.outputs]
        elif emb is not None and len(emb):
            got = mine(emb)
            out += [_diff(name + say, got, r(emb)) for say, r in refs]
    return [d for d in out if d]


def test_nets() -> int:
    """Every graph on random embeddings around the heads' batch of 64 rows, and EffNet and MAEST on noise."""
    rng = np.random.default_rng(3)
    bad = 0
    for n in (1, 2, 63, 64, 65, 128, 129, 300):
        for d in _nets_diff(None, (0.05 * rng.standard_normal((n, 1280))).astype(np.float32)):
            bad += 1
            print(f"nets DIFFERENT: {n} rows, {d}")
    for sec in (5, 31, 95):
        for d in _nets_diff((0.1 * rng.standard_normal(16000 * sec)).astype(np.float32)):
            bad += 1
            print(f"nets DIFFERENT: {sec} s of noise, {d}")
    print(f"nets: {'all identical' if not bad else f'{bad} different'} ({len(_net_pairs())} graphs)")
    return bad


_ke = {}


def _key_diff(e, dsp, x) -> tuple[str | None, str | None]:
    """track_analyzer_dsp.key_edma vs KeyExtractor(profileType="edma"): (failure, note). A failure is another key or
    scale, or a strength more than TOL off; a note, a strength in other bits."""
    if "ref" not in _ke:
        _ke["ref"] = e.KeyExtractor(profileType="edma", sampleRate=44100)
    x = np.ascontiguousarray(x, np.float32)
    got, want = dsp.key_edma(x), _ke["ref"](x)
    if np.float32(got[2]).view(np.uint32) == np.float32(want[2]).view(np.uint32) and got[:2] == tuple(want[:2]):
        return None, None
    what = f"{got[0]} {got[1]} {got[2]!r} vs {want[0]} {want[1]} {float(want[2])!r}"
    return (None, what) if got[:2] == tuple(want[:2]) and abs(got[2] - float(want[2])) <= TOL["key"] else (what, None)


def _srand1():
    """TempoTapDegara adds rand() noise and Essentia never seeds it: start Essentia's draw from seed 1, as the Rust code does."""
    import ctypes
    import ctypes.util

    ctypes.CDLL(ctypes.util.find_library("c")).srand(1)


def _bpm_diff(e, dsp, x, lo=85, hi=220) -> tuple[str | None, str | None]:
    """rhythm_multifeature vs RhythmExtractor2013(multifeature) as analysis.rhythm calls it: (failure, note). A failure
    is a different whole-number BPM or a confidence more than 0.01 off (the user's gate); a note says what else differs
    (the beats, the bits): expected only where our libm calls are more exact than Essentia's."""
    x = np.ascontiguousarray(x, np.float32)
    _srand1()
    bpm, ticks, conf, _e, _i = e.RhythmExtractor2013(method="multifeature", minTempo=lo, maxTempo=hi)(x)
    b2, t2, c2 = dsp.rhythm_multifeature(x, lo, hi)
    from dj_track_analyzer import analysis as a

    ticks, t2 = np.asarray(ticks, np.float32), np.asarray(t2, np.float32)
    whole = a.round_bpm(a.fold_bpm(float(bpm))) == a.round_bpm(a.fold_bpm(float(b2)))
    fail = None if whole and abs(float(conf) - c2) <= 0.01 else f"BPM {b2:.4f} vs {float(bpm):.4f}, confidence {c2:.4f} vs {float(conf):.4f}"
    if np.float32(bpm) == np.float32(b2) and np.float32(conf) == np.float32(c2) and np.array_equal(ticks, t2):
        return fail, None
    beats = "same beats" if np.array_equal(ticks, t2) else f"{len(t2)} vs {len(ticks)} beats"
    return fail, f"{beats}, BPM {b2:.6f} vs {float(bpm):.6f}, confidence {c2:.6f} vs {float(conf):.6f}"


def _segments(diff, step, e, dsp, mono44, whole=True) -> tuple[list[str], list[str]]:
    """diff (_key_diff or _bpm_diff) on the whole signal and, over 12 minutes, on every 2-minute segment as
    segment_timeline cuts them, as analyze_file measures them (the BPM never on a whole mix: Essentia can't on long
    ones, its onset buffer overflows): (failures, notes)."""
    duration = len(mono44) / 44100.0
    parts = [("", mono44)] if whole or duration <= 12 * 60 else []
    if duration > 12 * 60:
        for i in range(int(np.ceil(duration / 120))):
            a, b = i * 120, min(duration, (i + 1) * 120)
            if b - a >= 20:
                parts.append((f" segment {i}", mono44[int(a * 44100): int(b * 44100)]))
    fails, notes = [], []
    for name, x in parts:
        f, n = diff(e, dsp, x)
        if f:
            fails.append(f"{step}{name}: {f}")
        if n:
            notes.append(f"{step}{name}: {n}")
    return fails, notes


def test_key(e, dsp, rng) -> int:
    """Chords of 1-5 sines with noise, quiet starts, 0.02-20 s; silence; one sample; one frame."""
    bad = 0
    sr = 44100
    signals = []
    for trial in range(60):
        t = np.arange(int(sr * rng.uniform(0.02, 20))) / sr
        x = np.zeros(len(t))
        for f0 in rng.uniform(40, 2000, rng.integers(1, 6)):
            x += rng.uniform(0.05, 0.4) * np.sin(2 * np.pi * f0 * t + rng.uniform(0, 6))
        x += 10 ** rng.uniform(-5, -1) * rng.standard_normal(len(t))
        if trial % 3 == 0:
            x[: rng.integers(0, len(x))] *= 1e-7
        signals.append((f"{len(t)} samples", x))
    signals += [("silence", np.zeros(50000)), ("one sample", np.full(1, 0.3)), ("one frame", 0.1 * rng.standard_normal(4096))]
    close = 0
    for name, x in signals:
        fail, note = _key_diff(e, dsp, x)
        bad += bool(fail)
        close += bool(note)
        if fail:
            print(f"key DIFFERENT: {name}: {fail}")
    print(f"key: {len(signals) - bad - close} of {len(signals)} signals identical, {close} close" + (f", {bad} different" if bad else ""))
    return bad


def _fft_diffs(dsp, rng) -> list[str]:
    """fftw.rs (the BPM's autocorrelations) against the FFTW in Essentia's wheel, forward and inverse, every power of
    two up to its largest plan, on a few random inputs. Only on macOS: the Rust follows that build's FFTW."""
    import ctypes

    import essentia

    lib = next((Path(essentia.__file__).parent / ".dylibs").glob("libfftw3f*.dylib"), None) if sys.platform == "darwin" else None
    if lib is None or not hasattr(dsp, "_rfft_max_p"):
        return []
    lib = ctypes.CDLL(str(lib))
    lib.fftwf_malloc.restype = ctypes.c_void_p
    lib.fftwf_malloc.argtypes = [ctypes.c_size_t]
    lib.fftwf_execute.argtypes = [ctypes.c_void_p]
    for f in ("fftwf_plan_dft_r2c_1d", "fftwf_plan_dft_c2r_1d"):
        getattr(lib, f).restype = ctypes.c_void_p
        getattr(lib, f).argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_uint]
    bad = []
    for p in range(1, dsp._rfft_max_p() + 1):
        n = 1 << p
        for kind in ("r2c", "c2r"):
            nin, nout = (n, n + 2) if kind == "r2c" else (n + 2, n)
            ip, op = lib.fftwf_malloc(4 * n + 8), lib.fftwf_malloc(4 * n + 8)  # as Essentia's (I)FFTW: aligned, apart
            plan = getattr(lib, f"fftwf_plan_dft_{kind}_1d")(n, ip, op, 1 << 6)  # FFTW_ESTIMATE
            xin = np.ctypeslib.as_array((ctypes.c_float * nin).from_address(ip))
            xout = np.ctypeslib.as_array((ctypes.c_float * nout).from_address(op))
            for k in range(3):
                x = (rng.standard_normal(nin) * 10.0 ** rng.uniform(-6, 2)).astype(np.float32)
                if k == 1:
                    x[rng.integers(0, nin):] = 0
                xin[:] = x
                lib.fftwf_execute(plan)
                out = np.empty(nout, np.float32)
                dsp._rfft(kind, x, out)
                if not np.array_equal(out.view(np.uint32), xout.view(np.uint32)):
                    bad.append(f"{kind} 2^{p}")
                    break
    return bad


def test_bpm(e, dsp, rng) -> int:
    """fftw.rs against FFTW, then kick + hat patterns at 85-175 BPM, noise, sparse clicks, a held tone, silence, very
    short signals."""
    fft = _fft_diffs(dsp, rng)
    for what in fft:
        print(f"bpm DIFFERENT: FFT {what}")
    sr = 44100
    signals = []
    for t in range(12):
        n = int(sr * rng.uniform(8, 45))
        tt = np.arange(n) / sr
        kind = t % 4
        if kind == 0:
            bpm = rng.uniform(85, 175)
            x = 0.5 * (np.sin(2 * np.pi * bpm / 60 * tt) > 0.85) * np.sin(2 * np.pi * 55 * tt)
            x += (np.sin(2 * np.pi * 2 * bpm / 60 * tt + 1) > 0.95) * rng.standard_normal(n) * 0.2
        elif kind == 1:
            x = rng.standard_normal(n) * 0.1
        elif kind == 2:
            x = np.zeros(n)
            x[rng.integers(0, n, rng.integers(5, 60))] = 1.0
        else:
            x = 0.2 * np.sin(2 * np.pi * rng.uniform(100, 900) * tt)
        signals.append((f"{n} samples, kind {kind}", x + 0.01 * rng.standard_normal(n)))
    signals += [("silence", np.zeros(sr * 10)), ("one frame", 0.1 * rng.standard_normal(2048)),
                ("three seconds", 0.1 * rng.standard_normal(sr * 3))]
    bad, close = len(fft), 0
    for name, x in signals:
        fail, note = _bpm_diff(e, dsp, x.astype(np.float32))
        bad += bool(fail)
        close += bool(note) and not fail
        if fail:
            print(f"bpm DIFFERENT: {name}: {fail}")
        elif note:
            print(f"bpm close: {name}: {note}")
    print(f"bpm: {len(signals) - bad + len(fft) - close} of {len(signals)} signals identical, {close} within the gate"
          + (f", {bad} different" if bad else ""))
    return bad


def _same_loudness(e, dsp, stereo, sr) -> bool:
    stereo = np.ascontiguousarray(stereo, np.float32)
    _m, short, integ, lra = e.LoudnessEBUR128(sampleRate=sr)(stereo)
    b, i2, l2 = dsp.loudness_ebur128(stereo, sr)
    st = np.frombuffer(b, np.float32)
    return (np.array_equal(st, np.asarray(short, np.float32))
            and np.float32(i2) == np.float32(integ) and np.float32(l2) == np.float32(lra))


def test_signals(steps) -> int:
    from dj_track_analyzer import analysis as a
    import track_analyzer_dsp as dsp

    e = es()
    rng = np.random.default_rng(1)
    bad = 0
    for sr in (8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 176400, 192000):
        for n in (1, 7, 100, 1000, 4096, 50000, int(sr * 37.3)):
            t = np.arange(n) / sr
            x = (0.3 * rng.standard_normal(n) + 0.5 * np.sin(2 * np.pi * 440 * t)).astype(np.float32)
            for out_sr in (44100, 16000):
                if "resample" in steps and not _same_resample(e, dsp, x, sr, out_sr):
                    bad += 1
                    print(f"resample DIFFERENT: {sr} -> {out_sr} Hz, {n} samples")
                # 1 sample: libsamplerate's linear converter reads before the array (garbage), can't be matched
                if "linear" in steps and n > 1 and not _same_resample(e, dsp, x, sr, out_sr, linear=True):
                    bad += 1
                    print(f"linear resample DIFFERENT: {sr} -> {out_sr} Hz, {n} samples")
    for sr in (44100.0, 48000.0):
        for sec in (0.5, 3.0, 3.05, 61.7):
            n = int(sr * sec)
            st = (0.2 * rng.standard_normal((n, 2))).astype(np.float32)
            st[: n // 3] *= 0.01  # a quiet start, so the gates have something to drop
            if "loudness" in steps and not _same_loudness(e, dsp, st, sr):
                bad += 1
                print(f"loudness DIFFERENT: {sr:.0f} Hz, {sec} s")
            for nch in (1, 2) if "mono" in steps else ():
                if not _same_mono(e, st, nch):
                    bad += 1
                    print(f"mono mix DIFFERENT: {nch} channel(s), {sec} s")
    if "mel" in steps:
        for n in (1, 255, 256, 257, 511, 512, 513, 16000, 16000 * 30 + 77):
            for scale in (1e-6, 1e-3, 0.3, 1.5):
                d = _mels_diff(e, dsp, (scale * rng.standard_normal(n)).astype(np.float32))
                if d and d != "close":
                    bad += 1
                    print(f"mel DIFFERENT: {n} samples, scale {scale}: {d}")
    if "effnet" in steps:  # lengths around patch (128 frames, every 62) and batch (64 patches) boundaries
        for k in (-1, 0, 1, 2, 63, 64, 65):
            for d in (-300, -1, 0, 1, 256, 300):
                n = 256 * (128 + 62 * k) + d
                if n > 0 and _same_effnet(e, (0.1 * rng.standard_normal(n)).astype(np.float32)) is False:
                    bad += 1
                    print(f"effnet DIFFERENT: {n} samples")
        # a first frame quiet enough to count as silent but not zero: the streaming FrameCutter blanks it
        x = (0.1 * rng.standard_normal(16000 * 5)).astype(np.float32)
        x[:400] = 0
        x[100:120] = 1e-5
        if _same_effnet(e, x) is False:
            bad += 1
            print("effnet DIFFERENT: near-silent first frame")
    if "key" in steps:
        bad += test_key(e, dsp, rng)
    if "bpm" in steps:
        bad += test_bpm(e, dsp, rng)
    if FEATURE_STEPS & set(steps):
        bad += test_features(steps, rng)
    print(f"test signals: {'all identical or close' if not bad else f'{bad} different'}")
    if "nets" in steps:
        bad += test_nets()
    if "decode" in steps:
        bad += test_files(e)
    return bad


def _keycnn_diff(x: np.ndarray) -> dict:
    """KeyCNN on 44.1 kHz mono, Rust against librosa + numpy: largest spectrogram and logit differences, both keys."""
    from dj_track_analyzer import keycnn
    import track_analyzer_dsp as dsp

    ref = keycnn.spectrogram(x)
    b, shape = dsp.keycnn_spectrogram(x)
    spec = float(np.abs(np.frombuffer(b).reshape(shape) - ref).max()) if ref.size else 0.0
    lr, lp = keycnn.logits(x), keycnn.logits(x, python=True)
    pr, pp = (np.exp(v - v.max()) / np.exp(v - v.max()).sum() for v in (lr, lp))
    return {"spec": spec, "logits": float(np.abs(lr - lp).max()), "conf": float(abs(pr.max() - pp.max())),
            "key": (int(np.argmax(lp)), int(np.argmax(lr)))}


def _groove_diff(y: np.ndarray) -> dict:
    """One groove window, Rust against numpy + librosa: each feature's difference (relative above 1)."""
    from dj_track_analyzer.groove_genre import groove_genre as gg

    with np.errstate(all="ignore"):
        ref = gg.analyze_window(y, python=True)
    ours = gg.analyze_window(y)
    out = {}
    for k, v in ref.items():
        if k == "profiles":
            out[k] = max(float(np.abs(np.array(ours[k][p]) - np.array(v[p])).max()) for p in v)
        elif k == "minor":
            out[k] = float(ours[k] != v)
        else:
            out[k] = abs(float(ours[k]) - float(v)) / max(1.0, abs(float(v)))
            if not np.isfinite(out[k]):  # NaN in both (e.g. a key correlation of silence) is the same
                out[k] = 0.0 if (np.isnan(float(ours[k])) and np.isnan(float(v))) else float("inf")
    if out["bpm"] > FEAT_TOL:
        out["bpms"] = (float(v), float(ours["bpm"])) if (v := ref["bpm"]) else None
    return out


def _features_diff(steps, path: str) -> tuple[list[str], list[str]]:
    """keycnn: the whole track (a mix: every 3-minute segment, as the timeline's keys); groove: a mix's every
    30 s window, a track's first, middle and last. On the analyzer's own decode and resampling."""
    import json, os
    from dj_track_analyzer import analysis as a
    from dj_track_analyzer.groove_genre import groove_genre as gg

    stereo, mono44, mono16, sr = a.load_audio(Path(path))
    long = len(mono44) > 12 * 60 * 44100
    out, stats = [], {"path": path}
    if "glue" in steps:
        out += _glue_diff(path, stereo, mono16, sr, len(mono44) / 44100, long)
    if "keycnn" in steps:
        seg = 180 * 44100
        parts = [(i, i + seg) for i in range(0, len(mono44), seg) if len(mono44) - i >= 10 * 44100] if long else [(0, len(mono44))]
        ks = [_keycnn_diff(np.ascontiguousarray(mono44[i:j])) for i, j in parts]
        stats["keycnn"] = {k: max(d[k] for d in ks) for k in ("spec", "logits", "conf")} | {"parts": len(ks)}
        keys = [(i / 44100, d["key"]) for (i, _), d in zip(parts, ks) if d["key"][0] != d["key"][1]]
        if keys:
            out.append("keycnn key: " + ", ".join(f"{t:.0f} s {p} vs {r}" for t, (p, r) in keys))
        if stats["keycnn"]["spec"] > FEAT_TOL:
            out.append(f"keycnn spectrogram off by {stats['keycnn']['spec']:.2e}")
    if "groove" in steps:
        mono22 = a.resample_medium(mono44, 44100, gg.SR)
        n = int(30 * gg.SR)
        starts = gg.window_starts(len(mono22))
        if not long:
            starts = sorted({starts[0], starts[len(starts) // 2], starts[-1]})
        ws = [_groove_diff(np.ascontiguousarray(mono22[s:s + n], dtype=np.float32)) for s in starts]
        worst = {k: max(w[k] for w in ws) for k in ws[0] if k != "bpms"}
        stats["groove"] = worst | {"windows": len(ws)}
        off = sorted(k for k, v in worst.items() if v > FEAT_TOL)
        if off:
            bpms = [(s / gg.SR, w["bpms"]) for s, w in zip(starts, ws) if "bpms" in w]
            out.append(f"groove {', '.join(off)} in {sum(any(w[k] > FEAT_TOL for k in off) for w in ws)} of {len(ws)} windows"
                       + (f" (bpm {', '.join(f'{t:.0f} s {b}' for t, b in bpms[:5])})" if bpms else ""))
    if f := os.environ.get("FEATURE_STATS"):
        with open(f, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(stats) + "\n")
    return out, []


def _same(x, y) -> bool:
    """Identical: arrays to the bit (and dtype), everything else by == on its repr (dict order included, NaN = NaN)."""
    if isinstance(x, np.ndarray) or isinstance(y, np.ndarray):
        x, y = np.asarray(x), np.asarray(y)
        return x.dtype == y.dtype and x.shape == y.shape and x.tobytes() == y.tobytes()
    if isinstance(x, (tuple, list)) and isinstance(y, (tuple, list)):
        return type(x) is type(y) and len(x) == len(y) and all(_same(u, v) for u, v in zip(x, y))
    return repr(x) == repr(y)


def _cached_maest(a, path: str):
    """MAEST's style scores from the real cache.db, read-only (no MAEST run, no key recovery writes)."""
    import sqlite3

    try:
        con = sqlite3.connect(f"file:{a.CACHE_DB}?mode=ro", uri=True)
        row = con.execute("SELECT maest_styles FROM deep WHERE k=?", (a._cache_key(Path(path), python=True),)).fetchone()
        con.close()
    except (OSError, sqlite3.Error):
        return None
    return np.frombuffer(row[0], dtype=np.float32) if row and row[0] else None


def _glue_diff(path: str, stereo, mono16, sr, duration: float, long: bool) -> list[str]:
    """The analysis glue in Rust against numpy + Python, on this file's own EffNet outputs and loudness: the main
    section and pooled means, moods, instruments, extras, energy curve, blended styles (with MAEST's cached scores
    when there are some), top styles and DJ genres at a range of BPMs, and the same on every timeline segment."""
    from dj_track_analyzer import analysis as a

    short = a.loudness(stereo, sr)[0]
    emb, acts = a.run_style_model(mono16)
    if not len(acts):
        return []
    off = []

    def same(name, f, *args, **kw):
        got, ref = f(*args, **kw), f(*args, **kw, python=True)
        if not _same(got, ref):
            off.append(name)
        return ref

    pooled = same("pooled", a.pool_effnet, mono16, emb, acts)
    _, _, _, acts_mean, _, mask = pooled
    patches = a.mood_patches(emb)
    same("moods", a.run_moods, emb, mask, patches)
    same("instruments", a.run_instruments, emb, mask)
    same("extras", a.run_extras, emb, short)
    # the means before rounding: a float step that rounding hides still counts
    for p in patches.values():
        same("mood means", a.masked_mean, p, mask)
    if (im := a.instrument_model()) is not None:
        same("instrument means", a.masked_rows_mean, np.asarray(im(emb), dtype=np.float32).reshape(len(emb), -1), mask)
    if (vm := a.voice_model()) is not None:
        same("vocals mean", a.mean1d, np.asarray(vm[0](emb), dtype=np.float32).reshape(len(emb), -1)[:, vm[1]])
    for h in a.extra_heads().values():
        same("extra head means", a.mean1d, np.asarray(h(emb), dtype=np.float32).reshape(len(emb), -1)[:, 0])
    same("energy_curve", a.energy_curve, short, duration)
    maest = None if long else _cached_maest(a, path)
    bpms = (None, 0, 95, 110, 120, 124, 126, 128, 130, 133, 138, 140, 145, 150, 160, 174, 190, 210)
    for name, m in (("effnet", None), ("maest", maest)):
        if name == "maest" and m is None:
            continue
        scores = same(f"label_scores {name}", a.label_scores, acts_mean, m)
        same(f"top_styles {name}", a.top_styles, scores)
        for bpm in bpms:
            same(f"dj_genre {name} at {bpm}", a.dj_genre, scores, bpm)
    # the timeline's pieces: 2-minute segments of a mix, 30 s of a track
    seg = 120.0 if long else 30.0
    for i in range(max(1, int(np.ceil(duration / seg)))):
        start, end = i * seg, min(duration, (i + 1) * seg)
        i0 = int(start / duration * len(acts))
        i1 = max(i0 + 1, int(end / duration * len(acts)))
        seg_scores = same("segment label_scores", a.label_scores, acts[i0:i1].mean(axis=0))
        same("segment top_styles", a.top_styles, seg_scores, 3, 0.08)
        for bpm in (None, 128, 145):
            same("segment dj_genre", a.dj_genre, seg_scores, bpm, 1)
        sl = short[int(start / duration * len(short)): int(end / duration * len(short))]
        sl = sl[np.isfinite(sl) & (sl > -70)]
        if len(sl):
            same("segment lufs", a.mean1d, sl)
        for p in patches.values():
            same("segment moods", a.mean1d, np.ascontiguousarray(p[i0:i1]))
    return [f"glue {', '.join(sorted(set(off)))}"] if off else []


def _rows(path) -> list:
    import sqlite3

    con = sqlite3.connect(path)
    out = [con.execute("PRAGMA user_version").fetchone(),
           con.execute("SELECT type, name, sql FROM sqlite_master ORDER BY name").fetchall()]
    for table in ("emb", "deep"):
        out.append(con.execute(f"SELECT rowid, * FROM {table} ORDER BY rowid").fetchall())
    con.close()
    return out


def _first_diff(x: list, y: list) -> str:
    names = ("user_version", "schema", "emb rows", "deep rows")
    for name, u, v in zip(names, x, y):
        if u != v:
            if isinstance(u, list) and isinstance(v, list):
                i = next((i for i, (r, s) in enumerate(zip(u, v)) if r != s), min(len(u), len(v)))
                return f"{name}: {len(u)} vs {len(v)}, first different at {i}"
            return f"{name}: {u} vs {v}"
    return "same"


def check_cache() -> int:
    """cache.db through the Rust store against analysis.py's sqlite3 code (docs/RUST.md stage 4a), on copies of the
    real file (left untouched): the keys of every path; Python's JSON text of every deep row, read and written back;
    every read (cache_get, deep_get, maest_cached, with key recovery) on two copies, then prune on both; every row
    put again into two fresh files, which must match each other and the real file's text."""
    import json, sqlite3, tempfile
    from dj_track_analyzer import analysis as a, collection
    import track_analyzer_dsp as dsp

    real = Path(a.CACHE_DB)
    if not real.exists():
        print(f"cache: no {real}")
        return 1
    bad = 0
    tmp = Path(tempfile.mkdtemp(prefix="check-cache-"))
    base = tmp / "base.db"
    src = sqlite3.connect(f"file:{real}?mode=ro", uri=True)
    dst = sqlite3.connect(base)
    src.backup(dst)
    src.close()
    dst.close()

    def use(name):
        a.CACHE_DB = tmp / name
        a._db_ready.clear()
        a._db_local.__dict__.pop("cons", None)

    con = sqlite3.connect(base)
    emb_rows = con.execute("SELECT k, path, duration, embedding, styles, ver FROM emb ORDER BY rowid").fetchall()
    deep_rows = con.execute("SELECT k, path, maest, moods, instruments, extra, maest_styles, ver FROM deep ORDER BY rowid").fetchall()
    con.close()
    paths = sorted({r[1] for r in emb_rows} | {r[1] for r in deep_rows})
    print(f"cache: {len(emb_rows)} emb rows, {len(deep_rows)} deep rows, {len(paths)} paths", flush=True)

    # keys
    keys = 0
    for path in paths:
        try:
            ref = a._cache_key(Path(path), python=True)
        except OSError as err:
            ref = type(err).__name__
        try:
            got = a._cache_key(Path(path))
        except OSError as err:
            got = type(err).__name__
        if got != ref:
            bad += 1
            print(f"cache key DIFFERENT ({got} vs {ref}): {path}")
        keys += isinstance(ref, str) and len(ref) == 40
    print(f"cache keys: {len(paths) - bad} of {len(paths)} the same ({keys} files there)", flush=True)

    # Python's JSON text, both ways
    texts = [t for r in deep_rows for t in r[3:6] if t]
    jbad = 0
    for text in texts:
        obj = json.loads(text)
        if dsp.py_json_dumps(obj) != json.dumps(obj) or json.dumps(dsp.py_json_loads(text)) != json.dumps(obj):
            jbad += 1
            if jbad <= 5:
                print(f"cache json DIFFERENT: {text[:120]}")
    print(f"cache json: {len(texts) - jbad} of {len(texts)} texts the same", flush=True)
    bad += jbad

    # reads with key recovery, then prune, on two copies
    states = []
    for python in (True, False):
        name = "py.db" if python else "rs.db"
        (tmp / name).write_bytes(base.read_bytes())
        use(name)
        reads = []
        for path in paths:
            p = Path(path)
            reads.append(tuple(f(p, python=python) for f in (a.cache_get, a.deep_get, a.maest_cached)))
        a._db().commit()
        after_reads = _rows(tmp / name)
        pruned = a.prune_cache(collection._missing_for_good, collection.sync_conflict, python=python)
        a._db().commit()
        states.append((reads, after_reads, pruned, _rows(tmp / name)))
    (r_py, rows_py, n_py, pr_py), (r_rs, rows_rs, n_rs, pr_rs) = states
    rbad = [path for path, x, y in zip(paths, r_py, r_rs) if not _same(x, y)]
    for path in rbad[:5]:
        print(f"cache read DIFFERENT: {path}")
    hits = sum(x[0] is not None for x in r_py)
    print(f"cache reads: {len(paths) - len(rbad)} of {len(paths)} paths the same ({hits} hits)", flush=True)
    bad += len(rbad)
    if rows_py != rows_rs:
        bad += 1
        print(f"cache rows after reads DIFFERENT: {_first_diff(rows_py, rows_rs)}")
    if n_py != n_rs or pr_py != pr_rs:
        bad += 1
        print(f"cache prune DIFFERENT: {n_py} vs {n_rs} dropped; {_first_diff(pr_py, pr_rs)}")
    else:
        print(f"cache prune: the same {n_py} rows dropped", flush=True)

    # every row put again, into two fresh files
    f32 = lambda b: np.frombuffer(b, dtype=np.float32) if b else None  # noqa: E731
    puts = []
    for python in (True, False):
        use("put-py.db" if python else "put-rs.db")
        n = 0
        for k, path, duration, e, s, ver in emb_rows:
            if Path(path).exists() and e is not None and s is not None:
                a.cache_put(Path(path), duration, f32(e), f32(s), python=python)
                n += 1
        for k, path, maest, moods, instruments, extra, maest_styles, ver in deep_rows:
            if Path(path).exists():
                a.deep_put(Path(path), f32(maest), json.loads(moods or "{}"), json.loads(instruments) if instruments else None,
                           json.loads(extra) if extra else None, f32(maest_styles), python=python)
                n += 1
        a._db().commit()
        puts.append((n, _rows(a.CACHE_DB)))
    if puts[0] != puts[1]:
        bad += 1
        print(f"cache puts DIFFERENT: {_first_diff(puts[0][1], puts[1][1])}")
    else:
        print(f"cache puts: {puts[0][0]} rows written the same", flush=True)
    # the JSON text of rows already at their file's current key, as the app wrote it
    current = {r[2]: r for r in puts[1][1][3]}  # rowid, k, path, maest, moods, instruments, extra, ...
    same_text = differ = 0
    for k, path, maest, moods, instruments, extra, maest_styles, ver in deep_rows:
        row = current.get(path)
        if row and row[1] == k:
            if tuple(row[4:7]) == (moods, instruments, extra):
                same_text += 1
            else:
                differ += 1
                if differ <= 5:
                    print(f"cache text DIFFERENT from the app's: {path}")
    print(f"cache text: {same_text} of {same_text + differ} current rows as the app wrote them", flush=True)
    bad += differ
    a.CACHE_DB = real
    import shutil

    shutil.rmtree(tmp, ignore_errors=True)
    print(f"cache: {'all identical' if not bad else f'{bad} different'}")
    return bad


def test_features(steps, rng) -> int:
    """KeyCNN and groove on made-up signals: noise, tones, silence, short ones."""
    bad = 0
    for seconds in (1.9, 7.3, 41.0):
        n = int(44100 * seconds)
        t = np.arange(n) / 44100
        x = (0.05 * rng.standard_normal(n) + 0.3 * np.sin(2 * np.pi * 220 * t) + 0.2 * np.sin(2 * np.pi * 277.2 * t)).astype(np.float32)
        if "keycnn" in steps:
            d = _keycnn_diff(x)
            if d["spec"] > FEAT_TOL or d["key"][0] != d["key"][1]:
                bad += 1
                print(f"keycnn DIFFERENT: {seconds} s: {d}")
        if "groove" in steps:
            for y in (x[::2].copy(), np.zeros(5000, np.float32), x[:30000:2].copy()):
                d = _groove_diff(y)
                if (off := {k: v for k, v in d.items() if k != "bpms" and v > FEAT_TOL}):
                    bad += 1
                    print(f"groove DIFFERENT: {len(y)} samples: {off}")
    return bad


def _check_file(steps, path: str) -> str | None:
    from dj_track_analyzer import analysis as a
    import track_analyzer_dsp as dsp

    out = []
    notes = []
    if FEATURE_STEPS & set(steps):
        try:
            out += _features_diff(steps, path)[0]
        except Exception as err:  # unreadable here = not a difference; say so
            return f"skipped ({err}): {path}"
        if not set(steps) - FEATURE_STEPS - {"cache"}:  # nothing that needs Essentia's decode
            return f"DIFFERENT ({', '.join(out)}): {path}" if out else None
    e = es()
    try:
        ref = stereo, sr, nch = _essentia_decode(e, path)
    except Exception as err:  # unreadable here = not a difference; say so
        return f"skipped ({err}): {path}"
    if "decode" in steps and (diff := _decode_diff(ref, path)):
        if diff == "header":
            notes.append("decode: Essentia decodes the Info header frame as audio, 26 ms; the rest the same")
        else:
            out.append(f"decode: {diff}")
    if "loudness" in steps and not _same_loudness(e, dsp, stereo, sr):
        out.append("loudness")
    if "mono" in steps and not _same_mono(e, stereo, nch):
        out.append("mono mix")
    if not {"resample", "linear", "mel", "effnet", "nets", "key", "bpm"} & set(steps):
        return f"DIFFERENT ({', '.join(out)}): {path}" if out else f"close ({'; '.join(notes)}): {path}" if notes else None
    mono = e.MonoMixer()(stereo, nch)  # Essentia's, so each resample check sees the same input
    if "resample" in steps and sr != 44100 and not _same_resample(e, dsp, mono, sr, 44100):
        out.append("resample")
    if {"key", "bpm"} & set(steps):  # on Essentia's 44.1 kHz mono, so only the key / BPM step is compared
        mono44 = np.asarray(mono if sr == 44100 else e.Resample(inputSampleRate=sr, outputSampleRate=44100, quality=1)(mono),
                            np.float32)
        for step, diff in (("key", _key_diff), ("bpm", _bpm_diff)):
            if step in steps:
                fails, n = _segments(diff, step, e, dsp, mono44, whole=step == "key")
                out += fails
                notes += n
    if "linear" in steps and not _same_resample(e, dsp, mono, sr, 16000, linear=True):
        out.append("linear resample")
    varies = None
    if {"mel", "effnet", "nets"} & set(steps):
        mono16 = np.asarray(e.Resample(inputSampleRate=sr, outputSampleRate=16000, quality=4)(mono), np.float32)
        if "mel" in steps and (d := _mels_diff(e, dsp, mono16)):
            if d == "close":
                notes.append("mel")
            else:
                out.append(f"mel: {d}")
        if "effnet" in steps:
            r = _same_effnet(e, mono16)
            if r == "noise":
                varies = f"effnet: differs only where Essentia adds random noise (near-silent frames; its own output varies from run to run there): {path}"
            elif r == "close":
                notes.append("effnet")
            elif not r:
                out.append("effnet")
        if "nets" in steps:
            out += _nets_diff(mono16)
    if out:
        return f"DIFFERENT ({', '.join(out)}): {path}"
    if notes:  # other bits, within TOL or the BPM gate
        return f"close ({'; '.join(notes)}): {path}"
    return varies


def _is_long(path: str) -> bool:
    """Over 12 minutes (a mix): read from the file's header, no decoding."""
    try:
        import mutagen

        return mutagen.File(path).info.length > 12 * 60
    except Exception:
        return Path(path).stat().st_size > 100_000_000


def files(paths: list[str], steps, workers: int, mix_workers: int) -> int:
    long = [p for p in paths if _is_long(p)]
    groups = [(f"tracks", [p for p in paths if p not in set(long)], workers, 25), ("mixes", long, mix_workers, 1)]
    bad = done = varies = close = 0
    for name, group, n, every in groups:
        if not group:
            continue
        print(f"{name}: {len(group)} files, {n} at a time", flush=True)
        with ProcessPoolExecutor(n) as ex:
            for i, msg in enumerate(ex.map(partial(_check_file, steps), group), 1):
                if msg:
                    print(msg, flush=True)
                    bad += msg.startswith("DIFFERENT")
                    varies += msg.startswith("effnet: differs only where")
                    close += msg.startswith("close")
                if i % every == 0 or i == len(group):
                    print(f"[{done + i}/{len(paths)}] files checked", flush=True)
        done += len(group)
    print(f"files: {len(paths) - bad - varies - close} of {len(paths)} identical"
          + (f", {varies} differ in EffNet only where Essentia's own output is random (near-silent frames)" if varies else "")
          + (f", {close} close (where ours is more exact: other bits within the tolerances, the BPM within the gate, or an MP3 header frame not decoded)" if close else "")
          + (f", {bad} different" if bad else ""))
    return bad


# ---- analyze (stage 4b) ----------------------------------------------------------------------------------------

PLANTS = ("float", "order", "digit", "row", "tag-byte", "tag-read", "ml-value", "ml-bit", "train-bit", "train-index", "train-tol", "cv-worse", "nml-read", "nml-text", "nml-write", "nml-backup", "nml-hype", "nml-cues", "nml-tracks", "nml-offset", "rb-read", "rb-write", "rb-anlz", "rb-plan", "tempo-report", "lex-plan", "tempo-nml", "tracklist-key", "highlight-rank", "tracklist-history", "tracklist-check", "tracklist-real", "mixtools-text", "mixreport", "groove", "standalone-math", "standalone-find", "clips", "clipdesc", "find", "collection", "colledit", "scanloop", "jobs", "edits", "smalls", "fullscan", "cli", "native")
TEMPO_VIEW_BPM = 145.0


def _first_json_diff(x, y, where="") -> str:
    """Where two json.loads results first differ: a key path, a key order, a value."""
    if isinstance(x, dict) and isinstance(y, dict):
        if list(x) != list(y):
            return f"{where or 'result'} keys {list(x)[:12]} vs {list(y)[:12]}"
        for k in x:
            if (d := _first_json_diff(x[k], y[k], f"{where}.{k}")):
                return d
        return ""
    if isinstance(x, list) and isinstance(y, list):
        if len(x) != len(y):
            return f"{where} {len(x)} vs {len(y)} items"
        for i, (u, v) in enumerate(zip(x, y)):
            if (d := _first_json_diff(u, v, f"{where}[{i}]")):
                return d
        return ""
    return "" if repr(x) == repr(y) and type(x) is type(y) else f"{where} {x!r} vs {y!r}"


def _plant(kind: str, text: str, db) -> str:
    """One planted difference in the Rust side's output (or its cache rows)."""
    import json

    r = json.loads(text)
    if kind == "float":
        r["loudness"]["integrated_lufs"] = float(np.nextafter(r["loudness"]["integrated_lufs"], 0))
    elif kind == "order":
        k0, k1 = list(r)[:2]
        r = {k1: r[k1], k0: r[k0], **{k: v for k, v in r.items() if k not in (k0, k1)}}
    elif kind == "digit":
        return text.replace('"duration": "', '"duration": "1', 1)
    elif kind == "row":
        con = sqlite3.connect(db)
        con.execute("UPDATE emb SET duration = duration + 1e-9 WHERE rowid = (SELECT MIN(rowid) FROM emb)")
        con.commit()
        con.close()
    return json.dumps(r, ensure_ascii=False)


def _analyze_check(job) -> str | None:
    """One file through analyze_file twice, each with its own fresh cache.db: the Python route (python=True) and
    analyze_core; then analyze_core again on the cache the Python route wrote (MAEST from the cache). The json.dumps
    texts must be identical (analysis_seconds and analysed_at left out) and so must the two cache files' rows."""
    import json
    import tempfile

    path, kw, view, plant = job
    from dj_track_analyzer import analysis as a

    if not hasattr(a.dsp(), "analyze_core"):
        return f"skipped (a module without analyze_core: scripts/dsp-rust-mac.sh builds it): {path}"
    base = _analyze_check.__dict__.setdefault("base", a.CACHE_VERSION)  # this process's own, before any view
    a.CACHE_VERSION = view or base
    off = []
    with tempfile.TemporaryDirectory(prefix="check-analyze-") as tmp:
        dbs = [Path(tmp, "python.db"), Path(tmp, "rust.db")]

        def run(db, **more) -> str:
            a.CACHE_DB = db
            r = a.analyze_file(path, **kw, **more)
            r.pop("analysis_seconds", None)
            r.pop("analysed_at", None)
            return json.dumps(r, ensure_ascii=False)

        try:
            ref = run(dbs[0], python=True)
        except Exception as err:  # unreadable here = not a difference; say so
            return f"skipped ({type(err).__name__}: {err}): {path}"
        got = run(dbs[1])
        if plant:
            got = _plant(plant, got, dbs[1])
        if (rows := _rows(dbs[0])) != (rows2 := _rows(dbs[1])):  # before the third run, which replaces python.db's rows
            off.append(f"cache rows: {_first_diff(rows, rows2)}")
        again = run(dbs[0])
        for con in getattr(a._db_local, "cons", {}).values():
            con.close()
        a._db_local.__dict__.pop("cons", None)
        for name, text in (("result", got), ("result from the cache", again)):
            if text != ref:
                where = _first_json_diff(json.loads(ref), json.loads(text)) or "the same values, other text"
                off.append(f"{name}: {where}")
    what = "tempo view" if view else "mix" if "tracklist" in kw else "track"
    return f"DIFFERENT {what} ({'; '.join(off)}): {path}" if off else None


def analyze_files(paths: list[str], collection_too: bool, tempo_tracks: int, workers: int, mix_workers: int,
                  plant: str | None) -> int:
    """The analyze gate: tracks with Traktor's BPM as genre_bpm (as `scan`), every --tempo-tracks'th of them also
    through a tempo view at TEMPO_VIEW_BPM (as `tempo scan`), mixes with a timeline, 2 highlights and, where there is a
    history file, their tracklist (as `analyze --highlights --tracklist auto`)."""
    from dj_track_analyzer import analysis as a, collection, tempo, tracklist as tl

    rows = {}
    if collection_too:
        con = sqlite3.connect(collection.DB)
        con.row_factory = sqlite3.Row
        rows = {r["path"]: r for r in con.execute("SELECT path, bpm, traktor_bpm FROM tracks")}
        con.close()
    long = [p for p in paths if _is_long(p)]
    tracks = [p for p in paths if p not in set(long)]
    jobs = [(p, {"timeline": False, "genre_bpm": rows[p]["traktor_bpm"] if p in rows else None}, None, plant) for p in tracks]
    step = max(1, len(tracks) // tempo_tracks) if tempo_tracks else 0
    view = f"{tempo.BASE_CACHE_VERSION}|tempo-{TEMPO_VIEW_BPM:g}|{tempo.VIEW_STRETCH}"
    for p in tracks[::step][:tempo_tracks] if step else []:
        src = (rows[p]["traktor_bpm"] or rows[p]["bpm"]) if p in rows else None
        if src:
            jobs.append((p, {"timeline": False, "genre_bpm": TEMPO_VIEW_BPM, "tempo": (src, TEMPO_VIEW_BPM),
                             "own_bpm": rows[p]["bpm"]}, view, plant))
    mix_jobs = []
    for p in long:
        kw = {"highlights": 2}
        try:
            kw["tracklist"] = tl.prepare(p, "auto", None)
        except (tl.NoHistory, SystemExit) as err:
            print(f"no tracklist for {Path(p).name} ({err})", flush=True)
        mix_jobs.append((p, kw, None, plant))
    bad = done = 0
    total = len(jobs) + len(mix_jobs)
    for name, group, n, every in (("tracks", jobs, workers, 10), ("mixes", mix_jobs, mix_workers, 1)):
        if not group:
            continue
        print(f"analyze {name}: {len(group)} runs, {n} at a time", flush=True)
        with ProcessPoolExecutor(n) as ex:
            for i, msg in enumerate(ex.map(_analyze_check, group), 1):
                if msg:
                    print(msg, flush=True)
                    bad += msg.startswith("DIFFERENT")
                if i % every == 0 or i == len(group):
                    print(f"[{done + i}/{total}] analysed", flush=True)
        done += len(group)
    print(f"analyze: {total - bad} of {total} identical ({len(jobs)} track runs, {len(mix_jobs)} mixes)"
          + (f", {bad} different" if bad else ""), flush=True)
    return bad


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--collection", action="store_true", help="also every track in collection.db")
    ap.add_argument("--files", nargs="*", default=[], help="more audio files (mixes at 48 kHz, ...)")
    ap.add_argument("--files-from", help="a text file with more audio files, one path per line")
    ap.add_argument("--steps", nargs="+", choices=STEPS, default=[s for s in STEPS if s not in SLOW_STEPS],
                    help="only these steps (default: all but analyze)")
    ap.add_argument("--tempo-tracks", type=int, default=20, help="analyze: tracks also checked through a tempo view (default 20)")
    ap.add_argument("--fullscan-root", help="fullscan: the folder to scan (default the Traktor Tracks folder)")
    ap.add_argument("--fullscan-workers", type=int, default=8, help="fullscan: scan workers (default 8)")
    ap.add_argument("--plant", choices=PLANTS, help="analyze (float, order, digit, row), tags (tag-byte, tag-read) or ml "
                    "(ml-value, ml-bit) or train (train-bit, train-index, train-tol) or cv (cv-worse) or nml (nml-read, nml-text, nml-write, nml-backup, nml-hype, nml-cues, nml-tracks, nml-offset) or rb (rb-read, rb-write, rb-anlz, rb-plan) or tempo (tempo-report, lex-plan, tempo-nml) or tracklist (tracklist-key, highlight-rank) or tracklist-history (tracklist-history) or tracklist-real (tracklist-real) or mixtools (mixtools-text) or mixreport (mixreport) or groove (groove) or standalone (standalone-math, standalone-find) or clips (clips) or clipdesc (clipdesc) or standalone-real (standalone-find) or cli (cli) or native (native): plant this "
                    "difference in the Rust result (a check of the check)")
    ap.add_argument("--workers", type=int, help="processes for tracks (default 6; 2 with nets: ~5 GB each)")
    ap.add_argument("--stems", metavar="DIR", help="also every *.stem.mp4 under DIR: the Rust decoder against PyAV")
    ap.add_argument("--mixes", type=int, help="standalone-real, tracklist-real: only the first N saved mixes (default all)")
    ap.add_argument("--mix-workers", type=int, help="processes for files over 12 minutes (default 2, ~1.3 GB each; 1 with nets)")
    args = ap.parse_args()
    nets = bool({"nets", "analyze"} & set(args.steps))  # every model (twice with nets: one copy per TensorFlow)
    args.workers = args.workers or (2 if "nets" in args.steps else 3 if nets else 6)
    args.mix_workers = args.mix_workers or (1 if nets else 2)
    print("steps:", " ".join(args.steps), f"({args.workers} processes for tracks, {args.mix_workers} for mixes)", flush=True)
    if "decode" in args.steps:
        from dj_track_analyzer import analysis as a

        print("decoder:", a.decoder(), "(Rust: also compared with PyAV bit for bit)" if "Rust" in a.decoder() else "", flush=True)
    if "nets" in args.steps:
        from dj_track_analyzer import analysis as a

        print("nets:", a.nets_runtime(), "(also compared with Python TensorFlow bit for bit)" if "Rust" in a.nets_runtime() else "",
              flush=True)
    bad = 0
    if set(args.steps) - STAGE4_STEPS:  # glue and cache have no test signals here (tests/test_analysis_glue.py has)
        with ProcessPoolExecutor(1) as ex:  # its own process, so the models it loads don't stay in this one
            bad = ex.submit(test_signals, args.steps).result()
    if "cache" in args.steps:
        with ProcessPoolExecutor(1) as ex:
            bad += ex.submit(check_cache).result()
    paths = list(args.files)
    if args.files_from:
        paths += [l.strip() for l in Path(args.files_from).read_text(encoding="utf-8").splitlines() if l.strip()]
    if args.collection:
        from dj_track_analyzer import collection

        con = sqlite3.connect(collection.DB)
        paths += [p for (p,) in con.execute("SELECT path FROM tracks") if Path(p).exists()]
    if "tags" in args.steps:  # the synthetic files even without paths
        import check_tags

        bad += check_tags.check(paths, args.workers, args.plant if args.plant in check_tags.PLANTS else None)
    if "ml" in args.steps:  # fixtures and the saved models; no audio
        import check_ml

        bad += check_ml.check(args.plant if args.plant in check_ml.PLANTS else None)
    if "train" in args.steps:  # stage 6b: training against sklearn on generated data; no audio
        import check_train

        bad += check_train.check(args.plant if args.plant in check_train.PLANTS else None)
    if "cv" in args.steps:  # stage 6b: the CV-score gate on the real data (read only)
        import check_cv

        bad += check_cv.check(args.plant if args.plant in check_cv.PLANTS else None)
    if "rb" in args.steps:  # stage 10: Rekordbox's master.db and ANLZ files (copies of the real ones, never written)
        import check_rekordbox

        bad += check_rekordbox.check(args.plant if args.plant in check_rekordbox.PLANTS else None)
    if "find-library" in args.steps:  # stage 13-1: settings.json and finding the library, Rust vs python_only()
        import check_find

        bad += check_find.check(args.plant if args.plant in check_find.PLANTS else None)
    if "collection" in args.steps:  # stage 13-2: collection.py's scan side, Rust vs python_only()
        import check_collection

        bad += check_collection.check(args.plant if args.plant in check_collection.PLANTS else None)
    if "colledit" in args.steps:  # stage 13-3: the rest of collection.py, Rust vs python_only()
        import check_colledit

        bad += check_colledit.check(args.plant if args.plant in check_colledit.PLANTS else None)
    if "jobs" in args.steps:  # stage 13-5: jobs.py's pure parts, Rust vs python_only()
        import check_jobs

        bad += check_jobs.check(args.plant if args.plant in check_jobs.PLANTS else None)
    if "edits" in args.steps:  # stage 13-6: names/keys/edit/mygenres' pure parts, Rust vs python_only()
        import check_edits

        bad += check_edits.check(args.plant if args.plant in check_edits.PLANTS else None)
    if "smalls" in args.steps:  # stage 13-7: with_hype, model_files, _warnings, Rust vs python_only()
        import check_smalls

        bad += check_smalls.check(args.plant if args.plant in check_smalls.PLANTS else None)
    if "native" in args.steps:  # stage 14-2: the commands the Rust binary runs itself, against the Python app
        import check_native

        bad += check_native.check(args.plant if args.plant in check_native.PLANTS else None)
    if "cli" in args.steps:  # stage 14-1: the Rust CLI's help, parses, errors and checks against cli.py
        import check_cli

        bad += check_cli.check(args.plant if args.plant in check_cli.PLANTS else None)
    if "fullscan" in args.steps:  # stage 13's closing gate: a full scan, workers > 1, Rust vs python_only()
        import check_fullscan

        bad += check_fullscan.check(args.plant if args.plant in check_fullscan.PLANTS else None, args.fullscan_root,
                                    args.fullscan_workers)
    if "scanloop" in args.steps:  # stage 13-4: collection.py's scan loop, Rust vs python_only()
        import check_scanloop

        bad += check_scanloop.check(args.plant if args.plant in check_scanloop.PLANTS else None)
    if "tracklist" in args.steps:  # stage 12a-1a: tracklist.py's pure parts on inputs from the saved mixes
        import check_tracklist

        bad += check_tracklist.check(args.plant if args.plant in check_tracklist.PLANTS else None)
    if "tracklist-history" in args.steps:  # stage 12b-1: tracklist.py's history reads, Rust vs python=True
        import check_tracklist

        bad += check_tracklist.check_history(args.plant if args.plant in check_tracklist.HISTORY_PLANTS else None)
    if "tracklist-check" in args.steps:  # stage 12b-4: tracklist.check after place, and summary
        import check_tracklist

        bad += check_tracklist.check_check(args.plant if args.plant in check_tracklist.CHECK_PLANTS else None)
    if "tracklist-real" in args.steps:  # stage 12b-5: a mix's steps (MixPool, groove, headline, check) on the real mixes
        import check_tracklist

        bad += check_tracklist.check_real(args.plant if args.plant in check_tracklist.REAL_PLANTS else None, args.mixes)
    if "mixtools" in args.steps:  # stage 12a-2a: mixreport/clips/clipdesc/standalone's pure parts on the saved mixes
        import check_mixtools

        bad += check_mixtools.check(args.plant if args.plant in check_mixtools.PLANTS else None)
    if "mixreport" in args.steps:  # stage 12b-2: mixreport's load, _library_keys and report end to end
        import check_mixreport

        bad += check_mixreport.check(args.plant if args.plant in check_mixreport.PLANTS else None)
    if "clips" in args.steps:  # stage 12b-6: clips.main (stand-in ffmpeg, then the real one on a synthetic video)
        import check_clips

        bad += check_clips.check(args.plant if args.plant in check_clips.PLANTS else None)
    if "clipdesc" in args.steps:  # stage 12b-7: clips describe (real recordings decoded, clips cut by ffmpeg)
        import check_clipdesc

        bad += check_clipdesc.check(args.plant if args.plant in check_clipdesc.PLANTS else None)
    if "groove" in args.steps:  # stage 12b-3: groove_genre's mix side, groove_measure's driver and groove_headline
        import check_groove

        bad += check_groove.check(args.plant if args.plant in check_groove.PLANTS else None)
    if "standalone" in args.steps:  # stage 12a-2b-1: standalone.py's bands, Mix and nnls on made-up audio
        import check_standalone

        bad += check_standalone.check(args.plant if args.plant in check_standalone.PLANTS else None)
    if "standalone-real" in args.steps:  # stage 12a-2b-2: standalone.find on the real mixes, Rust vs python=True
        import check_standalone

        bad += check_standalone.check_real(args.plant if args.plant in check_standalone.PLANTS else None, args.mixes)
    if "tempo" in args.steps:  # stage 11a: tempo's reports and Lexicon's plans on a view made from the normal library
        import check_tempo

        bad += check_tempo.check(args.plant if args.plant in check_tempo.PLANTS else None)
    if "nml" in args.steps:  # stage 9: Traktor's collection.nml (a copy of the real one, never written) and synthetic ones
        import check_traktor

        bad += check_traktor.check(args.plant if args.plant in check_traktor.PLANTS else None)
        bad += check_traktor.check_writers(args.plant if args.plant in check_traktor.WRITE_PLANTS else None)
        bad += check_traktor.check_offsets(args.plant if args.plant in check_traktor.OFFSET_PLANTS else None)
    if paths and set(args.steps) - {"cache", "analyze", "tags", "ml", "train", "cv", "nml"}:
        bad += files(paths, args.steps, args.workers, args.mix_workers)
    if paths and "analyze" in args.steps:
        bad += analyze_files(paths, args.collection, args.tempo_tracks, args.workers, args.mix_workers,
                             args.plant if args.plant in PLANTS[:4] else None)
    if args.stems:
        bad += stems(args.stems, args.workers)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":  # spawn workers re-import this file
    main()
