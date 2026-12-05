#!/usr/bin/env python3
"""Stage 15b-5's gate (docs/RUST.md plan "Stage 15b"): this system's installer, installed and updated the way a user's
would be, on the system it's for (Windows: setup.exe; macOS: the .app from the .dmg; Linux: the .deb, with sudo).

No earlier release has installers (1.5.0 is a zip), so the update is between two packages of this build:
scripts/package.sh run twice with PACKAGE_VERSION, an older 2.0.0 and a newer 2.0.1, both listed in a release fixture
(TRACK_ANALYZER_RELEASES) whose assets are the local files.

  1. fresh:     2.0.0 installed, started as its menu entry would (Windows: by the setup itself, as after a real
                install). Checked: the page answers with the package's kind and version, opened in the browser
                (a stand-in `open`/`xdg-open` notes it), the data in the per-user folder; Setup's downloads (or the
                --models copy) and a scan of 3 synthetic tracks work from the package's layout (FFmpeg, TensorFlow).
  2. update:    the card offers 2.0.1. Windows and macOS: the page's Update job, then Restart: the setup runs /SILENT
                (Windows) or the .app is swapped (macOS, the old one kept in app-backups); the page comes back at
                2.0.1. Linux: the Update job refuses and says to use apt; the card's apt line installs 2.0.1; the
                page says it still runs 2.0.0 and Restart brings 2.0.1. Then a scan finds nothing to analyse.
  3. go back:   Windows and macOS: Go back's job and Restart; Linux: the card's apt line for 2.0.0 (a downgrade:
                apt asks, and the gate types y as a user would). The page is at 2.0.0 again.
  4. quit and uninstall: the page's Quit stops everything; the uninstaller (Windows), the app moved away (macOS) or
                apt remove (Linux) leaves the data folder as it was.
  5. reinstall: 2.0.1 installed again over that data folder (as a zip's data, moved by 2.0's first start, is met by
                a package installed later): Setup is ready with no download and a scan finds nothing to analyse.

Writes: the work folder (HOME, the data folder and the macOS app are in it); Windows installs where setup.exe puts it
(%LOCALAPPDATA%\\Programs, the real profile's: run it on a CI runner or a test PC) and Linux under /usr (sudo: a CI
runner, a container or a test machine). Port 8766 must be free. GitHub's release list is a fixture.

usage: python3 scripts/gate_packages.py [--work DIR] [--build] [--models DIR]
  --build:  sh scripts/app-build.sh dist first (else target/app-dist/ must hold this build, as CI's artifact does)
  --models: copy this data folder's models/ (TensorFlow included) in before the first start, instead of Setup's
            downloads (a Mac with them already: --models data/models)
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate_1x_update as g  # noqa: E402  (log, check, get, post, wait_for, answers, port_free, to_analyze, tracks)
import gate_fresh_install as f  # noqa: E402  (make_music, MUSIC_N)

OLD, NEW = "2.0.0", "2.0.1"
MAC, WIN = sys.platform == "darwin", g.WIN
KIND = "mac-app" if MAC else "win-installer" if WIN else "deb"
APP_NAME = "Puppi3's Track Analyzer"
STARTER = "puppi3s-track-analyzer" + (".exe" if WIN else "")
DEB_LIB = Path("/usr/lib/puppi3s-track-analyzer")
WIN_APP_ID = "{AB952A54-FD8E-45AB-9E76-1BDCB2E6A6B6}"  # packaging/windows/setup.iss' AppId
SUDO = [] if WIN or MAC or os.geteuid() == 0 else ["sudo"]
# the app's processes by their path (the repo's own path has the name in it too)
PROCS = r"\.app/Contents/MacOS/(puppi3s|dj)-track-analyzer" if MAC else r"/usr/(lib/puppi3s-track-analyzer/)?bin/(puppi3s|dj)-track-analyzer"


def win_app() -> Path | None:
    """Where setup.exe installed the app: its uninstall entry's InstallLocation (HKCU, a per-user install). Windows
    builds the per-user folders ({userpf}, {userprograms}) from %USERPROFILE%, which env_for points at the work home,
    so the install and its Start-menu entry land there, not in the real profile (gate-packages run 47542132489)."""
    import winreg
    key = rf"Software\Microsoft\Windows\CurrentVersion\Uninstall\{WIN_APP_ID}_is1"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as k:
            return Path(winreg.QueryValueEx(k, "InstallLocation")[0])
    except OSError:
        return None


def win_menu(env: dict) -> list[Path]:
    """The Start-menu entry, in the work home's Start menu (see win_app) or, if Windows didn't follow %USERPROFILE%,
    the real one's: those that exist."""
    tail = Path("Microsoft/Windows/Start Menu/Programs") / f"{APP_NAME}.lnk"
    roots = [Path(env["USERPROFILE"]) / "AppData" / "Roaming", Path(os.environ.get("APPDATA", str(Path.home() / "AppData" / "Roaming")))]
    return [r / tail for r in roots if (r / tail).is_file()]


