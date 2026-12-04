# syntax=docker/dockerfile:1
# Puppi3's Track Analyzer's test environment in a Linux x86_64 container. See compose.yaml. Not for running the app:
# the launchers do that (there's no user image any more).
#   build: the dj-track-analyzer binary, made by scripts/app-build.sh as on CI (FFmpeg's libraries beside it)
#   test:  the binary as a release zip lays it out (/app/bin/linux-x86_64/, /app/resources/) + the models and
#          TensorFlow (its `setup`) + a synthetic library (scripts/make_fixtures.py), for CI and development.
#          Built locally, never published: the models' licence doesn't allow passing them on.
# amd64 even when built on an arm64 machine (Apple Silicon: runs emulated)
# Debian 13 (glibc 2.41) for both: ort's prebuilt ONNX Runtime needs glibc 2.38's symbols (__isoc23_strtol), which
# Debian 12's 2.36 lacks
FROM --platform=linux/amd64 rust:1.99.1-slim-trixie AS build
# app-build.sh's downloads (curl, unzip, xz for the FFmpeg headers); libclang for FFmpeg's bindings; the system's
# libcrypto for SQLCipher
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl unzip xz-utils libclang-dev \
        pkg-config libssl-dev make perl g++ \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY dsp ./dsp
COPY crates ./crates
COPY resources ./resources
COPY scripts/app-build.sh ./scripts/
# target/ and Cargo's downloads kept between builds on this machine (not on CI, where every build starts clean).
# Cargo.toml's release-test profile, as CI's tests build: release's optimisation on every core (no LTO)
ARG APP_PROFILE=release-test
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    APP_PROFILE="$APP_PROFILE" sh scripts/app-build.sh && cp -a target/app-dist /dist

# base: what the binary runs beside (the fixtures stage builds on it too). Python only for the scripts
# (docker_smoke.py: standard library; make_fixtures.py: numpy).
FROM --platform=linux/amd64 python:3.11.13-slim-trixie AS base
# Debian 13's Rubber Band is 4.0 (the R3 engine the tempo view needs); ffmpeg/ffprobe for the page's cuts; curl for
# setup's downloads
RUN apt-get update && apt-get install -y --no-install-recommends ffmpeg rubberband-cli curl \
    && rm -rf /var/lib/apt/lists/* && mkdir -p /home/dj
# TRACK_ANALYZER_CONTAINER: Traktor writes ask whether Traktor is closed (pgrep can't see it from here)
ENV TRACK_ANALYZER_HOME=/data TRACK_ANALYZER_CONTAINER=1 HOME=/home/dj

# The models and TensorFlow, downloaded by the binary's `setup`. The binary changes with any code change, so the
# download folder is a build cache: on this machine a code change doesn't download them again (a few hundred MB).
# Their times are fixed so the layer is the same bytes however often it's made.
FROM base AS models
COPY --from=build /dist /app/bin/linux-x86_64
COPY resources /app/resources
RUN --mount=type=cache,target=/cache,sharing=locked \
    TRACK_ANALYZER_HOME=/cache /app/bin/linux-x86_64/dj-track-analyzer setup \
    && mkdir /models && cp -a /cache/models/. /models/ && find /models -exec touch -h -d @0 {} +

# The synthetic library from its own script alone (numpy as 1.x's uv.lock pinned it, ffmpeg): code changes reuse it.
# The collection is stamped with the files' modification times, which COPY keeps; docker_smoke.py checks they agree.
FROM base AS fixtures
RUN pip install --no-cache-dir numpy==1.26.4
COPY scripts/make_fixtures.py /tmp/make_fixtures.py
RUN python /tmp/make_fixtures.py --music /fixtures/music \
        --nml "/home/dj/Documents/Native Instruments/Traktor 4.0.0/collection.nml"

FROM base AS test
WORKDIR /app
# --chmod in the copies themselves: a later layer changing their mode would hold a second copy of the files
COPY --from=models --chmod=777 /models /data/models
COPY --from=fixtures --chmod=777 /fixtures /fixtures
COPY --from=fixtures --chmod=777 /home/dj/Documents /home/dj/Documents
COPY pyproject.toml ./
COPY resources ./resources
COPY --from=build /dist ./bin/linux-x86_64
# Any user id can run it (compose passes yours, so files it writes in the mounted folders stay yours). docker_smoke.py
# calls the binary by name; it finds resources/ and its libraries from where the link points.
RUN ln -s /app/bin/linux-x86_64/dj-track-analyzer /usr/local/bin/dj-track-analyzer \
    && mkdir -p /data /home/dj /app/logs && chmod 777 /data /home/dj /app/logs
# setup finds the models there and checks the genre rules against them; whatever else it made, any user may change
RUN dj-track-analyzer setup \
    && find /data /home/dj -path /data/models -prune -o -path /home/dj/Documents -prune -o -exec chmod a+rwX {} +
COPY scripts ./scripts
CMD ["python3", "scripts/docker_smoke.py"]

# CI: the smoke test as the last build step (as any user id, as compose runs it), so the 2 GB image never has to be
# exported and loaded into Docker to run one container. Unchanged code = this step cached = nothing to test again.
FROM test AS smoke
USER 1000:1000
RUN python3 scripts/docker_smoke.py
