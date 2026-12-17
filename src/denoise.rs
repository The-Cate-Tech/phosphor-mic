// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! AI background-noise removal: DeepFilterNet3 (Hendrik Schröter, MIT/Apache)
//! run by the `deep-filter-rt` crate with the tract inference engine. Pure
//! Rust on the CPU, model embedded, nothing downloaded, nothing sent anywhere.
//!
//! The model works on 10 ms frames at 48 kHz and looks 30 ms ahead, so while
//! it is on, everything comes out `latency()` samples (40 ms) late. The raw
//! signal is delayed by the same amount, so A/B switching and the raw
//! recording stay lined up with the processed sound.
//!
//! It removes steady and sudden background noise very well. It is NOT a
//! de-reverb: measured on test speech it takes ~24 dB off noise but only ~2 dB
//! off a room's echo (DECISIONS.md D-30).

use deep_filter_rt::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::Array2;

pub const RATE: u32 = 48_000;

pub struct Denoiser {
    df: DfTract,
    hop: usize,
    fill: usize,
    inb: Array2<f32>,
    outb: Array2<f32>,
    /// Raw input delayed by the model's own delay, for the frame being filled.
    dry_next: Vec<f32>,
    /// The same, for the frame being played out (lines up with `outb`).
    dry_out: Vec<f32>,
    ring: Vec<f32>,
    ring_pos: usize,
    amount: f32,
    failed: bool,
}

impl Denoiser {
    /// Loads the embedded model. Takes a moment; do it off the audio thread.
    pub fn new() -> Result<Denoiser, String> {
        let rp = RuntimeParams::default_with_ch(1);
        let df = DfTract::new(DfParams::default(), &rp).map_err(|e| e.to_string())?;
        if df.sr != RATE as usize {
            return Err(format!("model wants {} Hz", df.sr));
        }
        let hop = df.hop_size;
        let delay = df.delay().max(1);
        Ok(Denoiser {
            hop,
            fill: 0,
            inb: Array2::zeros((1, hop)),
            outb: Array2::zeros((1, hop)),
            dry_next: vec![0.0; hop],
            dry_out: vec![0.0; hop],
            ring: vec![0.0; delay],
            ring_pos: 0,
            amount: -1.0,
            failed: false,
            df,
        })
    }

    /// Delay added while running, in samples.
    pub fn latency(&self) -> usize {
        self.hop + self.ring.len()
    }

    /// Forget buffered audio (call when switching the remover on).
    pub fn reset(&mut self) {
        self.fill = 0;
        self.inb.fill(0.0);
        self.outb.fill(0.0);
        self.dry_next.fill(0.0);
        self.dry_out.fill(0.0);
        self.ring.fill(0.0);
    }

    /// How hard to push the model for a 0..1 slider: the most it may turn
    /// noise down, in dB. Full scale lifts the limit entirely.
    fn atten_limit_db(amount: f32) -> f32 {
        if amount >= 0.995 {
            100.0
        } else {
            6.0 + 34.0 * amount.clamp(0.0, 1.0)
        }
    }

    /// Clean `buf` in place. `dry` receives the unprocessed signal with the
    /// same delay. With `bypass`, `buf` gets that delayed dry signal too.
    /// Returns the largest noise reduction seen in this block, in dB.
    pub fn process(&mut self, buf: &mut [f32], dry: &mut [f32], amount: f32, bypass: bool) -> f32 {
        if (amount - self.amount).abs() > 0.004 {
            self.amount = amount;
            self.df.set_atten_lim(Self::atten_limit_db(amount));
        }
        let mut reduction = 0.0f32;
        for (s, d) in buf.iter_mut().zip(dry.iter_mut()) {
            let x = if s.is_finite() { *s } else { 0.0 };
            self.inb[[0, self.fill]] = x;
            self.dry_next[self.fill] = self.ring[self.ring_pos];
            self.ring[self.ring_pos] = x;
            self.ring_pos = (self.ring_pos + 1) % self.ring.len();

            let dry_s = self.dry_out[self.fill];
            *d = dry_s;
            *s = if bypass || self.failed {
                dry_s
            } else {
                self.outb[[0, self.fill]]
            };

            self.fill += 1;
            if self.fill == self.hop {
                self.fill = 0;
                std::mem::swap(&mut self.dry_out, &mut self.dry_next);
                if !self.failed {
                    let (inb, outb, df) = (&self.inb, &mut self.outb, &mut self.df);
                    // Flush denormals: without it, near-silence can make the
                    // model's math dozens of times slower.
                    // SAFETY: this only sets the CPU's flush-to-zero flags for
                    // the duration of the call and restores them after. It is
                    // what every real-time audio host does around DSP code,
                    // and the upstream model is tested this way; tiny values
                    // rounding to zero doesn't change audible results.
                    let r = unsafe {
                        no_denormals::no_denormals(|| df.process(inb.view(), outb.view_mut()))
                    };
                    if r.is_err() {
                        self.failed = true;
                    } else {
                        let e_in: f32 = self.dry_out.iter().map(|v| v * v).sum();
                        let e_out: f32 = self.outb.iter().map(|v| v * v).sum();
                        if e_in > 1e-9 {
                            let db = 10.0 * (e_in / e_out.max(1e-12)).log10();
                            reduction = reduction.max(db.clamp(0.0, 60.0));
                        }
                    }
                }
            }
        }
        reduction
    }

    /// True if the model stopped working; the signal passes through dry.
    pub fn failed(&self) -> bool {
        self.failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, amp: f32, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                amp * ((s as f32 / u32::MAX as f32) * 2.0 - 1.0)
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn removes_steady_noise_and_keeps_dry_aligned() {
        let mut d = Denoiser::new().expect("model loads");
        assert_eq!(d.latency(), 1920, "40 ms at 48 kHz");
        let x = noise(48_000 * 2, 0.05, 9);
        let mut buf = x.clone();
        let mut dry = vec![0.0; x.len()];
        // Odd block size on purpose: PipeWire blocks aren't multiples of 480.
        let mut worst = 0.0f32;
        for (b, dr) in buf.chunks_mut(256).zip(dry.chunks_mut(256)) {
            worst = worst.max(d.process(b, dr, 1.0, false));
        }
        assert!(!d.failed());
        // Dry copy is the input, exactly `latency` samples late.
        let lat = d.latency();
        for i in (lat..x.len()).step_by(997) {
            assert_eq!(dry[i], x[i - lat]);
        }
        // After it settles, hiss is cut by a lot.
        let cut = 20.0 * (rms(&buf[48_000..]) / rms(&x[48_000..])).log10();
        assert!(cut < -15.0, "noise only cut {cut:.1} dB");
        assert!(worst > 10.0);
    }

    #[test]
    fn bypass_returns_the_delayed_dry_signal() {
        let mut d = Denoiser::new().expect("model loads");
        let x = noise(9600, 0.1, 5);
        let mut buf = x.clone();
        let mut dry = vec![0.0; x.len()];
        d.process(&mut buf, &mut dry, 0.5, true);
        assert_eq!(buf, dry);
        assert_eq!(buf[d.latency() + 100], x[100]);
    }
}
