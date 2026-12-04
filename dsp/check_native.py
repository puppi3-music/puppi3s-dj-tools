"""Stage 14-2 (docs/RUST.md): the commands the Rust binary (crates/app) runs itself, against the Python app.

Both run the same command sequence, each in its own copy of data/ (collection.db, settings.json, the models'
label files; cache.db where a group needs it), and must print the same stdout, stderr and exit code (the copies'
folders normalised). After each group the copies must match: every file under the mini library byte for byte,
every table of collection.db (file times normalised: the two runs are seconds apart), and the cache rows re-keyed
to each copy's own files.

Groups:
- collection: styles, stats, export (default and given paths), hold (list, hold, release, no match, too many);
- tags: tag and untag (dry runs, writes, again with nothing to change, several fields, --multi, folders) on a mini
  library of 8 tracks copied from the collection, with cache rows seeded under the copies' keys.
- edit: edit (list, show, set, clear, undo-like set + clear, bad values, dry runs) on the names group's mini library
  and Traktor copy: hype only with and without a Hype in Comment, Traktor writing tags, a tempo view, Traktor
  running / closed / unclear, --no-traktor, the collection gone (BPM cleared: its log line).
- regenre: regenre on the tags group's mini library: the shipped rules and a user dj_genres.json, a trained own-genre
  model (both, mine, too few examples to be used), a hand-set genre put back, a file gone, the model removed.
- hype: hype (find with every filter, --json, limits), hype --traktor (dry runs, writes, again, --remove,
  --clean-comment2) on the whole collection with its cache and a copy of the Traktor collection: Traktor running,
  writing tags (refused, dry run, --force), a tempo view, a hand hype (and one for a path gone from the library), the
  collection missing or not found, too few cache hits.
- set: set on the whole collection with a planted 40-entry playlist, a copy of Traktor's History and the 145 BPM
  view: every arc form and its errors, the filters, --start/--end, a pool of exactly 25, --arc mine, --tempo,
  --traktor writes / replace / --remove, Traktor running, the collection or collection.db gone.
- crates: crates on the set group's setup: the shown limit (0, negative, more than there are), the hype rules, every
  pool filter and its errors, the 145 BPM view, --traktor writes / again / --remove (per view), Traktor running, the
  collection or collection.db gone.
- tempo: tempo status / report (text, --json, limits) / export / nml / load / native on the whole collection with a
  copy of Traktor's collection and the 145 BPM view: a view with no analysis (made empty, as Python does), Traktor's
  clock in its settings, writing tags (refused, dry run, --force), Traktor running, a view already loaded, the
  collection or collection.db gone. The views' databases and tempo-loaded.json aren't compared (only the outputs).
- traktor: traktor (dry run, write, again, the options' combinations, --genres-from-analysis with genres set by hand,
  held genres and colours, --color-min-confidence) and --undo (none left, Traktor saved since, --force) on the whole
  collection and a copy of Traktor's collection: Traktor running, a tempo view loaded in it, --nml, the collection or
  collection.db gone.
- names: names and names --undo on the mini library with artist/title taken out of 5 copies, against a copy of the
  Traktor collection whose entries point at the copies: Traktor running (a pgrep that says so), closed, can't tell
  with TRACK_ANALYZER_TRAKTOR_CLOSED=1, a tempo view loaded in it, a name changed since. The entries' stamps and the
  backups' times are normalised (the copies' mtimes differ between the runs).

- rbsync / rbcopy: sync and sync --copy with Rekordbox chosen, on a writable copy of the real master.db (its ANLZ
  files copied too; the real one is only read) and a copy of Traktor's collection as the copy's source: previews,
  writes, undo (none left, changed since, --force, another app's record), a moved track relinked, 10 tracks
  uncoloured, grid fixes and cue approvals (one on a grid changed since), a written approval put back, a saved
  sample copied into the sampler, 5 tracks Rekordbox lacks, Traktor's grids moved, --nml as master.db, master.db
  or the collection gone. Both sides run on one clock (TRACK_ANALYZER_REKORDBOX_CLOCK, a minute a case: IDs,
  stamps and backups agree) with a HOME of their own (the sampler's copies); master.db's tables are compared (its
  bytes differ: SQLCipher's IVs), every other file byte for byte.

- rbhype / rbset / rbcrates / rbtempo / rbtraktor / rbnames / rbedit: those commands with Rekordbox chosen, on the
  rbsync home and clock (names and edit on the mini library, with a copy of master.db whose rows for the tracks
  point at their copies): writes, again, undo, Rekordbox running, master.db gone, --playlist from Rekordbox's own
  playlists, a tempo view loaded (and changed in Rekordbox meanwhile), a track Rekordbox lacks.

- grids: grids check / show / apply on 20 tracks in a Traktor collection of their own (their cue bars seeded, one
  stem file and a .tsi pointing at it): workers 1-4, --rescan, a grid made late, a BPM off, an m4a and a 48 kHz MP3,
  junk, a file gone, approvals (one on a grid changed since), Traktor running; cache.db's gridcheck and audio_offset
  rows compared too. rbgrids: show and apply with Rekordbox chosen, --nml reading Traktor's.

- rbmix (stage 14-3c-3c): `analyze --tracklist` and `scan --traktor` with Rekordbox chosen, on the mix group's
  recording and copies and a copy of master.db holding only those, with History playlists of its own (RBMIX).

- gtrain (stage 14-3c-4): train (your genres) on the whole collection and its cache: a folder of example symlinks
  beside the copy (@x: three genres, a playlist of a fourth with a relative entry and a missing file, a hidden file,
  a text file, junk, a broken link; two examples left to decode), one genre only, not a folder, --use before and
  after training (not ready, few examples), the tempo views, --by-tag, Traktor's Genre field and playlists (and one
  missing, a tempo view loaded), too few scanned tracks besides the examples. The saved bundle, the cache rows and
  the views' genre columns compared too.

- clips (stage 14-3d): clips (previews: dry run, made, again over stray earlier ones; --pick: suggestions and own
  ranges, again, --force --dry-run, next to the video; every --pick error, a clip past the video's end, an older or
  malformed analysis, recording times only, no suggestions, the analysis or video missing, a video ffprobe can't read)
  and clips describe (a folder of an editor's clips: two cut from the video, found by sound, one of noise; --at, --json,
  --offset, --save; no tracklist with --recording; not a mix, no recording, no clip, no clips, --at and --offset typos, a
  clip with no sound), the real model files linked, on media made once into the gate cache (a 190 s crossfade of 3 tracks and a 204 s video with it
  from 0:14) linked beside the copy, the analyses written there. Clips are compared by ffprobe's streams; the saved
  analysis too.

- webread (stage 14-4a): the web page's read-only routes, both servers at once on free ports, each on its own copy
  (WEBREAD_SETUP), the Python one inside traktor.python_only(); every WEBREAD request answered by both and compared
  (status, content type, the JSON with the copy as HOME, other bodies by sha256), then the route coverage: Starlette's
  routes against the binary's table (DJTA_WEB_ROUTES=1); a route missing or ported without a case fails.
- webwrite (stage 14-4b): the write routes the same way, in order on each server's own copy, with "!actions" between
  requests (the pgrep answer, the file dialog's answer, a copy of master.db) and "@state" snapshots of the copy (collection.db's
  tables, the collection and its backups, master.db's tables, settings, the last-written notes, the saved samples, what
  was shown in the file manager and asked of the file dialog: both are fakes on PATH).
- webmedia (stage 14-4c): the media routes the same way, in order: a saved mix's recording and a track for the
  player (Range requests: one, several merged, multipart, bad and unsatisfiable ones, If-Range; Content-Length,
  Content-Range, ETag and Last-Modified compared, a made file's ETag and time masked), the player's FLAC with Traktor's
  offset in front, the stretched one (Rubber Band R3 in pieces) and its ratio, loops cut as float WAV (stretched too),
  the detailed waveform's windows, the loop ideas' parts (Demucs), standalone pieces exported beside a recording made
  in the copy, dropped mixes uploaded; bodies by sha256 (a multipart boundary masked), "@state" the made files.

A case is an argv, or (env, argv) with extra environment, or a "!action" done to both copies between commands.
Every run gets a pgrep that answers "not running" unless its env says PGREP=<exit code>.

Spy: the Rust runs get a Python that doesn't exist, so a command handed off instead of run natively fails its case.
The plant `native` changes one Rust answer.
"""
from __future__ import annotations

import hashlib
import json
import os
import random
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "data"
PLANTS = ("native",)
NO_PYTHON = "/nonexistent/python"
VERSION = "effnet-bs64-1/v2-main"

COLLECTION = [
    ["styles"], ["stats"], ["stats", "--native"], ["export"], ["export", "@/out.csv"], ["export", "@/sub/dir/x.csv"],
    ["hold"], ["hold", "--genre", "zzzz-no-such"], ["hold", "--genre", "a"], ["hold", "--colour", "@T0"], ["hold"],
    ["hold", "--genre", "@T1"], ["hold"], ["hold", "--colour", "@T0", "--release"], ["hold", "--release", "--genre", "zz"],
    ["hold", "--genre", "@T1", "--release"], ["hold"],
]
TAGS = [
    ["tag", "--dry-run"], ["untag", "--dry-run"], ["tag"], ["tag"], ["tag", "--fields", "genre,bpm,camelot", "--multi"],
    ["tag", "--fields", "key", "--min-score", "0.3"], ["tag", "--dry-run", "--multi", "--multi-ratio", "0.2", "--max-genres", "2"],
    ["tag", "@lib/@F0"], ["untag", "@lib/@F0", "--dry-run"], ["untag", "@lib/@F0"], ["untag", "--dry-run"], ["untag"], ["untag"],
    ["hold", "--genre", "@T1"], ["tag", "--fields", "genre,bpm"], ["untag"],
]
NAMES = [
    ["names", "--dry-run"], ["names", "--undo", "--dry-run"], ["names", "--undo"],
    ({"PGREP": "0"}, ["names"]), ({"PGREP": "0"}, ["names", "--dry-run"]),
    "!tempo", ["names"], ["names", "--dry-run"], "!notempo",
    ({"PGREP": "2", "TRACK_ANALYZER_TRAKTOR_CLOSED": "1"}, ["names"]), ["names"], ["names", "--dry-run"],
    ["names", "--undo", "--dry-run"], "!retitle", ({"PGREP": "0"}, ["names", "--undo"]), "!tempo", ["names", "--undo"],
    "!notempo", ["names", "--undo"], ["names", "--undo"], ["names"], ["names", "--undo"],
]
EDIT = [
    ["edit"], ["edit", "zzzz-no-such"], ["edit", "@T0"], ["edit", "--colour", "Red"], ["edit", "@T0", "--colour", "9"],
    ["edit", "@T0", "--bpm", "500"], ["edit", "@T0", "--key", "H#"], ["edit", "@T0", "--colour", "Red", "--dry-run"],
    ["edit", "@T0", "--colour", "2", "--key", "Am"], ["edit", "@T0"], ["edit", "@T0", "--colour", "2", "--key", "Am"],
    ["edit", "@T1", "--genre", "Acid House", "--hype", "7", "--bpm", "128.4"], ["edit"], ["edit", "@T1"],
    ["edit", "@T1", "--genre", "Acid House", "--dry-run"], ["edit", "@T1", "--genre", "Techno"],
    ["edit", "@T1", "--clear", "genre", "--clear", "hype", "--clear", "bpm"], ["edit", "@T1"],
    ["edit", "@T0", "--clear", "colour"], ["edit", "@T0", "--colour", "Blue", "--clear", "colour"],
    ["edit", "@T0", "--clear", "key"], ["edit", "@T2", "--hype", "5"], ["edit", "@T2", "--bpm", "126", "--hype", ""],
    "!hypecomment", ["edit", "@T2", "--hype", "5", "--dry-run"], ["edit", "@T2", "--hype", "5"], ["edit", "@T2", "--clear", "hype"],
    "!tempo", ["edit", "@T2", "--hype", "6"], ["edit", "@T0", "--key", "3B"], "!notempo",
    "!tagwrite", ["edit", "@T2", "--hype", "8"], ["edit", "@T2", "--hype", "8", "--genre", "Trance"], "!notagwrite",
    ({"PGREP": "0"}, ["edit", "@T0", "--key", "3B"]), ({"PGREP": "0"}, ["edit", "@T0", "--key", "3B", "--dry-run"]),
    ({"PGREP": "2", "TRACK_ANALYZER_TRAKTOR_CLOSED": "1"}, ["edit", "@T0", "--key", "3b"]),
    ["edit", "@T3", "--no-traktor", "--key", "4A", "--colour", "magenta"], ["edit", "@T3", "--bpm", "140"],
    "!nonml", ["edit", "@T3", "--genre", "House"], ["edit", "@T3", "--clear", "bpm"], ["edit", "@T3", "--clear", "genre"],
    "!nml", ["edit", "@T3", "--clear", "colour"], ["edit"],
]
REGENRE = [
    ["regenre"], ["regenre"], "!rules", ["regenre"], ["regenre"], "!norules", ["regenre"],
    "!model", ["regenre"], ["edit", "@T1", "--genre", "Techno"], ["regenre"], "!mine", ["regenre"], "!few", ["regenre"],
    "!gone", ["regenre"], "!nomodel", ["regenre"], ["stats"],
    # stage 15-2: a collection.db from before the genre switch (moved over), a 1.x .joblib model, a genre named as
    # one of ml._enc's tags (its counts a __dict__)
    "!model", ["regenre"], "!oldcols", ["regenre"], "!oldcols", ["stats"], "!jmodel", ["regenre"], ["regenre"],
    "!tagmodel", ["regenre"], "!nomodel", ["regenre"],
]
KEYS = [  # on 20 tracks; --workers above 1 finish in any order: their progress lines compared as a set
    "!nocnn", ["keys", "--workers", "1"], ["keys"], ["keys", "--json", "--show", "3"], "!nocnn",
    ["keys", "--workers", "3", "--json"], ["keys", "--show", "-2"], "!broken", ["keys", "--rescan", "--workers", "4"],
    ["keys", "--json"], ["keys", "--rescan", "--workers", "1", "--show", "0"], ["keys", "--workers", "2"],
]
GRIDS = [  # on 20 tracks in a Traktor collection of their own, their cue bars seeded, one with its stem file
    "!gnml", ["grids", "show"], ["grids", "show", "@G0"], ["grids", "check", "--workers", "1"], ["grids", "check"],
    ["grids", "show", "zz-no-such-track"], ["grids", "show", "."], ["grids", "check", "--nml", "@/none.nml"],
    ["grids", "apply"], "!godd", ["grids", "check", "--workers", "3"], ["grids", "show", "@GS"], ["grids", "show", "@GM"],
    ["grids", "show", "@GD"], ["grids", "check", "--rescan", "--workers", "2"], "!gplan", ["grids", "apply", "--dry-run"],
    ({"PGREP": "0"}, ["grids", "apply"]), ["grids", "apply"], ["grids", "apply"], ["grids", "check", "--workers", "4"],
    ["grids", "show", "@GS"],
]
CUETRAIN = [  # cues train on 36 cued tracks in a Traktor collection of their own, bars and waves seeded but for 3
    # (measured on both sides); each train's saved bundle is compared too (trained_at masked). Too few tracks; train with
    # 2 workers (the starter learned from these tracks: the switch isn't measured); --use both; then the copies retitled,
    # so the starter's hashes miss them and the switch is measured on them; --use auto
    "!tnml", "!tfew", ["cues", "train", "--nml", "@/few.nml"], ["cues", "train", "--workers", "2"], ["cues", "switch"],
    ["cues", "train", "--use", "both"], ["cues", "switch"], "!thash", ["cues", "train", "--use", "auto"], ["cues", "switch"],
]

COLORS = [  # on the whole collection, its cache and a copy of the Traktor collection, the model files linked in (their
    # heads count as there), the starter only, then your model; the 145 and 165 BPM views with their caches
    "!full", "!colmodels", ["colors", "switch"], ["colors", "switch", "--use", "mine"], ["colors", "switch", "--use", "starter"],
    "!colown", ["colors", "switch"], ["colors", "switch", "--use", "both"], "!colviews", ["colors", "switch", "--use", "mine"],
    ["colors", "switch", "--use", "auto"], ["colors", "switch"],
    ["colors", "review"], ["colors", "guessed"], "!colguess", ["colors", "guessed"], ["colors", "guessed", "--accept", "zzzz-no-such"],
    ["colors", "guessed", "--accept", "@G0"], ["colors", "guessed"], ["colors", "guessed", "--accept", "e"],
    ["colors", "guessed", "--accept", " ALL "], ["colors", "review", "--kept"], ["colors", "review", "--kept", "--keep", "zzzz-no-such"],
    ["colors", "review", "--kept", "--keep", "e"], ["colors", "review", "--kept", "--keep", "@K0"], ["colors", "review", "--kept"],
    ["colors", "review"], ["colors", "review", "--json"], ["colors", "review", "--apply", "--dry-run"],
    ["colors", "review", "--track", "@D0"], ["colors", "review", "--apply", "--track", "/nowhere/x.mp3"],
    ["colors", "review", "--apply", "--track", "@DK"], ({"PGREP": "0"}, ["colors", "review", "--apply"]),
    ["colors", "review", "--apply", "--min-gap", "2", "--min-confidence", "0.5", "--dry-run"], ["colors", "review", "--apply"],
    ["colors", "review"], ["colors", "review", "--apply"], "!colplan", ["colors", "review"],
    ["colors", "review", "--apply", "--planned", "--dry-run"], ["colors", "review", "--apply", "--planned"], ["colors", "review", "--kept"],
    ["colors", "review", "--kept", "--forget", "@K0"], ["colors", "review", "--apply", "--track", "@D0", "--dry-run"],
    ["colors", "review", "--apply", "--track", "@D0", "--track", "@D1"], ["colors", "review", "--planned"],
    "!tempo", ["colors", "review"], ["colors", "review", "--apply", "--yes"], ["colors", "guessed"], "!notempo",
    ["colors", "review", "--nml", "@/none.nml"], ["colors", "guessed", "--nml", "@/none.nml"],
    # Rekordbox chosen (stage 14-6): its colours read, the review and its writes into a copy of master.db
    "!rb", ["colors", "review"], ["colors", "guessed"], ["colors", "review", "--apply", "--dry-run"],
    ({"PGREP": "0"}, ["colors", "review", "--apply", "--yes"]), ["colors", "review", "--apply", "--yes"], ["colors", "review"],
    ["colors", "review", "--kept"],
]

COLORTRAIN = [  # colors train on 42 coloured tracks (6 per colour) copied into a library of their own, their cache rows
    # seeded, in a Traktor collection pointing at the copies; each train's saved bundle compared too (trained_at masked).
    # Too few; --no-deep; the deep pass with nothing to do (the starter learned from these: the switch isn't measured);
    # --use both; then 34 copies retitled so the starter's hashes miss them: the switch measured, --use auto
    "!colmodels", "!tfew", ["colors", "train", "--nml", "@/few.nml"], ["colors", "train", "--no-deep"], ["colors", "switch"],
    ["colors", "train"], ["colors", "switch"], ["colors", "review"], ["colors", "train", "--use", "both"], ["colors", "switch"],
    "!thash", ["colors", "train", "--use", "auto", "--refresh-views"], ["colors", "switch"], ["colors", "review", "--apply", "--dry-run"],
    ["colors", "train", "--use", "starter"], ["colors", "guessed"],
]
COLDEEP = [  # stage 15-4e, real models on the colortrain setup: the deep listening pass (colors.extract_deep) and the
    # tracks colors train decodes for their embedding; colors apply's scan analysing new tracks. !deepdrop: a copy gone,
    # 2 without cache rows, one without its deep row, one with MAEST's embedding cleared, one without a mood, one
    # without an extra, one without instruments; --no-deep decodes the 2 (and skips the gone one), then the deep pass
    # over all with 1 worker, 3 more deep rows gone for explain with 2 workers; !deepnml: only the copies' entries,
    # 3 of them uncoloured and their deep rows gone; !deepnew: 2 tracks new to the scan (rows and cache gone)
    "!colmodels", "!deepdrop", ["colors", "train", "--no-deep"], ["colors", "train", "--workers", "1"],
    "!deepdrop2", ["colors", "explain", "--workers", "2"], "!colafresh", "!deepnml", "!deepnew",
    ["colors", "apply", "--dry-run", "--workers", "1"], "!deepnew", ["colors", "apply", "--workers", "2"],
    ["colors", "apply", "--dry-run"],
]
TSCAN = [  # stage 15-4f, real models and Rubber Band on 4 copies in a Traktor collection of their own: the 145 BPM view
    # scanned on one worker, again (nothing new), a copy's Traktor BPM changed and another copy touched (same audio) on
    # two workers, refresh, a copy gone from the normal scan and another's file deleted, a 150 BPM view refreshed before
    # it exists and scanned with --rescan, the style models missing; the views' databases and caches compared
    "!colmodels", "!colown", "!scannml", ["tempo", "scan", "--workers", "1", "--nml", "@/collection.nml"], ["tempo", "status"],
    ["tempo", "scan", "--nml", "@/collection.nml"], "!tscanbpm", ["tempo", "scan", "--workers", "2", "--nml", "@/collection.nml"],
    ["tempo", "refresh"], ["tempo", "report", "--limit", "3"], "!tscangone", ["tempo", "scan", "--workers", "1", "--nml", "@/collection.nml"],
    ["tempo", "refresh", "--bpm", "150"], ["tempo", "scan", "--bpm", "150", "--rescan", "--workers", "2", "--nml", "@/collection.nml"],
    "!colanostyle", ["tempo", "scan", "--nml", "@/collection.nml"],
]
LEXICON = [  # stage 15-4f: tempo load / native --lexicon against a stand-in Local API on localhost:48624 (the group's two
    # sides one after the other: one port; every request it gets is logged in the side's folder and compared), on the
    # whole collection and the real 145 BPM view: Lexicon not running, both already normal, a dry run, Traktor running,
    # the view into Traktor and Lexicon, again, at another BPM, edits in Lexicon meanwhile, Traktor alone back with
    # Lexicon's note, busy answers, the smartlist folder deleted by hand, an API error halfway (the folder), a plain-text
    # error, no library to back up
    "!lexoff", "!full", "!view145", ["tempo", "load", "--lexicon"], "!lexon", ["tempo", "native", "--lexicon"],
    ["tempo", "load", "--lexicon", "--dry-run"], ({"PGREP": "0"}, ["tempo", "load", "--lexicon"]), ["tempo", "load", "--lexicon"],
    ["tempo", "status"], ["tempo", "load", "--lexicon"], ["tempo", "load", "--lexicon", "--bpm", "150"], "!lexedit",
    ["tempo", "native"], ["tempo", "native", "--lexicon", "--dry-run"], "!lexbusy", ["tempo", "native", "--lexicon"],
    ["tempo", "native", "--lexicon"], ["tempo", "load", "--lexicon"], "!lexnofolder", ["tempo", "native", "--lexicon"],
    "!lexfail", ["tempo", "load", "--lexicon"], ["tempo", "status"], ["tempo", "native", "--lexicon"], "!lexraw",
    ["tempo", "load", "--lexicon"], "!lexnolib", ["tempo", "load", "--lexicon"], "!lexlib", ["tempo", "native", "--lexicon"],
    ["tempo", "native", "--lexicon", "--dry-run"], "!lexoff",
]
COLEXPLAIN = [  # colors explain on the whole collection, its cache and a copy of the Traktor collection: without the
    # model files, with them; then Traktor's History, a broken history file, a short one, an empty one, a hidden one;
    # a 40-entry playlist and a playlist named with XML entities; too few colours; --nml gone; --use ignored
    "!full", ["colors", "explain"], "!colmodels", ["colors", "explain"], ["colors", "explain", "--json"],
    "!history", "!colxhist", ["colors", "explain"], ["colors", "explain", "--json"], "!crate", "!colxlist",
    ["colors", "explain", "--json", "--use", "mine"], ["colors", "explain"], "!colxfew", ["colors", "explain", "--nml", "@/few.nml"],
    ["colors", "explain", "--nml", "@/none.nml"],
    "!rb", ["colors", "explain"], ["colors", "explain", "--json"],  # Rekordbox chosen: master.db's plays, playlists, History
]
COLAPPLY = [  # colors apply on the whole collection, its cache and a copy of the Traktor collection, rows and cache keys
    # as the files are now, 16 entries uncoloured (one COLOR="0", one "9"), so the scan finds nothing new: without the
    # model files (no predictions), with them: dry runs, Traktor running, the confidence bar, writes, again; the scan's
    # cleanups (a Syncthing copy, a decomposed duplicate, a gone file, a hand BPM); your model; a tempo view loaded
    # (refused after the scan), --nml gone, the style models missing
    "!full", "!colafresh", "!colauncol", ["colors", "apply", "--dry-run"], "!colmodels", ["colors", "apply", "--dry-run"],
    ({"PGREP": "0"}, ["colors", "apply"]), ({"PGREP": "0"}, ["colors", "apply", "--dry-run"]),
    ["colors", "apply", "--dry-run", "--min-confidence", "0.6"], ["colors", "apply", "--min-confidence", "0.9"],
    ["colors", "apply"], ["colors", "apply"], "!colauncol", "!colascan", ["colors", "apply", "--dry-run"], "!colown",
    ["colors", "apply", "--min-confidence", "0"], "!colauncol", "!tempo", ["colors", "apply"], "!notempo",
    ["colors", "apply", "--nml", "@/none.nml"],
    "!rb", ["colors", "apply", "--dry-run"], ({"PGREP": "0"}, ["colors", "apply"]), ["colors", "apply"], ["colors", "apply"],
    "!colanostyle", ["colors", "apply", "--dry-run"],
]

ANALYZE = [  # one track: its JSON, a timeline, --out, a missing file, junk and a clip too short (made by !scanfiles)
    "!colmodels", ["analyze", "@A0"], ["analyze", "@A1", "--segments", "20"], ["analyze", "@A0", "--out", "@/out/a.json"],
    ["analyze", "@lib/nope.mp3"], "!scanfiles", ["analyze", "@lib/formats/junk.flac"], ["analyze", "@lib/formats/short.flac"],
    ["analyze", "@lib/formats/copy.m4a"],
]
HIST = "@/user/Documents/Native Instruments/Traktor 4.5.0/History/history_2026y10m12d_17h00m00s.nml"
MIX = [  # a 250 s mix of 3 tracks played 6% fast with 15 s blends (made by !mixrec, mix threshold 200 s; its Traktor
    # history found or given: 2 plays outside the recording or not public, a file not in the collection): without a
    # tracklist, with one (found, chapters, highlights with video times), every standalone option, a recording name
    # that says no start (skipped; then --start), a history given that's gone, --offset and --start typos, a start no
    # history covers (skipped) or the plays miss (stop), one track heard (standalone None), and scan's mix rows
    "!mixrec", ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", "--highlights", "--offset", "0:14", "--chapters"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", HIST, "--json-only", "--standalone-style", "clean",
     "--no-solo-rework", "--standalone-pairs-only", "--clip-mood", "3", "--highlights", "3", "--segments", "60"],
    ["analyze", "@/rec2/mix.wav", "--tracklist"], ["analyze", "@/rec2/mix.wav", "--tracklist", "--start", "2026-10-12 16:27:17",
                                                  "--out", "@/out/m.json"],
    ["analyze", "@/rec2/mix.wav", "--tracklist", "--chapters", "--offset", "3"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", "@/none.nml"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--offset", "1:x"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", "--start", "nope"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", "--start", "2027-01-01 10:00:00"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", HIST, "--start", "2027-01-01 10:00:00"],
    ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", "--start", "16:30:17"],
    ["scan", "@/rec", "--workers", "1"], ["scan", "@/rec2", "--workers", "2"],
]
MIXSEP = [  # the mix group's recording with --standalone-separate: its tracks have no stem file, so Demucs splits each
    # (Python on PyTorch, Rust on ONNX); a group of its own so the mix group's cached Python side stays
    "!mixrec", "!demucs", ["analyze", "@/rec/Recording_2026-10-12_16h27m17s.wav", "--tracklist", HIST, "--json-only",
                           "--standalone-separate"],
]
REC = "@/rec/Recording_2026-10-12_16h27m17s.wav"
RBMIX = [  # Rekordbox chosen (stage 14-3c-3c): the mix group's recording and copies, a copy of master.db with only the
    # copies (their key names in classic, Open Key and Camelot notation, one BPM 0, one file gone) and History playlists
    # of its own (a folder; the session: a play before the recording, rows out of TrackNo order, one without created_at,
    # one zoneless, one of a track not in the database; an unnamed one two days before; one that covers less; an empty
    # one): the History found (the most covered), the unnamed one by --start, none covering; scan --traktor reading both
    # apps (Rekordbox's BPM and key), again after master.db changed, Traktor's collection gone (left out), master.db gone
    "!mixrec", "!rbhist", ["analyze", REC, "--tracklist", "--json-only", "--highlights", "3"],
    ["analyze", REC, "--tracklist", "--start", "2026-10-10 12:00:00", "--json-only"],
    ["analyze", REC, "--tracklist", "--start", "2027-01-01 10:00:00", "--json-only"],
    "!colmodels", ["scan", "--traktor", "--workers", "1"], "!rbkeys", ["scan", "--traktor", "--workers", "1"],
    "!tkaway", ["scan", "--traktor", "--workers", "1"], "!rbdbaway", ["scan", "--traktor", "--workers", "1"],
    ["scan", "@lib", "--workers", "1"], ["analyze", REC, "--tracklist", "--json-only"],
]
SCAN = [  # scan on 6 tracks copied into a library of their own and a Traktor collection pointing at them, the real model
    # files linked in, HOME elsewhere (no Rekordbox): its errors, nothing new, new files (FLAC, M4A, WAV and AIFF copies,
    # junk, a 1.5 s clip, a Syncthing copy, a hidden ._ file) on one worker, two files changed on two workers writing
    # tags, one folder again with --rescan and its own CSV, --traktor, a file gone, a style model missing
    "!colmodels", ["scan"], ["scan", "@lib", "--write-tags", "genre,mood"], ["scan", "@lib"], "!scanfiles",
    ["scan", "@lib", "--workers", "1"], ["scan", "@lib", "--workers", "1"], "!scantouch",
    ["scan", "@lib", "--workers", "2", "--write-tags", "genre,bpm"],
    ["scan", "@lib/formats", "--rescan", "--workers", "3", "--csv", "@/out/x.csv"], "!scannml",
    ["scan", "--traktor", "--nml", "@/collection.nml", "--workers", "1"], "!scanrm", ["scan", "@lib"],
    "!colanostyle", ["scan", "@lib"],
]

CUES = [  # on 20 tracks in a Traktor collection of their own, half their bars and waveforms seeded (the other half
    # measured on both sides and compared bit for bit); then your model with its scores moved to the copies; approvals
    "!cnml", ["cues", "switch"], ["cues", "show", "@C0"], ["cues", "scan", "--workers", "3"], ["cues", "scan"],
    ["cues", "show"], ["cues", "show", "zz-no-such-track"], ["cues", "show", "."], ["cues", "scan", "--use", "mine"],
    ["cues", "switch", "--use", "mine"], ["cues", "apply"], ["cues", "show", "@C4"], "!cown", ["cues", "switch"],
    ["cues", "show", "@C1"], ["cues", "show", "@C2"], ["cues", "show", "@C3"], ["cues", "switch", "--use", "both"],
    ["cues", "show", "@C1"], ["cues", "show", "@C5"], ["cues", "switch", "--use", "starter"], ["cues", "show", "@C2"],
    ["cues", "switch", "--use", "auto"], ["cues", "switch", "--use", "mine"], "!cplan", ["cues", "show", "@C3"],
    ["cues", "apply", "--dry-run"], ({"PGREP": "0"}, ["cues", "apply"]), ["cues", "apply"], ["cues", "apply"],
    ["cues", "show", "@C1"], "!codd", ["cues", "scan", "--rescan", "--workers", "2"], ["cues", "show", "@CM"],
    ["cues", "show", "@CK"], ["cues", "show", "@CB"], ["cues", "scan", "--workers", "1"],
]
GTRAIN = [
    "!full", "!colmodels", "!gtex", ["train", "@y"], ["train", "@x/nothere"], ["train", "--use", "both"], ["train", "@x"],
    ["train", "--use", "mine"], "!colviews", ["train", "@x", "--use", "both"], ["train", "@x", "--by-tag"],
    ["train", "--traktor-genre", "@GA", "--traktor-genre", "@GB"], ["train", "--traktor-playlist", "@PA", "--traktor-playlist", "@PB"],
    ["train", "--traktor-playlist", "No such playlist"], "!tempo", ["train", "--traktor-genre", "@GA", "--traktor-genre", "@GB"],
    ["train", "@z"], ["train", "--use", "both"], ["train", "--use", "starter"],
    "!gttag", ["train", "@w"], ["train", "--use", "both"],  # stage 15-2: a genre named __tuple__ (counts as a __dict__)
    "!gtfewbg", ["train", "@x"],
    # Rekordbox chosen: its playlists and Genre field
    "!rb", ["train", "--traktor-genre", "@RGA", "--traktor-genre", "@RGB"], ["train", "--traktor-playlist", "@RPA", "--traktor-playlist", "@RPB"],
    ["train", "--traktor-playlist", "No such playlist"], ["train", "--traktor-genre", "No such genre"], "!rbtempo",
    ["train", "--traktor-genre", "@RGA", "--traktor-genre", "@RGB"],
]
V = "@v/video.mp4"
CLIPS = [
    "!colmodels", "!clipsmake", ["clips", "@v/mix.json", "--video", V, "--previews", "@/prev", "--dry-run"],
    ["clips", "@v/mix.json", "--video", V, "--previews", "@/prev"], "!clipsodd",
    ["clips", "@v/mix.json", "--video", V, "--previews", "@/prev"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "2", "1:00-1:20", "--out", "@/out", "--height", "360", "--bitrate", "2M"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "2", "1:00-1:20", "--out", "@/out"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "2", "1:00-1:20", "--out", "@/out", "--force", "--dry-run"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "3", "--dry-run"], ["clips", "@v/mix.json", "--video", V, "--pick", "9"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "x1"], ["clips", "@v/mix.json", "--video", V, "--pick", "1", "1"],
    ["clips", "@v/mix.json", "--video", V, "--pick", "3:00-2:00"], ["clips", "@v/late.json", "--video", V, "--dry-run"],
    ["clips", "@v/old.json", "--video", V, "--previews", "@/prev", "--dry-run"], ["clips", "@v/bad.json", "--video", V],
    ["clips", "@v/rectimes.json", "--video", V], ["clips", "@v/nohl.json", "--video", V], ["clips", "@v/none.json", "--video", V],
    ["clips", "@v/mix.json", "--video", "@v/nope.mp4"], ["clips", "@v/mix.json", "--video", "@v/mix.json"],
    ["clips", "describe", "@v/mix.json", "@v/c"], ["clips", "describe", "@v/mix.json", "@v/c/c3.mp4", "--at", "1=2:10", "--json"],
    ["clips", "describe", "@v/save.json", "@v/c/c1.mp4", "@v/c/c3.mp4", "--offset", "0:20", "--at", "2=1:30", "--save"],
    ["clips", "describe", "@v/nomix.json", "@v/c/c2.mov"],
    ["clips", "describe", "@v/nomix.json", "@v/c/c2.mov", "--recording", "@v/rec.wav", "--at", "3=0:10"],
    ["clips", "describe", "@v/notmix.json", "@v/c"], ["clips", "describe", "@v/none.json", "@v/c"],
    ["clips", "describe", "@v/mix.json", "@v/nothere.mp4"], ["clips", "describe", "@v/mix.json", "@v/empty"],
    ["clips", "describe", "@v/mix.json", "@v/c", "--at", "x"], ["clips", "describe", "@v/mix.json", "@v/c", "--at", "1=1..2"],
    ["clips", "describe", "@v/mix.json", "@v/c", "--offset", "1:x"], ["clips", "describe", "@v/mix.json", "@v/silent.mp4"],
]
# webread (stage 14-4a): both servers on their own copies; {X} = a value url-quoted into the path (T0/T1: tracks with
# your cues in Traktor's collection, T2: one without, M0/M1: saved mixes, R0: a recording's name, RS: its size)
WEBREAD_SETUP = ["!full", "!colmodels", "!colown", "!colviews", "!mixlogs", "!webhome", "!webcues", "!demucs"]
WEBREAD = [
    ("GET", "/"), ("HEAD", "/"), ("GET", "/api/libraries"), ("HEAD", "/api/libraries"),
    ("GET", "/api/lexicon/missing"),
    ("GET", "/api/stats"), ("GET", "/api/stats?lib=at-145"), ("GET", "/api/stats?lib=native"), ("GET", "/api/stats?lib="),
    ("GET", "/api/stats?lib=x"),
    ("GET", "/api/tracks", "settle"), ("GET", "/api/tracks?lib=at-145", "settle"), ("GET", "/api/doing"),
    ("GET", "/api/suggest?path={T0}"), ("GET", "/api/suggest?path={T1}&tolerance=8&same_genre=0&limit=5"),
    ("GET", "/api/suggest?path={T0}&lib=at-145"), ("GET", "/api/suggest"), ("GET", "/api/suggest?path={T0}&tolerance=abc"),
    ("GET", "/api/suggest?path=zzzz-no-such"), ("GET", "/api/suggest?path={T0}&limit=nan"),
    ("GET", "/api/hype"), ("GET", "/api/hype?least=1&limit=10"), ("GET", "/api/hype?colour=red&limit=5"),
    ("GET", "/api/hype?colour=Yellow&bpm=126&key=8A"), ("GET", "/api/hype?bpm=140&tolerance=10&limit=4"),
    ("GET", "/api/hype?key=8a&least=1"), ("GET", "/api/hype?gems=1"), ("GET", "/api/hype?limit=-3"), ("GET", "/api/hype?limit=0"),
    ("GET", "/api/hype?lib=at-145&limit=20"), ("GET", "/api/hype?limit=inf"), ("GET", "/api/hype?bpm=0&colour="),
    ("GET", "/api/colours/review"), ("GET", "/api/colours/review?limit=5"), ("GET", "/api/colours/explain"),
    ("GET", "/api/colours/kept"),
    ("GET", "/api/tempo/report"), ("GET", "/api/tempo/report?bpm=145&limit=3"), ("GET", "/api/tempo/report?bpm=165&limit=-2"),
    ("GET", "/api/tempo/report?bpm=150"),
    ("GET", "/api/saved"), ("GET", "/api/saved-file?id={M0}"), ("GET", "/api/saved-file?id={M1}"),
    ("GET", "/api/saved-file?id=0/other.json"), ("GET", "/api/saved-file?id=0/junk.txt"), ("GET", "/api/saved-file?id=9/x.json"),
    ("GET", "/api/saved-file?id=0/..%2Fx.json"), ("GET", "/api/saved-file?id=0/.hidden"), ("GET", "/api/saved-file?id=x/y"),
    ("GET", "/api/saved-file"),
    ("GET", "/api/mixes-report"), ("GET", "/api/recordings"),
    ("POST", "/api/recordings/find", {"name": "{R0}", "size": "{RS}"}), ("POST", "/api/recordings/find", {"name": "{R0}", "size": 1}),
    ("POST", "/api/recordings/find", {"name": "sub/{R0}", "size": "{RS}"}), ("POST", "/api/recordings/find", {"name": "", "size": 1}),
    ("POST", "/api/recordings/find", {"name": "nothere.wav", "size": "12"}), ("POST", "/api/recordings/find", {"name": "x.wav"}),
    ("POST", "/api/recordings/find", {"name": "x.wav", "size": None}), ("POST", "/api/recordings/find", [1, 2]),
    ("POST", "/api/recordings/find", {"name": "x.wav", "size": 1}, {"Origin": "http://evil.example"}),
    ("POST", "/api/recordings/find", {"name": "x.wav", "size": 1}, {"Content-Type": "text/plain"}),
    ("POST", "/api/recordings/find", {"name": "x.wav", "size": 1}, {"Origin": "http://127.0.0.1:{PORT}"}),
    ("POST", "/api/recordings/find", b"{not json", {"Content-Type": "application/json"}),
    ("GET", "/api/cues?path={T0}"), ("GET", "/api/cues?path={T1}"), ("GET", "/api/cues?path={T2}"), ("GET", "/api/cues?path=/nowhere/x.mp3"),
    ("GET", "/api/cues"),
    ("GET", "/api/grid?path={T0}"), ("GET", "/api/grid?path={T1}"), ("GET", "/api/grid?path=/nowhere/x.mp3"),
    ("GET", "/api/setup"), ("GET", "/api/app-running"), ("GET", "/api/to-learn"),
    ("GET", "/api/genres/traktor"), ("GET", "/api/genres/preview"), ("GET", "/api/genres/preview?mode=mine"),
    ("GET", "/api/genres/preview?mode=x"),
    ("GET", "/api/samples/folders"),
    ("GET", "/export"),
    ("GET", "/api/nope"), ("POST", "/api/stats", {}), ("GET", "/api/samples/save"), ("GET", "/api/libraries", None, {"Host": "evil.example"}),
    ("GET", "/api/libraries", None, {"Host": "localhost:{PORT}"}),
]

