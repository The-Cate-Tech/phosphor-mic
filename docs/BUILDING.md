# Building Phosphor Mic from source

**You only need this page to build from source.** The Flatpak and the AppImage
already contain everything; installing them needs none of the packages below.

## The short way

```bash
make deps      # checks what's missing and asks before changing anything
make           # builds target/release/phosphor-mic
./target/release/phosphor-mic
```

`make deps` runs `build-aux/setup-build-deps.sh`. Add `--dry-run` (run the
script directly) to see exactly what it would do without doing it. It:

1. Works out your distro from `/etc/os-release`.
2. Lists the build packages you're missing.
3. On Rocky/Alma 10, if CRB is off, explains it and **asks** before enabling it.
   On real RHEL it uses subscription-manager instead.
4. **Asks** before installing anything, and only uses your distro's package manager.
5. Checks your Rust version. It never installs Rust for you; it prints the
   official command if you need it.

## The manual way

### 1. System packages

| Distro | Packages |
|---|---|
| Rocky / Alma 10 | `sudo dnf config-manager --set-enabled crb` then `sudo dnf install gtk4-devel libadwaita-devel pipewire-devel clang pkgconf-pkg-config gcc make` |
| RHEL 10 | `sudo subscription-manager repos --enable codeready-builder-for-rhel-10-$(uname -m)-rpms` then the same `dnf install` |
| Fedora 40+ | `sudo dnf install gtk4-devel libadwaita-devel pipewire-devel clang pkgconf-pkg-config gcc make` |
| Debian 13 / Ubuntu 24.04+ | `sudo apt install libgtk-4-dev libadwaita-1-dev libpipewire-0.3-dev clang pkg-config build-essential` |
| Arch | `sudo pacman -S --needed gtk4 libadwaita pipewire clang pkgconf base-devel` |

Minimums: GTK 4.12, libadwaita 1.5, PipeWire 0.3.49. Debian 12 is too old
(GTK 4.8); use the Flatpak or AppImage there.

#### What CRB is, and why Rocky needs it

CRB ("CodeReady Builder") is an official Rocky/RHEL repository that holds
development packages Red Hat doesn't put in AppStream. On Rocky 10,
`libadwaita-devel` and `pipewire-devel` are there. It's run by the same people
as the rest of your OS, so enabling it adds no outside source. Turn it off
again any time with `sudo dnf config-manager --set-disabled crb`.

#### Why each package

| Package | Needed for |
|---|---|
| gtk4 / libadwaita dev files | compiling against the GUI libraries |
| pipewire dev files | compiling against PipeWire's client API |
| clang | the `pipewire` crate generates its bindings with bindgen, which uses libclang |
| pkg-config | finding all of the above |
| gcc / make | the linker and the Makefile |

### 2. Rust 1.96 or newer

Rocky and RHEL 10.3 already have it: `sudo dnf install rust cargo`. Debian 13
(1.85) and some others lag; there, install the official toolchain for your user:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then open a new terminal. Update later with `rustup update stable`.

### 3. Build and install

```bash
make                              # release build
make test                         # unit tests
make install PREFIX=~/.local      # just you, no sudo
sudo make install                 # everyone, /usr/local
```

## Packages

```bash
make flatpak                      # needs flatpak-builder + GNOME 50 SDK (see the manifest header)
make appimage                     # needs wget; downloads linuxdeploy from its GitHub releases
WITH_SOURCES=1 make appimage      # also bundle the source packages of every included library
```

RPM, .deb and Arch packages build offline from the vendored tarball
(`make tarballs`); see [packaging/README.md](../packaging/README.md):

```bash
make tarballs
rpmbuild -ta dist/phosphor-mic-0.1.1-vendored.tar.gz
```

Release files are built and tested on Rocky Linux and attached by hand. A
pushed `v*` tag only creates an empty draft release.

## When something goes wrong

| Message | Fix |
|---|---|
| `No match for argument: libadwaita-devel` (Rocky) | CRB is off: `sudo dnf config-manager --set-enabled crb` |
| `package 'libadwaita-1' ... not found` | the libadwaita dev package isn't installed, or is older than 1.5 |
| `Unable to find libclang` | install `clang` |
| `rustc 1.xx is not supported` / `requires rustc 1.96` | `rustup update stable` |
| Builds, but no "Phosphor Mic" device appears | PipeWire isn't your sound server: `pactl info \| grep "Server Name"` should say PipeWire |

## After changing dependencies

```bash
cargo update -p <crate>      # or edit Cargo.toml
make licenses                # regenerate THIRD-PARTY.md; fails on an unreviewed license
```

CI fails if `THIRD-PARTY.md` doesn't match `Cargo.lock`.
