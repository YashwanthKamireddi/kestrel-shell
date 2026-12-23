//! The tray panel. Opened from the bar's chevron (the one way to every app: the bar no longer
//! slides the hidden ones out beside it, B12) it lists every tray item: click to activate,
//! right-click or the chevron for its menu, the pin to keep it in the bar. Opened from a pinned
//! icon it shows that item's menu, rendered with kestrel's own rows; sub-menus open as a page
//! with a back row.
#![deny(clippy::disallowed_methods)]

use crate::services::{icons, tray};
use crate::theme::{Height, Ink, Role, Scheme, Space};
use crate::ui::{self, Icon, Kit, Shape};
use kestrel_runtime::Task;
use std::collections::BTreeSet;

/// One level back (`panels::back`: Esc, the head's ←, the ← key): out of a sub-menu, or from an
/// app's menu to the list it was opened from; false at the root (Esc then closes the tray). Its
/// registry had no back, so Esc in a sub-menu closed the whole tray (STRUCTURE-AUDIT A4).
pub fn back(st: &mut State) -> bool {
    if st.path.pop().is_some() {
        return true;
    }
    if !st.from_list {
        return false;
    }
    st.item = None;
    st.menu = None;
    st.from_list = false;
    true
}

pub struct State {
    /// The item whose menu is shown; None shows the list of all items.
    pub item: Option<tray::Item>,
    pub menu: Option<tray::MenuItem>,
    /// Path of sub-menu ids from the root.
    pub path: Vec<i32>,
    /// The menu was opened from the list, so Back returns to it.
    pub from_list: bool,
    /// Items kept in the bar; the rest live behind the overflow button.
    pub pins: BTreeSet<String>,
    /// Each app's menu as last read, so opening it again (or switching to it from another
    /// menu) shows it at once while it is read again.
    cache: std::collections::HashMap<String, Option<tray::MenuItem>>,
    /// A menu asked for whose app is not in the cache yet: the panel opens here once it
    /// arrives, whole (opening first showed "Loading…", jumped, then grew: a flicker).
    pub pending: Option<(kestrel_runtime::OutputId, kestrel_runtime::Rectangle)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            item: None,
            menu: None,
            path: Vec::new(),
            from_list: false,
            pins: load_pins(),
            cache: std::collections::HashMap::new(),
            pending: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Loaded(String, Option<tray::MenuItem>),
    Click(i32),
    Enter(i32),
    Back,
    /// Show this item's menu inside the list.
    Show(tray::Item),
    Activate(tray::Item),
    Pin(String),
}

/// The name an item is pinned under: its id, which survives restarts (the bus name does not).
pub fn pin_key(item: &tray::Item) -> String {
    if item.id.is_empty() {
        item.title.clone()
    } else {
        item.id.clone()
    }
}

fn load_pins() -> BTreeSet<String> {
    crate::state::get(|s| s.tray.pinned.clone())
}

fn save_pins(pins: &BTreeSet<String>) {
    crate::state::update(|s| s.tray.pinned = pins.clone());
}

type Act = super::action::Action<Message>;

/// Every row's icon in `m` (and its sub-menus) looked up and drawn at the size the rows show
/// it, so showing the menu only reads the picture cache.
fn warm_menu(m: &tray::MenuItem) {
    for c in &m.children {
        if let Some(p) = c.icon.as_deref().and_then(icons::lookup) {
            ui::warm_picture(&p, Role::Caption.icon());
        }
        warm_menu(c);
    }
}

fn load(st: &mut State, item: tray::Item) -> Act {
    st.path.clear();
    st.menu = st.cache.get(&item.key).cloned().flatten();
    let key = item.key.clone();
    let task = match &item.menu {
        Some(m) => {
            let menu = tray::menu(item.bus.clone(), m.clone());
            Act::Run(Task::perform(
                async move {
                    let m = menu.await;
                    // Its rows' icons found and drawn before it shows, off the UI thread
                    // (reading an app's SVGs there held it up to 57 ms).
                    if let Some(m) = m.clone() {
                        let _ = tokio::task::spawn_blocking(move || warm_menu(&m)).await;
                    }
                    m
                },
                move |m| Message::Loaded(key.clone(), m),
            ))
        }
        None => Act::None,
    };
    st.item = Some(item);
    task
}