# webwrite (stage 14-4b): the write routes, in order on each server's copy; "!pgrep=N" sets the copy's pgrep answer
# (0 running, 1 not, 2 unclear), "!pick=X" the file dialog's answer ("!nopick": cancelled), "!wrb" copies master.db into
# the copy; "@state" is the copy itself, normalised. {HOME} is the side's copy, {D0}/{D1} tracks your colour review lists,
# {RT0} a Rekordbox track with a beat grid.
WEBWRITE_SETUP = WEBREAD_SETUP
_A = {"add": [{"ms": 1000.5, "name": "A" * 50, "type": "loop", "len_ms": 2000, "slot": 3, "hand": True},
              {"ms": "4000", "name": 7, "slot": 9}], "move": [], "remove": []}
WEBWRITE = [
    ("GET", "/api/tracks", "settle"),
    ("POST", "/api/hold", {"paths": ["{T0}", "{T1}"], "kind": "genre", "on": True}),
    ("POST", "/api/hold", {"paths": ["{T0}"], "kind": "colour", "on": 1}),
    ("POST", "/api/hold", {"paths": ["{T0}"], "kind": "x", "on": True}), ("POST", "/api/hold", {"paths": ["{T0}"], "kind": ["x"], "on": True}),
    ("POST", "/api/hold", {"paths": ["/nowhere.mp3"], "kind": "genre", "on": True}),
    ("POST", "/api/hold", {"paths": ["{T1}", "{T1}"], "kind": "genre", "on": False}), ("POST", "/api/hold", {"kind": "genre", "on": True}),
    ("POST", "/api/hold", {"paths": "{T1}", "kind": "genre", "on": True}), ("POST", "/api/hold", {"paths": ["{T0}"], "kind": None, "on": True}),
    "@state",
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"colour": "Red", "key": "8A"}}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"genre": "Techno", "hype": 7}}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"bpm": "128.4"}, "clear": []}),
    ("POST", "/api/track/edit", {"path": "{T0}", "clear": ["genre", "hype", "bpm"], "traktor_genre": "House"}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"hype": "11"}}), ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"hype": 5.0}}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"nope": "x"}}), ("POST", "/api/track/edit", {"path": "{T0}", "changes": [1]}),
    ("POST", "/api/track/edit", {"path": "/nowhere.mp3", "changes": {"colour": "Red"}}), ("POST", "/api/track/edit", {"path": "{T0}"}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"colour": "Blue"}, "clear": ["colour"]}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"key": "Am", "colour": "", "genre": None, "hype": False}}),
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"key": ["x"]}}), ("POST", "/api/track/edit", {"changes": {}}),
    "!pgrep=0", ("POST", "/api/track/edit", {"path": "{T1}", "changes": {"colour": "Green"}}),
    "!pgrep=2", ("POST", "/api/track/edit", {"path": "{T1}", "changes": {"colour": "Green"}}),
    ("POST", "/api/track/edit", {"path": "{T1}", "changes": {"colour": "Green"}, "traktor_closed": True}), "!pgrep=1",
    "@state",
    ("POST", "/api/colours/accept", {"paths": ["{T0}", "{T1}"]}), ("POST", "/api/colours/accept", {"paths": []}),
    ("POST", "/api/colours/accept", {"paths": 5}),
    ("POST", "/api/colours/mark", {"paths": ["{T0}"], "action": "approve"}), ("POST", "/api/colours/mark", {"paths": ["{D0}", "{D1}"], "action": "approve"}),
    ("POST", "/api/colours/mark", {"paths": ["{D1}"], "action": "keep"}), ("POST", "/api/colours/mark", {"paths": ["{D0}"]}),
    ("POST", "/api/colours/mark", {"paths": ["{D0}"], "action": "x"}), ("POST", "/api/colours/mark", {"paths": ["{D0}"], "action": 3}),
    ("GET", "/api/colours/review?limit=5"),
    ("POST", "/api/colours/forget", {"paths": ["{T0}"]}), ("POST", "/api/colours/forget", {"paths": []}), ("GET", "/api/colours/kept"),
    "@state",
    ("POST", "/api/cues/use", {"mode": "mine"}), ("POST", "/api/cues/use", {"mode": "x"}), ("POST", "/api/cues/use", {}),
    ("POST", "/api/cues/use", {"mode": "auto"}),
    ("POST", "/api/cues/approve", {"path": "{T0}", "plan": _A}), ("POST", "/api/cues/approve", {"path": "{T2}", "plan": _A}),
    ("POST", "/api/cues/approve", {"path": "{T1}", "plan": {"renumber": True}}),
    ("POST", "/api/cues/approve", {"path": "{T1}", "plan": {"remove": [{"ms": 1, "hotcue": 1, "type": "grid"},
                                                                       {"ms": 2, "hotcue": "2", "type": "cue", "name": None}, {"type": "x"}]}}),
    ("POST", "/api/cues/approve", {"path": "{T1}", "plan": {"move": [{"from_ms": 1, "to_ms": 2.5, "hotcue": 3.9}]}}),
    ("POST", "/api/cues/approve", {"path": "{T2}", "plan": None}), ("POST", "/api/cues/approve", {"path": "{T0}", "plan": {"add": "x"}}),
    ("POST", "/api/cues/approve", {"path": "{T0}", "plan": [1]}), ("POST", "/api/cues/approve", {"path": "/nowhere.mp3", "plan": _A}),
    ("POST", "/api/cues/approve", {"path": "{T0}", "plan": {"add": [{"ms": 1}]}}),
    ("POST", "/api/cues/approve", {"path": "{T0}", "plan": {"add": [{"ms": "abc", "name": "x"}]}}),
    ("POST", "/api/cues/slots", {"path": "{T0}", "plan": {"add": [{"ms": 1000, "name": "a"}, {"ms": 5000, "name": "b", "slot": 0}]}}),
    ("POST", "/api/cues/slots", {"path": "{T0}"}), ("POST", "/api/cues/slots", {"path": "{T0}", "plan": None}),
    ("POST", "/api/cues/ignore", {"path": "{T0}", "fix": {"hotcue": 1, "from_ms": 100, "to_ms": 200}}),
    ("POST", "/api/cues/ignore", {"path": "{T0}", "fix": {"hotcue": 2, "from_ms": 300, "to_ms": 400}}),
    ("POST", "/api/cues/ignore", {"path": "{T0}", "fix": {"hotcue": 1, "from_ms": 100.5, "to_ms": 200}, "on": False}),
    ("POST", "/api/cues/ignore", {"path": "{T0}"}), ("POST", "/api/cues/ignore", {"path": "{T0}", "fix": {"hotcue": "x", "from_ms": 1, "to_ms": 2}}),
    ("GET", "/api/cues?path={T0}"), ("GET", "/api/tracks", "settle"),
    "@state",
    ("POST", "/api/cues/write", {}), "!pgrep=0", ("POST", "/api/cues/write", {"dry_run": False}),
    "!pgrep=2", ("POST", "/api/cues/write", {"dry_run": False}), ("POST", "/api/cues/write", {"dry_run": False, "traktor_closed": True}),
    "!pgrep=1", "@state", ("POST", "/api/cues/undo", {}), "@state", ("POST", "/api/cues/undo", {}), ("POST", "/api/cues/write", {"dry_run": 0}),
    ("POST", "/api/cues/rescan", {"path": "{T1}"}), ("POST", "/api/cues/rescan", {"path": "/nowhere.mp3"}),
    ("POST", "/api/grid/approve", {"path": "{T0}", "shift_ms": 12.5}), ("POST", "/api/grid/approve", {"path": "{T1}", "shift_ms": "-20"}),
    ("POST", "/api/grid/approve", {"path": "{T0}", "shift_ms": 0}), ("POST", "/api/grid/approve", {"path": "{T0}", "shift_ms": 600}),
    ("POST", "/api/grid/approve", {"path": "{T0}", "shift_ms": "abc"}), ("POST", "/api/grid/approve", {"path": "/nowhere.mp3", "shift_ms": 5}),
    ("POST", "/api/grid/ignore", {"path": "{T2}"}), ("POST", "/api/grid/ignore", {"path": "{T2}", "on": False}),
    ("POST", "/api/grid/ignore", {"path": "{T2}", "on": True}),
    ("POST", "/api/grid/write", {}), "@state", ("POST", "/api/grid/write", {"dry_run": False}), "@state",
    ("POST", "/api/grid/undo", {}), "@state", ("POST", "/api/grid/undo", {}),
    ("POST", "/api/grid/approve", {"path": "{T0}", "shift_ms": None}), ("POST", "/api/grid/approve", {"path": "{T1}"}),
    ("POST", "/api/grid/write", {"dry_run": False}),
    ("POST", "/api/traktor/collection", {"path": ""}), ("POST", "/api/traktor/collection", {"path": "{HOME}/nope.nml"}),
    ("POST", "/api/traktor/collection", {"browse": True}), "!pick={HOME}/collection.nml",
    ("POST", "/api/traktor/collection", {"browse": True}), ("POST", "/api/traktor/collection", {"auto": True}),
    ("POST", "/api/traktor/collection", {"path": "{HOME}/collection.nml"}), ("GET", "/api/setup"),
    ("POST", "/api/dj-app", {"app": "x"}), ("POST", "/api/dj-app", {}), ("POST", "/api/dj-app", {"app": "traktor"}),
    ("POST", "/api/rekordbox/database", {"path": " "}), ("POST", "/api/rekordbox/database", {"browse": True}),
    ("POST", "/api/rekordbox/database", {"auto": True}),
    ("POST", "/api/genres/use", {"mode": "x"}), ("POST", "/api/genres/use", {"mode": "starter"}), ("POST", "/api/genres/use", {"mode": "mine"}),
    "!pick={HOME}/mixlogs/", ("POST", "/api/genres/browse", {}), "!nopick", ("POST", "/api/genres/browse", {}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": 10.0, "len": 2.0, "folder": "Track Analyzer loops", "bar": 5, "kind": "drop"}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": 10.0005, "len": 2.0, "folder": "Loops A", "bar": 5, "kind": "drop"}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": 10.0, "len": 2.0, "folder": "Track Analyzer loops", "smooth": True}),
    ("POST", "/api/samples/save", {"path": "{T1}", "start": "0", "len": 4, "folder": "Loops A", "bar": "2", "kind": "x" * 50, "smooth": 1}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": -1, "len": 2.0, "folder": "Loops A"}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": 1, "len": 2.0, "folder": "nope"}),
    ("POST", "/api/samples/save", {"path": "/nowhere.mp3", "start": 1, "len": 2.0, "folder": "Loops A"}),
    ("POST", "/api/samples/save", {"path": "{T0}", "start": 1, "len": "x", "folder": "Loops A"}),
    ("GET", "/api/cues?path={T0}"),
    ("POST", "/api/samples/reveal", {"folder": "Track Analyzer loops"}), ("POST", "/api/samples/reveal", {}),
    ("POST", "/api/samples/reveal", {"folder": "../.."}), ("POST", "/api/samples/reveal", {"folder": "nope"}),
    ("POST", "/api/samples/reveal", {"file": "/etc/hosts"}), ("POST", "/api/samples/reveal", {"file": 5}),
    ("POST", "/api/samples/reveal", {"file": "{HOME}/user/Music/Traktor Samples/Loops A"}),
    ("POST", "/api/saved-file/delete", {"id": "{M0}"}), ("POST", "/api/saved-file/delete", {"id": "{M0}"}),
    ("POST", "/api/saved-file/delete", {"id": "0/../x.json"}), ("POST", "/api/saved-file/delete", {}),
    ("POST", "/api/standalone/reveal", {"id": "{M1}", "file": "x.wav"}), ("POST", "/api/standalone/reveal", {"id": "0/other.json", "file": "x"}),
    ("POST", "/api/standalone/reveal", {"id": "9/x.json", "file": "x"}),
    "@state",
    "!wrb", ("POST", "/api/rekordbox/database", {"path": "{HOME}/rb/master.db"}), ("POST", "/api/dj-app", {"app": "rekordbox"}),
    ("GET", "/api/setup"), ("GET", "/api/to-learn"), ("GET", "/api/tracks", "settle"), ("POST", "/api/colours/accept", {"paths": []}),
    ("GET", "/api/genres/traktor"), ("GET", "/api/colours/review"), ("GET", "/api/colours/explain"),
    ("POST", "/api/cues/approve", {"path": "{RT0}", "plan": {"add": [{"ms": 2000, "name": "Gate", "type": "cue"}]}}),
    ("POST", "/api/cues/write", {}), ("POST", "/api/cues/write", {"dry_run": False}), "@state",
    ("POST", "/api/cues/undo", {}), "@state",
    ("POST", "/api/grid/approve", {"path": "{RT0}", "shift_ms": 10}), ("POST", "/api/grid/write", {}),
    ("POST", "/api/dj-app", {"app": "traktor"}), "@state",
]


# webmedia (stage 14-4c): the media routes, in order on each server's copy ("@state": the files they made). {A0}: a
# track Traktor times with an offset (the player gets a FLAC with it in front), {A1}: one served as it is. A fifth
# element "gen" masks a made file's ETag and Last-Modified (each side makes it at its own time).
WEBMEDIA_SETUP = WEBREAD_SETUP + ["!webmedia"]
_MIX = "/api/mix-audio?id=0/media.json"
_UP = {"X-Track-Analyzer": "upload", "Content-Type": "application/octet-stream"}
_R = lambda r, **h: ("GET", _MIX, None, {"Range": r, **h})  # noqa: E731
WEBMEDIA = [
    ("GET", _MIX), ("HEAD", _MIX), _R("bytes=0-99"), _R("bytes=-500"), _R("bytes=1000-"), _R("bytes=0-9,20-29,5-12"),
    _R("bytes=0-9, 100-109"), ("HEAD", _MIX, None, {"Range": "bytes=0-9,100-109"}), _R("items=0-1"), _R("bytes"),
    _R("bytes=99999999999-"), _R("bytes=50-10"), _R("bytes=abc"), _R("bytes=-"), _R("bytes=+5-1_0"), _R(" Bytes = 3-4 "),
    _R("bytes=0-1", **{"If-Range": 'W/"x"'}), _R("bytes=0-1", **{"If-Range": '"nope"'}),
    _R("bytes=0-1", **{"If-Range": "Tue, 14 Nov 2023 22:13:20 GMT"}),
    ("GET", "/api/mix-audio?id=0/media2.json"), ("GET", "/api/mix-audio?id=0/media3.json"), ("GET", "/api/mix-audio?id=0/other.json"),
    ("GET", "/api/mix-audio?id=9/x.json"), ("GET", "/api/mix-audio"), ("POST", "/api/mix-audio", {}),
    ("GET", "/api/audio?path={A1}"), ("GET", "/api/audio?path={A1}", None, {"Range": "bytes=100-199"}), ("HEAD", "/api/audio?path={A1}"),
    ("GET", "/api/audio?path={A0}", None, None, "gen"), ("GET", "/api/audio?path={A0}", None, {"Range": "bytes=0-999"}, "gen"),
    ("GET", "/api/audio?path={T0}"), ("GET", "/api/audio?path=/nowhere.mp3"), ("GET", "/api/audio"), ("GET", "/api/audio?bpm=145"),
    ("GET", "/api/audio?path={A1}&bpm=300"), ("GET", "/api/audio?path={A1}&bpm=abc"), ("GET", "/api/audio?path={A1}&bpm="),
    ("GET", "/api/deck/stretch?path={A0}&bpm=145"), ("GET", "/api/audio?path={A0}&bpm=145", None, None, "gen"),
    ("GET", "/api/deck/stretch?path={T0}&bpm=150"), ("GET", "/api/audio?path={T0}&bpm=150", None, None, "gen"),
    ("GET", "/api/deck/stretch?path={A0}"), ("GET", "/api/deck/stretch?path={A0}&bpm=59.9"), ("GET", "/api/deck/stretch?bpm=145"),
    ("GET", "/api/deck/stretch?path=/nowhere.mp3&bpm=145"), ("GET", "/api/deck/stretch?path={A0}&bpm=nan"),
    "@state",
    ("GET", "/api/loop?path={A0}&start=10&len=2"), ("GET", "/api/loop?path={A0}&start=10&len=2&smooth=1"),
    ("GET", "/api/loop?path={A0}&start=10.0005&len=1.5&smooth=0"), ("GET", "/api/loop?path={A0}&start=10&len=2&bpm=145"),
    ("GET", "/api/loop?path={A0}&start=0&len=2&bpm=0"), ("GET", "/api/loop?path={A1}&start=0.25&len=4"),
    ("GET", "/api/loop?path={T0}&start=0&len=0.5"), ("GET", "/api/loop?path={T0}&start=2.9&len=8"),
    ("GET", "/api/loop?path={A0}&start=-1&len=2"), ("GET", "/api/loop?path={A0}&start=1&len=0"), ("GET", "/api/loop?path={A0}&start=1&len=121"),
    ("GET", "/api/loop?path={A0}&start=abc&len=2"), ("GET", "/api/loop?path={A0}&len=2"), ("GET", "/api/loop?path={A0}&start=&len=2"),
    ("GET", "/api/loop?path=/nowhere.mp3&start=1&len=2"), ("GET", "/api/loop?start=1&len=2"), ("GET", "/api/loop?path={A0}&start=1&len=2&bpm=x"),
    ("GET", "/api/wave?path={A0}"), ("GET", "/api/wave?path={A0}&t0=10&t1=12&n=500"), ("GET", "/api/wave?path={A0}&t0=10&t1=10.0001&n=50"),
    ("GET", "/api/wave?path={A0}&t0=-5&t1=3"), ("GET", "/api/wave?path={A0}&t0=5&t1=5"), ("GET", "/api/wave?path={A0}&t0=100000&t1=200000"),
    ("GET", "/api/wave?path={A0}&t0=1&t1=9&n=0"), ("GET", "/api/wave?path={A0}&t0=0&t1=100&n=99999"), ("GET", "/api/wave?path={A0}&t0=1&t1=2&n=3"),
    ("GET", "/api/wave?path={A0}&t0=1&t1=2&n=abc"), ("GET", "/api/wave?path={A0}&t0=1&t1=2&n=nan"), ("GET", "/api/wave?path={A0}&t0=1"),
    ("GET", "/api/wave?path={A0}&t0=nan&t1=nan"), ("GET", "/api/wave?path={A0}&t0=&t1=2"),
    ("GET", "/api/wave?path={T0}"), ("GET", "/api/wave?path={T1}&t0=0.5&t1=1&n=40"), ("GET", "/api/wave?path={A0}&t0=30&t1=31.5&n=1200"),
    ("GET", "/api/wave?path=/nowhere/x.mp3"), ("GET", "/api/wave"),
    ("GET", "/api/cues/parts?path={T0}"), ("GET", "/api/cues/parts?path={T1}"), ("GET", "/api/cues/parts?path=/nowhere/x.mp3"),
    ("GET", "/api/cues/parts"),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:10"}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:10", "lead": 1, "tail": "2", "fade": False,
                                        "title": "  My  piece:\tone?\x1f ", "credits": "Track A — Track B\n" + "c" * 4100}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:10", "lead": 1, "tail": 2, "title": "My piece: one?"}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:20"}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:20", "lead": 2, "tail": 2, "title": "..."}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:30"}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:33", "lead": None, "tail": 0}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:05", "lead": -2, "tail": 2.7, "fade": 0, "title": 12}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:39", "lead": 3}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "nope"}), ("POST", "/api/standalone/export", {"id": "0/media.json"}),
    ("POST", "/api/standalone/export", {"id": "0/media.json", "at": "0:10", "lead": "x"}),
    ("POST", "/api/standalone/export", {"id": "0/media2.json", "at": "0:04", "title": "Lossy"}),
    ("POST", "/api/standalone/export", {"id": "0/media3.json", "at": "0:04"}),
    ("POST", "/api/standalone/export", {"id": "0/media4.json", "at": "0:04"}), ("POST", "/api/standalone/export", {"id": "0/media5.json", "at": "0:04"}),
    ("POST", "/api/standalone/export", {"id": "0/other.json", "at": "0:04"}),
    ("POST", "/api/standalone/reveal", {"id": "0/media.json", "file": "My piece_ one_.wav"}),
    ("POST", "/api/standalone/reveal", {"id": "0/media.json", "file": "../media.json"}),
    "@state",
    ("POST", "/api/mix-upload?name=Set%201.mp3", b"ID3 not really" * 5000, _UP), "@state",
    ("POST", "/api/mix-upload?name=sub/dir/Other.WAV", b"RIFF" + bytes(range(256)) * 300, _UP),
    ("POST", "/api/mix-upload?name=notes.txt", b"x", _UP), ("POST", "/api/mix-upload?name=.hidden.mp3", b"x", _UP),
    ("POST", "/api/mix-upload", b"x", _UP), ("POST", "/api/mix-upload?name=x.", b"x", _UP),
    ("POST", "/api/mix-upload?name=x.mp3", b"x", {"Content-Type": "application/octet-stream"}),
    ("POST", "/api/mix-upload?name=x.mp3", b"x", {**_UP, "Origin": "http://evil.example"}),
    ("POST", "/api/mix-upload?name=x.mp3", b"x", {**_UP, "Origin": "http://127.0.0.1:{PORT}"}),
    ("POST", "/api/mix-upload?name=empty.flac", b"", _UP), ("GET", "/api/mix-upload"),
    "@state",
]
# webjobs (stage 14-4d): the update card on a release list read from the copy's releases/ (TRACK_ANALYZER_RELEASES:
# the first repo has no file, so the second answers), the page's jobs (a fake brew waiting on the copy's brew-go1 and
# brew-go2 files: a job held running for the busy refusals, its meter, Stop; then real children: the binary's or
# Python's own `hype`, `sync --undo` stopping with its message, two queued mixes that aren't audio), and restart
# (the launcher's exit code). The copy has only some of the model files, so its `regenre` is Python's: `hype` is the
# job a binary child runs on it. "!jobwait=…" asks /api/jobs until the job has live output, has ended, or has n lines.
_RB = "/api/update/settings"
_START = "/api/jobs/start"
_BUSY = [
    ("POST", "/api/track/edit", {"path": "{T0}", "changes": {"colour": "Red"}}), ("POST", "/api/cues/write", {"dry_run": True}),
    ("POST", "/api/cues/undo", {}), ("POST", "/api/grid/write", {"dry_run": True}), ("POST", "/api/grid/undo", {}),
    ("POST", "/api/cues/use", {"mode": "auto"}), ("POST", "/api/genres/use", {"mode": "mine"}),
    ("POST", "/api/traktor/collection", {"auto": True}), ("POST", "/api/dj-app", {"app": "traktor"}),
    ("POST", "/api/rekordbox/database", {"auto": True}), ("POST", "/api/mix-upload?name=x.wav", b"RIFF", _UP),
    ("POST", "/api/restart", {}), ("POST", _START, {"action": "regenre"}),
    ("POST", _START, {"action": "analyze_mix", "options": {"files": ["{HOME}/uploads/a.wav"]}}), ("GET", "/api/setup"),
]
WEBJOBS_SETUP = WEBREAD_SETUP
WEBJOBS = [
    "!jobs", ("GET", "/api/jobs"), ("GET", "/api/update?auto=1"), ("GET", "/api/update"), ("POST", _RB, {"channel": "dev"}),
    ("POST", _RB, {"channel": "nope"}), ("POST", _RB, {"channel": 5}), ("POST", _RB, {"auto": False}), ("GET", "/api/update?auto=1"),
    ("GET", "/api/update?force=1"), ("POST", _RB, {"seen": True, "channel": "stable"}), ("POST", _RB, {"auto": True}), "@state",
    "!releases=bad", ("GET", "/api/update?force=1"), "!releases=gone", ("GET", "/api/update?force=1"), ("POST", _RB, {}),
    ("POST", _START, {"action": "nope"}), ("POST", _START, {"action": "scan", "options": {}}),
    ("POST", _START, {"action": "regenre", "dry_run": True}), ("POST", _START, {"action": "install", "options": {"tool": "nope"}}),
    ("POST", _START, {"action": "analyze_mix", "options": {"files": []}}), ("POST", _START, {"dry_run": True}),
    ("POST", "/api/jobs/stop", {}), ("GET", "/api/jobs?since=x"), ("GET", "/api/jobs?since=nan"),
    ("POST", _START, {"action": "install", "options": {"tool": "ffmpeg"}}), "!touch=brew-go1", "!jobwait=live",
    ("GET", "/api/jobs"), ("GET", "/api/jobs?since=1"), ("GET", "/api/jobs?since=9"), *_BUSY,
    ("POST", "/api/jobs/stop", {}), "!jobwait=ended", ("GET", "/api/jobs?since=0"), ("POST", "/api/jobs/stop", {}),
    "!rm=brew-go1", "!touch=brew-go2", ("POST", _START, {"action": "install", "options": {"tool": "rubberband"}}),
    "!touch=brew-go1", "!jobwait=ended", ("GET", "/api/jobs"),
    ("POST", _START, {"action": "hype"}), "!jobwait=ended", ("GET", "/api/jobs"),
    ("POST", _START, {"action": "sync_undo"}), "!jobwait=ended", ("GET", "/api/jobs"),
    ("POST", _START, {"action": "analyze_mix", "options": {"files": ["{HOME}/uploads/a.wav", "{HOME}/uploads/b.wav"], "tracklist": False}}),
    "!jobwait=ended", ("GET", "/api/jobs"), ("POST", "/api/cues/use", {"mode": "auto"}), "@state",
    ("POST", "/api/restart", {}), "@exit",
]
# webold (stage 15-2): the page on your models as 1.x left them: .joblib (converted to the .json beside them on first
# use; "@models" compares those), a colour model from before its cv paths were stored, a collection.db from before
# the genre switch
WEBOLD = [
    "!coljob", "!cuejob", "!genjob", ("GET", "/api/setup"), "@models", ("GET", "/api/tracks", "settle"),
    ("GET", "/api/cues?path={T0}"), ("GET", "/api/genres/preview"), ("GET", "/api/colours/review"), "@models",
    "!colown", "!colown1x", ("GET", "/api/tracks", "settle"), ("GET", "/api/colours/review"),
    "!colown1xbad", ("GET", "/api/tracks", "settle"),
    "!oldcols", ("GET", "/api/stats"), ("GET", "/api/tracks", "settle"), "@state",
]
WEB_GROUPS = {"webread": (WEBREAD_SETUP, WEBREAD), "webold": (WEBREAD_SETUP, WEBOLD), "webwrite": (WEBWRITE_SETUP, WEBWRITE), "webmedia": (WEBMEDIA_SETUP, WEBMEDIA),
              "webjobs": (WEBJOBS_SETUP, WEBJOBS)}

# The release list webjobs' fixture holds (GitHub's fields the app reads): newer v1.5.0 and v1.4.10, the installed
# v1.4.3, a draft, a release candidate and a dsp-v build left out, the rolling dev build based on v1.5.0.
_RELEASES = [
    {"tag_name": "dev", "prerelease": True, "body": "Rolling build.\nBased on: v1.5.0\nCommit: ABCDEF1234567",
     "target_commitish": "main", "html_url": "https://example.invalid/dev", "published_at": "2026-11-30T10:00:00Z",
     "assets": [{"name": "app-dev.zip", "browser_download_url": "https://example.invalid/dev.zip", "size": 123, "digest": "sha256:aa"}]},
    {"tag_name": "v1.4.3", "body": "Fixes.", "html_url": "https://example.invalid/1.4.3", "published_at": "2026-11-20T10:00:00Z",
     "assets": [{"name": "a.zip", "browser_download_url": "https://example.invalid/a.zip", "size": 1}]},
    {"tag_name": "v1.5.0", "body": "New things.", "html_url": "https://example.invalid/1.5.0", "published_at": "2026-12-01T10:00:00Z",
     "assets": [{"name": "notes.txt", "browser_download_url": "u"},
                {"name": "b.zip", "browser_download_url": "https://example.invalid/b.zip", "size": 2, "digest": "sha256:bb"}]},
    {"tag_name": "v1.4.10", "body": "", "html_url": "https://example.invalid/1.4.10", "published_at": None, "assets": []},
    {"tag_name": "v2.0.0", "draft": True}, {"tag_name": "v1.6.0-rc1", "prerelease": True}, {"tag_name": "dsp-v1.0.0", "body": "dsp"},
]
_FAKE_BREW = """#!/bin/sh
trap 'echo "brew: stopped" >&2; exit 130' INT
while [ ! -f "$TRACK_ANALYZER_HOME/brew-go1" ]; do sleep 0.05; done
echo "==> Installing $2"
sleep 0.3
printf '[1/2] fetching %s\n' "$2" >&2
printf '10%%\r60%%\r' >&2
while [ ! -f "$TRACK_ANALYZER_HOME/brew-go2" ]; do sleep 0.05; done
printf '100%%\r\n' >&2
sleep 0.3
echo "==> Poured $2"
"""

