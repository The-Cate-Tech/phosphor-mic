// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Phosphor Mic — a problem-first microphone tuner for Linux.
//!
//! Usage:
//!   phosphor-mic                         open the GUI
//!   phosphor-mic --headless [--preset ID] [--input NODE] [--record] [--seconds N]
//!                                        run the virtual mic without a window
//!   phosphor-mic --process IN.wav OUT.wav [--preset ID] [--room-seconds S]
//!                                        run the chain on a file (no PipeWire)
//!   phosphor-mic --measure QUIET.wav SPEECH.wav [CLAP.wav]
//!                                        what "Tune to my room" would say about them

mod coach;
mod denoise;
mod dereverb;
mod dsp;
mod engine;
mod integrate;
mod params;
mod recorder;
mod settings;
mod theme;
mod tune;
mod ui;

use params::{Params, Preset};
use std::process::ExitCode;

pub const APP_ID: &str = "io.github.the_cate_tech.PhosphorMic";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() {
    eprintln!(
        "Phosphor Mic {VERSION}\n\n\
         Usage:\n  \
         phosphor-mic                          open the window\n  \
         phosphor-mic --headless [--preset ID] [--input NODE_NAME] [--record] [--seconds N]\n  \
         phosphor-mic --process IN.wav OUT.wav [--preset ID] [--room-seconds S]\n  \
         phosphor-mic --measure QUIET.wav SPEECH.wav [CLAP.wav]\n\n\
         Presets: {}",
        Preset::ALL
            .iter()
            .map(|p| p.id())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn check_args(args: &[String]) -> Result<(), String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--help" | "-h" | "--version" | "-V" | "--headless" | "--record" => {}
            "--preset" | "--input" | "--seconds" | "--room-seconds" => {
                if it.next().is_none_or(|v| v.starts_with("--")) {
                    return Err(format!("{a} needs a value"));
                }
            }
            "--process" => {
                if it.next().is_none() || it.next().is_none() {
                    return Err("--process needs an input and an output file".into());
                }
            }
            "--measure" => {
                if it.next().is_none() || it.next().is_none() {
                    return Err("--measure needs a quiet and a speech recording".into());
                }
                // The clap recording is optional.
                let mut rest = it.clone();
                if rest.next().is_some_and(|v| !v.starts_with("--")) {
                    it.next();
                }
            }
            _ => return Err(format!("unknown option '{a}'")),
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag_value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
    };
    // A mistyped option must not quietly open the window (or run with the
    // wrong settings), and an option that needs a value must have one.
    if let Err(e) = check_args(&args) {
        eprintln!("phosphor-mic: {e}\n");
        usage();
        return ExitCode::FAILURE;
    }
    let preset_params = || -> Result<Option<Params>, String> {
        match flag_value("--preset") {
            None => Ok(None),
            Some(id) => Preset::from_id(&id)
                .map(|p| Some(p.params()))
                .ok_or_else(|| format!("unknown preset '{id}'")),
        }
    };

    if args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("phosphor-mic {VERSION}");
        return ExitCode::SUCCESS;
    }

    if let Some(i) = args.iter().position(|a| a == "--process") {
        let (Some(inp), Some(out)) = (args.get(i + 1), args.get(i + 2)) else {
            usage();
            return ExitCode::FAILURE;
        };
        let mut params = match preset_params() {
            Ok(p) => p.unwrap_or_else(|| settings::Settings::load().effective_params()),
            Err(e) => {
                eprintln!("phosphor-mic: {e}");
                return ExitCode::FAILURE;
            }
        };
        match flag_value("--room-seconds").map(|v| v.parse::<f32>()) {
            None => {}
            Some(Ok(v)) if (0.1..=2.0).contains(&v) => params.room_secs = v,
            Some(_) => {
                eprintln!("phosphor-mic: --room-seconds needs a number from 0.1 to 2");
                return ExitCode::FAILURE;
            }
        }
        return match process_file(inp, out, params) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("phosphor-mic: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if let Some(i) = args.iter().position(|a| a == "--measure") {
        let files: Vec<&String> = args[i + 1..]
            .iter()
            .take(3)
            .take_while(|a| !a.starts_with("--"))
            .collect();
        return match measure_files(&files) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("phosphor-mic: {e}");
                ExitCode::FAILURE
            }
        };
    }

    if args.iter().any(|a| a == "--headless") {
        let mut st = settings::Settings::load();
        match preset_params() {
            Ok(Some(p)) => st.params = p,
            Ok(None) => {}
            Err(e) => {
                eprintln!("phosphor-mic: {e}");
                return ExitCode::FAILURE;
            }
        }
        if let Some(n) = flag_value("--input") {
            st.input = Some(n);
        }
        let seconds = match flag_value("--seconds").map(|v| v.parse::<f32>()) {
            None => None,
            Some(Ok(v)) if v > 0.0 => Some(v),
            Some(_) => {
                eprintln!("phosphor-mic: --seconds needs a positive number");
                return ExitCode::FAILURE;
            }
        };
        let record = args.iter().any(|a| a == "--record");
        return run_headless(st, record, seconds);
    }

    prepare_gui_environment();
    ui::run()
}

