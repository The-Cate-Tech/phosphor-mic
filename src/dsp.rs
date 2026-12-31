// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The voice chain. Mono, any sample rate (48 kHz live), no allocation after
//! construction, safe to run on the real-time thread.
//!
//! Order: input gain → rumble cut → pop control → room-tail expander →
//! de-esser → leveler → output gain → look-ahead limiter.
//!
//! Honest limits, also shown in the UI:
//! * "Room" here is a downward expander (the echo inside words is handled
//!   before this chain, in dereverb.rs). It shortens the audible decay *between*
//!   words; it cannot remove reflections that overlap the words themselves.
//! * "Pops" cuts the low band only while a plosive burst dominates it. It
//!   can't restore the consonant a pop buried, so mic technique still wins.

use crate::params::Params;

#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[inline]
pub fn lin_to_db(lin: f32) -> f32 {
    20.0 * lin.max(1e-9).log10()
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// One-pole smoothing coefficient for a time constant in seconds.
#[inline]
fn coef(seconds: f32, fs: f32) -> f32 {
    if seconds <= 0.0 {
        0.0
    } else {
        (-1.0 / (seconds * fs)).exp()
    }
}

// ---------------------------------------------------------------- biquad --

#[derive(Clone, Copy, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum FilterKind {
    HighPass,
    LowPass,
    BandPass,
}

/// RBJ cookbook biquad, transposed direct form II, f64 state so the
/// low-frequency filters stay quiet.
#[derive(Clone, Copy, Debug, Default)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    pub fn new(kind: FilterKind, freq: f32, q: f32, fs: f32) -> Self {
        let mut b = Biquad::default();
        b.set(kind, freq, q, fs);
        b
    }

    pub fn set(&mut self, kind: FilterKind, freq: f32, q: f32, fs: f32) {
        let freq = (freq as f64).clamp(1.0, fs as f64 * 0.45);
        let w0 = 2.0 * std::f64::consts::PI * freq / fs as f64;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q as f64);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = match kind {
            FilterKind::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0),
            FilterKind::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0),
            // Constant 0 dB peak gain.
            FilterKind::BandPass => (alpha, 0.0, -alpha),
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = (-2.0 * cos) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = x as f64;
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        // Flush denormals.
        if self.z1.abs() < 1e-25 {
            self.z1 = 0.0;
        }
        if self.z2.abs() < 1e-25 {
            self.z2 = 0.0;
        }
        y as f32
    }
}

/// Attack/release envelope follower on |x|.
#[derive(Clone, Copy, Debug, Default)]
struct Envelope {
    value: f32,
    att: f32,
    rel: f32,
}

impl Envelope {
    fn new(attack_s: f32, release_s: f32, fs: f32) -> Self {
        Envelope {
            value: 0.0,
            att: coef(attack_s, fs),
            rel: coef(release_s, fs),
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let x = x.abs();
        let c = if x > self.value { self.att } else { self.rel };
        self.value = x + c * (self.value - x);
        self.value
    }
}

/// Smooths a gain toward a target with separate down/up times.
#[derive(Clone, Copy, Debug)]
struct GainSmoother {
    value: f32,
    down: f32,
    up: f32,
}

impl GainSmoother {
    fn new(down_s: f32, up_s: f32, fs: f32) -> Self {
        GainSmoother {
            value: 1.0,
            down: coef(down_s, fs),
            up: coef(up_s, fs),
        }
    }

