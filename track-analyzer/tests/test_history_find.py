"""find_history: Traktor names a history file when it closes, so a set's file can carry a later day."""
from datetime import datetime

from dj_track_analyzer import tracklist, traktor


def _history(folder, name, date, seconds):
    d = date.year << 16 | date.month << 8 | date.day
    entries = "".join(
        f'<ENTRY><PRIMARYKEY KEY="t{i}"/><EXTENDEDDATA STARTDATE="{d}" STARTTIME="{t}" DURATION="300" DECK="{i % 2}"/></ENTRY>'
        for i, t in enumerate(seconds))
    (folder / name).write_text(f'<NML><COLLECTION></COLLECTION><PLAYLISTS><NODE>{entries}</NODE></PLAYLISTS></NML>')


def _folder(tmp_path, monkeypatch):
    hist = tmp_path / "Documents" / "Native Instruments" / "Traktor 4.5.0" / "History"
    hist.mkdir(parents=True)
    monkeypatch.setattr(traktor, "documents_dirs", lambda: [tmp_path / "Documents"])
    return hist


def test_file_closed_after_midnight(tmp_path, monkeypatch):
    hist = _folder(tmp_path, monkeypatch)
    set_day = datetime(2026, 11, 7)
    _history(hist, "history_2026y11m07d_01h24m26s.nml", datetime(2026, 11, 6), [82380, 84000])  # the night before
    _history(hist, "history_2026y11m08d_00h11m26s.nml", set_day, [71100, 71400, 72000, 73000])  # 19:45 on
    found = tracklist.find_history(datetime(2026, 11, 7, 19, 44, 59), 3884)
    assert found and found.name == "history_2026y11m08d_00h11m26s.nml"


def test_file_closed_days_later(tmp_path, monkeypatch):
    hist = _folder(tmp_path, monkeypatch)
    _history(hist, "history_2026y11m10d_09h00m00s.nml", datetime(2026, 11, 7), [71100, 72000])
    assert tracklist.find_history(datetime(2026, 11, 7, 19, 44, 59), 3600).name.startswith("history_2026y11m10d")


def test_no_overlap_no_file(tmp_path, monkeypatch):
    hist = _folder(tmp_path, monkeypatch)
    _history(hist, "history_2026y11m08d_00h11m26s.nml", datetime(2026, 11, 7), [3600])  # 1:00, long before the set
    assert tracklist.find_history(datetime(2026, 11, 7, 19, 44, 59), 3600) is None


def _odd(folder, name):
    """A history file with one good play and plays whose date, time, length or deck Python can't read."""
    d = 2026 << 16 | 11 << 8 | 7
    bad = [f'STARTDATE="x" STARTTIME="71100"', f'STARTDATE="{d}" STARTTIME="x"', f'STARTDATE="{d}" STARTTIME="71100" DURATION="x"',
           f'STARTDATE="{d}" STARTTIME="71100" DURATION="inf"', f'STARTDATE="{d}" STARTTIME="71100" DURATION="nan"',
           f'STARTDATE="{d}" STARTTIME="71100" DECK="x"', f'STARTDATE="{9999 << 16 | 12 << 8 | 31}" STARTTIME="999999"']
    entries = "".join(f'<ENTRY><PRIMARYKEY KEY="b{i}"/><EXTENDEDDATA {a}/></ENTRY>' for i, a in enumerate(bad))
    entries += f'<ENTRY><PRIMARYKEY KEY="k"/><EXTENDEDDATA STARTDATE="{d}" STARTTIME="71400" DURATION="300" DECK="1"/></ENTRY>'
    coll = '<ENTRY><LOCATION VOLUME="V" DIR="/:a/:" FILE="k"/><TEMPO BPM="abc"/></ENTRY>'
    (folder / name).write_text(f'<NML><COLLECTION>{coll}</COLLECTION><PLAYLISTS><NODE>{entries}</NODE></PLAYLISTS></NML>')


import pytest  # noqa: E402


@pytest.mark.parametrize("python", [False, True])
def test_unreadable_attributes_skip_the_play(tmp_path, monkeypatch, python):
    """docs/notes/bugs.md: float(DURATION) / int(DECK) / float(BPM) outside the try stopped the whole read."""
    hist = _folder(tmp_path, monkeypatch)
    _odd(hist, "history_2026y11m08d_00h11m26s.nml")
    plays = tracklist.read_history(hist / "history_2026y11m08d_00h11m26s.nml", python)
    assert [(p["start"], p["deck"]) for p in plays] == [(datetime(2026, 11, 7, 19, 50), "B")]
    found = tracklist.find_history(datetime(2026, 11, 7, 19, 44, 59), 3600, python)
    assert found and found.name == "history_2026y11m08d_00h11m26s.nml"


@pytest.mark.parametrize("python", [False, True])
def test_impossible_dates_and_broken_files_pass(tmp_path, monkeypatch, python):
    hist = _folder(tmp_path, monkeypatch)
    _history(hist, "history_2026y02m30d_00h00m00s.nml", datetime(2026, 11, 7), [71100])  # no 30 February
    (hist / "history_2026y11m07d_23h00m00s.nml").write_text("<NML><COLLECTION>")
    (hist / "history_2026y11m09d_23h00m00s.nml").mkdir()
    _history(hist, "history_2026y11m10d_09h00m00s.nml", datetime(2026, 11, 7), [71100])
    assert tracklist.find_history(datetime(2026, 11, 7, 19, 44, 59), 3600, python).name.startswith("history_2026y11m10d")
    assert tracklist.recording_start("Recording_2026-13-01_10h00m00s.wav", python) is None
    assert tracklist.recording_start("Recording_2026-11-07_19h44m59s.wav", python) == datetime(2026, 11, 7, 19, 44, 59)