/// The AppImage's image-loader list (loaders.cache) names each loader by bare
/// file name, which gdk-pixbuf resolves against the build machine's folder.
/// On any other system that folder doesn't exist, so no SVG loader is found
/// and every symbolic icon shows as "missing image". Write a copy with
/// absolute paths into the AppImage and point GTK at it. (DECISIONS.md D-28)
fn fix_pixbuf_loaders() {
    let Some(cache) = std::env::var_os("GDK_PIXBUF_MODULE_FILE").map(std::path::PathBuf::from)
    else {
        return;
    };
    let Some(dir) = cache.parent().map(|d| d.join("loaders")) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&cache) else {
        return;
    };
    let mut changed = false;
    let fixed: String = text
        .lines()
        .map(|line| {
            let t = line.trim();
            if let Some(name) = t
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix('"'))
                .filter(|n| n.ends_with(".so") && !n.starts_with('/') && !n.contains('"'))
            {
                changed = true;
                format!("\"{}\"\n", dir.join(name).display())
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    if !changed {
        return;
    }
    // Never a shared folder like /tmp: GTK loads code from what this names.
    let Some(out_dir) = dirs::runtime_dir().or_else(dirs::cache_dir) else {
        return;
    };
    let _ = std::fs::create_dir_all(&out_dir);
    let out = out_dir.join("phosphor-mic-loaders.cache");
    if std::fs::write(&out, fixed).is_ok() {
        std::env::set_var("GDK_PIXBUF_MODULE_FILE", &out);
    }
}

/// Fix-ups that must happen before GTK starts.
fn prepare_gui_environment() {
    if std::env::var_os("APPIMAGE").is_some() {
        // linuxdeploy's GTK hook exports GTK_THEME=Adwaita:<light|dark>. That
        // overrides libadwaita's own styling, so the AppImage came up light
        // with unreadable text instead of Phosphor Modern. libadwaita apps
        // must not have GTK_THEME set. (DECISIONS.md D-28)
        std::env::remove_var("GTK_THEME");
        fix_pixbuf_loaders();
    }
    // The AppImage starts us as "AppRun.wrapped", and the hook forces X11,
    // where desktops match a window to its launcher (and so its icon) by the
    // window's class, which comes from this name. Use the app ID so the
    // window, the launcher and the icon all share one name.
    gtk::glib::set_prgname(Some(APP_ID));
}

/// Call `f` on Ctrl+C, a termination request, or the terminal/session closing.
pub fn on_stop_signal(f: impl Fn() + 'static) {
    const SIGHUP: i32 = 1;
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    let f = std::rc::Rc::new(f);
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        let f = f.clone();
        glib_unix::unix_signal_add_local(sig, move || {
            f();
            gtk::glib::ControlFlow::Continue
        });
    }
}