    #[inline]
    fn process(&mut self, target: f32) -> f32 {
        let c = if target < self.value {
            self.down
        } else {
            self.up
        };
        self.value = target + c * (self.value - target);
        self.value
    }
}

// ---------------------------------------------------------------- stats --

/// Per-block measurements for meters and the coach.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockStats {
    /// Raw input peak (before any gain), linear.
    pub in_peak: f32,
    /// Output peak, linear.
    pub out_peak: f32,
    /// Filled in by the engine: how much the AI noise remover took off.
    pub noise_gr_db: f32,
    pub pop_gr_db: f32,
    pub room_gr_db: f32,
    pub s_gr_db: f32,
    pub level_gr_db: f32,
    /// Tracked recent speech peak level, dBFS (after input gain).
    pub speech_db: f32,
    /// Raw input hit (near) full scale: the interface is clipping.
    pub clipped: bool,
    /// Number of new plosive events detected in this block.
    pub pop_onsets: u32,
}

// ----------------------------------------------------------- processor --

const LIMIT_CEILING: f32 = 0.891; // -1 dBFS
const MAX_LOOKAHEAD: usize = 512;

pub struct Processor {
    fs: f32,
    params: Params,

    in_gain: GainSmoother,
    out_gain: GainSmoother,

    // Rumble: 4th-order Butterworth high-pass (two cascaded biquads).
    rumble_hz: f32,
    hpf: [Biquad; 2],

    // Pops
    pop_lp: Biquad,
    pop_det_hp: Biquad,
    pop_hp: [Biquad; 2],
    pop_env_lo: Envelope,
    pop_env_hi: Envelope,
    pop_gain: GainSmoother,
    pop_active: bool,
    pop_run: u32,
    pop_confirm: u32,
    pop_hold: u32,
    pop_hold_len: u32,
    pop_held: f32,

    // Room tail
    room_env: Envelope,
    speech_ref: f32,
    speech_rel: f32,
    room_hold: u32,
    room_hold_len: u32,
    room_gain: GainSmoother,

    // De-esser
    s_split_hp: Biquad,
    s_detect_bp: Biquad,
    s_env_band: Envelope,
    s_env_full: Envelope,
    s_gain: GainSmoother,

    // Leveler
    lvl_power: f32,
    lvl_power_c: f32,
    lvl_gain: GainSmoother,

    // Limiter
    la_len: usize,
    la_buf: [f32; MAX_LOOKAHEAD],
    la_pos: usize,
    lim_gain: f32,
    lim_att: f32,
    lim_rel: f32,
}

impl Processor {
    pub fn new(fs: f32, params: Params) -> Self {
        let params = params.sanitized();
        let la_len = ((0.0015 * fs) as usize).clamp(8, MAX_LOOKAHEAD);
        let mut p = Processor {
            fs,
            params,
            in_gain: GainSmoother::new(0.01, 0.01, fs),
            out_gain: GainSmoother::new(0.01, 0.01, fs),
            rumble_hz: -1.0,
            hpf: [Biquad::default(); 2],
            pop_lp: Biquad::new(FilterKind::LowPass, 220.0, 0.707, fs),
            pop_det_hp: Biquad::new(FilterKind::HighPass, 500.0, 0.707, fs),
            pop_hp: [
                Biquad::new(FilterKind::HighPass, 200.0, 0.5412, fs),
                Biquad::new(FilterKind::HighPass, 200.0, 1.3066, fs),
            ],
            pop_env_lo: Envelope::new(0.0005, 0.040, fs),
            pop_env_hi: Envelope::new(0.0005, 0.040, fs),
            pop_gain: GainSmoother::new(0.0005, 0.050, fs),
            pop_active: false,
            pop_run: 0,
            // A burst must dominate for 4 ms before it counts, so word
            // onsets with a strong fundamental aren't mistaken for pops.
            pop_confirm: (0.004 * fs) as u32,
            pop_hold: 0,
            // Real plosives run into the vowel; keep the cut on a little
            // longer than the detector can see the burst.
            pop_hold_len: (0.045 * fs) as u32,
            pop_held: 1.0,
            room_env: Envelope::new(0.001, 0.020, fs),
            speech_ref: db_to_lin(-40.0),
            speech_rel: coef(1.5, fs),
            room_hold: 0,
            room_hold_len: (0.040 * fs) as u32,
            room_gain: GainSmoother::new(0.060, 0.001, fs),
            s_split_hp: Biquad::new(FilterKind::HighPass, 4500.0, 0.707, fs),
            s_detect_bp: Biquad::new(FilterKind::BandPass, 7000.0, 0.8, fs),
            s_env_band: Envelope::new(0.001, 0.040, fs),
            s_env_full: Envelope::new(0.001, 0.040, fs),
            s_gain: GainSmoother::new(0.001, 0.040, fs),
            lvl_power: 0.0,
            lvl_power_c: coef(0.020, fs),
            lvl_gain: GainSmoother::new(0.005, 0.200, fs),
            la_len,
            la_buf: [0.0; MAX_LOOKAHEAD],
            la_pos: 0,
            lim_gain: 1.0,
            lim_att: coef(la_len as f32 / fs / 3.0, fs),
            lim_rel: coef(0.050, fs),
        };
        p.update_filters();
        p.in_gain.value = db_to_lin(params.input_gain_db);
        p.out_gain.value = db_to_lin(params.output_gain_db);
        p
    }

