"""Setup and long work from the web page: what's done so far (`setup_status`), and the CLI's own commands run in the
background, one at a time (`start` / `stop` / `state`). A job is `python -m dj_track_analyzer.jobs <cli args>` in its
own process group, so it behaves exactly like the same command in Terminal (dry runs, backups, refusals while Traktor
is open), and Stop is Ctrl-C for it: scans save what they have and continue next time. The page can only start the
commands in ACTIONS, with options checked here, never arbitrary arguments."""

from __future__ import annotations

import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

from . import analysis, collection, library, ml, traktor
from .analysis import HOME, log

BREW = analysis.find_tool("brew")
WINGET = analysis.find_tool("winget") if sys.platform == "win32" else None
ERROR_MARK = "\x1eTRACK-ANALYZER-ERROR "  # the child's last line when it stops with a message (SystemExit)
# "[12/470  ~31m left] what" from scan, tempo scan, cues, colours, Lexicon loads; "[3/17] what" without a time
PROGRESS = re.compile(r"^\s*\[(\d+)/(\d+)(?:\s+~(.+?) left)?\]\s*(.*)")
STAGE = re.compile(r"^\[\s*[\d.]+s\] (.+)")  # "[ 25.1s] measuring loudness": analyze_file's stages
# A mix analysis has no [n/total] lines; its stages (in analyze_file's order, roughly even in time) stand in for them
STEPS = {"analyze_mix": ("decoding", "measuring loudness", "running the style model", "moods, instruments",
                         "building the timeline", "checking against the tracklist")}
KEEP_LINES = 3000


def _rs(name: str, *args):
    """crates/library jobs.rs's version (docs/RUST.md stage 13-5), or traktor._NO inside traktor.python_only(), on
    an older module, or where Rust leaves it to Python."""
    from .analysis import _rust
    from .traktor import _NO, _python_only

    f = _rust("jobs_" + name, _python_only.get())
    if f is None:
        return _NO
    try:
        return f(*args)
    except (NotImplementedError, UnicodeEncodeError):  # a lone surrogate can't cross into Rust: Python's code
        return _NO


def build(action: str, options: dict) -> list[str]:
    """ACTIONS[action]'s CLI arguments for the page's options (a ValueError says what's wrong)."""
    from .traktor import _NO

    if (rs := _rs("build", action, options, library.app_name(), BREW, sorted(analysis.AUDIO_EXTS), str(MIX_DIR),
                  [(t, analysis.install_hint(t)) for t in ("ffmpeg", "rubberband")] if not BREW else [])) is not _NO:
        return rs
    return ACTIONS[action][1](options)


def _tool(name: str) -> str | None:
    return analysis.find_tool(name)


def _bpm(o: dict) -> str:
    bpm = float(o.get("bpm") or 145)
    if not 60 <= bpm <= 250:
        raise ValueError("BPM must be between 60 and 250")
    return f"{bpm:g}"


def _folders(o: dict) -> list[str]:
    out = []
    for f in o.get("folders") or []:
        p = Path(str(f).strip()).expanduser()
        if not str(f).strip():
            continue
        if not p.is_absolute() or not p.exists():
            raise ValueError(f"No such folder: {f} (give the full path, e.g. ~/Music/Tracks)")
        out.append(str(p.resolve()))
    return out


def _scan(o: dict) -> list[str]:
    args = ["scan", *(["--traktor"] if o.get("traktor") else []), *_folders(o)]
    if len(args) == 1:
        raise ValueError(f"Pick {library.app_name()}'s library, a folder, or both")
    return [*args, "--rescan"] if o.get("rescan") is True else args


def _model_mode(o: dict) -> str:
    mode = str(o.get("mode") or "")
    if mode not in ("starter", "both", "mine", "auto"):
        raise ValueError("mode must be starter, both, mine or auto")
    return mode


def _genres_train(o: dict) -> list[str]:
    for key, flag, what in (("playlists", "--traktor-playlist", "playlists"), ("genres", "--traktor-genre", "genres")):
        if o.get(key):  # Traktor playlists / genres in Traktor's Genre field
            names = [str(g).strip() for g in o[key] if str(g).strip()] if isinstance(o[key], list) else []
            if len(names) < 2:
                raise ValueError(f"Tick at least 2 {what}")
            return ["train", *[a for g in names for a in (flag, g)]]
    folder = str(o.get("folder") or "").strip()
    if not folder:
        raise ValueError("Choose the folder with your example tracks (one subfolder or playlist per genre)")
    if not Path(folder).expanduser().is_dir():
        raise ValueError(f"Not a folder: {folder}")
    return ["train", str(Path(folder).expanduser()), *(["--by-tag"] if o.get("by_tag") is True else [])]


MIX_DIR = Path(__file__).resolve().parents[2] / "logs"  # where analyze_mix saves (the web page's first --logs folder)


