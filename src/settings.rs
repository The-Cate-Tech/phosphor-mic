// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Persisted user settings (~/.config/phosphor-mic/settings.json).

use crate::params::{Params, Preset};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub params: Params,
    /// Preset the sliders started from (for the dropdown).
    pub preset: String,
    /// `node.name` of the chosen mic; `None` follows the system default.
    pub input: Option<String>,
    /// Its readable name, shown while it's unplugged.
    pub input_label: Option<String>,
    /// "modern" (Phosphor Modern, default) or "system".
    pub look: String,
    /// Presets the user saved, listed after the built-in ones.
    pub user_presets: Vec<UserPreset>,
    /// The user removed the AppImage's menu launcher on purpose; stop
    /// suggesting it.
    pub appimage_menu_declined: bool,
    /// How long the room rings, in seconds, as "Tune to my room" measured it.
    /// It belongs to the room, not to a preset, so it's kept apart from them.
    pub room_secs: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct UserPreset {
    pub name: String,
    pub params: Params,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            params: Preset::DynamicMic.params(),
            preset: Preset::DynamicMic.id().into(),
            input: None,
            input_label: None,
            look: crate::theme::Look::DEFAULT.id().into(),
            user_presets: Vec::new(),
            appimage_menu_declined: false,
            room_secs: None,
        }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("phosphor-mic").join("settings.json"))
}

impl Settings {
    /// The settings to run with: the sliders, plus this room's own decay time
    /// whichever preset they came from.
    pub fn effective_params(&self) -> Params {
        Params {
            room_secs: self.room_secs.unwrap_or(0.5),
            ..self.params
        }
        .sanitized()
    }

    pub fn load() -> Settings {
        let Some(p) = path() else {
            return Settings::default();
        };
        match std::fs::read_to_string(&p) {
            Ok(s) => match serde_json::from_str::<Settings>(&s) {
                Ok(mut st) => {
                    st.params = st.params.sanitized();
                    for u in &mut st.user_presets {
                        u.params = u.params.sanitized();
                        u.params.bypass = false;
                    }
                    st.params.bypass = false; // always start processed
                    st
                }
                Err(e) => {
                    eprintln!("phosphor-mic: ignoring unreadable settings ({e})");
                    Settings::default()
                }
            },
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match serde_json::to_string_pretty(self) {
            Ok(s) => {
                // Write-then-rename so a crash can't leave a half file.
                let tmp = p.with_extension("json.tmp");
                if std::fs::write(&tmp, s).is_ok() {
                    let _ = std::fs::rename(&tmp, &p);
                }
            }
            Err(e) => eprintln!("phosphor-mic: couldn't save settings ({e})"),
        }
    }
}