    /// Latency added by the look-ahead limiter, in samples.
    pub fn latency_samples(&self) -> usize {
        self.la_len - 1
    }

    pub fn set_params(&mut self, params: Params) {
        let params = params.sanitized();
        if params != self.params {
            self.params = params;
            self.update_filters();
        }
    }

    fn update_filters(&mut self) {
        if (self.params.rumble_hz - self.rumble_hz).abs() > 0.01 {
            self.rumble_hz = self.params.rumble_hz;
            // Butterworth 4th order = Q 0.5412 and 1.3066.
            self.hpf[0].set(FilterKind::HighPass, self.rumble_hz, 0.5412, self.fs);
            self.hpf[1].set(FilterKind::HighPass, self.rumble_hz, 1.3066, self.fs);
        }
    }

    /// Process `buf` in place.
    pub fn process(&mut self, buf: &mut [f32]) -> BlockStats {
        let p = self.params;
        let mut st = BlockStats::default();

        let in_target = db_to_lin(p.input_gain_db);
        let out_target = db_to_lin(p.output_gain_db);

        // Derived per-block settings.
        let pop_k = lerp(6.0, 2.5, p.pops); // low/high ratio that counts as a pop
        let pop_max_db = 30.0 * p.pops;
        // Gentler than before 0.2.0: the echo stage (dereverb.rs) now does
        // the real work, and at its old strength this expander cost more
        // clarity than it gave (docs/DECISIONS.md D-41).
        let room_offset_db = lerp(30.0, 16.0, p.room);
        let room_ratio = lerp(1.0, 2.5, p.room);
        let room_range_db = 12.0 * p.room;
        let s_thresh = lerp(0.65, 0.30, p.harsh_s);
        let s_max_db = 12.0 * p.harsh_s;
        let lvl_thresh_db = lerp(-14.0, -30.0, p.leveler);
        let lvl_ratio = lerp(1.0, 4.0, p.leveler);
        let lvl_knee = 6.0;
        let lvl_makeup = db_to_lin((-lvl_thresh_db * (1.0 - 1.0 / lvl_ratio) * 0.5).min(10.0));
        let speech_floor = db_to_lin(-60.0);

        for x in buf.iter_mut() {
            let raw = if x.is_finite() { *x } else { 0.0 };
            let a = raw.abs();
            st.in_peak = st.in_peak.max(a);
            if a >= 0.999 {
                st.clipped = true;
            }

            let mut s = raw * self.in_gain.process(in_target);

            if p.bypass {
                // Output the raw signal, but keep following the speech level
                // for the coach, which reads it either way.
                let env = self.room_env.process(s);
                self.speech_ref = env.max((self.speech_ref * self.speech_rel).max(speech_floor));
                // Same look-ahead delay as when processing, so switching
                // doesn't jump in time or replay old samples.
                self.la_buf[self.la_pos] = s.clamp(-1.0, 1.0);
                self.la_pos = (self.la_pos + 1) % self.la_len;
                let y = self.la_buf[self.la_pos];
                st.out_peak = st.out_peak.max(y.abs());
                *x = y;
                continue;
            }

            // Rumble cut
            s = self.hpf[0].process(s);
            s = self.hpf[1].process(s);

            // Pops: while the low band dwarfs the rest, crossfade toward a
            // steep 200 Hz high-pass copy of the signal (a dynamic low-cut).
            if p.pops > 0.0 {
                let lo = self.pop_lp.process(s);
                let det_hi = self.pop_det_hp.process(s);
                let cut = self.pop_hp[0].process(s);
                let cut = self.pop_hp[1].process(cut);
                let el = self.pop_env_lo.process(lo);
                let eh = self.pop_env_hi.process(det_hi);
                let mut target = 1.0;
                let dominant = el > 0.015 && el > eh * pop_k;
                self.pop_run = if dominant { self.pop_run + 1 } else { 0 };
                let is_pop = dominant && (self.pop_active || self.pop_run >= self.pop_confirm);
                if is_pop {
                    let over_db = lin_to_db(el / (eh * pop_k).max(1e-9));
                    target = db_to_lin(-(over_db * 1.5 + 6.0).min(pop_max_db));
                    if !self.pop_active {
                        st.pop_onsets += 1;
                        self.pop_held = 1.0;
                    }
                    self.pop_held = self.pop_held.min(target);
                    self.pop_hold = self.pop_hold_len;
                } else if self.pop_hold > 0 {
                    self.pop_hold -= 1;
                    target = self.pop_held;
                }
                self.pop_active = is_pop;
                let g = self.pop_gain.process(target);
                st.pop_gr_db = st.pop_gr_db.max(-lin_to_db(g));
                s = g * s + (1.0 - g) * cut;
            }

            // Room tail: downward expander keyed to recent speech level.
            let env = self.room_env.process(s);
            if env > self.speech_ref {
                self.speech_ref = env;
            } else {
                self.speech_ref = (self.speech_ref * self.speech_rel).max(speech_floor);
            }
            if p.room > 0.0 {
                let thresh = self.speech_ref * db_to_lin(-room_offset_db);
                let target = if env >= thresh {
                    self.room_hold = self.room_hold_len;
                    1.0
                } else if self.room_hold > 0 {
                    self.room_hold -= 1;
                    1.0
                } else {
                    let below = lin_to_db(thresh / env.max(1e-9));
                    db_to_lin(-(below * (room_ratio - 1.0)).min(room_range_db))
                };
                let g = self.room_gain.process(target);
                st.room_gr_db = st.room_gr_db.max(-lin_to_db(g));
                s *= g;
            }

            // De-esser: compare a 7 kHz band against the full signal and
            // turn down everything above 4.5 kHz when the band dominates.
            if p.harsh_s > 0.0 {
                let band = self.s_detect_bp.process(s);
                let eb = self.s_env_band.process(band);
                let ef = self.s_env_full.process(s);
                let hi = self.s_split_hp.process(s);
                let lo = s - hi;
                let mut target = 1.0;
                if ef > 0.005 {
                    let ratio = eb / ef;
                    if ratio > s_thresh {
                        let over = lin_to_db(ratio / s_thresh) * 2.0;
                        target = db_to_lin(-over.min(s_max_db));
                    }
                }
                let g = self.s_gain.process(target);
                st.s_gr_db = st.s_gr_db.max(-lin_to_db(g));
                s = lo + hi * g;
            }

            // Leveler: soft-knee RMS compressor with auto make-up.
            if p.leveler > 0.0 {
                self.lvl_power = s * s + self.lvl_power_c * (self.lvl_power - s * s);
                let lvl = 10.0 * self.lvl_power.max(1e-12).log10();
                let over = lvl - lvl_thresh_db;
                let gr = if over <= -lvl_knee / 2.0 {
                    0.0
                } else if over >= lvl_knee / 2.0 {
                    over * (1.0 - 1.0 / lvl_ratio)
                } else {
                    let t = over + lvl_knee / 2.0;
                    (1.0 - 1.0 / lvl_ratio) * t * t / (2.0 * lvl_knee)
                };
                let g = self.lvl_gain.process(db_to_lin(-gr));
                st.level_gr_db = st.level_gr_db.max(gr);
                s *= g * lvl_makeup;
            }

            s *= self.out_gain.process(out_target);

            // Look-ahead limiter.
            self.la_buf[self.la_pos] = s;
            self.la_pos = (self.la_pos + 1) % self.la_len;
            let delayed = self.la_buf[self.la_pos];
            let mut peak = 0.0f32;
            for v in &self.la_buf[..self.la_len] {
                peak = peak.max(v.abs());
            }
            let need = if peak > LIMIT_CEILING {
                LIMIT_CEILING / peak
            } else {
                1.0
            };
            let c = if need < self.lim_gain {
                self.lim_att
            } else {
                self.lim_rel
            };
            self.lim_gain = need + c * (self.lim_gain - need);
            let y = (delayed * self.lim_gain).clamp(-LIMIT_CEILING, LIMIT_CEILING);

            st.out_peak = st.out_peak.max(y.abs());
            *x = y;
        }

        st.speech_db = lin_to_db(self.speech_ref);
        st
    }
}