RBGRIDS = [  # Rekordbox chosen: its grids (show measures only the matches), --nml reads Traktor's
    "!rb", ["grids", "show", "@T0"], ["grids", "show", "@T0", "--nml", "@/collection.nml"], ["grids", "apply", "--dry-run"],
    ["grids", "apply"], ["grids", "show", "zz-no-such-track"],
]
MIXES = [
    ["mixes"], ["mixes", "--json"], ["mixes", "--logs", "@/none"], "!mixlogs", ["mixes", "--logs", "@/mixlogs"],
    ["mixes", "--logs", "@/mixlogs", "--json"], ["mixes", "--logs", "@/mixlogs", "--logs", "logs", "--json"],
    ["mixes", "--logs", "@/empty"], "!nodb", ["mixes", "--logs", "@/mixlogs", "--json"], ["mixes"],
]
HYPE = [
    "!full", ["hype"], ["hype", "--least", "--limit", "10"], ["hype", "--json", "--limit", "3"], ["hype", "--colour", "red"],
    ["hype", "--colour", "Yellow", "--bpm", "126", "--key", "8A"], ["hype", "--bpm", "140", "--bpm-tolerance", "10", "--json"],
    ["hype", "--key", "8a", "--least"], ["hype", "--gems"], ["hype", "--limit", "-3", "--json"], ["hype", "--limit", "0"],
    ["hype", "--traktor", "--dry-run"], ["hype", "--traktor"], ["hype", "--traktor"], ["hype", "--traktor", "--clean-comment2"],
    ["hype", "--traktor", "--remove", "--dry-run"], ["hype", "--traktor", "--remove"], ["hype", "--traktor", "--remove"],
    ({"PGREP": "0"}, ["hype", "--traktor"]), ({"PGREP": "0"}, ["hype", "--traktor", "--dry-run"]),
    "!tagwrite", ["hype", "--traktor"], ["hype", "--traktor", "--dry-run"], ["hype", "--traktor", "--force"],
    ["hype", "--traktor", "--clean-comment2"], "!notagwrite",
    "!tempo", ["hype", "--native", "--traktor"], ["hype", "--native", "--json", "--limit", "2"], "!notempo",
    "!manualhype", ["hype", "--limit", "5"], ["hype", "--traktor", "--dry-run"],
    ["hype", "--nml", "@/none.nml"], ["hype", "--traktor", "--nml", "@/none.nml"], "!nonml", ["hype", "--gems", "--limit", "5"], "!nml",
    "!fewcache", ["hype"], ["hype", "--traktor"], ["hype", "--traktor", "--remove", "--dry-run"],
]
SET = [
    "!full", "!crate", ["set"], ["set", "--json"], ["set", "--arc", "journey", "--tracks", "30"],
    ["set", "--arc", "peak", "--tracks", "12", "--bpm-step", "3", "--bpm", "124-132"],
    ["set", "--arc", "closing", "--genre", "techno", "--min-stars", "4", "--tracks", "10"],
    ["set", "--arc", "Magenta/3,Red/9,Violet/6", "--tracks", "15", "--json"], ["set", "--arc", "magenta/3, 2.5/8 ,7 / 4.5"],
    ["set", "--arc", "Pink/3,Red/9"], ["set", "--arc", "Red"], ["set", "--arc", "Red/11,Blue/2"], ["set", "--arc", "8/3,Red/2"],
    ["set", "--arc", "Red/x,Blue/2"], ["set", "--arc", "Red/3,,Blue/2.5"], ["set", "--tracks", "0"], ["set", "--tracks", "1"],
    ["set", "--tracks", "2", "--start", "@T0", "--end", "@T1"], ["set", "--start", "@T0", "--end", "@T0"],
    ["set", "--start", "@T2", "--tracks", "6", "--bpm-step", "2"], ["set", "--end", "@T3", "--exclude", "@T0", "--json"],
    ["set", "--start", "zzzz-no-such"], ["set", "--end", "a"], ["set", "--exclude", "a", "--exclude", "e"],
    ["set", "--bpm", "abc"], ["set", "--bpm", " 140 "], ["set", "--bpm", "126.5 - 124", "--bpm-step", "2", "--tracks", "8"],
    ["set", "--bpm", "109-120", "--tracks", "6"], ["set", "--bpm", "109-120", "--tracks", "25", "--json"], ["set", "--tracks", "5000"],
    ["set", "--min-stars", "5", "--arc", "peak", "--tracks", "40"], ["set", "--genre", "No Such Genre"],
    ["set", "--playlist", "gate CRATE", "--tracks", "10"], ["set", "--playlist", "No such list"],
    "!view145", ["set", "--tempo", "145", "--json", "--tracks", "12"], ["set", "--tempo", "145", "--arc", "peak"], ["set", "--tempo", "150"],
    ["set", "--arc", "mine"], "!history", ["set", "--arc", "mine"], ["set", "--arc", "mine", "--json", "--tracks", "10"],
    ["set", "--traktor", "--dry-run"], ["set", "--traktor", "--name", "Gate set"], ["set", "--traktor", "--name", "Gate set", "--arc", "peak"],
    ["set", "--traktor", "--name", "Gate two", "--tracks", "8", "--json"], ["set", "--remove", "Gate set", "--dry-run"],
    ["set", "--remove", "Gate set"], ["set", "--remove", "Gate set"], ["set", "--remove", "Gate two"],
    ({"PGREP": "0"}, ["set", "--traktor", "--name", "X"]), ({"PGREP": "0"}, ["set", "--remove", "X"]),
    ["set", "--nml", "@/none.nml", "--traktor", "--name", "X"], "!nonml", ["set"], ["set", "--traktor", "--name", "X"],
    ["set", "--playlist", "x"], "!nml", "!nodb", ["set"],
]
CRATES = [
    "!full", "!crate", ["crates"], ["crates", "--json"], ["crates", "--limit", "3"], ["crates", "--limit", "0"],
    ["crates", "--limit", "-3"], ["crates", "--limit", "1000"], ["crates", "--warmup-max-hype", "8", "--peak-min-hype", "3",
    "--closing-min-hype", "1", "--limit", "4"], ["crates", "--warmup-max-hype", "0", "--peak-min-hype", "11", "--json"],
    ["crates", "--bpm", "124-132", "--limit", "5"], ["crates", "--bpm", "abc"], ["crates", "--bpm", "1-2"],
    ["crates", "--genre", "techno", "--min-stars", "4"], ["crates", "--genre", "No Such Genre"],
    ["crates", "--exclude", "a", "--exclude", "e", "--json"], ["crates", "--playlist", "gate CRATE"],
    ["crates", "--playlist", "No such list"], ["crates", "--min-stars", "5", "--limit", "2"],
    ["crates", "--remove"], ["crates", "--traktor", "--dry-run"], ["crates", "--traktor"], ["crates", "--traktor", "--limit", "2"],
    ["crates", "--traktor", "--json", "--bpm", "124-128"], ["crates", "--remove", "--dry-run"], ["crates", "--remove"],
    ["crates", "--remove"], "!view145", ["crates", "--tempo", "145", "--json"], ["crates", "--tempo", "145", "--traktor"],
    ["crates", "--traktor"], ["crates", "--remove", "--tempo", "145"], ["crates", "--remove", "--tempo", "145"],
    ["crates", "--remove"], ["crates", "--tempo", "150"], ["crates", "--tempo", "0", "--limit", "1"],
    ({"PGREP": "0"}, ["crates", "--traktor"]), ({"PGREP": "0"}, ["crates", "--remove"]),
    ["crates", "--nml", "@/none.nml", "--traktor"], "!nonml", ["crates"], ["crates", "--traktor"], ["crates", "--remove"],
    ["crates", "--playlist", "x"], "!nml", "!nodb", ["crates"],
]
TRAKTOR = [
    "!full", ["traktor", "--dry-run"], ({"PGREP": "0"}, ["traktor"]), ({"PGREP": "0"}, ["traktor", "--dry-run", "--no-colors"]),
    ["traktor", "--undo"], ["traktor"], ["traktor"], ["traktor", "--undo"], ["traktor", "--undo"],
    ["traktor", "--genres-from-analysis", "--dry-run"], "!holds", "!uncolour", ["traktor", "--genres-from-analysis", "--overwrite-colors"],
    ["traktor", "--smartlists-only"], ["traktor", "--no-smartlists", "--no-colors"], ["traktor", "--smartlists-only", "--no-colors"],
    ["traktor", "--smartlists-only", "--no-colors", "--genres-from-analysis"], ["traktor", "--color-min-confidence", "0.9", "--overwrite-colors"],
    ["traktor", "--color-min-confidence", "2", "--overwrite-colors", "--dry-run"], ["traktor", "--no-colors", "--no-smartlists", "--smartlists-only"],
    "!touchnml", ["traktor", "--undo"], ({"PGREP": "0"}, ["traktor", "--undo"]), ["traktor", "--undo", "--force"],
    ["traktor", "--overwrite-colors", "--no-smartlists"], "!tempo", ["traktor"], ["traktor", "--undo"], ["traktor", "--dry-run"], "!notempo",
    ["traktor", "--nml", "@/none.nml"], ["traktor", "--nml", "@/collection.nml", "--dry-run"], "!nonml", ["traktor"], ["traktor", "--undo"],
    "!nml", "!dbaway", ["traktor"], ["traktor", "--undo"], "!dbback",
]
SYNC = [
    "!full", ["sync", "--dry-run"], ["sync", "--dry-run", "--json"], ["sync", "--only", "nope,hype"], ["sync", "--only", ""],
    ({"PGREP": "0"}, ["sync"]), ["sync", "--undo"], "!moved", "!samplegone", ["sync", "--only", "tracks,samples", "--dry-run", "--json"],
    ["sync", "--json"], ["sync"], ["sync", "--undo"], ["sync", "--undo"], ["sync", "--only", "crates"], ["sync", "--undo"],
    ["sync", "--only", "hype,genres,hype", "--json"], "!touchnml", ["sync", "--undo"], ["sync", "--undo", "--force"],
    "!gridplan", ["sync", "--only", "grids", "--dry-run", "--json"], ["sync", "--only", "cues", "--dry-run", "--json"],
    ["sync", "--only", "grids", "--json"], ["sync", "--only", "grids"],
    ["sync", "--undo"], ["sync", "--only", "grids,crates,tracks"], ["sync", "--undo"], "!nocueplan", "!cuewritten",
    ["sync", "--only", "cues", "--dry-run"], "!cuelast", ["sync", "--only", "cues", "--dry-run"], ["sync", "--only", "cues,samples", "--json"], ["sync", "--undo"], "!sample",
    ["sync", "--only", "samples", "--dry-run", "--json"], ["sync", "--only", "samples,cues"], ["sync", "--only", "samples"],
    ["sync", "--undo"], "!tempo", ["sync", "--json"], ["sync", "--undo"], "!notempo",
    ["sync", "--nml", "@/collection.nml", "--only", "genres,crates"], ["sync", "--undo", "--nml", "@/collection.nml"],
    "!lastapp", ["sync", "--undo"], "!lastjunk", ["sync", "--undo"], "!nonml", ["sync", "--json"], "!nml",
]
COPY = [
    "!full", ["sync", "--copy", "--dry-run"], ["sync", "--copy", "--dry-run", "--json"], ["sync", "--copy", "--only", "nope,cues"],
    ["sync", "--copy", "--only", "grids"], ({"PGREP": "0"}, ["sync", "--copy"]), ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "tracks,cues,playlists,samples", "--dry-run", "--json"],
    ["sync", "--copy", "--json"], ["sync", "--copy"], ["sync", "--undo", "--copy"], ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "colours,genres", "--json"], "!touchnml", ["sync", "--undo", "--copy"],
    ["sync", "--undo", "--copy", "--force"], ["sync", "--copy", "--only", "cues", "--json"], ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "playlists,playlists", "--json"], ["sync", "--undo", "--copy"],
    "!uncolour", ["sync", "--copy", "--only", "colours", "--dry-run", "--json"], ["sync", "--copy", "--only", "colours"],
    ["sync", "--undo", "--copy"], "!drop5", ["sync", "--copy", "--only", "tracks,cues,playlists", "--dry-run", "--json"],
    ["sync", "--copy", "--only", "tracks,cues,playlists,genres", "--json"], ["sync", "--undo", "--copy"],
    "!othernml", ["sync", "--copy", "--nml", "@/other.nml", "--only", "cues", "--dry-run", "--json"],
    ["sync", "--copy", "--nml", "@/other.nml", "--only", "cues,playlists"], ["sync", "--undo", "--copy", "--nml", "@/other.nml"],
    "!tempo", ["sync", "--copy", "--json"], ["sync", "--copy", "--only", "grids,samples"], "!notempo",
    "!copylastapp", ["sync", "--undo", "--copy"], "!rbgone", ["sync", "--copy", "--json"], ["sync", "--copy", "--only", "grids,cues"],
    "!rbback", "!nonml", ["sync", "--copy", "--json"], "!nml", ["sync", "--copy", "--only", "tracks,samples"],
]
# Rekordbox chosen: a writable copy of the real master.db (its ANLZ files copied too), Traktor's collection copied as
# the copy's source; both sides on one clock (TRACK_ANALYZER_REKORDBOX_CLOCK) and a HOME of their own (the sampler copies)
RBSYNC = [
    "!rb", ["sync", "--dry-run"], ["sync", "--dry-run", "--json"], ["sync", "--only", "nope,hype"],
    ({"PGREP": "0"}, ["sync"]), ["sync", "--undo"], "!rbmoved", "!samplegone",
    ["sync", "--only", "tracks,samples", "--dry-run", "--json"], ["sync", "--json"], ["sync"], ["sync", "--undo"],
    ["sync", "--undo"], ["sync", "--only", "crates"], "!rbtouch", ["sync", "--undo"], ["sync", "--undo", "--force"],
    ["sync", "--only", "hype,genres,hype", "--json"], "!rbuncolour", ["sync", "--only", "genres", "--json"],
    ["sync", "--undo"], "!rbgridplan", ["sync", "--only", "grids", "--dry-run", "--json"],
    ["sync", "--only", "cues", "--dry-run", "--json"], ["sync", "--only", "grids", "--json"], ["sync", "--undo"],
    ["sync", "--only", "grids,crates,tracks"], ["sync", "--undo"],
    ["sync", "--only", "cues,grids", "--nml", "@/rb/master.db", "--dry-run", "--json"], "!nocueplan", "!rbcuewritten",
    ["sync", "--only", "cues", "--dry-run"], ["sync", "--only", "cues", "--json"], ["sync", "--undo"],
    ["sync", "--only", "cues", "--json"], "!sample", ["sync", "--only", "samples", "--dry-run", "--json"], "!rbaway",
    ["sync", "--dry-run", "--json"], ["sync", "--undo"], "!rbreturn", ["sync", "--only", "samples,cues", "--json"],
    ["sync", "--undo"], "!lastapptk", ["sync", "--undo"], ["sync", "--only", "hype", "--dry-run"],
]
RBCOPY = [
    "!rb", ["sync", "--copy", "--dry-run"], ["sync", "--copy", "--dry-run", "--json"], ["sync", "--copy", "--only", "nope,cues"],
    ({"PGREP": "0"}, ["sync", "--copy"]), ["sync", "--undo", "--copy"], "!rbdrop5", "!rbuncolour",
    ["sync", "--copy", "--only", "tracks,cues,playlists,samples", "--dry-run", "--json"], ["sync", "--copy", "--json"],
    "!rbtouch", ["sync", "--undo", "--copy"], ["sync", "--undo", "--copy", "--force"], ["sync", "--copy", "--json"],
    ["sync", "--copy"], ["sync", "--undo", "--copy"], ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "colours,genres", "--json"], ["sync", "--copy", "--only", "grids", "--json"], "!tkgrids",
    ["sync", "--copy", "--only", "grids", "--dry-run", "--json"], ["sync", "--copy", "--only", "grids", "--json"],
    ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "cues", "--json"], ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "playlists,playlists", "--json"], ["sync", "--undo", "--copy"],
    ["sync", "--copy", "--only", "samples", "--dry-run", "--json"], "!nonml", ["sync", "--copy", "--json"], "!nml",
    "!rbaway", ["sync", "--copy", "--only", "tracks,colours,cues"], "!rbreturn",
    ["sync", "--copy", "--only", "cues,grids,playlists", "--nml", "@/rb/master.db", "--dry-run", "--json"],
]
# the other commands with Rekordbox chosen (14-2, fourteenth part), on the same home and clock as rbsync
RBHYPE = [
    "!rb", ["hype"], ["hype", "--json", "--limit", "3"], ["hype", "--colour", "red", "--least"], ["hype", "--gems"],
    ["hype", "--traktor", "--dry-run"], ({"PGREP": "0"}, ["hype", "--traktor"]), ["hype", "--traktor"], ["hype", "--traktor"],
    ["hype", "--traktor", "--clean-comment2"], ["hype", "--traktor", "--remove", "--dry-run"], ["traktor", "--undo"],
    ["hype", "--traktor", "--remove"], ["hype", "--traktor", "--remove"], "!rbuncolour", ["hype", "--colour", "red"],
    "!manualhype", ["hype", "--traktor", "--dry-run"], "!rbaway", ["hype", "--limit", "4"], ["hype", "--traktor"],
    ["hype", "--traktor", "--clean-comment2"], "!rbreturn", "!rbtouch", ["traktor", "--undo"], ["traktor", "--undo", "--force"],
    ["traktor", "--undo"],
]
RBSET = [
    "!rb", ["set", "--traktor", "--name", "Gate set"], ["set", "--traktor", "--name", "Gate set", "--arc", "peak"],
    ["set", "--traktor", "--name", "Gate two", "--tracks", "8", "--json"], ["set", "--remove", "Gate set", "--dry-run"],
    ["set", "--remove", "Gate set"], ["set", "--remove", "Gate set"], ({"PGREP": "0"}, ["set", "--traktor", "--name", "X"]),
    ({"PGREP": "0"}, ["set", "--remove", "Gate two"]), ["set", "--remove", "Gate two"], ["set", "--playlist", "@PL", "--tracks", "10"],
    ["set", "--playlist", "No such list"], ["set", "--playlist", "@PL", "--traktor", "--name", "From list", "--json"],
    ["traktor", "--undo"], "!view145", ["set", "--tempo", "145", "--traktor", "--name", "At 145"], ["set", "--remove", "At 145"],
    "!rbaway", ["set", "--traktor", "--name", "X"], ["set", "--remove", "X"], ["set", "--playlist", "@PL"], "!rbreturn",
    # stage 15-4a: masterPlaylists6.xml with comments, a processing instruction, character references, non-ASCII text
    "!x15rbxml", ["set", "--traktor", "--name", "Odd xml"], ["set", "--remove", "Odd xml"],
]
# stage 15-4d: the real gap rows ported (HOME is @/user). gap15d: a tempo view whose collection moved (found through the
# one chosen on the Setup tab when the view's folder is in it; the chosen one gone too), saved samples the database
# doesn't know (read by their comment). rbgap15d: set --arc mine from Rekordbox's History (the copy's own, then 3
# sessions of 8+ known tracks, a repeat, a track Rekordbox lacks, a short session), the unknown samples in its sampler.
GAP15D = [
    "!full", "!sample", "!sampleold", ["sync", "--only", "samples", "--dry-run", "--json"], ["sync", "--only", "samples", "--json"],
    ["sync", "--only", "samples"], "!view145", ["tempo", "load"], "!tvmoved", ["tempo", "nml"], ["traktor", "--dry-run"],
    ["tempo", "native", "--dry-run"], "!tvchosen", ["tempo", "nml"], ["traktor", "--dry-run"], ["hype", "--traktor", "--dry-run"],
    ["tempo", "native", "--dry-run"], ["tempo", "native"], ["tempo", "status"], ["tempo", "native"],
    # hype / stats / export follow the loaded view (cli.pick_library: its database, spreadsheet and cache), --native not
    "!view145", ["tempo", "load"], ["stats"], ["stats", "--native"], ["export"], ["hype", "--json"], ["hype", "--native"],
    ["hype", "--traktor", "--dry-run"], ["tempo", "native"],
    # own genres in use (the switch on Both, then Mine; too few examples: off): tag, the Smartlists of traktor, the
    # tempo view and sync's genres step take your trained genres too (known_genres)
    "!model", ["regenre"], ["tag", "--dry-run"], ["traktor", "--dry-run", "--json"], ({"PGREP": "0"}, ["traktor"]),
    ["traktor"], ["traktor", "--undo"], ["tempo", "nml"], ["tempo", "load", "--dry-run"], ["sync", "--only", "genres", "--dry-run"],
    ["sync", "--only", "genres", "--json"], ["sync", "--undo"], "!mine", ["regenre"], ["traktor", "--smartlists-only", "--dry-run", "--json"],
    ["sync", "--only", "genres,hype"], ["sync", "--undo"], "!few", ["traktor", "--dry-run", "--json"],
    # Traktor's state unclear (pgrep fails; a container): asked in a terminal (TTY: the answer typed), else ConfirmClosed
    ({"PGREP": "2"}, ["sync", "--only", "hype"]), ({"PGREP": "2", "TTY": "n\n"}, ["sync", "--only", "hype"]),
    ({"PGREP": "2", "TTY": "\x04"}, ["sync", "--only", "hype"]), ({"PGREP": "2", "TTY": "  YES \n"}, ["sync", "--only", "hype"]),
    ({"PGREP": "2", "TTY": "y\n"}, ["hype", "--traktor"]), ({"PGREP": "2", "TTY": "y\n"}, ["hype", "--traktor", "--dry-run"]),
    ({"TRACK_ANALYZER_CONTAINER": "1", "TTY": "nope\n"}, ["traktor"]), ({"TRACK_ANALYZER_CONTAINER": "1", "TTY": "y\n"}, ["traktor"]),
    ({"TRACK_ANALYZER_CONTAINER": "1"}, ["traktor"]), ({"PGREP": "2"}, ["hype", "--traktor"]),
]
RBGAP15D = [
    "!rb", ["set", "--arc", "mine"], "!rbsets", ["set", "--arc", "mine"], ["set", "--arc", "mine", "--json", "--tracks", "10"],
    "!sample", "!sampleold", ["sync", "--only", "samples", "--dry-run", "--json"], ["sync", "--only", "samples", "--json"],
    # own genres in use with Rekordbox: its Smartlists take your trained genres too; Rekordbox's state unclear:
    # ConfirmClosed, never asked (rekordbox.check_closed), in a terminal too
    "!model", ["regenre"], ["traktor", "--dry-run", "--json"], ["sync", "--only", "genres", "--json"], ["sync", "--undo"],
    "!mine", ["regenre"], ["traktor", "--smartlists-only", "--json"],
    ({"PGREP": "2"}, ["sync", "--only", "genres"]), ({"PGREP": "2", "TTY": "y\n"}, ["sync", "--only", "genres"]),
    ({"PGREP": "2"}, ["hype", "--traktor"]), "!view145", ({"PGREP": "2"}, ["tempo", "load"]), ["tempo", "load"],
    ({"PGREP": "2"}, ["tempo", "native"]), ["tempo", "native"],
]
C15 = [  # stage 15-4a: edge cases Rust used to hand to Python, now its own (HOME is @/user)
    "!full",
    # dj_genres.json "needs" as Python iterates them: a string (its characters), a dict (its keys), a number, null,
    # a list inside a group, a number among the styles
    "!x15rules=str", ["styles"], "!x15rules=dict", ["styles"], "!x15rules=num", ["styles"], "!x15rules=null", ["styles"],
    "!x15rules=nested", ["styles"], "!x15rules=numstyle", ["styles"], "!x15rules=onlynum", ["styles"], "!norules",
    # --arc / --bpm with other scripts' digits and spaces (re's \d and \s, float()), non-ASCII text in the messages
    ["set", "--arc", "Red/\u0669,Blue/\u0662", "--tracks", "8"], ["set", "--arc", "\u0663\u2003/\u20037, Red/2", "--tracks", "8"],
    ["set", "--arc", "R\u00f6tt/3,Blue/2"], ["set", "--arc", "Red/x\u00e9,Blue/2"], ["set", "--arc", "Red/\u00b2,Blue/2"],
    ["set", "--bpm", "\u0661\u0662\u0664-\u0661\u0663\u0662", "--tracks", "6"], ["set", "--bpm", "\u3000126\u3000", "--tracks", "6"],
    ["set", "--bpm", "1\u00b26"],
    # scan --write-tags: str.lower past ASCII, checked before anything is scanned (a missing folder all the same)
    ["scan", "@/nolib", "--write-tags", "\uff27\uff25\uff2e\uff32\uff25"], ["scan", "@/nolib", "--write-tags", "GENRE,\u03a3\u0391\u03a3"],
    ["scan", "@/nolib", "--write-tags", "\u0130KEY"],
    # repr() of non-ASCII text in messages
    ["edit", "zzzz-no-such", "--colour", "R\u00f6tlich\u200b"], ["edit", "zzzz-no-such", "--key", "\uff28"],
    ["analyze", "@/none.wav", "--offset", "1:\u00e9"],
    # Traktor's COLOR as other scripts' digits: \u0663 is 3; \u00b2 passes isdigit() and int() raises
    "!x15colour=\u0663", ["hype", "--limit", "3", "--json"], "!x15colour=\u00b2", ["hype", "--limit", "3"], "!x15colour=3",
    # the tag-writing setting: a character reference, two Values (the regex's greedy [^>]* takes the last)
    "!x15tsi=ref", ["hype", "--traktor", "--dry-run"], "!x15tsi=two", ["hype", "--traktor", "--dry-run"], "!notagwrite",
    # mixes --logs ~user: a user there is, one there isn't
    ["mixes", "--logs", "~nobody", "--json"], ["mixes", "--logs", "~nosuchuser15/logs"],
    # clips describe: an analysis whose file starts with ~ (Path() keeps it)
    "!x15tilde", ["clips", "describe", "@/tilde.json", "@/tilde.json"],
]
RBCRATES = [
    "!rb", ["crates", "--traktor", "--dry-run"], ["crates", "--traktor"], ["crates", "--traktor", "--limit", "2"],
    ["crates", "--traktor", "--json", "--bpm", "124-128"], ["crates", "--playlist", "@PL", "--json"],
    ["crates", "--playlist", "No such list"], ["crates", "--remove", "--dry-run"], ["crates", "--remove"], ["crates", "--remove"],
    "!view145", ["crates", "--tempo", "145", "--traktor"], ["crates", "--traktor"], ["crates", "--remove", "--tempo", "145"],
    ["crates", "--remove", "--tempo", "145"], ({"PGREP": "0"}, ["crates", "--traktor"]), ({"PGREP": "0"}, ["crates", "--remove"]),
    ["crates", "--remove"], ["traktor", "--undo"], "!rbaway", ["crates", "--traktor"], ["crates", "--remove"], "!rbreturn",
]
RBTEMPO = [
    "!rb", ["tempo", "load", "--dry-run"], "!view145", ["tempo", "load", "--dry-run"], ({"PGREP": "0"}, ["tempo", "load"]),
    ["tempo", "load"], ["tempo", "load"], ["tempo", "status"], ["tempo", "load", "--bpm", "150"], "!rbkept",
    ["tempo", "native", "--dry-run"], ({"PGREP": "0"}, ["tempo", "native"]), ["tempo", "native"], ["tempo", "native"],
    ["tempo", "status"], "!holds", "!rbuncolour", ["tempo", "load"], "!rbaway", ["tempo", "native"], "!rbreturn",
    ["tempo", "native", "--dry-run"], ["tempo", "native"], "!rbaway", ["tempo", "load"], "!rbreturn", ["traktor", "--undo"],
]
RBTRAKTOR = [
    "!rb", ["traktor", "--dry-run"], ({"PGREP": "0"}, ["traktor"]), ({"PGREP": "0"}, ["traktor", "--dry-run", "--no-colors"]),
    ["traktor", "--undo"], ["traktor"], ["traktor"], ["traktor", "--undo"], ["traktor", "--undo"],
    ["traktor", "--genres-from-analysis", "--dry-run"], "!holds", "!rbuncolour", ["traktor", "--genres-from-analysis", "--overwrite-colors"],
    ["traktor", "--smartlists-only"], ["traktor", "--no-smartlists", "--no-colors"], ["traktor", "--smartlists-only", "--no-colors"],
    ["traktor", "--smartlists-only", "--no-colors", "--genres-from-analysis"], ["traktor", "--color-min-confidence", "0.9", "--overwrite-colors"],
    ["traktor", "--color-min-confidence", "2", "--overwrite-colors", "--dry-run"], ["traktor", "--no-colors", "--no-smartlists", "--smartlists-only"],
    ({"PGREP": "2", "TRACK_ANALYZER_TRAKTOR_CLOSED": "1"}, ["traktor", "--no-colors"]),
    "!rbtouch", ["traktor", "--undo"], ({"PGREP": "0"}, ["traktor", "--undo"]), ["traktor", "--undo", "--force"],
    "!rbaway", ["traktor"], ["traktor", "--undo"], "!rbreturn", "!dbaway", ["traktor"], ["traktor", "--undo"], "!dbback",
]
RBNAMES = [
    "!rbmini", ["names", "--dry-run"], ["names", "--undo", "--dry-run"], ["names", "--undo"], ({"PGREP": "0"}, ["names"]),
    ["names", "--dry-run"], ["names", "--undo", "--dry-run"], "!retitle", ["names", "--undo"], ["names", "--undo"], ["names"],
    "!rbaway", ["names", "--undo"], ["names"], "!rbreturn", ["names"],
]
RBEDIT = [
    "!rbmini", ["edit", "@T0", "--colour", "Red", "--dry-run"], ["edit", "@T0", "--colour", "Red"], ["edit", "@T0", "--colour", "Red"],
    ["edit", "@T0", "--key", "Am"], ["edit", "@T0", "--colour", "2", "--key", "Am"],
    ["edit", "@T1", "--genre", "Acid House", "--hype", "7", "--bpm", "128.4"], ["edit", "@T1", "--clear", "genre", "--clear", "hype"],
    ["edit", "@T1", "--genre", "Techno"], ["edit", "@T2", "--hype", "5"], "!rbhypecomment", ["edit", "@T2", "--hype", "5", "--dry-run"],
    ["edit", "@T2", "--hype", "5"], ["edit", "@T2", "--clear", "hype"], ["edit", "@T3", "--no-traktor", "--colour", "magenta"],
    ({"PGREP": "0"}, ["edit", "@T0", "--colour", "Blue"]), "!rbtempo", ["edit", "@T0", "--colour", "Blue"], "!notempo",
    "!rbnotrack", ["edit", "@T3", "--genre", "House"], "!rbaway", ["edit", "@T0", "--colour", "Violet"], "!rbreturn",
    ["edit", "@T0", "--clear", "colour"], ["traktor", "--undo"], ["edit"],
]
RB_CLOCK = lambda k: f"{1764514800 + 60 * k},{770 + k}"  # 2025-11-30 15:00 UTC on (no DST change near it), a minute a case
NML = Path.home() / "Documents/Native Instruments/Traktor 4.5.0/collection.nml"


TEMPO = [
    "!full", ["tempo", "status"], ["tempo", "report", "--bpm", "150"], ["tempo", "status"], "!view145",
    ["tempo", "status"], ["tempo", "report"], ["tempo", "report", "--json"], ["tempo", "report", "--limit", "3"],
    ["tempo", "report", "--limit", "0", "--json"], ["tempo", "report", "--limit", "-2"], ["tempo", "export"], ["tempo", "export", "--out", "@/x/v.csv"],
    ["tempo", "nml"], ["tempo", "nml", "--out", "@/v.nml"], ["tempo", "nml", "--bpm", "150"],
    ["tempo", "load", "--dry-run"], ({"PGREP": "0"}, ["tempo", "load"]), "!tagwrite", ["tempo", "load"],
    ["tempo", "load", "--dry-run"], "!notagwrite", "!clock", ["tempo", "load", "--bpm", "150"], ["tempo", "load"],
    ["tempo", "load"], ["tempo", "status"], ["tempo", "nml"], ["tempo", "report", "--limit", "2"],
    ["tempo", "native", "--dry-run"], ({"PGREP": "0"}, ["tempo", "native"]), ["tempo", "native"], ["tempo", "native"],
    ["tempo", "status"], "!tagwrite", ["tempo", "load", "--force", "--json"], ["tempo", "native", "--nml", "@/collection.nml"],
    "!notagwrite", ["tempo", "load", "--nml", "@/none.nml"], "!nonml", ["tempo", "load"], ["tempo", "nml"],
    ["tempo", "status"], "!nml", "!nodb", ["tempo", "report"], ["tempo", "export"],
]


# appcmds (stage 14-5): setup, install and update on a stand-in app (TRACK_ANALYZER_APP=@/app, version 1.0.0, a dev
# build's COMMIT) and a release list whose zips are file:// URLs (no network: curl reads them; Python's urllib fallback
# is sent to a closed port and its lines dropped, the binary has none); a fake curl first on PATH (FAKECURL=ok writes a
# stand-in model, =fail fails, else the real curl). Then the app as a git clone (@ itself, origin a bare repo in @):
# the blockers, the pull, undo, a clone with its own commit, and the pull that moves the app to the clone's top.
_UP_ENV = {"FAKECURL": "ok"}
APPCMDS = [
    "!appmake", ["install", "rubberband"], ["install", "nope"], ["setup"], "!appmodels=partial", (_UP_ENV, ["setup", "--no-maest"]),
    (_UP_ENV, ["setup"]), "!appmodels=req", ({"FAKECURL": "fail"}, ["setup", "--no-maest"]),
    ["update", "--check"], ["update", "--undo"], ["update", "--dry-run"], "!appro", ["update"], "!apprw", ["update"],
    ["update", "--check"], ["update"], ["update", "--undo", "--dry-run"], ["update", "--undo"], ["update", "--undo"],
    "!apprel=badsha", ["update"], "!apprel=nozip", ["update"], ["update", "--dry-run"], "!apprel=twotops", ["update"],
    "!apprel=unsafe", ["update"], "!apprel=notapp", ["update"], "!apprel=junk", ["update"], "!apprel=nodigest", ["update", "--dry-run"],
    "!apprel=none", ["update", "--check"], ["update"], "!apprel=good",
    ({"TRACK_ANALYZER_CONTAINER": "1"}, ["update"]), ({"TRACK_ANALYZER_CONTAINER": "1"}, ["update", "--check"]),
    "!appgit", ["update", "--check"], "!appgit=branch", ["update"], ["update", "--check"], "!appgit=main", "!appgit=dirty", ["update"],
    "!appgit=clean", ["update", "--dry-run"], ["update"], ["update"], ["update", "--check"], ["update", "--undo", "--dry-run"],
    ["update", "--undo"], ["update", "--undo"], "!appgit=local", ["update"], "!appgit=drop", "!appgit=move", ["update", "--dry-run"],
    ["update"], ["update", "--check"],
]
_FAKE_CURL = """#!/bin/sh
case "$FAKECURL" in
  ok) out=""; prev=""; for a in "$@"; do [ "$prev" = "-o" ] && out="$a"; prev="$a"; done
      case "$out" in *.json.part) printf '{"classes": ["Electronic---House"]}' > "$out";; *) printf model > "$out";; esac; exit 0;;
  fail) exit 7;;
  *) exec /usr/bin/curl "$@";;
esac
"""
_GIT_ENV = {"GIT_AUTHOR_NAME": "Gate", "GIT_AUTHOR_EMAIL": "gate@example.invalid", "GIT_COMMITTER_NAME": "Gate",
            "GIT_COMMITTER_EMAIL": "gate@example.invalid", "GIT_AUTHOR_DATE": "2026-11-30T12:00:00Z",
            "GIT_COMMITTER_DATE": "2026-11-30T12:00:00Z", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}


def _git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=cwd, env={**os.environ, **_GIT_ENV}, capture_output=True, text=True, check=True).stdout


def _app_files(version: str, extra: dict | None = None) -> dict[str, tuple[bytes, int]]:
    """The stand-in app's files {path: (bytes, mode)}."""
    files = {"pyproject.toml": (f'[project]\nname = "stand-in"\nversion = "{version}"\n'.encode(), 0o644),
             "README.md": (b"old\n", 0o644), "launcher.command": (b"echo old\n", 0o755),
             "src/dj_track_analyzer/__init__.py": (b"v = 1\n", 0o644), "src/dj_track_analyzer/gone.py": (b"gone\n", 0o644)}
    return {**files, **(extra or {})}


def _zip(path: Path, entries: list[tuple[str, bytes, int]]) -> None:
    import zipfile

    with zipfile.ZipFile(path, "w") as zf:
        for k, (name, data, mode) in enumerate(entries):
            i = zipfile.ZipInfo(name, (2026, 11, 30, 12, 0, 0))
            i.external_attr = (0o40755 if name.endswith("/") else 0o100000 | mode) << 16 if mode else 0
            i.compress_type = zipfile.ZIP_DEFLATED if k % 2 else zipfile.ZIP_STORED
            zf.writestr(i, data)


_T = "track-analyzer/"
_GOOD = [(_T, b"", 0o755), (_T + "pyproject.toml", b'[project]\nname = "stand-in"\nversion = "1.5.0"\n', 0o644),
         (_T + "README.md", b"new\n", 0o644), (_T + "launcher.command", b"echo new\n", 0o755),
         (_T + "src/dj_track_analyzer/__init__.py", b"v = 1\n", 0o644), (_T + "src/dj_track_analyzer/new.py", b"new\n", 0),
         (_T + "data/evil.txt", b"never\n", 0o644), (_T + "zz/new.txt", b"zz\n", 0o644), (_T + "docs/", b"", 0o755)]
_ZIPS = {"good": _GOOD, "twotops": _GOOD + [("other/x", b"x", 0o644)], "unsafe": _GOOD + [(_T + "src/../../x", b"x", 0o644)],
         "notapp": [e for e in _GOOD if "dj_track_analyzer" not in e[0]]}


def _app_action(a: str, h: Path) -> None:
    """appcmds' fixtures: the stand-in app, its releases, the models, the git clone (see APPCMDS)."""
    from dj_track_analyzer import model_files

    app, rel = h / "app", h / "rel"
    def write_app(root: Path, files: dict) -> None:
        for r, (b, m) in files.items():
            (root / r).parent.mkdir(parents=True, exist_ok=True)
            (root / r).write_bytes(b)
            (root / r).chmod(m)
    def releases(which: str) -> None:
        d = h / "releases"
        d.mkdir(exist_ok=True)
        for f in d.iterdir():
            f.unlink()
        if which == "none":
            return
        z = rel / ("good.zip" if which in ("good", "badsha", "nodigest") else f"{which}.zip")
        sha = hashlib.sha256(z.read_bytes()).hexdigest() if z.exists() else ""
        asset = {"name": "track-analyzer-1.5.0.zip", "browser_download_url": f"file://{z}", "size": 1,
                 "digest": "" if which == "nodigest" else "sha256:" + ("0" * 64 if which == "badsha" else sha)}
        r15 = {"tag_name": "v1.5.0", "body": "New things.", "html_url": "https://example.invalid/v1.5.0",
               "published_at": "2026-11-30T10:00:00Z", "assets": [] if which == "nozip" else [asset]}
        r10 = {"tag_name": "v1.0.0", "body": "First.", "html_url": "https://example.invalid/v1.0.0",
               "published_at": "2026-10-01T10:00:00Z", "assets": []}
        (d / "puppi3-music__puppi3s-dj-tools.json").write_text(json.dumps([r15, r10]))
    if a == "!appmake":
        write_app(app, _app_files("1.0.0", {"COMMIT": (b"abcdef1234567\n", 0o644), "data/keep.txt": (b"mine\n", 0o644),
                                            "src/dj_track_analyzer/__pycache__/x.cpython-311.pyc": (b"pyc", 0o644)}))
        rel.mkdir()
        for name, entries in _ZIPS.items():
            _zip(rel / f"{name}.zip", entries)
        (rel / "junk.zip").write_bytes(b"not a zip at all")
        (h / "bin").mkdir()
        (h / "bin" / "curl").write_text(_FAKE_CURL)
        (h / "bin" / "curl").chmod(0o755)
        releases("good")
        models = h / "models"
        for name in {**model_files.MODEL_FILES, **model_files.MAEST_FILES, **model_files.MOOD_FILES,
                     **model_files.INSTRUMENT_FILES, **model_files.EXTRA_HEAD_FILES}:
            if not (models / name).exists() or not (models / name).stat().st_size:
                (models / name).write_bytes(b"x")
    elif a == "!appmodels=partial":  # MAEST and the mood heads gone
        for name in {**model_files.MAEST_FILES, **model_files.MOOD_FILES}:
            (h / "models" / name).unlink()
    elif a == "!appmodels=req":  # a required one gone, an empty one (counts as missing)
        (h / "models" / "discogs-effnet-bs64-1.pb").unlink()
        (h / "models" / "genre_discogs400-discogs-effnet-1.pb").write_bytes(b"")
    elif a == "!appro":  # a folder the update can't write into: it fails halfway and puts back what it wrote
        (app / "zz").mkdir(exist_ok=True)
        (app / "zz").chmod(0o555)
    elif a == "!apprw":
        (app / "zz").chmod(0o755)
        (app / "zz").rmdir()
    elif a.startswith("!apprel="):
        releases(a.split("=", 1)[1])
    elif a == "!appgit":  # the app as a clone: @ is the repo (app/ in it), origin a bare repo with the next commit
        shutil.rmtree(app)
        write_app(app, _app_files("1.0.0", {"data/keep.txt": (b"mine\n", 0o644),
                                            "src/dj_track_analyzer/__pycache__/x.cpython-311.pyc": (b"pyc", 0o644)}))
        work = h / "work"
        work.mkdir()
        _git(work, "init", "-q", "-b", "main")
        write_app(work / "app", _app_files("1.0.0"))
        _git(work, "add", "-A")
        _git(work, "commit", "-q", "-m", "The app at 1.0.0")
        _git(h, "init", "-q", "--bare", "-b", "main", "origin.git")
        _git(work, "push", "-q", str(h / "origin.git"), "main")
        _git(h, "init", "-q", "-b", "main")
        _git(h, "remote", "add", "origin", str(h / "origin.git"))
        _git(h, "fetch", "-q", "origin", "main")
        _git(h, "reset", "-q", "FETCH_HEAD")  # the index at origin's commit; app/ already as it is there
        write_app(work / "app", _app_files("1.4.1", {"src/dj_track_analyzer/new.py": (b"new\n", 0o644)}))
        _git(work, "add", "-A")
        _git(work, "commit", "-q", "-m", "Update to 1.4.1")
        _git(work, "push", "-q", str(h / "origin.git"), "main")
    elif a == "!appgit=branch":
        _git(h, "checkout", "-q", "-b", "feature")
    elif a == "!appgit=main":
        _git(h, "checkout", "-q", "main")
    elif a == "!appgit=dirty":
        (app / "README.md").write_bytes(b"changed\n")
    elif a == "!appgit=clean":
        _git(h, "checkout", "-q", "--", "app/README.md")
    elif a == "!appgit=local":  # a commit of the clone's own
        (app / "README.md").write_bytes(b"mine\n")
        _git(h, "commit", "-q", "-am", "Mine")
    elif a == "!appgit=drop":
        _git(h, "reset", "-q", "--hard", "HEAD~1")
    elif a == "!appgit=move":  # origin's next commit moves the app to the repo's top
        work = h / "work"
        for f in (work / "app").iterdir():
            shutil.move(str(f), str(work / f.name))
        (work / "app").rmdir()
        write_app(work, {"pyproject.toml": (b'[project]\nname = "stand-in"\nversion = "1.5.0"\n', 0o644)})
        _git(work, "add", "-A")
        _git(work, "commit", "-q", "-m", "Move the app to the top")
        _git(work, "push", "-q", str(h / "origin.git"), "main")
        shutil.rmtree(work)  # untracked in @: it would be moved into the app's place otherwise
    else:
        raise SystemExit(f"appcmds: unknown action {a}")


