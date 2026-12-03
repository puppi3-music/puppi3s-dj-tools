"""Command line: `uv run dj-track-analyzer <command>`. With no command it prints the help."""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

from .analysis import analyze_file, check_rules, download_models, log, split_style, style_classes


# Commands that follow the tempo view loaded in Traktor (if any); --native forces the normal library.
VIEW_CMDS = {"hype", "stats", "export"}
# Commands that always use the normal analysis (each track at its own tempo).
NATIVE_CMDS = {"analyze", "scan", "tag", "untag", "names", "traktor", "colors", "regenre", "keys"}


def pick_library(args) -> None:
    """Point this command at the loaded tempo view where it makes sense, and say which library it uses."""
    from .analysis import HOME
    from .collection import DB
    from .traktor import TEMPO_STATE

    state = HOME / TEMPO_STATE
    bpm = json.loads(state.read_text(encoding="utf-8")).get("bpm") if state.exists() else None
    said = os.environ.pop("DJTA_NOTE_SAID", None) == "1"  # the Rust binary said it before handing this run over
    if args.cmd in VIEW_CMDS and bpm and not args.native:
        from . import tempo

        tempo.view_db(bpm).close()  # switches collection.DB / the cache to the view
        if said:
            return
        log(f"Library: {bpm:g} BPM tempo view, loaded in Traktor ({tempo.view_home(bpm)}). "
            "Add --native for each track at its own tempo")
        return
    note = f"Library: normal, each track at its own tempo ({DB})"
    if bpm:
        note += (f"\n  Note: Traktor has the {bpm:g} BPM view loaded, so its Genre/Colour/Comment show "
                 f"{bpm:g} BPM values, not these")
    if not said:
        log(note)


def say_if_nothing(out: dict, dry_run: bool = False) -> None:
    """After a command that writes, say plainly when there was nothing to change."""
    parts = [v for v in out.values() if isinstance(v, dict)] if "changed" not in out else [out]
    flags = [d["changed"] for d in parts if "changed" in d]
    counts = [out[k] for k in ("written", "would_write", "restored", "would_restore", "top_genre_changed") if k in out]
    if (flags and not any(flags)) or (not flags and counts and not any(counts)):
        log("Nothing would change." if dry_run else "Nothing to change: everything is already up to date.")


def lower_priority() -> None:
    """Windows: below-normal priority for this command and the workers it starts (they inherit it), so a scan
    using every core leaves the computer usable. Only the order Windows hands out CPU time changes, not results.
    The web page keeps normal priority."""
    import ctypes
    from ctypes import wintypes

    BELOW_NORMAL_PRIORITY_CLASS = 0x4000
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.GetCurrentProcess.restype = wintypes.HANDLE  # 64-bit: undeclared, ctypes would cut it to a 32-bit int
    k32.SetPriorityClass.argtypes = (wintypes.HANDLE, wintypes.DWORD)
    k32.SetPriorityClass.restype = wintypes.BOOL
    if not k32.SetPriorityClass(k32.GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS):
        log(f"(couldn't lower this command's priority: Windows error {ctypes.get_last_error()})")


