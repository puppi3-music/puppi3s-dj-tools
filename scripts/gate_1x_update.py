#!/usr/bin/env python3
"""Stage 15-10's gate (docs/RUST.md): a 1.x install updating to the 2.0 candidate, the way a user's would.

zip:   v1.5.0's release zip unpacked in the work folder, with a copy of a 1.5 data folder and the real 1.5 launcher.
       1.5 scans first (so its database is current); then its page installs the candidate zip through its own update
       job and restarts, the launcher's loop syncs the shim and runs it, and the shim runs the binary. Checked: the
       page answers from the binary at 2.0.0, data/ moved to the per-user folder (stage 15b), a scan finds nothing
       to analyse, a 1.x cue model (.joblib) gets its .json, 1.x's backup record, the files left are exactly appcmds.rs's LEFT_FROM_1X, uv.lock relocked, the
       database's rows all there.
clone: a bare copy of this repo with main where origin/main is (1.5.0), a 1.x clone of it with your data in
       track-analyzer/; main moved to the candidate; 1.5's update pulls it. Checked: HEAD is the candidate, data/,
       logs/ and *.local.md followed the app to the top, track-analyzer/.venv left, the note says to start it there.

The candidate is the working tree (tracked files, uncommitted changes included: `git stash create`, which touches
nothing) as a commit whose parent is HEAD (unreferenced), and a zip of it as release.yml makes one, version 2.0.0,
with bin/<system>/ from scripts/app-build.sh's build of the same tree.

Nothing outside the work folder is written: HOME is the work folder's (Traktor's collection copied in, so the scans
find that copy), the data is a copy (a clone on APFS), uv's cache and Pythons are read where they are (nothing is
downloaded again), and GitHub's release list comes from a fixture (a .pth hook in the gate's own .venv, active only
with DJTA_GATE_RELEASES set; 2.0 reads TRACK_ANALYZER_RELEASES). Port 8766 must be free: the 1.5 launcher has it fixed.

On Windows the 1.x .bat's `goto :run` lands in 2.0's .bat after the update, which runs the binary itself (no shim,
no uv sync: uv.lock stays as it was there). --made-up-data (CI's Linux and Windows, .github/workflows/gate-1x.yml):
no copy of real data and no Traktor, so the scans and the cue model aren't checked; the rest is.

usage: python3 scripts/gate_1x_update.py [--only zip|clone] [--work DIR] [--data DIR | --made-up-data] [--nml FILE]
                                         [--no-build]
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import os
import re
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
PORT = 8766
URL = f"http://127.0.0.1:{PORT}/"
WIN = sys.platform == "win32"
SYSTEM = {"darwin": "macos-arm64", "win32": "windows-x86_64"}.get(sys.platform, "linux-x86_64")
EXE = "dj-track-analyzer.exe" if WIN else "dj-track-analyzer"
OLD, NEW = "1.5.0", "2.0.0"
OLD_ZIP = f"https://github.com/puppi3-music/puppi3s-track-analyzer/releases/download/v{OLD}/puppi3s-track-analyzer-{OLD}.zip"
LAUNCHER = "Start Puppi3's Track Analyzer." + ("bat" if WIN else "command")
PROTECTED = {"data", "data-docker", "logs", ".venv", ".git"}
T0 = time.time()
failed: list[str] = []


def log(msg: str) -> None:
    print(f"[{time.time() - T0:6.0f}s] {msg}", flush=True)


def check(ok: bool, what: str) -> None:
    log(("PASS " if ok else "FAIL ") + what)
    if not ok:
        failed.append(what)


def git(*args: str, cwd: Path = REPO) -> str:
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


def run(cmd: list[str], estimate: str, **kw) -> subprocess.CompletedProcess:
    log(f"$ {' '.join(map(str, cmd))}   (about {estimate})")
    return subprocess.run(cmd, check=True, **kw)


def port_free() -> bool:
    with socket.socket() as s:
        s.settimeout(1)
        return s.connect_ex(("127.0.0.1", PORT)) != 0


def get(path: str, timeout: float = 30) -> dict:
    with urllib.request.urlopen(URL + path, timeout=timeout) as r:
        return json.loads(r.read())


def post(path: str, body: dict) -> dict:
    req = urllib.request.Request(URL + path, data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.loads(r.read())


def wait_for(what: str, test, limit: float, every: float = 2, proc: subprocess.Popen | None = None) -> None:
    """Poll `test` until it's true; a heartbeat line every 20 s; stops when `proc` (the launcher) has ended."""
    start, beat = time.time(), time.time()
    while not test():
        if proc is not None and proc.poll() is not None:
            raise SystemExit(f"The launcher ended (exit {proc.returncode}) while waiting for {what}")
        if time.time() - start > limit:
            raise SystemExit(f"Gave up waiting for {what} after {limit:.0f} s")
        if time.time() - beat > 20:
            log(f"  … still waiting for {what} ({time.time() - start:.0f} s)")
            beat = time.time()
        time.sleep(every)