def _binary() -> Path:
    subprocess.run(["sh", "scripts/dsp-rust-mac.sh", "app"], cwd=ROOT, check=True)  # with the decoder (keys, ...)
    return ROOT / "target/release/dj-track-analyzer"


def _key(p: str) -> str:
    st = os.stat(p)
    return hashlib.sha1(f"{VERSION}|{p}|{st.st_size}|{int(st.st_mtime)}".encode()).hexdigest()


def _nml(home: Path, tracks: list[str], lib: Path, common: str) -> None:
    """A copy of the Traktor collection with the tracks' entries pointing at their copies in lib."""
    from dj_track_analyzer import traktor

    text = NML.read_text(encoding="utf-8")
    want = set(tracks)

    def fix(m: re.Match) -> str:
        e = m.group(0)
        loc = re.search(r"<LOCATION\b[^>]*>", e)
        if not loc or not want.intersection(traktor.location_paths(traktor.attrs(loc.group(0)))):
            return e
        p = next(x for x in traktor.location_paths(traktor.attrs(loc.group(0))) if x in want)
        c = Path(str(lib) + p[len(common):])
        d = "".join("/:" + part for part in c.parent.parts[1:]) + "/:"
        new = re.sub(r'DIR="[^"]*"', f'DIR="{traktor.esc(d)}"', loc.group(0))
        return e.replace(loc.group(0), new)

    (home / "collection.nml").write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", fix, text, flags=re.S), encoding="utf-8")
    (home / "settings.json").write_text(json.dumps({"traktor_collection": str(home / "collection.nml")}), encoding="utf-8")


def _strip_names(home: Path, tracks: list[str], common: str) -> None:
    """Artist and title out of 4 copies, title out of a fifth (their files and collection rows)."""
    import mutagen

    con = sqlite3.connect(home / "collection.db")
    for i, p in enumerate(tracks[:5]):
        c = str(home / "lib") + p[len(common):]
        f = mutagen.File(c, easy=True)
        for k in (("title",) if i == 4 else ("artist", "title")):
            if f.tags is not None and k in f.tags:
                del f.tags[k]
            con.execute(f"UPDATE tracks SET {k}=NULL WHERE path=?", (c,))
        f.save()
    con.commit()


def _home(home: Path, tracks: list[str] | None, nml: bool = False) -> None:
    """A copy of data/: whole, or (tracks) a mini library of those files, cache rows seeded under their keys."""
    (home / "models").mkdir(parents=True)
    shutil.copy2(DATA / "collection.db", home)
    if (DATA / "settings.json").exists():
        shutil.copy2(DATA / "settings.json", home)
    for f in (DATA / "models").glob("*.json"):
        shutil.copy2(f, home / "models")
    for f in ("discogs-effnet-bs64-1.pb", "genre_discogs400-discogs-effnet-1.pb", "discogs-maest-30s-pw-519l-2.pb"):
        (home / "models" / f).touch()  # check_rules only asks that they're there
    if tracks is None:
        return
    lib = home / "lib"
    common = os.path.commonpath(tracks)
    con = sqlite3.connect(home / "collection.db")
    con.execute("CREATE TEMP TABLE keep (p TEXT)")
    con.executemany("INSERT INTO keep VALUES (?)", [(p,) for p in tracks])
    con.execute("DELETE FROM tracks WHERE path NOT IN (SELECT p FROM keep)")
    con.execute("UPDATE tracks SET path=?||substr(path, ?), folder=?||substr(folder, ?)",
                (str(lib), len(common) + 1, str(lib), len(common) + 1))
    # the saved original tags too: left pointing at the real files, `untag` put them back into the real library
    con.execute("DELETE FROM original_tags WHERE path NOT IN (SELECT p FROM keep)")
    con.execute("UPDATE original_tags SET path=?||substr(path, ?)", (str(lib), len(common) + 1))
    con.commit()
    shutil.copy2(DATA / "cache.db", home)
    cache = sqlite3.connect(home / "cache.db")
    for p in tracks:
        c = str(lib) + p[len(common):]
        Path(c).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(p, c)
        for t in ("emb", "deep"):
            cols = "".join("," + r[1] for r in cache.execute(f"PRAGMA table_info({t})") if r[1] not in ("k", "path"))
            cache.execute(f"INSERT OR REPLACE INTO {t} SELECT ?, ?{cols} FROM {t} WHERE path=? ORDER BY rowid DESC LIMIT 1",
                          (_key(c), c, p))
    cache.commit()
    if nml:
        _nml(home, tracks, lib, common)
        _strip_names(home, tracks, common)
        cache.close()
        con = sqlite3.connect(home / "cache.db")  # the stripped copies' new keys
        for p in tracks[:5]:
            c = str(lib) + p[len(common):]
            for t in ("emb", "deep"):
                con.execute(f"UPDATE OR REPLACE {t} SET k=? WHERE path=?", (_key(c), c))
        con.commit()


GRID_ROLES: dict[str, str] = {}  # @G0, @GS (has a stem), @GM (made an m4a), @GK (48 kHz), @GD (BPM off), @GB (junk), @GX (gone)


def _grid_tracks(ok: list[str]) -> list[str]:
    """20 tracks Traktor has a grid for, the first with a stem file (GRID_ROLES' paths set)."""
    from dj_track_analyzer import cues, gridfix

    g = cues.grids(str(NML))
    cands = [p for p in ok if p in g and not g[p].get("nogrid")]
    pick = random.Random(7).sample(cands, min(20, len(cands)))
    stem = next((p for p in pick if gridfix.find_stem(Path(p))), None) or next((p for p in cands if gridfix.find_stem(Path(p))), None)
    if stem is None:
        raise SystemExit("native: the grids group needs a track with a stem file")
    pick = [stem] + [p for p in pick if p != stem][:19]
    GRID_ROLES.update(zip(("@GS", "@GM", "@GK", "@GD", "@GB", "@GX", "@G0"), pick))
    return pick


def _grid_action(a: str, home: Path, tracks: list[str]) -> None:
    from dj_track_analyzer import cues, gridfix, traktor

    lib, common = home / "lib", os.path.commonpath(tracks)
    copy = lambda p: str(lib) + p[len(common):]  # noqa: E731
    nml = home / "collection.nml"
    if a == "!gnml":  # Traktor's collection with only the tracks, pointing at the copies; their cue bars; the stem file
        want = {p: copy(p) for p in tracks}

        def fix(m: re.Match) -> str:
            e = m.group(0)
            loc = re.search(r"<LOCATION\b[^>]*>", e)
            p = next((x for x in traktor.location_paths(traktor.attrs(loc.group(0))) if x in want), None) if loc else None
            if p is None:
                return ""
            d = "".join("/:" + part for part in Path(want[p]).parent.parts[1:]) + "/:"
            return e.replace(loc.group(0), re.sub(r'DIR="[^"]*"', f'DIR="{traktor.esc(d)}"', loc.group(0)))

        nml.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", fix, NML.read_text(encoding="utf-8"), flags=re.S), encoding="utf-8")
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(nml)}))
        g = cues.grids(str(NML))
        con = sqlite3.connect(home / "cache.db")
        for p in tracks:
            grid = cues._grid_key(g[p]["bpm"], g[p]["grid_ms"])
            row = con.execute("SELECT duration, starts, feats FROM bars WHERE path=? AND grid=? ORDER BY rowid DESC LIMIT 1", (p, grid)).fetchone()
            if row:
                con.execute("INSERT OR REPLACE INTO bars VALUES (?,?,?,?,?,?)",
                            (hashlib.sha1(f"{copy(p)}|{grid}".encode()).hexdigest(), copy(p), grid, *row))
        con.commit()
        stem = gridfix.find_stem(Path(GRID_ROLES["@GS"]))
        (home / "stems" / stem.parent.name).mkdir(parents=True)
        shutil.copy2(stem, home / "stems" / stem.parent.name / stem.name)
        (home / "Traktor Settings.tsi").write_text(f'<Entry Name="Browser.Dir.GeneratedStems" Type="3" Value="{home}/stems/"></Entry>\n')
        return
    if a == "!godd":  # a grid 40 ms late (the stem one), a BPM 0.03% off, an m4a, a 48 kHz MP3, junk, a file gone
        text = nml.read_text(encoding="utf-8")

        def entry(p: str, f) -> None:
            nonlocal text
            c = copy(GRID_ROLES[p])
            d, n = "".join("/:" + part for part in Path(c).parent.parts[1:]) + "/:", Path(c).name
            for m in re.finditer(r"<ENTRY\b.*?</ENTRY>", text, flags=re.S):
                if f'DIR="{traktor.esc(d)}"' in m.group(0) and f'FILE="{traktor.esc(n)}"' in m.group(0):
                    text = text[:m.start()] + f(m.group(0)) + text[m.end():]
                    return
            raise SystemExit(f"native: no entry for {c}")

        late = lambda t: re.sub(r'START="([\d.]+)"', lambda x: f'START="{float(x.group(1)) + 40:.6f}"', t) if 'TYPE="4"' in t else t  # noqa: E731
        entry("@GS", lambda e: re.sub(r"<CUE_V2\b[^>]*>", lambda m: late(m.group(0)), e))
        entry("@GD", lambda e: re.sub(r'(<TEMPO\b[^>]*BPM=")([\d.]+)"', lambda m: f'{m.group(1)}{float(m.group(2)) * 1.0003:.6f}"', e, count=1))
        made = home.parent / "grid-made"
        made.mkdir(exist_ok=True)
        for role, ext, args in (("@GM", ".m4a", ["-c:a", "aac", "-b:a", "192k"]), ("@GK", ".mp3", ["-ar", "48000", "-c:a", "libmp3lame", "-b:a", "320k"])):
            src = Path(copy(GRID_ROLES[role]))
            out = made / (src.stem + ext)
            if not out.exists():  # made once, the same bytes on both sides
                subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), "-map", "0:a:0", "-map_metadata", "0", *args, str(out)], check=True)
            src.unlink()
            shutil.copy2(out, src.with_suffix(ext))
            if ext == ".m4a":
                entry(role, lambda e, s=src: e.replace(f'FILE="{traktor.esc(s.name)}"', f'FILE="{traktor.esc(s.with_suffix(ext).name)}"'))
        nml.write_text(text, encoding="utf-8")
        Path(copy(GRID_ROLES["@GB"])).write_bytes(b"not audio at all" * 64)
        Path(copy(GRID_ROLES["@GX"])).unlink()
        return
    if a == "!gplan":  # the late grid's fix approved, and one on a grid that changed since
        g = cues.grids(str(nml))
        s, d = copy(GRID_ROLES["@GS"]), copy(GRID_ROLES["@G0"])
        con = sqlite3.connect(home / "collection.db")
        con.execute("CREATE TABLE IF NOT EXISTS grid_plan (path TEXT PRIMARY KEY, bpm REAL, grid_ms REAL, shift_ms REAL, at TEXT)")
        con.executemany("INSERT INTO grid_plan VALUES (?,?,?,?,'T')", [(s, g[s]["bpm"], g[s]["grid_ms"], -40.0),
                                                                       (d, g[d]["bpm"], g[d]["grid_ms"] + 1, 20.0)])
        con.commit()


CUE_ROLES: dict[str, str] = {}  # @C0..@C5, @CM (made an m4a), @CK (48 kHz), @CB (junk), @CX (gone)


def _cue_tracks(ok: list[str]) -> list[str]:
    """20 tracks Traktor has a grid for, MP3s first among the roles (the m4a and 48 kHz copies are made from them)."""
    from dj_track_analyzer import cues

    g = cues.grids(str(NML))
    pick = random.Random(9).sample([p for p in ok if p in g and not g[p].get("nogrid")], 20)
    pick.sort(key=lambda p: not p.lower().endswith(".mp3"))
    CUE_ROLES.update(zip(("@CM", "@CK", "@CB", "@CX", "@C0", "@C1", "@C2", "@C3", "@C4", "@C5"), pick))
    return pick


def _train_tracks(ok: list[str]) -> list[str]:
    """36 gridded tracks with 3+ of your own cue points and their bars and waveform in data/cache.db."""
    from dj_track_analyzer import cues

    g = cues.grids(str(NML))
    con = sqlite3.connect(DATA / "cache.db")
    have = {p for p, gr in con.execute("SELECT path, grid FROM bars")
            if p in g and gr == cues._grid_key(g[p]["bpm"], g[p]["grid_ms"])} & {p for (p,) in con.execute("SELECT path FROM wave")}
    pick = [p for p in ok if p in have and not g[p].get("nogrid") and sum(c["type"] == "cue" for c in g[p]["cues"]) >= 3]
    return sorted(random.Random(10).sample(pick, min(36, len(pick))))


def _colour_tracks(ok: list[str]) -> list[str]:
    """42 coloured tracks, 6 per colour, with their embeddings and deep rows in data/cache.db."""
    from dj_track_analyzer import colors

    tc = colors.read_traktor_colors(str(NML))[1]
    con = sqlite3.connect(DATA / "cache.db")
    have = {p for (p,) in con.execute("SELECT path FROM emb")} & {p for (p,) in con.execute("SELECT path FROM deep")}
    pick = []
    for c in range(1, 8):
        pick += random.Random(20 + c).sample(sorted(p for p in ok if tc.get(p) == c and p in have), 6)
    return sorted(pick)


def _deep_action(a: str, home: Path, tracks: list[str]) -> None:
    """coldeep's setups on the colortrain copies (tracks[:5] have their names stripped, so they're left alone)."""
    from dj_track_analyzer import traktor

    lib, common = home / "lib", os.path.commonpath(tracks)
    copy = lambda p: str(lib) + p[len(common):]  # noqa: E731
    cache = sqlite3.connect(home / "cache.db")

    def edit(p: str, col: str, drop: str) -> None:
        (v,) = cache.execute(f"SELECT {col} FROM deep WHERE path=?", (copy(p),)).fetchone()
        d = json.loads(v)
        del d[drop]
        cache.execute(f"UPDATE deep SET {col}=? WHERE path=?", (json.dumps(d), copy(p)))

    if a == "!deepdrop":
        Path(copy(tracks[6])).unlink()
        for p in tracks[7:9]:
            cache.execute("DELETE FROM emb WHERE path=?", (copy(p),))
        for p in tracks[7:10]:
            cache.execute("DELETE FROM deep WHERE path=?", (copy(p),))
        cache.execute("UPDATE deep SET maest=NULL WHERE path=?", (copy(tracks[10]),))
        edit(tracks[11], "moods", "sad")
        edit(tracks[12], "extra", "engagement")
        cache.execute("UPDATE deep SET instruments=NULL WHERE path=?", (copy(tracks[13]),))
    elif a == "!deepdrop2":
        for p in tracks[14:17]:
            cache.execute("DELETE FROM deep WHERE path=?", (copy(p),))
    elif a == "!deepnml":  # the copies' entries only (the scan would analyse the rest of the real library)
        d = traktor.esc("".join("/:" + part for part in lib.parts[1:]) + "/:")
        nml = home / "collection.nml"
        nml.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", lambda m: m.group(0) if d in m.group(0) else "", nml.read_text(encoding="utf-8"),
                              flags=re.S), encoding="utf-8")
        for p in tracks[17:20]:
            _entry_edit(nml, copy(p), lambda e: re.sub(r' COLOR="\d+"', "", e, count=1))
            cache.execute("DELETE FROM deep WHERE path=?", (copy(p),))
    elif a == "!deepnew":  # 2 tracks new to the scan: tracks[20:22], then tracks[22:24]
        con, mark = sqlite3.connect(home / "collection.db"), home / ".deepnew"
        first = not mark.exists()
        mark.touch()
        for p in tracks[20:22] if first else tracks[22:24]:
            con.execute("DELETE FROM tracks WHERE path=?", (copy(p),))
            for t in ("emb", "deep"):
                cache.execute(f"DELETE FROM {t} WHERE path=?", (copy(p),))
        con.commit()
    cache.commit()


def _train_action(a: str, home: Path, tracks: list[str]) -> None:
    from dj_track_analyzer import cues

    lib, common = home / "lib", os.path.commonpath(tracks)
    copy = lambda p: str(lib) + p[len(common):]  # noqa: E731
    nml = home / "collection.nml"
    if a == "!tnml":
        _cue_action("!cnml", home, tracks)  # the collection, settings, bars and waves of tracks[4:14]
        g = cues.grids(str(NML))
        con = sqlite3.connect(home / "cache.db")
        for p in tracks[3:]:
            grid = cues._grid_key(g[p]["bpm"], g[p]["grid_ms"])
            row = con.execute("SELECT duration, starts, feats FROM bars WHERE path=? AND grid=? ORDER BY rowid DESC LIMIT 1", (p, grid)).fetchone()
            w = con.execute("SELECT duration, data FROM wave WHERE path=? ORDER BY rowid DESC LIMIT 1", (p,)).fetchone()
            con.execute("INSERT OR REPLACE INTO bars VALUES (?,?,?,?,?,?)", (hashlib.sha1(f"{copy(p)}|{grid}".encode()).hexdigest(), copy(p), grid, *row))
            con.execute("INSERT OR REPLACE INTO wave VALUES (?,?,?,?)", (hashlib.sha1(f"{copy(p)}|wave-2".encode()).hexdigest(), copy(p), *w))
        for p in tracks[:3]:
            con.execute("DELETE FROM bars WHERE path=?", (copy(p),))
            con.execute("DELETE FROM wave WHERE path=?", (copy(p),))
        con.commit()
        return
    if a == "!tfew":  # the first 12 entries only
        n = [0]

        def few(m: re.Match) -> str:
            n[0] += 1
            return m.group(0) if n[0] <= 12 else ""

        (home / "few.nml").write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", few, nml.read_text(encoding="utf-8"), flags=re.S), encoding="utf-8")
        return
    if a == "!thash":  # 34 copies retitled: track_hash no longer finds them among the starter's
        import mutagen

        for i, p in enumerate(tracks[:34]):
            f = mutagen.File(copy(p), easy=True)
            f["title"] = [f"retitled {i}"]
            if not f.get("artist"):
                f["artist"] = ["someone"]
            f.save()
        return


def _entry_edit(nml: Path, c: str, f) -> None:
    from dj_track_analyzer import traktor

    text = nml.read_text(encoding="utf-8")
    d, n = "".join("/:" + part for part in Path(c).parent.parts[1:]) + "/:", Path(c).name
    for m in re.finditer(r"<ENTRY\b.*?</ENTRY>", text, flags=re.S):
        if f'DIR="{traktor.esc(d)}"' in m.group(0) and f'FILE="{traktor.esc(n)}"' in m.group(0):
            nml.write_text(text[:m.start()] + f(m.group(0)) + text[m.end():], encoding="utf-8")
            return
    raise SystemExit(f"native: no entry for {c}")


def _mini_nml(home: Path, tracks: list[str]) -> None:
    """Traktor's collection with only the tracks, pointing at the copies in home/lib."""
    from dj_track_analyzer import traktor

    lib, common = home / "lib", os.path.commonpath(tracks)
    copy = lambda p: str(lib) + p[len(common):]  # noqa: E731
    nml = home / "collection.nml"
    want = {p: copy(p) for p in tracks}

    def fix(m: re.Match) -> str:
        e = m.group(0)
        loc = re.search(r"<LOCATION\b[^>]*>", e)
        p = next((x for x in traktor.location_paths(traktor.attrs(loc.group(0))) if x in want), None) if loc else None
        if p is None:
            return ""
        d = "".join("/:" + part for part in Path(want[p]).parent.parts[1:]) + "/:"
        return e.replace(loc.group(0), re.sub(r'DIR="[^"]*"', f'DIR="{traktor.esc(d)}"', loc.group(0)))

    nml.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", fix, NML.read_text(encoding="utf-8"), flags=re.S), encoding="utf-8")


def _cue_action(a: str, home: Path, tracks: list[str]) -> None:
    from dj_track_analyzer import cues, traktor

    lib, common = home / "lib", os.path.commonpath(tracks)
    copy = lambda p: str(lib) + p[len(common):]  # noqa: E731
    nml = home / "collection.nml"
    if a == "!cnml":  # Traktor's collection with only the tracks, pointing at the copies; half their bars and waves
        _mini_nml(home, tracks)
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(nml)}))
        g = cues.grids(str(NML))
        con = sqlite3.connect(home / "cache.db")
        for p in tracks[4:14]:
            grid = cues._grid_key(g[p]["bpm"], g[p]["grid_ms"])
            row = con.execute("SELECT duration, starts, feats FROM bars WHERE path=? AND grid=? ORDER BY rowid DESC LIMIT 1", (p, grid)).fetchone()
            w = con.execute("SELECT duration, data FROM wave WHERE path=? ORDER BY rowid DESC LIMIT 1", (p,)).fetchone()
            if row and w:
                con.execute("INSERT OR REPLACE INTO bars VALUES (?,?,?,?,?,?)", (hashlib.sha1(f"{copy(p)}|{grid}".encode()).hexdigest(), copy(p), grid, *row))
                con.execute("INSERT OR REPLACE INTO wave VALUES (?,?,?,?)", (hashlib.sha1(f"{copy(p)}|wave-2".encode()).hexdigest(), copy(p), *w))
        con.commit()
        return
    if a == "!cown":  # your model, its out-of-fold scores under the copies' paths
        b = json.loads((DATA / "my_cues.json").read_text(encoding="utf-8"))
        oof = b["bundle"]["oof"]
        for p in tracks:
            if p in oof:
                oof[copy(p)] = oof.pop(p)
        (home / "my_cues.json").write_text(json.dumps(b), encoding="utf-8")
        return
    if a == "!cplan":  # two cues and a loop approved on @C1, one on a grid changed since (@C2), an ignored fix (@C3)
        g = cues.grids(str(nml))
        c1, c2, c3 = (copy(CUE_ROLES[k]) for k in ("@C1", "@C2", "@C3"))
        bar = lambda d, n: round(d["grid_ms"] + n * 4 * 60000 / d["bpm"], 3)  # noqa: E731
        d1, d2 = g[c1], g[c2]
        p1 = {"add": [{"name": "Drop", "type": "cue", "ms": bar(d1, 16), "len_ms": 0},
                      {"name": "Break", "type": "cue", "ms": bar(d1, 48), "len_ms": 0},
                      {"name": "Loop", "type": "loop", "ms": bar(d1, 32), "len_ms": round(4 * 4 * 60000 / d1["bpm"], 3)}]}
        p2 = {"add": [{"name": "Drop", "type": "cue", "ms": bar(d2, 8), "len_ms": 0}]}
        con = sqlite3.connect(home / "collection.db")
        for t in ("cue_plan", "cue_written"):
            con.execute(f"CREATE TABLE IF NOT EXISTS {t} (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)")
        con.execute("CREATE TABLE IF NOT EXISTS cue_ignore (path TEXT, hotcue INTEGER, from_ms REAL, to_ms REAL, at TEXT)")
        con.executemany("INSERT INTO cue_plan VALUES (?,?,?,'T')", [(c1, cues._grid_key(d1["bpm"], d1["grid_ms"]), json.dumps(p1)),
                                                                    (c2, cues._grid_key(d2["bpm"], d2["grid_ms"] + 1), json.dumps(p2))])
        own = g[c3]["cues"]
        if own:
            con.execute("INSERT INTO cue_ignore VALUES (?,?,?,?,'T')", (c3, own[0]["hotcue"], own[0]["ms"], own[0]["ms"] + 1000))
        con.commit()
        return
    if a == "!codd":  # an m4a, a 48 kHz MP3, junk, a file gone
        made = home.parent / "cue-made"
        made.mkdir(exist_ok=True)
        for role, ext, args in (("@CM", ".m4a", ["-c:a", "aac", "-b:a", "192k"]), ("@CK", ".mp3", ["-ar", "48000", "-c:a", "libmp3lame", "-b:a", "320k"])):
            src = Path(copy(CUE_ROLES[role]))
            out = made / (src.stem + ext)
            if not out.exists():  # made once, the same bytes on both sides
                subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), "-map", "0:a:0", "-map_metadata", "0", *args, str(out)], check=True)
            src.unlink()
            shutil.copy2(out, src.with_suffix(ext))
            if ext == ".m4a":
                _entry_edit(nml, str(src), lambda e, s=src: e.replace(f'FILE="{traktor.esc(s.name)}"', f'FILE="{traktor.esc(s.with_suffix(ext).name)}"'))
        junk = Path(copy(CUE_ROLES["@CB"]))  # as a .flac: FFmpeg opens it and finds no audio
        junk.unlink()
        junk.with_suffix(".flac").write_bytes(b"not audio at all" * 64)
        _entry_edit(nml, str(junk), lambda e: e.replace(f'FILE="{traktor.esc(junk.name)}"', f'FILE="{traktor.esc(junk.with_suffix(".flac").name)}"'))
        Path(copy(CUE_ROLES["@CX"])).unlink()


def _link_demucs(h: Path) -> None:
    """Demucs' ONNX file in h/models (a folder of links if it was a link to the real models folder)."""
    m = h / "models"
    if m.is_symlink():  # never write into the real models folder
        src = m.resolve()
        m.unlink()
        m.mkdir()
        for f in src.iterdir():
            (m / f.name).symlink_to(f)
    m.mkdir(exist_ok=True)
    (m / "htdemucs.onnx").unlink(missing_ok=True)
    (m / "htdemucs.onnx").symlink_to(ROOT / "target/demucs/htdemucs.onnx")


_WEB_PY = ("import sys\nfrom dj_track_analyzer import traktor, web\nwith traktor.python_only():\n"
           "    web.serve('127.0.0.1', int(sys.argv[1]), sys.argv[2:], open_browser=False)\n")


def _free_port() -> int:
    import socket

    with socket.socket() as k:
        k.bind(("127.0.0.1", 0))
        return k.getsockname()[1]


