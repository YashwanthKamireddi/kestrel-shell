//! The window, the sidebar and the parts every page is built from (rows, groups,
//! fields, pick lists, Hyprland options).

use super::*;

thread_local! {
    /// The Settings search, lowercased, while a view is being built (empty: everything).
    static QUERY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Whether `name` is shown for the search being typed (always when not searching).
pub(super) fn matches(name: &str) -> bool {
    QUERY.with(|q| {
        let q = q.borrow();
        q.is_empty() || name.to_lowercase().contains(q.as_str())
    })
}

/// Settings > Sound is showing (its live levels run then).
pub fn on_sound(st: &State) -> bool {
    st.page == Page::Sound && st.query.is_empty()
}

/// This computer's name (a hotspot is named after it at first).
pub(super) fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "kestrel".into())
}

/// A hotspot password: 12 letters and digits, none that read alike (0/O, 1/l/I).
pub(super) fn new_password() -> String {
    const SET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 12];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes))
        .is_err()
    {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (t >> (i * 5)) as u8;
        }
    }
    bytes
        .iter()
        .map(|b| SET[*b as usize % SET.len()] as char)
        .collect()
}

/// Seconds left before display changes go back (for the countdown).
pub fn display_countdown(st: &State) -> Option<u64> {
    st.pending
        .map(|(_, at)| KEEP_SECS.saturating_sub(at.elapsed().as_secs()))
}

/// "60 Hz" for a rate (a segment borrows its label).
pub(super) fn hz_name(r: f32) -> &'static str {
    kept(format!("{} Hz", r.round() as u32))
}

/// A label made at run time, kept for the life of the shell so a segment can borrow it. Each
/// distinct text is made once (rates, percents: a handful), so this never grows with redraws.
pub(super) fn kept(text: String) -> &'static str {
    static TEXTS: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut texts = TEXTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(t) = texts.iter().find(|t| **t == text) {
        return t;
    }
    let t: &'static str = Box::leak(text.into_boxed_str());
    texts.push(t);
    t
}

/// Whether Settings is recording a key combination (its keys go to the recorder).
pub fn recording(st: &State) -> bool {
    st.recording && st.page == Page::Shortcuts
}

/// A key press as Hyprland writes it ("SUPER + SHIFT + T"); None for modifiers alone and
/// keys a shortcut can't use.
pub fn combo(
    key: &kestrel_runtime::keyboard::Key,
    m: kestrel_runtime::keyboard::Modifiers,
) -> Option<String> {
    use kestrel_runtime::keyboard::Key;
    use kestrel_runtime::keyboard::key::Named;
    let name = match key {
        Key::Character(c) => {
            let c = c.to_uppercase();
            match c.as_str() {
                "/" => "Slash".into(),
                "." => "Period".into(),
                "," => "Comma".into(),
                ";" => "Semicolon".into(),
                "'" => "Apostrophe".into(),
                "[" => "BracketLeft".into(),
                "]" => "BracketRight".into(),
                "-" => "Minus".into(),
                "=" => "Equal".into(),
                "`" => "Grave".into(),
                "\\" => "Backslash".into(),
                c => c.to_string(),
            }
        }
        Key::Named(n) => match n {
            Named::Enter => "Return".into(),
            Named::Space => "Space".into(),
            Named::Tab => "Tab".into(),
            Named::Backspace => "BackSpace".into(),
            Named::Delete => "Delete".into(),
            Named::Home => "Home".into(),
            Named::End => "End".into(),
            Named::PageUp => "Prior".into(),
            Named::PageDown => "Next".into(),
            Named::ArrowLeft => "Left".into(),
            Named::ArrowRight => "Right".into(),
            Named::ArrowUp => "Up".into(),
            Named::ArrowDown => "Down".into(),
            Named::Insert => "Insert".into(),
            Named::PrintScreen => "Print".into(),
            n => {
                let d = format!("{n:?}");
                // F1…F24.
                if d.starts_with('F') && d[1..].parse::<u8>().is_ok() {
                    d
                } else {
                    return None;
                }
            }
        },
        _ => return None,
    };
    let mut parts: Vec<&str> = Vec::new();
    if m.logo() {
        parts.push("SUPER");
    }
    if m.control() {
        parts.push("CTRL");
    }
    if m.alt() {
        parts.push("ALT");
    }
    if m.shift() {
        parts.push("SHIFT");
    }
    // A shortcut needs a modifier (a plain letter would stop typing it), F-keys aside.
    if parts.is_empty() && !name.starts_with('F') {
        return None;
    }
    parts.push(&name);
    Some(parts.join(" + "))
}