def tail(path: Path, stop: threading.Event) -> None:
    """The launcher's output, live, as it's written."""
    with open(path, encoding="utf-8", errors="replace") as f:
        while not stop.is_set():
            line = f.readline()
            if line:
                print(f"         | {line.rstrip()}", flush=True)
            else:
                time.sleep(0.3)


def answers() -> bool:
    try:
        get("api/update", timeout=5)
        return True
    except OSError:
        return False


def listener() -> str:
    """The name of the program listening on the port ('' when it can't tell): lsof on macOS, /proc on Linux (no
    ss: a plain container hasn't got it), netstat and tasklist on Windows."""
    if WIN:
        out = subprocess.run(["netstat", "-ano", "-p", "TCP"], capture_output=True, text=True).stdout
        pid = next((ln.split()[-1] for ln in out.splitlines() if f"127.0.0.1:{PORT} " in ln + " " and "LISTENING" in ln), None)
        if not pid:
            return ""
        out = subprocess.run(["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout
        return out.split(",")[0].strip('"') if out.startswith('"') else ""
    if sys.platform == "darwin":
        out = subprocess.run(["lsof", "+c", "0", "-nP", f"-iTCP:{PORT}", "-sTCP:LISTEN", "-Fc"], capture_output=True, text=True).stdout
        return next((ln[1:] for ln in out.splitlines() if ln.startswith("c")), "")
    # Linux: the process's name is no use (a script started by its shebang is named after the script, so 1.5's
    # Python page and 2.0's binary are both "dj-track-analyz", cut to 15 characters); its executable is. The
    # listening socket's inode is in /proc/net/tcp{,6} (state 0A), the process is the one with an fd on it.
    inodes = set()
    for table in ("/proc/net/tcp", "/proc/net/tcp6"):
        try:
            rows = Path(table).read_text().splitlines()[1:]
        except OSError:
            continue
        for row in rows:
            f = row.split()
            if len(f) > 9 and f[3] == "0A" and int(f[1].rsplit(":", 1)[1], 16) == PORT:
                inodes.add(f"socket:[{f[9]}]")
    for proc in Path("/proc").iterdir():
        if not proc.name.isdigit():
            continue
        try:
            if any(os.readlink(fd) in inodes for fd in (proc / "fd").iterdir()):
                return Path(os.readlink(proc / "exe")).name
        except OSError:
            continue
    return ""


def launch(app: Path, env: dict, logf) -> subprocess.Popen:
    """The 1.x launcher, as a double-click starts it, in a process group of its own."""
    if WIN:
        return subprocess.Popen(["cmd", "/c", str(app / LAUNCHER)], cwd=app, env=env, stdin=subprocess.DEVNULL,
                                stdout=logf, stderr=subprocess.STDOUT, creationflags=subprocess.CREATE_NEW_PROCESS_GROUP)
    return subprocess.Popen(["bash", str(app / LAUNCHER)], cwd=app, env=env, stdin=subprocess.DEVNULL,
                            stdout=logf, stderr=subprocess.STDOUT, start_new_session=True)


def stop_all(proc: subprocess.Popen) -> None:
    """The launcher and everything it started."""
    if WIN:
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True)
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(20)
    except (ProcessLookupError, subprocess.TimeoutExpired):
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def left_from_1x() -> set[str]:
    text = (REPO / "crates/app/src/appcmds.rs").read_text(encoding="utf-8")
    block = text[text.index("const LEFT_FROM_1X"):]
    return set(re.findall(r'"([^"]+)"', block[:block.index("];")]))


def app_files(app: Path) -> set[str]:
    """The app's files (relative, '/'), without PROTECTED folders and Python's caches."""
    out = set()
    for p in app.rglob("*"):
        rel = p.relative_to(app)
        if rel.parts[0] in PROTECTED or "__pycache__" in rel.parts or p.suffix == ".pyc" or not p.is_file():
            continue
        out.add(rel.as_posix())
    return out


def clean_env(home: Path, extra: dict[str, str]) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("TRACK_ANALYZER_", "DJTA_", "UV_", "VIRTUAL_ENV", "PYTHON", "CONDA", "XDG_DATA_HOME"))}
    uv = shutil.which("uv")
    env.update(HOME=str(home), USERPROFILE=str(home), LOCALAPPDATA=str(home / "AppData" / "Local"), PATH=f"{home / '.local' / 'bin'}{os.pathsep}{env['PATH']}",
               UV_CACHE_DIR=subprocess.run([uv, "cache", "dir"], capture_output=True, text=True).stdout.strip(),
               UV_PYTHON_INSTALL_DIR=subprocess.run([uv, "python", "dir"], capture_output=True, text=True).stdout.strip(),
               BROWSER="true")  # 1.x's page opens the browser through Python's webbrowser: a no-op here
    env.update(extra)
    return env


