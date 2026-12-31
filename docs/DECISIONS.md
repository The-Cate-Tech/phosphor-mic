# Decisions

Every decision that shaped Phosphor Mic, why it was made, and what was turned
down. Newest at the bottom. "Dennis" decided it; "recommended" means it was
proposed during development and accepted. Each entry stays even if a later one
reverses it; the later entry says so.

---

## Version 0.1.0 (2026-12-13)

### D-01 · Why this app exists
**Context.** On Rocky Linux there's no equivalent of NVIDIA Broadcast for a
microphone: nothing that takes "I have pops and room echo" and fixes it.
EasyEffects can, but it's a toolbox of a dozen plugin panels.
**Decision (Dennis).** Build a problem-first tuner: one control per thing you can
hear, a guide that says what software can't fix, and honest limits.
**Why.** The gap is the *guidance*, not the DSP. Most of the improvement comes
from mic technique; the app should push people toward that instead of hiding it.

### D-02 · Its own PipeWire virtual mic, not a front-end for EasyEffects
**Decision (Dennis, recommended).** The app publishes its own `Audio/Source`
node, "Phosphor Mic", with its own processing.
**Why.** Self-contained: no second program to install, which matters for an
AppImage and a Flatpak. **Rejected:** driving EasyEffects (less DSP work, but
every user would need EasyEffects installed and configured).

