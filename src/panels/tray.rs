//! The tray panel. Opened from the overflow button it lists every tray item: click to activate,
//! right-click or the chevron for its menu, the pin to keep it in the bar. Opened from a pinned
//! icon it shows that item's menu, rendered with kestrel's own rows; sub-menus open as a page
//! with a back row.

use crate::services::{icons, tray};
use crate::theme::tok;
use crate::theme::{Scheme, text};
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::collections::BTreeSet;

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
            ui::warm_picture(&p, tok::ICON_S);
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
            if st.path.pop().is_none() && st.from_list {
                st.item = None;
                st.menu = None;
                st.from_list = false;
            }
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

/// The tray panel on kestrel's own core: the same grid of apps or an app's menu, the parts
/// arriving in turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let (panels, cx) = super::cx::of(app);
    let st = &panels.tray;
    let s = cx.scheme;
    let msg = |m: Message| App::Panel(super::Message::Tray(m));
    let ghost = crate::ui::control::Kind::Ghost;
    let parts: Vec<(String, k::View)> = if st.item.is_none() {
        // Every tray app as a grid of icons with their names.
        const CELL: f32 = 70.0;
        const COLS: usize = 4;
        let items: Vec<&tray::Item> = cx.tray.items.iter().collect();
        if items.is_empty() {
            vec![(
                "empty".into(),
                el().w_full()
                    .padding(tok::NONE, tok::XXL)
                    .center()
                    .child(k::icon(Icon::LayoutGrid, tok::ICON_XL, s.ink_faint)),
            )]
        } else {
            items
                .chunks(COLS)
                .enumerate()
                .map(|(r, chunk)| {
                    let cells = chunk.iter().map(|&item| {
                        let pinned = st.pins.contains(&pin_key(item));
                        let name = if item.title.is_empty() {
                            item.id.clone()
                        } else {
                            item.title.clone()
                        };
                        let mut glyph = el().size(30.0, 30.0).center().child(k::tray_icon(
                            s,
                            item,
                            tok::ICON_XL,
                        ));
                        if pinned {
                            // Kept in the bar: a small accent dot on its corner.
                            glyph = glyph.child(
                                el().layer().child(
                                    el().size(6.0, 6.0)
                                        .at(25.0, 0.0)
                                        .radius(tok::FULL)
                                        .fill(rgba(s.accent)),
                                ),
                            );
                        }
                        let primary = if item.item_is_menu {
                            Message::Show(item.clone())
                        } else {
                            Message::Activate(item.clone())
                        };
                        k::kind(
                            col()
                                .key(item.key.clone())
                                .size(CELL, CELL)
                                .gap(tok::S)
                                .center()
                                .radius(tok::FULL)
                                .child(glyph)
                                .child(k::label(
                                    ui::fit(&name, text::CAPTION, CELL - 8.0),
                                    text::CAPTION,
                                    s.ink_dim,
                                )),
                            s,
                            ghost,
                        )
                        .on_press(send(msg(primary)))
                        .on_right_press(send(msg(Message::Show(item.clone()))))
                    });
                    (format!("row{r}"), row().gap(tok::XS).children(cells))
                })
                .collect()
        }
    } else {
        menu_core(st, s, &msg)
    };
    let pad = if st.item.is_none() { tok::L } else { tok::M };
    let gap = if st.item.is_none() { tok::XS } else { tok::XXS };
    col()
        .w_full()
        .padding(pad, pad)
        .gap(gap)
        .children(parts.into_iter().map(|(key, e)| section(e, &key)))
}

