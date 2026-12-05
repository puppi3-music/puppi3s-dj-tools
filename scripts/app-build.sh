#!/bin/sh
# Builds the dj-track-analyzer binary (crates/app with the decoder and the model graphs, `--features tf`) with no
# .venv (docs/RUST.md stage 15-5d): FFmpeg is PyAV 18.1.0's, its pinned wheel for this system downloaded into
# target/wheels/ (sha256 checked) and its libraries (av.libs/, or
# av/.dylibs on a Mac; names hashed by auditwheel or delvewheel) unpacked into target/pyav-18.1.0/. The binary gets
# a copy beside it and finds them there (stage 15-5c: rpath $ORIGIN on Linux, @executable_path on a Mac, its own
# folder on Windows). TensorFlow isn't linked (stage 15-5a): the binary opens it (tflib.rs: TRACK_ANALYZER_TENSORFLOW,
# else the data folder's download) at the first model. Windows also gets the VC++ 2015-2022 runtime
# beside it (MSVC's redist folder: msvcp140, vcruntime140, vcruntime140_1), which Google's tensorflow.dll imports.
# target/app-dist/ then holds what the release zip's bin/<system>/ gets: the binary and those libraries.
# Headers: Homebrew's ffmpeg@8 bottle on a Mac, else BtbN's FFmpeg 8.1 shared build (only include/), each checked
# against PyAV's libavcodec major.minor.
#   sh scripts/app-build.sh          build target/release/dj-track-analyzer[.exe]
#   sh scripts/app-build.sh test     also cargo test -p app (app.yml: the tests that need no stand-in)
#   sh scripts/app-build.sh suite    also the whole suite (tests.yml): crates/app's with the `stand-in` feature, then
#                                    every other crate's (crates/nets' need TRACK_ANALYZER_TENSORFLOW: setup's download)
#   sh scripts/app-build.sh avlibs   only download and unpack PyAV's libraries; print their folder
# APP_PROFILE=<Cargo profile> builds and tests with that profile, into target/<profile>/ (release when unset: what
# release.yml ships). CI sets release-test (Cargo.toml: release with incremental builds; both use every core:
# 16 codegen units, no LTO); target/app-dist/ then holds that build.
# macOS: hands over to scripts/dsp-rust-mac.sh app. Windows: run from Git Bash inside an MSVC developer environment
# (dumpbin and lib make the import libraries the wheels don't ship; VCToolsRedistDir names the runtime's folder).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
profile=${APP_PROFILE:-release}
out="$root/target/$profile"  # cargo's folder for the profile
# PyAV 18.1.0's wheel per system: URL, sha256 (PyPI's)
case "$(uname -s)" in
  Darwin) os=macos; whl=https://files.pythonhosted.org/packages/3f/c9/37a619297492256b77d5ed906e7d8166c10a26ed251dccf1ae03ab19bff6/av-18.1.0-cp311-abi3-macosx_14_0_arm64.whl
    sha=b30a4e8d934558e19602b68998a4d9ac9f250fa0dacef216f7e8e40153b13316; inner='av/.dylibs'; pat='*.dylib' ;;
  Linux) os=linux; whl=https://files.pythonhosted.org/packages/27/3a/204dbfc3e08eb4cdc6e6ff57be02150bc44523ebdb50182d10025792ebd9/av-18.1.0-cp311-abi3-manylinux_2_28_x86_64.whl
    sha=8a032e8d8ebc73dec079364b9b4a6837638a2d106e8472314e685ffbf163e700; inner='av.libs'; pat='*.so*' ;;
  MINGW*|MSYS*|CYGWIN*) os=windows; whl=https://files.pythonhosted.org/packages/33/b4/76ba21e46704f632004276b85289a1582e95f5eff760436d6149875a1881/av-18.1.0-cp311-abi3-win_amd64.whl
    sha=ea1480b7a8d5405cb5f382b344731bf125fd2c1c6fae3964f6c48595628387ff; inner='av.libs'; pat='*.dll' ;;
  *) echo "unsupported system $(uname -s)" >&2; exit 1 ;;
esac
[ "$os" != macos ] || [ "$(uname -m)" = arm64 ] || { echo "macOS builds are arm64 only (Intel Macs stay on 1.5, docs/RUST.md Decisions)" >&2; exit 1; }
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
# fetch <url> <sha256> <into folder>: the file, downloaded once (a wrong one deleted)
fetch() {
  f="$3/$(basename "$1")"
  [ -f "$f" ] && [ "$(sha256 "$f")" = "$2" ] && return
  mkdir -p "$3" && rm -f "$f"
  echo "downloading $(basename "$1")" >&2
  curl -fsSL --retry 3 -o "$f.part" "$1" && mv -f "$f.part" "$f"
  got=$(sha256 "$f")
  [ "$got" = "$2" ] || { rm -f "$f"; echo "$(basename "$1"): sha256 $got, expected $2" >&2; exit 1; }
}
# PyAV's FFmpeg libraries unpacked from the wheel into target/pyav-18.1.0/<os>/ (unchanged files: the gates' bits)
avlibs="$root/target/pyav-18.1.0/$os"
if [ ! -f "$avlibs/.sha256" ] || [ "$(cat "$avlibs/.sha256")" != "$sha" ]; then
  fetch "$whl" "$sha" "$root/target/wheels"
  rm -rf "$avlibs.part" && mkdir -p "$avlibs.part"
  unzip -q -j "$root/target/wheels/$(basename "$whl")" "$inner/*" -d "$avlibs.part"
  echo "$sha" > "$avlibs.part/.sha256"
  rm -rf "$avlibs" && mv "$avlibs.part" "$avlibs"
