"""One-off (docs/RUST.md stage 6): writes the JSON beside each saved model, the starters' and yours, which the app
reads from now on (ml.load; crates/ml predicts them). ml.load also does this by itself the first time it reads a
model without one, so running this is only needed to ship the starters' JSON or to look at the files.

    .venv/bin/python scripts/export_models.py
"""
import sys

import joblib

from dj_track_analyzer import analysis, colors, cues, ml

sys.modules.setdefault("colors", colors)  # models pickled before the package move
for path in (analysis.STARTER_COLOR_MODEL, cues.STARTER_MODEL, analysis.COLOR_MODEL, analysis.GENRE_MODEL, cues.MODEL):
    if not path.exists():
        print(f"{path.name}: none")
        continue
    ok = ml.write_json(path, joblib.load(path))
    js = ml.json_path(path)
    print(f"{js}: {js.stat().st_size // 1024} KB" if ok else f"{path.name}: can't be written as JSON (kept as joblib)")
