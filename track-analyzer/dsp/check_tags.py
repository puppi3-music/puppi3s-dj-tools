"""check.py --steps tags: crates/tags against mutagen (docs/RUST.md stage 5).

Each file is copied twice into a temp folder, one copy per side. Both sides read it (collection.read_tags,
traktor.file_tags, analysis._audio_length, _open_tags + _get_tag), then make the same edits, each an open + set +
save as the app makes them: write_tags' genre/BPM/key, untag putting the originals back, names' artist/title set
and then removed. After every save the two copies must be identical byte for byte, and the reads the same (a
failure on one side must be a failure on the other). The files: what's given (the real library), plus synthetic
ones made here with ffmpeg and tagged by mutagen or by hand, for the corners real files don't reach.
"""

import shutil
import struct
import subprocess
import tempfile
import zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

KEYS = ("genre", "bpm", "initialkey", "artist", "title")
WRITE = {"genre": "Tech House; Minimal", "bpm": "128", "initialkey": "Am"}
NAMES = {"artist": "Ünïcødé Ärtist", "title": "東京 Night (Extended Mix)"}
TAG_EXTS = {".mp3", ".wav", ".flac", ".aiff", ".aif", ".m4a", ".ogg", ".opus", ".wma", ".mp4"}  # AUDIO_EXTS + stems
PLANTS = ("tag-byte", "tag-read")


def _register():
    from dj_track_analyzer import collection

    # mutagen's Easy classes learn "initialkey" in _open_tags; register it before any read, as crates/tags assumes
    from mutagen.easyid3 import EasyID3
    from mutagen.easymp4 import EasyMP4Tags

    if "initialkey" not in EasyID3.valid_keys:
        EasyID3.RegisterTextKey("initialkey", "TKEY")
        EasyMP4Tags.RegisterFreeformKey("initialkey", "initialkey")
    return collection


def _reads(p: Path, python: bool) -> dict:
    from dj_track_analyzer import analysis, gridfix, traktor

    collection = _register()
    out = {"read_tags": collection.read_tags(p, python=python), "file_tags": traktor.file_tags(str(p), python=python),
           "length": repr(analysis._audio_length(p, python=python))}
    try:  # gridfix's .stem.mp4 index (MP4 keys read without easy)
        out["stem"] = gridfix._stem_names(p, python)
    except Exception:
        out["stem"] = "error"
    try:
        f, mode = collection._open_tags(p, python=python)
        out["mode"] = mode
        out["get"] = {k: collection._get_tag(f, mode, k) for k in KEYS}
    except Exception:
        out["open"] = "error"
    return out


def _edit(p: Path, python: bool, values: dict) -> str:
    """One open + set + save, as write_tags/untag/names do. Returns "ok", "skipped k" or "error"."""
    collection = _register()
    try:
        f, mode = collection._open_tags(p, python=python)
        skipped = []
        for k, v in values.items():
            try:
                collection._set_tag(f, mode, k, v)
            except (KeyError, ValueError):
                skipped.append(k)
        f.save()
        return "ok" + "".join(f" -{k}" for k in skipped)
    except Exception:
        return "error"


def _first_diff(a: bytes, b: bytes) -> str:
    n = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return f"{len(a)} vs {len(b)} bytes, first difference at {n}"


def check_file(job) -> str | None:
    """None when both sides agree on everything, else the first difference."""
    path, plant = job
    src = Path(path)
    with tempfile.TemporaryDirectory(prefix="tags-check-") as tmp:
        a, b = Path(tmp) / "py" / src.name, Path(tmp) / "rs" / src.name
        for c in (a, b):
            c.parent.mkdir()
            shutil.copyfile(src, c)
        ra, rb = _reads(a, True), _reads(b, False)
        if plant == "tag-read":
            rb["length"] += "1"
        if ra != rb:
            k = next(k for k in ra.keys() | rb.keys() if ra.get(k) != rb.get(k))
            return f"read {k}: mutagen {ra.get(k)!r}, Rust {rb.get(k)!r}"
        orig = (ra.get("get") or {})
        steps = [("write", WRITE), ("untag", {k: orig.get(k) for k in WRITE}), ("names", NAMES),
                 ("names removed", {k: None for k in NAMES})]
        for i, (name, values) in enumerate(steps):
            ea, eb = _edit(a, True, values), _edit(b, False, values)
            if plant == "tag-byte" and i == 0 and b.stat().st_size:
                data = bytearray(b.read_bytes())
                data[len(data) // 2] ^= 1
                b.write_bytes(bytes(data))
            if ea != eb:
                return f"{name}: mutagen {ea}, Rust {eb}"
            da, db = a.read_bytes(), b.read_bytes()
            if da != db:
                return f"{name}: files differ ({_first_diff(da, db)})"
        ra, rb = _reads(a, True), _reads(b, False)
        if ra != rb:
            k = next(k for k in ra.keys() | rb.keys() if ra.get(k) != rb.get(k))
            return f"read after edits {k}: mutagen {ra.get(k)!r}, Rust {rb.get(k)!r}"
    return None


# ----------------------------------------------------------------------------------------------------------------
# Synthetic files
# ----------------------------------------------------------------------------------------------------------------

def _ffmpeg(out: Path, *opts: str, seconds: float = 2.0, rate: int = 44100, ch: int = 2) -> bool:
    made = subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                           f"sine=frequency=440:sample_rate={rate}:duration={seconds}", "-ac", str(ch), *opts, str(out)],
                          capture_output=True)
    return made.returncode == 0