def user_data(home: Path) -> Path:
    """2.0's per-user data folder (host::user_home, stage 15b) under the gate's HOME (clean_env's variables)."""
    if WIN:
        return home / "AppData" / "Local" / "Puppi3's Track Analyzer"
    if sys.platform == "darwin":
        return home / "Library" / "Application Support" / "Puppi3's Track Analyzer"
    return home / ".local" / "share" / "puppi3s-track-analyzer"


# ---- the candidate ------------------------------------------------------------------------------------------------

def candidate() -> str:
    """The working tree as a commit on top of HEAD (no ref, no change to the working tree or the index)."""
    stash = git("stash", "create")
    if not stash:
        return git("rev-parse", "HEAD")
    tree = git("rev-parse", f"{stash}^{{tree}}")
    return git("commit-tree", tree, "-p", "HEAD", "-m", "15-10 gate candidate: HEAD with the working tree's changes")


def candidate_zip(commit: str, dist: Path, work: Path) -> Path:
    top = f"puppi3s-track-analyzer-{NEW}/"
    raw, out = work / "archive.zip", work / f"puppi3s-track-analyzer-{NEW}.zip"
    git("archive", "--format=zip", f"--prefix={top}", "-o", str(raw), commit)
    with zipfile.ZipFile(raw) as zin, zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zout:
        for info in zin.infolist():
            data = zin.read(info)
            if info.filename == top + "pyproject.toml":
                data = re.sub(rb'(?m)^version = "[^"]+"', f'version = "{NEW}"'.encode(), data)
            zout.writestr(info, data)
        for f in sorted(dist.iterdir()):
            if f.is_file():
                zi = zipfile.ZipInfo(f"{top}bin/{SYSTEM}/{f.name}", time.localtime(f.stat().st_mtime)[:6])
                zi.external_attr = (0o100755 if f.name == EXE else 0o100644) << 16
                zi.compress_type = zipfile.ZIP_DEFLATED
                zout.writestr(zi, f.read_bytes())
    raw.unlink()
    return out


def fixture(zip_path: Path, work: Path) -> tuple[Path, Path]:
    """GitHub's release list for both versions: as 1.x's hook reads it (a file) and 2.0 does (a folder)."""
    notes = (REPO / "CHANGELOG.md").read_text(encoding="utf-8").split("## Unreleased", 1)[1].split("\n## ", 1)[0]
    sha = hashlib.sha256(zip_path.read_bytes()).hexdigest()
    rel = [{"tag_name": f"v{NEW}", "draft": False, "prerelease": False, "body": notes.strip(),
            "html_url": f"https://example.invalid/{NEW}", "published_at": "2026-12-04T12:00:00Z",
            "assets": [{"name": zip_path.name, "browser_download_url": zip_path.as_uri(),
                        "size": zip_path.stat().st_size, "digest": f"sha256:{sha}"}]},
           {"tag_name": f"v{OLD}", "draft": False, "prerelease": False, "body": "1.5.0", "assets": [],
            "html_url": f"https://example.invalid/{OLD}", "published_at": "2026-12-01T12:00:00Z"}]
    d = work / "releases"
    d.mkdir(exist_ok=True)
    f = d / "puppi3-music__puppi3s-track-analyzer.json"
    f.write_text(json.dumps(rel), encoding="utf-8")
    return f, d


