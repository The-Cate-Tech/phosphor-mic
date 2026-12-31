# Roadmap

Released: **0.1.0** (2026-12-21). Current: **0.2.0** (Tune to my room, echo inside words); **0.2.1** is on main, not released. Every item below gets its own numbered entry
in [DECISIONS.md](DECISIONS.md) when it's built.

## Next

* **Listen to it in real rooms.** 0.2.0's echo stage and room measurement were
  developed on simulated rooms. Next is recordings from real ones (a bedroom, a
  bare office, a stairwell) with real microphones, and adjusting the thresholds
  in `src/tune.rs` to what is heard.
* **Before and after in Tune to my room:** play the sentence back raw and
  processed, so the difference is heard before the settings are kept.
* **Start at login, in the background**, with a mute key.
* **A live "too far" tip** in the coach line, from the same fall-after-words
  measure the wizard uses.
* **Echo removal by a trained model**: when an open, permissively licensed,
  real-time one exists (see DECISIONS.md D-30 and D-41).
* **Offline repair** mode with heavier models (GPU via ONNX Runtime) for recordings.
* Stereo/multichannel interfaces: choose which input channel is the mic.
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
