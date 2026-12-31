// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! GTK4 + libadwaita window. Problem-first: one slider per thing you hear,
//! live meters, an A/B switch, a coach line, and a record button.

use crate::coach::{Coach, Level};
use crate::dsp::lin_to_db;
use crate::engine::{Device, Engine, InputState, TakePaths};
use crate::integrate;
use crate::params::{Params, Preset};
use crate::recorder::recordings_dir;
use crate::settings::{Settings, UserPreset};
use crate::theme::{Look, Themer};
use crate::{APP_ID, VERSION};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

mod wizard;

const POLL_MS: u64 = 50;
const CREDIT: &str = concat!(
    "Phosphor Mic ",
    env!("CARGO_PKG_VERSION"),
    "  ·  By Dennis Godowsky, a.k.a. Cate-Tech"
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Knob {
    InputGain,
    Rumble,
    Noise,
    Pops,
    Room,
    HarshS,
    Leveler,
    OutputGain,
}

impl Knob {
    fn get(self, p: &Params) -> f64 {
        (match self {
            Knob::InputGain => p.input_gain_db,
            Knob::Rumble => p.rumble_hz,
            Knob::Noise => p.noise * 100.0,
            Knob::Pops => p.pops * 100.0,
            Knob::Room => p.room * 100.0,
            Knob::HarshS => p.harsh_s * 100.0,
            Knob::Leveler => p.leveler * 100.0,
            Knob::OutputGain => p.output_gain_db,
        }) as f64
    }

    fn set(self, p: &mut Params, v: f64) {
        let v = v as f32;
        match self {
            Knob::InputGain => p.input_gain_db = v,
            Knob::Rumble => p.rumble_hz = v,
            Knob::Noise => p.noise = v / 100.0,
            Knob::Pops => p.pops = v / 100.0,
            Knob::Room => p.room = v / 100.0,
            Knob::HarshS => p.harsh_s = v / 100.0,
            Knob::Leveler => p.leveler = v / 100.0,
            Knob::OutputGain => p.output_gain_db = v,
        }
    }

    fn readout(self, v: f64) -> String {
        match self {
            // Not "+0" or "-0".
            Knob::InputGain | Knob::OutputGain if v.round() == 0.0 => "0 dB".into(),
            Knob::InputGain | Knob::OutputGain => format!("{v:+.0} dB"),
            Knob::Rumble => format!("{v:.0} Hz"),
            _ => {
                if v < 0.5 {
                    "off".into()
                } else {
                    format!("{v:.0}%")
                }
            }
        }
    }
}

/// One row of the "Starting point" list: a built-in or a user preset.
#[derive(Clone)]
enum PresetEntry {
    Builtin(Preset),
    User(UserPreset),
}

impl PresetEntry {
    fn id(&self) -> String {
        match self {
            PresetEntry::Builtin(p) => p.id().into(),
            PresetEntry::User(u) => format!("user:{}", u.name),
        }
    }
    fn label(&self) -> String {
        match self {
            PresetEntry::Builtin(p) => p.label().into(),
            PresetEntry::User(u) => format!("{} (yours)", u.name),
        }
    }
    fn params(&self) -> Params {
        match self {
            PresetEntry::Builtin(p) => p.params(),
            PresetEntry::User(u) => u.params,
        }
    }
}

fn fmt_time(frames: u64) -> String {
    let s = frames / crate::engine::RATE as u64;
    if s < 3600 {
        format!("{:02}:{:02}", s / 60, s % 60)
    } else {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    }
}

/// `~/Music/Phosphor Mic` instead of `/home/someone/Music/Phosphor Mic`.
fn home_relative(p: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|h| p.strip_prefix(h).ok().map(|r| r.to_path_buf())) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// A toast with plain text. Toasts read their title as markup by default, so a
/// preset called "R&B" or an error with a "<" in it would show up empty.
fn toast(title: &str) -> adw::Toast {
    adw::Toast::builder().title(title).use_markup(false).build()
}

fn toast_with_button(title: &str, button: &str, seconds: u32) -> adw::Toast {
    let t = toast(title);
    t.set_button_label(Some(button));
    t.set_timeout(seconds);
    t
}

/// The names shown for the microphones. Two of the same model have the same
/// description, so those get their device name added to tell them apart.
fn device_labels(list: &[Device]) -> Vec<String> {
    list.iter()
        .map(|d| {
            if list
                .iter()
                .any(|o| o.id != d.id && o.description == d.description)
            {
                format!("{} ({})", d.description, d.name)
            } else {
                d.description.clone()
            }
        })
        .collect()
}

struct KnobWidgets {
    knob: Knob,
    scale: gtk::Scale,
    value: gtk::Label,
    activity: Option<gtk::Label>,
}

struct Meter {
    bar: gtk::LevelBar,
    readout: gtk::Label,
    shown: Cell<f64>,
}

impl Meter {
    fn new() -> (Meter, gtk::Box) {
        let bar = gtk::LevelBar::for_interval(0.0, 1.0);
        bar.add_css_class("phosphor-meter");
        bar.set_size_request(230, -1);
        bar.set_valign(gtk::Align::Center);
        for name in [
            gtk::LEVEL_BAR_OFFSET_LOW,
            gtk::LEVEL_BAR_OFFSET_HIGH,
            gtk::LEVEL_BAR_OFFSET_FULL,
        ] {
            bar.remove_offset_value(Some(name));
        }
        // -60..0 dBFS mapped to 0..1: green to -9, amber to -0.5, red above.
        bar.add_offset_value("phos-ok", 0.85);
        bar.add_offset_value("phos-hot", 0.99);
        bar.add_offset_value("phos-clip", 1.0);
        let readout = gtk::Label::new(Some("−∞"));
        readout.add_css_class("phosphor-readout");
        readout.set_width_chars(7);
        readout.set_xalign(1.0);
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        b.set_halign(gtk::Align::End);
        b.append(&bar);
        b.append(&readout);
        (
            Meter {
                bar,
                readout,
                shown: Cell::new(0.0),
            },
            b,
        )
    }

    fn update(&self, peak: f32) {
        let db = lin_to_db(peak);
        let target = ((db as f64 + 60.0) / 60.0).clamp(0.0, 1.0);
        // Instant rise, gentle fall.
        let v = target.max(self.shown.get() - 0.025);
        self.shown.set(v);
        self.bar.set_value(v);
        if v <= 0.0001 {
            self.readout.set_text("−∞");
        } else {
            self.readout.set_text(&format!("{:.0} dB", v * 60.0 - 60.0));
        }
    }
}

struct Ui {
    themer: Themer,
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    banner: adw::Banner,
    menu_banner: adw::Banner,
    engine: RefCell<Option<Engine>>,
    settings: RefCell<Settings>,
    dirty: Cell<bool>,
    updating: Cell<bool>,
    knobs: Vec<KnobWidgets>,
    input_model: gtk::StringList,
    input_row: adw::ComboRow,
    input_names: RefCell<Vec<Option<String>>>,
    denoise_was_ok: Cell<bool>,
    devices_gen: Cell<u64>,
    preset_row: adw::ComboRow,
    preset_model: gtk::StringList,
    preset_entries: RefCell<Vec<PresetEntry>>,
    tune_row: adw::ActionRow,
    tune_btn: gtk::Button,
    processing_row: adw::SwitchRow,
    monitor_row: adw::SwitchRow,
    monitor_mismatch: Cell<u32>,
    status_row: adw::ActionRow,
    coach_row: adw::ActionRow,
    coach_icon: gtk::Box,
    coach: RefCell<Coach>,
    in_meter: Meter,
    out_meter: Meter,
    record_btn: gtk::Button,
    pause_btn: gtk::ToggleButton,
    rec_label: gtk::Label,
    last_take: RefCell<Option<TakePaths>>,
    app: adw::Application,
}

pub fn run() -> ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        // Single instance: a second launch just raises the window.
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        build(app);
    });
    let code = app.run_with_args::<&str>(&[]);
    if code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn knob_row(
    title: &str,
    subtitle: &str,
    knob: Knob,
    range: (f64, f64, f64),
    with_activity: bool,
) -> (adw::ActionRow, KnobWidgets) {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .subtitle_lines(3)
        .build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, range.2);
    scale.set_draw_value(false);
    scale.set_width_request(170);
    scale.set_valign(gtk::Align::Center);
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    // GTK sliders react to the mouse wheel, so scrolling down the window would
    // change whatever slider passes under the pointer. Without this controller
    // the wheel just scrolls the page.
    for c in scale.observe_controllers().snapshot() {
        if let Ok(c) = c.downcast::<gtk::EventControllerScroll>() {
            scale.remove_controller(&c);
        }
    }
    let value = gtk::Label::new(None);
    value.add_css_class("phosphor-readout");
    value.set_width_chars(7);
    value.set_xalign(1.0);
    let activity = with_activity.then(|| {
        let l = gtk::Label::new(None);
        l.add_css_class("phosphor-activity");
        l.set_width_chars(6);
        l.set_xalign(1.0);
        l.set_tooltip_text(Some("How much this stage is turning down right now"));
        l
    });
    if let Some(a) = &activity {
        row.add_suffix(a);
    }
    row.add_suffix(&scale);
    row.add_suffix(&value);
    (
        row,
        KnobWidgets {
            knob,
            scale,
            value,
            activity,
        },
    )
}

