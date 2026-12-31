// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! PipeWire side. Runs its own thread with a PipeWire main loop and owns:
//!
//! * a **capture stream** pulling mono 48 kHz float from the chosen mic,
//!   running the DSP chain on PipeWire's real-time data thread;
//! * an **output stream** published as an `Audio/Source` node named
//!   "Phosphor Mic" that any app (OBS, browsers, Discord…) can pick;
//! * a **registry listener** that keeps the list of available mics fresh.
//!
//! The two streams share a node group so PipeWire drives them from the same
//! clock. A small ring buffer sits between them; the output side trims it so
//! latency can't creep up.

use crate::denoise::Denoiser;
use crate::dereverb::Dereverb;
use crate::dsp::Processor;
use crate::params::{Meters, Params, SharedParams};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{StreamFlags, StreamListener, StreamRc, StreamState};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapProd, HeapRb};
use spa::pod::Pod;
use std::cell::Cell;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const RATE: u32 = 48_000;
pub const OUTPUT_NODE_NAME: &str = "phosphor_mic";
const OUTPUT_DESCRIPTION: &str = "Phosphor Mic";
const MAX_BLOCK: usize = 8192;
/// Least audio kept in reserve between capture and output, in samples (5 ms).
/// One step of the AI model can take longer than a very small PipeWire buffer.
const MIN_RESERVE: usize = 256;
/// "Broken pipe" from errno.h, the same number on every Linux.
const EPIPE: i32 = 32;

/// The two files of one finished take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakePaths {
    pub raw: PathBuf,
    pub processed: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: u32,
    /// `node.name`, used as the stream target.
    pub name: String,
    /// Human-readable label.
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InputState {
    #[default]
    Connecting,
    Running,
    /// Connected to PipeWire, but no microphone is attached right now.
    Paused,
    Error,
    /// PipeWire itself isn't reachable. The engine keeps trying.
    NoServer,
}

/// Everything the GUI and the audio side share.
pub struct Shared {
    pub params: SharedParams,
    pub meters: Meters,
    pub devices: Mutex<Vec<Device>>,
    pub devices_gen: AtomicU64,
    pub input_state: Mutex<InputState>,
    /// True while at least one app is pulling from the Phosphor Mic node.
    pub output_in_use: AtomicBool,
    /// The AI noise remover loaded and is usable.
    pub denoise_available: AtomicBool,
    /// "Hear yourself": the result is also being played to the speakers/headphones.
    pub monitoring: AtomicBool,
    pub recording: AtomicBool,
    /// While set, a recording keeps its files open but writes nothing, so
    /// the paused stretch is simply left out of the take.
    pub paused: AtomicBool,
    /// Frames written to the current take (for the timer).
    pub take_frames: AtomicU64,
    pub last_take: Mutex<Option<TakePaths>>,
    /// One-shot message for the GUI (errors, notices).
    pub message: Mutex<Option<String>>,
    pub shutdown: AtomicBool,
    /// Raw microphone samples for "Tune to my room".
    pub probe: Mutex<Probe>,
}

/// Collects the next `want` samples straight from the microphone, before any
/// processing. The audio thread only fills space that is already there.
#[derive(Default)]
pub struct Probe {
    buf: Vec<f32>,
    want: usize,
}

impl Probe {
    /// Start collecting `samples` samples.
    pub fn start(&mut self, samples: usize) {
        self.buf = Vec::with_capacity(samples);
        self.want = samples;
    }

    /// How much has arrived, 0..=1.
    pub fn progress(&self) -> f32 {
        if self.want == 0 {
            1.0
        } else {
            self.buf.len() as f32 / self.want as f32
        }
    }

    /// Loudest sample of the last tenth of a second, for a level display.
    pub fn recent_peak(&self) -> f32 {
        let from = self.buf.len().saturating_sub(4800);
        self.buf[from..].iter().fold(0.0, |a, v| a.max(v.abs()))
    }

    /// Stop and hand over what was collected.
    pub fn take(&mut self) -> Vec<f32> {
        self.want = 0;
        std::mem::take(&mut self.buf)
    }

    fn feed(&mut self, x: &[f32]) {
        let room = self.want.saturating_sub(self.buf.len());
        // Within the reserved capacity: no allocation on the audio thread.
        self.buf.extend_from_slice(&x[..x.len().min(room)]);
    }
}

