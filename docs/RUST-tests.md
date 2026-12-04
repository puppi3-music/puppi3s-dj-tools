# pytest → Rust test map (stage 15-7, December 2026)

Every test in `tests/*.py` and where its check lives once Python is gone (docs/RUST.md, stage 15, row 15-7). The
pytest suite still runs until 15-9; a row is struck from the "to port" lists by the part that ports it.

Destinations:
- **R** `file::test`: a Rust test that already checks it.
- **G** `group`: a gate group (`dsp/check_native.py`) or `dsp/check_*.py` compares it with Python on real data;
  15-8 turns the gate's last run into golden files, so it stays checked: committed ones on made-up input (the CLI's
  answers: `crates/app/tests/goldens_cli.rs`; the NML text helpers and the tags on synthetic files:
  `crates/library/tests/goldens_nml.rs`, `goldens_tags.rs`), and the real-data groups' Python answers in the
  gitignored `goldens-local/` (`NATIVE_GOLDEN=1 .venv/bin/python dsp/check_native.py` replays them).
- **U** `crate/file`: to port as a unit test next to the code.
- **I** `tests/x.rs`: to port as an integration test in `crates/app/tests/`, through the binary (its CLI, or the
  page's endpoints on a test server) on conftest's made-up library (`tests/common/`), the analysis stood in for
  with the `stand-in` feature as `fake_analysis` did.
- **D**: dropped, with the reason. Mostly the "Rust equals Python" proofs of a port: with Python gone Rust is the
  reference, and the gates' goldens (15-8) keep the outputs pinned. A bug case inside such a test is still ported
  (U or I), with the answer written in.

Parts: **a** harness + Traktor/CLI end-to-end; **b** Rekordbox (a master.db builder); **c** sync and the
writers' bookkeeping; **d** the page; **e** pure units; **f** DSP and mix units.

**Ported so far** (each row's tests that moved; the rest of the row still to do):
- 15-7a: `tests/collection_write.rs` (scan_finds_the_tracks_traktor_has, write_into_traktor_and_undo,
  genres_only_in_traktor, first_scan_scores_hype, switch_back_after_the_collection_moved,
  unplugged_drive_keeps_its_tracks on Windows), `tests/names.rs`, `tests/cli.rs` (cli's analyze_out_makes_its_folder
  and bad_offset_stops_first, cues_show, cues_scan_fresh, tempo_lexicon_rs's tempo_status_before_the_data_folder_exists).
- 15-7b1: the master.db builder (`tests/common/rekordbox.rs`, the tables from `tests/fixtures/master-schema.sql`)
  and a stand-in Rekordbox (`FakeTraktor::rekordbox`); test_rekordbox.py whole (`tests/rekordbox.rs`: check_database,
  app_switch and page_switches_app_and_database in one page test; U: `native.rs::rb_rows_tests` playlists and
  genre_field, `webread.rs::rekordbox_track_meta_rows`, `library/rekordbox.rs` track_info_from_rows and
  all_open_keys_match_classic (+ rekordbox_sets' key_camelot_folded_minor), `library/traktor.rs::track_meta_fields`;
  tracks_and_info's counts in the page test); test_rekordbox_write.py whole (`tests/rekordbox_write.rs`;
  colour_mapping → U `rbsync.rs::colour_tests`).
- 15-7b2: an ANLZ .DAT writer (`write_dat`, `rb_anlz`, `grid_all` in `tests/common/rekordbox.rs`); test_rekordbox_cues.py
  whole (`tests/rekordbox_cues.rs`; grids_kept_until_master_db_changes → page_sees_master_db_changes, the page has
  no cache to keep; mp3_times_move_one_frame → U `library/rekordbox.rs` `shift_ms`); test_rekordbox_grids.py whole
  (`tests/rekordbox_grids.rs`); test_rekordbox_sets.py whole (`tests/rekordbox_sets.rs`; the two History tests read
  a built master.db through `library::rekordbox::history_rows` + `library::mixes::rb_histories`, as no command
  shows play lengths).
- 15-7c: test_backup_names.py whole (`tests/backups.rs`: pytest froze the clock, so every second of the next minute
  has its name freed by an undo and its "-2" taken; the order through five `traktor --undo --force`);
  test_offset_cache.py whole (`tests/offsets.rs`: real MP3 frames, with and without an Info frame, and cache.db's
  audio_offset rows after `grids check`: a row changed by hand stays, so the probe was skipped); test_stamp.py
  (`tests/stamp.rs` through `edit --colour`; stamp_key_orders_by_time → U `library/write.rs`); test_sync.py
  (`tests/sync.rs`, 17: hype can't be scored on 3 tracks, so hype is set in collection.db and the second write is
  the crates step's; scan_reads_every_dj_app through `scan --traktor`; copy_cues_count_the_free_slots… through
  `sync --copy --nml`; text_tells_a_step… → U `library/plans.rs::steps_of`, split out of native.rs;
  rekordbox_backups_in_time_order → U `library/rbwrite.rs`); test_sync_page.py whole (`tests/page_sync.rs`: the
  jobs' command lines from /api/jobs, labels, `undo` and `sync_undo` from /api/setup; EITHER_APP/TOUCHES_TRAKTOR
  aren't shown by the page); test_view_missing.py (`tests/page_tracks.rs`, on /api/tracks?lib=at-145).
- 15-7d1 (d is split: d1 the page's jobs and Setup, d2 model_switches, mygenres, update and standalone's page tests):
  test_doing.py whole (`tests/page_doing.rs`: /api/doing polled while the request runs; the guards → U `web.rs`);
  test_jobs.py whole (`tests/page_jobs.rs`: Stop on a page scan of slow stand-ins, a `brew` on the page's PATH that
  can't start; the CRLF reader → U `webjobs.rs`, Python's Windows line ends ported into it; new_labels' cache → D);
  test_colour_kept.py (`tests/page_colours.rs`, through /api/hold and /api/colours/forget); test_collection_choice.py's
  d tests (`tests/page_setup.rs`; Browse… through an `osascript`/`zenity` on the page's PATH); test_tools.py whole
  (U and `tests/page_setup.rs::page_buttons`); scanloop's Ctrl-C and clipdesc's page_job_arguments
  (`tests/page_jobs.rs`). The stand-in's table takes a third element, the seconds a track takes (`Lib::stand_in`).
- 15-7d2: test_model_switches.py whole (U in `bundle.rs`, `colors.rs`, `cues.rs`, `colortrain.rs`, `cuetrain.rs`, on
  pure parts split out as Python's monkeypatches stood in for the models; `tests/switches.rs`); test_mygenres.py
  whole (`tests/mygenres.rs`: embeddings put into cache.db with `store::emb_put` through `common::Sqlite`;
  known_genres/use_my_genres seen as the Setup status's `in_use`; the pre-switch database moved over by the
  binary's own `db()`, so the hand-set genre is put back as in the native database); test_update.py whole (U in
  `appcmds.rs`/`webjobs.rs` with a stored-zip writer; `tests/update.rs` with TRACK_ANALYZER_APP and
  TRACK_ANALYZER_RELEASES, never GitHub); test_standalone.py's 3 page tests (`tests/page_mix.rs`).
- 15-7e1 (e is split at a file boundary: e1 anlz_splice to jobs_rust, e2 mixtools_rs to warnings): unit tests
  beside the code, Python's answers written in. `library/anlz.rs` (a 32-byte header), `collection.rs` (to_row's
  odd result), `colledit.rs` (a hand value for a track not scanned), `keys.rs`, `edit.rs`, `mygenres.rs`,
  `find.rs` (`auto_collection_in`/`find_collection_in` take the Documents folders, `newer_collection_with` the
  collection found, as Python's monkeypatches gave them), `mixes.rs::tests_history`, `jobs.rs`; in crates/app
  `tk.rs` (untested Traktor versions), `webread.rs` (`label_with`: the app's name and the tempo view's state),
  `native.rs::dj_genre_tests` (the shipped dj_genres.json through `rules_of`). The library's unit tests run on an
  in-memory SQLite (`library::testsql::Mem`).
- 15-7e2: unit tests beside the code, Python's answers written in. `library/mixtools.rs` (report parts, clips,
  clipdesc, standalone), `mixes.rs` (speed and ties, the offset, highlights, the ro_uri folder through `library_at` and
  `mixtools::library_keys`, which open the file by its path, the view folders and an old view read without a write),
  `lexicon.rs` (the restore plan, Windows locations), `tempo.rs` (the report's limit, unload's kept colours),
  `text.rs` (with_hype), `model_files.rs` (plan_order), `store_tests.rs` (crates/store's puts, reads, migration,
  recovery and pruning on `testsql::Mem`: crates/store has no SQLite of its own), `collection.rs` (`under`; Windows'
  unplugged rule as `win_missing_for_good`, the folder check given), `traktor.rs`, `find.rs` (settings paths, moved
  Documents through `find_collection_in`; Windows' own Documents folder on Windows), `write.rs` (`running_from`,
  `set_info_attr`), `hype.rs` (a hand value for a gone track), `scanloop.rs`; in crates/app `mix.rs` (chapters,
  describe_highlights and _runs over the saved result, the tracklist check's parts: `stem`, `rejudged_basis` split
  out, the summary's tracklist line), `tk.rs` (`check_closed_with`: the running state given), `colorexplain.rs`,
  `webread.rs` (Lexicon's paths for /api/lexicon/missing), `native.rs` (crates_text's limit).
- 15-7f: unit tests beside the code, Python's answers written in. `app/grids.rs` (the envelope filters' butter
  properties), `analysis/lib.rs` and `app/mix.rs` (a NaN groove BPM's headline, the one-track mix through
  `standalone_steps`, split out; a suggestion's longest-heard track), `audio` (a file that isn't audio),
  `features/keycnn.rs` and `groove.rs` (too short, wrong weights, silence and short windows), `demucs` (ignored without
  the model), `app/bundle.rs` (a .joblib until its .json is newer), `library/clipcore.rs` (finding a clip by its
  sound, clip_files, partial frames, NaN durations), `mixtools.rs` (parse_at, line), `mixes.rs` (tracks_heard),
  `app/clips.rs` (video_offset), `library/standalone_tests.rs` (the 14 measuring tests on synthetic audio);
  `tests/clips.rs` (clips' and describe's messages); `tests/mygenres.rs` (a retrain removes an old my_genres.joblib).

| File | Tests → destination | Part |
|---|---|---|
| analysis_glue | all 5 (means/sums, window energy, arc/curve, label scores, rounding) → D: numpy reference; R `analysis::helpers`, `curve_splits_like_numpy`; G `scan`, `analyze` | – |
| anlz_splice | splice_keeps_everything_else → R `library/anlz.rs::splice_keeps_the_rest`; unreadable_anlz_is_not_analysed → U `library/anlz.rs` | e1 done |
| backup_names | a_name_undo_freed_is_skipped, undo_orders_same_second_backups_by_number → I `tests/backups.rs` | c done |
| cli | hidden_clips_describe… → R `main.rs::hidden_clips_describe_is_not_listed`; library_note_said_once_when_rust_hands_over → D (the hand-off goes at 15-9); analyze_out_makes_its_folder, bad_offset_stops_first → I `tests/cli.rs`; one_track_mix_keeps_going → G `mix` + U `app/mix.rs::one_track_mix_keeps_going` (`standalone_steps`, split out) | a done, f done |
| clipdesc | finds_a_clip_through_volume_and_noise, a_foreign_clip_is_not_placed, a_repeated_stretch_is_not_confident, silence_and_short_clips, clip_files → U `library/clipcore.rs`; parse_at, line → U `library/mixtools.rs::clipdesc_f`; video_offset_from_the_suggestions → U `app/clips.rs`; tracks_heard_longest_first → U `library/mixes.rs` + `app/mix.rs` (describe_highlights); page_job_arguments → I `tests/page_jobs.rs::clips_describe_page_job_arguments`; describe_end_to_end, rise_as_the_suggestions_measure_it (skipped: real recording) → D, G `clips` | f done, d done |
| clipdesc_main | rust_and_python_agree → D, G `check_clipdesc`; errors_agree (as `describe_errors_as_python`), a_clip_with_no_sound_is_a_message → I `tests/clips.rs`; clip_files_order → U `library/clipcore.rs::clip_files_in_name_order`; a_type_error_mid_run_is_not_run_twice → D (Python's re-run) | f done |
| clips_main | movement_is_numpys (skipped) → D; duration_nan_is_no_duration, cut_drops_a_partial_frame → U `library/clipcore.rs` (`duration_of`, `movement`: where the binary's clips reads them); broken_analyses_stop_cleanly, stale_preview_folder_is_kept → I `tests/clips.rs` | f done |
| collection_choice | pasted_path_is_used_everywhere, wrong_files_are_refused, only_this_page_may_choose, chosen_collection_gone_says_so, cancelled_dialog_changes_nothing → I `tests/page_setup.rs`; newer_traktor_version_is_offered, untested_traktor_versions_are_flagged → U `library/find.rs`; windows_dialog_script_parses → U `app/webwrite.rs` (Windows only); traktor_folder_beats_its_copy → D (same as find_library's Rust one); windows_dialog_script_parses was ported in d1 | d done, e1 done |
| collection_rust | scan_same_both_sides → D (the scan itself: traktor_write's I); helpers_same → R `library/collection.rs::helpers`; to_row_odd_result_same → U `library/collection.rs` | e1 done |
| colledit_rust | writes_same_both_sides → D, G `collection`, `tags`, `edit`; fixed_bugs (each case) → U `library/colledit.rs` | e1 done |
| colour_explain | history_plays_in_play_order → R `app/colorexplain.rs::history_plays_in_play_order` | – |
| colour_kept | forget_takes_only_that_track_off → I `tests/page_colours.rs` | d done |
| cues_scan_fresh | cues_scan_fresh_cache → I `tests/cli.rs` (if it runs without the models; else G `cues`) | a |
| cues_show | show_unreadable_file → I `tests/cli.rs` | a |
| decode | rust_decode_is_pyavs, rust_stems_are_pyavs, damaged_mp3_skips_the_same_packets → D: PyAV reference; R `audio` unit tests; G `scan`, `mix`; missing_and_unreadable → R `audio::missing_file_is_not_found` + U `audio::junk_is_unreadable_not_missing` | f done |
| demucs | same_stems_every_run → U `demucs::tests::same_stems_every_run` (`#[ignore]`: the model isn't in the repo; `TRACK_ANALYZER_DEMUCS_MODEL=<htdemucs.onnx> cargo test -p demucs -- --ignored`) | f done |
| dj_genres | all 8 rules → U `app/native.rs::dj_genre_tests` (the shipped JSON through `rules_of`: crates/analysis can't read JSON without `core`); the timeline's median → R `analysis/pipeline.rs::small_steps` | e1 done |
| doing | a_slow_request_is_named_while_it_runs, the_setup_checks_name_each_part, saved_mix_says_when_it_was_analysed → I `tests/page_doing.rs`; steps_show_while_they_run_and_go_after, a_failed_step_is_cleared → U `app/web.rs` (the guards) | d done |
| edits_rust | odd_camelot_is_no_key, report_skips_odd_cnn_key, report_negative_show_lists_none, superscript_digit_is_our_error, key_suffix_any_case, undo_in_field_order, tempo_state_not_an_object → U `library` (keys/edit/mygenres); rust_answers → D | e1 done |
| features | halving_is_soxr_hq, keycnn_spectrogram_and_key, keycnn_net_alone, groove_window, groove_spectra → D: librosa reference; R `features` unit tests; G `scan`, `keys`; keycnn_too_short, keynet_rejects_wrong_weights → U `features/keycnn.rs`; groove_short_and_silent → U `features/groove.rs::short_and_silent_as_python` (Python's answers written in) | f done |
| find_library | wrong_types_in_settings_count_as_not_chosen, auto_collection_takes_only_files, choose_writes_the_same_file, linux_message, settings_bigint_falls_back (as `settings_bigint_is_refused_and_kept`: the binary can't hold the int, so it's a ValueError and the file is left as it was), traktor_folder_beats_its_copy_in_rust → U `library/find.rs`; rust_answers_and_agrees → D, G `check_find` | e1 done |
| grids_rust | envelope_filters_are_scipys → U `app/grids.rs` (what makes them butter's, not scipy's numbers again: -3 dB at the band edges, 0 dB in the middle, zi a step's steady state) | f done |
| groove_rust | summarize_and_breakdowns_match_python, evidence_why_headline_match_python → D, G `mix`; nan_score_does_not_panic → U `analysis/lib.rs::nan_score_does_not_panic` + `app/mix.rs::nan_groove_bpm_headline_as_python` | f done |
| history_find | all 5 → U `library/mixes.rs::tests_history` | e1 done |
| jobs | stop_button_stops_a_job_cleanly, a_job_that_wont_start_leaves_the_page_free (Unix), commands_run_below_normal_priority (Windows) → I `tests/page_jobs.rs`; new_labels_recount_on_app_switch_and_master_db_write → D (the page keeps no cache of the counts: /api/to-learn reads the chosen app on each ask); log_lines_with_windows_line_ends, log_meter_on_mac_and_linux → U `app/webjobs.rs::log_lines_with_windows_line_ends` | d done |
| jobs_rust | tempo_view_name_float_cant_read, sync_record_not_an_object, sync_record, rekordbox_caches_apart, app_label, coloured_and_command_line → U `library/jobs.rs`; build_same, scan_counts_same (skipped) → D; rekordbox_caches_apart → D (no cache in Rust); app_label → U `app/webread.rs::jobs_say_the_app` | e1 done |
| mix_pool | both → D: AudioPool reference; G `mix` | – |
| mixtools_rs | report_parts, clips, clipdesc, standalone: each case → U `library/mixtools.rs::tests_e2` with Python's answers written in | e2 done |
| ml | round_trip_and_predictions → R `ml::json_numbers_round_trip`, `tree_and_logistic`; newer_joblib_is_exported_again, trained_in_rust_saved_as_json_old_joblib_still_loads → U `app/bundle.rs::joblib_until_its_json_is_newer` + I `tests/mygenres.rs` (a retrain removes the .joblib); unknown_models_stay_python → D; cue_fits_in_rust_save_the_json_sklearn_would → D: sklearn reference; G `cuetrain` | f done |
| model_switches | starter_until_trained_then_measured_auto_then_your_choice, track_hash_same_release_same_hash → U `app/bundle.rs` (`switch_mode`, `hash_of`); old_starter_cue_features_are_not_mixed_in, both_mixes_cue_and_loop_scores_per_bar → U `app/cues.rs` (`scores`); both_mixes_colour_positions_by_the_measured_share → U `app/colors.rs` (`predict_with`); the 3 colour measurements, disagreements_are_plain_numbers → U `app/colortrain.rs` (`measured`, `disagreements`); the 2 cue measurements → U `app/cuetrain.rs` (`measured`); cli_switch_shows_and_refuses_like_the_page, page_switches_colours_as_a_job_and_cues_at_once, set_mode_refuses_what_cant_apply → I `tests/switches.rs` | d done |
| mygenres | all 12 → I `tests/mygenres.rs` (collect_tagged_set_groups_by_each_files_genre_tag too, through `train --by-tag`: it reads real tags, which only tests/common can write to audio) | d done |
| names | names_written_stamped_and_undone → I `tests/names.rs` | a |
| nets | runtime, errors → R `nets::version_is_2_15`, `errors`; head, graph_two_outputs → D: Python TF reference; R `nets::runs_a_graph`; G `scan` | – |
| offset_cache | both → I `tests/offsets.rs` | c done |
| paths | windows_location, mac_location_unchanged → U `library/traktor.rs::tests_paths`; windows_playlist_key_is_the_same_track → U `app/colorexplain.rs`; settings_paths → U `library/find.rs::tests_paths`; under_windows, under_posix, unplugged_drive_windows → U `library/collection.rs::tests_paths` (`win_missing_for_good`, Windows' folder check given); running_state → U `library/write.rs::running_from` (a tasklist or pgrep that can't start: `output().ok()?` in `tk::running_state`); cant_tell_means_ask_not_write, running_refuses_even_when_told_closed → U `app/tk.rs` (`check_closed_with`); lexicon_locations → U `library/lexicon.rs`; lexicon_missing → U `app/webread.rs` (`lexicon_known`) | e2 done |
| plans | both → D, G `sync`, `copy`, `rbsync` | – |
| ref_index | search_index_is_current → the script's own `--check` (`python3 .claude/skills/update-docs/scripts/ref_index.py --check`: stdlib only, doesn't import the app); 15-9 runs it in CI in place of the pytest | e2 done |
| rekordbox | key_camelot → R `library/rekordbox.rs::key_camelot_as_python`; all_open_keys_match_classic → U `library/rekordbox.rs`; tracks_and_info → U `library/rekordbox.rs::track_info_from_rows` + the page test's track and missing counts; playlists_skip_smart_empty_and_own, genre_field → U `app/native.rs::rb_rows_tests`; track_meta_rows → U `app/webread.rs`; traktor_track_meta → U `library/traktor.rs`; cues → D (rekordbox.cues has no caller; Rust never had it); check_database, app_switch, page_switches_app_and_database → I `tests/rekordbox.rs` (one page test); pyrekordbox_installed → D | b1 done |
| rekordbox_cues | all 10 → I `tests/rekordbox_cues.rs` (grids_kept_until_master_db_changes → page_sees_master_db_changes: the page has no cache; mp3_times_move_one_frame → U `library/rekordbox.rs`; write_cues_steps_over_a_cue_with_no_time: the Rust side only) | b2 done |
| rekordbox_grids | all 4 → I `tests/rekordbox_grids.rs` (the ANLZ .DAT writer `write_dat` in tests/common) | b2 done |
| rekordbox_sets | key_camelot_folded_minor → U `library/rekordbox.rs` (done in b1); the other 6 → I `tests/rekordbox_sets.rs` (the History two through `library` on a built master.db) | b2 done |
| rekordbox_write | colour_mapping → U `app/rbsync.rs`; jobs_say_the_app → U `app/webread.rs::jobs_say_the_app` (e1); the rest → I `tests/rekordbox_write.rs`: dry_run, write_then_undo (the hype written by `edit --hype` on a Comment holding one: `hype --traktor` scores 20 tracks or none; write_hype's comment_updated/kept_your_text counts: `hype_counts_comments_and_your_text`, through `hype --traktor --remove`, in 15-7f), undo_refuses_after_change, refuses_while_rekordbox_runs (a stand-in Rekordbox process; TRACK_ANALYZER_CONTAINER=1 for "can't tell"), backups_keep_ten (11 writes, the real limit), hand_edit, sync_replaces_smartlists, tracking_back_on → writes_bump_the_update_count (pyrekordbox's class flag has no Rust side), added_tracks_dated (TRACK_ANALYZER_REKORDBOX_CLOCK), read_leaves_no_wal_files; the Python-side params → D | b1 done |
| ro_uri | library_under_odd_path → U `library/mixes.rs::tests_e2` (`library_at` and `mixtools::library_keys` open the file by its path, no URI to cut) | e2 done |
| scanloop_rust | scan_loop_same_both_sides → D; scan_stops_on_ctrl_c_as_python → I `tests/page_jobs.rs::scan_stops_on_ctrl_c` (Unix: a real Ctrl-C into a scan of slow stand-ins: Rust checks the stop between jobs, so the job in flight is saved, where Python's injected KeyboardInterrupt lost it); sqlite_errors_keep_their_type → R `app/fail.rs::sqlite`; write_tags_check_in_order_typed → R `library/scanloop.rs::fields`; traktor_info_not_finite_is_none → U `library/scanloop.rs`; fold_bpm_infinity_returns → R `library/scanloop.rs::fold` | d done, e2 done |
| smalls_rust | with_hype → U `library/text.rs`; plan_order → U `library/model_files.rs`; warning_with_lone_surrogate_is_logged → D (the binary has no Python warnings, and a Rust string holds no lone surrogate); cut_short_download_is_not_kept → R `library/model_files.rs::curl_drops_a_stalled_download`; its size check → D (the binary has no urllib fallback: no curl means no download, and curl -f fails a transfer cut short) | e2 done |
| stamp | tagger_comment_blocks_only_while_file_is_newer → I `tests/stamp.rs`; stamp_key_orders_by_time → U `library/write.rs` | c done |
| standalone | the 14 measuring ones → U `library/standalone_tests.rs` (`standalone_find::find` with a test `Hooks`, synthetic tracks); mix_job_passes_the_standalone_ticks, preview_plays_only_the_recording_a_saved_mix_names, export_cuts_the_piece_as_adjusted_with_tags → I `tests/page_mix.rs` | f done, d done |
| store | keys → R `store::key_matches_python`; python_json → R `store/pyjson.rs`; puts_and_reads, migration_from_an_old_file, recover_and_prune → U `library/store_tests.rs` (crates/store on `testsql::Mem`) | e2 done |
| sync | 17 → I `tests/sync.rs`; text_tells_a_step_that_ran_from_a_skipped_one → U `library/plans.rs`; rekordbox_backups_in_time_order → U `library/rbwrite.rs` | c done |
| sync_page | all 4 → I `tests/page_sync.rs` | c done |
| tempo_lexicon_rs | shifted_colour_rounds_to_even_and_clips → R `library/tempo.rs::shifted`; paths_and_smartlist → R `library/lexicon.rs::paths_like_python`; restore_plan_on_saved_state → U `library/lexicon.rs`; report_negative_limit_shows_none → U `library/tempo.rs::tests_e2` (the binary takes a negative limit as 0 before `report`); odd_values_fall_back_to_python → D; tempo_status_before_the_data_folder_exists → I `tests/cli.rs` | a done, e2 done |
| tempo_unload_colours | kept_colour_shown → U `library/tempo.rs::tests_e2` | e2 done |
| tools | rubberband_download_is_checked → U `app/appcmds.rs` (`unpack_rubberband`, split out); install_buttons → U `app/webread.rs::install_buttons` (`installer`, split out) + `library/jobs.rs::install_jobs`; model_download_reports_missing_required_models → U `library/model_files.rs::model_download_plan`; page_shows_the_install_button, undo_anyway_passes_force → I `tests/page_setup.rs::page_buttons` (the page read as text) + `tests/page_sync.rs` (traktor_undo's force); install_rubberband_and_stretch, install_button_installs_rubberband (Windows and the network) → D (the download is checked by unpack_rubberband's test; the real one is the installers' smoke test, 15b) | d done |
| tracklist_check | check_odd_view_folder_no_title_no_bpm → U in its parts: `library/mixes.rs` (`views` skips at-1.2.3), `app/mix.rs` (`stem("")`, `rejudged_basis` with no BPM, the summary's tracklist line; `check` measures real audio: G `mix`); in_view_restores_stretch_and_writes_nothing → U `library/mixes.rs` (`view_stretch` on an old view: no write, no stretch; the binary keeps no globals to restore); check_rust_matches_python → D | e2 done |
| tracklist_clips_rs | offset, highlights → U `library/mixes.rs::tests_e2`; chapters, describe_highlights, _runs → U `app/mix.rs` (the binary's versions over the saved result; crates/py's go at 15-9) | e2 done |
| tracklist_speed_ties | all 3 → U `library/mixes.rs::tests_e2` | e2 done |
| traktor_write | scan_finds_the_tracks_traktor_has, write_into_traktor_and_undo, genres_only_in_traktor, first_scan_scores_hype, switch_back_after_the_collection_moved, unplugged_drive_keeps_its_tracks (Windows) → I `tests/traktor_write.rs`; hype_hand_value_for_a_gone_track → U `library/hype.rs::tests_e2`; info_attr_with_raw_gt_in_comment → U `library/write.rs`; crates_text_negative_limit_shows_none → U `app/native.rs::crates_text_tests`; collection_found_in_moved_documents → U `library/find.rs::tests_paths` (the Documents folders given to `find_collection_in`); windows_knows_its_documents_folder → U `library/find.rs` (Windows only) | a done, e2 done |
| update | install, undo, rollback, refused zips, the dev build's COMMIT, a_failed_write_leaves_no_temporary_file (Unix), the git move → U `app/appcmds.rs` (`install_zip_with`, `undo_at`, `git_update` take the app and backups folders); releases, pick, check, versions, steps, a_container_updates_like_any_other_install → U `app/webjobs.rs` (`releases_with`, `check_at`, `steps_in`, `install_kind_at`); a_running_program_is_moved_aside → R (Windows); update_says_so_when_already_newest, the_page_runs_update_as_a_previewed_writer, the_channel_setting, the 3 launcher tests → I `tests/update.rs` | d done |
| view_missing | view_missing_counts_what_a_view_scan_would_add → I `tests/page_tracks.rs` | c done |
| warnings | warnings_go_to_log_once, user_settings_win → D (the binary has no Python warnings to route; `library/warnlog.rs` is called only by crates/py and goes with it at 15-9) | e2 done |
