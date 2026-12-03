"""
Core analysis for Puppi3's Track Analyzer: configuration, the models, the analysis cache, analyze_file()
and custom genre training. The command line is in cli.py.

Runs entirely on your machine (the DSP in Rust, track_analyzer_dsp; the models on TensorFlow):
  * BPM (fast-tempo aware), key + Camelot, loudness, energy curve
  * Discogs style classification (400 styles: Hard Trance, Acid, Techno, ...)
  * YOUR OWN genre labels, learned from example tracks you sort into folders
"""

from __future__ import annotations

import os
import re

# Keep TensorFlow quiet; must be set before TensorFlow loads.
os.environ.setdefault("TF_CPP_MIN_LOG_LEVEL", "3")

import hashlib
import json
import math
import sqlite3
import sys
import threading
import time
import unicodedata
from pathlib import Path

import numpy as np

# ----------------------------------------------------------------------------
# Configuration
# ----------------------------------------------------------------------------

from . import model_files  # noqa: E402 - the model list and downloader (no package imports: Docker runs it alone)
from .model_files import (  # noqa: E402,F401 - re-exported: other modules read these from analysis
    EXTRA_HEAD_FILES, EXTRA_HEADS, INSTRUMENT_FILES, INSTRUMENT_MODEL, MAEST_FILES, MODEL_BASE, MODEL_FILES,
    MOOD_FILES, MOODS, VOICE_MODEL, _fetch)

# Data (databases, models, backups) lives in data/ at the repo root; TRACK_ANALYZER_HOME overrides it.
HOME = Path(os.environ.get("TRACK_ANALYZER_HOME", Path(__file__).resolve().parents[2] / "data")).expanduser()
MODELS_DIR = HOME / "models"
CACHE_DB = HOME / "cache.db"
GENRE_MODEL = HOME / "my_genres.json"  # ml.saved: or my_genres.joblib, trained before stage 7
SETTINGS = HOME / "settings.json"  # choices made on the page (e.g. where Traktor's collection is), read by the CLI too


def _py_only() -> bool:
    """Inside traktor.python_only() (dsp/check.py's reference side): Python's own code."""
    try:
        from .traktor import _python_only
    except ImportError:
        return False
    return _python_only.get()


def app_setting(key: str, default=None, python: bool = False):
    """One setting from settings.json, or `default` (crates/store settings.rs; docs/RUST.md stage 13-1)."""
    f = _rust("settings_get", python or _py_only())
    if f is not None:
        try:
            return f(str(SETTINGS), key, default)
        except NotImplementedError:  # what Rust's JSON can't hold (an int past i64): Python's
            pass
    try:
        return json.loads(SETTINGS.read_text(encoding="utf-8")).get(key, default)
    except (OSError, ValueError, AttributeError):
        return default


def save_app_setting(key: str, value, python: bool = False) -> None:
    """Set (None: remove) one setting; written to a temporary file first, so a crash never leaves half a file."""
    f = _rust("settings_save", python or _py_only())
    if f is not None:
        try:
            return f(str(SETTINGS), key, value)
        except (NotImplementedError, TypeError, UnicodeEncodeError):
            pass
    try:
        s = json.loads(SETTINGS.read_text(encoding="utf-8"))
        s = s if isinstance(s, dict) else {}
    except (OSError, ValueError):
        s = {}
    if value is None:
        s.pop(key, None)
    else:
        s[key] = value
    SETTINGS.parent.mkdir(parents=True, exist_ok=True)
    tmp = SETTINGS.with_name(SETTINGS.name + ".part")
    tmp.write_text(json.dumps(s, indent=2, ensure_ascii=False), encoding="utf-8")
    tmp.replace(SETTINGS)

# Tempo window for a DJ library. Detected tempos are folded (x2 / ÷2) into it,
# so a 170 BPM hardcore track detected as 85 comes back as 170.
BPM_MIN = float(os.environ.get("TRACK_ANALYZER_BPM_MIN", "85"))
BPM_MAX = float(os.environ.get("TRACK_ANALYZER_BPM_MAX", "220"))

# groove_genre windows analysed in a mix: 1 = all of them (2 would be ~2x faster, but rougher)
GROOVE_STRIDE = 1

# Files longer than this are treated as DJ mixes and get a per-segment timeline.
MIX_THRESHOLD_SEC = float(os.environ.get("TRACK_ANALYZER_MIX_THRESHOLD", str(12 * 60)))

AUDIO_EXTS = {".mp3", ".wav", ".flac", ".aiff", ".aif", ".m4a", ".ogg", ".opus", ".wma"}

USE_MAEST = os.environ.get("TRACK_ANALYZER_MAEST", "1") not in ("0", "false", "no")
MAEST_BLOCKS = int(os.environ.get("TRACK_ANALYZER_MAEST_BLOCKS", "3"))  # 30 s blocks per track
MAEST_WEIGHT = 0.6  # share of MAEST in the blended style scores

VOICE_FEATURES = ["vocals", "vocal_share"]  # average voice probability; share of moments with vocals
# Energy-arc numbers from the short-term loudness, also for `colors explain`.
ARC_FEATURES = ["drop_lift_db", "intro_sec", "breakdown_share", "longest_break_sec", "dynamics_db"]

# Traktor's 7 track colours, as stored in collection.nml (INFO COLOR="1".."7"), in menu order.
COLOR_NAMES = ["Red", "Orange", "Yellow", "Green", "Blue", "Violet", "Magenta"]
COLOR_MODEL = HOME / "my_colors.json"  # ml.saved: or my_colors.joblib, trained before stage 7
# The app's shipped files (resources/ beside bin/ and src/, docs/RUST.md stage 15-6): the page, dj_genres.json, starters.
RESOURCES = Path(__file__).resolve().parents[2] / "resources"
# Starter models shipped with the app (scripts/make_starter.py): one DJ's colours and cues, used until you train your own.
# Their JSON is in resources/starter/; the .joblib they were made from stays in src/dj_track_analyzer/starter/.
STARTER_DIR = RESOURCES / "starter"
STARTER_COLOR_MODEL = STARTER_DIR / "colors.joblib"

# Genre is judged on the main section: style windows quieter than this many dB below the
# track's loud parts (intros, outros, breakdowns) are left out.
MAIN_SECTION_DB = float(os.environ.get("TRACK_ANALYZER_MAIN_SECTION_DB", "6"))

CACHE_VERSION = "effnet-bs64-1/v2-main"


def log(*args) -> None:
    print(*args, file=sys.stderr, flush=True)


# ----------------------------------------------------------------------------
# Essentia loading (lazy, so `--help` and `setup` stay fast)
# ----------------------------------------------------------------------------

_dsp = None


def dsp():
    """The Rust module (dsp/): Essentia's DSP steps, ported operation for operation, faster; bit for bit, or where
    its maths is more exact (libm calls, dsp/src/math.rs) within a float step (docs/WINDOWS.md)."""
    global _dsp
    if _dsp is None:
        import track_analyzer_dsp

        _dsp = track_analyzer_dsp
    return _dsp


def _rust(name: str, python: bool = False):
    """The Rust version of an analysis.py step (crates/store, crates/analysis; docs/RUST.md stage 4), or None with
    python=True (the reference, for dsp/check.py and the tests) or on a module built before stage 4."""
    return None if python else getattr(dsp(), name, None)


def _mask_u8(mask: np.ndarray) -> np.ndarray:
    return np.ascontiguousarray(mask, dtype=bool).view(np.uint8)


def _f32(x) -> bool:
    return isinstance(x, np.ndarray) and x.dtype == np.float32


_av = None


def pyav():
    """PyAV: `decode` reads files with it the way Essentia's AudioLoader did (docs/WINDOWS.md stage 2)."""
    global _av
    if _av is None:
        import av

        _av = av
    return _av


_tf = None
TF_VERSION = "2.15.0"  # the version Essentia bundled; another one may change the models' last bits


def tensorflow():
    """Python TensorFlow 2.15, imported on first use (it takes a few seconds). Graph and Head run the models on it,
    bit for bit as Essentia's own TensorFlow (docs/WINDOWS.md stage 4), unless the module has the TensorFlow C
    library built in (_session; then this is never imported)."""
    global _tf
    if _tf is None:
        os.environ.setdefault("TF_CPP_MIN_LOG_LEVEL", "2")  # no start-up chatter on stderr
        import tensorflow as tf

        if tf.__version__ != TF_VERSION:
            raise RuntimeError(f"TensorFlow {tf.__version__} is installed; the models need {TF_VERSION} (uv sync)")
        tf.get_logger().setLevel("ERROR")  # its deprecation notes (tf.GraphDef) are about TensorFlow 1 code, not ours
        _tf = tf
    return _tf


def _tensor(name: str) -> str:
    return name if ":" in name else name + ":0"


class _RustSession:
    """A graph on the TensorFlow 2.15 C library (crates/nets, in a module built with the `tf` feature; docs/RUST.md
    stage 2), run like a Python TF session: run(fetches, {name: array}), a list of names giving a list of arrays.
    Bit for bit as Python TF on the same machine."""

    def __init__(self, sess):
        self._sess = sess

    def run(self, fetches, feeds: dict):
        names = [fetches] if isinstance(fetches, str) else list(fetches)
        got = self._sess.run([(k, np.ascontiguousarray(v, dtype=np.float32)) for k, v in feeds.items()], names)
        out = [np.frombuffer(buf, np.float32).reshape(shape) for buf, shape in got]  # writable, no copy
        return out[0] if isinstance(fetches, str) else out


def nets_runtime() -> str:
    """What runs the model graphs: "Rust (TensorFlow C <version>)" or "Python TensorFlow <version>"."""
    m = dsp()
    if hasattr(m, "TfSession"):
        return f"Rust (TensorFlow C {m.tf_version()})"
    return f"Python TensorFlow {TF_VERSION}"


def _session(pb, python_tf: bool = False):
    """A session on a frozen graph: on the TensorFlow C library when the module has it, otherwise (or with
    python_tf, the reference dsp/check.py compares with) on Python TensorFlow."""
    m = dsp()
    if not python_tf and hasattr(m, "TfSession"):
        if m.tf_version() != TF_VERSION:
            raise RuntimeError(f"TensorFlow C {m.tf_version()} is built in; the models need {TF_VERSION}")
        return _RustSession(m.TfSession(str(pb)))
    tf = tensorflow()
    graph = tf.Graph()
    with graph.as_default():
        gd = tf.compat.v1.GraphDef()
        gd.ParseFromString(Path(pb).read_bytes())
        tf.import_graph_def(gd, name="")
    return tf.compat.v1.Session(graph=graph)


class Graph:
    """A frozen model graph with named inputs and outputs, as Essentia's TensorflowPredict: run({input: array})
    → {output: array}. args: what it was made from, so dsp/check.py can make Essentia's copy. python_tf: on Python
    TensorFlow even when the TensorFlow C library is built in (_session)."""

    def __init__(self, pb, inputs: list[str], outputs: list[str], python_tf: bool = False):
        self.args, self.outputs = (pb, list(inputs), list(outputs)), list(outputs)
        self._sess = _session(pb, python_tf)

    def run(self, feeds: dict) -> dict:
        # as TensorflowPredict: inputs lose their size-1 axes after the batch, outputs get size-1 axes after it up
        # to 4 dimensions
        got = self._sess.run([_tensor(o) for o in self.outputs],
                             {_tensor(k): v.reshape(v.shape[:1] + tuple(d for d in v.shape[1:] if d != 1))
                              for k, v in feeds.items()})
        return {o: v.reshape(v.shape[:1] + (1,) * (4 - v.ndim) + v.shape[1:]) if v.ndim < 4 else v
                for o, v in zip(self.outputs, got)}


class Head:
    """A classification head on (rows, features), as Essentia's TensorflowPredict2D: batches of 64 rows, the last
    one shorter (any other batching changes the last bits). python_tf: as Graph's."""

    BATCH = 64

    def __init__(self, pb, input: str, output: str, python_tf: bool = False):
        self.args, self.input, self.output = (pb, input, output), _tensor(input), _tensor(output)
        self._sess = _session(pb, python_tf)

    def __call__(self, x: np.ndarray) -> np.ndarray:
        x = np.ascontiguousarray(x, dtype=np.float32)
        if not len(x):
            raise RuntimeError("empty input")  # as TensorflowPredict2D
        return np.concatenate([self._sess.run(self.output, {self.input: x[i:i + self.BATCH]})
                               for i in range(0, len(x), self.BATCH)])


def models_present() -> bool:
    return all((MODELS_DIR / name).exists() for name in MODEL_FILES)


def download_models(maest: bool = True) -> None:
    missing = model_files.download(MODELS_DIR, maest)
    if not missing:
        log(f"Models ready in {MODELS_DIR}")
        return
    log("\nCouldn't reach essentia.upf.edu. Check that this opens in a browser:")
    log("  https://essentia.upf.edu/models/")
    log("If it does, download these files in the browser:")
    for name, url in missing:
        log(f"  {url}")
    log(f"and move them into this folder:\n  {MODELS_DIR}\nthen run `uv run dj-track-analyzer setup` again to check.")
    sys.exit(1)


_models = {}


def style_models():
    """Discogs-EffNet embedding model + 400-style head, loaded once."""
    if not models_present():
        raise RuntimeError(
            "Style models are not downloaded yet. Run:  uv run dj-track-analyzer setup"
        )
    if not _models:
        pb = str(MODELS_DIR / "discogs-effnet-bs64-1.pb")
        # the graph alone: effnet_embeddings makes its input as TensorflowPredictEffnetDiscogs does
        _models["embed"] = Graph(pb, [EFFNET_INPUT], [EFFNET_OUTPUT])
        _models["styles"] = Head(MODELS_DIR / "genre_discogs400-discogs-effnet-1.pb",
                                 input="serving_default_model_Placeholder", output="PartitionedCall:0")
        meta = json.loads((MODELS_DIR / "genre_discogs400-discogs-effnet-1.json").read_text())
        _models["classes"] = meta["classes"]
    return _models


_maest: dict = {}


def maest_present() -> bool:
    return all((MODELS_DIR / n).exists() for n in MAEST_FILES)


def warn_if_maest_missing() -> None:
    """Genres quietly fall back to EffNet only without MAEST, so say so before a long scan."""
    if USE_MAEST and not maest_present():
        log("MAEST isn't downloaded, so genres will use the EffNet model only (less accurate). "
            "Run `uv run dj-track-analyzer setup` to add it, or set TRACK_ANALYZER_MAEST=0 to silence this.")


def maest_input_name(meta: dict) -> str:
    """The graph's input node. This MAEST file calls it "melspectrogram"; Essentia's default
    ("serving_default_melspectrogram") doesn't exist in it, so it must be passed explicitly."""
    try:
        return meta["schema"]["inputs"][0]["name"]
    except (KeyError, IndexError, TypeError):
        return "melspectrogram"


def maest_available() -> bool:
    """MAEST is turned on, downloaded and hasn't failed in this process (doesn't load it)."""
    return USE_MAEST and maest_present() and not _maest.get("disabled")


def maest_model():
    """MAEST-519, loaded once as a plain graph (Graph) so a single run gives both the style
    predictions and the layer-7 embeddings. None when it's off, not downloaded, or fails to load.
    Any failure disables it for this process and is reported once in results."""
    if _maest.get("disabled"):
        return None
    if not (USE_MAEST and maest_present()):
        _maest["disabled"] = True
        _maest["why"] = "not installed" if USE_MAEST else "turned off"
        return None
    if "model" not in _maest:
        try:
            meta = json.loads((MODELS_DIR / "discogs-maest-30s-pw-519l-2.json").read_text())
            outs = {o.get("output_purpose"): o["name"] for o in meta["schema"]["outputs"]}
            pred = outs.get("predictions", "PartitionedCall/Identity_13")
            emb = outs.get("embeddings", "PartitionedCall/Identity_7")
            _maest["model"] = Graph(MODELS_DIR / "discogs-maest-30s-pw-519l-2.pb", [maest_input_name(meta)], [pred, emb])
            _maest.update(classes=meta["classes"], input=maest_input_name(meta), pred=pred, emb=emb)
        except Exception as err:
            _maest.update(disabled=True, why=f"failed to load: {err}")
            log(f"MAEST model unavailable ({err}); using EffNet only")
            return None
    return _maest