impl Shared {
    pub fn set_message(&self, m: String) {
        eprintln!("phosphor-mic: {m}");
        *self.message.lock().unwrap() = Some(m);
    }
}

/// How long to wait between attempts to reach PipeWire.
const RETRY: Duration = Duration::from_millis(1000);

enum Cmd {
    SetInput(Option<String>),
    SetMonitor(bool),
    Quit,
}

pub struct Engine {
    pub shared: Arc<Shared>,
    tx: pw::channel::Sender<Cmd>,
    pw_thread: Option<JoinHandle<()>>,
    rec_thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(params: Params, input: Option<String>) -> Engine {
        let shared = Arc::new(Shared {
            params: SharedParams::new(params),
            meters: Meters::default(),
            devices: Mutex::new(Vec::new()),
            devices_gen: AtomicU64::new(0),
            input_state: Mutex::new(InputState::Connecting),
            output_in_use: AtomicBool::new(false),
            denoise_available: AtomicBool::new(false),
            monitoring: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            take_frames: AtomicU64::new(0),
            last_take: Mutex::new(None),
            message: Mutex::new(None),
            shutdown: AtomicBool::new(false),
            probe: Mutex::new(Probe::default()),
        });

        // ~10 s of (raw, processed) pairs for the recorder, so a busy disk
        // doesn't punch a hole in the take.
        let (rec_prod, rec_cons) = HeapRb::<f32>::new(RATE as usize * 20).split();
        let rec_shared = shared.clone();
        let rec_thread = std::thread::Builder::new()
            .name("phosphor-rec".into())
            .spawn(move || crate::recorder::run(rec_cons, rec_shared, RATE))
            .expect("spawn recorder thread");

        let (tx, rx) = pw::channel::channel::<Cmd>();
        let pw_shared = shared.clone();
        let pw_thread = std::thread::Builder::new()
            .name("phosphor-pw".into())
            .spawn(move || pw_thread_main(pw_shared, rx, rec_prod, input))
            .expect("spawn pipewire thread");

        Engine {
            shared,
            tx,
            pw_thread: Some(pw_thread),
            rec_thread: Some(rec_thread),
        }
    }

    /// `None` follows the system default microphone.
    pub fn set_input(&self, node_name: Option<String>) {
        let _ = self.tx.send(Cmd::SetInput(node_name));
    }

    /// Play the processed sound to the default output too ("Hear yourself").
    pub fn set_monitor(&self, on: bool) {
        let _ = self.tx.send(Cmd::SetMonitor(on));
    }

    pub fn set_params(&self, p: &Params) {
        self.shared.params.store(p);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.recording.store(false, Ordering::Relaxed);
        self.shared.shutdown.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.pw_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.rec_thread.take() {
            let _ = t.join();
        }
    }
}

// ------------------------------------------------------------ pw thread --

/// State the capture callback needs. Lives behind a mutex so a replacement
/// capture stream (mic change) can take it over; the real-time callback only
/// ever `try_lock`s it, so it never blocks.
struct Pipeline {
    dsp: Processor,
    denoiser: Option<Denoiser>,
    denoise_on: bool,
    dereverb: Dereverb,
    dereverb_on: bool,
    /// Delays `raw` by the limiter's look-ahead, so raw and processed takes
    /// line up to the sample.
    raw_delay: Vec<f32>,
    raw_delay_pos: usize,
    out_prod: HeapProd<f32>,
    mon_prod: HeapProd<f32>,
    rec_prod: HeapProd<f32>,
    raw: Vec<f32>,
    work: Vec<f32>,
    pairs: Vec<f32>,
}

struct CaptureData {
    pipeline: Arc<Mutex<Pipeline>>,
    shared: Arc<Shared>,
}

struct OutputData {
    cons: ringbuf::HeapCons<f32>,
    scratch: Vec<f32>,
    primed: bool,
}

struct MonitorData {
    cons: Arc<Mutex<ringbuf::HeapCons<f32>>>,
    scratch: Vec<f32>,
    primed: bool,
}

struct Monitor {
    stream: StreamRc,
    _listener: StreamListener<MonitorData>,
}

