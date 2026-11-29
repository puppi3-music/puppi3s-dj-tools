"""The "Hype NN" part of a track's comment, the same in every DJ app (Traktor, Rekordbox, Lexicon)."""
from __future__ import annotations

import re
import sys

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


HYPE_RE = re.compile(r"\s*(?:·\s*)?Hype \d{2}\s*$")


def with_hype(comment: str | None, hype: int | None) -> str:
    """The comment with its 'Hype NN' part replaced (or removed when hype is None); other text is kept."""
    if (rs := _rs("comments_with_hype", comment, hype)) is not _NO:
        return rs
    rest = HYPE_RE.sub("", comment or "").strip()
    if hype is None:
        return rest
    return f"{rest} · Hype {hype:02d}" if rest else f"Hype {hype:02d}"
