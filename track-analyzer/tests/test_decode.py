"""The Rust decoder (crates/audio, docs/RUST.md stage 1) against PyAV, bit for bit, on short files in every format
and layout `_av_decode` treats differently, encoded here with PyAV, and on a made-up stem file. Skipped when the
installed track_analyzer_dsp was built without it (the release wheels; scripts/dsp-ffmpeg-mac.sh builds it)."""

from fractions import Fraction
from pathlib import Path

import numpy as np
import pytest

from dj_track_analyzer import analysis as a, standalone

pytestmark = pytest.mark.skipif(not hasattr(a.dsp(), "decode_audio"), reason="track_analyzer_dsp has no Rust decoder")

# (file name, container format, codec, sample format, rate, layout)
FORMATS = [
    ("s16.wav", "wav", "pcm_s16le", "s16", 44100, "stereo"),
    ("s32.wav", "wav", "pcm_s32le", "s32", 48000, "stereo"),
    ("f32.wav", "wav", "pcm_f32le", "flt", 44100, "stereo"),
    ("f64.wav", "wav", "pcm_f64le", "dbl", 44100, "stereo"),
    ("u8.wav", "wav", "pcm_u8", "u8", 22050, "stereo"),
    ("mono.wav", "wav", "pcm_s16le", "s16", 8000, "mono"),
    ("5.1.wav", "wav", "pcm_s16le", "s16", 48000, "5.1"),
    ("s64.w64", "w64", "pcm_s64le", "s64", 44100, "stereo"),
    ("s16.flac", "flac", "flac", "s16", 44100, "stereo"),
    ("s24.flac", "flac", "flac", "s32", 96000, "stereo"),
    ("alac.m4a", "ipod", "alac", "s16p", 44100, "stereo"),
    ("s16.aiff", "aiff", "pcm_s16be", "s16", 44100, "stereo"),
    ("320k.mp3", "mp3", "libmp3lame", "fltp", 44100, "stereo"),
    ("mono.mp3", "mp3", "libmp3lame", "fltp", 22050, "mono"),
    ("aac.m4a", "ipod", "aac", "fltp", 44100, "stereo"),
    ("opus.ogg", "ogg", "libopus", "s16", 48000, "stereo"),
    ("vorbis.ogg", "ogg", "vorbis", "fltp", 44100, "stereo"),
]


def _signal(n: int, ch: int, seed: int = 1) -> np.ndarray:
    rng = np.random.default_rng(seed)
    t = np.arange(n) / 44100
    x = 0.25 * rng.standard_normal((ch, n)) + 0.6 * np.sin(2 * np.pi * 440 * t)
    x[:, n // 2: n // 2 + 300] *= 2.2  # peaks over full scale
    return x.astype(np.float32)


def _encode(path: Path, fmt: str, codec: str, sample_fmt: str, sr: int, layouts: list[str], seconds=3.0) -> None:
    """One audio stream per layout, the same kind of signal in each, encoded with PyAV."""
    av = a.pyav()
    with av.open(str(path), "w", format=fmt) as out:
        streams = [out.add_stream(codec, rate=sr, layout=lay) for lay in layouts]
        if codec == "vorbis":  # FFmpeg's own Vorbis encoder is marked experimental
            for s in streams:
                s.codec_context.options = {"strict": "experimental"}
        for s in streams:
            if sample_fmt in ("s16", "s32", "flt", "dbl", "u8", "s64", "s16p", "fltp"):
                try:
                    s.codec_context.format = sample_fmt
                except Exception:
                    pass
        n = int(sr * seconds)
        for k, (s, lay) in enumerate(zip(streams, layouts)):
            ch = av.AudioLayout(lay).nb_channels
            x = _signal(n, ch, seed=k + 1)
            fr = av.AudioFrame.from_ndarray(np.ascontiguousarray(x), format="fltp", layout=lay)
            fr.sample_rate = sr
            fr.pts = 0
            fr.time_base = Fraction(1, sr)
            conv = av.AudioResampler(format=s.codec_context.format.name, layout=lay, rate=sr,
                                     frame_size=s.codec_context.frame_size or 1024)
            for g in conv.resample(fr) + conv.resample(None):
                for pk in s.encode(g):
                    out.mux(pk)
            for pk in s.encode(None):
                out.mux(pk)


def _same(x, y) -> bool:
    return x.shape == y.shape and np.array_equal(x.view(np.uint32), y.view(np.uint32))


@pytest.mark.parametrize("name,fmt,codec,sample_fmt,sr,layout", FORMATS, ids=[f[0] for f in FORMATS])
def test_rust_decode_is_pyavs(tmp_path, name, fmt, codec, sample_fmt, sr, layout):
    p = tmp_path / name
    try:
        _encode(p, fmt, codec, sample_fmt, sr, [layout])
    except Exception as err:  # an encoder this PyAV build lacks
        pytest.skip(f"PyAV couldn't write {name}: {err}")
    x, sr1, nch1 = a.decode(p)
    y, sr2, nch2 = a._av_decode(a.pyav(), p)
    assert (sr1, nch1) == (sr2, nch2)
    assert len(x) > 0 and _same(x, y)
    assert x.flags.writeable


def test_damaged_mp3_skips_the_same_packets(tmp_path):
    p = tmp_path / "320k.mp3"
    _encode(p, "mp3", "libmp3lame", "fltp", 44100, ["stereo"], seconds=6)
    b = bytearray(p.read_bytes())
    rng = np.random.default_rng(3)
    for at in rng.integers(2000, len(b) - 500, 12):
        b[at: at + 300] = rng.integers(0, 256, 300, dtype=np.uint8).tobytes()
    p.write_bytes(bytes(b))
    x, *_ = a.decode(p)
    y, *_ = a._av_decode(a.pyav(), p)
    assert _same(x, y)


def test_missing_and_unreadable(tmp_path):
    with pytest.raises(FileNotFoundError):
        a.decode(tmp_path / "gone.flac")
    junk = tmp_path / "junk.mp3"
    junk.write_bytes(b"not audio at all" * 10)
    with pytest.raises(ValueError):
        a.decode(junk)


def test_rust_stems_are_pyavs(tmp_path):
    p = tmp_path / "x.stem.mp4"
    _encode(p, "mp4", "aac", "fltp", 44100, ["stereo"] * 5)
    mine = standalone.decode_stems(p)
    ref = standalone.av_decode_stems(a.pyav(), p)
    assert mine is not None and len(mine) == 4
    assert all(_same(x, y) and len(x) > 0 for x, y in zip(mine, ref))
    one = tmp_path / "plain.m4a"
    _encode(one, "ipod", "aac", "fltp", 48000, ["stereo"])
    assert standalone.decode_stems(one) is None and standalone.av_decode_stems(a.pyav(), one) is None