fn build(app: &adw::Application) {
    // Window icon on X11 sessions and in dialogs; Wayland panels take it
    // from the launcher matching APP_ID instead.
    gtk::Window::set_default_icon_name(APP_ID);
    let settings = Settings::load();
    let themer = Themer::install();
    themer.apply(Look::from_id(&settings.look));
    let engine = Engine::start(settings.effective_params(), settings.input.clone());

    // ---------------------------------------------------------- header --
    let header = adw::HeaderBar::new();
    // Transport: record, pause, stop, and the take's running time.
    let record_btn = gtk::Button::builder()
        .icon_name("media-record-symbolic")
        .tooltip_text("Record raw + processed takes to your Music folder (Ctrl+R)")
        .action_name("app.record")
        .build();
    let pause_btn = gtk::ToggleButton::builder()
        .icon_name("media-playback-pause-symbolic")
        .tooltip_text("Pause recording; the same take continues (Ctrl+P)")
        .sensitive(false)
        .build();
    let stop_btn = gtk::Button::builder()
        .icon_name("media-playback-stop-symbolic")
        .tooltip_text("Stop and save the take (Ctrl+.)")
        .action_name("app.stop")
        .build();
    let transport = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    transport.add_css_class("linked");
    transport.append(&record_btn);
    transport.append(&pause_btn);
    transport.append(&stop_btn);
    header.pack_start(&transport);
    let rec_label = gtk::Label::new(None);
    rec_label.add_css_class("phosphor-readout");
    header.pack_start(&rec_label);

    let menu = gio::Menu::new();
    let m1 = gio::Menu::new();
    m1.append(Some("Tune to My Room…"), Some("app.tune"));
    m1.append(Some("Open Recordings Folder"), Some("app.open-folder"));
    m1.append(Some("Reset to Preset"), Some("app.reset"));
    m1.append(Some("Delete This Preset…"), Some("app.delete-preset"));
    menu.append_section(None, &m1);
    let m2 = gio::Menu::new();
    m2.append(Some("Use System Colors"), Some("app.system-colors"));
    if integrate::appimage_path().is_some() {
        m2.append(Some("Add to Applications Menu"), Some("app.integrate"));
        m2.append(
            Some("Remove from Applications Menu"),
            Some("app.unintegrate"),
        );
    }
    menu.append_section(None, &m2);
    let m3 = gio::Menu::new();
    if installed_from_rpm() {
        m3.append(Some("Check for Updates"), Some("app.check-updates"));
    }
    m3.append(Some("About Phosphor Mic"), Some("app.about"));
    menu.append_section(None, &m3);
    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .tooltip_text("Menu")
        .build();
    header.pack_end(&menu_btn);

    let save_menu = gio::Menu::new();
    let s1 = gio::Menu::new();
    s1.append(Some("Save Processed Take As…"), Some("app.save-processed"));
    s1.append(Some("Save Raw Take As…"), Some("app.save-raw"));
    save_menu.append_section(Some("Last take"), &s1);
    let s2 = gio::Menu::new();
    s2.append(Some("Save Settings as Preset…"), Some("app.save-preset"));
    save_menu.append_section(Some("Settings"), &s2);
    let save_btn = gtk::MenuButton::builder()
        .icon_name("document-save-symbolic")
        .menu_model(&save_menu)
        .tooltip_text("Save a take or your settings")
        .build();
    header.pack_end(&save_btn);

    let banner = adw::Banner::new("");
    banner.set_revealed(false);
    // AppImage only: stays visible until the app is in the applications
    // menu, because until then the taskbar can't show its icon.
    let menu_banner = adw::Banner::builder()
        .title("Not in your applications menu yet, so your taskbar shows a generic icon")
        .button_label("Add to Menu")
        .revealed(false)
        .build();
    menu_banner.set_action_name(Some("app.integrate"));

    // ------------------------------------------------------- microphone --
    let mic_group = adw::PreferencesGroup::builder().title("Microphone").build();
    let input_model = gtk::StringList::new(&["System default"]);
    let input_row = adw::ComboRow::builder()
        .title("Input")
        .subtitle("Pick your actual mic, not the system default, for reliability")
        .model(&input_model)
        .build();
    let preset_model = gtk::StringList::new(&[]);
    let preset_row = adw::ComboRow::builder()
        .title("Starting point")
        .subtitle("Loads sensible settings for your mic type")
        .model(&preset_model)
        .build();
    let status_row = adw::ActionRow::builder()
        .title("Phosphor Mic")
        .subtitle("Starting…")
        .subtitle_lines(3)
        .build();
    status_row.add_prefix(&gtk::Image::from_icon_name(
        "audio-input-microphone-symbolic",
    ));
    let tune_row = adw::ActionRow::builder()
        .title("Tune to my room")
        .subtitle_lines(3)
        .build();
    let tune_btn = gtk::Button::builder()
        .label("Start")
        .valign(gtk::Align::Center)
        .action_name("app.tune")
        .build();
    tune_row.add_suffix(&tune_btn);
    tune_row.set_activatable_widget(Some(&tune_btn));
    mic_group.add(&input_row);
    mic_group.add(&preset_row);
    mic_group.add(&tune_row);
    mic_group.add(&status_row);

    // ----------------------------------------------------------- levels --
    let lv_group = adw::PreferencesGroup::builder().title("Levels").build();
    let (in_meter, in_box) = Meter::new();
    let (out_meter, out_box) = Meter::new();
    let in_row = adw::ActionRow::builder()
        .title("Mic")
        .subtitle("Raw input")
        .build();
    in_row.add_suffix(&in_box);
    let out_row = adw::ActionRow::builder()
        .title("Out")
        .subtitle("What apps hear")
        .build();
    out_row.add_suffix(&out_box);
    // A dot drawn with CSS. Not a themed icon: status icons like "emblem-ok"
    // are missing from several icon themes. Not the character either: a stock
    // Rocky has no font with it and shows an empty box.
    let coach_icon = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes(["phosphor-dot"])
        .build();
    coach_icon.add_css_class("success");
    let coach_row = adw::ActionRow::builder()
        .title("Listening…")
        .title_lines(3)
        .build();
    coach_row.add_prefix(&coach_icon);
    lv_group.add(&in_row);
    lv_group.add(&out_row);
    lv_group.add(&coach_row);

    // -------------------------------------------------------------- fix --
    let fix_group = adw::PreferencesGroup::builder()
        .title("What to fix")
        .description("Turn up only what you can hear. Every stage costs a little naturalness.")
        .build();
    let mut knobs = Vec::new();
    for (title, sub, knob, range, act) in [
        (
            "Background noise",
            "AI removal of fans, hiss, keyboards and traffic. Adds a 40 ms delay.",
            Knob::Noise,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Pops",
            "“P” and “B” bursts. A pop filter beats this.",
            Knob::Pops,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Room echo",
            "Turns down the room’s ring, inside words and between them. Adds 11 ms of delay.",
            Knob::Room,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Harsh S",
            "Softens sharp “S” and “SH” sounds.",
            Knob::HarshS,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Level swings",
            "Evens out loud and quiet moments.",
            Knob::Leveler,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Rumble cut",
            "Removes desk thumps, AC hum and handling noise below this.",
            Knob::Rumble,
            (40.0, 160.0, 5.0),
            false,
        ),
    ] {
        let (row, w) = knob_row(title, sub, knob, range, act);
        fix_group.add(&row);
        knobs.push(w);
    }

    let gain_group = adw::PreferencesGroup::builder().title("Gain").build();
    for (title, sub, knob, range) in [
        (
            "Input gain",
            "Digital boost. Prefer the interface knob first.",
            Knob::InputGain,
            (-12.0, 24.0, 1.0),
        ),
        (
            "Output gain",
            "A limiter at −1 dBFS always follows.",
            Knob::OutputGain,
            (-12.0, 12.0, 1.0),
        ),
    ] {
        let (row, w) = knob_row(title, sub, knob, range, false);
        gain_group.add(&row);
        knobs.push(w);
    }

    // ------------------------------------------------------------ listen --
    // Right under the meters: hearing the result is how you tune it.
    let listen_group = adw::PreferencesGroup::builder().title("Listen").build();
    let monitor_row = adw::SwitchRow::builder()
        .title("Hear yourself")
        .subtitle("Plays the result in your headphones. Not speakers: they would feed back.")
        .subtitle_lines(2)
        .build();
    let processing_row = adw::SwitchRow::builder()
        .title("Processing")
        .subtitle("Turn off to compare with the raw mic")
        .active(true)
        .build();
    listen_group.add(&monitor_row);
    listen_group.add(&processing_row);

    let footer = gtk::Label::builder()
        .label(format!(
            "In OBS, Discord or your browser, choose “Phosphor Mic” as the microphone.\nRecordings: {}",
            home_relative(&recordings_dir())
        ))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["dim-label", "caption"])
        .margin_top(6)
        .margin_bottom(18)
        .build();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
    page.set_margin_top(18);
    page.set_margin_start(12);
    page.set_margin_end(12);
    for w in [
        mic_group.upcast_ref::<gtk::Widget>(),
        lv_group.upcast_ref(),
        listen_group.upcast_ref(),
        fix_group.upcast_ref(),
        gain_group.upcast_ref(),
        footer.upcast_ref(),
    ] {
        page.append(w);
    }
    let clamp = adw::Clamp::builder().maximum_size(640).child(&page).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&menu_banner);
    content.append(&banner);
    content.append(&scroller);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&content));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&toasts));
    // Name, version and author: small, at the very bottom, out of the way.
    let credit = gtk::Label::builder()
        .label(CREDIT)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["phosphor-credit"])
        .build();
    toolbar.add_bottom_bar(&credit);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Phosphor Mic")
        .default_width(600)
        .default_height(860)
        .content(&toolbar)
        .width_request(400)
        .height_request(300)
        .build();
    // Small windows (a phone, half a small screen): shorter sliders and
    // meters, and no live reduction figures, so the names stay readable.
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        540.0,
        adw::LengthUnit::Sp,
    ));
    for k in &knobs {
        narrow.add_setter(&k.scale, "width-request", Some(&100i32.to_value()));
        if let Some(a) = &k.activity {
            narrow.add_setter(a, "visible", Some(&false.to_value()));
        }
    }
    for m in [&in_meter, &out_meter] {
        narrow.add_setter(&m.bar, "width-request", Some(&130i32.to_value()));
    }
    window.add_breakpoint(narrow);

    let ui = Rc::new(Ui {
        themer,
        window,
        toasts,
        banner,
        menu_banner,
        engine: RefCell::new(Some(engine)),
        settings: RefCell::new(settings),
        dirty: Cell::new(false),
        updating: Cell::new(false),
        knobs,
        input_model,
        input_row,
        input_names: RefCell::new(vec![None]),
        denoise_was_ok: Cell::new(false),
        devices_gen: Cell::new(u64::MAX),
        preset_row,
        preset_model,
        preset_entries: RefCell::new(Vec::new()),
        tune_row,
        tune_btn,
        processing_row,
        monitor_row,
        monitor_mismatch: Cell::new(0),
        status_row,
        coach_row,
        coach_icon,
        coach: RefCell::new(Coach::default()),
        in_meter,
        out_meter,
        record_btn,
        pause_btn,
        rec_label,
        last_take: RefCell::new(None),
        app: app.clone(),
    });

    ui.rebuild_presets();
    ui.load_widgets_from_settings();
    ui.update_tune_row();
    ui.connect_signals(app);
    ui.update_actions(false);
    ui.check_integration();

    let poll = ui.clone();
    glib::timeout_add_local(Duration::from_millis(POLL_MS), move || {
        poll.tick();
        glib::ControlFlow::Continue
    });
    let saver = ui.clone();
    glib::timeout_add_local(Duration::from_secs(2), move || {
        if saver.dirty.replace(false) {
            saver.settings.borrow().save();
        }
        glib::ControlFlow::Continue
    });

    ui.window.present();
}

