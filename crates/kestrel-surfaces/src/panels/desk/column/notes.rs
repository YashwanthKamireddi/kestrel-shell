//! The Desk's Notifications page (what the notifications panel was, at parity: docs/qa/
//! B-panels.md): every notification by kind (People, Agents and dev, System, Apps: POWER-USERS
//! U5), each kind a scope chip with its count and Tab between them; a search over app, title
//! and text; one card per app (a group opens to each message), the one notification card
//! (`notifications::card`); Ctrl+K (or a right click) its app's choices: show, quiet, off, muted
//! for a while, let through Do not disturb, dismiss. The list's model is `panels::notifications`.

#![deny(clippy::disallowed_methods)]

use super::sections::{button, line};
use super::*;
use crate::panels::Message as Msg;
use crate::panels::notifications::{self as notes, Kind as NoteKind, Look};
use crate::services::notifications::Notification;
use crate::theme::{Height, Ink, Role, Space};

use crate::ui::control::Kind;
use crate::ui::core::{View, send};

/// Messages an open group lists (the panel's ten).
const LIMIT: usize = 10;

fn msg(m: notes::Message) -> Msg {
    crate::panels::Message::Notifications(m)
}

/// A quiet button with words, `Small` tall (Show less): the kit's, as Clear all and every
/// other page's (it had no outline and secondary ink).
fn small(s: Scheme, words: &str, m: Msg) -> View {
    ui::button_at(s, Height::Small, words, Kind::Ghost, None, Some(m))
}

/// The page: its name (and what holds the banners), the list, and Clear all at its foot,
/// apart from the list's frequent actions and asked first (DESIGN-SYSTEM §12 #6).
pub(in crate::panels::desk) fn page(model: &Model<'_>) -> (String, Option<View>, View) {
    let cx = &model.cx;
    let s = cx.scheme;
    let st = &model.notes;
    let list = cx.notifications;
    let held = if cx.dnd {
        Some("Do not disturb")
    } else if model.clocks.focusing() {
        Some("Focus")
    } else {
        None
    };
    let name = match held {
        Some(h) => format!("Notifications · {h}"),
        None => DeskPage::Notifications.name().to_string(),
    };
    // Empty by what is kept (`notes::kept`: an agent's own notices are the Agents page's), so
    // only hidden notices never read as a search that found nothing. What the list shows
    // (`notes::listed`) is what still needs the user; the rest is history a search finds.
    let shown = notes::listed_count(list);
    let kept = notes::kept_count(list);
    if kept == 0 {
        // A plainly empty list: only a faint glyph (CLAUDE.md rule 4); Restore while a
        // dismissal can be undone.
        return (
            name,
            None,
            ui::stack(Space::None)
                .w_full()
                .children(super::sections::restore(model, s))
                .child(ui::empty(s, Icon::Bell).key("empty")),
        );
    }
    let (q, kind) = st.filter();
    let mut body = ui::stack(Space::None).w_full();
    if let Some(r) = super::sections::restore(model, s) {
        body = body.child(r);
    }
    // A long list, or one with history behind it, can be searched (as macOS's and DMS's): by
    // app, title or text. Opened from a key, typing goes there at once.
    if kept > 3 || kept > shown {
        body = body.child(search(s, st.query()).key("search"));
    }
    body = body.child(scopes(s, list, q, kind).key("kinds"));
    let groups = notes::groups(list, q, kind);
    // Everything read and past its time, nothing searched: a plainly empty list.
    if groups.is_empty() && q.is_empty() {
        return (
            name,
            None,
            body.child(ui::empty(s, Icon::Bell).key("empty")),
        );
    }
    let clear = (shown > 0).then(|| clear_all(s));
    if groups.is_empty() {
        // Nothing found: says what was looked through.
        return (
            name,
            None,
            body.child(
                line(Height::Row)
                    .child(super::sections::lead_glyph(s, Icon::Search, Ink::Tertiary))
                    .child(ui::row(Space::None).grow().child(ui::text_cut(
                        s,
                        format!(
                            "No app, title or text matches \u{201c}{}\u{201d}",
                            crate::ui::ellipsize(q, notes::QUERY_SHOWN)
                        ),
                        Role::Body,
                        Ink::Secondary,
                    )))
                    .key("none"),
            ),
        );
    }
    let selected = st.selected_key(list);
    let mut shown_kind: Option<NoteKind> = None;
    let mut rows = ui::stack(Space::None).w_full().key("list");
    for g in &groups {
        let n = g[0];
        // Every kind shown: its name over its first group.
        let k_ = notes::kind_of(n);
        if kind.is_none() && shown_kind != Some(k_) {
            shown_kind = Some(k_);
            rows = rows.child(
                ui::Column::DESK
                    .heading(s, k_.name(), None)
                    .key(format!("kind-{k_:?}")),
            );
        }
        let from = notes::source(n);
        let open = g.len() > 1 && st.open(&from);
        if !open {
            let key = format!("g{from}");
            let here = at(selected.as_deref(), &key, g.len(), n.id);
            rows = rows.child(note_row(model, g, key, here));
            continue;
        }
        // Open: the app's name, Show less and dismiss all, then each message.
        rows = rows.child(
            line(Height::Control)
                .key(format!("group-{from}"))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    notes::app_name(n),
                    Role::BodyStrong,
                    Ink::Primary,
                )))
                .child(small(
                    s,
                    "Show less",
                    msg(notes::Message::Open(from.clone(), false)),
                ))
                .child(button(s, Icon::X, Some(msg(notes::dismissal(g))))),
        );
        for m in g.iter().take(LIMIT) {
            let key = format!("n{}", m.id);
            let here = at(selected.as_deref(), &key, 1, m.id);
            rows = rows.child(note_row(model, &[*m], key, here));
        }
    }
    // Clear all under what the list shows; a search's history alone has nothing to clear.
    let foot = clear.map(|c| ui::stack(Space::None).w_full().child(k::rule(s)).child(c));
    (name, None, body.child(rows).children(foot))
}