fn db_text(lin: f32) -> String {
    if lin < 1e-6 {
        "  -inf".into()
    } else {
        format!("{:>6.1}", dsp::lin_to_db(lin))
    }
}

/// Run the virtual mic with a one-line meter on stderr. Stops after
/// `seconds` if given, or on Ctrl+C / a termination signal. Either way any
/// recording is finished properly.
fn run_headless(st: settings::Settings, record: bool, seconds: Option<f32>) -> ExitCode {
    let eng = engine::Engine::start(st.effective_params(), st.input.clone());
    eprintln!(
        "Phosphor Mic running headless (input: {}).{}",
        st.input.as_deref().unwrap_or("system default"),
        if seconds.is_none() {
            " Ctrl+C to stop."
        } else {
            ""
        }
    );
    if record {
        eng.shared
            .recording
            .store(true, std::sync::atomic::Ordering::Relaxed);
        eprintln!("Recording to {}", recorder::recordings_dir().display());
    }
    let mut coach = coach::Coach::default();
    let started = std::time::Instant::now();
    let stop = std::rc::Rc::new(std::cell::Cell::new(false));
    on_stop_signal({
        let stop = stop.clone();
        move || stop.set(true)
    });
    let ctx = gtk::glib::MainContext::default();
    // Wakes the loop twice a second for the meter line.
    let tick = std::time::Duration::from_millis(500);
    let ticked = std::rc::Rc::new(std::cell::Cell::new(false));
    let t = ticked.clone();
    gtk::glib::timeout_add_local(tick, move || {
        t.set(true);
        gtk::glib::ControlFlow::Continue
    });
    loop {
        ctx.iteration(true);
        if stop.get() || seconds.is_some_and(|s| started.elapsed().as_secs_f32() >= s) {
            let shared = eng.shared.clone();
            drop(eng);
            eprintln!();
            if let Some(t) = shared.last_take.lock().unwrap().take() {
                eprintln!("Saved {}", t.raw.display());
                eprintln!("Saved {}", t.processed.display());
            }
            return ExitCode::SUCCESS;
        }
        if !ticked.replace(false) {
            continue;
        }
        let m = eng.shared.meters.take();
        let state = *eng.shared.input_state.lock().unwrap();
        coach.noise_off = eng.shared.params.load().noise <= 0.0;
        let tip = coach.update(&m, 0.5);
        eprint!(
            "\r{:?} in {} dBFS  out {} dBFS  noise -{:>4.1}  pops -{:>4.1}  room -{:>4.1}  s -{:>4.1}  lvl -{:>4.1}  {}  {:<60}",
            state,
            db_text(m.in_peak),
            db_text(m.out_peak),
            m.noise_gr_db,
            m.pop_gr_db,
            m.room_gr_db,
            m.s_gr_db,
            m.level_gr_db,
            if eng.shared.output_in_use.load(std::sync::atomic::Ordering::Relaxed) {
                "[in use]"
            } else {
                "[idle]  "
            },
            tip.text
        );
    }
}

/// A WAV file as mono samples, and its sample rate.
fn read_mono(inp: &str) -> Result<(Vec<f32>, u32), String> {
    let mut reader = hound::WavReader::open(inp).map_err(|e| format!("{inp}: {e}"))?;
    let spec = reader.spec();
    let ch = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => {
            let scale = (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / scale))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?
        }
    };
    let mono = interleaved
        .chunks(ch)
        .map(|f| f.iter().sum::<f32>() / ch as f32)
        .collect();
    Ok((mono, spec.sample_rate))
}

