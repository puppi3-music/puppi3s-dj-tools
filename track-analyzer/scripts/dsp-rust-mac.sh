#!/bin/sh
# Builds the track_analyzer_dsp module with its optional Rust parts into the app's .venv, on macOS (docs/RUST.md):
# - the decoder (crates/audio, the `ffmpeg` feature; stage 1), on the same FFmpeg 8.1.2 binaries as PyAV: the dylibs
#   bundled in the .venv's PyAV wheel (av/.dylibs). Building needs headers of the same major.minor version, taken
#   from Homebrew's ffmpeg@8 bottle (fetched, never installed; its libraries are not used).
# - the model graphs (crates/nets, the `tf` feature; stage 2), on the TensorFlow 2.15 C API of the .venv's
#   tensorflow-macos wheel (tensorflow/libtensorflow_cc.2.dylib, the same file Python TF loads).
# - analyze_core (crates/analysis's pipeline, the `core` feature; stage 4b), which needs both.
#   sh scripts/dsp-rust-mac.sh           build and install into .venv (`uv sync` puts the release wheel back)
#   sh scripts/dsp-rust-mac.sh test      cargo test -p audio -p nets, and -p analysis with its pipeline
set -eu
# SQLCipher (crates/library) then uses Apple's CommonCrypto, not a Homebrew OpenSSL
unset OPENSSL_DIR OPENSSL_LIB_DIR OPENSSL_INCLUDE_DIR SQLCIPHER_LIB_DIR SQLCIPHER_INCLUDE_DIR
root=$(cd "$(dirname "$0")/.." && pwd)
py="$root/.venv/bin/python"
dylibs=$("$py" -c 'import av, os; print(os.path.join(os.path.dirname(av.__file__), ".dylibs"))')
ff="$root/target/ffmpeg-8.1"
avcodec=$(basename "$(ls "$dylibs"/libavcodec.[0-9]*.dylib)")  # libavcodec.62.28.102.dylib
want=$(echo "$avcodec" | cut -d. -f2-3)
tfdir=$("$py" -c 'import importlib.util, os; print(os.path.dirname(importlib.util.find_spec("tensorflow").origin))')
tf="$root/target/tf-2.15"

if [ ! -f "$ff/include/libavcodec/version.h" ]; then
  bottle=$(brew --cache --force-bottle ffmpeg@8)
  [ -f "$bottle" ] || brew fetch --force-bottle ffmpeg@8 >/dev/null
  mkdir -p "$ff/include"
  tar xzf "$bottle" -C "$ff/include" --strip-components=3 '*/include/*'
fi
have=$(awk '/define LIBAVCODEC_VERSION_MINOR/ {m=$3} END {print m}' "$ff/include/libavcodec/version.h")
have="$(awk '/define LIBAVCODEC_VERSION_MAJOR/ {print $3}' "$ff/include/libavcodec/version_major.h").$have"
[ "$have" = "$want" ] || { echo "headers are libavcodec $have, PyAV's dylibs $want: delete $ff and rerun" >&2; exit 1; }
mkdir -p "$ff/lib"
for l in avcodec avformat avutil avfilter avdevice swresample swscale; do
  ln -sf "$(ls "$dylibs"/lib$l.[0-9]*.dylib)" "$ff/lib/lib$l.dylib"
done
# the linker wants libtensorflow.dylib; the module then loads it by its install name, @rpath/libtensorflow_cc.2.dylib
mkdir -p "$tf"
ln -sf "$tfdir/libtensorflow_cc.2.dylib" "$tf/libtensorflow.dylib"
ln -sf "$tfdir/libtensorflow_framework.2.dylib" "$tf/libtensorflow_framework.dylib"

if [ "${1:-}" = test ]; then
  cd "$root" && FFMPEG_DIR="$ff" LIBTENSORFLOW="$tf" DYLD_LIBRARY_PATH="$dylibs:$tfdir" \
    cargo test -q --release -p audio -p nets && FFMPEG_DIR="$ff" LIBTENSORFLOW="$tf" \
    DYLD_LIBRARY_PATH="$dylibs:$tfdir" cargo test -q --release -p analysis --features core
  exit
fi

(cd "$root/dsp" && FFMPEG_DIR="$ff" LIBTENSORFLOW="$tf" VIRTUAL_ENV="$root/.venv" \
  maturin develop -q --release --uv --features ffmpeg,tf,core)
so=$("$py" -c 'import glob, sysconfig; print(*glob.glob(sysconfig.get_paths()["platlib"] + "/track_analyzer_dsp/*.so"))')
rel=$("$py" -c 'import os, sys; print(os.path.relpath(sys.argv[1], os.path.dirname(sys.argv[2])))' "$dylibs" "$so")
# the wheel's dylibs keep delocate's placeholder install names (/DLC/av/.dylibs/...): point the module at the files
otool -L "$so" | awk '/\/DLC\/av\/.dylibs\// {print $1}' | while read -r old; do
  install_name_tool -change "$old" "@loader_path/$rel/$(basename "$old")" "$so"
done
# and at the tensorflow wheel's folder for libtensorflow_cc.2.dylib
tfrel=$("$py" -c 'import os, sys; print(os.path.relpath(sys.argv[1], os.path.dirname(sys.argv[2])))' "$tfdir" "$so")
otool -l "$so" | grep -q "@loader_path/$tfrel " || install_name_tool -add_rpath "@loader_path/$tfrel" "$so"
codesign -f -s - "$so" 2>/dev/null
"$py" -c 'import track_analyzer_dsp as m
print("track_analyzer_dsp with the Rust decoder, FFmpeg", m.ffmpeg_version(), "and the nets, TensorFlow C", m.tf_version())'
