"""check.py --steps nml: crates/library's Traktor part against traktor.py's own code (docs/RUST.md stage 9).

Every function is run twice on the same input, Rust and `python=True` inside `traktor.python_only()` (so the helpers
it calls are Python too), and the two answers compared as their repr (values, key order, NaN) or, where one side
raises, as the exception's type. Inputs: a copy of the real collection.nml (found as the app finds it, never written)
and synthetic collections made here for the corners it doesn't reach (entities, line ends, Python's digits and
whitespace, broken XML, a DOCTYPE, other encodings, playlist trees with and without a root). On each text: every
start tag through attrs, every ENTRY's stamps, set_attr on every INFO/ENTRY/CUE_V2/TEMPO tag, every NODE's span, the
folder edits for each folder, the smartlist folder and the reads (collection_tracks, track_info, track_meta,
playlists, genre_field, read_track, collection_version).
"""

import random
import re
import shutil
import tempfile
from pathlib import Path

PLANTS = ("nml-read", "nml-text")
TAG = re.compile(r"<[A-Za-z_][^<>]*>")
GOLDEN = Path(__file__).resolve().parents[1] / "crates/library/tests/goldens/nml"  # GOLDENS=1: Python's answers kept (stage 15-8)


def _gv(v):
    """A Python answer as golden JSON: a dict as its ordered pairs, a tuple as a list, a text over 200 characters as
    its sha256 and length (crates/library/tests/goldens_nml.rs reads them the same way)."""
    import hashlib

    if isinstance(v, str):
        return v if len(v) <= 200 else f"sha256:{hashlib.sha256(v.encode('utf-8', 'surrogatepass')).hexdigest()}:{len(v)}"
    if isinstance(v, dict):
        return {"pairs": [[_gv(k), _gv(x)] for k, x in v.items()]}
    if isinstance(v, (list, tuple)):
        return [_gv(x) for x in v]
    return v


class Cmp:
    def __init__(self, plant: str | None):
        self.plant, self.n, self.bad, self.shown = plant, 0, 0, 0
        self.planted = False
        self.rec: list | None = None  # GOLDENS=1: the cases on made-up input, Python's answers (stage 15-8)
        self.label, self.text = "", None

    def _arg(self, a):
        """An argument as the golden keeps it: the collection's whole text "@text", a longer part of it (an ENTRY)
        {"slice": [start, length]} in characters, else as it is."""
        if a is self.text:
            return "@text"
        if isinstance(a, str) and len(a) > 200 and self.text and (i := self.text.find(a)) >= 0:
            return {"slice": [i, len(a)]}
        if isinstance(a, dict):
            return _gv(a)
        return a

    def __call__(self, what: str, fn, *args, read: bool = False):
        from dj_track_analyzer import traktor

        got = {}

        def run(python):
            try:
                if python:
                    with traktor.python_only():
                        got["v"] = fn(*args, python=True)
                        return repr(got["v"])
                return repr(fn(*args))
            except BaseException as e:  # noqa: BLE001 - SystemExit too
                got["v"] = {"raised": type(e).__name__}
                return f"raised {type(e).__name__}"

        mine, ref = run(False), run(True)
        if self.rec is not None and not read and fn.__name__ != "file_stamp":
            v = got["v"]
            surrogate = any("\ud800" <= ch <= "\udfff" for ch in ref)
            self.rec.append({"what": what, "label": self.label, "fn": fn.__name__,
                             "args": [self._arg(a) for a in args],
                             "py": {"surrogate": ref} if surrogate else v if isinstance(v, dict) and "raised" in v else _gv(v)})
        if self.plant and not self.planted and (self.plant == "nml-read") == read and len(mine) > 2:
            mine = mine[:-2] + chr(ord(mine[-2]) ^ 1) + mine[-1]
            self.planted = True
        self.n += 1
        if mine != ref:
            self.bad += 1
            if self.shown < 12:
                self.shown += 1
                i = next((k for k, (a, b) in enumerate(zip(mine, ref)) if a != b), min(len(mine), len(ref)))
                print(f"  DIFF {what}: at {i}\n    rust   {mine[max(0, i - 60):i + 80]!r}\n    python {ref[max(0, i - 60):i + 80]!r}")


def _dir(p: Path) -> str:
    return "".join(f"/:{part}" for part in p.parts[1:]) + "/:"