/// Fill a PipeWire output buffer from a ring, padding with silence and
/// trimming the ring so latency can't build up.
///
/// The two sides run in the same cycle but in no fixed order, so a reader that
/// starts with nothing in reserve drops out the first time the order flips.
/// It therefore stays silent (`primed` is false) until a reserve has
/// gathered, at the start and after the microphone went away.
fn play_from_ring(
    stream: &pw::stream::Stream,
    cons: &mut ringbuf::HeapCons<f32>,
    scratch: &mut [f32],
    primed: &mut bool,
) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let requested = buffer.requested() as usize;
    let datas = buffer.datas_mut();
    if datas.is_empty() {
        return;
    }
    let data = &mut datas[0];
    let n = if let Some(bytes) = data.data() {
        let max = (bytes.len() / 4).min(MAX_BLOCK);
        let n = if requested > 0 {
            requested.min(max)
        } else {
            max
        };
        let reserve = n.max(MIN_RESERVE);
        // Keep latency bounded: never hold more than two reserves.
        let excess = cons.occupied_len().saturating_sub(n + reserve * 2);
        if excess > 0 {
            cons.skip(excess);
        }
        *primed = *primed || cons.occupied_len() >= n + reserve;
        let got = if *primed {
            cons.pop_slice(&mut scratch[..n])
        } else {
            0
        };
        *primed = got > 0;
        scratch[got..n].fill(0.0);
        let (frames, _) = bytes.as_chunks_mut::<4>();
        for (dst, s) in frames.iter_mut().zip(&scratch[..n]) {
            *dst = s.to_le_bytes();
        }
        n
    } else {
        0
    };
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = 4;
    *chunk.size_mut() = (n * 4) as u32;
}

struct Capture {
    stream: StreamRc,
    _listener: StreamListener<CaptureData>,
}

fn format_params() -> Vec<u8> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(1);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    info.set_position(position);
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )
    .expect("serialize format")
    .0
    .into_inner()
}

/// What a command from the GUI is handed to while connected.
type Handler = Box<dyn Fn(Cmd)>;

/// What outlives a single connection to PipeWire.
struct Session {
    pipeline: Arc<Mutex<Pipeline>>,
    /// The microphone the user picked; `None` follows the system default.
    input: Rc<RefCell<Option<String>>>,
    /// Whether "Hear yourself" is switched on.
    monitor: Rc<Cell<bool>>,
}

/// Thread body: stay connected to PipeWire until told to quit. PipeWire goes
/// away more often than one would think (package updates, `systemctl --user
/// restart pipewire`, a crash), and the virtual mic has to come back by itself.
fn pw_thread_main(
    shared: Arc<Shared>,
    mut rx: pw::channel::Receiver<Cmd>,
    rec_prod: HeapProd<f32>,
    input: Option<String>,
) {
    pw::init();

    // The AI noise remover: loading the model takes a moment, so do it here,
    // before any audio flows.
    let denoiser = match Denoiser::new() {
        Ok(d) => {
            shared.denoise_available.store(true, Ordering::Relaxed);
            Some(d)
        }
        Err(e) => {
            shared.set_message(format!("AI noise removal isn't available: {e}"));
            None
        }
    };
    let dsp = Processor::new(RATE as f32, shared.params.load());
    let session = Session {
        pipeline: Arc::new(Mutex::new(Pipeline {
            raw_delay: vec![0.0; dsp.latency_samples()],
            raw_delay_pos: 0,
            dsp,
            denoiser,
            denoise_on: false,
            dereverb: Dereverb::new(RATE as f32),
            dereverb_on: false,
            // Replaced at the start of every connection.
            mon_prod: HeapRb::new(1).split().0,
            out_prod: HeapRb::new(1).split().0,
            rec_prod,
            raw: vec![0.0; MAX_BLOCK],
            work: vec![0.0; MAX_BLOCK],
            pairs: vec![0.0; MAX_BLOCK * 2],
        })),
        input: Rc::new(RefCell::new(input)),
        monitor: Rc::new(Cell::new(false)),
    };

    let mut told = false;
    while !shared.shutdown.load(Ordering::Relaxed) {
        let (back, result) = pw_session(&shared, rx, &session);
        rx = back;
        if shared.shutdown.load(Ordering::Relaxed) {
            return;
        }
        // The connection is gone, and with it every device and link.
        *shared.input_state.lock().unwrap() = InputState::NoServer;
        shared.output_in_use.store(false, Ordering::Relaxed);
        shared.devices.lock().unwrap().clear();
        shared.devices_gen.fetch_add(1, Ordering::Relaxed);
        match result {
            Ok(()) => {
                eprintln!("phosphor-mic: lost the connection to PipeWire, reconnecting");
                told = false;
            }
            // Said once, not once a second; the window shows the state anyway.
            Err(e) if !told => {
                eprintln!("phosphor-mic: can't reach PipeWire ({e}), will keep trying");
                told = true;
            }
            Err(_) => {}
        }
        let mut waited = Duration::ZERO;
        while waited < RETRY && !shared.shutdown.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            waited += Duration::from_millis(50);
        }
    }
}