def main() -> None:
    if sys.platform == "win32":  # piped or redirected output in UTF-8, not the ANSI code page (accented track names)
        for s in (sys.stdout, sys.stderr):
            if hasattr(s, "reconfigure") and not s.isatty():
                s.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser(description="Local track analyzer")
    sub = ap.add_subparsers(dest="cmd")
    su = sub.add_parser("setup", help="download the style models")
    su.add_argument("--no-maest", action="store_true", help="skip the larger MAEST genre model")
    it = sub.add_parser("install", help="install a tool the analyzer needs (Windows: Rubber Band's own build)")
    it.add_argument("tool", choices=["rubberband"])
    up = sub.add_parser("update", help="install the newest release (keeps data/), or go back with --undo")
    up.add_argument("--check", action="store_true", help="only say whether a newer release is out, and what's new")
    up.add_argument("--undo", action="store_true", help="go back to the version before the last update")
    up.add_argument("--dry-run", action="store_true", help="show what would change, change nothing")
    sub.add_parser("styles", help="list the 400 Discogs style names and check dj_genres.json")
    a = sub.add_parser("analyze", help="analyze one file and print JSON")
    a.add_argument("file")
    a.add_argument("--segments", type=float, default=None, help="timeline segment length in seconds")
    a.add_argument("--tracklist", nargs="?", const="auto", default=None, metavar="HISTORY.nml",
                   help="for a recorded mix: check it against Traktor's history file of that session "
                        "(default: found from the recording's date; when none is found, the mix is analysed without it)")
    a.add_argument("--chapters", action="store_true",
                   help="with --tracklist: YouTube chapter lines for the video's description (needs --offset), and the same from the audio's start for SoundCloud (the JSON's soundcloud)")
    a.add_argument("--offset", default=None, metavar="SECONDS",
                   help="how far into the finished video the first track starts (14 or 0:14; read it off the video), "
                        "for --chapters and --highlights times")
    a.add_argument("--highlights", nargs="?", type=int, const=2, default=0, metavar="N",
                   help="for a mix: suggest the N best stretches for short clips (default 2)")
    a.add_argument("--clip-length", type=float, default=40.0, metavar="SECONDS",
                   help="length of each --highlights clip (default 40)")
    a.add_argument("--clip-mood", type=float, default=0.0, metavar="LU",
                   help="with --highlights: also favour clips that sound party / aggressive, worth up to this many LU "
                        "of loudness (default 0: loudness and rise only; try 3)")
    a.add_argument("--json-only", action="store_true", help="for a mix: leave out the readable summary after the JSON")
    a.add_argument("--out", default=None, metavar="FILE.json",
                   help="save the JSON in this file instead of printing it (replaced once the analysis is done)")
    a.add_argument("--no-standalone", action="store_true",
                   help="with --tracklist: don't look for standalone pieces (long blends that work as their own track)")
    a.add_argument("--standalone-separate", action="store_true",
                   help="with --tracklist: tracks without a stem file are split into stems by Demucs over the stretch "
                        "where they play, for the standalone pieces (slow; needs the stems extra)")
    a.add_argument("--standalone-style", choices=("blend", "clean"), default="blend",
                   help="with --tracklist: how you mix, for the standalone pieces. blend (default: you blend most of "
                        "the time): a track counts as playing up to 12 dB below its own level. clean (clean changes): "
                        "up to 6 dB, so only blends with both tracks near full level count")
    a.add_argument("--standalone-pairs-only", action="store_true",
                   help="with --tracklist: measure only the two tracks of each change, not also the track before and "
                        "after (then a run of 3+ tracks, or two that aren't neighbours, isn't seen)")
    a.add_argument("--no-solo-rework", action="store_true",
                   help="with --tracklist: don't look for solo reworks (one track alone, played changed: EQ, stems "
                        "or re-arranged)")
    a.add_argument("--start", default=None, metavar="HH:MM:SS",
                   help="with --tracklist: when the recording started (read from Traktor's recording name if left out)")
    cl = sub.add_parser("clips", help="previews of a mix's clip suggestions from the finished video, then the chosen clips; "
                        "`clips describe` for clips someone else made")
    cl.add_argument("analysis", help="the JSON from analyze --highlights N --offset M:SS")
    cl.add_argument("--video", required=True, help="the finished video the offset was read off")
    cl.add_argument("--pick", nargs="+", metavar="N", default=None,
                    help="make these clips at full quality: suggestion numbers (1 4) or own ranges (7:35-8:15); "
                         "without it: 720p previews of every suggestion")
    cl.add_argument("--previews", default=None, metavar="DIR",
                    help="folder for previews; they go in a subfolder named after the analysis (default: /tmp/clip-previews)")
    cl.add_argument("--out", default=None, metavar="DIR", help="where --pick clips go (default: next to the video)")
    cl.add_argument("--height", type=int, default=1440, help="--pick clips' height in pixels (default 1440)")
    cl.add_argument("--bitrate", default="16M", help="--pick clips' video bitrate (default 16M)")
    cl.add_argument("--force", action="store_true", help="replace --pick clips that are already there")
    cl.add_argument("--dry-run", action="store_true", help="list what would be made, write nothing")
    # typed as `clips describe`; no help= so -h doesn't list it (argparse printed a suppressed one as "==SUPPRESS==")
    cd = sub.add_parser("clips-describe", prog="dj-track-analyzer clips describe",
                        description="Clips someone else cut from the finished video: where each sits in the mix "
                                    "(found by its sound), the track playing, LUFS, rise, energy, and its own genre "
                                    "and moods, for the posts that go with them.")
    cd.add_argument("analysis", help="the mix's JSON from analyze (with --tracklist for the track names)")
    cd.add_argument("files", nargs="+", metavar="CLIP", help="the clip files (videos), or a folder of them")
    cd.add_argument("--recording", default=None, help="the recording the analysis was made from "
                    "(default: the file named in the JSON)")
    cd.add_argument("--offset", default=None, metavar="SECONDS",
                    help="how far into the finished video the first track starts, for video times "
                         "(default: worked out from the JSON's clip suggestions, if it has video times)")
    cd.add_argument("--at", action="append", default=None, metavar="CLIP=TIME",
                    help="place a clip by hand where its sound isn't found (repeat for several): clip number = its start in the video, "
                         "e.g. 2=41:20 (a mix time if there's no offset)")
    cd.add_argument("--save", action="store_true", help="also keep the result in the analysis' JSON (shown on the page)")
    cd.add_argument("--json", action="store_true", help="print JSON instead of the readable lines")
    sc = sub.add_parser("scan", help="analyze a whole collection (resumable), save to database + spreadsheet")
    sc.add_argument("folders", nargs="*", help="folders (or files) to scan")
    sc.add_argument("--traktor", action="store_true", help="scan every track in every DJ app found (Traktor and Rekordbox; can be combined with folders)")
    sc.add_argument("--nml", default=None, help="path to Traktor's collection.nml (default: found automatically)")
    sc.add_argument("--exclude", action="append", default=[], metavar="FOLDER",
                    help="leave this folder out (repeat for several)")
    sc.add_argument("--include-recordings", action="store_true",
                    help="also scan Traktor's own mix recordings (skipped by default)")
    sc.add_argument("--workers", type=int, default=None, help="parallel analyzers (default: half your CPU cores, max 5)")
    sc.add_argument("--rescan", action="store_true", help="re-analyze files even if already scanned")
    sc.add_argument("--write-tags", metavar="FIELDS", default=None,
                    help="also write results into the files' tags, e.g. genre or genre,bpm,camelot (fields: genre,bpm,key,camelot)")
    sc.add_argument("--csv", default=None, help="where to write the spreadsheet (default data/collection.csv)")
    tg = sub.add_parser("tag", help="write scanned genres (and optionally BPM/key) into your files' tags")
    tg.add_argument("folders", nargs="*", help="limit to these folders (default: everything scanned)")
    tg.add_argument("--fields", default="genre", help="genre (default), or e.g. genre,bpm,camelot  (fields: genre,bpm,key,camelot)")
    tg.add_argument("--min-score", type=float, default=0.0, help="skip tracks whose genre score is below this (e.g. 0.2)")
    tg.add_argument("--use-my-genre", action="store_true", help="write your trained genres instead, where one fits (the Setup tab's genre switch on Both or Mine does this always)")
    tg.add_argument("--dry-run", action="store_true", help="show what would change without touching any file")
    tg.add_argument("--multi", action="store_true", help='also add close runner-up genres, e.g. "Acid Trance; Hard Trance"')
    tg.add_argument("--multi-ratio", type=float, default=0.7, help="a runner-up needs at least this share of the top score (default 0.7)")
    tg.add_argument("--max-genres", type=int, default=3, help="most genres per track with --multi (default 3)")
    ut = sub.add_parser("untag", help="restore the genre/BPM/key tags files had before tagging")
    ut.add_argument("folders", nargs="*")
    ut.add_argument("--dry-run", action="store_true")
    nm = sub.add_parser("names", help="copy the DJ app's artist and title into files whose tags have none (only empty fields)")
    nm.add_argument("--dry-run", action="store_true", help="show what would change without touching anything")
    nm.add_argument("--undo", action="store_true", help="take the names this wrote out of the files again")
    tk = sub.add_parser("traktor", help="put tagged genres into Traktor's collection and create genre Smartlists")
    tk.add_argument("--nml", default=None, help="path to collection.nml (default: newest Traktor folder in Documents/Native Instruments; on Windows also the real and OneDrive Documents folders)")
    tk.add_argument("--dry-run", action="store_true", help="show what would change without touching anything")
    tk.add_argument("--smartlists-only", action="store_true", help="only (re)create the Smartlists, don't update genres")
    tk.add_argument("--no-smartlists", action="store_true", help="only update genres in the collection")
    tk.add_argument("--undo", action="store_true", help="restore collection.nml from before the last run")
    tk.add_argument("--genres-from-analysis", action="store_true",
                    help="genres straight from the analysis (as tag --multi picks them), leaving the files' tags alone")
    tk.add_argument("--force", action="store_true",
                    help="with --undo: restore even if Traktor changed the collection since (loses those changes)")
    tk.add_argument("--no-colors", action="store_true", help="don't set predicted colours")
    tk.add_argument("--overwrite-colors", action="store_true", help="also replace colours you set yourself (not recommended)")
    tk.add_argument("--color-min-confidence", type=float, default=0.0, help="only set predicted colours at or above this confidence")
    co = sub.add_parser("colors", help="learn your Traktor colour scale from tracks you've coloured")
    co.add_argument("action", choices=["train", "review", "explain", "apply", "guessed", "switch"],
                    help="train: learn your scale. switch: which model colours your tracks, as the Setup tab's switch "
                         "shows it (with --use: change it, no training). review: tracks that disagree with their colour "
                         "(--apply recolours the clearest ones in Traktor). "
                         "explain: what each colour means in your collection. "
                         "apply: scan new Traktor tracks and colour the uncoloured ones. "
                         "guessed: the colours apply / traktor wrote that nobody has checked (train leaves them out)")
    co.add_argument("--nml", default=None, help="path to collection.nml")
    co.add_argument("--workers", type=int, default=None, help="parallel workers for the deep listening pass")
    co.add_argument("--no-deep", action="store_true", help="skip the MAEST/mood features (faster, less accurate)")
    co.add_argument("--dry-run", action="store_true", help="apply / review --apply: show which colours would be set, change nothing")
    co.add_argument("--min-confidence", type=float, default=None,
                    help="apply: only set predicted colours at or above this confidence (0-1, default 0). "
                         "review --apply: only recolour tracks at or above it (default 0.75)")
    co.add_argument("--apply", action="store_true",
                    help="review: recolour the tracks over the thresholds in Traktor (Traktor closed; backup + traktor --undo)")
    co.add_argument("--yes", action="store_true",
                    help="review --apply: recolour every track over the thresholds without asking about each one")
    co.add_argument("--min-gap", type=float, default=2.5,
                    help="review --apply: only recolour tracks this many colours away from yours or more (default 2.5)")
    co.add_argument("--track", metavar="PATH", action="append", default=None,
                    help="review --apply: recolour only this track (its full path, as review lists it), "
                         "whatever the thresholds, without asking; repeat for several")
    co.add_argument("--planned", action="store_true",
                    help="review --apply: write what's marked on the web page's Colours tab (approved tracks recoloured, "
                         "kept ones on the keep-always list)")
    co.add_argument("--use", choices=["starter", "both", "mine", "auto"], default=None,
                    help="switch (no training) or train (afterwards): set the Setup tab's colour switch: starter = the starter model shipped with the app; "
                         "both = a mix of yours and the starter's (the share of yours measured best on your tracks); "
                         "mine = yours only; auto (the default) = the lowest error measured on your tracks")
    co.add_argument("--refresh-views", action="store_true",
                    help="train: afterwards redo every tempo view's colours with the new model (tempo refresh)")
    co.add_argument("--kept", action="store_true",
                    help="review: list the tracks you answered [k]eep always for (review --apply skips them)")
    co.add_argument("--keep", metavar="TEXT", default=None,
                    help="review --kept: add the coloured tracks whose path contains TEXT to the keep-always list")
    co.add_argument("--forget", metavar="TEXT", default=None,
                    help="review --kept: take tracks whose path contains TEXT off the keep-always list")
    co.add_argument("--accept", metavar="TEXT", default=None,
                    help="guessed: these guessed colours are right, learn from them: the tracks whose path contains TEXT "
                         "(at most 10), or `all`")
    co.add_argument("--json", action="store_true", help="explain: print JSON instead of tables")
    hy = sub.add_parser("hype", help="find tracks by how hype they are (1-10), optionally write it to Traktor's Comment")
    hy.add_argument("--least", action="store_true", help="least hype (chill) first")
    hy.add_argument("--colour", "--color", dest="colour", default=None, help="only this colour (yours, else predicted)")
    hy.add_argument("--bpm", type=float, default=None, help="only tracks near this BPM")
    hy.add_argument("--bpm-tolerance", type=float, default=4.0, help="BPM window in %% (default 4)")
    hy.add_argument("--key", default=None, help="only tracks that mix with this Camelot key, e.g. 8A")
    hy.add_argument("--gems", action="store_true", help="hype 8+ but rated 4 stars or less, or played at most once")
    hy.add_argument("--limit", type=int, default=25)
    hy.add_argument("--traktor", action="store_true", help="write 'Hype NN' into Comment (Traktor closed)")
    hy.add_argument("--remove", action="store_true", help="with --traktor: take the Hype part out of Comment again")
    hy.add_argument("--clean-comment2", action="store_true",
                    help="with --traktor: only take old 'Hype NN' out of Comment 2 (your own text there stays)")
    hy.add_argument("--dry-run", action="store_true", help="with --traktor: show what would change")
    hy.add_argument("--force", action="store_true",
                    help="with --traktor: write even though Traktor is set to write tags into your files")
    hy.add_argument("--nml", default=None, help="path to collection.nml")
    hy.add_argument("--native", action="store_true", help="use the normal library even while a tempo view is loaded")
    hy.add_argument("--json", action="store_true", help="print JSON instead of a table")
    sp = sub.add_parser("set", help="plan a set along an arc of colour (hard ↔ pretty) and hype, with keys that mix")
    sp.add_argument("--arc", default="warmup",
                    help="warmup (default), peak, journey, closing, mine (learned from your Traktor History), "
                         "or points like Magenta/3,Red/9,Violet/6 (colour/hype, evenly spaced)")
    sp.add_argument("--tracks", type=int, default=20, help="how many tracks (default 20)")
    sp.add_argument("--tempo", type=float, default=None,
                    help="plan with colours and hype as heard at this BPM (its tempo view; you play every track there)")
    sp.add_argument("--bpm-step", type=float, default=None,
                    help="each next track within this many %% of the last one's BPM")
    sp.add_argument("--bpm", default=None, help="only tracks in this BPM range, e.g. 124-132 (with --bpm-step: "
                                                "the set's BPM rises from the first to the second)")
    sp.add_argument("--genre", default=None, help="only tracks with this genre (any of their top three)")
    sp.add_argument("--playlist", default=None, help="only tracks in this Traktor playlist (your crate)")
    sp.add_argument("--min-stars", type=int, default=None, help="only tracks rated this many stars or more")
    sp.add_argument("--start", metavar="TEXT", default=None, help="open with the track matching TEXT")
    sp.add_argument("--end", metavar="TEXT", default=None, help="end with the track matching TEXT")
    sp.add_argument("--exclude", metavar="TEXT", action="append", default=None,
                    help="leave out tracks matching TEXT (repeatable)")
    sp.add_argument("--traktor", action="store_true",
                    help="also write the set as a playlist in Traktor's 'Sets (Track Analyzer)' folder (Traktor closed)")
    sp.add_argument("--name", default=None, help="with --traktor: the playlist's name (default 'Set <date> <arc>'); "
                                                 "a playlist of that name in the folder is replaced")
    sp.add_argument("--remove", metavar="NAME", default=None,
                    help="take the playlist NAME out of the 'Sets (Track Analyzer)' folder again")
    sp.add_argument("--dry-run", action="store_true", help="with --traktor / --remove: show what would change")
    sp.add_argument("--nml", default=None, help="path to collection.nml")
    sp.add_argument("--json", action="store_true", help="print JSON instead of a table")
    cr = sub.add_parser("crates", help="warm-up, peak and closing crates from colour and hype, optionally as Traktor playlists")
    cr.add_argument("--tempo", type=float, default=None,
                    help="use colours and hype as heard at this BPM (its tempo view); playlists get ' @<BPM>' in their name")
    cr.add_argument("--warmup-max-hype", type=int, default=5, help="Warm-up: Green…Magenta with hype up to this (default 5)")
    cr.add_argument("--peak-min-hype", type=int, default=8, help="Peak: Red…Yellow with hype from this (default 8)")
    cr.add_argument("--closing-min-hype", type=int, default=6, help="Closing: Blue…Magenta with hype from this (default 6)")
    cr.add_argument("--bpm", default=None, help="only tracks in this BPM range, e.g. 124-132")
    cr.add_argument("--genre", default=None, help="only tracks with this genre (any of their top three)")
    cr.add_argument("--playlist", default=None, help="only tracks in this Traktor playlist")
    cr.add_argument("--min-stars", type=int, default=None, help="only tracks rated this many stars or more")
    cr.add_argument("--exclude", metavar="TEXT", action="append", default=None,
                    help="leave out tracks matching TEXT (repeatable)")
    cr.add_argument("--limit", type=int, default=15, help="tracks shown per crate (all are written; default 15)")
    cr.add_argument("--traktor", action="store_true",
                    help="write the crates as playlists in Traktor's 'Crates (Track Analyzer)' folder (Traktor closed); "
                         "re-running replaces them")
    cr.add_argument("--remove", action="store_true", help="take the crate playlists (of --tempo's view, if given) out again")
    cr.add_argument("--dry-run", action="store_true", help="with --traktor / --remove: show what would change")
    cr.add_argument("--nml", default=None, help="path to collection.nml")
    cr.add_argument("--json", action="store_true", help="print JSON instead of tables")
    te = sub.add_parser("tempo", help="your catalogue as heard at one tempo with key lock (default 145 BPM)")
    te.add_argument("action", choices=["scan", "report", "export", "nml", "load", "native", "refresh", "status"],
                    help="scan: analyse every track stretched to --bpm (cached, resumable). report: what changes. "
                         "export: the view's spreadsheet. nml: a standalone collection.nml of the view. "
                         "load: switch Traktor to the view (Traktor closed). native: switch back. "
                         "refresh: redo genres/colours/hype from the cache. status")
    te.add_argument("--bpm", type=float, default=145.0, help="the tempo you play at (default 145)")
    te.add_argument("--workers", type=int, default=None, help="scan: parallel analyzers (default: half your CPU cores, max 5)")
    te.add_argument("--rescan", action="store_true", help="scan: analyse again even if cached")
    te.add_argument("--nml", default=None, help="path to Traktor's collection.nml")
    te.add_argument("--out", default=None, help="export / nml: where to write (default data/at-<bpm>/)")
    te.add_argument("--dry-run", action="store_true", help="load / native: show what would change")
    te.add_argument("--force", action="store_true",
                    help="load: even while Traktor is set to write tags to your files")
    te.add_argument("--lexicon", action="store_true",
                    help="load / native: switch Lexicon too (Lexicon open, Settings → Integrations → Local API on)")
    te.add_argument("--limit", type=int, default=15, help="report: tracks per list")
    te.add_argument("--json", action="store_true", help="report: print JSON")
    cu = sub.add_parser("cues", help="cue points and a mix loop per track, learned from the cues you set yourself")
    cu.add_argument("action", choices=["train", "scan", "show", "apply", "switch"],
                    help="train: learn from your own cues (listens to the cued tracks first). "
                         "switch: which model suggests, as the Setup tab's switch shows it (with --use: change it). "
                         "scan: listen to every track with a beat grid. show: suggestions for one track. "
                         "apply: write the cues you approved in the web page into Traktor (Traktor closed)")
    cu.add_argument("track", nargs="?", default=None, help="show: part of the track's file name")
    cu.add_argument("--nml", default=None, help="path to collection.nml")
    cu.add_argument("--workers", type=int, default=None, help="parallel listeners (default: half your CPU cores, max 5)")
    cu.add_argument("--rescan", action="store_true", help="scan: listen again even if measured")
    cu.add_argument("--dry-run", action="store_true", help="apply: show what would be written, change nothing")
    cu.add_argument("--use", choices=["starter", "both", "mine", "auto"], default=None,
                    help="switch (no training) or train (afterwards): set the Setup tab's cue switch: starter = the starter model shipped with the app; "
                         "both = a mix of yours and the starter's (the share of yours measured best on your tracks); "
                         "mine = yours only; auto (the default) = the lowest error measured on your tracks")
    gr = sub.add_parser("grids", help="check that Traktor's beat grids sit on the kicks, and move the ones you approve")
    gr.add_argument("action", choices=["check", "show", "apply"],
                    help="check: measure every track with a beat grid (cached). show: one track's measurement and "
                         "its stem file. apply: move the grids you approved in the web page, with your cues (Traktor closed)")
    gr.add_argument("track", nargs="?", default=None, help="show: part of the track's file name")
    gr.add_argument("--nml", default=None, help="path to collection.nml")
    gr.add_argument("--workers", type=int, default=None, help="check: parallel workers (default: half your CPU cores, max 6)")
    gr.add_argument("--rescan", action="store_true", help="check: measure again even if measured")
    gr.add_argument("--dry-run", action="store_true", help="apply: show what would be written, change nothing")
    sub.add_parser("regenre", help="recompute the genres of scanned tracks from the cache (after editing dj_genres.json)")
    ky = sub.add_parser("keys", help="MusicalKeyCNN's key for scanned tracks without one, compared with Essentia's "
                                     "and Traktor's keys")
    ky.add_argument("--rescan", action="store_true", help="measure every track again, not only those without a CNN key")
    ky.add_argument("--workers", type=int, default=None, help="tracks measured at once (default: all cores but two)")
    ky.add_argument("--show", type=int, default=20, help="how many least confident CNN keys to list (default 20)")
    ky.add_argument("--json", action="store_true", help="print JSON instead of the report")
    ex = sub.add_parser("export", help="write the scanned collection to a CSV spreadsheet")
    ex.add_argument("out", nargs="?", default=None)
    ex.add_argument("--native", action="store_true", help="use the normal library even while a tempo view is loaded")
    st = sub.add_parser("stats", help="summary of the scanned collection")
    st.add_argument("--native", action="store_true", help="use the normal library even while a tempo view is loaded")
    t = sub.add_parser("train", help="train your own genres from a folder (the Setup tab's Learn your genres)")
    t.add_argument("folder", nargs="?", help="one subfolder or .m3u8 playlist per genre, 20-50 example tracks each")
    t.add_argument("--by-tag", action="store_true", help="the folder's files are grouped by the genre in their own "
                   "tags (ID3 etc.) instead of by subfolder; subfolders are searched too")
    t.add_argument("--traktor-playlist", action="append", metavar="PLAYLIST", help="learn from Traktor playlists "
                   "instead: each is a genre named after it (repeat for each, at least 2; in folders as \"DJ / Hyperpop\")")
    t.add_argument("--traktor-genre", action="append", metavar="GENRE", help="learn from Traktor's Genre field "
                   "instead: the tracks with this genre (repeat for each genre, at least 2)")
    t.add_argument("--use", choices=["starter", "both", "mine"], default=None,
                   help="the Setup tab's genre switch: starter = built-in genres only; both = yours where one fits, "
                        "built-in elsewhere; mine = the nearest of yours on every track")
    w = sub.add_parser("web", help="browse everything in a local web page (also holds, cue approvals, loop samples)")
    w.add_argument("--host", default="127.0.0.1")
    w.add_argument("--port", type=int, default=8766)
    w.add_argument("--logs", action="append", default=None, metavar="FOLDER",
                   help="folder with saved JSON output, e.g. analyze results of mixes (default logs/; repeat for several)")
    w.add_argument("--no-open", action="store_true", help="don't open the browser")
    w.add_argument("--export", metavar="FILE.html", default=None,
                   help="save a read-only snapshot of the page as one HTML file instead of serving it")
    mx = sub.add_parser("mixes", help="what your analysed recorded mixes add up to: keys Traktor may have wrong, "
                                      "mood as played vs the tempo view, your sets by fifth, key changes")
    mx.add_argument("--logs", action="append", default=None, metavar="FOLDER",
                    help="folder with the saved mix analyses (default logs/; repeat for several)")
    mx.add_argument("--json", action="store_true", help="print the report as JSON")
    ho = sub.add_parser("hold", help="keep tracks' genre or colour as they are when writing to files, Traktor or Lexicon")
    ho.add_argument("--genre", metavar="TEXT", default=None, help="hold the genre of the scanned tracks whose path contains TEXT")
    ho.add_argument("--colour", "--color", dest="colour", metavar="TEXT", default=None,
                    help="hold the colour of the scanned tracks whose path contains TEXT")
    ho.add_argument("--release", action="store_true", help="with --genre/--colour: take those tracks off the hold list")
    ed = sub.add_parser("edit", help="set a track's colour, key, genre, hype or BPM by hand (into Traktor too)")
    ed.add_argument("track", nargs="?", default=None,
                    help="the track's path, or text in it (one match); none = list the tracks edited by hand")
    ed.add_argument("--colour", "--color", dest="colour", default=None, help="Red … Magenta, or 1-7")
    ed.add_argument("--key", default=None, help="Camelot (8A) or a key like Am, F#, Eb minor")
    ed.add_argument("--genre", default=None, help="genre (held, so tag / traktor / tempo load keep it)")
    ed.add_argument("--hype", default=None, help="1-10 (kept when hype is scored again)")
    ed.add_argument("--bpm", default=None, help="whole BPM the analyzer uses; Traktor's own BPM and grid stay")
    ed.add_argument("--clear", action="append", default=[], choices=["colour", "genre", "hype", "bpm"],
                    help="back to the analysis (colour: off the keep-always list); repeat for several")
    ed.add_argument("--no-traktor", action="store_true", help="change the analyzer only, not Traktor")
    ed.add_argument("--dry-run", action="store_true", help="show what would change, write nothing")
    sy = sub.add_parser("sync", help="everything into your DJ app in one go: genres, colours, hype, cues, grid fixes, crates")
    sy.add_argument("--nml", default=None, help="path to collection.nml (Traktor; Rekordbox uses the Setup tab's database)")
    sy.add_argument("--dry-run", action="store_true", help="preview each step, write nothing")
    sy.add_argument("--only", default=None, help="comma-separated steps: tracks,genres,hype,cues,grids,crates,samples "
                    "(with --copy: tracks,genres,colours,cues,grids,playlists,samples)")
    sy.add_argument("--copy", action="store_true", help="copy the other DJ app's library (Traktor <-> Rekordbox) into "
                    "the chosen one: tracks, genres, colours, hot cues, grids, playlists, samples; with --undo: undo the last copy")
    sy.add_argument("--undo", action="store_true", help="put back the library from before the last sync")
    sy.add_argument("--force", action="store_true", help="with --undo: restore even if your DJ app changed the library since")
    sy.add_argument("--json", action="store_true", help="full result as JSON")
    argv = sys.argv[1:]
    if argv[:2] == ["clips", "describe"]:
        argv = ["clips-describe", *argv[2:]]
    args = ap.parse_args(argv)
    if sys.platform == "win32" and args.cmd not in ("web", None):
        lower_priority()
    if args.cmd in VIEW_CMDS | NATIVE_CMDS:
        pick_library(args)

    if args.cmd == "setup":
        download_models(maest=not args.no_maest)
        check_rules()
    elif args.cmd == "install":
        from .analysis import install_rubberband

        print(json.dumps(install_rubberband(), indent=2, ensure_ascii=False))
    elif args.cmd == "update":
        from . import update

        res = update.check() if args.check else update.undo(args.dry_run) if args.undo else update.update(args.dry_run)
        print(json.dumps(res, indent=2, ensure_ascii=False))
        if not args.check and not args.dry_run and res.get("restart"):
            log("Start the analyzer again (its launcher, or `uv run dj-track-analyzer web`) to use this version.")
    elif args.cmd == "styles":
        names = [split_style(c)[0] for c in style_classes()]
        print("\n".join(sorted(set(names))))
        check_rules()
    elif args.cmd == "analyze":
        tracklist = skipped = None
        if args.chapters and not args.tracklist:
            raise SystemExit("--chapters needs --tracklist (the chapters are the tracks you played)")
        if args.chapters and args.offset is None:
            raise SystemExit("--chapters needs --offset: how many seconds into the finished video the first "
                             "track starts (check it in your video editor), e.g. --offset 0:14")
        # read before the analysis: a typo used to stop the run only after it (docs/notes/bugs.md)
        from .tracklist import parse_offset

        offset = parse_offset(args.offset) if args.offset is not None else None
        if args.tracklist:
            from .tracklist import NoHistory, prepare

            try:
                tracklist = prepare(args.file, args.tracklist, args.start)
            except NoHistory as e:
                if args.chapters or args.tracklist != "auto":  # the chapters need it; a file given has to work
                    raise
                skipped = {"tracklist_skipped": str(e.code), "tracklist_skipped_kind": e.kind,
                           **({"recording_start": e.start.isoformat(sep=" ")} if e.start else {})}
                log(f"No tracklist check: {e.code}")
        from .standalone import STYLES  # numpy-heavy module: only when a file is analysed
        result = analyze_file(args.file, args.segments, progress=True, tracklist=tracklist,
                              highlights=args.highlights, clip_seconds=args.clip_length, clip_mood=args.clip_mood,
                              standalone=not args.no_standalone, standalone_separate=args.standalone_separate,
                              standalone_multi=not args.standalone_pairs_only,
                              standalone_solo=not args.no_solo_rework,
                              standalone_near_db=STYLES[args.standalone_style])
        if skipped and result.get("type") == "dj_mix":
            result.update(skipped)
        if result.get("type") == "dj_mix":
            from . import tracklist as tl

            if args.chapters:
                result["chapters"] = tl.chapters(result, offset)
                result["soundcloud"] = tl.chapters(result, 0)  # from the audio's start, for SoundCloud
            tl.describe_highlights(result, offset)
        if args.out:
            out = Path(args.out).expanduser()
            out.parent.mkdir(parents=True, exist_ok=True)  # a new folder is made, not a crash (docs/notes/bugs.md)
            tmp = out.with_name(f".{out.name}.part")  # a run that fails or is stopped leaves the old file alone
            tmp.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            tmp.replace(out)
            log(f"Saved: {args.out}")
        else:
            print(json.dumps(result, indent=2, ensure_ascii=False))
        if result.get("type") == "dj_mix" and not args.json_only:
            from .tracklist import summary

            sys.stdout.flush()
            log("\n" + summary(result))
    elif args.cmd == "clips":
        from . import clips

        clips.main(args)
    elif args.cmd == "clips-describe":
        from . import clipdesc

        clipdesc.main(args)
    elif args.cmd == "train":
        from . import mygenres

        sources = sum(map(bool, (args.folder, args.traktor_playlist, args.traktor_genre)))
        if sources > 1:
            raise SystemExit("Give one of: a folder, --traktor-playlist or --traktor-genre.")
        if not sources and not args.use:
            raise SystemExit("Give the folder with your example tracks (or --traktor-playlist / --traktor-genre), "
                             "or --use starter|both|mine.")
        try:  # what the examples lack (too few genres, none readable, too few scanned tracks, not a folder): its message
            out = mygenres.train(args.folder, playlists=args.traktor_playlist, genres=args.traktor_genre,
                                  by_tag=args.by_tag) if sources else {}
        except (ValueError, NotADirectoryError) as e:
            raise SystemExit(str(e)) from None
        if args.use:
            out["use"] = mygenres.set_mode(args.use)
        print(json.dumps(out, indent=2, ensure_ascii=False))
    elif args.cmd == "scan":
        from . import collection

        collection.main_scan(args)
    elif args.cmd == "tag":
        from . import collection

        fields = [f.strip().lower() for f in args.fields.split(",") if f.strip()]
        bad = set(fields) - {"genre", "bpm", "key", "camelot"}
        if bad or ("key" in fields and "camelot" in fields):
            raise SystemExit("--fields takes genre,bpm,key,camelot (key OR camelot, not both)")
        out = collection.tag_from_db(args.folders or None, fields, args.min_score, args.use_my_genre, args.dry_run,
                                     args.multi, args.multi_ratio, args.max_genres)
        print(json.dumps(out, indent=2, ensure_ascii=False))
        say_if_nothing(out, args.dry_run)
    elif args.cmd == "untag":
        from . import collection

        out = collection.untag(args.folders or None, args.dry_run)
        print(json.dumps(out, indent=2, ensure_ascii=False))
        say_if_nothing(out, args.dry_run)
    elif args.cmd == "names":
        from . import names

        out = (names.undo if args.undo else names.write)(args.dry_run)
        print(json.dumps(out, indent=2, ensure_ascii=False))
        say_if_nothing(out, args.dry_run)
    elif args.cmd == "traktor":
        from . import library

        if args.undo:
            out = library.undo(args.nml, force=args.force)
        else:
            out = library.sync(args.nml, args.dry_run, update_genres=not args.smartlists_only,
                               make_smartlists=not args.no_smartlists, colors=not args.no_colors,
                               overwrite_colors=args.overwrite_colors,
                               color_min_confidence=args.color_min_confidence,
                               genres_from_analysis=args.genres_from_analysis)
        print(json.dumps(out, indent=2, ensure_ascii=False))
        if not args.undo:
            say_if_nothing(out, args.dry_run)
    elif args.cmd == "colors":
        from . import colors

        if args.action == "explain":
            out = colors.explain(args.nml, workers=args.workers)
            print(json.dumps(out, indent=2, ensure_ascii=False) if args.json else colors.explain_text(out))
            return
        if args.use and args.action not in ("train", "switch"):
            raise SystemExit("--use goes with switch or train: uv run dj-track-analyzer colors switch --use starter|both|mine|auto")
        if args.action == "switch":
            out = colors.set_mode(args.use) if args.use else colors.mode_status()
        elif args.action == "train":
            out = colors.train(args.nml, deep=not args.no_deep, workers=args.workers, use=args.use)
            if args.refresh_views:
                from . import analysis, tempo

                views = sorted(float(d.name[3:]) for d in analysis.HOME.glob("at-*") if (d / "collection.db").exists())
                for k, bpm in enumerate(views, 1):
                    log(f"[{k}/{len(views)}] refreshing the {bpm:g} BPM tempo view with the new model")
                    tempo.refresh(bpm)
                out["views_refreshed"] = views
        elif args.action == "guessed":
            out = colors.guessed(accept=args.accept, nml=args.nml)
        elif args.accept:
            raise SystemExit("--accept goes with guessed: uv run dj-track-analyzer colors guessed --accept \"<name>\"")
        elif args.action == "apply":
            out = colors.apply(args.nml, dry_run=args.dry_run, min_confidence=args.min_confidence or 0.0,
                               workers=args.workers)
        elif args.planned and not args.apply:
            raise SystemExit("--planned goes with --apply: uv run dj-track-analyzer colors review --apply --planned")
        elif (args.forget or args.keep) and not args.kept:
            raise SystemExit("--keep and --forget go with --kept: uv run dj-track-analyzer colors review --kept --keep \"<name>\"")
        elif args.kept:
            out = colors.kept(forget=args.forget, keep=args.keep, nml=args.nml)
        else:
            out = colors.review(apply=args.apply, dry_run=args.dry_run, min_gap=args.min_gap,
                                min_confidence=0.75 if args.min_confidence is None else args.min_confidence,
                                nml=args.nml, ask=sys.stdin.isatty() and not args.yes and not args.track and not args.planned,
                                only=args.track, planned=args.planned)
        print(json.dumps(out, indent=2, ensure_ascii=False))
        if args.action == "apply" or args.apply:
            say_if_nothing(out, args.dry_run)
    elif args.cmd == "hype":
        from . import hype

        if args.traktor:
            out = hype.to_traktor(args.nml, dry_run=args.dry_run, remove=args.remove, clean_comment2=args.clean_comment2,
                                   force=args.force)
            print(json.dumps(out, indent=2, ensure_ascii=False))
            say_if_nothing(out, args.dry_run)
            return
        out = hype.find(args.nml, least=args.least, colour=args.colour, bpm=args.bpm,
                        bpm_tolerance_pct=args.bpm_tolerance, key=args.key, gems=args.gems, limit=args.limit)
        print(json.dumps(out, indent=2, ensure_ascii=False) if args.json else hype.find_text(out))
    elif args.cmd == "set":
        from . import setplan

        setplan.main(args)
    elif args.cmd == "crates":
        from . import setplan

        setplan.main_crates(args)
    elif args.cmd == "tempo":
        from . import tempo

        tempo.main(args)
    elif args.cmd == "cues":
        from . import cues

        cues.main(args)
    elif args.cmd == "grids":
        from . import gridfix

        gridfix.main(args)
    elif args.cmd == "regenre":
        from . import collection

        out = collection.regenre()
        print(json.dumps(out, indent=2, ensure_ascii=False))
        say_if_nothing(out)
    elif args.cmd == "keys":
        from . import keys

        out = keys.run(args.rescan, args.workers, args.show)
        print(json.dumps(out, indent=2, ensure_ascii=False) if args.json else keys.report_text(out))
    elif args.cmd == "export":
        from . import collection

        collection.export_csv(Path(args.out) if args.out else collection.DEFAULT_CSV)
    elif args.cmd == "stats":
        from . import collection

        print(json.dumps(collection.summary(), indent=2, ensure_ascii=False))
    elif args.cmd == "mixes":
        from . import mixreport
        from .web import LOGS

        r = mixreport.report([Path(d).expanduser().resolve() for d in (args.logs or [])] or [LOGS])
        print(json.dumps(r, indent=2, ensure_ascii=False) if args.json else mixreport.text(r))
    elif args.cmd == "web":
        from . import web

        if args.export:
            web.export_file(args.export, args.logs)
        else:
            web.serve(args.host, args.port, args.logs, open_browser=not args.no_open)
    elif args.cmd == "hold":
        from . import collection

        if args.genre and args.colour:
            raise SystemExit("One at a time: --genre TEXT or --colour TEXT")
        if args.genre or args.colour:
            out = collection.hold_matching("genre" if args.genre else "colour", args.genre or args.colour,
                                           on=not args.release)
        elif args.release:
            raise SystemExit("--release goes with --genre TEXT or --colour TEXT")
        else:
            out = collection.holds_list()
        print(json.dumps(out, indent=2, ensure_ascii=False))
    elif args.cmd == "edit":
        from . import edit

        changes = {f: getattr(args, f) for f in edit.FIELDS if getattr(args, f) is not None}
        if not args.track:
            if changes or args.clear:
                raise SystemExit("Name the track: uv run dj-track-analyzer edit TEXT --colour Red")
            out = edit.listing()
        else:
            path = edit.find_track(args.track)
            try:
                out = (edit.edit(path, changes, args.clear, dry_run=args.dry_run, to_traktor=not args.no_traktor)
                       if changes or args.clear else edit.current(path))
            except ValueError as e:
                raise SystemExit(str(e))
        print(json.dumps(out, indent=2, ensure_ascii=False))
    elif args.cmd == "sync":
        from . import sync

        sync.main(args)
    else:
        ap.print_help()
