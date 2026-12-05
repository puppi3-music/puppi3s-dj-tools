#!/usr/bin/env python3
"""Stage 15-11b's gate (docs/RUST.md row 15-11): a fresh install from the release zip, with no .venv and no uv, the
way a new user's would go; then an existing data folder in a new install opens with no rescan.

fresh: the zip unpacked as a user would (macOS: ditto, as Archive Utility does, with the quarantine flag a browser's
       download leaves on every file, which the launcher must clear from bin/), stand-ins for uv, python and python3
       first on PATH that note any call, the real launcher started. Checked: the page answers from the binary at
       2.0.0 and sends a new user to Setup; the Setup tab's own jobs (`setup` without MAEST: the models and
       TensorFlow downloaded; `scan` of 3 synthetic tracks) work; nothing called uv or Python, no .venv, the install
       folder holds the zip's files unchanged, and the data is in the per-user folder (stage 15b) under the gate's
       HOME.
reuse: a second fresh unzip with a copy of an existing data folder in its data/, where 1.x kept it (the first
       part's, and on a Mac with --data a real one, with Traktor's collection copied into the gate's HOME). Checked:
       the first start moves it to the per-user folder (stage 15b), Setup is ready with no download, no job starts by
       itself, a scan (the folder, or every track Traktor has) finds nothing to analyse, every track the folder had
       is still in collection.db.
--no-curl-first (the plain Debian container, .github/workflows/gate-fresh.yml): curl isn't installed, so Setup
       must fail with an error that names it; the gate then installs it (apt-get) and goes on.

The candidate is the working tree as gate_1x_update.py makes it (a commit on HEAD, unreferenced; a zip as release.yml
makes one, version 2.0.0, bin/<system>/ from target/app-dist/), or --zip. Nothing outside the work folder is
written: HOME is the work folder's, data folders are copies (a clone on APFS), GitHub's release list is a fixture.
Port 8766 must be free (the launchers have it fixed).

usage: python3 scripts/gate_fresh_install.py [--work DIR] [--zip FILE | --no-build] [--only fresh|reuse]
                                             [--data DIR [--nml FILE]] [--no-curl-first]
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import math
import os
import random
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import threading
import time
import wave
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate_1x_update as g  # noqa: E402  (its helpers: the candidate, the launcher, the page)

STUBS = ("uv", "python", "python3")
MUSIC_N = 3


# ---- the install --------------------------------------------------------------------------------------------------

def unpack(zip_path: Path, dest: Path, quarantine: bool) -> Path:
    """The zip unpacked as a user would; the app's folder."""
    dest.mkdir(parents=True)
    if sys.platform == "darwin":
        if quarantine:  # what Safari leaves on a download; Archive Utility passes it to every file it unpacks
            subprocess.run(["xattr", "-w", "com.apple.quarantine", f"0083;{int(time.time()):x};Safari;", str(zip_path)], check=True)
        subprocess.run(["ditto", "-x", "-k", str(zip_path), str(dest)], check=True)
    else:  # unzip's way: the modes the zip has (Windows: none)
        with zipfile.ZipFile(zip_path) as z:
            for info in z.infolist():
                out = Path(z.extract(info, dest))
                mode = info.external_attr >> 16
                if mode and not g.WIN and out.is_file():
                    out.chmod(mode & 0o777)
    (app,) = [p for p in dest.iterdir() if p.is_dir()]
    if quarantine and sys.platform == "darwin":
        q = subprocess.run(["xattr", "-p", "com.apple.quarantine", str(app / "bin" / g.SYSTEM / g.EXE)], capture_output=True)
        g.check(q.returncode == 0, "the unpacked binary carries the download's quarantine flag (the launcher must clear it)")
    return app


