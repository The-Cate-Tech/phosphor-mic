// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! GTK4 + libadwaita window. Problem-first: one slider per thing you hear,
//! live meters, an A/B switch, a coach line, and a record button.

use crate::coach::{Coach, Level};
use crate::dsp::lin_to_db;
use crate::engine::{Engine, InputState};
use crate::params::{Params, Preset};
use crate::recorder::recordings_dir;
use crate::settings::Settings;
use crate::theme::{Look, Themer};
use crate::{APP_ID, VERSION};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

const POLL_MS: u64 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Knob {
    InputGain,
    Rumble,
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
            Knob::Pops => p.pops = v / 100.0,
            Knob::Room => p.room = v / 100.0,
            Knob::HarshS => p.harsh_s = v / 100.0,
            Knob::Leveler => p.leveler = v / 100.0,
            Knob::OutputGain => p.output_gain_db = v,
        }
    }

    fn readout(self, v: f64) -> String {
        match self {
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
    engine: RefCell<Option<Engine>>,
    settings: RefCell<Settings>,
    dirty: Cell<bool>,
    updating: Cell<bool>,
    knobs: Vec<KnobWidgets>,
    input_model: gtk::StringList,
    input_row: adw::ComboRow,
    input_names: RefCell<Vec<Option<String>>>,
    devices_gen: Cell<u64>,
    preset_row: adw::ComboRow,
    processing_row: adw::SwitchRow,
    status_row: adw::ActionRow,
    coach_row: adw::ActionRow,
    coach_icon: gtk::Image,
    coach: RefCell<Coach>,
    in_meter: Meter,
    out_meter: Meter,
    record_btn: gtk::ToggleButton,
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
        .subtitle_lines(2)
        .build();
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, range.0, range.1, range.2);
    scale.set_draw_value(false);
    scale.set_width_request(170);
    scale.set_valign(gtk::Align::Center);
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
    let settings = Settings::load();
    let themer = Themer::install();
    themer.apply(Look::from_id(&settings.look));
    let engine = Engine::start(settings.params, settings.input.clone());

    // ---------------------------------------------------------- header --
    let header = adw::HeaderBar::new();
    let record_btn = gtk::ToggleButton::builder()
        .icon_name("media-record-symbolic")
        .tooltip_text("Record raw + processed takes to your Music folder")
        .build();
    header.pack_start(&record_btn);

    let menu = gio::Menu::new();
    menu.append(Some("Open Recordings Folder"), Some("app.open-folder"));
    menu.append(Some("Reset to Preset"), Some("app.reset"));
    menu.append(Some("Use System Colors"), Some("app.system-colors"));
    menu.append(Some("About Phosphor Mic"), Some("app.about"));
    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .build();
    header.pack_end(&menu_btn);

    let banner = adw::Banner::new("");
    banner.set_revealed(false);

    // ------------------------------------------------------- microphone --
    let mic_group = adw::PreferencesGroup::builder().title("Microphone").build();
    let input_model = gtk::StringList::new(&["System default"]);
    let input_row = adw::ComboRow::builder()
        .title("Input")
        .subtitle("Pick your actual mic, not the system default, for reliability")
        .model(&input_model)
        .build();
    let preset_model =
        gtk::StringList::new(&Preset::ALL.iter().map(|p| p.label()).collect::<Vec<_>>());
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
    mic_group.add(&input_row);
    mic_group.add(&preset_row);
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
    let coach_icon = gtk::Image::from_icon_name("emblem-ok-symbolic");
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
            "Pops",
            "“P” and “B” bursts. A pop filter beats this.",
            Knob::Pops,
            (0.0, 100.0, 1.0),
            true,
        ),
        (
            "Room echo",
            "Shortens the ring between words, not echo inside them.",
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

    let ab_group = adw::PreferencesGroup::new();
    let processing_row = adw::SwitchRow::builder()
        .title("Processing")
        .subtitle("Turn off to hear the raw mic for comparison")
        .active(true)
        .build();
    ab_group.add(&processing_row);

    let footer = gtk::Label::builder()
        .label(format!(
            "In OBS, Discord or your browser, choose “Phosphor Mic” as the microphone.\nRecordings: {}",
            recordings_dir().display()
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
        fix_group.upcast_ref(),
        gain_group.upcast_ref(),
        ab_group.upcast_ref(),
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
    content.append(&banner);
    content.append(&scroller);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&content));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&toasts));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Phosphor Mic")
        .default_width(600)
        .default_height(860)
        .content(&toolbar)
        .build();

    let ui = Rc::new(Ui {
        themer,
        window,
        toasts,
        banner,
        engine: RefCell::new(Some(engine)),
        settings: RefCell::new(settings),
        dirty: Cell::new(false),
        updating: Cell::new(false),
        knobs,
        input_model,
        input_row,
        input_names: RefCell::new(vec![None]),
        devices_gen: Cell::new(u64::MAX),
        preset_row,
        processing_row,
        status_row,
        coach_row,
        coach_icon,
        coach: RefCell::new(Coach::default()),
        in_meter,
        out_meter,
        record_btn,
    });

    ui.load_widgets_from_settings();
    ui.connect_signals(app);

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

