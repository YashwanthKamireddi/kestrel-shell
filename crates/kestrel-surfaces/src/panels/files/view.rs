//! How the picker looks: places, the list and its columns, the name and file types, the foot.
//! On the design system (DESIGN-SYSTEM §1-§6, §13): roles and inks, the five heights and the
//! space scale; the sidebar's groups named; the one dialog foot (Cancel, then the confirm
//! button, at its trailing end).
#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{self, Ink, Machine, Role, Surface, Width, tok};
use crate::ui::core::View;
use crate::ui::fmt::ClockFormat;
use crate::ui::{Kit, Shape};

pub(super) fn kind_icon(it: &Item) -> Icon {
    Icon::file(&it.name, it.dir, None)
}

/// The day of `t`, the shell's one form (`fmt::day`): "Today", "Yesterday", "12 Nov".
pub fn day(t: SystemTime) -> String {
    ui::fmt::day(t, SystemTime::now())
}

/// When `t` was, for the list's Modified column: "Today 09:37" (or "9:37 AM", the user's 12 h
/// setting, `ui::fmt::time`), "Yesterday 14:02", "12 Nov", "12 Nov 2025".
fn when(t: Option<SystemTime>, format: ClockFormat) -> String {
    let Some(t) = t else {
        return String::new();
    };
    let d: chrono::DateTime<chrono::Local> = t.into();
    let today = chrono::Local::now().date_naive();
    let recent = d.date_naive() == today || today.pred_opt() == Some(d.date_naive());
    if recent {
        format!("{} {}", day(t), ui::fmt::time(&d, format).as_str())
    } else {
        day(t)
    }
}

/// `path` as people read it: `~/Downloads`.
pub(super) fn pretty(p: &Path) -> String {
    crate::ui::home_path(p)
}

pub(super) fn folder_name(p: &Path) -> String {
    if p == home() {
        return "Home".into();
    }
    p.file_name()
        .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned())
}

/// The typed path's last read (`folder::completions`), if it is of the path typed now.
fn typed_now(st: &State) -> Option<&(String, Probe, Option<String>)> {
    let now = typed_path(&st.dir, st.query.trim());
    st.typed.as_ref().filter(|(full, ..)| *full == now)
}

/// Why the list is empty, when it is the answer to something typed or chosen (an empty folder
/// just shows empty).
pub(super) fn why_empty(st: &State) -> Option<String> {
    let q = st.query.trim();
    match st.mode {
        Mode::Path => {
            // Said once the read is in (the path's own: its folder missing or unreadable).
            let (_, _, why) = typed_now(st)?;
            if let Some(why) = why {
                return Some(why.clone());
            }
            let (dir, prefix) = split_typed(&typed_path(&st.dir, q));
            if prefix.is_empty() {
                None
            } else {
                Some(format!(
                    "Nothing in {} starts with “{prefix}”",
                    folder_name(&dir)
                ))
            }
        }
        // Home not listed yet: its results may still come.
        Mode::Search if st.home.is_none() => None,
        Mode::Search => Some(format!("No results for “{q}” in {}", folder_name(&st.dir))),
        Mode::Recent => None,
        Mode::Folder => {
            if let Some(why) = &st.unreadable {
                return Some(why.clone());
            }
            let r = st.req.as_ref()?;
            if st.listing.is_empty() {
                return None;
            }
            let name = super::folder::filter_names(r).get(st.filter)?.clone();
            Some(format!("No {name} here"))
        }
    }
}

/// Whether the confirm button has something to act on.
pub(super) fn can_accept(st: &State) -> bool {
    let Some(r) = &st.req else {
        return false;
    };
    if st.mode == Mode::Path {
        let Some((full, probe, _)) = typed_now(st) else {
            return false;
        };
        return if r.save {
            probe.parent_dir && expand(full).file_name().is_some()
        } else {
            probe.exists
        };
    }
    if r.save {
        return target(st).is_some();
    }
    r.directory || !st.picked.is_empty() || st.selected.is_some()
}