def home_for(work: Path, nml: Path | None) -> tuple[Path, Path, Path]:
    """The gate's HOME, with stand-ins for uv and Python (and no-op browser openers) where PATH finds them first;
    Traktor's collection where Traktor keeps it. Returns (home, the stand-ins' folder, their log)."""
    home = work / "home"
    stubs = home / ".local" / "bin"  # the .command puts $HOME/.local/bin first on PATH
    stubs.mkdir(parents=True)
    called = work / "stand-ins-called.log"
    for name in STUBS:
        if g.WIN:
            (stubs / f"{name}.cmd").write_text(f'@echo {name} %*>>"{called}"\r\n@exit /b 97\r\n', encoding="utf-8")
        else:
            (stubs / name).write_text(f'#!/bin/sh\necho "{name} $*" >> "{called}"\nexit 97\n')
            (stubs / name).chmod(0o755)
    if not g.WIN:
        for name in ("open", "xdg-open"):
            (stubs / name).write_text("#!/bin/sh\nexit 0\n")
            (stubs / name).chmod(0o755)
    if nml:
        tk = home / "Documents" / "Native Instruments" / nml.parent.name
        tk.mkdir(parents=True)
        for f in (nml, nml.parent / "Traktor Settings.tsi"):
            if f.exists():
                shutil.copy2(f, tk / f.name)
    return home, stubs, called


def env_for(home: Path, stubs: Path, rel_dir: Path) -> dict[str, str]:
    """No setting of the developer's: no TRACK_ANALYZER_* (TensorFlow, home), no uv or Python variables."""
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("TRACK_ANALYZER_", "DJTA_", "UV_", "VIRTUAL_ENV", "PYTHON", "CONDA", "XDG_DATA_HOME"))}
    env.update(HOME=str(home), USERPROFILE=str(home), LOCALAPPDATA=str(home / "AppData" / "Local"),
               PATH=f"{stubs}{os.pathsep}{env['PATH']}", TRACK_ANALYZER_RELEASES=str(rel_dir))
    return env


def user_data(home: Path) -> Path:
    """The per-user data folder (host::user_home, stage 15b) under the gate's HOME (env_for's variables)."""
    if sys.platform == "win32":
        return home / "AppData" / "Local" / "Puppi3's Track Analyzer"
    if sys.platform == "darwin":
        return home / "Library" / "Application Support" / "Puppi3's Track Analyzer"
    return home / ".local" / "share" / "puppi3s-track-analyzer"


def zip_files(zip_path: Path) -> dict[str, str]:
    """The zip's files (relative to its top folder) and their sha256."""
    with zipfile.ZipFile(zip_path) as z:
        return {i.filename.split("/", 1)[1]: hashlib.sha256(z.read(i)).hexdigest()
                for i in z.infolist() if not i.is_dir()}


def check_install(app: Path, want: dict[str, str], called: Path) -> None:
    g.check(not called.exists(), "nothing called uv or Python"
            + (f": {called.read_text(encoding='utf-8').strip()!r}" if called.exists() else ""))
    venvs = [p for p in app.rglob(".venv")]
    g.check(not venvs, f"no .venv in the install ({[str(p) for p in venvs]})")
    have = {p.relative_to(app).as_posix() for p in app.rglob("*") if p.is_file()}
    extra, gone = sorted(have - set(want)), sorted(set(want) - have)
    changed = sorted(n for n in set(want) & have if hashlib.sha256((app / n).read_bytes()).hexdigest() != want[n])
    g.check(not (extra or gone or changed), "the install folder is the zip's files unchanged (the data is per user)"
            + (f" (added {extra[:10]}, gone {gone[:10]}, changed {changed[:10]})" if extra or gone or changed else ""))


# ---- the page -----------------------------------------------------------------------------------------------------

