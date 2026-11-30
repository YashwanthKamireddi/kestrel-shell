//! How the picker looks: places, the list and its columns, the name and file types.

use super::*;

pub(super) fn kind_icon(it: &Item) -> Icon {
    if it.dir {
        return Icon::Folder;
    }
    let ext = Path::new(&it.name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic" => Icon::Image,
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Icon::Video,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => Icon::Music,
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" | "msix" | "msixbundle" | "appx"
        | "appxbundle" | "msi" | "exe" | "deb" | "rpm" | "apk" | "appimage" | "dmg" | "iso" => {
            Icon::Package
        }
        "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "lua" | "sh" | "toml" | "json" => {
            Icon::Code
        }
        _ => Icon::File,
    }
}

pub(crate) fn human_size(b: u64) -> String {
    match b {
        0..1_000 => format!("{b} B"),
        1_000..1_000_000 => format!("{:.0} KB", b as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        _ => format!("{:.1} GB", b as f64 / 1e9),
    }
}

/// "Today 09:37", "Yesterday 14:02", "12 Nov", "12 Nov 2025".
pub(crate) fn when(t: Option<SystemTime>) -> String {
    let Some(t) = t else {
        return String::new();
    };
    let d: chrono::DateTime<chrono::Local> = t.into();
    let today = chrono::Local::now().date_naive();
    let day = d.date_naive();
    if day == today {
        d.format("Today %H:%M").to_string()
    } else if today.pred_opt() == Some(day) {
        d.format("Yesterday %H:%M").to_string()
    } else if day.format("%Y").to_string() == today.format("%Y").to_string() {
        d.format("%-d %b").to_string()
    } else {
        d.format("%-d %b %Y").to_string()
    }
}

/// `path` as people read it: `~/Downloads`.
pub(super) fn pretty(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

pub(super) fn folder_name(p: &Path) -> String {
    if p == home() {
        return "Home".into();
    }
    p.file_name()
        .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned())
}

/// Why the list is empty, when it is the answer to something typed or chosen (an empty folder
/// just shows empty).
pub(super) fn why_empty(st: &State) -> Option<String> {
    let q = st.query.trim();
    match st.mode {
        Mode::Path => {
            let (dir, prefix) = split_typed(&typed_path(&st.dir, q));
            if !dir.is_dir() {
                Some(format!("No folder {}", pretty(&dir)))
            } else if prefix.is_empty() {
                None
            } else {
                Some(format!(
                    "Nothing in {} starts with “{prefix}”",
                    folder_name(&dir)
                ))
            }
        }
        Mode::Search if st.searching => None,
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
            let name = r.filters.get(st.filter)?.name.clone();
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
        let p = expand(&typed_path(&st.dir, st.query.trim()));
        return if r.save {
            p.parent().is_some_and(Path::is_dir) && p.file_name().is_some()
        } else {
            p.exists()
        };
    }
    if r.save {
        return target(st).is_some();
    }
    r.directory || !st.picked.is_empty() || st.selected.is_some()
}

/// The file picker on kestrel's own core: the same header, places, path, search, columns, rows
/// (only those in view, moved by the panel's own scroll) and foot. The keyboard starts in the
/// search, or in the name when saving; a new folder's name takes it when it appears.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, View, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.files;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(crate::panels::Message::Files(m));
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
    let replacing = r.save && st.replace.is_some();
    let accept_label = if replacing {
        "Replace".to_string()
    } else if !r.accept.is_empty() {
        r.accept.replace('_', "")
    } else if r.save || !r.files.is_empty() {
        "Save".into()
    } else if r.directory {
        "Choose".into()
    } else if st.picked.len() > 1 {
        format!("Open {}", st.picked.len())
    } else {
        "Open".into()
    };
    let can = can_accept(st);
    let accept = {
        let words = k::label_w(
            accept_label,
            text::SMALL,
            if can {
                s.on_accent
            } else {
                s.ink.scale_alpha(tok::DISABLED * s.opacity)
            },
            theme::SEMIBOLD,
        );
        let b = row()
            .padding(tok::XL, tok::S)
            .radius(tok::FULL)
            .child(words);
        if can {
            k::kind(
                b,
                s,
                if replacing {
                    Kind::Danger
                } else {
                    Kind::Primary
                },
            )
            .on_press(send(msg(Message::Accept)))
        } else {
            b.fill(rgba(
                s.ink.scale_alpha(crate::ui::DISABLED_FILL * s.opacity),
            ))
        }
    };
    let header = row()
        .w_full()
        .h(HEADER_H)
        .gap(tok::S)
        .center_cross()
        .child(el().grow().child(k::label_w(
            ui::fit(&title, text::HEADING, 560.0),
            text::HEADING,
            s.ink,
            theme::SEMIBOLD,
        )))
        .child(
            k::kind(
                row()
                    .padding(tok::XL, tok::S)
                    .radius(tok::FULL)
                    .child(k::label("Cancel", text::SMALL, s.ink)),
                s,
                Kind::Ghost,
            )
            .on_press(send(msg(Message::Cancel))),
        )
        .child(accept);

    // The sidebar: places in groups, the one you are in marked; a right-click (each knows
    // where its row is) opens its menu beside it; a mounted drive you plug in has its eject
    // button, one not mounted yet shows quieter (a click mounts it).
    let place = |name: String, i: Icon, here: bool, quiet: bool, m: Message| {
        k::kind(
            row()
                .w_full()
                .h(tok::H_ROW)
                .padding(tok::L, tok::NONE)
                .gap(tok::L)
                .center_cross()
                .radius(tok::R_ROW())
                .child(k::icon(
                    i,
                    tok::ICON,
                    if here { s.accent } else { s.ink_dim },
                ))
                .child(el().grow().child(k::label_w(
                    ui::fit(&name, text::BODY, SIDEBAR - 76.0),
                    text::BODY,
                    if quiet { s.ink_dim } else { s.ink },
                    if here { theme::SEMIBOLD } else { theme::MEDIUM },
                ))),
            s,
            if here { Kind::Chosen } else { Kind::Ghost },
        )
        .on_press(send(msg(m)))
    };
    let view_h = ROWS as f32 * STRIDE;
    let side_h = MIDDLE_H;
    let mut side = col()
        .key("places")
        .w(SIDEBAR)
        .gap(tok::XXS)
        .glide(k::scroll_motion())
        .child(place(
            "Recent".into(),
            Icon::Timer,
            st.mode == Mode::Recent,
            false,
            Message::Recent,
        ));
    // Where each row ends, for its menu: Recent's, then each group after a gap.
    let mut y = tok::H_ROW;
    for (n, group) in st.places.iter().cloned().enumerate() {
        if n > 0 {
            side = side.child(el().h(tok::L));
            y += tok::L + tok::XXS;
        }
        for pl in group {
            y += tok::H_ROW + tok::XXS;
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
            let menu_y = y.min(MIDDLE_H);
            let mut r = place(
                pl.name.clone(),
                pl.icon,
                here,
                pl.path.is_none(),
                Message::Place(pl.clone()),
            )
            .on_right_press(send(msg(Message::ContextOn(
                target.clone(),
                tok::L,
                menu_y,
            ))));
            if eject {
                r = row().w_full().center_cross().child(r.grow()).child(
                    k::kind(
                        el().size(28.0, 28.0)
                            .center()
                            .radius(tok::FULL)
                            .child(k::icon(Icon::Eject, tok::ICON_S, s.ink_dim)),
                        s,
                        Kind::Ghost,
                    )
                    .on_press(send(msg(Message::ContextPick(target, Do::Eject)))),
                );
            }
            side = side.child(r);
        }
    }
    let side = el().w(SIDEBAR).h(side_h).scroll(side_h).child(side);

    // Back, forward, and where you are.
    let nav = |i: Icon, m: Option<Message>| {
        let b = k::kind(
            el().size(28.0, 28.0)
                .center()
                .radius(tok::FULL)
                .child(k::icon(
                    i,
                    tok::ICON_M,
                    if m.is_some() { s.ink } else { s.ink_faint },
                )),
            s,
            Kind::Ghost,
        );
        match m {
            Some(m) => b.on_press(send(msg(m))),
            None => b,
        }
    };
    let navs = row()
        .gap(tok::XXS)
        .center_cross()
        .child(nav(
            Icon::ChevronLeft,
            (!st.back.is_empty()).then_some(Message::Back),
        ))
        .child(nav(
            Icon::ChevronRight,
            (!st.forward.is_empty()).then_some(Message::Forward),
        ));
    let mut crumbs = row().gap(tok::XXS).center_cross();
    let shown_dir = if st.mode == Mode::Path {
        let typed = split_typed(&typed_path(&st.dir, st.query.trim())).0;
        typed
            .ancestors()
            .find(|p| p.is_dir())
            .map_or_else(|| st.dir.clone(), Path::to_path_buf)
    } else {
        st.dir.clone()
    };
    let h = home();
    let mut parts: Vec<(String, PathBuf)> = Vec::new();
    let mut p = shown_dir.as_path();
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
    match st.mode {
        Mode::Recent => parts = vec![("Recent".into(), st.dir.clone())],
        Mode::Search => parts.push((format!("Results for “{}”", st.query.trim()), st.dir.clone())),
        _ => {}
    }
    if parts.len() > 4 {
        let keep = parts.split_off(parts.len() - 3);
        let first = parts[parts.len() - 1].1.clone();
        parts = vec![("…".into(), first)];
        parts.extend(keep);
    }
    let last = parts.len().saturating_sub(1);
    for (n, (name, path)) in parts.into_iter().enumerate() {
        if n > 0 {
            crumbs = crumbs.child(k::icon(Icon::ChevronRight, tok::ICON_S, s.ink_faint));
        }
        let current = n == last;
        crumbs = crumbs.child(
            k::kind(
                row()
                    .padding(tok::M, tok::S)
                    .radius(tok::FULL)
                    .child(k::label_w(
                        ui::fit(&name, text::SMALL, 180.0),
                        text::SMALL,
                        if current { s.ink } else { s.ink_dim },
                        if current {
                            theme::SEMIBOLD
                        } else {
                            theme::MEDIUM
                        },
                    )),
                s,
                Kind::Ghost,
            )
            .on_press(send(msg(Message::Go(path)))),
        );
    }
    // A field in the picker's own pill (`field`).
    let pill_field = |value: &str, hint: &str, lead: Icon, f: kestrel_ui::El<k::Outbox>| {
        let _ = (value, hint);
        row()
            .h(40.0)
            .padding(tok::L, tok::NONE)
            .gap(tok::XS)
            .center_cross()
            .radius(tok::FULL)
            .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
            .child(k::icon(lead, tok::ICON, s.ink_dim))
            .child(el().grow().padding(tok::S, tok::NONE).child(f))
    };
    let look = kestrel_ui::FieldLook {
        text: rgba(s.ink),
        placeholder: rgba(s.ink_faint),
        caret: rgba(s.ink),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION * s.opacity)),
    };
    let run = text::run("", text::BODY, crate::theme::MEDIUM);
    // The path bar's text is the query while it is a field; the search's otherwise.
    let searched = if st.editing_path {
        ""
    } else {
        st.query.as_str()
    };
    let mut search = kestrel_ui::field(
        searched,
        run.clone(),
        "Search",
        look,
        move |o: &mut k::Outbox, q| {
            o.messages.push(msg(Message::Query(q)));
        },
    );
    // Once the list has the keyboard, Space is Quick Look's (and Esc too while it shows).
    if st.look.is_open() || (st.list_keys && st.selected.is_some()) {
        search = search.on_space(send(msg(Message::Look)));
    }
    if st.look.is_open() {
        search = search.on_escape(send(msg(Message::LookAway)));
    }
    // The path bar: the crumbs in a capsule like the search's; a click on it (beside the
    // crumbs) or Ctrl+L makes it a field with the path in it, as Files' and Explorer's do.
    let path_bar = if st.editing_path {
        let len = st.query.chars().count();
        let f = kestrel_ui::field(
            &st.query,
            run.clone(),
            "Type a path",
            look,
            move |o: &mut k::Outbox, q| {
                o.messages.push(msg(Message::Query(q)));
            },
        );
        // Opened on the folder's path: all of it selected, to type over; moved here by a
        // `/` typed in the search: the caret after it, typing on.
        let f = if st.mode == Mode::Path {
            f.focus_on_arrival()
        } else {
            f.select_on_arrival(0, len)
        };
        pill_field(&st.query, "", Icon::Folder, f.key("path-field")).grow()
    } else {
        k::kind(
            row()
                .grow()
                .h(40.0)
                .padding(tok::XS, tok::NONE)
                .center_cross()
                .radius(tok::FULL)
                .clip()
                .child(crumbs)
                .child(el().grow()),
            s,
            Kind::Tonal,
        )
        .on_press(send(msg(Message::EditPath)))
    };
    let tools = row()
        .w_full()
        .gap(tok::M)
        .center_cross()
        .child(navs)
        .child(path_bar)
        .child(pill_field(searched, "", Icon::Search, search).w(260.0))
        // A list or a grid of pictures (Files' and Finder's view switch).
        .child(nav(
            if st.grid {
                Icon::List
            } else {
                Icon::LayoutGrid
            },
            Some(Message::Grid),
        ));

    // Column headings: a click sorts by that column, again turns it round.
    let heading = |name: &'static str, by: By, w: Option<f32>, right: bool| {
        let on = st.sort.by == by;
        let mut r = row()
            .h(26.0)
            .padding(tok::M, tok::NONE)
            .gap(tok::XS)
            .center_cross()
            .radius(tok::R_CONTROL());
        r = match w {
            Some(w) => r.w(w),
            None => r.grow(),
        };
        if right {
            r = r.child(el().grow());
        }
        r = r.child(k::label_w(
            name,
            text::SMALL,
            if on { s.ink } else { s.ink_dim },
            if on { theme::SEMIBOLD } else { theme::MEDIUM },
        ));
        if on {
            r = r.child(k::icon(
                if st.sort.desc {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronUp
                },
                tok::ICON_XS,
                s.ink,
            ));
        }
        k::kind(r, s, Kind::Ghost).on_press(send(msg(Message::SortBy(by))))
    };
    let columns = row()
        .w_full()
        .gap(tok::XS)
        .center_cross()
        .child(el().w(28.0 + 4.0))
        .child(heading("Name", By::Name, None, false))
        .child(heading("Size", By::Size, Some(SIZE_W + 8.0), true))
        .child(heading("Modified", By::Modified, Some(DATE_W + 8.0), true));

    // The list: the rows in view, moved by the part of a row scrolled past, inside a clip.
    let list = shown(st);
    let mut rows = col().w_full().gap(tok::XXS);
    if let Some(n) = &st.new_folder {
        let f = kestrel_ui::field(
            n,
            run.clone(),
            "New folder name",
            look,
            move |o: &mut k::Outbox, v| {
                o.messages.push(msg(Message::FolderName(v)));
            },
        )
        .focus_on_arrival()
        .grow();
        rows = rows.child(
            row()
                .key("new-folder")
                .w_full()
                .h(ROW_H)
                .padding(tok::M, tok::NONE)
                .gap(tok::L)
                .center_cross()
                .child(el().size(28.0, 28.0).center().child(k::icon(
                    Icon::Folder,
                    tok::ICON_L,
                    s.accent,
                )))
                .child(f),
        );
    }
    let name_w = WIDTH - 32.0 - SIDEBAR - 16.0 - 16.0 - 28.0 - 36.0 - SIZE_W - DATE_W - 8.0;
    // A new folder's row stays at the top; the items under it.
    let (per, lh) = (per_line(st), line_h(st));
    let below = if st.new_folder.is_some() { lh } else { 0.0 };
    let (tw, th) = super::update::thumb_size(st);
    // Each row placed by its index from where the list is (the scroll), keyed by its file, so
    // a scroll moves every row on the render thread (a screen kept above and below, clipped).
    let lines = lines_shown(st).ceil() as usize;
    let from = st.top.saturating_sub(lines) * per;
    for (n, &i) in list
        .iter()
        .enumerate()
        .skip(from)
        .take((3 * lines + 1) * per)
    {
        let it = &st.items[i];
        let selected = st.selected == Some(i) || st.picked.contains(&it.path);
        // Choosing a folder: files are only there to look at, named in the dimmer ink of their
        // icons (GTK greys them; the faint ink was unreadable on glass over a light wallpaper,
        // and the grid read as nameless icons).
        let inert = r.directory && !it.dir;
        let ink = if inert { s.ink_dim } else { s.ink };
        let lead = match kind_icon(it) {
            Icon::Image if it.size < 6_000_000 => ui::fitted_file_ready(&it.path, tw, th)
                .flatten()
                .map_or_else(
                    || {
                        k::icon(
                            Icon::Image,
                            if st.grid { tok::ICON_XXL } else { tok::ICON_M },
                            s.ink_dim,
                        )
                    },
                    |(p, w, ht)| kestrel_ui::image(p).size(w, ht).opacity(s.opacity),
                ),
            Icon::Folder if st.grid => k::icon(Icon::Folder, tok::ICON_XXL, s.accent),
            Icon::Folder => k::icon(Icon::Folder, tok::ICON_L, s.accent),
            i if st.grid => k::icon(i, tok::ICON_XXL, s.ink_dim),
            i => k::icon(i, tok::ICON_M, s.ink_dim),
        };
        let detail = if it.dir {
            String::new()
        } else {
            human_size(it.size)
        };
        // Being renamed: its name a field, the name without its extension selected (as
        // Finder and Files do), Enter to keep, Esc to leave it.
        let renaming = st.renaming.as_ref().filter(|(p, _)| *p == it.path);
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
            None if st.grid => k::label(
                ui::fit(&it.name, text::SMALL, TILE_W - 2.0 * tok::M),
                text::SMALL,
                ink,
            ),
            None => k::label(ui::fit(&it.name, text::BODY, name_w), text::BODY, ink),
        };
        // A grid: the tile, its picture (or its kind's icon) over its name.
        if st.grid {
            let (line, column) = (n / per, n % per);
            let mut tile = k::kind(
                col()
                    .key(it.path.display().to_string())
                    .size(TILE_W - tok::XS, TILE_H)
                    .padding(tok::XS, tok::S)
                    .gap(tok::XS)
                    .center_cross()
                    .radius(tok::R_ROW())
                    .child(el().size(THUMB_W, THUMB_H).center().child(lead))
                    .child(row().w_full().center().child(name_part)),
                s,
                if selected { Kind::Chosen } else { Kind::Ghost },
            );
            if !inert && renaming.is_none() {
                tile = tile.on_press(send(msg(Message::Click(it.path.clone()))));
            }
            // Its menu under it, kept inside the panel.
            let menu_x = (SIDEBAR + tok::XL + column as f32 * TILE_W + TILE_W / 2.0)
                .min(WIDTH - 2.0 * tok::PANEL_PAD - CONTEXT_W);
            let menu_y = (row_y(st, n) + TILE_H).min(MIDDLE_H);
            tile = tile.on_right_press(send(msg(Message::ContextOn(
                Target::Item(it.path.clone()),
                menu_x,
                menu_y,
            ))));
            rows = rows.child(
                el().key(format!("at-{}", it.path.display()))
                    .layer()
                    .size(TILE_W, TILE_H)
                    .at(column as f32 * TILE_W, below + (line as f32 - st.pos) * lh)
                    .glide(k::scroll_motion())
                    .child(tile),
            );
            continue;
        }
        let mut words = col().grow().gap(tok::HAIR).child(name_part);
        if let Some(rel) = &it.rel {
            words = words.child(k::label(
                ui::fit(rel, text::CAPTION, name_w),
                text::CAPTION,
                s.ink_dim,
            ));
        }
        let mut row_el = k::kind(
            row()
                .key(it.path.display().to_string())
                .w_full()
                .h(ROW_H)
                .padding(tok::M, tok::NONE)
                .gap(tok::L)
                .center_cross()
                .radius(tok::R_ROW())
                .child(el().size(28.0, 28.0).center().child(lead))
                .child(words)
                .child(
                    row()
                        .w(SIZE_W)
                        .end()
                        .child(k::label(detail, text::SMALL, s.ink_dim)),
                )
                .child(row().w(DATE_W).end().child(k::label(
                    when(it.modified),
                    text::SMALL,
                    s.ink_dim,
                ))),
            s,
            if selected { Kind::Chosen } else { Kind::Ghost },
        );
        if !inert && renaming.is_none() {
            row_el = row_el.on_press(send(msg(Message::Click(it.path.clone()))));
        }
        // Its menu, under it (`row_y`: where the row is, the scroll counted).
        let menu_y = (row_y(st, n) + ROW_H).min(MIDDLE_H);
        row_el = row_el.on_right_press(send(msg(Message::ContextOn(
            Target::Item(it.path.clone()),
            CONTEXT_X,
            menu_y,
        ))));
        rows = rows.child(
            el().key(format!("at-{}", it.path.display()))
                .layer()
                .w_full()
                .h(ROW_H)
                .at(0.0, below + (n as f32 - st.pos) * lh)
                .glide(k::scroll_motion())
                .child(row_el),
        );
    }
    let empty = list.is_empty() && st.new_folder.is_none();
    let body = match empty.then(|| why_empty(st)) {
        Some(Some(why)) => col()
            .w_full()
            .h(view_h)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::label(why, text::BODY, s.ink_dim)),
        // Plainly empty (an empty folder, no recent files): a faint icon, no words.
        Some(None) => col()
            .w_full()
            .h(view_h)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::icon(
                if st.mode == Mode::Recent {
                    Icon::Timer
                } else {
                    Icon::Folder
                },
                tok::ICON_XXL,
                s.ink_faint,
            )),
        None => el()
            .w_full()
            .h(view_h)
            .clip()
            .child(rows.h(view_h))
            .on_scroll(move |o, w| {
                // In lines (a grid's row of tiles is taller: a notch moves the same pixels).
                let rows = match w {
                    kestrel_ui::Wheel::Lines(y) => y * 1.3 * STRIDE / lh,
                    kestrel_ui::Wheel::Pixels(y) => y / lh,
                };
                o.messages.push(msg(Message::Scroll(rows)));
            }),
    };

    // Saving: the name, under the header (macOS's "Save As", GTK's "Name"), the name without
    // its extension selected as it opens.
    let name_row = r.save.then(|| {
        let f = kestrel_ui::field(
            &st.name,
            run.clone(),
            "Name",
            look,
            move |o: &mut k::Outbox, v| {
                o.messages.push(msg(Message::Name(v)));
            },
        )
        .select_on_arrival(0, stem_len(&st.name));
        pill_field(&st.name, "", Icon::File, f).w_full()
    });

    // The foot: a new folder and hidden files, what is wrong or about to happen, the app's
    // own choices and its file types (each a menu, opened over the foot).
    let toggle = |words: &str, on: bool, m: Message| {
        k::kind(
            row()
                .padding(tok::L, tok::S)
                .gap(tok::XS)
                .center_cross()
                .radius(tok::FULL)
                .child(k::label(
                    words,
                    text::SMALL,
                    if on { s.ink } else { s.ink_dim },
                )),
            s,
            if on { Kind::Chosen } else { Kind::Ghost },
        )
        .on_press(send(msg(m)))
    };
    let menu_button = |words: &str, fits: f32, open: bool, m: Message| {
        k::kind(
            row()
                .padding(tok::L, tok::S)
                .gap(tok::XS)
                .center_cross()
                .radius(tok::FULL)
                .child(k::label(
                    ui::fit(words, text::SMALL, fits),
                    text::SMALL,
                    s.ink,
                ))
                .child(k::icon(
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    tok::ICON_S,
                    s.ink_dim,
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
        let open = st.menu.is_some_and(|m| m.which == Which::Choice(n));
        extras.push(if c.options.is_empty() {
            toggle(&c.label, answer == "true", Message::Check(n))
        } else {
            let now = c
                .options
                .iter()
                .find(|(id, _)| id == answer)
                .map_or("", |(_, l)| l.as_str());
            menu_button(
                &format!("{}: {now}", c.label),
                CHOICE_FIT,
                open,
                Message::Menu(Which::Choice(n)),
            )
        });
    }
    if types.len() > 1 {
        let now = types.get(st.filter).map_or("", String::as_str);
        let open = st.menu.is_some_and(|m| m.which == Which::Type);
        extras.push(menu_button(now, TYPE_FIT, open, Message::Menu(Which::Type)));
    } else if let Some(only) = types.first() {
        // One type: said, nothing to choose.
        extras.push(row().padding(tok::L, tok::S).child(k::label(
            ui::fit(only, text::SMALL, TYPE_FIT),
            text::SMALL,
            s.ink_dim,
        )));
    }
    let (status, bad) = if let Some(p) = &st.problem {
        (p.clone(), true)
    } else if let Some(p) = &st.replace {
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
        (format!("{} selected", st.picked.len()), false)
    } else {
        (String::new(), false)
    };
    let mut foot = row().w_full().gap(tok::S).center_cross();
    if r.save || r.directory {
        foot = foot.child(toggle("New folder", false, Message::NewFolder));
    }
    foot = foot.child(toggle("Hidden files", st.hidden, Message::Hidden));
    // What is left of the foot's width for the status line: the buttons' words as set, their
    // padding and the gaps taken off.
    let words = |w: &str, fits: f32| ui::fit(w, text::SMALL, fits).chars().count() as f32;
    let used: f32 = foot_words(r)
        .iter()
        .map(|w| words(w, TYPE_FIT) * CHAR_W + 2.0 * tok::L + tok::S)
        .sum::<f32>()
        + r.choices.iter().filter(|c| !c.options.is_empty()).count() as f32 * tok::ICON_S
        + if types.len() > 1 {
            tok::ICON_S + tok::XS
        } else {
            0.0
        };
    let room = (WIDTH - 2.0 * tok::PANEL_PAD - used - 2.0 * tok::M).max(FOOT_BUTTON);
    foot = foot.child(el().grow().padding(tok::M, tok::NONE).child(k::label_w(
        ui::fit(&status, text::SMALL, room),
        text::SMALL,
        if bad { s.bad } else { s.ink_dim },
        theme::MEDIUM,
    )));
    // Just thrown away: Undo beside what was said.
    if !st.undo.is_empty() && st.notice.is_some() && st.problem.is_none() {
        foot = foot.child(toggle("Undo", false, Message::Undo));
    }
    for e in extras {
        foot = foot.child(e);
    }

    // The menu open, over the foot at its right end (the button it came from under it, as
    // macOS's pop-up menus open over theirs): a click beside it closes it.
    let menu = st.menu.map(|m| {
        let context = st.context.as_ref().filter(|_| m.which == Which::Context);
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
                    Target::Place(_) => false,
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
        let menu_w = if context.is_some() { CONTEXT_W } else { MENU_W };
        let mut list = col().w_full().gap(tok::HAIR);
        for (i, name) in names.iter().enumerate() {
            let mut item = row()
                .key(format!("menu-{i}"))
                .w_full()
                .h(tok::H_ROW)
                .padding(tok::L, tok::NONE)
                .gap(tok::M)
                .center_cross()
                .radius(tok::R_ROW());
            if let Some(Some(ic)) = icons.get(i) {
                item = item.child(k::icon(*ic, tok::ICON, s.ink_dim));
            }
            let mut item = item.child(el().grow().child(k::label(
                ui::fit(name, text::BODY, menu_w - 3.0 * tok::XL),
                text::BODY,
                if now == Some(i) { s.accent } else { s.ink },
            )));
            if now == Some(i) {
                item = item.child(k::icon(Icon::Check, tok::ICON, s.accent));
            }
            let item = k::kind(item, s, if m.at == i { Kind::Chosen } else { Kind::Ghost })
                .on_press(send(msg(Message::MenuPick(i))));
            list = list.child(item);
        }
        let shown_h = names.len().min(MENU_ROWS) as f32 * (tok::H_ROW + tok::HAIR);
        let card = el()
            .key("menu")
            .w(menu_w)
            .padding(tok::XS, tok::XS)
            .radius(tok::R_CARD())
            .fill(rgba(s.raised))
            .border(tok::HAIR, rgba(s.line))
            .child(
                el().w_full()
                    .scroll(shown_h)
                    .child(list.glide(k::scroll_motion())),
            )
            // A click on the card's edge is the card's, not the scrim's.
            .on_press(|_| {});
        // A right-click's menu beside what it is for (under it; over it when there is no
        // room under), in the panel: past its padding, the header and the name (saving).
        if let Some(c) = context {
            let card_h = shown_h + 2.0 * tok::XS;
            let mut y = c.y;
            if y + card_h > MIDDLE_H {
                y = (y - ROW_H - card_h).max(0.0);
            }
            let top =
                tok::PANEL_PAD + HEADER_H + tok::L + if r.save { NAME_H + tok::L } else { 0.0 };
            return el()
                .layer()
                .on_press(send(msg(Message::MenuAway)))
                .on_right_press(send(msg(Message::MenuAway)))
                .child(card.at(tok::PANEL_PAD + c.x, top + y));
        }
        col()
            .layer()
            .pad(
                tok::PANEL_PAD,
                tok::PANEL_PAD,
                tok::PANEL_PAD,
                tok::PANEL_PAD,
            )
            .end()
            .end_cross()
            .on_press(send(msg(Message::MenuAway)))
            .child(card)
    });

    // Quick Look in the list's place, the same size: nothing else moves, and the search
    // (which has the keyboard) stays.
    let main = match st.look.shown() {
        Some(p) => col()
            .grow()
            .gap(tok::M)
            .child(tools)
            .child(super::super::quicklook::view(
                s,
                p,
                LOOK_W,
                LOOK_H,
                &app.config.look.mono().0,
            )),
        None => col()
            .grow()
            .gap(tok::M)
            .child(tools)
            .child(columns)
            .child(body),
    };
    let middle = row().w_full().gap(tok::XL).child(side).child(main);
    let mut parts = vec![("header", header)];
    if let Some(n) = name_row {
        parts.push(("name", n));
    }
    parts.extend([("middle", middle), ("foot", foot)]);
    let body = col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, key)));
    match menu {
        Some(m) => el().w_full().child(body).child(m),
        None => el().w_full().child(body),
    }
}