/// The file dialog as one centred sheet (docs/design/filedialog/open.png): its title; saving,
/// the name; the one line typed in (where you are as crumbs, then what you type: words find,
/// a path goes there); the places, the list and the selected item's preview side by side; the
/// one dialog foot. The keyboard starts in the line, or in the name when saving.
#[expect(
    clippy::disallowed_methods,
    reason = "the dialog's columns, list and pane are named measures (files::mod), its rows \
              placed by their line under the scroll"
)]
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::el;
    let st = &p.files;
    let s = cx.scheme;
    let format = cx.config.clock.format;
    let msg = crate::panels::Message::Files;
    let Some(r) = &st.req else {
        return el();
    };
    let title = if !r.title.is_empty() {
        r.title.clone()
    } else if !r.files.is_empty() {
        format!("Save {} files", r.files.len())
    } else if r.save {
        "Save".into()
    } else if r.directory {
        "Choose a folder".into()
    } else {
        "Open".into()
    };
    let replacing = r.save && st.replace().is_some();
    let accept_label = if replacing {
        "Replace".to_string()
    } else if !r.accept.is_empty() {
        r.accept.clone()
    } else if r.save || !r.files.is_empty() {
        "Save".into()
    } else if r.directory {
        "Choose".into()
    } else if st.picked.len() > 1 {
        format!("Open {}", st.picked.len())
    } else {
        "Open".into()
    };
    let look = kestrel_ui::FieldLook {
        text: rgba(Ink::Primary.color(s)),
        placeholder: rgba(Ink::Tertiary.color(s)),
        caret: rgba(Ink::Primary.color(s)),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
    };

    // The title, and the app asking (faint), as macOS's sheets and GNOME's dialogs say it.
    let mut title_row = ui::row(Space::Related)
        .w_full()
        .tall(Height::Header)
        .inset(Space::Section, Space::None)
        .center_cross()
        .child(ui::text_cut(s, title, Role::Title, Ink::Primary));
    if let Some(app) = app_name(&r.app) {
        title_row = title_row.child(ui::text_cut(s, app, Role::Caption, Ink::Tertiary));
    }

    // Saving: the name, the first thing (its keyboard on the first frame, the part before the
    // extension chosen, as GTK and macOS select it).
    let name_row = r.save.then(|| {
        let f = kestrel_ui::field(
            &st.name,
            theme::text::run("", theme::text::HEADING, crate::theme::MEDIUM),
            "Name",
            look,
            move |o: &mut k::Outbox, v| o.messages.push(msg(Message::Name(v))),
        )
        .select_on_arrival(0, stem_len(&st.name))
        .key("name-field");
        ui::row(Space::Inset)
            .w_full()
            .tall(Height::Header)
            .inset(Space::Section, Space::None)
            .center_cross()
            .child(
                el().w(NAME_LABEL_W)
                    .child(ui::text(s, "Name", Role::Label, Ink::Tertiary)),
            )
            .child(
                ui::row(Space::None)
                    .grow()
                    .shrinks()
                    .tall(Height::Control)
                    .inset(Space::Inset, Space::None)
                    .center_cross()
                    .shaped(Shape::Sized(Height::Control))
                    .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
                    .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
                    .child(el().grow().shrinks().clip().child(f.w_full().shrinks())),
            )
    });

    // The one line typed in. A path (typed `/` or `~`, pasted, or Ctrl+L) takes the whole
    // line, never cut (the path bar was a third of a row, its start cut mid-letter: a
    // report 2026-12-16); otherwise where you are as crumbs, then the words typed.
    let path_mode = st.editing_path() || st.mode == Mode::Path;
    let line_run = theme::text::run("", theme::text::HEADING, crate::theme::MEDIUM);
    let mut field = kestrel_ui::field(
        &st.query,
        line_run,
        if path_mode {
            "A path: / or ~ to start"
        } else {
            "Type to find"
        },
        look,
        move |o: &mut k::Outbox, q| o.messages.push(msg(Message::Query(q))),
    );
    // Once the list has the keyboard, Space is Quick Look's (and Esc too while it shows).
    if st.look().is_some() || (st.list_keys && st.selected.is_some()) {
        field = field.on_space(send(msg(Message::Look)));
    }
    let field = if path_mode && st.mode != Mode::Path {
        // Ctrl+L on the folder's path: all of it chosen, to type over.
        let len = st.query.chars().count();
        field.select_on_arrival(0, len).key("line-path")
    } else if path_mode {
        // What Tab would add, faint after the caret (a shell's autosuggestion): only past
        // what is typed, letter for letter (a completion that changes the typed letters'
        // case is Tab's to make, not to show).
        let typed = st.query.trim_end();
        let ghost = super::update::completion(st)
            .filter(|q| q.len() > typed.len() && q.starts_with(typed))
            .map(|q| q[typed.len()..].to_string())
            .unwrap_or_default();
        let ghost_run = theme::text::run(&ghost, theme::text::HEADING, crate::theme::MEDIUM);
        field
            .ghost(ghost_run, rgba(Ink::Tertiary.color(s)))
            .focus_on_arrival()
            .key("line-path")
    } else if r.save {
        field.key("line-find")
    } else {
        field.focus_on_arrival().key("line-find")
    };
    let hint = |keys: &[&str], words: &str| {
        ui::row(Space::Tight)
            .center_cross()
            .child(k::keycaps(s, keys))
            .child(ui::text(s, words.to_string(), Role::Caption, Ink::Tertiary))
    };
    let mut line = ui::row(Space::Inset)
        .w_full()
        .tall(Height::Header)
        .inset(Space::Section, Space::None)
        .center_cross()
        .child(ui::icon(
            s,
            if path_mode {
                Icon::Folder
            } else {
                Icon::Search
            },
            Role::Title,
            Ink::Tertiary,
        ));
    if !path_mode {
        line = line.child(crumbs_of(st, s, msg));
    }
    line = line.child(el().grow().shrinks().clip().child(field.w_full().shrinks()));
    line = if path_mode {
        line.child(hint(&["Tab"], "complete"))
            .child(hint(&["\u{21b5}"], "go"))
    } else if st.query.trim().is_empty() {
        line.child(hint(&["/", "~"], "a path"))
            .child(hint(&["Alt", "\u{2191}"], "up"))
    } else {
        line.child(ui::text(
            s,
            "this folder, then used lately, then home",
            Role::Caption,
            Ink::Tertiary,
        ))
    };

    // The body: places, the list, the preview (or Quick Look in the list's and preview's
    // place).
    let side = sidebar(st, s, msg);
    let list = list_column(st, s, r, format);
    let right = match st.look().and_then(super::super::quicklook::Look::shown) {
        Some(p) => el()
            .w(LOOK_W)
            .h(BODY_H)
            .child(super::super::quicklook::view(
                s,
                p,
                LOOK_W,
                LOOK_H,
                &cx.config.look.mono().0,
            )),
        None => {
            let pane = match st.pane.shown() {
                Some(p) => el()
                    .inset(Space::Section, Space::Section)
                    .child(super::super::quicklook::detail(s, p, PANE_IN, PANE_PIC_H)),
                None => el(),
            };
            ui::row(Space::None)
                .h(BODY_H)
                .child(list)
                .child(k::rule_down(s))
                .child(el().w(PANE_W).h(BODY_H).child(pane))
        }
    };
    let body = ui::row(Space::None)
        .w_full()
        .h(BODY_H)
        .child(side)
        .child(k::rule_down(s))
        .child(right);

    let foot = foot_of(st, s, r, &accept_label, replacing, msg);
    let mut parts: Vec<(&'static str, View)> = vec![("title", title_row)];
    if let Some(n) = name_row {
        parts.push(("name", k::rule(s)));
        parts.push(("name-row", n));
    }
    parts.extend([
        ("line-rule", k::rule(s)),
        ("line", line),
        ("body-rule", k::rule(s)),
        ("body", body),
        ("foot-rule", k::rule(s)),
        ("foot", foot),
    ]);
    let sheet = ui::stack(Space::None)
        .wide(Width::Dialog)
        .children(parts.into_iter().map(|(key, e)| e.key(key)));
    let mut root = el()
        .wide(Width::Dialog)
        .shaped(Shape::Of(Surface::Sheet))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(sheet);
    // Where the body starts in the sheet: a menu opened on a row or a place sits there.
    let body_top = Height::Header.px()
        + if r.save {
            Height::Header.px() + tok::HAIR
        } else {
            0.0
        }
        + Height::Header.px()
        + 2.0 * tok::HAIR;
    if let Some(m) = menu_of(st, s, r, body_top, msg) {
        root = root.child(m);
    }
    root
}