class Page:
    """The real launcher, started as a double-click would, its output shown live and kept in <name>.log."""

    def __init__(self, work: Path, app: Path, env: dict, name: str):
        self.log_path = work / f"{name}.log"
        self.logf = open(self.log_path, "w", encoding="utf-8")
        g.log(f"starting the launcher in {app} (its output: {self.log_path})")
        self.proc = g.launch(app, env, self.logf)
        self.stop = threading.Event()
        threading.Thread(target=g.tail, args=(self.log_path, self.stop), daemon=True).start()
        try:
            g.wait_for("the page", g.answers, 180, proc=self.proc)
        except SystemExit:
            self.logf.flush()
            print("".join(f"         | {ln}" for ln in self.log_path.read_text(encoding="utf-8", errors="replace").splitlines(True)[-20:]), flush=True)
            raise

    def close(self) -> None:
        g.log("stopping the launcher and its page")
        self.stop.set()
        g.stop_all(self.proc)
        self.logf.close()
        g.wait_for("the port to be free", g.port_free, 30, 0.5)

    def job(self, action: str, options: dict, work: Path, limit: float, estimate: str) -> dict:
        """A job started as the Setup tab's button starts it; its lines kept in <action>-N.log."""
        g.log(f"the page's {action} job, options {options} (about {estimate})")
        before = (g.get("api/jobs").get("job") or {}).get("id") or 0
        g.post("api/jobs/start", {"action": action, "options": options, "dry_run": False})
        job: dict = {}
        shown = 0

        def ended() -> bool:  # this job (a newer id) no longer running; the state's `ended` lists every ended job
            nonlocal job, shown
            job = g.get("api/jobs").get("job") or {}
            if (job.get("id") or 0) <= before:
                return False
            lines = job.get("lines") or []
            for ln in lines[shown:]:
                print(f"         > {ln.rstrip()}", flush=True)
            shown = len(lines)
            return not job.get("running") and job.get("returncode") is not None
        g.wait_for(f"the {action} job", ended, limit, proc=self.proc)
        n = len(list(work.glob(f"{action}-*.log"))) + 1
        (work / f"{action}-{n}.log").write_text("".join(job.get("lines") or []), encoding="utf-8")
        return job


def job_text(job: dict) -> str:
    return "".join(job.get("lines") or [])


# ---- the music ----------------------------------------------------------------------------------------------------

def make_music(folder: Path) -> None:
    """scripts/tf-check.sh's three 60 s synthetic tracks (kick, bass, a chord pad, hats at 124, 128 and 140 BPM)."""
    folder.mkdir(parents=True)
    sr = 44100
    for n, (bpm, root) in enumerate([(124, 55.0), (128, 49.0), (140, 61.74)][:MUSIC_N]):
        rnd, beat, frames = random.Random(n), 60 / bpm, bytearray()
        chord = [root * 4 * r for r in (1, 1.2, 1.5)]
        for i in range(sr * 60):
            t = i / sr
            b = t % beat
            kick = math.sin(2 * math.pi * (50 + 120 * math.exp(-b * 30)) * b) * math.exp(-b * 8)
            off = (t + beat / 2) % beat
            bass = 0.4 * math.sin(2 * math.pi * root * t) * (1 - math.exp(-off * 20)) * math.exp(-off * 3)
            pad = 0.08 * sum(math.sin(2 * math.pi * f * t) for f in chord) * (0.6 + 0.4 * math.sin(2 * math.pi * t / (beat * 16)))
            hat = 0.15 * (rnd.random() * 2 - 1) * math.exp(-((t + beat / 2) % (beat / 2)) * 60)
            s = int(max(-1.0, min(1.0, 0.6 * kick + bass + pad + hat)) * 32000)
            frames += struct.pack("<hh", s, s)
        with wave.open(str(folder / f"synth-{bpm}.wav"), "wb") as w:
            w.setnchannels(2), w.setsampwidth(2), w.setframerate(sr), w.writeframes(bytes(frames))
        g.log(f"  made synth-{bpm}.wav")


# ---- the two parts ------------------------------------------------------------------------------------------------

