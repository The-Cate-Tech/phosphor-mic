# Testing

## Automated (every push, GitHub CI on Ubuntu 24.04)

- `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --locked`.
- The unit tests again inside a Rocky Linux 10 container, with Rocky's own Rust and GTK.
- The licence check: THIRD-PARTY.md must match what
  `build-aux/gen-third-party.sh` generates from Cargo.lock.

### The unit tests (33)

All DSP tests use synthetic signals, so they prove behaviour, not how a real
voice sounds.

| Area | Tests |
|---|---|
| Chain safety | output never exceeds the −1 dBFS ceiling or goes NaN; bypass passes the signal unchanged; the Clean preset is near-transparent in band |
| Pops (D-10) | low burst cut but a speech-like tone isn't; a pop running into a vowel is still cut; a deep voice with proximity effect isn't mistaken for a pop; pop detection expires |
| Room echo between words (D-09) | the expander shortens a decay tail |
| Room echo inside words (D-41) | at zero the sound comes back unchanged, exactly 512 samples late, and the untouched copy stays lined up with it; a room's dying tail is turned down by 8 to 15 dB while steady sound loses under 3.5 dB; told the room is dry, it leaves the same tail alone |
| Tune to my room (D-42) | a clap gives the decay time of 0.3, 0.6 and 0.9 s rooms within 20%; speech alone gives it within 35%; silence is reported as "no voice" and changes no setting; a quiet voice gets more gain, a loud fan more noise removal, and clipping is called out and never boosted |
| Check for Updates (D-43) | PackageKit's and dnf's answers are understood: newest, update ready, error, other packages' updates, and a repository dnf skipped (which must never read as "newest") |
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
during a recording. Since 0.2.0 also: raw and processed still line up with
noise removal and room echo both on, and `--measure` finds a 0.6 s room from
speech. Run in clean containers before each release.

## The room bench (`tests/room_bench.py`)

How much Room echo helps, as numbers. Three voices (one real recording, two
synthesized) are placed in three simulated rooms (image-source method: a
bedroom ringing 0.35 s, an office 0.6 s, an empty room 0.9 s) at 25 and 60 cm
from the microphone, and run through `phosphor-mic --process` with Room echo at
0 and at a setting, everything else off. Each result is compared with the
voice carrying only its first 50 ms of reflections. Results for 0.2.0 are in
DECISIONS.md D-41. It needs Python packages that aren't part of the build, so
it's run by hand, not in CI.

**What it can't tell you:** how it sounds. Simulated rooms have no furniture,
no desk under the microphone and no real microphone. Scores going up is a
reason to listen, not a replacement for it.

## By hand, before a release (on Petra)

1. Install the AppImage (or RPM/Flatpak); first run adds it to the app menu,
   with the icon, and offers Undo.
2. Pick the real mic under **Input**, a **Starting point**, and choose
   **Phosphor Mic** as the microphone in OBS or a browser. The "in use" status
   flips when the app connects.
3. With headphones, turn on **Hear yourself**; flip **Processing** to compare.
4. **Tune to my room** in your real room: does what it says about the room,
   your level and your pops match what you hear? Then *Use These Settings*,
   and compare with **Processing** off. Try it far from the mic and close.
5. Each slider does what its subtitle says: a hard "p" for Pops, a hand clap
   for Room echo, a fan for Background noise.
6. Record 10 s, pause, resume, stop: `raw.wav` and `processed.wav` appear in
   `~/Music/Phosphor Mic/`, with the pause left out.
7. Save a preset; it appears under Starting point marked "(yours)".
8. Menu → Use System Colors switches the look; Remove from Applications Menu
   takes the launcher out.

## Verified for 0.2.1 (2026-12-31)

Run by Claude in containers on a 2-core cloud machine. Dennis has not tested
this version. Only the update check changed since 0.2.0.

