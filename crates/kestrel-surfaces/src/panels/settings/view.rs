//! The window: the sidebar in its six groups beside the page shown (or the search's results),
//! and what the window and its pages ask of the search, the host and the keys. The pages' parts
//! are the page kit's (`kit`).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::Kit;
use crate::ui::core::View;

thread_local! {
    /// The Settings search, lowercased, while a view is being built (empty: everything).
    static QUERY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Whether a search is being typed (a page's parts that are not settings, its pictures and
/// lists' states, are left out of the results).
pub(super) fn searching() -> bool {
    QUERY.with(|q| !q.borrow().is_empty())
}

/// Whether `name` is shown for the search being typed (always when not searching).
pub(super) fn matches(name: &str) -> bool {
    QUERY.with(|q| {
        let q = q.borrow();
        q.is_empty() || name.to_lowercase().contains(q.as_str())
    })
}

/// This computer's name (a hotspot is named after it at first): the kernel's, as
/// `gethostname(2)` gives it (no file read on the UI thread, no made-up name).
pub(super) fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is writable for its length; gethostname NUL-terminates within it.
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if !ok {
        log::error!("gethostname: {}", std::io::Error::last_os_error());
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// A hotspot password: 12 letters and digits, none that read alike (0/O, 1/l/I), from the
/// kernel's random bytes (`getrandom(2)`); none when they can't be had, said as the error it
/// is (it was made from the clock then: a password anyone could guess, QA 2026-12-05).
pub(super) fn new_password() -> String {
    const SET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 12];
    // SAFETY: the buffer is writable for its length.
    let n = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
    if n != bytes.len() as isize {
        log::error!(
            "hotspot password: no random bytes ({}); type one",
            std::io::Error::last_os_error()
        );
        return String::new();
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
    kept(crate::ui::fmt::hertz(r).as_str().to_string())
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
    st.recording && st.page() == Page::Shortcuts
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

/// The pages' parts, for the page shown (`page`).
fn core_page(st: &State, cx: &Cx<'_>, page: Page) -> Vec<View> {
    match page {
        Page::Bar => bar_core(st, cx),
        Page::Appearance => appearance_core(st, cx),
        Page::Desk => desk_core(st, cx),
        Page::Command => command_core(st, cx),
        Page::Windows => windows_core(st, cx),
        Page::Plugins => plugins_core(st, cx),
        Page::Network => network_core(st, cx),
        Page::Sound => sound_core(st, cx),
        Page::Displays => displays_core(st, cx),
        Page::Keyboard => keyboard_core(st, cx),
        Page::Shortcuts => shortcuts_core(st, cx),
        Page::Mouse => mouse_core(st, cx),
        Page::Notifications => notifications_core(st, cx),
        Page::Privacy => privacy_core(st, cx),
        Page::ScreenTime => usage_core(st, cx),
        Page::Power => power_core(st, cx),
        Page::Apps => apps_core(st, cx),
        Page::Access => access_core(st, cx),
        Page::Agents => agents_core(st, cx),
        Page::System => system_core(cx),
        Page::About => about_core(st, cx),
        Page::Updates => updates_core(st, cx),
        Page::Storage => storage_core(st, cx),
        Page::DateTime => datetime_core(st, cx),
        Page::Account => account_core(st, cx),
        Page::Developer => developer_core(st, cx),
    }
}

/// The pages the search looks into: the shell's own, and the system pages whose data is read
/// when the search starts (`own`'s `Message::Query`).
const SEARCHED: [Page; 18] = [
    Page::Bar,
    Page::Appearance,
    Page::Desk,
    Page::Command,
    Page::Windows,
    Page::Plugins,
    Page::Network,
    Page::Sound,
    Page::Displays,
    Page::Keyboard,
    Page::Mouse,
    Page::Notifications,
    Page::Privacy,
    Page::Power,
    Page::Access,
    Page::Agents,
    Page::DateTime,
    Page::Developer,
];

/// Settings' window, `w` × `h` (DESIGN-SYSTEM §13): the sidebar (the search, a rule, the pages
/// in their six groups, each under its `Label`, the open one chosen) beside a standing rule,
/// and the page at a reading width, scrolling: its `Title`, the one line saying why a change
/// did not happen, then its groups a `Section` apart. While a search is typed, the pages found
/// and every searched page's matching settings under its name (macOS's results by pane). The
/// sidebar and the page are focus groups: Tab goes down the pages, then the page's controls.
/// Frosted: the compositor's blur under the panels' tint; Black: solid.
#[expect(
    clippy::disallowed_methods,
    reason = "the window is the size its compositor gave it; the sidebar, the reading column \
              and the sidebar headings' lead are its own named measures"
)]
pub fn core_window(st: &State, cx: &Cx<'_>, w: f32, h: f32) -> View {
    use super::kit::{group, line, pressable_row, send};
    use crate::ui::core::{Lit, hairline, rgba, rule, rule_down};
    use kestrel_ui::el;
    let s = cx.scheme;
    let cx = cx.with_scheme(s);
    let page = st.page();
    let mut root = el().size(w, h);
    root = if crate::theme::glass() {
        // A window among the apps' windows: their glass (`material::APP_TINT`).
        root.blur()
            .fill(rgba(s.base.scale_alpha(crate::theme::material::APP_TINT)))
    } else {
        root.fill(rgba(s.base))
    };
    // The search field: the kit's (its box, its glyph inside), as every search field.
    let search = ui::row(Space::None)
        .w_full()
        .tall(Height::Row)
        .center_cross()
        .child(ui::field_box(
            s,
            Icon::Search,
            kestrel_ui::field(
                st.query(),
                crate::theme::text::run("", Role::Body.size(), Role::Body.weight()),
                "Search",
                kestrel_ui::FieldLook {
                    text: rgba(Ink::Primary.color(s)),
                    placeholder: rgba(Ink::Tertiary.color(s)),
                    caret: rgba(Ink::Primary.color(s)),
                    selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
                },
                |o: &mut crate::ui::core::Outbox, v| {
                    o.messages.push(super::kit::app(Message::Query(v)));
                },
            ),
        ));
    // A page under an entry keeps its entry chosen in the sidebar.
    let page_row = |p: Page| {
        let on = p == page || page.parent() == Some(p);
        hairline(
            s,
            ui::row(Space::Inset)
                .key(p.name())
                .w_full()
                .tall(Height::Control)
                .inset(Space::Related, Space::None)
                .center_cross()
                .child(ui::icon(
                    s,
                    p.icon(),
                    Role::Body,
                    if on { Ink::Primary } else { Ink::Secondary },
                ))
                .child(ui::text_cut(s, p.name(), Role::Body, Ink::Primary)),
            if on { Lit::Chosen } else { Lit::Rest },
        )
        .on_press(send(Message::Pick(p)))
    };
    // A group's name over its pages, at their names' x (DESIGN-SYSTEM §2.3: headings start at
    // the titles', not at the icons'): the rows' inset, an icon's slot, the room after it.
    let heading = |t: &str| {
        ui::row(Space::Inset)
            .w_full()
            .tall(Height::Control)
            .inset(Space::Related, Space::None)
            .center_cross()
            .child(el().w(Role::Body.icon()))
            .child(ui::text_cut(s, t, Role::Label, Ink::Secondary))
    };
    let mut pages = ui::stack(Space::None).w_full();
    for (name, list) in GROUPS {
        // Plugins only once one is installed (or while its page is open).
        let shown = list
            .iter()
            .copied()
            .filter(|p| *p != Page::Plugins || !st.plugins.is_empty() || page == Page::Plugins);
        pages = pages.child(heading(name)).children(shown.map(page_row));
    }
    let side = ui::stack(Space::None)
        .key("side")
        .w(SIDEBAR)
        .h_full()
        .inset(Space::Related, Space::Related)
        .focus_group()
        .child(search)
        .child(rule(s))
        .child(
            el().w_full()
                .scroll(h - 2.0 * Space::Related.px() - Height::Row.px() - tok::HAIR)
                .child(pages),
        );
    // The page, or while searching every page's matching settings.
    let q = st.query().trim().to_lowercase();
    QUERY.with(|cell| *cell.borrow_mut() = q.clone());
    let title = |t: &str| ui::text(s, t, Role::Title, Ink::Primary);
    // A page under an entry: its title after a ‹, one level back (`Message::Back`, as Esc).
    let page_title = match page.parent() {
        Some(_) => ui::row(Space::Related)
            .center_cross()
            .child(super::kit::glyph_button(
                s,
                Icon::ChevronLeft,
                Some(Message::Back),
            ))
            .child(title(page.name())),
        None => title(page.name()),
    };
    let error = st.error.as_deref().map(|e| error_line(s, e));
    let mut body = ui::stack(Space::Section).w_full();
    if q.is_empty() {
        body = body
            .child(page_title)
            .children(error)
            .children(core_page(st, &cx, page));
    } else {
        body = body.child(title("Search")).children(error);
        // Pages first: by name or by what they hold; a press opens the page.
        let found: Vec<Page> = Page::all()
            .filter(|p| {
                p.name().to_lowercase().contains(&q)
                    || p.words().split_whitespace().any(|w| w.starts_with(&q))
            })
            .collect();
        let mut any = !found.is_empty();
        let chevron = || ui::icon(s, Icon::ChevronRight, Role::Caption, Ink::Tertiary);
        body = body.children(group(
            s,
            Some("Pages"),
            found
                .into_iter()
                .map(|p| {
                    Some(
                        pressable_row(
                            s,
                            line(Height::Row)
                                .key(p.name())
                                .child(ui::icon(s, p.icon(), Role::Body, Ink::Secondary))
                                .child(el().grow().child(ui::text_cut(
                                    s,
                                    p.name(),
                                    Role::Body,
                                    Ink::Primary,
                                )))
                                .child(chevron()),
                        )
                        .on_press(send(Message::Pick(p))),
                    )
                })
                .collect(),
        ));
        // Each searched page's settings that match, under its name.
        for p in SEARCHED {
            let parts = core_page(st, &cx, p);
            if parts.is_empty() {
                continue;
            }
            any = true;
            let head = hairline(
                s,
                line(Height::Control)
                    .child(ui::icon(s, p.icon(), Role::Body, Ink::Secondary))
                    .child(el().grow().child(ui::text_cut(
                        s,
                        p.name(),
                        Role::BodyStrong,
                        Ink::Primary,
                    )))
                    .child(chevron()),
                Lit::Rest,
            )
            .on_press(send(Message::Pick(p)));
            body = body.child(
                ui::stack(Space::Related)
                    .key(format!("found-{}", p.name()))
                    .w_full()
                    .child(head)
                    .children(parts),
            );
        }
        if !any {
            body = body.child(super::kit::empty(s, Icon::Search));
        }
    }
    QUERY.with(|cell| cell.borrow_mut().clear());
    // A reading width however wide the window.
    let reading = (w - SIDEBAR - tok::HAIR).min(READING_W + 2.0 * Space::Section.px());
    // A page each, keyed by it: each page starts at its top.
    let page_view = el()
        .key(format!("page-{}", page.name()))
        .grow()
        .h_full()
        .scroll(h)
        .focus_group()
        .child(
            ui::row(Space::None).w_full().center().child(
                el().w(reading)
                    .inset(Space::Section, Space::Section)
                    .child(body),
            ),
        );
    root.child(
        ui::row(Space::None)
            .layer()
            .child(side)
            .child(rule_down(s))
            .child(page_view),
    )
}

/// A change that did not happen, and why, under the page's title: the error's mark and its
/// words in ink, wrapped (DESIGN-SYSTEM §3.4: a state colours the mark, never the words).
fn error_line(s: Scheme, e: &str) -> View {
    let icon = Role::Body.icon();
    ui::row(Space::Related)
        .key("error")
        .w_full()
        .start_cross()
        .child(crate::ui::core::icon(Icon::Info, icon, Mark::Bad.color(s)))
        .child(ui::paragraph(
            s,
            e,
            Role::Body,
            Ink::Primary,
            READING_W - icon - Space::Related.px(),
        ))
}
