// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! "Tune to my room": measure three short recordings (the room being quiet,
//! you reading a sentence, one clap) and turn them into slider settings and
//! plain advice. Everything here is ordinary arithmetic on the samples: no
//! model, nothing stored, nothing sent anywhere.

use crate::coach::Level;
use crate::dsp::{Biquad, FilterKind, Processor};
use crate::params::{Params, Preset};

const FS: f32 = 48_000.0;

/// The sentence to read. It has hard P and B sounds and plenty of S sounds
/// on purpose, and takes about eight seconds at an easy pace.
pub const SENTENCE: &str = "Peter packed a pile of paper plates, and Sally sold six silver \
spoons. Bring the big blue boat back before the storm starts. This is how I sound in my room.";

pub const QUIET_SECS: f32 = 3.0;
pub const SPEECH_SECS: f32 = 11.0;
pub const CLAP_SECS: f32 = 5.0;

/// What the three recordings showed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measured {
    /// Level of the room with nobody talking, dBFS.
    pub noise_db: f32,
    /// Most of that noise is rumble below about 120 Hz.
    pub low_rumble: bool,
    /// Level of the voice while talking, dBFS. `None`: no voice was heard.
    pub speech_db: Option<f32>,
    pub clipped: bool,
    /// How far the loudest "S" sounds stand out, dB relative to the voice.
    pub sibilance_db: f32,
    /// Gap between loud and quiet moments of the voice, dB.
    pub spread_db: f32,
    /// Seconds for the room's echo to fall by 60 dB.
    pub t60: Option<f32>,
    /// The clap gave `t60` (more exact than working it out from speech).
    pub from_clap: bool,
    /// How far the level falls right after a word ends, dB. Small means the
    /// room is filling the gaps: far from the mic, or a very live room.
    pub wet_db: Option<f32>,
}

fn db(power: f32) -> f32 {
    10.0 * (power + 1e-12).log10()
}

/// Mean power of each `n`-sample frame, in dB.
fn levels(x: &[f32], n: usize) -> Vec<f32> {
    x.chunks_exact(n)
        .map(|c| db(c.iter().map(|v| v * v).sum::<f32>() / n as f32))
        .collect()
}

fn percentile(v: &[f32], p: f32) -> f32 {
    if v.is_empty() {
        return f32::NEG_INFINITY;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f32 * p / 100.0).round() as usize]
}

fn filtered(x: &[f32], stages: &mut [Biquad]) -> Vec<f32> {
    x.iter()
        .map(|&s| stages.iter_mut().fold(s, |v, f| f.process(v)))
        .collect()
}

/// The band where a voice carries its echo most clearly, 300 Hz to 4 kHz.
fn voice_band(x: &[f32]) -> Vec<f32> {
    filtered(
        x,
        &mut [
            Biquad::new(FilterKind::HighPass, 300.0, 0.707, FS),
            Biquad::new(FilterKind::LowPass, 4000.0, 0.707, FS),
        ],
    )
}

/// Decay time from one clap: add up the energy from the end backwards
/// (Schroeder's method) and fit the slope between 5 and 25 dB down.
/// `Err(true)`: a clap was heard but died too fast to measure (a very dry
/// room). `Err(false)`: no clap, or the room's own noise is too loud for a
/// clap to be followed far enough down, which would read as a drier room
/// than it is; speech is the better guide then.
fn clap_t60(x: &[f32], floor_band_db: f32) -> Result<f32, bool> {
    let y = voice_band(x);
    let lv = levels(&y, 240);
    let Some((p, &top)) = lv.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else {
        return Err(false);
    };
    if top < floor_band_db + 35.0 || top < -50.0 {
        return Err(false);
    }
    let mut end = p;
    while end + 1 < lv.len() && end < p + 400 && lv[end] > floor_band_db + 8.0 {
        end += 1;
    }
    let seg = &y[p * 240..end * 240];
    if seg.len() < 240 * 12 {
        return Err(true);
    }
    let total: f32 = seg.iter().map(|v| v * v).sum();
    let mut acc = 0.0f32;
    let mut curve = vec![0.0f32; seg.len()];
    for (i, v) in seg.iter().enumerate().rev() {
        acc += v * v;
        curve[i] = db(acc / total);
    }
    let low = if curve.iter().any(|&c| c < -27.0) {
        -25.0
    } else {
        -15.0
    };
    let pts: Vec<(f32, f32)> = curve
        .iter()
        .enumerate()
        .filter(|(_, &c)| c <= -5.0 && c >= low)
        .map(|(i, &c)| (i as f32 / FS, c))
        .collect();
    if pts.len() < (FS * 0.015) as usize {
        return Err(true);
    }
    match slope(&pts) {
        s if s < -20.0 => Ok((-60.0 / s).clamp(0.1, 2.0)),
        _ => Err(false),
    }
}