/// The pages' parts on the core, for the page shown (`page`).
fn core_page(st: &State, cx: &Cx<'_>, page: Page) -> Vec<crate::ui::core::View> {
    match page {
        Page::Access => access_core(st, cx),
        Page::Plugins => plugins_core(st, cx),
        Page::Time => time_core(st, cx),
        Page::Defaults => defaults_core(st, cx),
        Page::Developer => developer_core(st, cx),
        Page::Mouse => mouse_core(st, cx),
        Page::Privacy => privacy_core(st, cx),
        Page::About => about_core(st, cx),
        Page::Startup => startup_core(st, cx),
        Page::Account => account_core(st, cx),
        Page::Updates => updates_core(st, cx),
        Page::Keyboard => keyboard_core(st, cx),
        Page::DateTime => datetime_core(st, cx),
        Page::Storage => storage_core(st, cx),
        Page::ScreenTime => usage_core(st, cx),
        Page::Shortcuts => shortcuts_core(st, cx),
        Page::Bluetooth => bluetooth_core(st, cx),
        Page::Appearance => appearance_core(st, cx),
        Page::Notifications => notifications_core(st, cx),
        Page::Power => power_core(st, cx),
        Page::Windows => windows_core(st, cx),
        Page::Displays => displays_core(st, cx),
        Page::Sound => sound_core(st, cx),
        Page::Network => network_core(st, cx),
        Page::Bar => bar_core(st, cx),
    }
}

