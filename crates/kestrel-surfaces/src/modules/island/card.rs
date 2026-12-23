//! The island's card: a flash grown into what can be done with it (a screenshot, a colour, a
//! QR code), drawn on kestrel's own core and hung by the shell (`render::Panels`). It was in
//! the bar's geometry file (STRUCTURE-AUDIT 2026-12-17 A2: the island in five files, three
//! places); the island's item, its moments and its card are one folder now.
//!
//! Its drawing predates the kit's rules (raw gaps and sizes): allowed here, as it was in the
//! bar's file, until the island cards' restyle (AUDIT-SURFACES §3 #6) moves it onto the kit.
#![allow(clippy::disallowed_methods)]

use crate::theme::tok;
use crate::ui::{self};

/// A colour card's format names' column (`expanded_core`), so the values line up.
const FORMAT_W: f32 = 44.0;

/// The island's flash opened into its card (a click on it): hung under the island, which keeps
/// showing the flash's row (a screenshot's words, a colour, a QR code, the break), what it is
/// (a screenshot large with what can be done with it, through its entry in the notification
/// list; one primary, at the trailing end). The card's surface: `App::sync_island_card`. The
/// pointer on it holds it
/// (`App::hold_card`). The volume and the clocks have no card: their homes are the Desk's
/// volume row and Desk › Now (DESIGN-SYSTEM §11). None when no flash has a card.
pub fn expanded_core(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
    flash: Option<&crate::modules::island::moment::Flash>,
    width: f32,
) -> Option<crate::ui::core::View> {
    use crate::modules::island::moment::FlashCard;
    use crate::panels::Message;
    use crate::theme::{Ink, Machine, Role};
    use crate::ui::control::Kind;
    use crate::ui::core::{rgba, send};
    use kestrel_ui::{col, row};
    let s = cx.scheme;
    let inner = width - 2.0 * tok::L;
    // The kit's buttons (a control's height, its corners by it: the cards' were pills, a second
    // button shape, audit 2026-12-16), their words and inks by their kind.
    let button = |name: &str, m: Message, k: Kind| crate::ui::button(s, name, k, None, true, m);
    // A card's buttons at its trailing end, as a dialog's foot.
    let centred = || row().w_full().end().gap(tok::S);
    // Capture's own (`App::capture_message`): a pin, text sent to an agent.
    let capture = crate::panels::Message::Capture;
    // Send: Command opened with it, a row for each coding agent's pane in herdr (C15); shown
    // only while one is there to paste into.
    let agents = cx.agents.iter().any(|a| a.herdr_pane.is_some());
    let body = if let Some((f, card)) = flash.and_then(|f| f.card.as_ref().map(|c| (f, c))) {
        match card {
            FlashCard::Shot {
                note,
                file,
                saved,
                preview,
            } => {
                let mut c = col().w_full().gap(tok::M);
                if let Some(p) = preview {
                    let h = inner * p.height() as f32 / p.width().max(1) as f32;
                    c = c.child(
                        kestrel_ui::image(p.clone())
                            .size(inner, h)
                            .radius(tok::R_ROW()),
                    );
                }
                let act = |key: String| {
                    crate::panels::Message::Notifications(
                        crate::panels::notifications::Message::Action(*note, key),
                    )
                };
                // In their places on the row; the less frequent go into More first.
                let mut items = vec![
                    Action::words("Open", act(format!("kestrel-open:{file}")), 3),
                    Action::words("Copy", act(format!("kestrel-copy:{file}")), 5),
                ];
                if !saved {
                    items.push(Action::words(
                        "Save",
                        act(format!("kestrel-save:{file}")),
                        4,
                    ));
                }
                // Pinned on top (P11); its path to an agent's pane, through Command (C15).
                items.push(Action::words(
                    "Pin",
                    capture(crate::panels::capture::Message::Pin(file.clone())),
                    2,
                ));
                if agents {
                    items.push(Action::agent(capture(
                        crate::panels::capture::Message::Send(file.as_str().into()),
                    )));
                }
                // Marking it up is what a fresh screenshot is most often for (macOS's
                // thumbnail opens Markup): the primary, at the trailing end.
                let edit = ("Edit", act(format!("kestrel-edit:{file}")));
                c.child(actions(p, cx, inner, *note, items, Some(edit)))
            }
            FlashCard::Copied { text: t, read } => {
                let first: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).take(3).collect();
                // What was copied, as a block of its own (the screenshot's picture's place):
                // loose lines under a centred title read as part of the card's chrome.
                let mut c = col()
                    .w_full()
                    .padding(tok::M, tok::M)
                    .gap(tok::XS)
                    .radius(tok::R_ROW())
                    .fill(rgba(s.ink.scale_alpha(tok::FILL)));
                for l in first {
                    c = c.child(card_line(
                        s,
                        l.trim(),
                        Role::Body,
                        Ink::Primary,
                        inner - 2.0 * tok::M,
                    ));
                }
                let mut items = vec![Action::words(
                    "Clipboard history",
                    Message::Run(crate::api::Command::Toggle(crate::api::Route::Command(
                        crate::panels::command::Scope::Clipboard,
                    ))),
                    0,
                )];
                // The text read off the screen, carried with the card, to an agent (C15).
                if let Some(read) = read.as_ref().filter(|_| agents) {
                    items.push(Action::agent(capture(
                        crate::panels::capture::Message::Send(read.clone()),
                    )));
                }
                col()
                    .w_full()
                    .gap(tok::M)
                    .child(c)
                    .child(actions(p, cx, inner, 0, items, None))
            }
            FlashCard::Colour { rgb } => {
                // The colour large (the screenshot's picture's place), then each format a row:
                // a click copies it, the one copied last ticked.
                let swatch = kestrel_ui::el()
                    .w_full()
                    .h(tok::H_ROW2)
                    .radius(tok::R_ROW())
                    .fill(rgba(crate::panels::picker::colour::color(*rgb)))
                    .border(tok::HAIR, rgba(s.line));
                let mut rows = col().w_full();
                for (name, value) in crate::panels::picker::colour::formats(*rgb) {
                    let copied = value == f.detail;
                    let r = row()
                        .key(name)
                        .w_full()
                        .h(tok::H_SMALL)
                        .padding(tok::M, tok::NONE)
                        .gap(tok::M)
                        .center_cross()
                        .radius(tok::R_CONTROL())
                        .child(kestrel_ui::el().w(FORMAT_W).child(ui::text(
                            s,
                            name,
                            Role::Caption,
                            Ink::Secondary,
                        )))
                        // A colour's code is machine text, as a hash is. It may shrink: the
                        // longest (OKLCH's) pushed its row's glyph 4 px out of line with the
                        // others' (shot sweep 2026-12-17); its few px run into the gap.
                        .child(kestrel_ui::el().grow().shrinks().child(ui::machine(
                            s,
                            value.clone(),
                            Machine::Body,
                            Ink::Primary,
                        )))
                        .child(ui::icon(
                            s,
                            if copied {
                                crate::ui::Icon::Check
                            } else {
                                crate::ui::Icon::Clipboard
                            },
                            Role::Body,
                            if copied { Ink::Primary } else { Ink::Secondary },
                        ));
                    rows = rows.child(
                        crate::ui::core::kind(r, s, Kind::Ghost)
                            .on_press(send(Message::CopyColour(*rgb, value))),
                    );
                }
                col().w_full().gap(tok::M).child(swatch).child(rows)
            }
            // The break reminder's question: put off for ten minutes, or taken (what it asks
            // for: the primary, at the trailing end).
            FlashCard::Break => centred()
                .child(button(
                    &format!(
                        "Snooze {}",
                        crate::ui::fmt::span(std::time::Duration::from_secs(
                            crate::screentime::SNOOZE
                        ))
                        .as_str()
                    ),
                    Message::Break(true),
                    Kind::Tonal,
                ))
                .child(button("Take a break", Message::Break(false), Kind::Primary)),
            FlashCard::Qr(qr) => qr_card(cx, qr, inner, &button),
        }
    } else {
        return None;
    };
    // It hangs under the island in every style (`shell::hang::from_island`), which keeps
    // showing the flash's own row itself. Its edge and material are where it hangs
    // (`shell::hang`).
    Some(
        col()
            .key("expanded")
            .w(width)
            .pad(tok::L, tok::L, tok::L, tok::L)
            .gap(tok::S)
            .child(body.key("body"))
            .on_hover(|b| b.messages.push(Message::CardHover(true)))
            .on_leave(|b| b.messages.push(Message::CardHover(false))),
    )
}

