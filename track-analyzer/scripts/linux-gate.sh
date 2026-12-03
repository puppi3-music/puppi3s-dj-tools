#!/bin/sh
# The Linux-only gate (dsp/check_native_linux.py: names that aren't UTF-8, which macOS can't make) in a linux/amd64
# container on a Mac with Docker running (docs/RUST.md, "Stage 15-4b"). The repo is mounted read-only and copied
# into a volume (no target/, .venv/ or data/); the .venv comes from `uv sync`, the binary from scripts/app-build.sh
# (decoder and model graphs: the scan runs in Rust), the current Python module from maturin, kept out of the .venv
# (the gate's Python side takes only its ml_*/cache_* parts). Volumes keep the builds: a rerun takes a few minutes,
# the first one about 20 (amd64 under emulation).
#   sh scripts/linux-gate.sh                 build the image if needed, then the binary, then every case
#   sh scripts/linux-gate.sh train scan-cwd  only those cases
#   NATIVE_SHOW=1 sh scripts/linux-gate.sh   both sides of a difference
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
image=track-analyzer-linux-gate
if ! docker image inspect "$image" >/dev/null 2>&1; then
  # Trixie: the PyAV and TensorFlow wheels' libraries need glibc 2.38+; libclang for bindgen; en_US.UTF-8 for the
  # case run in a locale whose stdout is strict (C.UTF-8's is surrogateescape)
  docker build --load -q -t "$image" - <<'EOF'
FROM --platform=linux/amd64 ghcr.io/astral-sh/uv:0.13.4 AS uv
FROM --platform=linux/amd64 python:3.11-slim-trixie
COPY --from=uv /uv /bin/uv
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates build-essential pkg-config \
      libssl-dev git rsync procps libclang-dev clang locales \
    && sed -i "/en_US.UTF-8/s/^# //" /etc/locale.gen && locale-gen && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.99.1
ENV PATH=/root/.cargo/bin:$PATH LANG=C.UTF-8 UV_PYTHON=/usr/local/bin/python3.11 UV_PYTHON_DOWNLOADS=never UV_LINK_MODE=copy
WORKDIR /work
EOF
fi
exec docker run --rm -e NATIVE_SHOW="${NATIVE_SHOW:-}" -v "$root":/src:ro -v ta-u15-work:/work \
  -v ta-u15-cargo:/root/.cargo/registry -v ta-u15-uv:/root/.cache/uv "$image" sh -c '
set -eu
rsync -a --exclude /target --exclude /.venv --exclude /data --exclude /logs --exclude "*.local.md" /src/ /work/
cd /work
[ -x .venv/bin/python ] || uv sync --frozen 2>&1 | tail -1
sh scripts/app-build.sh 2>&1 | grep -E "^(error|Error)" -A8 || true
uv tool run --python /usr/local/bin/python3.11 --with patchelf maturin build --release --skip-auditwheel \
  -m crates/py/Cargo.toml -o /work/wheels 2>&1 | grep -E "^(error|💥)" -A4 || true
rm -rf newdsp && mkdir newdsp && (cd newdsp && python3 -m zipfile -e "$(ls -t /work/wheels/*linux_x86_64.whl | head -1)" .)
NATIVE_NEW_DSP=$(find /work/newdsp -name "track_analyzer_dsp*.so" | head -1) .venv/bin/python dsp/check_native_linux.py "$@"
' sh "$@"
