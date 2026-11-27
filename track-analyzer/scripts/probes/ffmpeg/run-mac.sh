#!/bin/sh
# Probe C (docs/RUST.md stage 0): ffmpeg-next decoding against PyAV 18.1, natively on macOS arm64. Both halves use
# the same FFmpeg 8.1.2 binaries: the dylibs bundled in the app's PyAV wheel (av/.dylibs). Building needs headers
# of the same major.minor versions; Homebrew's ffmpeg@8 bottle has them (its libraries are not used):
#   brew fetch --force-bottle ffmpeg@8, then untar its include/ into <work>/ff/include.
#   sh scripts/probes/ffmpeg/run-mac.sh <tracks.txt> <work dir>      (from track-analyzer/)
# TRACK_ANALYZER_RUN=python or rust runs one half only.
set -eu
tracks=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mkdir -p "$2" && cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
dylibs=$("$root/.venv/bin/python" -c 'import av, os; print(os.path.join(os.path.dirname(av.__file__), ".dylibs"))')
[ -d "$work/ff/include/libavcodec" ] || { echo "no FFmpeg 8.1 headers in $work/ff/include" >&2; exit 1; }
mkdir -p "$work/ff/lib"
for l in avcodec avformat avutil avfilter avdevice swresample swscale; do
  ln -sf "$(ls "$dylibs"/lib$l.[0-9]*.dylib)" "$work/ff/lib/lib$l.dylib"
done
FFMPEG_DIR="$work/ff" CARGO_TARGET_DIR="$work/target" cargo build -q --release --manifest-path "$here/Cargo.toml"
bin="$work/target/release/ffmpeg-probe"
# the wheel's dylibs keep delocate's placeholder install names (/DLC/av/.dylibs/...): point the probe at the files
otool -L "$bin" | awk '/\/DLC\/av\/.dylibs\// {print $1}' | while read -r old; do
  install_name_tool -change "$old" "$dylibs/$(basename "$old")" "$bin"
done
codesign -f -s - "$bin" 2>/dev/null
run=${TRACK_ANALYZER_RUN:-both}
if [ "$run" != rust ]; then
  rm -rf "$work/dump"
  PYTHONPATH="$root/src" "$root/.venv/bin/python" "$here/dump.py" "$tracks" "$work/dump"
fi
if [ "$run" != python ]; then "$bin" "$work/dump"; fi