### D-03 · License: GPL-3.0-or-later
**Decision (Dennis, recommended).**
**Why.** Matches Phosphor. Keeps every fork open. And it's *required* by a
dependency: `hound` (the WAV writer) is Apache-2.0, which is compatible with
GPL-3.0 but not with GPL-2.0-only. **Rejected:** GPL-2.0 (that conflict), MIT
(would let closed forks exist, and couldn't absorb GPL code later).

### D-04 · Copyright and trademarks
**Decision (Dennis).** Copyright is held by **Dennis Walter Godowsky**
personally, not by the LLC, the same as Phosphor. The full middle name is used
because there are two living Dennis Godowskys in the US. "Phosphor",
"Phosphor Mic", "Cate-Tech" and the icon are his trademarks; modified versions
must rename (TRADEMARKS.md).
**Why.** One clear owner makes licensing decisions and enforcement simple. GPL-3.0
section 7(e) lets a licensor withhold trademark rights, so this doesn't restrict
the code at all. Every source file carries an SPDX tag and the copyright line.

### D-05 · Language and toolkit: Rust + GTK 4 + libadwaita
**Decision (Dennis).** Recommended was Python + PySide6 (faster to build, easier
to read); Dennis chose Rust + GTK4/libadwaita.
**Consequences.** Native speed and memory safety on the real-time audio thread;
fits GNOME and Flathub naturally. Needs Rust 1.92+ (the gtk4 0.11 and
libadwaita 0.9 crates require it), GTK 4.12+ and libadwaita 1.5+, which rules
out Debian 12 for native builds (it can still use the Flatpak).

### D-06 · Name and app ID
**Decision (Dennis).** Name: Phosphor Mic, under The-Cate-Tech on GitHub, next to
Phosphor. App ID: `io.github.the_cate_tech.PhosphorMic`.
**Why.** Flathub requires a reverse-DNS ID you can prove you control; the
GitHub-based form needs no domain. The hyphen in "The-Cate-Tech" becomes an
underscore because IDs can't contain hyphens in that position.

### D-07 · Packaging: Flatpak, AppImage, and a native `make install`
**Decision (Dennis).** Flatpak and AppImage both; AppImage attached to GitHub
releases, Flatpak for Flathub later.
* **Flatpak** runtime: GNOME 50 (GNOME 48 reached end of life in March 2026;
  50 is current). Permissions are only what the app uses: Wayland/X11, GPU,
  the PipeWire socket, and `~/Music/Phosphor Mic`. No home folder access.
* **AppImage** is built on Ubuntu 24.04, so it needs glibc 2.39+: Rocky/RHEL 10,
  Debian 13, Fedora 40+, Arch. Building on an older base would widen that but
  GTK 4.12/libadwaita 1.5 aren't available on older bases.
* **PipeWire is never bundled** in the AppImage. Its client library loads
  plugins from the host's PipeWire and must match the running daemon; a bundled
  copy breaks in subtle ways.

### D-08 · CPU, not GPU
**Decision (recommended, accepted).** All processing is classic DSP on one core.
**Why.** Live audio runs in ~5 ms chunks. Moving those to a GPU and back costs
more than the math, and nothing here needs a neural network. The GPU is kept
for a future *offline* repair mode, where it actually pays off.

### D-09 · "Room echo" is a downward expander, and says so
**Decision (recommended, accepted).**
**Why.** No open, real-time dereverberation model exists that's good enough to
ship. An expander keyed to your recent speech level genuinely shortens the ring
*between* words and quiets pauses. It can't touch reflections under the words,
so the slider's subtitle says that rather than overpromising. Reverb in a
recording can be cleaned later in DaVinci Resolve Studio (Dialogue Separator).

### D-10 · How "Pops" works (changed three times during testing)
1. *First version:* split the signal at 220 Hz (`high = x − lowpass(x)`) and duck
   the low part. **Test failed:** a biquad low-pass shifts phase, so at 60 Hz
   about 39% of the pop leaked into the "high" part and capped the cut at ~8 dB.
   **Fix:** detect with a separate 500 Hz high-pass, and act by crossfading
   toward a steep (24 dB/oct) 200 Hz high-passed copy, a "dynamic low-cut".
2. *End-to-end test* on synthetic speech flagged word onsets as pops.
   **Fix:** a burst must dominate for 4 ms before it counts.
3. *Real plosives run into the vowel,* and the detector stops seeing the burst
   once the vowel starts. **Fix:** hold the cut for 45 ms. A test now checks a
   burst under a vowel is cut by more than 8 dB below 80 Hz, and another that a
   deep voice with heavy proximity effect is never flagged.

### D-11 · Audio format: mono, 48 kHz, 32-bit float
**Why.** Voice is mono; 48 kHz is PipeWire's default and video's standard.
PipeWire converts any mic to this, so the chain is written once and tested at
one rate (the `--process` file mode runs at the file's own rate).

### D-12 · Two streams, one clock, no feedback
The mic capture stream and the "Phosphor Mic" output share a PipeWire
**node group** (same driver, so no clock drift) and a **link group** (the
session manager will never wire the output back into the input, so choosing
Phosphor Mic as the system default can't make a loop). A ring buffer sits
between them; the output side trims it to at most three cycles so latency
can't creep up.

### D-13 · "In use by an app" comes from the link list
**Found in testing.** A PipeWire stream reports "running" even with nothing
attached, so the first version always said "in use". It now watches the
registry for links whose output is the Phosphor Mic node.

### D-14 · Real-time safety
The audio callback never allocates, never blocks (it only `try_lock`s, and
outputs silence for that one cycle if the GUI is swapping microphones), and
publishes meters through atomics. Bad samples (NaN/∞) are replaced with
silence; a look-ahead limiter at −1 dBFS is always on.

### D-15 · Recording keeps the raw take
**Decision (recommended, accepted).** Record always writes `raw.wav` and
`processed.wav` side by side (32-bit float) in `~/Music/Phosphor Mic/`.
**Why.** Processing should never destroy your only copy; you can re-process the
raw take later with `--process` or in Resolve.

### D-16 · Default look: Phosphor Modern
**Decision (Dennis).** Phosphor Mic opens in Phosphor's MODERN look, ported token
for token from Phosphor's `_MODERN` theme so the apps match. It forces dark
mode. *Menu → Use System Colors* switches to the desktop's libadwaita colors.
**Detail.** libadwaita 1.6+ is themed with CSS variables, 1.5 with
`@define-color`; the app picks the syntax for the installed version so neither
logs warnings. Only 1.5 has been seen running so far.

### D-17 · CRB is handled by a build script, never by the app
**Request (Dennis):** let the program enable CRB and ship or fetch
gtk4-devel, libadwaita-devel, pipewire-devel and clang.
**Decision:** no to the app doing it; yes to a build helper that does it with
consent.
**Why.**
* Those packages are **build-time only**. Nobody running Phosphor Mic needs them:
  the Flatpak and AppImage carry GTK/libadwaita, and a native install needs only
  the normal runtime libraries a desktop already has.
* Enabling a repository is a root-level change to the system's software sources.
  An audio app doing that is a security smell and would be rejected by Flathub.
* Shipping the -devel packages would mean redistributing other people's
  libraries (and their license obligations) for no benefit.
**What exists instead.** `build-aux/setup-build-deps.sh` (`make deps`):
detects the distro, lists what's missing, explains CRB and asks before enabling
it (subscription-manager on real RHEL), asks before installing, only uses the
distro's package manager, supports `--dry-run`. It does not install Rust; it
prints rustup's official command, because piping a downloaded script into a
shell should be the user's own choice. docs/BUILDING.md has the same steps by
hand. Verified: on Rocky 10, libadwaita-devel 1.6.6 is in CRB.

### D-18 · Licensing kept tight, mechanically
* **Crates.** `build-aux/gen-third-party.sh` regenerates the crate tables in
  THIRD-PARTY.md from Cargo.lock and **fails** if any crate's license isn't on
  a reviewed allow-list. CI runs it and fails if THIRD-PARTY.md is stale. At
  0.1.0: 74 crates compiled in, 33 build-time only, all compatible.
* **MPL-2.0** (`option-ext`): compatible because the crate doesn't carry MPL's
  "Incompatible With Secondary Licenses" notice; checked in its source.
* **AppImage.** `collect-licenses.sh` traces every bundled `.so` to its distro
  package and exact version, copies that package's license files into the
  AppImage, and writes BUNDLED-LIBRARIES.txt. Release builds also download the
  matching **source packages** and publish them on the same release page, so
  the source is offered from the same place as the binary (LGPL-2.1 §4,
  GPL-3.0 §6(d)). A written three-year offer is the fallback. Libraries are
  linked dynamically and can be swapped by extracting the AppImage (LGPL-2.1 §6).
* **Every package** (native, Flatpak, AppImage) installs LICENSE,
  THIRD-PARTY.md and TRADEMARKS.md, and the About window has legal sections.

### D-19 · Flatpak downloads crates at build time (for now)
The manifest uses `--share=network` so `cargo` can fetch crates. Fine for local
and GitHub builds; Flathub forbids it and needs a generated `cargo-sources.json`
instead. Deferred until the Flathub submission.

### D-20 · Input choice: the real mic over "System default"
The UI recommends choosing the actual microphone. If Phosphor Mic were the
system default *and* its own input followed the default, it would have nothing
to listen to (D-12 prevents a loop, not silence).

### D-21 · First CI run (three fixes)
The first push ran CI and a manual Release build. All three jobs failed, each
for a reason the sandbox couldn't show:
* **Clippy** on GitHub's newer stable Rust has a lint the sandbox's 1.97 lacked
  (constant-size `chunks_exact`). Fixed by using `as_chunks::<N>()`, which is
  clearer anyway. CI stays on latest stable on purpose: new lints are cheap to
  fix and catch real issues early.
* **AppImage:** `collect-licenses.sh` exited silently when a bundled library
  wasn't owned by any package (`set -e` + `pipefail` on `dpkg -S`). The lookup
  now can't fail; unowned files are listed as UNTRACED with a warning, and
  merged-/usr paths (`/usr/lib` vs `/lib`) are tried both ways.
* **Flatpak:** the GNOME SDK has no libclang, which the `pipewire` crate's
  bindgen needs at build time. Added the `org.freedesktop.Sdk.Extension.llvm20`
  build extension. It's build-time only and not in the finished Flatpak.

### D-22 · Second CI run (two more fixes)
With D-21 in, tests passed and **the AppImage built on GitHub for the first
time**. Two jobs still failed:
* **License check:** CI sets `CARGO_TERM_COLOR=always`, so `cargo tree` wrapped
  its "(*)" duplicate marker in color codes and the allow-list match missed
  every duplicated crate. The script now passes `--color never`. No license
  was actually wrong.
* **Flatpak:** the `gnome-50` CI image ships the GNOME 50 SDK preinstalled, and
  updating it inside the container failed with "Invalid cross-device link" (a
  Docker overlay filesystem limit), then crashed. The job now uses the
  `freedesktop-25.08` image, where flatpak-builder installs the GNOME 50 SDK
  fresh instead of updating it. (A `gnome-51` image exists too; staying on 50
  until there's a reason to move, since Rocky 10's GNOME is older still.)

### D-23 · The icon is Phosphor's, with "Pm"
**Decision (Dennis).** Use the traditional Phosphor logo, with "Pm" in the
screen instead of "P".
**How.** Taken from `data/phosphor.svg` in The-Cate-Tech/phosphor: same bezel,
tube, scanlines, sheen and amber power light, and the same five-layer stroke
glow for the letters. The P is drawn at 80% of Phosphor's stroke width and a
lowercase m at 68%, so both fit the tube and stay readable at 48 px. It stays
plain SVG (no filters, no patterns), like Phosphor's, so every desktop draws it
the same. It replaces the earlier CRT-microphone icon drawn for 0.1.0, which
was never released.

### D-23b · New icon: a microphone with "Mic" (replaces D-23's "Pm" CRT)
**Decision (Dennis, 2026-12-21).** Use a black microphone silhouette on the
Phosphor Modern dark tile, with light-grey accents on the grille mesh and the
joints (collar, yoke pivots, base), and "Mic" in phosphor green across the
middle. This matches the suite's newer icons (Photo, Network). It is still
plain SVG: the glow is drawn with layered strokes, not filters. The same files
in `data/icons/hicolor` serve the AppImage, the Flatpak and `make install`.

### D-23c · An RPM for Rocky/RHEL 10+ and Fedora (0.1.1)
**Decision (Dennis, 2026-12-23).** Every Phosphor app ships as an RPM in the
Phosphor dnf repository, so it installs and updates through GNOME Software.
`packaging/rpm/phosphor-mic.spec` (see D-38) builds offline from the vendored tarball. At
run time it needs only GTK 4, libadwaita and PipeWire, all in BaseOS/AppStream.
CRB is needed only to build (pipewire-devel, libadwaita-devel). The listing meets
the suite's store standards (phosphor-packages STANDARDS.md): summary "Clean up
your voice in real time", a real screenshot taken on Rocky 10.3 in GNOME 49 with a
live input (docs/screenshots/main.png), brand colours, and developer "Dennis
Godowsky (Cate-Tech)".

### D-24 · AppImage tested end to end
The AppImage that GitHub built (run 49164904383) was downloaded to the
workstation, then extracted and run in the development sandbox (Ubuntu 24.04,
PipeWire 1.0.5 + WirePlumber, test speech played into a virtual mic):
`--version`, `--process`, and headless mode with recording all worked; the
"Phosphor Mic" node linked to a recorder, the pop was cut 21 dB, output peaked
at −1.0 dBFS, "in use" showed, and raw + processed takes were saved. Inside the
AppImage: BUNDLED-LIBRARIES.txt traces every bundled library to a package (0
untraced), PipeWire is not bundled, and the release carries 77 source packages.
(A first try showed no audio; that was the sandbox's own WirePlumber and
session bus having stopped, not the AppImage. Restarted, the same file passed.)

### D-25 · Record, Pause, Stop and a Save menu in the header
**Request (Dennis):** stop and pause buttons at the top, and a save icon.
**Decisions (Dennis):** the save icon does both jobs, and Pause continues the
same take.
* **Transport** at the top left: Record, Pause, Stop as one linked group, plus a
  running time ("● REC 00:12", "PAUSED 00:12"). The time counts what was
  actually written, so it matches the file. Shortcuts Ctrl+R / Ctrl+P / Ctrl+.
* **Pause** keeps both files open and writes nothing while paused, like a tape
  deck: one take, with the pause simply missing. The virtual mic keeps working
  for your apps during a pause; only recording stops. (Rejected: muting the
  virtual mic too, because a recording control shouldn't silence a live call.)
* **Save** (top right) opens a menu: *Save Processed Take As…*, *Save Raw Take
  As…*, *Save Settings as Preset…*. Saving a take copies it, so the original
  pair stays in ~/Music/Phosphor Mic. Raw and processed are separate entries
  because the Flatpak's file portal grants access to exactly the one file you
  pick; writing a second file next to it would fail there.
* **Presets** are stored in settings.json, listed after the built-ins as
  "Name (yours)". Same name replaces; *Menu → Delete This Preset…* asks first.
  The dialog opens with the name field focused and Save greyed out until
  there's a name (found in testing: typing went nowhere at first).

### D-26 · The AppImage adds itself to the app menu (when asked; see D-29)
**Problem (Dennis):** after running the AppImage, there was no Phosphor Mic
in the dash. That's how AppImages work: a single file never registers itself
with the desktop.
**Decision.** When it runs as an AppImage (the `APPIMAGE` variable is set),
Phosphor Mic offers once, in a notice with an *Add* button, to add itself. That
writes a launcher and the icon into `~/.local/share` only: no root, nothing
system-wide. The launcher carries a marker line with the AppImage's path, so
the app only ever removes or rewrites a launcher it made itself, follows the
AppImage if it's moved (updated next time it's opened from the new place), and
*Menu → Remove from Applications Menu* cleanly undoes it. Native installs and
the Flatpak already integrate, so none of this appears for them.
**Rejected:** doing it silently on first run (changes the user's menu without
asking), and requiring AppImageLauncher/Gear Lever (an extra install for a
two-file job).

### D-27 · Making the icon show up for everyone
**Problem (Dennis):** the taskbar showed a generic icon, and it has to work
for other people, not just on his machine. Checking his `~/.local/share`
showed why: no Phosphor Mic launcher or icon had been installed. On KDE
Wayland (and GNOME) the taskbar finds an app's icon through the launcher whose
name matches the app's ID, so an AppImage with no launcher always gets the
generic icon. The *Add* offer was a notice that disappears when you click
elsewhere, so it was easy to miss.
**Changes.**
* **The offer is now a banner at the top** that stays while the AppImage isn't
  in the menu: "Not in your applications menu yet, so your taskbar shows a
  generic icon · Add to Menu". It goes away once added, and stops appearing if
  the user later removes the launcher on purpose (*Menu → Remove from
  Applications Menu*).
* **PNG icons at 32, 48, 64, 128, 256 and 512 px** ship next to the SVG, in
  every format (native install, Flatpak, AppImage, and what *Add* installs).
  Phosphor and Phosphor Burn do the same; some panels and docks only pick up
  raster icons.
* *Add* now refreshes the caches desktops read: GTK's icon cache,
  update-desktop-database, and KDE's `kbuildsycoca6`/`5`. Each is optional and
  skipped if missing.
* Every start rewrites an existing launcher made by Phosphor Mic, so updating
  the AppImage also updates the installed icons.
* The window also sets its icon name, which X11 sessions use directly.
**For the Flatpak and native installs** none of this is needed: both install
the launcher and icons at install time, so the icon appears for everyone who
installs it that way.

### D-28 · Three AppImage bugs found on Dennis's Rocky desktop
After D-27, the taskbar still showed a generic icon and nothing could be
launched except from a terminal. Running his exact AppImage file through its own
`AppRun` (earlier tests ran the program directly and missed all of this)
showed three bugs, all from linuxdeploy's GTK hook, which runs before our code:
1. **Wrong window name.** The hook starts the program as `AppRun.wrapped` and
   forces X11. Under X11 (XWayland on KDE) a window is matched to its launcher,
   and so its icon, by `WM_CLASS`, which was `AppRun.wrapped`. Even an
   installed launcher could never match. **Fix:** the program sets its name to
   the app ID before GTK starts, so `WM_CLASS` is
   `io.github.the_cate_tech.PhosphorMic`; the launcher also says
   `StartupWMClass=io.github.the_cate_tech.PhosphorMic`.
2. **Forced light theme.** The hook exports `GTK_THEME=Adwaita:light`, which
   overrides libadwaita: the AppImage never showed Phosphor Modern, and the
   "Add to Menu" banner's text was dark on dark, unreadable. That is most likely
   why the banner was never used. **Fix:** remove `GTK_THEME` before GTK starts
   when running as an AppImage.
3. **Broken icons once the theme is fixed.** The hook's image-loader list names
   loaders by bare file name, which resolve against the build machine's folders.
   Without the forced theme masking it, every symbolic icon became "missing
   image". **Fix:** at startup the app writes a copy of the list with absolute
   paths inside the AppImage (`$XDG_RUNTIME_DIR/phosphor-mic-loaders.cache`)
   and points GTK at it.
Each was confirmed by swapping the fixed program into Dennis's AppImage and
running it through its own `AppRun`: correct `WM_CLASS`, dark Phosphor Modern
look, icons drawn, readable banner, and *Add to Menu* wrote the launcher (with
`StartupWMClass`) and all seven icon files.
**Lesson:** test the AppImage through `AppRun`, never just the binary inside it.

### D-29 · The AppImage adds itself to the menu on first run
**Reverses D-26's "ask first" (Dennis).** Even with the banner fixed (D-28),
Dennis's launcher was only installed when he ran the same steps by hand. People
who download an AppImage expect it to appear in their app drawer, and anyone
who misses one banner is left launching it from a terminal.
**Now:** the first time it runs as an AppImage, Phosphor Mic installs its
launcher and icons into `~/.local/share` and says so in a notice with an
**Undo** button. *Menu → Remove from Applications Menu* also undoes it, and
after either, it never adds itself again unless the user picks *Add to
Applications Menu*. Every later run refreshes the launcher and icons, so moving
or updating the AppImage keeps the menu entry working. The banner remains only
as a fallback when writing to `~/.local/share` fails.
Still home-folder only: no root, nothing system-wide, and only files carrying
Phosphor Mic's own marker line are ever rewritten or removed.

### D-30 · AI noise removal is in; AI echo removal is not, and why
**Request (Dennis):** bake in an AI echo-removal tool, GPU or hardware
accelerated, for real-time removal of echo and background noise.
**What was built:** a **Background noise** slider running **DeepFilterNet3**
(Hendrik Schröter, MIT/Apache-2.0) through the `deep-filter-rt` crate and the
tract engine: pure Rust, model compiled in (8.6 MB), nothing downloaded, no
audio leaves the machine. It runs first in the chain. The slider sets how far
the model may turn noise down (6 to 40 dB, no limit at 100%); 0 switches it off.
**Measured** (synthetic speech, 15 dB SNR hiss, heavy synthetic room):
| | Noise in the pauses | Speech-to-echo-tail ratio |
|---|---|---|
| DeepFilterNet3 | **24 dB quieter** | 6.1 → 8.3 dB |
| DPDFNet-2 / -8 (Ceva, Apache-2.0) | not measured | 6.1 → 8.0 / 7.5 dB |
| Classical late-reverb spectral subtraction (prototype) | n/a | 6.1 → 8-10 dB, but damaged clean speech (13-15 dB SI-SDR) |
**Echo:** both open real-time models are noise removers; neither removes
reverb to any useful degree, and the classical method costs more voice quality
than it gains. NVIDIA's own real-time models that do this are licensed
non-commercial, which can't ship in a GPL app. So "Room echo" stays the honest
expander (D-09), and the slider texts say what each does. Revisit when an open
real-time dereverb model exists.
**GPU: no.** The model takes about 1.2 ms per 10 ms of audio on a slow 2-core
cloud VM (upstream quotes ~2.5% of a desktop core). A GPU can't beat that for
live audio: copying 10 ms frames to the card and back costs more than the
math, and bundling a GPU runtime (ONNX Runtime + CUDA) would add hundreds of MB
and work on NVIDIA only. The "hardware acceleration" that applies is the CPU's
vector instructions (AVX2/FMA), which tract uses.
**Costs, stated in the UI:** 40 ms of delay while on (10 ms framing + the
model's 30 ms look-ahead); binary grows from 1 MB to 34 MB; Rust 1.96+ to build.
**Details.** The unprocessed signal is delayed by the same 40 ms, so the A/B
switch and `raw.wav` stay lined up with the processed sound. Denormals are
flushed around the model. If the model fails to load, the slider is disabled
and everything else works. File mode applies it to 48 kHz files only (the model's rate).
Presets start it at 50% (shotgun 70%, Clean 0%).

### D-31 · "Hear yourself", and Processing moved next to it
Tuning by ear needs ears on the result. A **Listen** group sits right under
the meters with **Hear yourself** (plays the processed sound to the default
output; made and removed on demand, never left on at start) and the
**Processing** A/B switch, which used to be at the very bottom of the window.
The text says headphones, because speakers would feed back into the mic (the
limiter caps the level, but it would still howl).

### D-32 · Bugs and rough edges found in the review
* **Takes could overwrite each other:** two recordings started within the same
  second got the same file name. Names now get " (2)", " (3)"...
* **Broken status icon on some desktops:** the coach's "all good" icon
  (`emblem-ok-symbolic`) doesn't exist in several icon themes and drew as a
  broken image. It's now a colored dot, independent of the theme.
* **Mic meter showed processed audio once noise removal ran:** the engine now
  measures the mic and clipping before anything touches the signal.
* **Hear-yourself switch could lie:** if the stream fails to start, the switch
  flips back within a second.
* New coach tip: steady noise in the pauses while Background noise is off
  suggests turning it up.
* The release workflow now publishes the AppImage even if the Flatpak job fails.
* New license expressions from the model's dependencies (Zlib, CC0-1.0, and
  three "X OR MIT OR Apache" spellings) were reviewed and added to the
  allow-list; THIRD-PARTY.md now has a section for the model itself.

### D-33 · Staying connected to PipeWire
PipeWire restarts more often than one would think: every update of its package,
`systemctl --user restart pipewire`, a crash. The engine used to end with the
connection. Now one thread outlives it: it holds the AI model, the DSP state,
the chosen mic and the *Hear yourself* switch, and makes a new connection every
second until one works. The window shows a banner meanwhile instead of a
one-time message, because it's a state, not an event.

### D-34 · Recordings are valid at every moment
WAV headers hold the length, and the library writes it at the end. Anything
that ends the program before that (Ctrl+C, logout, crash, power cut) left a file
players see as empty. The header is now rewritten every 2 s, which costs one
small write, so at most 2 s are lost in the worst case. SIGINT, SIGTERM and
SIGHUP close the app like its X does. *Rejected:* recording to FLAC or Opus
(another library, and `raw` should stay raw).
New dependency: `glib-unix` (MIT, same authors as gtk-rs) for the signals; it
replaces hand-written unsafe code.

### D-35 · A reserve between capture and output
Both streams run in the same PipeWire cycle but in no fixed order, so a reader
starting with nothing in reserve drops out as soon as the order flips. The
output now waits for one spare buffer (at least 5 ms, since one step of the AI
model can take longer than a very small buffer). **Cost:** about 5 ms more delay.
Worth it for a voice: a click is audible, 5 ms isn't.

### D-36 · The mouse wheel never changes a slider
GTK sliders react to the wheel. In a window that scrolls, that silently changes
settings, and here a changed setting means your voice sounds different on a
call. The slider's scroll controller is removed; drag, click and arrow keys work.

### D-37 · Tips only about what's happening
"Quiet signal" was triggered by silence, so it nagged anyone who stopped to
think. It now counts only moments that stand out from the room's own level.
Readings that fell between two audio buffers no longer count as silence.

### D-38 · RPM first, and what it requires
Rocky/RHEL 10+ is the main target, so the RPM is the reference package and is
built with Rocky's own Rust. It requires only BaseOS and AppStream packages.
`libglvnd-gles` is required on purpose: GTK aborts at start without
`libGLESv2.so.2` but doesn't declare it, and a lean install may not have it
(found in a clean Rocky 10.3 container). Debian's package requires `libgles2`
for the same reason. The store listing follows STANDARDS.md in phosphor-packages.

### D-40 · Flatpak: never record into a folder that vanishes (after 0.1.1)
The sandbox maps `~/Music/Phosphor Mic` only if the desktop has a Music folder
set up (`user-dirs.dirs`). Without one the path looks normal inside but is
thrown away on exit, takes included. If the folder isn't there, recordings go
to the app's own data folder, `~/.var/app/<app id>/data/Recordings`.

### D-41 · Echo inside words: a late-reverberation suppressor (0.2.0)
**Problem.** "Room echo" was a downward expander: it could only act in the
pauses. Measured on the room bench (tests/room_bench.py: three simulated rooms,
two distances, three voices) it changed the intelligibility score (eSTOI) by
-0.002 at 65% and -0.018 at 100% (measured in the 0.2.0 code with the new
stage switched off and the old strengths put back). It was close to useless for the thing people
without a treated room need most.

**Decision.** A new stage, `src/dereverb.rs`, before the rest of the chain. In
each of 257 frequency bands it takes the level of 64 ms ago, faded by the
room's decay time, as the echo still in the air, and turns the band down by the
share of the present sound that explains (Lebart, Boucher and Denbigh, 2001),
never by more than 14 dB. Rising is instant, so word starts aren't dulled.
512-sample frames, 128 apart: 11 ms of delay, a fraction of a percent of one core.

**Measured** (final build, change against Room echo at 0, average of 18 cases):

| Slider | eSTOI | SI-SDR | Pauses between words | Cost on a voice with no room |
|---|---|---|---|---|
| 45% | +0.026 | +0.6 dB | 2.1 dB quieter | eSTOI 0.992 of 1 |
| 65% | +0.032 | +0.8 dB | 3.1 dB quieter | 0.985 |
| 100% | +0.033 | +1.0 dB | 4.7 dB quieter | 0.967 |

It helps most where things are worst: empty room at 60 cm, 0.63 to 0.70 at
100%; bedroom at 25 cm, no change. A decay time guessed 40% short or 50% long
still gave +0.031, so the measurement doesn't have to be exact.

**What it can't do.** First reflections (a desk, a near wall) arrive inside the
64 ms and are left alone. And distance wins: in the simulated office, 25 cm
instead of 60 cm is worth +0.13, about three times the slider.

**Rejected.**
* *Weighted prediction error (WPE)*, the usual linear method: +0.016 offline
  with one microphone, and worse than nothing when run frame by frame (and
  numerically unstable). It's built for several microphones.
* *Longer frames* (1024/256): +0.004 for twice the delay.
* *Stronger subtraction or a lower floor*: quieter pauses, lower scores.
* *An AI model*: still none that is open, permissively licensed and real-time
  (D-30); DeepFilterNet, which we ship for noise, takes about 2 dB off reverb.

The expander stays, at about half its old strength (threshold 16 instead of
10 dB under the voice, ratio 2.5 instead of 4, at most 12 dB): combined with
the new stage that scored +0.033 at 100% where the old strength scored +0.008.

New direct dependency: `realfft` (MIT OR Apache-2.0). It was already compiled
in through deep-filter-rt, so nothing new is linked.

### D-42 · "Tune to my room" (0.2.0)
People without an audio background can't be expected to know what "room echo
40%" should be. So the app measures instead of asking: three recordings from
the microphone, before any processing (`src/tune.rs`).

* **Quiet, 3 s:** the room's noise level, and whether it's mostly rumble.
* **A sentence, 11 s:** voice level and clipping, how far S sounds stand out,
  how much loud and quiet moments differ, pops (the pop detector is run over
  it), and how far the level falls right after a word ends.
* **One clap:** how long the room rings (Schroeder's backward integration,
  fitted from 5 to 25 dB down). Within 10% in the simulated rooms when the
  background is quiet.

If the clap is skipped, or the room's own noise is within 35 dB of the clap,
the decay time is worked out from the falls after words instead. That was
within 25% in the two livelier rooms, but read the bedroom as 0.5 s instead of
0.35: it can't see below roughly 0.45 s, because a voice has a fade of its
own. How far the level falls after words covers that case. (With a loud fan, a clap measured an empty room as 0.4 s instead of 0.9:
the noise hides the end of the decay. Hence the 35 dB rule.)

The result page says what was found and what was set, and saves its strongest
words for what software can't do: clipping, a far microphone, a bare room.
The sentence was written for this app; it has hard P, B and S sounds on purpose.

**Privacy.** The three recordings live in memory for the half minute and are
dropped. One number is kept in the settings file: the room's decay time. It
belongs to the room, not to a preset, so choosing another preset keeps it.

**Rejected.** A sweep tone through the speakers (the standard way to measure
a room): it measures the speakers' position, not the mouth's, and many people
here are on headphones. Measuring continuously in the background: surprising,
and a wizard run once is easier to trust.

### D-43 · Check for Updates asks the system's package service (0.2.1)
When running from the RPM, the menu's Check for Updates says whether a newer
package is waiting and opens the software app to install it. The app itself
never installs anything, never accepts a signing key and needs no password.
Hidden in the AppImage, the Flatpak and source builds, which update by other
means. (0.2.0 shipped with dnf alone, and with the "couldn't check" answer
described below.) It never asks GitHub, which can be ahead of the repository.

**Who it asks.** PackageKit first (`pkcon -p get-updates`), then plain dnf
(`dnf check-update`, all enabled repositories) where PackageKit isn't running.

* PackageKit is the system service behind GNOME Software on RHEL and Rocky
  10 and behind KDE Discover. It uses dnf's own library, the same repository
  files and the same keys, so its answer is the one the software manager will
  show. It works for whichever repository the package came from: the Phosphor
  repository today, a distribution's own later.
* Known gap: on Fedora Workstation 44 and later, GNOME Software talks to dnf5
  directly and no longer goes through PackageKit, so `pkcon` may be missing or
  stale there and the dnf step answers. Asking the dnf5 daemon as a further
  step isn't written. Nothing was tested on Fedora.
* This is the suite's rule. The evidence, the options turned down and the
  list of software managers are in SOFTWARE-MANAGERS.md in
  The-Cate-Tech/phosphor-packages.
* Why not dnf alone, as the suite standard said until now: found on
  2026-12-30 on Rocky 10.3, with 0.1.1 installed and a signed test repository
  holding 0.2.0. Run by an ordinary account, `dnf -q --assumeno check-update`
  exited with 0 and showed no update. Each account has its own dnf cache, the
  repository's key isn't in it, `--assumeno` declines to add it, and dnf skips
  the repository and still reports success. The live Phosphor repository
  behaved the same. `pkcon get-updates`, same account, same repository:
  "phosphor-mic-0.2.0-1.el10.x86_64 (phosphor)".
* Rejected: letting dnf accept the key (`-y`). An app must not accept a
  signing key for the person, and it would still be tied to one repository's
  name.
* When only dnf is there and it skipped a repository, the app says it
  couldn't check, never "newest".

**What it costs.** PackageKit answers from its cache, so the answer is as
fresh as the last refresh (the `phosphor-repo` package refreshes hourly; the
software apps refresh on their own timers). The app doesn't force a refresh:
that can ask for a password on a locked-down PC, and an app that only looks
must not do that.

**Opening the software app.** Discover (`plasma-discover --mode update`) on
KDE, GNOME Software (`gnome-software --mode=updates`) elsewhere, whichever is
installed; with neither, the `sudo dnf upgrade` line.

### D-39 · Name, version and author in the window
A small line at the bottom, outside the scrolling part, so it's always there
and never in the way: "Phosphor Mic 0.1.1 · By Dennis Godowsky, a.k.a.
Cate-Tech". The version comes from Cargo.toml and can't go stale.

---

## Not yet verified (0.1.0)

* The AppImage on Rocky 10 itself (built and run on Ubuntu 24.04 so far; D-24).
* The Flatpak running: it builds on GitHub (D-22) but hasn't been installed.
* Phosphor Modern on libadwaita 1.6+ (Rocky 10 ships 1.6.6).
* Real voices and rooms: all DSP tests use synthetic audio, and the noise and
  echo numbers in D-30 come from a synthesized voice in a synthetic room.
* Hear yourself on real headphones (tested into a virtual output device).
* The noise model's CPU use on a desktop CPU (measured only on a 2-core cloud VM).
* The menu launcher on KDE Plasma and GNOME themselves (the file it writes
  passes desktop-file-validate; tested under a bare X server).
* Save As through the Flatpak's file portal (tested with GTK's own dialog).

## What was verified (0.1.0)

* 13 unit tests (DSP and coach); `cargo clippy -D warnings`; `cargo fmt`.
* End-to-end against a real PipeWire 1.0.5 + WirePlumber: test speech played into
  a virtual mic, captured from "Phosphor Mic": pops caught, output peaks at
  −1.0 dBFS, "in use" flips correctly, raw+processed recording finalizes cleanly.
* The GUI rendered under Xvfb in both looks.
* Driven by keyboard under Xvfb: record 2.5 s, pause 2 s, resume 1.5 s, stop
  gave a 4.1 s take (pause left out); Save Processed Take As wrote a byte-for-
  byte copy; a preset saved, appeared as "(yours)" and was selected; *Add*
  wrote a launcher and icon that pass desktop-file-validate.
* Desktop file and AppStream metainfo pass their validators; all shell scripts
  pass shellcheck; license collection tested on real Ubuntu library packages.