def fresh(work: Path, zip_path: Path, rel_dir: Path, music: Path, no_curl_first: bool) -> Path:
    """A fresh install; its data folder (for the second part)."""
    g.log("== fresh install: the zip unpacked, no uv, no Python, the launcher, the Setup tab's jobs")
    want = zip_files(zip_path)
    app = unpack(zip_path, work / "fresh", quarantine=True)
    if sys.platform.startswith("linux"):
        glibc_floor(app)
    home, stubs, called = home_for(work / "fresh-home-parent", None)
    env = env_for(home, stubs, rel_dir)
    page = Page(work, app, env, "launcher-fresh")
    try:
        g.check("dj-track-analyzer" in g.listener(), f"the page answers, served by {g.listener()!r}")
        st = g.get("api/update")
        g.check(st.get("installed") == g.NEW, f"the page says {st.get('installed')} is installed")
        s = g.get("api/setup", timeout=120)
        g.check(not (s.get("models") or {}).get("ready"), "Setup says the models aren't there yet (a new user starts at Setup)")
        if no_curl_first:
            g.check(shutil.which("curl") is None, "curl isn't installed (the plain container)")
            job = page.job("setup", {"no_maest": True}, work, 300, "a few seconds")
            text = job_text(job)
            g.check(job.get("returncode") != 0 and "curl" in text.lower(),
                    f"without curl, Setup fails ({job.get('returncode')}) and says to install curl: {text.strip()[-400:]!r}")
            g.run(["sh", "-c", "apt-get update -qq && apt-get install -y -qq curl >/dev/null"], "30 s (installs curl)")
        job = page.job("setup", {"no_maest": True}, work, 1800, "2-6 min (models and TensorFlow downloaded)")
        g.check(job.get("returncode") == 0, f"Setup's downloads: exit {job.get('returncode')}")
        s = g.get("api/setup", timeout=120)
        g.check((s.get("models") or {}).get("ready") is True, "Setup now says the models are ready")
        data = user_data(home)
        g.check((data / "models" / "tensorflow-2.15.0").is_dir(), f"TensorFlow is in {data / 'models' / 'tensorflow-2.15.0'}")
        job = page.job("scan", {"folders": [str(music)]}, work, 1800, "1-3 min (3 tracks analysed)")
        n = g.to_analyze(job_text(job))
        g.check(job.get("returncode") == 0 and n == MUSIC_N, f"the scan: exit {job.get('returncode')}, {n} to analyze")
        got = g.tracks(data / "collection.db")
        g.check(len(got) == MUSIC_N, f"collection.db has the {MUSIC_N} tracks ({len(got)})")
    finally:
        page.close()
    check_install(app, want, called)
    made = sorted(p.relative_to(home).as_posix() for p in home.rglob("*")
                  if p.is_file() and stubs not in p.parents and data not in p.parents)
    g.log(f"files the app made in HOME outside its data folder: {made or 'none'}")
    return data


def reuse(work: Path, zip_path: Path, rel_dir: Path, data: Path, name: str, scan: dict, nml: Path | None) -> None:
    g.log(f"== an existing data folder ({data}) in a new install: no download, no rescan")
    app = unpack(zip_path, work / name, quarantine=False)
    if sys.platform == "darwin":
        g.log(f"copying {data} (a clone: no space used)")
        subprocess.run(["cp", "-c", "-R", str(data), str(app / "data")], check=True)
    else:
        g.log(f"copying {data}")
        shutil.copytree(data, app / "data", symlinks=True)
    rows, unchanged, changed, gone = on_disk(app / "data" / "collection.db")
    g.log(f"the folder's collection.db: {len(rows)} tracks; on disk now {len(unchanged)} as scanned, {len(changed)} changed "
          f"since (size or modification time: scanned again, as 1.x did), {len(gone)} gone")
    has_tf = (app / "data" / "models" / "tensorflow-2.15.0").is_dir()
    home, stubs, called = home_for(work / f"{name}-home-parent", nml)
    moved = user_data(home)
    page = Page(work, app, env_for(home, stubs, rel_dir), f"launcher-{name}")
    try:
        g.check(not (app / "data").exists() and (moved / "collection.db").is_file(),
                f"the first start moved data/ to the per-user folder {moved}")
        s = g.get("api/setup", timeout=120)
        ready = (s.get("models") or {}).get("ready")
        if has_tf:
            g.check(ready is True, "Setup is ready at once (the models came with the folder)")
        else:  # a 1.x folder (or a developer's): its models, but not 2.0's TensorFlow
            g.check(ready is False, "Setup asks for TensorFlow (the folder has the models but no tensorflow-2.15.0): "
                    "not downloaded here, so a track to analyse fails fast")
        idle = g.get("api/jobs").get("job")
        g.check(not idle, f"no job started by itself ({(idle or {}).get('action')!r})")
        job = page.job("scan", scan, work, 3600, "1-3 min")
        m = re.search(r"(\d+) audio files found, (\d+) already scanned, (\d+) to analyze", job_text(job))
        found, already, n = map(int, m.groups()) if m else (None, None, None)
        g.check(job.get("returncode") == 0 and already == len(unchanged),
                f"every track unchanged on disk is already scanned: {already} already scanned of {len(unchanged)} "
                f"(exit {job.get('returncode')}; {found} found, {n} to analyze)")
        if not changed:
            g.check(n == 0, f"nothing to analyse ({n})")
        else:
            g.log(f"{n} to analyze: the {len(changed)} changed on disk since the folder's last scan"
                  + (f", {n - len(changed)} new" if n is not None and n > len(changed) else "")
                  + f" (e.g. {sorted(changed)[:2]})")
    finally:
        page.close()
    after = g.tracks(moved / "collection.db")
    kept = rows - gone
    g.check(kept <= after, f"every track still on disk is still in collection.db ({len(kept)} of them, {len(after)} after"
            + (f"; missing {sorted(kept - after)[:5]}" if not kept <= after else "")
            + (f"; {len(gone)} gone from disk dropped" if gone else "") + ")")
    g.check(not called.exists(), "nothing called uv or Python")


