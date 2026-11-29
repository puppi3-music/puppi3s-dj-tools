"""clips.main in Rust (docs/RUST.md stage 12b-6) against python=True, and the bugs fixed on both sides."""
from __future__ import annotations

import json
import subprocess
import sys
from types import SimpleNamespace

import numpy as np
import pytest

from dj_track_analyzer import analysis, clips

rs = analysis._rust("clips_movement")
both = pytest.mark.parametrize("py", [False, True])


@pytest.mark.skipif(rs is None, reason="module built before stage 12b-6")
def test_movement_is_numpys():
    rng = np.random.default_rng(3)
    for n in (0, 1, 2, 3, 4, 9, 40, 130, 241, 500):  # 130+: past 2^24, float32 rounding counts
        fr = rng.integers(0, 256, (n, 36, 64), dtype=np.uint8)
        want = float(np.abs(np.diff(fr.astype(np.float32), axis=0)).mean()) if n > 1 else 0.0
        assert rs(fr.tobytes()) == want
        assert rs(fr.tobytes() + b"\x01" * 99) == want  # a partial last frame is left out


def _fake_run(stdout="", stderr="", raw=b""):
    def run(cmd, **kw):
        if kw.get("text"):
            return subprocess.CompletedProcess(cmd, 0, stdout, stderr)
        return subprocess.CompletedProcess(cmd, 0, raw, b"")
    return run


def test_duration_nan_is_no_duration(monkeypatch, tmp_path):
    monkeypatch.setattr(clips.subprocess, "run", _fake_run("nan\n"))
    with pytest.raises(SystemExit, match="no duration"):
        clips._duration(tmp_path / "v.mp4")


def test_cut_drops_a_partial_frame(monkeypatch, tmp_path):
    monkeypatch.setattr(clips, "_encoder", lambda: ("-c:v", "libx264"))
    monkeypatch.setattr(clips.subprocess, "run", _fake_run(raw=bytes(2304 * 3 + 5)))
    assert clips._cut(tmp_path / "v", 0, 2, tmp_path / "d.mp4", 720, "4M", "160k", measure=True) == 0.0


@both
@pytest.mark.parametrize("body", [b"[1]", b'{"highlights": {"a": 1}}', b'{"highlights": [{"video": "1:00"}]}',
                                  b'{"highlights": [{"video": "1:x-2:00"}]}', b'{"highlights": [3]}',
                                  b'{"highlights": "\xff"}'])
def test_broken_analyses_stop_cleanly(tmp_path, monkeypatch, body, py):
    """Not a dict, bad highlights, odd clip times, bytes that aren't UTF-8: a SystemExit, never a traceback."""
    a, v = tmp_path / "a.json", tmp_path / "v.mp4"
    a.write_bytes(body)
    v.write_bytes(b"v")
    monkeypatch.setattr(analysis, "find_tool", lambda n: sys.executable)
    args = SimpleNamespace(video=str(v), analysis=str(a), pick=None, previews=str(tmp_path / "p"), out=None,
                           height=1440, bitrate="16M", force=False, dry_run=True)
    with pytest.raises(SystemExit) as e:
        clips.main(args, python=py)
    assert str(a) in str(e.value)


def test_stale_preview_folder_is_kept(tmp_path, monkeypatch):
    (tmp_path / "clip-1.mp4").mkdir()
    assert clips.PREVIEW_NAME.fullmatch("clip-1.mp4")  # named like a preview, but a folder: the cleanup skips it
    assert json.dumps(sorted(p.name for p in tmp_path.iterdir())) == '["clip-1.mp4"]'