def _syncsafe(n: int) -> bytes:
    return bytes([(n >> 21) & 0x7f, (n >> 14) & 0x7f, (n >> 7) & 0x7f, n & 0x7f])


def _frame(version: int, fid: bytes, data: bytes, flags: int = 0, plain_size: bool = False) -> bytes:
    if version == 2:
        return fid + struct.pack(">I", len(data))[1:] + data
    size = struct.pack(">I", len(data)) if version == 3 or plain_size else _syncsafe(len(data))
    return fid + size + struct.pack(">H", flags) + data


def _tag(version: int, frames: bytes, flags: int = 0, ext: bytes = b"", pad: int = 64) -> bytes:
    body = ext + frames + b"\0" * pad
    return b"ID3" + bytes([version, 0, flags]) + _syncsafe(len(body)) + body


def _unsynch(data: bytes) -> bytes:
    out = bytearray()
    for i, c in enumerate(data):
        out.append(c)
        if c == 0xff and (i + 1 == len(data) or data[i + 1] >= 0xe0 or data[i + 1] == 0):
            out.append(0)
    return bytes(out)


def _t(text: str, enc: int = 3) -> bytes:
    return bytes([enc]) + {0: text.encode("latin1"), 1: b"\xff\xfe" + text.encode("utf-16-le"),
                           2: text.encode("utf-16-be"), 3: text.encode("utf-8")}[enc]


def _rich_frames():
    """Every frame class mutagen writes, with values that exercise its specs."""
    from mutagen import id3 as M

    return [
        M.TIT2(encoding=3, text=["Title ü"]), M.TPE1(encoding=1, text=["A", "B"]), M.TALB(encoding=0, text="Album"),
        M.TCON(encoding=3, text=["(13)(RX)Pop", "Techno"]), M.TBPM(encoding=0, text="128"), M.TKEY(encoding=3, text="Am"),
        M.TDRC(encoding=3, text="2019-05-03 12:07"), M.TDOR(encoding=0, text="1999"), M.TRCK(encoding=0, text="3/12"),
        M.TPOS(encoding=2, text="1/2"), M.TXXX(encoding=3, desc="BARCODE", text="123"),
        M.TXXX(encoding=1, desc="x", text=["a", "b"]), M.COMM(encoding=3, lang="eng", desc="", text="Hype!"),
        M.COMM(encoding=0, lang="eng", desc="iTunNORM", text=" 0000"),
        M.APIC(encoding=3, mime="image/jpeg", type=3, desc="", data=b"\xff\xd8jpg" * 50),
        M.APIC(encoding=0, mime="image/png", type=4, desc="back", data=b"\x89PNG" * 20),
        M.USLT(encoding=1, lang="eng", desc="", text="lyrics"), M.POPM(email="a@b", rating=200, count=5),
        M.POPM(email="x", rating=1), M.PRIV(owner="WM/MediaClassPrimaryID", data=b"\x01\x02"),
        M.UFID(owner="http://musicbrainz.org", data=b"abc-123"), M.WXXX(encoding=0, desc="", url="http://x"),
        M.WOAR(url="http://a"), M.WCOM(url="http://c"), M.WOAF(url="http://f"),
        M.GEOB(encoding=0, mime="application/x", filename="f.bin", desc="g", data=b"\0\1"),
        M.TIPL(encoding=3, people=[["mix", "DJ"], ["producer", "P"]]), M.TMCL(encoding=1, people=[["guitar", "G"]]),
        M.RVA2(desc="track", channel=1, gain=-3.5, peak=0.8),
        M.EQU2(method=1, desc="e", adjustments=[(100.0, 1.5), (1000.0, -2.0)]), M.ETCO(format=1, events=[(3, 1000)]),
        M.SYLT(encoding=3, lang="eng", format=2, type=1, desc="s", text=[("la", 100), ("li", 200)]),
        M.MCDI(data=b"\x01\x02\x03"), M.PCNT(count=1000), M.SIGN(group=1, sig=b"sig"),
        M.LINK(frameid="TIT2", url="http://l", data=b"x"), M.AENC(owner="o", preview_start=1, preview_length=2, data=b"d"),
        M.ENCR(owner="e", method=0x81, data=b"q"), M.GRID(owner="g", group=0x82, data=b"z"),
        M.OWNE(encoding=0, price="USD9", date="20200101", seller="s"),
        M.COMR(encoding=0, price="USD1", valid_until="20300101", contact="c", format=1, seller="s", desc="d"),
        M.USER(encoding=0, lang="eng", text="terms"), M.RBUF(size=1000, info=1, offset=2),
        M.POSS(format=1, position=500), M.SEEK(offset=10), M.ASPI(S=0, L=100, N=3, b=8, Fi=[1, 2, 3]),
        M.MLLT(frames=1, bytes=2, milliseconds=3, bits_for_bytes=4, bits_for_milliseconds=4, data=b"\x12"),
        M.SYTC(format=1, data=b"\x00\x01"), M.RVRB(left=1, right=2), M.PCST(value=1), M.TCMP(encoding=0, text="1"),
        M.TLEN(encoding=0, text="300000"), M.TSSE(encoding=0, text="Lavf"), M.TMOO(encoding=3, text="happy"),
        M.CHAP(element_id="ch1", start_time=0, end_time=1000, sub_frames=[M.TIT2(encoding=3, text="Chapter 1")]),
        M.CTOC(element_id="toc", flags=3, child_element_ids=["ch1"], sub_frames=[M.TIT2(encoding=3, text="TOC")]),
    ]


