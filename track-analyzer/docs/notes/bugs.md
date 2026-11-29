# Bugs found and fixed: don't reintroduce

Detail moved out of CLAUDE.md so it loads only when needed. Code is the source of truth.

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