fi
if [ "${1:-}" = avlibs ]; then echo "$avlibs"; exit; fi
# dist: target/app-dist/ = the binary, FFmpeg's libraries (and Windows' runtime) beside it (app.yml's artifact,
# release.yml's bin/<system>/)
dist() {
  # the installed app's starter (crates/starter, stage 15b): standard library only, beside the binary
  (cd "$root" && cargo build --profile "$profile" -p starter)
  d="$root/target/app-dist"
  rm -rf "$d" && mkdir -p "$d"
  for b in dj-track-analyzer dj-track-analyzer.exe puppi3s-track-analyzer puppi3s-track-analyzer.exe; do [ -f "$out/$b" ] && cp -p "$out/$b" "$d/"; done
  for f in "$avlibs"/$pat ${vcrt:+"$vcrt"/*.dll}; do cp -p "$out/$(basename "$f")" "$d/"; done
}
# suite: the whole test suite, in this script's environment (FFmpeg's libraries found, the same RUSTFLAGS, so nothing
# is rebuilt for it). The stand-in build replaces target/<profile>/'s binary (it acts only while DJTA_STAND_IN is set);
# target/app-dist/ keeps the plain one.
# Every test file and both runs, even after a failure (so one CI run shows every failing test); fails if either did.
suite() {
  rc=0
  cargo test --profile "$profile" --no-fail-fast -p app --features tf,stand-in || rc=1
  cargo test --profile "$profile" --no-fail-fast --workspace --exclude app || rc=1
  return $rc
}
vcrt=
if [ "$os" = macos ]; then
  AV_DYLIBS="$avlibs" APP_PROFILE="$profile" sh "$root/scripts/dsp-rust-mac.sh" app
  dist
  if [ "${1:-}" = test ]; then
    cd "$root" && FFMPEG_DIR="$root/target/ffmpeg-8.1" DYLD_LIBRARY_PATH="$avlibs" \
      cargo test --profile "$profile" -p app --features tf
  fi
  if [ "${1:-}" = suite ]; then
    cd "$root" && export FFMPEG_DIR="$root/target/ffmpeg-8.1" DYLD_LIBRARY_PATH="$avlibs" && suite
  fi
  exit
fi
ff="$root/target/ffmpeg-8.1"

if [ ! -f "$ff/include/libavcodec/version.h" ]; then
  mkdir -p "$ff" && cd "$ff"
  base=https://github.com/BtbN/FFmpeg-Builds/releases/download/latest
  echo "fetching the FFmpeg 8.1 headers into $ff"
  if [ "$os" = linux ]; then
    curl -fsSL "$base/ffmpeg-n8.1-latest-linux64-gpl-shared-8.1.tar.xz" | tar xJ --strip-components=1 --wildcards '*/include/*'
  else
    curl -fsSL -o h.zip "$base/ffmpeg-n8.1-latest-win64-gpl-shared-8.1.zip"
    # only include/ kept (Git Bash's unzip: its '*' stops at '/', so '*/include/*' would take only the empty folder);
    # an include/ already there (rust-cache restores target/ffmpeg-8.1's folders without their headers) goes first,
    # or mv would put the new one inside it
    rm -rf h include && unzip -q h.zip -d h && mv h/*/include include && rm -rf h
    rm -f h.zip
  fi
  cd "$root"
fi
if [ ! -f "$ff/include/libavcodec/version.h" ]; then
  echo "no FFmpeg headers at $ff/include/libavcodec/version.h; the folder holds:" >&2
  ls -la "$ff" "$ff/include" >&2 || true
  exit 1
fi
want_lib=$(ls "$avlibs" | grep -E '^(lib)?avcodec-' | head -1)  # libavcodec-1a2b3c4d.so.62.28.102 / avcodec-62-1a2b3c4d.dll
have=$(awk '/define LIBAVCODEC_VERSION_MINOR/ {m=$3} END {print m}' "$ff/include/libavcodec/version.h")
major=$(awk '/define LIBAVCODEC_VERSION_MAJOR/ {print $3}' "$ff/include/libavcodec/version_major.h")
case "$want_lib" in
  *.so.*) want=$(echo "$want_lib" | sed 's/.*\.so\.//' | cut -d. -f1-2); [ "$want" = "$major.$have" ] ;;
  *) echo "$want_lib" | grep -q "^avcodec-$major-" ;;
esac || { echo "headers are libavcodec $major.$have, PyAV's library $want_lib: delete $ff and rerun" >&2; exit 1; }

