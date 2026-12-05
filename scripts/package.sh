#!/bin/sh
# This system's installer (docs/RUST.md stage 15b-3), from target/app-dist/ (sh scripts/app-build.sh first) into
# target/packages/; app.yml runs it after each build and release.yml attaches what it makes next to the zip:
#   Windows: puppi3s-track-analyzer-<version>-setup.exe  (Inno Setup 6's iscc, packaging/windows/setup.iss)
#   macOS:   puppi3s-track-analyzer-<version>-macos-arm64.dmg  (the .app, ad-hoc signed, in a disk image)
#   Linux:   puppi3s-track-analyzer_<version>_amd64.deb  (dpkg-deb)
# Each holds the binaries and FFmpeg's libraries (target/app-dist/), and an app folder with what the binary reads
# from it (resources/, pyproject.toml for the version, the licences) and an INSTALL_KIND file naming the package
# (webjobs::install_kind). The version is pyproject.toml's, or PACKAGE_VERSION's (scripts/gate_packages.py builds an
# older and a newer one from the same build; the app folder's pyproject.toml then says that version).
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
dist="${APP_DIST:-$root/target/app-dist}"
out="$root/target/packages"
stage="$root/target/package-stage"
v="${PACKAGE_VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/pyproject.toml" | head -1)}"
[ -n "$v" ] || { echo "no version in pyproject.toml" >&2; exit 1; }
case "$(uname -s)" in
  Darwin) os=macos; x= ;;
  Linux) os=linux; x= ;;
  MINGW*|MSYS*|CYGWIN*) os=windows; x=.exe ;;
  *) echo "no package for $(uname -s)" >&2; exit 1 ;;
esac
for b in dj-track-analyzer puppi3s-track-analyzer; do
  [ -f "$dist/$b$x" ] || { echo "no $b$x in $dist: run sh scripts/app-build.sh first" >&2; exit 1; }
done
rm -rf "$stage" && mkdir -p "$stage" "$out"

# app_folder <dir> <kind>: the checked-in files an installed copy reads (the working tree's copies: a local build
# packages what's here), and INSTALL_KIND
app_folder() {
  mkdir -p "$1"
  git -C "$root" -c core.quotepath=false ls-files -- resources licenses LICENSE THIRD-PARTY.md pyproject.toml \
    | tar -C "$root" -cf - -T - | tar -C "$1" -xf -
  [ -f "$1/resources/dj_genres.json" ] || { echo "resources/ didn't copy into $1" >&2; exit 1; }
  if [ -n "${PACKAGE_VERSION:-}" ]; then
    sed "s/^version = \".*\"$/version = \"$v\"/" "$1/pyproject.toml" > "$1/pyproject.toml.new"
    mv "$1/pyproject.toml.new" "$1/pyproject.toml"
    grep -q "^version = \"$v\"$" "$1/pyproject.toml" || { echo "couldn't stamp version $v" >&2; exit 1; }
  fi
  printf '%s\n' "$2" > "$1/INSTALL_KIND"
}