# EffNet makes one prediction per ~2 s window, stepping ~1 s (62 frames of 256 samples at 16 kHz).
EFFNET_HOP = 62 * 256
EFFNET_WIN = 128 * 256


def window_energy_db(mono16: np.ndarray, n: int, hop: int = EFFNET_HOP, win: int = EFFNET_WIN,
                     python: bool = False) -> np.ndarray:
    """Mean power (dB) of each EffNet window; windows past the end are -120, the last ones may be partial."""
    if _f32(mono16) and (f := _rust("window_energy_db", python)):
        return np.frombuffer(f(np.ascontiguousarray(mono16), n, hop, win), dtype=np.float32)
    x = np.asarray(mono16, dtype=np.float64)
    csum = np.concatenate([[0.0], np.cumsum(x * x)])
    start = np.arange(n) * hop
    end = np.minimum(start + win, len(x))
    out = np.full(n, -120.0, dtype=np.float32)
    ok = end > start
    out[ok] = 10 * np.log10((csum[end[ok]] - csum[start[ok]]) / (end[ok] - start[ok]) + 1e-12)
    return out


def main_section_mask(energy_db: np.ndarray, python: bool = False) -> np.ndarray:
    """True for windows in the track's main (loud) part; quiet intros/breakdowns are False."""
    if _f32(energy_db) and (f := _rust("main_section_mask", python)):
        return np.frombuffer(f(np.ascontiguousarray(energy_db), MAIN_SECTION_DB), dtype=np.bool_).copy()
    if len(energy_db) < 8:
        return np.ones(len(energy_db), dtype=bool)
    ref = np.percentile(energy_db, 90)
    mask = energy_db >= ref - MAIN_SECTION_DB
    if mask.mean() < 0.3:  # very dynamic track: keep the louder half instead
        mask = energy_db >= np.percentile(energy_db, 50)
    return mask


def masked_rows_mean(m: np.ndarray, mask: np.ndarray, python: bool = False):
    """m[mask].mean(axis=0) (numpy adds the rows one after another in float32)."""
    if _f32(m) and m.ndim == 2 and len(m) and mask.any() and (f := _rust("masked_rows_mean", python)):
        return np.frombuffer(f(np.ascontiguousarray(m), _mask_u8(mask)), dtype=np.float32)
    return m[mask].mean(axis=0)


def masked_mean(x: np.ndarray, mask: np.ndarray, python: bool = False):
    """x[mask].mean() of a 1-D array (numpy's pairwise float32 sum)."""
    if _f32(x) and mask.any() and (f := _rust("masked_mean", python)):
        return np.float32(f(np.ascontiguousarray(x), _mask_u8(mask)))
    return x[mask].mean()


def mean1d(x: np.ndarray, python: bool = False):
    """x.mean() of a 1-D array."""
    if _f32(x) and len(x) and (f := _rust("mean_f32", python)):
        return np.float32(f(np.ascontiguousarray(x)))
    return x.mean()


def pooled_effnet(mono16: np.ndarray, python: bool = False):
    """EffNet embeddings/styles averaged over the main section.
    Returns (emb, acts, emb_mean, acts_mean, coverage, mask)."""
    emb, acts = run_style_model(mono16)
    return pool_effnet(mono16, emb, acts, python=python)


def pool_effnet(mono16: np.ndarray, emb: np.ndarray, acts: np.ndarray, python: bool = False):
    """pooled_effnet's averaging, on EffNet's outputs."""
    mask = main_section_mask(window_energy_db(mono16, len(acts), python=python), python=python)
    if not mask.any():
        mask[:] = True
    return (emb, acts, masked_rows_mean(emb, mask, python), masked_rows_mean(acts, mask, python), float(mask.mean()),
            mask)


_moods: dict = {}


def mood_models() -> dict:
    """{mood: (model, index of the positive class)} for every mood head that's downloaded."""
    if "loaded" not in _moods:
        _moods["loaded"] = {}
        for m in MOODS:
            pb, js = MODELS_DIR / f"mood_{m}-discogs-effnet-1.pb", MODELS_DIR / f"mood_{m}-discogs-effnet-1.json"
            if not (pb.exists() and js.exists()):
                continue
            try:
                classes = json.loads(js.read_text())["classes"]
                idx = classes.index(m) if m in classes else 0
                model = Head(pb, input="model/Placeholder", output="model/Softmax")
                _moods["loaded"][m] = (model, idx)
            except Exception as err:
                log(f"mood model {m} unavailable ({err})")
    return _moods["loaded"]


def mood_patches(emb: np.ndarray) -> dict:
    """{mood: its positive-class probability per EffNet patch}. A head that fails on this track is left out."""
    out = {}
    for m, (model, idx) in mood_models().items():
        try:
            out[m] = np.asarray(model(emb), dtype=np.float32).reshape(len(emb), -1)[:, idx]
        except Exception as err:
            log(f"mood model {m} failed on this track ({err})")
    return out


def run_moods(emb: np.ndarray, mask: np.ndarray, patches: dict | None = None, python: bool = False) -> dict:
    """Mood scores 0-1 (share of the main section that sounds aggressive, happy, ...). A head that fails
    on this track is left out for this track only (the cache then counts it as missing, see deep_missing)."""
    patches = mood_patches(emb) if patches is None else patches
    return {m: round(float(masked_mean(p, mask, python)), 3) for m, p in patches.items()}


def moods_missing(cached: dict | None) -> bool:
    """True if a cached moods dict lacks a mood the loaded heads can measure."""
    return not set(mood_models()) <= set(cached or {})


def mood_heads_present() -> list[str]:
    """Moods whose head is downloaded (a file check: doesn't load TensorFlow)."""
    return [m for m in MOODS if _head_present(f"mood_{m}-discogs-effnet-1")]


_instr: dict = {}


def instrument_classes() -> list[str]:
    """The tagger's 40 instrument names (empty if it isn't downloaded)."""
    if "classes" not in _instr:
        js = MODELS_DIR / f"{INSTRUMENT_MODEL}.json"
        try:
            _instr["classes"] = list(json.loads(js.read_text())["classes"]) if js.exists() else []
        except Exception as err:
            log(f"instrument model metadata unreadable ({err})")
            _instr["classes"] = []
    return _instr["classes"]


def _load_head(name: str, default_output: str):
    """A classification head on the EffNet embeddings, with the graph's input/output names taken
    from its metadata rather than guessed (see MAEST). Returns (model, classes)."""
    pb, js = MODELS_DIR / f"{name}.pb", MODELS_DIR / f"{name}.json"
    meta = json.loads(js.read_text())
    schema = meta.get("schema", {})
    ins = [i["name"] for i in schema.get("inputs", [])]
    outs = [o["name"] for o in schema.get("outputs", []) if o.get("output_purpose") == "predictions"]
    model = Head(pb, input=ins[0] if ins else "model/Placeholder", output=outs[0] if outs else default_output)
    return model, list(meta["classes"])


def _head_present(name: str) -> bool:
    return (MODELS_DIR / f"{name}.pb").exists() and (MODELS_DIR / f"{name}.json").exists()


def instrument_features() -> list[str]:
    """Names of everything run_instruments measures, in a fixed order (the colour model's input)."""
    return instrument_classes() + (VOICE_FEATURES if _head_present(VOICE_MODEL) else [])


def instrument_model():
    """The instrument tagger, or None if it isn't downloaded or won't load."""
    if "model" not in _instr:
        _instr["model"] = None
        if _head_present(INSTRUMENT_MODEL) and instrument_classes():
            try:
                _instr["model"] = _load_head(INSTRUMENT_MODEL, "model/Sigmoid")[0]
            except Exception as err:
                _instr["why"] = f"{type(err).__name__}: {err}"
                log(f"instrument model unavailable ({err})")
    return _instr["model"]


def voice_model():
    """(voice/instrumental head, index of the 'voice' class), or None."""
    if "voice" not in _instr:
        _instr["voice"] = None
        if _head_present(VOICE_MODEL):
            try:
                model, classes = _load_head(VOICE_MODEL, "model/Softmax")
                _instr["voice"] = (model, classes.index("voice"))
            except Exception as err:
                _instr["why"] = f"{type(err).__name__}: {err}"
                log(f"vocals model unavailable ({err})")
    return _instr["voice"]


def instruments_missing(cached: dict | None) -> bool:
    """True if a cached instruments dict lacks something the downloaded models can measure."""
    if instrument_model() is None and voice_model() is None:
        return False
    return not set(instrument_features()) <= set(cached or {})


def run_instruments(emb: np.ndarray, mask: np.ndarray, python: bool = False) -> dict | None:
    """Instrument scores 0-1 over the main section, for all 40 instruments, plus vocals over the
    whole track. None if neither model is available."""
    out = {}
    model = instrument_model()
    if model is not None:
        try:
            p = np.asarray(model(emb), dtype=np.float32).reshape(len(emb), -1)
            out.update({c: round(float(v), 3) for c, v in zip(instrument_classes(), masked_rows_mean(p, mask, python))})
        except Exception as err:  # this track only; a load failure (instrument_model) is what turns it off
            log(f"instrument model failed on this track ({err})")
    voice = voice_model()
    if voice is not None:
        try:
            v = np.asarray(voice[0](emb), dtype=np.float32).reshape(len(emb), -1)[:, voice[1]]
            out.update(vocals=round(float(mean1d(v, python)), 3), vocal_share=round(float((v > 0.5).mean()), 3))
        except Exception as err:  # this track only
            log(f"vocals model failed on this track ({err})")
    return out or None


def extra_heads() -> dict:
    """{name: model} for the approachability/engagement heads that are downloaded."""
    if "extra" not in _instr:
        _instr["extra"] = {}
        for h in EXTRA_HEADS:
            name = f"{h}_regression-discogs-effnet-1"
            if _head_present(name):
                try:
                    _instr["extra"][h] = _load_head(name, "model/Identity")[0]
                except Exception as err:
                    log(f"{h} model unavailable ({err})")
    return _instr["extra"]


def energy_arc(short_term: np.ndarray, python: bool = False) -> dict:
    """How the track's energy moves, from the short-term loudness (10 values per second):
    drop_lift_db: loudest moments above the typical level; intro_sec: time to reach full energy;
    breakdown_share / longest_break_sec: time spent 6 dB+ below the loud parts (not counting the
    intro/outro); dynamics_db: loud parts minus quiet parts. Silence (below -70 LUFS) counts as quiet where it
    is part of the track: silence before the music adds to intro_sec, a silent gap is a break. Silence after the
    music is file padding, left out (all the silence in a test collection of ~470 tracks was at the end)."""
    if (f := _rust("energy_arc", python)):
        return f(np.ascontiguousarray(short_term, dtype=np.float32))
    s_all = np.asarray(short_term, dtype=np.float32)
    sound = np.isfinite(s_all) & (s_all > -70)
    s = s_all[sound]
    if len(s) < 50:
        return {k: None for k in ARC_FEATURES}  # too short to say; counts as measured
    end = int(np.flatnonzero(sound)[-1]) + 1
    s_all, sound = s_all[:end], sound[:end]
    hop = 0.1
    p90 = float(np.percentile(s, 90))
    quiet = ~sound | (s_all < p90 - 6)
    longest, i = 0, 0
    while i < len(quiet):
        if quiet[i]:
            j = i
            while j < len(quiet) and quiet[j]:
                j += 1
            if i > 0 and j < len(quiet):  # a breakdown, not the intro or outro
                longest = max(longest, j - i)
            i = j
        else:
            i += 1
    return {
        "drop_lift_db": round(float(np.percentile(s, 95) - np.median(s)), 2),
        "intro_sec": round(next((k for k, v in enumerate(s_all) if sound[k] and v >= p90 - 3), 0) * hop, 1),
        "breakdown_share": round(float(quiet.mean()), 3),
        "longest_break_sec": round(longest * hop, 1),
        "dynamics_db": round(p90 - float(np.percentile(s, 10)), 2),
    }


def run_extras(emb: np.ndarray, short_term: np.ndarray, python: bool = False) -> dict:
    """Approachability/engagement (whole track) + energy arc."""
    out = energy_arc(short_term, python)
    for h, model in extra_heads().items():
        try:
            out[h] = round(float(mean1d(np.asarray(model(emb), dtype=np.float32).reshape(len(emb), -1)[:, 0], python)), 3)
        except Exception as err:  # this track only; extras_missing then asks for it again
            log(f"{h} model failed on this track ({err})")
    return out


def extras_missing(cached: dict | None) -> bool:
    return not (set(ARC_FEATURES) | set(extra_heads())) <= set(cached or {})


def top_instruments(scores: dict | None, n: int = 5, min_score: float = 0.1) -> dict:
    """The strongest instruments (vocals are reported separately, as 'vocal_share')."""
    inst = ((k, v) for k, v in (scores or {}).items() if k not in VOICE_FEATURES and v >= min_score)
    return dict(sorted(inst, key=lambda kv: -kv[1])[:n])


def color_inputs(emb_mean: np.ndarray, acts_mean: np.ndarray | None, info: dict,
                 maest: np.ndarray | None = None, instruments: dict | None = None,
                 extra: dict | None = None) -> dict:
    """Everything the colour model may look at, as named blocks.
    info: bpm, lufs, loudness_range, key ("A minor"), key_strength, mood_<name> (any may be missing).
    instruments: {instrument: score} from run_instruments. extra: from run_extras (any may be missing;
    defaults are typical values in a club collection)."""
    def num(v, default, scale):
        return (default if v is None else float(v)) / scale
    key = info.get("key") or ""
    extras = [
        num(info.get("bpm"), 130.0, 100.0),
        num(info.get("lufs"), -9.0, 10.0),
        num(info.get("loudness_range"), 6.0, 10.0),
        1.0 if key.endswith("minor") else 0.0 if key.endswith("major") else 0.5,
        num(info.get("key_strength"), 0.6, 1.0),
    ] + [num(info.get(f"mood_{m}"), 0.5, 1.0) for m in MOODS]
    ex = extra or {}
    approach = [num(ex.get("approachability"), 0.19, 1.0), num(ex.get("engagement"), 0.95, 1.0)]
    arc = [num(ex.get("drop_lift_db"), 1.5, 1.0), num(ex.get("intro_sec"), 13.0, 10.0),
           num(ex.get("breakdown_share"), 0.09, 1.0), num(ex.get("longest_break_sec"), 11.0, 10.0),
           num(ex.get("dynamics_db"), 5.6, 1.0)]
    return {"sound": np.asarray(emb_mean, dtype=np.float32),
            "styles": np.asarray(acts_mean if acts_mean is not None else np.zeros(400), dtype=np.float32),
            "maest": np.asarray(maest if maest is not None else np.zeros(768), dtype=np.float32),
            "instruments": np.asarray([(instruments or {}).get(c, 0.0) for c in instrument_features()],
                                      dtype=np.float32),
            "extras": np.asarray(extras, dtype=np.float32),
            "approach": np.asarray(approach, dtype=np.float32),
            "arc": np.asarray(arc, dtype=np.float32)}


FEATURE_SETS = {"sound": ["sound", "extras"], "styles": ["styles", "extras"], "all": ["sound", "styles", "extras"],
                "maest": ["maest", "extras"], "maest+sound": ["maest", "sound", "extras"],
                "instruments": ["instruments", "extras"], "maest+instruments": ["maest", "instruments", "extras"],
                "maest+sound+instruments": ["maest", "sound", "instruments", "extras"],
                # the small descriptor blocks get extra weight in the model (colors.WEIGHTED_SETS)
                "maest+sound+descriptors": ["maest", "sound", "extras", "instruments", "approach", "arc"]}


def color_features(inputs: dict, feature_set: str) -> np.ndarray:
    return np.concatenate([inputs[k] for k in FEATURE_SETS[feature_set]])


_color_bundle: dict = {}


def own_or_starter(own: Path, starter: Path) -> Path | None:
    """Your trained model (ml.saved: its .json, or an older .joblib), else the starter model shipped with the
    app, else None."""
    from . import ml

    return ml.saved(own) or ml.saved(starter)