mkdir -p "$ff/lib"
if [ "$os" = linux ]; then
  for l in avcodec avformat avutil avfilter avdevice swresample swscale; do
    ln -sf "$avlibs/$(ls "$avlibs" | grep "^lib$l-" | head -1)" "$ff/lib/lib$l.so"
  done
  # the hashed sonames are looked up beside the binary (the copies below; rpath $ORIGIN from crates/app/build.rs);
  # the tests' binaries in deps/ through LD_LIBRARY_PATH
  export LD_LIBRARY_PATH="$avlibs${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
else
  # import library for a DLL: its exports into a .def, then lib /def
  implib() {  # implib <dll> <out .lib>
    name=$(basename "$1")
    { echo "LIBRARY \"$name\""; echo EXPORTS
      dumpbin -nologo -exports "$(cygpath -w "$1")" | awk '/ordinal +hint/ {on=1; next} on && NF >= 4 {print $4} on && /Summary/ {exit}'
    } > "$2.def"
    lib -nologo -machine:x64 -def:"$(cygpath -w "$2.def")" -out:"$(cygpath -w "$2")" >/dev/null
  }
  for l in avcodec avformat avutil avfilter avdevice swresample swscale; do
    implib "$avlibs/$(ls "$avlibs" | grep "^$l-" | head -1)" "$ff/lib/$l.lib"
  done
  export PATH="$avlibs:$PATH"  # the tests' binaries in deps/
  # link.exe's notes, which rustc shows as warnings (thousands of lines): LNK4099, openssl's static library has no
  # .pdb; LNK4199, the binaries that don't call DirectML or dxcore delay-load them anyway (crates/app/build.rs)
  export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=/IGNORE:4099 -C link-arg=/IGNORE:4199"
  # the VC++ 2015-2022 runtime Google's tensorflow.dll imports (the binary itself only VCRUNTIME140), beside the binary:
  # crates/nets loads them from there before TensorFlow (docs/RUST.md stage 15-5d)
  crt=$(ls -d "$(cygpath -u "${VCToolsRedistDir:?run from an MSVC developer environment}")"x64/Microsoft.VC14*.CRT 2>/dev/null | tail -1)
  vcrt="$root/target/vcrt" && mkdir -p "$vcrt"
  for f in msvcp140.dll vcruntime140.dll vcruntime140_1.dll; do
    [ -f "$crt/$f" ] || { echo "no $f in MSVC's redist folder ($crt)" >&2; exit 1; }
    cp -p "$crt/$f" "$vcrt/"
  done
  # Git Bash puts its own /usr/bin/link (coreutils) before MSVC's link.exe on PATH: name the linker
  if [ -z "${CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER:-}" ]; then
    msvc_link="$(cygpath -u "${VCToolsInstallDir:?run from an MSVC developer environment}")bin/Hostx64/x64/link.exe"
    [ -f "$msvc_link" ] || { echo "no MSVC linker at $msvc_link" >&2; exit 1; }
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER="$(cygpath -w "$msvc_link")"
  fi
  # the vendored OpenSSL (SQLCipher) configures with Perl; Git Bash's own perl lacks modules it needs
  if [ -z "${OPENSSL_SRC_PERL:-}" ] && ! perl -MLocale::Maketext::Simple -e 1 2>/dev/null; then
    for p in /c/Strawberry/perl/bin/perl.exe; do [ -f "$p" ] && export OPENSSL_SRC_PERL="$(cygpath -w "$p")"; done
    [ -n "${OPENSSL_SRC_PERL:-}" ] || { echo "OpenSSL's build needs a full Perl (Strawberry Perl): install it or set OPENSSL_SRC_PERL" >&2; exit 1; }
  fi
fi

cd "$root"
export FFMPEG_DIR="$ff"
cargo build --profile "$profile" -p app --features tf
# FFmpeg's libraries (and Windows' runtime) beside the binary; a changed one through a rename (a running binary keeps
# its own copy, and on Windows a loaded DLL can be renamed but not overwritten). No old copy on a fresh checkout:
# dash's set -e stops at a failing mv even inside `{ }`
for f in "$avlibs"/$pat ${vcrt:+"$vcrt"/*.dll}; do
  t="$out/$(basename "$f")"
  if ! cmp -s "$f" "$t"; then
    cp -p "$f" "$t.part"
    if [ -e "$t" ]; then mv -f "$t" "$t.old"; fi
    mv -f "$t.part" "$t"
  fi
done
dist
if [ "$os" = windows ]; then  # DirectML.dll only delay-loaded (crates/app/build.rs): the binary starts without it
  deps=$(dumpbin -nologo -dependents "$(cygpath -w "$out/dj-track-analyzer.exe")" | tr -d '\r' |
         awk '/following dependencies/ {on=1; next} /delay load dependencies|Summary/ {on=0} on && NF == 1 {print}')
  if echo "$deps" | grep -qix 'directml.dll'; then echo "dj-track-analyzer.exe loads DirectML.dll at start" >&2; exit 1; fi
fi
[ "${1:-}" = test ] && cargo test --profile "$profile" -p app --features tf
[ "${1:-}" = suite ] && suite
echo "dj-track-analyzer built with FFmpeg's libraries beside it (from $avlibs), in target/app-dist/ too"