/// The app asking, by name, from its portal id (`org.mozilla.firefox` → Firefox); none for an
/// app without one.
fn app_name(app: &str) -> Option<String> {
    if app.is_empty() {
        return None;
    }
    let name = crate::services::apps::name_for_class(app);
    Some(if name.is_empty() {
        app.rsplit('.').next().unwrap_or(app).to_string()
    } else {
        name
    })
}

/// Where the list is, as crumbs: home and the folders down to here, the middle ones folded
/// past four (each takes you there); recent files, "Recent".
fn crumbs_of(st: &State, s: theme::Scheme, msg: fn(Message) -> crate::panels::Message) -> View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    if st.mode == Mode::Recent {
        parts.push(("Recent".into(), st.dir.clone()));
    } else {
        let h = home();
        let mut p = st.dir.as_path();
        loop {
            parts.push((folder_name(p), p.to_path_buf()));
            if p == h {
                break;
            }
            match p.parent() {
                Some(q) => p = q,
                None => break,
            }
        }
        parts.reverse();
    }
    if parts.len() > 4 {
        let keep = parts.split_off(parts.len() - 3);
        let first = parts[parts.len() - 1].1.clone();
        parts = vec![("…".into(), first)];
        parts.extend(keep);
    }
    let last = parts.len().saturating_sub(1);
    let mut row = ui::row(Space::None).center_cross();
    for (n, (name, path)) in parts.into_iter().enumerate() {
        if n > 0 {
            row = row.child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary));
        }
        let here = n == last;
        row = row.child(
            k::kind(
                ui::row(Space::None)
                    .tall(Height::Small)
                    .inset(Space::Tight, Space::None)
                    .center_cross()
                    .shaped(Shape::Sized(Height::Small))
                    .child(ui::text(
                        s,
                        ui::fmt::middle(&name, Role::Title, CRUMB_W),
                        Role::Title,
                        if here { Ink::Primary } else { Ink::Secondary },
                    )),
                s,
                Kind::Ghost,
            )
            .on_press(send(msg(Message::Go(path)))),
        );
    }
    if !st.query.trim().is_empty() {
        row = row.child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary));
    }
    row
}

