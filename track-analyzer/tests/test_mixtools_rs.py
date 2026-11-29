"""Stage 12a-2a (docs/RUST.md): mixreport / clips / clipdesc / standalone's pure parts, Rust (mixtools.rs) and
python=True alike."""
import numpy as np
import pytest

from dj_track_analyzer import clipdesc as cd, clips as cl, mixreport as mr, standalone as sa

MIX = {"_saved": "s", "file": "/x/Rec.wav", "duration": "6:00",
       "timeline": [{"start": "0:00", "end": "3:00", "lufs": -10.0, "mood": {"happy": 0.25}},
                    {"start": "3:00", "end": "6:00", "lufs": -8.0, "mood": {"happy": 0.75}}],
       "tracklist": {"key_model": "cnn", "transitions": {"same key": 2, "clash": 1},
                     "keylock": {"verdict": "on", "blend_lag_seconds": 30},
                     "tracks": [{"n": 1, "start": "0:00", "heard_mood": {"happy": 0.5}, "own_mood": {"happy": 0.25},
                                 "view_mood": {"happy": 0.75}, "genre": "Techno", "view_genre": "Techno",
                                 "library_genre": "House"}]}}


@pytest.mark.parametrize("python", [False, True])
def test_report_parts(python):
    assert mr.arc([MIX], python=python)["parts"][0] == {"part": 2, "mixes": 1, "mood": {"happy": 0.25}, "lufs": -10.0}
    v = mr.view([MIX], python=python)
    assert v["moods"]["happy"]["view_error"] == 0.25 and v["genre"] == {"tracks": 1, "same_as_view": 1, "same_as_own": 0}
    assert mr._secs("1:02:03.5", python=python) == 3723.5


@pytest.mark.parametrize("python", [False, True])
def test_clips(python):
    clips = [{"n": 1, "start": 0.0, "end": 40.0, "rank": 1, "movement": 0.1},
             {"n": 2, "start": 60.0, "end": 100.0, "rank": 2, "movement": 0.9}]
    assert cl.parse_pick("2", clips, python=python) is clips[1]
    assert cl.parse_pick("7:35-8:15", clips, python=python)["start"] == 455.0
    with pytest.raises(SystemExit):
        cl.parse_pick("8:15-7:35", clips, python=python)
    cl.rank_with_movement(clips, python=python)
    assert [(c["move_rank"], c["overall"]) for c in clips] == [(2, 1), (1, 2)]
    assert cl._stamp(4055, python=python) == "1h07m35s"
    with pytest.raises(SystemExit, match="starts after the video ends"):
        cl._check_fits(clips, 30.0, python=python)


@pytest.mark.parametrize("python", [False, True])
def test_clipdesc(python):
    assert cd.parse_at([" 2 = 41:20 "], python=python) == {2: 2480.0}
    x = np.array([-10, np.nan, -20, -30], dtype=np.float32)
    assert cd.per_second(x, 0.5, python=python).tolist() == [-40.0, -25.0]
    assert cd.confident({"at": 3, "score": 0.65, "next": 0.5}, python=python)
    assert cd.line({"n": 1, "file": "a.mp4", "start": "1:00", "end": "1:40", "rise_lu": 2.0, "lufs": -9.5},
                   python=python) == "Clip 1 (a.mp4): 1:00-1:40 (mix time; no video offset)  -9.5 LUFS, rises +2.0 LU"


@pytest.mark.parametrize("python", [False, True])
def test_standalone(python):
    assert sa._plain("Desire (Deviu, MARTMAD Remix)", python=python) == "Desire"
    assert sa._plain("(x)", python=python) == "(x)"
    assert sa.clock(3725.4, python=python) == "1:02:05"
    assert sa._longest([True, False, True, False, False, True], 1, python=python) == (0, 3)
    assert sa._date({"recording_start": "2026-11-03 21:04:37"}, python=python) == "3 Nov 2026"
    p = sa.piece({"n": 2, "artist": "B", "title": "Two (Mix)"}, {"n": 1, "artist": "A", "title": "One",
                 "transition": "one step"}, {"bars": 64, "from": "1:00", "to": "3:00"}, {}, python=python)
    assert p["title"] == "A vs B – One x Two (Live Mashup)" and p["why"].endswith("; keys: one step")