HOOK = '''"""The 15-10 gate's stand-in for GitHub (scripts/gate_1x_update.py): only with DJTA_GATE_RELEASES set."""
import os

if os.environ.get("DJTA_GATE_RELEASES"):
    import email.message, io, urllib.error, urllib.request, urllib.response

    _urlopen = urllib.request.urlopen

    def urlopen(url, *a, **kw):
        u = url.full_url if isinstance(url, urllib.request.Request) else str(url)
        if u.startswith("https://api.github.com/"):
            if "/releases" not in u:
                raise urllib.error.URLError("the gate answers only the release list")
            data = open(os.environ["DJTA_GATE_RELEASES"], "rb").read()
            return urllib.response.addinfourl(io.BytesIO(data), email.message.Message(), u, 200)
        return _urlopen(url, *a, **kw)

    urllib.request.urlopen = urlopen
'''


def gate_home(work: Path, nml: Path | None) -> Path:
    """The gate's HOME: Traktor's collection (and its settings, for the recordings folders) where Traktor keeps them,
    `open` a no-op for the launcher, uv where the launcher looks (Windows: PATH has it)."""
    home = work / "home"
    home.mkdir(parents=True, exist_ok=True)
    if nml:
        tk = home / "Documents" / "Native Instruments" / nml.parent.name
        tk.mkdir(parents=True, exist_ok=True)
        for f in (nml, nml.parent / "Traktor Settings.tsi"):
            if f.exists():
                shutil.copy2(f, tk / f.name)
    if not WIN:
        bin_ = home / ".local" / "bin"
        bin_.mkdir(parents=True, exist_ok=True)
        (bin_ / "open").write_text("#!/bin/sh\nexit 0\n")
        (bin_ / "open").chmod(0o755)
        if not (bin_ / "uv").exists():
            (bin_ / "uv").symlink_to(shutil.which("uv"))
    return home


def venv_python(app: Path) -> Path:
    return app / ".venv" / ("Scripts/python.exe" if WIN else "bin/python")


def sync_old(app: Path, env: dict, hook: bool) -> None:
    run(["uv", "sync", "--inexact"], "1-3 min (packages from uv's cache)", cwd=app, env=env)
    if hook:
        site = subprocess.run([venv_python(app), "-c", "import sysconfig; print(sysconfig.get_paths()['purelib'])"],
                              capture_output=True, text=True, check=True).stdout.strip()
        Path(site, "_djta_gate.py").write_text(HOOK, encoding="utf-8")
        Path(site, "_djta_gate.pth").write_text("import _djta_gate\n", encoding="utf-8")


def old_cli(app: Path) -> Path:
    return app / ".venv" / ("Scripts/dj-track-analyzer.exe" if WIN else "bin/dj-track-analyzer")


def live(cmd: list, cwd: Path, env: dict, out: Path) -> subprocess.CompletedProcess:
    """Run `cmd` with its output shown as it comes (a scan's progress lines) and saved to `out`."""
    lines = []
    with subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, errors="replace") as proc, open(out, "w", encoding="utf-8") as f:
        for line in proc.stdout:
            lines.append(line)
            f.write(line)
            f.flush()
            print(f"         | {line.rstrip()}", flush=True)
    return subprocess.CompletedProcess(cmd, proc.returncode, "".join(lines))


def to_analyze(text: str) -> int | None:
    m = re.findall(r"(\d+) to analyze", text)
    return int(m[-1]) if m else None


def tracks(db: Path) -> set[str]:
    # closing(): sqlite3's `with` only commits, and the connection (a cycle through its statement cache) stays open
    # until a GC: on Windows that open file kept the app from moving data/ (gate-fresh run 47546934045)
    with contextlib.closing(sqlite3.connect(f"file:{db}?mode=ro", uri=True)) as con:
        return {r[0] for r in con.execute("SELECT path FROM tracks")}


# ---- the zip install ----------------------------------------------------------------------------------------------

