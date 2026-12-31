# Changelog

## 0.2.1 — not released yet

- **Check for Updates gives a real answer.** In 0.2.0 it asked `dnf`, which silently skips a signed repository when an ordinary account runs it, so most people were told it couldn't check. It now asks the system's package service (PackageKit, the one behind GNOME Software and KDE Discover) and falls back to dnf only where that isn't running (D-43).
- **KDE**: with an update waiting, the button opens Discover on KDE and GNOME Software elsewhere.

## 0.2.0 — 2026-12-30

For rooms that aren't studios: a bedroom, a kitchen table, a bare office.

**New**
- **Tune to my room.** Stay quiet for three seconds, read one sentence, clap once. Phosphor Mic measures the room's noise, how long the room rings, how loud you are, your pops and your S sounds, sets every slider to match, and tells you in plain words what only you can fix. Nothing is saved to disk. It's the first row under Microphone, and in the menu.
- **Room echo now works inside words**, not only in the pauses. A new stage estimates the room's fading echo from how long the room rings and turns it down. Measured in 18 simulated cases (three rooms, two distances, three voices): the intelligibility score rose in every room and distance but the least echoey one (a bedroom at 25 cm, where there was nothing to gain), and most where it was worst (an empty room at 60 cm: 0.63 to 0.70 at full). The pauses between words got 3 to 5 dB quieter on average. The old slider, measured the same way, changed nothing at 65% and made speech slightly less clear at 100%.
- **Check for Updates** in the menu when installed from the RPM. It asks the Phosphor repository and opens Software if there's a newer version. When dnf can't read the repository from your account, it says so and points to Software instead of claiming you're up to date (D-43).
- On the command line: `--measure QUIET.wav SPEECH.wav [CLAP.wav]` prints what Tune to my room would say about recordings, and `--room-seconds` sets the room for `--process`.

**Changed**
- Room echo adds 11 ms of delay while it's above zero.
- The part of Room echo that works between words is gentler; at its old strength it cost more clarity than it gave.

**Fixed**
- The Flatpak lost recordings on systems without a Music folder set up. They now go to the app's own folder there; *Menu → Open Recordings Folder* shows where.

**Honest limits**
- Software takes the edge off an echoey room; it doesn't turn it into a booth. In the same tests, moving from 60 cm to 25 cm from the microphone improved the score about three times as much as the slider at full.
- The rooms were simulated and one of the three voices was a real recording. Nobody has listened to this in a real room yet; see docs/TESTING.md.

**Downloads**
- **RPM** (el10): from the Phosphor repository through Software or `dnf`, or the file below.
- **AppImage**: one file, needs glibc 2.39+ (Rocky/RHEL 10, Fedora 40+, Ubuntu 24.04, Arch).
- **Flatpak**: `flatpak install --user phosphor-mic-0.2.0.flatpak` (needs the GNOME 50 runtime from Flathub).
- Source tarballs, plain and with all Rust crates included for building offline.

## 0.1.1 — 2026-12-23

A reliability release, tested on Rocky 10.3, Debian 13 and Arch, and the first
one with an **RPM**.

**Fixed: things that could cost you a recording**
- Ctrl+C, a logout or a crash while recording left files that players saw as empty. The files are now kept valid while recording (every 2 seconds), and Ctrl+C, logout and shutdown finish the take properly.
- A take longer than about 6 hours would have broken the WAV format's 4 GB limit. It now continues in a new pair of files.
- The first few hundredths of a second of a take could be missing.
- A take with no sound in it (no microphone connected) left two empty files behind. It now says so and leaves nothing.
- Choosing the original file in *Save As* is now recognised and never touches the recording.

**Fixed: hang-ups**
- After PipeWire restarted (a system update does that), the virtual microphone was gone until you restarted the app. It now comes back by itself, with your microphone and *Hear yourself* as they were. It can also be started before PipeWire is running.
- Saving a long take froze the window until the copy was done.
- The AppImage waited for KDE's menu cache at every start.
- Short dropouts right after an app connected, or with very small audio buffers.

**Fixed: the window**
- Scrolling with the mouse wheel changed any slider that passed under the pointer. The wheel now only scrolls.
- "Quiet signal" appeared whenever you simply weren't talking. It now needs quiet *speech*.
- The "Steady background noise" tip could never appear with large audio buffers.
- Messages with `&` or `<` in them, such as a preset called "R&B", came up blank.
- Two microphones of the same model had the same name; an unplugged one showed a technical name.
- The status dot was an empty box where no installed font has that character, as on a stock Rocky.
- Names were chopped up in small windows.
- `raw.wav` and `processed.wav` were 1.5 ms apart. They now line up to the sample, and switching *Processing* no longer jumps.
- Mistyped command-line options are refused instead of quietly opening the window.

**New**
- **RPM** for Rocky, RHEL and Alma 10, with a full page in GNOME Software. It needs only the standard repositories.
- The app's name, version and author at the bottom of the window.
- Build files for Debian and Arch are in `packaging/`.

**Downloads**
- **RPM** (el10): open it with GNOME Software, or `sudo dnf install ./phosphor-mic-0.1.1-1.el10.x86_64.rpm`.
- **AppImage**: one file, needs glibc 2.39+ (Rocky/RHEL 10, Fedora 40+, Ubuntu 24.04, Arch).
- **Flatpak**: `flatpak install --user phosphor-mic-0.1.1.flatpak` (needs the GNOME 50 runtime from Flathub).
- Source tarballs, plain and with all Rust crates included for building offline.

## 0.1.0 (2026-12-21, first release)

A problem-first microphone tuner for Linux. It adds a **"Phosphor Mic"**
virtual microphone to PipeWire: pick it in OBS, Discord, a browser or any app,
and your voice comes through cleaned up. No GPU, nothing downloaded, and no
audio ever leaves your machine.

**One slider per thing you can hear**
- **Background noise**: AI noise removal (DeepFilterNet3) on your CPU, about 24 dB quieter on test speech.
- **Pops**: a low-cut that only engages during a plosive burst.
- **Room echo**: shortens the ring between words and lowers the floor in pauses.
- **Harsh S**: a de-esser for sharp "s" sounds.
- **Level swings**: an automatic leveler with make-up gain.
- **Rumble cut**: a 40–160 Hz high-pass.

**Also in this release**
- *Hear yourself* in your headphones while you tune, with a *Processing* switch to compare against the raw mic.
- Live meters, a per-stage "how much is this cutting" readout, A/B, and an always-on −1 dBFS limiter.
- A **coach** line that says plainly what software can't fix: clipping, distance, aim.
- Record / Pause / Stop. Every take saves both `raw.wav` and `processed.wav` in `~/Music/Phosphor Mic/`.
- Your own presets, listed under *Starting point*.
- The **Phosphor Modern** dark look, matching the rest of the suite (*Menu → Use System Colors* to switch).
- New icon: a microphone silhouette with light-grey mesh and joints, and "Mic" in phosphor green. The same icon is used by the AppImage, the Flatpak and `make install`.

**Downloads**
- **AppImage**: one file; on first run it adds itself to your app menu (with Undo). Needs glibc 2.39+ (Rocky/RHEL 10, Fedora 40+, Debian 13, Ubuntu 24.04, Arch).
- **Flatpak**: `flatpak install --user phosphor-mic-0.1.0.flatpak` (needs the GNOME 50 runtime from Flathub).
- Source tarball. Build it natively with `make && sudo make install`.

**Honest limits**: distance and a pop filter beat any slider. The DSP has been tested on synthetic speech and rooms; real voices and rooms come next.
