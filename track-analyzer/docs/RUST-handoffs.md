# Hand-off inventory (stage 15-1, December 2026)

Every point where the binary gives a command to the Python app (docs/RUST.md, stage 15): `hand_off()` in
crates/app; the `Unsupported` errors and their helpers (`unsup`, `uns`, `un`, `not_here`), clips' `Stop::Hand`
in crates/app, crates/library and crates/tags; and `Error::Py` exceptions other than SystemExit outside the
web files (the CLI hands those to Python; the page shows them as its error JSON already). Line numbers as of
15-1, made by a script (logs/15-1/inv.py, not kept): regenerate rather than edit. Goes away with the
hand-offs in 15-9.

Status: the A rows are done in 15-2 but for the two "a bundle format this version can't read" rows, which
became 15-3 messages (docs/RUST.md, "Stage 15-2"). The B rows are done in 15-3: each is a one-line message and exit
1 (the CLI) or the page's JSON error (crates/app fail.rs); the C and build rows say `library::GAP` and still go to
Python until 15-4 (docs/RUST.md, "Stage 15-3"). 15-4a did the edge rows and the three `repr()` rows: ported, or
(XML Rust doesn't read) a message (docs/RUST.md, "Stage 15-4a"). 15-4b did the UTF-8 rows: names that aren't UTF-8
are carried as Python carries them, or stop with Python's UnicodeEncodeError naming the file (docs/RUST.md, "Stage
15-4b"); its two Windows-only rows (find.rs's OneDrive value, pathpy.rs's `resolve`) moved to 15-4c. 15-4c did the
Windows rows (docs/RUST.md, "Stage 15-4c"), gated on Windows CI: the tests pass there with the binary, and with no
Python to hand to every test passes but the `tempo native` gap row; the page's and the scan's own POSIX path rules
are a sweep still to do. 15-4d did the real rows that don't analyse (docs/RUST.md, "Stage 15-4d"): the moved
tempo view, unknown saved samples, `set --arc mine` with Rekordbox, hype/stats/export with a view loaded, own genres
in use, Traktor's state unclear in a terminal. 15-4e did the colours' rows (docs/RUST.md, "Stage 15-4e"): the deep
listening pass (colordeep.rs), the tracks `colors train` decodes for their embedding, and `colors apply`'s scan
analysing new tracks; in a build without TF they are build rows now. Left: `tempo scan/refresh` and `tempo --lexicon
load/native` (15-4f), and the build rows (15-9); grep `gap(` for the current sites.

Classes: **A** old data Python converts or reads; **B** Python's own error: *B Python's error*, a value,
file or shape Python raises on (15-3 words it in Rust), *B unreachable*, argparse's types or a check made
earlier keep it out (an internal error in 15-3); **C** a case Rust doesn't do yet: *real* (a user reaches
it), *edge* (rare input), *win* (Windows only), *utf8* (names that aren't UTF-8, Linux); **build**: a build
without the decoder or TF (none ships). *Reached*: hit by the pytest suite or a gate case run with
`TRACK_ANALYZER_PYTHON=/nonexistent DJTA_WHY=1`.

| Class | Points | Reached |
|---|---|---|
| A old data | 12 | 0 |
| B Python's error | 621 | 0 |
| B unreachable | 53 | 0 |
| C gap | 70 | 1 |
| build | 7 | 0 |
| all | 763 | 1 |

## crates/app/src/native.rs (183)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 35 | `hand_off` | B Python's error | a stored value of another type/shape: Python raises |  |
| 124 | `strs` | B Python's error | a stored value of another type/shape: Python raises |  |
| 126 | `strs` | B Python's error | a stored value of another type/shape: Python raises |  |
| 170 | `check_rules` | B Python's error | a missing file Python raises on |  |
| 186 | `check_rules` | C gap | edge: a dj_genres.json rule with needs and no styles |  |
| 210 | `db` | A old data | collection.db without trained_genre: Python adds the column |  |
| 341 | `use_my_genres` | C gap | real: own genres in use (my_genres_mode mine/both/auto): sync's genres step |  |
| 380 | `tag` | B unreachable | argparse's types keep it out |  |
| 395 | `finish` | B Python's error | a stored value of another type/shape: Python raises |  |
| 428 | `names_record` | B Python's error | a stored value of another type/shape: Python raises |  |
| 431 | `names_record` | B Python's error | a stored value of another type/shape: Python raises |  |
| 478 | `names_meta` | B Python's error | a file Python can't read: its exception |  |
| 481 | `names_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 482 | `names_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 688 | `edit_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 727 | `edit_current` | B Python's error | a stored value of another type/shape: Python raises |  |
| 800 | `tag_writing_on` | C gap | edge: & in Traktor's tag-writing setting value |  |
| 884 | `edit` | B Python's error | a missing file Python raises on |  |
| 957 | `edit_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 971 | `edit_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 973 | `edit_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 976 | `edit_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1035 | `edit_writes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1119 | `bpm_env` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1133 | `un` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1149 | `str_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1151 | `str_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1153 | `str_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1172 | `my_genre_model` | A old data | 1.x .joblib model (pickle) |  |
| 1180 | `my_genre_model` | A old data | a bundle format this version can't read (Python raises) |  |
| 1182 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1183 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1187 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1191 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1194 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1202 | `my_genre_model` | A old data | ml._enc's __dict__ counts |  |
| 1204 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1206 | `my_genre_model` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1218 | `genre_fits` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1228 | `genre_fits` | C gap | edge: more than 16 genre classes (numpy's sort past insertion sort) or NaN |  |
| 1278 | `dj_rules` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1283 | `dj_rules` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1289 | `dj_rules` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1291 | `dj_rules` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1299 | `f32s` | B Python's error | stored arrays of another length or shape |  |
| 1306 | `model_classes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1343 | `keys` | build | a build without the decoder/TF |  |
| 1345 | `keys` | B unreachable | argparse's types keep it out |  |
| 1346 | `keys` | B unreachable | argparse's types keep it out |  |
| 1351 | `keys` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1368 | `keys_backfill` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1428 | `regenre` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1450 | `regenre` | B Python's error | stored arrays of another length or shape |  |
| 1458 | `regenre` | B Python's error | stored arrays of another length or shape |  |
| 1469 | `regenre` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1474 | `regenre` | B Python's error | NaN/inf in stored data |  |
| 1480 | `regenre` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1502 | `regenre` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1590 | `mixes` | C gap | edge: --logs ~user/… |  |
| 1640 | `acts` | B Python's error | stored arrays of another length or shape |  |
| 1686 | `hype_traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1688 | `hype_traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1699 | `hype_traktor_info` | C gap | edge: non-decimal Unicode digits Python's int() takes |  |
| 1718 | `opt_f` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1734 | `vnum` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1748 | `hype_find` | B unreachable | argparse's types keep it out |  |
| 1773 | `hype_find_with` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1783 | `hype_find_with` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1791 | `hype_find_with` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1928 | `hype_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1976 | `hype` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2065 | `scan_cmd` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2080 | `scan_cmd` | B unreachable | argparse's types keep it out |  |
| 2090 | `scan_cmd` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2131 | `analyze_cmd` | B unreachable | argparse's types keep it out |  |
| 2140 | `analyze_cmd` | B unreachable | argparse's types keep it out |  |
| 2141 | `analyze_cmd` | B unreachable | argparse's types keep it out |  |
| 2143 | `analyze_cmd` | B unreachable | argparse's types keep it out |  |
| 2144 | `analyze_cmd` | B unreachable | argparse's types keep it out |  |
| 2153 | `analyze_cmd` | C gap | real: repr() of non-ASCII text in a message (accented names) |  |
| 2157 | `analyze_cmd` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2159 | `analyze_cmd` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2239 | `opt_str` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2247 | `vstr` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2272 | `set_view_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2281 | `set_view_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2286 | `set_view_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2292 | `set_view_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2321 | `set_library` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2331 | `set_library` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2383 | `set_learned` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2388 | `set_learned` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2393 | `set_learned` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2397 | `set_learned` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2402 | `set_learned` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2445 | `set_entry_paths` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2465 | `parse_nml` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2517 | `set_filter` | B unreachable | argparse's types keep it out |  |
| 2548 | `set_build` | B unreachable | argparse's types keep it out |  |
| 2558 | `set_build` | B unreachable | argparse's types keep it out |  |
| 2685 | `set` | C gap | real: set --arc mine with Rekordbox (its History) |  |
| 2750 | `crates_build` | B unreachable | argparse's types keep it out |  |
| 2904 | `crates` | B unreachable | argparse's types keep it out |  |
| 2923 | `crates` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2931 | `crates` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2974 | `view_db` | A old data | collection.db without trained_genre: Python adds the column |  |
| 3017 | `int` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3040 | `native_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3060 | `joined_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3112 | `tempo_report` | B unreachable | argparse's types keep it out |  |
| 3173 | `build_view` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3223 | `tempo_view_in` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3229 | `tempo_view_in` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3237 | `tempo_view_in` | C gap | real: a tempo view whose collection moved: Python looks for its folder |  |
| 3309 | `change_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3312 | `change_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3315 | `change_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3329 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3331 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3334 | `tempo_native` | C gap | real: a tempo view whose collection moved: Python looks for its folder | pytest: test_traktor_write::test_switch_back_after_the_collection_moved |
| 3340 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3348 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3352 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3354 | `tempo_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3409 | `tempo_load_rb` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3424 | `tempo_load_rb` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3448 | `tempo_native_rb` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3457 | `tempo_native_rb` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3482 | `state_line` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3483 | `state_line` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3499 | `tempo` | B unreachable | argparse's types keep it out |  |
| 3501 | `tempo` | C gap | real: tempo scan / refresh, tempo --lexicon load / native |  |
| 3504 | `tempo` | C gap | real: known_genres with the trained genres (tempo, traktor with own genres) |  |
| 3565 | `traktor` | B unreachable | argparse's types keep it out |  |
| 3568 | `traktor` | C gap | real: known_genres with the trained genres (tempo, traktor with own genres) |  |
| 3593 | `analysed_genres` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3599 | `analysed_genres` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3618 | `predicted_colours` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3643 | `traktor_sync` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3873 | `cue_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3880 | `cue_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3889 | `cue_todo` | A old data | cue approvals from before cue_written: Python moves them in |  |
| 3894 | `cue_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3900 | `cue_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3915 | `grid_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3916 | `grid_todo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3934 | `known_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3935 | `known_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 3936 | `known_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4027 | `sync_cues` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4095 | `shift_ms_in` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4099 | `shift_ms_in` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4106 | `shift_cue_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4144 | `sync_grids` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4192 | `grids_after_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4247 | `saved_samples` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4257 | `saved_samples` | C gap | real: saved samples on disk the database doesn't know |  |
| 4288 | `sync_samples` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4345 | `grids_written` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4373 | `undo_write_n` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4388 | `undo_write_n` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4390 | `undo_write_n` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4412 | `sync_undo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4419 | `sync_undo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4421 | `sync_undo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4424 | `sync_undo` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4473 | `sync` | B unreachable | argparse's types keep it out |  |
| 4486 | `sync` | C gap | real: own genres in use (my_genres_mode mine/both/auto): sync's genres step |  |
| 4550 | `sync` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4619 | `rb_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4626 | `rb_source` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4628 | `rb_source` | B Python's error | a file Python can't read: its exception |  |
| 4672 | `rb_values` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4683 | `tk_values` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4692 | `tk_values` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4799 | `tk_grids_ungridded` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4872 | `copy_cues` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4904 | `rb_genre_field` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4929 | `rb_playlists` | B Python's error | a stored value of another type/shape: Python raises |  |
| 4949 | `walk` | B Python's error | a stored value of another type/shape: Python raises |  |
| 5030 | `sync_copy` | B unreachable | argparse's types keep it out |  |
| 5042 | `sync_copy` | B Python's error | a file Python can't read: its exception |  |
| 5089 | `sync_copy` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/colors.rs (53)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 31 | `un` | B Python's error | a stored value of another type/shape: Python raises |  |
| 92 | `instrument_classes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 95 | `instrument_classes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 96 | `instrument_classes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 137 | `f32v` | B Python's error | stored arrays of another length or shape |  |
| 221 | `vnum_` | B Python's error | a stored value of another type/shape: Python raises |  |
| 231 | `jnum_opt` | B Python's error | a stored value of another type/shape: Python raises |  |
| 241 | `from_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 302 | `color_inputs` | B Python's error | NaN/inf in stored data |  |
| 320 | `color_features` | B Python's error | a stored value of another type/shape: Python raises |  |
| 352 | `nums` | B Python's error | a stored value of another type/shape: Python raises |  |
| 361 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 367 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 370 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 371 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 376 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 377 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 425 | `read` | B Python's error | a stored value of another type/shape: Python raises |  |
| 439 | `weight` | B Python's error | a stored value of another type/shape: Python raises |  |
| 446 | `position` | B Python's error | a stored value of another type/shape: Python raises |  |
| 464 | `position` | B Python's error | a stored value of another type/shape: Python raises |  |
| 468 | `position` | B Python's error | a stored value of another type/shape: Python raises |  |
| 470 | `position` | B Python's error | NaN/inf in stored data |  |
| 496 | `confidence_cv` | B Python's error | a stored value of another type/shape: Python raises |  |
| 531 | `predict` | B Python's error | a stored value of another type/shape: Python raises |  |
| 675 | `refresh_predictions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 731 | `label_scores` | B Python's error | a missing file Python raises on |  |
| 742 | `label_scores` | B Python's error | stored arrays of another length or shape |  |
| 747 | `label_scores` | B Python's error | a stored value of another type/shape: Python raises |  |
| 752 | `label_scores` | B Python's error | NaN/inf in stored data |  |
| 864 | `views` | B Python's error | a stored value of another type/shape: Python raises |  |
| 893 | `check_mode` | B Python's error | a stored value of another type/shape: Python raises |  |
| 921 | `switch` | B Python's error | a stored value of another type/shape: Python raises |  |
| 934 | `colors` | B unreachable | argparse's types keep it out |  |
| 935 | `colors` | B unreachable | argparse's types keep it out |  |
| 954 | `colors` | B Python's error | a missing file Python raises on |  |
| 983 | `colors` | B Python's error | a stored value of another type/shape: Python raises |  |
| 984 | `colors` | B unreachable | argparse's types keep it out |  |
| 1011 | `rb_colours` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 1040 | `read_traktor_colors` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1051 | `read_traktor_colors` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1095 | `unchecked_guesses` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1186 | `plans` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1208 | `set_plan` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 1291 | `sync_traktor_colours` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1381 | `idx` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1388 | `s_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1429 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1430 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1435 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1495 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1497 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1498 | `review` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/colledit.rs (43)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 22 | `unsup` | B Python's error | a stored value of another type/shape: Python raises |  |
| 37 | `text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 70 | `to_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 82 | `from_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 99 | `now` | C gap | win: Windows only |  |
| 146 | `total_changes` | B Python's error | a stored value of another type/shape: Python raises |  |
| 155 | `hold` | B Python's error | a stored value of another type/shape: Python raises |  |
| 201 | `holds_list` | B Python's error | a stored value of another type/shape: Python raises |  |
| 219 | `hold_matching` | B Python's error | a stored value of another type/shape: Python raises |  |
| 254 | `hold_matching_result` | B Python's error | a stored value of another type/shape: Python raises |  |
| 269 | `manual_cols_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 283 | `manual_vals` | B Python's error | a stored value of another type/shape: Python raises |  |
| 284 | `manual_vals` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 289 | `manual_vals` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 303 | `is_native` | C gap | win: Windows only |  |
| 308 | `is_native` | B Python's error | a stored value of another type/shape: Python raises |  |
| 323 | `apply_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 325 | `apply_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 326 | `apply_manual` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 327 | `apply_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 328 | `apply_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 370 | `set_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 371 | `set_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 373 | `set_manual` | B Python's error | a stored value of another type/shape: Python raises |  |
| 385 | `set_manual` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 421 | `feedback_table` | B Python's error | a stored value of another type/shape: Python raises |  |
| 512 | `camelot_to_key` | B Python's error | a stored value of another type/shape: Python raises |  |
| 529 | `bpm_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 668 | `roots_abs` | C gap | win: Windows only |  |
| 678 | `under_any` | B Python's error | a stored value of another type/shape: Python raises |  |
| 749 | `num_or0` | B Python's error | a stored value of another type/shape: Python raises |  |
| 768 | `tag_from_db` | B Python's error | a stored value of another type/shape: Python raises |  |
| 942 | `key_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 944 | `key_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 974 | `summary` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1005 | `camelot_neighbors` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1007 | `camelot_neighbors` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1130 | `fnum` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1137 | `mix_suggestions` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 1141 | `mix_suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1142 | `mix_suggestions` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 1144 | `mix_suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1147 | `mix_suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/rbwrite.rs (37)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 25 | `un` | B Python's error | a stored value of another type/shape: Python raises |  |
| 294 | `unescape` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 305 | `unescape` | C gap | edge: masterPlaylists6.xml with entities, non-ASCII or comments (pyrekordbox reads them) |  |
| 319 | `parse_xml` | C gap | edge: masterPlaylists6.xml with entities, non-ASCII or comments (pyrekordbox reads them) |  |
| 324 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 333 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 345 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 349 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 352 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 354 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 363 | `parse_xml` | C gap | edge: masterPlaylists6.xml with entities, non-ASCII or comments (pyrekordbox reads them) |  |
| 369 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 373 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 376 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 377 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 381 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 385 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 390 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 403 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 405 | `parse_xml` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 501 | `hex_id` | B Python's error | a stored value of another type/shape: Python raises |  |
| 613 | `text_id` | B Python's error | a stored value of another type/shape: Python raises |  |
| 621 | `int_or_null` | B Python's error | a stored value of another type/shape: Python raises |  |
| 637 | `open` | B Python's error | a malformed masterPlaylists6.xml: pyrekordbox raises |  |
| 641 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 645 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 650 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 656 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 665 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 679 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 688 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 695 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |
| 790 | `set_content` | B Python's error | a stored value of another type/shape: Python raises |  |
| 844 | `unused_id_for` | B Python's error | a stored value of another type/shape: Python raises |  |
| 871 | `set_cue` | B Python's error | a stored value of another type/shape: Python raises |  |
| 892 | `add_cue` | B Python's error | a stored value of another type/shape: Python raises |  |
| 899 | `add_cue` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/clips.rs (36)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 205 | `suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 238 | `suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 252 | `suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 253 | `suggestions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 289 | `clips_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 294 | `clips_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 298 | `clips_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 299 | `clips_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 301 | `clips_main` | B unreachable | argparse's types keep it out |  |
| 460 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 462 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 467 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 471 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 472 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 473 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 480 | `lead` | B Python's error | a stored value of another type/shape: Python raises |  |
| 486 | `lead` | B Python's error | a stored value of another type/shape: Python raises |  |
| 493 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 495 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 497 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 498 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 500 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 501 | `video_offset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 524 | `describe_main` | B unreachable | argparse's types keep it out |  |
| 525 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 533 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 541 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 543 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 547 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 548 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 557 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 566 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 569 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 575 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |
| 584 | `describe_main` | C gap | edge: a path starting with ~ (Path() keeps it) |  |
| 587 | `describe_main` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/rbsync.rs (34)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 99 | `pround` | B Python's error | a stored value of another type/shape: Python raises |  |
| 155 | `local` | B Python's error | a stored value of another type/shape: Python raises |  |
| 163 | `local` | C gap | win: Windows only |  |
| 169 | `write_clock` | B Python's error | a stored value of another type/shape: Python raises |  |
| 170 | `write_clock` | B Python's error | a stored value of another type/shape: Python raises |  |
| 202 | `probe` | B Python's error | a stored value of another type/shape: Python raises |  |
| 205 | `probe` | B Python's error | a file Python can't read: its exception |  |
| 218 | `precheck` | B Python's error | a stored value of another type/shape: Python raises |  |
| 283 | `by_path` | B Python's error | a stored value of another type/shape: Python raises |  |
| 394 | `write_hype` | B Python's error | a stored value of another type/shape: Python raises |  |
| 507 | `cur_fields` | B Python's error | a stored value of another type/shape: Python raises |  |
| 512 | `cur_fields` | B Python's error | a stored value of another type/shape: Python raises |  |
| 570 | `tempo_load` | B Python's error | a stored value of another type/shape: Python raises |  |
| 657 | `set_track` | B Python's error | a stored value of another type/shape: Python raises |  |
| 674 | `set_track` | B Python's error | a stored value of another type/shape: Python raises |  |
| 810 | `anlz_grid` | B Python's error | a stored value of another type/shape: Python raises |  |
| 816 | `anlz_grid` | B Python's error | a stored value of another type/shape: Python raises |  |
| 821 | `anlz_grid` | B Python's error | a stored value of another type/shape: Python raises |  |
| 895 | `tk_grids` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1016 | `shift_grids` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1179 | `sync_lib` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1364 | `read_tracks` | B Python's error | a file Python can't read: its exception |  |
| 1372 | `read_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1395 | `sync_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1396 | `sync_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1523 | `samples_step` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1566 | `cues_step` | B Python's error | a file Python can't read: its exception |  |
| 1693 | `other_plans` | B Python's error | a file Python can't read: its exception |  |
| 1800 | `run_steps` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1815 | `sync` | C gap | real: own genres in use (my_genres_mode mine/both/auto): sync's genres step |  |
| 2040 | `info` | B Python's error | a file Python can't read: its exception |  |
| 2043 | `info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2060 | `info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2062 | `info` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/webread.rs (32)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 106 | `tempo_status_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 210 | `lexicon_known` | B Python's error | a stored value of another type/shape: Python raises |  |
| 321 | `colour_checks` | B Python's error | a missing file Python raises on |  |
| 483 | `played_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 491 | `played_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 807 | `unbiased_positions` | B Python's error | a stored value of another type/shape: Python raises |  |
| 818 | `unbiased_positions` | A old data | colour bundles from before the paths were stored |  |
| 862 | `review_marks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 863 | `review_marks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 868 | `review_marks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 869 | `review_marks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 900 | `cue_plans` | B Python's error | a stored value of another type/shape: Python raises |  |
| 901 | `cue_plans` | B Python's error | a file Python can't read: its exception |  |
| 914 | `grid_rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 930 | `dj_meta` | B unreachable | a marker its caller catches (Rekordbox's own reader) |  |
| 971 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 981 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 988 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 990 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 996 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1010 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1015 | `rb_meta` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1448 | `track_cues_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1458 | `track_cues_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1460 | `track_cues_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1485 | `track_cues_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1549 | `cue_preview` | B Python's error | stored arrays of another length or shape |  |
| 1714 | `saved_samples` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1719 | `saved_samples` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1765 | `grid_info_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2253 | `genre_status` | B Python's error | a stored value of another type/shape: Python raises |  |
| 2386 | `snapshot` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/cues.rs (30)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 44 | `rb_tracks` | B Python's error | a file Python can't read: its exception |  |
| 47 | `rb_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 55 | `rb_tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 327 | `mode` | B Python's error | a stored value of another type/shape: Python raises |  |
| 338 | `switch` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 347 | `switch` | B Python's error | a stored value of another type/shape: Python raises |  |
| 362 | `new` | B Python's error | a stored value of another type/shape: Python raises |  |
| 395 | `proba1` | B Python's error | a stored value of another type/shape: Python raises |  |
| 518 | `parts_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 522 | `parts_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 536 | `parts_of` | B Python's error | stored arrays of another length or shape |  |
| 541 | `parts_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 579 | `parts_cached` | B Python's error | a stored value of another type/shape: Python raises |  |
| 630 | `ignored` | B Python's error | a stored value of another type/shape: Python raises |  |
| 645 | `suggest` | B Python's error | stored arrays of another length or shape |  |
| 724 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 763 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 768 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 817 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 819 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 865 | `suggest` | B Python's error | a stored value of another type/shape: Python raises |  |
| 912 | `show` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1023 | `models_ready` | build | a build without the decoder/TF |  |
| 1061 | `cues` | B unreachable | argparse's types keep it out |  |
| 1062 | `cues` | B unreachable | argparse's types keep it out |  |
| 1067 | `cues` | build | a build without the decoder/TF |  |
| 1069 | `cues` | B unreachable | argparse's types keep it out |  |
| 1073 | `cues` | B unreachable | argparse's types keep it out |  |
| 1077 | `cues` | B unreachable | argparse's types keep it out |  |
| 1084 | `cues` | B unreachable | argparse's types keep it out |  |

## crates/library/src/collection.rs (25)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 117 | `missing_for_good` | B Python's error | a stored value of another type/shape: Python raises |  |
| 155 | `utf8` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 218 | `unsup` | B Python's error | a stored value of another type/shape: Python raises |  |
| 225 | `dget` | B Python's error | a stored value of another type/shape: Python raises |  |
| 239 | `num` | B Python's error | a stored value of another type/shape: Python raises |  |
| 249 | `f2` | B Python's error | a stored value of another type/shape: Python raises |  |
| 258 | `instruments_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 271 | `instruments_text` | B Python's error | NaN/inf in stored data |  |
| 286 | `nth` | B Python's error | a stored value of another type/shape: Python raises |  |
| 290 | `nth` | B Python's error | a stored value of another type/shape: Python raises |  |
| 291 | `nth` | B Python's error | a stored value of another type/shape: Python raises |  |
| 297 | `duration_sec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 301 | `duration_sec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 335 | `now_minute` | C gap | win: Windows only |  |
| 377 | `to_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 379 | `to_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 399 | `to_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 411 | `to_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 414 | `to_row` | B Python's error | a stored value of another type/shape: Python raises |  |
| 483 | `drop_decomposed_duplicates` | B Python's error | a stored value of another type/shape: Python raises |  |
| 518 | `vnum` | B Python's error | a stored value of another type/shape: Python raises |  |
| 530 | `multi_genre_with` | B Python's error | a stored value of another type/shape: Python raises |  |
| 542 | `multi_genre_with` | B Python's error | a stored value of another type/shape: Python raises |  |
| 561 | `csv_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 601 | `export_csv_extra` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/genretrain.rs (23)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 47 | `walk` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 79 | `training_set` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 203 | `saved_not_ready` | B Python's error | a stored value of another type/shape: Python raises |  |
| 205 | `saved_not_ready` | B Python's error | a stored value of another type/shape: Python raises |  |
| 217 | `refresh_one` | B Python's error | a stored value of another type/shape: Python raises |  |
| 223 | `refresh_one` | B Python's error | stored arrays of another length or shape |  |
| 240 | `refresh_one` | B Python's error | a stored value of another type/shape: Python raises |  |
| 257 | `check_dbs` | A old data | collection.db without trained_genre: Python adds the column |  |
| 292 | `set_mode` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 324 | `background` | B Python's error | a stored value of another type/shape: Python raises |  |
| 349 | `background` | B Python's error | NaN/inf in stored data |  |
| 383 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 388 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 391 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 393 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 413 | `train_sets` | A old data | ml._enc's __dict__ counts |  |
| 430 | `train_sets` | build | a build without the decoder/TF |  |
| 452 | `train_sets` | B Python's error | a stored value of another type/shape: Python raises |  |
| 456 | `train_sets` | build | a build without the decoder/TF |  |
| 462 | `train_sets` | B Python's error | stored arrays of another length or shape |  |
| 501 | `train_sets` | B Python's error | a stored value of another type/shape: Python raises |  |
| 531 | `train_sets` | B Python's error | a stored value of another type/shape: Python raises |  |
| 583 | `train` | B unreachable | argparse's types keep it out |  |

## crates/library/src/jobs.rs (22)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 17 | `uns` | B Python's error | a stored value of another type/shape: Python raises |  |
| 21 | `value_err` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 60 | `pystr` | B Python's error | a stored value of another type/shape: Python raises |  |
| 76 | `iterate` | B Python's error | a stored value of another type/shape: Python raises |  |
| 165 | `bpm` | B Python's error | a stored value of another type/shape: Python raises |  |
| 166 | `bpm` | B Python's error | a stored value of another type/shape: Python raises |  |
| 343 | `clips_describe` | B Python's error | a stored value of another type/shape: Python raises |  |
| 350 | `clips_describe` | B Python's error | a stored value of another type/shape: Python raises |  |
| 374 | `tool_install` | B Python's error | a stored value of another type/shape: Python raises |  |
| 382 | `join` | B Python's error | a stored value of another type/shape: Python raises |  |
| 432 | `build` | C gap | win: Windows only |  |
| 434 | `build` | B Python's error | a stored value of another type/shape: Python raises |  |
| 485 | `build` | B Python's error | a stored value of another type/shape: Python raises |  |
| 531 | `count` | B Python's error | a stored value of another type/shape: Python raises |  |
| 548 | `changed` | B Python's error | a stored value of another type/shape: Python raises |  |
| 554 | `changed` | B Python's error | a stored value of another type/shape: Python raises |  |
| 562 | `scan_counts` | C gap | win: Windows only |  |
| 570 | `scan_counts` | B Python's error | a stored value of another type/shape: Python raises |  |
| 627 | `coloured_file` | B Python's error | a stored value of another type/shape: Python raises |  |
| 628 | `coloured_file` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 641 | `glob_prefix` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 676 | `sync_undoable` | C gap | win: Windows only |  |

## crates/app/src/scanhost.rs (20)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 67 | `not_here` | B unreachable | checked before the scan started |  |
| 77 | `dj_tracks` | B unreachable | checked before the scan started |  |
| 96 | `store_py` | B unreachable | checked before the scan started |  |
| 118 | `start` | B unreachable | checked before the scan started |  |
| 156 | `write_tags_py` | B unreachable | checked before the scan started |  |
| 161 | `stat_py` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 165 | `multi_genre_py` | B unreachable | checked before the scan started |  |
| 194 | `summary_py` | B unreachable | checked before the scan started |  |
| 198 | `apply_manual_py` | B unreachable | checked before the scan started |  |
| 204 | `start_pool` | build | a build without the decoder/TF |  |
| 209 | `next_row` | B unreachable | checked before the scan started |  |
| 244 | `next_row` | B unreachable | checked before the scan started |  |
| 273 | `row_of` | B unreachable | checked before the scan started |  |
| 282 | `row_of` | B unreachable | checked before the scan started |  |
| 358 | `kept` | B Python's error | a stored value of another type/shape: Python raises |  |
| 412 | `traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 429 | `traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 433 | `traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 439 | `reads` | B unreachable | checked before the scan started |  |
| 444 | `reads` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/colorexplain.rs (19)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 119 | `dval` | B Python's error | a stored value of another type/shape: Python raises |  |
| 216 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 232 | `run` | C gap | real: colors apply/explain/train with tracks to analyse or the deep pass to run |  |
| 256 | `json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 276 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 277 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 278 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 287 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 293 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 297 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 304 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 305 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 346 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 416 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 441 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 442 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 450 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 454 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 496 | `explain` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/find.rs (17)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 26 | `set_err` | B Python's error | a stored value of another type/shape: Python raises |  |
| 51 | `repr` | C gap | real: repr() of non-ASCII text in a message (accented names) |  |
| 76 | `choose_app` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 114 | `CoTaskMemFree` | C gap | win: Windows only |  |
| 140 | `documents_dirs` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 156 | `list_dir` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 202 | `literal_dir` | C gap | win: Windows only |  |
| 305 | `mtime` | B Python's error | a stored value of another type/shape: Python raises |  |
| 359 | `check_collection` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 365 | `check_collection` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 369 | `check_collection` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 373 | `check_collection` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 465 | `mac_path` | C gap | win: Windows only |  |
| 563 | `default_dirs` | C gap | win: Windows only |  |
| 591 | `check_database` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 598 | `check_database` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 602 | `check_database` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |

## crates/app/src/mix.rs (15)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 53 | `rt` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 139 | `tracks_index` | B Python's error | a stored value of another type/shape: Python raises |  |
| 143 | `tracks_index` | B Python's error | a stored value of another type/shape: Python raises |  |
| 153 | `repr` | C gap | real: repr() of non-ASCII text in a message (accented names) |  |
| 173 | `prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 177 | `prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 211 | `prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 231 | `prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 233 | `prepare` | B Python's error | a file Python can't read: its exception |  |
| 251 | `rb_prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 252 | `rb_prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 257 | `rb_prepare` | B Python's error | a stored value of another type/shape: Python raises |  |
| 302 | `resample` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 505 | `measure` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 1349 | `need` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |

## crates/app/src/grids.rs (14)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 405 | `nums` | B Python's error | a stored value of another type/shape: Python raises |  |
| 411 | `classify` | B Python's error | a stored value of another type/shape: Python raises |  |
| 727 | `tracks` | B Python's error | a file Python can't read: its exception |  |
| 729 | `tracks` | B Python's error | a stored value of another type/shape: Python raises |  |
| 762 | `results` | B Python's error | a stored value of another type/shape: Python raises |  |
| 860 | `stems_dir` | B Python's error | a stored value of another type/shape: Python raises |  |
| 985 | `stem_check` | B Python's error | a stored value of another type/shape: Python raises |  |
| 987 | `stem_check` | B Python's error | stored arrays of another length or shape |  |
| 1031 | `show` | B Python's error | a stored value of another type/shape: Python raises |  |
| 1059 | `grids` | build | a build without the decoder/TF |  |
| 1061 | `grids` | B unreachable | argparse's types keep it out |  |
| 1064 | `grids` | B unreachable | argparse's types keep it out |  |
| 1071 | `grids` | B unreachable | argparse's types keep it out |  |
| 1073 | `grids` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/cuetrain.rs (13)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 48 | `hgb_spec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 49 | `hgb_spec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 52 | `hgb_spec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 57 | `hgb_spec` | B Python's error | a stored value of another type/shape: Python raises |  |
| 104 | `p1` | B Python's error | a stored value of another type/shape: Python raises |  |
| 111 | `predict` | B Python's error | a stored value of another type/shape: Python raises |  |
| 439 | `train` | B unreachable | argparse's types keep it out |  |
| 458 | `train` | B Python's error | stored arrays of another length or shape |  |
| 471 | `train` | B Python's error | stored arrays of another length or shape |  |
| 504 | `train` | B unreachable | a panic in a thread |  |
| 542 | `train` | C gap | edge: numpy's own answers (np.interp, argpartition's fallback, loop_ideas under a bar) |  |
| 615 | `train` | B unreachable | a panic in a thread |  |
| 628 | `train` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/cues.rs (12)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 12 | `unsupported` | B Python's error | a stored value of another type/shape: Python raises |  |
| 55 | `clock` | B Python's error | NaN/inf in stored data |  |
| 142 | `resolve` | B Python's error | NaN/inf in stored data |  |
| 309 | `type_code` | B Python's error | a stored value of another type/shape: Python raises |  |
| 315 | `pyfloat` | B Python's error | a stored value of another type/shape: Python raises |  |
| 346 | `find_cue` | B Python's error | a stored value of another type/shape: Python raises |  |
| 353 | `drop_tag` | B Python's error | a stored value of another type/shape: Python raises |  |
| 401 | `cues_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 417 | `cues_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 420 | `cues_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 480 | `cues_write` | B Python's error | a stored value of another type/shape: Python raises |  |
| 533 | `grid_write` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/keys.rs (12)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 86 | `text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 102 | `report` | B Python's error | a stored value of another type/shape: Python raises |  |
| 104 | `report` | B Python's error | a stored value of another type/shape: Python raises |  |
| 116 | `report` | B Python's error | NaN/inf in stored data |  |
| 144 | `num` | B Python's error | a stored value of another type/shape: Python raises |  |
| 151 | `s` | B Python's error | a stored value of another type/shape: Python raises |  |
| 169 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 175 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 182 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 185 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 190 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |
| 201 | `report_text` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/bundle.rs (11)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 18 | `saved` | A old data | 1.x .joblib model (pickle) |  |
| 28 | `load` | A old data | a bundle format this version can't read (Python raises) |  |
| 32 | `load` | B Python's error | a stored value of another type/shape: Python raises |  |
| 40 | `plain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 45 | `plain` | B Python's error | a stored value of another type/shape: Python raises |  |
| 47 | `plain` | A old data | ml._enc's __dict__ counts |  |
| 61 | `model_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 65 | `model_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 72 | `model_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 84 | `setting` | B Python's error | a stored value of another type/shape: Python raises |  |
| 101 | `switch_status` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/scanloop.rs (10)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 36 | `unsup` | B Python's error | a stored value of another type/shape: Python raises |  |
| 189 | `scan` | C gap | win: Windows only |  |
| 322 | `scan` | B Python's error | a stored value of another type/shape: Python raises |  |
| 368 | `scan` | B Python's error | a stored value of another type/shape: Python raises |  |
| 375 | `scan` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 473 | `traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 478 | `traktor_info` | B Python's error | a stored value of another type/shape: Python raises |  |
| 520 | `regenre` | B Python's error | a stored value of another type/shape: Python raises |  |
| 583 | `my_genres_preview` | B Python's error | a stored value of another type/shape: Python raises |  |
| 608 | `scan_fields` | C gap | edge: a non-ASCII --fields / --arc / --bpm text (Unicode tables) |  |

## crates/library/src/hype.rs (9)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 17 | `unsup` | B Python's error | a stored value of another type/shape: Python raises |  |
| 32 | `num` | B Python's error | a stored value of another type/shape: Python raises |  |
| 64 | `score` | B Python's error | NaN/inf in stored data |  |
| 108 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |
| 113 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |
| 116 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |
| 148 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |
| 150 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |
| 152 | `compute` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/setplan.rs (9)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 31 | `unsup` | B Python's error | a stored value of another type/shape: Python raises |  |
| 110 | `parse_arc` | C gap | edge: a non-ASCII --fields / --arc / --bpm text (Unicode tables) |  |
| 128 | `parse_arc` | B Python's error | a stored value of another type/shape: Python raises |  |
| 174 | `targets` | C gap | edge: numpy's own answers (np.interp, argpartition's fallback, loop_ideas under a bar) |  |
| 350 | `argpartition` | C gap | edge: numpy's own answers (np.interp, argpartition's fallback, loop_ideas under a bar) |  |
| 533 | `rows` | B Python's error | a stored value of another type/shape: Python raises |  |
| 587 | `folder_children` | B Python's error | a stored value of another type/shape: Python raises |  |
| 588 | `folder_children` | B Python's error | a stored value of another type/shape: Python raises |  |
| 628 | `bpm_bounds` | C gap | edge: a non-ASCII --fields / --arc / --bpm text (Unicode tables) |  |

