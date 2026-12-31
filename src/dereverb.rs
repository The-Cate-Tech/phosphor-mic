// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Room echo *inside* words.
//!
//! In a room, what the microphone hears now is the voice plus a fading copy
//! of everything said in the last half second. This stage estimates that
//! fading copy and turns it down: for every frequency, the level of 64 ms ago,
//! faded by how fast the room dies away, is taken as "echo", and whatever part
//! of the present sound it explains is reduced. (Lebart, Boucher and Denbigh's
//! late-reverberation model from 2001, with a gain floor so it can't gate.)
//!
//! It needs to know how long the room rings (`t60`, seconds for the echo to
//! fall by 60 dB); "Tune to my room" measures that. It can't remove the first
//! reflections off a desk or a wall, and it is no substitute for getting
//! closer to the microphone. See docs/DECISIONS.md D-41 for the measurements.

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

const N: usize = 512;
const H: usize = 128;
const BINS: usize = N / 2 + 1;
/// Delay this stage adds, in samples (10.7 ms at 48 kHz).
pub const LATENCY: usize = N;

/// Sound older than this counts as echo, not as the voice itself.
const DELAY_S: f32 = 0.064;
/// How quickly the level estimate follows the sound.
const PSD_S: f32 = 0.040;
/// How quickly the reduction lets go downward (rising is instant, so the
/// start of a word is never dulled).
const REL_S: f32 = 0.030;
/// Over-subtraction: the estimate is an average, the echo fluctuates.
const BETA: f32 = 1.5;
/// Most it will ever turn a frequency down, at full amount.
const FLOOR_DB: f32 = -14.0;

pub struct Dereverb {
    fs: f32,
    fft: Arc<dyn RealToComplex<f32>>,
    ifft: Arc<dyn ComplexToReal<f32>>,
    scratch_f: Vec<Complex32>,
    scratch_i: Vec<Complex32>,
    win: Vec<f32>,
    inbuf: Vec<f32>,
    frame: Vec<f32>,
    spec: Vec<Complex32>,
    ola: Vec<f32>,
    out: Vec<f32>,
    fill: usize,
    psd: Vec<f32>,
    /// `delay` past level estimates per frequency, oldest at `hist_pos`.
    hist: Vec<f32>,
    hist_pos: usize,
    delay: usize,
    kappa: Vec<f32>,
    gain: Vec<f32>,
    tmp: Vec<f32>,
    side: Vec<f32>,
    side_pos: usize,
    t60: f32,
    a_psd: f32,
    rel: f32,
}

impl Dereverb {
    pub fn new(fs: f32) -> Dereverb {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(N);
        let ifft = planner.plan_fft_inverse(N);
        let frame_rate = fs / H as f32;
        let delay = (DELAY_S * frame_rate).round().max(1.0) as usize;
        let mut d = Dereverb {
            fs,
            scratch_f: fft.make_scratch_vec(),
            scratch_i: ifft.make_scratch_vec(),
            spec: fft.make_output_vec(),
            fft,
            ifft,
            // Square-root Hann, used going in and coming out: four of them
            // overlapped add up to a constant.
            win: (0..N)
                .map(|n| {
                    (0.5 - 0.5 * (2.0 * std::f32::consts::PI * n as f32 / N as f32).cos()).sqrt()
                })
                .collect(),
            inbuf: vec![0.0; N],
            frame: vec![0.0; N],
            ola: vec![0.0; N],
            out: vec![0.0; H],
            fill: 0,
            psd: vec![0.0; BINS],
            hist: vec![0.0; delay * BINS],
            hist_pos: 0,
            delay,
            kappa: vec![0.0; BINS],
            gain: vec![1.0; BINS],
            tmp: vec![1.0; BINS],
            side: vec![0.0; LATENCY],
            side_pos: 0,
            t60: 0.0,
            a_psd: (-1.0 / (frame_rate * PSD_S)).exp(),
            rel: (-1.0 / (frame_rate * REL_S)).exp(),
        };
        d.set_t60(0.5);
        d
    }

