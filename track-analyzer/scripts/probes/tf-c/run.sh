#!/bin/sh
# Probe A (docs/RUST.md stage 0): build the image, dump Python TF's runs on the tracks listed in <tracks.txt>
# (absolute paths, mounted read-only at the same paths), then replay them through the TF C library and compare.
#   sh scripts/probes/tf-c/run.sh <tracks.txt> <work dir>      (from track-analyzer/)
set -eu
tracks=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$(mkdir -p "$2" && cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
docker build --platform linux/amd64 -t tf-c-probe "$here"
music=$(head -1 "$tracks" | cut -d/ -f1-5)  # e.g. /Users/Shared/Traktor/Tracks
docker run --rm --platform linux/amd64 \
    -v "$music:$music:ro" -v "$root/data/models:/data/models:ro" -v "$root/src:/app/src:ro" \
    -v "$tracks:/work/tracks.txt:ro" -v "$work:/work/out" \
    -e TRACK_ANALYZER_HOME=/data -e PYTHONPATH=/app/src -e TRACK_ANALYZER_RUN="${TRACK_ANALYZER_RUN:-both}" \
    tf-c-probe sh -c '
        if [ "$TRACK_ANALYZER_RUN" != rust ]; then python dump.py /work/tracks.txt /work/out/dump; fi
        if [ "$TRACK_ANALYZER_RUN" != python ]; then ./target/release/tf-c-probe /work/out/dump /data/models; fi'
