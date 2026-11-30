//! Overview (`kestrel toggle overview`): where everything is open. The workspaces that have
//! windows (and the one you are on), each a plain card with its windows drawn where they are, as
//! live pictures; the panel is only as wide as its cards (no search, no title line: design
//! call). Nothing is marked until you choose: a thin ring shows the window under the pointer
//! (gone when it leaves) or the one Tab and the arrows reached; Enter or a click goes there, a
//! click on a card's empty part to its workspace. Ctrl+K or the Menu key (no right click: the owner's
//! call 2026-11-25, the overview is driven from the keyboard) shows what can be done to the
//! window (`window_menu`: fullscreen, float, pin, move, its window
//! rule, force quit, close) in a menu over its workspace's card; the overview stays open to
//! show what it did.
//! On kestrel's own core (it replaced the iced window switcher, design call 2026-11-22).

use std::collections::HashMap;
use std::sync::Arc;

use super::PanelKind;
use super::cx::Cx;
use crate::services::{apps, hyprland};
use crate::theme::{self, text, tok};
use crate::ui::Picture;
use kestrel_runtime::Task;
use kestrel_scene::tiny_skia::Pixmap;

/// All workspaces in one compact row.
const COLUMNS: usize = 5;
const GAP: f32 = 14.0;
pub const WIDTH: f32 = 1300.0;
const PAD: f32 = 16.0;
/// The line under each card (number and what is there).
const CAPTION: f32 = 20.0;
/// Between a card and its caption.
const CAPTION_GAP: f32 = 8.0;

#[derive(Default)]
pub struct State {
    /// Address of the selected window.
    selected: Option<String>,
    /// Waiting to open (until its fresh pictures are in): its number, screen and place.
    pending: Option<(u64, kestrel_runtime::OutputId, kestrel_runtime::Rectangle)>,
    token: u64,
    /// Live pictures of the windows, by address, at their tile's size (kept between opens so
    /// the overview shows them at once; refreshed on each open, off the UI thread).
    previews: HashMap<String, Ready>,
    /// Each window's app icon at its tile's size (by class, then the size's bits), drawn on a
    /// tile with no picture yet: prepared with the windows, off the UI thread (`icon_jobs`).
    /// They were looked up and decoded while drawing, at sizes nothing had prepared.
    icons: HashMap<String, HashMap<u32, Option<Picture>>>,
    /// A window's menu, when shown.
    menu: Option<Menu>,
    /// The windows there when it opened: one that came later has no picture for a moment.
    at_open: std::collections::HashSet<String>,
    /// Windows the focus left, pictured once it rests (`refresh_left`), and that rest's number.
    left: Vec<String>,
    rest: u64,
}

/// A window's menu: the window (by address), the row the keys are on, and an action asked
/// once ("Force quit Firefox?").
struct Menu {
    address: String,
    selected: usize,
    armed: Option<super::window_menu::Do>,
}

/// App icons prepared off the UI thread: the class, the size's bits, the picture.
pub type Icons = Vec<(String, u32, Option<Picture>)>;

