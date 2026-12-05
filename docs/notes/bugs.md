# Bugs found and fixed: don't reintroduce

Detail moved out of CLAUDE.md so it loads only when needed. Code is the source of truth.
The Python files and functions named here are 1.x's: CLAUDE.md's table has the Rust files, and a Rust function
names the Python one it ports in its doc comment (`grep -rn resolve_audio crates/`).

- MAEST graph input is `melspectrogram`, NOT Essentia's default `serving_default_melspectrogram`: pass `input=`
  explicitly (`maest_input_name()`). Outputs: `PartitionedCall/Identity_13` = 519 predictions,
  `PartitionedCall/Identity_7` = layer-7 embeddings (768).
- Tag writes change file size/mtime → cache keys are re-keyed (`_rekey_cache`) so analysis isn't lost. For edits
  by Traktor, other taggers or file sync, a key miss falls back to the same path + `ver` = CACHE_VERSION + duration
  within 0.25 s of mutagen's audio length (`_recover_key`; mutagen vs decoded differ ≤ 0.05 s in practice).
  `analysis.prune_cache` (start of `scan` / `tempo scan`, before workers) drops emb/deep rows nothing can reach:
  other versions, gone-for-good files, older keys once the current key has a row, Syncthing conflict copies
  (`never_read` = `collection.sync_conflict`) and decomposed spellings of a path whose composed one has rows; a file
  whose current key has no row keeps its old ones for recovery. Recordings run through `analyze` keep theirs
  (2026-10-25: 383 native rows → 469 tracks + 10 recordings, 14 at-145, all 469 tracks still hit).
- `refine_bpm` (line fit through the beat grid) was REMOVED: off-grid beats in breakdowns were counted as beats and
  pushed tempos up to 5 BPM high. Vs Traktor on 80 tracks: raw 96% within 1 BPM, with the fit 50%. A robust
  re-anchored fit was no better.
- Colour confidence used to be 1 − 2·|pos − round(pos)|, which gave the model's hedges (pos ≈ 4.0) confidence 1.0.
- Smartlist exclusions match the other genre's full name ("Techno" excludes "Melodic House & Techno").
- `scan --write-tags`: Traktor's BPM/key must be attached to the row before tags are written.
- `store_traktor_info` clears Traktor's BPM/key on rows Traktor no longer lists (else a stale value wins in BPM_SQL).
- `save_row` is `INSERT OR REPLACE` over `NAMES`: columns not in the scan result are wiped until recomputed
  (view-only `source_bpm`/`native_color_position`; `hype` is in `KEEP_ON_RESCAN`).
- NFC vs NFD paths create duplicate rows (`_drop_decomposed_duplicates`). Syncthing `*.sync-conflict-*` copies are
  skipped by `scan` (and earlier rows dropped). >2-channel files (Essentia's AudioLoader rejects them) are mixed down to
  stereo by PyAV's resampler (`decode`; = the `ffmpeg -ac 2` bits). Rows for files that are gone are dropped by every scan unless they're on
  a drive that isn't mounted (/Volumes/<disk>; Linux /media, /run/media, /mnt via ismount). `nfc()` composes a
  path on macOS always, on Linux only if that spelling exists (ext4 compares bytes).
- `scan` recomputes hype after analysing anything (it's a rank within the collection), and on any scan (even with nothing new: the early return too) while no track has hype yet (a first scan used to leave the column empty until `hype` ran); `hype` is also kept on rescan.
- `refresh_predictions` clears a track's prediction when the current model can't place it (no stale colours).
- `stretch` writes 32-bit float WAV for Rubber Band (16-bit input clipped peaks above full scale; R3 output then
  differs in phase only: style scores ±0.004, same key, LUFS ±0.001). (Measured with R3; the scan uses R2 since 2026-11-12, the player still R3.)
- Edge fades (`web.EDGE_FADE` = 64 samples, gain √(n/64) in, mirrored out; pads and saved samples): copied from a
  Traktor 4 Remix Deck capture (drag the track's title from a deck with an active loop onto a cell → 16-bit WAV in
  Browser.Dir.Loops, exact loop length, no tail, NML LOOPINFO ORIGINAL_LOOP_SIZE). Ours then matches that capture
  within 2 16-bit steps. Without them a loop ending at full level clicked in Traktor (deck loop and Remix Deck, any
  sample rate, perfect BPM/grid; a 0.5 s tail also fixed it). `saved_sample.format` 2 = with fades (comment ", edge
  fades"); older samples no longer count as saved.
- Traktor's MP3 timeline (`traktor.audio_offset`): Traktor time = decoded time (ffmpeg = Essentia, checked to the
  sample) + 1152 if the MP3 has a Xing/Info frame (`_mp3_info_frame`) + round(ffmpeg start_time × sr) (the LAME delay
  ffmpeg skips). Verified to the sample with quantized Remix Deck captures (16-bit, edge fades, clipped at 1.0, else
  identical to the decode) of one track per kind: 2257 (413 MP3s, LAME 3.100 and Lavc/Lavf), 1152 (31), 1681 (5),
  0 (19, and FLAC). m4a with an edit list (AAC priming; ffmpeg trims it): minus its length (-1024 for an ffmpeg-made
  AAC), Traktor plays it that much earlier. Seen on one track only: its grid (right by eye in Traktor) read +18 ms and
  its NUO 4.1.4 stem -23.2 ms with 0, both on (-5 ms, 0) with -1024. Negative offsets cut from the front instead of
  padding; `traktor.offset_key` adds them to the bars/wave/gridcheck cache keys (old MP3/FLAC keys unchanged).
  Onset matching against Traktor's Transients files (version byte, uint32 count, records <f8 time s,
  <f4, <f4>) agreed only on average: periodic onsets make single tracks ambiguous; don't use it per track.
  Used everywhere audio meets Traktor's grid: loop cuts (`_render_loop`, `saved_sample.format` 3), cue bars and
  waveform (`cues._on_traktor_time`, BARS_VERSION bars-2 / wave-2), the page's player (`web.deck_audio`: MP3s with an
  offset are served as a 24-bit FLAC copy with the offset in front, data/deck-audio, last 6 kept, ≈5 s to make).
- Smooth loop point (`web._render_loop`, `?smooth=1` / save `smooth`, page checkbox in localStorage `ta-smooth-loop`):
  the last SMOOTH_MS (5) raised-cosine crossfaded with the whole samples just before the start; all other samples
  identical to the exact cut; `saved_sample.smooth`, comment ", 5 ms crossfade". User heard a faint click at a clean
  (0.025 step) loop point in the page and in Traktor's Remix Deck, 2026-10-24.
- Loop cuts (`web._cut`, page loops and saved samples): `-ss` straight to the loop start starts the MP3 decoder cold and
  its first ~660 samples (15 ms) came out wrong, a click every time round. Decode from 0.5 s earlier and cut with an
  output `-ss`: identical to the whole decoded track (0 diff, MP3 + FLAC, also at 0.2 s).
