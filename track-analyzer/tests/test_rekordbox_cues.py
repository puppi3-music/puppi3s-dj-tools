"""Cues and beat grids with Rekordbox chosen: cues.grids() reads djmdCue rows (and the ANLZ grid, stood in for
here), cues.apply writes approved plans as djmdCue rows with a backup and undo, grid fixing refuses."""
from __future__ import annotations

import os
from pathlib import Path

import pytest
from conftest import make_master_db

from dj_track_analyzer import cues, gridfix, library, rekordbox


@pytest.fixture
def rb(library_files, monkeypatch, tmp_path):
    if rekordbox.running_state():
        pytest.skip("Rekordbox is running on this computer (pyrekordbox won't commit)")
    monkeypatch.setattr(rekordbox, "running_state", lambda: False)
    monkeypatch.setattr(rekordbox, "BACKUPS", tmp_path / "rekordbox-backups")
    monkeypatch.setattr(rekordbox, "first_downbeat", lambda master, c: 0.5)  # no ANLZ files in the test library
    files = library_files
    db = make_master_db(tmp_path / "rekordbox", files, bpm=12000, cues=[
        {"ContentID": "1", "InMsec": 2500, "OutMsec": -1, "Kind": 1, "Comment": "Drop"},       # hot cue A
        {"ContentID": "1", "InMsec": 4500, "OutMsec": 6500, "Kind": 0, "Comment": "Loop"},     # memory loop
    ])
    rekordbox.choose_database(str(db))
    library.choose_app("rekordbox")
    with cues._plan_db() as con:  # approvals another test wrote would be restored here
        con.execute("DELETE FROM cue_written")
        con.execute("DELETE FROM cue_plan")
    with rekordbox.python_only():  # the ANLZ stand-in above is Python's: crates/library reads the real files
        yield {"db": db, "path": rekordbox.norm_path(str(files[0]))}
    library.choose_app("traktor")


@pytest.fixture
def library_files(library):
    return library["files"]


def test_grids_in_traktor_shape(rb):
    d = cues.grids()[rb["path"]]
    assert d["bpm"] == 120 and d["grid_ms"] == 500
    assert [(c["ms"], c["type"], c["hotcue"], c["bars"]) for c in d["cues"]] == [(2500, "cue", 0, None), (4500, "loop", -1, 1.0)]


def test_grids_merge_tracks_sharing_a_path(rb, tmp_path):
    """Two rows with one FolderPath (a duplicate in the collection): one entry, the cues of both. It used to keep
    only the later row's cues (docs/notes/bugs.md)."""
    f = rekordbox.norm_path(rb["path"])
    db = make_master_db(tmp_path / "dup", [Path(rb["path"])] * 2, bpm=12000, cues=[
        {"ContentID": "1", "InMsec": 2500, "OutMsec": -1, "Kind": 1, "Comment": "First"},
        {"ContentID": "2", "InMsec": 1500, "OutMsec": -1, "Kind": 2, "Comment": "Second"},
    ])
    d = rekordbox.grids(str(db))
    assert list(d) == [f]
    assert [(c["ms"], c["hotcue"], c["name"]) for c in d[f]["cues"]] == [(1500, 1, "Second"), (2500, 0, "First")]


def test_grids_kept_until_master_db_changes(rb, monkeypatch):
    calls = []
    real = rekordbox._grids
    monkeypatch.setattr(rekordbox, "_grids", lambda m, *a: calls.append(1) or real(m, *a))
    first = rekordbox.grids()
    first[rb["path"]]["bpm"] = 0  # callers get their own copy
    assert rekordbox.grids()[rb["path"]]["bpm"] == 120 and len(calls) <= 1
    n = len(calls)
    st = rb["db"].stat()
    os.utime(rb["db"], ns=(st.st_atime_ns, st.st_mtime_ns + 1_000_000_000))
    rekordbox.grids()
    assert len(calls) == n + 1


def test_mp3_times_move_one_frame():
    assert rekordbox.shift_ms("a.MP3", 44100) == pytest.approx(26.122, abs=1e-3)
    assert rekordbox.shift_ms("a.flac", 44100) == 0


def test_apply_adds_moves_and_undoes(rb):
    p, d = rb["path"], cues.grids()[rb["path"]]
    cues.set_plan(p, d["bpm"], d["grid_ms"], {
        "add": [{"ms": 8500, "name": "Break", "type": "cue"}],
        "move": [{"from_ms": 2500, "to_ms": 2500 + 2000, "hotcue": 0}]})
    before = rb["db"].read_bytes()
    dry = cues.apply(dry_run=True)
    assert dry["cues_added"] == 1 and dry["cues_moved"] == 1 and rb["db"].read_bytes() == before
    out = cues.apply()
    assert out["changed"] and out["backup"]
    got = sorted((q["in_ms"], q["kind"], q["name"]) for q in rekordbox.read()["cues"])
    assert got == [(4500, 0, "Loop"), (4500, 1, "Drop"), (8500, 2, "Break")]
    assert not cues.plans()
    rekordbox.undo()
    assert rb["db"].read_bytes() == before