/// A QR code read off the screen, in the island's card: what it holds as a block of its own
/// (the copied text's place), then what can be done with it: Open for a link, Join for a Wi-Fi
/// network (its password never shown), the clipboard's history for plain text.
fn qr_card(
    cx: &crate::panels::cx::Cx<'_>,
    qr: &crate::modules::island::moment::QrCard,
    inner: f32,
    button: &dyn Fn(
        &str,
        crate::panels::Message,
        crate::ui::control::Kind,
    ) -> crate::ui::core::View,
) -> crate::ui::core::View {
    use crate::modules::island::moment::QrCard;
    use crate::panels::Message;
    use crate::services::qr::Security;
    use crate::theme::{Ink, Role};
    use crate::ui::control::Kind;
    use crate::ui::core::rgba;
    use kestrel_ui::{col, row};
    let s = cx.scheme;
    let block = || {
        col()
            .w_full()
            .padding(tok::M, tok::M)
            .gap(tok::XS)
            .radius(tok::R_ROW())
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
    };
    let text = |t: &str| {
        t.lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .map(|l| card_line(s, l.trim(), Role::Body, Ink::Primary, inner - 2.0 * tok::M))
            .collect::<Vec<_>>()
    };
    let centred = || row().w_full().end().gap(tok::S);
    let (held, action) = match qr {
        QrCard::Link(l) => (
            block().children(text(l)),
            Some(button(
                "Open",
                Message::Dispatch(crate::services::compositor::Action::Open(l.clone())),
                Kind::Primary,
            )),
        ),
        QrCard::Text(t) => (
            block().children(text(t)),
            Some(button(
                "Clipboard history",
                Message::Run(crate::api::Command::Toggle(crate::api::Route::Command(
                    crate::panels::command::Scope::Clipboard,
                ))),
                Kind::Tonal,
            )),
        ),
        QrCard::Wifi(w) => {
            let security = match w.security {
                Security::Open => "Open network",
                Security::Wpa => "WPA password",
                Security::Sae => "WPA3 password",
                Security::Wep => "WEP key",
                Security::Other => "Signs in with an account",
            };
            let joined = cx.net.ssid.as_deref() == Some(w.ssid.as_str());
            let joining = cx.connecting.is_some_and(|c| c.is(&w.ssid));
            let why = cx
                .net_error
                .filter(|(n, _)| *n == w.ssid)
                .map(|(_, e)| e.clone());
            let sub = if joined {
                "Connected".to_string()
            } else if joining {
                "Joining…".to_string()
            } else {
                why.unwrap_or_else(|| security.to_string())
            };
            let held = block().child(
                row()
                    .w_full()
                    .gap(tok::M)
                    .center_cross()
                    .child(ui::icon(s, crate::ui::Icon::Wifi, Role::Body, Ink::Primary))
                    .child(
                        col()
                            .child(card_line(
                                s,
                                &w.ssid,
                                Role::BodyStrong,
                                Ink::Primary,
                                inner - 2.0 * tok::M - Role::Body.icon() - tok::M,
                            ))
                            .child(ui::text(s, sub, Role::Caption, Ink::Secondary)),
                    ),
            );
            let can = !joined && !joining && w.security != Security::Other;
            (
                held,
                can.then(|| button("Join", Message::JoinCode(w.clone()), Kind::Primary)),
            )
        }
    };
    let mut c = col().w_full().gap(tok::M).child(held);
    if let Some(a) = action {
        c = c.child(centred().child(a));
    }
    c
}