/// Settings' window on kestrel's own core, `w` × `h`: the sidebar (the pages, the search), a
/// hairline, and the page (or, while searching, every page's matching settings) at a reading
/// width, scrolling. Frosted: the compositor's blur under the panels' tint; Black: solid.
pub fn core_window(st: &State, cx: &Cx<'_>, w: f32, h: f32) -> crate::ui::core::View {
    use super::kit::{app, send};
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, icon, label_w, rgba};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme.faded(1.0);
    let cx = cx.with_scheme(s);
    let page = st.page;
    let mut root = el().size(w, h);
    root = if crate::theme::glass() {
        root.blur().fill(rgba(s.base.scale_alpha(tok::GLASS)))
    } else {
        root.fill(rgba(s.base))
    };
    // Sidebar: the search, the pages (the open one on a soft neutral fill).
    let search = k::field_capsule(s, 34.0)
        .padding(tok::L, tok::NONE)
        .gap(tok::XS)
        .child(icon(Icon::Search, tok::ICON, s.ink_dim))
        .child(
            kestrel_ui::field(
                &st.query,
                text::run("", text::BODY, crate::theme::MEDIUM),
                "Search",
                kestrel_ui::FieldLook {
                    text: rgba(s.ink),
                    placeholder: rgba(s.ink_faint),
                    caret: rgba(s.ink),
                    selection: rgba(s.accent_soft),
                },
                |o: &mut crate::ui::core::Outbox, v| o.messages.push(app(Message::Query(v))),
            )
            .grow(),
        );
    let mut side = col()
        .w_full()
        .gap(tok::XXS)
        .child(el().padding(tok::L, tok::S).child(label_w(
            "Settings",
            text::HEADING,
            s.ink,
            theme::SEMIBOLD,
        )))
        .child(el().w_full().pad(0.0, 0.0, 0.0, tok::M).child(search));
    let shell_pages: Vec<Page> = SHELL
        .into_iter()
        .filter(|p| *p != Page::Plugins || !st.plugins.is_empty())
        .collect();
    let mut entries: Vec<Option<Page>> = shell_pages.into_iter().map(Some).collect();
    entries.push(None);
    entries.extend(SYSTEM.into_iter().map(Some));
    for p in entries {
        let Some(p) = p else {
            side = side.child(el().pad(tok::M, tok::L, tok::M, tok::XS).child(label_w(
                "System",
                text::CAPTION,
                s.ink_faint,
                theme::SEMIBOLD,
            )));
            continue;
        };
        let on = p == page;
        let fg = if on { s.ink } else { s.ink_dim };
        side = side.child(
            k::kind(
                row()
                    .key(p.name())
                    .w_full()
                    .h(36.0)
                    .padding(tok::L, tok::NONE)
                    .gap(tok::L)
                    .center_cross()
                    .radius(tok::R_ROW())
                    .child(icon(p.icon(), tok::ICON, fg))
                    .child(label_w(
                        p.name(),
                        text::BODY,
                        fg,
                        if on { theme::SEMIBOLD } else { theme::MEDIUM },
                    )),
                s,
                if on { Kind::Chosen } else { Kind::Ghost },
            )
            .on_press(send(Message::Page(p))),
        );
    }
    let side = el()
        .key("side")
        .w(SIDEBAR)
        .h_full()
        .padding(tok::L, tok::L)
        .child(el().w_full().scroll(h - 2.0 * tok::L).child(side));
    // The page, or while searching every page's matching settings.
    let q = st.query.trim().to_lowercase();
    QUERY.with(|cell| *cell.borrow_mut() = q.clone());
    let mut body = col().w_full().gap(tok::XL);
    if q.is_empty() {
        body = body
            .child(label_w(page.name(), text::HEADING, s.ink, theme::SEMIBOLD))
            .children(core_page(st, &cx, page));
    } else {
        body = body.child(label_w("Search", text::HEADING, s.ink, theme::SEMIBOLD));
        // Pages first: by name or by what they hold, a click opens the page.
        let pages: Vec<Page> = Page::all()
            .filter(|p| {
                p.name().to_lowercase().contains(&q)
                    || p.words().split_whitespace().any(|w| w.starts_with(&q))
            })
            .collect();
        if !pages.is_empty() {
            body = body.child(
                col()
                    .w_full()
                    .gap(tok::XXS)
                    .children(pages.into_iter().map(|p| {
                        k::kind(
                            row()
                                .key(p.name())
                                .w_full()
                                .h(40.0)
                                .padding(tok::L, tok::NONE)
                                .gap(tok::L)
                                .center_cross()
                                .radius(tok::R_ROW())
                                .child(icon(p.icon(), tok::ICON, s.ink_dim))
                                .child(el().grow().child(label_w(
                                    p.name(),
                                    text::BODY,
                                    s.ink,
                                    theme::MEDIUM,
                                )))
                                .child(icon(Icon::ChevronRight, tok::ICON_S, s.ink_faint)),
                            s,
                            Kind::Tonal,
                        )
                        .on_press(send(Message::Page(p)))
                    })),
            );
        }
        // The pages searched (the system pages that have been read: the quick ones).
        for p in [
            Page::Bar,
            Page::Appearance,
            Page::Time,
            Page::Plugins,
            Page::Power,
            Page::Access,
            Page::Keyboard,
            Page::Mouse,
            Page::Windows,
            Page::DateTime,
            Page::Notifications,
        ] {
            body = body.children(core_page(st, &cx, p));
        }
    }
    QUERY.with(|cell| cell.borrow_mut().clear());
    // A comfortable reading width however wide the window.
    let reading = (w - SIDEBAR - 1.0).min(READING_W + 2.0 * tok::XXL);
    let page_view = el()
        .key(format!("page-{}", page.name()))
        .grow()
        .h_full()
        .scroll(h)
        .child(
            row()
                .w_full()
                .center()
                .child(el().w(reading).padding(tok::XXL, tok::XXL).child(body)),
        );
    root.child(
        row()
            .layer()
            .child(side)
            .child(
                el().w(1.0)
                    .h_full()
                    .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity))),
            )
            .child(page_view),
    )
}
