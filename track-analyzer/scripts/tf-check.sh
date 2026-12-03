#!/bin/sh
# A built binary run with no .venv (docs/RUST.md stage 15-5d): `setup --no-maest` downloads the models and this
# system's TensorFlow into a fresh data folder, then `analyze` runs on a few synthetic tracks (made here with Python's
# standard library: no music files on CI). With `wheel`, the same tracks again in a second data folder with the
# pinned tensorflow wheel's library (tensorflow-intel's .pyd on Windows, with the python311.dll of the Python running
# this; the wheel's libtensorflow_cc on Linux): the analyze JSON (but its timings) and the cache's emb and deep rows
# must be identical. macOS arm64's download is that wheel already.
#   sh scripts/tf-check.sh <folder with the binary> <work folder> [wheel]
#   TF_CHECK_MODELS=data/models sh scripts/tf-check.sh ...   the models copied, not downloaded
# app.yml runs it on target/app-dist/; Python 3.11 must be first on PATH for `wheel` on Windows.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
bin=$1 work=$2 cmp=${3:-}
exe="$bin/dj-track-analyzer"; [ -f "$exe.exe" ] && exe="$exe.exe"
py=$(command -v python3 || command -v python)
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) win=1 ;; *) win= ;; esac
rm -rf "$work" && mkdir -p "$work/audio" "$work/home"
work=$(cd "$work" && pwd)
# nothing from a checkout: no .venv's TensorFlow, no Python to hand a command to, no user's Traktor
export TRACK_ANALYZER_NO_VENV=1 TRACK_ANALYZER_PYTHON="$work/no-python" DJTA_WHY=1 HOME="$work/home" USERPROFILE="$work/home"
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
# that shouldn't depend on essentia.upf.edu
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
[ "$cmp" = wheel ] || exit 0
[ "$(uname -s)" != Darwin ] || { echo "macOS's download is the wheel: nothing to compare"; exit 0; }

# the pinned wheel (uv.lock's), only its library unpacked
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
if [ -n "$win" ]; then
  url=https://files.pythonhosted.org/packages/4c/48/1a5a15517f18eaa4ff8d598b1c000300b20c1bb0e624539d702117a0c369/tensorflow_intel-2.15.0-cp311-cp311-win_amd64.whl
  sha=4710b0ea84defaafc0d6cc51162ebef8b07da015fc68375661451861c5bf4421
  # laid out as a virtual environment, so crates/nets finds python311.dll through its pyvenv.cfg as in a checkout
  libdir="$work/venv/Lib/site-packages/tensorflow/python" files='tensorflow/python/_pywrap_tensorflow_internal.pyd'
  lib="$libdir/_pywrap_tensorflow_internal.pyd"
  mkdir -p "$libdir"
  echo "home = $("$py" -I -c 'import sys; print(sys.base_prefix)')" > "$work/venv/pyvenv.cfg"
  "$py" -I -c 'import sys; assert sys.version_info[:2] == (3, 11), sys.version' || { echo "the wheel's .pyd needs Python 3.11" >&2; exit 1; }
else
  url=https://files.pythonhosted.org/packages/93/c0/a774286d0383419f558deb27096e5de9f9facd6c27df8e9f9af6fba2f77e/tensorflow-2.15.0-cp311-cp311-manylinux_2_17_x86_64.manylinux2014_x86_64.whl
  sha=dee8ec2b2c6c942ae65d25746e53cdc475e82d5fcbbb3009ce47f5963d69ebfc
  libdir="$work/wheel" files='tensorflow/libtensorflow_cc.so.2 tensorflow/libtensorflow_framework.so.2'
  lib="$libdir/libtensorflow_cc.so.2"
fi
[ -f "$root/uv.lock" ] && ! grep -q "$sha" "$root/uv.lock" && { echo "uv.lock no longer pins $sha: update tf-check.sh" >&2; exit 1; }
whl="$root/target/wheels/$(basename "$url")"
if [ ! -f "$whl" ] || [ "$(sha256 "$whl")" != "$sha" ]; then
  echo "downloading $(basename "$url")"
  mkdir -p "$root/target/wheels" && curl -fsSL --retry 3 -o "$whl" "$url"
  [ "$(sha256 "$whl")" = "$sha" ] || { echo "$(basename "$url"): wrong sha256" >&2; rm -f "$whl"; exit 1; }
fi
# shellcheck disable=SC2086
unzip -q -o -j "$whl" $files -d "$libdir"
mkdir -p "$work/b" && cp -R "$work/a/models" "$work/b/"
echo "analyze with the wheel's library ($lib)"
l=$lib; [ -n "$win" ] && l=$(cygpath -w "$lib")
TRACK_ANALYZER_TENSORFLOW="$l" run "$work/b"

"$py" -I - "$work" <<'EOF'
# the two runs side by side: JSON (but its timings) and the cache's emb and deep rows, every column
import json, pathlib, sqlite3, sys
w = pathlib.Path(sys.argv[1])
same = diff = 0
for a in sorted((w / "a").glob("*.json")):
    ja, jb = (json.loads(p.read_text()) for p in (a, w / "b" / a.name))
    for j in (ja, jb):
        j.pop("analysis_seconds", None), j.pop("analysed_at", None)
    keys = sorted(k for k in set(ja) | set(jb) if ja.get(k) != jb.get(k))
    print(f"  {a.name}: {'identical' if not keys else 'differs in ' + ', '.join(keys)}")
    same, diff = same + (not keys), diff + bool(keys)
for table in ("emb", "deep"):
    rows = [sqlite3.connect(w / s / "cache.db").execute(f"SELECT * FROM {table} ORDER BY k").fetchall() for s in "ab"]
    ok = rows[0] == rows[1] and len(rows[0]) > 0
    print(f"  cache {table}: {len(rows[0])} and {len(rows[1])} rows, {'identical' if ok else 'DIFFERENT'}")
    same, diff = same + ok, diff + (not ok)
print(f"{same} of {same + diff} identical")
sys.exit(1 if diff else 0)
EOF