def test_grid_fixing_needs_approvals(rb):
    """Grid fixes go into Rekordbox now (test_rekordbox_grids.py); with nothing approved there's nothing to do."""
    with pytest.raises(SystemExit, match="Nothing approved"):
        gridfix.apply(dry_run=True)


def test_setup_tab_traktor_side_with_rekordbox_chosen(rb, library):
    """The Setup tab counts Traktor's grids and labels from collection.nml even with Rekordbox chosen: a path
    given is Traktor's, never opened as master.db ("file is not a database")."""
    from dj_track_analyzer import jobs

    st = jobs.setup_status()
    assert "error" not in st.get("traktor", {}), st.get("traktor")
    assert isinstance(cues.grids(str(library["nml"])), dict)


def test_written_cues_come_back_after_deleted(rb):
    p, d = rb["path"], cues.grids()[rb["path"]]
    cues.set_plan(p, d["bpm"], d["grid_ms"], {"add": [{"ms": 8500, "name": "Break", "type": "cue"}]})
    cues.apply()
    assert not cues.plans()
    rekordbox.undo()  # stands in for deleting the cue in Rekordbox
    with pytest.raises(SystemExit, match="Nothing approved"):
        cues.apply(dry_run=True)
    out = cues.apply(restore=True)  # what a sync does
    assert out["cues_added"] == 1 and not out["skipped"] and "(restored)" in out["changes"][0]
    again = cues.apply(restore=True, dry_run=True)  # still there: nothing to do, nothing to report
    assert again["cues_added"] == 0 and not again["skipped"]


def test_copies_hot_cues_from_traktor_into_free_slots(rb, monkeypatch):
    real, p = cues.grids, rb["path"]
    tk = {p: {"bpm": 120, "grid_ms": 500, "cues": [
        {"ms": 2500, "type": "cue", "hotcue": 0, "bars": None, "name": "Taken"},   # slot A holds Drop in Rekordbox
        {"ms": 12500, "type": "cue", "hotcue": 2, "bars": None, "name": "Outro"},
        {"ms": 9000, "type": "cue", "hotcue": -1, "bars": None, "name": "Memory"}]}}  # not a hot cue: not copied
    monkeypatch.setattr(cues, "grids", lambda nml=None, ungridded=False: tk if nml else real(ungridded=ungridded))
    monkeypatch.setattr(cues.traktor, "find_collection", lambda nml=None: "collection.nml")
    with pytest.raises(SystemExit, match="in place"):  # without the option: nothing to copy
        cues.apply(dry_run=True, restore=True)
    out = cues.apply(restore=True, other=True)
    assert out["cues_added"] == 1 and not out["skipped"]
    got = sorted((q["in_ms"], q["name"]) for q in rekordbox.read()["cues"])
    assert (12500, "Outro") in got and all(n != "Taken" for _, n in got)
    with pytest.raises(SystemExit, match="in place"):  # already there
        cues.apply(restore=True, other=True, dry_run=True)


@pytest.mark.parametrize("python", [True, False])
def test_write_cues_steps_over_a_cue_with_no_time(rb, tmp_path, monkeypatch, python):
    """A djmdCue row with InMsec NULL on a planned track: write_cues used to raise (None + shift) while looking for
    the cue to move (docs/notes/bugs.md). Both sides: pyrekordbox, and crates/library's session."""
    db = make_master_db(tmp_path / "notime", [Path(rb["path"])], bpm=12000, cues=[
        {"ContentID": "1", "InMsec": None, "OutMsec": -1, "Kind": 1, "Comment": "no time"},
        {"ContentID": "1", "InMsec": 2500, "OutMsec": -1, "Kind": 1, "Comment": "Drop"},
    ])
    plan = ([{"hotcue": 0, "from_ms": 2500, "to_ms": 3000}], [], [], [])
    from dj_track_analyzer import traktor

    opened = []
    real_open = rekordbox.open_database
    monkeypatch.setattr(rekordbox, "open_database", lambda p: opened.append(p) or real_open(p))
    tok = traktor._python_only.set(python)
    try:
        out = rekordbox.write_cues([rekordbox.norm_path(rb["path"])], lambda p, d: plan, str(db))
    finally:
        traktor._python_only.reset(tok)
    assert out["changed"] and bool(opened) == python  # no quiet fallback to pyrekordbox on the Rust side
    got = sorted((q["in_ms"], q["name"]) for q in rekordbox.read(str(db), python=True)["cues"] if q["in_ms"] is not None)
    assert got == [(3000, "Drop")]