- LoudnessEBUR128 (Essentia, so also our bit-identical Rust copy) reads 96 kHz as silence (-70 LUFS, range 0) and 192 kHz
  ~3 LU loud; 22.05-88.2 kHz are right. `analysis.loudness` resamples above `LOUDNESS_MAX_SR` (88.2k) to 48 kHz first
  (`resample_medium`). Found on a 96 kHz Traktor recording (2026-10-31); no collection track was affected.
- `mix_suggestions` same genre = exact genre name (genre/genre_2/my_genre, the columns it always searched), as the Smartlists; `search(genre=)`
  stays a substring search over genres, styles and the genre tag.
- `label_scores` looped over `set(e) | set(m)` and summed the EffNet/MAEST ratio over a set: string hashes are random
  per process, so MAEST-only styles' scores changed in their last bits from run to run, and exactly tied scores in
  `top_styles` came out in a random order. Fixed order now: EffNet's classes, then MAEST's (docs/RUST.md stage 4).
- Backups within one second (`_save`, `set_setting`; Python and Rust alike): the `-n` loop skips a name whose
  `.restored` exists (undo freed it; reusing it made the newest backup sort before an older `-2`), and `undo` sorts
  `-n` as a number (`_backup_order`; by string, `-10` came before `-9`). Either one made undo restore the wrong
  file (2026-11-28; `tests/test_backup_names.py`).
- Rekordbox `_grids` (Python and Rust alike): two djmdContent rows with one FolderPath (a duplicate in the collection)
  kept only the later row's cues: the earlier row's id still pointed at its own dict, no longer in the result. Now one
  entry with the cues of both; the later row's grid wins unless it has none and the earlier one has (2026-11-28;
  `test_grids_merge_tracks_sharing_a_path`, `--steps rb`'s odd copy).
- Rekordbox `sync` with smart playlists (Python and Rust alike): replacing the "Genres (Track Analyzer)" folder
  failed on a real library with `ValueError: Playlist with ID ... not found`: Rekordbox 7 leaves playlists out of
  masterPlaylists6.xml, and pyrekordbox's `MasterPlaylistXml.remove` raises for a missing node. A playlist not in
  the file is now skipped (`_open_write`'s lenient remove; `rbwrite::delete_playlist`) (2026-11-28;
  `test_sync_replaces_smartlists_missing_from_the_playlist_file`, `--steps rb` writers).
- pyrekordbox's change tracking is one switch for the whole process: an error inside `delete_playlist` (above) left
  it off, so every later write in the same process (the web server) bumped no USN and set no `updated_at`.
  `_write` turns it back on before and after each write (2026-11-28; `test_tracking_back_on_after_a_failed_write`).
- Rekordbox write clock: SQLAlchemy keeps the default/onupdate callable it first ran, so a clock swapped per write
  stamped every later write with the first one's time; the columns now get one callable (`_column_now`) that reads
  the write in progress. pyrekordbox's `datetime_to_str` writes "2026-11-28 1 +00:00" for a time on a whole second
  (no fraction in isoformat, then 9 characters cut): `write_clock` never hands out microsecond 0 (2026-11-28).
- rusqlite's bundled SQLite has foreign keys on by default, pyrekordbox's sqlcipher3 off: `rekordbox::open` turns
  them off (a schema with FK declarations failed with "foreign key mismatch") (2026-11-28).
- `write_cues`: a djmdCue row with no InMsec on a planned track made the cue lookup raise (`None + shift`), so the
  whole cue write failed. Rows with no time are skipped there, as `_grids` already skips them (2026-11-28;
  `test_write_cues_steps_over_a_cue_with_no_time`, both sides; `--steps rb` writers plant one).
