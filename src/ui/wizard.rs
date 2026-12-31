// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! The "Tune to my room" window: stay quiet, read a sentence, clap once.
//! The measuring itself is in tune.rs; this only walks through the steps.

use super::{toast, Ui};
use crate::coach::Level;
use crate::engine::{InputState, Shared, RATE};
use crate::tune::{self, Advice};
use adw::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Intro,
    Quiet,
    Speak,
    Clap,
    Result,
}

struct Wizard {
    ui: Rc<Ui>,
    shared: Arc<Shared>,
    window: adw::Window,
    stack: gtk::Stack,
    quiet_bar: gtk::ProgressBar,
    speak_bar: gtk::ProgressBar,
    speak_level: gtk::LevelBar,
    clap_bar: gtk::ProgressBar,
    clap_label: gtk::Label,
    result_list: gtk::ListBox,
    apply: gtk::Button,
    again: gtk::Button,
    step: Cell<Step>,
    quiet: RefCell<Vec<f32>>,
    speech: RefCell<Vec<f32>>,
    clap_heard: Cell<Option<Instant>>,
    advice: RefCell<Option<Advice>>,
}

fn page(title: &str, body: &str) -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .valign(gtk::Align::Center)
        .build();
    let t = gtk::Label::builder()
        .label(title)
        .css_classes(["title-1"])
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let l = gtk::Label::builder()
        .label(body)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    b.append(&t);
    b.append(&l);
    (b, l)
}

fn seconds(s: f32) -> usize {
    (s * RATE as f32) as usize
}

impl Ui {
    pub(super) fn tune_dialog(self: &Rc<Self>) {
        let Some(shared) = self.engine(|e| e.shared.clone()) else {
            return;
        };
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();

        // ---- intro ----
        let (intro, _) = page(
            "Tune to My Room",
            "Three short steps, about half a minute. Sit where you normally talk, at your \
             normal distance from the microphone.\n\n\
             1.  Stay quiet for three seconds\n\
             2.  Read one sentence aloud\n\
             3.  Clap once\n\n\
             Phosphor Mic then sets every slider for your room and your voice, and tells you \
             what only you can fix. Nothing is saved to disk and nothing leaves this computer.",
        );
        let start = gtk::Button::builder()
            .label("Start")
            .halign(gtk::Align::Center)
            .css_classes(["suggested-action", "pill"])
            .build();
        intro.append(&start);
        stack.add_named(&intro, Some("intro"));

        // ---- quiet ----
        let (quiet, _) = page(
            "Stay quiet…",
            "Listening to the room itself: fans, the computer, the street.",
        );
        let quiet_bar = gtk::ProgressBar::new();
        quiet.append(&quiet_bar);
        stack.add_named(&quiet, Some("quiet"));

        // ---- speak ----
        let (speak, _) = page(
            "Read this aloud",
            "In your normal voice, at your normal distance:",
        );
        let sentence = gtk::Label::builder()
            .label(tune::SENTENCE)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["title-3"])
            .build();
        let speak_level = gtk::LevelBar::builder()
            .min_value(0.0)
            .max_value(1.0)
            .css_classes(["phosphor-meter"])
            .build();
        speak_level.add_offset_value("phos-ok", 0.85);
        speak_level.add_offset_value("phos-hot", 0.99);
        speak_level.add_offset_value("phos-clip", 1.0);
        let speak_bar = gtk::ProgressBar::new();
        speak.append(&sentence);
        speak.append(&speak_level);
        speak.append(&speak_bar);
        stack.add_named(&speak, Some("speak"));

        // ---- clap ----
        let (clap, clap_label) = page(
            "Clap once",
            "One sharp clap, hands at arm's length from the microphone. Then stay quiet while \
             the room rings out.",
        );
        let clap_bar = gtk::ProgressBar::new();
        let skip = gtk::Button::builder()
            .label("Skip")
            .halign(gtk::Align::Center)
            .tooltip_text("Work the echo out from your voice instead; less exact")
            .build();
        clap.append(&clap_bar);
        clap.append(&skip);
        stack.add_named(&clap, Some("clap"));