def _analyze_mix(o: dict) -> list[str]:
    if not str(o.get("file") or "").strip():
        raise ValueError("Pick a recording")
    p = Path(str(o["file"]).strip()).expanduser()
    if not p.is_absolute() or not p.is_file():
        raise ValueError(f"No such file: {o.get('file')} (give the full path)")
    if p.suffix.lower() not in analysis.AUDIO_EXTS:
        raise ValueError(f"{p.name} isn't an audio file")
    MIX_DIR.mkdir(parents=True, exist_ok=True)
    out = MIX_DIR / f"{p.stem}.json"  # analysed before: replaced by the new result
    start = str(o.get("start") or "").strip()  # when the recording began, for a name that doesn't say
    if start and not re.fullmatch(r"\d{4}-\d\d-\d\d[T ]\d\d:\d\d(:\d\d)?", start):
        raise ValueError(f"Start time as YYYY-MM-DD HH:MM(:SS), not {start!r}")
    tl = o.get("tracklist", True)
    return ["analyze", str(p.resolve()), *(["--tracklist"] if tl else []), *(["--start", start] if tl and start else []),
            *(["--highlights"] if o.get("highlights", True) else []),
            *(["--no-standalone"] if tl and not o.get("standalone", True) else []),
            *(["--no-solo-rework"] if tl and o.get("standalone", True) and not o.get("standalone_solo", True) else []),
            *(["--standalone-separate"] if tl and o.get("standalone", True) and o.get("standalone_separate") else []),
            *(["--standalone-style", "clean"] if tl and o.get("standalone", True) and o.get("standalone_style") == "clean" else []),
            "--json-only", "--out", str(out)]


def _clips_describe(o: dict) -> list[str]:
    """The Mixes tab's "Your editor's clips": `clips describe` on the shown mix, saved into its JSON."""
    a = Path(str(o.get("analysis") or "").strip()).expanduser()
    if not a.is_absolute() or a.suffix.lower() != ".json" or not a.is_file():
        raise ValueError(f"No saved analysis at {o.get('analysis')}")
    items = [x.strip().strip('"') for x in re.split(r"[\r\n]+", str(o.get("clips") or "")) if x.strip()]
    if not items:
        raise ValueError("Give the folder with the clips, or the clip files (full paths, one per line)")
    for x in items:
        if not Path(x).expanduser().is_absolute() or not Path(x).expanduser().exists():
            raise ValueError(f"Not found: {x} (give the full path)")
    offset = str(o.get("offset") or "").strip()
    if offset and not re.fullmatch(r"\d+(:\d{1,2}){0,2}(\.\d+)?", offset):
        raise ValueError(f"Video offset as M:SS, not {offset!r}")
    at = []
    for n, t in (o.get("at") or {}).items():
        t = str(t).strip()
        if t and not re.fullmatch(r"\d+(:\d{1,2}){0,2}(\.\d+)?", t):
            raise ValueError(f"Clip {n}'s time as M:SS, not {t!r}")
        if t and str(n).isdigit():
            at += ["--at", f"{int(n)}={t}"]
    return ["clips", "describe", str(a), *items, "--save", *(["--offset", offset] if offset else []), *at]


def _tool_install(o: dict) -> list[str]:
    if o.get("tool") not in ("ffmpeg", "rubberband"):
        raise ValueError("unknown tool")
    if BREW:
        return [BREW, "install", o["tool"]]
    if WINDOWS and o["tool"] == "rubberband":
        return ["install", "rubberband"]  # its own build (analysis.install_rubberband): winget doesn't have it
    if WINGET:
        return [WINGET, "install", "--id", "Gyan.FFmpeg", "--exact", "--silent", "--disable-interactivity",
                "--accept-source-agreements", "--accept-package-agreements"]
    raise ValueError(f"Homebrew isn't installed. In a terminal: {analysis.install_hint(o['tool'])}")


def _installer(tool: str) -> str | None:
    """The Setup tab's install button for a tool, or None (then it shows install_hint)."""
    if BREW:
        return "Install with Homebrew"
    if WINDOWS and tool == "rubberband":
        return "Install"
    if WINDOWS and WINGET:
        return "Install with winget"
    return None