def _hand_tags() -> dict[str, bytes]:
    """ID3 tags built byte by byte: what mutagen reads but doesn't write."""
    jpg = b"\xff\xd8\xff\xe0" + b"\x00\xff" * 40
    v22 = (_frame(2, b"TT2", _t("Old", 0)) + _frame(2, b"TP1", _t("Artist", 1)) + _frame(2, b"TCO", _t("(17)", 0))
           + _frame(2, b"PIC", b"\x00JPG\x03desc\x00" + jpg) + _frame(2, b"COM", b"\x00eng\x00comment")
           + _frame(2, b"TYE", _t("1999", 0)) + _frame(2, b"ULT", b"\x00eng\x00words") + _frame(2, b"CRM", b"o\x00d\x00x")
           + _frame(2, b"LNK", b"TT2http://l\x00") + _frame(2, b"XYZ", b"\x00?") + _frame(2, b"TT1", b""))
    v23 = (_frame(3, b"TIT2", _t("Plain", 0)) + _frame(3, b"TYER", _t("2001", 0)) + _frame(3, b"TDAT", _t("0503", 0))
           + _frame(3, b"TIME", _t("1207", 0)) + _frame(3, b"TORY", _t("1998", 0))
           + _frame(3, b"IPLS", b"\x00mix\x00DJ\x00") + _frame(3, b"RVAD", b"\x03\x10\x00\x10\x00\x20")
           + _frame(3, b"EQUA", b"\x10abc") + _frame(3, b"TRDA", _t("x", 0)) + _frame(3, b"TSIZ", _t("9", 0))
           + _frame(3, b"TCON", _t("13", 0)) + _frame(3, b"TPE1", _t("trail\0\0\0", 0)) + _frame(3, b"TT2\0", _t("v22 name", 0))
           + _frame(3, b"APIC", b"\x00JPG\x00\x03\x00" + jpg)
           + _frame(3, b"TALB", struct.pack(">I", 9) + zlib.compress(_t("zipped!!", 0)), flags=0x80)
           + _frame(3, b"TCOM", b"\x99" + _t("grouped", 0), flags=0x20) + _frame(3, b"TENC", b"secret", flags=0x40))
    def v24(plain=False):
        f = lambda *a, **k: _frame(4, *a, plain_size=plain, **k)
        return (f(b"TIT2", _t("A" * 200, 0)) + f(b"TPE1", b"\x01\xfe\xff" + "BE bom".encode("utf-16-be") + b"\0\0")
                + f(b"TPE2", b"\x01" + "no bom".encode("utf-16-le")) + f(b"TPE3", b"\x01\xff\xfeodd")
                + f(b"TPE4", b"\x02" + "be".encode("utf-16-be") + b"\0")
                + f(b"TCON", _t("((foo)", 0)) + f(b"TBPM", b"\x07128") + f(b"TKEY", b"\x03") + f(b"TMOO", b"")
                + f(b"TSRC", b"\x03bad \xff utf8") + f(b"TXXX", _t("d\0one")) + f(b"TXXX", _t("d\0two"))
                + f(b"TPUB", _t("p\0q\0")) + f(b"TPUB", _t("q\0r")) + f(b"PRIV", b"own\x00same") + f(b"PRIV", b"own\x00same")
                + f(b"APIC", b"\x00image/jpeg\x00\x03\x00" + jpg) + f(b"APIC", b"\x00image/jpeg\x00\x04\x00" + jpg[::-1])
                + f(b"APIC", b"\x00PNG\x00\x03pic\x00png") + f(b"XXXX", b"unknown frame") + f(b"abcd", b"lower")
                + f(b"TDRC", _t("2020/1/2 3:4:5")) + f(b"TDRL", _t("bad,2019-1")) + f(b"TYER", _t("1990", 0))
                + f(b"TOPE", struct.pack(">I", 11) + zlib.compress(_t("compressed")), flags=0x09)
                + f(b"TOLY", _unsynch(_t("\xff\xe0 unsynched", 0)), flags=0x03)
                + f(b"TOAL", b"crypt", flags=0x04) + f(b"TOFN", b"\x01" + _t("group id", 0), flags=0x40))
    tags = {
        "v22": _tag(2, v22),
        "v23": _tag(3, v23),
        "v23-unsynch": _tag(3, _unsynch(v23), flags=0x80),
        "v23-ext": _tag(3, v23, flags=0x40, ext=struct.pack(">IH", 6, 0) + b"\0\0\0\0"),
        "v24": _tag(4, v24()),
        "v24-plain-sizes": _tag(4, v24(plain=True)),
        "v24-ext": _tag(4, v24(), flags=0x40, ext=_syncsafe(6) + b"\x01\x00"),
        "v24-ext-itunes": _tag(4, v24(), flags=0x40),
        "v24-unsynch": _tag(4, _unsynch(v24()), flags=0x80),
        "v24-no-padding": _tag(4, v24(), pad=0),
        "v24-big-padding": _tag(4, v24(), pad=60000),
        "v24-empty": _tag(4, b""),
        "rva2-short": _tag(4, _frame(4, b"RVA2", b"x\x00\x01\x05")),
        "v25": b"ID3\x05\x00\x00" + _syncsafe(10) + b"\0" * 10,
        "bad-flags": b"ID3\x04\x00\x01" + _syncsafe(10) + b"\0" * 10,
        "truncated": b"ID3\x04\x00\x00" + _syncsafe(100000) + b"\0" * 10,
    }
    return tags


