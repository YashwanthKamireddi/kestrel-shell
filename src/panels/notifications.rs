//! Notifications: the list in the control centre and the toasts. Both use the same card.

use super::action::{Action as Act, Note};
use crate::services::icons;
use crate::services::notifications::{Image, Notification};
use crate::theme::tok;
use crate::theme::{self, Scheme, text};
use crate::ui::{self, Icon};
use std::collections::BTreeSet;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub enum Message {
    Dismiss(u32),
    Action(u32, String),
    /// The card pressed with no action of its own: its app brought forward.
    Activate(u32),
    ClearAll,
    /// A group (by app) opened to show every message as its own card, or folded back.
    Open(String, bool),
    /// Every message of an app dismissed (an open group's Dismiss).
    DismissGroup(String),
    /// A message's cut text shown in full, or cut again (its arrow).
    More(u32, bool),
    /// A pop-up taken off the screen; it stays in the list (its ✕).
    Hide(u32),
    /// The pointer came onto a pop-up or left it: its ✕ shows and its time stops meanwhile.
    Hover(u32, bool),
    /// An app's choices (show / quiet / off) shown under its card, or hidden (its ⋯).
    Options(String),
    /// An app's notifications set to show (0), quiet (1) or off (2).
    Rule(String, u8),
    /// The list narrowed to what contains this.
    Query(String),
    /// The search field pressed: typing goes there.
    Search,
}

/// The panel's own state: how the list is shown. The notifications themselves are the
/// shell's (the bar's banners, the history and Lua see them too); dismissing, clearing and an
/// app's buttons are asked of the shell (`Note`).
#[derive(Debug, Default)]
pub struct State {
    /// Apps whose group is open (each message its own card).
    open: BTreeSet<String>,
    /// Messages whose cut text is shown in full.
    more: BTreeSet<u32>,
    /// The app whose choices show under its card.
    options: Option<String>,
    /// What the list is narrowed to.
    query: String,
    /// The search field was pressed: the panel takes the keyboard (opened with the mouse it
    /// leaves the app in front focused until then).
    pub searching: bool,
}

impl State {
    /// Forgets what is about notifications no longer listed (called by the shell after every
    /// change to the list, however it changed).
    pub fn keep(&mut self, list: &[Notification]) {
        self.open.retain(|app| list.iter().any(|n| &n.app == app));
        self.more.retain(|id| list.iter().any(|n| n.id == *id));
        if self
            .options
            .as_ref()
            .is_some_and(|app| !list.iter().any(|n| &n.app == app))
        {
            self.options = None;
        }
    }

    /// Opened again: the list whole, no app's choices showing.
    pub fn opened(&mut self) {
        self.query.clear();
        self.options = None;
        self.searching = false;
    }
}

pub fn update(st: &mut State, m: Message) -> Act<Message> {
    match m {
        Message::Dismiss(id) => Act::Note(Note::Dismiss(id)),
        Message::Action(id, key) => Act::Note(Note::Invoke(id, key)),
        Message::Activate(id) => Act::Note(Note::Activate(id)),
        Message::Open(group, on) => {
            if on {
                st.open.insert(group);
            } else {
                st.open.remove(&group);
            }
            Act::None
        }
        Message::DismissGroup(group) => {
            st.open.remove(&group);
            Act::Note(Note::DismissApp(group))
        }
        Message::More(id, on) => {
            if on {
                st.more.insert(id);
            } else {
                st.more.remove(&id);
            }
            Act::None
        }
        Message::Hide(id) => Act::Note(Note::HideBanner(id)),
        Message::Hover(id, on) => Act::Note(Note::HoldBanner(id, on)),
        Message::ClearAll => Act::Note(Note::ClearAll),
        Message::Options(app) => {
            st.options = if st.options.as_ref() == Some(&app) {
                None
            } else {
                Some(app)
            };
            Act::None
        }
        Message::Rule(app, rule) => {
            st.options = None;
            Act::Note(Note::AppRule(app, rule))
        }
        Message::Query(q) => {
            st.query = q;
            Act::None
        }
        Message::Search => {
            st.searching = true;
            Act::None
        }
    }
}

fn ago(t: SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", s / 60),
        3600..=86_399 => format!("{} h", s / 3600),
        _ => format!("{} d", s / 86_400),
    }
}

