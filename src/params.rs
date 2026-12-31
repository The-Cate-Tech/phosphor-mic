// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! User-facing settings and the lock-free bridge that hands them to the
//! real-time audio thread.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Every knob the user can turn. Amount knobs are 0.0..=1.0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    /// Digital gain before processing, in dB (-12..=+24).
    pub input_gain_db: f32,
    /// Low-cut corner for rumble/handling noise, in Hz (40..=160).
    pub rumble_hz: f32,
    /// AI background-noise removal amount (DeepFilterNet). 0 turns it off;
    /// any other value adds about 40 ms of delay.
    pub noise: f32,
    /// Plosive ("P"/"B" pop) suppression amount.
    pub pops: f32,
    /// Room echo reduction amount: inside words (dereverb.rs) and between
    /// them (downward expansion).
    pub room: f32,
    /// How long the room rings, in seconds (the time its echo takes to fall
    /// by 60 dB). Measured by "Tune to my room"; 0.5 until then.
    pub room_secs: f32,
    /// Sibilance ("harsh S") reduction amount.
    pub harsh_s: f32,
    /// Level-swing smoothing amount (compressor with auto make-up).
    pub leveler: f32,
    /// Gain after processing, in dB (-12..=+12). A limiter always follows.
    pub output_gain_db: f32,
    /// A/B: when true the signal passes through with input gain only.
    pub bypass: bool,
}

impl Default for Params {
    fn default() -> Self {
        Preset::DynamicMic.params()
    }
}

impl Params {
    /// Clamp every field into its legal range (protects against hand-edited
    /// settings files).
    pub fn sanitized(mut self) -> Self {
        fn c(v: f32, lo: f32, hi: f32, def: f32) -> f32 {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        }
        self.input_gain_db = c(self.input_gain_db, -12.0, 24.0, 0.0);
        self.rumble_hz = c(self.rumble_hz, 40.0, 160.0, 80.0);
        self.noise = c(self.noise, 0.0, 1.0, 0.0);
        self.pops = c(self.pops, 0.0, 1.0, 0.5);
        self.room = c(self.room, 0.0, 1.0, 0.4);
        self.room_secs = c(self.room_secs, 0.1, 2.0, 0.5);
        self.harsh_s = c(self.harsh_s, 0.0, 1.0, 0.3);
        self.leveler = c(self.leveler, 0.0, 1.0, 0.4);
        self.output_gain_db = c(self.output_gain_db, -12.0, 12.0, 0.0);
        self
    }
}

/// Starting points per microphone type. These are deliberately moderate;
/// the user is expected to adjust by ear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    ShureSm7b,
    DynamicMic,
    CondenserMic,
    ShotgunIndoors,
    Clean,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::ShureSm7b,
        Preset::DynamicMic,
        Preset::CondenserMic,
        Preset::ShotgunIndoors,
        Preset::Clean,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::ShureSm7b => "Shure SM7B",
            Preset::DynamicMic => "Dynamic mic (generic)",
            Preset::CondenserMic => "Condenser / USB mic",
            Preset::ShotgunIndoors => "Shotgun mic indoors",
            Preset::Clean => "Clean (everything off)",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Preset::ShureSm7b => "sm7b",
            Preset::DynamicMic => "dynamic",
            Preset::CondenserMic => "condenser",
            Preset::ShotgunIndoors => "shotgun",
            Preset::Clean => "clean",
        }
    }

    pub fn from_id(id: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn params(self) -> Params {
        let base = Params {
            input_gain_db: 0.0,
            rumble_hz: 80.0,
            noise: 0.5,
            pops: 0.5,
            room: 0.4,
            room_secs: 0.5,
            harsh_s: 0.3,
            leveler: 0.4,
            output_gain_db: 0.0,
            bypass: false,
        };
        match self {
            // Quiet dynamic, proximity effect, often used without its foam.
            Preset::ShureSm7b => Params {
                input_gain_db: 6.0,
                rumble_hz: 90.0,
                pops: 0.7,
                room: 0.35,
                harsh_s: 0.25,
                leveler: 0.5,
                ..base
            },
            Preset::DynamicMic => base,
            // Hears more room and more sibilance, fewer pops.
            Preset::CondenserMic => Params {
                rumble_hz: 80.0,
                pops: 0.4,
                room: 0.6,
                harsh_s: 0.45,
                leveler: 0.4,
                ..base
            },
            // Distant pickup in a reflective room: lean on the expander.
            Preset::ShotgunIndoors => Params {
                input_gain_db: 3.0,
                rumble_hz: 110.0,
                noise: 0.7,
                pops: 0.2,
                room: 0.8,
                harsh_s: 0.35,
                leveler: 0.55,
                ..base
            },
            Preset::Clean => Params {
                rumble_hz: 40.0,
                noise: 0.0,
                pops: 0.0,
                room: 0.0,
                harsh_s: 0.0,
                leveler: 0.0,
                ..base
            },
        }
    }
}