        // ---- result ----
        let result_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let apply = gtk::Button::builder()
            .label("Use These Settings")
            .css_classes(["suggested-action", "pill"])
            .build();
        let again = gtk::Button::builder()
            .label("Try Again")
            .css_classes(["pill"])
            .build();
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .margin_top(6)
            .build();
        buttons.append(&again);
        buttons.append(&apply);
        let result = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        result.append(
            &gtk::Label::builder()
                .label("Your room and your voice")
                .css_classes(["title-2"])
                .build(),
        );
        result.append(&result_list);
        result.append(&buttons);
        let result_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&result)
            .build();
        stack.add_named(&result_scroll, Some("result"));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&stack));
        let window = adw::Window::builder()
            .title("Tune to My Room")
            .transient_for(&self.window)
            .modal(true)
            .default_width(520)
            .default_height(600)
            .width_request(360)
            .height_request(420)
            .content(&toolbar)
            .build();

        let w = Rc::new(Wizard {
            ui: self.clone(),
            shared,
            window,
            stack,
            quiet_bar,
            speak_bar,
            speak_level,
            clap_bar,
            clap_label,
            result_list,
            apply,
            again,
            step: Cell::new(Step::Intro),
            quiet: RefCell::default(),
            speech: RefCell::default(),
            clap_heard: Cell::new(None),
            advice: RefCell::new(None),
        });

        let wz = w.clone();
        start.connect_clicked(move |_| wz.begin());
        let wz = w.clone();
        w.again.connect_clicked(move |_| wz.begin());
        let wz = w.clone();
        skip.connect_clicked(move |_| wz.finish(None));
        let wz = w.clone();
        w.apply.connect_clicked(move |_| wz.apply());

        // One timer runs the steps; it ends with the window.
        let wz = Rc::downgrade(&w);
        glib::timeout_add_local(Duration::from_millis(50), move || match wz.upgrade() {
            Some(w) if w.window.is_visible() => {
                w.tick();
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
        let wz = w.clone();
        w.window.connect_close_request(move |_| {
            // Stop collecting, and let go of the recordings.
            wz.shared.probe.lock().unwrap().take();
            glib::Propagation::Proceed
        });
        w.window.present();
    }
}

impl Wizard {
    fn listen(&self, step: Step, name: &str, secs: f32) {
        self.shared.probe.lock().unwrap().start(seconds(secs));
        self.step.set(step);
        self.stack.set_visible_child_name(name);
    }

    fn begin(&self) {
        if *self.shared.input_state.lock().unwrap() != InputState::Running {
            self.show(tune::Advice {
                params: self.ui.settings.borrow().params,
                room_secs: 0.5,
                failed: true,
                lines: vec![tune::Line {
                    level: Level::Bad,
                    title: "No microphone",
                    text: "Phosphor Mic isn't receiving sound from a microphone right now. \
                           Choose yours under Input in the main window, then try again."
                        .into(),
                }],
            });
            return;
        }
        self.clap_heard.set(None);
        self.clap_label.set_label(
            "One sharp clap, hands at arm's length from the microphone. Then stay quiet while \
             the room rings out.",
        );
        self.listen(Step::Quiet, "quiet", tune::QUIET_SECS);
    }

    fn tick(&self) {
        let step = self.step.get();
        if matches!(step, Step::Intro | Step::Result) {
            return;
        }
        let (progress, peak) = {
            let p = self.shared.probe.lock().unwrap();
            (p.progress() as f64, p.recent_peak())
        };
        match step {
            Step::Quiet => {
                self.quiet_bar.set_fraction(progress);
                if progress >= 1.0 {
                    *self.quiet.borrow_mut() = self.shared.probe.lock().unwrap().take();
                    self.listen(Step::Speak, "speak", tune::SPEECH_SECS);
                }
            }
            Step::Speak => {
                self.speak_bar.set_fraction(progress);
                // The same scale as the main window's meters: -60 dB to 0.
                let db = 20.0 * peak.max(1e-6).log10();
                self.speak_level
                    .set_value(((db + 60.0) / 60.0).clamp(0.0, 1.0) as f64);
                if progress >= 1.0 {
                    *self.speech.borrow_mut() = self.shared.probe.lock().unwrap().take();
                    self.listen(Step::Clap, "clap", tune::CLAP_SECS);
                }
            }
            Step::Clap => {
                self.clap_bar.set_fraction(progress);
                if self.clap_heard.get().is_none() && peak > 0.12 {
                    self.clap_heard.set(Some(Instant::now()));
                    self.clap_label
                        .set_label("Heard it. Stay quiet for a moment…");
                }
                // Two seconds after the clap is all any room needs.
                let rung_out = self
                    .clap_heard
                    .get()
                    .is_some_and(|t| t.elapsed() > Duration::from_millis(2000));
                if progress >= 1.0 || rung_out {
                    let clap = self.shared.probe.lock().unwrap().take();
                    self.finish(Some(clap));
                }
            }
            Step::Intro | Step::Result => {}
        }
    }

    fn finish(&self, clap: Option<Vec<f32>>) {
        self.shared.probe.lock().unwrap().take();
        let (quiet, speech) = (self.quiet.take(), self.speech.take());
        let m = tune::measure(&quiet, &speech, clap.as_deref());
        // Start from what's set now, so output gain and the like are kept.
        let base = self.ui.settings.borrow().params;
        self.show(tune::advise(&m, &speech, base));
    }

    fn show(&self, advice: Advice) {
        while let Some(row) = self.result_list.first_child() {
            self.result_list.remove(&row);
        }
        for l in &advice.lines {
            let row = adw::ActionRow::builder()
                .title(l.title)
                .subtitle(&l.text)
                .subtitle_lines(8)
                .use_markup(false)
                .build();
            let dot = gtk::Box::builder()
                .valign(gtk::Align::Center)
                .css_classes(["phosphor-dot"])
                .build();
            dot.add_css_class(match l.level {
                Level::Good => "success",
                Level::Info => "accent",
                Level::Warn => "warning",
                Level::Bad => "error",
            });
            row.add_prefix(&dot);
            self.result_list.append(&row);
        }
        self.apply.set_visible(!advice.failed);
        *self.advice.borrow_mut() = Some(advice);
        self.step.set(Step::Result);
        self.stack.set_visible_child_name("result");
    }

    fn apply(&self) {
        let Some(a) = self.advice.take() else { return };
        {
            let mut st = self.ui.settings.borrow_mut();
            let bypass = st.params.bypass;
            st.params = crate::params::Params { bypass, ..a.params };
            st.room_secs = Some(a.room_secs);
        }
        self.ui.load_widgets_from_settings();
        self.ui.params_changed();
        self.ui.update_tune_row();
        self.ui.toasts.add_toast(toast(
            "Tuned to your room. Adjust any slider by ear from here.",
        ));
        self.window.close();
    }
}