/// One line of a card's words in `role` and `ink`, cut with "…" to `max` px.
fn card_line(
    s: crate::theme::Scheme,
    words: &str,
    role: crate::theme::Role,
    ink: crate::theme::Ink,
    max: f32,
) -> crate::ui::core::View {
    ui::text(s, ui::fit(words, role.size(), max), role, ink)
}

/// An action on a card's button row: its words (or the agents' mark alone), what it sends,
/// and when it goes into More (1 first; 0 never).
struct Action {
    words: &'static str,
    agent: bool,
    press: crate::panels::Message,
    fold: u8,
}

impl Action {
    fn words(words: &'static str, press: crate::panels::Message, fold: u8) -> Action {
        Action {
            words,
            agent: false,
            press,
            fold,
        }
    }

    /// Send to an agent: the agents' mark on the row (as Command's Send rows show it), its
    /// words in More; the least frequent, so the first to fold.
    fn agent(press: crate::panels::Message) -> Action {
        Action {
            words: "Send to agent",
            agent: true,
            press,
            fold: 1,
        }
    }

    /// Its width on the row: measured with the shell's fonts.
    fn width(&self) -> f32 {
        use crate::theme::Role;
        let content = if self.agent {
            tok::ICON_S
        } else {
            crate::panels::capture::words_width(self.words, Role::Body)
        };
        content + 2.0 * crate::theme::Space::Inset.px()
    }
}

