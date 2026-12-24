// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Writes the raw and processed signals side by side to two 32-bit float WAV
//! files. Runs on its own thread; the audio thread only pushes interleaved
//! (raw, processed) sample pairs into a lock-free ring.

use crate::engine::{Shared, TakePaths};
use hound::{SampleFormat, WavSpec, WavWriter};
use ringbuf::traits::Consumer;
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
    /// `frames` when the headers were last brought up to date.
    flushed: u64,
}

/// How often the WAV headers are updated while recording, in seconds. A
/// header written only at the end means a crash, a power cut or a killed
/// session leaves a file that players see as empty.
const FLUSH_SECS: u64 = 2;

/// A WAV file can't hold more than 4 GiB; 32-bit mono at 48 kHz gets there
/// after 6 h 12 min. Long before that, the take continues in a new pair of files.
const MAX_TAKE_SECS: u64 = 6 * 3600;

pub fn recordings_dir() -> PathBuf {
    let dir = dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Phosphor Mic");
    // Flatpak creates this folder and lets us into it, but only where the
    // desktop has a Music folder set up. Elsewhere the same path exists only
    // inside the sandbox and is gone when the app closes, takes included.
    if std::path::Path::new("/.flatpak-info").exists() && !dir.is_dir() {
        if let Some(data) = dirs::data_dir() {
            return data.join("Recordings"); // ~/.var/app/<app id>/data
        }
    }
    dir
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
        flushed: 0,
    })
}

impl Take {
    fn write(&mut self, pairs: &[f32]) -> hound::Result<()> {
        for pair in pairs.as_chunks::<2>().0 {
            self.raw.write_sample(pair[0])?;
            self.processed.write_sample(pair[1])?;
            self.frames += 1;
        }
        Ok(())
    }

    /// Bring both headers up to date, so the files are valid as they stand.
    fn checkpoint(&mut self) -> hound::Result<()> {
        self.flushed = self.frames;
        self.raw.flush()?;
        self.processed.flush()
    }

    /// Close both files. `Ok(None)` means nothing had arrived from the mic,
    /// and the two empty files were removed again.
    fn finish(self) -> hound::Result<Option<TakePaths>> {
        let r1 = self.raw.finalize();
        let r2 = self.processed.finalize();
        if self.frames == 0 {
            let _ = std::fs::remove_file(&self.paths.raw);
            let _ = std::fs::remove_file(&self.paths.processed);
            return Ok(None);
        }
        r1.and(r2).map(|()| Some(self.paths))
    }
}

/// Close a take and tell the GUI how it went.
fn finish(t: Take, shared: &Shared) {
    match t.finish() {
        Ok(Some(paths)) => *shared.last_take.lock().unwrap() = Some(paths),
        Ok(None) => shared
            .set_message("Nothing was recorded: no sound arrived from the microphone.".to_string()),
        Err(e) => shared.set_message(format!("Couldn't finish recording: {e}")),
    }
}

/// Thread body. Exits when `shared.shutdown` is set.
pub fn run(mut cons: HeapCons<f32>, shared: Arc<Shared>, rate: u32) {
    let mut take: Option<Take> = None;
    // Frames in earlier parts of a very long take, for the timer.
    let mut earlier = 0u64;
    let mut buf = vec![0.0f32; 16_384];

    loop {
        let shutting_down = shared.shutdown.load(Ordering::Relaxed);
        let want = shared.recording.load(Ordering::Relaxed) && !shutting_down;

        if want && take.is_none() {
            // Whatever is in the ring already belongs to this take: between
            // takes the loop below keeps it empty.
            earlier = 0;
            match open_take(rate) {
                Ok(t) => take = Some(t),
                Err(e) => {
                    shared.set_message(format!("Couldn't start recording: {e}"));
                    shared.recording.store(false, Ordering::Relaxed);
                }
            }
        }

        // Drain (pairs: raw, processed).
        let mut failed = None;
        loop {
            let n = cons.pop_slice(&mut buf) & !1;
            if n == 0 {
                break;
            }
            let Some(t) = take.as_mut().filter(|_| failed.is_none()) else {
                continue;
            };
            failed = t.write(&buf[..n]).err();
        }
        if let Some(t) = take.as_mut() {
            if failed.is_none() && t.frames - t.flushed >= FLUSH_SECS * rate as u64 {
                failed = t.checkpoint().err();
            }
            shared
                .take_frames
                .store(earlier + t.frames, Ordering::Relaxed);
        }
        if let Some(e) = failed {
            shared.recording.store(false, Ordering::Relaxed);
            shared.paused.store(false, Ordering::Relaxed);
            if let Some(t) = take.take() {
                finish(t, &shared);
            }
            // After finish(), so this message is the one that's shown.
            shared.set_message(format!("Recording stopped: {e}"));
        }

        if take
            .as_ref()
            .is_some_and(|t| t.frames >= MAX_TAKE_SECS * rate as u64)
        {
            if let Some(t) = take.take() {
                let done = t.frames;
                finish(t, &shared);
                match open_take(rate) {
                    Ok(t) => {
                        take = Some(t);
                        earlier += done;
                    }
                    Err(e) => {
                        shared.set_message(format!("Recording stopped: {e}"));
                        shared.recording.store(false, Ordering::Relaxed);
                    }
                }
            }
        }

        // `want` was read before draining, so everything recorded up to the
        // press of Stop is in the file.
        if !want {
            if let Some(t) = take.take() {
                shared.paused.store(false, Ordering::Relaxed);
                finish(t, &shared);
            }
        }

        if shutting_down {
            return;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take_in(dir: &std::path::Path) -> Take {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let (raw, processed) = (dir.join("a raw.wav"), dir.join("a processed.wav"));
        Take {
            raw: WavWriter::create(&raw, spec).unwrap(),
            processed: WavWriter::create(&processed, spec).unwrap(),
            paths: TakePaths { raw, processed },
            frames: 0,
            flushed: 0,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phosphor-mic-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_take_cut_short_by_a_crash_is_still_playable() {
        let d = temp_dir("crash");
        let mut t = take_in(&d);
        t.write(&[0.25, -0.5].repeat(1000)).unwrap();
        t.checkpoint().unwrap();
        // The process dies here: no finalize, no destructor.
        let paths = t.paths.clone();
        std::mem::forget(t);
        for (p, want) in [(&paths.raw, 0.25f32), (&paths.processed, -0.5)] {
            let r = hound::WavReader::open(p).unwrap();
            assert_eq!(r.duration(), 1000);
            assert!(r.into_samples::<f32>().all(|s| s.unwrap() == want));
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_empty_take_leaves_no_files() {
        let d = temp_dir("empty");
        assert_eq!(take_in(&d).finish().unwrap(), None);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir_all(d).unwrap();
    }
}
