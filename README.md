# Phosphor Mic

A problem-first microphone tuner for Linux. It creates a **"Phosphor Mic"**
virtual microphone in PipeWire. Pick it in OBS, Discord, a browser or anything
else, and your voice comes through cleaned up.

Instead of a wall of plugins, you get one slider per thing you can hear:

| Slider | What it does | What it can't do |
|---|---|---|
| **Background noise** | AI noise removal (DeepFilterNet3) running on your CPU: fans, hiss, keyboards, traffic. Measured about 24 dB quieter on test speech. Adds 40 ms of delay while on | Remove room echo: it's a noise remover, and takes only about 2 dB off reverb |
| **Pops** | Dynamic low-cut that engages only while a plosive burst dominates the low end, then holds ~45 ms into the vowel | Restore a consonant the pop buried. A pop filter or foam still wins. |
| **Room echo** | Estimates the room's fading echo from how long the room rings and turns it down, inside words and between them. Measured on simulated rooms: clearer speech in every echoey case, most in the worst ones. Adds 11 ms of delay while on | Turn a bare room into a booth, or remove the first reflections off a desk or wall. Halving your distance to the mic does about three times as much |
| **Harsh S** | De-esser: turns down everything above 4.5 kHz while a 7 kHz band dominates | Fix a harsh mic or a bad EQ |
| **Level swings** | Soft-knee RMS leveler with automatic make-up gain | Rescue a signal that's buried in noise |
| **Rumble cut** | 24 dB/oct high-pass, 40–160 Hz | |

**Tune to my room** sets all of that for you. Stay quiet for three seconds,
read one sentence, clap once: Phosphor Mic measures the room's noise, how long
the room rings, your level, your pops and your S sounds, sets every slider to
match, and says plainly what only you can fix (a gain knob set too high, a
microphone too far away, a bare room). Nothing is saved to disk. Run it again
when you move the microphone or change rooms.

![Tune to my room: what was measured, what was set, and what only you can fix](docs/screenshots/tune.png)

**Hear yourself** plays the result in your headphones while you tune, and the
**Processing** switch right under it flips to the raw mic to compare.

Plus input/output gain, a −1 dBFS look-ahead limiter that's always on, live
meters, a per-stage "how much is this cutting right now" readout, an A/B
switch, and a **coach** line that tells you plainly what software can't fix:
interface clipping, being too far from the mic, aiming into it.

It opens in **Phosphor Modern**, the same flat dark look as Phosphor's MODERN
theme, so the Cate-Tech apps match. *Menu → Use System Colors* switches to your
desktop's own light/dark colors instead.

**Record / Pause / Stop** sit at the top left, with the take's running time.
Pause leaves the paused stretch out of the same take. Every take is saved as
two files side by side, `raw.wav` and `processed.wav` (32-bit float), in
`~/Music/Phosphor Mic/`. Process later, keep the original.

The **save** button (top right) has *Save Processed Take As…*, *Save Raw Take
As…* and *Save Settings as Preset…*. Your presets appear under *Starting
point*, marked "(yours)".

| Shortcut | Does |
|---|---|
| Ctrl+R | Record |
| Ctrl+P | Pause / resume |
| Ctrl+. | Stop |
| Ctrl+S | Save processed take as… |
| Ctrl+Q | Quit |

Without Background noise, the chain adds about 1.5 ms plus two PipeWire
buffers (12 ms at the usual 256 samples). Room echo adds 11 ms and Background
noise 40 ms while they are above zero. Everything runs on one CPU core (the AI model
takes a few percent of it): no GPU needed, nothing downloaded, and no audio
ever leaves your machine.

## Honest limits

Software can't make a bad source sound good. The order of impact is:

1. Distance. 2–3 inches from a dynamic mic beats every slider here.
2. Pop filter or foam, and speaking *across* the mic.
3. Interface gain set so peaks land around −12 to −6 dBFS, never clipping.
4. Then this app.

![Phosphor Mic: live levels, a plain-language tip and one slider per problem](docs/screenshots/main.png)

These numbers are from simulated rooms, not real ones: with Room echo at 100%,
a voice 60 cm from the microphone in an empty room scored 0.70 instead of 0.63
for intelligibility. The same voice at 25 cm scored 0.81 with no processing at
all. Get closer first.

## Install

### Rocky, RHEL, Alma 10 and Fedora (RPM)

Add the Phosphor repository once. Phosphor Mic then shows up in GNOME Software
(search for "phosphor") and updates with the rest of the system:

```bash
sudo dnf install https://the-cate-tech.github.io/phosphor-packages/phosphor-repo.rpm
sudo dnf install phosphor-mic
```