/// The places: Recent, home and the user's folders, the folders used most, those pinned, the
/// drives and the computer, in named groups; the one you are in chosen. A right-click (each
/// knows where its row is) opens its menu beside it; a mounted drive you plug in has its eject
/// button, one not mounted yet shows quieter (a click mounts it).
#[expect(
    clippy::disallowed_methods,
    reason = "the dialog's columns and rows are named measures (files::mod)"
)]
fn sidebar(st: &State, s: theme::Scheme, msg: fn(Message) -> crate::panels::Message) -> View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::el;
    let place = |name: String, i: Icon, here: bool, quiet: bool, m: Message| {
        k::kind(
            ui::row(Space::Inset)
                .w_full()
                .tall(Height::Control)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Control))
                .child(ui::icon(s, i, Role::Body, Ink::Secondary))
                .child(el().grow().child(ui::text_cut(
                    s,
                    name,
                    Role::Body,
                    if quiet { Ink::Secondary } else { Ink::Primary },
                ))),
            s,
            if here { Kind::Chosen } else { Kind::Ghost },
        )
        .on_press(send(msg(m)))
    };
    let row_h = Height::Control.px();
    let head_h = Height::Control.px();
    let mut sections: Vec<View> = Vec::new();
    let mut y = 0.0;
    for (n, group) in st.places.iter().enumerate() {
        let mut rows: Vec<View> = Vec::new();
        y += head_h;
        if n == 0 {
            rows.push(place(
                "Recent".into(),
                Icon::Timer,
                st.mode == Mode::Recent,
                false,
                Message::Recent,
            ));
            y += row_h;
        }
        for pl in group {
            y += row_h;
            let here = pl.path.as_deref() == Some(st.dir.as_path())
                && matches!(st.mode, Mode::Folder | Mode::Search);
            let eject = matches!(
                pl.kind,
                places::Kind::Drive {
                    removable: true,
                    ..
                }
            ) && pl.path.is_some();
            let target = Target::Place(pl.clone());
            let mut r = place(
                pl.name.clone(),
                pl.icon,
                here,
                pl.path.is_none(),
                Message::Place(pl.clone()),
            )
            .on_right_press(send(msg(Message::ContextOn(
                target.clone(),
                Space::Related.px(),
                y.min(BODY_H),
            ))));
            if eject {
                r = ui::row(Space::None)
                    .w_full()
                    .center_cross()
                    .child(r.grow())
                    .child(ui::glyph_button(
                        s,
                        Icon::Eject,
                        Height::Control,
                        Some(msg(Message::ContextPick(target, Do::Eject))),
                    ));
            }
            rows.push(r);
        }
        y += Space::Related.px();
        sections.extend(ui::section(s, group_name(group), None, rows));
    }
    let mut side = ui::stack(Space::None)
        .key("places")
        .w_full()
        .inset(Space::Related, Space::Related)
        .children(sections);
    // Places that could not be read: said under those shown, never left out as if none.
    if let Some(why) = &st.places_why {
        side = side.child(
            el().inset(Space::Related, Space::Related)
                .child(ui::paragraph(
                    s,
                    why.clone(),
                    Role::Caption,
                    Ink::Primary,
                    SIDEBAR - 4.0 * Space::Related.px(),
                )),
        );
    }
    el().w(SIDEBAR).h(BODY_H).scroll(BODY_H).child(side)
}

/// A sidebar group's name, by what it holds (Finder names its sidebar's groups).
fn group_name(g: &[Place]) -> &'static str {
    if g.iter().any(|p| p.kind == places::Kind::Pinned) {
        "Pinned"
    } else if g.iter().any(|p| {
        matches!(p.kind, places::Kind::Drive { .. }) || p.path.as_deref() == Some(Path::new("/"))
    }) {
        "Locations"
    } else if g.iter().any(|p| p.kind == places::Kind::Frequent) {
        "Frequent"
    } else {
        "Places"
    }
}

