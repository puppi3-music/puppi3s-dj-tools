"""`clips describe` in Rust (docs/RUST.md stage 12b-7) against python=True: the printed text, the --json report and
the saved analysis byte for byte, on a synthetic recording and clips cut from it with ffmpeg."""
from __future__ import annotations

import json
import shutil
import subprocess
from argparse import Namespace

import numpy as np
import pytest

from dj_track_analyzer import analysis as an
from dj_track_analyzer import clipdesc

pytestmark = [pytest.mark.skipif(not shutil.which("ffmpeg"), reason="needs ffmpeg"),
              pytest.mark.skipif(an._rust("clipdesc_main") is None, reason="module built before stage 12b-7")]


def _fake_analyze(path, timeline=True, **kw):
    n = len(path)
    return {"mood": {"party": 0.25 + n % 7 / 10, "aggressive": 0.5, "happy": 0.5, "sad": 0.1},
            "dj_genre": [{"genre": "Techno"}, {"genre": "Acid"}], "bpm": 128 + n % 3,
            **({"styles_error": "no MAEST"} if n % 2 else {})}


@pytest.fixture
def mix(tmp_path, monkeypatch):
    monkeypatch.setattr(an, "analyze_file", _fake_analyze)
    rng = np.random.default_rng(5)
    sr = 44100
    y = np.convolve(rng.standard_normal(150 * sr), np.hanning(15), "same") * 0.03
    y[: 60 * sr] *= 0.3
    rec = tmp_path / "mix.wav"
    subprocess.run(["ffmpeg", "-v", "error", "-f", "f64le", "-ar", str(sr), "-ac", "1", "-i", "pipe:0", "-ac", "2",
                    str(rec)], input=y.astype("<f8").tobytes(), check=True)
    other = tmp_path / "other.wav"
    z = np.convolve(np.random.default_rng(9).standard_normal(20 * sr), np.hanning(15), "same") * 0.03
    subprocess.run(["ffmpeg", "-v", "error", "-f", "f64le", "-ar", str(sr), "-ac", "1", "-i", "pipe:0", str(other)],
                   input=z.astype("<f8").tobytes(), check=True)
    clips = tmp_path / "clips"
    clips.mkdir()
    for name, src, cut in (("a clip é.mp4", rec, ["-ss", "62.5", "-t", "20", "-af", "volume=0.5"]),
                           ("b.mov", rec, ["-ss", "5", "-t", "12", "-af", "afade=t=in:d=2"]),
                           ("c.mp4", other, ["-t", "10"]), ("d.mp4", rec, ["-ss", "90", "-t", "0.6"])):
        subprocess.run(["ffmpeg", "-v", "error", "-i", str(src), *cut, "-c:a", "aac", str(clips / name)], check=True)
    (clips / ".hidden.mp4").write_bytes(b"")
    (clips / "notes.txt").write_text("x")
    analysis = tmp_path / "mix.json"
    analysis.write_text(json.dumps({
        "type": "dj_mix", "file": str(rec), "first_sound_seconds": 0.0, "name": "Ünïcode",
        "tracklist": {"tracks": [{"start": "0:10", "artist": "One", "title": "First"},
                                 {"start": "1:15", "artist": "Two", "title": "Second"}]},
        "highlights": [{"start": "1:00", "end": "1:40", "video": "1:05-1:45"}]}, ensure_ascii=False))
    return analysis, clips


def _run(capsys, analysis, python, **kw):
    before = analysis.read_bytes()
    args = Namespace(analysis=str(analysis), files=kw.get("files"), recording=None, offset=kw.get("offset"),
                     at=kw.get("at"), save=kw.get("save", False), json=kw.get("json", False))
    try:
        clipdesc.main(args, python=python)
        err = None
    except (SystemExit, ValueError) as e:
        err = (type(e).__name__, str(e))
    out = capsys.readouterr()
    saved = analysis.read_bytes()
    analysis.write_bytes(before)
    return out.out, out.err, err, saved