def _v1(title=b"V1 Title", artist=b"V1 Artist", year=b"1997", comment=b"v1 comment", track=7, genre=17) -> bytes:
    c = comment.ljust(28, b"\0")[:28] + (b"\0" + bytes([track]) if track else b"\0\0")
    return b"TAG" + title.ljust(30, b"\0") + artist.ljust(30, b"\0") + b"Album".ljust(30, b"\0") + year + c + bytes([genre])


def _ape() -> bytes:
    item = struct.pack("<II", 3, 0) + b"Key\0abc"
    footer = b"APETAGEX" + struct.pack("<IIII", 2000, len(item) + 32, 1, 0) + b"\0" * 8
    return item + footer


def synthetic(folder: Path) -> list[Path]:
    """Files of every ported format with the tag layouts mutagen reads."""
    from mutagen import id3 as M
    from mutagen.flac import FLAC, Padding, Picture
    from mutagen.wave import WAVE
    from mutagen.aiff import AIFF

    out = []
    base = {}
    for name, opts, kw in [("cbr.mp3", ["-c:a", "libmp3lame", "-b:a", "192k"], {}),
                           ("noxing.mp3", ["-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0"], {}),
                           ("vbr.mp3", ["-c:a", "libmp3lame", "-q:a", "2"], {}),
                           ("mpeg2.mp3", ["-c:a", "libmp3lame", "-b:a", "64k"], {"rate": 22050, "ch": 1}),
                           ("mpeg25.mp3", ["-c:a", "libmp3lame", "-b:a", "16k"], {"rate": 8000, "ch": 1}),
                           ("layer2.mp3", ["-c:a", "mp2"], {}),
                           ("s16.wav", ["-c:a", "pcm_s16le"], {}), ("s24.aiff", ["-c:a", "pcm_s24be"], {}),
                           ("s16.flac", ["-c:a", "flac"], {})]:
        p = folder / "base" / name
        p.parent.mkdir(parents=True, exist_ok=True)
        if _ffmpeg(p, *opts, **kw):
            base[name] = p

    def put(name: str, data: bytes) -> Path:
        p = folder / name
        p.write_bytes(data)
        out.append(p)
        return p

    if "cbr.mp3" in base:
        audio = base["cbr.mp3"].read_bytes()
        mpeg = audio[10 + int.from_bytes(audio[6:10], "big"):] if audio[:3] == b"ID3" else audio  # drop ffmpeg's tag
        for name, tag in _hand_tags().items():
            put(f"hand-{name}.mp3", tag + mpeg)
        put("no-tags.mp3", mpeg)
        put("v1-only.mp3", mpeg + _v1())
        put("v1-only-no-track.mp3", mpeg + _v1(track=0, genre=255, year=b"\0\0\0\0"))
        put("v1-short.mp3", mpeg + _v1()[:126])
        put("v24-v1.mp3", _hand_tags()["v24"] + mpeg + _v1(title="Café".encode("latin1")))
        put("ape-v1.mp3", _hand_tags()["v23"] + mpeg + _ape() + _v1())
        put("ape-only.mp3", _hand_tags()["v24"] + mpeg + _ape())
        put("junk-before.mp3", b"\x00\xff\x00junk" * 50 + mpeg)
        for v in (3, 4):
            p = put(f"mutagen-v2{v}.mp3", mpeg + _v1())
            t = M.ID3()
            for f in _rich_frames():
                t.add(f)
            t["APIC:dup"] = M.APIC(encoding=3, mime="image/jpeg", type=0, desc="", data=b"\xff\xd8 dup")
            t.save(p, v2_version=v, v1=1)
    for name in ("noxing.mp3", "vbr.mp3", "mpeg2.mp3", "mpeg25.mp3", "layer2.mp3"):
        if name in base:
            put(f"ffmpeg-{name}", base[name].read_bytes())

    if "s16.wav" in base:
        wav = base["s16.wav"].read_bytes()
        put("plain.wav", wav)
        p = put("mutagen.wav", wav)
        w = WAVE(p)
        w.add_tags()
        for f in _rich_frames()[:20]:
            w.tags.add(f)
        w.save()
        id3 = _tag(4, _frame(4, b"TIT2", _t("upper chunk")) + _frame(4, b"TCON", _t("House")), pad=3)
        chunk = b"ID3 " + struct.pack("<I", len(id3)) + id3 + (b"\0" if len(id3) % 2 else b"")
        riff = wav[12:] + chunk
        put("upper-id3-chunk.wav", b"RIFF" + struct.pack("<I", 4 + len(riff)) + b"WAVE" + riff)
        put("riff-size-off.wav", b"RIFF" + struct.pack("<I", 4 + len(riff) + 1000) + b"WAVE" + riff)
        put("riff-odd-end.wav", b"RIFF" + struct.pack("<I", 4 + len(wav) - 12 + 1) + b"WAVE" + wav[12:] + b"x")
        put("not-id3-chunk.wav", b"RIFF" + struct.pack("<I", 4 + len(wav) - 12 + 12) + b"WAVE" + wav[12:]
            + b"id3 " + struct.pack("<I", 3) + b"abc\0")
    if "s24.aiff" in base:
        aiff = base["s24.aiff"].read_bytes()
        put("plain.aiff", aiff)
        p = put("mutagen.aif", aiff)
        a = AIFF(p)
        a.add_tags()
        for f in _rich_frames()[:12]:
            a.tags.add(f)
        a.save()

    if "s16.flac" in base:
        fl = base["s16.flac"].read_bytes()
        put("ffmpeg.flac", fl)
        p = put("mutagen.flac", fl)
        f = FLAC(p)
        f["GENRE"] = ["Techno", "House"]
        f["Title"] = "Mixed Case"
        f["initialkey"] = "8A"
        pic = Picture()
        pic.type, pic.mime, pic.desc, pic.data, pic.width, pic.height = 3, "image/jpeg", "front", b"\xff\xd8" * 100, 10, 10
        f.add_picture(pic)
        f.save(padding=lambda info: 0)
        p = put("no-vc.flac", fl)
        f = FLAC(p)
        f.metadata_blocks = [b for b in f.metadata_blocks if b.code != 4]
        f.tags = None
        f.save(padding=lambda info: 70000)
        # an application block, a second Vorbis comment, a comment with invalid UTF-8 and one without "="
        blocks = fl[4:]
        info_len = 4 + int.from_bytes(blocks[1:4], "big")
        streaminfo = bytes([blocks[0] & 0x7f]) + blocks[1:info_len]
        vc = (struct.pack("<I", 4) + b"vend" + struct.pack("<I", 4) + struct.pack("<I", 12) + b"GENRE=Trance"
              + struct.pack("<I", 9) + b"TITLE=\xff\xfeX" + struct.pack("<I", 6) + b"noeqls" + struct.pack("<I", 8) + b"~bad=key")
        app = b"TEST" + b"appdata"
        cue = b"" .ljust(128, b"\0") + struct.pack(">Q", 88200) + b"\x80" + b"\0" * 258 + b"\x01" \
            + struct.pack(">QB12sB13xB", 0, 1, b"ISRC12345678", 0x40, 1) + struct.pack(">QB3x", 0, 1)
        p_ = 4
        while True:  # the base file's audio offset
            hdr = fl[p_]
            size = int.from_bytes(fl[p_ + 1:p_ + 4], "big")
            p_ += 4 + size
            if hdr & 0x80:
                break
        audio_off = p_
        meta = (streaminfo + bytes([2]) + struct.pack(">I", len(app))[1:] + app
                + bytes([4]) + struct.pack(">I", len(vc))[1:] + vc
                + bytes([5]) + struct.pack(">I", len(cue))[1:] + cue
                + bytes([4]) + struct.pack(">I", len(vc))[1:] + vc
                + bytes([0x81]) + struct.pack(">I", 10)[1:] + b"\0" * 10)
        put("blocks.flac", b"fLaC" + meta + fl[audio_off:])
        put("id3-before.flac", _tag(4, _frame(4, b"TIT2", _t("in front"))) + b"fLaC" + meta + fl[audio_off:])
    out += _synthetic_mp4(folder)
    out += _synthetic_ogg(folder)
    out += _synthetic_asf(folder)
    # the test library's files: FLAC written by PyAV (Lavf's vendor string), accented and Japanese names
    try:
        import sys

        import os

        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tests"))
        keep = {k: os.environ.get(k) for k in ("HOME", "USERPROFILE", "TRACK_ANALYZER_HOME")}
        try:
            from conftest import TRACKS, make_audio  # sets those for pytest: put back, or check.py's later steps
        finally:  # look for Traktor and Rekordbox in a temp home (stage 15-8's full run stopped at rb)
            for k, v in keep.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v

        for i, (_, name, _, _) in enumerate(TRACKS):
            make_audio(folder / "library" / name, 220 + 110 * i)
            out.append(folder / "library" / name)
    except Exception as e:  # the tests' helper needs PyAV
        print(f"tags: test library files skipped ({e})")
    return out


