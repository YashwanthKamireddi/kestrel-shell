//! How the launcher looks.

use super::*;

/// The launcher on kestrel's own core: the search field (the keyboard starts in it), the
/// results with their icons, the one highlight under the selected row (on top of it, the
/// rows: the pointer marks what it is over, leaving puts the list back at rest).
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{TextRun, col, el};
    let (panels, cx) = super::super::cx::of(app);
    let st = &panels.launcher;
    let s = cx.scheme;
    let msg = |m: Message| App::Panel(crate::panels::Message::Launcher(m));
    let live = Live::of(&cx);
    // Over a window's actions the field narrows them, and says whose they are.
    let hint = st
        .actions
        .as_ref()
        .and_then(|(a, _, _)| live.windows.iter().find(|w| w.address == *a))
        .map_or_else(
            || match &st.dmenu {
                Some((_, _, p)) if !p.is_empty() => p.clone(),
                Some(_) => "Choose".to_string(),
                None => "Search".to_string(),
            },
            |w| format!("Actions for {}", ui::ellipsize(&w.title, 48)),
        );
    let mut field = k::search_field(
        s,
        &hint,
        &st.query,
        move |o, q| o.messages.push(msg(Message::Query(q))),
        Some(msg(Message::Submit)),
    );
    let glyph = |i: Icon, px: f32, c: crate::theme::Color| glyph(i, px, c);
    let list = entries(st, &live);
    // On a file, Space is Quick Look's, as in a file browser (and Esc too while it shows);
    // typing on after it goes on with the query, the space kept (`Message::Query`).
    let on_file = matches!(list.get(st.selected), Some(Entry::File(_)));
    if st.look.is_open() || on_file {
        field = field.on_space(send(msg(Message::Look)));
    }
    if st.look.is_open() {
        field = field.on_escape(send(msg(Message::LookAway)));
    }
    let rows = list.iter().enumerate().map(|(i, e)| {
        let (lead, title, sub) = match e {
            Entry::App(a) => (
                icons::lookup(&a.icon)
                    .and_then(|p| ui::sharp_file(&p, 28.0))
                    .map_or_else(
                        || glyph(Icon::AppWindow, tok::ICON_M, s.ink_dim),
                        |p| kestrel_ui::image(p).size(28.0, 28.0).opacity(s.opacity),
                    ),
                a.name.clone(),
                String::new(),
            ),
            Entry::Window(w) => (
                icons::lookup(&apps::icon_for_class(&w.class))
                    .and_then(|p| ui::sharp_file(&p, 28.0))
                    .map_or_else(
                        || glyph(Icon::AppWindow, tok::ICON_M, s.ink_dim),
                        |p| kestrel_ui::image(p).size(28.0, 28.0).opacity(s.opacity),
                    ),
                ui::ellipsize(&w.title, 64),
                window_place(w),
            ),
            Entry::AppAction(a, act) => (
                [act.icon.as_str(), a.icon.as_str()]
                    .into_iter()
                    .filter(|i| !i.is_empty())
                    .find_map(icons::lookup)
                    .and_then(|p| ui::sharp_file(&p, 28.0))
                    .map_or_else(
                        || glyph(Icon::AppWindow, tok::ICON_M, s.ink_dim),
                        |p| kestrel_ui::image(p).size(28.0, 28.0).opacity(s.opacity),
                    ),
                act.name.clone(),
                a.name.clone(),
            ),
            Entry::WindowDo(w, d) => {
                // Armed, it asks in red ("Force quit Firefox?"), as ending a process does.
                let armed = st.armed_do == Some(*d);
                (
                    glyph(
                        d.icon(w),
                        tok::ICON_M,
                        if armed { s.bad } else { s.ink_dim },
                    ),
                    match d.confirm(w) {
                        Some(q) if armed => q,
                        _ => d.title(w),
                    },
                    d.note(w, &live.workspaces),
                )
            }
            Entry::Calc(a) => (
                glyph(Icon::Calculator, tok::ICON_M, s.ink_dim),
                a.text.clone(),
                a.note.clone(),
            ),
            Entry::Line(l) => (
                glyph(Icon::ChevronRight, tok::ICON_M, s.ink_dim),
                ui::ellipsize(l, 80),
                String::new(),
            ),
            Entry::Snippet(sn) => (
                glyph(Icon::Clipboard, tok::ICON_M, s.ink_dim),
                sn.name.clone(),
                ui::ellipsize(&sn.text.replace('\n', " "), 64),
            ),
            Entry::Emoji(e, n) => {
                let mut run = TextRun::new(e.to_string(), 20.0, 400);
                run.family = Some("Twemoji".into());
                (
                    el().size(28.0, 28.0)
                        .center()
                        .child(kestrel_ui::text(run, rgba(s.ink))),
                    n.to_string(),
                    String::new(),
                )
            }
            Entry::Web(t) => (
                glyph(Icon::Globe, tok::ICON_M, s.ink_dim),
                format!("Search the web for \u{201c}{t}\u{201d}"),
                "DuckDuckGo".into(),
            ),
            Entry::File(p) => (
                glyph(
                    if p.is_dir() { Icon::Folder } else { Icon::File },
                    tok::ICON_M,
                    s.ink_dim,
                ),
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                p.parent()
                    .map(|d| {
                        d.to_string_lossy()
                            .replace(&std::env::var("HOME").unwrap_or_default(), "~")
                    })
                    .unwrap_or_default(),
            ),
            Entry::Process(pid, n, kib) => (
                glyph(
                    Icon::Activity,
                    tok::ICON_M,
                    if st.armed == Some(*pid) {
                        s.bad
                    } else {
                        s.ink_dim
                    },
                ),
                if st.armed == Some(*pid) {
                    format!("End {n}?")
                } else {
                    n.clone()
                },
                format!("{} MB · pid {pid}", kib / 1024),
            ),
            Entry::Clip(c) => match &c.thumb {
                Some(t) => (
                    ui::rounded_file(t, 56.0, 36.0, 6.0).map_or_else(
                        || glyph(Icon::Image, tok::ICON_M, s.ink_dim),
                        |p| kestrel_ui::image(p).size(56.0, 36.0).opacity(s.opacity),
                    ),
                    "Image".to_string(),
                    c.preview
                        .split_whitespace()
                        .rev()
                        .find(|w| w.contains('x'))
                        .map(|d| d.replace(']', "").replace('x', " × "))
                        .unwrap_or_default(),
                ),
                None => (
                    glyph(Icon::Clipboard, tok::ICON_M, s.ink_dim),
                    ui::ellipsize(&c.preview, 64),
                    String::new(),
                ),
            },
            Entry::Run(c) => (
                glyph(Icon::Terminal, tok::ICON_M, s.ink_dim),
                c.clone(),
                "Run".into(),
            ),
            Entry::Setting(p) => (
                glyph(p.icon(), tok::ICON_M, s.ink_dim),
                p.name().to_string(),
                "Settings".into(),
            ),
            Entry::Switch(w) => (
                glyph(w.icon(), tok::ICON_M, s.ink_dim),
                w.name().to_string(),
                w.status(&cx),
            ),
            Entry::Clock(a) => {
                let (i, title, sub) = clock_row(a, &cx);
                (glyph(i, tok::ICON_M, s.ink_dim), title, sub)
            }
            Entry::Command(c) => {
                // Armed, it asks in red ("Restart?"), as the power menu's row does.
                let armed = st.armed_command.as_ref() == Some(c);
                (
                    glyph(c.icon(), tok::ICON_M, if armed { s.bad } else { s.ink_dim }),
                    match c.confirm() {
                        Some(q) if armed => q.to_string(),
                        _ => c.title(),
                    },
                    c.kind().to_string(),
                )
            }
        };
        result_row(s, lead, title, &sub)
            .on_hover(send(msg(Message::Hover(i))))
            .on_press(send(msg(Message::Launch(i))))
            // A window row's actions (other rows have none: nothing happens).
            .on_right_press(send(msg(Message::Actions(Some(i)))))
    });
    let mut body = col().w_full().gap(tok::M).child(section(field, "field"));
    if let Some(p) = st.look.shown() {
        // Quick Look in the results' place.
        let card = super::super::quicklook::view(s, p, LOOK_W, LOOK_H, &cx.config.look.mono().0);
        return body.child(section(card, "results")).padding(tok::L, tok::L);
    }
    if !list.is_empty() {
        let show = st.touched || st.dmenu.is_some() || !st.query.trim().is_empty();
        let results = highlighted(s, rows.collect(), show.then_some(st.selected))
            .on_leave(send(msg(Message::LeaveRows)));
        body = body.child(section(results, "results"));
    }
    body.padding(tok::L, tok::L)
}