/// Open the panel on `item`'s menu, or on the list of all items.
pub fn open(st: &mut State, item: Option<tray::Item>) -> Act {
    st.from_list = false;
    match item {
        Some(item) => load(st, item),
        None => {
            st.item = None;
            st.menu = None;
            st.path.clear();
            Act::None
        }
    }
}

/// The tray as it is now (`items`): the menus of apps gone from it are forgotten. An item is
/// named by its app's bus connection, new at every start of the app, so each restart kept
/// another menu for the life of the shell.
pub fn tray_changed(st: &mut State, items: &[tray::Item]) {
    st.cache
        .retain(|key, _| items.iter().any(|i| &i.key == key));
}

/// Whether `item`'s menu has been read before (so it can be shown at once).
pub fn cached(st: &State, item: &tray::Item) -> bool {
    item.menu.is_none() || st.cache.contains_key(&item.key)
}

/// Whether the panel currently shows `item` (None: the list).
pub fn showing(st: &State, item: Option<&tray::Item>) -> bool {
    match item {
        Some(i) => !st.from_list && st.item.as_ref().is_some_and(|t| t.key == i.key),
        None => st.item.is_none() || st.from_list,
    }
}

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::Loaded(key, m) => {
            st.cache.insert(key.clone(), m.clone());
            if st.item.as_ref().is_some_and(|i| i.key == key) {
                st.menu = m;
                // Asked for before it was known: the panel opens now, with the menu in it.
                if let Some((output, at)) = st.pending.take() {
                    return Act::Open {
                        kind: super::PanelKind::Tray,
                        output,
                        at,
                    };
                }
            }
        }
        Message::Enter(id) => st.path.push(id),
        Message::Back => {
            back(st);
        }
        Message::Show(item) => {
            let t = load(st, item);
            st.from_list = true;
            return t;
        }
        Message::Activate(item) => {
            let t = Task::future(tray::activate(item.bus, item.path, false));
            return Act::Run(t.discard()).and(Act::Close);
        }
        Message::Pin(key) => {
            if !st.pins.remove(&key) {
                st.pins.insert(key);
            }
            save_pins(&st.pins);
        }
        Message::Click(id) => {
            if let Some(item) = &st.item
                && let Some(menu) = &item.menu
            {
                let t = Task::future(tray::menu_event(item.bus.clone(), menu.clone(), id));
                return Act::Run(t.discard()).and(Act::Close);
            }
        }
    }
    Act::None
}

fn find(m: &tray::MenuItem, id: i32) -> Option<&tray::MenuItem> {
    if m.id == id {
        return Some(m);
    }
    m.children.iter().find_map(|c| find(c, id))
}

