#!/bin/sh
# Probe C: short files in every format and sample layout `_av_decode` treats differently, cut from real tracks,
# so the probe covers more than the test collection's MP3s. Encoded with any recent ffmpeg on the PATH (the
# encoder doesn't matter: both halves decode the same files).
#   sh scripts/probes/ffmpeg/make-formats.sh <a track> <another track> <out dir>      (prints the files made)
set -u
a=$1; b=$2; out=$(mkdir -p "$3" && cd "$3" && pwd)
ff() { name=$1; src=$2; shift 2; ffmpeg -nostdin -loglevel error -y -ss 40 -t 45 -i "$src" -map 0:a:0 "$@" "$out/$name" \
  && echo "$out/$name" || echo "skipped $name" >&2; }
surround='pan=5.1|FL=c0|FR=c1|FC=0.5*c0+0.5*c1|LFE=0.3*c0|BL=0.7*c0-0.2*c1|BR=0.7*c1-0.2*c0'
ff flac16.flac "$a" -c:a flac -sample_fmt s16
ff flac24-96k.flac "$b" -ar 96000 -c:a flac -sample_fmt s32 -bits_per_raw_sample 24
ff wav-s16-48k.wav "$a" -ar 48000 -c:a pcm_s16le
ff wav-s24.wav "$b" -c:a pcm_s24le
ff wav-s32.wav "$a" -c:a pcm_s32le
ff wav-f32.wav "$b" -c:a pcm_f32le
ff wav-f64.wav "$a" -c:a pcm_f64le
ff wav-u8.wav "$b" -c:a pcm_u8
ff wav-mono.wav "$a" -ac 1 -c:a pcm_s16le
ff wav-mono-8k.wav "$b" -ac 1 -ar 8000 -c:a pcm_s16le
ff wav-5.1.wav "$a" -af "$surround" -c:a pcm_s16le
ff mka-s64.mka "$b" -c:a pcm_s64le
ff aiff16.aiff "$a" -c:a pcm_s16be
ff alac16.m4a "$b" -c:a alac -sample_fmt s16p
ff alac24.m4a "$a" -c:a alac -sample_fmt s32p
ff aac.m4a "$b" -c:a aac -b:a 192k
ff aac-mono.m4a "$a" -ac 1 -c:a aac -b:a 96k
ff ac3-5.1.ac3 "$b" -af "$surround" -c:a ac3
ff opus.opus "$a" -c:a libopus -b:a 160k
ff opus-mono.opus "$b" -ac 1 -c:a libopus -b:a 64k
ff vorbis.ogg "$a" -ac 2 -c:a vorbis -strict -2
ff wma.wma "$b" -c:a wmav2
ff mp3-48k.mp3 "$a" -ar 48000 -c:a libmp3lame -b:a 256k
ff mp3-mono-22k.mp3 "$b" -ac 1 -ar 22050 -c:a libmp3lame -b:a 64k
ff mp3-copy.mp3 "$a" -c:a copy
# a damaged MP3: the stream-copied cut with 40 bursts of junk bytes, for the decoder's invalid-data path
cp "$out/mp3-copy.mp3" "$out/mp3-damaged.mp3" && python3 -c '
import random, sys
p = sys.argv[1]; b = bytearray(open(p, "rb").read()); r = random.Random(7)
for _ in range(40):
    i = r.randrange(len(b) // 10, len(b) - 600); b[i:i + 400] = bytes(r.randrange(256) for _ in range(400))
open(p, "wb").write(b)' "$out/mp3-damaged.mp3" && echo "$out/mp3-damaged.mp3"
