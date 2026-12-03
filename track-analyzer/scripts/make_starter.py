"""Copy your trained colour and cue models into resources/starter/ as starter models, without anything personal.

The starters are used by anyone who hasn't trained their own (`colors train`, `cues train`), which replaces them.
Kept: the fitted models, their settings and accuracy numbers, and the colour model's cross-validated positions
(numbers only, for its confidence), and `learned_from`: anonymous hashes of the tracks each learned from
(analysis.track_hash: salted, from artist + title), so another DJ's `train` can leave those out when it measures the
starter against their own model (the Setup tab's Starter / Both / Mine only switch). Dropped: every track path (colour disagreements, the cue model's per-track
scores) and the path to your Traktor collection. Refuses to write a file that still holds a path or a file name.

    uv run python scripts/make_starter.py
"""

import pickle
import re
import sys
from pathlib import Path

import joblib

from dj_track_analyzer import analysis, colors, cues, ml

sys.modules.setdefault("colors", colors)  # see analysis.color_model()

COLOUR_KEEP = ["model", "calibrator", "kind", "feature_set", "name", "instruments", "trained_at", "tracks", "counts",
               "metrics", "baseline", "cv"]
CUE_KEEP = ["cue_model", "loop_model", "threshold", "loop_align", "max_cues", "loop_bars", "length_model", "trained_at", "metrics",
            "version"]
PERSONAL = re.compile(rb"/Users/|/home/|[A-Za-z]:\\\\|\.(mp3|flac|wav|aiff?|m4a|nml)\b", re.I)


def learned_from(b: dict) -> list[str]:
    paths = (b.get("cv") or {}).get("paths") or list(b.get("labels") or {})
    if not paths:
        raise SystemExit("The model doesn't list the tracks it learned from; train it again first")
    gone = [p for p in paths if not Path(p).exists()]
    if gone:
        print(f"  {len(gone)} of its {len(paths)} tracks aren't on this computer: hashed from their file names")
    return sorted({analysis.track_hash(p) for p in paths})


# The JSON goes to resources/starter/ (analysis.STARTER_DIR); a .joblib stays in the package (docs/RUST.md stage 15-6).
JOBLIB_DIR = Path(__file__).resolve().parents[1] / "src/dj_track_analyzer/starter"


def clean(src: Path, dst: Path, keep: list[str], empty: dict) -> None:
    src = ml.saved(src)  # .json since stage 7 (colours) and 8 (cues); an older .joblib still works
    if src is None:
        raise SystemExit("Train it first")
    b = joblib.load(src) if src.suffix == ".joblib" else ml.load(src)
    out = {k: b[k] for k in keep if k in b} | empty | {"starter": True, "learned_from": learned_from(b)}
    if "cv" in out:
        out["cv"] = {"position": list(out["cv"]["position"]), "truth": list(out["cv"]["truth"])}
    text = ml.to_json(out)  # what the app reads (crates/ml, docs/RUST.md stage 6)
    found = PERSONAL.search(text.encode())
    if found:
        raise SystemExit(f"{dst.name}: its JSON still holds {text[max(0, found.start() - 40):found.end() + 40]!r}; not written")
    dst.parent.mkdir(parents=True, exist_ok=True)
    if src.suffix == ".joblib":  # sklearn models: the joblib too (dsp/check_ml.py's reference)
        raw = pickle.dumps(out)  # checked before compression, which would hide the text
        found = PERSONAL.search(raw)
        if found:
            raise SystemExit(f"{dst.name}: still holds {raw[max(0, found.start() - 40):found.end() + 40]!r}; not written")
        joblib.dump(out, JOBLIB_DIR / dst.with_suffix(".joblib").name, compress=3)
    else:  # trained in Rust: JSON only; a starter .joblib left from before would be older than it, so unused
        (JOBLIB_DIR / dst.with_suffix(".joblib").name).unlink(missing_ok=True)
    ml.write_json(dst, text)
    shown = ml.json_path(dst)
    print(f"{shown}  ({shown.stat().st_size // 1024} KB, trained {out['trained_at']})")


clean(analysis.COLOR_MODEL, analysis.STARTER_COLOR_MODEL, COLOUR_KEEP, {"disagreements": []})
clean(cues.MODEL, cues.STARTER_MODEL, CUE_KEEP, {"oof": {}})