- Grid writes rebuilt the ANLZ files with pyrekordbox's parse + build: an exported .EXT's garbled (XOR-masked) PSSI
  was written back unmasked, and a file header past 28 bytes made the build raise after master.db was already
  edited. Both sides now splice: the PQTZ section swapped, PQT2 taken out, every other byte kept; a file it can't
  rebuild counts as not analysed (2026-11-28; `tests/test_anlz_splice.py`, both sides; on the 526 real .DAT files
  the splice and pyrekordbox's build give the same bytes).
- `sync_tracks`' added tracks got DateCreated / StockDate from the wall clock: `_pyrekordbox_clock` swapped
  `datetime.datetime` in pyrekordbox but not `datetime.date`, so a write's day could differ from its time stamps
  (a write at midnight, or under `fixed()`). The write's own day now, on both sides (2026-11-28).

- **Rust reads left master.db-wal/-shm behind (2026-11-28, stage 10b-2b).** crates/library opened master.db read-only
  for reads; master.db is in WAL mode, and a read-only connection can't remove the -wal and -shm it made when it
  closes. sync_tracks reads right before its backup, so the backup took an empty -wal and a -shm along (and undo
  would have put them back). Reads now open read-write with `PRAGMA query_only`, as pyrekordbox's do.
  Test: `test_read_leaves_no_wal_files` (both sides).

- **unload's "kept your change" lines named colours out of range (2026-11-28, stage 11b).** `show` did
  `COLOR_NAMES[int(v) - 1]` for any digit string: a COLOR of "0" (set by another tool) showed as Magenta, "8" or
  more raised IndexError and the whole unload failed, and "²" (a digit, not a decimal) raised ValueError. Now only
  1-7 (`isdecimal()`) get a name, anything else is shown as it is. Test: `tests/test_tempo_unload_colours.py`
  (both sides).
- **A mix track's speed hung on an inf or negative BPM (2026-11-28, stage 12a-1a).** `tracklist._speed` halved
  or doubled played / own BPM until it sat in 0.7-1.4: a Traktor BPM of `inf` (float() takes it) made the ratio 0
  and a negative one made it negative, and the doubling loop never ended, so `analyze --tracklist` hung. A NaN BPM
  gave a NaN speed, which `_off_key` then failed on (int(round(nan))). Now anything but a positive finite ratio is
  no speed. Test: `tests/test_tracklist_speed_ties.py` (both sides).
- **Tied styles in a mix track's "mixing" line came out in a build-dependent order (2026-11-28, stage 12a-1a).**
  `mixing_effect` took numpy's default argsort (introsort, not stable) over 400 styles, so styles with the same
  change could be named in a different order by another numpy version or CPU. Now a stable sort: ties in class
  order (the highest index first among the ups, as the reversed order gives). Same test.
- **One odd attribute in a Traktor history file stopped the whole mix lookup (2026-11-29, stage 12b-1).**
  `read_history` read STARTDATE, DURATION, DECK and BPM outside its `try`, which caught only `ValueError` (a
  date past 9999 raises `OverflowError`), and `find_history` caught only `ParseError`. So one unreadable value, a
  NaN/inf/huge DURATION (later in `_overlap`), an unreadable file or a folder named like one in History stopped
  `analyze --tracklist auto` with a traceback. The same held for impossible dates in a name: `Recording_2026-13-01_…`
  (`recording_start`) or `history_2026y02m30d_…` (`find_history`) raised `ValueError`. Now such a play is left out,
  a bad BPM reads as none, an impossible name date is no date, `find_history` passes over files it can't read
  (`OSError` too), and `prepare` turns an unreadable `--tracklist` file into its message. Fixed in Python and Rust.
  Tests: `tests/test_history_find.py` (both sides).
- **A library under a path with `#` or `?` read as empty (fixed 2026-11, stage 12b-2).** mixreport's
  `_library_keys`, tracklist's `_library`, web's `played_tracks` and two Lexicon reads opened SQLite as
  `file:<path>?mode=ro`. In a URI a `#` or `?` ends the file name, so a data folder such as `DJ #2` opened another
  (empty) file: no tracks found, or "no such table". Now `collection.ro_uri` builds the URI from `Path.as_uri()`
  (percent-encoded), on both sides. Test: `tests/test_ro_uri.py`; the `mixreport` gate step reads a library copy
  under `lib#1?x`.
- **Rust's JSON reader took `\u+041` (fixed 2026-11, stage 12b-2; Rust only).** `store::pyjson` read a `\u` escape
  with `u32::from_str_radix`, which accepts a leading `+`; Python's scanner wants four hex digits and raises. Now
  each digit is checked. Test: `pyjson`'s unit tests; the `mixreport` gate step has such a file.
- **A NaN style score made Rust's sort panic (fixed 2026-11, stage 12b-3; Rust only).** `analysis::top_styles` and
  `dj_genre` sorted with `partial_cmp(..).unwrap_or(Equal)`, which is not a total order with a NaN, and Rust's sort
  may panic on that (a groove with a NaN BPM gives NaN adjusted scores). Now they sort with `analysis::desc` (total,
  -0.0 equal to 0.0), and a score dict with a NaN runs Python's code, because CPython's order for NaN keys isn't
  reproduced. Test: `tests/test_groove_rust.py::test_nan_score_does_not_panic`. Still with the same pattern, not
  on this route: pipeline.rs (lines ~518, ~803, `unwrap_or(Equal)`), mixtools.rs (~894, 908, 1109, 1195),
  mixes.rs (~367, 674) and tempo.rs (~51) with `unwrap()`/`expect` (a NaN panics there), tempo.rs ~269 and
  py/rekordbox.rs ~95.
- **A tempo-view folder whose name isn't a number crashed the tracklist check (fixed 2026-11, stage 12b-4; both
  sides).** `tracklist._sound_references` matched `at-([\d.]+)` and called `float()` on it, so a folder such as
  `at-1.2.3` (with a cache.db) raised ValueError. Now such a name is skipped (Python's regex wants one dot at most,
  Rust's `mixes::views` likewise). Test: `tests/test_tracklist_check.py`; the `tracklist-check` gate step has one.
- **A segment led by a play with no title and no path crashed `_rejudge_genres` (fixed 2026-11, stage 12b-4; both
  sides).** `Path(p.get("path", "")).stem` got None for a history entry without a location. Now
  `Path(p.get("path") or "")`, an empty name. Test: `tests/test_tracklist_check.py`.
- **A rejudged mix with no BPM said "at None BPM" (fixed 2026-11, stage 12b-4; both sides).** When every sped-up
  track's slot was too short at the fitted blend lag, `genre_basis.dj_genre` read "the mix as heard at None BPM".
  Now the BPM part is left out. Test: `tests/test_tracklist_check.py`.
- **`_in_view` left `analysis.STRETCH` as the view's and wrote the view's collection.db (fixed 2026-11, stage
  12b-4; both sides).** It called `tempo.view_db`, which adds missing columns to (or creates) the view's
  collection.db and fills STRETCH, and restored only the cache and DB paths. Now it reads the stretch ratios
  read-only and restores STRETCH; Rust passes the view's cache.db and version in directly and changes no global.
  Test: `tests/test_tracklist_check.py::test_in_view_restores_stretch_and_writes_nothing`.
- **`clips` crashed with a traceback on odd input (fixed 2026-11, stage 12b-6; both sides).** An analysis that
  wasn't a dict, had `highlights` that weren't a list of dicts, a video time not `start-end`, or bytes that weren't
  UTF-8 raised AttributeError/ValueError; now a SystemExit naming the file ("can't read"). ffprobe's "nan"/"inf"
  passed as a length (every clip then "fit"); now "no duration". ffmpeg output that isn't UTF-8 (`-encoders`,
  ffprobe) raised UnicodeDecodeError; now decoded with errors="replace". A partial last raw frame made numpy's
  reshape fail; only whole frames count now. A folder named like a preview (`clip-1.mp4`) made the cleanup fail;
  it is kept. Tests: `tests/test_clips_main.py`.