    /// Forget everything heard so far (used when the stage is switched in).
    pub fn reset(&mut self) {
        for v in [
            &mut self.inbuf,
            &mut self.ola,
            &mut self.out,
            &mut self.psd,
            &mut self.hist,
            &mut self.side,
        ] {
            v.fill(0.0);
        }
        self.gain.fill(1.0);
        self.fill = 0;
    }

    fn set_t60(&mut self, t60: f32) {
        let t60 = t60.clamp(0.1, 2.0);
        if (t60 - self.t60).abs() < 0.005 {
            return;
        }
        self.t60 = t60;
        let dt = self.delay as f32 * H as f32 / self.fs;
        for (k, kappa) in self.kappa.iter_mut().enumerate() {
            let f = k as f32 * self.fs / N as f32;
            // Rooms ring longer in the bass and shorter in the treble.
            let t = t60
                * if f > 4000.0 {
                    0.75
                } else if f < 250.0 {
                    1.2
                } else {
                    1.0
                };
            // Energy falls by 60 dB in t seconds: exp(-13.8 * dt / t).
            *kappa = (-2.0 * (3.0 * std::f32::consts::LN_10 / t) * dt).exp();
        }
    }

    /// Reduce room echo in `buf`, in place. `side` is delayed by the same
    /// [`LATENCY`], so an untouched copy stays lined up. With `bypass`, `buf`
    /// gets that delayed copy. `amount` is 0..=1.
    /// Returns the largest reduction in this block, in dB.
    pub fn process(
        &mut self,
        buf: &mut [f32],
        side: &mut [f32],
        amount: f32,
        t60: f32,
        bypass: bool,
    ) -> f32 {
        self.set_t60(t60);
        let amount = amount.clamp(0.0, 1.0);
        let mut reduction = 0.0f32;
        for (s, d) in buf.iter_mut().zip(side.iter_mut()) {
            let x = if s.is_finite() { *s } else { 0.0 };
            self.inbuf[N - H + self.fill] = x;
            std::mem::swap(d, &mut self.side[self.side_pos]);
            self.side_pos = (self.side_pos + 1) % LATENCY;
            *s = if bypass { *d } else { self.out[self.fill] };
            self.fill += 1;
            if self.fill == H {
                self.fill = 0;
                reduction = reduction.max(self.frame(amount));
            }
        }
        reduction
    }