# name: (label, args from options, writes = changes files / Traktor / Lexicon, so the page previews it first)
ACTIONS = {
    "setup": ("Download the models", lambda o: ["setup", *(["--no-maest"] if o.get("no_maest") else [])], False),
    "scan": ("Scan your music", _scan, False),
    "hype": ("Score hype", lambda o: ["hype", "--limit", "1", "--json", "--native"], False),
    "colors_train": ("Learn your colours", lambda o: ["colors", "train", *(["--refresh-views"] if o.get("views") else [])], False),
    "cues_train": ("Learn your cue points", lambda o: ["cues", "train"], False),
    # the Setup tab's colour switch: recolours every scanned track and the tempo views, so a job with progress
    "colors_switch": ("Switch where your colours come from", lambda o: ["colors", "switch", "--use", _model_mode(o)], False),
    "genres_train": ("Learn your genres", _genres_train, False),
    "cues_scan": ("Listen to the other tracks for cues", lambda o: ["cues", "scan"], False),
    "grids_check": ("Check the beat grids", lambda o: ["grids", "check"], False),
    "tempo_scan": ("Scan the tempo view", lambda o: ["tempo", "scan", "--bpm", _bpm(o)], False),
    "regenre": ("Genres again from the saved scores", lambda o: ["regenre"], False),
    "analyze_mix": ("Analyse a mix", _analyze_mix, False),
    "clips_describe": ("Describe your editor's clips", _clips_describe, False),
    "install": ("Install a tool", _tool_install, False),
    "tag": ("Write genres into your files' tags", lambda o: ["tag", *(["--multi"] if o.get("multi", True) else [])], True),
    "untag": ("Put your files' original tags back", lambda o: ["untag"], True),
    "traktor": ("Genres, colours and Smartlists into Traktor",
                lambda o: ["traktor", *([] if o.get("colours", True) else ["--no-colors"]),
                           *(["--genres-from-analysis"] if o.get("only_traktor") is True else [])], True),
    "traktor_undo": ("Undo the last change to Traktor",
                     lambda o: ["traktor", "--undo", *(["--force"] if o.get("force") is True else [])], True),
    "hype_traktor": ("Hype into Traktor's Comment", lambda o: ["hype", "--traktor", "--native"], True),
    "hype_remove": ("Take hype out of Comment", lambda o: ["hype", "--traktor", "--remove", "--native"], True),
    "colors_apply": ("Colour new and uncoloured tracks in Traktor", lambda o: ["colors", "apply"], True),
    "colors_recolour": ("Recolour the clearest disagreements in Traktor", lambda o: ["colors", "review", "--apply", "--yes"], True),
    "colors_write_marked": ("Write the colours you marked", lambda o: ["colors", "review", "--apply", "--yes", "--planned"], True),
    "tempo_load": ("Switch Traktor to the tempo view",
                   lambda o: ["tempo", "load", "--bpm", _bpm(o), *(["--lexicon"] if o.get("lexicon") else [])], True),
    "tempo_native": ("Switch Traktor back to normal", lambda o: ["tempo", "native", *(["--lexicon"] if o.get("lexicon") else [])], True),
    "sync": ("Sync everything into Traktor", lambda o: ["sync", "--json", *(["--only", ",".join(o["only"])] if o.get("only") else [])], True),
    "sync_undo": ("Undo the last sync to Traktor", lambda o: ["sync", "--undo", *(["--force"] if o.get("force") is True else [])], True),
    "copy": ("Copy the other DJ app into Traktor", lambda o: ["sync", "--copy", "--json", *(["--only", ",".join(o["only"])] if o.get("only") else [])], True),
    "copy_undo": ("Undo the last copy into Traktor", lambda o: ["sync", "--copy", "--undo", *(["--force"] if o.get("force") is True else [])], True),
    "names": ("Write Traktor's artist and title into files without them", lambda o: ["names"], True),
    "names_undo": ("Take the names out of those files again", lambda o: ["names", "--undo"], True),
    "update": ("Update the app", lambda o: ["update"], True),
    "update_undo": ("Go back to the version before", lambda o: ["update", "--undo"], True),
}
UNDO = {"update": "update_undo", "tag": "untag", "traktor": "traktor_undo", "hype_traktor": "traktor_undo", "colors_apply": "traktor_undo",
        "colors_recolour": "traktor_undo", "colors_write_marked": "traktor_undo", "tempo_load": "tempo_native", "sync": "sync_undo",
        "copy": "copy_undo", "names": "names_undo"}
NO_DRY_RUN = {"traktor_undo", "sync_undo", "copy_undo", "install"}  # traktor --undo has no preview; the page asks first
# These write to whichever DJ app is chosen on the Setup tab (Traktor or Rekordbox); the rest of TOUCHES_TRAKTOR
# (the tempo view) is Traktor's only.
EITHER_APP = {"names", "names_undo", "sync", "sync_undo", "copy", "copy_undo", "traktor", "traktor_undo", "hype_traktor", "hype_remove", "colors_apply", "colors_recolour",
              "colors_write_marked", "tempo_load", "tempo_native"}
TOUCHES_TRAKTOR = {"names", "names_undo", "sync", "sync_undo", "copy", "copy_undo", "traktor", "traktor_undo", "hype_traktor", "hype_remove", "colors_apply", "colors_recolour",
                   "colors_write_marked", "tempo_load", "tempo_native"}  # = the page's: in a container these need "Traktor is closed" first

_lock = threading.Lock()
_job: dict | None = None  # the running or last job
_proc: subprocess.Popen | None = None
_seq = 0
_queue: list[tuple[str, str, list[str]]] = []  # mixes to analyse after the running one: (action, label, args)
_ended: list[dict] = []  # the last jobs that ended, without their log: a queued mix starts at once, so the page
ENDED_KEEP = 10          # may never see the one before it as ended
on_finish = []  # callbacks after a job ends (the web page's caches)


def command_line(args: list[str]) -> str:
    """The same command as you'd type it in Terminal (shown on the page, so it's no mystery what runs)."""
    import shlex

    from .traktor import _NO

    if (rs := _rs("command_line", list(args), BREW, WINGET)) is not _NO:
        return rs
    if args and args[0] in (BREW, WINGET):
        return " ".join(["brew" if args[0] == BREW else "winget", *args[1:]])
    return "uv run dj-track-analyzer " + " ".join(shlex.quote(a) for a in args)


def busy() -> bool:
    return bool(_job and _job["running"] or _queue)


def app_label(action: str, label: str) -> str:
    """A job's name with the chosen DJ app in it ("Hype into Rekordbox's Comment")."""
    if action == "tempo_native":  # the app holding the view, which may not be the one chosen now
        from . import tempo

        st = tempo.loaded()
        return label.replace("Traktor", library.APPS.get(st.get("app", "traktor"), "Traktor") if st else library.app_name())
    if action in ("copy", "copy_undo"):  # the chosen app first: the other's name may be "Traktor" too
        from .sync import other_name

        return label.replace("into Traktor", "into " + library.app_name()).replace("the other DJ app", other_name())
    # (an unreachable copy branch and `return` were here before 13-5; every other action reads the same either way)
    return label.replace("Traktor", library.app_name()).replace("Smartlists", "smart playlists")