/// The tray in kestrel 2's hairline look. The list (the bar's chevron opens it: the one way to
/// every app, B12): a row per app (its icon, its name, its pin, kept in the bar while on, and
/// the chevron to its menu); a press activates it (or shows its menu, for an app whose icon is
/// its menu), a right click or Ctrl+K shows its menu. An app's menu: its name over a rule
/// (with the way back when it came from the list or a sub-menu), "Keep in the bar", then its
/// own rows: checks and radios, icons, rules for its separators, a chevron where a sub-menu
/// opens; what cannot be pressed is in the disabled ink.
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, Lit, send};
    use kestrel_ui::el;
    let panels = p;
    let st = &panels.tray;
    let s = cx.scheme;
    let msg = super::Message::Tray;
    if st.item.is_some() {
        let page = match &st.item {
            Some(i) => format!("menu-{}-{}", i.key, st.path.last().copied().unwrap_or(0)),
            None => String::new(),
        };
        return k::sheet(
            ui::stack(Space::None)
                .w_full()
                .children(
                    menu_core(st, s, &msg)
                        .into_iter()
                        .map(|(key, e)| e.key(&key)),
                )
                .key(&page),
        );
    }
    let n = cx.tray.items.len();
    let mut body = ui::stack(Space::None).w_full().child(
        k::sheet_head(
            s,
            "Tray",
            (n > 0).then(|| ui::figures(s, &ui::fmt::count(n), Role::Caption, Ink::Secondary)),
        )
        .key("head"),
    );
    if cx.tray.items.is_empty() {
        // Plainly empty: only a faint glyph (DESIGN rule 4).
        body = body.child(ui::empty(s, Icon::LayoutGrid).key("empty"));
    }
    for item in &cx.tray.items {
        let key = pin_key(item);
        let pinned = st.pins.contains(&key);
        let name = if item.title.is_empty() {
            item.id.clone()
        } else {
            item.title.clone()
        };
        let primary = if item.item_is_menu {
            Message::Show(item.clone())
        } else {
            Message::Activate(item.clone())
        };
        // Kept in the bar is "on": its pin's glyph in the accent (the mark, never words).
        let pin = k::kind(
            ui::row(Space::None)
                .tall(Height::Control)
                .inset(Space::Related, Space::None)
                .center()
                .shaped(Shape::Sized(Height::Control))
                .child(k::icon(
                    if pinned { Icon::Pin } else { Icon::PinOff },
                    Role::Body.icon(),
                    if pinned {
                        s.accent
                    } else {
                        Ink::Tertiary.color(s)
                    },
                )),
            s,
            Kind::Ghost,
        )
        .on_press(send(msg(Message::Pin(key))))
        .key("pin");
        let r = ui::row(Space::Inset)
            .w_full()
            .tall(Height::Row)
            .inset(Space::Related, Space::None)
            .center_cross()
            .child(k::tray_icon(s, item, Role::Title.icon()))
            .child(
                el().grow()
                    .child(ui::text_cut(s, name, Role::Body, Ink::Primary)),
            )
            .child(pin)
            .child(
                ui::glyph_button(
                    s,
                    Icon::ChevronRight,
                    Height::Control,
                    Some(msg(Message::Show(item.clone()))),
                )
                .key("menu"),
            );
        body = body.child(
            k::hairline(s, r, Lit::Rest)
                .key(item.key.clone())
                .on_press(send(msg(primary)))
                .on_right_press(send(msg(Message::Show(item.clone())))),
        );
    }
    k::sheet(body.key("apps"))
}