/// An app's menu on the core (`view` past the list): back row, "Keep in the bar", the items.
fn menu_core(
    st: &State,
    s: Scheme,
    msg: &dyn Fn(Message) -> crate::app::Message,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{el, row};
    let ghost = crate::ui::control::Kind::Ghost;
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
    let back_row = |t: String| {
        k::kind(
            row()
                .w_full()
                .h(tok::H_ROW)
                .padding(tok::L, tok::NONE)
                .gap(tok::M)
                .center_cross()
                .radius(tok::R_ROW())
                .child(k::icon(Icon::ChevronLeft, tok::ICON, s.ink_dim))
                .child(k::label(ui::ellipsize(&t, 28), text::BODY, s.ink_dim)),
            s,
            ghost,
        )
        .on_press(send(msg(Message::Back)))
    };
    let keep_row = || {
        let Some(item) = &st.item else {
            return el();
        };
        let key = pin_key(item);
        let pinned = st.pins.contains(&key);
        row()
            .w_full()
            .padding(tok::L, tok::S)
            .gap(tok::L)
            .center_cross()
            .child(k::icon(
                Icon::Pin,
                tok::ICON_S,
                if pinned { s.accent } else { s.ink_dim },
            ))
            .child(
                el().grow()
                    .child(k::label("Keep in the bar", text::BODY, s.ink)),
            )
            .child(k::switch(s, pinned, "keep", send(msg(Message::Pin(key)))))
    };
    let divider = || k::divider(s, tok::S, tok::XS);
    let mut out: Vec<(String, k::View)> = Vec::new();
    let Some(root) = &st.menu else {
        if st.item.as_ref().is_some_and(|i| i.menu.is_none()) {
            out.push(("keep".into(), keep_row()));
            return out;
        }
        let note = el().padding(tok::PANEL_PAD, tok::PANEL_PAD).child(k::label(
            if st.item.as_ref().is_some_and(|i| i.menu.is_none()) {
                format!("{title} has no menu")
            } else {
                "Loading…".to_string()
            },
            text::SMALL,
            s.ink_dim,
        ));
        if st.from_list {
            out.push(("back".into(), back_row(title)));
        }
        out.push(("note".into(), note));
        return out;
    };
    let current = st
        .path
        .last()
        .and_then(|id| find(root, *id))
        .unwrap_or(root);
    if !st.path.is_empty() || st.from_list {
        let back = if st.path.is_empty() {
            title.clone()
        } else {
            current.label.clone()
        };
        out.push(("back".into(), back_row(back)));
        out.push(("back-line".into(), divider()));
    }
    // Every app's own menu starts with whether it stays in the bar.
    if st.path.is_empty() {
        out.push(("keep".into(), keep_row()));
        out.push(("keep-line".into(), divider()));
    }
    let any_marks = current
        .children
        .iter()
        .any(|c| c.toggle.is_some() || c.icon.is_some());
    for (n, c) in current.children.iter().enumerate() {
        // Keyed by where it is in this menu (a sub-menu is a new page: new keys).
        let key = format!("{}-{n}", st.path.last().copied().unwrap_or(0));
        if c.separator {
            out.push((key, divider()));
            continue;
        }
        let fg = if c.enabled { s.ink } else { s.ink_faint };
        let blank = || el().size(tok::ICON_S, tok::ICON_S);
        let lead = match (c.toggle, &c.icon) {
            (Some(true), _) => k::icon(
                if c.radio {
                    Icon::CircleDot
                } else {
                    Icon::Check
                },
                tok::ICON_S,
                s.accent,
            ),
            (None, Some(name)) => icons::lookup(name)
                .and_then(|p| ui::sharp_file(&p, tok::ICON_S))
                .map_or_else(blank, |p| {
                    kestrel_ui::image(p)
                        .size(tok::ICON_S, tok::ICON_S)
                        .opacity(s.opacity)
                }),
            _ => blank(),
        };
        let has_sub = !c.children.is_empty();
        let mut r = row()
            .w_full()
            .h(tok::H_ROW)
            .padding(tok::L, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .radius(tok::R_ROW());
        if any_marks {
            r = r.child(lead);
        }
        r = r.child(
            el().grow()
                .child(k::label(ui::ellipsize(&c.label, 40), text::BODY, fg)),
        );
        if has_sub {
            r = r.child(k::icon(Icon::ChevronRight, tok::ICON_S, s.ink_dim));
        }
        let mut r = k::kind(r, s, ghost);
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