def start(action: str, options: dict | None = None, dry_run: bool = False) -> dict:
    """Run a job. analyze_mix takes several recordings (`files`): the first runs now, the rest one after another;
    a mix asked for while another is analysed waits its turn too."""
    if action not in ACTIONS:
        raise ValueError(f"unknown action {action!r}")
    label, _build, writes = ACTIONS[action]
    if library.app() != "traktor" and action in TOUCHES_TRAKTOR and action not in EITHER_APP:
        raise ValueError(f"{label} works on Traktor only: choose Traktor as your DJ app on the Setup tab.")
    label = app_label(action, label)
    options = options or {}
    many = action == "analyze_mix" and isinstance(options.get("files"), list)
    runs = [build(action, {**options, "file": f}) for f in options["files"]] if many else [build(action, options)]
    if not runs:
        raise ValueError("Pick a recording")
    if action == "analyze_mix":
        runs = [(f"Analysing {Path(a[1]).name}", a) for a in runs]
    else:
        runs = [(label, runs[0])]
    if dry_run:
        if not writes or action in NO_DRY_RUN:
            raise ValueError(f"{label} has no preview")
        runs[0][1].append("--dry-run")
    with _lock:
        if busy():
            if action != "analyze_mix" or _job["action"] != "analyze_mix":
                now = _job["label"] if _job["running"] else _queue[0][1]  # between two queued mixes: the next one
                raise ValueError(f"Busy with: {now}. Wait for it or stop it first.")
            _queue.extend((action, lb, a) for lb, a in runs)
            log(f"Job queued: {', '.join(lb for lb, _ in runs)}")
            return state()
        _queue.extend((action, lb, a) for lb, a in runs[1:])
        _launch(action, *runs[0], dry_run)
    return state()


def _launch(action: str, label: str, args: list[str], dry_run: bool = False) -> None:
    """Start the job's process (holding _lock, nothing running)."""
    global _job, _proc, _seq
    writes = ACTIONS[action][2]
    cmd = _command(args)
    env = {**os.environ, "PYTHONUNBUFFERED": "1", "HOMEBREW_NO_AUTO_UPDATE": "1",
           "PYTHONUTF8": "1"}  # Windows: the job's output and files in UTF-8, as read here (not the ANSI code page)
    if action in TOUCHES_TRAKTOR and not dry_run and library.running_state() is None:
        library.check_closed()  # ask the page now, not the job later
        env[traktor.CLOSED_ENV] = "1"
    # started before the job is recorded: a program that won't start (a tool removed since) left a job "running"
    # forever before, and the page busy until it was restarted (docs/notes/bugs.md)
    proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            env=env, cwd=str(Path(__file__).resolve().parents[2]), **_own_group())
    _seq += 1
    _job = {"id": _seq, "action": action, "label": label, "command": command_line(args), "dry_run": dry_run,
            "writes": writes, "undo": UNDO.get(action), "started": time.time(), "ended": None, "running": True,
            "returncode": None, "lines": [], "dropped": 0, "progress": None, "live": None, "result": None, "error": None,
            "stopping": False, "stage": None,
            "steps": [x for x in STEPS.get(action, ()) if "--tracklist" in args or "tracklist" not in x]}
    _proc = proc
    job, proc = _job, _proc
    out: list[str] = []
    readers = [threading.Thread(target=_read_err, args=(job, proc), daemon=True),
               threading.Thread(target=_read_out, args=(job, proc, out, args[0] in (BREW, WINGET)), daemon=True)]
    for t in readers:
        t.start()
    threading.Thread(target=_wait, args=(job, proc, out, readers), daemon=True).start()
    log(f"Job started: {job['command']}")


def _command(args: list[str]) -> list[str]:
    return args if args[0] in (BREW, WINGET) else [sys.executable, "-m", "dj_track_analyzer.jobs", *args]


# Each job runs in its own process group, so a stop reaches its worker processes too and never the page itself.
WINDOWS = sys.platform == "win32"


def _own_group() -> dict:
    return {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP} if WINDOWS else {"start_new_session": True}


def _interrupt(proc: subprocess.Popen) -> None:
    """Ctrl-C for the job's group. Windows can only send a group Ctrl-Break, which `child_signals` makes a Ctrl-C."""
    if WINDOWS:
        try:
            os.kill(proc.pid, signal.CTRL_BREAK_EVENT)
        except OSError:  # no console to send it through (or already gone): stop it the hard way
            _kill(proc)
    else:
        os.killpg(proc.pid, signal.SIGINT)


def _kill(proc: subprocess.Popen) -> None:
    """Harder: SIGTERM to the group; on Windows the job and every process it started, at once."""
    if proc.poll() is not None:
        return
    if WINDOWS:
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True)
    else:
        os.killpg(proc.pid, signal.SIGTERM)


def child_signals() -> None:
    """In a job: Ctrl-Break (Windows' stop, see _interrupt) raises KeyboardInterrupt as Ctrl-C does, so scans save
    what they have."""
    if WINDOWS:
        signal.signal(signal.SIGBREAK, signal.default_int_handler)


def _add(job: dict, line: str) -> None:
    job["lines"].append(line)
    if len(job["lines"]) > KEEP_LINES:
        del job["lines"][0]
        job["dropped"] += 1


