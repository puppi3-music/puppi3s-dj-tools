# Puppi3's Track Analyzer: context for Claude

Local music-analysis tool for DJs: BPM, key/Camelot, subgenre, mood, a learned Traktor colour scale and a hype
score, synced into Traktor Pro 4 or Rekordbox 7 (optionally Lexicon), with a local web page.
macOS (Apple silicon), Windows and Linux x86_64 (Linux has no Traktor: those steps say so). One Rust binary,
`dj-track-analyzer`, since 2.0 (no Python, no uv). Data dir: `TRACK_ANALYZER_HOME`, else a
checkout's `data/`, else the per-user folder (`host::user_home`; a zip's `data/` moves there once).

Docs: README.md (install + full reference), docs/GUIDE.html (task-first guide, self-contained, opened in a browser), docs/commands/ (command reference, a page per area;
`ref_coverage.py` checks it; `ref_index.py` rebuilds its search index after a page changes),
docs/IDEAS.md (features, ideas, tried-and-failed), docs/WINDOWS.md (what a Windows port needs), docs/RELEASING.md
(version bump PR, `AFTER` steps, tag `v<version>`). Keep them in sync when commands, options or numbers change: the
`/update-docs` skill does this (`.claude/skills/update-docs/scripts/doc_drift.py` lists CLI options the docs miss).
Public docs stay impersonal: numbers come from "a test collection of about 470 tracks", no personal track names.

A gitignored `CLAUDE.local.md` may hold one developer's own setup, collection facts and history. Personal
details go there, never in this file.

## Working style
- Ask before design decisions; make new behaviour optional behind flags.
- Anything that writes to files, Traktor or Lexicon gets `--dry-run`, a backup and an undo path.
- Real Essentia models can't be downloaded in sandboxes; tests there use stand-ins for the TF models.
  Real-model behaviour is only verified by runs on a Mac, or in the Docker test image (below), which has them.
- Tests: `cargo test` (each crate's unit tests; `crates/app/tests/` runs the binary end to end on a made-up library
  and Traktor collection in a temp home, with a stand-in analysis behind the `stand-in` feature: scan, tag, Traktor
  and Rekordbox writes/undo, the page's API, update and Windows path rules are real). `sh scripts/app-build.sh suite`
  runs them all as CI does (`.github/workflows/tests.yml`: Ubuntu, macOS, Windows, and each launcher started until
  the page answers). docs/RUST-tests.md maps 1.x's `tests/*.py` to the Rust tests that replaced them.

## Files
Code is the Cargo workspace (`Cargo.toml`): `crates/*` and `dsp/`. `sh scripts/app-build.sh` builds
`target/release/dj-track-analyzer` with FFmpeg's libraries beside it (a bare `cargo build` doesn't place them);
no command prints the help. Shipped files the binary reads (the page `web/`, `dj_genres.json`, the starter models and
key weights in `starter/`) are in `resources/`, found beside `bin/` (zip) or `target/` (checkout). Saved run output
goes in `logs/` (gitignored). Skill scripts run the binary or read the Rust sources. `pyproject.toml` and
`src/dj_track_analyzer/cli.py` are only the shim a 1.x launcher runs after an update: it starts the binary.
Notes, bugs.md and RUST.md name 1.x's Python code (`cues.py`'s `scan`, `analysis.resolve_audio`): the Rust function
that ports one names it in its doc comment, so `grep -rn resolve_audio crates/` finds it.

| Area | Where (crates/…) | Detail in |
|---|---|---|
| CLI | `app`: `main.rs`, `argparse.rs` (argparse's port: same help and errors), `spec.rs` (commands and options, edited by hand), `native.rs` (runs each command; one file per area below), `fail.rs` (worded errors) | docs/notes/core.md, docs/RUST.md |
| One track's analysis | `analysis` (`pipeline.rs`, `groove.rs`), `features` (`keycnn.rs`, CQT, chroma, HPSS), `nets` (TF's C API; `app/tflib.rs` finds or downloads TF), `audio` (FFmpeg), `dsp/` (Essentia's DSP bit for bit), `store` (`cache.db`, `settings.json`); `app/analyze.rs`, `media.rs` | docs/notes/core.md, pipeline.md, dsp.md |
| Scan, collection | `app/scanhost.rs`, `workers.rs`; `library/scanloop.rs`, `collection.rs` (`collection.db`, CSV) | docs/notes/core.md |
| Traktor | `library/traktor.rs`, `write.rs`, `xml.rs`; `app/tk.rs` | docs/notes/core.md |
| Colours, hype, sets | `app/colors.rs`, `colortrain.rs`, `colorapply.rs`, `colorexplain.rs`, `colordeep.rs`, `bundle.rs`; `library/hype.rs`, `setplan.rs`; `ml` (sklearn's models, saved as JSON) | docs/notes/colours-hype-set.md |
| Tempo view, Lexicon | `app/tempscan.rs`, `lexicon.rs`; `library/tempo.rs`, `lexicon.rs` | docs/notes/tempo-lexicon-mixes.md |
| Clips, mixes, tracklists | `app/clips.rs`, `mix.rs`; `library/clipcore.rs`, `mixes.rs`, `mixtools.rs`, `standalone*.rs` | docs/notes/tempo-lexicon-mixes.md |
| Web page | `app/web.rs` (server on 127.0.0.1:8766), `webread.rs`, `webwrite.rs`, `webmedia.rs`; `resources/web/` (`index.html`, `style.css`, `js/*.js`) | docs/notes/web.md |
| Jobs, setup, update | `app/webjobs.rs`, `appcmds.rs` (`setup`, `update`), `zipread.rs`; `library/jobs.rs`, `model_files.rs` | docs/notes/web.md |
| Rekordbox, sync | `library/rekordbox.rs`, `rbwrite.rs`, `anlz.rs`, `plans.rs`; `app/rbsync.rs` | docs/notes/rekordbox.md, cues-grids.md |
| Cues, grids | `app/cues.rs`, `cuetrain.rs`, `cuebars.rs`, `grids.rs`, `parts.rs`; `library/cues.rs`; `demucs` | docs/notes/cues-grids.md |
| Keys, genres | `features/keycnn.rs`; `library/keys.rs`, `mygenres.rs`; `app/genretrain.rs`; `resources/dj_genres.json` | docs/notes/keys-genres.md |
| Tags | `tags` (mutagen's layouts byte for byte) | docs/notes/bugs.md |

## Before you change something
- Read the matching `docs/notes/*.md` first (table above), and **docs/notes/bugs.md** before touching caches,
  cache keys, Traktor/NML writes, tags, model inputs or the BPM/tempo logic: it lists bugs not to reintroduce.
- Read **docs/notes/tried.md** before proposing a speed or accuracy idea: it lists what was tried and didn't help.
- Traktor NML facts (verified on real files) are in docs/notes/core.md.
- New facts go in the matching notes file, not here; keep this file short (it loads in every session).
- Big generated files (`dsp/src/bpm_tables.rs`, `fftw_codelets.rs`, `mid_qual_coeffs.rs`, model files) are
  excluded from search by `.ignore`; never read them whole.
