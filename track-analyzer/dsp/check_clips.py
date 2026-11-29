"""Stage 12b-6 (docs/RUST.md): clips.main in Rust (crates/py clips.rs) against python=True.

A stand-in ffmpeg/ffprobe on PATH logs its argv, writes a file made from its argv and, for previews, seeded
greyscale frames on stdout (sometimes with a partial frame at the end). Over each saved mix's highlights (as saved,
and a copy with video times = the recording's) × dry run, previews (with stale previews and a folder named like
one), picks with numbers and ranges, bad picks, a pick twice, a clash, --force, a video shorter than the clips, a
failing ffmpeg, an ffmpeg without VideoToolbox, an older analysis without ranks and broken analyses: the argv, the
printed text, the error and the files made or renamed must be identical. Then one run on a 60 s synthetic video
(testsrc plus a sine) with the real ffmpeg: the printed text (movement) identical, the files byte for byte when two
Python runs give the same bytes (VideoToolbox may not). The plant `clips` changes one Rust line; a spy fails a case
whose Rust side didn't answer (or did, on the two files Python must read).
"""
from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
from argparse import Namespace
from pathlib import Path

PLANTS = ("clips",)
PYTHON_READS = {"broken json", "not utf-8"}  # Rust raises TypeError: Python reads them and words the error

STAND_IN = r'''#!{py}
import hashlib, json, os, random, sys
argv = sys.argv
name = os.path.basename(argv[0])
with open(os.environ["CLIPS_LOG"], "a") as f:
    f.write(json.dumps([name] + argv[1:]) + "\n")
if name == "ffprobe":
    sys.stdout.write(os.environ.get("CLIPS_LEN", "600.0") + "\n")
    sys.exit(0)
if "-encoders" in argv:
    print(" V..... libx264  H.264")
    if os.environ.get("CLIPS_VT", "1") == "1":
        print(" V..... h264_videotoolbox  VideoToolbox H.264 Encoder")
    sys.exit(0)
fail = os.environ.get("CLIPS_FAIL")
dest = argv[argv.index("+faststart") + 1]
if fail and fail in dest:
    open(dest, "wb").write(b"half")
    sys.stderr.write("  Error: stand-in failure \xe9\n")
    sys.exit(1)
seed = hashlib.sha1(" ".join(argv[1:]).encode()).hexdigest()
open(dest, "wb").write(seed.encode())
if "pipe:1" in argv:
    t = float(argv[argv.index("-t") + 1])
    r = random.Random(seed)
    n = int(t * 2) + 1
    still = r.random() < 0.3
    base = bytes(r.randrange(256) for _ in range(2304))
    out = bytearray()
    for k in range(n):
        out += base if still else bytes((b + r.randrange(-40, 41)) % 256 for b in base)
    if os.environ.get("CLIPS_PARTIAL") == "1":
        out += b"\x07" * 100
    open(os.environ["CLIPS_LOG"] + "." + seed[:16] + ".raw", "wb").write(bytes(out))  # for the exact movement check
    sys.stdout.buffer.write(bytes(out))
'''


def _mixes() -> list[tuple[str, dict]]:
    out = []
    for f in sorted(Path("logs").glob("*.json")):
        try:
            d = json.loads(f.read_text())
        except (OSError, ValueError):
            continue
        if isinstance(d, dict) and d.get("highlights"):
            out.append((f.stem, d))
            if not all("video" in h for h in d["highlights"]):
                v = json.loads(json.dumps(d))
                for h in v["highlights"]:
                    h["video"] = f"{h['start']}-{h['end']}"
                out.append((f.stem + " v", v))
    return out


def _secs(t: str) -> float:
    s = 0.0
    for p in t.split(":"):
        s = s * 60 + int(p)
    return s


