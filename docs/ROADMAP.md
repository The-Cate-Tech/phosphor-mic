# Roadmap

Released: **0.1.0** (2026-12-21). Current: **0.1.1** (bug fixes and the first RPM). Every item below gets its own numbered entry
in [DECISIONS.md](DECISIONS.md) when it's built.

## Next

* **Calibration wizard**: 10 s of speech plus a clap → measured gain, pops and room decay → settings, plus what to fix physically.
* **Echo removal that works inside words**: no open real-time model does this
  yet (see DECISIONS.md D-30); to be added when one exists under a compatible license.
* **Offline repair** mode with heavier models (GPU via ONNX Runtime) for recordings.
* Stereo/multichannel interfaces: choose which input channel is the mic.
* Autostart on login, tray icon.
* Flathub submission (needs vendored crates; see "Publishing to Flathub" below).

## Publishing to Flathub

Flathub builds without network access. Generate `cargo-sources.json` with
[flatpak-cargo-generator](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo),
add it as a source, drop `--share=network`, and build with `cargo --offline`.

## Ideas (not decided yet)

- **Phosphor React** and **Phosphor Shot** could record from the "Phosphor Mic"
  virtual mic, so tutorials get cleaned-up voice with no extra setup.
- A Phosphor bus (off by default, like the other suite apps) so Phosphor can
  read the coach's tip and suggest a preset; it would only propose, never
  change settings on its own.