def zip_gate(work: Path, home: Path, data: Path | None, zip_path: Path, rel_file: Path, rel_dir: Path) -> None:
    """`data`: a 1.5 data folder to copy; None: made-up data (no scans, no cue model)."""
    log("== zip install: 1.5.0's release zip, a copy of your 1.5 data, its launcher, its page's update")
    old_zip = work / f"puppi3s-track-analyzer-{OLD}.zip"
    if not old_zip.exists():
        run(["curl", "-fsSL", "-o", str(old_zip), OLD_ZIP], "10 s")
    with zipfile.ZipFile(old_zip) as z:
        old_names = {n.split("/", 1)[1] for n in z.namelist() if not n.endswith("/")}
        z.extractall(work / "zip")
    app = work / "zip" / f"puppi3s-track-analyzer-{OLD}"
    for f in app.rglob("*"):  # zipfile drops the mode: the launchers run
        if f.suffix in (".command", ".sh"):
            f.chmod(0o755)
    if data is None:
        (app / "data").mkdir()
        (app / "data" / "settings.json").write_text('{"app_version_seen": "1.5.0"}', encoding="utf-8")
        (app / "data" / "gate-made-up.txt").write_text("yours", encoding="utf-8")
    elif sys.platform == "darwin":
        log(f"copying {data} (a clone: no space used)")
        subprocess.run(["cp", "-c", "-R", str(data), str(app / "data")], check=True)
    else:
        log(f"copying {data}")
        shutil.copytree(data, app / "data", symlinks=True)
    for j in (app / "data").rglob("*.joblib"):
        if j.with_suffix(".json").exists():
            j.with_suffix(".json").unlink()
            log(f"removed {j.with_suffix('.json').relative_to(app)} from the copy: 2.0 makes it from the .joblib")
    env = clean_env(home, {"DJTA_GATE_RELEASES": str(rel_file), "TRACK_ANALYZER_RELEASES": str(rel_dir)})
    sync_old(app, env, hook=True)

    rows_before: set[str] | None = None
    lock_before = (app / "uv.lock").read_bytes()
    if data is not None:
        rows_before = scan_old(app, env, work)
    zip_update(work, app, env, old_names, zip_path, rows_before, lock_before)


def scan_old(app: Path, env: dict, work: Path) -> set[str]:
    log("1.5 scans first, so its database is current (it analyses what's new since the data was copied)")
    p = live([old_cli(app), "scan", "--traktor"], app, env, work / "scan-1.5.log")
    log(f"1.5's scan: exit {p.returncode}, {to_analyze(p.stdout)} analysed (log: {work / 'scan-1.5.log'})")
    if p.returncode:
        raise SystemExit(p.stdout[-3000:])
    if "\nStopped." in p.stdout:  # a Ctrl-C (SIGINT) from outside: 1.5 saves what it has and exits 0
        raise SystemExit("1.5's scan was stopped before it finished (a SIGINT from outside the gate), so 2.0's scan "
                         "can't be checked against a current database: run the gate again")
    return tracks(app / "data" / "collection.db")