/// `text` cut to at most `lines` lines of `width` at `size` (wrapping by word), with an
/// ellipsis when cut.
fn lines_of(text: &str, size: f32, width: f32, lines: usize) -> String {
    let per = (width / (size * 0.55)).floor().max(8.0) as usize;
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut cut = false;
    for (i, w) in words.iter().enumerate() {
        let next = if cur.is_empty() {
            w.len()
        } else {
            cur.len() + 1 + w.len()
        };
        if next > per && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            if out.len() == lines {
                cut = i < words.len();
                break;
            }
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
    }
    if !cur.is_empty() && out.len() < lines {
        out.push(cur);
    }
    let mut s = out.join(" ");
    if cut || s.chars().count() > per * lines {
        s = ui::ellipsize(&s, per * lines);
        if !s.ends_with('…') {
            s.push('…');
        }
    }
    s
}

// --- The card: DMS's (Android 16's) notification card (design call 2026-11-16) -----------------
//
// Copied from DankMaterialShell (quickshell/Modules/Notifications/NotificationCard.qml,
// Center/NotificationCard.qml, Popup/NotificationPopup.qml, NotificationMetrics.qml):
// - Each message its own card: the app's icon (36 px) at the left; "App · time" small and
//   grey with the controls at its right; the title (one line); the text (two lines); a small
//   picture at the right; the app's buttons as plain text, then Dismiss.
// - Swiped sideways it goes (ui::swipe); a tap does the app's default action.
// - The list is one grouped list: 2 px apart, round only at its ends. An app's messages fold
//   into its newest card with a count chip; opened, a header (the app's name, Dismiss, the
//   chip) over each message's own card.
// - Pop-ups: the same card; ✕ and the arrow show on hover, and the time stops meanwhile.

/// The app icon (DMS avatarSize) and the space after it (DMS iconSpacing).
const AVATAR: f32 = 32.0;
/// A picture at the card's right (DMS thumbnailSize, buttonHeightM).
const THUMB: f32 = 56.0;
/// Lines of text a folded card shows (DMS collapsedLines).
const LINES: usize = 2;
/// Messages an open group shows (DMS expandedLimit).
const LIMIT: usize = 10;

/// The room the time and the card's buttons take beside the title.
const TRAIL_W: f32 = 112.0;

/// The text column's width on a card `width` wide.
fn text_width(width: f32) -> f32 {
    width - 2.0 * (tok::M + tok::XXS) - AVATAR - tok::M
}