// ----------------------------------------------------------------- tests --

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Preset;

    const FS: f32 = 48_000.0;

    fn sine(freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        (0..(secs * FS) as usize)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / FS).sin())
            .collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// Deterministic pseudo-random noise.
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

    #[test]
    fn output_never_exceeds_ceiling_or_goes_nan() {
        let mut p = Processor::new(FS, Preset::ShureSm7b.params());
        let mut x = sine(1000.0, 1.0, 1.0);
        for (i, v) in noise(x.len(), 2.0, 7).into_iter().enumerate() {
            x[i] += v;
        }
        x[100] = f32::NAN;
        x[200] = f32::INFINITY;
        for chunk in x.chunks_mut(256) {
            p.process(chunk);
        }
        assert!(x.iter().all(|v| v.is_finite()));
        assert!(x.iter().all(|v| v.abs() <= LIMIT_CEILING + 1e-6));
    }

    #[test]
    fn clean_preset_is_near_transparent_in_band() {
        let mut params = Preset::Clean.params();
        params.output_gain_db = 0.0;
        let mut p = Processor::new(FS, params);
        let mut x = sine(1000.0, 0.25, 1.0);
        let before = rms(&x[24_000..]);
        p.process(&mut x);
        let after = rms(&x[24_000..]);
        assert!((lin_to_db(after) - lin_to_db(before)).abs() < 0.2);
    }

    #[test]
    fn bypass_passes_signal_unchanged() {
        let mut params = Preset::ShureSm7b.params();
        params.bypass = true;
        params.input_gain_db = 0.0;
        let mut p = Processor::new(FS, params);
        let orig = sine(440.0, 0.3, 0.2);
        let mut x = orig.clone();
        p.process(&mut x);
        // Delayed like the processed signal, so A/B switching stays in step.
        for (a, b) in orig.iter().zip(&x[p.latency_samples()..]) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn rumble_filter_removes_low_hum() {
        let mut p = Processor::new(FS, Preset::Clean.params().tap(|q| q.rumble_hz = 120.0));
        let mut x = sine(30.0, 0.5, 1.0);
        p.process(&mut x);
        assert!(lin_to_db(rms(&x[24_000..]) / rms(&sine(30.0, 0.5, 0.5))) < -30.0);
    }

    #[test]
    fn pop_control_cuts_low_burst_but_not_speechlike_tone() {
        // A plosive: 60 Hz-ish burst with almost no high content, riding on
        // a quiet "voice" tone.
        let voice = sine(1500.0, 0.05, 0.6);
        let mut burst = voice.clone();
        for i in 12_000..16_800 {
            let t = (i - 12_000) as f32 / FS;
            burst[i] += 0.7 * (-t * 40.0).exp() * (2.0 * std::f32::consts::PI * 60.0 * t).sin();
        }
        let params_off = Params {
            pops: 0.0,
            room: 0.0,
            harsh_s: 0.0,
            leveler: 0.0,
            input_gain_db: 0.0,
            rumble_hz: 40.0,
            ..Params::default()
        };
        let params_on = Params {
            pops: 1.0,
            ..params_off
        };
        let mut off = burst.clone();
        let mut on = burst.clone();
        Processor::new(FS, params_off).process(&mut off);
        let st = Processor::new(FS, params_on).process(&mut on);
        let r_off = rms(&off[12_000..16_800]);
        let r_on = rms(&on[12_000..16_800]);
        assert!(st.pop_onsets >= 1, "pop not detected");
        assert!(
            lin_to_db(r_on / r_off) < -6.0,
            "pop reduced only {} dB",
            lin_to_db(r_on / r_off)
        );

        // The plain voice tone must come through untouched.
        let mut v_on = voice.clone();
        let st2 = Processor::new(FS, params_on).process(&mut v_on);
        assert_eq!(st2.pop_onsets, 0);
    }

    #[test]
    fn pop_running_into_a_vowel_is_still_cut() {
        // Burst at 100 ms, vowel (110 Hz harmonic series) starts 10 ms later.
        let n = (0.5 * FS) as usize;
        let mut x = vec![0.0f32; n];
        let b0 = (0.100 * FS) as usize;
        for i in b0..b0 + (0.08 * FS) as usize {
            let t = (i - b0) as f32 / FS;
            x[i] += 0.8 * (-t * 40.0).exp() * (2.0 * std::f32::consts::PI * 55.0 * t).sin();
        }
        let v0 = (0.110 * FS) as usize;
        for (i, v) in x.iter_mut().enumerate().skip(v0) {
            let t = (i - v0) as f32 / FS;
            let env = (t / 0.02).min(1.0);
            for h in 1..30 {
                *v += env * 0.25 / h as f32
                    * (2.0 * std::f32::consts::PI * 110.0 * h as f32 * t).sin();
            }
        }
        let off_p = Params {
            pops: 0.0,
            room: 0.0,
            harsh_s: 0.0,
            leveler: 0.0,
            input_gain_db: 0.0,
            rumble_hz: 40.0,
            ..Params::default()
        };
        let on_p = Params { pops: 0.7, ..off_p };
        let mut off = x.clone();
        let mut on = x.clone();
        Processor::new(FS, off_p).process(&mut off);
        Processor::new(FS, on_p).process(&mut on);
        // Measure only the sub-80 Hz content, where the burst lives and the
        // 110 Hz voice doesn't.
        let low = |v: &[f32]| {
            let mut f1 = Biquad::new(FilterKind::LowPass, 80.0, 0.707, FS);
            let mut f2 = Biquad::new(FilterKind::LowPass, 80.0, 0.707, FS);
            v.iter()
                .map(|&s| f2.process(f1.process(s)))
                .collect::<Vec<_>>()
        };
        let w = b0..b0 + (0.06 * FS) as usize;
        let d = lin_to_db(rms(&low(&on)[w.clone()]) / rms(&low(&off)[w]));
        assert!(d < -8.0, "burst under the vowel only cut {d} dB");
    }

    #[test]
    fn deep_voiced_vowel_is_not_mistaken_for_pops() {
        // 100 Hz male-voice-like harmonic series with extra low-end
        // (proximity effect) — must not trigger at the SM7B preset.
        let n = (0.5 * FS) as usize;
        let mut x = vec![0.0f32; n];
        for h in 1..40 {
            let f = 100.0 * h as f32;
            let amp = 0.25 / h as f32 * if h <= 2 { 2.0 } else { 1.0 };
            for (i, v) in x.iter_mut().enumerate() {
                *v += amp * (2.0 * std::f32::consts::PI * f * i as f32 / FS).sin();
            }
        }
        let st = Processor::new(FS, Preset::ShureSm7b.params()).process(&mut x);
        assert_eq!(
            st.pop_onsets, 0,
            "vowel flagged as pop, gr {}",
            st.pop_gr_db
        );
    }

    #[test]
    fn room_expander_shortens_decay_tail() {
        // A "word" followed by an exponentially decaying tail.
        let mut x = noise(48_000, 0.3, 3);
        for (i, v) in x.iter_mut().enumerate().skip(24_000) {
            let t = (i - 24_000) as f32 / FS;
            *v *= (-t * 13.8).exp(); // 60 dB in half a second
        }
        let base = Params {
            pops: 0.0,
            harsh_s: 0.0,
            leveler: 0.0,
            room: 0.0,
            rumble_hz: 40.0,
            input_gain_db: 0.0,
            ..Params::default()
        };
        let mut off = x.clone();
        let mut on = x.clone();
        Processor::new(FS, base).process(&mut off);
        let st = Processor::new(FS, Params { room: 0.9, ..base }).process(&mut on);
        // Compare the late tail (300–500 ms after the word ends).
        let tail = 24_000 + 14_400..24_000 + 24_000;
        let diff = lin_to_db(rms(&on[tail.clone()]) / rms(&off[tail]));
        // Gentle on purpose since 0.2.0: the echo stage does the main work.
        assert!(st.room_gr_db > 3.0, "only {} dB", st.room_gr_db);
        assert!(diff < -3.0, "tail only reduced {diff} dB");
        // The word itself stays close to its original level.
        let word = 4_800..20_000;
        let wdiff = lin_to_db(rms(&on[word.clone()]) / rms(&off[word]));
        assert!(wdiff > -1.5, "word reduced {wdiff} dB");
    }

    #[test]
    fn deesser_reacts_to_sibilance_only() {
        let base = Params {
            pops: 0.0,
            room: 0.0,
            leveler: 0.0,
            harsh_s: 1.0,
            rumble_hz: 40.0,
            input_gain_db: 0.0,
            ..Params::default()
        };
        let mut ess = sine(7000.0, 0.3, 0.5);
        let st = Processor::new(FS, base).process(&mut ess);
        assert!(st.s_gr_db > 6.0, "s reduction {}", st.s_gr_db);

        let mut vowel = sine(300.0, 0.3, 0.5);
        let st = Processor::new(FS, base).process(&mut vowel);
        assert!(st.s_gr_db < 0.5);
    }

    #[test]
    fn leveler_narrows_loud_quiet_gap() {
        let base = Params {
            pops: 0.0,
            room: 0.0,
            harsh_s: 0.0,
            leveler: 1.0,
            rumble_hz: 40.0,
            input_gain_db: 0.0,
            ..Params::default()
        };
        let mut x = sine(500.0, 0.03, 1.0);
        x.extend(sine(500.0, 0.5, 1.0));
        let in_gap = lin_to_db(0.5 / 0.03);
        Processor::new(FS, base).process(&mut x);
        let quiet = rms(&x[24_000..48_000]);
        let loud = rms(&x[72_000..96_000]);
        let out_gap = lin_to_db(loud / quiet);
        assert!(out_gap < in_gap - 6.0, "gap {in_gap} -> {out_gap}");
    }

    trait Tap: Sized {
        fn tap(self, f: impl FnOnce(&mut Self)) -> Self;
    }
    impl Tap for Params {
        fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
            f(&mut self);
            self
        }
    }
}