@pytest.mark.parametrize("kw", [{}, {"save": True}, {"json": True}, {"offset": "0:20", "at": ["2=1:30"]},
                                {"at": ["3=95", "3=100"], "save": True}, {"offset": "3"}])
def test_rust_and_python_agree(mix, capsys, monkeypatch, kw):
    analysis, clips = mix
    kw = {"files": [str(clips)], **kw}
    ran = []
    orig = an._rust

    def spy(name, python=False):
        f = orig(name, python)
        if name == "clipdesc_main" and f is not None:
            def g(*a):
                ran.append(1)
                return f(*a)
            return g
        return f

    monkeypatch.setattr(an, "_rust", spy)
    mine = _run(capsys, analysis, False, **kw)
    monkeypatch.setattr(an, "_rust", orig)
    ref = _run(capsys, analysis, True, **kw)
    assert ran and mine == ref
    assert "Clip 1 (a clip é.mp4)" in mine[0] + mine[3].decode() or kw.get("json")


def test_errors_agree(mix, capsys, tmp_path):
    analysis, clips = mix
    (tmp_path / "list.json").write_text("[1]")
    (tmp_path / "track.json").write_text('{"type": "track"}')
    (tmp_path / "gone.json").write_text('{"type": "dj_mix", "file": "/nowhere/x.wav"}')
    for a, files in ((analysis, [str(tmp_path / "nothing")]), 
                     
                     (tmp_path / "track.json", [str(clips)]), (tmp_path / "gone.json", [str(clips)])):
        assert _run(capsys, a, False, files=files) == _run(capsys, a, True, files=files)
    empty = tmp_path / "empty"
    empty.mkdir()
    assert _run(capsys, analysis, False, files=[str(empty)]) == _run(capsys, analysis, True, files=[str(empty)])
    with pytest.raises(AttributeError):  # not a dict: Rust leaves it to Python
        clipdesc.main(Namespace(analysis=str(tmp_path / "list.json"), files=[str(clips)], recording=None,
                                offset=None, at=None, save=False, json=False))


def test_clip_files_order(tmp_path):
    for n in ("B.MP4", "a.mkv", "c.webm", ".x.mp4", "d.wav", "Z.avi", "e."):
        (tmp_path / n).write_bytes(b"")
    (tmp_path / "old.mov").mkdir()  # a folder named like a video: not a clip (it used to be one)
    assert clipdesc.clip_files([str(tmp_path)]) == clipdesc.clip_files([str(tmp_path)], python=True)
    assert [p.name for p in clipdesc.clip_files([str(tmp_path)])] == ["B.MP4", "Z.avi", "a.mkv", "c.webm"]


def test_a_type_error_mid_run_is_not_run_twice(mix, capsys, monkeypatch):
    analysis, clips = mix

    def broken(path, timeline=True, **kw):
        raise TypeError("inside the analysis")

    monkeypatch.setattr(an, "analyze_file", broken)
    with pytest.raises(TypeError):
        clipdesc.main(Namespace(analysis=str(analysis), files=[str(clips)], recording=None, offset=None, at=None,
                                save=False, json=False))
    assert capsys.readouterr().err.count("reading the sound of") == 1


def test_a_clip_with_no_sound_is_a_message(mix, capsys, tmp_path):
    """A clip with no audio track ended in a traceback (ffmpeg's ValueError); now a message and exit 1, both sides
    (docs/notes/bugs.md)."""
    analysis, _ = mix
    mute = tmp_path / "mute"
    mute.mkdir()
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x36:r=10", "-t", "2", str(mute / "v.mp4")],
                   check=True)
    mine = _run(capsys, analysis, False, files=[str(mute)])
    assert mine == _run(capsys, analysis, True, files=[str(mute)])
    assert mine[2][0] == "SystemExit" and mine[2][1].startswith("clips describe: can't read the sound of v.mp4: ")