| What | Result |
|---|---|
| Unit tests | 33 of 33, on Ubuntu 24.04 and inside the Rocky 10.3 RPM build |
| RPM built offline from the vendored tarball, installed on a clean Rocky 10.3, `tests/e2e.py` with the window | 29 of 29 |
| Store listing | `phosphor-packages audit` passes |
| The two commands the update check runs, by hand, on Rocky 10.3 as an ordinary account, 0.1.1 installed, signed test repository offering 0.2.0 | `pkcon -p get-updates`: "Available phosphor-mic-0.2.0-1.el10.x86_64 (phosphor)", exit 0. `dnf -q --assumeno check-update`: exit 0 and no update, with dnf's key message on stderr, which the app reads as "couldn't check" |
| How Phosphor Mic looks in KDE Discover 6.7.5 on Rocky 10.3 (from EPEL) | found by name and summary. With the repository's icon file as it is published today: a generic icon. With the icon file in the layout libappstream accepts: the app's own icon. That fix belongs in the phosphor-packages repository tool and isn't made yet |

One earlier run of the end-to-end checks showed a 5 ms gap in the raw
recording while another test container was busy on the same two cores; with
the machine idle it passed.

**Not tested:**

* The menu item clicked in the window with a repository present.
* `plasma-discover --mode update` (opening Discover's updates page), and a
  KDE desktop as a whole: Discover was opened alone under a virtual display.
* Screenshots in Discover: it had no network in the test.
* Fedora. Debian and Arch packages of 0.2.1 (the change is RPM-only code).
* Everything listed as not tested for 0.2.0 below still stands.



## Verified for 0.2.0 (2026-12-30)

Everything below was run by Claude in containers on a 2-core cloud machine.
**Nobody has listened to it yet, and it has not been run in a real room with a
real microphone.** Dennis has not tested this version.

| What | Result |
|---|---|
| Unit tests | 33 of 33, on Ubuntu 24.04, and inside the Rocky 10.3, Debian 13 and Arch package builds |
| Packages built offline from the vendored tarball | RPM (Rocky 10.3), .deb (Debian 13), Arch package |
| `tests/e2e.py` on a clean install of each package, with the window | Rocky 10.3: 29 of 29 (PipeWire 1.4.11). Debian 13: 30 of 30 (1.4.2). Arch: 30 of 30 (1.6.12) |
| Tune to my room, the whole dialog, clicked through | under Xvfb on Rocky's GTK 4.16, and in GNOME Shell 49 on Rocky 10.3 with a simulated office (0.6 s, mic at 60 cm) played into a virtual microphone: it said "Strong echo", set Room echo to 85%, and *Use These Settings* moved the sliders and saved |
| Room bench, Room echo alone, 18 cases | see D-41: intelligibility score up 0.033 on average at 100%, from no change in a bedroom close to the mic to +0.066 in an empty room at 60 cm |
| Store listing | `appstreamcli validate` passes; `phosphor-packages audit` passes once the new screenshot is on GitHub (it fetches it) |
| Check for Updates with real dnf on Rocky 10.3 | 0.1.1 installed, signed test repository with 0.2.0: root gets "0.2.0-1.el10"; an ordinary account gets dnf's silent skip, which the app now reports as "couldn't check" (D-43) |

The Debian and Arch packages were built and tested one change before the
final one; that change touched only the RPM's update check. The Rocky RPM was
rebuilt and re-run after it.

One Rocky run showed two gaps of 5 ms at a 256-sample buffer while a package
build was using both CPU cores; with the machine idle it passed.

**Not tested:**

* Any real room, real microphone or real voice in a room. The rooms are
  simulated; one of the three voices is a real recording, two are synthesized.
* How it sounds. No one has listened to the echo stage. Scores are not ears.
* The clap step with a real clap (tested with a simulated one).
* What Tune to my room advises after its thresholds were last adjusted, across
  all the simulated rooms; only the office case above was re-run.
* The AppImage and the Flatpak of 0.2.0 (GitHub builds them from the tag).
* RHEL 10 itself (Rocky 10.3 stands in for it).
* Check for Updates clicked in the window on a PC with the real repository.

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