/// Running from the RPM (not the AppImage, the Flatpak or a source build), on
/// a system with dnf: the only case where the repository can be asked.
fn installed_from_rpm() -> bool {
    std::env::current_exe().is_ok_and(|p| p == std::path::Path::new("/usr/bin/phosphor-mic"))
        && !std::path::Path::new("/.flatpak-info").exists()
        && std::path::Path::new("/usr/bin/dnf").exists()
}

/// Why an update check gave no answer.
#[derive(Debug, PartialEq)]
enum NoAnswer {
    /// dnf ran but couldn't read the repository as this user.
    Unreadable,
    /// Anything else: no network, no dnf.
    Failed,
}

/// What `dnf check-update phosphor-mic` said. `Ok(None)`: this is the newest.
/// `Ok(Some(version))`: an update is ready. dnf exits with 100 for that and
/// prints "name.arch  version  repository".
///
/// dnf also exits with 0 when it skipped the repository. That happens to an
/// ordinary account on a signed repository: each account has its own dnf
/// cache, the repository's key isn't in it yet, and `--assumeno` declines to
/// add it. Calling that "newest" would be a wrong answer (D-43).
fn update_from_dnf(
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<Option<String>, NoAnswer> {
    if stderr.contains("GPG") || stderr.contains("Ignoring repositories") {
        return Err(NoAnswer::Unreadable);
    }
    match code {
        Some(0) => Ok(None),
        Some(100) => Ok(Some(
            stdout
                .lines()
                .find(|l| l.starts_with("phosphor-mic."))
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("a newer version")
                .to_string(),
        )),
        _ => Err(NoAnswer::Failed),
    }
}

/// What `pkcon -p get-updates` said about us. PackageKit is the system service
/// behind GNOME Software and KDE Discover; it uses dnf's own library and
/// already holds the repositories' keys, so an ordinary account gets a real
/// answer from it. It exits with 5 when nothing is waiting, and prints one
/// "Kind  name-version-release.arch (repository)" line per update.
fn update_from_packagekit(code: Option<i32>, stdout: &str) -> Result<Option<String>, NoAnswer> {
    match code {
        Some(5) => Ok(None),
        Some(0) => Ok(stdout.split_whitespace().find_map(|t| {
            let v = t.strip_prefix("phosphor-mic-")?;
            v.starts_with(|c: char| c.is_ascii_digit())
                .then(|| v.rsplit_once('.').map_or(v, |(ver, _arch)| ver).to_string())
        })),
        _ => Err(NoAnswer::Failed),
    }
}

/// Is a newer package waiting? Asks the system's package service first and
/// plain dnf where that isn't running (D-43). Never GitHub: the repository is
/// what the software app installs from, and the two can differ. Needs no
/// password, accepts no keys, installs nothing.
fn ask_system() -> Result<Option<String>, NoAnswer> {
    let pk = std::process::Command::new("pkcon")
        .args(["-p", "get-updates"])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| NoAnswer::Failed)
        .and_then(|o| update_from_packagekit(o.status.code(), &String::from_utf8_lossy(&o.stdout)));
    pk.or_else(|_| ask_dnf())
}