def _web_subs(home: Path, group: str = "webread") -> dict[str, str]:
    """The cases' {X} values for one side's copy (the same on both: real tracks, the copies' own names)."""
    from dj_track_analyzer import cues

    g = cues.grids(str(NML))
    with_cues = sorted(p for p, d in g.items() if d["cues"] and Path(p).exists())
    without = sorted(p for p, d in g.items() if not d["cues"] and Path(p).exists())
    mixes = sorted(f.name for f in (home / "mixlogs").glob("*.json") if not f.name.startswith(("old-", "other")))
    rec = sorted((home / "Recordings").glob("*.wav"))[0]
    extra = _web_write_subs(home) if group == "webwrite" else _web_media_subs() if group == "webmedia" else \
        {"HOME": str(home)} if group == "webjobs" else {}
    return {**extra, "T0": with_cues[0], "T1": with_cues[len(with_cues) // 2], "T2": without[0] if without else "/nowhere/none.mp3",
            "M0": f"0/{mixes[0]}", "M1": f"0/old-{mixes[0]}", "R0": rec.name, "RS": str(rec.stat().st_size)}


def _web_write_subs(home: Path) -> dict[str, str]:
    """webwrite's own {X}: the copy, two tracks your colour review lists, a Rekordbox track with a beat grid."""
    from dj_track_analyzer import analysis, rekordbox

    dis = [d["path"] for d in (analysis.color_model() or {}).get("disagreements", []) if Path(d["path"]).exists()]
    rg = rekordbox.grids()
    rt = sorted(p for p, d in rg.items() if d.get("bpm") and Path(p).exists())
    return {"HOME": str(home), "D0": dis[0], "D1": dis[1], "RT0": rt[0]}


def _web_media_subs() -> dict[str, str]:
    """webmedia's own {X}: A0 a 2-5 minute MP3 Traktor times with an offset, A1 a track served as it is (an MP3 of
    that length without one, else the first other file), both in Traktor's collection with a beat grid."""
    from dj_track_analyzer import analysis, cues, traktor

    ok = sorted(p for p in cues.grids(str(NML)) if Path(p).exists())
    mp3 = [p for p in ok if p.lower().endswith(".mp3") and 120 < (analysis._audio_length(Path(p)) or 0) < 300]
    a0 = next(p for p in mp3 if traktor.audio_offset(Path(p)))
    a1 = next((p for p in mp3 if not traktor.audio_offset(Path(p))), None) or next(p for p in ok if not p.lower().endswith(".mp3"))
    return {"A0": a0, "A1": a1}


def _web_bin(tmp: Path) -> Path:
    """The web groups' fakes, first on PATH: pgrep answering the copy's pgrep-exit file (else "not running"), the file
    manager and the file dialog writing what they were asked into the copy (the dialog answers its pick file)."""
    d = tmp / "webbin"
    d.mkdir(exist_ok=True)
    scripts = {
        "pgrep": '#!/bin/sh\n[ -f "$TRACK_ANALYZER_HOME/pgrep-exit" ] && exit "$(cat "$TRACK_ANALYZER_HOME/pgrep-exit")"\nexit ${PGREP:-1}\n',
        "open": '#!/bin/sh\nprintf "%s\\n" "open $*" >> "$TRACK_ANALYZER_HOME/shown.log"\n',
        "xdg-open": '#!/bin/sh\nprintf "%s\\n" "xdg-open $*" >> "$TRACK_ANALYZER_HOME/shown.log"\n',
        "osascript": '#!/bin/sh\nprintf "%s|%s|%s|%s\\n" "$*" "$TA_PICK_TITLE" "$TA_PICK_DIR" "$TA_PICK_FOLDER" >> "$TRACK_ANALYZER_HOME/picked.log"\n'
                     '[ -f "$TRACK_ANALYZER_HOME/pick" ] || exit 1\ncat "$TRACK_ANALYZER_HOME/pick"\n',
    }
    for k, v in scripts.items():
        (d / k).write_text(v)
        (d / k).chmod(0o755)
    return d


def _web_action(a: str, h: Path, subs: dict[str, str]) -> None:
    """webwrite's actions between requests, on one side's copy."""
    if a.startswith("!pgrep="):
        (h / "pgrep-exit").write_text(a.split("=", 1)[1])
    elif a.startswith("!pick="):
        (h / "pick").write_text(_web_fill(a.split("=", 1)[1], subs, False) + "\n")
    elif a == "!nopick":
        (h / "pick").unlink(missing_ok=True)
    elif a == "!jobs":  # webjobs: the release list, the last update's backup, two mixes that aren't audio
        rel = h / "releases"
        rel.mkdir(exist_ok=True)
        (rel / "puppi3-music__puppi3s-track-analyzer.json").write_text(json.dumps(_RELEASES))
        b = h / "app-backups" / "1.4.2-to-1.4.3-20261130-120000"
        b.mkdir(parents=True)
        (b / "update.json").write_text(json.dumps({"kind": "zip", "from": "1.4.2", "to": "1.4.3", "added": [], "changed": [], "removed": []}))
        (h / "uploads").mkdir(exist_ok=True)
        for n in ("a.wav", "b.wav"):
            (h / "uploads" / n).write_bytes(b"not audio at all" * 64)
    elif a.startswith("!releases="):
        for f in (h / "releases").glob("*.json"):
            f.unlink()
        if a.endswith("=bad"):
            for r in ("puppi3s-dj-tools", "puppi3s-track-analyzer"):
                (h / "releases" / f"puppi3-music__{r}.json").write_text('{"message": "API rate limit exceeded"}')
    elif a.startswith("!touch="):
        (h / a.split("=", 1)[1]).write_text("")
    elif a.startswith("!rm="):
        (h / a.split("=", 1)[1]).unlink(missing_ok=True)
    elif a.startswith("!jobwait="):
        import http.client

        want = a.split("=", 1)[1]
        for _ in range(3000):  # up to 5 minutes (a Python child loads its packages first)
            c = http.client.HTTPConnection("127.0.0.1", int(subs["PORT"]), timeout=30)
            c.request("GET", "/api/jobs", headers={"Host": f"127.0.0.1:{subs['PORT']}"})
            j = json.loads(c.getresponse().read())["job"] or {}
            if (want == "live" and j.get("live")) or (want == "ended" and not j.get("running") and not j.get("queued")) \
                    or (want.startswith("lines:") and j.get("line_to", 0) >= int(want[6:])):
                return
            time.sleep(0.1)
        raise SystemExit(f"webjobs: the job never got to {want}")
    elif a == "!coljob":  # your colour model as 1.x saved it (a .joblib of the bench's 1.5.0 data folder)
        (h / "my_colors.json").unlink(missing_ok=True)
        shutil.copy2(ROOT / "logs/bench/base/data/my_colors.joblib", h / "my_colors.joblib")
    elif a == "!cuejob":  # your cue model as a .joblib (the data folder's)
        (h / "my_cues.json").unlink(missing_ok=True)
        shutil.copy2(DATA / "my_cues.joblib", h / "my_cues.joblib")
    elif a == "!genjob":
        _action("!jmodel", h, [])
    elif a == "!colown":
        (h / "my_colors.joblib").unlink(missing_ok=True)
        _action("!colown", h, [])
    elif a in ("!colown1x", "!colown1xbad"):  # a colour model from before the cv paths: labels in training order
        from dj_track_analyzer import ml

        b = ml.load(h / "my_colors.json")
        cv = b["cv"]
        b["labels"] = {p: int(t) for p, t in zip(cv["paths"], cv["truth"])} if "paths" in cv else b["labels"]
        cv.pop("paths", None)
        if a == "!colown1xbad":  # one that no longer lines up with the truth: the final colours stand
            k = next(iter(b["labels"]))
            b["labels"][k] += 1
        ml.save(h / "my_colors.json", b)
    elif a == "!oldcols":
        _action("!oldcols", h, [])
    elif a == "!wrb":  # a writable copy of master.db with its ANLZ files
        import check_rekordbox
        from dj_track_analyzer import rekordbox

        check_rekordbox.copy_db(rekordbox.find_collection(), h / "rb", anlz=True)
    else:
        raise SystemExit(f"webwrite: unknown action {a}")


TIMES = re.compile(r"\d{4}-\d\d-\d\d[ T]\d\d:\d\d(:\d\d)?")


def _web_state(h: Path) -> dict:
    """webwrite's "@state": the copy as the writes left it, normalised (the copy's folder as HOME, times masked)."""
    files: dict = {}
    def order(f: Path):  # a backup's real order: its stamp, then its "-n"
        m = STAMP.search(str(f))
        return (STAMP.sub("STAMP", str(f)), m.group(0).split("-")[:2], int((m.group(1) or "-1")[1:])) if m else (str(f),)
    keep = lambda f: (f.name.startswith("collection.nml") or f.parts[len(h.parts)] in ("rb", "user", "mixlogs")  # noqa: E731
                      or f.name in ("settings.json", "cues-last-written.json", "grids-last-written.json", "shown.log", "picked.log"))
    for f in sorted(h.rglob("*"), key=order):
        if f.is_file() and keep(f) and f.suffix != ".db" and ".cache" not in f.parts and "Library" not in f.parts:
            b = _norm_file(f, h)
            if f.suffix == ".json":
                b = STAMP.sub("STAMP", TIMES.sub("T", b.decode(errors="replace"))).encode()
            k = STAMP.sub("STAMP", str(f.relative_to(h)))
            n = sum(1 for x in files if x == k or x.startswith(k + "#"))
            files[f"{k}#{n}" if n else k] = hashlib.sha256(b).hexdigest() if f.suffix in (".wav", ".DAT", ".EXT", ".2EX") else b
    tables = {k: [tuple(TIMES.sub("T", v) if isinstance(v, str) else v for v in r) for r in rows] for k, rows in _tables(h).items()}
    return {"files": files, "tables": tables,
            "rb": {STAMP.sub("STAMP", str(f.relative_to(h))): _rb_tables(f, h) for f in sorted(h.rglob("master.db"))}}


def _jobs_state(h: Path) -> dict:
    """webjobs' "@state": the settings the update card wrote, and whether the uploads are still there."""
    s = h / "settings.json"
    return {"settings": json.loads(s.read_text().replace(str(h), "HOME")) if s.exists() else None,
            "uploads": sorted(f.name for f in (h / "uploads").glob("*")) if (h / "uploads").exists() else None}


_JOB_TIMES = ("started", "ended", "elapsed")


def _no_traceback(lines: list) -> list:
    """A job's log without Python's traceback block (the binary prints only an uncaught error's last line)."""
    out, skip = [], False
    for ln in lines:
        if ln == "Traceback (most recent call last):":
            skip = True
        elif skip and isinstance(ln, str) and ln.startswith("  "):
            continue
        else:
            skip = False
            out.append(ln)
    return [ln for ln in out if ln != "Traceback (most recent call last):"]


def _jobs_mask(x):
    """A job's clock times (started, ended, elapsed) as T: each side runs it at its own time; its log without a
    traceback, line_to counted after it."""
    if isinstance(x, list):
        return [_jobs_mask(v) for v in x]
    if isinstance(x, dict) and isinstance(x.get("lines"), list) and "line_to" in x:
        lines = _no_traceback(x["lines"])
        x = {**x, "lines": lines, "line_to": x["line_from"] + len(lines) if len(lines) != len(x["lines"]) else x["line_to"]}
    if isinstance(x, dict):
        return {k: "T" if k in _JOB_TIMES and isinstance(v, (int, float)) and not isinstance(v, bool) else _jobs_mask(v)
                for k, v in x.items()}
    return x


def _media_state(h: Path) -> dict:
    """webmedia's "@state": the files the media routes made (the player's, the exported pieces, the uploads) by sha256,
    and what the file manager was asked to show."""
    files = {}
    for d in ("deck-audio", "uploads", "Recordings2"):
        for f in sorted((h / d).rglob("*")):
            if f.is_file():
                files[str(f.relative_to(h))] = hashlib.sha256(f.read_bytes()).hexdigest()
    shown = h / "shown.log"
    return {"files": files, "shown": shown.read_text().replace(str(h), "HOME") if shown.exists() else ""}


def _web_fill(x, subs: dict[str, str], quote: bool):
    import urllib.parse

    if isinstance(x, str):
        for k, v in subs.items():
            x = x.replace("{" + k + "}", urllib.parse.quote(v, safe="/") if quote else v)
        return int(x) if not quote and x.isdigit() and x == subs.get("RS") else x
    if isinstance(x, dict):
        return {k: _web_fill(v, subs, quote) for k, v in x.items()}
    if isinstance(x, list):  # (before 14-4d a list's {X} went through as typed: webwrite's holds and colour marks)
        return [_web_fill(v, subs, quote) for v in x]
    return x


def _web_norm(r: dict, home: Path, path: str, stamps: bool = False, media: str | None = None) -> dict:
    """An answer as compared: status, content type, the JSON with the copy's folder as HOME (the snapshot's inside
    too, its time masked), other bodies by sha256."""
    def hn(v):
        if isinstance(v, str):  # webwrite: a backup's stamp too (each side writes at its own time)
            v = v.replace(str(home), "HOME")
            return STAMP.sub("STAMP", v) if stamps else v
        if isinstance(v, list):
            return [hn(x) for x in v]
        if isinstance(v, dict):
            return {hn(k): hn(x) for k, x in v.items()}
        return v
    body, ctype = r["body"], (r["type"] or "")
    # Allow as a sorted list: Starlette joins a set of methods, its order changes with each process's string hashing
    allow = sorted(m.strip() for m in r["allow"].split(",")) if r["allow"] else r["allow"]
    out = {"status": r["status"], "type": ctype, "disp": r["disp"], "allow": allow}
    if media is not None:  # webmedia: FileResponse's headers too; a multipart answer's random boundary masked
        b = re.search(r"boundary=(\w+)", ctype)
        if b:
            ctype, body = ctype.replace(b.group(1), "B"), body.replace(b.group(1).encode(), b"B")
            out["type"] = ctype
        gen = media == "gen"
        out.update({k: r["h"].get(k) for k in ("content-length", "content-range", "accept-ranges", "cache-control")},
                   etag="gen" if gen and r["h"].get("etag") else r["h"].get("etag"),
                   lm="gen" if gen and r["h"].get("last-modified") else r["h"].get("last-modified"))
    if ctype.startswith("application/json"):
        try:
            out["json"] = hn(json.loads(body))
        except ValueError:
            out["raw"] = body.decode(errors="replace")
    elif path == "/export" and b"window.SNAPSHOT = " in body:
        a = body.index(b"window.SNAPSHOT = ") + len(b"window.SNAPSHOT = ")
        z = body.index(b";</script>", a)
        snap = hn(json.loads(body[a:z].replace(b"<\\/", b"</")))
        snap["made"] = "T"
        out["json"] = snap
        out["sha"] = hashlib.sha256(body[:a] + body[z:]).hexdigest()
    elif ctype.startswith("text/plain"):
        out["text"] = body.decode(errors="replace")
    else:
        out["sha"] = hashlib.sha256(body).hexdigest()
    return out


def _web_side(binary: Path, tmp: Path, side: str, rust: bool, plant: str | None, group: str = "webread") -> list:
    """One server on its own copy: set up, started on a free port, every case sent in order, stopped."""
    import http.client

    setup, cases = WEB_GROUPS[group]
    h = tmp / f"{group}-{side}"
    _home(h, None)
    for a in setup:
        _action(a, h, [])
    subs = _web_subs(h, group)
    port = _free_port()
    env = {k: v for k, v in os.environ.items() if k not in ("DJTA_PARSE_ONLY", "DJTA_NATIVE", "TRACK_ANALYZER_TRAKTOR_CLOSED")}
    env.update(COLUMNS="80", TRACK_ANALYZER_HOME=str(h), PATH=f"{_web_bin(tmp)}:{_pgrep(tmp)}:{env['PATH']}", HOME=str(h / "user"),
               TRACK_ANALYZER_MIX_THRESHOLD="1")
    (h / "user").mkdir(exist_ok=True)
    if group == "webwrite":
        env["TRACK_ANALYZER_REKORDBOX_CLOCK"] = RB_CLOCK(0)
    if group == "webjobs":  # the fake brew first on PATH, the release list, a launcher that starts the page again
        jb = tmp / "jobbin"
        jb.mkdir(exist_ok=True)
        (jb / "brew").write_text(_FAKE_BREW)
        (jb / "brew").chmod(0o755)
        env.update(PATH=f"{jb}:{env['PATH']}", TRACK_ANALYZER_RELEASES=str(h / "releases"), TRACK_ANALYZER_LAUNCHER="1")  # Rekordbox's write times, a second later per write
    logs = [str(h / "mixlogs"), str(h / "empty")]
    if rust:
        env.update(TRACK_ANALYZER_PYTHON=NO_PYTHON)  # `web` is the binary's own (14-4d): nothing may hand off
        argv = [str(binary), "web", "--no-open", "--port", str(port), "--logs", logs[0], "--logs", logs[1]]
    else:
        argv = [str(ROOT / ".venv/bin/python"), "-c", _WEB_PY, str(port), *logs]
    log = open(tmp / f"{group}-{side}.log", "w")
    proc = subprocess.Popen(argv, env=env, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    out = []
    try:
        for _ in range(600):  # up to a minute for the server to answer
            try:
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
                c.request("GET", "/api/doing", headers={"Host": f"127.0.0.1:{port}"})
                c.getresponse().read()
                break
            except OSError:
                if proc.poll() is not None:
                    raise RuntimeError(f"{group}: the {side} server stopped: see {log.name}")
                time.sleep(0.1)
        subs["PORT"] = str(port)
        for case in cases:
            if isinstance(case, str):
                if case == "@exit":  # after a restart: the code the launcher sees
                    try:
                        out.append({"exit": proc.wait(15)})
                    except subprocess.TimeoutExpired:
                        out.append({"exit": "still running"})
                elif case == "@state" and group == "webjobs":
                    out.append({"state": _jobs_state(h)})
                elif case == "@state":
                    out.append({"state": _media_state(h) if group == "webmedia" else _web_state(h)})
                elif case == "@models":
                    out.append({"models": {f.name: f.read_text(encoding="utf-8") for f in sorted(h.glob("my_*.json"))}})
                else:
                    _web_action(case, h, subs)
                continue
            method, path = case[0], _web_fill(case[1], subs, True)
            settle = len(case) > 2 and case[2] == "settle"
            body = None if settle or len(case) < 3 else case[2]
            headers = {"Host": f"127.0.0.1:{port}"}
            if len(case) > 3 and case[3]:
                headers.update(_web_fill(case[3], subs, False))
            data = None
            if body is not None:
                data = body if isinstance(body, bytes) else json.dumps(_web_fill(body, subs, False)).encode()
                headers.setdefault("Content-Type", "application/json")
            for _ in range(900):  # settle: until the cue corrections are counted (the page asks again too)
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=900)
                c.request(method, path, body=data, headers=headers)
                r = c.getresponse()
                raw = {"status": r.status, "type": r.getheader("content-type"), "disp": r.getheader("content-disposition"),
                       "allow": r.getheader("allow"), "h": {k.lower(): v for k, v in r.getheaders()}, "body": r.read()}
                if not (settle and raw["status"] == 200 and b'"corrections_pending":true' in raw["body"]):
                    break
                time.sleep(1)
            out.append(_web_norm(raw, h, case[1], group in ("webwrite", "webjobs"),
                                 (case[4] if len(case) > 4 else "") if group == "webmedia" else None))
    finally:
        proc.terminate()
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            proc.kill()
        log.close()
    return out


def _web_coverage() -> list[str]:
    """Starlette's routes against the binary's (DJTA_WEB_ROUTES=1): a route missing, other methods, or ported
    without a case is a failure. Returns the lines to print, failures first marked."""
    from dj_track_analyzer import web

    py = {r.path: sorted(r.methods) for r in web.build_app([Path("/tmp")]).routes}
    rs = {r["path"]: r for r in json.loads(subprocess.run([str(ROOT / "target/release/dj-track-analyzer"), "web"],
                                                          env={**os.environ, "DJTA_WEB_ROUTES": "1"}, capture_output=True,
                                                          text=True, check=True).stdout)}
    cased = {c[1].split("?")[0] for c in WEBREAD + WEBWRITE + WEBMEDIA + WEBJOBS if not isinstance(c, str)}
    bad, pending = [], {}
    for path, methods in py.items():
        r = rs.get(path)
        if r is None:
            bad.append(f"  webread: route {path} missing from the binary")
        elif sorted(r["methods"]) != methods:
            bad.append(f"  webread: route {path}: methods python {methods}, rust {sorted(r['methods'])}")
        elif r["part"] == "rust" and path not in cased:
            bad.append(f"  webread: route {path} is ported but has no case")
        elif r["part"] != "rust":
            pending.setdefault(r["part"], []).append(path)
    bad += [f"  webread: route {p} only in the binary" for p in rs if p not in py]
    lines = bad + [f"  webread: {len(v)} routes left for {k}" for k, v in sorted(pending.items())]
    return lines if bad else lines + ["  webread: route coverage complete"]


def _webread(binary: Path, tmp: Path, plant: str | None, inputs: str, group: str = "webread") -> tuple[int, int]:
    """Gate groups webread (stage 14-4a: the read-only routes) and webwrite (14-4b: the write routes, "@state" the copy
    after them): both servers on the same data, compared."""
    import pickle
    import zlib
    from concurrent.futures import ThreadPoolExecutor

    setup, all_cases = WEB_GROUPS[group]
    key = hashlib.sha256(repr((inputs, group, setup, all_cases)).encode()).hexdigest()[:16]
    f = GATE_CACHE / f"{group}-{key}.pkl.z"
    cases = [c for c in all_cases if not isinstance(c, str) or c in ("@state", "@exit", "@models")]
    cached = REPLAY or (f.exists() and not os.environ.get("NATIVE_FRESH"))
    with ThreadPoolExecutor(2) as pool:  # both servers at once, each on its own copy
        pf = None if cached else pool.submit(_web_side, binary, tmp, "py", False, plant, group)
        rf = pool.submit(_web_side, binary, tmp, "rs", True, plant, group)
        if REPLAY:
            pres = _golden_py(group, None)
        elif cached:
            pres = pickle.loads(zlib.decompress(f.read_bytes()))
            if os.environ.get("NATIVE_GOLDEN_SAVE"):
                _golden_py(group, lambda: pres)
        else:
            pres = _golden_py(group, pf.result)
            GATE_CACHE.mkdir(parents=True, exist_ok=True)
            for old in GATE_CACHE.glob(f"{group}-*.pkl.z"):
                old.unlink()
            f.write_bytes(zlib.compress(pickle.dumps(pres), 1))
        rres = rf.result()
    show = bool(os.environ.get("NATIVE_SHOW"))
    bad, shown = 0, 0
    if group in ("webwrite", "webjobs"):  # each side writes at its own time: clock times and backup stamps masked
        pres, rres = [_jobs_mask(_web_mask(x)) for x in pres], [_jobs_mask(_web_mask(x)) for x in rres]
    for k, (case, p, r) in enumerate(zip(cases, pres, rres)):
        if plant == "native" and k == len(cases) // 2 and "status" in r:
            r = {**r, "status": r["status"] + 1}
        if p == r:
            continue
        bad += 1
        if os.environ.get("NATIVE_DUMP"):  # every differing case's two answers
            for side, x in (("py", p), ("rs", r)):
                Path(os.environ["NATIVE_DUMP"], f"{group}-{k}-{side}.json").write_text(json.dumps(x, indent=1, ensure_ascii=False, default=repr))
        if shown < 3 or show:
            shown += 1
            print(f"  {group}: case {k} {case if isinstance(case, str) else (case[0] + ' ' + case[1])}"
                  + (f" {json.dumps(case[2], ensure_ascii=False)[:160]}" if not isinstance(case, str) and len(case) > 2 and case[2] != "settle" else ""))
            pf, rf_ = (p.get("state", p), r.get("state", r))
            for fld, pv, rv in _web_diffs(pf, rf_):
                a, b = json.dumps(pv, ensure_ascii=False, default=repr), json.dumps(rv, ensure_ascii=False, default=repr)
                i = next((j for j in range(min(len(a), len(b))) if a[j] != b[j]), min(len(a), len(b)))
                print(f"    {fld}: python {a[max(0, i - 80):i + 220]!r}\n    {'':{len(fld)}}  rust   {b[max(0, i - 80):i + 220]!r}")
    if group in ("webwrite", "webmedia", "webjobs", "webold"):
        n = len(cases)
        print(f"  {group}: {n - bad} of {n} identical ({sum(not isinstance(c, str) for c in cases)} requests, "
              f"{sum(c == '@state' for c in cases)} states)" + (", python side from the goldens" if REPLAY else ", python side from the gate cache" if cached else ""), flush=True)
        return n, bad
    cov = _web_coverage()
    for line in cov:
        print(line)
    n = len(WEBREAD) + 1
    bad += 1 if any("missing" in x or "methods" in x or "no case" in x or "only in" in x for x in cov) else 0
    print(f"  webread: {n - bad} of {n} identical ({len(WEBREAD)} requests and the route coverage)"
          + (", python side from the goldens" if REPLAY else ", python side from the gate cache" if cached else ""), flush=True)
    return n, bad


def _web_mask(x):
    if isinstance(x, str):
        return STAMP.sub("STAMP", TIMES.sub("T", x))
    if isinstance(x, bytes):
        return STAMP.sub("STAMP", TIMES.sub("T", x.decode(errors="replace"))).encode()
    if isinstance(x, list):
        return [_web_mask(v) for v in x]
    if isinstance(x, tuple):
        return tuple(_web_mask(v) for v in x)
    if isinstance(x, dict):
        return {k: _web_mask(v) for k, v in x.items()}
    return x


def _web_diffs(p, r, at: str = ""):
    """The differing leaves of two answers or states, (where, python, rust), the first few levels deep."""
    if isinstance(p, dict) and isinstance(r, dict) and at.count("/") < 3:
        for k in sorted(set(p) | set(r), key=str):
            yield from _web_diffs(p.get(k), r.get(k), f"{at}/{k}")
    elif p != r:
        yield at or "/", p, r


def _cue_suggest(binary: Path, tmp: Path, tracks: list[str]) -> tuple[int, int]:
    """cues.suggest's whole answer (what the web page gets) for every track still there, on both sides."""
    rs, py = tmp / "cues-rs", tmp / "cues-suggest-py"  # Python's side on a copy of the Rust side's copy (the group showed them equal)
    _link_demucs(rs)  # parts_available on both sides (Python's: PyTorch's demucs)
    shutil.rmtree(py, ignore_errors=True)
    shutil.copytree(rs, py, symlinks=True)
    lib = lambda h: h / "lib"  # noqa: E731
    # the copy's settings.json still names the Rust side's collection, so both sides address the Rust copy's files
    paths = sorted(str(f.relative_to(lib(rs))) for f in lib(rs).rglob("*") if f.is_file())
    code = ("import json, sys\nfrom dj_track_analyzer import cues\ng = cues.grids()\n"
            "for p in sys.argv[1:]:\n    d = g.get(p)\n    if not d: continue\n"
            "    try: s = cues.suggest(p, d['bpm'], d['grid_ms'], own=d['cues'])\n"
            "    except SystemExit as e: s = str(e)\n"
            "    print(json.dumps([p, s]))\n")
    env = {**os.environ, "TRACK_ANALYZER_HOME": str(py)}

    def python() -> dict:
        out = subprocess.run([sys.executable, "-c", code, *[str(lib(rs) / p) for p in paths]], capture_output=True, text=True, env=env, cwd=ROOT)
        return {json.loads(l)[0].replace(str(rs), "HOME"): json.loads(l)[1] for l in out.stdout.splitlines()}

    want = _golden_py("cues-suggest", python)
    dump = tmp / "suggest.jsonl"
    dump.unlink(missing_ok=True)
    for p in paths:
        _run(binary, ["cues", "show", str(lib(rs) / p)], rs, True, {"DJTA_CUES_SUGGEST": str(dump)})
    got = {}
    if dump.exists():
        for l in dump.read_text().splitlines():
            x = json.loads(l)
            got[x[0].replace(str(rs), "HOME")] = x[1]
    n = bad = 0
    for p, s in want.items():
        if isinstance(s, str):
            continue
        n += 1
        if json.loads(json.dumps(got.get(p)).replace(str(rs), "HOME")) != json.loads(json.dumps(s).replace(str(py), "HOME").replace(str(rs), "HOME")):
            bad += 1
            print(f"  cues: suggest differs for {Path(p).name}")
            if os.environ.get("NATIVE_SHOW") and p in got:
                for k in s:
                    if s[k] != got[p].get(k):
                        print(f"    {k}: python {str(s[k])[:300]}\n    {'':{len(k)}}  rust   {str(got[p].get(k))[:300]}")
    print(f"  cues: suggest {n - bad} of {n} identical")
    return n, bad


PARTS_N = 3  # tracks whose loop ideas are separated on both sides (~1 min each in Python on the CPU)


def _cue_parts(binary: Path, tmp: Path, plant: str | None) -> tuple[int, int]:
    """The web page's loop parts (web.loop_parts: each loop idea separated by Demucs, the per-beat levels stored in
    cache.db's parts table, the ideas again with their parts and labels) on PARTS_N tracks of the cues group's copy:
    Python on PyTorch's CPU, Rust on ONNX (its default device). Compared: every stored per-beat value and the ideas.
    The plant boosts one Rust copy's bass by 3 dB."""
    if REPLAY:  # Python's side separates with PyTorch's demucs into its own copy: no golden of it
        print("  cues: loop parts not replayed (Python's side needs the Python app's demucs)", flush=True)
        return 0, 0
    model = ROOT / "target/demucs/htdemucs.onnx"
    if not model.is_file():
        print(f"  cues: loop parts skipped (no {model.relative_to(ROOT)}: dsp/demucs_export.py)")
        return 1, 1
    homes = {}
    for side in ("rs", "py"):
        h = homes[side] = tmp / f"parts-{side}"
        shutil.rmtree(h, ignore_errors=True)
        shutil.copytree(tmp / "cues-rs", h, symlinks=True)
        if side == "rs":
            _link_demucs(h)
    src = tmp / "cues-rs"  # both homes read its collection (settings.json), so its files are the tracks
    files = sorted(str(f) for f in (src / "lib").rglob("*") if f.is_file() and f.stat().st_size > 1 << 20)  # not the junk
    paths = random.Random(18).sample(files, min(PARTS_N, len(files)))
    for h in homes.values():  # nothing separated yet (the copy's cache.db may hold the real library's rows)
        con = sqlite3.connect(h / "cache.db")
        con.execute("CREATE TABLE IF NOT EXISTS parts (k TEXT PRIMARY KEY, path TEXT, data TEXT)")
        con.execute("DELETE FROM parts")
        con.commit()
        con.close()
    if plant == "native":  # one track's audio offset 50 ms off on the Rust side: its loops cut elsewhere
        con = sqlite3.connect(homes["rs"] / "cache.db")
        con.execute("CREATE TABLE IF NOT EXISTS audio_offset (path TEXT PRIMARY KEY, size INTEGER, mtime_ns INTEGER, offset INTEGER)")
        st = os.stat(paths[0])
        con.execute("INSERT OR REPLACE INTO audio_offset VALUES (?,?,?,?)", (paths[0], st.st_size, st.st_mtime_ns, 2205))
        con.commit()
        con.close()
    code = ("import json, sys\nfrom pathlib import Path\nimport torch\n"
            "torch.backends.mps.is_available = lambda: False  # the CPU, as dsp/check_demucs.py's reference\n"
            "from dj_track_analyzer import cues\ng = cues.grids()\n"
            "for p in sys.argv[1:]:\n    d = g.get(p)\n    if not d: continue\n"
            "    try:\n        ideas = cues.suggest(p, d['bpm'], d['grid_ms'])['loop_ideas']\n"
            "        P = Path(p)\n"
            "        todo = [l for l in ideas if l['ms'] not in cues.parts_cached(P, ideas)] if cues.parts_available() else []\n"
            "        for l, m in cues.separate_parts(P, todo, d['bpm']):\n            cues.store_parts(P, l, m)\n"
            "        s = {'loop_ideas': cues.suggest(p, d['bpm'], d['grid_ms'])['loop_ideas']}\n"
            "    except SystemExit as e: s = str(e)\n"
            "    print(json.dumps([p, s]))\n")
    py = homes["py"]
    t = time.time()
    out = subprocess.run([sys.executable, "-c", code, *paths], capture_output=True, text=True,
                         env={**os.environ, "TRACK_ANALYZER_HOME": str(py)}, cwd=ROOT)
    t_py = time.time() - t
    if out.returncode:
        print(f"  cues: loop parts: Python failed: {out.stderr.strip().splitlines()[-1:]}")
        return 1, 1
    want = {json.loads(l)[0]: json.loads(l)[1] for l in out.stdout.splitlines()}
    rs = homes["rs"]
    dump = tmp / "parts.jsonl"
    dump.unlink(missing_ok=True)
    t = time.time()
    for p in paths:
        r = _run(binary, ["cues", "show", p], rs, True, {"DJTA_LOOP_PARTS": str(dump)})
        if r["code"]:
            print(f"  cues: loop parts: Rust failed on {Path(p).name}: {r['err'].strip().splitlines()[-1:]}")
    t_rs = time.time() - t
    got = {}
    if dump.exists():
        for l in dump.read_text().splitlines():
            x = json.loads(l)
            got[x[0]] = x[1]
    n = bad = 0
    for p, s in want.items():  # the ideas with their parts, labels and kinds
        n += 1
        if got.get(p) != s:
            bad += 1
            print(f"  cues: loop parts differ for {Path(p).name}")
    rows = {}
    for side, h in homes.items():
        con = sqlite3.connect(h / "cache.db")
        try:
            rows[side] = {k: (path, json.loads(d)) for k, path, d in con.execute("SELECT k, path, data FROM parts")}
        except sqlite3.OperationalError:
            rows[side] = {}
    if sorted(rows["py"]) != sorted(rows["rs"]):
        bad += 1
        print(f"  cues: loop parts: {len(rows['py'])} ideas stored in Python, {len(rows['rs'])} in Rust, keys differ")
    beats = diff = 0
    for k, (path, m) in rows["py"].items():
        r = rows["rs"].get(k, (path, {}))[1]
        series = [(m["db"][part], r.get("db", {}).get(part)) for part in m["db"]]
        series += [(m[key], r.get(key)) for key in ("kick_db", "kick_pulse")]
        for want_, got_ in series:
            for i, v in enumerate(want_):
                beats += 1
                g = got_[i] if got_ is not None and i < len(got_) else None
                if g != v and not (v != v and g is not None and g != g):  # NaN on both sides counts as equal
                    diff += 1
    n += 1
    if diff or not beats:
        bad += 1
    print(f"  cues: loop parts {n - bad} of {n} identical ({beats - diff} of {beats} per-beat values equal, "
          f"{len(rows['py'])} ideas; Python {t_py:.0f} s, Rust {t_rs:.0f} s)")
    return n, bad


def _mix_action(home: Path, tracks: list[str]) -> None:
    """A recorded mix of the 3 copies (each played 6% fast, as a turntable, from 30 s in; 15 s blends) as
    Recording_2026-10-12_16h27m17s.wav and, under a name that tells no start, rec2/mix.wav; and the session's
    Traktor history in HOME's Traktor folder: the 3 plays, one before the recording, one not public, one of a file
    that isn't in the collection (no key or BPM)."""
    import wave

    import numpy as np
    from dj_track_analyzer import analysis, traktor

    sr, total, speed = 44100, 250, 1.06
    spans = [(0, 90), (75, 170), (155, 250)]
    common = os.path.commonpath(tracks)
    copies = [str(home / "lib") + p[len(common):] for p in tracks]
    out = np.zeros(total * sr, np.float64)
    for c, (a0, b0) in zip(copies, spans):
        stereo, fsr, nch = analysis.decode(Path(c))
        mono = analysis.mono_mix(stereo, nch).astype(np.float64)
        if fsr != sr:
            mono = analysis.resample_medium(mono, fsr, sr).astype(np.float64)
        n = (b0 - a0) * sr
        seg = np.interp(30 * sr + np.arange(n) * speed, np.arange(len(mono)), mono)
        fade, f = np.ones(n), 15 * sr
        if a0 > 0:
            fade[:f] = np.linspace(0, 1, f)
        if b0 < total:
            fade[-f:] = np.linspace(1, 0, f)
        out[a0 * sr:b0 * sr] += seg * fade
    pcm = np.repeat((np.clip(out, -1, 1) * 32767).astype("<i2"), 2).tobytes()
    for d, name in ((home / "rec", "Recording_2026-10-12_16h27m17s.wav"), (home / "rec2", "mix.wav")):
        d.mkdir(exist_ok=True)
        with wave.open(str(d / name), "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(2)
            w.setframerate(sr)
            w.writeframes(pcm)
    names = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"]
    con = sqlite3.connect(home / "collection.db")
    text = (home / "collection.nml").read_text(encoding="utf-8")
    locs = {}
    for e in re.findall(r"<LOCATION\b[^>]*>", text):
        for q in traktor.location_paths(traktor.attrs(e)):
            locs[q] = e
    coll, plays = [], []
    t0 = 16 * 3600 + 27 * 60 + 17
    day = 2026 << 16 | 10 << 8 | 12
    for i, (c, (a0, b0)) in enumerate(zip(copies, spans)):
        bpm, key = con.execute("SELECT bpm, key FROM tracks WHERE path=?", (c,)).fetchone()
        k = key.split() if key else None
        kv = names.index(k[0]) + (12 if k[1] == "minor" else 0) if k and k[0] in names else None
        loc = locs[c]
        at = traktor.attrs(loc)
        coll.append(f'<ENTRY ARTIST="Artist {i}" TITLE="Title {i}">{loc}</LOCATION><TEMPO BPM="{bpm:.6f}"></TEMPO>'
                    + (f'<MUSICAL_KEY VALUE="{kv}"></MUSICAL_KEY>' if kv is not None else "") + "</ENTRY>")
        pk = traktor.esc(at.get("VOLUME", "") + at.get("DIR", "") + at.get("FILE", ""))
        plays.append((pk, t0 + a0, b0 - a0 + 5, i % 2, 1))
    plays.insert(0, (plays[0][0], t0 - 600, 100, 1, 1))  # before the recording
    plays.append((plays[1][0], t0 + 100, 60, 2, 0))       # not played to the public
    plays.append(("Macintosh HD/:Elsewhere/:gone.mp3", t0 + 120, 30, 3, 1))  # not in the collection
    ents = "".join(f'<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="{k}"></PRIMARYKEY><EXTENDEDDATA DECK="{d}" DURATION="{dur:.1f}" '
                   f'PLAYEDPUBLIC="{pub}" STARTDATE="{day}" STARTTIME="{st}"></EXTENDEDDATA></ENTRY>'
                   for k, st, dur, d, pub in plays)
    h = home / "user" / "Documents" / "Native Instruments" / "Traktor 4.5.0" / "History"
    h.mkdir(parents=True)
    (h / "history_2026y10m12d_17h00m00s.nml").write_text(
        f'<?xml version="1.0" encoding="UTF-8" standalone="no" ?>\n<NML VERSION="20"><COLLECTION ENTRIES="3">{"".join(coll)}'
        f'</COLLECTION><PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1"><NODE TYPE="PLAYLIST" NAME="HISTORY">'
        f'<PLAYLIST ENTRIES="{len(plays)}" TYPE="LIST">{ents}</PLAYLIST></NODE></SUBNODES></NODE></PLAYLISTS></NML>\n',
        encoding="utf-8")


def _rbmix_action(a: str, home: Path, tracks: list[str]) -> None:
    """The rbmix group's master.db (a copy holding only the mix's 3 copies and its own History playlists), changed."""
    import check_rekordbox
    from datetime import datetime, timedelta, timezone

    from dj_track_analyzer import rekordbox

    db = home / "rb" / "master.db"
    if a == "!tkaway":  # Traktor's collection chosen on the Setup tab gone
        st = json.loads((home / "settings.json").read_text())
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(home / "nope.nml")}))
        return
    if a == "!rbdbaway":
        (db.parent / "away").mkdir()
        db.rename(db.parent / "away" / "master.db")  # still a master.db: its tables compared, not its bytes
        return
    common, lib = os.path.commonpath(tracks), home / "lib"
    copies = [str(lib) + p[len(common):] for p in tracks]
    if a == "!rbhist":
        _mini_nml(home, tracks)  # Traktor's side: only the copies (the whole collection made scan --traktor analyse it all)
        check_rekordbox.copy_db(rekordbox.find_collection(), home / "rb")
        st = json.loads((home / "settings.json").read_text())
        (home / "settings.json").write_text(json.dumps({**st, "dj_app": "rekordbox", "rekordbox_database": str(db)}))
    c = check_rekordbox.connect(db)
    now = "2026-10-01 10:00:00.000 +00:00"
    ids = {}
    for i, p, _ in _rb_live(c):
        n = rekordbox.norm_path(p)
        for lst in (tracks, copies):
            if n in lst:
                ids[lst.index(n)] = i
    if a == "!rbhist":
        for k, name in (("k1", "Am"), ("k2", "8A"), ("k3", "Fb min")):
            c.execute("INSERT INTO djmdKey (ID, ScaleName, Seq, created_at, updated_at) VALUES (?, ?, 99, ?, ?)", (k, name, now, now))
        keep = set(ids.values())
        gone = next(i for i, _, _ in _rb_live(c) if i not in keep)
        c.execute("UPDATE djmdContent SET rb_local_deleted = 1 WHERE ID NOT IN (%s)" % ",".join("?" * (len(keep) + 1)),
                  [*keep, gone])
        c.execute("UPDATE djmdContent SET FolderPath = ? WHERE ID = ?", (str(home / "gone.mp3"), gone))
        for n, (key, bpm) in enumerate(((None, None), ("k1", 12650), ("k2", 0))):
            c.execute("UPDATE djmdContent SET FolderPath = ?" + (", KeyID = ?" if key else "") + (", BPM = ?" if bpm is not None else "")
                      + " WHERE ID = ?", [copies[n], *([key] if key else []), *([bpm] if bpm is not None else []), ids[n]])
        c.execute("DELETE FROM djmdHistory")
        c.execute("DELETE FROM djmdSongHistory")
        t0 = datetime(2026, 10, 12, 16, 27, 17)
        utc = lambda t: t.astimezone(timezone.utc).strftime("%Y-%m-%d %H:%M:%S.%f")[:-3] + " +00:00"

        def history(hid, name, attr, parent, plays):
            c.execute("INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, created_at, updated_at) "
                      "VALUES (?, 1, ?, ?, ?, ?, ?, ?)", (hid, name, attr, parent, "2026-10-12 16:00:00", now, now))
            for j, (cid, no, created) in enumerate(plays):
                c.execute("INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, created_at, updated_at) "
                          "VALUES (?, ?, ?, ?, ?, ?)", (f"{hid}-{j}", hid, cid, no, created, now))

        history("f1", "2026", 1, "root", [])
        history("h1", "HISTORY 2026-10-12", 0, "f1", [
            (ids[0], 1, utc(t0 - timedelta(seconds=600))), (ids[0], 2, utc(t0)),
            (ids[1], 4, (t0 + timedelta(seconds=75)).strftime("%Y-%m-%d %H:%M:%S")),  # zoneless: local wall time
            (ids[2], 3, ""),  # no created_at: left out (gave the play before it 0 s, docs/notes/bugs.md)
            (ids[2], 5, utc(t0 + timedelta(seconds=155))), ("no-such-track", 6, utc(t0 + timedelta(seconds=200)))])
        t1 = datetime(2026, 10, 10, 12, 0, 0)
        history("h2", "", 0, "f1", [(ids[1], 1, utc(t1 + timedelta(seconds=30))), (ids[2], 2, utc(t1 + timedelta(seconds=120)))])
        history("h3", "HISTORY 2026-10-12 (2)", 0, "f1", [(ids[0], 1, utc(t0 + timedelta(seconds=200)))])
        history("h4", "HISTORY empty", 0, "f1", [])
    else:  # !rbkeys: Rekordbox's keys and BPMs changed, one copy gone from it
        c.execute("UPDATE djmdContent SET KeyID = 'k3', BPM = 17400 WHERE ID = ?", (ids[0],))
        c.execute("UPDATE djmdContent SET KeyID = NULL, BPM = 0 WHERE ID = ?", (ids[1],))
        c.execute("UPDATE djmdContent SET rb_local_deleted = 1 WHERE ID = ?", (ids[2],))
    c.commit()
    c.close()


