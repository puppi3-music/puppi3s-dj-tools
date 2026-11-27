# syntax=docker/dockerfile:1
# Probe A (docs/RUST.md stage 0): Python TF 2.15 (as the app runs it) and the TF 2.15 C library side by side,
# Linux x86_64 (emulated on Apple Silicon). Built from this folder; run.sh runs it.
FROM --platform=linux/amd64 ghcr.io/astral-sh/uv:0.13.4 AS uv
FROM --platform=linux/amd64 python:3.11.13-slim-bookworm
COPY --from=uv /uv /bin/uv
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates gcc libc6-dev \
    && rm -rf /var/lib/apt/lists/*
# The app's versions (uv.lock); the DSP wheel from its GitHub release, as pyproject.toml's "dsp" index
RUN uv venv /opt/venv --python /usr/local/bin/python3.11 \
    && uv pip install --python /opt/venv/bin/python numpy==1.26.4 tensorflow==2.15.0 av==18.1.0 \
    && uv pip install --python /opt/venv/bin/python track-analyzer-dsp==0.5.0 \
       --find-links https://github.com/puppi3-music/puppi3s-dj-tools/releases/expanded_assets/dsp-v0.5.0
RUN mkdir /opt/libtensorflow && curl -fsSL \
    https://storage.googleapis.com/tensorflow/libtensorflow/libtensorflow-cpu-linux-x86_64-2.15.0.tar.gz \
    | tar -xz -C /opt/libtensorflow && echo /opt/libtensorflow/lib > /etc/ld.so.conf.d/tf.conf && ldconfig
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH=/opt/venv/bin:/root/.cargo/bin:$PATH TF_CPP_MIN_LOG_LEVEL=2 PYTHONUNBUFFERED=1
WORKDIR /probe
COPY Cargo.toml build.rs ./
COPY src ./src
RUN cargo build --release
COPY dump.py ./