fn flat(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_of(n: &Notification) -> &str {
    let t = n.summary.trim();
    if t.is_empty() { &n.app } else { t }
}

fn app_name(n: &Notification) -> &str {
    if n.app.is_empty() {
        "Notification"
    } else {
        &n.app
    }
}

/// The app's buttons the card shows ("default" is the card's own tap).
fn actions(n: &Notification) -> impl Iterator<Item = &(String, String)> {
    n.actions
        .iter()
        .filter(|(k, l)| k != "default" && !l.is_empty())
}

/// What a tap on a card does: the app's default action (DMS: "default", else its first).
fn default_action(n: &Notification) -> Option<Message> {
    n.actions
        .iter()
        .find(|(k, _)| {
            k == "default" || k.starts_with("kestrel-open:") || k.starts_with("kestrel-portal:")
        })
        .or_else(|| n.actions.first())
        .map(|(k, _)| Message::Action(n.id, k.clone()))
}

/// How a card sits in its list and what it offers.
#[derive(Clone, Copy)]
struct Place {
    width: f32,
    /// A folded group's count (1 for a lone message) and whether it is open.
    count: usize,
    /// A pop-up: ✕ only under the pointer; "Clear" instead of "Dismiss".
    popup: bool,
    more: bool,
    /// The pointer is on it (a pop-up's ✕ shows).
    hovered: bool,
    /// The app's choices shown under it, with its rule now (0 show, 1 quiet, 2 off); none
    /// when hidden, and always for a pop-up, which has no ⋯.
    options: Option<u8>,
}

/// How tall the fade at a long list's bottom is.
const FADE: f32 = 36.0;

/// The notifications list's most height before it scrolls (about five cards).
const LIST_MAX: f32 = 380.0;

/// The list's width (the panel less its padding).
const LIST_W: f32 = tok::PANEL_M - 2.0 * tok::PANEL_PAD;

// --- On kestrel's own core ------------------------------------------------------------------

/// A notification's icon file: its own, else its app's (by name, then its desktop entry's).
fn icon_file(n: &Notification) -> Option<std::path::PathBuf> {
    icons::lookup(&n.app_icon)
        .or_else(|| icons::lookup(&n.app.to_lowercase()))
        .or_else(|| icons::lookup(&n.app.to_lowercase().replace(' ', "-")))
        .or_else(|| icons::lookup(&crate::services::apps::icon_for_class(&n.app)))
}

/// Prepares what `n`'s card shows from files (its icon, its picture), so drawing the list
/// only finds them kept. Blocking: for a background thread. (Decoded while the list was drawn,
/// its first open after a reboot waited 26 ms on the disk, 2026-11-23.)
pub fn warm(n: &Notification) {
    if n.app != "kestrel"
        && let Some(p) = icon_file(n)
    {
        crate::ui::warm_picture(&p, AVATAR);
    }
    match &n.image {
        Some(Image::Path(p)) => {
            let _ = ui::rounded_file(std::path::Path::new(p), THUMB, THUMB, tok::R_CARD());
        }
        // Pixels sent with it (a chat app's picture): converted here, not while drawing.
        Some(Image::Rgba(p)) => {
            let _ = ui::pixels(p);
        }
        None => {}
    }
}

/// `icon_sized` on the core.
fn icon_core(s: Scheme, n: &Notification, size: f32) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::el;
    let k_ = size / AVATAR;
    let round = |glyph: Icon, px: f32| {
        el().size(size, size)
            .center()
            .radius(size / 2.0)
            .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG * s.opacity)))
            .child(k::icon(glyph, px, s.ink))
    };
    if n.app == "kestrel" {
        let glyph = match n.app_icon.as_str() {
            "camera" => Icon::Camera,
            "media-record" => Icon::Video,
            i if i.starts_with("battery") => Icon::Battery,
            // Any other of kestrel's own icons, by its name ("wifi", "alarm").
            i => Icon::named(i).unwrap_or(Icon::Info),
        };
        return round(glyph, 17.0 * k_);
    }
    icon_file(n)
        .and_then(|p| ui::sharp_file(&p, size))
        .map_or_else(
            || round(Icon::Bell, 18.0 * k_),
            |p| kestrel_ui::image(p).size(size, size).opacity(s.opacity),
        )
}

/// `thumb` on the core: the picture, a rounded square.
fn thumb_core(n: &Notification) -> Option<crate::ui::core::View> {
    let p = match n.image.as_ref()? {
        Image::Path(p) => ui::rounded_file(std::path::Path::new(p), THUMB, THUMB, tok::R_CARD())?,
        Image::Rgba(p) => crate::ui::pixels(p)?,
    };
    Some(
        kestrel_ui::image(p)
            .size(THUMB, THUMB)
            .radius(tok::R_CARD()),
    )
}