- **`clips describe` took a folder named like a video for a clip (fixed 2026-11, stage 12b-7; both sides).** In a
  folder of clips, a subfolder such as `old.mov` passed the extension test and ffmpeg then failed on it ("can't
  read the sound of old.mov"). Only files count now. Test: `tests/test_clipdesc_main.py::test_clip_files_order`.
- **A wrong type in settings.json crashed the app choice and the chosen paths (fixed 2026-11, stage 13-1; both
  sides).** `{"dj_app": ["x"]}` raised TypeError in `library.app()` (`[] in APPS`), and a number as
  `traktor_collection` or `rekordbox_database` raised TypeError in `Path()`. Only a non-empty string counts now;
  anything else is "not chosen". Test: `tests/test_find_library.py::test_wrong_types_in_settings_count_as_not_chosen`.
- **`auto_collection` took a folder or a broken link named collection.nml (fixed 2026-11, stage 13-1; both
  sides).** In a newer `Traktor x` folder a folder of that name was returned as the collection, and a broken link
  crashed getmtime. Only files count now. Test: `tests/test_find_library.py::test_auto_collection_takes_only_files`.
- **`camelot_to_key` read any letter but A as major (fixed 2026-11, stage 13-3; both sides).** "8C" became a C
  major key tag. Only A and B count now (any case); anything else is no key. Test:
  `tests/test_colledit_rust.py::test_fixed_bugs`.
- **A key without its scale crashed tag writing (fixed 2026-11, stage 13-3; both sides).** `_wanted` split
  `cnn_key`/`key` on a space and raised ValueError on "A", stopping `tag` half way. Such a key gives no key tag now.
  Test: `tests/test_colledit_rust.py::test_fixed_bugs`.
- **A hand value for a track not scanned raised TypeError (fixed 2026-11, stage 13-3; both sides).** `set_manual`
  did `list(None)`; it now raises ValueError "… is not in the collection; scan it first" and writes nothing.
  Test: `tests/test_colledit_rust.py::test_fixed_bugs`.
- **Mix suggestions showed the seed's Essentia key, the results the CNN's (fixed 2026-11, stage 13-3; both
  sides).** The seed now shows our key (`cnn_key`, else `key`) as search does. Checked by dsp/check_colledit.py.
- **Tag writing opened the hold table once per file (fixed 2026-11, stage 13-3; both sides; speed only).** `_wanted`
  called `held("genre")` for every row in `tag` and `scan --write-tags`; the set is read once now and passed in.
- **An infinite BPM hung `fold_bpm` (fixed 2026-11, stage 13-4; both sides).** It doubled/halved infinity forever
  (a DJ app's BPM read as "inf" froze a scan in `load_traktor_info`); a BPM that isn't finite is left as it is now,
  and `load_traktor_info` gives no BPM for one (NaN raised ValueError there). Tests:
  `tests/test_scanloop_rust.py::test_fold_bpm_infinity_returns`, `::test_traktor_info_not_finite_is_none`.
- **`scan --write-tags` listed the wrong fields in a set's order (fixed 2026-11, stage 13-4; Python).** The
  message changed order from run to run (string hashing); it lists them in the order typed, once each, now. Test:
  `tests/test_scanloop_rust.py::test_write_tags_check_in_order_typed`.
- **Rust turned SQLite errors into ValueError (fixed 2026-11, stage 13-4; Rust side of 13-2/13-3).** collection.rs
  and colledit.rs raised `ValueError("sqlite3.Error: …")` for an error on Python's connection, so web.py's
  `except sqlite3.Error` missed it and a Ctrl-C during a query came out as ValueError; the exception passes through
  with its own type now (`Error::Raised`). Test: `tests/test_scanloop_rust.py::test_sqlite_errors_keep_their_type`.
- **`save_row` raised TypeError on a value Rust can't take (fixed 2026-11, stage 13-4; Rust side of 13-2).** The
  binding didn't answer NotImplementedError for e.g. a numpy float32, so Python's save_row never ran and the scan
  stopped; it does now. Checked by dsp/check_scanloop.py ("rescan odd").
- **A tempo-view folder named like "at-1.2.3" broke the Setup tab (fixed 2026-11, stage 13-5; both sides).** An
  `at-…` folder of digits and dots with a collection.db whose name `float()` can't read raised ValueError out of
  `setup_status`; such a folder is left out now. Test: `tests/test_jobs_rust.py::test_tempo_view_name_float_cant_read`.
- **`setup_status` raised AttributeError on a sync record that isn't a JSON object (fixed 2026-11, stage 13-5; both
  sides).** `_sync_undoable` called `.get` on whatever sync-last.json / copy-last.json held (`[]`, `null`); that's
  "nothing to undo" now. Test: `tests/test_jobs_rust.py::test_sync_record_not_an_object`.
- **Rekordbox's Setup counts were read again on every poll (fixed 2026-11, stage 13-5; Python).** `_rekordbox_files`
  and `dj_app_status` shared one `_rb_cache` dict with keys of different shapes, so each one's key wiped the other's
  and master.db was read twice per Setup poll; they have a cache each now. Test:
  `tests/test_jobs_rust.py::test_rekordbox_caches_apart`.
- **`app_label` had dead code (tidied 2026-11, stage 13-5; Python).** An unreachable `return` and a copy branch
  that could never run; the labels are unchanged. Test: `tests/test_jobs_rust.py::test_app_label`.
- **The keys report raised on an odd Camelot code (fixed 2026-11, stage 13-6; both sides).** `keys.index_of` ran
  `int()` on whatever came before the A/B ("xA" raised ValueError) and took "13A" or "0A" as other keys (13A came
  out as 1B); anything but 1-12 with A or B is no key now, and an odd CNN key no longer reaches `compare` (it raised
  TypeError on None). Tests: `tests/test_edits_rust.py::test_odd_camelot_is_no_key`, `::test_report_skips_odd_cnn_key`.
- **`edit` let "²" through to int() (fixed 2026-11, stage 13-6; both sides).** Colour, hype and Camelot numbers were
  checked with `isdigit`, which "²" passes, and `int("²")` then raised its own ValueError instead of the field's
  message; `isdecimal` now. Test: `tests/test_edits_rust.py::test_superscript_digit_is_our_error`.
- **`edit` refused "A Minor" and "Eb Major" (fixed 2026-11, stage 13-6; both sides).** `removesuffix("minor")` is
  case-sensitive, so a capital Minor/Major stayed in the root; the suffix is taken off in any case now ("m" stays
  lower case only: "AM" isn't A minor). Test: `tests/test_edits_rust.py::test_key_suffix_any_case`.
- **`edit`'s undo came in a random order (fixed 2026-11, stage 13-6; both sides).** It walked
  `changes.keys() | set(clear)`, a set whose order changed with PYTHONHASHSEED; it goes in FIELDS order now. Test:
  `tests/test_edits_rust.py::test_undo_in_field_order`.
- **A tempo state file that isn't a JSON object broke "Learn your genres" (fixed 2026-11, stage 13-6; both sides).**
  `mygenres._tempo_view_loaded` called `.get` on whatever tempo-loaded.json held (`[]`, `null`); that's "not
  loaded" now. Test: `tests/test_edits_rust.py::test_tempo_state_not_an_object`.
- **A warning with a lone surrogate in its text broke the run (fixed 2026-11, stage 13-7; both sides).**
  `_warnings`' log writer opened warnings.log with `encoding="utf-8"` and caught only OSError, so a warning naming
  a file from `os.listdir` (undecodable bytes become lone surrogates) raised UnicodeEncodeError out of
  `warnings.warn`. Python escapes them now (`errors="backslashreplace"`); such a text never crosses into Rust, which
  hands it back to Python. Test: `tests/test_smalls_rust.py::test_warning_with_lone_surrogate_is_logged`.
- **A model download cut short was kept as the model (fixed 2026-11, stage 13-7; Python only: the download stays
  Python).** `model_files._fetch`'s urllib fallback renamed whatever arrived to the model's name, and every later
  run took the truncated file as there ("ok"). Its size must now match Content-Length (and not be 0). Test:
  `tests/test_smalls_rust.py::test_cut_short_download_is_not_kept`.
- **`-h` listed the hidden `clips-describe` as "==SUPPRESS==" (fixed 2026-11, stage 14-1; both sides).** cli.py
  added it with `help=argparse.SUPPRESS`, and argparse 3.11 prints a subcommand's help marker literally. It's now
  added without `help=`, so -h leaves it out of the list (it stays in the `{...}` choices; it's typed as
  `clips describe`). The Rust CLI's spec is generated from cli.py's parser, so it has the fix too. Tests:
  `tests/test_cli.py::test_hidden_clips_describe_is_not_listed_as_suppress`, crates/app's
  `hidden_clips_describe_is_not_listed`.
- **The `Library:` line printed twice (Rust CLI, stage 14-2).** A command the binary starts natively prints
  pick_library's `Library: …` note first; when it then hands the run to Python (a case it doesn't cover), Python's
  pick_library printed it again. The binary now sets DJTA_NOTE_SAID=1 for that hand-off and cli.pick_library skips
  the line (still switching to a tempo view where it would), popping the variable so nothing it starts inherits it.
  Test: `tests/test_cli.py::test_library_note_said_once_when_rust_hands_over`.
- **`hype` raised KeyError on a hand hype for a track gone from the library (fixed 2026-11, stage 14-2; both
  sides).** hype.compute put every hand-set hype from the manual table over the scores, also for a path no longer in
  `tracks` (moved or deleted after `edit --hype`), and find then looked that path up in the library's rows. Only
  paths still in the library take their hand value now. Test:
  `tests/test_traktor_write.py::test_hype_hand_value_for_a_gone_track`.
- **`crates --limit` below 0 showed the wrong tracks and count (fixed 2026-11, stage 14-2; both sides).**
  crates_text sliced `tracks[:limit]`, so `--limit -3` showed all but the last 3 and then said "… and count+3
  more". A negative limit shows none now, and the "… and N more" line counts the tracks not shown. Test:
  `tests/test_traktor_write.py::test_crates_text_negative_limit_shows_none`.
- **`tempo report --limit` below 0 showed all but the last tracks (fixed 2026-11, stage 14-2; both sides).** report
  sliced every list with `[:limit]` (and `most_common(limit)`), so `--limit -2` listed everything except the last 2
  genre changes and turns. A negative limit shows none now, as `crates --limit`. Test:
  `tests/test_tempo_lexicon_rs.py::test_report_negative_limit_shows_none`.
- **`sync --undo` stopped at a crates step that wrote (fixed 2026-11, stage 14-2; both sides).** The crates step
  backs up with setplan's prefix (`collection.nml.before-set-…`), but the undo restored traktor's newest
  `before-track-analyzer-` backup, so it put back the wrong file and stopped with "Undo stopped: restored …,
  expected the sync's …". A crates step restores setplan's backup now (traktor.undo takes the prefix). Test:
  `tests/test_sync.py::test_undo_puts_back_the_crates`.
- **The sync's text called a cues or grids step that ran "skipped" (fixed 2026-11, stage 14-2; both sides).**
  Those steps list the tracks they left alone under `skipped`, and sync.text took any `skipped` key as the step
  being skipped: "cues: skipped ([])", or "grids: skipped (['… beat grid changed …'])" after a grid write. Only a
  str `skipped` (the step's SystemExit) is a skip now, as the page already read it. Test:
  `tests/test_sync.py::test_text_tells_a_step_that_ran_from_a_skipped_one`.
- **A copy with --nml (or --db) checked the free hot-cue slots of the chosen library (fixed 2026-11, stage 14-2;
  both sides).** cues.other_app_plans read the chosen app's cues with `grids(ungridded=True)`, which ignores the
  `--nml` / `--db` given: `sync --copy --nml other.nml` put Rekordbox's cues into slots measured on the Setup
  tab's collection, so a cue could land on a slot that's taken in the one written (or one free there was left
  out). The plans now read the library given. Test:
  `tests/test_sync.py::test_copy_cues_count_the_free_slots_of_the_collection_given`.
- **A sync's samples or copy step said "already in" when the library wasn't found (fixed 2026-11, stage 14-2; both
  sides).** sync._samples, _copy_tracks and _copy_samples reworded every SystemExit from sync_tracks as "every …
  is already in …", so a collection.nml or master.db gone (or any other reason sync_tracks stopped) read as
  nothing to add. Only trackfiles.NothingToSync (nothing to add or relink) is reworded now; the rest says what it
  is. Test: `tests/test_sync.py::test_samples_and_copy_say_when_the_library_is_gone`.
- **Rekordbox backups sorted by name (fixed 2026-11, stage 14-2; both sides).** Writes within one second get
  `<stamp>`, `<stamp>-2`, … and _backups / the prune sorted by name, which puts `-10` before `-2`: from ten writes
  in a second on, undo restored the wrong backup ("changed since" or "Undo stopped") and the prune deleted newer
  ones. They sort by stamp, then n (rekordbox._backup_order, rbwrite::backup_order). Test:
  `tests/test_sync.py::test_rekordbox_backups_in_time_order`.
- **`set` / `crates --playlist` read Traktor's playlists with Rekordbox chosen (fixed 2026-11, stage 14-2; both
  sides).** setplan.playlist_paths always parsed Traktor's collection.nml, so in Rekordbox mode the filter used a
  stale Traktor playlist of that name, or stopped with "Traktor collection not found" when there was none. It reads
  Rekordbox's playlists now (rekordbox.playlists: any folder but this app's own, empty ones left out; the name in
  any case). Test: `tests/test_rekordbox_sets.py::test_playlist_filter_reads_rekordbox`.
