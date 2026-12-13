// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Dennis Walter Godowsky
//! Desktop integration for the AppImage. An AppImage is a single file and
//! doesn't register itself with the desktop, so it never shows up in the app
//! menu, dash or dock on its own. When run as an AppImage, Phosphor Mic can add
//! (and later remove) a launcher and icon in the user's own folders,
//! ~/.local/share. Nothing outside the home folder is touched, and no root is
//! needed. Native installs and the Flatpak already integrate, so this is off
//! for them.

use crate::APP_ID;
use std::path::{Path, PathBuf};

const DESKTOP: &str = include_str!("../data/io.github.the_cate_tech.PhosphorMic.desktop");
const ICON: &str =
    include_str!("../data/icons/hicolor/scalable/apps/io.github.the_cate_tech.PhosphorMic.svg");
const MARK: &str = "X-Phosphor-Mic-AppImage=";

/// Path of the running AppImage, if this is one.
pub fn appimage_path() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

fn desktop_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("applications").join(format!("{APP_ID}.desktop")))
}

fn icon_file() -> Option<PathBuf> {
    dirs::data_dir().map(|d| {
        d.join("icons/hicolor/scalable/apps")
            .join(format!("{APP_ID}.svg"))
    })
}

/// The AppImage path our launcher points at, if we installed one.
pub fn integrated_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(desktop_file()?).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(MARK))
        .map(PathBuf::from)
}

fn quote_exec(p: &Path) -> String {
    // Desktop Entry spec: quote, and escape \ " ` $ inside quotes.
    let s = p.to_string_lossy();
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '\\' | '"' | '`' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn desktop_text(appimage: &Path) -> String {
    let mut out = String::new();
    for line in DESKTOP.lines() {
        if line.starts_with("Exec=") {
            out.push_str(&format!("Exec={}\n", quote_exec(appimage)));
            out.push_str(&format!("TryExec={}\n", appimage.to_string_lossy()));
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(&format!("{MARK}{}\n", appimage.to_string_lossy()));
    out
}

/// Add (or refresh) the launcher and icon for this AppImage.
pub fn integrate(appimage: &Path) -> std::io::Result<()> {
    let (Some(desk), Some(icon)) = (desktop_file(), icon_file()) else {
        return Err(std::io::Error::other("no home data folder"));
    };
    if let Some(d) = icon.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&icon, ICON)?;
    if let Some(d) = desk.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&desk, desktop_text(appimage))?;
    // Nudge menus that cache; harmless if the tools aren't installed.
    if let Some(d) = desk.parent() {
        let _ = std::process::Command::new("update-desktop-database")
            .arg(d)
            .status();
    }
    Ok(())
}

/// Remove the launcher and icon, but only if we created them.
pub fn unintegrate() -> std::io::Result<()> {
    if integrated_path().is_none() {
        return Ok(());
    }
    if let Some(d) = desktop_file() {
        let _ = std::fs::remove_file(d);
    }
    if let Some(i) = icon_file() {
        let _ = std::fs::remove_file(i);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_points_at_the_appimage_and_is_marked() {
        let t = desktop_text(Path::new("/home/u/Apps/Phosphor Mic $1.AppImage"));
        assert!(t.contains(r#"Exec="/home/u/Apps/Phosphor Mic \$1.AppImage""#));
        assert!(t.contains("TryExec=/home/u/Apps/Phosphor Mic $1.AppImage\n"));
        assert!(t.contains("Icon=io.github.the_cate_tech.PhosphorMic\n"));
        assert!(t
            .trim_end()
            .ends_with("X-Phosphor-Mic-AppImage=/home/u/Apps/Phosphor Mic $1.AppImage"));
        assert_eq!(t.matches("Exec=").count(), 2); // Exec + TryExec
    }
}
