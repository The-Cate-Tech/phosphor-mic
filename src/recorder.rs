// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Writes the raw and processed signals side by side to two 32-bit float WAV
//! files. Runs on its own thread; the audio thread only pushes interleaved
//! (raw, processed) sample pairs into a lock-free ring.

use crate::engine::{Shared, TakePaths};
use hound::{SampleFormat, WavSpec, WavWriter};
use ringbuf::traits::{Consumer, Observer};
use ringbuf::HeapCons;
use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

type Writer = WavWriter<BufWriter<File>>;

struct Take {
    raw: Writer,
    processed: Writer,
    paths: TakePaths,
    frames: u64,
}

pub fn recordings_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Phosphor Mic")
}

fn open_take(rate: u32) -> std::io::Result<Take> {
    let dir = recordings_dir();
    std::fs::create_dir_all(&dir)?;
    let mut stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string();
    // Two takes started within the same second must not overwrite each other.
    let base = stamp.clone();
    let mut n = 2;
    while dir.join(format!("{stamp} raw.wav")).exists()
        || dir.join(format!("{stamp} processed.wav")).exists()
    {
        stamp = format!("{base} ({n})");
        n += 1;
    }
    let spec = WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let raw_path = dir.join(format!("{stamp} raw.wav"));
    let proc_path = dir.join(format!("{stamp} processed.wav"));
    let raw = WavWriter::create(&raw_path, spec).map_err(std::io::Error::other)?;
    let processed = WavWriter::create(&proc_path, spec).map_err(std::io::Error::other)?;
    Ok(Take {
        raw,
        processed,
        paths: TakePaths {
            raw: raw_path,
            processed: proc_path,
        },
        frames: 0,
    })
}

/// Thread body. Exits when `shared.shutdown` is set.
pub fn run(mut cons: HeapCons<f32>, shared: Arc<Shared>, rate: u32) {
    let mut take: Option<Take> = None;
    let mut buf = vec![0.0f32; 16_384];

    loop {
        let shutting_down = shared.shutdown.load(Ordering::Relaxed);
        let want = shared.recording.load(Ordering::Relaxed) && !shutting_down;

        if want && take.is_none() {
            // Drop anything stale from a previous take.
            let stale = cons.occupied_len();
            cons.skip(stale);
            shared.take_frames.store(0, Ordering::Relaxed);
            match open_take(rate) {
                Ok(t) => take = Some(t),
                Err(e) => {
                    shared.set_message(format!("Couldn't start recording: {e}"));
                    shared.recording.store(false, Ordering::Relaxed);
                }
            }
        }

        // Drain (pairs: raw, processed).
        loop {
            let n = cons.pop_slice(&mut buf) & !1;
            if n == 0 {
                break;
            }
            if let Some(t) = take.as_mut() {
                let mut failed = None;
                for pair in buf[..n].as_chunks::<2>().0 {
                    if let Err(e) = t.raw.write_sample(pair[0]) {
                        failed = Some(e);
                        break;
                    }
                    if let Err(e) = t.processed.write_sample(pair[1]) {
                        failed = Some(e);
                        break;
                    }
                }
                t.frames += (n / 2) as u64;
                shared.take_frames.store(t.frames, Ordering::Relaxed);
                if let Some(e) = failed {
                    shared.set_message(format!("Recording stopped: {e}"));
                    shared.recording.store(false, Ordering::Relaxed);
                    break;
                }
            }
        }

        if !shared.recording.load(Ordering::Relaxed) || shutting_down {
            shared.paused.store(false, Ordering::Relaxed);
            if let Some(t) = take.take() {
                let paths = t.paths.clone();
                let r1 = t.raw.finalize();
                let r2 = t.processed.finalize();
                match r1.and(r2) {
                    Ok(()) => {
                        *shared.last_take.lock().unwrap() = Some(paths);
                    }
                    Err(e) => shared.set_message(format!("Couldn't finish recording: {e}")),
                }
            }
        }

        if shutting_down {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}