- **`keys --show` with a negative number crashed (2026-11-30, stage 14-3a-1, fixed on both sides).** Since stage
  13-6 the report goes through Rust, whose `show` is unsigned: `keys --show -2` stopped with "OverflowError: can't
  convert negative int to unsigned" after the backfill had run (the older Python slice `least[:-2]` would have
  hidden the two most confident instead). A negative `--show` now lists no tracks, in keys.report and in the
  binary. Test: `tests/test_edits_rust.py::test_report_negative_show_lists_none`.
- **`cues show` on a file that can't be decoded crashed with a traceback (2026-11-30, stage 14-3a-3, fixed on both
  sides).** `show` measures a track's bars when they aren't cached; an undecodable file raised out of it (an MP3:
  "ValueError: can't open …", while `cues scan` lists the same file as an error line), and a junk .flac, which FFmpeg
  opens and finds no audio in (no samples, rate 0), died in `_on_traktor_time` with "ZeroDivisionError: float
  division by zero". No audio decoded is now "ValueError: can't open <path>: no audio in it" (cues._spectra,
  WaveSource, cues.rs traktor_time), and `show` answers "Couldn't listen to <file>: <error>" (SystemExit) instead
  of a traceback. Test: `tests/test_cues_show.py::test_show_unreadable_file`; the binary in check_native's `cues`
  group (`cues show` on a junk .flac).
