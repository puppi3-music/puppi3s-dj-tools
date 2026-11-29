"""Library warnings (numpy, librosa, torch, ...) go to logs/warnings.log instead of the console window.

Each distinct warning is written once per process. Setting PYTHONWARNINGS (or python -W) keeps Python's own
behaviour, so a developer can still see them in the terminal: PYTHONWARNINGS=default.
"""
from __future__ import annotations

import os
import sys
import time
import warnings
from pathlib import Path

_NO = object()

def _rs(name: str, *args):
    """crates/library's version (docs/RUST.md stage 13-7), or _NO inside traktor.python_only(), on Windows, without
    the Rust module or one built before 13-7, or where Rust leaves it to Python. No package imports here: this
    module is loaded before (or without) the rest of the package."""
    tk = sys.modules.get("dj_track_analyzer.traktor")
    if sys.platform == "win32" or (tk is not None and tk._python_only.get()):
        return _NO
    try:
        import track_analyzer_dsp
    except ImportError:
        return _NO
    f = getattr(track_analyzer_dsp, name, None)
    if f is None:
        return _NO
    try:
        return f(*args)
    except (NotImplementedError, UnicodeEncodeError):  # a lone surrogate can't cross into Rust: Python's code
        return _NO


LOG = Path(__file__).resolve().parents[2] / "logs" / "warnings.log"


def route_warnings(path: Path | None = None) -> bool:
    """Send warnings to `path` (default logs/warnings.log). False when the user chose their own warning settings."""
    route = _rs("warnings_route", bool(sys.warnoptions), os.environ.get("PYTHONWARNINGS"))
    if route is _NO:
        route = not (sys.warnoptions or os.environ.get("PYTHONWARNINGS"))
    if not route:
        return False
    target = path or LOG
    warnings.simplefilter("once")

    def show(message, category, filename, lineno, file=None, line=None):
        text = warnings.formatwarning(message, category, filename, lineno, line)
        stamp = f"{time.strftime('%Y-%m-%d %H:%M:%S')} [pid {os.getpid()}] {text}"
        if _rs("warnings_append", target, stamp) is not _NO:
            return
        _append(target, stamp)

    warnings.showwarning = show
    return True


def _append(target: Path, stamp: str) -> None:
    """Python's side of warnings_append."""
    try:
        target.parent.mkdir(parents=True, exist_ok=True)
        with open(target, "a", encoding="utf-8", errors="backslashreplace") as f:  # a lone surrogate: escaped
            f.write(stamp)
    except OSError:
        pass  # a read-only or missing logs folder must never break a run