/// `card_of` on the core: the same card; swiped sideways it goes (`El::on_swipe`).
fn card_core(s: Scheme, n: &Notification, p: Place) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{col, el, row};
    let msg = |m: Message| App::Panel(super::Message::Notifications(m));
    let tw = text_width(p.width);
    let body = flat(&n.body);
    let title = title_of(n).to_string();
    let cut_title = ui::fit(&title, text::BODY, tw - TRAIL_W);
    let cut_body = lines_of(&body, text::SMALL, tw, LINES);
    let can_expand = p.count <= 1 && (cut_title != title || cut_body != body);
    let close = if p.count > 1 {
        Message::DismissGroup(n.app.clone())
    } else if p.popup {
        Message::Hide(n.id)
    } else {
        Message::Dismiss(n.id)
    };
    // A pop-up's ✕ only while the pointer is on it (as macOS shows its banners' close); its
    // place kept, so nothing moves when it shows.
    // Always laid out, unseen until the pointer is on it: a stand-in of another size changed
    // the banner's height under the pointer, and the card sprang to it, text and all.
    let shown = !p.popup || p.hovered;
    let mut x = k::kind(
        el().padding(tok::XS, tok::XS)
            .radius(tok::FULL)
            .child(k::icon(Icon::X, tok::ICON_XS, s.ink_dim)),
        s,
        Kind::Tonal,
    )
    .opacity(if shown { 1.0 } else { 0.0 });
    if shown {
        x = x.on_press(send(msg(close)));
    }
    // The app's choices (as macOS's and Windows' notifications offer them): its ⋯.
    let dots = (!p.popup).then(|| {
        k::kind(
            el().padding(tok::XS, tok::XS)
                .radius(tok::FULL)
                .child(k::icon(Icon::Ellipsis, tok::ICON_XS, s.ink_dim)),
            s,
            Kind::Tonal,
        )
        .on_press(send(msg(Message::Options(n.app.clone()))))
    });
    // Cut text opens with its own arrow (macOS's chevron); the card itself brings the app.
    let more = (can_expand && !p.popup).then(|| {
        k::kind(
            el().padding(tok::XS, tok::XS)
                .radius(tok::FULL)
                .child(k::icon(
                    if p.more {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    tok::ICON_XS,
                    s.ink_dim,
                )),
            s,
            Kind::Tonal,
        )
        .on_press(send(msg(Message::More(n.id, !p.more))))
    });
    let trail = row()
        .gap(tok::S)
        .center_cross()
        .child(k::label(ago(n.time), text::CAPTION, s.ink_faint))
        .children(more)
        .children(dots)
        .child(x);
    // Opened, its buttons stay level with the title's first line.
    let head = row().w_full().gap(tok::S);
    let head = if p.more {
        head.start_cross()
    } else {
        head.center_cross()
    }
    .child(el().grow().child(if p.more {
        // Opened: the whole title, wrapped in its room (one line ran past the card).
        kestrel_ui::text(
            text::run(title.clone(), text::BODY, theme::SEMIBOLD).wrapped(tw - TRAIL_W, 1.2),
            rgba(s.ink),
        )
    } else {
        k::label_w(cut_title, text::BODY, s.ink, theme::SEMIBOLD)
    }))
    .child(trail);
    let mut words = col().grow().gap(tok::XXS).child(head);
    if !body.is_empty() {
        words = words.child(k::paragraph(
            if p.more { body } else { cut_body },
            text::SMALL,
            s.ink_dim,
            tw,
            1.25,
        ));
    }
    if let Some(pic) = thumb_core(n) {
        words = words.child(el().padding(tok::NONE, tok::XS).child(pic));
    }
    // Its app's choices: what its notifications do from now on (Settings › Notifications'
    // same three).
    if let Some(now) = p.options {
        let choice = |label: &'static str, rule: u8| {
            k::kind(
                el().padding(tok::M, tok::XS)
                    .radius(tok::FULL)
                    .child(k::label_w(label, text::SMALL, s.ink, theme::MEDIUM)),
                s,
                if now == rule {
                    Kind::Chosen
                } else {
                    Kind::Tonal
                },
            )
            .on_press(send(msg(Message::Rule(n.app.clone(), rule))))
        };
        words = words.child(
            row()
                .key("choices")
                .padding(tok::NONE, tok::XS)
                .gap(tok::XS)
                .center_cross()
                .child(choice("Show", 0))
                .child(choice("Quiet", 1))
                .child(choice("Off", 2)),
        );
    }
    if p.count <= 1 {
        let acts: Vec<_> = actions(n).take(3).collect();
        if !acts.is_empty() {
            let room = (tw / acts.len() as f32 - 2.0 * tok::M).max(48.0);
            words = words.child(row().padding(tok::NONE, tok::XS).gap(tok::XS).children(
                acts.into_iter().map(|(key, l)| {
                    k::kind(
                        el().padding(tok::M, tok::XS)
                            .radius(tok::FULL)
                            .child(k::label_w(
                                ui::fit(l, text::SMALL, room),
                                text::SMALL,
                                s.ink,
                                theme::MEDIUM,
                            )),
                        s,
                        Kind::Tonal,
                    )
                    .on_press(send(msg(Message::Action(n.id, key.clone()))))
                }),
            ));
        }
    }
    let tap = if p.count > 1 {
        Some(Message::Open(n.app.clone(), true))
    } else {
        // Its own action, else its app brought forward (GNOME Shell's activation).
        Some(default_action(n).unwrap_or(Message::Activate(n.id)))
    };
    let mut card = k::kind(
        row()
            .key(n.id.to_string())
            .w_full()
            .padding(tok::M + tok::XXS, tok::M + tok::XXS)
            .gap(tok::M)
            .radius(tok::R_CARD())
            .child(icon_core(s, n, AVATAR))
            .child(words),
        s,
        // A banner is one glass card: no lighter card lighting up inside it under the pointer.
        if p.popup { Kind::Bare } else { Kind::Tonal },
    )
    // Let go, it flies out (or back) on a gesture's spring; reflows move it at once.
    .swipe_motion(crate::ui::core::swipe_motion())
    .on_swipe(send(msg(if p.count > 1 {
        Message::DismissGroup(n.app.clone())
    } else {
        Message::Dismiss(n.id)
    })));
    if let Some(t) = tap {
        card = card.on_press(send(msg(t)));
    }
    // A banner holds while the pointer is on it (its time starts again once it leaves).
    if p.popup {
        card = card
            .on_hover(send(msg(Message::Hover(n.id, true))))
            .on_leave(send(msg(Message::Hover(n.id, false))));
    }
    if p.count <= 1 {
        return card;
    }
    // A folded stack: the newest card, the next ones peeking under it as thinner, fainter
    // edges (one for two, two for three or more).
    let layer = |inset: f32, alpha: f32| {
        el().w_full().padding(inset, tok::NONE).child(
            el().w_full()
                .h(tok::S)
                .corners(tok::NONE, tok::NONE, tok::R_CARD(), tok::R_CARD())
                .fill(rgba(s.ink.scale_alpha(tok::TONAL * alpha * s.opacity))),
        )
    };
    let mut stack = col()
        .key(format!("stack-{}", n.id))
        .w_full()
        .child(card)
        .child(layer(tok::M, 0.8));
    if p.count > 2 {
        stack = stack.child(layer(2.0 * tok::M, 0.5));
    }
    stack
}