/// The list's foot: Clear all, at once, never asked: undone by Ctrl+Z or the Restore row that
/// takes the list's place (`app::undo`).
fn clear_all(s: Scheme) -> View {
    line(Height::Row)
        .key("clear")
        .child(ui::row(Space::None).grow())
        .child(
            super::super::wifi::button(s, "Clear all", Kind::Ghost, msg(notes::Message::ClearAll))
                .key("clear-all"),
        )
}

/// Whether the keyboard's place is on the card `want` (its card's key).
fn at(selected: Option<&str>, want: &str, count: usize, id: u32) -> bool {
    let lone = format!("n{id}");
    matches!(selected, Some(k) if k == want || (count == 1 && k == lone))
}

/// The search field (the kit's, its box on the column's edge); typing narrows the list, the
/// arrows and Enter go to it.
fn search(s: Scheme, value: &str) -> View {
    let field = kestrel_ui::field(
        value,
        crate::theme::text::run("", Role::Body.size(), Role::Body.weight()),
        "",
        super::sections::field_look(s),
        |o: &mut k::Outbox, q| o.messages.push(msg(notes::Message::Query(q))),
    )
    .focus_on_arrival();
    ui::Column::DESK
        .search(s, field)
        .on_press(send(msg(notes::Message::Search)))
}

/// The kinds as scope chips (every kind, then each that holds one), each with its count; the
/// chosen one a neutral well (DESIGN.md: never the accent).
fn scopes(s: Scheme, list: &[Notification], q: &str, kind: Option<NoteKind>) -> View {
    let n = notes::counts(list, q);
    let all: usize = n.iter().sum();
    let mut chips = vec![
        k::chip(s, "All", Some(all), kind.is_none())
            .key("kind-all")
            .on_press(send(msg(notes::Message::Kind(None)))),
    ];
    for (k_, c) in NoteKind::ALL.iter().zip(n).filter(|(_, c)| *c > 0) {
        chips.push(
            k::chip(s, k_.name(), Some(c), kind == Some(*k_))
                .key(format!("kind-{k_:?}"))
                .on_press(send(msg(notes::Message::Kind(Some(*k_))))),
        );
    }
    ui::Column::DESK.chips(chips)
}

/// One card (`notifications::card`) for `group` as the list shows it, keyed as the keyboard
/// knows it (`key`: its folded group's, or its message's), its app's choices under it when
/// asked.
fn note_row(model: &Model<'_>, group: &[&Notification], key: String, here: bool) -> View {
    let cx = &model.cx;
    let st = &model.notes;
    let (q, _) = st.filter();
    let n = group[0];
    let card = notes::card(
        cx.scheme,
        group,
        Look {
            more: st.more(n.id),
            query: q,
            keyboard: here,
            banner: false,
            replying: st
                .replying
                .as_ref()
                .filter(|(id, _)| group.iter().any(|g| g.id == *id))
                .map(|(_, t)| t.as_str()),
        },
    )
    .key(key.clone());
    super::with_menu(model.desk, cx.scheme, &format!("p-{key}"), card, || {
        acts(model, group)
    })
}