def _load_color(path: Path | None):
    from . import ml

    path = ml.saved(path) if path is not None else None
    if path is None:
        return None
    mtime = (st := path.stat()).st_mtime_ns, st.st_size  # size too: on Windows two quick writes can share a time
    hit = _color_bundle.get(path)
    if not hit or hit[0] != mtime:
        from . import colors, ml

        # Models trained before the move into the dj_track_analyzer package pickled colors.BlockWeights
        # under the plain module name `colors`.
        sys.modules.setdefault("colors", colors)
        hit = _color_bundle[path] = (mtime, ml.load(path))  # its models predicted in Rust (crates/ml)
    return hit[1]


def color_model():
    """Your trained colour model, else the starter. For review, confidence and what's new to learn; what predicts a
    colour is the switch (color_model_mode)."""
    return _load_color(own_or_starter(COLOR_MODEL, STARTER_COLOR_MODEL))


def starter_color_model():
    return _load_color(STARTER_COLOR_MODEL)


# The Setup tab's colour and cue switches (settings `colour_model_mode`, `cue_model_mode`), labelled as the genre one:
# the starter (one DJ's habits, shipped with the app), Both (a mix of yours and the starter's, w of yours: the mix
# measured best on your tracks at training, from SWITCH_WEIGHTS) or Mine only. Unset = auto: the one with the lowest
# error `train` measured on your tracks, the starter scored only on tracks it didn't learn from (the `switch` record in
# your model; make_starter.py stores hashes of the tracks each starter learned from).
MODEL_MODES = ("starter", "both", "mine")
SWITCH_WEIGHTS = (0.25, 0.5, 0.75)
SWITCH_MIN_FAIR = 30  # tracks the starter didn't learn from, needed to measure it (and Both) on yours
SWITCH_DEFAULT_WEIGHT = 0.5  # Both when it couldn't be measured


def switch_mode(setting: str, own: dict | None, starter_ok: bool) -> str:
    """The switch as it applies now: the starter until you've trained (or Mine only when there's no starter);
    then your choice, or, unset, the lowest measured error (Mine only for a model trained before measuring)."""
    if not own or own.get("starter"):
        return "starter"
    if not starter_ok:
        return "mine"
    chosen = app_setting(setting)
    if chosen in MODEL_MODES:
        return chosen
    return (own.get("switch") or {}).get("auto") or "mine"


def switch_weight(own: dict | None) -> float:
    """Both's share of yours: the measured best, else half."""
    w = ((own or {}).get("switch") or {}).get("both_weight")
    return float(w) if w is not None else SWITCH_DEFAULT_WEIGHT


def own_color_model():
    return _load_color(COLOR_MODEL)


def color_model_mode() -> str:
    from . import ml

    return switch_mode("colour_model_mode", own_color_model(), ml.saved(STARTER_COLOR_MODEL) is not None)


def _norm_ident(text: str) -> str:
    text = "".join(c for c in unicodedata.normalize("NFKD", text) if not unicodedata.combining(c))
    text = re.sub(r"\((original|extended)( mix)?\)|\b(original|extended) mix\b", " ", text.lower())
    return " ".join(re.sub(r"[^\w]+", " ", text).split())


STARTER_SALT = "puppi3-track-analyzer-starter-1"


def track_hash(p: Path | str) -> str:
    """An anonymous id for a track, the same on anyone's computer for the same release: a salted hash of its
    artist and title tags (normalised; "(Original Mix)" dropped), else of its file name. For the starters' list of
    tracks they learned from (make_starter.py), so `train` can leave those out when it scores the starter."""
    from .collection import read_tags

    p = Path(p)
    t = read_tags(p) if p.exists() else {}
    if t.get("artist") and t.get("title"):
        ident = _norm_ident(t["artist"]) + "|" + _norm_ident(t["title"])
    else:
        ident = "file|" + _norm_ident(p.stem)
    return hashlib.sha256(f"{STARTER_SALT}|{ident}".encode()).hexdigest()[:16]


def describe_position(pos: float) -> dict:
    """1.0 = Red ... 7.0 = Magenta on the user's colour scale."""
    pos = float(np.clip(pos, 1, len(COLOR_NAMES)))
    value = int(round(pos))
    out = {"color": COLOR_NAMES[value - 1], "value": value, "position": round(pos, 2)}
    lean = pos - value
    if abs(lean) >= 0.25:
        nb = value + (1 if lean > 0 else -1)
        out["leaning"] = COLOR_NAMES[nb - 1]
    return out


def color_position(b: dict | None, emb_mean, acts_mean, info: dict, maest=None, instruments=None,
                   extra=None) -> tuple[float, int | None, float | None] | None:
    """One model's (scale position, and for a class model its likeliest colour and how likely), or None when it can't place
    the track (no model, an older one, a feature it needs is missing)."""
    if b is None or "feature_set" not in b:  # no model, or one from an older version: retrain
        return None
    if "maest" in b["feature_set"] and maest is None:
        return None  # this model needs MAEST features we don't have for this track
    if "instruments" in FEATURE_SETS[b["feature_set"]] and (not instruments or b.get("instruments") != instrument_features()):
        return None  # needs instrument scores we don't have (or the tagger changed since training)
    if "arc" in FEATURE_SETS[b["feature_set"]] and extra is None:
        return None  # needs the energy arc / approachability we don't have for this track
    if any(info.get(f"mood_{m}") is None for m in mood_heads_present()):
        return None  # a mood wasn't measured for this track; color_inputs would put a made-up 0.5 there
    x = color_features(color_inputs(emb_mean, acts_mean, info, maest, instruments, extra),
                       b["feature_set"]).reshape(1, -1)
    if b["kind"] == "classes":
        probs = b["model"].predict_proba(x)[0]
        classes = list(b["model"].classes_)
        return (float(sum(p * c for p, c in zip(probs, classes))), int(classes[int(np.argmax(probs))]),
                round(float(probs.max()), 2))
    pos = float(b["model"].predict(x)[0])
    if b.get("calibrator") is not None:
        pos = float(b["calibrator"].predict([pos])[0])
    return float(np.clip(pos, 1, len(COLOR_NAMES))), None, None


def both_cv(own: dict) -> dict | None:
    """Both's cross-validated positions (yours from training's cross-validation, the starter's as measured then),
    for its confidence. None when training didn't record the starter's."""
    cv, sw = own.get("cv"), own.get("switch") or {}
    sp = sw.get("starter_position")
    if not cv or not sp or len(sp) != len(cv["position"]):
        return None
    w = switch_weight(own)
    keep = [i for i, v in enumerate(sp) if v is not None]
    return {"position": [w * cv["position"][i] + (1 - w) * sp[i] for i in keep],
            "truth": [cv["truth"][i] for i in keep]}


def confidence_bundle() -> dict | None:
    """What colour confidences are read from, per the switch: the model in use's cross-validated positions (Both:
    the mix of yours and the starter's measured at training; without that record, yours)."""
    mode = color_model_mode()
    if mode == "starter":
        return starter_color_model()
    own = own_color_model()
    cv = both_cv(own) if mode == "both" else None
    return {"cv": cv} if cv else own


def predict_color(emb_mean: np.ndarray, acts_mean: np.ndarray | None, info: dict,
                  maest: np.ndarray | None = None, instruments: dict | None = None,
                  extra: dict | None = None) -> dict | None:
    """The colour per the switch: the starter's, yours, or Both (w of yours + the rest the starter's, on the scale;
    where only one of them can place the track, that one)."""
    mode = color_model_mode()
    args = (emb_mean, acts_mean, info, maest, instruments, extra)
    own = own_color_model() if mode != "starter" else None
    b = own if mode != "starter" else starter_color_model()
    got = color_position(b, *args)
    if mode == "both":
        st = color_position(starter_color_model(), *args)
        if got is None and st is None:
            return None
        if got is None or st is None:
            pos, hard, prob = got or st
            b = own if got is not None else starter_color_model()
        else:
            w = switch_weight(own)
            pos = w * got[0] + (1 - w) * st[0]
            out = describe_position(pos)
            out["confidence"] = color_confidence(confidence_bundle(), pos, out["value"])
            return out
    elif got is None:
        return None
    else:
        pos, hard, prob = got
    out = describe_position(pos)
    if hard is not None:  # a class model: its likeliest colour, and how likely
        out.update(color=COLOR_NAMES[hard - 1], value=hard, confidence=prob)
        return out
    out["confidence"] = color_confidence(b, pos, out["value"])
    return out


def color_confidence(b: dict, pos: float, colour: int, within: int = 0) -> float | None:
    """How often tracks the model placed near `pos` in cross-validation (so without having seen
    them) really had `colour` (within=1: that colour or a neighbour). Smoothed over nearby positions
    and pulled toward the overall rate where few tracks landed. None for models trained before
    this existed (retrain with `colors train`)."""
    cv = b.get("cv")
    if not cv:
        return None
    p, y = np.asarray(cv["position"], dtype=float), np.asarray(cv["truth"], dtype=float)
    hit = (np.abs(y - colour) <= within).astype(float)
    prior = float((np.abs(y - np.clip(np.round(p), 1, len(COLOR_NAMES))) <= within).mean())
    w = np.exp(-0.5 * ((p - float(np.clip(pos, 1, len(COLOR_NAMES)))) / 0.3) ** 2)
    k = 5.0  # pseudo-tracks of prior
    return round(float((w @ hit + k * prior) / (w.sum() + k)), 2)


def _maest_audio(mono16: np.ndarray) -> np.ndarray:
    """The most energetic 30 s blocks of the track, joined (short tracks are looped to 30 s)."""
    block = 30 * 16000
    x = np.asarray(mono16, dtype=np.float32)
    if len(x) < block:
        x = np.tile(x, int(np.ceil(block / max(len(x), 1))))[:block]
    n = len(x) // block
    energy = [float(np.mean(x[i * block:(i + 1) * block] ** 2)) for i in range(n)]
    chosen = sorted(np.argsort(energy)[::-1][:max(1, MAEST_BLOCKS)])
    return np.concatenate([x[i * block:(i + 1) * block] for i in chosen])


# TensorflowPredictMAEST's own input pipeline, reproduced so one graph run can return two outputs:
# MusiCNN mel bands (512/256 frames at 16 kHz), normalised with MAEST's training statistics, cut into
# 30 s patches. Checked on the Mac 2026-10-21: identical to TensorflowPredictMAEST (max diff 2e-7).
MAEST_MEL_MEAN, MAEST_MEL_STD = 2.06755686098554, 1.268292820667291
MAEST_PATCH, MAEST_PATCH_HOP = 1876, 1875


def musicnn_mels(x: np.ndarray, streaming: bool = False) -> np.ndarray:
    """Essentia's TensorflowInputMusiCNN on every frame of 16 kHz audio, cut as FrameGenerator(frameSize=512,
    hopSize=256, startFromZero=False): (frames, 96) float32, in Rust (within a float step; docs/WINDOWS.md stage 3).
    streaming: frames as the streaming FrameCutter inside TensorflowPredictEffnetDiscogs gives them (a silent first
    frame comes out as silence)."""
    m = dsp()
    x = np.ascontiguousarray(x, dtype=np.float32)
    out = np.empty((m.musicnn_frame_count(len(x)), 96), dtype=np.float32)
    m.musicnn_mels(x, out, streaming=streaming)
    return out


