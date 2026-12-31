# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
#
# RPM for RHEL 10 / Rocky 10 / AlmaLinux 10 and Fedora. The primary package.
# Built offline from the vendored tarball, which carries this spec:
#   rpmbuild -ta phosphor-mic-0.2.1-vendored.tar.gz

# The release profile strips the binary, so there is nothing to split off.
%global debug_package %{nil}
%global app_id io.github.the_cate_tech.PhosphorMic

Name:           phosphor-mic
Version:        0.2.1
Release:        1%{?dist}
Summary:        Clean up your voice in real time
# The app is GPL-3.0-or-later. The rest are the Rust crates and the noise
# model compiled into it; THIRD-PARTY.md lists each one.
License:        GPL-3.0-or-later AND MIT AND Apache-2.0 AND (MIT OR Apache-2.0) AND (Apache-2.0 WITH LLVM-exception) AND BSD-3-Clause AND ISC AND Zlib AND CC0-1.0 AND MPL-2.0 AND Unicode-3.0
URL:            https://github.com/The-Cate-Tech/phosphor-mic
Source0:        %{url}/releases/download/v%{version}/%{name}-%{version}-vendored.tar.gz

ExclusiveArch:  x86_64
BuildRequires:  rust >= 1.96
BuildRequires:  cargo
BuildRequires:  gcc
BuildRequires:  make
# libclang, for the PipeWire bindings generated during the build
BuildRequires:  clang
BuildRequires:  pkgconfig(gtk4) >= 4.12
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib

# All in BaseOS or AppStream: nothing here needs CRB or EPEL.
Requires:       gtk4 >= 4.12
Requires:       libadwaita >= 1.5
# GTK aborts at start without libGLESv2 and does not ask for it itself; a
# lean install without GNOME may not have it.
Requires:       libglvnd-gles
Requires:       pipewire
Requires:       wireplumber
Requires:       hicolor-icon-theme

%description
Phosphor Mic adds a virtual microphone to PipeWire. Pick "Phosphor Mic" in
OBS, Discord, a browser or any other app and your voice comes through cleaned
up: background noise, pops, room echo, harsh S and level swings each have one
slider. It has live meters, plain-language tips and a recorder that keeps the
raw and the processed take. Everything runs on your own computer: no GPU
needed, no telemetry, no network code.

%prep
%autosetup

%build
make CARGO_FLAGS="--frozen --offline"

%install
%make_install PREFIX=%{_prefix}
# %%license below installs these itself
rm -rf %{buildroot}%{_datadir}/licenses/phosphor-mic
rm -f %{buildroot}%{_datadir}/icons/hicolor/icon-theme.cache
rm -f %{buildroot}%{_datadir}/applications/mimeinfo.cache

%check
cargo test --frozen --offline
%{buildroot}%{_bindir}/phosphor-mic --version | grep -F '%{version}'
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop
appstream-util validate-relax --nonet %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml

%files
%license LICENSE THIRD-PARTY.md TRADEMARKS.md
%doc README.md CHANGELOG.md SECURITY.md docs/DECISIONS.md docs/LICENSING.md docs/TESTING.md
%{_bindir}/phosphor-mic
%{_datadir}/applications/%{app_id}.desktop
%{_metainfodir}/%{app_id}.metainfo.xml
%{_datadir}/icons/hicolor/*/apps/%{app_id}.*

%changelog
* Thu Dec 31 2026 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.2.1-1
- Check for Updates asks PackageKit and opens Discover on KDE

* Wed Dec 30 2026 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.2.0-1
- Tune to my room, room echo reduction inside words, Check for Updates

* Wed Dec 23 2026 Dennis Walter Godowsky <328848235+The-Cate-Tech@users.noreply.github.com> - 0.1.1-1
- First RPM. Reconnects after a PipeWire restart, recordings survive a crash or
  logout, and the other fixes listed in CHANGELOG.md
