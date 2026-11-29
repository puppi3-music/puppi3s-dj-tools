"""Backups made within one second: a name undo freed is not taken again, and undo restores the newest ("-10" after
"-9"), so the next undo puts back the right file."""
from pathlib import Path

from dj_track_analyzer import traktor

STAMP = "20261128-120000"


def test_a_name_undo_freed_is_skipped(tmp_path, monkeypatch):
    nml = tmp_path / "collection.nml"
    nml.write_text("<NML/>", encoding="utf-8")
    p = traktor.BACKUP_PREFIX + STAMP
    (tmp_path / (p + ".restored")).write_text("a")
    (tmp_path / (p + "-2")).write_text("b")
    monkeypatch.setattr(traktor.time, "strftime", lambda *a: STAMP)
    with traktor.python_only():
        r = traktor._save(nml, "<NML/>", "<NML />", {}, dry_run=False, python=True)
    assert Path(r["backup"]).name == p + "-3"


def test_undo_orders_same_second_backups_by_number():
    names = [traktor.BACKUP_PREFIX + STAMP + s for s in ("-10", "", "-9", "-2")] + [traktor.BACKUP_PREFIX + "20261128-115959-3"]
    got = [b.name[len(traktor.BACKUP_PREFIX):] for b in sorted(map(Path, names), key=traktor._backup_order)]
    assert got == ["20261128-115959-3", STAMP, STAMP + "-2", STAMP + "-9", STAMP + "-10"]