    // Several arrays are walked in step; indexing reads better than zipping six.
    #[allow(clippy::needless_range_loop)]
    fn frame(&mut self, amount: f32) -> f32 {
        for ((f, x), w) in self.frame.iter_mut().zip(&self.inbuf).zip(&self.win) {
            *f = x * w;
        }
        self.inbuf.copy_within(H.., 0);
        // Can't fail: the buffers have the sizes the plan asked for.
        let _ = self
            .fft
            .process_with_scratch(&mut self.frame, &mut self.spec, &mut self.scratch_f);

        let gmin2 = 10f32.powf(FLOOR_DB * amount / 10.0);
        let over = BETA * amount;
        let old = &mut self.hist[self.hist_pos * BINS..(self.hist_pos + 1) * BINS];
        let (mut e_in, mut e_out) = (0.0f32, 0.0f32);
        for k in 0..BINS {
            // The tiny constant keeps silence from turning into denormals.
            let p = self.spec[k].norm_sqr() + 1e-18;
            let late = self.kappa[k] * old[k];
            self.psd[k] = self.a_psd * self.psd[k] + (1.0 - self.a_psd) * p;
            old[k] = self.psd[k];
            self.tmp[k] = (1.0 - over * late / p).clamp(gmin2, 1.0).sqrt();
        }
        self.hist_pos = (self.hist_pos + 1) % self.delay;
        for k in 0..BINS {
            // Neighbouring frequencies move together, so single ones don't chirp.
            let g = if k == 0 || k == BINS - 1 {
                self.tmp[k]
            } else {
                0.25 * (self.tmp[k - 1] + 2.0 * self.tmp[k] + self.tmp[k + 1])
            };
            let g = if g < self.gain[k] {
                self.rel * self.gain[k] + (1.0 - self.rel) * g
            } else {
                g
            };
            self.gain[k] = g;
            let p = self.spec[k].norm_sqr();
            e_in += p;
            e_out += p * g * g;
            self.spec[k] *= g;
        }
        // The inverse transform insists on these being exactly zero.
        self.spec[0].im = 0.0;
        self.spec[BINS - 1].im = 0.0;
        let _ =
            self.ifft
                .process_with_scratch(&mut self.spec, &mut self.frame, &mut self.scratch_i);
        // 1/N for the transform pair, 1/2 for the four overlapping windows.
        let norm = 0.5 / N as f32;
        for ((o, f), w) in self.ola.iter_mut().zip(&self.frame).zip(&self.win) {
            *o += f * w * norm;
        }
        self.out.copy_from_slice(&self.ola[..H]);
        self.ola.copy_within(H.., 0);
        self.ola[N - H..].fill(0.0);
        if e_in > 1e-7 {
            (10.0 * (e_in / e_out.max(1e-12)).log10()).clamp(0.0, 30.0)
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 48_000.0;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    fn db(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-12).log10()
    }

    fn run(d: &mut Dereverb, x: &[f32], amount: f32, t60: f32) -> (Vec<f32>, Vec<f32>) {
        let (mut y, mut side) = (x.to_vec(), x.to_vec());
        for (b, s) in y.chunks_mut(100).zip(side.chunks_mut(100)) {
            d.process(b, s, amount, t60, false);
        }
        (y, side)
    }

    #[test]
    fn at_zero_it_returns_the_sound_delayed_and_the_side_copy_lined_up() {
        let x: Vec<f32> = noise(24_000, 9).iter().map(|v| v * 0.3).collect();
        let mut d = Dereverb::new(FS);
        let (y, side) = run(&mut d, &x, 0.0, 0.5);
        for i in LATENCY..x.len() {
            assert!((y[i] - x[i - LATENCY]).abs() < 1e-4, "sample {i}");
            assert_eq!(side[i], x[i - LATENCY]);
        }
    }

    /// A burst of noise that then dies away the way a room with this t60 does.
    fn burst_and_tail(t60: f32) -> Vec<f32> {
        let n = noise(48_000, 5);
        (0..48_000)
            .map(|i| {
                let t = i as f32 / FS;
                let env = if t < 0.2 {
                    1.0
                } else {
                    10f32.powf(-3.0 * (t - 0.2) / t60)
                };
                0.3 * env * n[i]
            })
            .collect()
    }

    #[test]
    fn the_tail_of_a_room_is_turned_down_and_the_sound_itself_is_not() {
        let x = burst_and_tail(0.6);
        let mut d = Dereverb::new(FS);
        let (y, _) = run(&mut d, &x, 1.0, 0.6);
        let at = |v: &[f32], from: f32, to: f32, lag: usize| {
            db(&v[(from * FS) as usize + lag..(to * FS) as usize + lag])
        };
        // Steady sound loses little...
        let body = at(&y, 0.1, 0.2, LATENCY) - at(&x, 0.1, 0.2, 0);
        assert!(body > -3.5, "body changed by {body} dB");
        // ...the dying tail loses most of what the floor allows.
        let tail = at(&y, 0.35, 0.6, LATENCY) - at(&x, 0.35, 0.6, 0);
        assert!(tail < -8.0, "tail changed by {tail} dB");
        assert!(
            tail > FLOOR_DB - 1.0,
            "tail went below the floor: {tail} dB"
        );
        assert!(y.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn told_the_room_is_dry_it_leaves_the_same_tail_nearly_alone() {
        let x = burst_and_tail(0.6);
        let mut d = Dereverb::new(FS);
        let (y, _) = run(&mut d, &x, 1.0, 0.15);
        let a = db(&y[(0.35 * FS) as usize + LATENCY..(0.6 * FS) as usize + LATENCY]);
        let b = db(&x[(0.35 * FS) as usize..(0.6 * FS) as usize]);
        assert!(a - b > -1.0, "changed by {} dB", a - b);
    }
}