/// An app's menu: its name over a rule (the way back on it when there is one), "Keep in the
/// bar", then its own rows.
#[expect(
    clippy::disallowed_methods,
    reason = "a menu row's lead is an icon's box, so rows with and without one line up"
)]
fn menu_core(
    st: &State,
    s: Scheme,
    msg: &dyn Fn(Message) -> crate::panels::Message,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, Lit, send};
    use kestrel_ui::el;
    let title = st
        .item
        .as_ref()
        .map(|i| {
            if i.title.is_empty() {
                i.id.clone()
            } else {
                i.title.clone()
            }
        })
        .unwrap_or_default();
    let root = st.menu.as_ref();
    let current = root.map(|r| st.path.last().and_then(|id| find(r, *id)).unwrap_or(r));
    // The heading: the app's name (or the sub-menu's), with the way back where there is one.
    let name = match current {
        Some(c) if !st.path.is_empty() => c.label.clone(),
        _ => title.clone(),
    };
    let back = (!st.path.is_empty() || st.from_list).then(|| {
        ui::glyph_button(
            s,
            Icon::ArrowLeft,
            Height::Control,
            Some(msg(Message::Back)),
        )
        .key("back")
    });
    let mut out: Vec<(String, k::View)> = vec![(
        "head".into(),
        ui::stack(Space::None)
            .w_full()
            .child(
                ui::row(Space::Related)
                    .w_full()
                    .tall(Height::Row)
                    .inset(Space::Tight, Space::None)
                    .center_cross()
                    .children(back)
                    .child(
                        el().grow()
                            .inset(Space::Tight, Space::None)
                            .child(ui::text_cut(s, name, Role::Label, Ink::Secondary)),
                    ),
            )
            .child(k::rule(s)),
    )];
    // Every app's own menu starts with whether it stays in the bar.
    if st.path.is_empty()
        && let Some(item) = &st.item
    {
        let key = pin_key(item);
        let pinned = st.pins.contains(&key);
        out.push((
            "keep".into(),
            ui::row(Space::Inset)
                .w_full()
                .tall(Height::Row)
                .inset(Space::Related, Space::None)
                .center_cross()
                .child(ui::icon(s, Icon::Pin, Role::Body, Ink::Secondary))
                .child(
                    el().grow()
                        .child(ui::text(s, "Keep in the bar", Role::Body, Ink::Primary)),
                )
                .child(k::switch(s, pinned, "keep", send(msg(Message::Pin(key))))),
        ));
        out.push(("keep-line".into(), k::rule(s)));
    }
    let Some(current) = current else {
        // An app's menu not read yet: nothing said for the moment it takes (no loading words,
        // DESIGN.md); one without a menu has its pin alone.
        return out;
    };
    let any_marks = current
        .children
        .iter()
        .any(|c| c.toggle.is_some() || c.icon.is_some());
    let lead_px = Role::Body.icon();
    for (n, c) in current.children.iter().enumerate() {
        // Keyed by where it is in this menu (a sub-menu is a new page: new keys).
        let key = format!("{}-{n}", st.path.last().copied().unwrap_or(0));
        if c.separator {
            out.push((
                key,
                el().w_full()
                    .inset(Space::Related, Space::Tight)
                    .child(k::rule(s)),
            ));
            continue;
        }
        let fg = if c.enabled {
            Ink::Primary
        } else {
            Ink::Disabled
        };
        let blank = || el().size(lead_px, lead_px);
        // A check or a radio is chosen, never "on": in ink (DESIGN.md principle 2).
        let lead = match (c.toggle, &c.icon) {
            (Some(true), _) => ui::icon(
                s,
                if c.radio {
                    Icon::CircleDot
                } else {
                    Icon::Check
                },
                Role::Body,
                fg,
            ),
            (None, Some(name)) => icons::lookup(name)
                .and_then(|p| ui::sharp_file(&p, Role::Caption.icon()))
                .map_or_else(blank, |p| {
                    el().size(lead_px, lead_px).center().child(
                        kestrel_ui::image(p).size(Role::Caption.icon(), Role::Caption.icon()),
                    )
                }),
            _ => blank(),
        };
        let has_sub = !c.children.is_empty();
        let mut r = k::menu_row(
            s,
            any_marks.then_some(lead),
            c.label.clone(),
            fg,
            has_sub.then(|| ui::icon(s, Icon::ChevronRight, Role::Caption, Ink::Tertiary)),
            c.enabled.then_some(Lit::Rest),
        );
        if c.enabled {
            let m = if has_sub {
                Message::Enter(c.id)
            } else {
                Message::Click(c.id)
            };
            r = r.on_press(send(msg(m)));
        }
        out.push((key, r));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Esc goes back one level: out of a sub-menu, then to the list the menu came from, and
    /// only at the root closes the tray.
    #[test]
    fn back_leaves_a_sub_menu_then_the_menu_then_closes() {
        let mut st = State {
            path: vec![3, 7],
            from_list: true,
            ..State::default()
        };
        assert!(back(&mut st) && st.path == [3]);
        assert!(back(&mut st) && st.path.is_empty());
        assert!(back(&mut st) && !st.from_list);
        assert!(!back(&mut st), "at the list, Esc closes the tray");
    }

    #[test]
    fn the_menus_of_apps_gone_from_the_tray_are_forgotten() {
        let item = |key: &str| tray::Item {
            key: key.into(),
            bus: String::new(),
            path: String::new(),
            id: String::new(),
            title: String::new(),
            icon: None,
            menu: Some("/Menu".into()),
            item_is_menu: false,
            passive: false,
        };
        let mut st = State {
            item: None,
            menu: None,
            path: Vec::new(),
            from_list: false,
            pins: BTreeSet::new(),
            cache: std::collections::HashMap::new(),
            pending: None,
        };
        // An app started ten times: a new bus connection, a new item, each time.
        for n in 0..10 {
            let _ = update(&mut st, Message::Loaded(format!(":1.{n}/Item"), None));
        }
        let now = [item(":1.9/Item")];
        tray_changed(&mut st, &now);
        assert!(cached(&st, &now[0]));
        assert_eq!(st.cache.len(), 1);
    }
}