/// Lock-free parameter mailbox. The GUI stores, the audio thread loads.
/// f32 values travel as their bit patterns in `AtomicU32`s.
pub struct SharedParams {
    fields: [AtomicU32; 9],
    bypass: AtomicBool,
}

impl SharedParams {
    pub fn new(p: Params) -> Self {
        let s = SharedParams {
            fields: Default::default(),
            bypass: AtomicBool::new(false),
        };
        s.store(&p);
        s
    }

    pub fn store(&self, p: &Params) {
        let p = p.sanitized();
        let vals = [
            p.input_gain_db,
            p.rumble_hz,
            p.pops,
            p.room,
            p.harsh_s,
            p.leveler,
            p.output_gain_db,
            p.noise,
            p.room_secs,
        ];
        for (slot, v) in self.fields.iter().zip(vals) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        self.bypass.store(p.bypass, Ordering::Relaxed);
    }

    pub fn load(&self) -> Params {
        let f = |i: usize| f32::from_bits(self.fields[i].load(Ordering::Relaxed));
        Params {
            input_gain_db: f(0),
            rumble_hz: f(1),
            pops: f(2),
            room: f(3),
            harsh_s: f(4),
            leveler: f(5),
            output_gain_db: f(6),
            noise: f(7),
            room_secs: f(8),
            bypass: self.bypass.load(Ordering::Relaxed),
        }
    }
}

/// Meter values published by the audio thread. Peaks/reductions are
/// "max since last read": the GUI swaps them back to zero when it reads.
/// All stored values are non-negative f32 bit patterns, so `fetch_max` on
/// the raw bits orders them correctly.
#[derive(Default)]
pub struct Meters {
    pub in_peak: AtomicU32,
    pub out_peak: AtomicU32,
    pub noise_gr_db: AtomicU32,
    pub pop_gr_db: AtomicU32,
    pub room_gr_db: AtomicU32,
    pub s_gr_db: AtomicU32,
    pub level_gr_db: AtomicU32,
    /// Recent speech level in dBFS, stored as a positive number of dB below
    /// full scale (so it fits the non-negative convention).
    pub speech_below_fs_db: AtomicU32,
    pub clip_events: AtomicU32,
    pub pop_events: AtomicU32,
    /// Audio blocks since the last read; 0 means no new audio arrived.
    pub blocks: AtomicU32,
}

impl Meters {
    pub fn publish(&self, s: &crate::dsp::BlockStats) {
        let mx = |a: &AtomicU32, v: f32| {
            a.fetch_max(v.max(0.0).to_bits(), Ordering::Relaxed);
        };
        mx(&self.in_peak, s.in_peak);
        mx(&self.out_peak, s.out_peak);
        mx(&self.noise_gr_db, s.noise_gr_db);
        mx(&self.pop_gr_db, s.pop_gr_db);
        mx(&self.room_gr_db, s.room_gr_db);
        mx(&self.s_gr_db, s.s_gr_db);
        mx(&self.level_gr_db, s.level_gr_db);
        self.speech_below_fs_db
            .store((-s.speech_db).max(0.0).to_bits(), Ordering::Relaxed);
        if s.clipped {
            self.clip_events.fetch_add(1, Ordering::Relaxed);
        }
        self.pop_events.fetch_add(s.pop_onsets, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
    }

    /// Read-and-reset snapshot for the GUI.
    pub fn take(&self) -> MeterSnapshot {
        let t = |a: &AtomicU32| f32::from_bits(a.swap(0, Ordering::Relaxed));
        MeterSnapshot {
            in_peak: t(&self.in_peak),
            out_peak: t(&self.out_peak),
            noise_gr_db: t(&self.noise_gr_db),
            pop_gr_db: t(&self.pop_gr_db),
            room_gr_db: t(&self.room_gr_db),
            s_gr_db: t(&self.s_gr_db),
            level_gr_db: t(&self.level_gr_db),
            speech_db: -f32::from_bits(self.speech_below_fs_db.load(Ordering::Relaxed)),
            clip_events: self.clip_events.swap(0, Ordering::Relaxed),
            pop_events: self.pop_events.swap(0, Ordering::Relaxed),
            blocks: self.blocks.swap(0, Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MeterSnapshot {
    pub in_peak: f32,
    pub out_peak: f32,
    pub noise_gr_db: f32,
    pub pop_gr_db: f32,
    pub room_gr_db: f32,
    pub s_gr_db: f32,
    pub level_gr_db: f32,
    pub speech_db: f32,
    pub clip_events: u32,
    pub pop_events: u32,
    pub blocks: u32,
}