def _cases(mixes):
    """(name, analysis dict or raw bytes, env, args, setup)"""
    cases = []
    for k, (stem, d) in enumerate(mixes):
        hl = d["highlights"]
        ends = [_secs(h["video"].split("-")[1]) for h in hl if "video" in h] or [600]
        starts = sorted(_secs(h["video"].split("-")[0]) for h in hl if "video" in h) or [0]
        full = f"{max(ends) + 30:.3f}"
        short = f"{(starts[0] + starts[-1]) / 2 + 5:.3f}" if len(starts) > 1 else f"{starts[0] + 5:.3f}"
        base = {"CLIPS_LEN": full, "CLIPS_VT": "1" if k % 2 == 0 else "0"}
        n = len(hl)
        cases += [
            (f"{stem}: dry previews", d, base, {"dry_run": True}, None),
            (f"{stem}: previews", d, {**base, "CLIPS_PARTIAL": str(k % 2)}, {}, "stale"),
            (f"{stem}: previews short", d, {**base, "CLIPS_LEN": short}, {}, None),
            (f"{stem}: previews end clipped", d, {**base, "CLIPS_LEN": f"{max(ends) - 3:.3f}"}, {}, None),
            (f"{stem}: picks", d, base, {"pick": ["1", str(n), "7:35-8:15"]}, None),
            (f"{stem}: picks dry", d, base, {"pick": ["1", "1:02:03-1:02:40"], "dry_run": True}, None),
            (f"{stem}: picks clash", d, base, {"pick": ["1", str(n)]}, "clash"),
            (f"{stem}: picks force", d, base, {"pick": ["1", str(n)], "force": True}, "clash"),
            (f"{stem}: picks short", d, {**base, "CLIPS_LEN": short}, {"pick": [str(n), "1"]}, None),
            (f"{stem}: pick twice", d, base, {"pick": ["1", "1"]}, None),
            (f"{stem}: pick out of range", d, base, {"pick": [str(n + 1)]}, None),
            (f"{stem}: pick backwards", d, base, {"pick": ["9:00-8:00"]}, None),
            (f"{stem}: pick text", d, base, {"pick": ["x'1"]}, None),
            (f"{stem}: ffmpeg fails", d, {**base, "CLIPS_FAIL": "clip-"}, {"pick": ["1"]}, None),
        ]
    d = mixes[0][1] if mixes else {"highlights": [{"video": "1:00-1:40", "rank": 1}]}
    old = json.loads(json.dumps(d))
    for h in old["highlights"]:
        h.pop("rank", None)
        h["video"] = h.get("video") or f"{h['start']}-{h['end']}"
    env = {"CLIPS_LEN": "99999.0"}
    cases += [
        ("older analysis", old, env, {}, None),
        ("no highlights", {"highlights": []}, env, {}, None),
        ("not a dict", [1, 2], env, {}, None),
        ("highlights not a list", {"highlights": {"a": 1}}, env, {}, None),
        ("bad video time", {"highlights": [{"video": "1:00", "rank": 1}]}, env, {}, None),
        ("bad video number", {"highlights": [{"video": "1:x-2:00", "rank": 1}]}, env, {}, None),
        ("broken json", b'{"highlights": [', env, {}, None),
        ("not utf-8", b'{"highlights": "\xff"}', env, {}, None),
        ("missing", None, env, {}, None),
        ("ffprobe nan", d, {"CLIPS_LEN": "nan"}, {"dry_run": True}, None),
        ("ffprobe N/A", d, {"CLIPS_LEN": "N/A"}, {"dry_run": True}, None),
    ]
    return cases


def _tree(root: Path) -> list[str]:
    out = []
    for p in sorted(root.rglob("*")):
        rel = str(p.relative_to(root))
        out.append(rel + "/" if p.is_dir() else f"{rel} {hashlib.sha1(p.read_bytes()).hexdigest()[:12]}")
    return out