## crates/library/src/traktor.rs (9)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 211 | `plain_name` | B Python's error | a stored value of another type/shape: Python raises |  |
| 233 | `set_attr` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 244 | `set_attr` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 352 | `node_span` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 481 | `insert_root_node` | B Python's error | a stored value of another type/shape: Python raises |  |
| 551 | `set_entry_stamp` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 633 | `digit_int` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 723 | `collection_el` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 777 | `track_meta` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/write.rs (9)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 30 | `set_info_attr` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 89 | `colour_name` | B Python's error | a stored value of another type/shape: Python raises |  |
| 91 | `colour_name` | B Python's error | a stored value of another type/shape: Python raises |  |
| 176 | `local_stamp` | B Python's error | a stored value of another type/shape: Python raises |  |
| 185 | `local_stamp` | C gap | win: Windows only |  |
| 218 | `copy2` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 489 | `stamp_key` | B Python's error | a stored value of another type/shape: Python raises |  |
| 551 | `first_name` | B Python's error | a stored value of another type/shape: Python raises |  |
| 720 | `sync` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/colortrain.rs (8)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 210 | `measure_switch` | B Python's error | a stored value of another type/shape: Python raises |  |
| 283 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 288 | `model_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 316 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 336 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 360 | `run` | C gap | real: colors apply/explain/train with tracks to analyse or the deep pass to run |  |
| 368 | `run` | C gap | real: colors apply/explain/train with tracks to analyse or the deep pass to run |  |
| 485 | `train` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/colorapply.rs (7)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 19 | `uncoloured` | B Python's error | a stored value of another type/shape: Python raises |  |
| 32 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 51 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 53 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |
| 55 | `run` | C gap | real: colors apply/explain/train with tracks to analyse or the deep pass to run |  |
| 75 | `run` | C gap | real: colors apply/explain/train with tracks to analyse or the deep pass to run |  |
| 115 | `run` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/tk.rs (7)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 22 | `hand_off` | B Python's error | a stored value of another type/shape: Python raises |  |
| 94 | `confirm_closed` | C gap | real: Traktor's running state unclear in a terminal: Python asks |  |
| 117 | `g` | B Python's error | a stored value of another type/shape: Python raises |  |
| 142 | `refuse_if_tempo_view` | B Python's error | a stored value of another type/shape: Python raises |  |
| 148 | `refuse_if_tempo_view` | B Python's error | a stored value of another type/shape: Python raises |  |
| 154 | `refuse_if_tempo_view` | B Python's error | a stored value of another type/shape: Python raises |  |
| 161 | `refuse_if_tempo_view` | C gap | real: a tempo view whose collection moved: Python looks for its folder |  |

## crates/library/src/pathpy.rs (7)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 27 | `parse` | C gap | win: Windows only |  |
| 188 | `home` | C gap | win: Windows only |  |
| 191 | `home` | B Python's error | a stored value of another type/shape: Python raises |  |
| 201 | `expanduser` | C gap | edge: --logs ~user/… |  |
| 322 | `join_real` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 337 | `join_real` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |
| 347 | `resolve` | C gap | utf8: a name or value that isn't UTF-8 (Linux) |  |

## crates/library/src/tracks.rs (7)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 24 | `body` | B Python's error | a stored value of another type/shape: Python raises |  |
| 55 | `scan` | B Python's error | a stored value of another type/shape: Python raises |  |
| 56 | `scan` | B Python's error | a stored value of another type/shape: Python raises |  |
| 83 | `location_for` | B Python's error | a stored value of another type/shape: Python raises |  |
| 139 | `bump_entries` | B Python's error | a stored value of another type/shape: Python raises |  |
| 140 | `bump_entries` | B Python's error | a stored value of another type/shape: Python raises |  |
| 193 | `edit` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/xml.rs (7)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 102 | `name` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 104 | `name` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 286 | `element` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 348 | `parse` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 357 | `parse` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 381 | `parse` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |
| 388 | `parse` | C gap | edge: XML Python's ElementTree reads (namespaces, UTF-16, other encodings, DOCTYPE) |  |

## crates/app/src/webwrite.rs (6)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 454 | `cue_slots` | B Python's error | a stored value of another type/shape: Python raises |  |
| 506 | `cue_plans_json` | B Python's error | a stored value of another type/shape: Python raises |  |
| 509 | `cue_plans_json` | B Python's error | a file Python can't read: its exception |  |
| 535 | `write_cues` | B Python's error | a stored value of another type/shape: Python raises |  |
| 569 | `undo_cues` | B Python's error | a stored value of another type/shape: Python raises |  |
| 672 | `write_grids` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/webjobs.rs (4)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 705 | `save_setting` | B Python's error | a stored value of another type/shape: Python raises |  |
| 817 | `text_of` | B Python's error | a stored value of another type/shape: Python raises |  |
| 829 | `asset` | B Python's error | a stored value of another type/shape: Python raises |  |
| 838 | `asset` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/analyze.rs (2)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 119 | `load_styles` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 120 | `load_styles` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |

## crates/app/src/appcmds.rs (2)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 326 | `plan` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 791 | `do_undo` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |

## crates/app/src/main.rs (2)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 306 | `main` | C gap | real: hype/stats/export with a tempo view loaded (no --native): library_note None |  |
| 326 | `main` | B unreachable | the hand-off itself: any None from native::run |  |

## crates/library/src/edit.rs (2)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 18 | `value_err` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |
| 97 | `find_track` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/app/src/parts.rs (1)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 223 | `separate_parts` | B Python's error | Python's exception already worded in Rust (Error::Py) |  |

## crates/app/src/webmedia.rs (1)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 720 | `piece_bounds` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/library/src/names.rs (1)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 62 | `plan` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/tags/src/id3/mod.rs (1)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 455 | `parse_header` | B Python's error | a stored value of another type/shape: Python raises |  |

## crates/tags/src/lib.rs (1)

| Line | fn | Class | What | Reached |
|---|---|---|---|---|
| 235 | `open` | B Python's error | a stored value of another type/shape: Python raises |  |