/// Least-squares slope of y over x.
fn slope(pts: &[(f32, f32)]) -> f32 {
    let n = pts.len() as f32;
    let (mx, my) = pts
        .iter()
        .fold((0.0, 0.0), |a, p| (a.0 + p.0 / n, a.1 + p.1 / n));
    let (mut num, mut den) = (0.0f32, 0.0f32);
    for (x, y) in pts {
        num += (x - mx) * (y - my);
        den += (x - mx) * (x - mx);
    }
    if den > 0.0 {
        num / den
    } else {
        0.0
    }
}

/// Decay time and "wetness" from speech alone: after a word ends, the level
/// can't fall faster than the room lets it. Finds those falls and fits them.
/// Less exact than a clap, and can't tell a dry room from a slightly live one,
/// because a voice has a fade of its own.
fn room_from_speech(x: &[f32], floor_band_db: f32) -> Option<(f32, f32)> {
    let raw = levels(&voice_band(x), 240); // 5 ms
    let n = raw.len();
    if n < 60 {
        return None;
    }
    let lv: Vec<f32> = (0..n)
        .map(|i| (raw[i.saturating_sub(1)] + raw[i] + raw[(i + 1).min(n - 1)]) / 3.0)
        .collect();
    let top = percentile(&lv, 95.0);
    let (mut t60s, mut wets) = (Vec::new(), Vec::new());
    let mut i = 1;
    while i + 51 < n {
        let peak = lv[i];
        let is_peak = peak > top - 12.0 && peak >= lv[i - 1] && peak >= lv[i + 1];
        let seg = &lv[i..i + 50];
        // Loud, and the next quarter second never comes back within 3 dB.
        if !is_peak || seg[4..].iter().any(|&v| v >= peak - 3.0) {
            i += 1;
            continue;
        }
        // Follow the fall until it reaches the room's noise or turns up again.
        let mut end = 1;
        while end < 49 && seg[end] > floor_band_db + 6.0 {
            let recent = seg[end.saturating_sub(4)..end]
                .iter()
                .fold(f32::INFINITY, |a, &b| a.min(b));
            if seg[end] > recent + 2.5 {
                break;
            }
            end += 1;
        }
        // Skip the first 20 ms: that drop is the voice itself stopping.
        let a = 4;
        if end >= a + 12 && seg[a] - seg[end - 1] >= 8.0 {
            let pts: Vec<(f32, f32)> = (a..end).map(|k| (k as f32 * 0.005, seg[k])).collect();
            let s = slope(&pts);
            if s < -20.0 {
                t60s.push(-60.0 / s);
                wets.push(peak - seg[16..32].iter().sum::<f32>() / 16.0);
            }
        }
        i += end;
    }
    if t60s.len() < 2 {
        return None;
    }
    // The faster falls are the room; slower ones are the voice trailing off.
    Some((
        percentile(&t60s, 35.0).clamp(0.1, 2.0),
        percentile(&wets, 50.0),
    ))
}