/// One connection to PipeWire, from connecting to losing it (or quitting).
/// Hands the command receiver back so the next connection can use it.
fn pw_session(
    shared: &Arc<Shared>,
    rx: pw::channel::Receiver<Cmd>,
    session: &Session,
) -> (pw::channel::Receiver<Cmd>, Result<(), pw::Error>) {
    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(m) => m,
        Err(e) => return (rx, Err(e)),
    };
    // Commands go through this slot, so the receiver can be attached (and
    // handed back) whether or not the rest of the setup works out.
    let handler: Rc<RefCell<Option<Handler>>> = Rc::new(RefCell::new(None));
    let h = handler.clone();
    let attached = rx.attach(mainloop.loop_(), move |cmd| {
        if let Some(f) = h.borrow().as_ref() {
            f(cmd);
        }
    });
    let result = pw_main(shared.clone(), &mainloop, session, &handler);
    handler.borrow_mut().take();
    (attached.deattach(), result)
}

fn pw_main(
    shared: Arc<Shared>,
    mainloop: &pw::main_loop::MainLoopRc,
    session: &Session,
    handler: &RefCell<Option<Handler>>,
) -> Result<(), pw::Error> {
    let context = pw::context::ContextRc::new(mainloop, None)?;
    let core = context.connect_rc(None)?;
    let group = format!("phosphor-mic-{}", std::process::id());

    // The core object (id 0) reporting a broken pipe means the daemon is gone.
    let ml = mainloop.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _seq, res, message| {
            if id == pw::core::PW_ID_CORE && res == -EPIPE {
                ml.quit();
            } else {
                eprintln!("phosphor-mic: PipeWire error on object {id}: {message} ({res})");
            }
        })
        .register();

    // ---- ring between capture and output (1 s max) ----
    let (out_prod, out_cons) = HeapRb::<f32>::new(RATE as usize).split();

    // ---- ring for "Hear yourself" (same size) ----
    let (mon_prod, mon_cons) = HeapRb::<f32>::new(RATE as usize).split();
    let mon_cons = Arc::new(Mutex::new(mon_cons));

    let pipeline = session.pipeline.clone();
    {
        // No stream is running yet, so nothing real-time waits for this.
        let mut pl = pipeline.lock().unwrap();
        pl.out_prod = out_prod;
        pl.mon_prod = mon_prod;
    }

    // ---- output: the virtual microphone ----
    let output = StreamRc::new(
        core.clone(),
        OUTPUT_DESCRIPTION,
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CLASS => "Audio/Source",
            *pw::keys::NODE_NAME => OUTPUT_NODE_NAME,
            *pw::keys::NODE_DESCRIPTION => OUTPUT_DESCRIPTION,
            *pw::keys::NODE_GROUP => group.as_str(),
            "node.link-group" => group.as_str(),
            *pw::keys::NODE_LATENCY => "256/48000",
            *pw::keys::AUDIO_CHANNELS => "1",
            "audio.position" => "MONO",
            "media.icon-name" => "audio-input-microphone",
        },
    )?;
    let _out_listener = output
        .add_local_listener_with_user_data(OutputData {
            cons: out_cons,
            scratch: vec![0.0; MAX_BLOCK],
            primed: false,
        })
        .process(|stream, d| play_from_ring(stream, &mut d.cons, &mut d.scratch, &mut d.primed))
        .register()?;

    let fmt = format_params();
    let mut params = [Pod::from_bytes(&fmt).expect("pod")];
    output.connect(
        spa::utils::Direction::Output,
        None,
        StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    // ---- capture: built (and rebuilt on mic change) by this closure ----
    let capture: Rc<RefCell<Option<Capture>>> = Rc::new(RefCell::new(None));
    let make_capture = {
        let core = core.clone();
        let shared = shared.clone();
        let pipeline = pipeline.clone();
        let group = group.clone();
        let capture = capture.clone();
        move |target: Option<String>| -> Result<(), pw::Error> {
            // Drop the old stream first so we never double-feed the ring.
            if let Some(old) = capture.borrow_mut().take() {
                let _ = old.stream.disconnect();
            }
            *shared.input_state.lock().unwrap() = InputState::Connecting;

            let mut props = properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Communication",
                *pw::keys::NODE_NAME => "phosphor_mic_input",
                *pw::keys::NODE_DESCRIPTION => "Phosphor Mic (input)",
                *pw::keys::NODE_GROUP => group.as_str(),
                // Same link group as the output: the session manager will never
                // wire Phosphor Mic back into its own input (no feedback loop).
                "node.link-group" => group.as_str(),
                *pw::keys::NODE_LATENCY => "256/48000",
                *pw::keys::NODE_ALWAYS_PROCESS => "true",
                *pw::keys::AUDIO_CHANNELS => "1",
            };
            if let Some(t) = target.as_deref() {
                props.insert("target.object", t);
            }
            let stream = StreamRc::new(core.clone(), "Phosphor Mic (input)", props)?;
            let st_shared = shared.clone();
            let listener = stream
                .add_local_listener_with_user_data(CaptureData {
                    pipeline: pipeline.clone(),
                    shared: shared.clone(),
                })
                .state_changed(move |_, _, _old, new| {
                    let s = match new {
                        StreamState::Streaming => InputState::Running,
                        StreamState::Paused => InputState::Paused,
                        StreamState::Error(e) => {
                            st_shared.set_message(format!("Microphone stream error: {e}"));
                            InputState::Error
                        }
                        _ => InputState::Connecting,
                    };
                    *st_shared.input_state.lock().unwrap() = s;
                })
                .process(|stream, d| {
                    let Some(mut buffer) = stream.dequeue_buffer() else {
                        return;
                    };
                    let datas = buffer.datas_mut();
                    if datas.is_empty() {
                        return;
                    }
                    let data = &mut datas[0];
                    let size = data.chunk().size() as usize;
                    let Some(bytes) = data.data() else { return };
                    let n = (size.min(bytes.len()) / 4).min(MAX_BLOCK);
                    // Never block the real-time thread.
                    let Ok(mut guard) = d.pipeline.try_lock() else {
                        return;
                    };
                    let pl = &mut *guard;
                    let (frames, _) = bytes.as_chunks::<4>();
                    for (dst, src) in pl.raw[..n].iter_mut().zip(frames) {
                        *dst = f32::from_le_bytes(*src);
                    }
                    pl.work[..n].copy_from_slice(&pl.raw[..n]);
                    let params = d.shared.params.load();
                    // Measure the mic before anything touches it.
                    let mut in_peak = 0.0f32;
                    for v in &pl.raw[..n] {
                        in_peak = in_peak.max(v.abs());
                    }
                    if let Ok(mut probe) = d.shared.probe.try_lock() {
                        probe.feed(&pl.raw[..n]);
                    }
                    // AI noise removal first, so the rest of the chain works on
                    // a clean voice. `raw` becomes the equally delayed dry copy.
                    let mut noise_gr = 0.0;
                    let want = params.noise > 0.0;
                    if let Some(den) = pl.denoiser.as_mut().filter(|_| want) {
                        if !pl.denoise_on {
                            den.reset();
                            pl.denoise_on = true;
                        }
                        noise_gr = den.process(
                            &mut pl.work[..n],
                            &mut pl.raw[..n],
                            params.noise,
                            params.bypass,
                        );
                    } else {
                        pl.denoise_on = false;
                    }
                    // Then the room's echo inside words. It delays `raw` to match.
                    let mut echo_gr = 0.0;
                    if params.room > 0.0 {
                        if !pl.dereverb_on {
                            pl.dereverb.reset();
                            pl.dereverb_on = true;
                        }
                        echo_gr = pl.dereverb.process(
                            &mut pl.work[..n],
                            &mut pl.raw[..n],
                            params.room,
                            params.room_secs,
                            params.bypass,
                        );
                    } else {
                        pl.dereverb_on = false;
                    }
                    for v in &mut pl.raw[..n] {
                        std::mem::swap(v, &mut pl.raw_delay[pl.raw_delay_pos]);
                        pl.raw_delay_pos = (pl.raw_delay_pos + 1) % pl.raw_delay.len();
                    }
                    pl.dsp.set_params(params);
                    let mut stats = pl.dsp.process(&mut pl.work[..n]);
                    stats.in_peak = in_peak;
                    stats.clipped = in_peak >= 0.999;
                    if pl.denoiser.as_ref().is_some_and(Denoiser::failed) {
                        // It passes the sound through untouched from here on.
                        d.shared.denoise_available.store(false, Ordering::Relaxed);
                    }
                    stats.noise_gr_db = if params.bypass { 0.0 } else { noise_gr };
                    if !params.bypass {
                        stats.room_gr_db = stats.room_gr_db.max(echo_gr);
                    }
                    d.shared.meters.publish(&stats);
                    let _ = pl.out_prod.push_slice(&pl.work[..n]);
                    if d.shared.monitoring.load(Ordering::Relaxed) {
                        let _ = pl.mon_prod.push_slice(&pl.work[..n]);
                    }
                    if d.shared.recording.load(Ordering::Relaxed)
                        && !d.shared.paused.load(Ordering::Relaxed)
                    {
                        for i in 0..n {
                            pl.pairs[2 * i] = pl.raw[i];
                            pl.pairs[2 * i + 1] = pl.work[i];
                        }
                        let _ = pl.rec_prod.push_slice(&pl.pairs[..2 * n]);
                    }
                })
                .register()?;

            let fmt = format_params();
            let mut params = [Pod::from_bytes(&fmt).expect("pod")];
            stream.connect(
                spa::utils::Direction::Input,
                None,
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
                &mut params,
            )?;
            *capture.borrow_mut() = Some(Capture {
                stream,
                _listener: listener,
            });
            Ok(())
        }
    };
    let make_capture = Rc::new(make_capture);
    make_capture(session.input.borrow().clone())?;

    // ---- device list + "is any app using us?" ----
    // A stream reports "running" even with nothing attached, so instead we
    // watch the registry for links whose output is the Phosphor Mic node.
    #[derive(Default)]
    struct Watch {
        our_node: Option<u32>,
        // link id -> output node id
        links: std::collections::HashMap<u32, u32>,
    }
    impl Watch {
        fn in_use(&self) -> bool {
            self.our_node
                .is_some_and(|n| self.links.values().any(|&out| out == n))
        }
    }
    let watch = Rc::new(RefCell::new(Watch::default()));
    let registry = core.get_registry_rc()?;
    let reg_shared = shared.clone();
    let rm_shared = shared.clone();
    let reg_watch = watch.clone();
    let rm_watch = watch.clone();
    let _reg_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(props) = g.props else { return };
            match g.type_ {
                pw::types::ObjectType::Link => {
                    let out = props
                        .get("link.output.node")
                        .and_then(|v| v.parse::<u32>().ok());
                    if let Some(out) = out {
                        let mut w = reg_watch.borrow_mut();
                        w.links.insert(g.id, out);
                        reg_shared
                            .output_in_use
                            .store(w.in_use(), Ordering::Relaxed);
                    }
                }
                pw::types::ObjectType::Node => {
                    let class = props.get("media.class").unwrap_or_default();
                    let name = props.get("node.name").unwrap_or_default().to_string();
                    if name == OUTPUT_NODE_NAME {
                        let mut w = reg_watch.borrow_mut();
                        w.our_node = Some(g.id);
                        reg_shared
                            .output_in_use
                            .store(w.in_use(), Ordering::Relaxed);
                        return;
                    }
                    // Any kind of source: hardware, Bluetooth, or virtual.
                    if !class.starts_with("Audio/Source") || name.is_empty() {
                        return;
                    }
                    let description = props
                        .get("node.description")
                        .or_else(|| props.get("node.nick"))
                        .unwrap_or(&name)
                        .to_string();
                    let mut list = reg_shared.devices.lock().unwrap();
                    list.retain(|d| d.id != g.id);
                    list.push(Device {
                        id: g.id,
                        name,
                        description,
                    });
                    list.sort_by(|a, b| a.description.cmp(&b.description));
                    reg_shared.devices_gen.fetch_add(1, Ordering::Relaxed);
                }
                _ => {}
            }
        })
        .global_remove(move |id| {
            {
                let mut w = rm_watch.borrow_mut();
                if w.links.remove(&id).is_some() || w.our_node == Some(id) {
                    if w.our_node == Some(id) {
                        w.our_node = None;
                    }
                    rm_shared.output_in_use.store(w.in_use(), Ordering::Relaxed);
                }
            }
            let mut list = rm_shared.devices.lock().unwrap();
            let before = list.len();
            list.retain(|d| d.id != id);
            if list.len() != before {
                rm_shared.devices_gen.fetch_add(1, Ordering::Relaxed);
            }
        })
        .register();

    // ---- "Hear yourself": a playback stream made and dropped on demand ----
    let monitor: Rc<RefCell<Option<Monitor>>> = Rc::new(RefCell::new(None));
    let set_monitor = {
        let core = core.clone();
        let shared = shared.clone();
        let monitor = monitor.clone();
        let group = group.clone();
        move |on: bool| -> Result<(), pw::Error> {
            if let Some(old) = monitor.borrow_mut().take() {
                let _ = old.stream.disconnect();
            }
            shared.monitoring.store(false, Ordering::Relaxed);
            if !on {
                return Ok(());
            }
            let mut props = properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Playback",
                *pw::keys::MEDIA_ROLE => "Communication",
                *pw::keys::NODE_NAME => "phosphor_mic_monitor",
                *pw::keys::NODE_DESCRIPTION => "Phosphor Mic (hear yourself)",
                *pw::keys::NODE_GROUP => group.as_str(),
                *pw::keys::NODE_LATENCY => "256/48000",
                *pw::keys::AUDIO_CHANNELS => "1",
            };
            // For tests: send the monitor somewhere other than the default output.
            if let Ok(t) = std::env::var("PHOSPHOR_MIC_MONITOR_TARGET") {
                props.insert("target.object", t.as_str());
            }
            let stream = StreamRc::new(core.clone(), "Phosphor Mic (hear yourself)", props)?;
            let listener = stream
                .add_local_listener_with_user_data(MonitorData {
                    cons: mon_cons.clone(),
                    scratch: vec![0.0; MAX_BLOCK],
                    primed: false,
                })
                .process(|stream, d| {
                    // The ring is only ever held this briefly, by this thread.
                    if let Ok(mut cons) = d.cons.try_lock() {
                        play_from_ring(stream, &mut cons, &mut d.scratch, &mut d.primed);
                    }
                })
                .register()?;
            let fmt = format_params();
            let mut params = [Pod::from_bytes(&fmt).expect("pod")];
            stream.connect(
                spa::utils::Direction::Output,
                None,
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
                &mut params,
            )?;
            *monitor.borrow_mut() = Some(Monitor {
                stream,
                _listener: listener,
            });
            shared.monitoring.store(true, Ordering::Relaxed);
            Ok(())
        }
    };

    // "Hear yourself" was on when the last connection broke.
    if session.monitor.get() {
        if let Err(e) = set_monitor(true) {
            shared.set_message(format!("Couldn't start listening: {e}"));
        }
    }

    // ---- commands from the GUI ----
    let ml = mainloop.clone();
    let cmd_shared = shared.clone();
    let mc = make_capture.clone();
    let input = session.input.clone();
    let want_monitor = session.monitor.clone();
    *handler.borrow_mut() = Some(Box::new(move |cmd| match cmd {
        Cmd::SetInput(target) => {
            *input.borrow_mut() = target.clone();
            if let Err(e) = mc(target) {
                *cmd_shared.input_state.lock().unwrap() = InputState::Error;
                cmd_shared.set_message(format!("Couldn't open that microphone: {e}"));
            }
        }
        Cmd::SetMonitor(on) => {
            want_monitor.set(on);
            if let Err(e) = set_monitor(on) {
                want_monitor.set(false);
                cmd_shared.set_message(format!("Couldn't start listening: {e}"));
            }
        }
        Cmd::Quit => ml.quit(),
    }));

    mainloop.run();

    if let Some(c) = capture.borrow_mut().take() {
        let _ = c.stream.disconnect();
    }
    if let Some(m) = monitor.borrow_mut().take() {
        let _ = m.stream.disconnect();
    }
    let _ = output.disconnect();
    Ok(())
}
