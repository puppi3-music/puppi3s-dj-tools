"""Stage 10c: crates/library's plans.rs (trackfiles.plan / stats, sync._sorted_out / _listed / text) gives what the
Python gives, on the quirks it has to copy: str.casefold (ß, final sigma), NFD names, the size slack, two candidates."""
import unicodedata

from dj_track_analyzer import sync, trackfiles as tf

TRACKS = [{"path": p, "size": z} for p, z in (("/m/a/Straße.mp3", 10), ("/m/b/x.mp3", 5), ("/m/c/x.mp3", 6),
                                              ("/m/d/Σo.mp3", None), ("/m/e/y.mp3", 2000))]
MISSING = [("s", "STRASSE.mp3", 10), ("x", "X.MP3", None), ("x5", "x.mp3", 1030), ("sig", "σO.mp3", 3),
           ("y", unicodedata.normalize("NFD", "y.mp3"), 3000), ("n", "none.mp3", None)]


def test_plan_same_both_ways():
    for present in (set(), {"/m/a/Straße.mp3"}):
        rs, py = tf.plan(present, MISSING, TRACKS), tf.plan(present, MISSING, TRACKS, python=True)
        assert rs == py
        assert tf.stats(rs, str) == tf.stats(py, str, python=True)
    assert py["moves"] == {"x5": "/m/c/x.mp3", "sig": "/m/d/Σo.mp3", "y": "/m/e/y.mp3"} and py["ambiguous"] == ["X.MP3"]


def test_text_same_both_ways():
    d = {"app": "Rekordbox", "from": "Traktor", "dry_run": True, "undo": "u",
         "steps": {"tracks": {"skipped": "nothing"}, "genres": {"changed": 2}, "cues": {}}}
    assert sync.text(d) == sync.text(d, python=True)
    assert sync._listed({"folder": "F", "playlists": {"a": 2}})["changes"] == ["F / a: 2 tracks"]