def on_disk(db: Path) -> tuple[set[str], set[str], set[str], set[str]]:
    """collection.db's tracks against the files: all, unchanged (size and whole-second modification time as the scan
    compares them), changed, gone. Only the rows a scan counts (no error, or a tags error)."""
    # closing(): sqlite3's `with` only commits, and the connection (a cycle through its statement cache) stays open
    # until a GC: on Windows that open file kept the app from moving data/ (gate-fresh run 47546934045)
    with contextlib.closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as con:
        rows = con.execute("SELECT path, size, mtime FROM tracks WHERE error IS NULL OR error LIKE 'tags:%'").fetchall()
    unchanged, changed, gone = set(), set(), set()
    for path, size, mtime in rows:
        try:
            st = os.stat(path)
        except OSError:
            gone.add(path)
            continue
        (unchanged if (st.st_size, int(st.st_mtime)) == (size, mtime) else changed).add(path)
    return {r[0] for r in rows}, unchanged, changed, gone


def glibc_needs(data: bytes) -> tuple[int, int]:
    """The newest GLIBC_x.y an ELF file's version needs (.gnu.version_r) require, (0, 0) for none or not ELF.
    A need flagged weak (VER_FLG_WEAK) doesn't count: ld.so starts the file without it and its weak symbols are
    null. Rust's std links pidfd_spawnp and pidfd_getpid that way (GLIBC_2.39 on ubuntu-24.04), falling back to
    posix_spawn on an older glibc."""
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:  # 64-bit little-endian only (x86_64)
        return (0, 0)
    shoff, = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum = struct.unpack_from("<HH", data, 0x3A)
    secs = [struct.unpack_from("<IIQQQQII", data, shoff + i * shentsize) for i in range(shnum)]
    top = (0, 0)
    for s in secs:
        if s[1] != 0x6FFFFFFE:  # SHT_GNU_verneed
            continue
        strtab, p = secs[s[6]][4], s[4]
        while True:
            _, cnt, _, aux, nxt = struct.unpack_from("<HHIII", data, p)
            q = p + aux
            for _ in range(cnt):
                _, flags, _, name, anext = struct.unpack_from("<IHHII", data, q)
                m = re.fullmatch(rb"GLIBC_(\d+)\.(\d+)(?:\.\d+)?", data[strtab + name:data.index(b"\0", strtab + name)])
                if m and not flags & 2:
                    top = max(top, (int(m.group(1)), int(m.group(2))))
                q += anext
            if not nxt:
                break
            p += nxt
    return top


