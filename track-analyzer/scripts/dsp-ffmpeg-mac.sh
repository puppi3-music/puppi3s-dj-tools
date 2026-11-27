#!/bin/sh
# Builds the track_analyzer_dsp module with its Rust decoder (crates/audio, the `ffmpeg` feature; docs/RUST.md
# stage 1) into the app's .venv, on macOS. The decoder runs on the same FFmpeg 8.1.2 binaries as PyAV: the dylibs
# bundled in the .venv's PyAV wheel (av/.dylibs). Building needs headers of the same major.minor version, taken
# from Homebrew's ffmpeg@8 bottle (fetched, never installed; its libraries are not used).
#   sh scripts/dsp-ffmpeg-mac.sh           build and install into .venv (`uv sync` puts the release wheel back)
#   sh scripts/dsp-ffmpeg-mac.sh test      cargo test -p audio
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
py="$root/.venv/bin/python"
dylibs=$("$py" -c 'import av, os; print(os.path.join(os.path.dirname(av.__file__), ".dylibs"))')
ff="$root/target/ffmpeg-8.1"
avcodec=$(basename "$(ls "$dylibs"/libavcodec.[0-9]*.dylib)")  # libavcodec.62.28.102.dylib
want=$(echo "$avcodec" | cut -d. -f2-3)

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

if [ "${1:-}" = test ]; then
  cd "$root" && FFMPEG_DIR="$ff" DYLD_LIBRARY_PATH="$dylibs" cargo test -q --release -p audio
  exit
fi

(cd "$root/dsp" && FFMPEG_DIR="$ff" VIRTUAL_ENV="$root/.venv" maturin develop -q --release --uv --features ffmpeg)
so=$("$py" -c 'import glob, sysconfig; print(*glob.glob(sysconfig.get_paths()["platlib"] + "/track_analyzer_dsp/*.so"))')
rel=$("$py" -c 'import os, sys; print(os.path.relpath(sys.argv[1], os.path.dirname(sys.argv[2])))' "$dylibs" "$so")
# the wheel's dylibs keep delocate's placeholder install names (/DLC/av/.dylibs/...): point the module at the files
otool -L "$so" | awk '/\/DLC\/av\/.dylibs\// {print $1}' | while read -r old; do
  install_name_tool -change "$old" "@loader_path/$rel/$(basename "$old")" "$so"
done
codesign -f -s - "$so" 2>/dev/null
"$py" -c 'import track_analyzer_dsp as m; print("track_analyzer_dsp with the Rust decoder, FFmpeg", m.ffmpeg_version())'