def zip_update(work: Path, app: Path, env: dict, old_names: set[str], zip_path: Path, rows_before: set[str] | None,
               lock_before: bytes) -> None:
    logf = open(work / "launcher.log", "w", encoding="utf-8")
    log(f"starting 1.5's launcher (its output: {work / 'launcher.log'})")
    proc = launch(app, env, logf)
    stop = threading.Event()
    threading.Thread(target=tail, args=(work / "launcher.log", stop), daemon=True).start()
    try:
        wait_for("1.5's page", answers, 600, proc=proc)
        check(listener().lower().startswith("python"), f"1.5's page answers (served by {listener()!r})")
        st = get("api/update?force=1")
        check(st.get("installed") == OLD and NEW in json.dumps(st), f"1.5 offers {NEW} (installed {st.get('installed')})")
        log("starting the update job, as the page's Update button does")
        post("api/jobs/start", {"action": "update", "options": {}, "dry_run": False})
        job: dict = {}

        def ended() -> bool:
            nonlocal job
            job = get("api/jobs").get("job") or {}
            return bool(job.get("ended"))
        wait_for("the update job", ended, 600, proc=proc)
        (work / "update-1.5.log").write_text("".join(job.get("lines") or []), encoding="utf-8")
        check(job.get("returncode") == 0, f"1.5's update job ended with {job.get('returncode')} (log: update-1.5.log)")
        log("restarting, as the page's Restart button does: 1.5 exits 75 and its launcher starts the new version "
            + ("(2.0's .bat: the binary)" if WIN else "(uv sync, the shim, the binary)"))
        post("api/restart", {})
        wait_for("1.5's page to stop", lambda: not answers() or "dj-track-analyzer" in listener(), 60, 0.5, proc)
        wait_for("the new page", lambda: answers() and "dj-track-analyzer" in listener(), 600, proc=proc)
        check(True, f"the page answers again, served by {listener()!r}")
        st = get("api/update")
        check(st.get("installed") == NEW, f"the page says {st.get('installed')} is installed")
        get("api/setup", timeout=120)  # the Setup tab: loads the cue model (a 1.x .joblib gets its .json)
        d = user_data(Path(env["HOME"]))
        check(not (app / "data").exists() and (d / "settings.json").is_file(),
              f"2.0's first start moved data/ to the per-user folder {d}")
        mode = json.loads((d / "settings.json").read_text(encoding="utf-8")).get("mode")
        log(f"the page's mode for this updated install: {mode!r} (stage 16: full where a cache.db is, else simple)")
        if (d / "my_cues.joblib").exists():
            check((d / "my_cues.json").exists(), "my_cues.json made beside the kept my_cues.joblib")
    finally:
        log("stopping the launcher and its page")
        stop.set()
        stop_all(proc)
        logf.close()

    if rows_before is not None:
        p = live([app / "bin" / SYSTEM / EXE, "scan", "--traktor"], app, env, work / "scan-2.0.log")
        check(p.returncode == 0 and to_analyze(p.stdout) == 0,
              f"2.0's scan: exit {p.returncode}, {to_analyze(p.stdout)} to analyze (log: scan-2.0.log)")
        check(tracks(d / "collection.db") == rows_before, "every track 1.5 had is still in collection.db")
    else:
        check((d / "gate-made-up.txt").read_text(encoding="utf-8") == "yours", "data/'s files moved as they were")
    recs = sorted((d / "app-backups").glob(f"{OLD}-to-{NEW}-*/update.json"))
    rec = json.loads(recs[-1].read_text()) if recs else {}
    with zipfile.ZipFile(zip_path) as z:
        new_names = {n.split("/", 1)[1] for n in z.namelist() if not n.endswith("/")}
    removed = {n for n in old_names if n.startswith("src/")} - new_names
    check(rec.get("kind") == "zip" and set(rec.get("removed", [])) == removed,
          f"1.x's backup record {recs[-1].parent.name if recs else '(none)'}: {len(rec.get('removed', []))} removed")
    extra = app_files(app) - new_names
    check(extra == left_from_1x(), f"left behind: exactly LEFT_FROM_1X ({len(extra)} files"
          + (f"; not in it: {sorted(extra - left_from_1x())}, missing: {sorted(left_from_1x() - extra)}" if extra != left_from_1x() else "") + ")")
    if WIN:  # 2.0's .bat runs the binary: no uv sync after the update
        check((app / "uv.lock").read_bytes() == lock_before, "uv.lock as 1.5 left it (Windows: no shim, no sync)")
    else:
        check((app / "uv.lock").read_bytes() != lock_before, "uv.lock relocked for the shim")


# ---- the clone ----------------------------------------------------------------------------------------------------

