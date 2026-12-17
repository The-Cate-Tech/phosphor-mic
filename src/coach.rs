// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Turns meter readings into one plain-language tip. The point is to say
//! what software can't fix, so people fix it at the mic.

use crate::params::MeterSnapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Good,
    Info,
    Warn,
    Bad,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub level: Level,
    pub text: &'static str,
}

/// Running state. Call `update` with each snapshot and the seconds it covers.
#[derive(Default)]
pub struct Coach {
    clip_hold: f32,
    pops: Vec<(f32, u32)>, // (age seconds, count)
    quiet_for: f32,
    limiter_hits: f32,
    silent_for: f32,
    /// Set by the caller: the Background noise slider is at zero.
    pub noise_off: bool,
    floor_min: f32,
    floor_t: f32,
    noisy_windows: u32,
}

impl Coach {
    pub fn update(&mut self, m: &MeterSnapshot, dt: f32) -> Tip {
        // Interface clipping: hold the warning for a few seconds.
        if m.clip_events > 0 {
            self.clip_hold = 4.0;
        } else {
            self.clip_hold = (self.clip_hold - dt).max(0.0);
        }

        // Pops in the last 10 seconds.
        for p in &mut self.pops {
            p.0 += dt;
        }
        self.pops.retain(|p| p.0 < 10.0);
        if m.pop_events > 0 {
            self.pops.push((0.0, m.pop_events));
        }
        let recent_pops: u32 = self.pops.iter().map(|p| p.1).sum();

        // No signal at all (muted, wrong input, cable).
        if m.in_peak < 1e-5 {
            self.silent_for += dt;
        } else {
            self.silent_for = 0.0;
        }

        // Steady background noise: the quietest moment in each 3 s window
        // (the pauses between words) still isn't quiet.
        if self.floor_t == 0.0 {
            self.floor_min = f32::MAX;
        }
        self.floor_min = self.floor_min.min(m.in_peak);
        self.floor_t += dt;
        if self.floor_t >= 3.0 {
            let noisy = self.floor_min > 0.004 && self.floor_min < 0.25;
            self.noisy_windows = if noisy { self.noisy_windows + 1 } else { 0 };
            self.floor_t = 0.0;
        }

        // Speech consistently low.
        if m.speech_db < -38.0 && m.in_peak > 1e-5 {
            self.quiet_for += dt;
        } else {
            self.quiet_for = 0.0;
        }

        // Limiter catching peaks often means output gain is too hot.
        if m.out_peak > 0.88 {
            self.limiter_hits = (self.limiter_hits + dt).min(10.0);
        } else {
            self.limiter_hits = (self.limiter_hits - dt * 0.25).max(0.0);
        }

        if self.clip_hold > 0.0 {
            return Tip {
                level: Level::Bad,
                text: "Your interface is clipping. Turn its gain knob down; clipping can't be repaired.",
            };
        }
        if self.silent_for > 3.0 {
            return Tip {
                level: Level::Warn,
                text: "No signal. Check the input choice, cable, mute switch and phantom power.",
            };
        }
        if recent_pops >= 3 {
            return Tip {
                level: Level::Warn,
                text:
                    "Lots of pops. Aim across the mic, not into it, and use a pop filter or foam.",
            };
        }
        if self.quiet_for > 4.0 {
            return Tip {
                level: Level::Warn,
                text: "Quiet signal. Get closer (2–3 inches) before adding gain; distance adds room echo.",
            };
        }
        if self.noisy_windows >= 2 && self.noise_off {
            return Tip {
                level: Level::Info,
                text: "Steady background noise. Turn up Background noise to remove it.",
            };
        }
        if self.limiter_hits > 3.0 {
            return Tip {
                level: Level::Info,
                text: "The limiter is working hard. Lower Output gain a little.",
            };
        }
        Tip {
            level: Level::Good,
            text: "Sounding healthy.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> MeterSnapshot {
        MeterSnapshot {
            in_peak: 0.3,
            out_peak: 0.5,
            speech_db: -12.0,
            ..Default::default()
        }
    }

    #[test]
    fn clipping_wins() {
        let mut c = Coach::default();
        let m = MeterSnapshot {
            clip_events: 1,
            pop_events: 5,
            ..snap()
        };
        assert_eq!(c.update(&m, 0.05).level, Level::Bad);
    }

    #[test]
    fn healthy_by_default() {
        let mut c = Coach::default();
        for _ in 0..100 {
            assert_eq!(c.update(&snap(), 0.05).level, Level::Good);
        }
    }

    #[test]
    fn steady_noise_suggests_the_noise_slider_only_when_it_is_off() {
        let hissy = MeterSnapshot {
            in_peak: 0.02,
            ..snap()
        };
        let mut c = Coach {
            noise_off: true,
            ..Coach::default()
        };
        let mut last = c.update(&hissy, 0.05);
        for _ in 0..140 {
            last = c.update(&hissy, 0.05);
        }
        assert_eq!(last.level, Level::Info);
        assert!(last.text.contains("Background noise"));
        c.noise_off = false;
        assert_eq!(c.update(&hissy, 0.05).level, Level::Good);
        // A clean mic (quiet pauses) never triggers it.
        let mut c = Coach {
            noise_off: true,
            ..Coach::default()
        };
        for i in 0..200 {
            let m = MeterSnapshot {
                in_peak: if i % 10 == 0 { 0.0005 } else { 0.3 },
                ..snap()
            };
            assert_eq!(c.update(&m, 0.05).level, Level::Good);
        }
    }

    #[test]
    fn pops_expire() {
        let mut c = Coach::default();
        let m = MeterSnapshot {
            pop_events: 3,
            ..snap()
        };
        assert_eq!(c.update(&m, 0.05).level, Level::Warn);
        for _ in 0..250 {
            c.update(&snap(), 0.05);
        }
        assert_eq!(c.update(&snap(), 0.05).level, Level::Good);
    }
}
