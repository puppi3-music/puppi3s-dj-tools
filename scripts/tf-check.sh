#!/bin/sh
# A built binary run as an install would (docs/RUST.md stage 15-5d): `setup --no-maest` downloads the models and this
# system's TensorFlow into a fresh data folder, then `analyze` runs on a few synthetic tracks (made here with Python's
# standard library: no music files on CI). Stage 15-5d also compared those results with the pinned tensorflow wheel's
# library (identical on Linux and Windows); that comparison went with Python in 15-9 (model_files pins each download's
# sha256).
#   sh scripts/tf-check.sh <folder with the binary> <work folder>
#   TF_CHECK_MODELS=data/models sh scripts/tf-check.sh ...   the models copied, not downloaded
# app.yml runs it on target/app-dist/.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
bin=$1 work=$2
exe="$bin/dj-track-analyzer"; [ -f "$exe.exe" ] && exe="$exe.exe"
py=$(command -v python3 || command -v python)
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) win=1 ;; *) win= ;; esac
rm -rf "$work" && mkdir -p "$work/audio" "$work/home"
work=$(cd "$work" && pwd)
# nothing from the user's own setup: no TensorFlow given, no user's Traktor
export HOME="$work/home" USERPROFILE="$work/home"
unset TRACK_ANALYZER_TENSORFLOW

echo "making 3 synthetic 60 s tracks (about 10 s each)"
"$py" -I - "$work/audio" <<'EOF'
# three 60 s stereo 16-bit WAVs: kick, bass, a chord pad and hats at 124, 128 and 140 BPM (seeded noise)
import math, random, struct, sys, wave
sr = 44100
for n, (bpm, root) in enumerate([(124, 55.0), (128, 49.0), (140, 61.74)]):
    rnd, beat, frames = random.Random(n), 60 / bpm, bytearray()
    chord = [root * 4 * r for r in (1, 1.2, 1.5)]
    for i in range(sr * 60):
        t = i / sr
        b = t % beat
        kick = math.sin(2 * math.pi * (50 + 120 * math.exp(-b * 30)) * b) * math.exp(-b * 8)
        off = (t + beat / 2) % beat
        bass = 0.4 * math.sin(2 * math.pi * root * t) * (1 - math.exp(-off * 20)) * math.exp(-off * 3)
        pad = 0.08 * sum(math.sin(2 * math.pi * f * t) for f in chord) * (0.6 + 0.4 * math.sin(2 * math.pi * t / (beat * 16)))
        hat = 0.15 * (rnd.random() * 2 - 1) * math.exp(-((t + beat / 2) % (beat / 2)) * 60)
        v = max(-1.0, min(1.0, 0.6 * kick + bass + pad + hat))
        s = int(v * 32000)
        frames += struct.pack("<hh", s, s)
    print(f"  made synth-{bpm}.wav", flush=True)
    with wave.open(f"{sys.argv[1]}/synth-{bpm}.wav", "wb") as w:
        w.setnchannels(2), w.setsampwidth(2), w.setframerate(sr), w.writeframes(bytes(frames))
EOF

# run <data folder>: analyze each track into <data folder>/<name>.json
run() {
  for f in "$work"/audio/*.wav; do
    a=$f; [ -n "$win" ] && a=$(cygpath -w "$f")
    t0=$(date +%s)
    TRACK_ANALYZER_HOME="$1" "$exe" analyze "$a" > "$1/$(basename "$f" .wav).json"
    echo "  analyze $(basename "$f"): $(( $(date +%s) - t0 )) s"
  done
}

# TF_CHECK_MODELS=<models folder>: its model files copied in first (setup then fetches only TensorFlow), for a run
# that downloads only TensorFlow (app.yml keeps them between runs)
if [ -n "${TF_CHECK_MODELS:-}" ]; then
  mkdir -p "$work/a/models"
  for f in "$TF_CHECK_MODELS"/*.pb "$TF_CHECK_MODELS"/*.json; do case "$f" in *maest*) ;; *) cp "$f" "$work/a/models/" ;; esac; done
  echo "models copied from $TF_CHECK_MODELS"
fi
echo "setup --no-maest into a fresh data folder (models and TensorFlow downloaded)"
TRACK_ANALYZER_HOME="$work/a" "$exe" setup --no-maest
ls "$work/a/models/tensorflow-2.15.0"
echo "analyze with the downloaded TensorFlow"
run "$work/a"
