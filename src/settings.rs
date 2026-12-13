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
    /// "modern" (Phosphor Modern, default) or "system".
    pub look: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            params: Preset::DynamicMic.params(),
            preset: Preset::DynamicMic.id().into(),
            input: None,
            look: crate::theme::Look::DEFAULT.id().into(),
        }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("phosphor-mic").join("settings.json"))
}

impl Settings {
    pub fn load() -> Settings {
        let Some(p) = path() else {
            return Settings::default();
        };
        match std::fs::read_to_string(&p) {
            Ok(s) => match serde_json::from_str::<Settings>(&s) {
                Ok(mut st) => {
                    st.params = st.params.sanitized();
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