- **`colors train` saved each disagreement's gap as a numpy float (2026-11-30, stage 14-3b-2, fixed on both
  sides).** `round(abs(float(ps) - a), 2)` with `a` from the numpy array of your colours is an np.float64, so the
  bundle (my_colors.json) tagged every gap `{"__np__": "<f8", "value": …}` while the position beside it was a plain
  number. Both read the same, but the file depended on numpy's types. The gap is a plain float now
  (colors._disagreements); the binary writes it as one. Test:
  `tests/test_model_switches.py::test_disagreements_are_plain_numbers`; the binary in check_native's `colortrain`
  group (each train's bundle compared).
- **`colors explain` placed History plays by the history file's collection order, not by when they were played
  (2026-11-30, stage 14-3b-3, fixed on both sides).** "Where in a set" read each Traktor History file's COLLECTION
  entries and sorted them by EXTENDEDDATA's start, but those entries never carry EXTENDEDDATA (0 of 2459 on the test
  collection): every session fell back to the order Traktor lists the tracks in, each track once, previews counted.
  On the test collection that showed 56% of Magenta plays in a set's first third; read by play time it is 35%. The
  plays now come from the HISTORY playlist's entries by their start (date, then time), public plays only, a track
  repeated back to back once, as setplan's learned arc reads them (colors._history_colours,
  colorexplain::history_colours). Test: `tests/test_colour_explain.py::test_history_plays_in_play_order` (the binary's
  unit test reads the same file); the binary in check_native's `colexplain` group.