def _read_err(job: dict, proc: subprocess.Popen) -> None:
    """Log lines; a line that ends in a carriage return (curl's download meter) is shown as `live` until replaced.
    On Windows "\r\n" (its line end) is a plain line end."""
    buf, after_cr = b"", False
    ends = rb"\r\n|[\r\n]" if WINDOWS else rb"[\r\n]"
    while chunk := proc.stderr.read1(65536):
        buf += chunk
        while (m := re.search(ends, buf)):
            if WINDOWS and m.group() == b"\r" and m.end() == len(buf):
                break  # maybe the "\r" of a "\r\n" whose "\n" comes in the next read
            line, cr, buf = buf[:m.start()].decode("utf-8", "replace"), buf[m.start():m.end()] == b"\r", buf[m.end():]
            if cr:
                job["live"] = line.strip() or job.get("live")
            elif not (after_cr and not line):  # the newline after a meter's last update
                job["live"] = None
                line, _, err = line.partition(ERROR_MARK)  # the mark can follow a meter that ended without a newline
                if err:
                    job["error"] = json.loads(err)
                if (m2 := PROGRESS.match(line)):
                    job["progress"] = {"done": int(m2[1]), "total": int(m2[2]), "eta": m2[3], "what": " ".join(m2[4].split()) or None}
                elif (m2 := STAGE.match(line)):
                    job["stage"] = m2[1]
                    if (i := next((i for i, x in enumerate(job["steps"]) if m2[1].startswith(x)), None)) is not None:
                        job["progress"] = {"done": i, "total": len(job["steps"]), "eta": None, "steps": True}
                if line or not err:
                    _add(job, line)
            after_cr = cr
    if buf.strip():
        _add(job, buf.decode("utf-8", "replace"))


def _read_out(job: dict, proc: subprocess.Popen, out: list[str], text: bool) -> None:
    """The CLI prints its JSON result on stdout; other programs' (brew's) output is just more log."""
    for raw in iter(proc.stdout.readline, b""):
        line = raw.decode("utf-8", "replace")
        if text:
            _add(job, line.rstrip("\r\n"))
        else:
            out.append(line)


def _wait(job: dict, proc: subprocess.Popen, out: list[str], readers: list[threading.Thread]) -> None:
    rc = proc.wait()
    for t in readers:
        t.join(timeout=5)
    for pipe in (proc.stdout, proc.stderr):  # else a ResourceWarning per pipe when the server quits
        try:
            pipe.close()
        except OSError:
            pass
    text = "".join(out)
    i = text.find("{")
    if i >= 0:
        try:
            job["result"] = json.JSONDecoder().raw_decode(text[i:])[0]
        except ValueError:
            pass
    if rc and not job["error"]:
        job["error"] = "Stopped." if job["stopping"] else next(
            (ln for ln in reversed(job["lines"]) if ln.strip()), f"Ended with exit code {rc}")
    job.update(returncode=rc, ended=time.time(), running=False, live=None, traktor_running=library.running_state() is True)
    log(f"Job ended ({'ok' if not rc else job['error']}): {job['command']}")
    _ended.append({k: job[k] for k in ("id", "action", "label", "command", "dry_run", "writes", "undo", "returncode",
                                       "error", "traktor_running")} | {"running": False, "elapsed": job["ended"] - job["started"]})
    del _ended[:-ENDED_KEEP]
    for fn in on_finish:
        try:
            fn(job)
        except Exception as err:  # a cache refresh must never break the job runner
            log(f"  after-job refresh failed: {err}")
    with _lock:  # the next queued mix, also after one failed; Stop empties the queue
        while _queue and not (_job and _job["running"]):
            action, label, args = _queue.pop(0)
            try:
                _launch(action, label, args)
            except Exception as err:  # e.g. the recording was moved meanwhile: on to the next
                log(f"  queued job didn't start ({label}): {err}")


def stop() -> dict:
    """Ctrl-C for the job (scans save what they have); harder if it hasn't stopped after 20 s."""
    proc, job = _proc, _job
    _queue.clear()
    if not (proc and job and job["running"]):
        return state()
    job["stopping"] = True
    try:
        _interrupt(proc)
    except ProcessLookupError:
        return state()

    def harder():
        time.sleep(20)
        try:
            _kill(proc)
        except ProcessLookupError:
            pass
    threading.Thread(target=harder, daemon=True).start()
    return state()


def stop_on_exit() -> None:
    """When the web server stops, stop its job as Ctrl-C would (it's resumable), rather than leave it running unseen."""
    proc = _proc
    if proc and proc.poll() is None:
        try:
            _interrupt(proc)
            proc.wait(timeout=15)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            pass


def state(since: int = 0) -> dict:
    """The running or last job, with its log lines from line number `since` on."""
    j = _job
    if not j:
        return {"job": None}
    first = j["dropped"]
    lines = j["lines"][max(0, since - first):]
    return {"job": {**{k: v for k, v in j.items() if k != "lines"}, "queued": [lb for _, lb, _ in _queue],
                    "ended": _ended, "line_from": max(since, first),
                    "line_to": first + len(j["lines"]), "lines": lines,
                    "elapsed": (j["ended"] or time.time()) - j["started"],
                    # what it's doing now, for the page's bar when there's no progress line to show
                    "last": next((ln.strip() for ln in reversed(j["lines"]) if ln.strip()), None)}}


# ----------------------------------------------------------------------------
# What's set up so far
# ----------------------------------------------------------------------------

_tk_cache: dict = {"key": None, "data": None}


_rb_files_cache: dict = {"key": None, "files": set()}  # its own: it shared _rb_cache with dj_app_status before 13-5


