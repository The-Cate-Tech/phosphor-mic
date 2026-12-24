# Testing

## Automated (every push, GitHub CI on Ubuntu 24.04)

- `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --locked`.
- The unit tests again inside a Rocky Linux 10 container, with Rocky's own Rust and GTK.
- The licence check: THIRD-PARTY.md must match what
  `build-aux/gen-third-party.sh` generates from Cargo.lock.

### The unit tests (25)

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
| Coach (D-37) | silence never triggers the quiet tip, quiet speech does; readings between two audio buffers don't hide steady noise |
| Recording (D-34) | a take cut off by a crash is still playable; an empty take leaves no files |
| Window and command line | two identical mics get different names; the timer shows hours; mistyped options are refused |
| App menu (D-26, D-29) | the launcher points at the AppImage and is marked as Phosphor Mic's; the bundled PNG icons are real PNGs of the right size |

## End to end (`tests/e2e.py`)

Runs the real program against a real PipeWire and WirePlumber with a virtual
microphone: sound arrives without gaps, CPU use, recordings are valid while
running and after Ctrl+C, raw and processed line up, no feedback as the system
default, unplugging and replugging, a PipeWire restart, buffers from 256 to
8192 samples, starting before PipeWire, and the window including a logout
during a recording. Run in clean containers before each release.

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

## Verified for 0.1.1 (2026-12-23)

In clean containers, not virtual machines: the distros' own libraries, PipeWire
and WirePlumber are real; the kernel, the microphone and the screen are not.

| System | Package | End-to-end checks |
|---|---|---|
| Rocky 10.3 (GTK 4.16, libadwaita 1.6, PipeWire 1.4.11) | RPM, built there offline, installed with only BaseOS and AppStream | 27 of 27 |
| RHEL 10.3 base image | the same RPM. libadwaita and PipeWire came from Rocky's rebuilds, because Red Hat's free image has neither | 26 of 27; the other is a graphics warning from a server without a graphics card |
| Debian 13 (PipeWire 1.4.2) | .deb, built there offline | 28 of 28 |
| Arch (PipeWire 1.6.12) | package built there from the PKGBUILD, offline | 28 of 28 |
| Rocky 10.3 without GTK | AppImage | 27 of 27, and the menu entry with its icon |
| Rocky 10.3, clean | the published, signed 0.1.1 from the public dnf repository | 26 of 27; the same graphics warning |
| Flatpak runtime (GNOME 50) | Flatpak, installed: virtual mic and recording | works; found the missing-Music-folder bug (fixed after 0.1.1) |

GNOME Software 47 on Rocky 10.3 finds it under "phosphor" and shows its page
(test copy of the repository); PackageKit, which it installs through, installed
it and the menu entry started it.

(Rocky has no `xdotool`, so the check that needs it is left out there.)

In GNOME Shell 49 on Rocky 10.3 (Wayland, no real screen): window, dock icon,
mouse wheel and *Hear yourself*.

By hand on Rocky's libraries: recording, pausing and saving; a preset called
"R&B <late> 50%"; both looks; windows down to 400 pixels wide; PipeWire killed
and restarted while the window was open.

**Not verified:** a real microphone, real voices, real headphones; KDE Plasma; SELinux enforcing; suspend and resume; Bluetooth
mics. With PipeWire forced to 128-sample buffers and no realtime priority, a
2.7 ms gap still turned up now and then on Arch; at the usual 256 there were none.

## Verified and not yet verified (0.1.0)

The full lists are at the end of [DECISIONS.md](DECISIONS.md). In short:
verified end to end against a real PipeWire 1.0.5 + WirePlumber, under Xvfb in
both looks, and the AppImage's menu launcher. Not yet verified: real voices
and rooms, the Flatpak installed and running, the noise model's CPU use on a
desktop CPU, the launcher on KDE Plasma and GNOME themselves.
