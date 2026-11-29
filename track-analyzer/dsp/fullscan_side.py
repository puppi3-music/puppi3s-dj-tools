"""One side of the full-scan gate (dsp/check_fullscan.py), in its own process: TRACK_ANALYZER_HOME is this side's
copy, set before the import, so the scan's spawned workers use the same copies. Usage:
    fullscan_side.py <home> <rs|py> <workers> <out.pickle> <root>...
"""
from __future__ import annotations

import contextlib
import pickle
import sys
from pathlib import Path


def py_scan_one(job):
    """The Python side's worker: the analysis too on Python's own code."""
    from dj_track_analyzer import collection, traktor

    with traktor.python_only():
        return collection._scan_one(job)  # a worker's own module: not patched there


def main() -> None:
    home, side, workers, out, roots = sys.argv[1], sys.argv[2], int(sys.argv[3]), Path(sys.argv[4]), sys.argv[5:]
    assert str(Path(home).resolve()) == str(Path(__import__("os").environ["TRACK_ANALYZER_HOME"]).resolve())
    from dj_track_analyzer import analysis, collection, traktor

    sys.path.insert(0, str(Path(__file__).parent))
    from check_colledit import _dump, _mask

    logs: list = []
    collection.log = analysis.log = lambda m, *a, **k: (logs.append(str(m)), print(f"[{side}] {m}", flush=True))
    ran: set = set()
    orig = analysis._rust

    def spy(name, python=False):
        f = orig(name, python)
        if f is not None and not python and name in ("collection_scan", "analyze_core"):
            ran.add(name)
        return f
    analysis._rust = spy
    with contextlib.ExitStack() as st:
        if side == "py":
            st.enter_context(traktor.python_only())
            import fullscan_side

            collection._scan_one = fullscan_side.py_scan_one
        try:
            res = ("ok", collection.scan(roots, workers=workers, rescan=True, csv_out=Path(home) / "out.csv"))
        except BaseException as e:  # noqa: BLE001 - compared
            res = (type(e).__name__, str(e))
    if res[0] == "ok" and isinstance(res[1], dict) and "this_run" in res[1]:
        res[1]["this_run"]["minutes"] = "<m>"
    analysis._rust = orig
    csv = Path(home) / "out.csv"
    if side == "rs" and __import__("os").environ.get("FULLSCAN_PLANT"):
        import sqlite3

        con = sqlite3.connect(Path(home) / "collection.db")
        con.execute("DELETE FROM tracks WHERE rowid = (SELECT max(rowid) FROM tracks)")
        con.commit()
        con.close()
    pickle.dump({"answer": _mask(res), "logs": logs, "db": _dump(Path(home) / "collection.db"),
                 "csv": csv.read_bytes() if csv.exists() else None,
                 "ran": sorted(ran)}, out.open("wb"))


if __name__ == "__main__":
    main()
