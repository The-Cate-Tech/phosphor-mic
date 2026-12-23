#!/usr/bin/env bash
# Build Phosphor-Mic-<version>-x86_64.AppImage.
#
# Run on the OLDEST system you want to support: the AppImage needs a glibc at
# least as new as the build machine's. Ubuntu 24.04 (glibc 2.39) covers
# Rocky/RHEL 10, Debian 13, Fedora 40+, Arch and anything newer.
#
# Needs: Rust 1.92+, GTK 4.12+, libadwaita 1.5+, PipeWire dev headers, clang,
# wget, file. The GTK plugin bundles GTK4/libadwaita and their resources.
#
# PipeWire's client library is deliberately NOT bundled: it loads plugins and
# modules from the host's PipeWire, so it must match the running daemon.
#
# WITH_SOURCES=1 also downloads the distro source packages of every bundled
# library into phosphor-mic-bundled-sources-<version>.tar for the release page
# (needs deb-src / source repos enabled). Releases are built this way.
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
set -euo pipefail

cd "$(dirname "$0")/../.."
ROOT="$PWD"
WORK="$ROOT/build-aux/appimage/work"
APPDIR="$WORK/AppDir"
ID="io.github.the_cate_tech.PhosphorMic"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
ARCH="$(uname -m)"

mkdir -p "$WORK"
TOOLS="$WORK/tools"
mkdir -p "$TOOLS"

fetch() {
    local url="$1" out="$2"
    if [[ ! -x "$out" ]]; then
        echo "Downloading $(basename "$out")…"
        wget -q --show-progress -O "$out" "$url"
        chmod +x "$out"
    fi
}
fetch "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-${ARCH}.AppImage" \
      "$TOOLS/linuxdeploy"
fetch "https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh" \
      "$TOOLS/linuxdeploy-plugin-gtk.sh"

echo "Building release binary…"
cargo build --release --locked

rm -rf "$APPDIR"
install -Dm755 target/release/phosphor-mic "$APPDIR/usr/bin/phosphor-mic"
install -Dm644 "data/$ID.desktop" "$APPDIR/usr/share/applications/$ID.desktop"
install -Dm644 "data/$ID.metainfo.xml" "$APPDIR/usr/share/metainfo/$ID.appdata.xml"
install -Dm644 "data/icons/hicolor/scalable/apps/$ID.svg" \
               "$APPDIR/usr/share/icons/hicolor/scalable/apps/$ID.svg"
for z in 32 48 64 128 256 512; do
    install -Dm644 "data/icons/hicolor/${z}x${z}/apps/$ID.png" \
                   "$APPDIR/usr/share/icons/hicolor/${z}x${z}/apps/$ID.png"
done

export PATH="$TOOLS:$PATH"
export DEPLOY_GTK_VERSION=4
export LINUXDEPLOY_OUTPUT_VERSION="$VERSION"
# Its own check of the store listing looks up the screenshots online, so a build
# would depend on the network. CI and the RPM build check the listing offline.
export LDAI_NO_APPSTREAM=1
# Lets linuxdeploy run inside containers/CI without FUSE.
export APPIMAGE_EXTRACT_AND_RUN=1

cd "$WORK"
# Step 1: copy in GTK 4, libadwaita and their libraries (no packaging yet).
linuxdeploy \
    --appdir "$APPDIR" \
    --desktop-file "$APPDIR/usr/share/applications/$ID.desktop" \
    --icon-file "$APPDIR/usr/share/icons/hicolor/scalable/apps/$ID.svg" \
    --plugin gtk \
    --exclude-library 'libpipewire-0.3.so*'

# The AppImage's own icon (.DirIcon), shown for the file itself by file
# managers and AppImage tools: a 256 px PNG, which more of them read than SVG.
rm -f "$APPDIR/.DirIcon"
cp "$ROOT/data/icons/hicolor/256x256/apps/$ID.png" "$APPDIR/.DirIcon"

# Step 2: license notices for everything bundled (see THIRD-PARTY.md).
install -Dm644 "$ROOT/LICENSE" "$APPDIR/usr/share/licenses/phosphor-mic/LICENSE"
install -Dm644 "$ROOT/THIRD-PARTY.md" "$APPDIR/usr/share/licenses/phosphor-mic/THIRD-PARTY.md"
install -Dm644 "$ROOT/TRADEMARKS.md" "$APPDIR/usr/share/licenses/phosphor-mic/TRADEMARKS.md"
if [[ "${WITH_SOURCES:-0}" == 1 ]]; then
    rm -rf "$WORK/sources"
    bash "$ROOT/build-aux/appimage/collect-licenses.sh" "$APPDIR" --sources "$WORK/sources"
    tar -C "$WORK" -cf "$ROOT/build-aux/appimage/phosphor-mic-bundled-sources-${VERSION}.tar" sources
else
    bash "$ROOT/build-aux/appimage/collect-licenses.sh" "$APPDIR"
fi

# Step 3: package.
linuxdeploy --appdir "$APPDIR" --output appimage

OUT="$(find . -maxdepth 1 -name 'Phosphor_Mic-*.AppImage' -printf '%T@ %p\n' | sort -rn | head -1 | cut -d' ' -f2- || true)"
if [[ -n "$OUT" ]]; then
    FINAL="$ROOT/build-aux/appimage/Phosphor-Mic-${VERSION}-${ARCH}.AppImage"
    mv "$OUT" "$FINAL"
    echo "Built $FINAL"
else
    echo "linuxdeploy finished but no AppImage was found in $WORK" >&2
    exit 1
fi