/// Work out what the recordings show. `clap` may be `None` (skipped).
pub fn measure(quiet: &[f32], speech: &[f32], clap: Option<&[f32]>) -> Measured {
    let mut m = Measured {
        noise_db: percentile(&levels(quiet, 480), 50.0),
        ..Measured::default()
    };
    let floor_band = percentile(&levels(&voice_band(quiet), 240), 50.0);
    let rumble = filtered(
        quiet,
        &mut [Biquad::new(FilterKind::LowPass, 120.0, 0.707, FS)],
    );
    m.low_rumble = m.noise_db > -70.0 && percentile(&levels(&rumble, 480), 50.0) > m.noise_db - 2.0;

    m.clipped = speech.iter().any(|v| v.abs() >= 0.999);
    let lv = levels(speech, 480);
    let top = percentile(&lv, 95.0);
    let gate = (m.noise_db + 10.0).max(top - 30.0);
    let active: Vec<f32> = lv.iter().copied().filter(|&l| l > gate).collect();
    // A voice has to stand out from the room and last a couple of seconds.
    if top > m.noise_db + 12.0 && top > -65.0 && active.len() >= 150 {
        let power = active.iter().map(|l| 10f32.powf(l / 10.0)).sum::<f32>() / active.len() as f32;
        let speech_db = db(power);
        m.speech_db = Some(speech_db);
        let slow: Vec<f32> = levels(speech, 2400)
            .into_iter()
            .filter(|&l| l > gate)
            .collect();
        m.spread_db = percentile(&slow, 90.0) - percentile(&slow, 25.0);
        let high = filtered(
            speech,
            &mut [
                Biquad::new(FilterKind::HighPass, 5000.0, 0.707, FS),
                Biquad::new(FilterKind::HighPass, 5000.0, 0.707, FS),
            ],
        );
        m.sibilance_db = percentile(&levels(&high, 480), 97.0) - speech_db;
        if let Some((t60, wet)) = room_from_speech(speech, floor_band) {
            m.wet_db = Some(wet);
            // A voice fades by itself at about this rate, so a shorter room
            // can't be told apart from here; the gaps after words can.
            m.t60 = Some(if wet >= 18.0 { t60.min(0.3) } else { t60 });
        }
    }
    match clap.map(|c| clap_t60(c, floor_band)) {
        Some(Ok(t)) => {
            m.t60 = Some(t);
            m.from_clap = true;
        }
        Some(Err(true)) => {
            m.t60 = Some(0.2);
            m.from_clap = true;
        }
        _ => {}
    }
    m
}

/// One line of the result: what was found and what was done about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub level: Level,
    pub title: &'static str,
    pub text: String,
}

pub struct Advice {
    pub params: Params,
    /// Decay time to give the echo stage.
    pub room_secs: f32,
    pub lines: Vec<Line>,
    /// Nothing useful was heard; `params` are unchanged.
    pub failed: bool,
}

/// How many pops the pop detector would catch in `speech` at this gain.
fn count_pops(speech: &[f32], gain_db: f32) -> u32 {
    let mut p = Processor::new(
        FS,
        Params {
            input_gain_db: gain_db,
            pops: 0.5,
            ..Preset::Clean.params()
        },
    );
    let mut x = speech.to_vec();
    x.chunks_mut(1024).map(|c| p.process(c).pop_onsets).sum()
}