def synthetic(folder: Path) -> list[Path]:
    """Collections for the corners: each in its own "Traktor x" folder, its tracks empty files next to it."""
    out = []
    files = folder / "files"
    files.mkdir(parents=True)
    names = ["a.mp3", "b.FLAC", "c.m4a", "d.txt", ".hidden.mp3", "é ü 東京.mp3", "x&y.wav", "no_ext"]
    for n in names:
        (files / n).write_bytes(b"")
    d = _dir(files)

    def loc(f, vol="Macintosh HD", dir_=d, extra=""):
        return f'<LOCATION DIR="{dir_}" FILE="{f}" VOLUME="{vol}" VOLUMEID="v"{extra}></LOCATION>'

    bpms = ["128", "١٢٨", "1_28", "nan", "inf", "-5", " 128.5 ", "0", "", "1__2", "12e", "x", "+.5", "1e400"]
    keys = ["0", "11", "12", "23", "24", "٣", "²", "-1", "", "x", " 5"]
    colors = ["1", "7", "0", "8", "٣", "²", "", "x"]
    ranks = ["255", "0", "nan", "inf", "", "x", "25.5", "76.5", "1e300"]
    dates = ["2025/8/16", "٢٠٢٥/٨/١٦", " 2025/12/1 ", "2025/123/1", "25/1/1", "2025-1-1", ""]
    entries = []
    rnd = random.Random(9)
    for k in range(60):
        f = names[k % len(names)].replace("&", "&amp;")
        info = (f'<INFO BITRATE="{rnd.choice(["320000", "", "x", "1_000"])}" GENRE="{rnd.choice(["Techno", "A; B", " House ", "A / B", "", "Trance", "A,B"])}"'
                f' COLOR="{colors[k % len(colors)]}" RANKING="{ranks[k % len(ranks)]}" PLAYCOUNT="{rnd.choice(["3", "", "nan"])}"'
                f' IMPORT_DATE="{dates[k % len(dates)]}" LAST_PLAYED="{dates[(k + 3) % len(dates)]}" COMMENT="c &amp; &#233;"'
                f' FILESIZE="{rnd.choice(["1024", "", "-0"])}"></INFO>')
        stamp = "" if k % 5 == 0 else f' MODIFIED_DATE="2026/{k % 12 + 1}/{k % 28 + 1}" MODIFIED_TIME="{k * 997}"'
        vol = "C:" if k == 7 else "Other Disk" if k == 8 else ""
        dir_ = "/:Users/:Shared/:TraktorContent/:" if k == 9 else d
        body = "" if k == 10 else loc(f, "Macintosh HD" if not vol else vol, dir_)
        album = f'<ALBUM TITLE="Alb {k}" TRACK="{rnd.choice(["1", "", "x", "٢"])}"></ALBUM>' if k % 3 else ""
        entries.append(f'<ENTRY{stamp} TITLE="T {k} &quot;q&quot;" ARTIST="Ar{k}">{body}\n{album}\n{info}\n'
                       f'<TEMPO BPM="{bpms[k % len(bpms)]}" BPM_QUALITY="100"></TEMPO>\n'
                       f'<MUSICAL_KEY VALUE="{keys[k % len(keys)]}"></MUSICAL_KEY>\n'
                       f'<CUE_V2 NAME="AutoGrid" TYPE="4" START="12.5" HOTCUE="0"></CUE_V2>\n</ENTRY>\n')
    pk = lambda f: f'<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD{d}{f}"></PRIMARYKEY>\n</ENTRY>\n'
    playlist = lambda name, fs: (f'<NODE TYPE="PLAYLIST" NAME="{name}"><PLAYLIST ENTRIES="{len(fs)}" TYPE="LIST" UUID="u">'
                                 + "".join(pk(f) for f in fs) + "</PLAYLIST>\n</NODE>\n")
    tree = ('<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="6">'
            + playlist("Hyperpop", ["a.mp3", "b.FLAC", "a.mp3", "missing.mp3"])
            + '<NODE TYPE="FOLDER" NAME="DJ"><SUBNODES COUNT="2">' + playlist("Deep", ["c.m4a"])
            + '<NODE TYPE="FOLDER" NAME="Genres (Track Analyzer)"><SUBNODES COUNT="1">' + playlist("In own", ["a.mp3"])
            + "</SUBNODES>\n</NODE>\n</SUBNODES>\n</NODE>\n"
            + playlist("_RECORDINGS", ["a.mp3"]) + playlist("Empty", [])
            + '<NODE TYPE="SMARTLIST" NAME="S"><SMARTLIST UUID="x"><SEARCH_EXPRESSION VERSION="1" QUERY="$GENRE % &quot;x&quot;"></SEARCH_EXPRESSION>\n</SMARTLIST>\n</NODE>\n'
            + '<NODE TYPE="FOLDER" NAME="Sets (Track Analyzer)"/>\n'
            + "</SUBNODES>\n</NODE>\n</PLAYLISTS>\n")
    head = '<?xml version="1.0" encoding="UTF-8" standalone="no" ?>\n<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor"></HEAD>\n'
    coll = f'<COLLECTION ENTRIES="{len(entries)}">' + "".join(entries) + "</COLLECTION>\n"
    tail = '<INDEXING></INDEXING>\n</NML>\n'
    base = head + coll + tree + tail
    variants = {
        "Traktor 4.5.0": base,
        "Traktor 4.6.1": base.replace("\n", "\r\n"),  # Windows line ends; also a newer Traktor
        "Traktor 3": base.replace("\n", "\r", 40),  # lone CRs
        "Traktor 5.0 copy": base.replace('VERSION="20"', 'VERSION="21"'),  # an untested format
        "Traktor": base.replace("<PLAYLISTS>" + tree[len("<PLAYLISTS>"):], "<PLAYLISTS></PLAYLISTS>\n"),
        "Traktor ٤.٥": base.replace(tree, "<PLAYLISTS />\n"),
        "Traktor no tree": base.replace(tree, ""),
        "Traktor no indexing": base.replace(tree, "").replace(tail, "</NML>\n"),
        "Traktor no collection": head + tree + tail,
        "Traktor unclosed collection": base.replace("</COLLECTION>", ""),
        "Traktor entities": base.replace('COMMENT="c &amp; &#233;"', 'COMMENT="&eacute;&copy &#128;&#0;&amp;amp;"', 3),
        "Traktor raw tabs": base.replace('TITLE="T 1 ', 'TITLE="T\t1\n', 1).replace('ARTIST="Ar2"', 'ARTIST="A&#10;r&#9;2"'),
        "Traktor x1c": base.replace("<INFO BITRATE", "<INFO\x1cBITRATE", 2),
        "Traktor bad xml": base.replace("</TEMPO>", "</TEMPOX>", 1),
        "Traktor dup attr": base.replace('ARTIST="Ar3"', 'ARTIST="Ar3" ARTIST="x"'),
        "Traktor doctype": base.replace("<NML ", '<!DOCTYPE NML>\n<NML ', 1),
        "Traktor latin1": base.replace('encoding="UTF-8"', 'encoding="ISO-8859-1"'),
        "Traktor bom": "﻿" + base,
        "Traktor nested root": base.replace('NAME="$ROOT"><SUBNODES COUNT="6">', 'NAME="$ROOT">\n\t<SUBNODES COUNT="٦">'),
        "Traktor deep": base.replace(tree, "<PLAYLISTS>" + '<NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1">'
                                     + '<NODE TYPE="FOLDER" NAME="L"><SUBNODES COUNT="1">' * 300 + playlist("P", ["a.mp3"])
                                     + "</SUBNODES>\n</NODE>\n" * 300 + "</SUBNODES>\n</NODE>\n</PLAYLISTS>\n"),
        "Traktor unbalanced": base.replace("</SUBNODES>\n</NODE>\n</PLAYLISTS>", "</SUBNODES>\n</PLAYLISTS>"),
        "Traktor nul": base.replace('ARTIST="Ar4"', 'ARTIST="A\x01r"'),
    }
    for name, text in variants.items():
        p = folder / name / "collection.nml"
        p.parent.mkdir()
        p.write_bytes(text.encode("utf-8") if name != "Traktor latin1" else text.encode("latin-1", "replace"))
        out.append(p)
    p = folder / "Traktor not utf8" / "collection.nml"
    p.parent.mkdir()
    p.write_bytes(base.encode("utf-8").replace(b"T 5 ", b"T \xff5 "))
    out.append(p)
    return out