/// A result's leading icon: a glyph on the 28 px a picture takes.
pub(crate) fn glyph(i: Icon, px: f32, c: crate::theme::Color) -> crate::ui::core::View {
    use crate::ui::core as k;
    kestrel_ui::el()
        .size(28.0, 28.0)
        .center()
        .child(k::icon(i, px, c))
}

/// One result row: its picture or icon, its title and the line under it (when there is one).
/// The overview's window menu is made of the same rows.
pub(crate) fn result_row(
    s: crate::theme::Scheme,
    lead: crate::ui::core::View,
    title: String,
    sub: &str,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core as k;
    use kestrel_ui::{col, row};
    let mut texts = col()
        .gap(tok::HAIR)
        .child(k::label_w(title, text::BODY, s.ink, theme::MEDIUM));
    if !sub.is_empty() {
        texts = texts.child(k::label(ui::ellipsize(sub, 70), text::CAPTION, s.ink_dim));
    }
    k::kind(
        row()
            .w_full()
            .h(tok::H_ROW2)
            .padding(tok::L, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .radius(tok::R_ROW())
            .child(lead)
            .child(texts),
        s,
        Kind::Bare,
    )
}

/// The height of `n` rows `highlighted` lays out.
pub(crate) fn highlighted_height(n: usize) -> f32 {
    (n as f32 * (tok::H_ROW2 + tok::XXS) - tok::XXS).max(0.0)
}

/// Rows over the one highlight under the selected row (`selected`; none shown at rest): the
/// rows lie over it (a layer is drawn above what is under it), so it moves at once with the
/// keys and never lags behind them.
pub(crate) fn highlighted(
    s: crate::theme::Scheme,
    rows: Vec<crate::ui::core::View>,
    selected: Option<usize>,
) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    use kestrel_ui::{col, el};
    let n = rows.len();
    let height = highlighted_height(n);
    let mut under = el().w_full().h(height);
    if let Some(i) = selected.filter(|_| n > 0) {
        under = under.child(
            el().key("highlight")
                .w_full()
                .h(tok::H_ROW2)
                .at(0.0, i.min(n - 1) as f32 * (tok::H_ROW2 + tok::XXS))
                .radius(tok::FULL)
                .fill(rgba(s.selected())),
        );
    }
    let over = col().layer().gap(tok::XXS).children(rows);
    el().w_full().h(height).child(under).child(over)
}