fn ask_dnf() -> Result<Option<String>, NoAnswer> {
    let run = |repos: &[&str]| {
        std::process::Command::new("dnf")
            .args(["-q", "--assumeno", "check-update", "--refresh"])
            .args(repos)
            .arg("phosphor-mic")
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|_| NoAnswer::Failed)
            .and_then(|o| {
                update_from_dnf(
                    o.status.code(),
                    &String::from_utf8_lossy(&o.stdout),
                    &String::from_utf8_lossy(&o.stderr),
                )
            })
    };
    // All enabled repositories: the package may come from the Phosphor
    // repository today and from a distribution's own tomorrow.
    run(&[])
}

/// The software app's updates page: Discover on KDE, GNOME Software elsewhere,
/// whichever of the two is installed.
fn open_software(ui: &Rc<Ui>) {
    let gnome: (&str, &[&str]) = ("gnome-software", &["--mode=updates"]);
    let kde: (&str, &[&str]) = ("plasma-discover", &["--mode", "update"]);
    let on_kde =
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE"));
    let order = if on_kde { [kde, gnome] } else { [gnome, kde] };
    let opened = order
        .iter()
        .any(|(app, args)| std::process::Command::new(app).args(*args).spawn().is_ok());
    if !opened {
        ui.toasts.add_toast(toast(
            "To install it, run in a terminal: sudo dnf upgrade phosphor-mic",
        ));
    }
}

