#!/bin/sh
# Builds the dj-track-analyzer binary on macOS (docs/RUST.md), with
# - the decoder (crates/audio, the `ffmpeg` feature; stage 1), on the same FFmpeg 8.1.2 binaries PyAV 18.1.0 ships:
#   the dylibs of its pinned wheel, which scripts/app-build.sh unpacks into target/pyav-18.1.0/macos/ (AV_DYLIBS), with
#   a copy beside the binary. Building needs headers of the same major.minor version, taken from Homebrew's ffmpeg@8
#   bottle (fetched, never installed; its libraries are not used).
# - the model graphs (crates/nets, the `tf` feature; stage 2) on the TensorFlow 2.15 C API. Not linked: the binary
#   opens it at run time (stage 15-5a; TRACK_ANALYZER_TENSORFLOW or the data folder's download).
# Until stage 15-9 it also built the Python module (track_analyzer_dsp) into the .venv.
#   sh scripts/app-build.sh              the usual way: unpacks PyAV's wheel, then runs this with `app`
#   sh scripts/dsp-rust-mac.sh app       only the binary
#   sh scripts/dsp-rust-mac.sh test      cargo test -p audio -p nets (TRACK_ANALYZER_TENSORFLOW set), and -p analysis
#                                        with its pipeline
set -eu
# SQLCipher (crates/library) then uses Apple's CommonCrypto, not a Homebrew OpenSSL
unset OPENSSL_DIR OPENSSL_LIB_DIR OPENSSL_INCLUDE_DIR SQLCIPHER_LIB_DIR SQLCIPHER_INCLUDE_DIR
root=$(cd "$(dirname "$0")/.." && pwd)
# AV_DYLIBS (scripts/app-build.sh, stage 15-5d): PyAV's dylibs unpacked from its pinned wheel
dylibs=${AV_DYLIBS:-$root/target/pyav-18.1.0/macos}
ls "$dylibs"/libavcodec.[0-9]*.dylib >/dev/null 2>&1 || { echo "no PyAV dylibs in $dylibs: run sh scripts/app-build.sh" >&2; exit 1; }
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
  cd "$root" && FFMPEG_DIR="$ff" DYLD_LIBRARY_PATH="$dylibs" cargo test --release -p audio -p nets &&
    FFMPEG_DIR="$ff" DYLD_LIBRARY_PATH="$dylibs" cargo test --release -p analysis --features core
  exit
fi

# the dj-track-analyzer binary with the decoder and the model graphs (crates/app's tf feature), with its own copy of
# PyAV's dylibs beside it (stage 15-5c): @rpath/<name>, rpath @executable_path, so the release zip's bin/macos-arm64/
# and a checkout's target/release/ each load the FFmpeg in their own folder, not the .venv's. The dylibs find each
# other through their own @loader_path and keep the wheel's signatures (copied, never edited).
# APP_PROFILE (scripts/app-build.sh): the Cargo profile, release when unset.
build_app() {
  profile=${APP_PROFILE:-release}
  (cd "$root" && FFMPEG_DIR="$ff" cargo build --profile "$profile" -p app --features tf)
  bin="$root/target/$profile/dj-track-analyzer"
  for f in "$dylibs"/*.dylib; do  # a changed file through a rename: a running binary keeps its mapped copy
    t="$root/target/$profile/$(basename "$f")"
    cmp -s "$f" "$t" || { cp -p "$f" "$t.part" && mv -f "$t.part" "$t"; }
  done
  # delocate's placeholder /DLC/av/.dylibs/<name> (or a build from before 15-5c pointed at the .venv's av/.dylibs)
  otool -L "$bin" | awk '/\/av\/.dylibs\// {print $1}' | while read -r old; do
    install_name_tool -change "$old" "@rpath/$(basename "$old")" "$bin"
  done
  otool -l "$bin" | grep -q ' path @executable_path ' || install_name_tool -add_rpath @executable_path "$bin"
  codesign -f -s - "$bin" 2>/dev/null
}
case "${1:-app}" in
  app) build_app ;;
  *) echo "usage: sh scripts/dsp-rust-mac.sh [app|test]" >&2; exit 2 ;;
esac
