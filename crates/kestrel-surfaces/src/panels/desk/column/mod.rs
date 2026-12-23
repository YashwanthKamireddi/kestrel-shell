//! The Desk's sheet and its column (DESIGN-SYSTEM §13, decision D3): a full-height sheet at
//! the screen's right edge under the bar. With the bar's `full` style it is one shape with the
//! bar and the screen frame (the window area's corners beside it are its concave corners,
//! `kestrel_ui::fillet`); with the floating styles it is a sheet at the bubbles' gap. Its
//! column, parted by hairline rules, each part hidden when it has nothing to show (DESIGN-v2 §3,
//! level 0): Quick (two tiles to a line), the levels (no heading), Now, Agents, Notifications,
//! Today, and the foot (the Power line, Settings, Lock). A section's heading has its page's door
//! at its end (`page`): every notification, what plays, the day, the agents, the AirPods.

#![deny(clippy::disallowed_methods)]

pub(super) mod agents;
pub(super) mod notes;
pub(super) mod now;
pub mod pods;
pub(super) mod privacy;
pub mod quick;
mod sections;
pub mod today;
pub use agents::ci_failed;
#[cfg(any(test, feature = "testing"))]
pub use agents::for_shots;
#[allow(unused_imports)]
pub use sections::{
    LEVEL_W, Transport, VALUE_W, button, choice, cover, door, end_slot, field, field_look,
    lead_glyph, lead_slot, level_mark, level_row, line, page_link, square, transport, transport_of,
    words,
};

use super::*;
use crate::theme::{Height, Ink, Mark, Role, Space, Surface};
use crate::ui::core::{self as k, View, rgba};
use crate::ui::{Kit, Shape};
use kestrel_ui::el;

/// The sheet's width: two tile columns whose names fit at `body` (DESIGN-SYSTEM §14).
pub const WIDTH: f32 = tok::PANEL_M;
/// The column's width inside the sheet's inset.
pub const INNER: f32 = WIDTH - 2.0 * Space::Related.px();

/// The most the Desk may be tall on the open panel's screen: down to the frame, or to the
/// bubbles' margin (`shell::hang::room`); None in the screen pictures, which have no screen.
/// Shorter, it is its content's height (DESIGN-SYSTEM §14): it hangs under the item it opened from
/// (from a key, at the bar's right end) as every hung panel does (`shell::hang`), its own edges,
/// corners and material drawn there.
pub fn room(cx: &Cx<'_>) -> Option<f32> {
    let frame = crate::shell::hang::frame(cx.config, cx.game_mode);
    cx.screen
        .map(|o| crate::shell::hang::room(cx.config.bar.style.floating(), frame, o.height))
}

/// How many of a list's rows the column previews, most first: as many as it has, then fewer,
/// down to none (the section's heading keeps its count and its page's door). The Desk fits its
/// screen as Control Center does: a list's preview gives way before anything scrolls (a
/// report 2026-12-15: "why do I have to scroll in it").
const PREVIEWS: [(usize, usize); 6] = [
    (usize::MAX, sections::NOTES_SHOWN),
    (usize::MAX, 1),
    (3, 1),
    (3, 0),
    (1, 0),
    (0, 0),
];

/// The column, `room` tall at most (the sheet's room; None: its own height). It takes the most
/// rows of its lists (agents, notifications) that fit the room (`PREVIEWS`); only with none of
/// them left and still taller (a small screen) does it scroll.
pub fn column(model: &Model<'_>, room: Option<f32>) -> View {
    let cx = &model.cx;
    let s = cx.scheme;
    let desk = ui::Column::DESK;
    let list = |(agents, notes): (usize, usize)| {
        ui::sections(
            s,
            [
                quick::table(model)
                    .and_then(|t| ui::section(s, "Quick", None, vec![t.key("quick")])),
                Some(sections::levels(model)),
                sections::now(model),
                sections::agents(model, agents),
                sections::notifications(model, notes),
                sections::today(model),
                Some(sections::foot(model)),
            ],
        )
        .key("sections")
    };
    let Some(h) = room else {
        return desk.of([list(PREVIEWS[0])]);
    };
    for most in PREVIEWS {
        let whole = desk.of([list(most)]);
        if kestrel_ui::measure(&whole, WIDTH) <= h {
            return whole;
        }
    }
    let least = PREVIEWS[PREVIEWS.len() - 1];
    desk.of([el().w_full().scroll(desk.room(h)).child(list(least))])
}