def _atom_rename(data: bytes, path: list[bytes], new: bytes) -> bytes:
    """The atom at `path` (names from the top) renamed in place, so it's an unknown atom of the same size."""
    pos, end = 0, len(data)
    for i, name in enumerate(path):
        while pos + 8 <= end:
            size, n = struct.unpack(">I4s", data[pos:pos + 8])
            if n == name:
                if i == len(path) - 1:
                    return data[:pos + 4] + new + data[pos + 8:]
                end = pos + size
                pos += 8 + (4 if name == b"meta" else 0)
                break
            pos += size
        else:
            return data
    return data


def _data_atom(payload: bytes, flags: int = 1, version: int = 0) -> bytes:
    return struct.pack(">I4sI4x", len(payload) + 16, b"data", version << 24 | flags) + payload


def _synthetic_mp4(folder: Path) -> list[Path]:
    """M4A/MP4 files: ffmpeg's layouts (moov after or before mdat, ALAC, fragmented, chapters, a second audio track
    like a .stem.mp4), mutagen's tags of every value type, odd ilst atoms (written raw through mutagen's
    _failed_atoms, which it re-emits as they are) and files with no udta/meta/ilst."""
    from mutagen.mp4 import MP4, MP4Cover, MP4FreeForm, AtomDataType

    out = []
    d = folder / "mp4"
    d.mkdir(exist_ok=True)
    made = {}
    meta = d / "chapters.txt"
    meta.write_text(";FFMETADATA1\ntitle=Chaptered\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1000\ntitle=One\n"
                    "[CHAPTER]\nTIMEBASE=1/1000\nSTART=1000\nEND=2000\ntitle=Zwei ü\n")
    for name, opts in [("aac.m4a", ["-c:a", "aac"]), ("faststart.m4a", ["-c:a", "aac", "-movflags", "+faststart"]),
                       ("alac.m4a", ["-c:a", "alac"]), ("he.m4a", ["-c:a", "aac", "-profile:a", "aac_low", "-b:a", "48k"]),
                       ("frag.mp4", ["-c:a", "aac", "-movflags", "frag_keyframe+empty_moov+default_base_moof"]),
                       ("ac3.mp4", ["-c:a", "ac3"]), ("mono-8k.m4a", ["-c:a", "aac", "-ar", "8000", "-ac", "1"])]:
        p = d / name
        if _ffmpeg(p, *opts):
            made[name] = p
            out.append(p)
    p = d / "chapters.m4a"
    if subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                       "-i", str(meta), "-map_metadata", "1", "-map_chapters", "1", "-c:a", "aac", str(p)],
                      capture_output=True).returncode == 0:
        out.append(p)
    p = d / "two-tracks.stem.mp4"
    if subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                       "-f", "lavfi", "-i", "sine=frequency=220:duration=2", "-map", "0", "-map", "1",
                       "-c:a", "aac", "-metadata", "artist=Stem Artist", "-metadata", "title=Stem Title", str(p)],
                      capture_output=True).returncode == 0:
        out.append(p)
    if "aac.m4a" not in made:
        return out
    aac = made["aac.m4a"].read_bytes()
    for name, path_, new in [("no-udta.m4a", [b"moov", b"udta"], b"xdta"), ("no-meta.m4a", [b"moov", b"udta", b"meta"], b"xeta"),
                             ("no-ilst.m4a", [b"moov", b"udta", b"meta", b"ilst"], b"xlst"),
                             ("no-free.m4a", [b"moov", b"udta", b"meta", b"free"], b"xree")]:
        p = d / name
        p.write_bytes(_atom_rename(aac, path_, new))
        out.append(p)
    p = d / "no-soun.m4a"
    p.write_bytes(_atom_rename(aac, [b"moov", b"trak"], b"xrak"))
    out.append(p)

    def tagged(name, src, fill, padding=None):
        p = d / name
        shutil.copyfile(src, p)
        f = MP4(p)
        if f.tags is None:
            f.add_tags()
        fill(f.tags)
        f.save(**({"padding": padding} if padding else {}))
        out.append(p)

    def rich(t):
        t["\xa9nam"] = ["Title ü", "Second"]
        t["\xa9ART"] = "Artist 'quoted'"
        t["aART"] = 'Album "Artist"'
        t["\xa9alb"] = "Album\x07bell"
        t["\xa9gen"] = ["Techno", "House"]
        t["\xa9day"] = "2019"
        t["\xa9cmt"] = "Hype!\u200b"
        t["\xa9lyr"] = "line one\nline two\t\u0300\U0001f600"
        t["desc"] = "d" * 300
        t["trkn"] = [(3, 12), (4, 0)]
        t["disk"] = [(1, 2)]
        t["tmpo"] = [128, 40000]
        t["cpil"] = True
        t["pgap"] = False
        t["plID"] = [123456789012]
        t["akID"] = [1]
        t["rtng"] = [-1]
        t["covr"] = [MP4Cover(b"\xff\xd8jpg" * 500, MP4Cover.FORMAT_JPEG), MP4Cover(b"\x89PNG" * 30, MP4Cover.FORMAT_PNG)]
        t["----:com.apple.iTunes:initialkey"] = [b"8A"]
        t["----:com.apple.iTunes:iTunNORM"] = [MP4FreeForm(b" 0000 'x'", AtomDataType.UTF8)]
        t["----:com.apple.iTunes:bin"] = [MP4FreeForm(b"\x00\x01\xff", AtomDataType.IMPLICIT, version=1),
                                          MP4FreeForm(b"x", 99)]
        t["----:org.example:a:b"] = [b"colon in name"]
        t["purl"] = "http://p"
        for k in ("xid ", "aaaa", "bbbb", "zzzz"):
            t[k] = "same"
        t["soar"] = "Sort"

    def raw(t):
        t["\xa9nam"] = "kept"
        t._failed_atoms.update({
            "gnre": [_data_atom(b"\x00\x12", 0)], "\xa9wrt": [_data_atom(b"bad \xff utf8")],
            "\xa9grp": [_data_atom(b"flags 0", 0)], "cnID": [_data_atom(b"\x01\x02\x03", 21)],
            "geID": [_data_atom(b"\x01\x02\x03\x04\x05", 21)], "atID": [_data_atom(b"\x01", 21, version=1)],
            "pcst": [_data_atom(b"\x01\x01", 21)], "catg": [b""], "keyw": [_data_atom(b"a") + _data_atom(b"b")],
            "covr": [struct.pack(">I4s", 12, b"name") + b"nam\x00" + _data_atom(b"img", 99)],
            "zzzz": [_data_atom(b"\x00\x01", 21)], "sfID": [_data_atom(b"\xff\xfe", 0)],
            "----": [struct.pack(">I4sI", 16, b"mean", 0) + b"a:bc" + struct.pack(">I4sI", 14, b"name", 0) + b"nm"
                     + _data_atom(b"v", 1)],
            "tves": [_data_atom(b"\x00" * 8, 21)], "hdvd": [b"junk"],
        })

    def gnre_edges(t):
        t._failed_atoms.update({"gnre": [_data_atom(b"\x00\x00", 0), _data_atom(b"\x01\x2c", 0)]})

    def gnre_ok(t):
        t["\xa9gen"] = "Own"
        t._failed_atoms.update({"gnre": [_data_atom(b"\x00\x01", 0) + _data_atom(b"\x00\x00", 0)]})

    for src in ("aac.m4a", "faststart.m4a", "alac.m4a", "frag.mp4"):
        if src in made:
            tagged(f"rich-{src}", made[src], rich)
    tagged("raw-atoms.m4a", made["aac.m4a"], raw)
    tagged("gnre-edges.m4a", made["aac.m4a"], gnre_edges)
    tagged("gnre-ok.m4a", made["aac.m4a"], gnre_ok)
    tagged("no-padding.m4a", made["aac.m4a"], lambda t: t.update({"\xa9nam": "x"}), padding=lambda i: 0)
    tagged("big-padding.m4a", made["aac.m4a"], lambda t: t.update({"\xa9nam": "x"}), padding=lambda i: 80000)
    if "faststart.m4a" in made:
        tagged("new-ilst-faststart.m4a", d / "no-udta.m4a", lambda t: t.update({"\xa9ART": "new"}))
    for name in ("no-meta.m4a", "no-ilst.m4a"):
        tagged(f"new-{name}", d / name, lambda t: t.update({"\xa9ART": "new"}))
    return out