/// The list: its columns' heads (a click sorts by that column, again turns it round), then
/// its lines (a search's group headings, its rows), the ones in view placed by their line
/// under the scroll.
#[expect(
    clippy::disallowed_methods,
    reason = "the dialog's columns and rows are named measures (files::mod)"
)]
fn list_column(st: &State, s: theme::Scheme, r: &Request, format: ClockFormat) -> View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::el;
    let msg = crate::panels::Message::Files;
    // A row's press, with the modifiers held at that moment (the seat's own, not a copy).
    let clicked = |path: PathBuf| {
        move |o: &mut crate::ui::core::Outbox| {
            o.messages.push(msg(Message::Click(
                path.clone(),
                kestrel_runtime::modifiers(),
            )));
        }
    };
    let heading = |name: &'static str, by: By, w: Option<f32>, right: bool| {
        let on = st.sort.by == by;
        let mut row = ui::row(Space::Tight)
            .tall(Height::Small)
            .inset(Space::Related, Space::None)
            .center_cross()
            .shaped(Shape::Sized(Height::Small));
        row = match w {
            Some(w) => row.w(w),
            None => row.grow(),
        };
        if right {
            row = row.child(el().grow());
        }
        row = row.child(ui::text(
            s,
            name,
            Role::Label,
            if on { Ink::Primary } else { Ink::Tertiary },
        ));
        if on {
            row = row.child(ui::icon(
                s,
                if st.sort.desc {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                },
                Role::Caption,
                Ink::Primary,
            ));
        }
        k::kind(row, s, Kind::Ghost).on_press(send(msg(Message::SortBy(by))))
    };
    let columns = ui::row(Space::Tight)
        .w_full()
        .tall(Height::Control)
        .inset(Space::Related, Space::None)
        .center_cross()
        .child(el().w(LEAD + Space::Inset.px()))
        .child(heading("Name", By::Name, None, false))
        .child(heading("Size", By::Size, Some(SIZE_W), true))
        .child(heading("Modified", By::Modified, Some(DATE_W), true));

    let mut rows = ui::stack(Space::None).w_full();
    if let Some(n) = st.new_folder() {
        let f = kestrel_ui::field(
            n,
            theme::text::run("", Role::Body.size(), Role::Body.weight()),
            "New folder name",
            kestrel_ui::FieldLook {
                text: k::rgba(Ink::Primary.color(s)),
                placeholder: k::rgba(Ink::Tertiary.color(s)),
                caret: k::rgba(Ink::Primary.color(s)),
                selection: k::rgba(s.accent.scale_alpha(tok::SELECTION)),
            },
            move |o: &mut k::Outbox, v| o.messages.push(msg(Message::FolderName(v))),
        )
        .focus_on_arrival()
        .grow();
        rows = rows.child(
            el().key("new-folder")
                .layer()
                .w_full()
                .h(ROW_H)
                .at(0.0, -st.pos)
                .child(
                    ui::row(Space::Inset)
                        .w_full()
                        .tall(Height::Row)
                        .inset(Space::Related, Space::None)
                        .center_cross()
                        .child(el().size(LEAD, LEAD).center().child(ui::icon(
                            s,
                            Icon::Folder,
                            Role::Body,
                            Ink::Secondary,
                        )))
                        .child(f),
                ),
        );
    }
    let look = kestrel_ui::FieldLook {
        text: k::rgba(Ink::Primary.color(s)),
        placeholder: k::rgba(Ink::Tertiary.color(s)),
        caret: k::rgba(Ink::Primary.color(s)),
        selection: k::rgba(s.accent.scale_alpha(tok::SELECTION)),
    };
    let run = theme::text::run("", Role::Body.size(), Role::Body.weight());
    // What a search marks in each name: its longest word.
    let needle = (st.mode == Mode::Search)
        .then(|| {
            st.query
                .split_whitespace()
                .max_by_key(|w| w.chars().count())
                .map(str::to_string)
        })
        .flatten();
    // The lines in view and a list's height either side, placed by where they are.
    let (from, to) = (st.pos - LIST_H, st.pos + 2.0 * LIST_H);
    let mut y = if st.new_folder().is_some() {
        ROW_H
    } else {
        0.0
    };
    for line in lines(st) {
        let h = line.height();
        let at = y;
        y += h;
        if at + h < from || at > to {
            continue;
        }
        let placed = |key: String, e: View| {
            el().key(key)
                .layer()
                .w_full()
                .h(h)
                .at(0.0, at - st.pos)
                .child(e)
        };
        match line {
            Line::Head(g, count) => {
                let words = match g {
                    Group::Here => format!("In {}", folder_name(&st.dir)),
                    Group::Recent => "Used lately".into(),
                    Group::Home => "In home".into(),
                };
                rows = rows.child(placed(
                    format!("head-{g:?}"),
                    ui::row(Space::None)
                        .w_full()
                        .tall(Height::Control)
                        .inset(Space::Related, Space::None)
                        .center_cross()
                        .child(
                            el().grow()
                                .child(ui::text(s, words, Role::Label, Ink::Tertiary)),
                        )
                        .child(ui::text(s, count.to_string(), Role::Label, Ink::Tertiary)),
                ));
            }
            Line::Row(n) => {
                let i = st.visible[n];
                let it = &st.items[i];
                let picked = st.picked.contains(&it.path);
                let selected = st.selected == Some(i);
                // Choosing a folder: files are only there to look at.
                let inert = r.directory && !it.dir;
                let ink = if inert { Ink::Secondary } else { Ink::Primary };
                let lead = if picked {
                    ui::icon(s, Icon::Check, Role::Body, Ink::Primary)
                } else {
                    match kind_icon(it) {
                        Icon::Image => ui::fitted_file_ready(&it.path, LEAD, LEAD)
                            .flatten()
                            .map_or_else(
                                || ui::icon(s, Icon::Image, Role::Body, Ink::Secondary),
                                |(p, w, ht)| kestrel_ui::image(p).size(w, ht),
                            ),
                        i => ui::icon(s, i, Role::Body, Ink::Secondary),
                    }
                };
                let renaming = st.renaming().filter(|(p, _)| *p == it.path);
                let name_part = match renaming {
                    Some((_, typed)) => kestrel_ui::field(
                        typed,
                        run.clone(),
                        "Name",
                        look,
                        move |o: &mut k::Outbox, v| o.messages.push(msg(Message::RenameText(v))),
                    )
                    .select_on_arrival(
                        0,
                        if it.dir {
                            usize::MAX
                        } else {
                            stem_len(&it.name)
                        },
                    )
                    .key("rename")
                    .w_full(),
                    None => {
                        // A search's word marked where it is in the name (Spotlight's results).
                        let name = ui::fmt::middle(&it.name, Role::Body, NAME_W);
                        let shown = match &needle {
                            Some(w) => k::marked(
                                s,
                                &name,
                                w,
                                Role::Body.size(),
                                ink.color(s),
                                Role::Body.weight(),
                            ),
                            None => ui::text(s, name, Role::Body, ink),
                        };
                        let mut words = ui::row(Space::Related).center_cross().child(shown);
                        // Where a search found it: a path, machine text cut in its middle.
                        if let Some(rel) = it.rel.as_ref().filter(|_| it.group != Group::Here) {
                            words = words.child(ui::machine(
                                s,
                                ui::fmt::middle_machine(rel, Machine::Caption, WHERE_W),
                                Machine::Caption,
                                Ink::Tertiary,
                            ));
                        }
                        words
                    }
                };
                let size = (!it.dir).then(|| ui::fmt::bytes(it.size));
                let well = el()
                    .size(LEAD, LEAD)
                    .center()
                    .shaped(Shape::Sized(Height::Small))
                    .fill(k::rgba(if picked {
                        s.accent
                    } else {
                        s.ink.scale_alpha(tok::TONAL)
                    }))
                    .child(lead);
                let row =
                    ui::row(Space::Inset)
                        .key(it.path.display().to_string())
                        .w_full()
                        .tall(Height::Row)
                        .inset(Space::Related, Space::None)
                        .center_cross()
                        .child(well)
                        .child(el().grow().shrinks().clip().child(name_part))
                        .child(ui::row(Space::None).w(SIZE_W).end().children(
                            size.map(|f| ui::figures(s, &f, Role::Caption, Ink::Secondary)),
                        ))
                        .child(ui::row(Space::None).w(DATE_W).end().child(ui::text(
                            s,
                            when(it.modified, format),
                            Role::Caption,
                            Ink::Tertiary,
                        )));
                let lit = if selected {
                    k::Lit::Keyboard
                } else if picked {
                    k::Lit::Chosen
                } else {
                    k::Lit::Rest
                };
                let mut row = k::hairline(s, row, lit);
                if !inert && renaming.is_none() {
                    row = row.on_press(clicked(it.path.clone()));
                }
                row = row.on_right_press(send(msg(Message::ContextOn(
                    Target::Item(it.path.clone()),
                    CONTEXT_X,
                    (COLUMNS_H + at - st.pos + ROW_H).min(BODY_H),
                ))));
                rows = rows.child(placed(format!("at-{}", it.path.display()), row));
            }
        }
    }
    let empty = st.visible.is_empty() && st.new_folder().is_none();
    let body = match empty.then(|| why_empty(st)) {
        Some(Some(why)) => ui::stack(Space::None)
            .w_full()
            .h(LIST_H)
            .inset(Space::None, Space::Section)
            .center_cross()
            .child(ui::text(s, why, Role::Body, Ink::Secondary)),
        // Plainly empty (an empty folder, no recent files): a faint icon, no words.
        Some(None) => ui::stack(Space::None)
            .w_full()
            .h(LIST_H)
            .inset(Space::None, Space::Section)
            .center_cross()
            .child(ui::icon(
                s,
                if st.mode == Mode::Recent {
                    Icon::Timer
                } else {
                    Icon::Folder
                },
                Role::Display,
                Ink::Tertiary,
            )),
        None => el()
            .w_full()
            .h(LIST_H)
            .clip()
            .inset(Space::Related, Space::None)
            .child(rows.h(LIST_H))
            .on_scroll(move |o, w| {
                let px = match w {
                    kestrel_ui::Wheel::Lines(y) => y * 1.3 * ROW_H,
                    kestrel_ui::Wheel::Pixels(y) => y,
                };
                o.messages.push(msg(Message::Scroll(px)));
            }),
    };
    ui::stack(Space::None)
        .w(LIST_W)
        .h(BODY_H)
        .child(columns)
        .child(body)
}

