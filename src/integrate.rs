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
const ICON_SVG: &str =
    include_str!("../data/icons/hicolor/scalable/apps/io.github.the_cate_tech.PhosphorMic.svg");
/// PNG sizes next to the SVG: some panels, docks and older icon loaders only
/// pick up raster icons (Phosphor and Phosphor Burn ship both for this reason).
const ICON_PNGS: [(u32, &[u8]); 6] = [
    (
        32,
        include_bytes!("../data/icons/hicolor/32x32/apps/io.github.the_cate_tech.PhosphorMic.png"),
    ),
    (
        48,
        include_bytes!("../data/icons/hicolor/48x48/apps/io.github.the_cate_tech.PhosphorMic.png"),
    ),
    (
        64,
        include_bytes!("../data/icons/hicolor/64x64/apps/io.github.the_cate_tech.PhosphorMic.png"),
    ),
    (
        128,
        include_bytes!(
            "../data/icons/hicolor/128x128/apps/io.github.the_cate_tech.PhosphorMic.png"
        ),
    ),
    (
        256,
        include_bytes!(
            "../data/icons/hicolor/256x256/apps/io.github.the_cate_tech.PhosphorMic.png"
        ),
    ),
    (
        512,
        include_bytes!(
            "../data/icons/hicolor/512x512/apps/io.github.the_cate_tech.PhosphorMic.png"
        ),
    ),
];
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

fn hicolor() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("icons/hicolor"))
}

/// Every icon file we install: (path, contents).
fn icon_files() -> Vec<(PathBuf, &'static [u8])> {
    let Some(h) = hicolor() else {
        return Vec::new();
    };
    let mut v = vec![(
        h.join("scalable/apps").join(format!("{APP_ID}.svg")),
        ICON_SVG.as_bytes(),
    )];
    for (size, bytes) in ICON_PNGS {
        v.push((
            h.join(format!("{size}x{size}/apps"))
                .join(format!("{APP_ID}.png")),
            bytes,
        ));
    }
    v
}

/// Ask the desktop to notice new launchers/icons right away. Each tool is
/// optional; missing ones are skipped silently. KDE's can take seconds, so
/// this runs on its own thread and never holds up the window.
fn refresh_caches() {
    std::thread::spawn(refresh_caches_now);
}

fn refresh_caches_now() {
    let run = |cmd: &str, args: &[&std::ffi::OsStr]| {
        let _ = std::process::Command::new(cmd)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    };
    if let Some(h) = hicolor() {
        // -t: don't require an index.theme in the user's hicolor folder.
        run(
            "gtk-update-icon-cache",
            &["-q".as_ref(), "-t".as_ref(), "-f".as_ref(), h.as_os_str()],
        );
    }
    if let Some(d) = desktop_file().and_then(|p| p.parent().map(Path::to_path_buf)) {
        run("update-desktop-database", &[d.as_os_str()]);
    }
    // KDE Plasma 6 / 5 keep their own menu cache.
    run("kbuildsycoca6", &[]);
    run("kbuildsycoca5", &[]);
}

/// The AppImage path our launcher points at, if we installed one.
pub fn integrated_path() -> Option<PathBuf> {
    let text = std::fs::read_to_string(desktop_file()?).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(MARK))
        .map(PathBuf::from)
}

fn quote_exec(p: &Path) -> String {
    // Desktop Entry spec: quote, escape \ " ` $ inside quotes, and double
    // any % (it starts a field code such as %f).
    let s = p.to_string_lossy();
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '\\' | '"' | '`' | '$') {
            out.push('\\');
        }
        if c == '%' {
            out.push('%');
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
    let Some(desk) = desktop_file() else {
        return Err(std::io::Error::other("no home data folder"));
    };
    let mut changed = false;
    for (path, bytes) in icon_files() {
        changed |= write_if_different(&path, bytes)?;
    }
    // Launcher last, so the menu never shows it before its icon exists.
    changed |= write_if_different(&desk, desktop_text(appimage).as_bytes())?;
    if changed {
        refresh_caches();
    }
    Ok(())
}

/// Returns whether anything had to be written, so an ordinary start (where
/// everything is already in place) touches nothing.
fn write_if_different(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(false);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, bytes)?;
    Ok(true)
}

/// Remove the launcher and icon, but only if we created them.
pub fn unintegrate() -> std::io::Result<()> {
    if integrated_path().is_none() {
        return Ok(());
    }
    if let Some(d) = desktop_file() {
        let _ = std::fs::remove_file(d);
    }
    for (path, _) in icon_files() {
        let _ = std::fs::remove_file(path);
    }
    refresh_caches();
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
        let t = desktop_text(Path::new("/home/u/100% mine/Mic.AppImage"));
        assert!(t.contains("Exec=\"/home/u/100%% mine/Mic.AppImage\"\n"));
    }

    #[test]
    fn bundled_pngs_are_real_pngs_of_the_right_size() {
        for (size, bytes) in ICON_PNGS {
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
            let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            assert_eq!((w, h), (size, size));
        }
    }
}
