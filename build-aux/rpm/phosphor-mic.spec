# SPDX-License-Identifier: GPL-3.0-or-later
# RPM spec for Phosphor Mic (Rocky/RHEL 10+, Fedora).
#
# Builds offline from the vendored source tarball (made by phosphor-release:
# git archive + cargo vendor):
#   sudo dnf config-manager --set-enabled crb   # Rocky/RHEL: pipewire-devel, libadwaita-devel
#   sudo dnf builddep phosphor-mic.spec
#   rpmbuild -ba phosphor-mic.spec
#
# Everything it needs at run time is in BaseOS/AppStream, so it installs on a
# standard Rocky 10 (and through GNOME Software from the Phosphor repository).

%global debug_package %{nil}
%global app_id io.github.the_cate_tech.PhosphorMic

Name:           phosphor-mic
Version:        0.1.1
Release:        1%{?dist}
Summary:        Clean up your voice in real time
# Phosphor Mic itself is GPL-3.0-or-later. The binary also contains the Rust
# crates listed in THIRD-PARTY.md (and the DeepFilterNet model, MIT OR Apache-2.0).
License:        GPL-3.0-or-later AND MIT AND Apache-2.0 AND (Apache-2.0 WITH LLVM-exception) AND BSD-2-Clause AND BSD-3-Clause AND ISC AND MPL-2.0 AND Zlib AND Unicode-3.0 AND CC0-1.0
URL:            https://github.com/The-Cate-Tech/phosphor-mic
Source0:        %{name}-%{version}-vendored.tar.gz

ExclusiveArch:  x86_64 aarch64
BuildRequires:  cargo >= 1.85
BuildRequires:  rust >= 1.85
BuildRequires:  gcc
BuildRequires:  clang-devel
BuildRequires:  pkgconfig(gtk4) >= 4.12
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib
Requires:       gtk4 >= 4.12
Requires:       libadwaita >= 1.5
Requires:       pipewire-libs
# The virtual microphone lives in the desktop's PipeWire session.
Requires:       pipewire
Recommends:     wireplumber

%description
Phosphor Mic adds a "Phosphor Mic" virtual microphone to your desktop. Pick it
in OBS, Discord, a browser or any app, and your voice comes through cleaned up.
Instead of a wall of plugins there is one slider per thing you can hear:
background noise (AI noise removal that runs on your CPU), pops, room echo,
harsh S and level swings, plus a rumble cut and a safety limiter. A coach line
says plainly what software can't fix, and Record saves raw and processed takes
side by side. No telemetry, nothing downloaded, and no audio leaves your PC.

%prep
%autosetup -n %{name}-%{version}

%build
cargo build --release --locked --offline

%check
cargo test --release --locked --offline
desktop-file-validate data/%{app_id}.desktop
appstream-util validate-relax --nonet data/%{app_id}.metainfo.xml

%install
install -Dm755 target/release/phosphor-mic %{buildroot}%{_bindir}/phosphor-mic
install -Dm644 data/%{app_id}.desktop %{buildroot}%{_datadir}/applications/%{app_id}.desktop
install -Dm644 data/%{app_id}.metainfo.xml %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
install -Dm644 data/icons/hicolor/scalable/apps/%{app_id}.svg \
    %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
for z in 32 48 64 128 256 512; do
  install -Dm644 data/icons/hicolor/${z}x${z}/apps/%{app_id}.png \
      %{buildroot}%{_datadir}/icons/hicolor/${z}x${z}/apps/%{app_id}.png
done

%files
%license LICENSE THIRD-PARTY.md
%doc README.md CHANGELOG.md TRADEMARKS.md SECURITY.md
%{_bindir}/phosphor-mic
%{_datadir}/applications/%{app_id}.desktop
%{_metainfodir}/%{app_id}.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/icons/hicolor/*/apps/%{app_id}.png

%changelog
* Wed Dec 23 2026 Dennis Walter Godowsky - 0.1.1-1
- First RPM: installs on Rocky/RHEL 10+ and Fedora, and shows in GNOME Software
  through the Phosphor repository.