if [ "$os" = macos ]; then
  name="Puppi3's Track Analyzer.app"
  app="$stage/dmg/$name"
  mkdir -p "$app/Contents/MacOS"
  cp -p "$dist"/* "$app/Contents/MacOS/"
  # the app folder in Contents/Resources (host::app_of looks there from Contents/MacOS)
  app_folder "$app/Contents/Resources" mac-app
  cp "$root/packaging/icon/icon.icns" "$app/Contents/Resources/icon.icns"
  sed "s/@VERSION@/$v/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
  plutil -lint "$app/Contents/Info.plist" >/dev/null
  # ad-hoc signatures (no paid signing): each library and the analyzer, then the bundle with the starter as its
  # executable; arm64 needs every Mach-O signed, and a changed file breaks the bundle's seal
  sign() { codesign --force --sign - --timestamp=none "$1" 2>"$stage/sign.txt" || { cat "$stage/sign.txt" >&2; exit 1; }; }
  for f in "$app/Contents/MacOS"/*; do
    [ "$(basename "$f")" = puppi3s-track-analyzer ] || sign "$f"
  done
  sign "$app"
  codesign --verify --strict "$app"
  ln -s /Applications "$stage/dmg/Applications"
  dmg="$out/puppi3s-track-analyzer-$v-macos-arm64.dmg"
  rm -f "$dmg"
  hdiutil create -quiet -volname "Puppi3's Track Analyzer $v" -srcfolder "$stage/dmg" -fs HFS+ -format UDZO "$dmg"
  echo "$dmg"
elif [ "$os" = linux ]; then
  # Debian's version order: 2.0.0rc1 before 2.0.0 needs 2.0.0~rc1
  dv=$(printf '%s' "$v" | sed -E 's/\.?(a|b|rc|dev)([0-9]*)$/~\1\2/')
  pkg="$stage/deb"
  lib="$pkg/usr/lib/puppi3s-track-analyzer"
  mkdir -p "$lib/bin" "$pkg/usr/bin" "$pkg/usr/share/applications" "$pkg/usr/share/icons/hicolor/256x256/apps" \
    "$pkg/usr/share/doc/puppi3s-track-analyzer" "$pkg/DEBIAN"
  cp -p "$dist"/* "$lib/bin/"
  app_folder "$lib" deb
  # both on PATH: the starter (the app menu's entry) and the command line
  for b in puppi3s-track-analyzer dj-track-analyzer; do ln -s "../lib/puppi3s-track-analyzer/bin/$b" "$pkg/usr/bin/$b"; done
  cp "$root/packaging/linux/puppi3s-track-analyzer.desktop" "$pkg/usr/share/applications/"
  cp "$root/packaging/icon/icon-256.png" "$pkg/usr/share/icons/hicolor/256x256/apps/puppi3s-track-analyzer.png"
  cp "$root/LICENSE" "$pkg/usr/share/doc/puppi3s-track-analyzer/copyright"
  chmod -R u=rwX,go=rX "$pkg"
  # glibc 2.38 as README says (gate_fresh_install.py checks the binary's floor); curl for Setup's downloads, xdg-open
  # for the page
  cat > "$pkg/DEBIAN/control" <<EOF
Package: puppi3s-track-analyzer
Version: $dv
Architecture: amd64
Maintainer: Puppi3 <puppi3-music@users.noreply.github.com>
Installed-Size: $(du -sk "$pkg/usr" | cut -f1)
Depends: libc6 (>= 2.38), curl, xdg-utils
Section: sound
Priority: optional
Homepage: https://github.com/puppi3-music/puppi3s-track-analyzer
Description: BPM, key, genre, mood and colours for a DJ library
 Puppi3's Track Analyzer analyses a DJ's tracks (BPM, key and Camelot, subgenre,
 mood, a learned colour scale and a hype score) and syncs them into Traktor or
 Rekordbox, on a page in the browser. Start it from the app menu; the page's
 Quit button stops it. Its data folder (~/.local/share/puppi3s-track-analyzer)
 stays when the package is removed.
EOF
  deb="$out/puppi3s-track-analyzer_${dv}_amd64.deb"
  dpkg-deb --root-owner-group --build "$pkg" "$deb" >/dev/null
  echo "$deb"
else
  app="$stage/win"
  app_folder "$app" win-installer
  mkdir -p "$app/bin"
  cp -p "$dist"/* "$app/bin/"
  cp "$root/packaging/icon/icon.ico" "$app/icon.ico"
  iscc=$(command -v iscc || true)
  [ -n "$iscc" ] || iscc="/c/Program Files (x86)/Inno Setup 6/ISCC.exe"
  [ -f "$iscc" ] || { echo "Inno Setup 6 isn't installed (choco install innosetup)" >&2; exit 1; }
  # x.y.z for the file's version resource (no rc/dev part); MSYS mustn't turn /D… into paths
  num=$(printf '%s' "$v" | sed -E 's/^([0-9]+(\.[0-9]+)*).*/\1/')
  MSYS2_ARG_CONV_EXCL='*' "$iscc" /Q "/DAppVersion=$v" "/DNumVersion=$num" "/DSourceDir=$(cygpath -w "$app")" \
    "/DOutputDir=$(cygpath -w "$out")" "$(cygpath -w "$root/packaging/windows/setup.iss")"
  echo "$out/puppi3s-track-analyzer-$v-setup.exe"
fi