fn pct(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

/// Turn measurements into settings. `speech` is needed once more, to count
/// pops at the gain that is about to be set. Other settings start from `base`.
pub fn advise(m: &Measured, speech: &[f32], base: Params) -> Advice {
    let mut p = base;
    let mut lines = Vec::new();
    let line = |level, title, text: String| Line { level, title, text };

    let Some(speech_db) = m.speech_db else {
        return Advice {
            params: base,
            room_secs: m.t60.unwrap_or(0.5),
            failed: true,
            lines: vec![line(
                Level::Bad,
                "No voice heard",
                "Nothing louder than the room came from the microphone. Check that the right \
                 Input is chosen, the mic isn't muted, and its gain knob is up, then try again."
                    .into(),
            )],
        };
    };

    // ---- level ----
    p.input_gain_db = (-20.0 - speech_db).round().clamp(-12.0, 24.0);
    lines.push(if m.clipped {
        p.input_gain_db = p.input_gain_db.min(0.0);
        line(
            Level::Bad,
            "Too loud going in",
            "Your voice hit the top of the scale and distorted. Turn down the gain knob on \
             your interface or mic and run this again: clipping can't be repaired afterwards."
                .into(),
        )
    } else if speech_db < -42.0 {
        line(
            Level::Warn,
            "Very quiet signal",
            format!(
                "Boosted by {:.0} dB here, which also boosts the hiss. Turning up the gain \
                 knob on your interface, or moving closer, gives a cleaner sound.",
                p.input_gain_db
            ),
        )
    } else {
        line(
            Level::Good,
            "Voice level",
            if p.input_gain_db.abs() < 2.5 {
                "Good as it is.".into()
            } else {
                format!("Input gain set to {:+.0} dB.", p.input_gain_db)
            },
        )
    });

    // ---- background noise ----
    let snr = speech_db - m.noise_db;
    p.noise = match snr {
        s if s > 50.0 => 0.3,
        s if s > 38.0 => 0.45,
        s if s > 28.0 => 0.6,
        s if s > 18.0 => 0.8,
        _ => 1.0,
    };
    p.rumble_hz = if m.low_rumble { 110.0 } else { 80.0 };
    lines.push(if snr > 45.0 {
        line(
            Level::Good,
            "Background",
            format!("A quiet room. Background noise set to {}.", pct(p.noise)),
        )
    } else if snr > 28.0 {
        line(
            Level::Info,
            "Background",
            format!(
                "Some steady noise (a fan or computer, most likely). Background noise set to {}.",
                pct(p.noise)
            ),
        )
    } else {
        line(
            Level::Warn,
            "Background",
            format!(
                "Loud background: your voice is only {snr:.0} dB above it. Background noise set \
                 to {}, which will cost some naturalness. Moving the mic away from the noise, \
                 or closer to you, helps more.",
                pct(p.noise)
            ),
        )
    });

    // ---- room ----
    let room_secs = m.t60.unwrap_or(0.5);
    // How echoey it *sounds* depends on the room and on the distance; the
    // gaps after words show both. Without them, go by the decay time.
    let wet = m.wet_db.unwrap_or(match room_secs {
        t if t < 0.3 => 19.0,
        t if t < 0.5 => 15.0,
        t if t < 0.75 => 12.5,
        _ => 10.0,
    });
    let how = if m.from_clap {
        format!("it rings for about {room_secs:.1} s")
    } else {
        format!("it rings for roughly {room_secs:.1} s")
    };
    // A long ring counts against the room, a short measured one for it.
    let wet = wet
        - if room_secs > 0.75 {
            1.5
        } else if m.from_clap && room_secs < 0.3 {
            -1.5
        } else {
            0.0
        };
    let (amount, room_line) = if wet >= 18.0 || (m.from_clap && room_secs < 0.25) {
        (
            0.25,
            line(
                Level::Good,
                "Room",
                "Very little echo reaches the microphone.".into(),
            ),
        )
    } else if wet >= 15.0 {
        (
            0.45,
            line(
                Level::Good,
                "Room",
                format!("Some echo ({how}). Room echo set to 45%."),
            ),
        )
    } else if wet >= 13.5 {
        (
            0.65,
            line(
                Level::Info,
                "Room",
                format!(
                    "A lively room ({how}). Room echo set to 65%. Halving your distance to \
                     the microphone would do more than the slider can."
                ),
            ),
        )
    } else {
        (
            0.85,
            line(
                Level::Warn,
                "Room",
                format!(
                    "Strong echo ({how}), and it fills the gaps between your words. Room echo \
                     set to 85%, but software can only take the edge off. Get within a hand's \
                     width of the microphone, and put something soft behind you or the mic: \
                     a duvet, a coat rack, an open wardrobe."
                ),
            ),
        )
    };
    p.room = amount;
    lines.push(room_line);

    // ---- pops ----
    let pops = count_pops(speech, p.input_gain_db);
    p.pops = match pops {
        0 => 0.3,
        1 | 2 => 0.5,
        _ => 0.8,
    };
    lines.push(if pops >= 3 {
        line(
            Level::Warn,
            "Pops",
            format!(
                "{pops} pops on P and B sounds. Pops set to 80%. A foam cover, or talking \
                 across the microphone instead of straight into it, fixes this at the source."
            ),
        )
    } else {
        line(
            Level::Good,
            "Pops",
            if pops == 0 {
                "None caught.".into()
            } else {
                format!("{pops} caught. Pops set to 50%.")
            },
        )
    });

    // ---- S sounds, level swings ----
    p.harsh_s = match m.sibilance_db {
        s if s > -1.5 => 0.6,
        s if s > -9.0 => 0.35,
        _ => 0.2,
    };
    p.leveler = match m.spread_db {
        s if s > 14.0 => 0.6,
        s if s > 8.0 => 0.45,
        _ => 0.3,
    };
    lines.push(line(
        if p.harsh_s > 0.5 {
            Level::Info
        } else {
            Level::Good
        },
        "S sounds and loudness",
        format!(
            "{} Harsh S set to {}, Level swings to {}.",
            if p.harsh_s > 0.5 {
                "Sharp S sounds."
            } else {
                "Nothing unusual."
            },
            pct(p.harsh_s),
            pct(p.leveler)
        ),
    ));

    p.room_secs = room_secs;
    p.bypass = false;
    Advice {
        params: p.sanitized(),
        room_secs,
        lines,
        failed: false,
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

    /// A clap in a room that rings for `t60` seconds, over a quiet floor.
    fn clap(t60: f32) -> Vec<f32> {
        let n = noise(144_000, 1.0, 3);
        let hiss = noise(144_000, 0.0003, 8);
        (0..144_000)
            .map(|i| {
                let t = i as f32 / FS - 0.5;
                hiss[i]
                    + if t < 0.0 {
                        0.0
                    } else {
                        0.6 * n[i] * 10f32.powf(-3.0 * t / t60)
                    }
            })
            .collect()
    }

    /// "Words": bursts of noise, each followed by the room's tail.
    fn words(t60: f32, level: f32, floor: f32) -> Vec<f32> {
        let n = noise(480_000, 1.0, 11);
        let hiss = noise(480_000, floor, 12);
        (0..480_000)
            .map(|i| {
                let t = (i as f32 / FS) % 0.9;
                let env = if t < 0.35 {
                    1.0
                } else {
                    0.6 * 10f32.powf(-3.0 * (t - 0.35) / t60)
                };
                hiss[i] + level * env * n[i]
            })
            .collect()
    }

    #[test]
    fn a_clap_gives_the_rooms_decay_time() {
        let quiet = noise(144_000, 0.0003, 1);
        for t60 in [0.3, 0.6, 0.9] {
            let got = clap_t60(
                &clap(t60),
                percentile(&levels(&voice_band(&quiet), 240), 50.0),
            )
            .expect("clap heard");
            assert!((got / t60 - 1.0).abs() < 0.2, "{t60} s measured as {got} s");
        }
        // Silence isn't a clap.
        assert_eq!(clap_t60(&quiet, -80.0), Err(false));
    }

    #[test]
    fn speech_alone_gives_a_usable_decay_time() {
        let quiet = noise(144_000, 0.0003, 1);
        for t60 in [0.5, 0.9] {
            let m = measure(&quiet, &words(t60, 0.2, 0.0003), None);
            let got = m.t60.expect("a decay time");
            assert!(
                (got / t60 - 1.0).abs() < 0.35,
                "{t60} s estimated as {got} s"
            );
            assert!(!m.from_clap);
        }
    }

    #[test]
    fn silence_is_reported_and_changes_nothing() {
        let quiet = noise(144_000, 0.0003, 1);
        let m = measure(&quiet, &noise(480_000, 0.0003, 2), None);
        assert_eq!(m.speech_db, None);
        let base = Preset::ShureSm7b.params();
        let a = advise(&m, &quiet, base);
        assert!(a.failed);
        assert_eq!(a.params, base);
    }

    #[test]
    fn advice_follows_what_was_measured() {
        let quiet = noise(144_000, 0.0003, 1);
        // Quiet voice in a quiet, live room.
        let speech = words(0.9, 0.02, 0.0003);
        let m = measure(&quiet, &speech, Some(&clap(0.9)));
        assert!(m.from_clap);
        let a = advise(&m, &speech, Preset::DynamicMic.params());
        assert!(!a.failed);
        assert!(
            a.params.input_gain_db >= 6.0,
            "gain {}",
            a.params.input_gain_db
        );
        assert!((a.room_secs - 0.9).abs() < 0.2);
        assert!(a.params.room >= 0.65, "room {}", a.params.room);

        // Same voice with a loud fan: noise removal goes up.
        let loud = noise(144_000, 0.01, 4);
        let m2 = measure(&loud, &words(0.9, 0.05, 0.01), None);
        let a2 = advise(&m2, &speech, Preset::DynamicMic.params());
        assert!(a2.params.noise > a.params.noise);

        // Clipping is called out, and never boosted.
        let mut hot = words(0.4, 0.5, 0.0003);
        hot[1000] = 1.0;
        let a3 = advise(
            &measure(&quiet, &hot, None),
            &hot,
            Preset::DynamicMic.params(),
        );
        assert_eq!(a3.lines[0].title, "Too loud going in");
        assert!(a3.params.input_gain_db <= 0.0);
    }
}