/// The one dialog foot: hidden files and a new folder (with their keys), what is wrong or about
/// to happen, the app's own choices and its file types (each a menu), then Cancel and the
/// confirm button (Replace, in red, once saving over a file was asked).
fn foot_of(
    st: &State,
    s: theme::Scheme,
    r: &Request,
    accept_label: &str,
    replacing: bool,
    msg: fn(Message) -> crate::panels::Message,
) -> View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::el;
    let keyed = |keys: &[&str], words: &str, on: bool, m: Message| {
        k::kind(
            ui::row(Space::Tight)
                .tall(Height::Control)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Control))
                .children((!keys.is_empty()).then(|| k::keycaps(s, keys)))
                .child(ui::text(
                    s,
                    words.to_string(),
                    Role::Body,
                    if on { Ink::Primary } else { Ink::Secondary },
                )),
            s,
            if on { Kind::Chosen } else { Kind::Ghost },
        )
        .on_press(send(msg(m)))
    };
    let menu_button = |words: &str, keys: &[&str], open: bool, m: Message| {
        k::kind(
            ui::row(Space::Tight)
                .tall(Height::Control)
                .inset(Space::Inset, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Control))
                .children((!keys.is_empty()).then(|| k::keycaps(s, keys)))
                .child(ui::text(
                    s,
                    ui::fmt::middle(words, Role::Body, TYPE_FIT),
                    Role::Body,
                    Ink::Primary,
                ))
                .child(ui::icon(
                    s,
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    Role::Body,
                    Ink::Secondary,
                )),
            s,
            if open { Kind::Chosen } else { Kind::Tonal },
        )
        .on_press(send(msg(m)))
    };
    let types = if r.directory {
        Vec::new()
    } else {
        filter_names(r)
    };
    let mut extras: Vec<View> = Vec::new();
    for (n, c) in r.choices.iter().enumerate() {
        let answer = st.answers.get(n).map_or("", String::as_str);
        let open = st.menu().is_some_and(|m| m.which == Which::Choice(n));
        extras.push(if c.options.is_empty() {
            keyed(&[], &c.label, answer == "true", Message::Check(n))
        } else {
            let now = c
                .options
                .iter()
                .find(|(id, _)| id == answer)
                .map_or("", |(_, l)| l.as_str());
            menu_button(
                &format!("{}: {now}", c.label),
                &[],
                open,
                Message::Menu(Which::Choice(n)),
            )
        });
    }
    if types.len() > 1 {
        let now = types.get(st.filter).map_or("", String::as_str);
        let open = st.menu().is_some_and(|m| m.which == Which::Type);
        extras.push(menu_button(
            now,
            &["Ctrl", "T"],
            open,
            Message::Menu(Which::Type),
        ));
    } else if let Some(only) = types.first() {
        extras.push(el().inset(Space::Related, Space::None).child(ui::text(
            s,
            only.clone(),
            Role::Body,
            Ink::Secondary,
        )));
    }
    let (status, bad) = if let Some(p) = &st.problem {
        (p.clone(), true)
    } else if let Some(p) = st.replace() {
        (
            format!(
                "“{}” already exists here. Replace it?",
                p.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ),
            true,
        )
    } else if let Some(n) = &st.notice {
        (n.clone(), false)
    } else if !r.files.is_empty() {
        (
            format!("Saves {} files in {}", r.files.len(), folder_name(&st.dir)),
            false,
        )
    } else if st.picked.len() > 1 {
        let bytes: u64 = st
            .items
            .iter()
            .filter(|it| st.picked.contains(&it.path))
            .map(|it| it.size)
            .sum();
        (
            format!(
                "{} chosen · {}",
                st.picked.len(),
                ui::fmt::bytes(bytes).as_str()
            ),
            false,
        )
    } else {
        (String::new(), false)
    };
    let mut lead: Vec<View> = vec![keyed(&["Ctrl", "H"], "Hidden", st.hidden, Message::Hidden)];
    if r.save || r.directory {
        lead.push(keyed(
            &["Ctrl", "N"],
            "New folder",
            false,
            Message::NewFolder,
        ));
    }
    let said = (!status.is_empty()).then(|| {
        ui::row(Space::Tight)
            .shrinks()
            .center_cross()
            .inset(Space::Related, Space::None)
            .children(bad.then(|| k::icon(Icon::Info, Role::Body.icon(), s.bad)))
            .child(el().shrinks().child(ui::text_cut(
                s,
                status,
                Role::Body,
                if bad { Ink::Primary } else { Ink::Secondary },
            )))
    });
    lead.extend(said);
    if st.notice.is_some() && st.notice == st.trash_notice && st.problem.is_none() {
        lead.push(keyed(&["Ctrl", "Z"], "Undo", false, Message::Undo));
    }
    let accept = crate::ui::button(
        s,
        accept_label,
        if replacing {
            Kind::Danger
        } else {
            Kind::Primary
        },
        Some("\u{21b5}"),
        can_accept(st),
        msg(Message::Accept),
    );
    el().w_full()
        .inset(Space::Related, Space::Related)
        .child(crate::ui::foot(
            lead,
            // The app's file types and choices beside Cancel (as macOS's save sheet holds its
            // format), so a menu opens right over its own button.
            Some(
                ui::row(Space::Related)
                    .center_cross()
                    .children(extras)
                    .child(crate::ui::cancel(s, "Cancel", msg(Message::Cancel))),
            ),
            Some(accept),
        ))
}

