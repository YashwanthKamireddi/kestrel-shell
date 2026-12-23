//! How apps look beyond colours (Settings > Appearance): their font and monospace font, the
//! icon theme and the cursor theme. Each is written everywhere apps read it, so GTK 3, GTK 4,
//! Qt and Hyprland agree:
//!
//! - fonts: gsettings (GTK 4 / libadwaita), gtk-3.0 and gtk-4.0 settings.ini, and Qt through
//!   kdeglobals and qt6ct (written by `apptheme` from the same config);
//! - icons: gsettings, settings.ini, kdeglobals `[Icons] Theme` and qt6ct.conf `icon_theme`, all
//!   from `write_icon_theme` (the one place that says which icon theme apps use);
//! - cursor ("one cursor everywhere", the default env.lua): gsettings, settings.ini, the default theme
//!   (~/.local/share/icons/default), XCURSOR_THEME in settings.lua, and Hyprland's setcursor.
//!
//! The choices live in config.toml `[look]`; nothing is set until one is made.

use std::path::{Path, PathBuf};

/// The config's look-wide settings (the material, `[look] radius` and `[look] mono`) applied to
/// the kit's tokens (`theme::apply`): on start and on every config change, by the shell and the
/// prompt process alike.
pub fn apply(c: &crate::config::Config) {
    crate::theme::apply(
        c.material != crate::config::Material::Black,
        c.look.radius.unwrap_or(1.0),
        &c.look.mono().0,
    );
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn icon_dirs() -> Vec<PathBuf> {
    let h = home();
    let mut v = vec![h.join(".local/share/icons"), h.join(".icons")];
    v.push(PathBuf::from("/usr/share/icons"));
    v
}

/// Installed cursor themes, by name.
pub fn cursor_themes() -> Vec<String> {
    let mut out = Vec::new();
    for d in icon_dirs() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().join("cursors").is_dir() && name != "default" && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// A list of font families, or why fontconfig could not give it.
pub type FontList = Result<Vec<String>, String>;

/// Installed font families: all, and the monospace ones (fontconfig's own list, as
/// `fc-list : family` and `fc-list :spacing=100 family` give it). A list fontconfig could not
/// give is its reason, logged at error level and said in its picker (the pickers were empty
/// with no trace anywhere: QA 2026-12-05).
pub fn fonts() -> (FontList, FontList) {
    let failed = |why: &str| -> FontList {
        log::error!("fonts: fontconfig could not list the fonts: {why}");
        Err(format!("Fontconfig can’t list the fonts: {why}"))
    };
    let Some(fc) = fontconfig::Fontconfig::new() else {
        return (failed("it did not start"), failed("it did not start"));
    };
    let list = |mono: bool| -> FontList {
        let (Ok(mut pattern), Ok(mut objects)) = (
            fontconfig::Pattern::new(&fc),
            fontconfig::ObjectSet::new(&fc),
        ) else {
            return failed("no pattern or object set could be made");
        };
        if mono && pattern.add_integer(c"spacing", 100).is_err() {
            return failed("the monospace pattern could not be made");
        }
        if objects.add(c"family").is_err() {
            return failed("the family object could not be added");
        }
        let Ok(set) = fontconfig::list_fonts(&pattern, Some(&objects)) else {
            return failed("its list call failed");
        };
        // A family's first name is its own ("JetBrainsMono Nerd Font", not "JetBrainsMono NF").
        let mut v: Vec<String> = set
            .iter()
            .filter_map(|p| {
                p.get_string(c"family")
                    .ok()
                    .map(|f| f.trim().replace('\\', ""))
            })
            .filter(|f| !f.is_empty())
            .collect();
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup();
        Ok(v)
    };
    (list(false), list(true))
}

async fn gsettings(key: &str, value: &str) {
    if let Err(e) =
        crate::services::gsettings::set_string("org.gnome.desktop.interface", key, value).await
    {
        log::warn!("{e}");
    }
}

/// Sets `key=value` in a GTK settings.ini `[Settings]` (made if missing), keeping the rest.
fn set_gtk_ini(file: &Path, key: &str, value: &str) {
    let text = match crate::services::files::text_to_change(file) {
        Ok(t) => t,
        Err(e) => {
            log::error!("{}: {e}; not changing it", file.display());
            return;
        }
    };
    let line = format!("{key}={value}");
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with(&format!("{key}=")) {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        if !out.iter().any(|l| l.trim() == "[Settings]") {
            out.insert(0, "[Settings]".into());
        }
        let at = out
            .iter()
            .position(|l| l.trim() == "[Settings]")
            .map_or(out.len(), |i| i + 1);
        out.insert(at, line);
    }
    put(file, &(out.join("\n") + "\n"));
}

/// An app's settings file written whole (apps read it while it changes).
fn put(file: &Path, text: &str) {
    if let Err(e) = crate::services::files::write_if_changed(file, text.as_bytes()) {
        log::warn!("{}: {e}", file.display());
    }
}

fn gtk_ini(key: &str, value: &str) {
    for v in ["gtk-3.0", "gtk-4.0"] {
        set_gtk_ini(
            &home().join(".config").join(v).join("settings.ini"),
            key,
            value,
        );
    }
}

/// Sets `key=value` in an ini `[section]` (KDE's kdeglobals), keeping the rest.
fn set_ini(file: &Path, section: &str, key: &str, value: &str) {
    let text = match crate::services::files::text_to_change(file) {
        Ok(t) => t,
        Err(e) => {
            log::error!("{}: {e}; not changing it", file.display());
            return;
        }
    };
    let head = format!("[{section}]");
    let mut out: Vec<String> = Vec::new();
    let (mut inside, mut done) = (false, false);
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            if inside && !done {
                out.push(format!("{key}={value}"));
                done = true;
            }
            inside = t == head;
        } else if inside && t.starts_with(&format!("{key}=")) {
            out.push(format!("{key}={value}"));
            done = true;
            continue;
        }
        out.push(l.to_string());
    }
    if !done {
        if !inside {
            out.push(String::new());
            out.push(head);
        }
        out.push(format!("{key}={value}"));
    }
    put(file, &(out.join("\n") + "\n"));
}