/// One action in a row's menu (Ctrl+K, a right click: DESIGN-v2 §11 rule 2): its glyph, its
/// words, the keys that do it straight away (Enter for the default, Ctrl+D for the destructive
/// one), what it does, and whether it is destructive (its mark in the bad colour).
pub struct Act {
    pub icon: Icon,
    pub words: String,
    pub keys: &'static [&'static str],
    pub press: crate::panels::Message,
    pub danger: bool,
    /// What it asks before it acts, where it can't be undone ("Forget AirPods?"): the first
    /// press asks in its row, the second acts (`press_of`).
    pub asks: Option<String>,
}

impl Act {
    pub fn new(icon: Icon, words: impl Into<String>, press: crate::panels::Message) -> Act {
        Act {
            icon,
            words: words.into(),
            keys: &[],
            press,
            danger: false,
            asks: None,
        }
    }

    /// The door to a Desk page, in its one name and icon (`Page::name`, `Page::icon`).
    pub fn page(p: DeskPage) -> Act {
        Act::new(p.icon(), p.name(), wrap(Message::Page(p)))
    }

    /// It can't be undone: asked first, in these words (`asks`).
    pub fn asks(mut self, question: String) -> Act {
        self.asks = Some(question);
        self
    }

    pub fn keys(mut self, keys: &'static [&'static str]) -> Act {
        self.keys = keys;
        self
    }

    pub fn danger(mut self) -> Act {
        self.danger = true;
        self
    }
}

/// A row with its action menu: Ctrl+K and a right click open the menu under it (never act:
/// CRITIQUE A15), listing every action with its keys (the Command surface's `action_row`), under
/// the row's words; a press on one does it and closes the menu. `acts` is read only while the
/// menu is open.
pub fn with_menu(
    st: &State,
    s: Scheme,
    key: &str,
    row: View,
    acts: impl FnOnce() -> Vec<Act>,
) -> View {
    let open = st.menu() == Some(key);
    let row = row.on_right_press(k::send(wrap(Message::Menu(Some(key.to_string())))));
    if !open {
        return row;
    }
    // Its keyboard place, where the keys come to the menu (a search field has them): lit.
    let at = key.starts_with("p-").then_some(st.menu_at());
    let items = acts().into_iter().enumerate().map(|(n, a)| {
        let r = act_row_of(s, &a, asked(st, key, &a), at == Some(n));
        let then = press_of(st, key, &a);
        r.key(format!("act-{n}"))
            .on_press(move |o: &mut k::Outbox| o.messages.extend(then.iter().cloned()))
    });
    ui::stack(Space::None).w_full().child(row).child(
        ui::row(Space::Inset)
            .w_full()
            .inset(Space::Related, Space::None)
            .child(sections::lead_slot())
            .child(ui::stack(Space::None).grow().children(items))
            .key(format!("{key}-menu")),
    )
}

/// Whether `a`, in the menu under row `key`, has asked its question (pressed once).
fn asked(st: &State, key: &str, a: &Act) -> bool {
    a.asks.is_some() && st.asked.is(&(key.to_string(), a.words.clone()))
}

/// What a press on `a` in the menu under row `key` sends (a click, Enter): one that can't be
/// undone (`Act::asks`) asks first, the menu staying with its question in the row (WORLD-UX §3
/// rule 4: one way to confirm); asked, or asking nothing, it acts and the menu closes.
pub fn press_of(st: &State, key: &str, a: &Act) -> Vec<crate::panels::Message> {
    if a.asks.is_some() && !asked(st, key, a) {
        return vec![wrap(Message::Ask(Some((key.to_string(), a.words.clone()))))];
    }
    vec![a.press.clone(), wrap(Message::Menu(None))]
}