/// A window's picture, rounded at a tile's size.
struct Ready {
    size: (u32, u32),
    picture: Arc<Pixmap>,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Go to a workspace (its card's number), closing the overview.
    Workspace(i32),
    /// Go to a window, closing the overview.
    Focus(String),
    /// A window's menu (a right click).
    Menu(String),
    /// The pointer came onto a row of the menu.
    MenuHover(usize),
    /// A row of the menu pressed.
    MenuDo(usize),
    Submit,
    /// The pointer came onto a window: it becomes the selection.
    Hover(String),
    /// The pointer left a window: it is no longer marked.
    Unhover(String),
    /// New pictures of windows that changed, from the live stream while open.
    Live(Vec<crate::services::previews::Frame>),
    /// The pictures taken before opening (`prepare`), with the icons of windows without
    /// one: kept, then the overview opens.
    Fresh(u64, Vec<crate::services::previews::Frame>, Icons),
    /// Icons of windows without a picture, prepared while it was closed or showed them.
    Icons(Icons),
    /// The focus has rested since that change (`refresh_left`).
    Rested(u64),
}

type Act = super::action::Action<Message>;

pub fn open(st: &mut State) -> Act {
    // Nothing marked until the pointer or a key chooses.
    st.selected = None;
    st.menu = None;
    // Positions change without an event (resizing): read them fresh.
    Act::ReadHyprland
}

/// Opening: the pictures are taken first (all at once, about a frame) and it opens with them,
/// so it shows the windows as they are now, never an old picture changing in front of you (a
/// kept picture of a playing video changed a moment after the overview opened: a recording
/// 2026-11-25); a slow compositor gets `WAIT`, then it opens with what it has (kept pictures
/// for windows that did not answer).
pub fn prepare(
    st: &mut State,
    hypr: &hyprland::State,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
) -> Act {
    const WAIT: std::time::Duration = std::time::Duration::from_millis(90);
    // Only what is not kept fresh already: the window you are in (it is what changed while you
    // used it) and any without a picture at its tile's size. The others were taken as you
    // left them (`refresh_left`), so opening waits for one picture, not every window's.
    let focused = hypr.window_address.as_str();
    let jobs: Vec<_> = live_jobs(hypr)
        .into_iter()
        .filter(|j| {
            j.address == focused
                || st
                    .previews
                    .get(&j.address)
                    .is_none_or(|r| r.size != (j.width.max(1), j.height.max(1)))
        })
        .collect();
    st.token += 1;
    let token = st.token;
    st.pending = Some((token, output, at));
    // Opening pictures what it needs; the windows left before wait for no rest (and the live
    // pictures follow every window while it is open).
    st.left.clear();
    st.rest += 1;
    let icons = prepare_icons(icon_jobs(st, hypr));
    Act::Run(Task::perform(
        async move { futures::join!(crate::services::previews::snapshot(jobs, WAIT), icons) },
        move |(frames, icons)| Message::Fresh(token, frames, icons),
    ))
}

/// How long the focus must rest before the windows it left are pictured (`refresh_left`).
const FOCUS_REST: std::time::Duration = std::time::Duration::from_secs(1);

/// The window just left (`address`: focus moved to another): its picture taken in the
/// background, so the overview opens with it current (Windows keeps its task view's
/// thumbnails the same way, from the window as it was left). Taken once the focus has rested
/// (`FOCUS_REST`), every window left meanwhile in one picture round: each focus change took
/// a full-size copy of the window (a GPU-to-CPU copy in the compositor) and woke the screen
/// sharing detector, so cycling through windows took one per window passed.
pub fn refresh_left(st: &mut State, address: &str) -> Act {
    if !st.left.iter().any(|a| a == address) {
        st.left.push(address.to_string());
    }
    st.rest += 1;
    let rest = st.rest;
    Act::Run(Task::perform(tokio::time::sleep(FOCUS_REST), move |()| {
        Message::Rested(rest)
    }))
}

/// The focus rested (`refresh_left`): the windows left since are pictured, unless it moved
/// again (a later rest does it) or the overview opened (it takes its own).
fn rested(st: &mut State, hypr: &hyprland::State, rest: u64) -> Act {
    if rest != st.rest {
        return Act::None;
    }
    let left = std::mem::take(&mut st.left);
    let jobs: Vec<_> = live_jobs(hypr)
        .into_iter()
        .filter(|j| left.contains(&j.address))
        .collect();
    if jobs.is_empty() {
        return Act::None;
    }
    Act::Run(Task::perform(
        crate::services::previews::snapshot(jobs, std::time::Duration::from_millis(250)),
        Message::Live,
    ))
}

/// Pictures for windows that have none at their tile's size yet (a window opened or was
/// resized), taken in the background while the overview is closed.
pub fn refresh_missing(st: &State, hypr: &hyprland::State) -> Act {
    let jobs: Vec<_> = live_jobs(hypr)
        .into_iter()
        .filter(|j| {
            st.previews
                .get(&j.address)
                .is_none_or(|r| r.size != (j.width.max(1), j.height.max(1)))
        })
        .collect();
    let icons = icon_jobs(st, hypr);
    let mut tasks = Vec::new();
    if !jobs.is_empty() {
        tasks.push(Task::perform(
            crate::services::previews::snapshot(jobs, std::time::Duration::from_millis(250)),
            Message::Live,
        ));
    }
    if !icons.is_empty() {
        tasks.push(Task::perform(prepare_icons(icons), Message::Icons));
    }
    if tasks.is_empty() {
        return Act::None;
    }
    Act::Run(Task::batch(tasks))
}

/// The size a window's app icon is drawn at on a tile of `bw` × `bh`.
fn icon_px(bw: f32, bh: f32) -> f32 {
    (bw.min(bh) * 0.4).clamp(14.0, 28.0)
}

/// The app icons the cards would draw and are not prepared: each shown window without a
/// picture, its class at its tile's icon size (once each).
fn icon_jobs(st: &State, hypr: &hyprland::State) -> Vec<(String, f32)> {
    let (cw, ch) = card_size();
    let mut out: Vec<(String, f32)> = Vec::new();
    for w in hypr.windows.iter().filter(|w| w.workspace > 0) {
        if st.previews.contains_key(&w.address) {
            continue;
        }
        let (_, _, bw, bh) = tile_rect(w, cw, ch);
        let px = icon_px(bw, bh);
        let ready = st
            .icons
            .get(&w.class)
            .is_some_and(|m| m.contains_key(&px.to_bits()));
        if !ready && !out.iter().any(|(c, p)| *c == w.class && *p == px) {
            out.push((w.class.clone(), px));
        }
    }
    out
}

/// `jobs`' icons looked up and decoded on a blocking thread (the whole of it: a task runs on
/// the UI thread until it first waits).
async fn prepare_icons(jobs: Vec<(String, f32)>) -> Icons {
    if jobs.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || {
        jobs.into_iter()
            .map(|(class, px)| {
                let pic = crate::ui::core::app_icon_picture(&class, px);
                (class, px.to_bits(), pic)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// The windows to keep live while the overview is open, each at its tile's size.
pub fn live_jobs(hypr: &hyprland::State) -> Vec<crate::services::previews::Job> {
    let (cw, ch) = card_size();
    hypr.windows
        .iter()
        // Only windows the overview draws (special workspaces are never shown).
        .filter(|w| w.workspace > 0)
        .map(|w| {
            let (_, _, bw, bh) = tile_rect(w, cw, ch);
            crate::services::previews::Job {
                address: w.address.clone(),
                width: bw as u32,
                height: bh as u32,
                radius: 7,
            }
        })
        .collect()
}

/// Where a window sits on its card (inset, so a selected window's ring never meets the
/// card's rounded edge), never off it.
fn tile_rect(w: &hyprland::Window, cw: f32, ch: f32) -> (f32, f32, f32, f32) {
    const INSET: f32 = 5.0;
    let (sw, _) = w.screen;
    let k = (cw - 2.0 * INSET) / sw.max(1.0);
    // At least 16 × 12, and always on the card: a window at a screen's edge (or past it) left
    // less than the minimum, and `clamp(min, max)` with max < min panicked (76 crashes on
    // 2026-11-15).
    let (min_w, min_h) = (16.0, 12.0);
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let x = INSET + finite(w.x * k).clamp(0.0, (cw - 2.0 * INSET - min_w).max(0.0));
    let y = INSET + finite(w.y * k).clamp(0.0, (ch - 2.0 * INSET - min_h).max(0.0));
    (
        x,
        y,
        (w.w * k).min(cw - INSET - x).max(min_w),
        (w.h * k).min(ch - INSET - y).max(min_h),
    )
}

/// A workspace card's picture size (for a 16:9 screen).
pub fn card_size() -> (f32, f32) {
    let w = (WIDTH - 2.0 * PAD - (COLUMNS as f32 - 1.0) * GAP) / COLUMNS as f32;
    (w, w * 9.0 / 16.0)
}

/// The workspaces shown: those with windows, and the one you are on.
fn workspace_ids(hypr: &hyprland::State) -> Vec<i32> {
    let current = hypr.active_on(&hypr.focused_monitor);
    let mut ids: Vec<i32> = hypr
        .windows
        .iter()
        .map(|w| w.workspace)
        .filter(|id| *id > 0)
        .chain(current)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Windows of a workspace as they are seen: tiled top-left first, floating ones last; a
/// fullscreen or maximized window covers the rest, so it is the only one.
fn windows_on(hypr: &hyprland::State, id: i32) -> Vec<&hyprland::Window> {
    let mut v: Vec<&hyprland::Window> = hypr.windows.iter().filter(|w| w.workspace == id).collect();
    if let Some(top) = v
        .iter()
        .filter(|w| w.fullscreen > 0)
        .min_by_key(|w| (std::cmp::Reverse(w.fullscreen), w.focus))
    {
        return vec![*top];
    }
    v.sort_by(|a, b| {
        (a.floating, a.y as i32 / 40, a.x as i32).cmp(&(b.floating, b.y as i32 / 40, b.x as i32))
    });
    v
}

/// Every window in on-screen order, with its card index.
fn order(hypr: &hyprland::State) -> Vec<(usize, &hyprland::Window)> {
    workspace_ids(hypr)
        .into_iter()
        .enumerate()
        .flat_map(|(card, id)| windows_on(hypr, id).into_iter().map(move |w| (card, w)))
        .collect()
}

/// The window you were in.
fn focused(hypr: &hyprland::State) -> Option<String> {
    hypr.windows
        .iter()
        .min_by_key(|w| w.focus)
        .map(|w| w.address.clone())
}

/// Goes to a window once the overview is gone: focused while it still held the keyboard,
/// Hyprland gave the focus back to the old window as its layer closed (the switcher's lesson).
fn focus(address: &str) -> Act {
    Act::CloseThen(crate::services::compositor::Action::FocusWindow(
        String::from(address),
    ))
}

pub fn update(st: &mut State, m: Message, cx: &Cx) -> Act {
    let hypr = cx.hypr;
    match m {
        Message::Workspace(id) => {
            return Act::Dispatch(crate::services::compositor::Action::FocusWorkspace(id))
                .and(Act::Close);
        }
        Message::Focus(a) => return focus(&a),
        Message::Rested(rest) => return rested(st, hypr, rest),
        Message::Menu(a) => {
            st.selected = Some(a.clone());
            st.menu = Some(Menu {
                address: a,
                selected: 0,
                armed: None,
            });
        }
        Message::MenuHover(i) => {
            if let Some(m) = &mut st.menu {
                m.selected = i;
            }
        }
        Message::MenuDo(i) => {
            if let Some(m) = &mut st.menu {
                m.selected = i;
            }
            return menu_do(st, hypr);
        }
        Message::Fresh(token, frames, icons) => {
            let _ = update(st, Message::Icons(icons), cx);
            let _ = update(st, Message::Live(frames), cx);
            if let Some((t, output, at)) = st.pending
                && t == token
            {
                st.pending = None;
                st.at_open = hypr.windows.iter().map(|w| w.address.clone()).collect();
                return Act::Open {
                    kind: PanelKind::Overview,
                    output,
                    at,
                };
            }
        }
        Message::Live(frames) => {
            for f in frames {
                // The same pixels again (the live pictures' first round after the opening's
                // snapshot): nothing changes, so nothing is drawn again (each new picture
                // redrew the whole panel just after it opened).
                let Some(picture) = crate::render::pixmap(f.width, f.height, f.rgba) else {
                    continue;
                };
                if st.previews.get(&f.address).is_some_and(|r| {
                    r.size == (f.width, f.height) && r.picture.data() == picture.data()
                }) {
                    continue;
                }
                st.previews.insert(
                    f.address,
                    Ready {
                        size: (f.width, f.height),
                        picture,
                    },
                );
            }
            // Pictures of windows that have closed go.
            let open: std::collections::HashSet<&str> =
                hypr.windows.iter().map(|w| w.address.as_str()).collect();
            st.previews.retain(|a, _| open.contains(a.as_str()));
        }
        Message::Icons(icons) => {
            for (class, px, pic) in icons {
                st.icons.entry(class).or_default().insert(px, pic);
            }
            // Icons of apps no longer open go.
            st.icons
                .retain(|c, _| hypr.windows.iter().any(|w| w.class == *c));
        }
        Message::Hover(a) => st.selected = Some(a),
        Message::Unhover(a) => {
            if st.selected.as_deref() == Some(a.as_str()) {
                st.selected = None;
            }
        }
        Message::Submit => {
            let list = order(hypr);
            let target = st
                .selected
                .as_ref()
                .filter(|a| list.iter().any(|(_, w)| &w.address == *a))
                .cloned()
                .or_else(|| focused(hypr))
                .or_else(|| list.first().map(|(_, w)| w.address.clone()));
            if let Some(a) = target {
                return focus(&a);
            }
        }
    }
    Act::None
}

/// The panel's width: its cards side by side (up to a row of five).
pub fn width(hypr: &hyprland::State) -> f32 {
    let (cw, _) = card_size();
    let n = workspace_ids(hypr).len().clamp(1, COLUMNS) as f32;
    2.0 * PAD + n * cw + (n - 1.0) * GAP
}

/// The keys: Tab and the arrows move the ring over the windows (every key moves, starting from
/// the window you are in), Up and Down within a workspace first; Enter goes there.
pub fn key(st: &mut State, k: super::Key, cx: &Cx) -> Act {
    use super::Key;
    let hypr = cx.hypr;
    // The menu has the keys while it is shown.
    if let Some(m) = &mut st.menu {
        let n = menu_list(hypr, &m.address).map_or(0, |(_, l)| l.len());
        match k {
            Key::Enter | Key::Space => return menu_do(st, hypr),
            Key::Actions => st.menu = None,
            Key::Down | Key::Tab if n > 0 => {
                m.selected = (m.selected + 1) % n;
                m.armed = None;
            }
            Key::Up | Key::BackTab if n > 0 => {
                m.selected = (m.selected + n - 1) % n;
                m.armed = None;
            }
            Key::Home => m.selected = 0,
            Key::End => m.selected = n.saturating_sub(1),
            _ => {}
        }
        return Act::None;
    }
    // A window's menu: the one the keys or the pointer chose, else the one you were in.
    if k == Key::Actions {
        let list = order(hypr);
        if let Some(a) = st
            .selected
            .clone()
            .filter(|a| list.iter().any(|(_, w)| &w.address == a))
            .or_else(|| focused(hypr))
        {
            return update(st, Message::Menu(a), cx);
        }
        return Act::None;
    }
    if k == Key::Enter {
        return update(st, Message::Submit, cx);
    }
    let list = order(hypr);
    if list.is_empty() {
        return Act::None;
    }
    let cur = st
        .selected
        .clone()
        .or_else(|| focused(hypr))
        .and_then(|a| list.iter().position(|(_, w)| w.address == a));
    let Some(cur) = cur else {
        st.selected = list.first().map(|(_, w)| w.address.clone());
        return Act::None;
    };
    let n = list.len();
    let next = match k {
        Key::Right | Key::Tab => (cur + 1) % n,
        Key::Left | Key::BackTab => (cur + n - 1) % n,
        Key::Down | Key::Up => {
            let (card_now, w) = list[cur];
            let down = k == Key::Down;
            let mid = w.x + w.w / 2.0;
            let same = list
                .iter()
                .enumerate()
                .filter(|(_, (c, o))| {
                    *c == card_now
                        && if down {
                            o.y >= w.y + w.h - 1.0
                        } else {
                            o.y + o.h <= w.y + 1.0
                        }
                })
                .min_by(|(_, (_, a)), (_, (_, b))| {
                    let d =
                        |o: &&hyprland::Window| (o.y - w.y).abs() + (o.x + o.w / 2.0 - mid).abs();
                    d(a).total_cmp(&d(b))
                })
                .map(|(i, _)| i);
            if let Some(i) = same {
                st.selected = Some(list[i].1.address.clone());
                return Act::None;
            }
            let card = list[cur].0 as i64;
            let step = if down {
                COLUMNS as i64
            } else {
                -(COLUMNS as i64)
            };
            let mut target = card + step;
            let last = list.last().map_or(0, |(c, _)| *c) as i64;
            let mut found = None;
            while (0..=last).contains(&target) && found.is_none() {
                found = list.iter().position(|(c, _)| *c as i64 == target);
                target += step.signum();
            }
            found.unwrap_or(cur)
        }
        Key::Home => 0,
        Key::End => n - 1,
        _ => return Act::None,
    };
    st.selected = Some(list[next].1.address.clone());
    Act::None
}

/// The overview on kestrel's own core: the cards in rows of five (a short last row stays
/// short), and a window's menu over its card when shown.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use kestrel_ui::{col, el, row};
    let (p, cx) = super::cx::of(app);
    let st = &p.overview;
    let hypr = cx.hypr;
    let active = hypr.active_on(&hypr.focused_monitor);
    let ids = workspace_ids(hypr);
    let mut grid = col().gap(GAP).padding(PAD, PAD);
    for chunk in ids.chunks(COLUMNS) {
        grid = grid.child(
            row().gap(GAP).children(
                chunk
                    .iter()
                    .map(|id| card(st, &cx, *id, active == Some(*id))),
            ),
        );
    }
    let Some((menu, (x, y), (w, h))) = menu_view(st, &cx, &ids) else {
        return grid;
    };
    // The panel grows to hold the menu when it reaches below the cards.
    let (_, ch) = card_size();
    let rows = ids.len().div_ceil(COLUMNS).max(1) as f32;
    let grid_h = 2.0 * PAD + rows * (ch + CAPTION_GAP + CAPTION) + (rows - 1.0) * GAP;
    let panel_w = width(hypr);
    el().size(panel_w, grid_h.max(y + h + PAD))
        .child(grid)
        .child(menu.layer().size(w, h).at(x, y))
}

/// The menu shown and the window it is for, with what it offers.
fn menu_list<'a>(
    hypr: &'a hyprland::State,
    address: &str,
) -> Option<(&'a hyprland::Window, Vec<super::window_menu::Do>)> {
    let w = hypr.windows.iter().find(|w| w.address == address)?;
    let ids: Vec<i32> = hypr.workspaces.iter().map(|w| w.id).collect();
    Some((w, super::window_menu::list(w, &ids)))
}

/// The menu's row the keys are on done (asked once when it asks); the overview stays open to
/// show it done, except for the window rule (Settings opens).
fn menu_do(st: &mut State, hypr: &hyprland::State) -> Act {
    let Some(m) = &mut st.menu else {
        return Act::None;
    };
    let Some((w, list)) = menu_list(hypr, &m.address) else {
        st.menu = None;
        return Act::None;
    };
    let Some(&d) = list.get(m.selected) else {
        return Act::None;
    };
    if d.confirm(w).is_some() && m.armed != Some(d) {
        m.armed = Some(d);
        return Act::None;
    }
    let act = d.act(w);
    st.menu = None;
    act
}

/// The window menu as drawn, where it sits in the panel and its size.
type Placed = (crate::ui::core::View, (f32, f32), (f32, f32));

/// The menu as drawn: launcher rows on a raised card one workspace card wide, over the card of
/// the window's workspace (at the window's height on it); where it sits and its size.
fn menu_view(st: &State, cx: &Cx<'_>, ids: &[i32]) -> Option<Placed> {
    use super::launcher::{glyph, highlighted, highlighted_height, result_row};
    use crate::ui::core::{rgba, send};
    use kestrel_ui::el;
    let m = st.menu.as_ref()?;
    let (s, hypr) = (cx.scheme, cx.hypr);
    let (w, list) = menu_list(hypr, &m.address)?;
    let msg = |m: Message| crate::app::Message::Panel(super::Message::Overview(m));
    let workspaces: Vec<i32> = hypr.workspaces.iter().map(|w| w.id).collect();
    let rows: Vec<crate::ui::core::View> = list
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let armed = m.armed == Some(*d);
            let title = match d.confirm(w) {
                Some(q) if armed => q,
                _ => d.title(w),
            };
            let tint = if armed { s.bad } else { s.ink_dim };
            result_row(
                s,
                glyph(d.icon(w), tok::ICON_M, tint),
                title,
                &d.note(w, &workspaces),
            )
            .on_hover(send(msg(Message::MenuHover(i))))
            .on_press(send(msg(Message::MenuDo(i))))
        })
        .collect();
    let inner = highlighted_height(rows.len());
    let (cw, ch) = card_size();
    // Its workspace's card, and the window's place on it.
    let card = ids.iter().position(|id| *id == w.workspace)?;
    let (col_i, row_i) = ((card % COLUMNS) as f32, (card / COLUMNS) as f32);
    let card_x = PAD + col_i * (cw + GAP);
    let card_y = PAD + row_i * (ch + CAPTION_GAP + CAPTION + GAP);
    let (_, ty, _, _) = tile_rect(w, cw, ch);
    let size = (cw, inner + 2.0 * tok::XS);
    let view = el()
        .padding(tok::XS, tok::XS)
        .radius(tok::R_CARD())
        .fill(rgba(s.raised))
        .border(tok::HAIR, rgba(s.line))
        .child(highlighted(s, rows, Some(m.selected)));
    Some((view, (card_x, card_y + ty), size))
}

/// How long a window that opened while the overview shows waits for its picture before its
/// tile shows its app's icon instead.
const ICON_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// One workspace: a plain card (a click goes to the workspace) with its windows where they
/// are, and under it its number (in the accent when it is the one you are on) and what is
/// there.
fn card(st: &State, cx: &Cx<'_>, id: i32, current: bool) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{app_picture, kind, label, label_w, rgba, send};
    use kestrel_ui::{col, el, row};
    let (s, hypr) = (cx.scheme, cx.hypr);
    let msg = |m: Message| App::Panel(super::Message::Overview(m));
    let (width, height) = card_size();
    let windows = windows_on(hypr, id);
    let mut body = kind(
        el().size(width, height).radius(tok::R_CARD()),
        s,
        if current { Kind::Chosen } else { Kind::Tonal },
    )
    .on_press(send(msg(Message::Workspace(id))));
    for w in &windows {
        let (x, y, bw, bh) = tile_rect(w, width, height);
        let sel = st.selected.as_deref() == Some(w.address.as_str());
        // The window's last picture (scaled to fit until a fresh one at this size arrives);
        // without one, its app's icon on a quiet tile. A window that opened while the overview
        // shows gets its picture a few frames later: the picture fades in, and the icon waits
        // for it (`ICON_WAIT`) before showing, so a new tile goes empty, then picture, never
        // empty, icon, picture in a hundred milliseconds (a report 2026-11-27).
        let came_later = !st.at_open.contains(&w.address);
        let secs = std::time::Duration::from_millis;
        let fade = kestrel_ui::Motion::EaseOut(secs(120));
        let picture = match st.previews.get(&w.address) {
            Some(r) => kestrel_ui::image(r.picture.clone())
                .key("pic")
                .size(bw, bh)
                .radius(tok::R_CONTROL())
                .opacity(s.opacity)
                .away(kestrel_ui::Away::FADE)
                .enter(if came_later {
                    fade
                } else {
                    kestrel_ui::Motion::EaseOut(secs(0))
                }),
            None => el()
                .key("wait")
                .away(kestrel_ui::Away::FADE)
                .enter(if came_later {
                    fade.after(ICON_WAIT)
                } else {
                    kestrel_ui::Motion::EaseOut(secs(0))
                })
                .size(bw, bh)
                .center()
                .radius(tok::R_CONTROL())
                .fill(rgba(s.ink.scale_alpha(tok::FILL * s.opacity)))
                .child({
                    // Prepared with the windows (`icon_jobs`): never read here.
                    let px = icon_px(bw, bh);
                    let pic = st
                        .icons
                        .get(&w.class)
                        .and_then(|m| m.get(&px.to_bits()))
                        .cloned()
                        .flatten();
                    app_picture(s, pic, px, crate::ui::Icon::AppWindow)
                }),
        };
        // A window opening, closing or resizing moves the others: they glide to their new
        // places and sizes together, picture and all, as GNOME's overview and Mission Control
        // rearrange (they jumped while the new tile's picture was still coming).
        let glide = crate::motion::tuning()
            .spring(tok::SPRING_CLOSE)
            .map(kestrel_ui::Motion::spring);
        let follow = |e: crate::ui::core::View| match glide {
            Some(m) => e.motion(m).tones(kestrel_ui::Motion::EaseOut(secs(0))),
            None => e,
        };
        let mut tile = follow(
            el().key(w.address.clone())
                .layer()
                .size(bw, bh)
                .at(x, y)
                .radius(tok::R_CONTROL()),
        )
        .child(follow(picture))
        .on_press(send(msg(Message::Focus(w.address.clone()))))
        .on_hover(send(msg(Message::Hover(w.address.clone()))))
        .on_leave(send(msg(Message::Unhover(w.address.clone()))));
        // The selection: a thin quiet ring, at once (no fade).
        if sel {
            tile = tile.child(
                el().layer()
                    .radius(tok::R_CONTROL())
                    .border(1.5, rgba(s.ink.scale_alpha(tok::RING * s.opacity))),
            );
        }
        body = body.child(tile);
    }
    let summary = match windows.len() {
        0 => String::new(),
        1 => apps::name_for_class(&windows[0].class),
        n => format!("{n} windows"),
    };
    let number = if current {
        el().padding(tok::M, tok::HAIR)
            .radius(tok::R_CONTROL())
            .fill(rgba(s.fade(s.accent)))
            .child(label_w(
                id.to_string(),
                text::SMALL,
                s.on_accent,
                theme::SEMIBOLD,
            ))
    } else {
        label_w(id.to_string(), text::SMALL, s.ink_dim, theme::SEMIBOLD)
    };
    col()
        .key(format!("ws-{id}"))
        .w(width)
        .gap(CAPTION_GAP)
        .child(body)
        .child(
            row()
                .h(CAPTION)
                .padding(tok::XXS, tok::NONE)
                .gap(tok::M)
                .center_cross()
                .child(number)
                .child(label(
                    crate::ui::fit(&summary, text::CAPTION, width - 30.0),
                    text::CAPTION,
                    s.ink_dim,
                )),
        )
}

/// Escape over a window's menu: the menu goes, the overview stays. False when no menu is shown.
pub fn back(st: &mut State) -> bool {
    st.menu.take().is_some()
}

#[cfg(test)]
mod tests {
    fn window(x: f32, y: f32, w: f32, h: f32) -> super::hyprland::Window {
        super::hyprland::Window {
            x,
            y,
            w,
            h,
            screen: (1920.0, 1080.0),
            ..Default::default()
        }
    }

    /// Icons are asked for windows without a picture, once per app and size, and not again
    /// once prepared.
    #[test]
    fn icons_are_prepared_for_windows_without_a_picture() {
        let win = |address: &str, class: &str| super::hyprland::Window {
            address: address.into(),
            class: class.into(),
            workspace: 1,
            ..window(0.0, 0.0, 800.0, 600.0)
        };
        let hypr = super::hyprland::State {
            windows: vec![win("a", "kitty"), win("b", "kitty"), win("c", "firefox")],
            ..Default::default()
        };
        let mut st = super::State::default();
        let jobs = super::icon_jobs(&st, &hypr);
        let classes: Vec<&str> = jobs.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(classes, ["kitty", "firefox"]);
        // Firefox's prepared (found or not), and window c has a picture anyway.
        let (class, px) = jobs[1].clone();
        st.icons
            .entry(class)
            .or_default()
            .insert(px.to_bits(), None);
        assert_eq!(super::icon_jobs(&st, &hypr).len(), 1);
        st.icons.clear();
        st.previews.insert(
            "c".into(),
            super::Ready {
                size: (1, 1),
                picture: std::sync::Arc::new(kestrel_scene::tiny_skia::Pixmap::new(1, 1).unwrap()),
            },
        );
        let jobs = super::icon_jobs(&st, &hypr);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].0, "kitty");
    }

    #[test]
    fn a_window_at_or_past_the_edge_stays_on_its_card() {
        let (cw, ch) = super::card_size();
        for w in [
            window(0.0, 1075.0, 800.0, 600.0),
            window(1915.0, 0.0, 800.0, 600.0),
            window(5000.0, 5000.0, 10.0, 10.0),
            window(-50.0, -50.0, 4000.0, 4000.0),
            window(f32::NAN, 0.0, 100.0, 100.0),
        ] {
            let (x, y, bw, bh) = super::tile_rect(&w, cw, ch);
            assert!(
                x + bw <= cw + 0.01 && y + bh <= ch + 0.01,
                "{x} {y} {bw} {bh}"
            );
            assert!(bw >= 16.0 && bh >= 12.0);
        }
    }
}