/// The app font and monospace font, everywhere (Qt follows at the next colour write, which
/// this starts).
/// The files are changed by the disk writer, queued before the first wait (so in the order the
/// choices were made): each is read, changed and written back, and two at once on different
/// threads (a font and an icon theme picked together, the colours' own kdeglobals write) could
/// each write over the other.
pub async fn apply_fonts(font: String, size: u32, mono: String, mono_size: u32) {
    let name = format!("{font} {size}");
    let ini = name.clone();
    crate::disk::write(move || gtk_ini("gtk-font-name", &ini));
    gsettings("font-name", &name).await;
    gsettings("monospace-font-name", &format!("{mono} {mono_size}")).await;
}

/// The shell's fonts for every app, put back at each start and colour change (they were set
/// only when chosen in Settings, so apps kept whatever was there before: GTK's Cantarell,
/// GNOME's Geist, fontconfig's Noto Sans): GTK and GNOME's settings (`apply_fonts`), and
/// fontconfig's `sans-serif` and `monospace`, which every other app asks for (Chromium and
/// Electron apps, mpv's OSD, Java, Wine), as GNOME and KDE set them. Written only when changed.
pub async fn fonts_everywhere() {
    let look = crate::config::load().look;
    let (font, size) = look.font();
    let (mono, mono_size) = look.mono();
    let (f, m) = (xml_escape(&font), xml_escape(&mono));
    let conf = format!(
        "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">\n\
         <!-- Written by kestrel: the shell's fonts as every app's sans-serif and monospace.\n\
         \x20    Chosen in kestrel's Settings > Appearance; edits here are overwritten. -->\n\
         <fontconfig>\n\
         \x20 <alias binding=\"strong\"><family>sans-serif</family><prefer><family>{f}</family></prefer></alias>\n\
         \x20 <alias binding=\"strong\"><family>system-ui</family><prefer><family>{f}</family></prefer></alias>\n\
         \x20 <alias binding=\"strong\"><family>monospace</family><prefer><family>{m}</family></prefer></alias>\n\
         </fontconfig>\n"
    );
    crate::disk::write(move || {
        put(
            &home().join(".config/fontconfig/conf.d/50-kestrel-fonts.conf"),
            &conf,
        );
    });
    apply_fonts(font, size, mono, mono_size).await;
}