def _gtrain_action(a: str, home: Path) -> None:
    """The gtrain group's example folders beside the copy (@x, @y, @z: symlinks to real files, cache rows seeded under
    the links' keys) and its too-few-scanned-tracks library."""
    con = sqlite3.connect(DATA / "collection.db")
    cache = sqlite3.connect(home / "cache.db")
    have = {p for (p,) in cache.execute("SELECT path FROM emb")}
    by: dict[str, list[str]] = {}
    for p, g in con.execute("SELECT path, genre FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE 'tags:%') ORDER BY path"):
        if p in have and Path(p).exists():
            by.setdefault(g, []).append(p)
    top = sorted(by, key=lambda g: -len(by[g]))[:4]
    cols = "".join("," + r[1] for r in cache.execute("PRAGMA table_info(emb)") if r[1] not in ("k", "path"))

    def link(f: Path, p: str, seed: bool = True) -> None:
        f.parent.mkdir(parents=True, exist_ok=True)
        f.symlink_to(p)
        if seed:
            cache.execute(f"INSERT OR REPLACE INTO emb SELECT ?, ?{cols} FROM emb WHERE path=? ORDER BY rowid DESC LIMIT 1", (_key(str(f)), str(f), p))

    if a == "!gtex":
        ex, k = Path(str(home) + "x"), 0
        for gi, g in enumerate(top[:3]):
            for p in random.Random(30 + gi).sample(by[g], 12):
                k += 1
                link(ex / g / Path(p).name, p, k not in (1, 14))  # two left to decode
        first = sorted((ex / top[0]).iterdir())[0].name
        pl = random.Random(34).sample(by[top[3]], 9)
        (ex / f"{top[3]}.m3u8").write_text("\n".join(["#EXTM3U", *pl, "", f"{top[0]}/{first}", "/nowhere/gone.mp3"]) + "\n", encoding="utf-8")
        odd = ex / top[2]
        (odd / "._hidden.mp3").write_bytes(b"x")
        (odd / "notes.txt").write_text("not audio")
        (odd / "bad.mp3").write_bytes(b"not audio at all" * 100)
        (odd / "gone.mp3").symlink_to("/nowhere/gone.mp3")
        (ex / ".hidden").mkdir()
        link(ex / ".hidden" / "x.mp3", by[top[0]][0])
        (ex / "Empty").mkdir()
        for p in random.Random(35).sample(by[top[0]], 3):
            link(Path(str(home) + "y") / "Only" / Path(p).name, p)
        for g, p in zip("AABB", random.Random(36).sample(by[top[1]], 4)):
            link(Path(str(home) + "z") / g / Path(p).name, p)
    if a == "!gttag":  # (stage 15-2) @w: a genre named as one of ml._enc's tags, and another
        for gi, (name, g) in enumerate((("__tuple__", top[0]), ("Deep", top[1]))):
            for p in random.Random(40 + gi).sample(by[g], 12):
                link(Path(str(home) + "w") / name / Path(p).name, p)
    if a == "!gtfewbg":  # 20 scanned tracks only
        c = sqlite3.connect(home / "collection.db")
        c.execute("DELETE FROM tracks WHERE rowid NOT IN (SELECT rowid FROM tracks ORDER BY path LIMIT 20)")
        c.commit()
    cache.commit()


import threading

_CLIPS_LOCK = threading.Lock()  # both sides start at once: one makes the media, the other waits


def _clips_media() -> Path:
    with _CLIPS_LOCK:
        return _clips_media_made()


def _clips_media_made() -> Path:
    """The clips group's media, made once into the gate cache: rec.wav (70 s of each of 3 tracks from 30 s in, 10 s
    crossfades: they start at 0:00, 1:00, 2:00), video.mp4 (a cellular pattern with the recording from 0:14), silent.mp4
    (no sound), and an editor's clips: c1 and c2 cut from the video, c3 of pink noise."""
    d = GATE_CACHE / "clips-media"
    if (d / "done").exists():
        return d
    shutil.rmtree(d, ignore_errors=True)
    (d / "c").mkdir(parents=True)
    con = sqlite3.connect(DATA / "collection.db")
    paths = [p for (p,) in con.execute("SELECT path FROM tracks WHERE type='track' AND error IS NULL AND duration_sec >= 200 "
                                       "ORDER BY path") if Path(p).exists()]
    src = random.Random(18).sample(paths, 3)
    ff = shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg"
    run = lambda *a: subprocess.run([ff, "-v", "error", "-y", *map(str, a)], check=True)  # noqa: E731
    x264 = ["-c:v", "libx264", "-preset", "ultrafast", "-threads", "1", "-pix_fmt", "yuv420p"]
    run(*(a for p in src for a in ("-ss", "30", "-t", "70", "-i", p)), "-filter_complex",
        "[0:a][1:a]acrossfade=d=10[a];[a][2:a]acrossfade=d=10,aresample=44100,aformat=sample_fmts=s16:channel_layouts=stereo[o]",
        "-map", "[o]", d / "rec.wav")
    run("-f", "lavfi", "-i", "life=s=160x90:mold=10:r=30:ratio=0.1:seed=7:death_color=#202020:life_color=#e0e060",
        "-i", d / "rec.wav", "-filter_complex", "[1:a]adelay=14000|14000[a]", "-map", "0:v", "-map", "[a]", "-t", "204",
        *x264, "-c:a", "aac", "-b:a", "128k", d / "video.mp4")
    run("-f", "lavfi", "-i", "testsrc2=s=160x90:r=30", "-t", "5", *x264, d / "silent.mp4")
    run("-ss", "50", "-t", "15", "-i", d / "video.mp4", *x264, "-c:a", "aac", "-b:a", "192k", d / "c" / "c1.mp4")
    run("-ss", "150", "-t", "20", "-i", d / "video.mp4", *x264, "-c:a", "aac", "-b:a", "192k", d / "c" / "c2.mov")
    run("-f", "lavfi", "-i", "testsrc2=s=160x90:r=30", "-f", "lavfi", "-i", "anoisesrc=d=12:c=pink:seed=3", "-t", "12",
        *x264, "-c:a", "aac", d / "c" / "c3.mp4")
    (d / "done").touch()
    return d


def _clips_action(a: str, home: Path) -> None:
    """The clips group's folder beside the copy (@v): the media linked, the analyses written; then stray previews."""
    v = Path(str(home) + "v")
    if a == "!clipsodd":  # an earlier run's previews (one stopped half way), a folder named like one, a file of the user's
        f = home / "prev" / "mix"
        (f / "#9 clip-7 0m01s.mp4").write_bytes(b"old")
        (f / ".clip-2.mp4").write_bytes(b"half")
        (f / "clip-5.mp4").mkdir()
        (f / "keep.mp4").write_bytes(b"mine")
        return
    m = _clips_media()
    (v / "c").mkdir(parents=True)
    (v / "empty").mkdir()
    for f in ("rec.wav", "video.mp4", "silent.mp4"):
        (v / f).symlink_to(m / f)
    for f in ("c1.mp4", "c2.mov", "c3.mp4"):
        (v / "c" / f).symlink_to(m / "c" / f)
    (v / "c" / ".hidden.mp4").symlink_to(m / "c" / "c1.mp4")
    (v / "c" / "notes.txt").write_text("not a clip")
    (v / "c" / "d.mp4").mkdir()
    tracks = [{"n": i + 1, "artist": f"Artist {i}", "title": f"Title {i}", "start": f"{i}:00"} for i in range(3)]
    hl = [{"start": "0:40", "end": "0:55", "video": "0:54-1:09", "rank": 1, "track": "Artist 0 - Title 0"},
          {"start": "1:30", "end": "1:45", "video": "1:44-1:59", "rank": 2, "track": "Artist 1 - Title 1"},
          {"start": "2:50", "end": "3:20", "video": "3:04-3:34", "rank": 3, "track": "Artist 2 - Title 2"}]
    mix = {"type": "dj_mix", "file": str(v / "rec.wav"), "first_sound_seconds": 0.0, "tracklist": {"tracks": tracks},
           "highlights": hl}
    files = {"mix": mix, "save": mix, "late": {**mix, "highlights": [hl[0], {**hl[1], "video": "9:00-9:20"}]},
             "old": {**mix, "highlights": [{k: x for k, x in h.items() if k != "rank"} for h in hl]},
             "rectimes": {**mix, "highlights": [{k: x for k, x in h.items() if k != "video"} for h in hl]},
             "nohl": {"type": "dj_mix", "highlights": []}, "bad": {"highlights": [{"video": "1:00"}]},
             "nomix": {"type": "dj_mix", "tracklist": None}, "notmix": {"type": "track", "file": str(v / "rec.wav")}}
    for n, j in files.items():
        (v / f"{n}.json").write_text(json.dumps(j, indent=2), encoding="utf-8")


def _gtrain_subs() -> dict[str, str]:
    """Traktor's two smallest genres and top-level playlists with 10 tracks or more."""
    from dj_track_analyzer import traktor

    g = sorted((len(v), k) for k, v in traktor.genre_field(str(NML))["genres"].items() if len(v) >= 10)
    pl = sorted((len(p["files"]), p["path"]) for p in traktor.playlists(str(NML)) if len(p["files"]) >= 10 and " / " not in p["path"])
    from dj_track_analyzer import rekordbox

    rows = rekordbox.read()
    rg = sorted((len(v), k) for k, v in rekordbox.genre_field(rows=rows)["genres"].items() if len(v) >= 10)
    rp = sorted((len(p["files"]), p["path"]) for p in rekordbox.playlists(rows=rows) if len(p["files"]) >= 10)
    return {"@GA": g[0][1], "@GB": g[1][1], "@PA": pl[0][1], "@PB": pl[1][1],
            "@RGA": rg[0][1], "@RGB": rg[1][1], "@RPA": rp[0][1], "@RPB": rp[1][1]}


def _x15_action(a: str, home: Path) -> None:
    """Stage 15-4a's set-ups (C15, RBSET)."""
    name, _, v = a.partition("=")
    if name == "!x15rules":  # one rule's "needs" in a shape Python iterates as it comes
        d = json.loads((ROOT / "resources/dj_genres.json").read_text(encoding="utf-8"))
        first = next(iter(d["genres"].values()))
        first["needs"] = {"str": "Techno", "dict": {"Techno": 1, "Zzz": 2}, "num": 3, "null": None,
                          "nested": [["Techno", ["x"]]], "numstyle": [["Techno", 7, "Zzz"]], "onlynum": [[7]]}[v]
        if v == "onlynum":
            for r in list(d["genres"].values())[1:]:
                r.pop("needs", None)
        (home / "dj_genres.json").write_text(json.dumps(d), encoding="utf-8")
    elif name == "!x15colour":  # the first coloured entry's COLOR in the collection copy
        nml = home / "collection.nml"
        nml.write_text(re.sub(r'(<INFO\b[^>]*\sCOLOR=")[^"]*', lambda m: m.group(1) + v, nml.read_text(encoding="utf-8"), count=1),
                       encoding="utf-8")
    elif name == "!x15tsi":
        tag = {"ref": 'Type="1" Value="&#49;"', "two": 'Type="1" Value="0" Value="1"'}[v]
        (home / "Traktor Settings.tsi").write_text(f'<x><Entry Name="FileAccess.TagsSerialization" {tag}></Entry></x>')
    elif name == "!x15tilde":
        (home / "tilde.json").write_text(json.dumps({"type": "dj_mix", "file": "~/nothere.wav", "tracks": []}))
    elif name == "!x15rbxml":
        x = home / "rb" / "masterPlaylists6.xml"
        t = x.read_text(encoding="utf-8")
        t = t.replace("?>", "?>\n<!-- edited by hand: caf\u00e9 -->", 1).replace("<PLAYLISTS>", "<PLAYLISTS><?app hint?>", 1)
        t = re.sub(r'(<PRODUCT\b[^>]*\sCompany=")[^"]*', lambda m: m.group(1) + "Pioneer DJ &#8211; Caf\u00e9 &amp; co", t, count=1)
        x.write_text(t + "<!-- after -->\n", encoding="utf-8")
    else:
        raise ValueError(a)


class _LexApi:
    """The stand-in for Lexicon's Local API (stage 15-4f): its tracks, the playlists made, what the next requests get
    (busy answers, one error), and the side's file every request is logged to."""

    def __init__(self) -> None:
        self.server = None
        self.lock = threading.Lock()
        self.reset(None, [])

    def reset(self, log: Path | None, tracks: list) -> None:
        self.log, self.tracks, self.busy, self.fail, self.next_id, self.playlists = log, tracks, 0, None, 900, set()


_LEX = _LexApi()


def _lex_handler():
    from http.server import BaseHTTPRequestHandler
    from urllib.parse import parse_qs, urlsplit

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a) -> None:
            pass

        def _answer(self, code: int, body: bytes = b"", ctype: str = "application/json") -> None:
            self.send_response(code)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _do(self) -> None:
            n = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(n).decode() if n else ""
            u = urlsplit(self.path)
            with _LEX.lock:
                if _LEX.log is not None:
                    with open(_LEX.log, "a", encoding="utf-8") as f:
                        f.write(f"{self.command} {self.path} {raw}\n")
                if _LEX.busy:
                    _LEX.busy -= 1
                    return self._answer(503, json.dumps({"errorCode": 2, "message": "busy"}).encode())
                if _LEX.fail and _LEX.fail[:2] == (self.command, u.path):
                    code, body = _LEX.fail[2:]
                    _LEX.fail = None
                    return self._answer(code, body, "text/plain")
                body = json.loads(raw) if raw else {}
                if (self.command, u.path) == ("GET", "/v1/tracks"):
                    q = parse_qs(u.query)
                    off, lim, fields = int(q["offset"][0]), min(int(q["limit"][0]), 25), q.get("fields", [])
                    page = [{k: t.get(k) for k in fields if k in t} for t in _LEX.tracks[off:off + lim]]
                    return self._answer(200, json.dumps({"data": {"tracks": page, "total": len(_LEX.tracks)}}).encode())
                if (self.command, u.path) == ("PATCH", "/v1/track"):
                    t = next((t for t in _LEX.tracks if t["id"] == body["id"]), None)
                    if t is None:
                        return self._answer(400, json.dumps({"errorCode": 100, "message": "Track not found"}).encode())
                    t.update(body["edits"])
                    return self._answer(200)
                if (self.command, u.path) == ("POST", "/v1/playlist"):
                    _LEX.next_id += 1
                    _LEX.playlists.add(_LEX.next_id)
                    return self._answer(200, json.dumps({"data": {"id": _LEX.next_id, "name": body["name"]}}).encode())
                if (self.command, u.path) == ("DELETE", "/v1/playlists"):
                    if not set(body["ids"]) <= _LEX.playlists:
                        return self._answer(400, json.dumps({"errorCode": 101, "message": "Playlist not found"}).encode())
                    _LEX.playlists -= set(body["ids"])
                    return self._answer(200, b'{"data": {}}')
                return self._answer(404, b"no such route", "text/plain")

        do_GET = do_POST = do_PATCH = do_DELETE = _do

    return H


def _lex_action(a: str, home: Path) -> None:
    """The stand-in Local API's states (LEXICON's actions)."""
    from http.server import ThreadingHTTPServer

    if a == "!lexoff":  # not running: connections refused
        if _LEX.server is not None:
            _LEX.server.shutdown()
            _LEX.server.server_close()
            _LEX.server = None
        return
    if a == "!lexon":  # running, its tracks: the view's first 60 (every fifth as /Volumes/Macintosh HD/…) and 3 others
        if _LEX.server is None:
            ThreadingHTTPServer.allow_reuse_address = True
            _LEX.server = ThreadingHTTPServer(("127.0.0.1", 48624), _lex_handler())
            threading.Thread(target=_LEX.server.serve_forever, daemon=True).start()
        view = [r[0] for r in sqlite3.connect(home / "at-145/collection.db").execute(
            "SELECT path FROM tracks WHERE type='track' AND error IS NULL ORDER BY path LIMIT 60")]
        cols = ["red", "orange", "yellow", "green", "blue", "violet", "magenta", "", None, "red_dark", "Blue"]
        tracks = []
        for k, p in enumerate(view + ["/nowhere/a.mp3", "/nowhere/b.mp3", None]):
            tracks.append({"id": 100 + k, "location": "/Volumes/Macintosh HD" + p if p and k % 5 == 1 else p,
                           "title": None if k == 3 else f"Track {k}", "genre": [None, "House", "Techno; Trance", ""][k % 4],
                           "color": cols[k % len(cols)], "comment": [None, "", "nice one", "Hype 7"][k % 4],
                           "energy": [0, 5, None, 9][k % 4]})
        _LEX.reset(home / "lexicon-api.txt", tracks)
        lx = home / "user" / "Library" / "Application Support" / "lexicon"
        lx.mkdir(parents=True, exist_ok=True)
        lc = sqlite3.connect(lx / "main.db")
        lc.execute("CREATE TABLE IF NOT EXISTS Track (id INTEGER PRIMARY KEY, location TEXT)")
        lc.executemany("INSERT INTO Track (location) VALUES (?)", [(t["location"],) for t in tracks])
        lc.commit()
        lc.close()
        return
    if a == "!lexedit":  # in Lexicon while the view is loaded: a genre and a colour changed, a track deleted
        by = {t["id"]: t for t in _LEX.tracks}
        by[101]["genre"], by[102]["color"] = "Edited", "green"
        _LEX.tracks = [t for t in _LEX.tracks if t["id"] != 104]
        return
    if a == "!lexbusy":  # the next two requests answered "busy" (errorCode 2)
        _LEX.busy = 2
        return
    if a == "!lexnofolder":  # the smartlist folder deleted in Lexicon by hand
        _LEX.playlists.clear()
        return
    if a == "!lexfail":  # the folder's POST answered with an error
        _LEX.fail = ("POST", "/v1/playlist", 500, json.dumps({"message": "boom", "errorCode": 7}).encode())
        return
    if a == "!lexraw":  # the tracks' GET answered with plain text
        _LEX.fail = ("GET", "/v1/tracks", 500, b"oops")
        return
    lib = home / "user" / "Library" / "Application Support" / "lexicon" / "main.db"
    if a == "!lexnolib":
        lib.rename(lib.with_name("main.db.away"))
        return
    if a == "!lexlib":
        lib.with_name("main.db.away").rename(lib)
        return
    raise ValueError(a)


def _tscan_action(a: str, home: Path, tracks: list[str]) -> None:
    files = sorted(f for f in (home / "lib").rglob("*") if f.is_file())
    nml = home / "collection.nml"
    text = nml.read_text(encoding="utf-8")
    first = re.search(r'<ENTRY\b.*?</ENTRY>', text, flags=re.S).group(0)
    name = re.search(r'FILE="([^"]*)"', first).group(1)
    if a == "!tscanbpm":  # the first entry's Traktor BPM 3 up; another copy touched (same audio)
        b = re.search(r'<TEMPO BPM="([\d.]+)"', first)
        nml.write_text(text.replace(first, first.replace(b.group(0), f'<TEMPO BPM="{float(b.group(1)) + 3:.6f}"')), encoding="utf-8")
        f = next(f for f in files if f.name != name)
        os.utime(f, (1_700_000_300, 1_700_000_300))
        return
    if a == "!tscangone":  # a copy's row gone from the normal scan, another copy's file deleted
        con = sqlite3.connect(home / "collection.db")
        con.execute("DELETE FROM tracks WHERE path=?", (str(files[-1]),))
        con.commit()
        files[0].unlink()
        return
    raise ValueError(a)


