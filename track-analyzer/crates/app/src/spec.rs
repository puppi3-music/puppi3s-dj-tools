//! The commands and options of the CLI. Edited by hand since docs/RUST.md stage 15-6 (scripts/gen_cli_spec.py wrote
//! it from cli.py's parser before; until stage 15-9 removes cli.py it only reports where the two differ).

use crate::argparse::{Arg, Nargs, Parser, Ty};
use store::pyjson::Json;

#[rustfmt::skip]
pub fn parser(prog: &str) -> Parser {
    let mut ap = Parser::new(prog, Some("Local track analyzer"));
    ap.subparsers("cmd");
    {
        let p = ap.add_parser("setup", Some("download the style models"), None, None);
        p.add(Arg::flag(&["--no-maest"], "no_maest").help("skip the larger MAEST genre model"));
    }
    {
        let p = ap.add_parser("install", Some("install a tool the analyzer needs (Windows: Rubber Band's own build)"), None, None);
        p.add(Arg::pos("tool").choices(&["rubberband"]));
    }
    {
        let p = ap.add_parser("update", Some("install the newest release (keeps data/), or go back with --undo"), None, None);
        p.add(Arg::flag(&["--check"], "check").help("only say whether a newer release is out, and what's new"));
        p.add(Arg::flag(&["--undo"], "undo").help("go back to the version before the last update"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("show what would change, change nothing"));
    }
    {
        let _ = ap.add_parser("styles", Some("list the 400 Discogs style names and check dj_genres.json"), None, None);
    }
    {
        let p = ap.add_parser("analyze", Some("analyze one file and print JSON"), None, None);
        p.add(Arg::pos("file"));
        p.add(Arg::opt(&["--segments"], "segments").ty(Ty::Float).help("timeline segment length in seconds"));
        p.add(Arg::opt(&["--tracklist"], "tracklist").nargs(Nargs::Opt).konst(Json::Str("auto".into())).metavar("HISTORY.nml").help("for a recorded mix: check it against Traktor's history file of that session (default: found from the recording's date; when none is found, the mix is analysed without it)"));
        p.add(Arg::flag(&["--chapters"], "chapters").help("with --tracklist: YouTube chapter lines for the video's description (needs --offset), and the same from the audio's start for SoundCloud (the JSON's soundcloud)"));
        p.add(Arg::opt(&["--offset"], "offset").metavar("SECONDS").help("how far into the finished video the first track starts (14 or 0:14; read it off the video), for --chapters and --highlights times"));
        p.add(Arg::opt(&["--highlights"], "highlights").nargs(Nargs::Opt).ty(Ty::Int).default(Json::Int(0)).konst(Json::Int(2)).metavar("N").help("for a mix: suggest the N best stretches for short clips (default 2)"));
        p.add(Arg::opt(&["--clip-length"], "clip_length").ty(Ty::Float).default(Json::Float(40.0_f64)).metavar("SECONDS").help("length of each --highlights clip (default 40)"));
        p.add(Arg::opt(&["--clip-mood"], "clip_mood").ty(Ty::Float).default(Json::Float(0.0_f64)).metavar("LU").help("with --highlights: also favour clips that sound party / aggressive, worth up to this many LU of loudness (default 0: loudness and rise only; try 3)"));
        p.add(Arg::flag(&["--json-only"], "json_only").help("for a mix: leave out the readable summary after the JSON"));
        p.add(Arg::opt(&["--out"], "out").metavar("FILE.json").help("save the JSON in this file instead of printing it (replaced once the analysis is done)"));
        p.add(Arg::flag(&["--no-standalone"], "no_standalone").help("with --tracklist: don't look for standalone pieces (long blends that work as their own track)"));
        p.add(Arg::flag(&["--standalone-separate"], "standalone_separate").help("with --tracklist: tracks without a stem file are split into stems by Demucs over the stretch where they play, for the standalone pieces (slow; needs the stems extra)"));
        p.add(Arg::opt(&["--standalone-style"], "standalone_style").choices(&["blend", "clean"]).default(Json::Str("blend".into())).help("with --tracklist: how you mix, for the standalone pieces. blend (default: you blend most of the time): a track counts as playing up to 12 dB below its own level. clean (clean changes): up to 6 dB, so only blends with both tracks near full level count"));
        p.add(Arg::flag(&["--standalone-pairs-only"], "standalone_pairs_only").help("with --tracklist: measure only the two tracks of each change, not also the track before and after (then a run of 3+ tracks, or two that aren't neighbours, isn't seen)"));
        p.add(Arg::flag(&["--no-solo-rework"], "no_solo_rework").help("with --tracklist: don't look for solo reworks (one track alone, played changed: EQ, stems or re-arranged)"));
        p.add(Arg::opt(&["--start"], "start").metavar("HH:MM:SS").help("with --tracklist: when the recording started (read from Traktor's recording name if left out)"));
    }
    {
        let p = ap.add_parser("clips", Some("previews of a mix's clip suggestions from the finished video, then the chosen clips; `clips describe` for clips someone else made"), None, None);
        p.add(Arg::pos("analysis").help("the JSON from analyze --highlights N --offset M:SS"));
        p.add(Arg::opt(&["--video"], "video").required().help("the finished video the offset was read off"));
        p.add(Arg::opt(&["--pick"], "pick").nargs(Nargs::Plus).metavar("N").help("make these clips at full quality: suggestion numbers (1 4) or own ranges (7:35-8:15); without it: 720p previews of every suggestion"));
        p.add(Arg::opt(&["--previews"], "previews").metavar("DIR").help("folder for previews; they go in a subfolder named after the analysis (default: /tmp/clip-previews)"));
        p.add(Arg::opt(&["--out"], "out").metavar("DIR").help("where --pick clips go (default: next to the video)"));
        p.add(Arg::opt(&["--height"], "height").ty(Ty::Int).default(Json::Int(1440)).help("--pick clips' height in pixels (default 1440)"));
        p.add(Arg::opt(&["--bitrate"], "bitrate").default(Json::Str("16M".into())).help("--pick clips' video bitrate (default 16M)"));
        p.add(Arg::flag(&["--force"], "force").help("replace --pick clips that are already there"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("list what would be made, write nothing"));
    }
    {
        let p = ap.add_parser("clips-describe", None, Some("dj-track-analyzer clips describe"), Some("Clips someone else cut from the finished video: where each sits in the mix (found by its sound), the track playing, LUFS, rise, energy, and its own genre and moods, for the posts that go with them."));
        p.add(Arg::pos("analysis").help("the mix's JSON from analyze (with --tracklist for the track names)"));
        p.add(Arg::pos("files").nargs(Nargs::Plus).metavar("CLIP").help("the clip files (videos), or a folder of them"));
        p.add(Arg::opt(&["--recording"], "recording").help("the recording the analysis was made from (default: the file named in the JSON)"));
        p.add(Arg::opt(&["--offset"], "offset").metavar("SECONDS").help("how far into the finished video the first track starts, for video times (default: worked out from the JSON's clip suggestions, if it has video times)"));
        p.add(Arg::opt(&["--at"], "at").append().metavar("CLIP=TIME").help("place a clip by hand where its sound isn't found (repeat for several): clip number = its start in the video, e.g. 2=41:20 (a mix time if there's no offset)"));
        p.add(Arg::flag(&["--save"], "save").help("also keep the result in the analysis' JSON (shown on the page)"));
        p.add(Arg::flag(&["--json"], "json").help("print JSON instead of the readable lines"));
    }
    {
        let p = ap.add_parser("scan", Some("analyze a whole collection (resumable), save to database + spreadsheet"), None, None);
        p.add(Arg::pos("folders").nargs(Nargs::Star).help("folders (or files) to scan"));
        p.add(Arg::flag(&["--traktor"], "traktor").help("scan every track in every DJ app found (Traktor and Rekordbox; can be combined with folders)"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to Traktor's collection.nml (default: found automatically)"));
        p.add(Arg::opt(&["--exclude"], "exclude").append().default(Json::List(vec![])).metavar("FOLDER").help("leave this folder out (repeat for several)"));
        p.add(Arg::flag(&["--include-recordings"], "include_recordings").help("also scan Traktor's own mix recordings (skipped by default)"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("parallel analyzers (default: half your CPU cores, max 5)"));
        p.add(Arg::flag(&["--rescan"], "rescan").help("re-analyze files even if already scanned"));
        p.add(Arg::opt(&["--write-tags"], "write_tags").metavar("FIELDS").help("also write results into the files' tags, e.g. genre or genre,bpm,camelot (fields: genre,bpm,key,camelot)"));
        p.add(Arg::opt(&["--csv"], "csv").help("where to write the spreadsheet (default data/collection.csv)"));
    }
    {
        let p = ap.add_parser("tag", Some("write scanned genres (and optionally BPM/key) into your files' tags"), None, None);
        p.add(Arg::pos("folders").nargs(Nargs::Star).help("limit to these folders (default: everything scanned)"));
        p.add(Arg::opt(&["--fields"], "fields").default(Json::Str("genre".into())).help("genre (default), or e.g. genre,bpm,camelot  (fields: genre,bpm,key,camelot)"));
        p.add(Arg::opt(&["--min-score"], "min_score").ty(Ty::Float).default(Json::Float(0.0_f64)).help("skip tracks whose genre score is below this (e.g. 0.2)"));
        p.add(Arg::flag(&["--use-my-genre"], "use_my_genre").help("write your trained genres instead, where one fits (the Setup tab's genre switch on Both or Mine does this always)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("show what would change without touching any file"));
        p.add(Arg::flag(&["--multi"], "multi").help("also add close runner-up genres, e.g. \"Acid Trance; Hard Trance\""));
        p.add(Arg::opt(&["--multi-ratio"], "multi_ratio").ty(Ty::Float).default(Json::Float(0.7_f64)).help("a runner-up needs at least this share of the top score (default 0.7)"));
        p.add(Arg::opt(&["--max-genres"], "max_genres").ty(Ty::Int).default(Json::Int(3)).help("most genres per track with --multi (default 3)"));
    }
    {
        let p = ap.add_parser("untag", Some("restore the genre/BPM/key tags files had before tagging"), None, None);
        p.add(Arg::pos("folders").nargs(Nargs::Star));
        p.add(Arg::flag(&["--dry-run"], "dry_run"));
    }
    {
        let p = ap.add_parser("names", Some("copy the DJ app's artist and title into files whose tags have none (only empty fields)"), None, None);
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("show what would change without touching anything"));
        p.add(Arg::flag(&["--undo"], "undo").help("take the names this wrote out of the files again"));
    }
    {
        let p = ap.add_parser("traktor", Some("put tagged genres into Traktor's collection and create genre Smartlists"), None, None);
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml (default: newest Traktor folder in Documents/Native Instruments; on Windows also the real and OneDrive Documents folders)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("show what would change without touching anything"));
        p.add(Arg::flag(&["--smartlists-only"], "smartlists_only").help("only (re)create the Smartlists, don't update genres"));
        p.add(Arg::flag(&["--no-smartlists"], "no_smartlists").help("only update genres in the collection"));
        p.add(Arg::flag(&["--undo"], "undo").help("restore collection.nml from before the last run"));
        p.add(Arg::flag(&["--genres-from-analysis"], "genres_from_analysis").help("genres straight from the analysis (as tag --multi picks them), leaving the files' tags alone"));
        p.add(Arg::flag(&["--force"], "force").help("with --undo: restore even if Traktor changed the collection since (loses those changes)"));
        p.add(Arg::flag(&["--no-colors"], "no_colors").help("don't set predicted colours"));
        p.add(Arg::flag(&["--overwrite-colors"], "overwrite_colors").help("also replace colours you set yourself (not recommended)"));
        p.add(Arg::opt(&["--color-min-confidence"], "color_min_confidence").ty(Ty::Float).default(Json::Float(0.0_f64)).help("only set predicted colours at or above this confidence"));
    }
    {
        let p = ap.add_parser("colors", Some("learn your Traktor colour scale from tracks you've coloured"), None, None);
        p.add(Arg::pos("action").choices(&["train", "review", "explain", "apply", "guessed", "switch"]).help("train: learn your scale. switch: which model colours your tracks, as the Setup tab's switch shows it (with --use: change it, no training). review: tracks that disagree with their colour (--apply recolours the clearest ones in Traktor). explain: what each colour means in your collection. apply: scan new Traktor tracks and colour the uncoloured ones. guessed: the colours apply / traktor wrote that nobody has checked (train leaves them out)"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("parallel workers for the deep listening pass"));
        p.add(Arg::flag(&["--no-deep"], "no_deep").help("skip the MAEST/mood features (faster, less accurate)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("apply / review --apply: show which colours would be set, change nothing"));
        p.add(Arg::opt(&["--min-confidence"], "min_confidence").ty(Ty::Float).help("apply: only set predicted colours at or above this confidence (0-1, default 0). review --apply: only recolour tracks at or above it (default 0.75)"));
        p.add(Arg::flag(&["--apply"], "apply").help("review: recolour the tracks over the thresholds in Traktor (Traktor closed; backup + traktor --undo)"));
        p.add(Arg::flag(&["--yes"], "yes").help("review --apply: recolour every track over the thresholds without asking about each one"));
        p.add(Arg::opt(&["--min-gap"], "min_gap").ty(Ty::Float).default(Json::Float(2.5_f64)).help("review --apply: only recolour tracks this many colours away from yours or more (default 2.5)"));
        p.add(Arg::opt(&["--track"], "track").append().metavar("PATH").help("review --apply: recolour only this track (its full path, as review lists it), whatever the thresholds, without asking; repeat for several"));
        p.add(Arg::flag(&["--planned"], "planned").help("review --apply: write what's marked on the web page's Colours tab (approved tracks recoloured, kept ones on the keep-always list)"));
        p.add(Arg::opt(&["--use"], "use").choices(&["starter", "both", "mine", "auto"]).help("switch (no training) or train (afterwards): set the Setup tab's colour switch: starter = the starter model shipped with the app; both = a mix of yours and the starter's (the share of yours measured best on your tracks); mine = yours only; auto (the default) = the lowest error measured on your tracks"));
        p.add(Arg::flag(&["--refresh-views"], "refresh_views").help("train: afterwards redo every tempo view's colours with the new model (tempo refresh)"));
        p.add(Arg::flag(&["--kept"], "kept").help("review: list the tracks you answered [k]eep always for (review --apply skips them)"));
        p.add(Arg::opt(&["--keep"], "keep").metavar("TEXT").help("review --kept: add the coloured tracks whose path contains TEXT to the keep-always list"));
        p.add(Arg::opt(&["--forget"], "forget").metavar("TEXT").help("review --kept: take tracks whose path contains TEXT off the keep-always list"));
        p.add(Arg::opt(&["--accept"], "accept").metavar("TEXT").help("guessed: these guessed colours are right, learn from them: the tracks whose path contains TEXT (at most 10), or `all`"));
        p.add(Arg::flag(&["--json"], "json").help("explain: print JSON instead of tables"));
    }
    {
        let p = ap.add_parser("hype", Some("find tracks by how hype they are (1-10), optionally write it to Traktor's Comment"), None, None);
        p.add(Arg::flag(&["--least"], "least").help("least hype (chill) first"));
        p.add(Arg::opt(&["--colour", "--color"], "colour").help("only this colour (yours, else predicted)"));
        p.add(Arg::opt(&["--bpm"], "bpm").ty(Ty::Float).help("only tracks near this BPM"));
        p.add(Arg::opt(&["--bpm-tolerance"], "bpm_tolerance").ty(Ty::Float).default(Json::Float(4.0_f64)).help("BPM window in %% (default 4)"));
        p.add(Arg::opt(&["--key"], "key").help("only tracks that mix with this Camelot key, e.g. 8A"));
        p.add(Arg::flag(&["--gems"], "gems").help("hype 8+ but rated 4 stars or less, or played at most once"));
        p.add(Arg::opt(&["--limit"], "limit").ty(Ty::Int).default(Json::Int(25)));
        p.add(Arg::flag(&["--traktor"], "traktor").help("write 'Hype NN' into Comment (Traktor closed)"));
        p.add(Arg::flag(&["--remove"], "remove").help("with --traktor: take the Hype part out of Comment again"));
        p.add(Arg::flag(&["--clean-comment2"], "clean_comment2").help("with --traktor: only take old 'Hype NN' out of Comment 2 (your own text there stays)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("with --traktor: show what would change"));
        p.add(Arg::flag(&["--force"], "force").help("with --traktor: write even though Traktor is set to write tags into your files"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::flag(&["--native"], "native").help("use the normal library even while a tempo view is loaded"));
        p.add(Arg::flag(&["--json"], "json").help("print JSON instead of a table"));
    }
    {
        let p = ap.add_parser("set", Some("plan a set along an arc of colour (hard ↔ pretty) and hype, with keys that mix"), None, None);
        p.add(Arg::opt(&["--arc"], "arc").default(Json::Str("warmup".into())).help("warmup (default), peak, journey, closing, mine (learned from your Traktor History), or points like Magenta/3,Red/9,Violet/6 (colour/hype, evenly spaced)"));
        p.add(Arg::opt(&["--tracks"], "tracks").ty(Ty::Int).default(Json::Int(20)).help("how many tracks (default 20)"));
        p.add(Arg::opt(&["--tempo"], "tempo").ty(Ty::Float).help("plan with colours and hype as heard at this BPM (its tempo view; you play every track there)"));
        p.add(Arg::opt(&["--bpm-step"], "bpm_step").ty(Ty::Float).help("each next track within this many %% of the last one's BPM"));
        p.add(Arg::opt(&["--bpm"], "bpm").help("only tracks in this BPM range, e.g. 124-132 (with --bpm-step: the set's BPM rises from the first to the second)"));
        p.add(Arg::opt(&["--genre"], "genre").help("only tracks with this genre (any of their top three)"));
        p.add(Arg::opt(&["--playlist"], "playlist").help("only tracks in this Traktor playlist (your crate)"));
        p.add(Arg::opt(&["--min-stars"], "min_stars").ty(Ty::Int).help("only tracks rated this many stars or more"));
        p.add(Arg::opt(&["--start"], "start").metavar("TEXT").help("open with the track matching TEXT"));
        p.add(Arg::opt(&["--end"], "end").metavar("TEXT").help("end with the track matching TEXT"));
        p.add(Arg::opt(&["--exclude"], "exclude").append().metavar("TEXT").help("leave out tracks matching TEXT (repeatable)"));
        p.add(Arg::flag(&["--traktor"], "traktor").help("also write the set as a playlist in Traktor's 'Sets (Track Analyzer)' folder (Traktor closed)"));
        p.add(Arg::opt(&["--name"], "name").help("with --traktor: the playlist's name (default 'Set <date> <arc>'); a playlist of that name in the folder is replaced"));
        p.add(Arg::opt(&["--remove"], "remove").metavar("NAME").help("take the playlist NAME out of the 'Sets (Track Analyzer)' folder again"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("with --traktor / --remove: show what would change"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::flag(&["--json"], "json").help("print JSON instead of a table"));
    }
    {
        let p = ap.add_parser("crates", Some("warm-up, peak and closing crates from colour and hype, optionally as Traktor playlists"), None, None);
        p.add(Arg::opt(&["--tempo"], "tempo").ty(Ty::Float).help("use colours and hype as heard at this BPM (its tempo view); playlists get ' @<BPM>' in their name"));
        p.add(Arg::opt(&["--warmup-max-hype"], "warmup_max_hype").ty(Ty::Int).default(Json::Int(5)).help("Warm-up: Green…Magenta with hype up to this (default 5)"));
        p.add(Arg::opt(&["--peak-min-hype"], "peak_min_hype").ty(Ty::Int).default(Json::Int(8)).help("Peak: Red…Yellow with hype from this (default 8)"));
        p.add(Arg::opt(&["--closing-min-hype"], "closing_min_hype").ty(Ty::Int).default(Json::Int(6)).help("Closing: Blue…Magenta with hype from this (default 6)"));
        p.add(Arg::opt(&["--bpm"], "bpm").help("only tracks in this BPM range, e.g. 124-132"));
        p.add(Arg::opt(&["--genre"], "genre").help("only tracks with this genre (any of their top three)"));
        p.add(Arg::opt(&["--playlist"], "playlist").help("only tracks in this Traktor playlist"));
        p.add(Arg::opt(&["--min-stars"], "min_stars").ty(Ty::Int).help("only tracks rated this many stars or more"));
        p.add(Arg::opt(&["--exclude"], "exclude").append().metavar("TEXT").help("leave out tracks matching TEXT (repeatable)"));
        p.add(Arg::opt(&["--limit"], "limit").ty(Ty::Int).default(Json::Int(15)).help("tracks shown per crate (all are written; default 15)"));
        p.add(Arg::flag(&["--traktor"], "traktor").help("write the crates as playlists in Traktor's 'Crates (Track Analyzer)' folder (Traktor closed); re-running replaces them"));
        p.add(Arg::flag(&["--remove"], "remove").help("take the crate playlists (of --tempo's view, if given) out again"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("with --traktor / --remove: show what would change"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::flag(&["--json"], "json").help("print JSON instead of tables"));
    }
    {
        let p = ap.add_parser("tempo", Some("your catalogue as heard at one tempo with key lock (default 145 BPM)"), None, None);
        p.add(Arg::pos("action").choices(&["scan", "report", "export", "nml", "load", "native", "refresh", "status"]).help("scan: analyse every track stretched to --bpm (cached, resumable). report: what changes. export: the view's spreadsheet. nml: a standalone collection.nml of the view. load: switch Traktor to the view (Traktor closed). native: switch back. refresh: redo genres/colours/hype from the cache. status"));
        p.add(Arg::opt(&["--bpm"], "bpm").ty(Ty::Float).default(Json::Float(145.0_f64)).help("the tempo you play at (default 145)"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("scan: parallel analyzers (default: half your CPU cores, max 5)"));
        p.add(Arg::flag(&["--rescan"], "rescan").help("scan: analyse again even if cached"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to Traktor's collection.nml"));
        p.add(Arg::opt(&["--out"], "out").help("export / nml: where to write (default data/at-<bpm>/)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("load / native: show what would change"));
        p.add(Arg::flag(&["--force"], "force").help("load: even while Traktor is set to write tags to your files"));
        p.add(Arg::flag(&["--lexicon"], "lexicon").help("load / native: switch Lexicon too (Lexicon open, Settings → Integrations → Local API on)"));
        p.add(Arg::opt(&["--limit"], "limit").ty(Ty::Int).default(Json::Int(15)).help("report: tracks per list"));
        p.add(Arg::flag(&["--json"], "json").help("report: print JSON"));
    }
    {
        let p = ap.add_parser("cues", Some("cue points and a mix loop per track, learned from the cues you set yourself"), None, None);
        p.add(Arg::pos("action").choices(&["train", "scan", "show", "apply", "switch"]).help("train: learn from your own cues (listens to the cued tracks first). switch: which model suggests, as the Setup tab's switch shows it (with --use: change it). scan: listen to every track with a beat grid. show: suggestions for one track. apply: write the cues you approved in the web page into Traktor (Traktor closed)"));
        p.add(Arg::pos("track").nargs(Nargs::Opt).help("show: part of the track's file name"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("parallel listeners (default: half your CPU cores, max 5)"));
        p.add(Arg::flag(&["--rescan"], "rescan").help("scan: listen again even if measured"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("apply: show what would be written, change nothing"));
        p.add(Arg::opt(&["--use"], "use").choices(&["starter", "both", "mine", "auto"]).help("switch (no training) or train (afterwards): set the Setup tab's cue switch: starter = the starter model shipped with the app; both = a mix of yours and the starter's (the share of yours measured best on your tracks); mine = yours only; auto (the default) = the lowest error measured on your tracks"));
    }
    {
        let p = ap.add_parser("grids", Some("check that Traktor's beat grids sit on the kicks, and move the ones you approve"), None, None);
        p.add(Arg::pos("action").choices(&["check", "show", "apply"]).help("check: measure every track with a beat grid (cached). show: one track's measurement and its stem file. apply: move the grids you approved in the web page, with your cues (Traktor closed)"));
        p.add(Arg::pos("track").nargs(Nargs::Opt).help("show: part of the track's file name"));
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("check: parallel workers (default: half your CPU cores, max 6)"));
        p.add(Arg::flag(&["--rescan"], "rescan").help("check: measure again even if measured"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("apply: show what would be written, change nothing"));
    }
    {
        let _ = ap.add_parser("regenre", Some("recompute the genres of scanned tracks from the cache (after editing dj_genres.json)"), None, None);
    }
    {
        let p = ap.add_parser("keys", Some("MusicalKeyCNN's key for scanned tracks without one, compared with Essentia's and Traktor's keys"), None, None);
        p.add(Arg::flag(&["--rescan"], "rescan").help("measure every track again, not only those without a CNN key"));
        p.add(Arg::opt(&["--workers"], "workers").ty(Ty::Int).help("tracks measured at once (default: all cores but two)"));
        p.add(Arg::opt(&["--show"], "show").ty(Ty::Int).default(Json::Int(20)).help("how many least confident CNN keys to list (default 20)"));
        p.add(Arg::flag(&["--json"], "json").help("print JSON instead of the report"));
    }
    {
        let p = ap.add_parser("export", Some("write the scanned collection to a CSV spreadsheet"), None, None);
        p.add(Arg::pos("out").nargs(Nargs::Opt));
        p.add(Arg::flag(&["--native"], "native").help("use the normal library even while a tempo view is loaded"));
    }
    {
        let p = ap.add_parser("stats", Some("summary of the scanned collection"), None, None);
        p.add(Arg::flag(&["--native"], "native").help("use the normal library even while a tempo view is loaded"));
    }
    {
        let p = ap.add_parser("train", Some("train your own genres from a folder (the Setup tab's Learn your genres)"), None, None);
        p.add(Arg::pos("folder").nargs(Nargs::Opt).help("one subfolder or .m3u8 playlist per genre, 20-50 example tracks each"));
        p.add(Arg::flag(&["--by-tag"], "by_tag").help("the folder's files are grouped by the genre in their own tags (ID3 etc.) instead of by subfolder; subfolders are searched too"));
        p.add(Arg::opt(&["--traktor-playlist"], "traktor_playlist").append().metavar("PLAYLIST").help("learn from Traktor playlists instead: each is a genre named after it (repeat for each, at least 2; in folders as \"DJ / Hyperpop\")"));
        p.add(Arg::opt(&["--traktor-genre"], "traktor_genre").append().metavar("GENRE").help("learn from Traktor's Genre field instead: the tracks with this genre (repeat for each genre, at least 2)"));
        p.add(Arg::opt(&["--use"], "use").choices(&["starter", "both", "mine"]).help("the Setup tab's genre switch: starter = built-in genres only; both = yours where one fits, built-in elsewhere; mine = the nearest of yours on every track"));
    }
    {
        let p = ap.add_parser("web", Some("browse everything in a local web page (also holds, cue approvals, loop samples)"), None, None);
        p.add(Arg::opt(&["--host"], "host").default(Json::Str("127.0.0.1".into())));
        p.add(Arg::opt(&["--port"], "port").ty(Ty::Int).default(Json::Int(8766)));
        p.add(Arg::opt(&["--logs"], "logs").append().metavar("FOLDER").help("folder with saved JSON output, e.g. analyze results of mixes (default logs/; repeat for several)"));
        p.add(Arg::flag(&["--no-open"], "no_open").help("don't open the browser"));
        p.add(Arg::opt(&["--export"], "export").metavar("FILE.html").help("save a read-only snapshot of the page as one HTML file instead of serving it"));
    }
    {
        let p = ap.add_parser("mixes", Some("what your analysed recorded mixes add up to: keys Traktor may have wrong, mood as played vs the tempo view, your sets by fifth, key changes"), None, None);
        p.add(Arg::opt(&["--logs"], "logs").append().metavar("FOLDER").help("folder with the saved mix analyses (default logs/; repeat for several)"));
        p.add(Arg::flag(&["--json"], "json").help("print the report as JSON"));
    }
    {
        let p = ap.add_parser("hold", Some("keep tracks' genre or colour as they are when writing to files, Traktor or Lexicon"), None, None);
        p.add(Arg::opt(&["--genre"], "genre").metavar("TEXT").help("hold the genre of the scanned tracks whose path contains TEXT"));
        p.add(Arg::opt(&["--colour", "--color"], "colour").metavar("TEXT").help("hold the colour of the scanned tracks whose path contains TEXT"));
        p.add(Arg::flag(&["--release"], "release").help("with --genre/--colour: take those tracks off the hold list"));
    }
    {
        let p = ap.add_parser("edit", Some("set a track's colour, key, genre, hype or BPM by hand (into Traktor too)"), None, None);
        p.add(Arg::pos("track").nargs(Nargs::Opt).help("the track's path, or text in it (one match); none = list the tracks edited by hand"));
        p.add(Arg::opt(&["--colour", "--color"], "colour").help("Red … Magenta, or 1-7"));
        p.add(Arg::opt(&["--key"], "key").help("Camelot (8A) or a key like Am, F#, Eb minor"));
        p.add(Arg::opt(&["--genre"], "genre").help("genre (held, so tag / traktor / tempo load keep it)"));
        p.add(Arg::opt(&["--hype"], "hype").help("1-10 (kept when hype is scored again)"));
        p.add(Arg::opt(&["--bpm"], "bpm").help("whole BPM the analyzer uses; Traktor's own BPM and grid stay"));
        p.add(Arg::opt(&["--clear"], "clear").append().choices(&["colour", "genre", "hype", "bpm"]).default(Json::List(vec![])).help("back to the analysis (colour: off the keep-always list); repeat for several"));
        p.add(Arg::flag(&["--no-traktor"], "no_traktor").help("change the analyzer only, not Traktor"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("show what would change, write nothing"));
    }
    {
        let p = ap.add_parser("sync", Some("everything into your DJ app in one go: genres, colours, hype, cues, grid fixes, crates"), None, None);
        p.add(Arg::opt(&["--nml"], "nml").help("path to collection.nml (Traktor; Rekordbox uses the Setup tab's database)"));
        p.add(Arg::flag(&["--dry-run"], "dry_run").help("preview each step, write nothing"));
        p.add(Arg::opt(&["--only"], "only").help("comma-separated steps: tracks,genres,hype,cues,grids,crates,samples (with --copy: tracks,genres,colours,cues,grids,playlists,samples)"));
        p.add(Arg::flag(&["--copy"], "copy").help("copy the other DJ app's library (Traktor <-> Rekordbox) into the chosen one: tracks, genres, colours, hot cues, grids, playlists, samples; with --undo: undo the last copy"));
        p.add(Arg::flag(&["--undo"], "undo").help("put back the library from before the last sync"));
        p.add(Arg::flag(&["--force"], "force").help("with --undo: restore even if your DJ app changed the library since"));
        p.add(Arg::flag(&["--json"], "json").help("full result as JSON"));
    }
    ap
}