def _synthetic_ogg(folder: Path) -> list[Path]:
    """Ogg Vorbis and Opus: ffmpeg's files, mutagen's tags (a picture big enough to need new pages), Opus with
    kept padding data, a file whose comment needs fewer pages than before."""
    import base64

    from mutagen.flac import Picture
    from mutagen.oggopus import OggOpus
    from mutagen.oggvorbis import OggVorbis

    out = []
    d = folder / "ogg"
    d.mkdir(exist_ok=True)
    made = {}
    for name, opts, kw in [("vorbis.ogg", ["-c:a", "vorbis", "-strict", "-2"], {}),
                           ("vorbis-long.ogg", ["-c:a", "vorbis", "-strict", "-2"], {"seconds": 30.0}),
                           ("opus.opus", ["-c:a", "libopus"], {}), ("opus-in.ogg", ["-c:a", "libopus"], {}),
                           ("opus-mono.opus", ["-c:a", "libopus", "-b:a", "24k"], {"ch": 1, "rate": 48000})]:
        p = d / name
        if _ffmpeg(p, *opts, **kw):
            made[name] = p
            out.append(p)
    pic = Picture()
    pic.type, pic.mime, pic.data = 3, "image/jpeg", b"\xff\xd8" + bytes(range(256)) * 80
    big = base64.b64encode(pic.write()).decode("ascii")

    def tagged(name, src, cls, fill, padding=None):
        p = d / name
        shutil.copyfile(src, p)
        f = cls(p)
        fill(f.tags)
        f.save(**({"padding": padding} if padding else {}))
        out.append(p)
        return p

    def rich(t):
        t["GENRE"] = ["Techno", "House"]
        t["Title"] = "Mixed Case ü"
        t["initialkey"] = "8A"
        t["METADATA_BLOCK_PICTURE"] = big

    def pad(t):
        t["title"] = "padded"
        t._pad_data = b"\x01keep these bytes"

    for src, cls in (("vorbis.ogg", OggVorbis), ("vorbis-long.ogg", OggVorbis), ("opus.opus", OggOpus),
                     ("opus-in.ogg", OggOpus)):
        if src in made:
            p = tagged(f"big-{src}", made[src], cls, rich)
            tagged(f"shrunk-{src}", p, cls, lambda t: t.__delitem__("METADATA_BLOCK_PICTURE"), padding=lambda i: 0)
            tagged(f"no-padding-{src}", made[src], cls, lambda t: t.update({"artist": "a"}), padding=lambda i: 0)
    if "opus.opus" in made:
        tagged("pad-data.opus", made["opus.opus"], OggOpus, pad)
    return out