# ---- the packages and the release list ----------------------------------------------------------------------------

def build(version: str, work: Path) -> Path:
    env = dict(os.environ, PACKAGE_VERSION=version)
    p = g.run(["sh", "scripts/package.sh"], "1-2 min", cwd=g.REPO, env=env, capture_output=True, text=True)
    made = Path(p.stdout.strip().splitlines()[-1])
    dest = work / "packages" / made.name
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(made, dest)
    g.log(f"  {dest.name}: {dest.stat().st_size / 1e6:.0f} MB")
    return dest


def fixture(pkgs: dict[str, Path], work: Path) -> Path:
    def release(v: str, published: str, assets: list[Path]) -> dict:
        return {"tag_name": f"v{v}", "draft": False, "prerelease": False, "body": f"The gate's {v}.",
                "html_url": f"https://example.invalid/releases/tag/v{v}", "published_at": published,
                "assets": [{"name": a.name, "browser_download_url": a.as_uri(), "size": a.stat().st_size,
                            "digest": "sha256:" + hashlib.sha256(a.read_bytes()).hexdigest()} for a in assets]}
    rel = [release(NEW, "2026-12-05T12:00:00Z", [pkgs[NEW]]), release(OLD, "2026-12-04T12:00:00Z", [pkgs[OLD]]),
           release("1.5.0", "2026-12-01T12:00:00Z", [])]
    d = work / "releases"
    d.mkdir(exist_ok=True)
    (d / "puppi3-music__puppi3s-track-analyzer.json").write_text(json.dumps(rel), encoding="utf-8")
    return d


def stubs_for(work: Path) -> tuple[Path, Path]:
    """A stand-in for the browser opener (`open`, `xdg-open`) that notes the page it was asked to open."""
    d, opened = work / "stubs", work / "opened.txt"
    d.mkdir(exist_ok=True)
    for name in ("open", "xdg-open"):
        p = d / name
        p.write_text(f'#!/bin/sh\necho "$@" >> "{opened}"\n', encoding="utf-8")
        p.chmod(0o755)
    return d, opened


def env_for(home: Path, stubs: Path, rel_dir: Path) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith(("TRACK_ANALYZER_", "DJTA_", "XDG_DATA_HOME"))}
    env.update(HOME=str(home), USERPROFILE=str(home), LOCALAPPDATA=str(home / "AppData" / "Local"),
               PATH=f"{stubs}{os.pathsep}{env['PATH']}", TRACK_ANALYZER_RELEASES=str(rel_dir))
    return env


# ---- installing, per package --------------------------------------------------------------------------------------

def mac_app(work: Path) -> Path:
    return work / "Applications" / f"{APP_NAME}.app"