/// A window row's second line: its app and where it is ("Firefox · Workspace 2").
fn window_place(w: &crate::services::hyprland::Window) -> String {
    let app = apps::name_for_class(&w.class);
    let place = if w.special.is_empty() {
        format!("Workspace {}", w.workspace)
    } else {
        "Scratchpad".to_string()
    };
    if app.is_empty() {
        place
    } else {
        format!("{app} \u{b7} {place}")
    }
}

/// A timer's, the stopwatch's or an alarm's row: its glyph, "Timer 25 min", and when it ends
/// ("Ends at 14:25"; an alarm: today or tomorrow).
fn clock_row(a: &crate::clocks::Ask, cx: &Cx<'_>) -> (Icon, String, String) {
    use crate::clocks::{Ask, clock_text, next_at, now_ms, words};
    let twelve = cx.config.clock.format == crate::config::ClockFormat::H12;
    let now = now_ms();
    match a {
        Ask::Timer(ms) => (
            Icon::Hourglass,
            format!("Timer {}", words(*ms)),
            format!("Ends at {}", clock_text(now + ms, twelve)),
        ),
        Ask::Alarm(h, m) => {
            let at = next_at(*h, *m, now).unwrap_or(now);
            let today = chrono::Local::now().date_naive();
            let day = chrono::DateTime::from_timestamp_millis(at as i64)
                .map(|t| t.with_timezone(&chrono::Local).date_naive());
            (
                Icon::Alarm,
                format!("Alarm {}", clock_text(at, twelve)),
                if day == Some(today) {
                    "Today"
                } else {
                    "Tomorrow"
                }
                .into(),
            )
        }
        _ => (Icon::Timer, "Stopwatch".into(), String::new()),
    }
}