/// One action's row: the one action row of every menu (`command::act_row_drawn`: Command's,
/// the overview's, the power menu's), its glyph in the bad colour when it is destructive (its
/// words stay ink: DESIGN-SYSTEM §3.4); `asked`, its question with ↵, the look of every asked
/// row; lit as the keyboard's place when `here`. (Its own `ui::core::action_row`, 36 px with
/// its own sides, sat beside 32 px destructive rows in one menu.)
pub fn act_row_of(s: Scheme, a: &Act, asked: bool, here: bool) -> View {
    let lit = if here { k::Lit::Keyboard } else { k::Lit::Rest };
    let (words, keys) = match &a.asks {
        Some(q) if asked => (q.as_str(), crate::ui::core::ASKED_KEYS),
        _ => (a.words.as_str(), a.keys),
    };
    let glyph = if a.danger || asked {
        k::icon(a.icon, Role::Body.icon(), Mark::Bad.color(s))
    } else {
        ui::icon(s, a.icon, Role::Body, Ink::Secondary)
    };
    crate::ui::core::act_row_drawn(s, glyph, words, keys, lit)
}

/// The open menu's actions on the Notifications page (its rows' keys, `p-…`), for the keys
/// typed in its search: the card the menu is under, found again by its key.
pub fn page_menu_acts(model: &Model<'_>, key: &str) -> Vec<Act> {
    let cx = &model.cx;
    let Some(card) = key.strip_prefix("p-") else {
        return Vec::new();
    };
    let (q, kind) = model.notes.filter();
    let groups = crate::panels::notifications::groups(cx.notifications, q, kind);
    if let Some(from) = card.strip_prefix('g') {
        return groups
            .iter()
            .find(|g| crate::panels::notifications::source(g[0]) == from)
            .map(|g| notes::acts(model, g))
            .unwrap_or_default();
    }
    let id: Option<u32> = card.strip_prefix('n').and_then(|n| n.parse().ok());
    groups
        .iter()
        .flatten()
        .find(|n| Some(n.id) == id)
        .map(|n| notes::acts(model, &[n]))
        .unwrap_or_default()
}

/// Whether `p`, a Desk page, has little to show of its own: Now with nothing playing and no
/// clock (only its focus start, which the column's Now also has). Such a page opens as the
/// column instead (a full-height sheet holding one row was mostly empty glass).
pub fn bare(model: &Model<'_>, p: DeskPage) -> bool {
    p == DeskPage::Now && sections::now_is_bare(model)
}

/// A page's frame, the Desk's one page head: the back button, its name, what stands beside it,
/// a rule, and what it holds, `room` tall at most (taller, it scrolls). Its back pops the
/// Desk's back stack, as Esc, the ← key and Backspace on an empty search do (`Message::Back`).
pub fn framed(s: Scheme, room: Option<f32>, name: &str, aside: Option<View>, body: View) -> View {
    let back = k::kind(
        square(Height::Control)
            .shaped(Shape::Sized(Height::Control))
            .child(ui::icon(s, Icon::ArrowLeft, Role::Body, Ink::Secondary)),
        s,
        crate::ui::control::Kind::Ghost,
    )
    .key("back")
    .on_press(k::send(wrap(Message::Back)));
    // The back button in a row's mark's place, so the page's name starts where its rows'
    // words do (the column's lead).
    let head = ui::Column::DESK
        .line(Height::Row)
        .child(back)
        .child(
            ui::row(Space::None)
                .grow()
                .child(ui::text_cut(s, name, Role::Title, Ink::Primary)),
        )
        .children(aside)
        .key("head");
    let desk = ui::Column::DESK;
    let body = match room {
        Some(h) => el()
            .w_full()
            .scroll(desk.room(h) - Height::Row.px() - tok::HAIR)
            .child(body)
            .key("body"),
        None => body,
    };
    desk.of([head, k::rule(s), body])
}