def _maest_patches(audio: np.ndarray) -> np.ndarray:
    frames = musicnn_mels(audio)
    frames = (frames - MAEST_MEL_MEAN) / (2 * MAEST_MEL_STD)
    n = max(0, (len(frames) - MAEST_PATCH) // MAEST_PATCH_HOP + 1)
    return np.stack([frames[i * MAEST_PATCH_HOP: i * MAEST_PATCH_HOP + MAEST_PATCH] for i in range(n)]) if n else \
        np.zeros((0, MAEST_PATCH, frames.shape[1] if frames.ndim == 2 else 96), dtype=np.float32)


def run_maest(mono16: np.ndarray) -> tuple[np.ndarray | None, np.ndarray | None]:
    """(style scores, layer-7 embedding) from the most energetic 30 s blocks of the track, in one
    pass; (None, None) when MAEST isn't available."""
    m = maest_model()
    if m is None:
        return None, None
    try:
        preds, embs = [], []
        for patch in _maest_patches(_maest_audio(mono16)):  # the graph takes one patch per run
            out = m["model"].run({m["input"]: patch[None, None, :, :].copy()})
            preds.append(np.asarray(out[m["pred"]], dtype=np.float32).reshape(-1))
            emb = np.asarray(out[m["emb"]], dtype=np.float32)
            embs.append(emb.reshape(-1, emb.shape[-1]).mean(axis=0))  # average over tokens
        if not preds:
            raise RuntimeError("audio too short for a MAEST patch")
    except Exception as err:  # this track only; a load failure (maest_model) is what turns MAEST off
        _maest["why"] = f"failed on this track: {err}"
        log(f"MAEST failed on this track ({err}); its genre uses EffNet only")
        return None, None
    return np.mean(preds, axis=0), np.mean(embs, axis=0)


def maest_classes() -> list[str]:
    if "classes" not in _maest:
        _maest["classes"] = json.loads((MODELS_DIR / "discogs-maest-30s-pw-519l-2.json").read_text())["classes"]
    return _maest["classes"]


def label_scores(effnet_mean: np.ndarray, maest_mean: np.ndarray | None = None, python: bool = False) -> dict[str, float]:
    """Blend both models into one {"Electronic---Hard Trance": score} map, in a fixed order: EffNet's classes, then
    the ones only MAEST has (a set's order changes with each process's string hashes: docs/notes/bugs.md)."""
    if (f := _rust("label_scores", python)):
        maest = None if maest_mean is None else np.ascontiguousarray(maest_mean, dtype=np.float64)
        return f(style_models()["classes"], np.ascontiguousarray(effnet_mean, dtype=np.float64),
                 maest_classes() if maest is not None else None, maest, MAEST_WEIGHT)
    e = dict(zip(style_models()["classes"], map(float, effnet_mean)))
    if maest_mean is None:
        return e
    m = dict(zip(maest_classes(), map(float, maest_mean)))
    # MAEST scores run higher than EffNet's (~1.3x on this collection), so a style only one model
    # knows (Neo Trance, UK Funky, ...) stands in for the missing one at this track's EffNet/MAEST
    # ratio over the shared styles, instead of counting unblended and scoring a bit high.
    shared = [lab for lab in e if lab in m]
    m_sum = sum(m[lab] for lab in shared)
    ratio = sum(e[lab] for lab in shared) / m_sum if m_sum > 0 else 1.0
    out = {}
    for lab in [*e, *(lab for lab in m if lab not in e)]:
        if lab in shared:
            out[lab] = (1 - MAEST_WEIGHT) * e[lab] + MAEST_WEIGHT * m[lab]
        elif lab in m:
            out[lab] = (1 - MAEST_WEIGHT) * m[lab] * ratio + MAEST_WEIGHT * m[lab]
        else:  # none today: all 400 EffNet styles are in MAEST
            out[lab] = e[lab]
    return out


# ----------------------------------------------------------------------------
# Small helpers
# ----------------------------------------------------------------------------

PITCH = {
    "C": 0, "B#": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "Fb": 4,
    "F": 5, "E#": 5, "F#": 6, "Gb": 6, "G": 7, "G#": 8, "Ab": 8, "A": 9,
    "A#": 10, "Bb": 10, "B": 11, "Cb": 11,
}
# Camelot number by pitch class
CAMELOT_MINOR = {8: 1, 3: 2, 10: 3, 5: 4, 0: 5, 7: 6, 2: 7, 9: 8, 4: 9, 11: 10, 6: 11, 1: 12}
CAMELOT_MAJOR = {11: 1, 6: 2, 1: 3, 8: 4, 3: 5, 10: 6, 5: 7, 0: 8, 7: 9, 2: 10, 9: 11, 4: 12}


def camelot(key: str, scale: str) -> str | None:
    pc = PITCH.get(key)
    if pc is None:
        return None
    if scale == "minor":
        return f"{CAMELOT_MINOR[pc]}A"
    return f"{CAMELOT_MAJOR[pc]}B"


def fold_bpm(bpm: float) -> float:
    if bpm <= 0 or not math.isfinite(bpm):  # infinity looped forever
        return bpm
    while bpm < BPM_MIN:
        bpm *= 2
    while bpm >= BPM_MAX:
        bpm /= 2
    return bpm


def round_bpm(bpm: float | None) -> int | None:
    """BPMs are whole numbers everywhere (stored, shown, judged); the user's choice 2026-10-22."""
    return int(math.floor(float(bpm) + 0.5)) if bpm else None  # halves up, as SQLite's ROUND (Python's round() goes to even)


def fmt_time(sec: float) -> str:
    sec = int(round(sec))
    h, rem = divmod(sec, 3600)
    m, s = divmod(rem, 60)
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def resolve_audio(path: str) -> Path:
    p = Path(os.path.expanduser(path.strip().strip('"').strip("'"))).resolve()
    if not p.exists():
        raise FileNotFoundError(f"No such file: {p}")
    if p.is_dir():
        raise IsADirectoryError(f"{p} is a folder; use analyze_folder for folders")
    if p.suffix.lower() not in AUDIO_EXTS:
        raise ValueError(f"{p.name} is not an audio file this tool reads ({', '.join(sorted(AUDIO_EXTS))})")
    return p


def split_style(label: str) -> tuple[str, str]:
    # Discogs labels look like "Electronic---Hard Trance"
    if "---" in label:
        parent, style = label.split("---", 1)
        return style, parent
    return label, ""


# ----------------------------------------------------------------------------
# Embedding cache (so training and re-analysis don't redo the slow part)
# ----------------------------------------------------------------------------


_db_ready: dict = {}
_db_local = threading.local()  # one open connection per thread and cache file (sqlite3 connections are per thread)


def _db(python: bool = False) -> sqlite3.Connection:
    """This thread's connection to CACHE_DB, its tables created or brought up to date on first use (in Rust when the
    module has it: crates/store, on this same connection, so the process has one SQLite)."""
    cons = _db_local.__dict__.setdefault("cons", {})
    con = cons.get(str(CACHE_DB))
    if con is not None and CACHE_DB.exists():
        return con
    if not CACHE_DB.exists():
        _db_ready.pop(str(CACHE_DB), None)  # deleted meanwhile: create the tables again
    HOME.mkdir(parents=True, exist_ok=True)
    con = cons[str(CACHE_DB)] = sqlite3.connect(CACHE_DB, timeout=60)  # several scan workers may write at once
    if _db_ready.get(str(CACHE_DB)):
        return con
    if (f := _rust("cache_schema", python)):
        f(con, CACHE_VERSION)
        _db_ready[str(CACHE_DB)] = True
        return con
    con.execute(
        "CREATE TABLE IF NOT EXISTS emb (k TEXT PRIMARY KEY, path TEXT, duration REAL,"
        " embedding BLOB, styles BLOB, ver TEXT)"
    )
    con.execute("CREATE TABLE IF NOT EXISTS deep (k TEXT PRIMARY KEY, path TEXT, maest BLOB, moods TEXT,"
                " instruments TEXT, extra TEXT, maest_styles BLOB, ver TEXT)")
    for table, cols in (("emb", {"ver": "TEXT"}),
                        ("deep", {"instruments": "TEXT", "extra": "TEXT", "maest_styles": "BLOB", "ver": "TEXT"})):
        have = {r[1] for r in con.execute(f"PRAGMA table_info({table})")}
        for col, typ in cols.items():
            if col not in have:
                try:  # caches from older versions
                    con.execute(f"ALTER TABLE {table} ADD COLUMN {col} {typ}")
                except sqlite3.OperationalError:
                    pass  # another worker added it first
    con.execute("CREATE INDEX IF NOT EXISTS ix_emb_path ON emb(path)")
    if con.execute("PRAGMA user_version").fetchone()[0] < 1:
        # Rows from before the `ver` column: the ones whose key still matches their file were
        # written by this version (the key includes CACHE_VERSION).
        for table in ("emb", "deep"):
            for k, path in con.execute(f"SELECT k, path FROM {table} WHERE ver IS NULL").fetchall():
                try:
                    if os.path.exists(path) and _cache_key(Path(path), python=True) == k:
                        con.execute(f"UPDATE {table} SET ver=? WHERE k=?", (CACHE_VERSION, k))
                except OSError:
                    pass
        con.execute("PRAGMA user_version = 1")
    con.commit()
    _db_ready[str(CACHE_DB)] = True
    return con


def _audio_length(p: Path, python: bool = False) -> float | None:
    """mutagen's audio length of the file (None where it can't tell): crates/tags, or mutagen with python=True."""
    length = _rust("audio_length", python)
    if length is not None:
        return length(str(p))
    try:
        import mutagen

        f = mutagen.File(p)
        return float(f.info.length) if f is not None and f.info else None
    except Exception:
        return None


# {path: target BPM / source BPM} while a tempo view is in use (tempo.use_view): its cache stores the
# stretched audio's length, so the file's own length must be scaled to compare. Applied only while the
# view's cache is the one being read: base_cache() and web.library() leave it filled.
STRETCH: dict[str, float] = {}


def _recover_length(p: Path) -> float | None:
    """The file's audio length to match cached durations against (a tempo view's cache holds the stretched length)."""
    length = _audio_length(p)
    if length is not None and "|tempo-" in CACHE_VERSION:  # STRETCH stays filled while the native one is read (base_cache)
        length /= STRETCH.get(str(p), 1.0)
    return length


def _recover_key(con: sqlite3.Connection, p: Path, key: str, python: bool = False) -> bool:
    """A tag edit (ours, Traktor's, any tagger's) changes a file's size and date, and with them the
    cache key, although the audio is the same. If this path has a cached analysis from this version
    whose duration matches the file's audio length, move it to the new key. True if recovered."""
    if (f := _rust("cache_recover", python)):
        return f(con, str(p), CACHE_VERSION, key, lambda: _recover_length(p))
    rows = con.execute("SELECT k, duration FROM emb WHERE path=? AND ver=? ORDER BY rowid DESC",
                       (str(p), CACHE_VERSION)).fetchall()
    if not rows:
        return False
    length = _recover_length(p)
    if length is None:
        return False
    for old, duration in rows:
        if duration is not None and abs(duration - length) < 0.25:  # decoders agree within ~0.05 s
            con.execute("UPDATE OR REPLACE emb SET k=? WHERE k=?", (key, old))
            con.execute("UPDATE OR REPLACE deep SET k=? WHERE k=?", (key, old))
            con.commit()
            return True
    return False


def prune_cache(missing_for_good, never_read=lambda path: False, python: bool = False) -> int:
    """Drop cache rows nothing can reach any more: rows from another cache version (keys include it, and
    _recover_key only looks at this version's), rows for files that are gone for good (missing_for_good(path),
    which spares drives that aren't plugged in), and a file's older keys once its current key has a row. A
    file whose current key has no row keeps its old ones: _recover_key may still move one over. Also every row
    of a path scans never read: never_read(path) (Syncthing conflict copies) or the decomposed spelling of a
    path whose composed spelling has rows too (macOS opens both; scans use the composed one). Returns the
    number of rows dropped (emb + deep)."""
    if (f := _rust("cache_prune", python)):
        with _db() as con:
            return f(con, CACHE_VERSION, missing_for_good, never_read)
    dropped = 0
    with _db(python) as con:
        for table in ("emb", "deep"):
            rows = con.execute(f"SELECT k, path, ver FROM {table}").fetchall()
            paths = {path for _k, path, _v in rows}
            unused = {path for path in paths if never_read(path)
                      or (unicodedata.normalize("NFC", path) != path and unicodedata.normalize("NFC", path) in paths)}
            current = {}  # path -> its current key (None: gone or unreadable)
            for path in paths - unused:
                try:
                    current[path] = _cache_key(Path(path), python=True)
                except OSError:
                    current[path] = None
            have = {k for k, _p, _v in rows}
            dead = []
            for k, path, ver in rows:
                if path in unused:
                    dead.append((k,))
                    continue
                cur = current[path]
                if k == cur:
                    continue
                if ver != CACHE_VERSION or (cur is None and missing_for_good(path)) or cur in have:
                    dead.append((k,))
            con.executemany(f"DELETE FROM {table} WHERE k=?", dead)
            dropped += len(dead)
    return dropped


def _get(sql: str, p: Path):
    """The Python reference of the cache reads (the Rust ones: crates/store)."""
    try:
        key = _cache_key(p, python=True)
    except FileNotFoundError:
        return None  # the file is gone: nothing cached for it counts
    with _db(python=True) as con:
        row = con.execute(sql, (key,)).fetchone()
        if row is None and _recover_key(con, p, key, python=True):
            row = con.execute(sql, (key,)).fetchone()
    return row


def deep_get(p: Path, python: bool = False):
    """Cached (MAEST embedding or None, moods dict, instruments dict or None, extras dict or None)
    for a file, or None if not cached. Extras: approachability, engagement, energy arc."""
    if (f := _rust("cache_deep_get", python)):
        with _db() as con:
            row = f(con, str(p), CACHE_VERSION, lambda: _recover_length(p))
        if row is None:
            return None
        return (np.frombuffer(row[0], dtype=np.float32) if row[0] is not None else None, *row[1:])
    row = _get("SELECT maest, moods, instruments, extra FROM deep WHERE k=?", p)
    if not row:
        return None
    maest = np.frombuffer(row[0], dtype=np.float32) if row[0] else None
    return (maest, json.loads(row[1] or "{}"), json.loads(row[2]) if row[2] else None,
            json.loads(row[3]) if row[3] else None)


def maest_cached(p: Path, python: bool = False) -> tuple[np.ndarray, np.ndarray] | None:
    """Cached (MAEST style scores, MAEST embedding), so a rescan doesn't run MAEST again."""
    if (f := _rust("cache_maest_get", python)):
        with _db() as con:
            row = f(con, str(p), CACHE_VERSION, lambda: _recover_length(p))
        return None if row is None else (np.frombuffer(row[0], dtype=np.float32), np.frombuffer(row[1], dtype=np.float32))
    row = _get("SELECT maest_styles, maest FROM deep WHERE k=?", p)
    if not row or not row[0] or not row[1]:
        return None
    return np.frombuffer(row[0], dtype=np.float32), np.frombuffer(row[1], dtype=np.float32)


def deep_put(p: Path, maest: np.ndarray | None, moods: dict, instruments: dict | None = None,
             extra: dict | None = None, maest_styles: np.ndarray | None = None, python: bool = False) -> None:
    def blob(a):
        return a.astype(np.float32).tobytes() if a is not None else None

    if (f := _rust("cache_deep_put", python)):
        with _db() as con:
            f(con, str(p), CACHE_VERSION, blob(maest), moods, instruments, extra, blob(maest_styles))
        return
    with _db(python) as con:
        if maest is None or maest_styles is None:  # keep MAEST results cached earlier for the same audio
            old = con.execute("SELECT maest, maest_styles FROM deep WHERE k=?", (_cache_key(p, python=True),)).fetchone()
            if old and maest is None and old[0]:
                maest = np.frombuffer(old[0], dtype=np.float32)
            if old and maest_styles is None and old[1]:
                maest_styles = np.frombuffer(old[1], dtype=np.float32)
        con.execute("INSERT OR REPLACE INTO deep (k, path, maest, moods, instruments, extra, maest_styles, ver)"
                    " VALUES (?,?,?,?,?,?,?,?)",
                    (_cache_key(p, python=True), str(p), blob(maest), json.dumps(moods),
                     json.dumps(instruments) if instruments else None, json.dumps(extra) if extra else None,
                     blob(maest_styles), CACHE_VERSION))


def deep_missing(hit) -> bool:
    """True if a deep_get() result lacks something the downloaded models can add."""
    return (hit is None or (hit[0] is None and maest_available()) or moods_missing(hit[1])
            or instruments_missing(hit[2]) or extras_missing(hit[3]))


def deep_features(p: Path):
    """MAEST embedding + mood, instrument and extra scores for a file (cached). Decodes the audio
    only when needed, and reuses a cached MAEST embedding when only the newer scores are missing."""
    hit = deep_get(p)
    if not deep_missing(hit):
        return hit
    stereo, _m44, mono16, sr = load_audio(p)
    emb, _acts, emb_mean, acts_mean, _cov, mask = pooled_effnet(mono16)
    cache_put(p, len(mono16) / 16000.0, emb_mean, acts_mean)
    moods = run_moods(emb, mask)
    instruments = run_instruments(emb, mask)
    extra = run_extras(emb, loudness(stereo, sr)[0])
    maest_styles = None
    if hit is None or (hit[0] is None and maest_available()):
        maest_styles, maest = run_maest(mono16)
    else:
        maest = hit[0]
    deep_put(p, maest, moods, instruments, extra, maest_styles)
    return maest, moods, instruments, extra


def _cache_key(p: Path, python: bool = False) -> str:
    if (f := _rust("cache_key", python)):
        return f(str(p), CACHE_VERSION)
    st = p.stat()
    raw = f"{CACHE_VERSION}|{p}|{st.st_size}|{int(st.st_mtime)}"
    return hashlib.sha1(raw.encode()).hexdigest()


def cache_get(p: Path, python: bool = False):
    if (f := _rust("cache_emb_get", python)):
        with _db() as con:
            row = f(con, str(p), CACHE_VERSION, lambda: _recover_length(p))
        return None if row is None else (row[0], np.frombuffer(row[1], dtype=np.float32), np.frombuffer(row[2], dtype=np.float32))
    row = _get("SELECT duration, embedding, styles FROM emb WHERE k=?", p)
    if not row:
        return None
    return row[0], np.frombuffer(row[1], dtype=np.float32), np.frombuffer(row[2], dtype=np.float32)


def cache_put(p: Path, duration: float, emb: np.ndarray, styles: np.ndarray, python: bool = False) -> None:
    if (f := _rust("cache_emb_put", python)):
        with _db() as con:
            f(con, str(p), CACHE_VERSION, float(duration), emb.astype(np.float32).tobytes(), styles.astype(np.float32).tobytes())
        return
    with _db(python) as con:
        con.execute(
            "INSERT OR REPLACE INTO emb (k, path, duration, embedding, styles, ver) VALUES (?,?,?,?,?,?)",
            (_cache_key(p, python=True), str(p), duration, emb.astype(np.float32).tobytes(),
             styles.astype(np.float32).tobytes(), CACHE_VERSION),
        )


# ----------------------------------------------------------------------------
# Core analysis
# ----------------------------------------------------------------------------


TOOL_DIRS = ["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin"]  # Homebrew's, when PATH lacks them
TOOLS_HOME = HOME / "tools"  # tools the analyzer installed itself (Rubber Band on Windows: `install rubberband`)
if sys.platform == "win32":  # winget's command links (a new PATH entry reaches only programs started after the install)
    TOOL_DIRS = [os.path.join(os.environ.get("LOCALAPPDATA", ""), "Microsoft", "WinGet", "Links"),
                 str(TOOLS_HOME / "rubberband")]
# Rubber Band's own Windows build: the same 4.0.0 as Homebrew's on the Mac, checked by its SHA-256
RUBBERBAND_WINDOWS = ("https://breakfastquay.com/files/releases/rubberband-4.0.0-gpl-executable-windows.zip",
                      "f2d47fc64dbb42f6cc62edf7933ac4fa89d8f0ef8b9cf97b6afc263a7fe05644")
APT_NAMES = {"rubberband": "rubberband-cli"}  # Debian/Ubuntu packages named differently from the command


def find_tool(name: str) -> str | None:
    """ffmpeg / ffprobe / rubberband / brew: on PATH or in Homebrew's (on Windows, winget's) folders."""
    import shutil

    return shutil.which(name) or shutil.which(name, path=os.pathsep.join(TOOL_DIRS))


def install_hint(name: str) -> str:
    """How to install ffmpeg or rubberband on this system."""
    if sys.platform == "darwin":
        return f"brew install {name}"
    if sys.platform == "win32":
        if name == "rubberband":
            return "uv run dj-track-analyzer install rubberband"
        return "winget install Gyan.FFmpeg"
    return f"sudo apt install {APT_NAMES.get(name, name)} (or your distribution's package manager)"


def install_rubberband() -> dict:
    """Windows: Rubber Band's own build (RUBBERBAND_WINDOWS) into data/tools/rubberband, where find_tool looks.
    Elsewhere the package manager has it (install_hint)."""
    import hashlib
    import shutil
    import tempfile
    import zipfile

    if sys.platform != "win32":
        raise SystemExit(f"Install Rubber Band with: {install_hint('rubberband')}")
    url, sha256 = RUBBERBAND_WINDOWS
    dest = TOOLS_HOME / "rubberband"
    with tempfile.TemporaryDirectory() as tmp:
        z = Path(tmp) / Path(url).name
        log(f"Downloading {url}")
        if not _fetch(url, z):
            raise SystemExit("Couldn't download Rubber Band. Check the internet connection and try again.")
        got = hashlib.sha256(z.read_bytes()).hexdigest()
        if got != sha256:
            raise SystemExit(f"The Rubber Band download isn't the expected file (SHA-256 {got}); nothing installed.")
        unpacked = Path(tmp) / "unpacked"
        with zipfile.ZipFile(z) as zf:
            zf.extractall(unpacked)
        shutil.rmtree(dest, ignore_errors=True)
        dest.mkdir(parents=True)
        for f in unpacked.rglob("*"):
            if f.is_file():  # the zip has one folder: rubberband.exe, its sndfile.dll, the licence
                shutil.copy2(f, dest / f.name)
    global _rubberband_exe
    _rubberband_exe = None
    exe = rubberband()
    log(f"Rubber Band installed: {exe}")
    return {"installed": exe}


_rubberband_exe: str | None = None


def rubberband() -> str:
    """The Rubber Band command, version 3 or newer (the R3 engine, `-3`; Ubuntu 22.04 still ships 2.0)."""
    global _rubberband_exe
    if _rubberband_exe:
        return _rubberband_exe
    import re
    import subprocess

    exe = find_tool("rubberband")
    if not exe:
        raise SystemExit(f"Rubber Band isn't installed: {install_hint('rubberband')}")
    v = subprocess.run([exe, "--version"], capture_output=True, text=True)
    m = re.match(r"(\d+)\.[\d.]*", (v.stdout or v.stderr).strip())
    if m and int(m.group(1)) < 3:
        raise SystemExit(f"Rubber Band {m.group(0)} is too old: the tempo view needs 3.0 or newer (its R3 engine). "
                         "Newer distributions have it, or get it from breakfastquay.com/rubberband.")
    _rubberband_exe = exe
    return exe


class Cancelled(Exception):
    """Work given a cancel event (threading.Event) that was set: nobody wants the result any more."""


def check_cancel(cancel: threading.Event | None) -> None:
    if cancel is not None and cancel.is_set():
        raise Cancelled()


STRETCH_ANALYSIS = ["-2", "-c", "6", "--centre-focus"]  # R2: changes the sound for the models far less than R3
STRETCH_LISTEN = ["-3"]  # R3: sounds best to the ear


def stretch(stereo: np.ndarray, sr: float, src_bpm: float, target_bpm: float,
            cancel: threading.Event | None = None, listen: bool = False) -> np.ndarray:
    """Change the tempo from src_bpm to target_bpm keeping the pitch (like Traktor's key lock), with Rubber Band.
    For analysis (the tempo view's scan) its R2 engine with `-c 6 --centre-focus`: measured 2026-11-12, R3 changed
    the style scores far more than the tempo change itself (+0.6 %: 0.52-0.68 against 0.16-0.22 for a plain
    resample, flipping genres), R2 so 0.20-0.26, and at the views' real tempos it was a bit closer too.
    listen=True (the web page's player): R3, which sounds best. Traktor uses its own stretcher (élastique), so
    either sounds close, not identical. At the track's own BPM the audio comes back as it is (neither engine is a
    passthrough at ratio 1: R3 up to -55 dBFS off).
    cancel: once set, Rubber Band is stopped and Cancelled raised (the web page's player, for a track you've left)."""
    import subprocess
    import tempfile

    if src_bpm == target_bpm:
        return stereo
    exe = rubberband()
    with tempfile.TemporaryDirectory(prefix="track-analyzer-") as tmp:
        src, out = Path(tmp) / "in.wav", Path(tmp) / "out.wav"
        _write_float_wav(src, stereo, int(sr))  # float in, float out: Rubber Band keeps the input's format
        cmd = [exe, *(STRETCH_LISTEN if listen else STRETCH_ANALYSIS), "-q", "--tempo", f"{src_bpm:.4f}:{target_bpm:.4f}", str(src), str(out)]
        if cancel is None:
            subprocess.run(cmd, check=True, capture_output=True)
        else:
            proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            while True:
                try:
                    so, se = proc.communicate(timeout=0.1)  # retrying after a timeout loses no output
                    break
                except subprocess.TimeoutExpired:
                    if cancel.is_set():
                        proc.kill()
                        proc.communicate()
                        raise Cancelled() from None
            if proc.returncode:
                raise subprocess.CalledProcessError(proc.returncode, cmd, so, se)
        audio, _sr, _nch = decode(out)
    return audio


def _write_float_wav(path: Path, audio: np.ndarray, sr: int) -> None:
    """32-bit float WAV (format 3): no rounding to 16 bits and no clipping of peaks above full scale."""
    import struct

    data = np.ascontiguousarray(audio, dtype="<f4")
    ch = data.shape[1] if data.ndim == 2 else 1
    with open(path, "wb") as f:
        f.write(b"RIFF" + struct.pack("<I", 4 + 26 + 12 + 8 + data.nbytes) + b"WAVE")
        f.write(b"fmt " + struct.pack("<IHHIIHHH", 18, 3, ch, sr, sr * ch * 4, ch * 4, 32, 0))
        f.write(b"fact" + struct.pack("<II", 4, len(data)))
        f.write(b"data" + struct.pack("<I", data.nbytes))
        f.write(data.tobytes())


_INT_SCALE = {"s16": 1.0 / (1 << 15), "s32": 1.0 / (1 << 31)}  # libswresample's int to float: x * (1.0f / 2^(bits-1))
_DTYPES = {"s16": np.int16, "s32": np.int32, "flt": np.float32, "dbl": np.float64}
_CHUNK = 1 << 20  # samples per channel gathered as raw bytes before converting to float


def decode(p: Path) -> tuple[np.ndarray, float, int]:
    """(stereo float32 (n, 2) at the file's own rate, the rate, the file's channel count), as Essentia's
    AudioLoader gave it, bit for bit, read with current FFmpeg: by the Rust module when it was built with its
    decoder (crates/audio, the same steps on the same FFmpeg, bit for bit: docs/RUST.md stage 1), else PyAV."""
    m = dsp()
    if hasattr(m, "decode_audio"):
        return rust_decode(m, p)
    return _av_decode(pyav(), p)


def decoder() -> str:
    """Which decoder `decode` uses: "Rust (FFmpeg <version>)" or "PyAV (FFmpeg <version>)"."""
    m = dsp()
    if hasattr(m, "decode_audio"):
        return f"Rust (FFmpeg {m.ffmpeg_version()})"
    return f"PyAV (FFmpeg {pyav().ffmpeg_version_info})"


def rust_decode(m, p: Path) -> tuple[np.ndarray, float, int]:
    """`_av_decode` in Rust (m: the module built with its decoder). The samples come as a bytearray, wrapped
    without a copy."""
    buf, sr, nch, _skipped = m.decode_audio(str(p))
    return np.frombuffer(buf, np.float32).reshape(-1, 2), sr, nch


def _av_decode(av, p: Path) -> tuple[np.ndarray, float, int]:
    """AudioLoader's output, from current FFmpeg (stage 0 in docs/WINDOWS.md): MP3 through the fixed-point
    decoder (16-bit, clipped; FFmpeg 2.8's default), AAC and Opus keeping the encoder's priming samples (2.8
    didn't trim them; Opus is then cut to its packets' total length, as 2.8 did), mono files in the left channel
    with the right one silent, damaged packets skipped. More than 2 channels: FFmpeg's standard downmix, as
    `ffmpeg -ac 2` gives it. Frames are gathered as raw bytes and converted in chunks into one
    array: per-frame numpy work made it slower than Essentia, this is faster."""
    with av.open(str(p), metadata_errors="replace") as c:  # tags unused; Traktor writes binary into WAV INFO tags
        s = c.streams.audio[0]
        name = s.codec_context.name
        if name in ("mp3", "mp3float"):
            cc = av.CodecContext.create("mp3", "r")
            cc.sample_rate = s.codec_context.sample_rate
            cc.layout = s.codec_context.layout
        else:
            cc = s.codec_context
            if name in ("aac", "opus"):
                cc.options = {"flags2": "+skip_manual"}
        cc.thread_type = "AUTO"  # frame threads (FLAC, ALAC): same bits, 2.5-6x faster
        sr = cc.sample_rate
        nch = s.codec_context.layout.nb_channels
        conv = None  # libswresample, as AudioLoader converts: >2 channels, and sample formats not done below
        est = (float(s.duration * s.time_base) if s.duration else (c.duration or 0) / 1e6) * sr
        out = np.zeros((int(est) + 8192, 2), np.float32)
        pos = 0
        state = {}  # sample format of the frames, bytes per sample, planes being gathered
        packets = 0  # Opus: the length FFmpeg 2.8 gave (its packets' durations)

        def flush():
            nonlocal out, pos
            if not state.get("bufs") or not state["bufs"][0]:
                return
            fmt, planar, k = state["fmt"], state["planar"], state["k"]
            dt = _DTYPES[fmt]
            if planar:
                chans = [np.frombuffer(b, dt) for b in state["bufs"]]
            else:
                x = np.frombuffer(state["bufs"][0], dt).reshape(-1, k)
                chans = [x[:, i] for i in range(k)]
            n = len(chans[0])
            if pos + n > len(out):
                grown = np.zeros((max(2 * len(out), pos + n), 2), np.float32)
                grown[:pos] = out[:pos]
                out = grown
            for i, ch in enumerate(chans[:2]):
                if fmt in _INT_SCALE:
                    np.multiply(ch, np.float32(_INT_SCALE[fmt]), out=out[pos:pos + n, i], dtype=np.float32)
                else:
                    out[pos:pos + n, i] = ch
            pos += n
            state["bufs"] = [bytearray() for _ in state["bufs"]]  # numpy still holds the old ones

        def add(f):
            fmt = f.format.name.rstrip("p")
            planar = f.format.is_planar
            k = f.layout.nb_channels
            if state.get("fmt") != fmt or state.get("planar") != planar or state.get("k") != k:
                flush()
                state.update(fmt=fmt, planar=planar, k=k, bufs=[bytearray() for _ in range(k if planar else 1)],
                             n=0, width=f.format.bytes * (1 if planar else k))
            width = state["width"]
            for b, plane in zip(state["bufs"], f.planes):
                b += memoryview(plane)[: f.samples * width]
            state["n"] += f.samples
            if state["n"] >= _CHUNK:
                flush()
                state["n"] = 0

        for pk in c.demux(s):
            packets += pk.duration or 0
            try:
                frames = cc.decode(pk)
            except av.error.InvalidDataError:  # a damaged packet: skip it, as ffmpeg does
                continue
            for f in frames:
                if conv is None and (nch > 2 or f.format.name.rstrip("p") not in _DTYPES):  # u8, s64
                    conv = av.AudioResampler(format="flt", layout="stereo" if nch > 2 else f.layout, rate=sr)
                for g in conv.resample(f) if conv else (f,):
                    add(g)
        for g in conv.resample(None) if conv else ():
            add(g)
        flush()
    if name == "opus":
        pos = min(pos, packets)
    out = out[:pos] if len(out) - pos < 1 << 16 else out[:pos].copy()  # don't keep a much larger buffer
    return out, float(sr), min(nch, 2)


def resample_medium(mono: np.ndarray, sr: float, out_sr: float) -> np.ndarray:
    """Essentia's Resample(quality=1) (libsamplerate's medium sinc), bit for bit, in Rust (~5x faster). Checked on
    48 kHz mixes and on 8-192 kHz test signals (docs/WINDOWS.md)."""
    m = dsp()
    x = np.ascontiguousarray(mono, dtype=np.float32)
    out = np.empty(m.resample_max_len(len(x), sr, out_sr), dtype=np.float32)
    return out[: m.resample_sinc_medium(x, out, sr, out_sr)]


def resample_linear(mono: np.ndarray, sr: float, out_sr: float) -> np.ndarray:
    """Essentia's Resample(quality=4) (libsamplerate's linear converter), bit for bit, in Rust. Used for the
    models' 16 kHz input, as Essentia's model docs do."""
    m = dsp()
    x = np.ascontiguousarray(mono, dtype=np.float32)
    out = np.empty(m.resample_max_len(len(x), sr, out_sr), dtype=np.float32)
    return out[: m.resample_linear(x, out, sr, out_sr)]


def mono_mix(stereo: np.ndarray, nch: int) -> np.ndarray:
    """Essentia's MonoMixer, bit for bit: (L+R)*0.5 in float32 (its 0.5*(L+R) in double rounds the same), or the
    left channel for a mono file (AudioLoader leaves the right one silent)."""
    st = np.asarray(stereo, dtype=np.float32)
    return st[:, 0].copy() if nch == 1 else (st[:, 0] + st[:, 1]) * np.float32(0.5)


def load_audio(p: Path, tempo: tuple[float, float] | None = None):
    """Decode once; return stereo (native rate), mono 44.1k, mono 16k, rate.
    tempo: (track's BPM, BPM to play it at) to hear it sped up / slowed down with key lock."""
    stereo, sr, nch = decode(p)
    if tempo:
        stereo = stretch(stereo, sr, *tempo)
    mono = mono_mix(stereo, nch)
    mono44 = mono if sr == 44100 else resample_medium(mono, sr, 44100)
    mono16 = resample_linear(mono, sr, 16000)
    return stereo, mono44, mono16, float(sr)


EFFNET_INPUT, EFFNET_OUTPUT = "serving_default_melspectrogram", "PartitionedCall:1"
EFFNET_PATCH, EFFNET_PATCH_HOP, EFFNET_BATCH = 128, 62, 64


def effnet_embeddings(mono16: np.ndarray, model: Graph | None = None) -> np.ndarray:
    """Discogs-EffNet's embeddings (patches, 1280), as TensorflowPredictEffnetDiscogs gives them (its defaults:
    patches of 128 mel frames every 62, the last incomplete one dropped, batches of 64 with lastBatchMode "same").
    Like padSignal, the audio is zero-padded so that the last batch is full, and the padding patches' outputs are
    dropped; the arithmetic of its patch count (float, with a double step) is copied as is. Checked identical to
    TensorflowPredictEffnetDiscogs (docs/WINDOWS.md stage 3). No patch (under ~3 s): an empty array, as it gives.
    model: another EffNet Graph (dsp/check.py)."""
    x = np.ascontiguousarray(mono16, dtype=np.float32)
    f32 = np.float32
    hops = f32((float(f32(len(x))) - 512 / 2.0) / float(f32(256)))
    n_frames = 1 + math.ceil(hops)
    patch_hops = f32((f32(n_frames) - f32(EFFNET_PATCH)) / f32(EFFNET_PATCH_HOP))
    n_patches = 1 + math.floor(patch_hops)
    n_batches = math.ceil(f32(n_patches) / f32(EFFNET_BATCH))
    padding = n_batches * EFFNET_BATCH - n_patches
    if padding:
        x = np.concatenate([x, np.zeros(padding * EFFNET_PATCH_HOP * 256, dtype=np.float32)])
    frames = musicnn_mels(x, streaming=True)
    starts = range(0, len(frames) - EFFNET_PATCH + 1, EFFNET_PATCH_HOP)
    if not len(starts):
        return np.zeros((0,), dtype=np.float32)
    view = np.lib.stride_tricks.sliding_window_view(frames, (EFFNET_PATCH, 96))[::EFFNET_PATCH_HOP, 0]
    model = model or style_models()["embed"]
    out = []
    # whole batches only: an incomplete last one (when the estimate above is a patch off) is dropped, as
    # VectorRealToTensor's lastBatchMode "discard" does; then the padding's patches come off the end
    for b in range(0, len(starts) - EFFNET_BATCH + 1, EFFNET_BATCH):
        y = np.asarray(model.run({EFFNET_INPUT: np.ascontiguousarray(view[b:b + EFFNET_BATCH][:, None, :, :])})[EFFNET_OUTPUT],
                       dtype=np.float32)
        out.append(y.reshape(-1, y.shape[-1]))
    if not out:
        return np.zeros((0,), dtype=np.float32)
    emb = np.concatenate(out)
    return emb[: max(0, len(emb) - padding)] if padding > 0 else emb


def run_style_model(mono16: np.ndarray):
    """Per-patch embeddings (n,1280) and style activations (n,400)."""
    m = style_models()
    emb = effnet_embeddings(mono16)
    acts = np.asarray(m["styles"](emb), dtype=np.float32)
    return emb, acts


def top_styles(scores: dict[str, float], n: int = 5, min_score: float = 0.05, python: bool = False):
    if (f := _rust("top_styles", python)):
        try:
            return f(scores, n, min_score)
        except TypeError:  # a NaN score (CPython's sort order) or a value it doesn't take
            pass
    out = []
    for label, score in sorted(scores.items(), key=lambda kv: -kv[1])[:n]:
        if out and score < min_score:
            break
        style, parent = split_style(label)
        out.append({"style": style, "parent_genre": parent, "score": round(score, 3)})
    return out


def rhythm(mono44: np.ndarray):
    """(BPM, confidence, beat count): Essentia's RhythmExtractor2013(method="multifeature") in Rust, with more exact
    libm calls (the same whole-number BPM on every track; docs/WINDOWS.md stage 6) and its rand() from seed 1 on
    every call. The extractor's own BPM is used as it is: a line fit through its beat grid was tried and made things
    worse (stray off-beat hits in breakdowns counted as beats; checked 2026-10-21 against Traktor's BPMs: 96% within
    1 BPM raw vs 50% after the fit)."""
    lo = max(40, min(180, int(BPM_MIN)))
    hi = max(60, min(250, int(BPM_MAX)))
    bpm, beats, conf = dsp().rhythm_multifeature(np.ascontiguousarray(mono44, dtype=np.float32), lo, hi)
    return float(bpm), float(conf), len(beats)


def key_of(mono44: np.ndarray):
    """Essentia's KeyExtractor(profileType="edma") on 44.1 kHz mono: (key, scale, strength), in Rust (same key and
    scale, strength within 1e-5 with more exact libm calls; docs/WINDOWS.md stage 5)."""
    key, scale, strength = dsp().key_edma(np.ascontiguousarray(mono44, dtype=np.float32))
    return key, scale, float(strength)


def key_cnn(mono44: np.ndarray) -> dict:
    """MusicalKeyCNN's key (keycnn.py), the key we mix with; Essentia's stays stored for the colour model."""
    from . import keycnn

    k = keycnn.key_cnn(mono44)
    return {"cnn_key": k["key"], "cnn_camelot": k["camelot"], "cnn_confidence": round(k["confidence"], 3)}


LOUDNESS_MAX_SR = 88200  # LoudnessEBUR128 reads 96 kHz as silence (-70 LUFS) and 192 kHz ~3 LU loud; 22.05-88.2 kHz are right


def loudness(stereo: np.ndarray, sr: float):
    if sr > LOUDNESS_MAX_SR:  # e.g. a 96 kHz Traktor recording: measure it at 48 kHz (same short-term timing)
        stereo = np.stack([resample_medium(stereo[:, c], sr, 48000) for c in range(stereo.shape[1])], axis=1)
        sr = 48000
    # Essentia's LoudnessEBUR128 in Rust, bit for bit, ~7x faster
    short, integrated, lra = dsp().loudness_ebur128(np.ascontiguousarray(stereo, dtype=np.float32), sr)
    return np.frombuffer(short, dtype=np.float32).copy(), float(integrated), float(lra)


def energy_curve(short_term: np.ndarray, duration: float, points: int = 16, python: bool = False):
    """Coarse short-term loudness curve: shows intro / build / peak / breakdown."""
    if _f32(short_term) and (f := _rust("energy_curve", python)):
        return f(np.ascontiguousarray(short_term), float(duration), points)
    if len(short_term) == 0:
        return []
    chunks = np.array_split(short_term, min(points, len(short_term)))
    step = duration / len(chunks)
    curve = []
    for i, c in enumerate(chunks):
        c = c[np.isfinite(c) & (c > -70)]
        curve.append({"t": fmt_time(i * step), "lufs": round(float(c.mean()), 1) if len(c) else None})
    return curve


_rules_cache: dict = {}


def dj_rules() -> dict:
    """DJ genre rules: data/dj_genres.json if present, else the shipped one (resources/)."""
    user = HOME / "dj_genres.json"
    path = user if user.exists() else RESOURCES / "dj_genres.json"
    mtime = ((st := path.stat()).st_mtime_ns, st.st_size) if path.exists() else 0
    if _rules_cache.get("key") != (str(path), mtime):
        rules = json.loads(path.read_text())["genres"] if path.exists() else {}
        _rules_cache.update(key=(str(path), mtime), rules=rules, rust=None)
    return _rules_cache["rules"]


def _genre_rules():
    """dj_rules() read into the Rust module once per change of the file."""
    rules = dj_rules()
    if _rules_cache.get("rust") is None:
        _rules_cache["rust"] = dsp().GenreRules(rules)
    return _rules_cache["rust"]


# A genre's usual BPM range is a guide, not a wall: outside it the score fades down to 60% over
# this many BPM, so 127.9 vs 128.0 doesn't flip a genre (most of a club collection sits at 124-130).
BPM_MARGIN = 3.0


def bpm_fit(bpm: float | None, lo: float, hi: float) -> float:
    """1.0 inside [lo, hi], falling linearly to 0.6 at BPM_MARGIN outside it."""
    if not bpm or lo <= bpm <= hi:
        return 1.0
    off = lo - bpm if bpm < lo else bpm - hi
    return 1.0 - 0.4 * min(1.0, off / BPM_MARGIN)


def dj_genre(scores: dict[str, float], bpm: float | None, top: int = 3, python: bool = False):
    """Name the track in DJ terms using the pretrained Discogs scores + BPM. No training."""
    if _rust("GenreRules", python):
        try:
            return _genre_rules().dj_genre(scores, bpm, top)
        except TypeError:  # a NaN score (CPython's sort order) or a value it doesn't take
            pass
    score_of = {split_style(c)[0]: v for c, v in scores.items() if c.startswith("Electronic---")}
    out = []
    for name, rule in dj_rules().items():
        groups = [g for g in rule.get("needs", []) if g]
        if not groups:
            continue
        best = [max(g, key=lambda s: score_of.get(s, 0.0)) for g in groups]  # strongest style per group
        score = min(score_of.get(s, 0.0) for s in best)
        if len(set(best)) > 1:
            score *= 1.35  # reward the more specific combined genre (e.g. Acid + Trance), but only when
            # different styles back it: one style sitting in every group (Acid House) earns nothing extra
        lo, hi = rule.get("bpm", [0, 1000])
        fit = bpm_fit(bpm, lo, hi)
        out.append((score * fit, name, fit))
    out.sort(reverse=True)
    best_score = out[0][0] if out else 0
    return [
        {"genre": n, "score": round(s, 3), **({"note": "BPM outside usual range"} if fit < 0.85 else {})}
        for s, n, fit in out[:top]
        if s >= 0.05 and s >= best_score * 0.25
    ]


def style_classes() -> list[str]:
    return json.loads((MODELS_DIR / "genre_discogs400-discogs-effnet-1.json").read_text())["classes"]


def check_rules() -> None:
    """Warn about style names in dj_genres.json that don't exist in the Discogs model."""
    if not models_present():
        return
    labels = list(style_classes())
    if maest_present():
        labels += json.loads((MODELS_DIR / "discogs-maest-30s-pw-519l-2.json").read_text())["classes"]
    known = {split_style(c)[0] for c in labels if c.startswith("Electronic---")}
    bad = sorted({s for r in dj_rules().values() for g in r.get("needs", []) for s in g if s not in known})
    if bad:
        log(f"dj_genres.json: these style names aren't Discogs styles and are ignored: {', '.join(bad)}")
    else:
        log(f"dj_genres.json: {len(dj_rules())} DJ genres, all style names valid")


_genre_bundle: dict = {}
# `train` also learns what the rest of your scanned collection sounds like, as this class: a track only gets one
# of your genres when it sounds more like that genre than like the rest of your music (else it keeps the built-in
# genre). Without it every track got one of your genres, even a house track when you'd trained Hyperpop and Pop.
OTHER_GENRE = "∅ everything else"
MY_GENRES_MIN_TOTAL, MY_GENRES_MIN_EACH = 30, 10  # before your genres can be switched on (Setup tab)
BACKGROUND_MIN, BACKGROUND_MAX = 30, 1500  # scanned tracks of yours that stand for "everything else"
SAME_TRACK_COS = 0.995  # a copy of an example (other path or format; 0.99999 measured) vs different tracks (≤ 0.983)


def my_genre_bundle() -> dict | None:
    """What `train` saved (model, counts, report, …), loaded once per process (again after a retrain), or None."""
    from . import ml

    path = ml.saved(GENRE_MODEL)
    if path is None:
        _genre_bundle.clear()
        return None
    mtime = str(path), (st := path.stat()).st_mtime_ns, st.st_size
    if _genre_bundle.get("mtime") != mtime:
        _genre_bundle.clear()
        _genre_bundle.update(ml.load(path), mtime=mtime)  # predicted in Rust (crates/ml)
    return _genre_bundle


def my_genre_model():
    """The model trained by `train`, or None."""
    b = my_genre_bundle()
    return b["model"] if b else None


def my_genres_not_ready(b: dict | None = None) -> str | None:
    """Why your genres can't be switched on (yet), or None when they can."""
    b = b if b is not None else my_genre_bundle()
    if not b:
        return "Learn your genres first."
    if OTHER_GENRE not in b["model"].classes_:
        return "Learned with an older version, which gave every track one of your genres: learn them again."
    counts = b.get("counts") or {}
    short = [f"{g} has {n}" for g, n in counts.items() if n < MY_GENRES_MIN_EACH]
    total = sum(counts.values())
    if total < MY_GENRES_MIN_TOTAL or short:
        return (f"Needs {MY_GENRES_MIN_TOTAL} example tracks, at least {MY_GENRES_MIN_EACH} in each genre "
                f"(now {total}{': ' + ', '.join(short) if short else ''}).")
    return None


# The Setup tab's genre switch (setting `my_genres_mode`): built-in genres only; yours where one clearly fits and
# the built-in genre elsewhere; or yours on every track (the nearest of yours, even when none fits).
MY_GENRE_MODES = ("starter", "both", "mine")


def my_genres_mode() -> str:
    """The switch as it applies now: "starter" while your genres can't be used (not learned, too few examples)."""
    mode = app_setting("my_genres_mode", "starter")
    return mode if mode in MY_GENRE_MODES and my_genres_not_ready() is None else "starter"


def use_my_genres() -> bool:
    """Your genres are in use ("both" or "mine")."""
    return my_genres_mode() != "starter"


def predict_my_genres(X: np.ndarray, top: int = 3, nearest: bool = False) -> list[list[dict] | None]:
    """Per row (a track's mean EffNet embedding): your trained genres, best first, or None when the track sounds
    more like the rest of your collection than like any of them (models without that class: never None).
    `nearest`: your genres best first even then (the switch's "mine only")."""
    clf = my_genre_model()
    X = np.atleast_2d(X)
    if clf is None:
        return [None] * len(X)
    classes = list(clf.classes_)
    out = []
    for p in clf.predict_proba(X):
        order = np.argsort(p)[::-1]
        if classes[order[0]] == OTHER_GENRE and not nearest:
            out.append(None)
            continue
        out.append([{"genre": classes[i], "confidence": round(float(p[i]), 3)}
                    for i in order if classes[i] != OTHER_GENRE][:top])
    return out


def predict_my_genre(emb_mean: np.ndarray, top: int = 3, nearest: bool = False):
    return predict_my_genres(emb_mean.reshape(1, -1), top, nearest)[0]


def track_embedding(p: Path):
    """Mean embedding + mean style activations for a file (cached)."""
    hit = cache_get(p)
    if hit:
        return hit
    _stereo, _m44, mono16, _sr = load_audio(p)
    duration = len(mono16) / 16000.0
    _emb, _acts, emb_mean, acts_mean, _cov, _mask = pooled_effnet(mono16)
    cache_put(p, duration, emb_mean, acts_mean)
    return duration, emb_mean, acts_mean


def analyze_file(path: str, segment_seconds: float | None = None, timeline: bool = True,
                 genre_bpm: float | None = None, tempo: tuple[float, float] | None = None,
                 progress: bool = False, tracklist: tuple | None = None, highlights: int = 0,
                 clip_seconds: float = 40.0, own_bpm: float | None = None, clip_mood: float = 0.0,
                 standalone: bool = True, standalone_separate: bool = False,
                 standalone_multi: bool = True, standalone_solo: bool = True,
                 standalone_near_db: float | None = None, python: bool = False) -> dict:
    """tracklist: (plays, history path, recording start) from tracklist.py, for a mix: adds a per-track
    report and judges genres at the tracks' own BPMs. genre_bpm: a BPM to judge the genre rules by instead of the measured one (scan passes
    Traktor's, which the user may have corrected by hand). tempo: (track's BPM, BPM to play it at)
    analyses the track sped up / slowed down with key lock (`tempo scan`). own_bpm: with tempo, the BPM we
    measured at the track's own tempo, for the colour model (trained on those; defaults to tempo[0]). progress: print the stage
    being worked on to stderr (the `analyze` command). clip_mood: weight of how party / aggressive a clip sounds in
    the highlights' score (tracklist.highlights' energy_weight). standalone: with a tracklist, find the standalone
    pieces (standalone.py); standalone_separate: there, separate tracks without a stem file with Demucs (slow);
    standalone_near_db: how far below its own level a track still counts as playing (default standalone.NEAR_DB).
    Up to the timeline this runs in Rust when the module has analyze_core (crates/analysis's pipeline, docs/RUST.md
    stage 4b), with hooks back here for what is still Python's; python=True runs the Python reference (dsp/check.py)."""
    def say(msg: str) -> None:
        if progress:
            log(f"[{time.time() - t0:5.1f}s] {msg}")

    p = resolve_audio(path)
    t0 = time.time()
    say(f"decoding {p.name}")
    core = None if python else getattr(dsp(), "analyze_core", None)
    if core is not None:
        result, timeline, st = core(str(p), _core_opts(segment_seconds, timeline, genre_bpm, tempo, own_bpm),
                                    _core_models(), _genre_rules(), _db(), _CoreHooks(p, say))
        if st is not None:  # a mix: the steps after the timeline, in Python (stage 12)
            mono44 = np.frombuffer(st["mono44"], dtype=np.float32)
            acts = None if st["acts"] is None else np.frombuffer(st["acts"][0], dtype=np.float32).reshape(-1, st["acts"][1])
            mood_p = None if st["moods"] is None else {k: np.frombuffer(v, dtype=np.float32) for k, v in st["moods"].items()}
            genre_bpm = genre_bpm if st["genre_bpm"] is None else st["genre_bpm"]
            if highlights:
                from . import tracklist as tl

                short, duration = np.frombuffer(st["short"], dtype=np.float32), st["duration"]
                result["highlights"] = tl.highlights(short, duration, highlights, clip_seconds,
                                                     energy=tl.mood_energy(mood_p, duration), energy_weight=clip_mood)
        if timeline is not None:
            result["timeline"] = timeline
        if st is not None:
            mono22 = resample_medium(mono44, 44100, GROOVE_SR)
            with _mix_pool(mono44, mono22) as pool:
                _mix_steps(result, pool, mono22, st["scores"], genre_bpm, acts, st["duration"], tracklist, mood_p, say)
            mono22 = None
            _standalone_steps(result, mono44, tracklist, say, standalone, standalone_separate, standalone_multi,
                              standalone_solo, standalone_near_db)
        result["analysis_seconds"] = round(time.time() - t0, 1)
        result["analysed_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        return result

    stereo, mono44, mono16, sr = load_audio(p, tempo)
    duration = len(mono44) / 44100.0
    is_mix = duration >= MIX_THRESHOLD_SEC
    if segment_seconds is None and is_mix and timeline:
        segment_seconds = 120.0

    result: dict = {
        "file": str(p),
        "duration": fmt_time(duration),
        "type": "dj_mix" if is_mix else "track",
    }

    say("measuring loudness")
    short, lufs, lra = loudness(stereo, sr)
    result["loudness"] = {"integrated_lufs": round(lufs, 1), "loudness_range_lu": round(lra, 1)}
    if is_mix:
        from . import tracklist as tl

        # where a silence-trimmed copy (FLAC/MP3) starts; only a fallback anchor for video times without a
        # tracklist. Where the music starts in the video is the user's --offset, read off the finished video.
        result["first_sound_seconds"] = round(tl.first_sound(mono44), 2)

    if not is_mix and tempo:
        # Stretched to a known tempo: no need to measure it. The colour model below gets the track's
        # own BPM (it was trained on native tempos; 145 would move colours by itself, ~-0.3 on average).
        result["bpm"] = round_bpm(tempo[1])
        k, s, strength = key_of(mono44)
        result["key"] = f"{k} {s}"
        result["camelot"] = camelot(k, s)
        result["key_strength"] = round(strength, 2)
        result.update(key_cnn(mono44))
        result["energy_curve"] = energy_curve(short, duration)
    elif not is_mix:
        say("detecting BPM and key")
        raw_bpm, conf, nbeats = rhythm(mono44)
        result["bpm"] = round_bpm(fold_bpm(raw_bpm))
        if abs(fold_bpm(raw_bpm) - raw_bpm) > 0.5:
            result["bpm_note"] = f"detected {raw_bpm:.1f}, folded into {BPM_MIN:g}-{BPM_MAX:g} range"
        result["bpm_confidence"] = round(conf, 2)  # multifeature scale: >3.5 is very reliable
        k, s, strength = key_of(mono44)
        result["key"] = f"{k} {s}"
        result["camelot"] = camelot(k, s)
        result["key_strength"] = round(strength, 2)
        result.update(key_cnn(mono44))
        result["energy_curve"] = energy_curve(short, duration)

    # Style model (needs the downloaded models)
    mood_p = None
    try:
        say("running the style model (EffNet)")
        emb, acts, emb_mean, acts_mean, coverage, mask = pooled_effnet(mono16)
        cache_put(p, len(mono16) / 16000.0, emb_mean, acts_mean)
        maest_mean = maest_emb = None
        if not is_mix:  # one MAEST pass gives genre scores and the embedding; reused from the cache if there
            cached = maest_cached(p) if USE_MAEST else None
            if not cached and USE_MAEST:
                say("running MAEST (the slowest step)")
            maest_mean, maest_emb = cached if cached else run_maest(mono16)
        scores = label_scores(acts_mean, maest_mean)
        if genre_bpm:
            genre_bpm = round_bpm(fold_bpm(float(genre_bpm)))
            if result.get("bpm") and abs(genre_bpm - result["bpm"]) > 0.5:
                result["genre_bpm"] = genre_bpm
        result["dj_genre"] = dj_genre(scores, genre_bpm or result.get("bpm"))
        result["discogs_styles"] = top_styles(scores)
        result["genre_basis"] = {
            "models": "EffNet + MAEST" if maest_mean is not None else "EffNet",
            "main_section_share": round(coverage, 2),
        }
        if maest_mean is None and not is_mix and _maest.get("why"):
            result["genre_basis"]["maest"] = _maest["why"]
        say("moods, instruments and colour")
        mine = predict_my_genre(emb_mean)
        if mine:
            result["my_genre"] = mine
        nearest = predict_my_genre(emb_mean, top=1, nearest=True)
        if nearest:
            result["my_genre_nearest"] = nearest[0]
        mood_p = mood_patches(emb)
        moods = run_moods(emb, mask, mood_p)
        if moods:
            result["mood"] = moods
        instruments = run_instruments(emb, mask)
        if instruments:
            result["instruments"] = top_instruments(instruments)
            if "vocal_share" in instruments:
                result["vocal_share"] = instruments["vocal_share"]
        extra = run_extras(emb, short)
        if "approachability" in extra:
            result["approachability"] = extra["approachability"]
        if not is_mix:
            # exactly the values collection.db stores, which `colors train` learns from and refresh_predictions
            # reads back: the calibrator is a step function, so even rounding differences can move a colour
            info = {"bpm": round_bpm(own_bpm or tempo[0]) if tempo else result.get("bpm"),
                    "lufs": result["loudness"]["integrated_lufs"], "loudness_range": result["loudness"]["loudness_range_lu"],
                    "key": result.get("key"), "key_strength": result.get("key_strength"),
                    **{f"mood_{m}": v for m, v in moods.items()}}
            deep_put(p, maest_emb, moods, instruments, extra, maest_mean)  # so `colors` needn't decode again
            col = predict_color(emb_mean, acts_mean, info, maest_emb, instruments, extra)
            if col:
                result["color"] = col
    except RuntimeError as err:
        emb = acts = scores = None
        result["styles_error"] = str(err)

    if is_mix and highlights:
        from . import tracklist as tl

        result["highlights"] = tl.highlights(short, duration, highlights, clip_seconds,
                                             energy=tl.mood_energy(mood_p, duration), energy_weight=clip_mood)

    if segment_seconds or is_mix:
        # groove_genre works at 22.05 kHz; resampled once here, its windows run in the pool's processes
        extra = {"mono22": resample_medium(mono44, 44100, GROOVE_SR)} if is_mix else None
        with AudioPool(mono44, extra=extra) as pool:
            if segment_seconds:
                say(f"building the timeline ({pool.workers} processes)")
                result["timeline"] = segment_timeline(mono44, short, emb, acts, duration, segment_seconds, pool=pool,
                                                      moods=mood_p)
                mix_bpm = timeline_bpm(result["timeline"])
                if is_mix and scores and not genre_bpm and mix_bpm:
                    # the headline was judged with no BPM above (a mix has no single one), so bpm_fit ignored tempo
                    result["dj_genre"] = dj_genre(scores, mix_bpm)
                    result["genre_basis"]["bpm"] = mix_bpm
            if is_mix:
                _mix_steps(result, pool, extra["mono22"], scores, genre_bpm, acts, duration, tracklist, mood_p, say)
        extra = None  # the 22.05 kHz copy (~0.6 GB for a 2 h mix) isn't needed past here
    if is_mix:
        _standalone_steps(result, mono44, tracklist, say, standalone, standalone_separate, standalone_multi,
                          standalone_solo, standalone_near_db)
    result["analysis_seconds"] = round(time.time() - t0, 1)
    result["analysed_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    return result


def _mix_steps(result: dict, pool, mono22, scores, genre_bpm, acts, duration: float, tracklist, mood_p, say,
               python: bool = False) -> None:
    """A mix's steps after the timeline, in the pool: the groove, the headline checked against it, the tracklist.
    On analyze_core's route every step is Rust (docs/RUST.md stage 12b-5): the groove windows on threads, the headline,
    the check and its measuring in a MixPool; python=True runs the Python reference (dsp/check.py tracklist-real)."""
    say(f"measuring the groove ({pool.workers} {'threads' if _is_mix_pool(pool) else 'processes'})")
    groove_measure(result, pool, mono22, python=python)
    groove_headline(result, scores, genre_bpm or result.get("genre_basis", {}).get("bpm"), python=python)
    if tracklist:
        from . import tracklist as tl

        say("checking against the tracklist")
        tl.check(result, pool, acts, scores, duration, *tracklist, moods=mood_p, python=python)


def _is_mix_pool(pool) -> bool:
    cls = getattr(dsp(), "MixPool", None)
    return cls is not None and isinstance(pool, cls)


def _mix_pool(mono44: np.ndarray, mono22: np.ndarray, python: bool = False):
    """The pool a mix's steps measure in: the Rust MixPool (threads; _measure's jobs on the same slices, docs/RUST.md
    stage 12b-5) when the module has one, else AudioPool's processes (with the 22.05 kHz copy for the groove windows)."""
    from . import keycnn

    cls = None if python else getattr(dsp(), "MixPool", None)
    if cls is None:
        return AudioPool(mono44, extra={"mono22": mono22})
    lo, hi = max(40, min(180, int(BPM_MIN))), max(60, min(250, int(BPM_MAX)))  # as rhythm's
    return cls(np.ascontiguousarray(mono44, dtype=np.float32), _pool_workers(), keycnn._rust_net(), lo, hi,
               [keycnn.camelot_of(i) for i in range(24)])


def _standalone_steps(result: dict, mono44, tracklist, say, standalone: bool, separate: bool, multi: bool, solo: bool,
                      near_db: float | None) -> None:
    """A mix's standalone pieces (with a tracklist), and the SoundCloud timestamps for the set they link to."""
    if standalone and tracklist and result.get("tracklist"):
        from . import standalone as sa

        result["standalone"] = sa.find(result, mono44, separate_missing=separate, say=say, multi=multi, solo=solo,
                                      **({} if near_db is None else {"near_db": near_db}))
        # find gives None for a report with under 2 tracks (its .get crashed after the whole analysis: bugs.md)
        if any((result["standalone"] or {}).get(k) for k in ("picks", "shorts", "solo_picks", "solo_shorts")):  # SoundCloud timestamps for the full set the pieces link to
            from . import tracklist as tl

            result["standalone"]["timestamps"] = tl.chapters(result, 0)


def _pool_workers() -> int:
    """AudioPool's process count (as `scan`); also analyze_core's timeline threads."""
    return max(1, min(5, (os.cpu_count() or 4) // 2))


def _core_opts(segment_seconds, timeline, genre_bpm, tempo, own_bpm) -> dict:
    """analyze_file's arguments and the settings it reads, for analyze_core."""
    from . import tracklist as tl

    num = lambda v: None if v is None else float(v)  # noqa: E731
    return {"segment_seconds": num(segment_seconds), "timeline": bool(timeline),
            "genre_bpm": float(genre_bpm) if genre_bpm else None,
            "tempo": (float(tempo[0]), float(tempo[1])) if tempo else None, "own_bpm": float(own_bpm) if own_bpm else None,
            "bpm_min": BPM_MIN, "bpm_max": BPM_MAX, "bpm_range": f"{BPM_MIN:g}-{BPM_MAX:g}",
            "mix_threshold": MIX_THRESHOLD_SEC, "use_maest": USE_MAEST, "maest_blocks": max(1, MAEST_BLOCKS),
            "maest_weight": MAEST_WEIGHT, "main_section_db": MAIN_SECTION_DB, "silence": tl.SILENCE,
            "cache_version": CACHE_VERSION, "workers": _pool_workers(), "my_genre_model": my_genre_model() is not None}


def _core_models() -> dict:
    """The loaded models as analyze_core runs them: their TensorFlow C sessions and tensor names. styles: the
    message of style_models()'s RuntimeError when they aren't downloaded. MAEST loads on first use (_CoreHooks.maest)."""
    from . import keycnn

    def head(h):
        return h._sess._sess, h.input, h.output

    try:
        m = style_models()
        styles = (m["embed"]._sess._sess, _tensor(EFFNET_INPUT), _tensor(EFFNET_OUTPUT), *head(m["styles"]), list(m["classes"]))
    except RuntimeError as err:
        return {"styles": str(err), "moods": [], "instruments": None, "voice": None, "extras": [],
                "keynet": keycnn._rust_net(), "keys": [(keycnn.key_name(i), keycnn.camelot_of(i)) for i in range(24)]}
    im, vm = instrument_model(), voice_model()
    return {"styles": styles, "moods": [(name, *head(model), idx) for name, (model, idx) in mood_models().items()],
            "instruments": (*head(im), instrument_classes()) if im is not None else None,
            "voice": (*head(vm[0]), vm[1]) if vm is not None else None,
            "extras": [(h, *head(model)) for h, model in extra_heads().items()],
            "keynet": keycnn._rust_net(), "keys": [(keycnn.key_name(i), keycnn.camelot_of(i)) for i in range(24)]}


class _CoreHooks:
    """analyze_core's way back into Python (crates/py/src/pipeline.rs): progress, the cache key's recovery length,
    MAEST loaded on first use and its state, and the steps still in Python (my genres, colour, the tempo stretch)."""

    def __init__(self, p: Path, say):
        self.p, self.say = p, say

    @staticmethod
    def log(msg: str) -> None:
        log(msg)

    @staticmethod
    def meter(line: str, last: bool) -> None:  # as AudioPool.measure's
        sys.stderr.write(f"\r{line}" + ("\n" if last else ""))
        sys.stderr.flush()

    @staticmethod
    def stretch(buf, sr: float, src: float, dst: float) -> np.ndarray:
        out = stretch(np.frombuffer(buf, dtype=np.float32).reshape(-1, 2), sr, src, dst)
        return np.ascontiguousarray(out, dtype=np.float32)

    def recover_length(self) -> float | None:
        return _recover_length(self.p)

    @staticmethod
    def maest():
        m = maest_model()
        return None if m is None else (m["model"]._sess._sess, _tensor(m["input"]), _tensor(m["pred"]), _tensor(m["emb"]))

    @staticmethod
    def maest_classes() -> list[str]:
        return maest_classes()

    @staticmethod
    def maest_why() -> str | None:
        return _maest.get("why")

    @staticmethod
    def maest_failed(err: str) -> None:  # as run_maest's except
        _maest["why"] = f"failed on this track: {err}"
        log(f"MAEST failed on this track ({err}); its genre uses EffNet only")

    @staticmethod
    def key_logits(buf) -> list[float]:
        from . import keycnn

        return keycnn.logits(np.frombuffer(buf, dtype=np.float32), python=True).tolist()

    @staticmethod
    def my_genre(buf):
        e = np.frombuffer(buf, dtype=np.float32)
        mine = predict_my_genre(e)
        nearest = predict_my_genre(e, top=1, nearest=True)
        return mine or None, nearest[0] if nearest else None

    @staticmethod
    def segment_my_genre(buf) -> str | None:
        mine = predict_my_genre(np.frombuffer(buf, dtype=np.float32), top=1)
        return f"{mine[0]['genre']} {mine[0]['confidence']:.2f}" if mine else None

    @staticmethod
    def color(emb, acts, info: dict, maest, instruments, extra):
        f = lambda b: None if b is None else np.frombuffer(b, dtype=np.float32)  # noqa: E731
        return predict_color(f(emb), f(acts), info, f(maest), instruments, extra) or None


# BPM and key of stretches of one long recording (a mix's timeline segments, its tracks), measured in
# parallel processes. The audio goes to the workers as a memory-mapped file, not one copy each.
_AUDIO: dict[str, np.ndarray] = {}


def _audio_pool_init(npy: str, extra: dict[str, str] | None = None) -> None:
    import signal

    signal.signal(signal.SIGINT, signal.SIG_IGN)  # let the parent handle Ctrl-C
    if hasattr(signal, "SIGBREAK"):  # Windows: a stop from the page is a Ctrl-Break (jobs._interrupt)
        signal.signal(signal.SIGBREAK, signal.SIG_IGN)
    os.dup2(2, 1)  # stray library output to stderr: stdout may carry a command's JSON
    dsp()
    _AUDIO["mono44"] = np.load(npy, mmap_mode="r")
    for name, path in (extra or {}).items():
        _AUDIO[name] = np.load(path, mmap_mode="r")


def _measure(job: tuple[float, float, bool, bool | str]) -> dict:
    """job: (start s, end s, want BPM, want key) -> {"bpm": raw BPM, "key": (key, scale, strength)}; want key "cnn"
    -> "cnn_camelot" instead, MusicalKeyCNN's key (as the library's)."""
    a, b, want_bpm, want_key = job
    x = np.ascontiguousarray(_AUDIO["mono44"][int(a * 44100): int(b * 44100)], dtype=np.float32)
    out = {}
    if want_bpm:
        try:
            out["bpm"] = rhythm(x)[0]
        except Exception:
            pass
    if want_key == "cnn":
        from . import keycnn

        out["cnn_camelot"] = keycnn.key_cnn(x)["camelot"]
    elif want_key:
        out["key"] = key_of(x)
    return out


def _groove_window(job: tuple[int, int]) -> dict:
    """job: (first sample, length) of a window of the 22.05 kHz mono copy -> groove_genre.analyze_window."""
    from .groove_genre import analyze_window

    w0, n = job
    return analyze_window(np.ascontiguousarray(_AUDIO["mono22"][w0:w0 + n], dtype=np.float32))


class AudioPool:
    """`with AudioPool(mono44) as pool: pool.measure(jobs)`. One process when parallel wouldn't pay.
    extra: more arrays the job functions read from _AUDIO by name (the mix's 22.05 kHz copy for groove_genre)."""

    def __init__(self, mono44: np.ndarray, workers: int | None = None, extra: dict[str, np.ndarray] | None = None):
        self.mono44 = mono44
        self.extra = extra or {}
        self.workers = workers or _pool_workers()
        self._pool = self._dir = None

    def __enter__(self):
        if self.workers > 1:
            import multiprocessing as mp
            import tempfile

            self._dir = tempfile.mkdtemp(prefix="track-analyzer-")
            npy = os.path.join(self._dir, "mono44.npy")
            np.save(npy, self.mono44.astype(np.float32, copy=False))
            extra = {}
            for name, arr in self.extra.items():
                extra[name] = os.path.join(self._dir, f"{name}.npy")
                np.save(extra[name], arr.astype(np.float32, copy=False))
            self._pool = mp.get_context("spawn").Pool(self.workers, initializer=_audio_pool_init,
                                                      initargs=(npy, extra))
        return self

    def measure(self, jobs: list, meter=None, fn=_measure) -> list[dict]:
        """fn(job) for each job (default _measure: BPM/key of a stretch), results in the jobs' order. meter(n done) -> a
        line to show while it runs, kept updated in place (\\r) on stderr, as the page's job bar shows it; the last one stays."""
        if self._pool is None or len(jobs) < 2:
            _AUDIO["mono44"] = self.mono44
            _AUDIO.update(self.extra)
            results = (fn(j) for j in jobs)
        else:
            results = self._pool.imap(fn, jobs, chunksize=1)
        out = []
        if meter:
            sys.stderr.write(f"\r{meter(0)}")
            sys.stderr.flush()
        for m in results:
            out.append(m)
            if meter:
                sys.stderr.write(f"\r{meter(len(out))}")
                sys.stderr.flush()
        if meter:
            sys.stderr.write("\n")
        return out

    def __exit__(self, exc_type, *_):
        if self._pool is not None:
            (self._pool.terminate if exc_type else self._pool.close)()
            self._pool.join()
        if self._dir:
            import shutil

            shutil.rmtree(self._dir, ignore_errors=True)
        for name in ("mono44", *self.extra):
            _AUDIO.pop(name, None)


GROOVE_SR = 22050  # groove_genre.SR


def groove_measure(result: dict, pool: AudioPool, mono22: np.ndarray, python: bool = False) -> None:
    """groove_genre's structural features of a whole mix (every 30 s window) -> result["groove"] (its summary).
    The windows run in Rust on threads when the module has groove_analyze (docs/RUST.md stage 12b-3), else in the
    pool's processes."""
    from . import groove_genre as gg

    meter = lambda n_done, total: f"  groove windows measured: {n_done}/{total}"  # noqa: E731
    if (rust := _rust("groove_analyze", python)) is not None:
        def progress(k, n):
            sys.stderr.write("\r" + meter(k, n) + ("\n" if k == n else ""))
            sys.stderr.flush()

        summary = rust(np.ascontiguousarray(mono22, dtype=np.float32), 30.0, GROOVE_STRIDE, None, progress)["summary"]
        result["groove"] = _rounded(summary)
        return
    run = lambda starts, n: pool.measure([(w0, n) for w0 in starts],  # noqa: E731
                                         lambda k: meter(k, len(starts)), fn=_groove_window)
    summary = gg.analyze(mono22, stride=GROOVE_STRIDE, run=run)["summary"]
    result["groove"] = _rounded(summary)


def _rounded(x, nd: int = 3):
    if isinstance(x, dict):
        return {k: _rounded(v, nd) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [_rounded(v, nd) for v in x]
    if isinstance(x, (float, np.floating)):
        return round(float(x), nd)
    if isinstance(x, np.integer):
        return int(x)
    return x


def groove_headline(result: dict, scores: dict | None, bpm: float | None, python: bool = False) -> None:
    """Check the style model's scores against the measured groove (result["groove"]) and name the mix from the
    checked ones: dj_genre, plus groove_label, groove_why and discogs_styles_adjusted. scores: the model's, or with
    a tracklist the psy-capped ones (tracklist._rejudge_genres), so the order is heard -> psy cap -> evidence.
    In Rust when the module has it (crates/analysis groove.rs, with dj_genres.json's rules); a value it doesn't take
    leaves result untouched and runs the Python below."""
    from . import groove_genre as gg

    if (rust := _rust("groove_headline", python)) is not None:
        try:
            return rust(result, scores or None, bpm, _genre_rules())
        except TypeError:
            pass
    groove = result.get("groove")
    if not groove:
        return
    ev = gg.genre_evidence(groove, scores or None, python=python)
    result["groove_label"] = ev["label"]
    result["groove_why"] = gg.why(ev, scores, python=python)
    result["groove"]["fits"] = {g: ev["fits"][g]["fit"] for g in ev["ranking"]}
    if scores:
        adjusted = {**scores, **ev["adjusted_model_scores"]}
        result["discogs_styles_adjusted"] = top_styles(adjusted, python=python)
        result["dj_genre"] = dj_genre(adjusted, bpm or groove.get("bpm"), python=python)


def timeline_bpm(timeline: list[dict]) -> float | None:
    """A mix's tempo for the genre rules: the median of its timeline segments' BPMs."""
    bpms = [seg["bpm"] for seg in timeline if seg.get("bpm")]
    return round_bpm(float(np.median(bpms))) if bpms else None


def segment_timeline(mono44, short, emb, acts, duration, seg_sec, pool: AudioPool | None = None, moods: dict | None = None):
    """Per-segment BPM, key, loudness, style and mood (moods = mood_patches of emb): useful for DJ mixes."""
    timeline = []
    n_seg = max(1, int(np.ceil(duration / seg_sec)))
    have_model = emb is not None and len(emb) > 0
    model = my_genre_model() if have_model else None
    spans = [(i * seg_sec, min(duration, (i + 1) * seg_sec)) for i in range(n_seg)]
    spans = [(a, b) for a, b in spans if b - a >= 20]
    jobs = [(a, b, True, True) for a, b in spans]
    meter = lambda n: f"  segments measured: {n}/{len(jobs)}"  # noqa: E731
    measured = (pool or AudioPool(mono44, workers=1)).measure(jobs, meter)
    for (start, end), m in zip(spans, measured):
        seg = {"start": fmt_time(start), "end": fmt_time(end)}
        if "bpm" in m:
            seg["bpm"] = round_bpm(fold_bpm(m["bpm"]))
        k, s, _st = m["key"]
        seg["key"] = f"{k} {s}"
        seg["camelot"] = camelot(k, s)
        if len(short):
            sl = short[int(start / duration * len(short)): int(end / duration * len(short))]
            sl = sl[np.isfinite(sl) & (sl > -70)]
            if len(sl):
                seg["lufs"] = round(float(sl.mean()), 1)
        if have_model:
            i0 = int(start / duration * len(acts))
            i1 = max(i0 + 1, int(end / duration * len(acts)))
            seg_acts = label_scores(acts[i0:i1].mean(axis=0))
            g = dj_genre(seg_acts, seg.get("bpm"), top=1)
            if g:
                seg["dj_genre"] = g[0]["genre"]
            seg["styles"] = [f'{s["style"]} {s["score"]:.2f}' for s in top_styles(seg_acts, n=3, min_score=0.08)]
            if model is not None:
                mine = predict_my_genre(emb[i0:i1].mean(axis=0), top=1)
                if mine:
                    seg["my_genre"] = f"{mine[0]['genre']} {mine[0]['confidence']:.2f}"
            if moods:
                seg["mood"] = {m: round(float(p[i0:i1].mean()), 3) for m, p in moods.items()}
        timeline.append(seg)
    return timeline


# ----------------------------------------------------------------------------
# Custom genre training
# ----------------------------------------------------------------------------


def collect_training_set(folder: str) -> dict[str, list[Path]]:
    """
    Two layouts are accepted (mixed is fine):
      folder/<Genre Name>/*.mp3               one subfolder per genre
      folder/<Genre Name>.m3u8 (or .m3u)      one playlist per genre (e.g. exported from Traktor)
    """
    root = Path(os.path.expanduser(folder)).resolve()
    if not root.is_dir():
        raise NotADirectoryError(f"{root} is not a folder")
    sets: dict[str, list[Path]] = {}
    for sub in sorted(root.iterdir()):
        if sub.is_dir() and not sub.name.startswith("."):
            files = [f for f in sorted(sub.rglob("*")) if f.suffix.lower() in AUDIO_EXTS and not f.name.startswith("._")]
            if files:
                sets.setdefault(sub.name, []).extend(files)
        elif sub.suffix.lower() in {".m3u", ".m3u8"}:
            files = []
            for line in sub.read_text(encoding="utf-8", errors="replace").splitlines():
                line = line.strip()
                if not line or line.startswith("#"):
                    continue
                f = Path(line) if os.path.isabs(line) else (sub.parent / line)
                f = f.expanduser()
                if f.exists() and f.suffix.lower() in AUDIO_EXTS:
                    files.append(f.resolve())
            if files:
                sets.setdefault(sub.stem, []).extend(files)
    return sets


def collect_tagged_set(folder: str, python: bool = False) -> dict[str, list[Path]]:
    """Every audio file under `folder` (subfolders too), grouped by the genre in its own tag (ID3 TCON, MP4 ©gen,
    Vorbis GENRE). Only the first genre counts when a tag holds several ("A / B", "A; B"). Untagged files are skipped."""
    import mutagen

    from .collection import _rust_tags

    root = Path(os.path.expanduser(folder)).resolve()
    if not root.is_dir():
        raise NotADirectoryError(f"{root} is not a folder")
    sets: dict[str, list[Path]] = {}
    for f in sorted(root.rglob("*")):
        if f.suffix.lower() not in AUDIO_EXTS or f.name.startswith(("._", ".")):
            continue
        try:
            rs = _rust_tags(f, True, python)
            if rs is not None:
                g = rs and rs.easy_first("genre")
            else:
                t = mutagen.File(f, easy=True)
                g = (t.tags.get("genre") or [None])[0] if t and t.tags else None
        except Exception:
            g = None
        g = re.split(r"\s*[/;]\s*", str(g).strip())[0].strip() if g else ""
        if g:
            sets.setdefault(g, []).append(f)
    return sets


def train(folder: str | None = None, progress=log, sets: dict[str, list] | None = None,
          source: dict | None = None) -> dict:
    """Learn your genres from `folder` (one subfolder or playlist per genre) or from `sets` ({genre: files}, e.g. a
    Traktor playlist folder or Traktor's Genre field; `source` says which, so the page can learn again from it)."""
    from . import ml

    if sets is None:
        sets = collect_training_set(folder)
        source = {"kind": "folder", "folder": str(Path(folder).expanduser())}
        where = f"inside {folder}"
    else:
        sets = {g: [Path(f) for f in files] for g, files in sets.items() if files}
        source = source or {"kind": "sets"}
        where = f"in the genre tags inside {source['folder']}" if source.get("kind") == "folder_tags" else "in what you picked"
    if len(sets) < 2:
        raise ValueError(
            "Need at least 2 genres. Make one subfolder per genre (or one .m3u8 playlist per genre) "
            f"{where}. Found: {list(sets) or 'nothing'}"
        )

    X, y, used, failed = [], [], [], []
    total = sum(len(v) for v in sets.values())
    done = 0
    for genre, files in sets.items():
        for f in files:
            done += 1
            progress(f"[{done}/{total}] listening to the examples: {f.name}")
            try:
                _d, emb_mean, _acts = track_embedding(f)
                X.append(emb_mean)
                y.append(genre)
                used.append(str(f))
            except Exception as err:  # unreadable file etc.
                failed.append(f"{f.name}: {err}")
    if not X:
        raise ValueError(f"None of the example tracks {where} could be read.")
    X, y = np.vstack(X), np.array(y)
    counts = {g: int((y == g).sum()) for g in sets}

    progress("Learning what the rest of your music sounds like...")
    B = background_embeddings(used, X)
    if len(B) < BACKGROUND_MIN:
        raise ValueError(f"Needs at least {BACKGROUND_MIN} scanned tracks besides the examples, to learn what the rest of "
                         f"your music sounds like (found {len(B)}). Scan your collection first, then learn your genres again.")
    Xa = np.vstack([X, B])
    ya = np.concatenate([y, np.full(len(B), OTHER_GENRE, dtype=object)]).astype(str)
    # make_pipeline(StandardScaler(), LogisticRegression(max_iter=5000, C=0.5, class_weight="balanced")), fitted
    # in Rust (crates/ml train.rs; the embeddings float32, the fit in f64)
    labels, codes = np.unique(ya, return_inverse=True)
    Xf = np.ascontiguousarray(Xa, dtype=np.float64)

    report: dict = {"genres": counts, "tracks_used": int(len(y)), "everything_else": int(len(B))}
    min_count = min(counts.values())
    if min_count >= 3:
        # Cross-validated: each example and each of your other tracks judged by a model that didn't learn from it
        folds = min(5, min_count)
        progress("Measuring how well it tells them apart...")
        pred = labels[np.asarray(dsp().ml_genre_cv(Xf, codes.tolist(), folds))]  # StratifiedKFold(shuffle, rs=0)
        ex, rest = pred[: len(y)], pred[len(y):]
        report["cross_validated_accuracy"] = round(float((ex == y).mean()), 3)  # examples given their own genre
        report["accuracy_per_genre"] = {g: round(float((ex[y == g] == g).mean()), 3) for g in counts}
        report["kept_built_in"] = round(float((ex == OTHER_GENRE).mean()), 3)  # examples it would leave as they are
        report["others_given_yours"] = round(float((rest != OTHER_GENRE).mean()), 3)  # your other tracks it would relabel
        confusions: dict[str, int] = {}
        for t, pr in zip(y, ex):
            if t != pr:
                k = f"{t} → {'built-in genre' if pr == OTHER_GENRE else pr}"
                confusions[k] = confusions.get(k, 0) + 1
        report["most_confused"] = dict(sorted(confusions.items(), key=lambda kv: -kv[1])[:6])
    else:
        report["cross_validated_accuracy"] = None
        report["note"] = "Add at least 3 tracks per genre to get an accuracy estimate (20+ is better)."

    clf = ml.from_spec(dsp().ml_genre_fit(Xf, codes.tolist(), len(labels)), labels)
    HOME.mkdir(parents=True, exist_ok=True)
    ml.save(GENRE_MODEL, {"model": clf, "counts": counts, "trained_at": time.strftime("%Y-%m-%d %H:%M"),
                 "source": source.get("folder") if source.get("kind") in ("folder", "folder_tags") else None,
                 "source_kind": source, "report": report, "examples": used})
    report["saved_to"] = str(ml.saved(GENRE_MODEL))
    if failed:
        report["skipped_files"] = failed[:20]
    not_ready = my_genres_not_ready({"model": clf, "counts": counts})
    if not_ready:
        report["not_usable_yet"] = not_ready
    small = [g for g, c in counts.items() if c < 15]
    if small:
        report["tip"] = f"These genres have few examples and will be less reliable: {', '.join(small)}"
    return report


def background_embeddings(examples: list[str], X: np.ndarray) -> np.ndarray:
    """Mean EffNet embeddings of your scanned tracks (normal library, from the cache), standing for "everything
    else": not the examples themselves, nor copies of them elsewhere (another path or format: SAME_TRACK_COS).
    At most BACKGROUND_MAX, picked the same way each time."""
    from . import collection

    if not collection.NATIVE_DB.exists():
        return np.empty((0, X.shape[1]), dtype=np.float32)
    with sqlite3.connect(collection.NATIVE_DB) as con:
        paths = [p for (p,) in con.execute("SELECT path FROM tracks WHERE type='track' "
                                           "AND (error IS NULL OR error LIKE 'tags:%') ORDER BY path")]
    skip = {os.path.normcase(unicodedata.normalize("NFC", p)) for p in examples}
    rows = []
    for p in paths:
        if os.path.normcase(unicodedata.normalize("NFC", p)) in skip or not Path(p).exists():
            continue
        hit = cache_get(Path(p))
        if hit is not None and hit[1].shape == X.shape[1:]:
            rows.append(hit[1])
    if not rows:
        return np.empty((0, X.shape[1]), dtype=np.float32)
    B = np.vstack(rows)
    unit = lambda a: a / np.maximum(np.linalg.norm(a, axis=1, keepdims=True), 1e-12)  # noqa: E731
    B = B[(unit(B) @ unit(X).T).max(axis=1) < SAME_TRACK_COS]
    if len(B) > BACKGROUND_MAX:
        B = B[np.sort(np.random.default_rng(0).choice(len(B), BACKGROUND_MAX, replace=False))]
    return B
