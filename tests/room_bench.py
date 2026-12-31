#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Dennis Walter Godowsky
"""How much does the Room echo slider help? Measured, not guessed.

    python3 tests/room_bench.py /path/to/phosphor-mic [slider ...]     (slider 0..1, default 0.65 1.0)

Puts three voices in three simulated rooms at two distances from the
microphone (18 cases), runs each through `phosphor-mic --process` with Room echo
at 0 and at the given setting (everything else off), and compares both with
what a listener should get: the voice with only its first 50 ms of reflections.

  eSTOI   0..1, how intelligible the result is next to that reference
  SI-SDR  dB, how close the waveform is to it
  gap     dB, how far the level falls in the pauses between words

The rooms are simulated (image-source method), so this shows that the method
works and how much; it doesn't replace listening in a real room.

Needs: numpy scipy soundfile pyroomacoustics pystoi, and espeak-ng for two of
the voices. The third voice is a real recording fetched from the DeepFilterNet
repository's test assets (MIT/Apache-2.0); it is not stored in this repository.
"""
import json, os, subprocess, sys, tempfile, urllib.request
import numpy as np, soundfile as sf, pyroomacoustics as pra
from pystoi import stoi
from scipy.signal import fftconvolve, resample_poly

FS = 48000
BIN = sys.argv[1]
SLIDERS = [float(v) for v in sys.argv[2:]] or [0.65, 1.0]
CACHE = os.path.join(tempfile.gettempdir(), "phosphor-mic-bench")
REAL = "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/main/assets/clean_freesound_33711.wav"
TEXT = ("Peter packed a bag of bright blue paper plates. She sells six sea shells, and the big dog "
        "barked at the back door. Today we are testing how a small room changes the sound of a voice.")
ROOMS = {"bedroom": ((3.4, 4.0, 2.5), 0.35), "office": ((4.2, 5.0, 2.7), 0.6), "empty room": ((5.0, 6.2, 2.8), 0.9)}


def voices():
    os.makedirs(CACHE, exist_ok=True)
    out = {}
    real = os.path.join(CACHE, "real.wav")
    if not os.path.exists(real):
        urllib.request.urlretrieve(REAL, real)
    x = sf.read(real)[0]
    out["real"] = x / np.abs(x).max() * 0.5
    for name, voice in (("synthetic 1", "en-us"), ("synthetic 2", "en+f3")):
        f = os.path.join(CACHE, name.replace(" ", "") + ".wav")
        if not os.path.exists(f):
            subprocess.run(["espeak-ng", "-v", voice, "-s", "150", "-w", f + ".t", TEXT], check=True)
            y, fs = sf.read(f + ".t")
            y = resample_poly(y, FS, fs)
            sf.write(f, y / np.abs(y).max() * 0.5, FS)
        out[name] = sf.read(f)[0]
    return out


def impulse_response(room, dist):
    dim, t60 = ROOMS[room]
    absorption, order = pra.inverse_sabine(t60, dim)
    r = pra.ShoeBox(dim, fs=FS, materials=pra.Material(absorption), max_order=min(order, 40))
    src = np.array([1.3, 1.7, 1.4])
    r.add_source(src)
    r.add_microphone(src + np.array([dist, 0.05, -0.1]))
    r.compute_rir()
    h = r.rir[0][0]
    return h / np.abs(h).max()


def process(x, t60, slider):
    d = tempfile.mkdtemp()
    os.makedirs(d + "/.config/phosphor-mic")
    p = dict(input_gain_db=0, rumble_hz=40, noise=0, pops=0, room=slider, harsh_s=0, leveler=0, output_gain_db=0, bypass=False)
    json.dump({"params": p, "room_secs": t60}, open(d + "/.config/phosphor-mic/settings.json", "w"))
    sf.write(d + "/in.wav", x.astype("float32"), FS, subtype="FLOAT")
    env = dict(os.environ, HOME=d)
    env.pop("XDG_CONFIG_HOME", None)
    subprocess.run([BIN, "--process", d + "/in.wav", d + "/out.wav"], env=env, check=True, capture_output=True)
    return sf.read(d + "/out.wav")[0][: len(x)]


def si_sdr(ref, est):
    n = min(len(ref), len(est))
    ref, est = ref[:n], est[:n]
    a = np.dot(est, ref) / np.dot(ref, ref)
    return 10 * np.log10(a * a * np.dot(ref, ref) / (np.dot(est - a * ref, est - a * ref) + 1e-12))


def gap(dry, x):
    fr = 480
    n = min(len(dry), len(x)) // fr
    db = lambda v: 10 * np.log10((v**2).mean() + 1e-12)
    lev = np.array([db(dry[i * fr:(i + 1) * fr]) for i in range(n)])
    lev -= lev.max()
    quiet, loud = lev < -45, lev > -20
    tail = np.array([quiet[i] and loud[max(0, i - 30):i].any() for i in range(n)])
    X = x[: n * fr].reshape(n, fr)
    return db(X[loud].ravel()) - db(X[tail].ravel())


def score(dry, target, x):
    n = min(len(target), len(x))
    return np.array([stoi(target[:n], x[:n], FS, extended=True), si_sdr(target, x), gap(dry, x)])


def main():
    vs = voices()
    for slider in SLIDERS:
        print(f"\nRoom echo at {slider:.0%}, change against Room echo at 0   (eSTOI, SI-SDR dB, gap dB)")
        total = []
        for room, (_, t60) in ROOMS.items():
            for dist in (0.25, 0.6):
                h = impulse_response(room, dist)
                pk = int(np.argmax(np.abs(h)))
                rows = []
                for dry in vs.values():
                    wet = fftconvolve(dry, h)[pk:pk + len(dry)]
                    target = fftconvolve(dry, h[: pk + int(0.05 * FS)])[pk:pk + len(dry)]
                    wet = wet + np.random.default_rng(1).standard_normal(len(wet)) * 1e-3
                    g = 0.125 / np.sqrt((wet**2).mean())
                    a = score(dry, target * g, process(wet * g, t60, 0.0))
                    b = score(dry, target * g, process(wet * g, t60, slider))
                    rows.append(np.concatenate([a, b - a]))
                m = np.mean(rows, 0)
                total += rows
                print(f"  {room:10s} {dist * 100:3.0f} cm   eSTOI {m[0]:.2f} {m[3]:+.3f}   SI-SDR {m[1]:5.1f} {m[4]:+.1f}   gap {m[2]:5.1f} {m[5]:+.1f}")
        m = np.mean(total, 0)
        print(f"  {'all 18':17s}   eSTOI {m[0]:.2f} {m[3]:+.3f}   SI-SDR {m[1]:5.1f} {m[4]:+.1f}   gap {m[2]:5.1f} {m[5]:+.1f}")
        kept = [stoi(a, b, FS, extended=True) for a, b in ((process(v * 0.5, 0.5, 0.0), process(v * 0.5, 0.5, slider)) for v in vs.values())]
        print(f"  A voice with no room at all keeps eSTOI {np.mean(kept):.3f} of 1 (what the slider costs when there's nothing to fix)")


if __name__ == "__main__":
    main()