def install(pkg: Path, work: Path, env: dict) -> None:
    """The package installed as a user installs it. Windows' setup starts the app itself (as after a real install)."""
    if WIN:
        g.run([str(pkg), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/starterargs=--no-open"],
              "30 s (the setup, silent)", env=env)
    elif MAC:
        mnt = work / "mnt"
        mnt.mkdir(exist_ok=True)
        g.run(["hdiutil", "attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint", str(mnt), str(pkg)], "5 s")
        try:
            app = mac_app(work)
            app.parent.mkdir(exist_ok=True)
            shutil.rmtree(app, ignore_errors=True)
            g.run(["ditto", str(mnt / f"{APP_NAME}.app"), str(app)], "10 s (the app dragged to Applications)")
        finally:
            subprocess.run(["hdiutil", "detach", "-quiet", str(mnt)], check=False)
        g.check(subprocess.run(["codesign", "--verify", "--strict", str(app)], capture_output=True).returncode == 0,
                "the installed app's ad-hoc signature verifies")
    else:
        # the card's line as a user types it, in the folder the .deb went to; going back is a downgrade, which apt
        # asks about ("Do you want to continue? [Y/n]"): answered y, as typed
        # (GitHub's runners set APT::Get::Assume-Yes in /etc/apt/apt.conf.d, which turns a downgrade into "-y was used
        # without --allow-downgrades": switched off here, so apt asks as on a user's machine; run 47542132489)
        g.run([*SUDO, "apt", "-o", "APT::Get::Assume-Yes=false", "install", f"./{pkg.name}"],
              "30 s (the card's apt line, typed)", cwd=pkg.parent, input="y\n", text=True)


def start(env: dict, work: Path) -> subprocess.Popen | None:
    """The app started as its menu entry / Applications / app menu starts it (the starter, no arguments)."""
    if WIN:
        return None  # the setup's [Run] started it
    exe = mac_app(work) / "Contents" / "MacOS" / STARTER if MAC else Path("/usr/bin") / STARTER
    g.log(f"starting {exe}")
    p = subprocess.Popen([str(exe)], env=env, cwd=env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, start_new_session=True)
    if MAC:  # it hands its loop to a detached copy and ends (stage 15b-3)
        p.wait(30)
        return None
    return p


def uninstall(work: Path, env: dict) -> None:
    if WIN:
        app = win_app()
        if app is None:
            g.check(False, "the app's uninstall entry is there (HKCU)")
            return
        g.run([str(app / "unins000.exe"), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"], "20 s (the uninstaller)", env=env)
        # its own unins000.exe goes last, a moment after the rest: a setup run before that loses its new one to it
        # (run 47543245799's reinstall had no uninstaller)
        g.wait_for("the uninstaller to finish", lambda: not (app / "bin").exists() and not (app / "unins000.exe").exists(), 120, 1)
    elif MAC:
        shutil.rmtree(mac_app(work))  # moved to the Trash, as a user removes an app
    else:
        g.run([*SUDO, "apt-get", "remove", "-y", "-qq", "puppi3s-track-analyzer"], "10 s")


def stop_everything() -> None:
    """Anything of the app's left running (after a failure): by name."""
    if WIN:
        subprocess.run(["taskkill", "/F", "/IM", "dj-track-analyzer.exe", "/IM", STARTER], capture_output=True)
    else:
        subprocess.run(["pkill", "-f", PROCS], capture_output=True)


def running_names() -> list[str]:
    if WIN:
        out = subprocess.run(["tasklist", "/FO", "CSV", "/NH"], capture_output=True, text=True).stdout
        return [ln.split(",")[0].strip('"') for ln in out.splitlines()
                if "track-analyzer" in ln.lower()]
    out = subprocess.run(["pgrep", "-fl", PROCS], capture_output=True, text=True).stdout
    return [ln for ln in out.splitlines() if ln.strip()]


# ---- the page -----------------------------------------------------------------------------------------------------

def status() -> dict:
    return g.get("api/update?force=1", timeout=60)


def wait_version(v: str, limit: float = 300) -> dict:
    st: dict = {}

    def at() -> bool:
        nonlocal st
        try:
            st = g.get("api/update", timeout=30)
        except OSError:  # not started yet, or stopping
            return False
        return st.get("installed") == v and not st.get("running")
    g.wait_for(f"the page at {v}", at, limit)
    return st


def job(action: str, options: dict, work: Path, limit: float, estimate: str) -> dict:
    """A job started as the page's button starts it; its lines shown live and kept in <action>-N.log."""
    g.log(f"the page's {action} job, options {options} (about {estimate})")
    before = (g.get("api/jobs").get("job") or {}).get("id") or 0
    g.post("api/jobs/start", {"action": action, "options": options, "dry_run": False})
    out: dict = {}
    shown = 0

    def ended() -> bool:
        nonlocal out, shown
        out = g.get("api/jobs").get("job") or {}
        if (out.get("id") or 0) <= before:
            return False
        lines = out.get("lines") or []
        for ln in lines[shown:]:
            print(f"         > {ln.rstrip()}", flush=True)
        shown = len(lines)
        return not out.get("running") and out.get("returncode") is not None
    g.wait_for(f"the {action} job", ended, limit)
    n = len(list(work.glob(f"{action}-*.log"))) + 1
    (work / f"{action}-{n}.log").write_text("".join(out.get("lines") or []), encoding="utf-8")
    return out


def restart(to: str) -> dict:
    g.log("Restart, as the page's button does")
    g.post("api/restart", {})
    return wait_version(to)


def quit_page(proc: subprocess.Popen | None) -> None:
    g.log("Quit, as the Setup tab's button does")
    g.post("api/quit", {})
    g.wait_for("the port to be free", g.port_free, 60, 0.5)
    if proc is not None:
        proc.wait(30)
        g.check(proc.returncode == 0, f"the starter ended with {proc.returncode}")
    time.sleep(2)
    left = running_names()
    g.check(not left, f"nothing of the app's still runs ({left or 'none'})")


def scan_nothing(work: Path, music: Path, data: Path, what: str) -> None:
    j = job("scan", {"folders": [str(music)]}, work, 600, "10 s")
    n = g.to_analyze("".join(j.get("lines") or []))
    g.check(j.get("returncode") == 0 and n == 0, f"{what}: the scan exits {j.get('returncode')}, {n} to analyze")
    g.check(len(g.tracks(data / "collection.db")) == f.MUSIC_N, f"collection.db still has the {f.MUSIC_N} tracks")


def data_files(data: Path) -> list[str]:
    """The data folder's files but its logs/ (the starter's web.log is written at each start)."""
    rel = (p.relative_to(data) for p in data.rglob("*") if p.is_file())
    return sorted(r.as_posix() for r in rel if r.parts[0] != "logs")


# ---- the gate -----------------------------------------------------------------------------------------------------

def gate(work: Path, models: Path | None) -> None:
    pkgs = {v: build(v, work) for v in (OLD, NEW)}
    rel_dir = fixture(pkgs, work)
    home = work / "home"
    home.mkdir()
    stubs, opened = stubs_for(work)
    env = env_for(home, stubs, rel_dir)
    data = g.user_data(home)
    music = work / "music"
    f.make_music(music)
    if models:
        g.log(f"copying {models} into the data folder's models/ (no downloads)")
        data.mkdir(parents=True)
        g.run(["cp", "-Rc" if MAC else "-R", str(models), str(data / "models")], "a few seconds")
    proc = None
    if SUDO or KIND == "deb":
        g.run([*SUDO, "apt-get", "update", "-qq"], "20 s (apt's lists, for the .deb's dependencies)")
    try:
        g.log(f"== 1. fresh: {pkgs[OLD].name}")
        install(pkgs[OLD], work, env)
        if WIN:
            menu = win_menu(env)
            g.check(bool(menu) and win_app() is not None, f"the Start-menu entry is there ({menu}), installed in {win_app()}")
        if not MAC and not WIN:
            g.check(Path("/usr/share/applications/puppi3s-track-analyzer.desktop").is_file(), "the .desktop entry is there")
        proc = start(env, work)
        g.wait_for("the page", g.answers, 180, proc=proc)
        st = status()
        g.check(st.get("installed") == OLD and st.get("kind") == KIND,
                f"the page answers: {st.get('installed')}, kind {st.get('kind')}")
        if not WIN:
            g.wait_for("the browser to be asked", lambda: opened.is_file(), 20, 0.5)
            g.check("127.0.0.1:8766" in opened.read_text(), f"the page was opened in the browser ({opened.read_text().strip()})")
        g.check((data / "logs" / "web.log").is_file(), f"the starter's log is in the data folder ({data / 'logs' / 'web.log'})")
        g.check(st.get("newer") and st.get("latest") == NEW, f"the card offers {st.get('latest')} (newer: {st.get('newer')})")
        s = g.get("api/setup", timeout=120)
        g.check(bool((s.get("models") or {}).get("ready")) == bool(models), f"Setup's models ready: {(s.get('models') or {}).get('ready')}")
        j = job("setup", {"no_maest": True}, work, 1800, "a few seconds" if models else "2-6 min (models and TensorFlow downloaded)")
        g.check(j.get("returncode") == 0, f"Setup: exit {j.get('returncode')}")
        j = job("scan", {"folders": [str(music)]}, work, 1800, "1-3 min (3 tracks analysed)")
        n = g.to_analyze("".join(j.get("lines") or []))
        g.check(j.get("returncode") == 0 and n == f.MUSIC_N, f"the scan: exit {j.get('returncode')}, {n} to analyze")
        g.check(len(g.tracks(data / "collection.db")) == f.MUSIC_N, f"collection.db has the {f.MUSIC_N} tracks")

        g.log(f"== 2. update to {NEW}")
        if KIND == "deb":
            g.check((st.get("download") or {}).get("name") == pkgs[NEW].name,
                    f"the card links {(st.get('download') or {}).get('name')}")
            j = job("update", {}, work, 120, "a second")
            text = "".join(j.get("lines") or []) + (j.get("error") or "")  # the page shows the job's error
            g.check(j.get("returncode") != 0 and ".deb" in text, f"the Update job refuses for a .deb ({j.get('returncode')}): {text.strip()[-200:]!r}")
            install(pkgs[NEW], work, env)
            st = g.get("api/update", timeout=30)
            g.check(st.get("installed") == NEW and st.get("running") == OLD,
                    f"the card: {st.get('installed')} installed, the page still runs {st.get('running')}")
        else:
            g.check(bool(st.get("can_update")), f"the card can update ({st.get('why_not') or 'no why-not'})")
            j = job("update", {}, work, 900, "30 s (downloaded and checked)")
            g.check(j.get("returncode") == 0, f"the Update job: exit {j.get('returncode')}")
        st = restart(NEW)
        g.check(st.get("installed") == NEW, f"after Restart the page runs {st.get('installed')}")
        g.check(st.get("previous") == OLD, f"the card offers going back to {st.get('previous')}")
        if MAC:
            kept = sorted((data / "app-backups").glob(f"{OLD}-to-{NEW}-*/*.app"))
            g.check(len(kept) == 1, f"the old app is kept in app-backups ({[str(k.relative_to(data)) for k in kept]})")
        if WIN:
            g.check(not (data / "updates" / "install.json").exists(), "the setup's install.json is used up")
        if not WIN:
            g.check(opened.read_text().count("127.0.0.1:8766") == 1, "the restart didn't open a second tab")
        scan_nothing(work, music, data, f"after the update to {NEW}")

        g.log(f"== 3. go back to {OLD}")
        if KIND == "deb":
            install(pkgs[OLD], work, env)
        else:
            j = job("update_undo", {}, work, 900, "30 s")
            g.check(j.get("returncode") == 0, f"Go back's job: exit {j.get('returncode')}")
        st = restart(OLD)
        g.check(st.get("installed") == OLD, f"after going back the page runs {st.get('installed')}")

        g.log("== 4. quit and uninstall")
        quit_page(proc)
        proc = None
        before = data_files(data)
        app_dir = win_app() if WIN else None
        uninstall(work, env)
        gone = not (mac_app(work) if MAC else (app_dir if WIN else DEB_LIB) / "bin").exists() and not (WIN and win_app())
        g.check(gone, "the app is gone")
        if WIN:
            g.check(not win_menu(env), "the Start-menu entry is gone")
        after = data_files(data)
        g.check(before == after and len(after) > 10, f"the data folder is as it was ({len(after)} files)")

        g.log(f"== 5. reinstall {NEW} over that data folder")
        install(pkgs[NEW], work, env)
        proc = start(env, work)
        st = wait_version(NEW, 180)
        g.check(st.get("kind") == KIND, f"the page answers at {st.get('installed')}")
        s = g.get("api/setup", timeout=120)
        g.check((s.get("models") or {}).get("ready") is True, "Setup is ready with no download")
        scan_nothing(work, music, data, "after the reinstall")
        quit_page(proc)
        proc = None
        uninstall(work, env)
    finally:
        if g.answers():
            try:
                g.post("api/quit", {})
            except OSError:
                pass
        time.sleep(1)
        stop_everything()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--work", type=Path, default=g.REPO / "logs" / "gate-packages")
    ap.add_argument("--build", action="store_true")
    ap.add_argument("--models", type=Path)
    a = ap.parse_args()
    if not g.port_free():
        raise SystemExit("Port 8766 is in use: quit the analyzer first.")
    if WIN and win_app():
        raise SystemExit(f"The analyzer is installed in {win_app()}: uninstall it first (this gate installs it).")
    if not MAC and not WIN and DEB_LIB.exists():
        raise SystemExit(f"{DEB_LIB} exists: apt remove puppi3s-track-analyzer first (this gate installs there).")
    work = a.work.resolve()
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    if a.build:
        g.run(["sh", "scripts/app-build.sh", "dist"], "5-10 min", cwd=g.REPO)
    gate(work, a.models.resolve() if a.models else None)
    g.log(f"done: {len(g.failed)} failed" + (": " + "; ".join(g.failed) if g.failed else ""))
    sys.exit(1 if g.failed else 0)


if __name__ == "__main__":
    main()