def _action(a: str, home: Path, tracks: list[str]) -> None:
    import mutagen

    if a.startswith("!lex"):
        return _lex_action(a, home)
    if a.startswith("!tscan"):
        return _tscan_action(a, home, tracks)

    if a.startswith("!app"):
        return _app_action(a, home)
    if a.startswith("!x15"):
        return _x15_action(a, home)
    if a.startswith("!gt") and a not in ("!tnml", "!tfew", "!thash"):
        return _gtrain_action(a, home)
    if a in ("!clipsmake", "!clipsodd"):
        return _clips_action(a, home)

    if a in ("!gnml", "!godd", "!gplan"):
        return _grid_action(a, home, tracks)
    if a in ("!cnml", "!cown", "!cplan", "!codd"):
        return _cue_action(a, home, tracks)
    if a in ("!tnml", "!tfew", "!thash"):
        return _train_action(a, home, tracks)
    if a.startswith("!deep"):
        return _deep_action(a, home, tracks)

    if a == "!mixrec":
        return _mix_action(home, tracks)
    if a in ("!rbhist", "!rbkeys", "!tkaway", "!rbdbaway"):
        return _rbmix_action(a, home, tracks)
    if a == "!mixlogs":  # 3 saved mixes, an older save of one, a non-mix JSON, junk text
        d = home / "mixlogs"
        d.mkdir()
        (home / "empty").mkdir()
        mixes = [f for f in sorted((ROOT / "logs").glob("*.json")) if '"dj_mix"' in f.read_text(errors="replace")][:3]
        for f in mixes:
            shutil.copy2(f, d / f.name)
        old = d / ("old-" + mixes[0].name)
        shutil.copy(mixes[0], old)
        os.utime(old, (1, 1))
        (d / "other.json").write_text('{"type": "track", "file": "x"}')
        (d / "junk.txt").write_text("not json")
        return
    if a == "!scanfiles":  # other formats (60 s of a track), junk, a 1.5 s clip, a Syncthing copy, a hidden file
        lib = home / "lib"
        src = sorted(lib.rglob("*.mp3"))[0]
        d = lib / "formats"
        d.mkdir()
        for ext, args in ((".flac", []), (".m4a", ["-c:a", "aac", "-b:a", "192k"]), (".wav", []), (".aiff", [])):
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), "-t", "60", "-map", "0:a:0", "-map_metadata", "0",
                            "-fflags", "+bitexact", *args, str(d / f"copy{ext}")], check=True)
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(src), "-t", "1.5", "-map", "0:a:0", "-fflags", "+bitexact",
                        str(d / "short.flac")], check=True)
        (d / "junk.flac").write_bytes(bytes(range(256)) * 64)
        shutil.copy2(src, d / "copy.sync-conflict-20260101-000000-ABCDEFG.mp3")
        shutil.copy2(src, d / "._hidden.mp3")
        for f in d.iterdir():
            os.utime(f, (1_700_000_000, 1_700_000_000))
        return
    if a == "!scantouch":  # two tracks changed (a fixed time, the same on both sides)
        for f in sorted(home.joinpath("lib").rglob("*.mp3"))[1:3]:
            os.utime(f, (1_700_000_100, 1_700_000_100))
        return
    if a == "!scannml":  # Traktor's collection with only the copies (not 500 real tracks), one copy changed
        _mini_nml(home, tracks)
        f = sorted(home.joinpath("lib").rglob("*.mp3"))[0]
        os.utime(f, (1_700_000_200, 1_700_000_200))
        return
    if a == "!scanrm":  # a track gone
        sorted(home.joinpath("lib").rglob("*.mp3"))[-1].unlink()
        return
    if a == "!nodb":
        (home / "collection.db").unlink()
        return
    if a == "!full":  # the whole cache and a copy of the Traktor collection (its entries: the real files, read only)
        shutil.copy2(DATA / "cache.db", home)
        shutil.copy2(NML, home / "collection.nml")
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(home / "collection.nml")}))
        return
    if a == "!manualhype":  # a hand hype on a scored track and one on a path no longer in the library
        from dj_track_analyzer import collection

        con = sqlite3.connect(home / "collection.db")
        collection._manual_table(con)
        p = con.execute("SELECT path FROM tracks WHERE hype IS NOT NULL ORDER BY path LIMIT 1").fetchone()[0]
        con.executemany("INSERT OR REPLACE INTO manual (path, field, value, was) VALUES (?, 'hype', ?, '[null]')",
                        [(p, "2"), ("/nowhere/gone.flac", "9")])
        con.commit()
        return
    if a == "!crate":  # a playlist of 40 entries in a folder of its own, as a crate to plan from
        import xml.etree.ElementTree as ET
        from dj_track_analyzer import setplan

        t = (home / "collection.nml").read_text(encoding="utf-8")
        keys = list(setplan._entry_paths(ET.fromstring(t.encode())))[:40]
        t = setplan._with_playlist(t, "Gate crate", setplan._playlist_node("Gate crate", keys, "Gate"), "Gate")[0]
        (home / "collection.nml").write_text(t, encoding="utf-8")
        return
    if a == "!holds":  # held genres and colours, and a genre set by hand (one of each on a path gone from Traktor)
        con = sqlite3.connect(home / "collection.db")
        ps = [r[0] for r in con.execute("SELECT path FROM tracks WHERE genre IS NOT NULL ORDER BY path LIMIT 12")]
        for t, c in (("genre_keep", "genre"), ("color_keep", "colour")):
            con.execute(f"CREATE TABLE IF NOT EXISTS {t} (path TEXT PRIMARY KEY, {c} TEXT, at TEXT)")
        con.executemany("INSERT INTO genre_keep VALUES (?, 'x', 'T')", [(p,) for p in ps[:3]] + [("/nowhere/a.flac",)])
        con.executemany("INSERT INTO color_keep VALUES (?, 'Red', 'T')", [(p,) for p in ps[2:6]])
        con.execute("CREATE TABLE IF NOT EXISTS manual (path TEXT, field TEXT, value TEXT, was TEXT, at TEXT, PRIMARY KEY (path, field))")
        con.executemany("INSERT OR REPLACE INTO manual VALUES (?, 'genre', ?, '[null]', 'T')",
                        [(ps[7], "Hand Genre"), (ps[8], "Techno"), (ps[9], ""), ("/nowhere/b.flac", "Trance")])
        con.commit()
        return
    if a in ("!dbaway", "!dbback"):  # collection.db gone, then back (so its tables are compared at the end)
        db, away = home / "collection.db", home / "away.db"
        if a == "!dbaway":
            db.rename(away)
        else:
            db.unlink(missing_ok=True)
            away.rename(db)
        return
    if a == "!moved":  # an entry whose file moved: its folder in the collection is gone
        f = home / "collection.nml"
        t = f.read_text(encoding="utf-8")
        f.write_text(re.sub(r'(<LOCATION DIR=")[^"]*"', r'\1/:gone/:moved/:"', t, count=1), encoding="utf-8")
        return
    if a == "!samplegone":  # a saved sample whose file is gone
        con = sqlite3.connect(home / "collection.db")
        con.execute("CREATE TABLE IF NOT EXISTS saved_sample (file TEXT PRIMARY KEY, src_name TEXT, start REAL, len REAL)")
        con.execute("INSERT INTO saved_sample (file, src_name, start, len) VALUES ('/nowhere/x from bar 1.wav', 'x.mp3', 1, 2)")
        con.commit()
        return
    if a == "!gridplan":  # two grid fixes approved (one on a grid changed since), a cue approval and an ignored fix on one
        from dj_track_analyzer import cues

        g = cues._one_path_each(cues.grids(str(home / "collection.nml")))
        g = [x for x in g if len({c["hotcue"] for c in x[1]["all_cues"]} - {-1}) < 6]  # free hot-cue slots
        (p0, d0), (p1, d1) = g[0], g[1]
        con = sqlite3.connect(home / "collection.db")
        for t in ("CREATE TABLE IF NOT EXISTS grid_plan (path TEXT PRIMARY KEY, bpm REAL, grid_ms REAL, shift_ms REAL, at TEXT)",
                  "CREATE TABLE IF NOT EXISTS cue_plan (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)",
                  "CREATE TABLE IF NOT EXISTS cue_ignore (path TEXT, hotcue INTEGER, from_ms REAL, to_ms REAL, at TEXT)"):
            con.execute(t)
        con.executemany("INSERT INTO grid_plan VALUES (?,?,?,?,'T')", [(p0, d0["bpm"], d0["grid_ms"], 12.5),
                                                                       (p1, d1["bpm"] + 1, d1["grid_ms"], -7.25)])
        plan = {"add": [{"ms": 1000, "name": "Gate", "type": "cue", "len_ms": 0.0}], "move": [], "remove": []}
        con.execute("INSERT INTO cue_plan VALUES (?,?,?,'T')", (p0, cues._grid_key(d0["bpm"], d0["grid_ms"]), json.dumps(plan)))
        con.execute("INSERT INTO cue_ignore VALUES (?, 0, 500.5, 600.25, 'T')", (p0,))
        con.commit()
        return
    if a == "!cuewritten":  # an approval written before whose new cue was deleted in Traktor since (a sync puts it back)
        from dj_track_analyzer import cues

        p, d = [x for x in cues._one_path_each(cues.grids(str(home / "collection.nml")))
                if len({c["hotcue"] for c in x[1]["all_cues"]} - {-1}) < 6][2]
        con = sqlite3.connect(home / "collection.db")
        plan = {"add": [{"ms": 2000.5, "name": "Back", "type": "cue", "len_ms": 0.0}]}
        con.execute("INSERT OR REPLACE INTO cue_written VALUES (?,?,?,'T')", (p, cues._grid_key(d["bpm"], d["grid_ms"]), json.dumps(plan)))
        con.commit()
        return
    if a == "!cuelast":  # (stage 15-2) the written approvals as before cue_written existed: in cues-last-written.json
        con = sqlite3.connect(home / "collection.db")
        rows = con.execute("SELECT path, grid, plan, at FROM cue_written").fetchall()
        con.execute("DELETE FROM cue_written")
        con.commit()
        plans = {p: {"grid": g, "plan": json.loads(pl), "at": at} for p, g, pl, at in rows}
        plans["/nowhere/gone.mp3"] = {"grid": "120.0@0.0", "plan": {"add": [{"ms": 5.0, "name": "é", "type": "cue", "len_ms": 0.0}]}, "at": 7}
        (home / "cues-last-written.json").write_text(json.dumps({"plans": plans}))
        return
    if a == "!sample":  # a loop saved as a sample on the page (a short WAV of silence)
        import wave

        f = home / "samples" / "Gate - loop 4 bars from bar 9 (L1 Peak groove) 120 BPM.wav"
        f.parent.mkdir()
        with wave.open(str(f), "wb") as w:
            w.setnchannels(1), w.setsampwidth(2), w.setframerate(8000), w.writeframes(b"\0\0" * 800)
        con = sqlite3.connect(home / "collection.db")
        con.execute("INSERT INTO saved_sample (file, src_name, start, len) VALUES (?, 'Gate.mp3', 9, 8)", (str(f),))
        con.commit()
        return
    if a == "!sampleold":  # (stage 15-4d) samples saved before the list existed: read by their comment (RIFF INFO ICMT)
        import struct

        def wav(name: str, comment: str | None) -> None:
            data = b"\0\0" * 800
            fmt = struct.pack("<HHIIHH", 1, 1, 8000, 16000, 2, 16)
            chunks = b"fmt " + struct.pack("<I", len(fmt)) + fmt
            if comment is not None:
                c = comment.encode() + b"\0"
                c += b"\0" * (len(c) % 2)
                chunks += b"LIST" + struct.pack("<I", 4 + 8 + len(c)) + b"INFO" + b"ICMT" + struct.pack("<I", len(c)) + c
            chunks += b"data" + struct.pack("<I", len(data)) + data
            f = root / "Old" / name
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(b"RIFF" + struct.pack("<I", 4 + len(chunks)) + b"WAVE" + chunks)

        st = json.loads((home / "settings.json").read_text())  # web.sample_root() under the group's HOME (@/user)
        root = home / "user" / "Music" / ("rekordbox/Sampler" if st.get("dj_app") == "rekordbox" else "Traktor Samples")
        wav("Old - loop 2 bars from bar 3 (drop) 126 BPM.wav", "Loop from Old.mp3 at 12.5 s, 3.81 s, 20 ms crossfade, Traktor time")
        wav("Older - loop 4 bars from bar 17 (drop) 124 BPM.wav", "Loop from Older é.mp3 at 40 s, 7.742 s")
        wav("Mine - loop from bar 1 nothing.wav", None)  # no comment: never listed
        return
    if a == "!othernml":  # another collection: the default's with no hot cues (the copy fills its free slots)
        t = (home / "collection.nml").read_text(encoding="utf-8")
        (home / "other.nml").write_text(re.sub(r'<CUE_V2\b[^>]*HOTCUE="[0-7]"[^>]*>(\s*</CUE_V2>)?', "", t), encoding="utf-8")
        return
    if a == "!rb":  # Rekordbox chosen: a writable copy of master.db with its ANLZ files, the cache, Traktor's collection
        import check_rekordbox
        from dj_track_analyzer import rekordbox

        shutil.copy2(DATA / "cache.db", home)
        shutil.copy2(NML, home / "collection.nml")
        check_rekordbox.copy_db(rekordbox.find_collection(), home / "rb", anlz=True)
        (home / "user").mkdir()
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(home / "collection.nml"), "dj_app": "rekordbox",
                                                        "rekordbox_database": str(home / "rb" / "master.db")}))
        return
    if a in ("!rbmini", "!rbhypecomment", "!rbnotrack"):  # Rekordbox chosen on the mini library
        import check_rekordbox
        from dj_track_analyzer import rekordbox

        common, lib = os.path.commonpath(tracks), home / "lib"
        copy = lambda p: str(lib) + p[len(common):]
        if a == "!rbmini":  # a copy of master.db whose rows for the tracks point at their copies
            check_rekordbox.copy_db(rekordbox.find_collection(), home / "rb")
            (home / "user").mkdir()
            st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
            (home / "settings.json").write_text(json.dumps({**st, "dj_app": "rekordbox", "rekordbox_database": str(home / "rb" / "master.db")}))
        c = check_rekordbox.connect(home / "rb" / "master.db")
        for i, p, _ in _rb_live(c):
            n = rekordbox.norm_path(p)
            if a == "!rbmini" and n in tracks:
                c.execute("UPDATE djmdContent SET FolderPath = ? WHERE ID = ?", (copy(n), i))
            elif a == "!rbhypecomment" and n == copy(tracks[2]):  # a Hype in the third copy's Comments
                c.execute("UPDATE djmdContent SET Commnt = ? WHERE ID = ?", ("Nice one · Hype 04", i))
            elif a == "!rbnotrack" and n == copy(tracks[3]):  # the fourth copy not in Rekordbox
                c.execute("UPDATE djmdContent SET rb_local_deleted = 1 WHERE ID = ?", (i,))
        c.commit()
        c.close()
        return
    if a == "!rbtempo":  # a tempo view loaded in Rekordbox
        (home / "tempo-loaded.json").write_text(json.dumps({"bpm": 145, "app": "rekordbox", "collection": "x",
                                                            "loaded_at": "T", "tracks": {}}))
        return
    if a.startswith("!rb") and a not in ("!rbgone", "!rbback"):
        _rb_action(a, home)
        return
    if a == "!tkgrids":  # Traktor's grid markers of 3 tracks moved 10.5 ms, one of them at another BPM (copied into Rekordbox)
        f = home / "collection.nml"
        t, n = f.read_text(encoding="utf-8"), [0]

        def move(m: re.Match) -> str:
            e = m.group(0)
            if n[0] >= 3 or not re.search(r'<CUE_V2\b[^>]*TYPE="4"', e):
                return e
            n[0] += 1
            e = re.sub(r'(<CUE_V2\b[^>]*TYPE="4"[^>]*START=")([\d.]+)', lambda c: f"{c[1]}{float(c[2]) + 10.5:.6f}", e, count=1)
            return re.sub(r'(<TEMPO\b[^>]*BPM=")([\d.]+)', lambda c: f"{c[1]}{float(c[2]) + 0.5:.6f}", e, count=1) if n[0] == 2 else e

        f.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", move, t, flags=re.S), encoding="utf-8")
        return
    if a == "!lastapptk":
        (home / "sync-last.json").write_text('{"app": "traktor", "steps": []}')
        return
    if a in ("!rbgone", "!rbback"):  # Rekordbox's database chosen on the Setup tab, gone since; then found again
        st = json.loads((home / "settings.json").read_text())
        st.pop("rekordbox_database", None)
        (home / "settings.json").write_text(json.dumps({**st, **({"rekordbox_database": str(home / "rb" / "master.db")} if a == "!rbgone" else {})}))
        return
    if a == "!drop5":  # 5 entries Traktor doesn't have (the copy adds them back)
        f = home / "collection.nml"
        t, n = f.read_text(encoding="utf-8"), [0]

        def gone(m: re.Match) -> str:
            n[0] += 1
            return "" if n[0] in (3, 40, 41, 120, 200) else m.group(0)

        f.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", gone, t, flags=re.S), encoding="utf-8")
        return
    if a == "!copylastapp":
        (home / "copy-last.json").write_text('{"app": "rekordbox", "steps": []}')
        return
    if a == "!nocueplan":
        con = sqlite3.connect(home / "collection.db")
        con.execute("DELETE FROM cue_plan")
        con.commit()
        return
    if a in ("!lastapp", "!lastjunk"):  # the last sync's record: another app's, then not a record
        (home / "sync-last.json").write_text('{"app": "rekordbox", "steps": []}' if a == "!lastapp" else "[1")
        return
    if a == "!uncolour":  # 10 entries without a colour (the predictions fill them)
        f = home / "collection.nml"
        t, n = f.read_text(encoding="utf-8"), [0]

        def drop(m: re.Match) -> str:
            n[0] += 1
            return re.sub(r' COLOR="[^"]*"', "", m.group(0)) if n[0] <= 10 else m.group(0)

        f.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", drop, t, flags=re.S), encoding="utf-8")
        return
    if a == "!touchnml":  # Traktor saved the collection since
        f = home / "collection.nml"
        f.write_text(f.read_text(encoding="utf-8") + "\n", encoding="utf-8")
        return
    if a == "!history":  # Traktor's History next to the collection copy
        shutil.copytree(NML.parent / "History", home / "History")
        return
    if a == "!demucs":  # Demucs' ONNX file for --standalone-separate (Python's side uses its own PyTorch model)
        (home / "models" / "htdemucs.onnx").unlink(missing_ok=True)
        (home / "models" / "htdemucs.onnx").symlink_to(ROOT / "target/demucs/htdemucs.onnx")
        return
    if a == "!colmodels":  # the model files (their heads count as there); no colour model of yours yet
        for f in (DATA / "models").glob("*.pb"):
            (home / "models" / f.name).unlink(missing_ok=True)
            (home / "models" / f.name).symlink_to(f)
        (home / "my_colors.json").unlink(missing_ok=True)
        return
    if a == "!colxhist":  # a broken history file, a short one (under 8 coloured plays), an empty one, a hidden one
        h = home / "History"
        first = sorted(h.glob("*.nml"))[0].read_text(encoding="utf-8")
        (h / "history_0000_broken.nml").write_text(first[: len(first) // 2], encoding="utf-8")
        i = first.index("<ENTRY")
        (h / "history_0001_short.nml").write_text(first[:i] + "</COLLECTION></NML>\n", encoding="utf-8")
        (h / "history_0002_empty.nml").write_text('<?xml version="1.0" encoding="UTF-8"?><NML VERSION="19"><COLLECTION ENTRIES="0"/></NML>', encoding="utf-8")
        (h / ".hidden.nml").write_text(first, encoding="utf-8")
        (h / "notes.txt").write_text("not a history", encoding="utf-8")
        return
    if a == "!colxlist":  # a playlist named with XML entities, of 5 collection entries, one KEY twice, one unknown
        import xml.etree.ElementTree as ET
        from dj_track_analyzer import setplan

        t = (home / "collection.nml").read_text(encoding="utf-8")
        keys = list(setplan._entry_paths(ET.fromstring(t.encode())))[40:45]
        keys += [keys[0], "Nowhere/:x/:gone.mp3"]
        t = setplan._with_playlist(t, "Odd & <odd> \"list\"", setplan._playlist_node("Odd & <odd> \"list\"", keys, "Gate"), "Gate")[0]
        (home / "collection.nml").write_text(t, encoding="utf-8")
        return
    if a == "!colxfew":  # few.nml: the collection with all but 20 colours taken out
        t = (home / "collection.nml").read_text(encoding="utf-8")
        n = [0]
        def keep(m):
            n[0] += 1
            return m.group(0) if n[0] <= 20 else ""
        (home / "few.nml").write_text(re.sub(r' COLOR="\d+"', keep, t), encoding="utf-8")
        return
    if a == "!colafresh":  # rows and cache keys as the files are now (a file rewritten since its scan is new to a scan)
        con, cache = sqlite3.connect(home / "collection.db"), sqlite3.connect(home / "cache.db")
        for p, size, mtime in con.execute("SELECT path, size, mtime FROM tracks").fetchall():
            try:
                st = os.stat(p)
            except OSError:
                continue
            if (st.st_size, int(st.st_mtime)) != (size, mtime):
                con.execute("UPDATE tracks SET size=?, mtime=? WHERE path=?", (st.st_size, int(st.st_mtime), p))
                for t in ("emb", "deep"):
                    k = cache.execute(f"SELECT k FROM {t} WHERE path=? ORDER BY rowid DESC LIMIT 1", (p,)).fetchone()
                    if k:
                        cache.execute(f"DELETE FROM {t} WHERE path=? AND k<>?", (p, k[0]))
                        cache.execute(f"UPDATE {t} SET k=? WHERE path=?", (_key(p), p))
        con.commit()
        cache.commit()
        return
    if a == "!colauncol":  # 16 coloured entries uncoloured: 14 without COLOR, one COLOR="0", one COLOR="9"
        from dj_track_analyzer import colors

        nml = home / "collection.nml"
        ps = sorted(colors.read_traktor_colors(str(nml))[1])[5::29][:16]
        for i, p in enumerate(ps):
            new = {14: ' COLOR="0"', 15: ' COLOR="9"'}.get(i, "")
            _entry_edit(nml, p, lambda e, new=new: re.sub(r' COLOR="\d+"', new, e, count=1))
        return
    if a == "!colascan":  # rows the scan cleans up (a Syncthing copy, a decomposed duplicate, a gone file); a hand BPM
        import unicodedata
        from dj_track_analyzer import collection

        con = sqlite3.connect(home / "collection.db")
        ps = [r[0] for r in con.execute("SELECT path FROM tracks WHERE type='track' AND error IS NULL ORDER BY path")]
        acc = next(p for p in ps if unicodedata.normalize("NFD", p) != p)
        cols = ",".join(r[1] for r in con.execute("PRAGMA table_info(tracks)") if r[1] != "path")
        for new, old in ((ps[0][:-5] + ".sync-conflict-20260101-000000-ABCDEFG" + ps[0][-5:], ps[0]),
                         (unicodedata.normalize("NFD", acc), acc), ("/Users/Shared/gone-for-good.flac", ps[1])):
            con.execute(f"INSERT INTO tracks (path,{cols}) SELECT ?,{cols} FROM tracks WHERE path=?", (new, old))
        collection._manual_table(con)
        con.execute("INSERT OR REPLACE INTO manual (path, field, value, was) VALUES (?, 'bpm', '128', '[null]')", (ps[2],))
        con.commit()
        return
    if a == "!colanostyle":  # a style model missing
        (home / "models" / "discogs-effnet-bs64-1.pb").unlink()
        return
    if a == "!webhome":  # webread: the cue model and its saved counts, Recordings with a few short files
        for k, f in enumerate(sorted((home / "mixlogs").iterdir())):  # the saved files' times, the same on both sides
            os.utime(f, (1_700_000_000 + 1000 * k, 1_700_000_000 + 1000 * k))
        for f in ("my_cues.json", "cue-corrections.json"):
            if (DATA / f).exists():
                shutil.copy2(DATA / f, home)
        rec = home / "Recordings"
        (rec / "sub").mkdir(parents=True)
        mix = json.loads(sorted((home / "mixlogs").glob("*.json"))[0].read_text())
        first = Path(mix.get("file") or "Recording_x.wav").stem
        tone = lambda out, secs, *a: subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"sine=f=440:d={secs}",
                                                     "-fflags", "+bitexact", *a, str(out)], check=True)
        tone(rec / f"{first}.wav", 3)
        tone(rec / f"{first}.flac", 3)
        tone(rec / "Rec_B.mp3", 3)
        tone(rec / "sub" / "Rec_C.aiff", 3)
        tone(rec / "sub" / f"{first}.mp3", 3)
        tone(rec / ".hidden.wav", 3)
        tone(rec / "Rec_short.wav", 0.5)
        (rec / "Rec_junk.wav").write_bytes(bytes(range(256)) * 16)
        (rec / "notes.txt").write_text("not audio")
        for k, f in enumerate(sorted(rec.rglob("*"))):
            os.utime(f, (1_700_000_000 + 100 * k, 1_700_000_000 + 100 * k))
        return
    if a == "!webmedia":  # webmedia: a 40 s recording (and a lossy one) in the copy, saved mixes naming them with
        # standalone pieces (bars every 2 s; runs of 8 and 4 bars, none, odd values), a missing recording, bad piece lists
        rec = home / "Recordings2"
        rec.mkdir()
        wav, mp3 = rec / "Set [live].wav", rec / "Set B.mp3"
        for out, a2 in ((wav, []), (mp3, ["-c:a", "libmp3lame", "-b:a", "192k"])):
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=220:d=40", "-f", "lavfi", "-i", "sine=f=330:d=40",
                            "-filter_complex", "[0:a][1:a]amerge=inputs=2", "-fflags", "+bitexact", *a2, str(out)], check=True)
        bars = [[2.0 * i, 1] for i in range(21)]
        mixes = {
            "media.json": {"type": "dj_mix", "file": str(wav), "standalone": {
                "changes": [{"at": "0:10", "run": {"from": "0:10", "bars": 8}, "bars": bars, "bar": 2.0},
                            {"at": "0:20", "run": {"from": "0:21", "bars": 4}, "bars": bars},
                            {"at": "0:30", "run": {"bars": 0}, "bars": bars},
                            {"at": "0:33", "run": {"from": "33.5", "bars": "9"}, "bars": [[30.25, 0], [32.5, 0], [34.75, 0]], "bar": 2.25},
                            {"at": "0:39", "run": {"from": "0:39", "bars": 8}, "bars": bars, "bar": 2}],
                "solos": [{"at": "0:05", "run": {"from": "0:0:04", "bars": 8}, "bars": bars, "bar": 2}]}},
            "media2.json": {"type": "dj_mix", "file": str(mp3), "standalone": {
                "changes": [{"at": "0:04", "run": {"from": "0:04", "bars": 8}, "bars": bars, "bar": 1.5}]}},
            "media3.json": {"type": "dj_mix", "file": str(home / "nothere.wav")},
            "media4.json": {"type": "dj_mix", "file": str(wav), "standalone": {"changes": {"x": 1}}},
            "media5.json": {"type": "dj_mix", "file": str(wav), "standalone": {"changes": [5, {"at": "0:04"}]}},
        }
        for name, m in mixes.items():
            (home / "mixlogs" / name).write_text(json.dumps(m))
        for f in [*rec.iterdir(), *(home / "mixlogs" / n for n in mixes)]:
            os.utime(f, (1_700_000_000, 1_700_000_000))
        return
    if a == "!webcues":  # webread: approvals (T0: two adds, a removal of its cue, a stale move; T1: a move and renumber;
        # another cued track: on a grid changed since), T0's saved samples (one gone, one of an older format, two found by
        # their comment in the sample folder, one with none), a Lexicon library missing a quarter of the collection
        from dj_track_analyzer import cues, traktor

        g = cues.grids(str(NML))
        with_cues = sorted(p for p, d in g.items() if d["cues"] and Path(p).exists())
        t0, t1, t2 = with_cues[0], with_cues[len(with_cues) // 2], with_cues[1]
        h = cues.grids(str(home / "collection.nml"))
        d0, d1, d2 = h[t0], h[t1], h[t2]
        r, c = d0["cues"][-1], d1["cues"][0]
        bar = 4 * 60000 / d0["bpm"]
        plans = {t0: (d0["bpm"], {"add": [{"ms": d0["grid_ms"] + 8 * bar, "name": "Gate", "type": "loop", "len_ms": 4 * bar},
                                          {"ms": d0["grid_ms"] + 24 * bar, "name": "In", "type": "cue", "len_ms": 0}],
                                  "move": [{"from_ms": 1.0, "to_ms": 2.0, "hotcue": 7, "name": ""}],
                                  "remove": [{"ms": r["ms"], "hotcue": r["hotcue"], "type": r["type"], "name": r["name"] or ""}]}),
                 t1: (d1["bpm"], {"add": [{"ms": d1["grid_ms"] + 2 * 60000 / d1["bpm"], "name": "Up", "type": "cue", "len_ms": 0}],
                                  "move": [{"from_ms": c["ms"], "to_ms": c["ms"] + 4 * 60000 / d1["bpm"], "hotcue": c["hotcue"], "name": ""}],
                                  "renumber": True}),
                 t2: (d2["bpm"] + 1, {"add": [{"ms": d2["grid_ms"], "name": "Old", "type": "cue", "len_ms": 0}]})}
        con = sqlite3.connect(home / "collection.db")
        con.execute("CREATE TABLE IF NOT EXISTS cue_plan (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)")
        for p, (bpm, pl) in plans.items():
            con.execute("INSERT OR REPLACE INTO cue_plan VALUES (?,?,?,'2026-01-01 10:00')",
                        (p, cues._grid_key(bpm, h[p]["grid_ms"]), json.dumps(cues.clean_plan(pl))))
        con.execute("CREATE TABLE IF NOT EXISTS saved_sample (file TEXT PRIMARY KEY, src_name TEXT, start REAL, len REAL)")
        cols = {x[1] for x in con.execute("PRAGMA table_info(saved_sample)")}
        if "smooth" not in cols:
            con.execute("ALTER TABLE saved_sample ADD COLUMN smooth INTEGER DEFAULT 0")
        if "format" not in cols:
            con.execute("ALTER TABLE saved_sample ADD COLUMN format INTEGER DEFAULT 1")
        smp = home / "user" / "Music" / "Traktor Samples" / "Loops A"
        smp.mkdir(parents=True)
        name = Path(t0).name

        def tone(out, comment=None):
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=0.2", "-fflags", "+bitexact",
                            *(["-metadata", f"comment={comment}"] if comment else []), str(out)], check=True)
        tone(smp / "Kept.wav")
        tone(smp / "A from bar 9.wav", f"Loop from {name} at 12.5 s, 7.5 s, 20 ms crossfade, edge fades, Traktor time")
        tone(smp / "B from bar 3.wav", f"Loop from {name} at 1.25 s, 2 s, edge fades")
        tone(smp / "C from bar 1.wav")
        con.executemany("INSERT OR REPLACE INTO saved_sample VALUES (?,?,?,?,?,?)",
                        [(str(smp / "Kept.wav"), name, 4.0, 2.0, 0, 3), ("/nowhere/gone from bar 2.wav", name, 1.0, 2.0, 1, 3),
                         (str(smp / "Kept.wav") + ".old", name, 3.0, 2.0, None, 1)])
        con.commit()
        lx = home / "user" / "Library" / "Application Support" / "lexicon"
        lx.mkdir(parents=True)
        files = [str(f) for f in traktor.collection_tracks(str(home / "collection.nml"), python=True)[1]]
        rows = [("/Volumes/Macintosh HD" + f if k % 7 == 1 else f,) for k, f in enumerate(files) if k % 4]
        lc = sqlite3.connect(lx / "main.db")
        lc.execute("CREATE TABLE Track (id INTEGER PRIMARY KEY, location TEXT)")
        lc.executemany("INSERT INTO Track (location) VALUES (?)", rows + [(None,)])
        lc.commit()
        return
    if a == "!colown":  # your colour model
        shutil.copy2(DATA / "my_colors.json", home)
        return
    if a == "!colguess":  # 12 colours the app guessed that Traktor still has, one changed since, one for a path gone
        from dj_track_analyzer import colors

        _p, tc, _n = colors.read_traktor_colors(str(home / "collection.nml"))
        ps = sorted(tc)[:13]
        con = sqlite3.connect(home / "collection.db")
        con.execute("CREATE TABLE IF NOT EXISTS color_guess (path TEXT PRIMARY KEY, color INTEGER, at TEXT)")
        con.executemany("INSERT OR REPLACE INTO color_guess VALUES (?, ?, 'T')",
                        [(p, tc[p]) for p in ps[:12]] + [(ps[12], tc[ps[12]] % 7 + 1), ("/nowhere/gone.mp3", 3)])
        con.commit()
        return
    if a == "!colplan":  # marks from the page: two approved, one kept, one for a track the review doesn't list
        d = [x["path"] for x in json.loads((DATA / "my_colors.json").read_text())["bundle"]["disagreements"]]
        con = sqlite3.connect(home / "collection.db")
        con.execute("CREATE TABLE IF NOT EXISTS colour_plan (path TEXT PRIMARY KEY, action TEXT, at TEXT)")
        con.executemany("INSERT OR REPLACE INTO colour_plan VALUES (?, ?, 'T')",
                        [(d[-1], "approve"), (d[-2], "approve"), (d[-3], "keep"), ("/nowhere/gone.mp3", "approve")])
        con.commit()
        return
    if a == "!colviews":  # the 145 and 165 BPM views with their caches
        for v in ("at-145", "at-165"):
            (home / v).mkdir(exist_ok=True)
            for f in ("collection.db", "cache.db"):
                shutil.copy2(DATA / v / f, home / v)
        return
    if a == "!view145":  # the 145 BPM tempo view's database
        (home / "at-145").mkdir(exist_ok=True)
        shutil.copy2(DATA / "at-145/collection.db", home / "at-145")
        return
    if a == "!fewcache":
        con = sqlite3.connect(home / "cache.db")
        con.execute("DELETE FROM emb WHERE rowid NOT IN (SELECT rowid FROM emb LIMIT 10)")
        con.commit()
        return
    common = os.path.commonpath(tracks) if tracks else ""
    if a == "!tempo":
        (home / "tempo-loaded.json").write_text(json.dumps({"bpm": 145, "app": "traktor",
                                                            "collection": str(home / "collection.nml")}))
    elif a == "!notempo":
        (home / "tempo-loaded.json").unlink()
    elif a == "!hypecomment":  # a Hype in the third copy's Comment (as hype --traktor puts it)
        from dj_track_analyzer import traktor

        nml = home / "collection.nml"
        c = str(home / "lib") + tracks[2][len(common):]

        def fix(m: re.Match) -> str:
            e = m.group(0)
            loc = re.search(r"<LOCATION\b[^>]*>", e)
            if loc and c in traktor.location_paths(traktor.attrs(loc.group(0))):
                e = traktor._set_info_attr(e, "COMMENT", "Nice one · Hype 04", python=True)[0]
            return e

        nml.write_text(re.sub(r"<ENTRY\b.*?</ENTRY>", fix, nml.read_text(encoding="utf-8"), flags=re.S), encoding="utf-8")
    elif a == "!tagwrite":
        (home / "Traktor Settings.tsi").write_text('<x><Entry Name="FileAccess.TagsSerialization" Type="1" Value="1"></Entry></x>')
    elif a == "!clock":  # Traktor's clock in its settings
        (home / "Traktor Settings.tsi").write_text('<x><Entry Name="Status.Master Tempo" Type="2" Value="126.000000"></Entry></x>')
    elif a == "!notagwrite":
        (home / "Traktor Settings.tsi").unlink()
    elif a == "!nonml":
        (home / "collection.nml").rename(home / "away.nml")
    elif a == "!nml":
        (home / "away.nml").rename(home / "collection.nml")
    elif a == "!tvmoved":  # (stage 15-4d) the collection holding the loaded view moved to another folder
        (home / "moved").mkdir()
        (home / "collection.nml").rename(home / "moved" / "collection.nml")
    elif a == "!tvchosen":  # ... and chosen there on the Setup tab
        st = json.loads((home / "settings.json").read_text())
        (home / "settings.json").write_text(json.dumps({**st, "traktor_collection": str(home / "moved" / "collection.nml")}))
    elif a == "!rules":  # a user dj_genres.json: one rule's tempo moved, one rule gone
        d = json.loads((ROOT / "resources/dj_genres.json").read_text(encoding="utf-8"))
        rules = d["genres"]
        names = list(rules)
        for n in names[:6]:
            rules[n]["bpm"] = [60, 90]
        del rules[names[6]]
        (home / "dj_genres.json").write_text(json.dumps(d), encoding="utf-8")
    elif a == "!norules":
        (home / "dj_genres.json").unlink()
    elif a in ("!model", "!few"):  # a trained own-genre model (ml.save's JSON) on the copies' embeddings
        import numpy as np
        from sklearn.linear_model import LogisticRegression
        from dj_track_analyzer import analysis, ml

        rng = np.random.default_rng(3)
        cache = sqlite3.connect(home / "cache.db")
        E = [np.frombuffer(e, np.float32) for (e,) in cache.execute("SELECT embedding FROM emb ORDER BY path")][:8]
        X = np.vstack([e + rng.normal(0, 0.01, e.shape) for e in E for _ in range(8)])
        y = [("Peak", "Deep", analysis.OTHER_GENRE)[i % 3] for i in range(len(E)) for _ in range(8)]
        clf = LogisticRegression(max_iter=500).fit(X, y)
        counts = {"Peak": 20, "Deep": 5 if a == "!few" else 20}
        ml.save(home / "my_genres.json", {"model": clf, "counts": counts})
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "my_genres_mode": "both"}))
    elif a == "!mine":
        st = json.loads((home / "settings.json").read_text())
        (home / "settings.json").write_text(json.dumps({**st, "my_genres_mode": "mine"}))
    elif a == "!nomodel":
        (home / "my_genres.json").unlink()
    elif a == "!oldcols":  # collection.db as before the genre switch: the trained genres in my_genre, no trained_genre
        con = sqlite3.connect(home / "collection.db")
        con.execute("UPDATE tracks SET my_genre=trained_genre, my_genre_confidence=trained_genre_confidence "
                    "WHERE trained_genre IS NOT NULL")
        for c in ("trained_genre", "trained_genre_confidence", "nearest_genre", "nearest_genre_confidence"):
            con.execute(f"ALTER TABLE tracks DROP COLUMN {c}")
        con.commit()
    elif a in ("!jmodel", "!tagmodel"):  # a 1.x own-genre model (.joblib, sklearn's objects); a genre named __tuple__
        import joblib
        import numpy as np
        from sklearn.linear_model import LogisticRegression
        from sklearn.pipeline import make_pipeline
        from sklearn.preprocessing import StandardScaler
        from dj_track_analyzer import analysis, ml

        rng = np.random.default_rng(4)
        cache = sqlite3.connect(home / "cache.db")
        E = [np.frombuffer(e, np.float32) for (e,) in cache.execute("SELECT embedding FROM emb ORDER BY path")][:8]
        X = np.vstack([e + rng.normal(0, 0.01, e.shape) for e in E for _ in range(8)])
        first = "__tuple__" if a == "!tagmodel" else "Peak"
        y = np.array([(first, "Deep", analysis.OTHER_GENRE)[i % 3] for i in range(len(E)) for _ in range(8)]).astype(str)
        clf = make_pipeline(StandardScaler(), LogisticRegression(max_iter=500, C=0.5)).fit(X, y)
        counts = {first: 20, "Deep": 20}
        b = {"model": clf, "counts": counts, "trained_at": "2026-10-01 10:00", "source": None,
             "source_kind": {"kind": "traktor_genre"}, "report": {"genres": counts, "tracks_used": 40}, "examples": []}
        (home / "my_genres.json").unlink(missing_ok=True)
        (home / "my_genres.joblib").unlink(missing_ok=True)
        if a == "!jmodel":
            joblib.dump(b, home / "my_genres.joblib")
        else:
            ml.save(home / "my_genres.json", {**b, "model": ml.from_spec(ml.spec(clf), clf.classes_)})
        st = json.loads((home / "settings.json").read_text()) if (home / "settings.json").exists() else {}
        (home / "settings.json").write_text(json.dumps({**st, "my_genres_mode": "both"}))
    elif a == "!gone":
        Path(str(home / "lib") + tracks[5][len(common):]).unlink()
    elif a == "!nocnn":  # half the tracks without a CNN key (as scanned before it came in)
        con = sqlite3.connect(home / "collection.db")
        con.execute("UPDATE tracks SET cnn_key=NULL, cnn_camelot=NULL, cnn_confidence=NULL WHERE rowid % 2 = 0")
        con.commit()
    elif a == "!broken":  # junk, a 1 s sound (too short for the CNN), a folder, a file gone; all keyless
        import wave

        lib = lambda i: Path(str(home / "lib") + tracks[i][len(common):])
        lib(0).write_bytes(b"not audio at all" * 64)
        with wave.open(str(lib(1)), "wb") as w:  # WAV data under the track's own name: FFmpeg reads the content
            w.setnchannels(1), w.setsampwidth(2), w.setframerate(44100)
            w.writeframes(bytes(range(256)) * 344)
        lib(2).unlink()
        lib(2).mkdir()
        lib(3).unlink()
        con = sqlite3.connect(home / "collection.db")
        con.execute("UPDATE tracks SET cnn_key=NULL, cnn_camelot=NULL, cnn_confidence=NULL WHERE path IN (?, ?, ?, ?)",
                    [str(lib(i)) for i in range(4)])
        con.commit()
    elif a == "!retitle":  # a name written by `names` changed since
        f = mutagen.File(str(home / "lib") + tracks[1][len(common):], easy=True)
        old = _key(f.filename)
        f["title"], f["artist"] = "Changed since", "Someone else"
        f.save()
        con = sqlite3.connect(home / "cache.db")
        for t in ("emb", "deep"):
            con.execute(f"UPDATE OR REPLACE {t} SET k=? WHERE k=?", (_key(f.filename), old))
        con.commit()


def _rb_live(c) -> list[tuple]:
    """master.db's tracks not deleted, in row order: (ID, FolderPath, AnalysisDataPath)."""
    return c.execute("SELECT ID, FolderPath, AnalysisDataPath FROM djmdContent WHERE rb_local_deleted = 0 "
                     "AND FolderPath IS NOT NULL AND FolderPath != '' ORDER BY rowid").fetchall()


def _rb_action(a: str, home: Path) -> None:
    import check_rekordbox
    from dj_track_analyzer import cues, rekordbox

    db = home / "rb" / "master.db"
    if a == "!rbaway":  # the master.db chosen on the Setup tab gone; then back
        (home / "rb").rename(home / "rb-away")
        return
    if a == "!rbreturn":
        (home / "rb-away").rename(home / "rb")
        return
    c = check_rekordbox.connect(db)
    live = _rb_live(c)
    if a == "!rbmoved":  # a track whose file moved (its folder gone) and that the analyzer knows: relinked
        known = {r[0] for r in sqlite3.connect(home / "collection.db").execute("SELECT path FROM tracks WHERE error IS NULL")}
        i, p, _ = next(x for x in live if rekordbox.norm_path(x[1]) in known and Path(x[1]).is_file())
        c.execute("UPDATE djmdContent SET FolderPath = ? WHERE ID = ?", ("/gone/moved/" + Path(p).name, i))
    elif a == "!rbdrop5":  # 5 tracks Rekordbox doesn't have (the copy adds them back)
        for k in (3, 40, 41, 120, 200):
            c.execute("DELETE FROM djmdContent WHERE ID = ?", (live[k][0],))
    elif a == "!rbsets":  # (stage 15-4d) Rekordbox's History: 3 sessions of 10 known tracks (a repeat, a gone track), and a short one
        known = {r[0] for r in sqlite3.connect(home / "collection.db").execute(
            "SELECT path FROM tracks WHERE type='track' AND error IS NULL AND hype IS NOT NULL AND color_position IS NOT NULL")}
        ids = [i for i, p, _ in live if rekordbox.norm_path(p) in known]
        now = "2026-10-01 10:00:00.000 +00:00"
        c.execute("DELETE FROM djmdHistory")
        c.execute("DELETE FROM djmdSongHistory")
        for h, plays in enumerate((ids[0:10], ids[5:15] + ["no-such-track"], [ids[20]] * 2 + ids[21:30], ids[30:34])):
            c.execute("INSERT INTO djmdHistory (ID, Seq, Name, Attribute, ParentID, DateCreated, created_at, updated_at) "
                      "VALUES (?, 1, ?, 0, 'root', ?, ?, ?)", (f"g{h}", f"HISTORY 2026-10-1{h}", f"2026-10-1{h} 20:00:00", now, now))
            for j, cid in enumerate(plays):
                c.execute("INSERT INTO djmdSongHistory (ID, HistoryID, ContentID, TrackNo, created_at, updated_at) "
                          "VALUES (?, ?, ?, ?, ?, ?)", (f"g{h}-{j}", f"g{h}", cid, j + 1, f"2026-10-1{h} 2{j // 6}:{j % 6}0:00.000 +00:00", now))
    elif a == "!rbuncolour":  # 10 tracks without a colour (the predictions or Traktor's fill them)
        for i, _, _ in live[:10]:
            c.execute("UPDATE djmdContent SET ColorID = NULL WHERE ID = ?", (i,))
    elif a == "!rbkept":  # 3 tracks' colour and comment changed in Rekordbox while the view is loaded (kept on unload)
        for i, _, _ in live[:3]:
            c.execute("UPDATE djmdContent SET ColorID = '1', Commnt = 'mine' WHERE ID = ?", (i,))
    elif a == "!rbtouch":  # Rekordbox saved master.db since (its bytes change, the rows don't)
        c.execute("UPDATE djmdContent SET Commnt = Commnt WHERE ID = ?", (live[0][0],))
    elif a in ("!rbgridplan", "!rbcuewritten"):
        g = rekordbox.grids(str(db))
        ok = []
        for _, p, an in live:
            d = g.get(rekordbox.norm_path(p))
            if not d or d.get("nogrid") or not an or len({x["hotcue"] for x in d["all_cues"]} - {-1}) >= 6:
                continue
            dat = (db.parent / "share" / an.lstrip("/\\")).with_suffix(".DAT")
            b = rekordbox._anlz_beats(dat) if dat.is_file() else None
            if b and len({t for _, t, _ in b}) == 1:
                ok.append((rekordbox.norm_path(p), d))
        con = sqlite3.connect(home / "collection.db")
        for t in ("CREATE TABLE IF NOT EXISTS grid_plan (path TEXT PRIMARY KEY, bpm REAL, grid_ms REAL, shift_ms REAL, at TEXT)",
                  "CREATE TABLE IF NOT EXISTS cue_plan (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)",
                  "CREATE TABLE IF NOT EXISTS cue_written (path TEXT PRIMARY KEY, grid TEXT, plan TEXT, at TEXT)",
                  "CREATE TABLE IF NOT EXISTS cue_ignore (path TEXT, hotcue INTEGER, from_ms REAL, to_ms REAL, at TEXT)"):
            con.execute(t)
        if a == "!rbgridplan":  # two grid fixes (one on a grid changed since), a cue approval and an ignored fix on one
            (p0, d0), (p1, d1) = ok[0], ok[1]
            con.executemany("INSERT INTO grid_plan VALUES (?,?,?,?,'T')", [(p0, d0["bpm"], d0["grid_ms"], 12.5),
                                                                           (p1, d1["bpm"] + 1, d1["grid_ms"], -7.25)])
            plan = {"add": [{"ms": 1000, "name": "Gate", "type": "cue", "len_ms": 0.0}], "move": [], "remove": []}
            con.execute("INSERT INTO cue_plan VALUES (?,?,?,'T')", (p0, cues._grid_key(d0["bpm"], d0["grid_ms"]), json.dumps(plan)))
            con.execute("INSERT INTO cue_ignore VALUES (?, 0, 500.5, 600.25, 'T')", (p0,))
        else:  # an approval written before whose new cue was deleted in Rekordbox since (a sync puts it back)
            p, d = ok[2]
            plan = {"add": [{"ms": 2000.5, "name": "Back", "type": "cue", "len_ms": 0.0},
                            {"ms": 8000.25, "name": "Loop", "type": "loop", "len_ms": 1875.0}]}
            con.execute("INSERT OR REPLACE INTO cue_written VALUES (?,?,?,'T')", (p, cues._grid_key(d["bpm"], d["grid_ms"]), json.dumps(plan)))
        con.commit()
    c.commit()
    c.close()


def _rb_tables(f: Path, home: Path) -> str:
    """A master.db's tables (each side's bytes differ: SQLCipher's IVs), the copy's folders read as HOME."""
    import check_rekordbox

    h, hr = str(home), str(home.resolve())
    c = check_rekordbox.connect(f)
    out = []
    for (n,) in c.execute("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name"):
        rows = [tuple((type(v).__name__, v.replace(hr, "HOME").replace(h, "HOME") if isinstance(v, str) else v) for v in r)
                for r in c.execute(f'SELECT rowid, * FROM "{n}" ORDER BY rowid')]
        out.append(f"{n} {len(rows)} {hashlib.sha1(repr(rows).encode()).hexdigest()}")
    c.close()
    return "\n".join(out)


def _argv(argv: list[str], home: Path, subs: dict[str, str]) -> list[str]:
    out = []
    for a in argv:
        for k, v in subs.items():
            a = a.replace(k, v)
        out.append(a.replace("@lib", str(home / "lib")).replace("@", str(home)))
    return out


STAMP = re.compile(r"\d{8}-\d{6}(-\d+)?")
PLANNED = re.compile(r"(Planned \d+ tracks from \d+ in) [\d.]+ s")  # set's planning time
SETNAME = re.compile(r"Set \d{4}-\d\d-\d\d \d\d\.\d\d")  # set's default playlist name (the minute)


def _pgrep(tmp: Path) -> Path:
    # written once and swapped in whole: rewriting it in place for every command left it empty for a moment, and a
    # group running beside (NATIVE_JOBS) then ran an empty script, exit 0, "Traktor/Rekordbox is running" (15-4f's flakes)
    d = tmp / "bin"
    f = d / "pgrep"
    if not f.exists():
        d.mkdir(exist_ok=True)
        t = d / f"pgrep.{threading.get_ident()}"
        t.write_text("#!/bin/sh\nexit ${PGREP:-1}\n")
        t.chmod(0o755)
        os.replace(t, f)
    return d


def _streamed(cmd: list[str], env: dict) -> subprocess.CompletedProcess:
    """subprocess.run(cmd, capture_output=True, text=True), the command's stderr lines also shown as they come (with
    the side's name), so `tail -f` of the gate's log follows every step. The captured text is run()'s to the byte:
    the same decoding and universal newlines."""
    import io

    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env, cwd=ROOT)
    who = getattr(_WHO, "name", "gate")
    got = {"out": [], "err": []}

    def read(pipe, key: str, show: bool) -> None:
        for line in io.TextIOWrapper(pipe):
            got[key].append(line)
            if show and line.strip():
                _live(f"    {who} | {line.rstrip()[:200]}")

    ts = [threading.Thread(target=read, args=(p.stdout, "out", False)), threading.Thread(target=read, args=(p.stderr, "err", True))]
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    return subprocess.CompletedProcess(cmd, p.wait(), "".join(got["out"]), "".join(got["err"]))


def _run(binary: Path, argv: list[str], home: Path, rust: bool, extra: dict | None = None) -> dict:
    env = {k: v for k, v in os.environ.items() if k not in ("DJTA_PARSE_ONLY", "DJTA_NATIVE", "TRACK_ANALYZER_TRAKTOR_CLOSED")}
    extra = dict(extra or {})
    tty = extra.pop("TTY", None)  # (stage 15-4d) stdin a terminal with this typed ahead (the check_closed question)
    env.update(COLUMNS="80", TRACK_ANALYZER_HOME=str(home), PATH=f"{_pgrep(home.parent)}:{extra.pop('PATH', env['PATH'])}", **extra)
    if rust:
        env["TRACK_ANALYZER_PYTHON"] = NO_PYTHON
    else:
        env["DJTA_NATIVE"] = "0"  # the same binary hands every command to the Python app
    if tty is None:
        r = _streamed([str(binary), *argv], env)
    else:
        import pty

        master, slave = pty.openpty()
        os.write(master, tty.encode())
        try:
            r = subprocess.run([str(binary), *argv], stdin=slave, capture_output=True, text=True, env=env, cwd=ROOT)
        finally:
            os.close(slave)
            os.close(master)
    norm = lambda s: SETNAME.sub("Set DATE", PLANNED.sub(r"\1 T s", STAMP.sub("STAMP", s.replace(str(home), "HOME"))))
    return {"out": norm(r.stdout), "err": norm(r.stderr), "code": r.returncode}


def _tables(home: Path) -> dict[str, list]:
    """collection.db's tables with the copy's folder and the times a run stamps normalised."""
    con = sqlite3.connect(home / "collection.db")
    out = {}
    for (t,) in con.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name"):
        cols = [r[1] for r in con.execute(f"PRAGMA table_info({t})")]
        rows = []
        for r in con.execute(f"SELECT * FROM {t}"):
            row = []
            for c, v in zip(cols, r):
                if isinstance(v, str):
                    v = v.replace(str(home), "HOME")
                if c in ("mtime", "at", "saved_at", "when", "time", "scanned_at") or (t == "feedback" and c == cols[0]):
                    v = "T" if v is not None else None
                row.append(v)
            rows.append(tuple(row))
        out[t] = sorted(rows, key=repr)
    return out


def _cache_follows(home: Path) -> tuple[int, int]:
    """Files under lib/ whose current key has its cache rows."""
    if not (home / "lib").exists():
        return 0, 0
    con = sqlite3.connect(home / "cache.db")
    ks = {r[0] for r in con.execute("SELECT k FROM emb")}
    files = [str(p) for p in (home / "lib").rglob("*") if p.is_file()]
    return sum(_key(f) in ks for f in files), len(files)


def _norm_file(f: Path, home: Path) -> bytes:
    b = f.read_bytes().replace(str(home.resolve()).encode(), b"HOME").replace(str(home).encode(), b"HOME")
    b = b.replace("".join("/:" + p for p in home.parts[1:]).encode(), b"HOME")
    if f.suffix == ".mp4" and len(b) > 100:  # a clip ffmpeg made: its streams (hardware encoders needn't repeat bytes)
        r = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type,codec_name,width,height,nb_frames,"
                            "sample_rate,channels:format=duration", "-of", "compact", str(f)], capture_output=True)
        return r.stdout + r.stderr
    if f.parent.name == "lexicon-backups":  # a copy of Lexicon's main.db: its rows (each SQLite stamps its own version)
        return "\n".join(sqlite3.connect(f).iterdump()).encode()
    if f.name.endswith("written-sha1"):  # Traktor's <backup>.written-sha1, Rekordbox's <backup>/written-sha1
        return b"sha1"
    if f.parent.name == "out" and f.suffix == ".json":  # analyze --out: the clock
        b = re.sub(rb'"analysis_seconds": [\d.]+', b'"analysis_seconds": S', b)
        b = re.sub(rb'"analysed_at": "[^"]*"', b'"analysed_at": "T"', b)
    if f.suffix == ".csv":  # scan's export: scanned_at is the clock
        b = re.sub(rb"\d{4}-\d\d-\d\d[T ]\d\d:\d\d(:\d\d(\.\d+)?)?([+-]\d\d:\d\d|Z)?", b"T", b)
    if f.suffix == ".nml" or ".nml." in f.name:
        b = re.sub(rb'MODIFIED_(DATE|TIME)="[^"]*"', rb'MODIFIED_\1="T"', b)
    return b


LEFT = re.compile(r"^\[\d+/(\d+)  ~[\d:]+ left\]", re.M)  # keys' progress: the count and time left