/// The banner on kestrel's own core (`popup`): the newest notification shown as a banner, as
/// its card, on the banner's surface (it grows out of the island, `App::sync_banner_surface`).
/// None when there is none to show.
pub fn banner_core(app: &crate::app::App) -> Option<crate::ui::core::View> {
    use crate::app::TOAST_WIDTH;
    let id = app.toasts.last().map(|t| t.id).or(app.toast_last)?;
    let n = app.notifications.iter().find(|n| n.id == id)?;
    let card = card_core(
        app.scheme,
        n,
        Place {
            width: TOAST_WIDTH - 2.0 * tok::XS,
            count: 1,
            popup: true,
            more: app.panels.notifications.more.contains(&n.id),
            hovered: app.toast_hover == Some(n.id),
            options: None,
        },
    );
    Some(
        kestrel_ui::col()
            .w(TOAST_WIDTH)
            .padding(tok::XS, tok::XS)
            .child(card),
    )
}

/// The notifications panel on kestrel's own core: the same grouped list, scrolling past five
/// cards with its bottom fading out; cards swipe away.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let (panels, cx) = super::cx::of(app);
    let st = &panels.notifications;
    let s = cx.scheme;
    let msg = |m: Message| App::Panel(super::Message::Notifications(m));
    if cx.notifications.is_empty() {
        // Compact: one quiet line.
        return row()
            .w_full()
            .padding(tok::L, tok::L)
            .gap(tok::S)
            .center()
            .child(k::icon(Icon::Bell, tok::ICON_S, s.ink_faint))
            .child(k::label("No notifications", text::SMALL, s.ink_dim));
    }
    let room = cx
        .screen
        .map_or(f32::INFINITY, |o| o.height - tok::BAR - 2.0 * tok::XL)
        .min(LIST_MAX);
    let quiet_pill = |words: &str, m: Message| {
        k::pill(
            s,
            k::label(words.to_string(), text::SMALL, s.ink_dim),
            Kind::Ghost,
        )
        .on_press(send(msg(m)))
    };
    let header = k::panel_header(
        s,
        "Notifications",
        tok::NONE,
        [quiet_pill("Clear all", Message::ClearAll)],
    );
    // A long list can be searched (as macOS's and DMS's): by app, title or text.
    let searchable = cx.notifications.len() > 3;
    let q = st.query.trim().to_lowercase();
    let found = |n: &&Notification| {
        q.is_empty()
            || [&n.app, &n.summary, &n.body]
                .iter()
                .any(|t| t.to_lowercase().contains(&q))
    };
    // One group per app, the newest first.
    let mut groups: Vec<Vec<&Notification>> = Vec::new();
    for n in cx.notifications.iter().rev().filter(found) {
        match groups.iter_mut().find(|g| g[0].app == n.app) {
            Some(g) => g.push(n),
            None => groups.push(vec![n]),
        }
    }
    let rules = &cx.config.notifications;
    let rule_of = |app: &str| {
        if rules.muted.iter().any(|a| a == app) {
            2
        } else if rules.quiet.iter().any(|a| a == app) {
            1
        } else {
            0
        }
    };
    let place = |count: usize, n: &Notification| Place {
        width: LIST_W,
        count,
        popup: false,
        more: st.more.contains(&n.id),
        hovered: true,
        options: (st.options.as_deref() == Some(n.app.as_str())).then(|| rule_of(&n.app)),
    };
    let items = groups.iter().map(|g| {
        let n = g[0];
        let open = g.len() > 1 && st.open.contains(&n.app);
        if !open {
            return card_core(s, n, place(g.len(), n));
        }
        // Open: the app's name, Show less, ✕ for all of them, then each card.
        let head = row()
            .w_full()
            .padding(tok::XS, tok::NONE)
            .gap(tok::XS)
            .center_cross()
            .child(el().grow().child(k::label_w(
                ui::fit(app_name(n), text::BODY, LIST_W / 2.0),
                text::BODY,
                s.ink,
                theme::SEMIBOLD,
            )))
            .child(quiet_pill("Show less", Message::Open(n.app.clone(), false)))
            .child(
                k::kind(
                    el().padding(tok::XS + tok::XXS, tok::XS + tok::XXS)
                        .radius(tok::FULL)
                        .child(k::icon(Icon::X, tok::ICON_XS, s.ink_dim)),
                    s,
                    Kind::Tonal,
                )
                .on_press(send(msg(Message::DismissGroup(n.app.clone())))),
            );
        col()
            .key(format!("group-{}", n.app))
            .w_full()
            .gap(tok::S)
            .child(head)
            .children(g.iter().take(LIMIT).map(|m| card_core(s, m, place(1, m))))
    });
    let cards: usize = groups
        .iter()
        .map(|g| {
            if st.open.contains(&g[0].app) {
                g.len().min(LIMIT)
            } else {
                1
            }
        })
        .sum();
    let mut list = el().w_full().scroll(room).child(
        col()
            .key("list")
            .w_full()
            .gap(tok::S)
            .glide(k::scroll_motion())
            .children(items),
    );
    // More than fits: the list's bottom fades into the panel ("more below").
    if cards > 5 && room <= LIST_MAX {
        let tint = if cx.config.material == crate::config::Material::Frosted {
            s.base.scale_alpha(0.42 * s.opacity)
        } else {
            s.base
        };
        list = col().w_full().child(list).child(
            el().layer().child(
                el().w_full()
                    .h(FADE)
                    .at(0.0, (room - FADE).max(0.0))
                    .fill(rgba(crate::theme::Color { a: 0.0, ..tint }))
                    .gradient(rgba(tint)),
            ),
        );
    }
    let mut view = col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::M)
        .child(section(header, "header"));
    if searchable {
        view = view.child(section(
            k::search_field(
                s,
                "Search notifications",
                &st.query,
                move |o, q| o.messages.push(msg(Message::Query(q))),
                None,
            )
            .on_press(send(msg(Message::Search))),
            "search",
        ));
    }
    if groups.is_empty() {
        // Nothing found: says so, quietly.
        return view.child(section(
            row()
                .w_full()
                .padding(tok::L, tok::L)
                .center()
                .child(k::label("Nothing matches", text::SMALL, s.ink_dim)),
            "none",
        ));
    }
    view.child(section(list, "list"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, app: &str) -> Notification {
        Notification {
            desktop: String::new(),
            id,
            app: app.into(),
            app_icon: String::new(),
            summary: String::new(),
            body: String::new(),
            actions: Vec::new(),
            image: None,
            urgency: 1,
            timeout: -1,
            time: SystemTime::now(),
            sound: Default::default(),
            replaced: false,
        }
    }

    /// Open groups and expanded texts go with their notifications, however those went.
    #[test]
    fn keeps_only_what_is_listed() {
        let mut st = State::default();
        let _ = update(&mut st, Message::Open("Mail".into(), true));
        let _ = update(&mut st, Message::Open("Signal".into(), true));
        let _ = update(&mut st, Message::More(1, true));
        let _ = update(&mut st, Message::More(2, true));
        st.keep(&[note(2, "Signal")]);
        assert_eq!(st.open.iter().collect::<Vec<_>>(), ["Signal"]);
        assert_eq!(st.more.iter().collect::<Vec<_>>(), [&2]);
    }
}