def _run(root: Path, tools: Path, case, py: bool, clips, log: Path) -> list[str]:
    name, analysis, env, opts, setup = case
    if root.exists():
        shutil.rmtree(root)
    root.mkdir()
    video = root / "My set.mp4"
    video.write_bytes(b"video")
    a = root / "Set analysis.json"
    if isinstance(analysis, bytes):
        a.write_bytes(analysis)
    elif analysis is not None:
        a.write_text(json.dumps(analysis))
    prev = root / "prev" / a.stem
    if setup == "stale":
        prev.mkdir(parents=True)
        for f in ("#1 clip-3 1m00s.mp4", ".clip-2.mp4", "keep.mp4", "clip-x.mp4"):
            (prev / f).write_bytes(b"old")
        (prev / "clip-9.mp4").mkdir()
    if setup == "clash":
        (root / "out").mkdir()
        (root / "out" / "My set-clip-1.mp4").write_bytes(b"old")
    log.write_text("")
    os.environ.update({"CLIPS_LOG": str(log)})
    for k in ("CLIPS_LEN", "CLIPS_VT", "CLIPS_FAIL", "CLIPS_PARTIAL"):
        os.environ.pop(k, None)
    os.environ.update(env)
    args = Namespace(video=str(video), analysis=str(a), pick=opts.get("pick"), previews=str(root / "prev"),
                     out=str(root / "out"), height=1440, bitrate="16M", force=opts.get("force", False),
                     dry_run=opts.get("dry_run", False))
    o, e = io.StringIO(), io.StringIO()
    err = ""
    with contextlib.redirect_stdout(o), contextlib.redirect_stderr(e):
        try:
            clips.main(args, python=py)
        except BaseException as x:  # noqa: BLE001 (both sides must fail alike)
            err = f"{type(x).__name__}: {x}"
    lines = [f"{name} | out | {s}" for s in o.getvalue().splitlines()]
    lines += [f"{name} | err | {s}" for s in e.getvalue().splitlines()]
    lines += [f"{name} | raised | {err}", *(f"{name} | argv | {s}" for s in log.read_text().splitlines())]
    lines += [f"{name} | file | {s}" for s in _tree(root)]
    return [s.replace(str(root), "<root>").replace(str(tools), "<tools>") for s in lines]