/// The room a foot menu's words take before they are cut (the file type, an app's choice).
const TYPE_FIT: f32 = 220.0;
const CHOICE_FIT: f32 = 160.0;
/// The least room the status line keeps.
const FOOT_BUTTON: f32 = 110.0;
/// A caption letter's width at most (Rubik Medium at `text::SMALL`), to leave room for words.
const CHAR_W: f32 = 7.5;

/// The words of the foot's buttons, as `core_view` sets them.
fn foot_words(r: &Request) -> Vec<String> {
    let mut v = Vec::new();
    if r.save || r.directory {
        v.push("New folder".to_string());
    }
    v.push("Hidden files".to_string());
    v.extend(r.choices.iter().map(|c| {
        let now = c.options.first().map_or("", |(_, l)| l.as_str());
        if c.options.is_empty() {
            c.label.clone()
        } else {
            format!("{}: {now}", c.label)
        }
    }));
    if !r.directory {
        let types = filter_names(r);
        if let Some(t) = types.iter().max_by_key(|t| t.chars().count()) {
            v.push(t.clone());
        }
    }
    v
}
/// A right-click menu's width.
const CONTEXT_W: f32 = 240.0;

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

/// A foot menu's width, and the most rows it shows before it scrolls.
const MENU_W: f32 = 300.0;
const MENU_ROWS: usize = 8;