/// A card's button row, `inner` wide: its actions in their places and the primary at the
/// trailing end, measured, never guessed: what does not fit goes into More (the least
/// frequent first), a press on which lists them under the row as a menu's rows (card `key`'s,
/// `panels::capture::State::more`). Never wider than the card.
fn actions(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
    inner: f32,
    key: u32,
    mut items: Vec<Action>,
    primary: Option<(&'static str, crate::panels::Message)>,
) -> crate::ui::core::View {
    use crate::theme::{Ink, Role};
    use crate::ui::Kit;
    use crate::ui::control::Kind;
    use crate::ui::core::send;
    use kestrel_ui::{col, row};
    let s = cx.scheme;
    // The kit's buttons (a control's height, its corners by it), as every dialog's foot: the
    // cards' were pills, a second button shape (audit 2026-12-16).
    let pad = crate::theme::Space::Inset.px();
    let words_w = |w: &str, r: Role| crate::panels::capture::words_width(w, r) + 2.0 * pad;
    let fixed = primary
        .as_ref()
        .map_or(0.0, |(w, _)| words_w(w, Role::BodyStrong));
    let more_w = words_w("More", Role::Body);
    let width = |items: &[Action], more: bool| {
        let n = items.len() + usize::from(primary.is_some()) + usize::from(more);
        items.iter().map(Action::width).sum::<f32>()
            + fixed
            + if more { more_w } else { 0.0 }
            + tok::S * n.saturating_sub(1) as f32
    };
    let mut folded = Vec::new();
    if width(&items, false) > inner {
        let mut order: Vec<u8> = items.iter().map(|a| a.fold).filter(|f| *f > 0).collect();
        order.sort_unstable();
        for f in order {
            if width(&items, true) <= inner {
                break;
            }
            if let Some(i) = items.iter().position(|a| a.fold == f) {
                folded.push(items.remove(i));
            }
        }
    }
    let button = |a: &Action| {
        if a.agent {
            crate::ui::core::kind(
                crate::ui::row(crate::theme::Space::None)
                    .tall(crate::theme::Height::Control)
                    .inset(crate::theme::Space::Inset, crate::theme::Space::None)
                    .center_cross()
                    .shaped(crate::ui::Shape::Sized(crate::theme::Height::Control))
                    .child(crate::ui::icon(
                        s,
                        crate::ui::Icon::Claude,
                        Role::Caption,
                        Ink::Primary,
                    )),
                s,
                Kind::Tonal,
            )
            .on_press(send(a.press.clone()))
        } else {
            crate::ui::button(s, a.words, Kind::Tonal, None, true, a.press.clone())
        }
    };
    let open = !folded.is_empty() && p.capture.more == Some(key);
    // At the trailing end, the primary last, as a dialog's foot.
    let mut line = row().w_full().end().gap(tok::S);
    for a in &items {
        line = line.child(button(a));
    }
    if !folded.is_empty() {
        line = line.child(crate::ui::button(
            s,
            "More",
            if open { Kind::Chosen } else { Kind::Tonal },
            None,
            true,
            crate::panels::Message::Capture(crate::panels::capture::Message::More(key)),
        ));
    }
    if let Some((w, m)) = primary {
        line = line.child(crate::ui::primary(s, w, false, true, m));
    }
    if !open {
        return line;
    }
    // More's actions, one row each, as a menu lists them.
    let mut menu = col().w_full();
    for a in &folded {
        menu = menu.child(
            crate::ui::core::menu_row(
                s,
                None,
                a.words,
                Ink::Primary,
                None,
                Some(crate::ui::core::Lit::Rest),
            )
            .key(a.words)
            .on_press(send(a.press.clone())),
        );
    }
    col().w_full().gap(tok::M).child(line).child(menu)
}
