# Licensing

Every licensing decision in one place. The reasoning behind each is in
[DECISIONS.md](DECISIONS.md) (D-03, D-04, D-07, D-18, D-30); the full list of
third-party components with versions is [THIRD-PARTY.md](../THIRD-PARTY.md).

## Phosphor Mic itself

- **GPL-3.0-or-later**, copyright Dennis Walter Godowsky personally (D-03, D-04).
  Every source file carries an SPDX tag and the copyright line.
- GPL-3.0, not GPL-2.0: the WAV writer `hound` is Apache-2.0, which is
  compatible with GPL-3.0 but not with GPL-2.0-only.
- The names "Phosphor", "Phosphor Mic", "Cate-Tech" and the icon are
  trademarks; forks rename ([TRADEMARKS.md](../TRADEMARKS.md), GPL-3.0 §7(e)).

## What's inside the program

| Component | Licence | How it's used |
|---|---|---|
| Rust crates (165 compiled in at 0.2.0) | MIT / Apache-2.0 / BSD / Zlib / CC0 / MPL-2.0 and similar | statically linked; every crate checked against a reviewed allow-list (D-18) |
| DeepFilterNet3 model and `deep-filter-rt` (Hendrik Schröter) | MIT OR Apache-2.0 | the Background noise slider; model compiled into the binary, nothing downloaded (D-30) |
| tract (Sonos) | MIT OR Apache-2.0 | runs the model on the CPU |
| The echo stage (`src/dereverb.rs`) | GPL-3.0-or-later, our own code | written from the method as published by Lebart, Boucher and Denbigh in 2001; no code from any other project. Its FFT is the `realfft` crate (MIT OR Apache-2.0), which the noise model already brought in (D-41) |
| `option-ext` | MPL-2.0 | compatible: it carries no "Incompatible With Secondary Licenses" notice (D-18) |

`build-aux/gen-third-party.sh` regenerates the crate tables from Cargo.lock
and **fails** if any crate's licence isn't on the allow-list. CI runs it and
fails if THIRD-PARTY.md is out of date, so a new dependency can't slip in
unreviewed.

## Libraries it loads at run time

GTK 4, libadwaita, GLib and their dependencies (LGPL-2.1-or-later and
similar) and the PipeWire client library (MIT). Where they come from depends
on the package:

| Package | GTK / libadwaita | PipeWire |
|---|---|---|
| Native (`make install`, RPM) | your distro | your distro |
| AppImage | bundled, unmodified, linked dynamically | **your distro, never bundled** (it must match the running daemon, D-07) |
| Flatpak | GNOME 50 runtime from Flathub | GNOME runtime |

**AppImage obligations (LGPL-2.1 / GPL-3.0 §6):** the build writes
`BUNDLED-LIBRARIES.txt` and `usr/share/licenses/` into the AppImage (each
bundled file, its distro package, version and licence texts). The matching
source packages are published on the same release page; a written three-year
offer is the fallback. Any bundled library can be swapped by extracting the
AppImage (LGPL-2.1 §6).

## Not included, on purpose

- **NVIDIA's real-time echo and noise models**: their licences are
  non-commercial, which a GPL app can't ship (D-30).
- **GPU runtimes** (ONNX Runtime, CUDA): hundreds of MB, NVIDIA-only, and
  slower than the CPU for live 10 ms frames (D-08, D-30).

## Privacy

The program has no network code of its own. Nothing is downloaded at run time,
and no audio leaves the machine. Recordings go to `~/Music/Phosphor Mic/`,
settings to `~/.config/phosphor-mic/settings.json`.

* **Tune to my room** keeps its three short recordings in memory for the half
  minute it runs and then drops them. One number is saved in the settings
  file: how long the room rings.
* **Check for Updates** (RPM installs only, and only when you click it) starts
  your system's own `dnf`, which asks the software repositories your system is
  set up with whether a newer package exists. That is the same request a system
  update makes. Phosphor Mic sends nothing itself.