def glibc_floor(app: Path) -> None:
    """No file in bin/linux-x86_64/ asks for a newer glibc than README's Linux line promises (a binary built on a
    newer system than that runs only on as new a one: CI's ubuntu-latest moved to 26.04's glibc 2.43)."""
    promise = re.search(r"glibc (\d+)\.(\d+) or newer", (g.REPO / "README.md").read_text(encoding="utf-8"))
    floor = (int(promise.group(1)), int(promise.group(2))) if promise else (2, 38)
    need = {f.name: glibc_needs(f.read_bytes()) for f in (app / "bin" / g.SYSTEM).iterdir() if f.is_file()}
    over = {k: f"{v[0]}.{v[1]}" for k, v in need.items() if v > floor}
    top = max(need.values(), default=(0, 0))
    g.check(not over, f"bin/{g.SYSTEM}/ needs glibc {top[0]}.{top[1]} at most; README promises {floor[0]}.{floor[1]}"
            + (f" (newer: {over})" if over else ""))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--work", type=Path, help="work folder (default: logs/gate-fresh/<time>)")
    ap.add_argument("--zip", type=Path, help="the zip to install (default: the working tree's, made here)")
    ap.add_argument("--no-build", action="store_true", help="use target/app-dist/ as it is")
    ap.add_argument("--only", choices=["fresh", "reuse"], help="reuse needs --data")
    ap.add_argument("--data", type=Path, help="also a real data folder to copy into a new install (a Mac: the repo's data/)")
    ap.add_argument("--nml", type=Path, help="with --data: Traktor's collection.nml (default: the newest Traktor's)")
    ap.add_argument("--no-curl-first", action="store_true", help="curl isn't installed: Setup must say so (a plain container)")
    a = ap.parse_args()

    work = (a.work or g.REPO / "logs" / "gate-fresh" / time.strftime("%Y%m%d-%H%M%S")).resolve()
    nml = (a.nml or max(Path.home().glob("Documents/Native Instruments/Traktor*/collection.nml"),
                        key=lambda p: p.stat().st_mtime, default=None)) if a.data else None
    problems = [m for ok, m in [
        (g.port_free(), f"port {g.PORT} is in use: stop your own page first (the launchers have it fixed)"),
        (a.data is None or (a.data / "collection.db").exists(), f"no collection.db in {a.data} (--data)"),
        (a.data is None or (nml is not None and nml.exists()), "no Traktor collection.nml found (--nml)"),
        (a.only != "reuse" or a.data is not None, "--only reuse needs --data"),
        (a.zip is None or a.zip.is_file(), f"no zip at {a.zip}"),
        (not work.exists() or not any(work.iterdir()), f"{work} isn't empty"),
    ] if not ok]
    if problems:
        raise SystemExit("Can't run the gate:\n  " + "\n  ".join(problems))
    work.mkdir(parents=True, exist_ok=True)
    g.log(f"work folder: {work}")
    if a.zip:
        zip_path = work / a.zip.name
        shutil.copy2(a.zip, zip_path)  # a copy: the quarantine flag goes on it, not on yours
    else:
        if not a.no_build:
            g.run(["sh", str(g.REPO / "scripts" / "app-build.sh")], "1.5-3 min (release build of the working tree)", cwd=g.REPO)
        commit = g.candidate()
        g.log(f"candidate: {commit[:12]} (HEAD {g.git('rev-parse', '--short', 'HEAD')} + the working tree)")
        zip_path = g.candidate_zip(commit, g.REPO / "target" / "app-dist", work)
    g.log(f"zip: {zip_path.name}, {zip_path.stat().st_size / 1e6:.0f} MB")
    _, rel_dir = g.fixture(zip_path, work)
    try:
        if a.only in (None, "fresh"):
            music = work / "music"
            g.log(f"making {MUSIC_N} synthetic 60 s tracks in {music} (about 10 s each)")
            make_music(music)
            data = fresh(work, zip_path, rel_dir, music, a.no_curl_first)
            if not g.failed:
                reuse(work, zip_path, rel_dir, data, "reuse", {"folders": [str(music)]}, None)
        if a.data and not g.failed:
            reuse(work, zip_path, rel_dir, a.data.resolve(), "reuse-yours", {"traktor": True}, nml)
    finally:
        g.log(f"done in {time.time() - g.T0:.0f} s; {len(g.failed)} failed" + "".join(f"\n  FAIL {f}" for f in g.failed))
    sys.exit(1 if g.failed else 0)


if __name__ == "__main__":
    main()