def _rekordbox_files(db: Path) -> set[str]:
    """Rekordbox's tracks on disk (read once per change of master.db)."""
    from . import rekordbox

    key = (str(db), db.stat().st_mtime)
    if _rb_files_cache["key"] != key:
        _, files, _ = rekordbox.collection_tracks(str(db))
        _rb_files_cache.update(key=key, files={str(f) for f in files if not collection.sync_conflict(f)})
    return _rb_files_cache["files"]


def _coloured(nml: Path) -> int:
    """Traktor's tracks with a colour (an INFO tag with COLOR 1-7)."""
    from .traktor import _NO

    if (rs := _rs("coloured", str(nml))) is not _NO:
        return rs
    return len(re.findall(r'<INFO\b[^>]*\sCOLOR="[1-7]"', nml.read_text(encoding="utf-8")))


def _traktor_side(nml: Path) -> dict:
    """Tracks, colours and cues in Traktor's collection (read once per change of collection.nml)."""
    from . import cues

    key = (str(nml), nml.stat().st_mtime)
    if _tk_cache["key"] == key:
        return _tk_cache["data"]
    _, files, missing = traktor.collection_tracks(str(nml))
    skip = traktor.recording_dirs(str(nml))
    files = [str(f) for f in files if not collection.sync_conflict(f)
             and not any(collection.under(str(f), d) for d in skip)]
    coloured = _coloured(nml)
    g = cues.grids(str(nml))
    each = cues._one_path_each(g)
    cued = sum(sum(c["type"] == "cue" for c in d["cues"]) >= cues.MIN_CUES for _p, d in each)
    data = {"files": files, "missing": missing, "coloured": coloured, "with_grid": len(each), "cued": cued}
    _tk_cache.update(key=key, data=data)
    return data


_new_cache: dict = {"key": None, "data": None}


def _new_labels(nml: Path) -> tuple:
    """(colours, cues): what retraining your own model would learn that it hasn't (colors/cues.new_labels), or None
    each with a starter or an older model. Read again when the collection, a model or the database changes."""
    from . import colors, cues

    mt = lambda p: p.stat().st_mtime if p.exists() else None  # noqa: E731
    lib: tuple = (library.app(),)
    if lib[0] == "rekordbox":  # the labels come from master.db, whose writes may only touch its -wal file
        from . import rekordbox

        try:
            db = rekordbox.find_collection(None)
            lib += (str(db), mt(db), mt(Path(str(db) + "-wal")))
        except SystemExit:
            pass
    key = (str(nml), mt(nml), *lib, mt(ml.saved(analysis.COLOR_MODEL) or analysis.COLOR_MODEL), mt(cues._model_file()), mt(collection.NATIVE_DB))
    if _new_cache["key"] != key:
        _nml, tk_colours, _n = colors.read_traktor_colors(str(nml))
        src = None if lib[0] == "rekordbox" else str(nml)  # a path given is always Traktor's; None = the chosen app's
        _new_cache.update(key=key, data=(colors.new_labels(tk_colours), cues.new_labels(cues.grids(src))))
    return _new_cache["data"]


def _skip_log(e: BaseException) -> None:
    """Why the new-labels count was skipped, except for a loaded tempo view: an expected state the page shows."""
    if "BPM view is loaded" not in str(e):
        log(f"New-labels count skipped: {e}")


def to_learn() -> dict:
    """What retraining your colour and cue models would learn that they haven't (the Colours and Tracks tabs offer it):
    {colours, cues}, each {added, changed, removed}, or None (no Traktor, a starter or an older model, a tempo view loaded)."""
    try:
        return dict(zip(("colours", "cues"), _new_labels(Path(library.find_collection(None)))))
    except (SystemExit, OSError, ValueError) as e:
        _skip_log(e)
        return {"colours": None, "cues": None}


def _changed(path: str, size, mtime) -> bool:
    """A scanned file that's different on disk now (edited by another tagger, Traktor or a sync): `tag` skips it
    until it's scanned again. A file that's gone doesn't count."""
    try:
        st = os.stat(path)
    except OSError:
        return False
    return (st.st_size, int(st.st_mtime)) != (size, mtime)


_rb_cache: dict = {"key": None, "data": None}


def dj_app_status() -> dict:
    """The Setup tab's DJ app (Traktor or Rekordbox) and, for Rekordbox, its database: found, chosen, track counts."""
    from . import library, rekordbox

    out: dict = {"app": library.app(), "name": library.app_name(), "apps": library.APPS}
    try:  # the other DJ app's library, for the sync's "from the other app" steps
        from . import traktor

        (traktor if out["app"] == "rekordbox" else rekordbox).find_collection(None)
        out["other_found"] = True
    except (SystemExit, OSError, ValueError, ImportError):
        out["other_found"] = False
    if out["app"] != "rekordbox":
        return out
    chosen = rekordbox.chosen_database()
    rb: dict = {"chosen": str(chosen) if chosen else None}
    try:
        path = rekordbox.find_collection(None)
        wal = path.with_name(path.name + "-wal")  # Rekordbox's changes can sit in the WAL before master.db changes
        key = (str(path), path.stat().st_mtime, wal.stat().st_mtime if wal.exists() else None)
        if _rb_cache["key"] != key:
            from . import cues

            _, files, missing = rekordbox.collection_tracks(str(path))
            data = {"tracks": len(files), "missing": missing}
            try:  # counted as the Traktor side counts them; a failed count only hides the colour/cue steps' numbers
                each = cues._one_path_each(cues.grids())
                data.update(coloured=rekordbox.colors(str(path))[2],
                            cued=sum(sum(c["type"] == "cue" for c in d["cues"]) >= cues.MIN_CUES for _p, d in each))
            except Exception as e:
                log(f"Rekordbox colour/cue counts skipped: {e}")
            _rb_cache.update(key=key, data=data)
        rb.update(database=str(path), **_rb_cache["data"])
    except SystemExit as e:
        rb.update(database=None, why=str(e.code or e))
    except Exception as e:  # pyrekordbox/SQLAlchemy errors (a damaged or not-really-master.db file) too: never break Setup
        rb.update(database=None, why=f"Couldn't read Rekordbox's database: {e}")
    out["rekordbox"] = rb
    return out