impl Ui {
    fn check_updates(self: &Rc<Self>) {
        self.toasts.add_toast(toast("Checking for updates…"));
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let t = match gio::spawn_blocking(ask_system).await {
                Ok(Ok(None)) => toast(&format!("Phosphor Mic {VERSION} is the newest version")),
                Ok(Ok(Some(v))) => {
                    let t = toast_with_button(
                        &format!("Version {v} is ready to install"),
                        "Open Software",
                        10,
                    );
                    let ui2 = ui.clone();
                    t.connect_button_clicked(move |_| open_software(&ui2));
                    t
                }
                Ok(Err(NoAnswer::Unreadable)) => {
                    let t = toast_with_button(
                        "Couldn’t check from this account. Your software app shows any update.",
                        "Open Software",
                        10,
                    );
                    let ui2 = ui.clone();
                    t.connect_button_clicked(move |_| open_software(&ui2));
                    t
                }
                _ => toast("Couldn't check for updates. Is this computer online?"),
            };
            ui.toasts.add_toast(t);
        });
    }

    /// The row says whether this room has been measured.
    fn update_tune_row(&self) {
        match self.settings.borrow().room_secs {
            Some(t) => {
                self.tune_row.set_subtitle(&format!(
                    "Done: it rings for about {t:.1} s. Run again after moving the mic or changing rooms."
                ));
                self.tune_btn.set_label("Run Again");
                self.tune_btn.remove_css_class("suggested-action");
            }
            None => {
                self.tune_row.set_subtitle(
                    "Half a minute: measures your room and your voice, then sets every slider",
                );
                self.tune_btn.add_css_class("suggested-action");
            }
        }
    }

    fn engine<R>(&self, f: impl FnOnce(&Engine) -> R) -> Option<R> {
        self.engine.borrow().as_ref().map(f)
    }

    fn load_widgets_from_settings(&self) {
        self.updating.set(true);
        let st = self.settings.borrow();
        for k in &self.knobs {
            let v = k.knob.get(&st.params);
            k.scale.set_value(v);
            k.value.set_text(&k.knob.readout(v));
        }
        if let Some(i) = self
            .preset_entries
            .borrow()
            .iter()
            .position(|e| e.id() == st.preset)
        {
            self.preset_row.set_selected(i as u32);
        }
        self.processing_row.set_active(!st.params.bypass);
        drop(st);
        self.updating.set(false);
    }

    fn params_changed(&self) {
        let p = self.settings.borrow().effective_params();
        self.engine(|e| e.set_params(&p));
        self.dirty.set(true);
    }

    fn connect_signals(self: &Rc<Self>, app: &adw::Application) {
        for (i, k) in self.knobs.iter().enumerate() {
            let ui = self.clone();
            k.scale.connect_value_changed(move |s| {
                let w = &ui.knobs[i];
                let v = s.value();
                w.value.set_text(&w.knob.readout(v));
                if ui.updating.get() {
                    return;
                }
                w.knob.set(&mut ui.settings.borrow_mut().params, v);
                ui.params_changed();
            });
        }

        let ui = self.clone();
        self.preset_row.connect_selected_notify(move |row| {
            if ui.updating.get() {
                return;
            }
            let Some(entry) = ui
                .preset_entries
                .borrow()
                .get(row.selected() as usize)
                .cloned()
            else {
                return;
            };
            {
                let mut st = ui.settings.borrow_mut();
                let bypass = st.params.bypass;
                st.params = Params {
                    bypass,
                    ..entry.params()
                };
                st.preset = entry.id();
            }
            ui.load_widgets_from_settings();
            ui.params_changed();
            ui.update_actions(false);
        });

        let ui = self.clone();
        self.input_row.connect_selected_notify(move |row| {
            if ui.updating.get() {
                return;
            }
            let name = ui
                .input_names
                .borrow()
                .get(row.selected() as usize)
                .cloned()
                .flatten();
            {
                let mut st = ui.settings.borrow_mut();
                st.input = name.clone();
                // Filled in again by refresh_devices().
                st.input_label = None;
            }
            ui.devices_gen.set(u64::MAX);
            ui.dirty.set(true);
            ui.engine(|e| e.set_input(name));
        });

        let ui = self.clone();
        self.monitor_row.connect_active_notify(move |row| {
            if ui.updating.get() {
                return;
            }
            let on = row.is_active();
            ui.engine(|e| e.set_monitor(on));
        });

        let ui = self.clone();
        self.processing_row.connect_active_notify(move |row| {
            if ui.updating.get() {
                return;
            }
            ui.settings.borrow_mut().params.bypass = !row.is_active();
            ui.params_changed();
        });

        let ui = self.clone();
        self.pause_btn.connect_toggled(move |b| {
            if ui.updating.get() {
                return;
            }
            let on = b.is_active();
            ui.engine(|e| e.shared.paused.store(on, Ordering::Relaxed));
        });

        // ---- app actions ----
        let a = gio::SimpleAction::new("tune", None);
        let ui = self.clone();
        a.connect_activate(move |_, _| ui.tune_dialog());
        app.add_action(&a);

        let a = gio::SimpleAction::new("check-updates", None);
        let ui = self.clone();
        a.connect_activate(move |_, _| ui.check_updates());
        app.add_action(&a);

        let open = gio::SimpleAction::new("open-folder", None);
        let ui = self.clone();
        open.connect_activate(move |_, _| ui.open_recordings());
        app.add_action(&open);

        let reset = gio::SimpleAction::new("reset", None);
        let ui = self.clone();
        reset.connect_activate(move |_, _| {
            let params = ui
                .current_entry()
                .map(|e| e.params())
                .unwrap_or_else(|| Preset::DynamicMic.params());
            ui.settings.borrow_mut().params = params;
            ui.load_widgets_from_settings();
            ui.params_changed();
            ui.toasts.add_toast(toast("Reset to preset"));
        });
        app.add_action(&reset);

        let system = Look::from_id(&self.settings.borrow().look) == Look::System;
        let sys_colors =
            gio::SimpleAction::new_stateful("system-colors", None, &system.to_variant());
        let ui = self.clone();
        sys_colors.connect_activate(move |a, _| {
            let on = !a.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
            a.set_state(&on.to_variant());
            let look = if on {
                Look::System
            } else {
                Look::PhosphorModern
            };
            ui.themer.apply(look);
            ui.settings.borrow_mut().look = look.id().into();
            ui.dirty.set(true);
        });
        app.add_action(&sys_colors);

        // ---- recording ----
        let ui = self.clone();
        let a = gio::SimpleAction::new("record", None);
        a.connect_activate(move |_, _| ui.set_recording(true));
        app.add_action(&a);
        let ui = self.clone();
        let a = gio::SimpleAction::new("stop", None);
        a.connect_activate(move |_, _| ui.set_recording(false));
        app.add_action(&a);
        let ui = self.clone();
        let a = gio::SimpleAction::new("pause", None);
        a.connect_activate(move |_, _| {
            if ui.pause_btn.is_sensitive() {
                ui.pause_btn.set_active(!ui.pause_btn.is_active());
            }
        });
        app.add_action(&a);
        app.set_accels_for_action("app.record", &["<Control>r"]);
        app.set_accels_for_action("app.pause", &["<Control>p"]);
        app.set_accels_for_action("app.stop", &["<Control>period"]);

        // ---- saving ----
        for (name, raw) in [("save-processed", false), ("save-raw", true)] {
            let ui = self.clone();
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(move |_, _| ui.save_take(raw));
            app.add_action(&a);
        }
        app.set_accels_for_action("app.save-processed", &["<Control>s"]);
        let ui = self.clone();
        let a = gio::SimpleAction::new("save-preset", None);
        a.connect_activate(move |_, _| ui.save_preset_dialog());
        app.add_action(&a);
        let ui = self.clone();
        let a = gio::SimpleAction::new("delete-preset", None);
        a.connect_activate(move |_, _| ui.delete_preset_dialog());
        app.add_action(&a);

        // ---- AppImage desktop integration ----
        let ui = self.clone();
        let a = gio::SimpleAction::new("integrate", None);
        a.connect_activate(move |_, _| ui.do_integrate());
        app.add_action(&a);
        let ui = self.clone();
        let a = gio::SimpleAction::new("unintegrate", None);
        a.connect_activate(move |_, _| {
            match integrate::unintegrate() {
                Ok(()) => {
                    ui.settings.borrow_mut().appimage_menu_declined = true;
                    ui.dirty.set(true);
                    ui.toasts
                        .add_toast(toast("Removed from your applications menu"))
                }
                Err(e) => ui
                    .toasts
                    .add_toast(toast(&format!("Couldn't remove it: {e}"))),
            }
            ui.update_actions(false);
        });
        app.add_action(&a);

        let about = gio::SimpleAction::new("about", None);
        let ui = self.clone();
        about.connect_activate(move |_, _| {
            let d = adw::AboutDialog::builder()
                .application_name("Phosphor Mic")
                .application_icon(APP_ID)
                .version(VERSION)
                .developer_name("Cate-Tech")
                .copyright("© 2026 Dennis Walter Godowsky")
                .license_type(gtk::License::Gpl30)
                .website("https://github.com/The-Cate-Tech/phosphor-mic")
                .issue_url("https://github.com/The-Cate-Tech/phosphor-mic/issues")
                .comments(
                    "A problem-first microphone tuner. Creates a “Phosphor Mic” \
                     virtual microphone that tames pops, room tail, harsh S and \
                     level swings. Fix the mic first; this cleans up the rest.",
                )
                .build();
            // Full lists: THIRD-PARTY.md, shipped with every package.
            d.add_legal_section(
                "GTK 4, libadwaita and GLib",
                Some("© The GTK, GNOME and GLib developers"),
                gtk::License::Lgpl21,
                None,
            );
            d.add_legal_section(
                "PipeWire",
                Some("© Wim Taymans and PipeWire contributors"),
                gtk::License::MitX11,
                None,
            );
            d.add_legal_section(
                "DeepFilterNet3 (AI noise removal)",
                Some("© Hendrik Schröter"),
                gtk::License::Custom,
                Some(
                    "The noise-removal model and its code are licensed MIT or Apache-2.0. \
                     It runs on this computer with the tract engine (Sonos, MIT or \
                     Apache-2.0); no audio is sent anywhere.",
                ),
            );
            d.add_legal_section(
                "Rust crates",
                None,
                gtk::License::Custom,
                Some(
                    "About 160 Rust crates are compiled in, under MIT, Apache-2.0, ISC, \
                     BSD, Zlib, CC0, Unicode-3.0 and MPL-2.0 licenses, all compatible \
                     with GPL-3.0. Each is listed with its license in THIRD-PARTY.md.",
                ),
            );
            d.add_legal_section(
                "Trademarks",
                None,
                gtk::License::Custom,
                Some(
                    "“Phosphor”, “Phosphor Mic”, “Cate-Tech” and the Phosphor Mic icon \
                     are trademarks of Dennis Walter Godowsky. Modified versions must \
                     use a different name and icon; see TRADEMARKS.md.",
                ),
            );
            d.present(Some(&ui.window));
        });
        app.add_action(&about);

        let quit = gio::SimpleAction::new("quit", None);
        let w = self.window.clone();
        quit.connect_activate(move |_, _| w.close());
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<Control>q"]);
        // Logging out, shutting down or Ctrl+C in the terminal: close like the
        // window's own X, so settings are saved and a running take is finished.
        let w = self.window.clone();
        crate::on_stop_signal(move || w.close());

        let ui = self.clone();
        self.window.connect_close_request(move |_| {
            ui.settings.borrow().save();
            // Dropping the engine stops PipeWire cleanly and finalizes any
            // recording in progress.
            ui.engine.borrow_mut().take();
            glib::Propagation::Proceed
        });
    }

    fn open_recordings(&self) {
        let dir = recordings_dir();
        let _ = std::fs::create_dir_all(&dir);
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&dir)));
        let toasts = self.toasts.clone();
        launcher.launch(Some(&self.window), gio::Cancellable::NONE, move |r| {
            match r {
                Ok(()) => {}
                // The person closed the "open with" dialog.
                Err(e) if e.matches(gtk::DialogError::Dismissed) => {}
                Err(e) => toasts.add_toast(toast(&format!("Couldn't open folder: {e}"))),
            }
        });
    }

    fn refresh_devices(&self) {
        let Some((gen, list)) = self.engine(|e| {
            (
                e.shared.devices_gen.load(Ordering::Relaxed),
                e.shared.devices.lock().unwrap().clone(),
            )
        }) else {
            return;
        };
        if gen == self.devices_gen.get() {
            return;
        }
        self.devices_gen.set(gen);

        let current = self.settings.borrow().input.clone();
        let mut names: Vec<Option<String>> = vec![None];
        let mut labels: Vec<String> = vec!["System default".into()];
        names.extend(list.iter().map(|d| Some(d.name.clone())));
        labels.extend(device_labels(&list));
        if let Some(c) = &current {
            if !names.iter().any(|n| n.as_deref() == Some(c.as_str())) {
                names.push(Some(c.clone()));
                let st = self.settings.borrow();
                let label = st.input_label.as_deref().unwrap_or(c);
                labels.push(format!("{label} (not connected)"));
            } else if let Some(d) = list.iter().find(|d| d.name == *c) {
                let mut st = self.settings.borrow_mut();
                if st.input_label.as_deref() != Some(d.description.as_str()) {
                    st.input_label = Some(d.description.clone());
                    self.dirty.set(true);
                }
            }
        }
        let selected = names.iter().position(|n| *n == current).unwrap_or(0) as u32;

        self.updating.set(true);
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.input_model
            .splice(0, self.input_model.n_items(), &refs);
        *self.input_names.borrow_mut() = names;
        self.input_row.set_selected(selected);
        self.updating.set(false);
    }

    fn tick(&self) {
        let Some((m, state, in_use, recording, paused, frames, msg, take)) = self.engine(|e| {
            let s = &e.shared;
            (
                s.meters.take(),
                *s.input_state.lock().unwrap(),
                s.output_in_use.load(Ordering::Relaxed),
                s.recording.load(Ordering::Relaxed),
                s.paused.load(Ordering::Relaxed),
                s.take_frames.load(Ordering::Relaxed),
                s.message.lock().unwrap().take(),
                s.last_take.lock().unwrap().take(),
            )
        }) else {
            return;
        };

        self.refresh_devices();

        // Meters
        self.in_meter.update(m.in_peak);
        self.out_meter.update(m.out_peak);
        let gr = |k: Knob| match k {
            Knob::Noise => m.noise_gr_db,
            Knob::Pops => m.pop_gr_db,
            Knob::Room => m.room_gr_db,
            Knob::HarshS => m.s_gr_db,
            Knob::Leveler => m.level_gr_db,
            _ => 0.0,
        };
        let bypass = self.settings.borrow().params.bypass;
        for k in &self.knobs {
            if let Some(a) = &k.activity {
                let v = gr(k.knob);
                a.set_text(&if v >= 0.5 && !bypass {
                    format!("−{v:.0} dB")
                } else {
                    String::new()
                });
            }
        }

        // Coach
        let (noise_off, denoise_ok) = (
            self.settings.borrow().params.noise <= 0.0,
            self.engine(|e| e.shared.denoise_available.load(Ordering::Relaxed))
                .unwrap_or(false),
        );
        // No model, no slider (it loads in a moment at startup).
        if let Some(k) = self.knobs.iter().find(|k| k.knob == Knob::Noise) {
            k.scale.set_sensitive(denoise_ok);
        }
        if self.denoise_was_ok.replace(denoise_ok) && !denoise_ok {
            self.toasts.add_toast(toast(
                "AI noise removal stopped working and was switched off. Restart Phosphor Mic to try again.",
            ));
        }
        let tip = {
            let mut coach = self.coach.borrow_mut();
            coach.noise_off = noise_off && denoise_ok;
            coach.update(&m, POLL_MS as f32 / 1000.0)
        };
        if self.coach_row.title() != tip.text {
            self.coach_row.set_title(tip.text);
            for c in ["success", "accent", "warning", "error"] {
                self.coach_icon.remove_css_class(c);
            }
            self.coach_icon.add_css_class(match tip.level {
                Level::Good => "success",
                Level::Info => "accent",
                Level::Warn => "warning",
                Level::Bad => "error",
            });
        }

        // Status
        let input_txt = match state {
            InputState::Running => "Listening to your mic",
            InputState::Paused => "No microphone connected",
            InputState::Connecting => "Connecting to your mic…",
            InputState::Error => "Mic unavailable",
            InputState::NoServer => "Waiting for PipeWire",
        };
        let out_txt = if in_use {
            "In use by an app"
        } else {
            "Not in use yet: choose “Phosphor Mic” as the microphone in your app"
        };
        let status = if state == InputState::NoServer {
            input_txt.to_string()
        } else {
            format!("{input_txt} · {out_txt}")
        };
        if self.status_row.subtitle().as_deref() != Some(status.as_str()) {
            self.status_row.set_subtitle(&status);
        }
        let problem = match state {
            InputState::Error => Some(
                "Can’t open that microphone. Check that it’s plugged in, or pick another input.",
            ),
            InputState::NoServer => Some(
                "Can’t reach PipeWire, the system’s sound service. Phosphor Mic reconnects as soon as it’s back.",
            ),
            _ => None,
        };
        if let Some(text) = problem.filter(|t| self.banner.title() != *t) {
            self.banner.set_title(text);
        }
        if self.banner.is_revealed() != problem.is_some() {
            self.banner.set_revealed(problem.is_some());
        }

        // "Hear yourself" follows what the engine managed to do.
        if let Some(on) = self.engine(|e| e.shared.monitoring.load(Ordering::Relaxed)) {
            let asked = self.monitor_row.is_active();
            if asked != on {
                let n = self.monitor_mismatch.get() + 1;
                self.monitor_mismatch.set(n);
                if n > 20 {
                    // A second without the stream coming up: it failed.
                    self.updating.set(true);
                    self.monitor_row.set_active(on);
                    self.updating.set(false);
                    self.monitor_mismatch.set(0);
                }
            } else {
                self.monitor_mismatch.set(0);
            }
        }

        // Messages & recording state
        if let Some(msg) = msg {
            self.toasts.add_toast(toast(&msg));
        }
        self.show_recording(recording, paused, frames);
        if let Some(paths) = take {
            let name = paths
                .raw
                .file_name()
                .map(|n| n.to_string_lossy().replace(" raw.wav", ""))
                .unwrap_or_default();
            *self.last_take.borrow_mut() = Some(paths);
            self.update_actions(false);
            let t = toast_with_button(&format!("Saved take {name} (raw + processed)"), "Show", 6);
            let w = self.window.clone();
            t.connect_button_clicked(move |_| {
                let _ = gtk::prelude::WidgetExt::activate_action(&w, "app.open-folder", None);
            });
            self.toasts.add_toast(t);
        }
    }

    // ------------------------------------------------------- recording --

    fn set_recording(&self, on: bool) {
        self.engine(|e| {
            if on {
                e.shared.paused.store(false, Ordering::Relaxed);
                e.shared.take_frames.store(0, Ordering::Relaxed);
            }
            e.shared.recording.store(on, Ordering::Relaxed);
        });
    }

    fn show_recording(&self, recording: bool, paused: bool, frames: u64) {
        self.updating.set(true);
        if self.pause_btn.is_active() != paused {
            self.pause_btn.set_active(paused);
        }
        self.updating.set(false);
        self.pause_btn.set_sensitive(recording);
        if recording {
            self.record_btn.add_css_class("destructive-action");
        } else {
            self.record_btn.remove_css_class("destructive-action");
        }
        let text = if !recording {
            String::new()
        } else if paused {
            format!("PAUSED {}", fmt_time(frames))
        } else {
            format!("REC {}", fmt_time(frames))
        };
        if self.rec_label.text() != text {
            self.rec_label.set_text(&text);
        }
        let was = self
            .app
            .lookup_action("stop")
            .and_downcast::<gio::SimpleAction>()
            .is_some_and(|a| a.is_enabled());
        if was != recording {
            self.update_actions(recording);
        }
    }

    /// Enable/disable actions to match the current state.
    fn update_actions(&self, recording: bool) {
        let set = |name: &str, on: bool| {
            if let Some(a) = self
                .app
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                a.set_enabled(on);
            }
        };
        let have_take = self.last_take.borrow().is_some();
        set("record", !recording);
        set("stop", recording);
        set("pause", recording);
        set("save-processed", have_take && !recording);
        set("save-raw", have_take && !recording);
        set(
            "delete-preset",
            matches!(self.current_entry(), Some(PresetEntry::User(_))),
        );
        let appimage = integrate::appimage_path();
        let ours = integrate::integrated_path();
        set("integrate", appimage.is_some() && ours != appimage);
        set("unintegrate", ours.is_some());
        let show =
            appimage.is_some() && ours.is_none() && !self.settings.borrow().appimage_menu_declined;
        if self.menu_banner.is_revealed() != show {
            self.menu_banner.set_revealed(show);
        }
    }

    fn save_take(&self, raw: bool) {
        let Some(paths) = self.last_take.borrow().clone() else {
            return;
        };
        let src = if raw { paths.raw } else { paths.processed };
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "take.wav".into());
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("WAV audio"));
        filter.add_suffix("wav");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title(if raw {
                "Save Raw Take As"
            } else {
                "Save Processed Take As"
            })
            .initial_name(name)
            .filters(&filters)
            .modal(true)
            .build();
        // Start in the recordings folder rather than wherever GTK last was.
        if let Some(dir) = src.parent() {
            dialog.set_initial_folder(Some(&gio::File::for_path(dir)));
        }
        let toasts = self.toasts.clone();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |res| {
            let dest = match res {
                Ok(d) => d,
                Err(e) if e.matches(gtk::DialogError::Dismissed) => return,
                Err(e) => {
                    toasts.add_toast(toast(&format!("Couldn't open the save dialog: {e}")));
                    return;
                }
            };
            let name = dest
                .basename()
                .map(|b| b.display().to_string())
                .unwrap_or_default();
            // Saving a take onto itself must never touch the recording.
            let same = dest
                .path()
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|p| Some(p) == src.canonicalize().ok());
            if same {
                toasts.add_toast(toast(&format!("{name} is already saved there")));
                return;
            }
            // In the background: an hour of recording is about 700 MB, and
            // the window has to stay alive meanwhile.
            glib::spawn_future_local(async move {
                let (copy, _progress) = gio::File::for_path(&src).copy_future(
                    &dest,
                    gio::FileCopyFlags::OVERWRITE,
                    glib::Priority::DEFAULT,
                );
                toasts.add_toast(toast(&match copy.await {
                    Ok(()) => format!("Saved {name}"),
                    Err(e) => format!("Couldn't save: {e}"),
                }));
            });
        });
    }

    // --------------------------------------------------------- presets --

    fn rebuild_presets(&self) {
        let mut entries: Vec<PresetEntry> = Preset::ALL
            .iter()
            .map(|p| PresetEntry::Builtin(*p))
            .collect();
        for u in &self.settings.borrow().user_presets {
            entries.push(PresetEntry::User(u.clone()));
        }
        let labels: Vec<String> = entries.iter().map(|e| e.label()).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.updating.set(true);
        self.preset_model
            .splice(0, self.preset_model.n_items(), &refs);
        *self.preset_entries.borrow_mut() = entries;
        self.updating.set(false);
    }

    fn current_entry(&self) -> Option<PresetEntry> {
        let id = self.settings.borrow().preset.clone();
        self.preset_entries
            .borrow()
            .iter()
            .find(|e| e.id() == id)
            .cloned()
    }

    fn save_preset_dialog(self: &Rc<Self>) {
        let suggested = match self.current_entry() {
            Some(PresetEntry::User(u)) => u.name,
            _ => String::new(),
        };
        let entry = gtk::Entry::builder()
            .text(&suggested)
            .placeholder_text("e.g. SM7B, late night")
            .max_length(40)
            .activates_default(true)
            .build();
        let d = adw::AlertDialog::new(
            Some("Save Settings as Preset"),
            Some("It will appear under Starting point. A preset with the same name is replaced."),
        );
        d.set_extra_child(Some(&entry));
        d.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
        d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("save"));
        d.set_close_response("cancel");
        // Save stays greyed out until there's a name.
        d.set_response_enabled("save", !suggested.trim().is_empty());
        let dd = d.clone();
        entry.connect_changed(move |e| {
            dd.set_response_enabled("save", !e.text().trim().is_empty());
        });
        let ui = self.clone();
        let focus = entry.clone();
        d.connect_response(None, move |_, resp| {
            if resp != "save" {
                return;
            }
            let name: String = entry.text().trim().chars().take(40).collect();
            if name.is_empty() {
                ui.toasts.add_toast(toast("A preset needs a name"));
                return;
            }
            let replaced = {
                let mut st = ui.settings.borrow_mut();
                let params = Params {
                    bypass: false,
                    ..st.params
                };
                let replaced = st.user_presets.iter().any(|u| u.name == name);
                st.user_presets.retain(|u| u.name != name);
                st.user_presets.push(UserPreset {
                    name: name.clone(),
                    params,
                });
                st.preset = format!("user:{name}");
                replaced
            };
            ui.settings.borrow().save();
            ui.rebuild_presets();
            ui.load_widgets_from_settings();
            ui.update_actions(false);
            ui.toasts.add_toast(toast(&if replaced {
                format!("Updated preset “{name}”")
            } else {
                format!("Saved preset “{name}”")
            }));
        });
        d.present(Some(&self.window));
        // Type straight away, no click needed.
        focus.grab_focus();
    }

    fn delete_preset_dialog(self: &Rc<Self>) {
        let Some(PresetEntry::User(u)) = self.current_entry() else {
            return;
        };
        let d = adw::AlertDialog::new(
            Some(&format!("Delete “{}”?", u.name)),
            Some("Your current slider settings stay as they are."),
        );
        d.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        d.set_close_response("cancel");
        let ui = self.clone();
        d.connect_response(None, move |_, resp| {
            if resp != "delete" {
                return;
            }
            {
                let mut st = ui.settings.borrow_mut();
                st.user_presets.retain(|x| x.name != u.name);
                st.preset = Preset::DynamicMic.id().into();
            }
            ui.settings.borrow().save();
            ui.rebuild_presets();
            ui.load_widgets_from_settings();
            ui.update_actions(false);
            ui.toasts
                .add_toast(toast(&format!("Deleted preset “{}”", u.name)));
        });
        d.present(Some(&self.window));
    }

    // ----------------------------------------------- AppImage launcher --

    /// AppImage only: make sure Phosphor Mic is in the applications menu.
    /// The first run adds the launcher and icons automatically (D-29); later
    /// runs keep them pointing at this file and up to date. If the user removed
    /// them on purpose, leave it alone (the banner stays hidden too).
    fn check_integration(self: &Rc<Self>) {
        let Some(me) = integrate::appimage_path() else {
            return;
        };
        let declined = self.settings.borrow().appimage_menu_declined;
        match integrate::integrated_path() {
            Some(p) => {
                // Rewrite even when the path matches, so an update brings its
                // own icons and launcher fields.
                if integrate::integrate(&me).is_ok() && p != me {
                    self.toasts.add_toast(toast(
                        "Updated your applications menu to this copy of Phosphor Mic",
                    ));
                }
            }
            None if !declined => match integrate::integrate(&me) {
                Ok(()) => {
                    let t = toast_with_button(
                        "Added Phosphor Mic to your applications menu",
                        "Undo",
                        8,
                    );
                    let app = self.app.clone();
                    t.connect_button_clicked(move |_| {
                        app.activate_action("unintegrate", None);
                    });
                    self.toasts.add_toast(t);
                }
                // Couldn't write to ~/.local/share: the banner below offers a retry.
                Err(e) => eprintln!("phosphor-mic: couldn't add launcher: {e}"),
            },
            None => {}
        }
        self.update_actions(false);
    }

    fn do_integrate(&self) {
        let Some(me) = integrate::appimage_path() else {
            return;
        };
        let msg = match integrate::integrate(&me) {
            Ok(()) => {
                self.settings.borrow_mut().appimage_menu_declined = false;
                self.dirty.set(true);
                "Added to your applications menu. Restart Phosphor Mic once to see the icon \
                 in the taskbar."
                    .to_string()
            }
            Err(e) => format!("Couldn't add it: {e}"),
        };
        let t = toast(&msg);
        t.set_timeout(6);
        self.toasts.add_toast(t);
        self.update_actions(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_mics_can_be_told_apart() {
        let dev = |id, name: &str, description: &str| Device {
            id,
            name: name.into(),
            description: description.into(),
        };
        assert_eq!(
            device_labels(&[
                dev(1, "usb-a", "USB Audio"),
                dev(2, "usb-b", "USB Audio"),
                dev(3, "pci", "Built-in"),
            ]),
            ["USB Audio (usb-a)", "USB Audio (usb-b)", "Built-in"]
        );
    }

    #[test]
    fn dnf_answers_are_understood() {
        assert_eq!(update_from_dnf(Some(0), "", ""), Ok(None));
        assert_eq!(
            update_from_dnf(
                Some(100),
                "\nphosphor-mic.x86_64   0.2.1-1.el10   phosphor\n",
                ""
            ),
            Ok(Some("0.2.1-1.el10".into()))
        );
        assert_eq!(
            update_from_dnf(Some(1), "", "Error: no network"),
            Err(NoAnswer::Failed)
        );
        assert_eq!(update_from_dnf(None, "", ""), Err(NoAnswer::Failed));
        assert_eq!(
            update_from_packagekit(Some(5), "There are no updates available at this time.\n"),
            Ok(None)
        );
        assert_eq!(
            update_from_packagekit(
                Some(0),
                "Results:\nAvailable    phosphor-mic-0.2.1-1.el10.x86_64 (phosphor)\n"
            ),
            Ok(Some("0.2.1-1.el10".into()))
        );
        // Other packages' updates, and a package that only starts with our name, aren't ours.
        assert_eq!(
            update_from_packagekit(Some(0), "Security  bash-5.2-1.el10.x86_64 (baseos)\nAvailable phosphor-mic-extras-1.0-1.noarch (x)\n"),
            Ok(None)
        );
        assert_eq!(update_from_packagekit(Some(7), ""), Err(NoAnswer::Failed));
        // An ordinary account on a signed repository: dnf skips it and still exits with 0.
        assert_eq!(
            update_from_dnf(
                Some(0),
                "",
                "Importing GPG key 0xA53D7305:\n From : /etc/pki/rpm-gpg/RPM-GPG-KEY-phosphor\n"
            ),
            Err(NoAnswer::Unreadable)
        );
    }

    #[test]
    fn the_timer_shows_hours_when_there_are_any() {
        let at = |s: u64| fmt_time(s * crate::engine::RATE as u64);
        assert_eq!(at(65), "01:05");
        assert_eq!(at(3725), "1:02:05");
    }
}