- **The `native` gate's `tags` group untagged the real library (fixed 2026-11-30, a gate bug, not the app's).**
  Its mini-library copies of data/ kept collection.db's `original_tags` rows with the real files' paths, so the
  group's `untag` (no folder: every saved row) put the pre-tool genre/BPM/key back into the real files on every run
  (412 files, same size, new mtime; the morning's "412 files rewritten" was this). `_home` now keeps only the copied
  tracks' rows, under their copies' paths, and every gate run compares the real library's files (size and mtime)
  before and after and fails if one changed (`_real_files`). Any new gate copying collection.db: map or drop every
  path-holding table, not just `tracks`.
- **`analyze --out` into a folder that doesn't exist crashed** (fixed 2026-11-30, both sides): the `.part` file was
  written before anything made the folder, so a new folder ended in a FileNotFoundError traceback after the whole
  analysis. The folder is made first now, as scan's `--csv` does (`tests/test_cli.py::test_analyze_out_makes_its_folder`;
  the Rust side: the `native` gate's `analyze` group).
- **`analyze --tracklist` crashed after the whole analysis when one track played** (fixed 2026-11-30, both sides):
  `standalone.find` gives None for a tracklist of under 2 tracks heard, and `_standalone_steps` called `.get` on it
  (AttributeError). None is kept as the result's `standalone` (as before) and the timestamps step skips it
  (`tests/test_cli.py::test_one_track_mix_keeps_going`; the Rust side: the `native` gate's `mix` group).
- **A bad `analyze --offset` stopped the run only after the analysis** (fixed 2026-11-30, both sides): `--offset` was
  read after an hour-long mix had been analysed, so a typo threw the work away. It is read before anything is decoded
  now, for any file (`tests/test_cli.py::test_bad_offset_stops_first`; the Rust side: the `mix` gate group).
- **Demucs gave different stems for the same loop on every run** (fixed 2026-12-01, stage 8b, both sides): the loop
  parts and `analyze --standalone-separate` called `apply_model(..., shifts=1)`, and Demucs then moves the input by a
  random 0-0.5 s (unseeded `random.randint`) before separating, so a loop's per-beat levels, and at the edges its
  label, could change between runs. One shift averages nothing, so it is `shifts=0` now, in one helper both callers
  use (`cues.demucs_stems`); the cached `parts` rows stay (they are within that run-to-run spread). Test:
  `tests/test_demucs.py::test_same_stems_every_run`; the Rust side (ONNX) has no random shift.
- **Demucs' CoreML cache grew by 625 MB for every new data folder** (fixed 2026-12-03, Rust only): ONNX Runtime names
  its compiled-model cache (`$TMPDIR/track-analyzer-demucs-coreml`) after the model file's path, so each temp data
  folder (tests, probes, gate runs) compiled the same model again (~45 s instead of an 11 s load) and left a 625 MB
  folder; 20 piled up in three days (12 GB). The folder is named by the model's SHA-1 now, the model is loaded from
  memory so the path plays no part, and folders of any other model are removed on open (`demucs::coreml_session`).
  Checked with `demucs-probe` from two paths: one compile, one folder, stems byte-identical to before.
- Rust rewrite stage 14-3c-3c: `rekordbox.histories` set each play's length before leaving out the rows without a
  start time (`created_at`), so a play whose next row had none got 0 seconds (and the play before a last row without
  one never got its 420 s): `analyze --tracklist` with Rekordbox chosen never placed it. The plays without a start are
  left out first now, on both sides (`library::mixes::rb_histories`). Test:
  `tests/test_rekordbox_sets.py::test_history_play_before_a_row_without_a_time`.
- Rust rewrite stage 14-3c-3c: `rekordbox.key_camelot` told minor from major by `group(3).lower() in ("m", "min",
  "minor")`, but the pattern matches with re.I, which also takes "İ" and "ı" for "i", and "İ".lower() is two
  characters: a key name "Amİn" was read as A major (11B). It goes by which word matched now (`ma…` is major), on both
  sides (`library::rekordbox::key_camelot`). Test: `tests/test_rekordbox_sets.py::test_key_camelot_folded_minor`.
- Rust rewrite stage 14-3c-4: `train` let what the examples lack reach the terminal as a Python traceback: fewer than
  2 genres, no example readable, too few scanned tracks besides them (mygenres.train's ValueError) and a folder that
  isn't one (NotADirectoryError). cli.py's branch says the message and exits 1 now, as the binary does
  (`genretrain.rs`). Test: `tests/test_mygenres.py::test_cli_says_what_the_examples_lack_without_a_traceback`.
- Rust rewrite stage 14-3d: `clips describe` on a clip with no audio track (or a recording ffmpeg can't read) ended in
  a Python traceback (clipdesc.decode's ValueError). decode raises `SoundError` now and main says
  "clips describe: can't read the sound of …" and exits 1; crates/py's clipdesc_main and the binary (`clips.rs`) the
  same. Test: `tests/test_clipdesc_main.py::test_a_clip_with_no_sound_is_a_message`; gate group `clips` (silent.mp4).
- Rust rewrite stage 14-4b: the page's Undo after writing cues (`/api/cues/undo`, web.undo_write) always called
  `traktor.undo()`, also with Rekordbox chosen: after a cue write into master.db it put back Traktor's collection.nml
  from its last backup (or failed) and left master.db as written. It undoes the chosen app's library now, as
  gridfix.undo_write does, on both sides (`webwrite.rs` app_undo). Test:
  `tests/test_rekordbox_grids.py::test_page_undo_puts_back_rekordbox`; gate group `webwrite` (the Rekordbox part).
- Rust rewrite stage 14-4d: a page job whose program couldn't be started (`jobs._launch`: Popen raising, e.g. brew
  removed since the Setup tab looked) was recorded as running before the start was tried, so the job stayed
  "running" with no process, every write route and job refused "Busy with: …" and only restarting the page freed it.
  The process is started first now, on both sides (`webjobs.rs` launch). Test:
  `tests/test_jobs.py::test_a_job_that_wont_start_leaves_the_page_free`.
- Rust rewrite stage 14-4d (binary only): `analyze` on a file the decoder can't open reported
  `RuntimeError: Audio(Other("can't open …"))`, a Rust debug string, where Python's `_av_decode` raises
  `ValueError: can't open …` (and FileNotFoundError for a missing file); the page's job showed that string as the
  error. `analyze.rs` maps the decoder's errors as crates/py's `audio_err` does. Gate group `webjobs` (two queued
  mixes that aren't audio).
- Rust rewrite stage 14-5 (binary only): `colors::read_traktor_colors` always read Traktor's collection.nml, where
  Python's `colors.read_traktor_colors` reads Rekordbox's master.db when Rekordbox is chosen. With Rekordbox chosen
  the page's guessed-colour marks (`/api/tracks`, `/api/colours/accept`'s `still_guessed`) were counted from
  Traktor's colours. It reads the chosen app's now (`colors.rs` rb_colours). Gate group `webwrite` (the Rekordbox
  part: /api/tracks, /api/colours/accept, /api/to-learn, /api/setup).
- Rust rewrite stage 14-6d (both sides): an update writes each file through a temporary file and a rename, which
  Windows refuses for a running program. Once the launcher runs the binary, a release changing
  `bin/windows-x86_64/dj-track-analyzer.exe` would have failed halfway (and been put back) every time. `update._replace`
  and `appcmds.rs` `replace` now move the running file aside to `<name>.old` and retry. Tests:
  test_update.py `test_a_running_program_is_moved_aside_on_windows`, appcmds.rs `a_running_program_is_moved_aside`
  (Windows only, run by CI).
- Rust rewrite, the 2.0 benchmark (binary only): the Rust `cues` read and wrote cache.db's `bars` and `wave`
  tables without making them first, where Python's `cues._bars_db()` runs `CREATE TABLE IF NOT EXISTS` for both
  before every use (Rust made them only on the grids path). On a fresh data folder `cues scan` raised `no such
  table: bars` and, like any error in a native command, went to Python whole, which hid it. Every bars/wave use
  now goes through `grids::with_bars_db`. Found by scripts/bench.py, whose new side can't reach Python. Test:
  tests/test_cues_scan_fresh.py (the binary with no Python on a fresh data folder).
- Rust rewrite, the 2.0 benchmark (binary only): `media::resolve_audio` resolved the path with `canonicalize()`,
  which is realpath(3): on macOS it spells each name as the disk stores it, so an accented file (stored decomposed)
  came back decomposed. Python's `Path.resolve()` keeps the spelling given. The binary's scan and `analyze` saved
  `emb`/`deep` under the decomposed path's key while collection.db holds the composed one, so every later lookup
  missed: hype left those tracks out (12 of 492 with none, 19 more ranked one or more lower), and `colors train`
  found deep-pass work and went to Python. It uses `pathpy::posix_realpath` (Python's realpath) now, outside
  Windows. Stage 13's full-scan gate compared collection.db and the CSV, not cache.db, so it missed this. Test:
  media.rs `resolve_audio_keeps_the_spelling_given` (macOS).
- **Data of another shape crashed with a traceback** (fixed 2026-12-01, stage 15-3, Rust only): a settings.json,
  collection.db, cache row, model file or request value of a type the app doesn't write made Python print a
  traceback (often a TypeError or KeyError that says nothing useful). The binary now prints one line, Python's
  exception type with what was wrong and where (`ValueError: a stored value of a type or shape this version doesn't
  write (file:line)`), and exits 1; the page shows it as its error. Don't let a new reader `unwrap` or hand such a
  value on: return `fail::bad_value()` (or `shape()`, `nan()`, `internal()`). Test: crates/app fail.rs `tests`.

- **`cues train` crashed when your loops were under half a bar** (fixed 2026-12-02, stage 15-4a, Rust only): the
  suggested loop length was the most common of your loops' lengths rounded to whole bars, so a 1/4-bar loop counted
  as 0 bars and `loopability(F, 0)` raised IndexError. A loop under half a bar now counts as 1 bar. Test: cuetrain.rs
  `loops_under_half_a_bar_count_as_one`.
- **masterPlaylists6.xml saved in the locale's encoding on Windows** (fixed 2026-12-02, stage 15-4a, Rust only):
  pyrekordbox writes the file with `open(path, "w")`, so on Windows a playlist name outside ASCII went out as cp1252
  under an `encoding="utf-8"` declaration (or failed with UnicodeEncodeError), and Rekordbox and the next read saw
  garbage. The binary saves UTF-8 on every system. Test: rbwrite.rs `playlist_xml_as_elementtree_reads_it` (the
  reader and writer with non-ASCII text).
- **A name that isn't UTF-8 (Linux) failed `scan` only after analysing it** (fixed 2026-12-02, stage 15-4b, Rust
  only): Python carries such names as surrogates, analyses the file, then fails storing it in collection.db
  (UnicodeEncodeError, a traceback, the files before it stored). The binary stops before the first analysis with
  Python's error line and the file's name ("… (…/d\udce9/x.mp3: a name that isn't UTF-8; rename it to use it)").
  The same message where Python fails later anyway (the Setup tab's newest Traktor backup, which the page's JSON
  can't hold; `train`'s report in a UTF-8 locale whose stdout is strict, after the model was saved) and where the
  binary doesn't carry the name (Traktor's own folder or a history file, a genre folder or playlist: these go on in
  Python). Names Python skips (not audio, hidden, not matching) are skipped. Tests: pathpy.rs
  `surrogateescape_like_python`, `link_target_not_utf8` (Linux), and the Linux gate (dsp/check_native_linux.py).
- **The Setup tab's "undo the last sync" read its record in the locale's encoding on Windows** (fixed 2026-12-02,
  stage 15-4c, Rust only): `jobs._sync_undoable` read `sync-last.json` / `copy-last.json` with `read_text()`, the
  ANSI code page there, so a record holding a character whose UTF-8 bytes that code page lacks (cp1252 has no 0x81,
  e.g. "Á") read as "nothing to undo". sync.py writes the record as ASCII, so only an edited record met it. The
  binary reads it as UTF-8 everywhere. Test: jobs.rs `sync_record_read_as_utf8`.
- **An answer to "Is Traktor closed?" that isn't UTF-8 gave a traceback** (fixed 2026-12-02, stage 15-4d, Rust
  only): traktor.check_closed read the terminal's answer with `sys.stdin.readline()`, which raised
  UnicodeDecodeError on bytes the locale's encoding can't decode. The binary takes it as a no (ConfirmClosed, as for
  any other answer). Test: tk.rs `closed_answer_like_python`.
- **Arguments that aren't UTF-8 (Rust binary)**: main.rs read argv with `to_string_lossy`, so a path argument with
  bytes that aren't UTF-8 (Linux/macOS) or a lone UTF-16 surrogate (Windows) was silently turned into a different
  path. The binary now stops with exit 2 and names the argument. Test: main.rs `non_utf8_argument_refused_not_mangled`.
- **A tempo view's scan brought back the old tempo's analysis (Python, fixed in Rust only)**: with one worker,
  `tempo scan` ran the analysis in its own process, where analysis.STRETCH held the view's *previous* source BPMs. A
  file whose tags and Traktor BPM both changed missed its cache key, and the key recovery (stretched length over that
  old ratio) matched the old stretch's cached row: the track kept the analysis at its old tempo. The binary's job
  carries this run's ratio (view BPM / new source BPM). Test: tempscan.rs `recovery_ratio_is_this_runs_stretch`.
- **`tempo scan` with no BPM anywhere (Python, fixed in Rust only)**: when no scanned track had a BPM (Traktor's, set
  by hand or measured), the tempo-change line took min() of nothing and the scan stopped with ValueError. The binary
  says "0 tracks, played at N BPM." and goes on. Test: tempscan.rs `tempo_line_like_python_and_without_tracks`.
- **A stalled model download hung `setup` for good (Python, fixed in Rust only)**: `_fetch`'s curl had a connect
  timeout but no stall limit, so a server that connected and then sent nothing (essentia.upf.edu, seen 2026-12-03)
  left "Download the models" waiting forever. curl now drops a transfer slower than 1 KB/s for 30 s and its retries
  resume the `.part`. Test: model_files.rs `curl_drops_a_stalled_download`; check_smalls.py's Python side adds the flags.
- **Setup hung on essentia.upf.edu alone and kept any file it fetched (fixed 2026-12-04, Rust only)**: a down host
  failed every new install's Setup and CI's Linux build (run 47426634170, twice), and nothing checked the model files'
  bytes. They're mirrored unchanged on the `models-essentia-1` release, tried first, essentia.upf.edu second; each
  download lands under `<name>.download` and takes its name only when it matches `MODEL_SHA256`, else it's deleted
  and the next source tried. Changed model files go up under a new tag with new pins, never over the old ones.
  Test: model_files.rs `every_model_file_is_pinned_and_mirrored`.
- **The mix check failed on a collection.db with no tracks table when it had nothing to look up (Rust only)**:
  `mixes::library` / `library_at` prepared `SELECT … FROM tracks` before the loop over the paths, so a played list
  with no paths (or an empty collection.db file) raised "no such table: tracks", where Python's query per path never
  ran. Both return early with no paths. Test: mixes.rs `no_tracks_table_read_only_when_asked`; found by CI
  (tests/test_tracklist_check.py after another test left an empty collection.db in the shared test home).
- **The release zip's binary looked for its files on the build machine (Rust only)**: `host::project()` and the
  default data folder were `CARGO_MANIFEST_DIR/../..`, fixed when the binary was compiled, so a binary from CI found
  the page, the starters and `data/` only in the CI runner's checkout. Since stage 15-6 the app folder is found from
  the running binary (`host::app_of`: the nearest of its 3 parent folders with `resources/dj_genres.json`), the
  build folder only as the fallback for test binaries. Never use a compile-time path for something the app ships.
  Test: host.rs `the_app_folder_is_found_from_the_binary`.
- **The Tracks tab failed with "no such table: genre_keep" on a library only the binary had scanned (Rust only)**:
  Python's `held()` opens the normal library's database through `_hold_db`, which makes the `genre_keep` and
  `color_keep` tables first; the page's track list (`webread::tracks`, the colours of a tempo view) and the scan's
  held genres (`scanhost`'s `held_genre`) read them on a plain connection, so with no Python scan ever run the page
  answered 500 and a second scan stopped. They read through `hold_db()` now (the normal library's database, as
  Python's `NATIVE_DB`, also while a view is loaded). Test: crates/app/tests/names.rs (the first test through the
  page on a library scanned by the binary, stage 15-7).
- **`clips` on an analysis that isn't UTF-8 or isn't JSON said "ValueError: a stored value of a type or shape this
  version doesn't write" (Rust only)**: clips.py catches both (`Couldn't read the analysis <path>: <why>`), and the
  in-process Rust side handed them to Python, which worded them; the binary has no Python, so its hand-off became
  the generic line. `suggestions` reads through `read_json_why` now: the UnicodeDecodeError or JSONDecodeError
  worded as Python's (`py::utf8_error`, `web::json_error`). Test: crates/app/tests/clips.rs
  `broken_analyses_stop_cleanly` (stage 15-7f).
- **A playlist with a backslash in its name stopped the Traktor write on a collection with no playlists yet
  (Python only)**: `insert_root_node` put the new tree in with `re.sub(r"<PLAYLISTS\s*/>", block, ...)`, which reads
  `block` as a template: a `\` in a playlist's or folder's name raised re.error (and `\1` or `\n` would have changed
  the text). The Rust code handed that case back to Python; it now puts the node in as it is. Found by stage 15-8's
  goldens. Test: library traktor.rs `backslash_node_goes_in_as_it_is`, tests/goldens_nml.rs.
- **The dev build's zip had no binaries (Rust only, not shipped)**: dev.yml zipped `git archive HEAD`, as for 1.x, while
  release.yml adds app.yml's `bin/<system>/`. Once 2.0 was on main, a copy on the Dev channel would have updated the
  page's files and kept its old binary. dev.yml now calls app.yml and adds `bin/` as release.yml does. The restart
  dialog also still said 1.x's "installing its packages first". Found while settling 15b-4.
- **A zip's data/ could stay half behind after 2.0's move to the per-user folder (Rust only, Windows)**: the launcher's
  hidden `-h` check ran the move; its rename failed (a file held open: in gate-fresh by the gate's own sqlite3
  connection; for a user, an antivirus or indexer can do the same), so it copied, and removing the old folder left
  part of it. The next start then said "data isn't used … move what you need by
  hand", though all of it had moved. Now `-h` doesn't move; a rename or removal failing because a file is in use is
  retried for about 5 s (`retry_in_use`); after a whole copy whose old folder can't go yet, `.moved-from` in the data
  folder names it and the next start removes the rest. Found by gate-fresh run 47542157331. Test: host.rs
  `a_data_folder_left_after_its_copy_goes_at_the_next_start`.