def _sync_undoable(copy: bool = False) -> bool:
    """A sync (or copy) of the chosen DJ app's library is there to undo (sync.py's record of its backups)."""
    from . import sync
    from .traktor import _NO

    file = HOME / (sync.COPY_LAST if copy else sync.LAST)
    if (rs := _rs("sync_undoable", str(file), library.app())) is not _NO:
        return rs
    try:
        rec = json.loads(file.read_text())
    except (OSError, ValueError):
        return False
    return isinstance(rec, dict) and rec.get("app") == library.app()  # a list there raised AttributeError before 13-5


def _latest_backup(folder: Path) -> str | None:
    """The newest Traktor backup's name next to collection.nml."""
    from .traktor import _NO

    skip = (".restored", traktor.WRITTEN_SUFFIX)
    if (rs := _rs("latest_backup", str(folder), traktor.BACKUP_PREFIX, list(skip))) is not _NO:
        return rs
    backups = [b for b in sorted(folder.glob(traktor.BACKUP_PREFIX + "*")) if not b.name.endswith(skip)]
    return backups[-1].name if backups else None


def _float(s: str) -> float | None:
    try:
        return float(s)
    except ValueError:
        return None


def _tempo_views() -> list[float]:
    """The tempo views' BPMs: each at-<BPM> folder with a collection.db. A name float() can't read ("at-1.2.3")
    is left out: it raised ValueError and broke the Setup tab before 13-5."""
    from .traktor import _NO

    if (rs := _rs("tempo_views", str(HOME))) is not _NO:
        return rs
    return [x for d in sorted(HOME.glob("at-*")) if (d / "collection.db").exists()
            and re.fullmatch(r"at-[\d.]+", d.name) and (x := _float(d.name[3:])) is not None]


def _scan_counts(con) -> tuple:
    """collection.db's (scanned paths, changed since their scan, with hype, with an error that isn't a tag error,
    with a colour, files with original tags)."""
    from .traktor import _NO

    if (rs := _rs("scan_counts", con)) is not _NO:
        return (set(rs[0]), *rs[1:])
    scanned, hyped, errors, tagged, predicted, changed = set(), 0, 0, 0, 0, 0
    have = {r[1] for r in con.execute("PRAGMA table_info(tracks)")}
    if "path" in have:
        rows = con.execute("SELECT path, size, mtime FROM tracks").fetchall()
        scanned = {r[0] for r in rows}
        changed = sum(_changed(*r) for r in rows)
        hyped = con.execute("SELECT COUNT(*) FROM tracks WHERE hype IS NOT NULL").fetchone()[0]
        errors = con.execute("SELECT COUNT(*) FROM tracks WHERE error IS NOT NULL AND error NOT LIKE 'tags:%'").fetchone()[0]
        predicted = con.execute("SELECT COUNT(*) FROM tracks WHERE color IS NOT NULL").fetchone()[0]
    if con.execute("SELECT 1 FROM sqlite_master WHERE name='original_tags'").fetchone():
        tagged = con.execute("SELECT COUNT(*) FROM original_tags").fetchone()[0]
    return scanned, changed, hyped, errors, predicted, tagged