def clone_gate(work: Path, home: Path, commit: str) -> None:
    log("== git clone: a 1.x clone on main, main moved to the candidate, 1.5's update pulls it")
    bare, clone = work / "origin.git", work / "clone"
    git("clone", "--bare", "--quiet", str(REPO), str(bare))
    git("update-ref", "refs/heads/main", git("rev-parse", "refs/remotes/origin/main"), cwd=bare)
    git("symbolic-ref", "HEAD", "refs/heads/main", cwd=bare)  # GitHub's default branch (a bare copy keeps this one's)
    git("clone", "--quiet", "--branch", "main", str(bare), str(clone))
    app = clone / "track-analyzer"
    check((app / "pyproject.toml").exists(), "the 1.x clone has the app in track-analyzer/")
    if failed:
        raise SystemExit("The clone isn't a 1.x one: stopping")
    for rel, text in (("data/settings.json", "{}"), ("data/collection.db", "your scans"), ("logs/gate.txt", "a run"),
                      ("NOTES.local.md", "your notes")):
        (app / rel).parent.mkdir(parents=True, exist_ok=True)
        (app / rel).write_text(text, encoding="utf-8")
    env = clean_env(home, {})
    sync_old(app, env, hook=False)
    git("push", "--quiet", str(bare), f"{commit}:refs/heads/main")
    p = subprocess.run([old_cli(app), "update"], cwd=app, env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True)
    (work / "update-clone.log").write_text(p.stdout + p.stderr, encoding="utf-8")
    i = p.stdout.find("{")
    res = json.loads(p.stdout[i:]) if p.returncode == 0 and i >= 0 else {}
    check(p.returncode == 0, f"1.5's update in the clone: exit {p.returncode} (log: update-clone.log)")
    check(git("rev-parse", "HEAD", cwd=clone) == commit, "the clone is at the candidate")
    check(Path(res.get("moved_to", "")).resolve() == clone.resolve(), f"moved_to: {res.get('moved_to')}")
    check(all((clone / r).exists() for r in ("data/settings.json", "data/collection.db", "logs/gate.txt", "NOTES.local.md"))
          and not (app / "data").exists(), "data/, logs/ and *.local.md followed the app to the top")
    check((app / ".venv").is_dir(), "track-analyzer/.venv left (2.0 doesn't use it)")
    check("there" in (res.get("note") or "") and str(clone) in (res.get("note") or ""), f"the note: {res.get('note')!r}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--only", choices=["zip", "clone"])
    ap.add_argument("--work", type=Path, help="work folder (default: logs/gate-1x-update/<time>)")
    ap.add_argument("--data", type=Path, default=Path.home() / "Documents/Github/puppi3s-track-analyzer-1.5.0/data",
                    help="a 1.5 data folder to copy")
    ap.add_argument("--made-up-data", action="store_true", help="no copy of real data, no Traktor (CI's Linux and Windows)")
    ap.add_argument("--nml", type=Path, help="Traktor's collection.nml to copy (default: the newest Traktor's)")
    ap.add_argument("--no-build", action="store_true", help="use target/app-dist/ as it is")
    a = ap.parse_args()

    work = (a.work or REPO / "logs" / "gate-1x-update" / time.strftime("%Y%m%d-%H%M%S")).resolve()
    nml = None if a.made_up_data else a.nml or max(Path.home().glob("Documents/Native Instruments/Traktor*/collection.nml"),
                                                   key=lambda p: p.stat().st_mtime, default=None)
    problems = [m for ok, m in [
        (port_free(), f"port {PORT} is in use: stop your own page first (the 1.5 launcher has it fixed)"),
        (bool(shutil.which("uv")), "uv isn't on PATH"),
        (bool(shutil.which("curl")), "curl isn't on PATH"),
        (a.only == "clone" or a.made_up_data or (a.data / "collection.db").exists(), f"no collection.db in {a.data} (--data)"),
        (a.made_up_data or (nml is not None and nml.exists()), "no Traktor collection.nml found (--nml)"),
        (not work.exists() or not any(work.iterdir()), f"{work} isn't empty"),
    ] if not ok]
    if problems:
        raise SystemExit("Can't run the gate:\n  " + "\n  ".join(problems))
    work.mkdir(parents=True, exist_ok=True)
    log(f"work folder: {work}")
    if not a.no_build:
        run(["sh", str(REPO / "scripts" / "app-build.sh")], "1.5-3 min (release build of the working tree)", cwd=REPO)
    commit = candidate()
    log(f"candidate: {commit[:12]} (HEAD {git('rev-parse', '--short', 'HEAD')} + the working tree)")
    zip_path = candidate_zip(commit, REPO / "target" / "app-dist", work)
    log(f"candidate zip: {zip_path.name}, {zip_path.stat().st_size / 1e6:.0f} MB")
    rel_file, rel_dir = fixture(zip_path, work)
    home = gate_home(work, nml)
    try:
        if a.only in (None, "zip"):
            zip_gate(work, home, None if a.made_up_data else a.data, zip_path, rel_file, rel_dir)
        if a.only in (None, "clone"):
            clone_gate(work, home, commit)
    finally:
        log(f"done in {time.time() - T0:.0f} s; {len(failed)} failed" + ("".join(f"\n  FAIL {f}" for f in failed)))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