/// A notification's actions (Ctrl+K, a right click), each with its keys: open it (Enter: its
/// own action, else its model), its one-time code copied, its app's buttons; dismiss (Del) and
/// restore the last dismissed (Ctrl+Z); then its app's choices: show, quiet, off, muted for an
/// hour or until tomorrow, let through Do not disturb (Settings › Notifications' same, and
/// POWER-USERS U5).
pub(super) fn acts(model: &Model<'_>, group: &[&Notification]) -> Vec<super::Act> {
    let cx = &model.cx;
    use super::Act;
    let (n, count) = (group[0], group.len());
    let open = if count > 1 {
        Act::new(
            Icon::List,
            format!("Every one from {}", notes::app_name(n)),
            msg(notes::Message::Open(notes::source(n), true)),
        )
    } else {
        Act::new(Icon::ArrowOutward, "Open", msg(notes::tap(n, 1)))
    };
    let mut v = vec![open.keys(&["\u{21b5}"])];
    if count == 1 {
        if let Some(c) = notes::one_time_code(&n.summary, &n.body) {
            v.push(Act::new(
                Icon::Copy,
                format!("Copy {c}"),
                msg(notes::Message::Action(n.id, format!("kestrel-code:{c}"))),
            ));
        }
        for (key, words) in n
            .actions
            .iter()
            .filter(|(k, l)| k != "default" && !l.is_empty())
        {
            v.push(Act::new(
                Icon::ChevronRight,
                words.clone(),
                msg(notes::Message::Action(n.id, key.clone())),
            ));
        }
    }
    // The card's one target, as its ✕, a swipe and Ctrl+D.
    let dismiss = notes::dismissal(group);
    v.push(
        Act::new(
            Icon::X,
            if count > 1 { "Dismiss all" } else { "Dismiss" },
            msg(dismiss),
        )
        .keys(&["Ctrl", "D"])
        .danger(),
    );
    if model.dismissal.is_some() {
        v.push(
            Act::new(
                Icon::Undo,
                "Show again what was dismissed",
                msg(notes::Message::Restore),
            )
            .keys(&["Ctrl", "Z"]),
        );
    }
    let rules = &cx.config.notifications;
    let now = crate::clocks::unix_now();
    let until = crate::state::get(|st| st.muted_until.get(&n.app).copied()).filter(|t| *t > now);
    let rule = if rules.muted.contains(&n.app) {
        2
    } else if until.is_some() {
        3
    } else if rules.quiet.contains(&n.app) {
        1
    } else {
        0
    };
    let set = |r: u8| msg(notes::Message::Rule(n.app.clone(), r));
    let mark = |on: bool| if on { Icon::Check } else { Icon::Bell };
    let app_name = notes::app_name(n);
    v.push(Act::new(
        mark(rule == 0),
        format!("Show {app_name}\u{2019}s banners"),
        set(0),
    ));
    v.push(Act::new(
        mark(rule == 1),
        format!("{app_name}: quiet, in the list only"),
        set(1),
    ));
    v.push(Act::new(
        mark(rule == 2),
        format!("{app_name}: off"),
        set(2),
    ));
    match until {
        // One word set with Do not disturb's (its tile and page): "Until 14:30", "For 1 hour",
        // "Until tomorrow morning".
        Some(t) => v.push(Act::new(
            Icon::BellOff,
            format!(
                "Muted {}: hear it again",
                crate::panels::desk::until_words(t, cx.config.clock.format).to_lowercase()
            ),
            set(0),
        )),
        None => {
            v.push(Act::new(Icon::BellOff, "Mute for 1 hour", set(3)));
            v.push(Act::new(
                Icon::BellOff,
                "Mute until tomorrow morning",
                set(4),
            ));
        }
    }
    let through = rules.through.contains(&n.app);
    v.push(Act::new(
        mark(through),
        if through {
            format!("Hold {app_name} in Do not disturb")
        } else {
            format!("Let {app_name} through Do not disturb")
        },
        msg(notes::Message::Through(n.app.clone(), !through)),
    ));
    v
}