def check_text(c: Cmp, label: str, text: str, genres: list[str]) -> None:
    from dj_track_analyzer import traktor as t

    for m in TAG.finditer(text):
        c(f"{label} attrs@{m.start()}", t.attrs, m.group(0))
    for m in re.finditer(r"<LOCATION\b[^>]*>", text):
        with t.python_only():
            a = t.attrs(m.group(0), python=True)
        c(f"{label} location_paths@{m.start()}", t.location_paths, a)
    for i, e in enumerate(re.findall(r"<ENTRY\b.*?</ENTRY>", text, flags=re.S)):
        c(f"{label} entry_stamp #{i}", t.entry_stamp, e)
        for st in (None, "2026/11/3 59934", "bad", "a b c"):
            c(f"{label} set_entry_stamp #{i} {st}", t.set_entry_stamp, e, st)
    vals = ["x", "a & b \"q\" <t>", "", "東京", "\\1 \\g<0>"]
    for m in re.finditer(r"<(?:INFO|ENTRY|CUE_V2|TEMPO)\b[^>]*>", text):
        for name in ("COLOR", "GENRE", "START", "NEW_ONE", "MODIFIED_DATE", "BITRATE"):
            c(f"{label} set_attr@{m.start()} {name}", t.set_attr, m.group(0), name, vals[(m.start() + len(name)) % len(vals)])
    for tag in ("", "INFO", "<", "<>", "< INFO>", "<東 A=\"1\">", "<I\x1cA=\"1\">"):
        c(f"{label} set_attr odd {tag!r}", t.set_attr, tag, "A", "v")
    starts = [m.start() for m in re.finditer("<NODE", text)]
    for s in starts[:400] + [0, len(text) // 2]:
        c(f"{label} _node_span@{s}", t._node_span, text, s)
    folders = list(dict.fromkeys(re.findall(r'<NODE TYPE="FOLDER" NAME="([^"]*)">', text)))[:40] + ["Nope", "Genres (Track Analyzer)"]
    for f in folders:
        name = t.attrs(f'<X N="{f}">', python=True).get("N", f)
        c(f"{label} remove_root_folder {f}", t.remove_root_folder, text, name)
        c(f"{label} swap_root_folder {f}", t.swap_root_folder, text, name, "<NODE/>\n")
    for node in ('<NODE TYPE="PLAYLIST" NAME="n"></NODE>\n', "back\\slash\n"):
        c(f"{label} insert_root_node", t.insert_root_node, text, node)
    c(f"{label} install_smartlists", t.install_smartlists, text, genres)
    c(f"{label} install_smartlists other", t.install_smartlists, text, genres[:3], "Sets (Track Analyzer)")


def check_reads(c: Cmp, p: Path, every_track: bool) -> None:
    from dj_track_analyzer import traktor as t

    label = p.parent.name
    for fn in (t.collection_tracks, t.track_info, t.track_meta, t.playlists, t.genre_field):
        c(f"{label} {fn.__name__}", fn, str(p), read=True)
    c(f"{label} collection_version", t.collection_version, p, read=True)
    try:
        with t.python_only():
            paths = list(t.track_info(str(p), python=True))
    except Exception:  # noqa: BLE001
        paths = []
    picks = paths if every_track else paths[:: max(1, len(paths) // 25)]
    for q in picks + ["/not/there.mp3"]:
        c(f"{label} read_track {q}", t.read_track, q, str(p), read=True)
        c(f"{label} file_stamp {q}", t.file_stamp, q)


def check(plant: str | None) -> int:
    from dj_track_analyzer import analysis, traktor as t

    if analysis._rust("traktor_attrs") is None:
        print("nml: the track_analyzer_dsp module has no Traktor part (built before stage 9): nothing to check")
        return 1
    import json
    import os

    c = Cmp(plant)
    if os.environ.get("GOLDENS"):
        c.rec = []
    rules = sorted(analysis.dj_rules())
    words = ["Techno", "Hard Trance", "Trance", "Melodic House & Techno", "Drum & Bass", "Ünïcødé (Rémix)", "a|b",
             "  ", "Σ final", "İstanbul", "!!!", "Psy\"trance"]
    for g in words + rules:
        c(f"query_term {g}", t.query_term, g)
        c(f"smartlist_query {g}", t.smartlist_query, g, words + rules)
    c("smartlist_folder", t.smartlist_folder, words + ["techno", "Techno"])
    rnd = random.Random(1)
    alphabet = ["&", "#", "x", "X", ";", "1", "9", "a", "f", "amp", "eacute", "copy", "not", "notin", " ", "\t", "<",
                "é", "東", "0", "1114112", "D800", "80", "notit"]
    for k in range(3000):
        v = "".join(rnd.choice(alphabet) for _ in range(rnd.randint(1, 14)))
        c(f"attrs fuzz {v!r}", t.attrs, f'<X a="{v}" b.c-d="{v[::-1]}" 9z="1" _é="2">')
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        real = t.find_collection()
        copy = tmp / real.parent.name / "collection.nml"
        copy.parent.mkdir()
        shutil.copy2(real, copy)
        nmls = [copy] + synthetic(tmp / "synthetic")
        rec, texts = c.rec, {}
        for p in nmls:
            c.rec = None  # the reads look at files on disk: not kept
            check_reads(c, p, every_track=p == copy)
            try:
                text = p.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            genres = sorted({g for g in re.findall(r'GENRE="([^"]*)"', text) if g}) or words
            c.rec = None if p == copy else rec  # never the real collection's
            c.label, c.text = str(p), text  # by path: one made-up collection has the real one's folder name
            texts[str(p)] = text.encode("utf-8")  # as read_text gave it (universal newlines)
            check_text(c, p.parent.name, text, genres)
        c.rec = rec
        if rec is not None:  # the made-up collections and every case on them, Python's answers (stage 15-8)
            shutil.rmtree(GOLDEN, ignore_errors=True)
            GOLDEN.mkdir(parents=True)
            names = {}
            for k, (label, data) in enumerate(texts.items()):
                if label != str(copy):
                    names[label] = f"{k:02d}.nml"
                    (GOLDEN / names[label]).write_bytes(data)
            for r in rec:
                r["label"] = names.get(r["label"], "")
            import gzip

            for r in rec:
                del r["what"]
            (GOLDEN / "cases.json.gz").write_bytes(gzip.compress(json.dumps(
                {"rules": list(analysis.dj_rules()), "folder": t.FOLDER_NAME, "cases": rec}, ensure_ascii=False,
                separators=(",", ":")).encode("utf-8"), 9, mtime=0))
            print(f"nml: {len(rec)} cases on {len(names)} made-up collections kept in {GOLDEN}")
        print(f"nml: {c.n - c.bad} of {c.n} identical ({len(nmls)} collections: the real one, {len(nmls) - 1} synthetic)"
              + (f", planted {plant}" if plant else ""))
    return 1 if c.bad else 0


# ---------------------------------------------------------------------------------------------------------------
# Stage 9b: the writers. Each side runs in its own process (TRACK_ANALYZER_HOME is read at import) on its own copy
# of the real collection.nml, Traktor Settings.tsi and collection.db; the logs (results, exceptions, the folder after
# each step: names, bytes, mode, flags, backup mtimes, the DB's colour guesses) are compared line by line.
# ---------------------------------------------------------------------------------------------------------------

WRITE_PLANTS = ("nml-write", "nml-backup", "nml-hype", "nml-cues", "nml-tracks")
OFFSET_PLANTS = ("nml-offset",)


def _snapshot(d: Path, before: dict) -> tuple[list[str], dict]:
    import hashlib
    import os

    out, now = [], {}
    for f in sorted(d.iterdir()):
        st = f.stat()
        name = re.sub(r"\d{8}-\d{6}(-\d+)?", "<T>", f.name)
        now[f.name] = st.st_mtime_ns
        new = f.name not in before
        # a new backup keeps the mtime of the file it copies (as it was before this step)
        src = "collection.nml" if f.name.startswith("collection.nml.") else "Traktor Settings.tsi"
        kept = st.st_mtime_ns == before.get(src) if new and ".before-" in f.name and not f.name.endswith("-sha1") else None
        out.append(f"  {name} {hashlib.sha1(f.read_bytes()).hexdigest()} {oct(st.st_mode)} "
                   f"{getattr(st, 'st_flags', 0)} {kept}")
    return sorted(out), now


def writers_run(mode: str, d: Path) -> None:
    """One side's log (run in a subprocess: python dsp/check_traktor.py --writers-run rust|python DIR)."""
    import contextlib
    import sqlite3

    from dj_track_analyzer import collection, traktor as t

    py = mode == "python"
    nml, tsi = d / "collection.nml", d / "Traktor Settings.tsi"
    log, mt = [], _snapshot(d, {})[1]

    def step(what, fn, *a, **k):
        nonlocal mt
        try:
            ctx = t.python_only() if py else contextlib.nullcontext()
            with ctx:
                r = repr(fn(*a, **k, python=True) if py else fn(*a, **k))
        except BaseException as e:  # noqa: BLE001
            r = f"raised {type(e).__name__}: {e}"
        r = re.sub(r"\d{8}-\d{6}(-\d+)?", "<T>", r.replace(str(d), "<D>"))
        log.append(f"{what}: {r}")
        snap, mt = _snapshot(d, mt)
        log.extend(snap)

    text = nml.read_text(encoding="utf-8")
    paths = sorted(str(p) for p in t.collection_tracks(str(nml))[1])
    cur = {p: t.read_track(p, str(nml)) for p in paths[::7]}
    names = list(__import__("dj_track_analyzer.analysis", fromlist=["x"]).COLOR_NAMES)
    rnd = random.Random(5)
    colours = {}
    for i, (p, r) in enumerate(cur.items()):
        c = r["colour"] if r else None
        colours[p] = [(c, (c or 0) % 7 + 1), (c, c), ((c or 0) % 7 + 1, 3), (None, 2), (0, 5), (c, 7), (c, 1)][i % 7]
    colours["/nowhere/x.mp3"] = (1, 2)
    genres = {}
    for i, (p, r) in enumerate(cur.items()):
        g = (r or {}).get("genre")
        g = (g or "").strip() or None
        genres[p] = [(g, "Techno"), (g, 'A & "b" <c>'), ("Nope", "Trance"), (None, "東京 House"), (g, g or "x")][i % 5]
    genres["/nowhere/y.mp3"] = (None, "Techno")
    bad = {k: (str(a), b) for k, (a, b) in list(colours.items())[:3]}  # strings: Python's own rules
    step("set_colors dry", t.set_colors, colours, str(nml), dry_run=True)
    step("set_colors", t.set_colors, colours, str(nml))
    step("set_colors again", t.set_colors, colours, str(nml))
    step("set_colors str", t.set_colors, bad, str(nml), dry_run=True)
    p0 = next(p for p in cur if cur[p])
    for w in (8, -1, 0):
        step(f"set_colors {w}", t.set_colors, {p0: (t.read_track(p0, str(nml))["colour"], w)}, str(nml), dry_run=True)
    step("set_genres dry", t.set_genres, genres, str(nml), dry_run=True)
    step("set_genres", t.set_genres, genres, str(nml))
    step("set_genres empty", t.set_genres, {}, str(nml))
    for k, broken in enumerate([text.replace("</NML>", ""), text + "<x>", text.replace("<INFO", "<INFO a=\"<\"", 1),
                                text.replace("<ENTRY", "<ENTRY\x01", 1), text.replace("UTF-8", "latin-1", 1),
                                "<!DOCTYPE x>" + text, text]):
        step(f"_save broken {k}", t._save, nml, text, broken if k < 6 else text + " ", {}, dry_run=k != 6)
    m = re.search(r'<Entry\s+Name="([^"]*)"[^>]*\sValue="([^"]*)"', tsi.read_text(encoding="utf-8"))
    step("set_setting same", t.set_setting, nml, m.group(1), html_unescape(m.group(2)))
    step("set_setting", t.set_setting, nml, t.MASTER_TEMPO, "145 & <x>")
    step("set_setting again", t.set_setting, nml, t.MASTER_TEMPO, "146")
    step("set_setting missing", t.set_setting, nml, "No.Such", "1")
    step("undo", t.undo, str(nml))
    with open(nml, "a") as f:
        f.write(" ")
    step("undo changed", t.undo, str(nml))
    step("undo force", t.undo, str(nml), force=True)
    step("set_genres back", t.set_genres, {p: (b if b != 'A & "b" <c>' else b.strip(), a or "x") for p, (a, b) in genres.items()}, str(nml))
    step("set_colors back", t.set_colors, {p: (b, a or 1) for p, (a, b) in colours.items() if b}, str(nml))
    for mark in d.glob("*.written-sha1"):
        mark.unlink()
    step("undo no mark", t.undo, str(nml))
    step("undo no mark force", t.undo, str(nml), force=True)
    for _ in range(4):
        step("undo rest", t.undo, str(nml), force=True)
    writers_9b(step, log, t, collection, nml, paths, py)
    writers_9b2(step, log, t, nml, py)
    writers_tracks(step, log, t, nml, py)
    step("running_state", t.running_state)
    con = sqlite3.connect(collection.NATIVE_DB)
    try:
        log.append("guesses " + repr(con.execute("SELECT path, color FROM color_guess ORDER BY path").fetchall()))
        log.append("traktor_color " + repr(con.execute("SELECT path, traktor_color FROM tracks ORDER BY path").fetchall()))
    except sqlite3.Error as e:
        log.append(f"guesses {type(e).__name__}")
    print("\n".join(log))


HELPER_TEXTS = ["", "Hype 07", "Hype 7", " · Hype 12 ", "x·Hype 12", "a  ·  Hype 99\n", "Hype 12\nHype 34", "Hype １２",
                "Hype 123", "Love · Hype 05 · Hype 06", "\u3000Hype 01\u3000", "No cues · Hype 08\n\n", "Hype 0",
                "e\u0301 Hype 10", "\u1100\u1161\u11a8", "\uac00\u11a8", "A\u030a\u0327", "\u0344\u0f73\u1e9b\u0323",
                "\u212b\u2126 Ω", "\u0958\u2adc\U0001d15e", "q\u0307\u0323", "\u05b8\u05b9\u05b1\u0591\u05c3\u05b0"]


def writers_9b(step, log, t, collection, nml, paths, py):
    """sync, write_hype and set_track (stage 9b-1, second half) in every mode, and the helpers they lean on."""
    import hashlib
    import unicodedata

    from dj_track_analyzer import comments

    rnd = random.Random(9)
    texts = list(HELPER_TEXTS)
    text = nml.read_text(encoding="utf-8")
    texts += [t.html.unescape(v) for v in re.findall(r'(?:TITLE|ARTIST|COMMENT|RATING)="([^"]*)"', text)]
    alphabet = [chr(c) for c in (0x41, 0x65, 0x300, 0x301, 0x323, 0x327, 0x30a, 0x1100, 0x1161, 0x11a8, 0xac00,
                                 0x3099, 0x304b, 0x5b0, 0x591, 0xf71, 0xf72, 0x20, 0xb7)]
    texts += ["".join(rnd.choice(alphabet) for _ in range(rnd.randint(1, 8))) for _ in range(3000)]
    every = [chr(c) for c in range(0x110000) if not 0xd800 <= c < 0xe000]
    if py:
        nfc = lambda s: unicodedata.normalize("NFC", s)  # noqa: E731
        wh, has = comments.with_hype, lambda s: bool(comments.HYPE_RE.search(s))
    else:
        r = __import__("dj_track_analyzer.analysis", fromlist=["x"])._rust
        nfc, wh, has = r("traktor_nfc"), r("traktor_with_hype"), r("traktor_has_hype")
    h = hashlib.sha1()
    for s_ in texts + every:
        h.update(nfc(s_).encode("utf-8", "surrogatepass") + b"\0")
    log.append(f"nfc {len(texts) + len(every)} {h.hexdigest()}")
    log.append("hype " + repr([(has(s_), wh(s_, None), wh(s_ or None, 7), wh(s_, -3), wh(s_, 123)) for s_ in texts[:400]]))

    # tracks to work on, and an edited copy of the collection that has every case in it
    some = paths[::5]
    hype = {p: (i * 7) % 100 for i, p in enumerate(some)}
    ents = list(re.finditer(r"<ENTRY\b.*?</ENTRY>", text, re.S))
    new, at = [], 0
    for i, m in enumerate(ents):
        e = m.group(0)
        k = i % 9 if "<LOCATION" in e else -1
        if k == 1:  # old Hype left in Comment 2
            e = t._set_info_attr(e, "RATING", "No cues · Hype 04", python=True)[0]
        elif k == 2:  # tags edited since Traktor read them (an old stamp, a title the file doesn't have)
            e = t.set_entry_stamp(re.sub(r'TITLE="', 'TITLE="Edited ', e, count=1), "2001/2/3 400")
        elif k == 3:  # Hype already in Comment
            e = t._set_info_attr(e, "COMMENT", "Mine · Hype 33", python=True)[0]
        elif k == 4:  # no key, no stamp
            e = re.sub(r"<MUSICAL_KEY\b[^>]*></MUSICAL_KEY>", "", t.set_entry_stamp(e, None))
        elif k == 5:  # a stamp newer than the file
            e = t.set_entry_stamp(re.sub(r'TITLE="', 'TITLE="Renamed ', e, count=1), "2099/1/1 5")
        elif k == 6:  # only Hype in Comment 2
            e = t._set_info_attr(e, "RATING", "Hype 09", python=True)[0]
        new.append(text[at:m.start()] + e)
        at = m.end()
    edited = "".join(new) + text[at:]
    nml.write_text(edited, encoding="utf-8")
    step("edited", lambda python=False: len(edited))

    entries = [m.group(0) for m in re.finditer(r"<ENTRY\b.*?</ENTRY>", edited, re.S)][:400]
    for e in entries[:120]:
        lp = t.location_paths(t.attrs(re.search(r"<LOCATION\b[^>]*>", e).group(0))) if "<LOCATION" in e else []
        step("stamp_if_unchanged", t.stamp_if_unchanged, e, lp)
        if lp:
            step("tags_match", t.tags_match, e, lp[0])
            step("file_tags", t.file_tags, lp[0])
            step("file_genre", t.file_genre, lp[0])
    for e in entries[:60]:
        for name, v in (("RATING", ""), ("COMMENT", ""), ("GENRE", "x"), ("KEY", "")):
            step("_set_or_drop_info", t._set_or_drop_info, e, name, v)
    step("_set_or_drop_info no INFO", t._set_or_drop_info, '<ENTRY A="1"><LOCATION DIR="x"></LOCATION></ENTRY>', "GENRE", "")
    step("_set_or_drop_info twice", t._set_or_drop_info, '<ENTRY><INFO GENRE="a" GENRE="b"\tGENRE="c"></INFO></ENTRY>',
         "GENRE", "")

    n = str(nml)
    # write_hype
    step("write_hype dry", t.write_hype, hype, n, dry_run=True)
    step("write_hype comment2_only dry", t.write_hype, hype, n, dry_run=True, comment2_only=True)
    step("write_hype", t.write_hype, hype, n)
    step("write_hype again", t.write_hype, hype, n)
    step("write_hype other", t.write_hype, {p: v + 1 for p, v in hype.items()}, n)
    stale = re.sub(r'\sMODIFIED_(?:DATE|TIME)="[^"]*"', "", nml.read_text(encoding="utf-8"))
    nml.write_text(stale, encoding="utf-8")
    step("write_hype stale stamps", t.write_hype, {p: v + 1 for p, v in hype.items()}, n)
    step("write_hype empty", t.write_hype, {}, n)
    step("write_hype remove dry", t.write_hype, {}, n, dry_run=True, remove=True)
    step("write_hype remove", t.write_hype, {}, n, remove=True)
    step("write_hype comment2_only", t.write_hype, hype, n, comment2_only=True)
    step("tag writing on", t.set_setting, nml, t.TAG_WRITING, "1")
    step("write_hype tag writing", t.write_hype, hype, n)
    step("write_hype tag writing dry", t.write_hype, hype, n, dry_run=True)
    step("write_hype force", t.write_hype, hype, n, force=True)
    step("write_hype str", t.write_hype, {some[0]: "7"}, n, dry_run=True, force=True)

    # set_track (tag writing still on, then off)
    cur = {p: t.read_track(p, n) for p in paths[:40]}
    for i, p in enumerate(list(cur)[:30]):
        r = cur[p] or {}
        args = [dict(colour=(r.get("colour") or 0) % 7 + 1), dict(colour=r.get("colour")), dict(camelot="8A"),
                dict(camelot="12B", genre=""), dict(genre="Acid & <Trance>"), dict(hype=44), dict(hype=None),
                dict(colour=3, camelot="1A", genre="Techno", hype=12), dict(camelot="13X"), dict(genre=r.get("genre") or "")][i % 10]
        step(f"set_track {sorted(args)}", t.set_track, p, **args, nml=n, dry_run=i % 3 == 0)
        if i == 15:
            step("tag writing off", t.set_setting, nml, t.TAG_WRITING, "0")
    step("set_track missing", t.set_track, "/nowhere/z.mp3", colour=2, nml=n)
    step("set_track bool", t.set_track, paths[1], colour=True, nml=n, dry_run=True)

    # sync: every switch, held genres and colours
    held = paths[2::11]
    collection.set_hold("genre", {p: None for p in held[:20]})
    collection.set_hold("colour", {p: None for p in held[10:40]})
    step("sync dry", t.sync, n, dry_run=True)
    step("sync analysis dry", t.sync, n, dry_run=True, genres_from_analysis=True)
    step("sync overwrite dry", t.sync, n, dry_run=True, overwrite_colors=True, color_min_confidence=0.5)
    step("sync no colours dry", t.sync, n, dry_run=True, colors=False)
    step("sync no genres", t.sync, n, update_genres=False, colors=False, dry_run=True)
    step("sync no genres analysis", t.sync, n, update_genres=False, colors=False, dry_run=True, genres_from_analysis=True)
    step("sync no smartlists dry", t.sync, n, dry_run=True, make_smartlists=False)
    step("sync", t.sync, n, overwrite_colors=True)
    step("sync again", t.sync, n)
    step("sync analysis", t.sync, n, genres_from_analysis=True, overwrite_colors=True)
    collection.set_hold("genre", {p: None for p in held[:20]}, on=False)
    collection.set_hold("colour", {p: None for p in held[10:40]}, on=False)
    step("sync unheld", t.sync, n)
    for _ in range(3):
        step("undo 9b", t.undo, n, force=True)


def _nml_cues(text: str) -> dict:
    """path -> (bpm, grid START or None, [{ms, type, hotcue, name}]) for the gate's plans (the gate's own reading)."""
    from dj_track_analyzer import cues, traktor as t

    out = {}
    for e in re.findall(r"<ENTRY\b.*?</ENTRY>", text, flags=re.S):
        loc = re.search(r"<LOCATION\b[^>]*>", e)
        tm = re.search(r'<TEMPO\b[^>]*BPM="([^"]*)"', e)
        if not loc or not tm:
            continue
        ps = t.location_paths(t.attrs(loc.group(0)))
        if not ps:
            continue
        cs, grid = [], None
        for c in re.findall(r"<CUE_V2\b[^>]*>", e):
            a = t.attrs(c)
            if a.get("TYPE") == "4":
                grid = grid if grid is not None else float(a["START"])
            else:
                cs.append({"ms": float(a.get("START", 0)), "type": cues.CUE_TYPES.get(a.get("TYPE"), a.get("TYPE")),
                           "hotcue": int(a.get("HOTCUE", -1)), "name": a.get("NAME", "")})
        out[ps[0]] = (float(tm.group(1)), grid, cs)
    return out


def _cue_plans(info: dict, rnd) -> dict:
    """Approvals of every kind on the collection's tracks, deterministic."""
    from dj_track_analyzer import cues

    todo = {}
    for i, (p, (bpm, grid, cs)) in enumerate(sorted(info.items())):
        k = i % 12
        key = cues.NOGRID if k == 5 or grid is None else cues._grid_key(bpm + (0.5 if k == 7 else 0), grid)
        add, move, remove = [], [], []
        base = (grid or 0) + 60000
        for j in range(rnd.randint(0, 5)):
            a = {"name": rnd.choice(["Drop", "Break", "A & <b>", "Intro"]), "type": rnd.choice(["cue", "cue", "loop"]),
                 "ms": round(base + rnd.uniform(-30000, 120000), 3), "len_ms": rnd.choice([0.0, 7500.0])}
            if k in (2, 9) and j == 0:
                a["slot"] = rnd.randint(0, 8)
            if k == 3:
                a["hand"] = True
            if k in (1, 4):
                a["source"] = "Rekordbox"
            add.append(a)
        hot = [c for c in cs if c["hotcue"] >= 0]
        if hot and k in (0, 4, 6, 8):
            c = rnd.choice(hot)
            move.append({"hotcue": c["hotcue"], "from_ms": c["ms"] + (5 if k == 8 else 0.3), "to_ms": round(c["ms"] + 1234.5, 3)})
        if cs and k in (1, 6, 10, 11):
            c = rnd.choice(cs)
            remove.append({"hotcue": c["hotcue"], "type": c["type"] if c["type"] in cues.CUE_TYPES.values() else "cue",
                           "ms": c["ms"] + (3 if k == 11 else 0), "name": c["name"]})
        plan = {"add": add, "move": move, "remove": remove}
        if k in (3, 10):
            plan["renumber"] = True
        todo[p] = {"grid": key, "plan": plan, "bpm": bpm if k == 9 else None, "restore": k == 4}
    return todo


def writers_9b2(step, log, t, nml, py):
    """cues.apply's and gridfix.apply's NML edits (stage 9b-2), resolve on its own."""
    from dj_track_analyzer import cues, gridfix

    n = str(nml)
    rnd = random.Random(92)
    info = _nml_cues(nml.read_text(encoding="utf-8"))
    # resolve: fuzzed cues and plans
    for i in range(1500):
        ev = [{"ms": round(rnd.uniform(0, 300000), rnd.choice([0, 3, 6])), "type": rnd.choice(["cue", "cue", "loop", "load", None, "fade-in"]),
               "hotcue": rnd.choice([-1, 0, 1, 2, 3, 4, 5, 6, 7])} for _ in range(rnd.randint(0, 9))]
        if i % 3 == 0:  # cue points in time order
            pts = sorted((c for c in ev if c["type"] == "cue"), key=lambda c: c["ms"])
            for h, c in enumerate(pts):
                c["hotcue"] = h if h < 7 else -1
        plan = {"add": [{"name": f"n{j}", "type": rnd.choice(["cue", "loop"]), "ms": rnd.choice([rnd.uniform(0, 300000), rnd.randint(0, 300000)]),
                         "len_ms": 7500.0, **({"slot": rnd.randint(-1, 8)} if rnd.random() < 0.2 else {}),
                         **({"hand": True} if rnd.random() < 0.2 else {})} for j in range(rnd.randint(0, 6))]}
        if ev and rnd.random() < 0.5:
            c = rnd.choice(ev)
            plan["move"] = [{"hotcue": c["hotcue"], "from_ms": c["ms"] + rnd.choice([0, 0.5, 2]), "to_ms": rnd.uniform(0, 300000)}]
        if ev and rnd.random() < 0.5:
            c = rnd.choice(ev)
            plan["remove"] = [{"hotcue": c["hotcue"], "type": c["type"] or "cue", "ms": c["ms"] + rnd.choice([0, 0.5, 2]), "name": "x"}]
        if rnd.random() < 0.2:
            plan["renumber"] = True
        bpm = rnd.choice([126.0, 145.0, 174.0, 60.0, 128])
        try:
            r = repr(cues.resolve(ev, plan, bpm, python=py))
        except BaseException as e:  # noqa: BLE001
            r = f"raised {type(e).__name__}"
        log.append(f"resolve {i}: {r}")
    for odd in ([{"ms": float("nan"), "type": "cue", "hotcue": 0}], [{"ms": 1.0, "type": "cue", "hotcue": True}], [{"ms": 1}]):
        step("resolve odd", cues.resolve, odd, {"add": [{"name": "a", "type": "cue", "ms": 5.0, "len_ms": 0.0}]}, 126.0)

    todo = _cue_plans(info, rnd)
    saved = cues.todo_plans
    cues.todo_plans = lambda *a, **k: todo
    try:
        step("cues apply dry", cues.apply, n, dry_run=True)
        step("cues apply", cues.apply, n)
        step("cues apply again", cues.apply, n)
        odd = dict(list(todo.items())[:20])
        odd[next(iter(odd))] = {"grid": "x", "plan": {"add": [{"name": 3, "type": "cue", "ms": 1.0, "len_ms": 0.0}]}}
        todo.clear(); todo.update(odd)
        step("cues apply odd", cues.apply, n, dry_run=True)
    finally:
        cues.todo_plans = saved

    info = _nml_cues(nml.read_text(encoding="utf-8"))
    gp = {}
    for i, (p, (bpm, grid, cs)) in enumerate(sorted(info.items())):
        if grid is None and i % 5:
            continue
        k = i % 8
        shift = [12.5, -7.25, -(grid or 0) - 100, -500000.0, 0.0, 3, -(min([c["ms"] for c in cs] or [0]) + 1), 250.0][k]
        gp[p] = {"bpm": bpm + (0.01 if k == 7 else 0), "grid_ms": grid if grid is not None else 0.0, "shift_ms": shift}
    saved = gridfix.plans
    gridfix.plans = lambda *a, **k: gp
    try:
        step("grids apply dry", gridfix.apply, n, dry_run=True)
        step("grids apply", gridfix.apply, n)
        step("grids apply again", gridfix.apply, n)
    finally:
        gridfix.plans = saved
    for _ in range(3):
        step("undo 9b2", t.undo, n, force=True)


def writers_tracks(step, log, t, nml, py):
    """sync_tracks (stage 9b-2): moved files found by name and size, adds (odd titles, sizes, volumes), the ENTRIES
    count in odd forms, an odd-shaped plan (Python's code), and backups written and undone within one second."""
    import os

    n = str(nml)
    text = nml.read_text(encoding="utf-8")
    rnd = random.Random(93)
    found, gone = [], []  # (LOCATION tag, path) of files on disk; tags of entries made missing
    for k, e in enumerate(re.findall(r"<ENTRY\b.*?</ENTRY>", text, flags=re.S)):
        m = re.search(r"<LOCATION\b(?:[^>\x22]|\x22[^\x22]*\x22)*>", e)
        if not m:
            continue
        p = next((c for c in t.location_paths(t.attrs(m.group(0)), python=True) if os.path.isfile(c)), None)
        if p:
            found.append((m.group(0), p))
    tracks, moved = [], text
    for k, (tag, p) in enumerate(found):
        if k % 9:
            continue
        new_tag = tag.replace(' DIR="', ' DIR="/:gone/:', 1)  # the entry's file is now missing
        moved = moved.replace(tag, new_tag, 1)
        size = os.path.getsize(p)
        base = os.path.dirname(p) + ["/moved/", "/moved/", "/a/b/", "/"][k % 4] + os.path.basename(p)
        tracks.append({"path": base, "size": [size, size + 100, None, size + 10**7][k % 4], "artist": None, "title": None})
        if k % 27 == 0:  # two candidates: ambiguous
            tracks.append({"path": os.path.dirname(p) + "/dup/" + os.path.basename(p), "size": size, "artist": "x", "title": "y"})
    root = os.path.dirname(found[0][1]) if found else "/Users/x"
    odd_titles = [None, "", 'A & "b" <c>', "東京", "e\u0301", "  "]
    for k in range(40):
        place = [root + "/new/", "/Volumes/NoSuchDrive/m/", "/Volumes/NoSuchDrive", "C:\\Music\\", "relative/", root + "/"][k % 6]
        name = ["t%d.mp3" % k, ".hidden%d" % k, "noext%d" % k, "a.b.c%d.flac" % k, "x&<\"%d>.m4a" % k][k % 5]
        tracks.append({"path": place + name, "title": odd_titles[k % 6], "artist": [None, "", "Art & <ist>"][k % 3],
                       "size": [None, 0, 1023, 1024, 5 * 1024 * 1024 + 7, -1, -1025, 2**62][k % 8]})
    tracks.sort(key=lambda r: r["path"])
    nml.write_text(moved, encoding="utf-8")
    step("tracks dry", t.sync_tracks, n, dry_run=True, tracks=tracks)
    step("tracks", t.sync_tracks, n, tracks=tracks)
    step("tracks again", t.sync_tracks, n, tracks=tracks)
    step("tracks no relink", t.sync_tracks, n, tracks=tracks[:5], relink=False)
    step("tracks none", t.sync_tracks, n, tracks=[], relink=False)
    odd = [dict(tracks[0], title=5), dict(tracks[1], size=True)] + tracks[2:6]
    step("tracks odd", t.sync_tracks, n, tracks=odd, dry_run=True)
    step("tracks surrogate", t.sync_tracks, n, tracks=[dict(tracks[0], path=root + "/x\udcff.mp3")], relink=False)
    for k in range(4):
        step("undo tracks", t.undo, n, force=True)
    # the ENTRIES count in odd forms (moved text again, so there is something to add)
    head = re.search(r"<COLLECTION\b[^>]*>", moved)
    for k, h in enumerate(['<COLLECTION ENTRIES="\uff11\uff12">', '<COLLECTION xENTRIES="5" ENTRIES="7">',
                           '<COLLECTION ENTRIES="7" ENTRIES="9">', '<COLLECTION ENTRIES="x">', '<COLLECTION_ ENTRIES="1">',
                           '<COLLECTION>', '<COLLECTION ENTRIES="1_0">']):
        if not head:
            break
        nml.write_text(moved[:head.start()] + h + moved[head.end():], encoding="utf-8")
        step(f"tracks entries {k}", t.sync_tracks, n, tracks=tracks[-6:], relink=False)
    nml.write_text(moved.replace("</COLLECTION>", "", 1), encoding="utf-8")
    step("tracks no end", t.sync_tracks, n, tracks=tracks[-6:], relink=False, dry_run=True)
    nml.write_text(text, encoding="utf-8")
    # backups within one second: write, write (-2), undo, undo, write: the new one must sort last
    for k in range(3):
        step(f"same second {k}", t.sync_tracks, n, tracks=tracks[-3 - k:], relink=False)
    step("same second undo", t.undo, n, force=True)
    step("same second undo", t.undo, n, force=True)
    step("same second write", t.sync_tracks, n, tracks=tracks[-1:], relink=False)
    log.append("backups " + repr(sorted(re.sub(r"\d{8}-\d{6}(-\d+)?", "<T>", b.name) for b in nml.parent.glob("collection.nml.*"))))
    for k in range(3):
        step("same second undo", t.undo, n, force=True)
    nml.write_text(text, encoding="utf-8")


def check_offsets(plant: str | None) -> int:
    """audio_offset's probe (stage 9b-2): crates/audio's against ffprobe on every MP3/m4a/mp4 in the collection (both
    calls on each, so each kind also meets the other's question) and odd files."""
    import os

    from dj_track_analyzer import analysis, traktor as t

    if analysis._rust("probe_offset") is None:
        print("audio_offset: the module has no ffmpeg feature: nothing to check (ffprobe stays)")
        return 0
    paths = sorted(p for p in t.collection_tracks(str(t.find_collection()))[1]
                   if os.path.splitext(p)[1].lower() in (".mp3", ".m4a", ".mp4"))
    with tempfile.TemporaryDirectory() as tmp:
        odd = []
        for name, data in [("empty.mp3", b""), ("text.mp3", b"hello"), ("junk.m4a", bytes(range(256)) * 40)]:
            (Path(tmp) / name).write_bytes(data)
            odd.append(str(Path(tmp) / name))
        odd.append(str(Path(tmp) / "missing.mp3"))
        n = bad = 0
        kinds = {}
        for p in paths + odd:
            for packet in (False, True):
                mine, ref = t._probe(p, packet), t._probe(p, packet, python=True)
                if plant == "nml-offset" and n == 7:
                    mine = (mine[0], mine[1] + "1") if mine else ("1", "1")
                n += 1
                if mine != ref:
                    bad += 1
                    if bad <= 12:
                        print(f"  DIFF {p} packet={packet}\n    rust   {mine}\n    ffprobe {ref}")
                if packet == (os.path.splitext(p)[1].lower() != ".mp3"):
                    kinds[repr(ref)] = kinds.get(repr(ref), 0) + 1
    print(f"audio_offset: {n - bad} of {n} probes identical ({len(paths)} files + {len(odd)} odd; "
          f"{len(kinds)} distinct answers)" + (f", planted {plant}" if plant else ""))
    return 1 if bad else 0


def html_unescape(s: str) -> str:
    import html

    return html.unescape(s)


def check_writers(plant: str | None) -> int:
    import os
    import subprocess
    import sys

    from dj_track_analyzer import analysis, traktor as t

    if analysis._rust("traktor_save") is None:
        print("nml writers: the module has no stage 9b part: nothing to check")
        return 1
    real = t.find_collection()
    logs = {}
    with tempfile.TemporaryDirectory() as tmp:
        for mode in ("rust", "python"):
            d = Path(tmp) / mode / real.parent.name
            d.mkdir(parents=True)
            for f in ("collection.nml", "Traktor Settings.tsi"):
                shutil.copy2(real.parent / f, d / f)
            home = Path(tmp) / mode / "home"
            home.mkdir()
            for f in ("collection.db", "settings.json", "my_colors.json"):
                if (analysis.HOME / f).exists():
                    shutil.copy2(analysis.HOME / f, home / f)
            env = dict(os.environ, TRACK_ANALYZER_HOME=str(home), TRACK_ANALYZER_TRAKTOR_CLOSED="1")
            out = subprocess.run([sys.executable, __file__, "--writers-run", mode, str(d)], env=env,
                                 capture_output=True, text=True)
            if out.returncode:
                print(out.stderr[-2000:])
                return 1
            logs[mode] = out.stdout.splitlines()
            if os.environ.get("CHECK_LOG_DIR"):
                Path(os.environ["CHECK_LOG_DIR"], f"{mode}.log").write_text(out.stdout)
    mine, ref = logs["rust"], logs["python"]
    if plant == "nml-write":
        i = next(k for k, ln in enumerate(mine) if ln.startswith("  collection.nml ") and k > 20)
        mine[i] = mine[i][:20] + chr(ord(mine[i][20]) ^ 1) + mine[i][21:]
    if plant == "nml-hype":
        i = next(k for k, ln in enumerate(mine) if ln.startswith("write_hype stale stamps:"))
        mine[i] = mine[i].replace("'restamped': ", "'restamped': 1", 1)
    if plant == "nml-cues":
        i = next(k for k, ln in enumerate(mine) if ln.startswith("cues apply:"))
        mine[i] = mine[i].replace("'cues_moved': ", "'cues_moved': 1", 1)
    if plant == "nml-tracks":
        i = next(k for k, ln in enumerate(mine) if ln.startswith("tracks:"))
        mine[i] = mine[i].replace("'relinked': ", "'relinked': 1", 1)
    if plant == "nml-backup":
        i = next(k for k, ln in enumerate(mine) if ln.endswith(" True"))
        mine[i] = mine[i][:-4] + "False"
    bad = [(a, b) for a, b in zip(mine, ref) if a != b] + ([("len", "")] if len(mine) != len(ref) else [])
    for a, b in bad[:12]:
        print(f"  DIFF\n    rust   {a[:300]}\n    python {b[:300]}")
    steps = sum(not ln.startswith("  ") for ln in ref)
    print(f"nml writers: {len(ref) - len(bad)} of {len(ref)} log lines identical ({steps} steps)"
          + (f", planted {plant}" if plant else ""))
    return 1 if bad else 0


if __name__ == "__main__":
    import sys

    if sys.argv[1:2] == ["--writers-run"]:
        writers_run(sys.argv[2], Path(sys.argv[3]))