impl Ui {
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
        if let Some(i) = Preset::ALL.iter().position(|p| p.id() == st.preset) {
            self.preset_row.set_selected(i as u32);
        }
        self.processing_row.set_active(!st.params.bypass);
        drop(st);
        self.updating.set(false);
    }

    fn params_changed(&self) {
        let p = self.settings.borrow().params;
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
            let Some(preset) = Preset::ALL.get(row.selected() as usize).copied() else {
                return;
            };
            {
                let mut st = ui.settings.borrow_mut();
                let bypass = st.params.bypass;
                st.params = Params {
                    bypass,
                    ..preset.params()
                };
                st.preset = preset.id().into();
            }
            ui.load_widgets_from_settings();
            ui.params_changed();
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
            ui.settings.borrow_mut().input = name.clone();
            ui.dirty.set(true);
            ui.engine(|e| e.set_input(name));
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
        self.record_btn.connect_toggled(move |b| {
            if b.is_active() {
                b.add_css_class("destructive-action");
                b.set_tooltip_text(Some("Stop recording"));
            } else {
                b.remove_css_class("destructive-action");
                b.set_tooltip_text(Some("Record raw + processed takes to your Music folder"));
            }
            if ui.updating.get() {
                return;
            }
            let on = b.is_active();
            ui.engine(|e| e.shared.recording.store(on, Ordering::Relaxed));
        });

        // ---- app actions ----
        let open = gio::SimpleAction::new("open-folder", None);
        let ui = self.clone();
        open.connect_activate(move |_, _| ui.open_recordings());
        app.add_action(&open);

        let reset = gio::SimpleAction::new("reset", None);
        let ui = self.clone();
        reset.connect_activate(move |_, _| {
            let id = ui.settings.borrow().preset.clone();
            let preset = Preset::from_id(&id).unwrap_or(Preset::DynamicMic);
            ui.settings.borrow_mut().params = preset.params();
            ui.load_widgets_from_settings();
            ui.params_changed();
            ui.toasts.add_toast(adw::Toast::new("Reset to preset"));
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
                "Rust crates",
                None,
                gtk::License::Custom,
                Some(
                    "About 70 Rust crates are compiled in, under MIT, Apache-2.0, ISC, \
                     BSD-3-Clause, Unicode-3.0 and MPL-2.0 licenses, all compatible \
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
            if let Err(e) = r {
                toasts.add_toast(adw::Toast::new(&format!("Couldn't open folder: {e}")));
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
        for d in &list {
            names.push(Some(d.name.clone()));
            labels.push(d.description.clone());
        }
        if let Some(c) = &current {
            if !names.iter().any(|n| n.as_deref() == Some(c.as_str())) {
                names.push(Some(c.clone()));
                labels.push(format!("{c} (not connected)"));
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
        let Some((m, state, in_use, recording, msg, take)) = self.engine(|e| {
            let s = &e.shared;
            (
                s.meters.take(),
                *s.input_state.lock().unwrap(),
                s.output_in_use.load(Ordering::Relaxed),
                s.recording.load(Ordering::Relaxed),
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
        let tip = self.coach.borrow_mut().update(&m, POLL_MS as f32 / 1000.0);
        if self.coach_row.title() != tip.text {
            self.coach_row.set_title(tip.text);
            self.coach_icon.set_icon_name(Some(match tip.level {
                Level::Good => "emblem-ok-symbolic",
                Level::Info => "dialog-information-symbolic",
                Level::Warn => "dialog-warning-symbolic",
                Level::Bad => "dialog-error-symbolic",
            }));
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
            InputState::Paused => "Mic paused",
            InputState::Connecting => "Connecting to your mic…",
            InputState::Error => "Mic unavailable",
        };
        let out_txt = if in_use {
            "In use by an app"
        } else {
            "Not in use yet: choose “Phosphor Mic” as the microphone in your app"
        };
        let status = format!("{input_txt} · {out_txt}");
        if self.status_row.subtitle().as_deref() != Some(status.as_str()) {
            self.status_row.set_subtitle(&status);
        }
        if state == InputState::Error {
            if !self.banner.is_revealed() {
                self.banner
                    .set_title("Can’t reach the microphone. Check that PipeWire is running and the mic is plugged in.");
                self.banner.set_revealed(true);
            }
        } else if self.banner.is_revealed() {
            self.banner.set_revealed(false);
        }

        // Messages & recording state
        if let Some(msg) = msg {
            self.toasts.add_toast(adw::Toast::new(&msg));
        }
        if self.record_btn.is_active() != recording {
            self.updating.set(true);
            self.record_btn.set_active(recording);
            self.updating.set(false);
        }
        if let Some(path) = take {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().replace(" raw.wav", ""))
                .unwrap_or_default();
            let t = adw::Toast::builder()
                .title(format!("Saved take {name} (raw + processed)"))
                .button_label("Show")
                .timeout(6)
                .build();
            let w = self.window.clone();
            t.connect_button_clicked(move |_| {
                let _ = gtk::prelude::WidgetExt::activate_action(&w, "app.open-folder", None);
            });
            self.toasts.add_toast(t);
        }
    }
}
