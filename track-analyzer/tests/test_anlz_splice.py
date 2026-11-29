"""The ANLZ grid splice (rekordbox._anlz_files, crates/library's anlz.rs): only PQTZ and PQT2 change, every other byte
is kept. pyrekordbox's build unmasked a garbled PSSI (an exported .EXT) and failed on a header past 28 bytes."""
import contextlib
import struct

import pytest

from dj_track_analyzer import rekordbox as rb
from dj_track_analyzer.traktor import python_only


def _sec(tag: bytes, body: bytes) -> bytes:
    return tag + struct.pack(">II", 12, 12 + len(body)) + body


def _file(*secs: bytes, header: int = 28) -> bytes:
    body = b"".join(secs)
    return b"PMAI" + struct.pack(">II", header, header + len(body)) + bytes(range(1, header - 11)) + body


def _pqtz(*beats) -> bytes:
    return b"PQTZ" + struct.pack(">IIIII", 24, 24 + 8 * len(beats), 0, 0x80000, len(beats)) + b"".join(
        struct.pack(">HHI", *b) for b in beats)


# a PSSI as an export leaves it: bytes after 18 XOR-masked, so its mood reads as 0x5a5a (pyrekordbox unmasks it)
PSSI = _sec(b"PSSI", struct.pack(">IHHH", 24, 1, 3, 0x5A5A) + b"\x77" * 12)


@pytest.mark.parametrize("python", [False, True])
def test_splice_keeps_everything_else(tmp_path, python):
    dat, ext = tmp_path / "ANLZ0000.DAT", tmp_path / "ANLZ0000.EXT"
    dat.write_bytes(_file(_sec(b"PPTH", b"path"), _pqtz((1, 12000, 5)), _sec(b"PWAV", b"wave")))
    ext.write_bytes(_file(_sec(b"PWV3", b"w3"), _sec(b"PQT2", b"grid2"), PSSI))
    with python_only() if python else contextlib.nullcontext():
        assert rb._anlz_beats(dat) == [(1, 12000, 5)]
        out = dict(rb._anlz_files(dat, [(1, 12600, 0), (2, 12600, 476)]))
    assert out[dat] == _file(_sec(b"PPTH", b"path"), _pqtz((1, 12600, 0), (2, 12600, 476)), _sec(b"PWAV", b"wave"))
    assert out[ext] == _file(_sec(b"PWV3", b"w3"), PSSI)  # the PSSI still masked, byte for byte


@pytest.mark.parametrize("python", [False, True])
def test_unreadable_anlz_is_not_analysed(tmp_path, python):
    dat = tmp_path / "ANLZ0000.DAT"
    dat.write_bytes(_file(_pqtz((1, 12000, 5)), header=32))  # a header pyrekordbox's build would cut short
    with python_only() if python else contextlib.nullcontext():
        assert rb._anlz_beats(dat) is None
        with pytest.raises(ValueError):
            rb._anlz_files(dat, [(1, 12000, 0)])
        with pytest.raises(ValueError):
            rb._anlz_files(_good(tmp_path), [(1, 12000, -1)])


def _good(tmp_path):
    p = tmp_path / "g" / "ANLZ0000.DAT"
    p.parent.mkdir()
    p.write_bytes(_file(_pqtz((1, 12000, 5))))
    return p

