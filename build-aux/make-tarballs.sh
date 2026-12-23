#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
#
# Release tarballs from the committed tree (git archive, so nothing stray):
#   dist/phosphor-mic-<v>.tar.gz            source
#   dist/phosphor-mic-<v>-vendored.tar.gz   source + vendor/ + .cargo/config.toml,
#                                               builds offline; rpmbuild -ta finds
#                                               packaging/rpm/phosphor-mic.spec in it
set -euo pipefail
cd "$(dirname "$0")/.."
V="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
N="phosphor-mic-$V"
mkdir -p dist
rm -rf "dist/$N" "dist/$N.tar.gz" "dist/$N-vendored.tar.gz"
git archive --format=tar.gz --prefix="$N/" -o "dist/$N.tar.gz" HEAD
mkdir -p "dist/$N"
git archive --format=tar HEAD | tar -x -C "dist/$N"
( cd "dist/$N"
  mkdir -p .cargo
  cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml )
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" \
    -C dist -czf "dist/$N-vendored.tar.gz" "$N"
rm -rf "dist/$N"
ls -l dist/
