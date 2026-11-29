"""Stage 12b-7 (docs/RUST.md): `clips describe` in Rust (crates/py clipdesc.rs) against python=True.

On copies of the saved analyses (the real ones are never written): the mix that has `described_clips`, its clips cut
again from its recording where they were placed, and three more recordings, each with clips cut by the real ffmpeg
at known offsets (plain, at -6 dB with a fade-in, one from another recording that must not match, one under 1 s).
Each recording runs plain, --save, --json, --at with the analysis' offset and --at with no offset (a copy without
video times). The printed text, the stderr lines, the --json report and the saved analysis must be identical byte
for byte; `at` exactly, and the scores (both rounded to 3 places, realfft and pocketfft round differently below
that). Each clip's own analysis is the real analyze_file, run once per clip on a temp cache.db and handed to both
sides (it isn't what this step checks). The plant `clipdesc` changes one Rust line; a spy fails a run Rust didn't
answer.
"""
from __future__ import annotations

import contextlib
import hashlib
import io
import json
import subprocess
import tempfile
from argparse import Namespace
from pathlib import Path

PLANTS = ("clipdesc",)
OTHERS = 3  # recordings besides the described one


def _recordings() -> list[tuple[Path, dict]]:
    out, described = [], None
    for f in sorted(Path("logs").glob("*.json")):
        try:
            d = json.loads(f.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not (isinstance(d, dict) and d.get("type") == "dj_mix" and Path(d.get("file") or "").is_file()):
            continue
        if d.get("described_clips") and described is None:
            described = (f, d)
        elif (d.get("tracklist") or {}).get("tracks"):
            out.append((f, d))
    step = max(1, len(out) // OTHERS)
    return ([described] if described else []) + out[::step][:OTHERS]


def _cut(src: str, dest: Path, start: float, length: float, extra: list[str]) -> None:
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", f"{start:.3f}", "-t", f"{length:.3f}", "-i", src, *extra,
                    "-c:a", "aac", "-b:a", "192k", str(dest)], check=True)


def _dur(d: dict) -> float:
    from dj_track_analyzer import tracklist as tl

    return tl._seconds(d["duration"]) if isinstance(d.get("duration"), str) else float(d.get("duration") or 600)


def _run(clipdesc, analysis: Path, folder: Path, py: bool, kw: dict) -> list[str]:
    before = analysis.read_bytes()
    args = Namespace(analysis=str(analysis), files=[str(folder)], recording=None, offset=kw.get("offset"),
                     at=kw.get("at"), save=kw.get("save", False), json=kw.get("json", False))
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            clipdesc.main(args, python=py)
            e = ""
        except (SystemExit, ValueError, OSError) as x:
            e = f"{type(x).__name__}: {x}"
    saved = analysis.read_bytes()
    analysis.write_bytes(before)
    return out.getvalue().splitlines() + ["--stderr"] + err.getvalue().splitlines() + ["--error " + e,
            "--saved " + (saved.decode("utf-8") if saved != before else "(unchanged)")]


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, clipdesc

    if analysis._rust("clipdesc_main") is None:
        print("clipdesc: the module has no clipdesc_main (built before stage 12b-7); FAIL")
        return 1
    recs = _recordings()
    if not recs:
        print("clipdesc: no saved mix with its recording in logs/; FAIL")
        return 1
    orig_rust, orig_analyze, orig_db, ran = analysis._rust, analysis.analyze_file, analysis.CACHE_DB, []
    memo: dict[str, dict] = {}

    def analyze_once(path, *a, **kw):
        k = hashlib.sha1(Path(path).read_bytes()).hexdigest()
        if k not in memo:
            memo[k] = orig_analyze(path, *a, **kw)
        return json.loads(json.dumps(memo[k]))

    def spy(name, python=False):
        f = orig_rust(name, python)
        if f is None or name != "clipdesc_main":
            return f

        def g(*a):
            try:
                r = f(*a)
            except TypeError:
                raise
            except BaseException:
                ran.append(1)
                raise
            ran.append(1)
            return r
        return g

    bad = missing = total = runs = found = 0
    shown, planted = 0, False
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        analysis.CACHE_DB, analysis.analyze_file = tmp / "cache.db", analyze_once
        try:
            for i, (f, d) in enumerate(recs):
                rec, dur = d["file"], _dur(d)
                folder = tmp / f"clips{i}"
                folder.mkdir()
                if d.get("described_clips"):
                    for c in d["described_clips"]["clips"]:
                        if c.get("start_s") is not None:
                            _cut(rec, folder / c["file"], c["start_s"], c.get("length") or 20, [])
                else:
                    _cut(rec, folder / "1 plain.mp4", dur * 0.31, 20, [])
                    _cut(rec, folder / "2 quiet é.mov", dur * 0.62, 15, ["-af", "volume=-6dB,afade=t=in:d=3"])
                    other = recs[(i + 1) % len(recs)][1]
                    _cut(other["file"], folder / "3 other.mp4", _dur(other) * 0.5, 15, [])
                    _cut(rec, folder / "4 short.mp4", dur * 0.45, 0.7, [])
                copy = tmp / f.name
                copy.write_text(f.read_text(encoding="utf-8"), encoding="utf-8")
                bare = tmp / ("bare-" + f.name)  # no video times: no offset to work back
                b = json.loads(f.read_text(encoding="utf-8"))
                for h in b.get("highlights") or []:
                    h.pop("video", None)
                bare.write_text(json.dumps(b, indent=2, ensure_ascii=False), encoding="utf-8")
                cases = [(copy, {}), (copy, {"save": True}), (copy, {"json": True}),
                         (copy, {"at": [f"2={int(dur * 0.2) // 60}:{int(dur * 0.2) % 60:02d}"], "save": True}),
                         (bare, {"at": ["1=600"]})]
                for a, kw in cases:
                    del ran[:]
                    analysis._rust = spy
                    try:
                        mine = _run(clipdesc, a, folder, False, kw)
                    finally:
                        analysis._rust = orig_rust
                    if not ran:
                        missing += 1
                        print(f"  spy: Rust did not answer: {a.name} {kw}")
                    ref = _run(clipdesc, a, folder, True, kw)
                    runs += 1
                    if plant == "clipdesc" and not planted and any("Clip 1 (" in x for x in mine):
                        planted = True
                        k = next(j for j, x in enumerate(mine) if "Clip 1 (" in x)
                        mine[k] = mine[k].replace("Clip 1 (", "Clip 1  (", 1)
                    total += len(ref)
                    found += sum("[placed by hand]" not in x and "no confident match" not in x for x in ref if "Clip " in x and "): " in x and not x.startswith("--saved"))
                    diff = [(x, y) for x, y in zip(mine, ref) if x != y] + ([("len", "")] if len(mine) != len(ref) else [])
                    bad += len(diff)
                    for x, y in diff[:3]:
                        if shown < 8:
                            shown += 1
                            print(f"  rust:   {x[:300]}\n  python: {y[:300]}")
                print(f"  {f.stem}: {len(list(folder.iterdir()))} clips, {len(cases)} runs")
        finally:
            analysis._rust, analysis.analyze_file, analysis.CACHE_DB = orig_rust, orig_analyze, orig_db
    fail = bad or missing
    print(f"clipdesc: {total - bad} of {total} lines identical ({runs} runs, {len(recs)} recordings; {found} clip lines placed by sound)"
          f"{'' if not fail else '; FAIL'}")
    return 1 if fail else 0