def _synthetic_asf(folder: Path) -> list[Path]:
    """WMA: ffmpeg's file and mutagen's tags of every attribute type, with streams and languages (metadata and
    metadata library objects), a value too big for the extended content description, repeated names."""
    from mutagen.asf import (ASF, ASFBoolAttribute, ASFByteArrayAttribute, ASFDWordAttribute, ASFGUIDAttribute,
                             ASFQWordAttribute, ASFUnicodeAttribute, ASFWordAttribute)

    out = []
    d = folder / "asf"
    d.mkdir(exist_ok=True)
    p = d / "plain.wma"
    if not _ffmpeg(p, "-c:a", "wmav2", "-metadata", "title=FF Title", "-metadata", "genre=FF Genre"):
        return out
    out.append(p)

    def tagged(name, fill, padding=None):
        q = d / name
        shutil.copyfile(p, q)
        f = ASF(q)
        fill(f.tags)
        f.save(**({"padding": padding} if padding else {}))
        out.append(q)

    def rich(t):
        t["Title"] = "Title ü"
        t["Author"] = [ASFUnicodeAttribute("A1"), ASFUnicodeAttribute("A2")]
        t["Description"] = ASFDWordAttribute(5)
        t["WM/Genre"] = "Techno"
        t["genre"] = "lower genre"
        t["title"] = "lower title"
        t["WM/BeatsPerMinute"] = ASFDWordAttribute(128)
        t["q"] = ASFQWordAttribute(2 ** 40)
        t["w"] = ASFWordAttribute(7)
        t["b"] = ASFBoolAttribute(True)
        t["bm"] = ASFBoolAttribute(False, stream=1)
        t["bytes"] = ASFByteArrayAttribute(b"\x00\x01")
        t["guid"] = ASFGUIDAttribute(b"0123456789abcdef")
        t["big"] = ASFByteArrayAttribute(b"x" * 70000)
        t["lang"] = ASFUnicodeAttribute("fr", language=1)
        t["stream"] = [ASFUnicodeAttribute("s1", stream=1), ASFUnicodeAttribute("s2", stream=2)]
        t["comment"] = "a comment"

    tagged("rich.wma", rich)
    tagged("empty.wma", lambda t: t.clear(), padding=lambda i: 0)
    tagged("big-padding.wma", lambda t: t.update({"artist": "x"}) if hasattr(t, "update") else None,
           padding=lambda i: 70000)
    return out