def _unordered(res: dict, argv: list[str]) -> dict:
    """keys: the time left and minutes masked; with workers finishing in any order, the progress lines as a set."""
    one = "--workers" in argv and argv[argv.index("--workers") + 1] == "1"
    err = LEFT.sub(lambda m: m.group(0) if one else f"[n/{m.group(1)}  ~T left]", res["err"])
    err = re.sub(r"~[\d:]+ left\]", "~T left]", err)
    if not one:
        err = "\n".join(sorted(err.split("\n")))
    return {**res, "err": err, "out": re.sub(r'"minutes": [\d.]+', '"minutes": M', res["out"])}


def _cue_unordered(res: dict, argv: list[str]) -> dict:
    one = "--workers" in argv and argv[argv.index("--workers") + 1] == "1"
    err = re.sub(r"\[\d+/(\d+)  ~[\d:]+ left\]", (lambda m: m.group(0)[:m.group(0).index("~")] + "~T left]") if one else r"[n/\1  ~T left]", res["err"])
    if not one:
        err = "\n".join(sorted(err.split("\n")))
    return {**res, "err": err, "out": re.sub(r'"minutes": [\d.]+', '"minutes": M', res["out"])}


GATE_CACHE = ROOT / "target" / "gate-cache"  # the Python side's answers, reused while nothing it depends on changed
# Stage 15-8, the real-data goldens (gitignored): NATIVE_GOLDEN_SAVE=1 keeps every Python side's answers there, with a
# frozen copy of the Python app (the groups' setup imports it) and each input's size and mtime; NATIVE_GOLDEN=1 then
# compares the Rust side with them, no Python app run, after naming the inputs that changed since (an answer only
# holds while its inputs are the same: the real data/, Traktor's folder, master.db and the tracks).
GOLDEN_LOCAL = ROOT / "goldens-local"
REPLAY = bool(os.environ.get("NATIVE_GOLDEN"))
if REPLAY and (GOLDEN_LOCAL / "app/src").is_dir():
    sys.path.insert(0, str(GOLDEN_LOCAL / "app/src"))


def _golden_py(name: str, compute):
    """A Python side's answers: from the goldens with NATIVE_GOLDEN=1, else computed (and kept with NATIVE_GOLDEN_SAVE=1)."""
    import pickle
    import zlib

    f = GOLDEN_LOCAL / "answers" / f"{name}.pkl.z"
    if REPLAY:
        if not f.exists():
            raise SystemExit(f"native: no saved Python answers for {name} in {f.parent} (NATIVE_GOLDEN_SAVE=1 makes them)")
        return _hints_now(pickle.loads(zlib.decompress(f.read_bytes())))
    v = compute()
    if os.environ.get("NATIVE_GOLDEN_SAVE"):
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_bytes(zlib.compress(pickle.dumps(v), 1))
    return v


# Stage 15-9, step 10: the hints say `dj-track-analyzer …` since uv went; the answers saved before say `uv run …`
_HINTS = [("uv run dj-track-analyzer", "dj-track-analyzer"), ("uv run server.py styles", "dj-track-analyzer styles")]


def _hints_now(v):
    """A saved answer with its hints worded as the binary words them now (strings and bytes, in any container)."""
    if isinstance(v, str):
        for old, new in _HINTS:
            v = v.replace(old, new)
        return v
    if isinstance(v, bytes):
        for old, new in _HINTS:
            v = v.replace(old.encode(), new.encode())
        return v
    if isinstance(v, dict):
        return type(v)((_hints_now(k), _hints_now(x)) for k, x in v.items()) if type(v) is dict else v
    if type(v) in (list, tuple):
        return type(v)(_hints_now(x) for x in v)
    return v


def _input_stats() -> dict[str, list | None]:
    """What _inputs_hash stats, as {path: [size, mtime_ns] or None}: data/, Traktor's folder, master.db, every track."""
    out: dict[str, list | None] = {}
    def stat(p: Path) -> None:
        try:
            st = p.stat()
            out[str(p)] = [st.st_size, st.st_mtime_ns]
        except OSError:
            out[str(p)] = None
    for d in (DATA, NML.parent):
        for p in sorted(d.rglob("*")):
            stat(p)
    stat(Path.home() / "Library/Pioneer/rekordbox/master.db")
    for (p,) in sqlite3.connect(DATA / "collection.db").execute("SELECT path FROM tracks ORDER BY path"):
        stat(Path(p))
    return out


def _golden_save(stats: dict) -> None:
    """The manifest (inputs' stats, commit, time) and the frozen Python app, beside the answers."""
    GOLDEN_LOCAL.mkdir(exist_ok=True)
    app = GOLDEN_LOCAL / "app"
    shutil.rmtree(app, ignore_errors=True)
    shutil.copytree(ROOT / "src", app / "src", ignore=shutil.ignore_patterns("__pycache__"))
    for f in ("pyproject.toml", "uv.lock"):
        shutil.copy2(ROOT / f, app / f)
    commit = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
    (GOLDEN_LOCAL / "manifest.json").write_text(json.dumps(
        {"made": time.strftime("%Y-%m-%d %H:%M:%S"), "commit": commit, "inputs": stats}, indent=0), encoding="utf-8")
    print(f"native: goldens kept in {GOLDEN_LOCAL} ({len(list((GOLDEN_LOCAL / 'answers').glob('*.pkl.z')))} answer files, "
          f"{len(stats)} inputs' stats)", flush=True)


def _golden_stale() -> None:
    """NATIVE_GOLDEN=1: the inputs that changed since the goldens were made, named before the replay."""
    m = json.loads((GOLDEN_LOCAL / "manifest.json").read_text(encoding="utf-8"))
    then, now = m["inputs"], _input_stats()
    changed = sorted(p for p in then.keys() | now.keys() if then.get(p, "new") != now.get(p, "gone"))
    print(f"native: replaying the goldens of {m['made']} (commit {m['commit'][:9]}): "
          + (f"{len(changed)} inputs changed since, so a difference may be the data's, e.g.:" if changed else "no input changed since"),
          flush=True)
    for p in changed[:12]:
        print(f"  {p}: {then.get(p, 'new')} -> {now.get(p, 'gone')}", flush=True)


def _inputs_hash() -> str:
    """What the Python side's answers depend on: its code (and the dsp module it loads), the binary's parsing and checks
    (they run before the hand-off), this file, and the inputs (data/, Traktor's folder, master.db, every scanned file)."""
    h = hashlib.sha256()
    code = sorted((ROOT / "src/dj_track_analyzer").rglob("*.py")) + sorted((ROOT / ".venv/lib").glob("python3*/site-packages/track_analyzer_dsp/*.so"))
    code += [ROOT / "crates/app/src" / f for f in ("main.rs", "argparse.rs", "spec.rs")] + [Path(__file__).resolve()]
    for f in code:
        h.update(str(f).encode() + hashlib.sha256(f.read_bytes()).digest())
    def stat(p: Path) -> None:
        try:
            s = p.stat()
            h.update(f"{p}\0{s.st_size}\0{s.st_mtime_ns}\n".encode())
        except OSError:
            h.update(f"{p}\0gone\n".encode())
    for d in (DATA, NML.parent):
        for p in sorted(d.rglob("*")):
            stat(p)
    stat(Path.home() / "Library/Pioneer/rekordbox/master.db")
    for (p,) in sqlite3.connect(DATA / "collection.db").execute("SELECT path FROM tracks ORDER BY path"):
        stat(Path(p))
    return h.hexdigest()


def _real_files() -> dict[str, tuple[int, int] | None]:
    """The real library's files (collection.db's paths) by size and mtime: no gate run may change them."""
    out: dict[str, tuple[int, int] | None] = {}
    for (p,) in sqlite3.connect(f"file:{DATA / 'collection.db'}?mode=ro", uri=True).execute("SELECT path FROM tracks"):
        try:
            s = os.stat(p)
            out[p] = (s.st_size, s.st_mtime_ns)
        except OSError:
            out[p] = None
    return out


def _norm_case(name: str, argv: list[str], x: dict, h: Path) -> dict:
    """One side's answer with what may differ run to run masked (time left, minutes, the order workers finish in)."""
    if name in ("keys", "scan", "tscan"):
        x = _unordered(x, argv)
    if name == "lexicon":  # _each's progress twice a second: only the last line of a run, its time left masked; the minute
        err = re.sub(r"^\[(\d+)/(\d+)  ~[\d:]+ left\] .*\n", lambda m: "" if m.group(1) != m.group(2) else m.group(0), x["err"], flags=re.M)
        err = re.sub(r"~[\d:]+ left\]", "~T left]", err)
        since = lambda t: re.sub(r"since \d{4}-\d\d-\d\d \d\d:\d\d", "since T", t)  # noqa: E731
        x = {**x, "err": since(err), "out": since(x["out"])}
    if name == "collection" and argv[:1] == ["hold"]:  # a hold's "since" is the minute it was set: a minute can pass between sides
        x = {**x, "out": re.sub(r'"since": "\d{4}-\d\d-\d\d \d\d:\d\d"', '"since": "T"', x["out"])}
    if name == "colors":  # review --kept's "kept since" is the clock when the case ran: a minute can pass between sides
        x = {**x, "out": re.sub(r'"kept_since": "[^"]*"', '"kept_since": "T"', x["out"])}
    if name == "mixsep":  # PyTorch fetching Demucs' checkpoint into the copy's HOME (Python's side only)
        x = {**x, "out": re.sub(r'^Downloading: "https://dl\.fbaipublicfiles\.com/[^\n]*\n', "", x["out"], flags=re.M),
             "err": "\n".join(ln for ln in x["err"].split("\n") if ln.strip() and "B/s]" not in ln
                              and not ln.startswith('Downloading: "https://dl.fbaipublicfiles.com/'))}  # and its progress bar
    if name == "clips" and "--save" in argv:  # the analysis describe saved into
        f = Path(str(h) + "v") / argv[2].split("/")[-1]
        x = {**x, "out": x["out"] + f.read_text(encoding="utf-8").replace(str(h), "HOME")}
    if name == "appcmds":  # curl's progress meter, Python's urllib tries (the binary has none), the check's clock
        err = "\n".join(ln for ln in x["err"].split("\n") if not re.match(r"^\s+% Total|^\s+Dload|^[\s\d.kMG:\-\r]+$", ln)
                        and "python download failed" not in ln)
        x = {**x, "err": err, "out": TIMES.sub("T", x["out"])}
    if name in ("analyze", "mix", "mixsep", "rbmix", "clips", "appcmds", "c15") and "Traceback (most recent call last):\n" in x["err"]:  # an uncaught error: its last line (the binary says only that)
        head, tb = x["err"].split("Traceback (most recent call last):\n", 1)
        lines = [ln for ln in tb.splitlines() if ln.strip()]
        k = max((i for i, ln in enumerate(lines) if re.match(r"[\w.]+(Error|Exception): ", ln)), default=len(lines) - 1)
        x = {**x, "err": head + "\n".join(lines[k:] if name == "clips" else lines[-1:]) + "\n"}  # a message of several lines
    if name in ("analyze", "mix", "mixsep", "rbmix"):  # the clock: how long it took, when, and each step's time
        o = re.sub(r'"analysis_seconds": [\d.]+', '"analysis_seconds": S', x["out"])
        o = re.sub(r'"analysed_at": "[^"]*"', '"analysed_at": "T"', o)
        x = {**x, "out": o, "err": re.sub(r"^\[ *[\d.]+s\]", "[t]", x["err"], flags=re.M)}
    if name in ("mix", "mixsep", "rbmix"):  # standalone's threads say "track i/n" and "change i/n" in the order they finish, with the
        # seconds each took: those runs as sets, the times masked
        lines, out_l, run = x["err"].split("\n"), [], []
        for ln in lines + [None]:
            if ln is not None and re.search(r"standalone pieces: (track|change) ", ln):
                run.append(re.sub(r"\(\d+ s\)$", "(T s)", re.sub(r"^\[t\] ", "", ln)))
                continue
            out_l += sorted(run)
            run = []
            if ln is not None:
                out_l.append(ln)
        x = {**x, "err": "\n".join(out_l)}
    if name in ("scan", "mix", "mixsep", "rbmix"):  # the summary's last scan is the clock
        x = {**x, "out": re.sub(r'"last_scan": "[^"]*"', '"last_scan": "T"', x["out"])}
    if name in ("scan", "mix", "mixsep", "rbmix", "coldeep"):  # this_run's minutes is the clock: 0.0 or 0.1 by who's quicker
        x = {**x, "out": re.sub(r'"minutes": [\d.]+', '"minutes": M', x["out"])}
    if name in ("colors", "colortrain"):  # review prints when the bundle was trained: a cached Python side trained earlier
        x = {**x, "out": re.sub(r'"trained_at": "[^"]*"', '"trained_at": "T"', x["out"])}
    if name in ("grids", "rbgrids", "colors", "colortrain", "colapply", "rbmix", "coldeep"):  # the time left
        x = {**x, "err": re.sub(r"~[\d:]+ left\]", "~T left]", x["err"])}
    if name in ("cues", "cuetrain"):  # the time left and minutes; with workers above 1, the progress lines as a set
        x = _cue_unordered(x, argv)
    if name == "gtrain" and argv[0] == "train":  # the bundle train saved, trained_at masked
        f = h / "my_genres.json"
        b = re.sub(r'"trained_at":"[^"]*"', '"trained_at":"T"', f.read_text().replace(str(h), "HOME")) if f.exists() else ""
        x = {**x, "out": x["out"] + b}
    saved = {("cuetrain", "cues"): "my_cues.json", ("colortrain", "colors"): "my_colors.json", ("coldeep", "colors"): "my_colors.json"}
    for (g, cmd), f in saved.items():  # the bundle a train saved, trained_at masked
        if name == g and argv[:2] == [cmd, "train"]:
            b = re.sub(r'"trained_at":"[^"]*"', '"trained_at":"T"', (h / f).read_text().replace(str(h), "HOME")) if (h / f).exists() else ""
            x = {**x, "out": x["out"] + b}
    return x


_WHO = threading.local()  # the side this thread runs, for the commands' streamed lines
_NOW: dict = {}  # what each running side is doing: {"<group> <side>": (what, since)}, for the heartbeat


def _live(msg: str) -> None:
    """A progress line on stderr at once, so `tail -f` of the gate's log shows what it's doing."""
    print(f"{time.strftime('%H:%M:%S')} {msg}", file=sys.stderr, flush=True)


def _heartbeat(stop) -> None:
    """Every 30 s, what each side still running has been on and for how long."""
    while not stop.wait(30):
        for who, (what, since) in sorted(_NOW.items()):
            s = int(time.time() - since)
            _live(f"  {who}: still on {what} ({s // 60}:{s % 60:02d})")


def _side(name: str, binary: Path, h: Path, cases: list, tracks, subs, nml, env, rust: bool) -> list:
    """One side's whole run in its own copy: the actions and commands in order, each answer normalised."""
    who = f"{name} {'rust' if rust else 'python'}"
    _WHO.name = who
    _NOW[who] = ("making its copy of data/", time.time())
    _home(h, tracks, nml)
    out: list = []
    try:
        upto = int(os.environ.get("NATIVE_UPTO") or len(cases))  # a smoke run: each group's first cases only
        for k, case in enumerate(cases[:upto]):
            what = case if isinstance(case, str) else " ".join((case[1] if isinstance(case, tuple) else case))
            _live(f"{who} {k + 1}/{upto}: {what}")
            _NOW[who] = (f"{k + 1}/{upto} {what}", time.time())
            _side_case(name, binary, h, case, k, tracks, subs, env, rust, out)
    finally:
        _NOW.pop(who, None)
    _live(f"{who}: done")
    return out


def _side_case(name: str, binary: Path, h: Path, case, k: int, tracks, subs, env, rust: bool, out: list) -> None:
    """One case of a side: an action, or a command and its normalised answer."""
    if isinstance(case, str):
        _action(case, h, tracks)
        out.append(None)
        return
    extra, argv = case if isinstance(case, tuple) else (None, case)
    # env values: "@" is the side's folder; a callable gets the case's number (the clock: a run moves on in time)
    e = {**{n: v(k) if callable(v) else v.replace("@", str(h)) for n, v in (env or {}).items()}, **(extra or {})}
    time.sleep(1 - time.time() % 1)  # each command in a second of its own: Traktor's stamps and the backups' names count seconds
    out.append(_norm_case(name, argv, _run(binary, _argv(argv, h, subs), h, rust, e), h))


def _state(name: str, h: Path, tracks) -> dict:
    """A side's copy after the group, normalised: every file, master.db's tables, the last-written notes, collection.db's
    tables, the cache tables the group writes, and the cache rows following the files."""
    files: dict[str, bytes] = {}
    def order(f: Path):  # a backup's real order: its stamp, then its "-n" (a plain sort puts X-2.restored before X.restored)
        m = STAMP.search(str(f))
        return (STAMP.sub("STAMP", str(f)), m.group(0).split("-")[:2], int((m.group(1) or "-1")[1:])) if m else (str(f),)
    for f in sorted((f for f in h.rglob("*") if f.is_file() and f.suffix not in (".db", ".json")
                     and ".cache/torch" not in f.as_posix()), key=order):  # PyTorch's own Demucs checkpoint
        k = STAMP.sub("STAMP", str(f.relative_to(h)))  # several backups with one name get #1, #2 in their real order
        n = sum(1 for x in files if x == k or x.startswith(k + "#"))
        files[f"{k}#{n}" if n else k] = _norm_file(f, h)
    if name == "appcmds":  # git's own files (its index and logs hold times): its log and status below instead
        for k in [k for k in files if "/.git/" in "/" + k or k.startswith("origin.git/")]:
            del files[k]
    notes = ("names-written.json", "sync-last.json", "grids-last-written.json", "copy-last.json")
    st = {"files": files, "dbs": {STAMP.sub("STAMP", str(f.relative_to(h))): _rb_tables(f, h) for f in sorted(h.rglob("master.db"))},
          "notes": {j: STAMP.sub("STAMP", re.sub(r'"at": "[^"]*"', '"at": "T"', (h / j).read_text().replace(str(h), "HOME")))
                    for j in notes if (h / j).exists()},
          "tables": _tables(h), "cache": {}, "follows": _cache_follows(h) if tracks else None}
    hn = lambda v: v.replace(str(h), "HOME") if isinstance(v, str) else v  # noqa: E731
    if name in ("cues", "cuetrain"):  # cache.db's bars and waveforms, bit for bit (paths normalised)
        c = sqlite3.connect(h / "cache.db")
        st["cache"]["bars"] = sorted((hn(p), g, d, s, f) for p, g, d, s, f in c.execute("SELECT path, grid, duration, starts, feats FROM bars") if str(h) in p)
        st["cache"]["wave"] = sorted((hn(p), d, w) for p, d, w in c.execute("SELECT path, duration, data FROM wave") if str(h) in p)
    if name in ("scan", "coldeep"):  # cache.db's analysis rows for the copies, bit for bit (their keys left out: file times)
        c = sqlite3.connect(h / "cache.db")
        for tb in ("emb", "deep"):
            cols = [r[1] for r in c.execute(f"PRAGMA table_info({tb})") if r[1] != "k"]
            st["cache"][tb] = sorted((tuple(hn(v) for v in r) for r in c.execute(f"SELECT {', '.join(cols)} FROM {tb}")
                                      if str(h) in r[cols.index("path")]), key=repr)
    if name == "tscan":  # the views' databases (times masked) and their caches' analysis rows, bit for bit
        for v in sorted(h.glob("at-*")):
            if (v / "collection.db").exists():
                c = sqlite3.connect(v / "collection.db")
                cols = [r[1] for r in c.execute("PRAGMA table_info(tracks)")]
                st["cache"][v.name] = sorted((tuple("T" if k in ("mtime", "scanned_at") and x is not None else hn(x) for k, x in zip(cols, r))
                                              for r in c.execute("SELECT * FROM tracks")), key=repr)
            if (v / "cache.db").exists():
                c = sqlite3.connect(v / "cache.db")
                for tb in ("emb", "deep"):
                    cols = [r[1] for r in c.execute(f"PRAGMA table_info({tb})") if r[1] != "k"]
                    st["cache"][f"{v.name} {tb}"] = sorted((tuple(hn(x) for x in r) for r in c.execute(f"SELECT {', '.join(cols)} FROM {tb}")), key=repr)
    if name == "lexicon":  # what tempo load wrote down: Traktor's and Lexicon's states (the minute masked)
        for j in ("tempo-loaded.json", "tempo-loaded-lexicon.json"):
            f = h / j
            st["cache"][j] = re.sub(r'"loaded_at": "[^"]*"', '"loaded_at": "T"', f.read_text().replace(str(h), "HOME")) if f.exists() else None
    if name == "gtrain":  # the examples' cache rows (decoded ones bit for bit), the views' genre columns
        c = sqlite3.connect(h / "cache.db")
        cols = [r[1] for r in c.execute("PRAGMA table_info(emb)") if r[1] != "k"]
        st["cache"]["emb"] = sorted((tuple(hn(v) for v in r) for r in c.execute(f"SELECT {', '.join(cols)} FROM emb")
                                     if str(h) in r[cols.index("path")]), key=repr)
        for v in sorted(h.glob("at-*/collection.db")):
            st["cache"][v.parent.name] = sorted(sqlite3.connect(v).execute(
                "SELECT path, trained_genre, trained_genre_confidence, nearest_genre, nearest_genre_confidence, my_genre, "
                "my_genre_confidence FROM tracks"), key=repr)
    if name == "appcmds":  # the updates' records ("at" masked), every file's mode, the clone's commits and status
        st["cache"]["records"] = sorted((STAMP.sub("STAMP", str(f.relative_to(h))), re.sub(r'"at": "[^"]*"', '"at": "T"', f.read_text()))
                                        for f in (h / "app-backups").glob("*/update.json"))
        st["cache"]["modes"] = sorted((STAMP.sub("STAMP", str(f.relative_to(h))), oct(f.stat().st_mode & 0o7777)) for f in h.rglob("*")
                                      if f.is_file() and "/.git/" not in "/" + str(f.relative_to(h)) and not str(f.relative_to(h)).startswith("origin.git/"))
        if (h / ".git").exists():
            st["cache"]["git"] = [_git(h, "log", "--format=%H %s", "main"), _git(h, "status", "--porcelain", "--untracked-files=no"),
                                  _git(h, "rev-parse", "--abbrev-ref", "HEAD")]
    if name in ("grids", "rbgrids"):  # cache.db's grid readings and probed offsets (paths normalised)
        c = sqlite3.connect(h / "cache.db")
        st["cache"]["gridcheck"] = sorted((hn(p), d, hn(x)) for _k, p, d, x in c.execute("SELECT * FROM gridcheck"))
        st["cache"]["audio_offset"] = sorted((hn(p), o) for p, o in c.execute("SELECT path, offset FROM audio_offset"))
    return st


def _python_side(name, binary, py, cases, tracks, subs, nml, env, key: str) -> tuple[list, dict, bool]:
    """The Python side's answers and copy: from the gate cache when nothing it depends on changed (NATIVE_FRESH=1 skips it)."""
    import pickle
    import zlib

    f = GATE_CACHE / f"{name}-{key}.pkl.z"
    if REPLAY:
        res, st = _golden_py(name, None)
        return res, st, True
    if f.exists() and not os.environ.get("NATIVE_FRESH"):
        res, st = pickle.loads(zlib.decompress(f.read_bytes()))
        if os.environ.get("NATIVE_GOLDEN_SAVE"):
            _golden_py(name, lambda: (res, st))
        return res, st, True
    res, st = _golden_py(name, lambda: (_side(name, binary, py, cases, tracks, subs, nml, env, False), _state(name, py, tracks)))
    GATE_CACHE.mkdir(parents=True, exist_ok=True)
    for old in GATE_CACHE.glob(f"{name}-*.pkl.z"):
        old.unlink()
    f.write_bytes(zlib.compress(pickle.dumps((res, st)), 1))
    return res, st, False


VIEW_SINCE = re.compile(r"(view since )\d{4}-\d\d-\d\d \d\d:\d\d")  # tempo status: the minute the copy's view was loaded


def _unclocked(x: dict | None) -> dict | None:
    """A case's answer with the wall-clock minute a run stamps masked, so answers from another time (the gate cache, the
    goldens: stage 15-8) compare."""
    if not x:
        return x
    return {**x, "out": VIEW_SINCE.sub(r"\1DATE", x["out"]), "err": VIEW_SINCE.sub(r"\1DATE", x["err"])}


def _group(name: str, binary: Path, tmp: Path, cases: list, tracks, subs, plant, inputs: str, nml=False, env=None) -> tuple[int, int, list[str]]:
    """Both sides of a group (Python's from the gate cache when it can), compared; the lines to print, not printed."""
    from concurrent.futures import ThreadPoolExecutor

    py, rs = tmp / f"{name}-py", tmp / f"{name}-rs"
    cases = cases[:int(os.environ.get("NATIVE_UPTO") or len(cases))]  # NATIVE_UPTO=k: a smoke run of each group's first k cases
    show, lines = bool(os.environ.get("NATIVE_SHOW")), []
    say = lines.append
    fn = lambda v: "fn" if callable(v) else v  # noqa: E731
    key = hashlib.sha256(repr((inputs, name, cases, tracks, sorted(subs.items()), nml,
                               sorted((k, fn(v)) for k, v in (env or {}).items()))).encode()).hexdigest()[:16]
    if name == "lexicon":  # one stand-in API on Lexicon's own port: the sides one after the other
        pres, pst, cached = _python_side(name, binary, py, cases, tracks, subs, nml, env, key)
        rres = _side(name, binary, rs, cases, tracks, subs, nml, env, True)
    else:
        with ThreadPoolExecutor(2) as pool:  # the two sides at once, each in its own copy
            pf = pool.submit(_python_side, name, binary, py, cases, tracks, subs, nml, env, key)
            rf = pool.submit(_side, name, binary, rs, cases, tracks, subs, nml, env, True)
            pres, pst, cached = pf.result()
            rres = rf.result()
    rst = _state(name, rs, tracks)
    bad = 0
    run = [k for k, c in enumerate(cases) if not isinstance(c, str)]
    for k in run:
        p, r = _unclocked(pres[k]), _unclocked(rres[k])
        argv = cases[k][1] if isinstance(cases[k], tuple) else cases[k]
        if show:
            say(f"{argv} {p['code']} {p['out'][:300]!r} {p['err'][-200:]!r}")
        if plant == "native" and k == next(j for j in run if j >= len(cases) // 2):
            r = {**r, "out": r["out"] + "x"}
        if p != r:
            bad += 1
            if os.environ.get("NATIVE_DUMP"):  # the whole outputs of a differing case, for a diff
                for s, x in (("py", p), ("rs", r)):
                    Path(os.environ["NATIVE_DUMP"], f"{name}-{k}-{s}.out").write_text(x["out"])
                    Path(os.environ["NATIVE_DUMP"], f"{name}-{k}-{s}.err").write_text(x["err"])
            if bad == 1 or show:  # the first differing case only (NATIVE_SHOW: all of them)
                say(f"  {name}: case {k} {argv!r}")
                for f in ("code", "out", "err"):
                    if p[f] != r[f]:
                        say(f"    {f}: python {str(p[f])[-300:]!r}\n    {'':{len(f)}}  rust   {str(r[f])[-300:]!r}")
    n = len(run)
    def compare(what: str, a: dict, b: dict, label) -> None:
        nonlocal n, bad
        for f in sorted(set(a) | set(b)):
            n += 1
            if a.get(f) == b.get(f):
                continue
            bad += 1
            say(f"  {name}: {label(f)} differs")
            if show and f in a and f in b:
                if what == "files":
                    import difflib
                    say("".join(list(difflib.unified_diff(a[f].decode(errors="replace").splitlines(True), b[f].decode(errors="replace").splitlines(True), n=0))[:12]))
                elif what == "dbs":
                    say("    " + "\n    ".join(set(a[f].splitlines()) ^ set(b[f].splitlines())))
                else:
                    x, y = set(a[f]) if isinstance(a[f], list) else {a[f]}, set(b[f]) if isinstance(b[f], list) else {b[f]}
                    say(f"    python only {sorted(x - y, key=repr)[:4]}\n    rust only   {sorted(y - x, key=repr)[:4]}")
    compare("files", pst["files"], rst["files"], str)
    compare("dbs", pst["dbs"], rst["dbs"], lambda f: f"{f}'s tables")
    compare("notes", pst["notes"], rst["notes"], str)
    compare("tables", pst["tables"], rst["tables"], lambda t: f"table {t}")
    compare("cache", pst["cache"], rst["cache"], lambda t: f"cache table {t}")
    if tracks:
        n += 1
        cp, cr = pst["follows"], rst["follows"]
        if cp != cr or (cp[0] != cp[1] and name not in ("keys", "grids", "cues", "cuetrain", "colortrain", "coldeep", "scan", "analyze", "mix", "mixsep", "rbmix", "tscan")):  # keys, grids, cuetrain, colortrain, scan --write-tags, tscan's touch: files rewritten on purpose
            bad += 1
            say(f"  {name}: cache rows following the files: python {cp}, rust {cr}")
    say(f"  {name}: {n - bad} of {n} identical ({len(cases)} commands, {len(pst['files'])} files, {len(pst['tables'])} tables)"
        + (", python side from the goldens" if REPLAY else ", python side from the gate cache" if cached else ""))
    return n, bad, lines


def check(plant: str | None) -> int:
    binary = _binary()
    con = sqlite3.connect(DATA / "collection.db")
    ok = [r[0] for r in con.execute("SELECT path FROM tracks WHERE type='track' AND (error IS NULL OR error LIKE "
                                    "'tags:%') ORDER BY path") if Path(r[0]).exists()]
    if len(ok) < 8:
        print("native: needs 8 scanned tracks in data/collection.db")
        return 1
    tracks = random.Random(14).sample(ok, 8)
    long_ok = {r[0] for r in con.execute("SELECT path FROM tracks WHERE duration_sec >= 200")}
    common = os.path.commonpath(tracks)
    names = [Path(p).name for p in tracks]
    subs = {"@T0": names[0][:12], "@T1": names[1][:12], "@T2": names[2][:12], "@T3": names[3][:12], "@F0": str(Path(tracks[0]).parent)[len(common) + 1:]}
    try:  # a Rekordbox playlist to plan from (any case)
        from dj_track_analyzer import rekordbox

        subs["@PL"] = rekordbox.playlists()[1]["name"].lower()
    except (SystemExit, IndexError, OSError):
        subs["@PL"] = "no-rekordbox-playlist"
    total = bad = 0
    inputs = _inputs_hash()
    real = _real_files()
    if REPLAY:
        _golden_stale()
    stats = _input_stats() if os.environ.get("NATIVE_GOLDEN_SAVE") else None
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t)
        groups = (("collection", COLLECTION, None, False), ("tags", TAGS, tracks, False), ("names", NAMES, tracks, True),
                  ("edit", EDIT, tracks, True), ("regenre", REGENRE, tracks, False),
                  ("mixes", MIXES, None, False), ("hype", HYPE, None, False), ("set", SET, None, False),
                  ("crates", CRATES, None, False), ("tempo", TEMPO, None, False),
                  ("traktor", TRAKTOR, None, False), ("sync", SYNC, None, False),
                  ("copy", COPY, None, False), ("rbsync", RBSYNC, None, False), ("rbcopy", RBCOPY, None, False),
                  ("rbhype", RBHYPE, None, False), ("rbset", RBSET, None, False), ("rbcrates", RBCRATES, None, False),
                  ("rbtempo", RBTEMPO, None, False), ("rbtraktor", RBTRAKTOR, None, False), ("rbnames", RBNAMES, tracks, True),
                  ("rbedit", RBEDIT, tracks, True), ("keys", KEYS, random.Random(143).sample(ok, min(20, len(ok))), False),
                  ("grids", GRIDS, None, False), ("rbgrids", RBGRIDS, None, False), ("cues", CUES, None, False),
                  ("cuetrain", CUETRAIN, None, False), ("colors", COLORS, None, False),
                  ("colortrain", COLORTRAIN, None, True), ("colexplain", COLEXPLAIN, None, False),
                  ("colapply", COLAPPLY, None, False), ("coldeep", COLDEEP, None, True), ("scan", SCAN, random.Random(15).sample(ok, 6), True),
                  ("tscan", TSCAN, random.Random(18).sample(ok, 4), False), ("lexicon", LEXICON, None, False),
                  ("analyze", ANALYZE, random.Random(16).sample(ok, 2), False),
                  ("mix", MIX, random.Random(17).sample([p for p in ok if p in long_ok], 3), True),
                  ("mixsep", MIXSEP, random.Random(17).sample([p for p in ok if p in long_ok], 3), True),
                  ("rbmix", RBMIX, random.Random(17).sample([p for p in ok if p in long_ok], 3), True),
                  ("gtrain", GTRAIN, None, False), ("clips", CLIPS, None, False), ("appcmds", APPCMDS, None, False),
                  ("c15", C15, None, False), ("gap15d", GAP15D, None, False), ("rbgap15d", RBGAP15D, None, False))
        only = os.environ.get("NATIVE_GROUPS", "").split(",")
        rb_env = {"TRACK_ANALYZER_REKORDBOX_CLOCK": RB_CLOCK, "HOME": "@/user"}
        from concurrent.futures import ThreadPoolExecutor

        jobs, cue_tracks = [], None
        stop_beat = threading.Event()
        threading.Thread(target=_heartbeat, args=(stop_beat,), daemon=True).start()
        # groups side by side (NATIVE_JOBS, default 3), each in its own copies; their lines printed in the groups' order
        with ThreadPoolExecutor(int(os.environ.get("NATIVE_JOBS", "3"))) as pool:
            for name, cases, tr, nml in groups:
                if only != [""] and name not in only:
                    continue
                gs = subs
                if name == "grids":
                    tr = _grid_tracks(ok)
                    gs = {**subs, **{k: Path(p).stem[:12] for k, p in GRID_ROLES.items()}}
                if name == "cuetrain":
                    tr = _train_tracks(ok)
                if name in ("colortrain", "coldeep"):
                    tr = _colour_tracks(ok)
                if name == "gtrain":
                    gs = {**subs, **_gtrain_subs()}
                if name == "analyze":  # the two copies' paths
                    c = os.path.commonpath(tr)
                    gs = {**subs, "@A0": "@lib" + tr[0][len(c):], "@A1": "@lib" + tr[1][len(c):]}
                if name == "colors":  # review's tracks: two listed, one to keep always (its name), a guessed one's name
                    from dj_track_analyzer import colors

                    d = [x["path"] for x in json.loads((DATA / "my_colors.json").read_text())["bundle"]["disagreements"]]
                    g = sorted(colors.read_traktor_colors(str(NML))[1])
                    gs = {**subs, "@D0": d[0], "@D1": d[1], "@DK": d[2], "@K0": Path(d[2]).stem, "@G0": Path(g[3]).stem}
                if name == "cues":
                    tr = cue_tracks = _cue_tracks(ok)
                    gs = {**subs, **{k: Path(p).stem[:12] for k, p in CUE_ROLES.items()}}
                jobs.append(pool.submit(_group, name, binary, tmp, cases, tr, gs, plant, inputs, nml,
                                        rb_env if name.startswith("rb") and name != "rbmix" else {"HOME": "@/user"} if name in ("scan", "analyze", "clips", "c15", "gap15d", "coldeep", "tscan", "lexicon") else
                                        {"HOME": "@/user", "TRACK_ANALYZER_MIX_THRESHOLD": "200"} if name in ("mix", "mixsep", "rbmix") else
                                        {"HOME": "@/user", "TRACK_ANALYZER_APP": "@/app", "TRACK_ANALYZER_RELEASES": "@/releases",
                                         "PATH": "@/bin:" + os.environ["PATH"], "https_proxy": "http://127.0.0.1:9",
                                         "http_proxy": "http://127.0.0.1:9", "no_proxy": ""} if name == "appcmds" else
                                        {"TRACK_ANALYZER_REKORDBOX_CLOCK": RB_CLOCK} if name in ("colors", "colapply") else None))
            for j in jobs:
                n, b, lines = j.result()
                print("\n".join(lines), flush=True)
                total += n
                bad += b
        stop_beat.set()
        for group in ("webread", "webwrite", "webmedia", "webjobs", "webold"):
            if only == [""] or group in only:
                n, b = _webread(binary, tmp, plant, inputs, group)
                total += n
                bad += b
        if cue_tracks is not None:
            n, b = _cue_suggest(binary, tmp, cue_tracks)
            total += n
            bad += b
            n, b = _cue_parts(binary, tmp, plant)
            total += n
            bad += b
    moved = [p for p, s in _real_files().items() if real.get(p) != s]
    if moved:  # a run wrote outside its copy (docs/notes/bugs.md: untag on the real library)
        bad += 1
        print(f"native: {len(moved)} of the real library's files changed during the gate, e.g. {moved[0]}")
    print(f"native: {total - bad} of {total} identical")
    if stats is not None:
        _golden_save(stats)
    return bad


if __name__ == "__main__":
    raise SystemExit(1 if check(sys.argv[1] if len(sys.argv) > 1 else None) else 0)