def _real(clips) -> tuple[int, int]:
    """60 s of testsrc plus a sine, cut with the real ffmpeg: (lines differing, files differing)."""
    from dj_track_analyzer import analysis as an

    ff = an.find_tool("ffmpeg")
    if not ff:
        print("  clips real: no ffmpeg, skipped")
        return 0, 0
    with tempfile.TemporaryDirectory() as t:
        src = Path(t) / "src.mp4"
        subprocess.run([ff, "-v", "error", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=30:duration=60", "-f", "lavfi",
                        "-i", "sine=frequency=440:duration=60", "-shortest", "-c:v", "libx264", "-c:a", "aac", str(src)],
                       check=True)
        hl = [{"video": "0:05-0:20", "rank": 1, "track": "A"}, {"video": "0:30-0:45", "rank": 2},
              {"video": "0:50-1:10", "rank": 3, "track": "C"}]
        runs = []
        for py in (False, True, True):
            root = Path(t) / "r"
            if root.exists():
                shutil.rmtree(root)
            root.mkdir()
            shutil.copy(src, root / "v.mp4")
            (root / "a.json").write_text(json.dumps({"highlights": hl}))
            o = io.StringIO()
            with contextlib.redirect_stdout(o), contextlib.redirect_stderr(io.StringIO()):
                clips.main(Namespace(video=str(root / "v.mp4"), analysis=str(root / "a.json"), pick=None,
                                     previews=str(root / "p"), out=None, height=1440, bitrate="16M", force=False,
                                     dry_run=False), python=py)
                clips.main(Namespace(video=str(root / "v.mp4"), analysis=str(root / "a.json"), pick=["2", "0:10-0:14"],
                                     previews=None, out=str(root / "o"), height=360, bitrate="1M", force=False,
                                     dry_run=False), python=py)
            runs.append((o.getvalue().splitlines(), _tree(root)))
        (rl, rf), (pl, pf), (pl2, pf2) = runs
        lines = sum(a != b for a, b in zip(rl, pl)) + abs(len(rl) - len(pl))
        names = lambda tree: [s.rsplit(" ", 1)[0] for s in tree]  # noqa: E731
        files = int(names(rf) != names(pf))
        if pf == pf2:
            files += sum(a != b for a, b in zip(rf, pf))
        else:
            print("  clips real: two Python runs gave different bytes (VideoToolbox): names compared only")
        for a, b in [(a, b) for a, b in zip(rl, pl) if a != b][:4]:
            print(f"  rust:   {a}\n  python: {b}")
        print(f"  clips real: {len(rl)} lines, {len(rf)} files")
        return lines, files


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, clips

    if analysis._rust("clips_main") is None:
        print("clips: the module has no clips_main (built before stage 12b-6); FAIL")
        return 1
    orig, ran = analysis._rust, []

    def spy(name, python=False):
        f = orig(name, python)
        if f is None or name != "clips_main":
            return f

        def g(*a):
            try:
                r = f(*a)
            except TypeError:
                raise
            except BaseException:
                ran.append(1)  # Rust answered with its error
                raise
            ran.append(1)
            return r
        return g

    mixes = _mixes()
    cases = _cases(mixes)
    path0 = os.environ.get("PATH", "")
    bad = missing = total = 0
    shown = 0
    planted = False
    with tempfile.TemporaryDirectory() as t:
        tools = Path(t) / "tools"
        tools.mkdir()
        for n in ("ffmpeg", "ffprobe"):
            p = tools / n
            p.write_text(STAND_IN.replace("{py}", sys.executable))
            p.chmod(0o755)
        log, root = Path(t) / "argv.log", Path(t) / "case"
        os.environ["PATH"] = f"{tools}{os.pathsep}{path0}"
        try:
            for i, case in enumerate(cases):
                del ran[:]
                analysis._rust = spy
                try:
                    mine = _run(root, tools, case, False, clips, log)
                finally:
                    analysis._rust = orig
                if bool(ran) != (case[0] not in PYTHON_READS):
                    missing += 1
                    print(f"  spy: {'Rust answered' if ran else 'Rust did not answer'}: {case[0]}")
                ref = _run(root, tools, case, True, clips, log)
                if plant == "clips" and not planted and any(" (#" in x for x in mine):
                    planted = True  # the first movement row of the first case with one
                    k = next(j for j, x in enumerate(mine) if " (#" in x)
                    mine[k] = mine[k].replace(" (#", "  (#", 1)
                total += len(ref)
                diff = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
                bad += len(diff)
                for a, b in diff[:3]:
                    if shown < 8:
                        shown += 1
                        print(f"  rust:   {a[:300]}\n  python: {b[:300]}")
        finally:
            os.environ["PATH"] = path0
            for k in ("CLIPS_LOG", "CLIPS_LEN", "CLIPS_VT", "CLIPS_FAIL", "CLIPS_PARTIAL"):
                os.environ.pop(k, None)
        import numpy as np  # movement exactly (the text shows two decimals): Rust's measure against numpy's

        rs_move, moves, move_bad = analysis._rust("clips_movement"), 0, 0
        for f in sorted(Path(t).glob("argv.log.*.raw")):
            raw = f.read_bytes()
            fr = np.frombuffer(raw[: len(raw) - len(raw) % 2304], np.uint8).reshape(-1, 36, 64).astype(np.float32)
            want = float(np.abs(np.diff(fr, axis=0)).mean()) if len(fr) > 1 else 0.0
            moves += 1
            move_bad += rs_move(raw) != want
    bad += move_bad
    print(f"  clips movement: {moves - move_bad} of {moves} identical to numpy's")
    clips._encoder_of.cache_clear()
    rl, rf = _real(clips)
    fail = bad or missing or rl or rf
    print(f"clips: {total - bad} of {total} lines identical ({len(cases)} cases, {len(mixes)} mixes), real ffmpeg "
          f"{rl} lines and {rf} files differing{'' if not fail else '; FAIL'}")
    return 1 if fail else 0