def setup_status(say=lambda part: None) -> dict:
    """Each step from a fresh install to everything in Traktor: done or not, and what it needs. `say` names the
    part being worked on, for the page's "Loading…" line."""
    import sqlite3

    from . import colors, cues, tempo

    st: dict = {"home": str(HOME), "busy": busy(), "brew": bool(BREW), "traktor_running": library.running_state() is True,
                "actions": {k: app_label(k, v[0]) for k, v in ACTIONS.items()}, "undo": UNDO,
                "sync_undo": _sync_undoable(), "copy_undo": _sync_undoable(copy=True)}
    st["models"] = {"ready": analysis.models_present(), "maest": analysis.maest_present(),
                    "folder": str(analysis.MODELS_DIR)}
    st["tools"] = {"ffmpeg": bool(_tool("ffmpeg")), "rubberband": bool(_tool("rubberband"))}
    st["mac"] = sys.platform == "darwin"
    st["install_hint"] = {t: analysis.install_hint(t) for t in st["tools"]}  # shown when there's no install button
    st["install"] = {t: _installer(t) for t in st["tools"]}
    real, steps = say, [0]

    def say(part: str) -> None:  # noqa: F811  (counts steps, so the joke below never covers a later one)
        steps[0] += 1
        real(part)
    say("reading Traktor's collection")
    try:
        nml = traktor.find_collection(None)
        st["traktor"] = {"collection": str(nml), **{k: v for k, v in _traktor_side(nml).items() if k != "files"}}
        newer = traktor.newer_collection()
        st["traktor"]["newer"] = str(newer) if newer else None
        st["traktor"]["version"] = traktor.collection_version(nml)
        tk_files = set(_traktor_side(nml)["files"])
    except SystemExit as e:
        why = str(e.code or e)
        if not traktor.chosen_collection() and not sys.platform.startswith("linux"):  # the page's own words, not --nml
            looked = ", ".join(str(d / "Native Instruments") for d in traktor.documents_dirs())
            why = f"Couldn't find it automatically (looked in {looked}). Choose it with Browse…, or paste its path."
        st["traktor"] = {"collection": None, "why": why}
        tk_files = set()
    except (OSError, ValueError) as e:
        st["traktor"] = {"collection": None, "why": f"Couldn't read Traktor's collection: {e}"}
        tk_files = set()
    chosen = traktor.chosen_collection()
    st["traktor"]["chosen"] = str(chosen) if chosen else None  # picked on this tab; None = found automatically
    say("looking for your DJ apps")
    st["dj_app"] = dj_app_status()
    scanned, hyped, errors, tagged, predicted, changed = set(), 0, 0, 0, 0, 0
    if collection.NATIVE_DB.exists():
        say("checking which tracks changed since their scan")
        with sqlite3.connect(collection.NATIVE_DB) as con:
            scanned, changed, hyped, errors, predicted, tagged = _scan_counts(con)
    app_files = tk_files
    rb_db = st["dj_app"].get("rekordbox", {}).get("database") if library.app() == "rekordbox" else None
    if rb_db:
        say("counting Rekordbox's tracks")
        try:
            app_files = _rekordbox_files(Path(rb_db))
        except Exception as e:  # e.g. master.db locked by a write: skip this poll's count
            log(f"Rekordbox track count skipped: {e}")
            app_files = set()
    st["scan"] = {"tracks": len(scanned), "errors": errors, "hype": hyped, "traktor_not_scanned": len(tk_files - scanned),
                  "app_not_scanned": len(app_files - scanned), "app_tracks": len(app_files),
                  "changed_since_scan": changed,
                  "traktor_tracks": len(tk_files)}
    stamp = lambda p: time.strftime("%Y-%m-%d %H:%M", time.localtime(p.stat().st_mtime)) if p.exists() else None  # noqa: E731
    st["colours"] = {"model": stamp(ml.saved(analysis.COLOR_MODEL) or analysis.COLOR_MODEL), "starter": ml.saved(analysis.STARTER_COLOR_MODEL) is not None,
                     "predicted": predicted, "switch": colors.mode_status()}
    st["cues"] = {"model": stamp(cues._model_file()), "starter": cues.has_starter(),
                  "approved": len(cues.plans()) if collection.NATIVE_DB.exists() else 0, "switch": cues.mode_status()}
    from . import mygenres

    say("your genre model")
    st["genres"] = mygenres.status()
    st["grids"] = {"checked": 0, "off": 0, "drift": 0, "approved": 0}
    lib = st["dj_app"].get("rekordbox", {}).get("database") if library.app() == "rekordbox" else st["traktor"].get("collection")
    if lib:  # the chosen DJ app's library (cues.grids and the label counts read that one)
        from . import cues, gridfix

        say("counting your new colours and cues")
        try:
            st["colours"]["new"], st["cues"]["new"] = _new_labels(Path(lib))
        except (SystemExit, OSError) as e:  # e.g. a tempo view is loaded: its colours aren't yours
            _skip_log(e)
        say("reticulating splines")  # a joke over the slowest real step: its true label takes over after 1.5 s
        joke = steps[0]  # (the page asks every 0.7 s); a step said by then keeps its own label
        threading.Timer(1.5, lambda: steps[0] == joke and real("checking the beat grids")).start()
        try:
            g = cues.grids()
            res = gridfix.results(g=g)
            st["grids"] = {"tracks": len(cues._one_path_each(g)), "checked": len(res),
                           "off": sum(r["state"] == "off" for r in res.values()),
                           "drift": sum(r["state"] == "drift" for r in res.values()),
                           "approved": len(gridfix.plans()) if collection.NATIVE_DB.exists() else 0}
        except Exception as e:  # also a master.db read while another job writes it: skip this poll, not the tab
            log(f"Beat grid check status skipped: {e}")
    say("finishing up")
    st["tags"] = {"tagged_files": tagged}
    backups = []
    if library.app() == "rekordbox":
        from . import rekordbox

        st["traktor_backup"] = rekordbox.latest_backup()
    elif st["traktor"].get("collection"):
        backups = [_latest_backup(Path(st["traktor"]["collection"]).parent)]
    if library.app() != "rekordbox":
        st["traktor_backup"] = backups[-1] if backups else None
    loaded = tempo.loaded()
    st["tempo"] = {"views": _tempo_views(),
                   "loaded": loaded["bpm"] if loaded else None,
                   "loaded_app": library.APPS.get(loaded.get("app", "traktor"), "Traktor") if loaded else None}
    from . import lexicon

    st["tempo"]["lexicon_loaded"] = bool(lexicon.loaded())
    return st


if __name__ == "__main__":
    # A job: the CLI with these arguments; its message on SystemExit goes to the page as one marked line.
    sys.argv = ["dj-track-analyzer", *sys.argv[1:]]
    child_signals()
    from .cli import main

    try:
        main()
    except SystemExit as e:
        if isinstance(e.code, str):
            print(ERROR_MARK + json.dumps(e.code), file=sys.stderr, flush=True)
            sys.exit(1)
        raise
    except KeyboardInterrupt:
        print(ERROR_MARK + json.dumps("Stopped."), file=sys.stderr, flush=True)
        sys.exit(130)