/// The menu open: a foot menu over the foot at its right end (the button it came from under
/// it), or a right-click's beside what it is for; a click beside it closes it.
#[expect(
    clippy::disallowed_methods,
    reason = "the dialog's columns and rows are named measures (files::mod)"
)]
fn menu_of(
    st: &State,
    s: theme::Scheme,
    r: &Request,
    body_top: f32,
    msg: fn(Message) -> crate::panels::Message,
) -> Option<View> {
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::el;
    let m = st.menu()?;
    let types = if r.directory {
        Vec::new()
    } else {
        filter_names(r)
    };
    let context = m.context.as_ref().filter(|_| m.which == Which::Context);
    let (names, icons): (Vec<String>, Vec<Option<Icon>>) = match (m.which, context) {
        (Which::Type, _) => (types.clone(), vec![None; types.len()]),
        (Which::Choice(c), _) => {
            let v: Vec<String> = r
                .choices
                .get(c)
                .map(|ch| ch.options.iter().map(|(_, l)| l.clone()).collect())
                .unwrap_or_default();
            let n = v.len();
            (v, vec![None; n])
        }
        (Which::Context, Some(c)) => {
            let several = match &c.target {
                Target::Item(p) => st.picked.len() > 1 && st.picked.contains(p),
                Target::Place(_) | Target::Folder(_) => false,
            };
            super::update::actions(st, &c.target)
                .into_iter()
                .map(|d| {
                    let (words, icon) = do_words(d, several, st.picked.len());
                    (words, Some(icon))
                })
                .unzip()
        }
        (Which::Context, None) => (Vec::new(), Vec::new()),
    };
    let now = match m.which {
        Which::Type => Some(st.filter),
        Which::Choice(c) => r.choices.get(c).and_then(|ch| {
            let a = st.answers.get(c)?;
            ch.options.iter().position(|(id, _)| id == a)
        }),
        Which::Context => None,
    };
    let mut list = ui::stack(Space::None).w_full();
    for (i, name) in names.iter().enumerate() {
        let lit = if m.at == i {
            k::Lit::Keyboard
        } else {
            k::Lit::Rest
        };
        let item = k::menu_row(
            s,
            icons
                .get(i)
                .copied()
                .flatten()
                .map(|ic| ui::icon(s, ic, Role::Body, Ink::Secondary)),
            name.clone(),
            Ink::Primary,
            (now == Some(i)).then(|| ui::icon(s, Icon::Check, Role::Body, Ink::Primary)),
            Some(lit),
        )
        .key(format!("menu-{i}"));
        list = list.child(item.on_press(send(msg(Message::MenuPick(i)))));
    }
    let shown_h = names.len().min(MENU_ROWS) as f32 * Height::Control.px();
    let card = ui::stack(Space::None)
        .key("menu")
        .w(MENU_W)
        .inset(Space::Related, Space::Related)
        .shaped(Shape::Of(Surface::Sheet))
        .fill(rgba(s.menu()))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(el().w_full().scroll(shown_h).child(list))
        // A click on the card's edge is the card's, not the scrim's.
        .on_press(|_| {});
    if let Some(c) = context {
        let card_h = shown_h + 2.0 * Space::Related.px();
        let mut y = c.y;
        if y + card_h > BODY_H {
            y = (y - ROW_H - card_h).max(0.0);
        }
        return Some(
            el().layer()
                .on_press(send(msg(Message::MenuAway)))
                .on_right_press(send(msg(Message::MenuAway)))
                .child(card.at(c.x, body_top + y)),
        );
    }
    // A foot menu: just over the foot at its right end, where its button is, never over Cancel
    // and the confirm button (it covered them).
    let card_h = shown_h + 2.0 * Space::Related.px();
    let x = WIDTH - MENU_W - Space::Section.px();
    let y = body_top + BODY_H - card_h - Space::Related.px();
    Some(
        el().layer()
            .on_press(send(msg(Message::MenuAway)))
            .on_right_press(send(msg(Message::MenuAway)))
            .child(card.at(x, y)),
    )
}

