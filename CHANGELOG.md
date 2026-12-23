# Changelog

## 0.1.1 (2026-12-23)

Phosphor Mic now comes as an **RPM** for Rocky/RHEL 10 and Fedora. It is in the
Phosphor repository, so it installs and updates from GNOME Software and `dnf`:

    sudo dnf install https://the-cate-tech.github.io/phosphor-packages/phosphor-repo.rpm
    sudo dnf install phosphor-mic

- Everything the RPM needs is in BaseOS and AppStream: GTK 4, libadwaita and
  PipeWire from your system. Tested on a clean Rocky 10.3: installed, started in
  GNOME 49 and tuned a live microphone.
- A fuller store listing with a real screenshot, so GNOME Software shows what it does.
- New icon: a microphone with light-grey mesh and "Mic" in phosphor green.

**Downloads**
- **RPM** for Rocky/RHEL 10+ and Fedora, plus the source RPM.
- **AppImage**: one file for most distros (glibc 2.39+).
- **Flatpak**: `flatpak install --user phosphor-mic-0.1.1.flatpak` (needs the GNOME 50 runtime from Flathub).
- Source tarballs (plain, and vendored for offline builds).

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
