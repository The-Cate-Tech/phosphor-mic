# Packaging

RHEL/Rocky 10+ is the main target and the RPM is the reference build.

| Package | Built on | How |
|---|---|---|
| RPM (el10) | Rocky 10.3, Rocky's own Rust | `rpmbuild -ta phosphor-mic-<v>-vendored.tar.gz` |
| .deb | Debian 13 | copy `packaging/debian` to `debian/` in the vendored tree, then `dpkg-buildpackage -b -us -uc` |
| Arch | Arch | `packaging/arch/PKGBUILD` (`makepkg`), AUR-ready |
| AppImage | Rocky 10 or Ubuntu 24.04 (glibc 2.39) | `make appimage` |
| Flatpak | GNOME 50 runtime | `make flatpak` |
| Tarballs | any | `make tarballs` (plain and vendored, in `dist/`) |

The RPM requires only packages from BaseOS and AppStream, so it installs on a
standard Rocky or RHEL 10 with no extra repositories. *Building* it needs CRB
for the `-devel` packages.

Its store page in GNOME Software comes from
`data/io.github.the_cate_tech.PhosphorMic.metainfo.xml` and follows
STANDARDS.md in [phosphor-packages](https://github.com/The-Cate-Tech/phosphor-packages).

Debian 13 ships Rust 1.85 and Phosphor Mic needs 1.96, so the .deb is built
with a newer Rust toolchain inside Debian 13. The package still links Debian's
own GTK, libadwaita and PipeWire.