Or download the `.rpm` from the [Releases page](https://github.com/The-Cate-Tech/phosphor-mic/releases)
and open it with GNOME Software. Everything it needs is in Rocky's and RHEL's
standard repositories. If you used the AppImage before, choose *Menu → Remove
from Applications Menu* in it first, so you don't get two entries.

### Flatpak

```bash
flatpak install --user flathub org.gnome.Platform//50 org.gnome.Sdk//50 \
    org.freedesktop.Sdk.Extension.rust-stable//25.08 \
    org.freedesktop.Sdk.Extension.llvm20//25.08
make flatpak            # builds and installs for your user
flatpak run io.github.the_cate_tech.PhosphorMic
```

Or install a `phosphor-mic.flatpak` bundle from Releases:
`flatpak install --user phosphor-mic.flatpak`.

### AppImage

```bash
mkdir -p ~/Applications && cd ~/Applications
curl -LO https://github.com/The-Cate-Tech/phosphor-mic/releases/latest/download/Phosphor-Mic-0.2.1-x86_64.AppImage
chmod +x Phosphor-Mic-0.2.1-x86_64.AppImage
./Phosphor-Mic-0.2.1-x86_64.AppImage
```

Or download it from the [Releases page](https://github.com/The-Cate-Tech/phosphor-mic/releases),
make it executable (file Properties → *Allow executing as program*) and open it.

The first time it runs, Phosphor Mic adds itself to your applications menu with
its icon (a launcher and icons in `~/.local/share`, nothing else) and offers
**Undo**. After that, open it from your app drawer. Keep the AppImage where you
put it; if you move it, open it once from the new place and the menu entry
follows. *Menu → Remove from Applications Menu* takes it out again.

It bundles GTK 4 and libadwaita and uses your system's PipeWire. It needs glibc
2.39+ (Rocky/RHEL 10, Debian 13, Ubuntu 24.04, Fedora 40+, Arch). If it won't
start and says no `fusermount` was found, install FUSE (`sudo dnf install fuse3`
on Rocky/Fedora, `sudo apt install fuse3` on Debian/Ubuntu), or run it once with
`--appimage-extract-and-run`.

### Native build

```bash
make deps      # installs build dependencies; asks first (and about CRB on Rocky)
make
make install PREFIX=~/.local      # or: sudo make install
```

Full steps per distro, what CRB is, and fixes for common errors:
[docs/BUILDING.md](docs/BUILDING.md). None of this is needed for the Flatpak or
AppImage.

## Use

1. Open Phosphor Mic. Under **Input**, pick your actual mic (not "System default").
2. Press **Start** next to *Tune to my room* and follow the three steps. (Or
   pick a **Starting point** that matches your mic and set things by ear.)
3. In your app (OBS: *Audio Input Capture*, browser, Discord), choose **Phosphor Mic** as the microphone.
4. Talk, watch the meters and the coach line, and turn up only what you hear.
   Flip **Processing** off and on to compare.

You can also make Phosphor Mic the system's default microphone, for apps that
offer no choice. It never listens to itself: with Input on "System default" it
then uses the best real microphone, but picking yours by name is safer.

If PipeWire restarts (an update, or `systemctl --user restart pipewire`), the
window says so and the virtual microphone comes back by itself. Recordings are
kept valid while they run, so a crash or a logout doesn't cost you the take.

### Command line

```bash
phosphor-mic --process in.wav out.wav --preset sm7b   # offline, no PipeWire
phosphor-mic --headless --input <node.name> --preset sm7b
phosphor-mic --headless --record --seconds 60          # timed raw+processed take; Ctrl+C saves it early
phosphor-mic --process in.wav out.wav --room-seconds 0.7   # a room that rings for 0.7 s
phosphor-mic --measure quiet.wav speech.wav clap.wav   # what "Tune to my room" would say (48 kHz files)
```

`pw-cli ls Node | grep node.name` lists input node names. Presets: `sm7b`,
`dynamic`, `condenser`, `shotgun`, `clean`.

Settings live in `~/.config/phosphor-mic/settings.json`.

## How it works

```
mic ──► capture stream ──► [AI noise removal → room echo → gain → rumble → pops → room → de-ess → leveler → gain → limiter] ──► ring ──► "Phosphor Mic" (Audio/Source)
                                       │
                                       └─► raw + processed ──► recorder thread ──► WAV
```

* `src/dsp.rs`: the chain. No allocation, safe on PipeWire's real-time thread. Unit-tested on synthetic pops, tails, sibilance and level jumps.
* `src/engine.rs`: two PipeWire streams in one node group (same clock), registry watching for mics and for apps linked to the output.
* `src/ui.rs`: GTK 4 + libadwaita.
* `src/denoise.rs`: the AI noise remover (DeepFilterNet3 via `deep-filter-rt` and tract).
* `src/dereverb.rs`: the echo inside words (a late-reverberation suppressor; DECISIONS.md D-41).
* `src/tune.rs` and `src/ui/wizard.rs`: Tune to my room, the measuring and its window (D-42).
* `src/coach.rs`: meter readings → one plain-language tip.
* `tests/room_bench.py`: how much Room echo helps, in simulated rooms; anyone can run it.
* `src/theme.rs`: Phosphor Modern (ported from Phosphor's `_MODERN` tokens) and System looks.

## Roadmap

What comes next, and why each item waits: [docs/ROADMAP.md](docs/ROADMAP.md).

## Notes and decisions

Every design decision, with its reasons and what was rejected, is in
[docs/DECISIONS.md](docs/DECISIONS.md), including what has and hasn't been
verified for each version. Licensing in one place: [docs/LICENSING.md](docs/LICENSING.md).
Tests and the by-hand release check: [docs/TESTING.md](docs/TESTING.md).

## AI assistance

Much of this program's code and documentation was written with AI tools
(Claude, by Anthropic) under Dennis Godowsky's direction; he is its author and
answers for it. Commits with significant AI output carry an `Assisted-by:`
line. What was tested, on what, and what was not is in
[docs/TESTING.md](docs/TESTING.md); nothing there is claimed to have been
tested by a person unless it says so.

The policy for the whole suite: [AI-POLICY.md](AI-POLICY.md).

## License

Copyright (C) 2026 Dennis Walter Godowsky.

Phosphor Mic is free software under the GNU General Public License, version 3
or any later version ([LICENSE](LICENSE)). Third-party components and their
licenses are listed in [THIRD-PARTY.md](THIRD-PARTY.md). The names "Phosphor",
"Phosphor Mic" and "Cate-Tech" and the icon are trademarks; forks must rename
([TRADEMARKS.md](TRADEMARKS.md)).
