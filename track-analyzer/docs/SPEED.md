# How fast is 2.0

Version 2.0 is one program written in Rust. Before, it was Python plus a set of Python libraries. Everything
a DJ does with it, from the first scan to a recorded mix's tracklist, takes **half the time it took in 1.5.0**,
and gives **exactly the same results**.

## The numbers

Both versions ran the same commands on the same test collection of about 490 tracks (mostly house and techno). Each started from an empty data folder, as a new user does.

<!-- bench:start -->
| Task | v1.5.0 | 2.0 | Faster | Biggest process (v1.5.0 → 2.0) |
|---|---:|---:|---:|---:|
| First scan (every file analysed) | 45.3 min | 37.6 min | 1.2× | 3.2 GB → 4.0 GB |
| Scan again, nothing new | 0.4 s | 0.8 s | 0.5× | 0.0 GB → 0.1 GB |
| Keys (MusicalKeyCNN, every track) | 8.6 min | 1.6 min | 5.3× | 2.0 GB → 1.9 GB |
| Cue suggestions (`cues scan`) | 26.3 min | 1.5 min | 17.2× | 1.9 GB → – |
| Beat-grid check (`grids check`) | 3.1 min | 2.0 min | 1.6× | 3.0 GB → 2.7 GB |
| Learn the colour scale (`colors train`) | 16.8 s | 6.8 s | 2.5× | 0.9 GB → – |
| A recorded mix with its tracklist | 5.0 min | 1.1 min | 4.7× | 8.2 GB → 6.4 GB |
| **All of the above** | **1 h 29 min** | **43.9 min** | **2.0×** | |
<!-- bench:end -->

**Cue suggestions went from 26 minutes to 90 seconds.** Listening to every bar of every track for phrases,
breakdowns and loops was the slowest thing after the first scan. Now it's quick enough to run any time.

**Keys, a recorded mix and the colour scale** are 2.5 to 5 times faster, and use far less of your computer on the
way: keys took 10 CPU-minutes instead of 78, the mix 6 instead of 29.

**The first scan is about 20% faster.** Most of a scan is the neural networks that hear style, mood and
instruments. They are the same networks, on the same TensorFlow library, in both versions: that's how the results
stay identical, so there's no rescan when you update. The speed-up is everything around them: decoding, loudness,
BPM, keys and the bookkeeping.

**A scan with nothing new is a fraction of a second either way.** 2.0 is 0.4 s slower here. You won't notice
that.

## Same answers

After every task both data folders were compared track by track: all 492 tracks have the same BPM, key, Camelot,
loudness, three genres, Discogs styles, CNN key, colour and hype. The cue bars and waveforms the cue suggestions
are built from are the same byte for byte. Your existing data folder carries over with no rescan.

## How it was measured

- **Script:** `scripts/bench.py` (`python3 scripts/bench.py --help`). It installs 1.5.0 from its release tag with
  its own `uv sync`, then runs each task on both versions. Each version has its own copy of the DJ app's
  collection and its own data folder, so the real library is only read.
- **Machine:** a MacBook Pro (M1 Pro, 10 cores, 32 GB), with the default number of workers (5 for the scan).
- **Order:** each task ran once on each version, in alternating order. The first version to run reads the music
  from disk; the second may find some of it already in memory. Decoding and the networks take far longer than reading the
  files, so this should matter little.
- **The machine was in everyday use** (a browser and chat apps open), not idle.
- **Building on each version's own work:** every task after the first scan uses that version's own cache, as it
  would for you, so the total is the fairest single number.
- **Memory** is the peak of the biggest single process. A sum over the workers would count the model files they
  share once per worker. 2.0's first scan peaks higher per process (4.0 GB against 3.2 GB) but runs one process
  fewer. Two of 2.0's runs, cue suggestions and the colour scale, were measured again after fixing two bugs this
  benchmark found (below) with `/usr/bin/time`, which gives no memory figure.
- **Two bugs found and fixed on the way:** 2.0's first `cues scan` on a new data folder fell back to the old
  Python code, and file names with accents were cached under a different spelling, so hype left those
  tracks out. Both are fixed; the table and the "same answers" check are from after the fixes.
