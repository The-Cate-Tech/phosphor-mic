#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
#
# For every shared library bundled in an AppDir, record which distro package
# it came from (name + exact version) and copy that package's license files
# into the AppDir. Optionally download the matching source packages so a
# release can ship them next to the AppImage (LGPL-2.1 section 4 / GPL-3.0
# section 6: source offered from the same place as the binary).
#
#   collect-licenses.sh AppDir                  notices only
#   collect-licenses.sh AppDir --sources DIR    also fetch source packages
#
# Works on Debian/Ubuntu (dpkg) and RPM-based (rpm) build hosts.
set -euo pipefail

APPDIR="${1:?usage: collect-licenses.sh AppDir [--sources DIR]}"
SRC_DIR=""
if [[ "${2:-}" == "--sources" ]]; then SRC_DIR="${3:?--sources needs a directory}"; fi

LIC="$APPDIR/usr/share/licenses"
LIST="$APPDIR/BUNDLED-LIBRARIES.txt"
mkdir -p "$LIC"

if command -v dpkg-query >/dev/null; then MODE=deb
elif command -v rpm >/dev/null; then MODE=rpm
else echo "Need dpkg or rpm to trace bundled libraries." >&2; exit 1; fi

owner() { # path-on-host -> package name
    local f="$1"
    # Never fails: an unowned file just yields "" and is reported as UNTRACED.
    # (0.1.0's first CI run died silently here under set -e + pipefail.)
    if [[ $MODE == deb ]]; then
        { dpkg -S "$f" 2>/dev/null || true; } | head -1 | cut -d: -f1
    else
        { rpm -qf --qf '%{NAME}\n' "$f" 2>/dev/null || true; } | head -1
    fi
}
version() {
    if [[ $MODE == deb ]]; then dpkg-query -W -f='${Version}' "$1"
    else rpm -q --qf '%{VERSION}-%{RELEASE}' "$1"; fi
}
license_of() {
    if [[ $MODE == deb ]]; then echo "see copyright file"
    else rpm -q --qf '%{LICENSE}' "$1"; fi
}
copy_license_files() { # pkg dest
    mkdir -p "$2"
    if [[ $MODE == deb ]]; then
        [[ -f "/usr/share/doc/$1/copyright" ]] && cp "/usr/share/doc/$1/copyright" "$2/"
    else
        rpm -qL "$1" 2>/dev/null | while read -r f; do [[ -f "$f" ]] && cp "$f" "$2/"; done
    fi
    return 0
}
source_name() {
    if [[ $MODE == deb ]]; then dpkg-query -W -f='${source:Package}' "$1"
    else rpm -q --qf '%{SOURCERPM}' "$1"; fi
}

declare -A SEEN_PKG=()
{
    echo "Libraries bundled in this AppImage"
    echo "=================================="
    echo "Copied unmodified from the build host's distro packages and linked"
    echo "dynamically. License texts: usr/share/licenses/<package>/."
    # shellcheck disable=SC1091
    echo "Build host: $(. /etc/os-release && echo "$PRETTY_NAME")"
    echo
    printf '%-40s %-28s %s\n' "FILE" "PACKAGE" "VERSION"
} > "$LIST"

UNTRACED=0
while IFS= read -r -d '' so; do
    name="$(basename "$so")"
    [[ "$name" == phosphor-mic ]] && continue
    host=""
    # Find the same file on the host (linuxdeploy copies from there).
    for d in /usr/lib64 /usr/lib/x86_64-linux-gnu /usr/lib/aarch64-linux-gnu /usr/lib /lib64 /lib; do
        cand="$(find "$d" -name "$name" -print -quit 2>/dev/null || true)"
        if [[ -n "$cand" ]]; then host="$cand"; break; fi
    done
    pkg=""
    if [[ -n "$host" ]]; then
        real="$(readlink -f "$host")"
        pkg="$(owner "$real")"
        [[ -z "$pkg" ]] && pkg="$(owner "$host")"
        # Merged-/usr systems: dpkg may have the file recorded under /lib.
        [[ -z "$pkg" && "$real" == /usr/* ]] && pkg="$(owner "${real#/usr}")"
        [[ -z "$pkg" && "$host" == /usr/* ]] && pkg="$(owner "${host#/usr}")"
    fi
    if [[ -z "$pkg" ]]; then
        printf '%-40s %-28s %s\n' "$name" "UNTRACED" "-" >> "$LIST"
        UNTRACED=1
        continue
    fi
    printf '%-40s %-28s %s\n' "$name" "$pkg" "$(version "$pkg")" >> "$LIST"
    if [[ -z "${SEEN_PKG[$pkg]:-}" ]]; then
        SEEN_PKG[$pkg]=1
        copy_license_files "$pkg" "$LIC/$pkg"
    fi
done < <(find "$APPDIR/usr/lib" "$APPDIR/usr/lib64" -name '*.so*' -type f -print0 2>/dev/null)

{
    echo
    echo "Packages and licenses"
    echo "---------------------"
    for p in $(printf '%s\n' "${!SEEN_PKG[@]}" | sort); do
        printf '%-28s %-24s %s\n' "$p" "$(version "$p")" "$(license_of "$p")"
    done
    echo
    echo "Source code: the matching distro source packages are published next to"
    echo "this AppImage on the release page (phosphor-mic-bundled-sources-*.tar),"
    echo "and are available on written request to the Phosphor Mic copyright"
    echo "holder for three years from the release date."
} >> "$LIST"

if (( UNTRACED )); then
    echo "WARNING: some bundled files couldn't be traced to a package; see $LIST" >&2
fi

if [[ -n "$SRC_DIR" ]]; then
    mkdir -p "$SRC_DIR"
    declare -A SEEN_SRC=()
    for p in "${!SEEN_PKG[@]}"; do
        s="$(source_name "$p")"
        [[ -z "$s" || -n "${SEEN_SRC[$s]:-}" ]] && continue
        SEEN_SRC[$s]=1
        if [[ $MODE == deb ]]; then
            (cd "$SRC_DIR" && apt-get source --download-only "$s=$(dpkg-query -W -f='${source:Version}' "$p")") \
                || echo "WARNING: couldn't fetch source for $s (is deb-src enabled?)" >&2
        else
            (cd "$SRC_DIR" && dnf download --source "${s%.src.rpm}") \
                || echo "WARNING: couldn't fetch source for $s" >&2
        fi
    done
fi
echo "Wrote $LIST and $LIC/"
