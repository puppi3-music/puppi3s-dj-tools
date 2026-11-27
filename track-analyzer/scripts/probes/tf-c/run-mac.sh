#!/bin/sh
# Probe B (docs/RUST.md stage 0): the same probe as run.sh, natively on macOS arm64. The TF C library is the C API
# exported by the tensorflow-macos 2.15.0 wheel in the app's own env (libtensorflow_cc.2.dylib): <work>/lib gets
# links to its dylibs under the names the linker and dyld look for.
#   sh scripts/probes/tf-c/run-mac.sh <tracks.txt> <work dir>      (from track-analyzer/)
# TRACK_ANALYZER_RUN=python or rust runs one half only.
set -eu
tracks=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mkdir -p "$2" && cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
tf=$("$root/.venv/bin/python" -c 'import os, tensorflow; print(os.path.dirname(tensorflow.__file__))' 2>/dev/null)
mkdir -p "$work/lib"
ln -sf "$tf/libtensorflow_cc.2.dylib" "$work/lib/libtensorflow.dylib"
ln -sf "$tf/libtensorflow_cc.2.dylib" "$work/lib/libtensorflow_cc.2.dylib"
ln -sf "$tf/libtensorflow_framework.2.dylib" "$work/lib/libtensorflow_framework.2.dylib"
LIBTENSORFLOW="$work" CARGO_TARGET_DIR="$work/target" cargo build --release --manifest-path "$here/Cargo.toml"
run=${TRACK_ANALYZER_RUN:-both}
export TRACK_ANALYZER_HOME="$root/data"
if [ "$run" != rust ]; then PYTHONPATH="$root/src" "$root/.venv/bin/python" "$here/dump.py" "$tracks" "$work/dump"; fi
if [ "$run" != python ]; then "$work/target/release/tf-c-probe" "$work/dump" "$root/data/models"; fi