/// `--measure`: run "Tune to my room" on recordings instead of the live mic.
fn measure_files(files: &[&String]) -> Result<(), String> {
    let mut loaded = Vec::new();
    for f in files {
        let (x, rate) = read_mono(f)?;
        if rate != engine::RATE {
            return Err(format!("{f}: needs a 48000 Hz file, this one is {rate} Hz"));
        }
        loaded.push(x);
    }
    let [quiet, speech, ..] = &loaded[..] else {
        return Err("--measure needs a quiet and a speech recording".into());
    };
    let m = tune::measure(quiet, speech, loaded.get(2).map(Vec::as_slice));
    println!("{m:#?}");
    let a = tune::advise(&m, speech, Preset::DynamicMic.params());
    for l in &a.lines {
        println!("{:?}  {}: {}", l.level, l.title, l.text);
    }
    println!("{:#?}", a.params);
    Ok(())
}

fn process_file(inp: &str, out: &str, params: Params) -> Result<(), String> {
    let (mut mono, rate) = read_mono(inp)?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };

    let mut dsp = dsp::Processor::new(spec.sample_rate as f32, params);
    let mut latency = dsp.latency_samples();
    // AI noise removal runs first, as it does live. The model is 48 kHz only.
    if params.noise > 0.0 && !params.bypass {
        if spec.sample_rate == denoise::RATE {
            let mut den = denoise::Denoiser::new().map_err(|e| format!("noise model: {e}"))?;
            let pad = den.latency();
            mono.extend(std::iter::repeat_n(0.0, pad));
            let mut dry = vec![0.0; mono.len()];
            den.process(&mut mono, &mut dry, params.noise, false);
            if den.failed() {
                eprintln!("phosphor-mic: the noise model failed; continuing without it");
                mono = dry;
            }
            latency += pad;
        } else {
            eprintln!(
                "phosphor-mic: skipping AI noise removal: it needs a 48000 Hz file, this one is {} Hz",
                spec.sample_rate
            );
        }
    }
    // Then the room's echo, as it does live (its timing is set for 48 kHz).
    if params.room > 0.0 && !params.bypass && spec.sample_rate == engine::RATE {
        let mut echo = dereverb::Dereverb::new(spec.sample_rate as f32);
        mono.extend(std::iter::repeat_n(0.0, dereverb::LATENCY));
        let mut side = vec![0.0; mono.len()];
        echo.process(&mut mono, &mut side, params.room, params.room_secs, false);
        latency += dereverb::LATENCY;
    }
    mono.extend(std::iter::repeat_n(0.0, dsp.latency_samples()));
    let mut summary = dsp::BlockStats::default();
    for block in mono.chunks_mut(1024) {
        let st = dsp.process(block);
        summary.pop_onsets += st.pop_onsets;
        summary.clipped |= st.clipped;
        summary.out_peak = summary.out_peak.max(st.out_peak);
    }
    // Remove every stage's delay so the output lines up with the input.
    let aligned = &mono[latency..];

    let out_spec = hound::WavSpec {
        channels: 1,
        sample_rate: spec.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(out, out_spec).map_err(|e| format!("{out}: {e}"))?;
    for &s in aligned {
        w.write_sample(s).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    eprintln!(
        "Wrote {out} ({:.1} s, {} Hz mono). Pops caught: {}. Peak {:.1} dBFS.{}",
        aligned.len() as f32 / spec.sample_rate as f32,
        spec.sample_rate,
        summary.pop_onsets,
        dsp::lin_to_db(summary.out_peak),
        if summary.clipped {
            " Input was clipped at the source, which can't be undone."
        } else {
            ""
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check_args;

    fn check(line: &str) -> Result<(), String> {
        check_args(
            &line
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn options_are_checked() {
        assert!(check("").is_ok());
        assert!(
            check("--headless --preset sm7b --input alsa_input.x --record --seconds 5").is_ok()
        );
        assert!(check("--process in.wav out.wav --preset clean").is_ok());
        assert!(check("--headles").is_err());
        assert!(check("--headless --input --record").is_err());
        assert!(check("--process in.wav").is_err());
    }
}