fn xml_escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The icon theme, everywhere (its files by the disk writer, as `apply_fonts`'s).
pub async fn apply_icons(theme: String) {
    let t = theme.clone();
    crate::disk::write(move || write_icon_theme(&t));
    announce_icon_theme(&theme).await;
}

/// The icon theme in every file apps read it from: GTK 3 and 4's settings.ini, kdeglobals
/// `[Icons] Theme` and qt6ct.conf `[Appearance] icon_theme` (Qt apps under qt6ct read only
/// that one; it kept an older name when only kdeglobals was changed). The one place that
/// writes the name, so no app is left on another. Blocking: on the disk writer.
pub fn write_icon_theme(theme: &str) {
    gtk_ini("gtk-icon-theme-name", theme);
    let cfg = home().join(".config");
    set_ini(&cfg.join("kdeglobals"), "Icons", "Theme", theme);
    // Only where qt6ct is set up (`apptheme` makes the file whole, from kdeglobals).
    let qt = cfg.join("qt6ct/qt6ct.conf");
    if qt.is_file() {
        set_ini(&qt, "Appearance", "icon_theme", theme);
    }
}

/// Tells running apps the icon theme's name (gsettings, which the settings portal passes on),
/// once its files say it (`write_icon_theme`).
pub async fn announce_icon_theme(theme: &str) {
    gsettings("icon-theme", theme).await;
}

/// The cursor theme, everywhere ("one cursor everywhere"): XCURSOR_THEME goes into
/// settings.lua with the rest of the [hyprland] choices (written by the caller's save). Its
/// files by the disk writer, as `apply_fonts`'s.
pub async fn apply_cursor(theme: String, size: u32) {
    let t = theme.clone();
    crate::disk::write(move || {
        gtk_ini("gtk-cursor-theme-name", &t);
        put(
            &home().join(".local/share/icons/default/index.theme"),
            &format!("[Icon Theme]\nInherits={t}\n"),
        );
    });
    gsettings("cursor-theme", &theme).await;
    crate::services::hyprland::set_cursor(&theme, size).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_keys_replaced_or_added() {
        let dir = std::env::temp_dir().join(format!("kestrel-look-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("settings.ini");
        std::fs::write(
            &f,
            "[Settings]\ngtk-font-name=Cantarell 10\ngtk-theme-name=x\n",
        )
        .unwrap();
        set_gtk_ini(&f, "gtk-font-name", "Rubik 11");
        set_gtk_ini(&f, "gtk-icon-theme-name", "breeze");
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.contains("gtk-font-name=Rubik 11\n"));
        assert!(t.contains("gtk-icon-theme-name=breeze\n"));
        assert!(t.contains("gtk-theme-name=x\n"));
        let k = dir.join("kdeglobals");
        std::fs::write(
            &k,
            "[General]\nfont=a\n\n[Icons]\nTheme=old\n\n[KDE]\nx=1\n",
        )
        .unwrap();
        set_ini(&k, "Icons", "Theme", "new");
        let t = std::fs::read_to_string(&k).unwrap();
        assert!(t.contains("[Icons]\nTheme=new\n"));
        assert!(!t.contains("Theme=old"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live_fonts {
    /// The same lists as fc-list (by hand: `--ignored`).
    #[test]
    #[ignore]
    fn same_lists_as_fc_list() {
        let fc = |args: &[&str]| -> Vec<String> {
            let out = std::process::Command::new("fc-list")
                .args(args)
                .output()
                .unwrap();
            let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|l| l.split(',').next())
                .map(|f| f.trim().replace('\\', ""))
                .filter(|f| !f.is_empty())
                .collect();
            v.sort_by_key(|n| n.to_lowercase());
            v.dedup();
            v
        };
        let t = std::time::Instant::now();
        let (all, mono) = super::fonts();
        let (all, mono) = (
            all.expect("fontconfig lists the fonts"),
            mono.expect("and the monospace ones"),
        );
        println!(
            "{} families, {} monospace, in {:?}",
            all.len(),
            mono.len(),
            t.elapsed()
        );
        assert_eq!(all, fc(&[":", "family"]));
        assert_eq!(mono, fc(&[":spacing=100", "family"]));
    }
}

/// The installed font files (path, face index) that have `c`, from fontconfig's cache (no font
/// is opened; Chrome and Pango find fallbacks the same way), kept per character. None when
/// fontconfig cannot be asked. For text shaping's last fallback stage (`render::fonts`).
pub fn coverage(c: char) -> Option<std::sync::Arc<Vec<(std::path::PathBuf, u32)>>> {
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, Mutex};
    type Found = Option<Arc<Vec<(std::path::PathBuf, u32)>>>;
    static KNOWN: LazyLock<Mutex<HashMap<char, Found>>> = LazyLock::new(Default::default);
    if let Some(hit) = KNOWN.lock().ok()?.get(&c) {
        return hit.clone();
    }
    let found = (|| {
        let fc = fontconfig::Fontconfig::new()?;
        let mut pattern = fontconfig::Pattern::new(&fc).ok()?;
        let mut set = fontconfig::CharSet::new(&fc).ok()?;
        set.add_char(c).ok()?;
        pattern.add_charset(set).ok()?;
        let mut objects = fontconfig::ObjectSet::new(&fc).ok()?;
        objects.add(c"file").ok()?;
        objects.add(c"index").ok()?;
        let fonts = fontconfig::list_fonts(&pattern, Some(&objects)).ok()?;
        Some(Arc::new(
            fonts
                .iter()
                .filter_map(|f| {
                    let path = std::path::PathBuf::from(f.filename().ok()?);
                    let index = u32::try_from(f.face_index().ok()?).ok()?;
                    Some((path, index))
                })
                .collect(),
        ))
    })();
    if let Ok(mut known) = KNOWN.lock() {
        // Bounded: every character beyond Latin ever shaped (emoji, CJK in titles and
        // messages) was kept with its list of font files, for the life of the shell.
        if known.len() >= KNOWN_MAX {
            known.clear();
        }
        known.insert(c, found.clone());
    }
    found
}

/// The most characters `coverage` keeps (a few hundred bytes each: the files that have it).
const KNOWN_MAX: usize = 4096;