/// The most a crumb's name takes before it is cut in its middle.
const CRUMB_W: f32 = 180.0;
/// The name's label's room in the name row (saving).
const NAME_LABEL_W: f32 = 48.0;
/// A row's name, and where a search found it: what the row leaves after its lead and columns.
const NAME_W: f32 = LIST_W - LEAD - SIZE_W - DATE_W - 6.0 * Space::Inset.px();
const WHERE_W: f32 = NAME_W * 0.45;
/// The room a foot menu's words take before they are cut (the file type, an app's choice).
const TYPE_FIT: f32 = 220.0;

/// A right-click menu row's words and icon (`several`: for all `count` picked).
fn do_words(d: Do, several: bool, count: usize) -> (String, Icon) {
    match d {
        Do::Open => ("Open".into(), Icon::Folder),
        Do::Rename => ("Rename…".into(), Icon::Pencil),
        Do::Trash if several => (format!("Move {count} to Trash"), Icon::Trash),
        Do::Trash => ("Move to Trash".into(), Icon::Trash),
        Do::CopyPath => ("Copy path".into(), Icon::Copy),
        Do::Pin => ("Pin to sidebar".into(), Icon::Pin),
        Do::Unpin => ("Remove from sidebar".into(), Icon::PinOff),
        Do::Mount => ("Open drive".into(), Icon::HardDrive),
        Do::Eject => ("Eject".into(), Icon::Eject),
    }
}

/// A menu's width (the kit's menu width), and the most rows it shows before it scrolls.
const MENU_W: f32 = tok::PANEL_S;
const MENU_ROWS: usize = 8;
