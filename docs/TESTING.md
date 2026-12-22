# Testing

## Automated (every push, GitHub CI on Ubuntu 24.04)

- `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --locked`.
- The licence check: THIRD-PARTY.md must match what
  `build-aux/gen-third-party.sh` generates from Cargo.lock.

### The unit tests (18)

All DSP tests use synthetic signals, so they prove behaviour, not how a real
voice sounds.

| Area | Tests |
|---|---|
| Chain safety | output never exceeds the −1 dBFS ceiling or goes NaN; bypass passes the signal unchanged; the Clean preset is near-transparent in band |
| Pops (D-10) | low burst cut but a speech-like tone isn't; a pop running into a vowel is still cut; a deep voice with proximity effect isn't mistaken for a pop; pop detection expires |
| Room echo (D-09) | the expander shortens a decay tail |
| Harsh S | the de-esser reacts to sibilance only |
| Level swings | the leveler narrows the gap between loud and quiet |
| Rumble cut | low hum removed |
| Background noise (D-30) | steady noise removed; bypass returns the dry signal delayed by the same 40 ms, so A/B and `raw.wav` stay aligned |
| Coach | healthy by default; clipping wins over other tips; the noise tip appears only while Background noise is off |
| App menu (D-26, D-29) | the launcher points at the AppImage and is marked as Phosphor Mic's; the bundled PNG icons are real PNGs of the right size |

## By hand, before a release (on Petra)

1. Install the AppImage (or RPM/Flatpak); first run adds it to the app menu,
   with the icon, and offers Undo.
2. Pick the real mic under **Input**, a **Starting point**, and choose
   **Phosphor Mic** as the microphone in OBS or a browser. The "in use" status
   flips when the app connects.
3. With headphones, turn on **Hear yourself**; flip **Processing** to compare.
4. Each slider does what its subtitle says: a hard "p" for Pops, a hand clap
   for Room echo, a fan for Background noise.
5. Record 10 s, pause, resume, stop: `raw.wav` and `processed.wav` appear in
   `~/Music/Phosphor Mic/`, with the pause left out.
6. Save a preset; it appears under Starting point marked "(yours)".
7. Menu → Use System Colors switches the look; Remove from Applications Menu
   takes the launcher out.

## Verified and not yet verified (0.1.0)

The full lists are at the end of [DECISIONS.md](DECISIONS.md). In short:
verified end to end against a real PipeWire 1.0.5 + WirePlumber, under Xvfb in
both looks, and the AppImage's menu launcher. Not yet verified: real voices
and rooms, the Flatpak installed and running, the noise model's CPU use on a
desktop CPU, the launcher on KDE Plasma and GNOME themselves.