GOLDEN = Path(__file__).resolve().parents[1] / "crates/library/tests/goldens/tags"  # GOLDENS=1 (stage 15-8)


def _golden_reads(p: Path) -> dict:
    """_reads' mutagen answers as golden JSON (gridfix's stem index left out: crates/app's own)."""
    import math

    from dj_track_analyzer import analysis, traktor

    collection = _register()
    n = analysis._audio_length(p, python=True)
    out = {"read_tags": collection.read_tags(p, python=True), "file_tags": traktor.file_tags(str(p), python=True),
           "length": n if n is None or math.isfinite(n) else repr(n)}
    try:
        f, mode = collection._open_tags(p, python=True)
        out["mode"] = mode
        out["get"] = {k: collection._get_tag(f, mode, k) for k in KEYS}
    except Exception:
        out["open"] = "error"
    return out


def golden(made: list[Path], root: Path) -> None:
    """Stage 15-8: the synthetic files and mutagen's answers on them, for crates/library/tests/goldens_tags.rs: the
    reads, then each edit's result and the file's sha256 and size after it, then the reads again."""
    import hashlib
    import json

    shutil.rmtree(GOLDEN, ignore_errors=True)
    (GOLDEN / "files").mkdir(parents=True)
    cases = []
    with tempfile.TemporaryDirectory(prefix="tags-golden-") as tmp:
        for src in made:
            rel = src.relative_to(root).as_posix()
            dst = GOLDEN / "files" / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, dst)
            a = Path(tmp) / src.name
            shutil.copyfile(src, a)
            before = _golden_reads(a)
            orig = before.get("get") or {}
            steps = []
            for name, values in (("write", WRITE), ("untag", {k: orig.get(k) for k in WRITE}), ("names", NAMES),
                                 ("names removed", {k: None for k in NAMES})):
                r = _edit(a, True, values)
                data = a.read_bytes()
                steps.append({"step": name, "values": values, "result": r,
                              "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)})
            cases.append({"file": rel, "reads": before, "steps": steps, "after": _golden_reads(a)})
            a.unlink()
    (GOLDEN / "cases.json").write_text(json.dumps(cases, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"tags: {len(cases)} synthetic files and mutagen's answers kept in {GOLDEN}", flush=True)


def check(paths: list[str], workers: int, plant: str | None) -> int:
    """The tags step over `paths` and the synthetic files."""
    import shutil as sh

    paths = [p for p in paths if Path(p).suffix.lower() in TAG_EXTS]
    bad = 0
    with tempfile.TemporaryDirectory(prefix="tags-synthetic-") as tmp:
        if sh.which("ffmpeg"):
            made = synthetic(Path(tmp))
        else:
            made = []
            print("tags: synthetic files skipped (no ffmpeg command)")
        jobs = [(str(p), plant) for p in made] + [(p, plant) for p in paths]
        with ProcessPoolExecutor(workers) as ex:
            print(f"tags: checking {len(jobs)} files ({len(made)} synthetic, {len(paths)} given)", flush=True)
            for i, ((p, _), diff) in enumerate(zip(jobs, ex.map(check_file, jobs, chunksize=4)), 1):
                if diff:
                    bad += 1
                    print(f"tags DIFFERENT: {Path(p).name}: {diff}", flush=True)
                if i % 50 == 0 or i == len(jobs):
                    print(f"tags: {i}/{len(jobs)} checked, {bad} different (last: {Path(p).name})", flush=True)
        print(f"tags: {len(jobs) - bad} of {len(jobs)} files identical ({len(made)} synthetic, {len(paths)} given)",
              flush=True)
        import os

        if os.environ.get("GOLDENS") and made:
            golden(made, Path(tmp))
    return bad
