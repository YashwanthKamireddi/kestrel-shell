//! What the picker does: messages, keys, opening and choosing, the answer to the app.

use super::*;

pub(super) fn finish(st: &mut State, paths: Vec<PathBuf>) -> Act {
    if let Some(r) = st.req.take() {
        // Next time it opens where this file was (a search or a typed path may have found it
        // far from the folder on screen).
        // A folder chosen is the place itself, a file its folder (from the request, not a
        // stat on the UI thread).
        let dir = paths
            .first()
            .and_then(|p| {
                if r.directory {
                    Some(p.as_path())
                } else {
                    p.parent()
                }
            })
            .unwrap_or(&st.dir)
            .to_string_lossy()
            .into_owned();
        let app = r.app.clone();
        crate::state::update(|s| {
            if app.is_empty() {
                s.files.last_folder = Some(dir);
            } else {
                s.files.last_by_app.insert(app, dir);
            }
        });
        if r.id == filechooser::OWN {
            // kestrel's own question: the shell hands the answer to whoever asked.
            if let Some(p) = paths.into_iter().next() {
                return Act::Close.and(Act::Chosen(p));
            }
        } else {
            // With the file type in use (past the app's own: "All files", none) and the
            // answer to each of its choices.
            let chosen = Chosen {
                paths,
                filter: Some(st.filter).filter(|&i| i < r.filters.len()),
                choices: r
                    .choices
                    .iter()
                    .zip(&st.answers)
                    .map(|(c, a)| (c.id.clone(), a.clone()))
                    .collect(),
            };
            filechooser::answer(r.id, Answer::Chosen(chosen));
        }
    }
    Act::Close
}

/// The largest picture a row's is decoded from when the desktop has no thumbnail of it.
const ORIGINAL_MOST: u64 = 6_000_000;

/// The rows (their places among those shown) within a list's height of the view, either side.
pub(super) fn near_view(st: &State) -> Vec<usize> {
    let (from, to) = (st.pos - LIST_H, st.pos + 2.0 * LIST_H);
    let mut y = 0.0;
    let mut v = Vec::new();
    for l in lines(st) {
        if let Line::Row(p) = l
            && y + ROW_H >= from
            && y <= to
        {
            v.push(p);
        }
        y += l.height();
        if y > to {
            break;
        }
    }
    v
}

/// Thumbnails for the pictures in view (and a page either side) not made yet, made off the
/// drawing thread: decoding them while drawing stalled every frame of a Pictures folder.
pub(super) fn pictures(st: &State) -> Task<Message> {
    let (w, h) = (LEAD, LEAD);
    let want: Vec<(PathBuf, u64)> = near_view(st)
        .into_iter()
        .filter_map(|p| st.visible.get(p))
        .filter_map(|&i| st.items.get(i))
        .filter(|it| matches!(kind_icon(it), Icon::Image))
        .filter(|it| ui::fitted_file_ready(&it.path, w, h).is_none())
        .map(|it| (it.path.clone(), it.size))
        .collect();
    if want.is_empty() {
        return Task::none();
    }
    Task::perform(
        async move {
            let _ = tokio::task::spawn_blocking(move || {
                for (p, size) in want {
                    // From the desktop's thumbnail when there is one (GTK and Nautilus keep
                    // them), else the picture itself, unless it is too big to decode for a row.
                    let px = (w.max(h) as u32).max(1);
                    let source = match crate::services::thumbnails::find(&p, px) {
                        Some((t, _)) => t,
                        None if size < ORIGINAL_MOST => p.clone(),
                        None => continue,
                    };
                    let _ = ui::fitted_file_from(&p, &source, w, h, Height::Small.radius());
                }
            })
            .await;
        },
        |()| Message::Pictures,
    )
}

pub fn update(st: &mut State, m: Message) -> Act {
    let pics = !matches!(m, Message::Pictures | Message::Paned(_));
    let mut act = update_inner(st, m);
    if pics {
        act = act.and(Act::Run(pictures(st))).and(follow(st));
    }
    act
}

/// The preview beside the list follows the selection: asked for the selected item (made off
/// the UI thread, `Message::Paned`); nothing selected, none.
fn follow(st: &mut State) -> Act {
    match st
        .selected
        .and_then(|i| st.items.get(i))
        .map(|it| it.path.clone())
    {
        Some(p) => {
            let (w, h) = super::super::quicklook::detail_ask(PANE_IN, PANE_PIC_H);
            Act::Run(st.pane.show(p, w, h, Message::Paned))
        }
        None => {
            st.pane = super::super::quicklook::Look::default();
            Act::None
        }
    }
}

/// Quick Look on the selected item, in the list's place (`LOOK_W` × `LOOK_H`); nothing
/// selected, none.
fn look(st: &mut State) -> Act {
    let Some(path) = st
        .selected
        .and_then(|i| st.items.get(i))
        .map(|it| it.path.clone())
    else {
        st.look_away();
        return Act::None;
    };
    if st.look().is_none() {
        st.open(Route::Look(super::super::quicklook::Look::default()));
    }
    st.look_mut().map_or(Act::None, |l| {
        Act::Run(l.show(path, LOOK_W, LOOK_H, Message::Looked))
    })
}

pub(super) fn update_inner(st: &mut State, m: Message) -> Act {
    match m {
        Message::Pictures => {}
        Message::TrashSelected => {
            if keyboard_on_list(st)
                && let Some(it) = st.selected.and_then(|i| st.items.get(i))
            {
                let paths = chosen_for(st, &it.path.clone());
                return trash(st, paths);
            }
        }
        Message::Look => {
            if st.look().is_some() {
                st.look_away();
            } else {
                return look(st);
            }
        }
        Message::Looked(p) => {
            if let Some(l) = st.look_mut() {
                l.arrived(p);
            }
        }
        Message::Paned(p) => st.pane.arrived(p),
        Message::Checked(path, at) => return checked(st, path, at),
        Message::Go(p) => return Act::Run(go(st, p)),
        // Out of a folder (up, or back to where it was): the folder left is selected there,
        // as Files and Finder do, so the keys carry on from it.
        Message::Up => {
            if let Some(parent) = st.dir.parent().map(Path::to_path_buf) {
                st.select = Some(st.dir.clone());
                return Act::Run(go(st, parent));
            }
        }
        Message::Back => {
            if let Some(p) = st.back.pop() {
                st.forward.push(st.dir.clone());
                st.select = Some(st.dir.clone());
                return Act::Run(load(st, p));
            }
        }
        Message::Forward => {
            if let Some(p) = st.forward.pop() {
                st.back.push(st.dir.clone());
                return Act::Run(load(st, p));
            }
        }
        Message::Hidden => {
            // Read again in place: the search or path typed stays, worked out again.
            st.hidden = !st.hidden;
            let on = st.hidden;
            crate::state::update(|s| s.files.hidden = on);
            let read = Act::Run(refresh(st));
            let q = st.query.clone();
            if !q.is_empty() {
                return read.and(update_inner(st, Message::Query(q)));
            }
            return read;
        }
        Message::Listed(token, items) => {
            if token == st.reading {
                listed(st, items);
                select_made(st);
            }
        }
        // The folder shown changed on disk: read again, unless nothing of it is on screen (a
        // request still opening: refreshing then took the opening's read, and the picker never
        // opened) or the list is not this folder's (recent files).
        Message::Changed => {
            if st.req.is_some() && st.waiting.is_none() && st.mode != Mode::Recent {
                return Act::Run(refresh(st));
            }
        }
        Message::Refreshed(token, items) => {
            if token == st.reading {
                refreshed(st, items);
                select_made(st);
            }
        }
        Message::Began(token, dir, places, items) => {
            // Taken back by the app while its folder was read: nothing to show.
            if token != st.reading || st.req.is_none() {
                return Act::None;
            }
            placed(st, places);
            enter(st, dir);
            listed(st, items);
            // The drives after (udisks), never before the picker opens.
            let drives = Act::Run(Task::perform(places::load(), |p| Message::Placed(None, p)));
            if let Some((output, at)) = st.waiting.take() {
                return Act::Open {
                    kind: crate::panels::PanelKind::Files,
                    output,
                    at,
                }
                .and(drives);
            }
            return drives;
        }
        // A typed path's completions, for the whole path they were read for (a relative one
        // depends on the folder shown, not only on the words).
        Message::Completed(full, (items, probe)) => {
            if st.mode == Mode::Path && typed_path(&st.dir, st.query.trim()) == full {
                let why = items.as_ref().err().cloned();
                set_items(st, items.unwrap_or_default());
                st.typed = Some((full, probe, why));
            }
        }
        Message::RecentRead(token, items) => {
            // Not when another folder was asked for since.
            if token == st.reading {
                // The read failing is said in the foot, never shown as no recent files.
                let v = match items {
                    Ok(v) => v,
                    Err(why) => {
                        st.problem = Some(why);
                        Vec::new()
                    }
                };
                set_items(st, v);
                st.mode = Mode::Recent;
                st.query.clear();
                new_list(st);
            }
        }
        Message::FolderMade(p) => {
            st.problem = None;
            // Saving, a folder is made to save in: into it (macOS's and GTK's save panels);
            // otherwise it is selected, there to be chosen.
            if st.req.as_ref().is_some_and(|r| r.save) {
                return Act::Run(go(st, p));
            }
            st.select = Some(p);
            return Act::Run(refresh(st));
        }
        Message::FolderFailed(name, why) => {
            // The name stays to be fixed, and the foot says why.
            st.problem = Some(format!("“{name}” can’t be made: {why}"));
            st.open(Route::NewFolder(name));
        }
        Message::Menu(which) => {
            if st
                .shut(|r| matches!(r, Route::Menu(m) if m.which == which))
                .is_none()
            {
                let at = menu_now(st, which);
                st.open(Route::Menu(Menu {
                    which,
                    at,
                    context: None,
                }));
            }
        }
        Message::MenuAway => {
            st.shut(|r| matches!(r, Route::Menu(_)));
        }
        Message::Placed(err, places) => {
            placed(st, places);
            if let Some(e) = err {
                st.problem = Some(e);
            }
        }
        Message::Drives => {
            return Act::Run(Task::perform(places::load(), |p| Message::Placed(None, p)));
        }
        Message::Place(p) => return to_place(st, p),
        Message::Mounted(r) => match r {
            Ok(dir) => {
                return Act::Run(go(st, dir)).and(Act::Run(Task::perform(places::load(), |p| {
                    Message::Placed(None, p)
                })));
            }
            Err(e) => st.problem = Some(e),
        },
        Message::Ejected(r) => {
            match r {
                Ok(name) => st.notice = Some(format!("{name} can be unplugged")),
                Err(e) => st.problem = Some(e),
            }
            return Act::Run(Task::perform(places::load(), |p| Message::Placed(None, p)));
        }
        Message::ContextOn(target, x, y) => {
            st.look_away();
            // A right-click on a row selects it (Finder, Files), unless it is among those
            // picked already (the menu is then for all of them).
            if let Target::Item(p) = &target
                && !st.picked.contains(p)
            {
                st.selected = st.items.iter().position(|it| it.path == *p);
                // What is chosen becomes just it (a file), as a plain click would.
                if st.req.as_ref().is_some_and(|r| r.multiple) {
                    st.picked.clear();
                    if st.items.iter().any(|it| it.path == *p && !it.dir) {
                        st.picked.push(p.clone());
                    }
                    st.anchor = Some(p.clone());
                }
            }
            st.open(Route::Menu(Menu {
                which: Which::Context,
                at: 0,
                context: Some(Context { target, x, y }),
            }));
        }
        Message::ContextPick(t, d) => return act_on(st, t, d),
        Message::RenameText(t) => {
            if let Some(Route::Rename(_, name)) =
                st.nav.find_mut(|r| matches!(r, Route::Rename(..)))
            {
                *name = t;
                st.problem = None;
            }
        }
        Message::Renamed(r) => match r {
            Ok(p) => {
                st.shut(|r| matches!(r, Route::Rename(..)));
                st.select = Some(p);
                return Act::Run(refresh(st));
            }
            Err(e) => st.problem = Some(e),
        },
        Message::Trashed(r) => match r {
            Ok(t) => {
                let said = match t.as_slice() {
                    [one] => format!(
                        "“{}” moved to the Trash",
                        one.from
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                    ),
                    many => format!("{} items moved to the Trash", many.len()),
                };
                st.notice = Some(said.clone());
                st.trash_notice = Some(said);
                st.picked.clear();
                return Act::Run(refresh(st))
                    .and(Act::Undoable(crate::panels::action::Undo::Trash(t)));
            }
            Err(e) => st.problem = Some(e),
        },
        // The shell's one undo: the last batch thrown away put back where it was (the folder
        // watch shows them back).
        Message::Undo => {
            st.notice = None;
            st.trash_notice = None;
            return Act::Undo;
        }
        Message::EditPath => {
            // The folder's path, `~/…/` as people write it, ready to be typed over; what the
            // list shows stays until something is typed.
            if !st.editing_path() {
                st.look_away();
                st.open(Route::Path);
                let p = pretty(&st.dir);
                st.query = if p.ends_with('/') { p } else { format!("{p}/") };
            }
        }
        Message::MenuPick(i) => {
            if let Some(Route::Menu(m)) = st.shut(|r| matches!(r, Route::Menu(_))) {
                return pick_in_menu(st, m, i);
            }
        }
        Message::Check(i) => {
            if let Some(a) = st.answers.get_mut(i) {
                *a = if a == "true" { "false" } else { "true" }.into();
            }
        }
        Message::SortBy(by) => {
            st.sort = if st.sort.by == by {
                Sort {
                    by,
                    desc: !st.sort.desc,
                }
            } else {
                // Each column starts the useful way: names A to Z, biggest and newest first.
                Sort {
                    by,
                    desc: by != By::Name,
                }
            };
            let key = st.dir.to_string_lossy().into_owned();
            let value = st.sort.key();
            crate::state::update(|s| {
                s.files.sort.insert(key, value);
            });
            let keep = st
                .selected
                .and_then(|i| st.items.get(i))
                .map(|i| i.path.clone());
            sort(&mut st.listing, st.sort);
            let mut v = std::mem::take(&mut st.items);
            sort(&mut v, st.sort);
            set_items(st, v);
            st.selected = keep.and_then(|p| st.items.iter().position(|i| i.path == p));
            st.pos = 0.0;
        }
        Message::Recent => {
            // A new list, numbered as every other: an older folder read landing later is not
            // applied over it.
            st.reading += 1;
            let token = st.reading;
            return Act::Run(reading(
                "Reading the files used lately",
                recent,
                move |items| Message::RecentRead(token, items),
            ));
        }
        Message::Query(q) => {
            // A pasted `file://` URI or quoted path is the path it names, shown as that.
            let q = plain_path(&q).unwrap_or(q);
            new_list(st);
            // Typing: Space types again.
            st.list_keys = false;
            st.query = q.clone();
            let t = q.trim();
            if t.is_empty() {
                set_items(st, st.listing.clone());
                st.mode = Mode::Folder;
            } else if st.editing_path()
                || t.starts_with('/')
                || t.starts_with('~')
                || t.contains('/')
            {
                // Typed in the search: it is a path, and the path bar takes it. A name with a
                // `/` in it ("pick/", "Documents/No") is in the folder shown (`typed_path`), as a
                // shell and GTK's location field take it: it was searched for as words and
                // found nothing (rig, 2026-12-17).
                if !st.editing_path() {
                    st.open(Route::Path);
                }
                let full = typed_path(&st.dir, t);
                let t = full.as_str();
                // A path, typed or pasted: its folder's entries that start like it, read off
                // the UI thread. Until they are in, those shown that still match stay (so Tab
                // never completes from entries that no longer fit).
                let (dir, prefix) = split_typed(t);
                let low = prefix.to_lowercase();
                let hidden = st.hidden;
                let kept: Vec<Item> = st
                    .items
                    .iter()
                    .filter(|it| {
                        it.path.parent() == Some(dir.as_path()) && completes(&it.name, &low, hidden)
                    })
                    .cloned()
                    .collect();
                set_items(st, kept);
                st.mode = Mode::Path;
                let (q2, asked) = (t.to_string(), t.to_string());
                return Act::Run(Task::perform(
                    async move {
                        super::super::blocking("Completing the typed path", move || {
                            completions(&q2, hidden)
                        })
                        .await
                        .unwrap_or_else(|why| (Err(why), Probe::default()))
                    },
                    move |done| Message::Completed(asked.clone(), done),
                ));
            } else {
                // Found at once, in memory: here, then used lately, then home.
                find(st);
            }
        }
        Message::Pools(home, recent) => {
            st.home = home;
            match recent {
                Ok(v) => st.recent_pool = v,
                Err(why) => log::error!("file picker: the files used lately: {why}"),
            }
            frequent_in(st);
            // Typed before they came: found again (this folder's matches stay where they are).
            if st.mode == Mode::Search {
                find(st);
            }
        }
        Message::NewFolder => {
            // At the top of the list, in view; its field takes the keyboard as it appears.
            st.open(Route::NewFolder(String::new()));
            st.problem = None;
            st.pos = 0.0;
            return Act::None;
        }
        Message::FolderName(n) => {
            if let Some(Route::NewFolder(name)) =
                st.nav.find_mut(|r| matches!(r, Route::NewFolder(_)))
            {
                *name = n;
            }
            st.problem = None;
        }
        Message::CreateFolder => return create_folder(st),
        Message::Name(n) => {
            // Typing the name: the keyboard is the name's, not the list's.
            st.list_keys = false;
            st.name = n;
            st.shut(|r| matches!(r, Route::Replace(_)));
            st.problem = None;
        }
        Message::Filter(i) => {
            // Saving: the name's extension follows the type (macOS's format menu).
            if st.req.as_ref().is_some_and(|r| r.save)
                && let Some(f) = st.req.as_ref().and_then(|r| r.filters.get(i))
                && let Some(n) = retype(st.name.trim(), f)
            {
                st.name = n;
                st.shut(|r| matches!(r, Route::Replace(_)));
            }
            st.filter = i;
            refresh_visible(st);
            new_list(st);
        }
        Message::Scroll(px) => {
            // By the pixel (a wheel's notches arrive already smoothed into small steps).
            st.pos = (st.pos - px).clamp(0.0, max_pos(st));
        }
        // A click elsewhere while renaming keeps the name typed (Finder, Files).
        Message::Click(path, mods) if st.renaming().is_some_and(|(p, _)| *p != path) => {
            let kept = rename(st);
            st.shut(|r| matches!(r, Route::Rename(..)));
            return kept.and(update_inner(st, Message::Click(path, mods)));
        }
        Message::Click(path, mods) => {
            // By the file, not its row: the list can change under the pointer (the folder is
            // followed on disk), and a second click on another file at the same row opened it.
            let Some(i) = st.items.iter().position(|it| it.path == path) else {
                return Act::None;
            };
            let double = st
                .click
                .as_ref()
                .is_some_and(|(p, at)| *p == path && at.elapsed().as_millis() < 450);
            st.click = Some((path, Instant::now()));
            st.selected = Some(i);
            st.list_keys = true;
            let it = st.items[i].clone();
            let multiple = st.req.as_ref().is_some_and(|r| r.multiple);
            if multiple {
                pick(st, &it, mods);
            }
            if st.req.as_ref().is_some_and(|r| r.save) && !it.dir {
                st.name = it.name.clone();
            }
            if double {
                return open(st, i);
            }
        }
        Message::Accept => return accept(st),
        Message::Cancel => {
            closed(st);
            return Act::Close;
        }
    }
    Act::None
}

/// A folder just made is selected once the folder is read again.
fn select_made(st: &mut State) {
    if let Some(p) = st.select.take() {
        st.selected = st.items.iter().position(|i| i.path == p);
        // The keys carry on from it (Space looks at it).
        st.list_keys = st.selected.is_some();
        if let Some(at) = st
            .selected
            .and_then(|i| shown(st).iter().position(|&j| j == i))
        {
            reveal(st, at);
        }
    }
}

/// Makes the new folder named, off the UI thread; a name that cannot be one, or a folder that
/// cannot be made, is said in the foot and stays to be fixed.
fn create_folder(st: &mut State) -> Act {
    let Some(n) = st.new_folder().map(|n| n.trim().to_string()) else {
        return Act::None;
    };
    if n.is_empty() {
        return Act::None;
    }
    let bad = if n.contains('/') {
        Some("a name can’t contain “/”")
    } else if n == "." || n == ".." {
        Some("that name is taken by the system")
    } else {
        None
    };
    if let Some(why) = bad {
        st.problem = Some(format!("“{n}” can’t be made: {why}"));
        return Act::None;
    }
    st.shut(|r| matches!(r, Route::NewFolder(_)));
    let p = st.dir.join(&n);
    Act::Run(Task::perform(
        async move {
            let made = p.clone();
            let r = tokio::task::spawn_blocking(move || std::fs::create_dir(&made))
                .await
                .map_err(|e| std::io::Error::other(e.to_string()))
                .and_then(|r| r);
            r.map(|()| p).map_err(|e| (n, cannot(&e)))
        },
        |r| match r {
            Ok(p) => Message::FolderMade(p),
            Err((n, why)) => Message::FolderFailed(n, why),
        },
    ))
}

/// The row a foot menu opens on: what is chosen now.
fn menu_now(st: &State, which: Which) -> usize {
    match which {
        Which::Type => st.filter,
        Which::Choice(c) => st
            .req
            .as_ref()
            .and_then(|r| r.choices.get(c))
            .zip(st.answers.get(c))
            .and_then(|(ch, a)| ch.options.iter().position(|(id, _)| id == a))
            .unwrap_or(0),
        Which::Context => 0,
    }
}

/// How many rows a menu has.
pub(super) fn menu_len(st: &State, m: &Menu) -> usize {
    let Some(r) = &st.req else {
        return 0;
    };
    match m.which {
        Which::Type => filter_names(r).len(),
        Which::Choice(c) => r.choices.get(c).map_or(0, |ch| ch.options.len()),
        Which::Context => m
            .context
            .as_ref()
            .map_or(0, |c| actions(st, &c.target).len()),
    }
}

/// Row `i` of a foot menu chosen.
fn pick_in_menu(st: &mut State, m: Menu, i: usize) -> Act {
    match m.which {
        Which::Type => update_inner(st, Message::Filter(i)),
        Which::Choice(c) => {
            let id = st
                .req
                .as_ref()
                .and_then(|r| r.choices.get(c))
                .and_then(|ch| ch.options.get(i))
                .map(|(id, _)| id.clone());
            if let (Some(id), Some(a)) = (id, st.answers.get_mut(c)) {
                *a = id;
            }
            Act::None
        }
        Which::Context => {
            let Some(c) = m.context else {
                return Act::None;
            };
            match actions(st, &c.target).get(i) {
                Some(&d) => act_on(st, c.target, d),
                None => Act::None,
            }
        }
    }
}

/// What a right-click on `t` offers, in order (Finder's and Files' menus, cut to what a file
/// dialog needs).
pub(super) fn actions(st: &State, t: &Target) -> Vec<Do> {
    match t {
        Target::Item(p) => {
            let dir = st.items.iter().any(|it| it.path == *p && it.dir);
            // Move to Trash last, away from the frequent ones (DESIGN-SYSTEM §12 #6).
            let mut v = vec![Do::Open, Do::Rename, Do::CopyPath];
            if dir && places::of(&st.places, p).is_none() {
                v.push(Do::Pin);
            }
            v.push(Do::Trash);
            v
        }
        Target::Place(pl) => match (&pl.kind, &pl.path) {
            (places::Kind::Drive { .. }, None) => vec![Do::Mount],
            (places::Kind::Drive { .. }, Some(_)) => vec![Do::Open, Do::Eject, Do::CopyPath],
            (places::Kind::Pinned, _) => vec![Do::Open, Do::Unpin, Do::CopyPath],
            (places::Kind::Fixed, _) => vec![Do::Open, Do::CopyPath],
            (places::Kind::Frequent, Some(_)) => vec![Do::Open, Do::Pin, Do::CopyPath],
            (places::Kind::Frequent, None) => Vec::new(),
        },
        // The folder shown: pinned to the sidebar unless it is there already.
        Target::Folder(dir) => {
            let mut v = Vec::new();
            if places::of(&st.places, dir).is_none() {
                v.push(Do::Pin);
            }
            v.push(Do::CopyPath);
            v
        }
    }
}

/// The files a menu's action is for: all those picked when it was opened on one of them,
/// else the one it was opened on.
fn chosen_for(st: &State, p: &Path) -> Vec<PathBuf> {
    if st.picked.len() > 1 && st.picked.iter().any(|q| q == p) {
        st.picked.clone()
    } else {
        vec![p.to_path_buf()]
    }
}

/// A right-click menu's action `d` on `t`.
fn act_on(st: &mut State, t: Target, d: Do) -> Act {
    let path = match &t {
        Target::Item(p) => Some(p.clone()),
        Target::Place(pl) => pl.path.clone(),
        Target::Folder(p) => Some(p.clone()),
    };
    match (d, t) {
        (Do::Open, Target::Item(p)) => match st.items.iter().position(|it| it.path == p) {
            Some(i) => open(st, i),
            None => Act::None,
        },
        (Do::Open | Do::Mount, Target::Place(pl)) => to_place(st, pl),
        (Do::Rename, Target::Item(p)) => {
            let name = p
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            st.open(Route::Rename(p, name));
            st.problem = None;
            Act::None
        }
        (Do::Trash, Target::Item(p)) => trash(st, chosen_for(st, &p)),
        (Do::CopyPath, _) => {
            if let Some(p) = path {
                let text = p.to_string_lossy().into_owned();
                drop(crate::services::clipboard::copy(
                    crate::services::clipboard::TEXT_TYPES,
                    text.into_bytes(),
                ));
                st.notice = Some(format!("Copied the path of “{}”", folder_name(&p)));
            }
            Act::None
        }
        (Do::Pin, Target::Item(p) | Target::Folder(p)) => pin_dir(st, p),
        (Do::Unpin, Target::Place(pl)) => {
            let Some(dir) = pl.path else {
                return Act::None;
            };
            Act::Run(Task::perform(
                async move {
                    let r = tokio::task::spawn_blocking(move || places::unpin(&dir))
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()));
                    let err = r
                        .err()
                        .map(|e| format!("Couldn’t take it out of the sidebar: {e}"));
                    (err, places::load().await)
                },
                |(err, p)| Message::Placed(err, p),
            ))
        }
        (Do::Eject, Target::Place(pl)) => {
            let places::Kind::Drive { device, drive, .. } = pl.kind else {
                return Act::None;
            };
            // Out of the drive first (nothing of it shown while it goes).
            let mut first = Act::None;
            if pl.path.as_ref().is_some_and(|m| st.dir.starts_with(m)) {
                first = Act::Run(go(st, home()));
            }
            let name = pl.name;
            first.and(Act::Run(Task::perform(
                async move {
                    crate::services::disks::eject(device, drive)
                        .await
                        .map(|()| name)
                },
                Message::Ejected,
            )))
        }
        _ => Act::None,
    }
}

/// A place clicked: its folder; a drive not mounted, mounted first (udisks; its folder is
/// gone into once it is there).
fn to_place(st: &mut State, pl: Place) -> Act {
    match (pl.path, pl.kind) {
        (Some(p), _) => Act::Run(go(st, p)),
        (None, places::Kind::Drive { device, .. }) => {
            st.notice = Some(format!("Opening {}…", pl.name));
            Act::Run(Task::perform(
                async move {
                    crate::services::disks::mount(device)
                        .await
                        .map(PathBuf::from)
                },
                Message::Mounted,
            ))
        }
        (None, _) => Act::None,
    }
}

/// The places as read, and why some could not be: a read that panicked has none, and keeps
/// those shown before (its reason said under them).
fn placed(st: &mut State, sb: places::Sidebar) {
    if !sb.places.is_empty() {
        st.places = sb.places;
    }
    st.places_why = sb.why;
    frequent_in(st);
}

/// The folders used most, a group after the first (`places::frequent`), made again from the
/// files used lately whenever they or the places are read.
fn frequent_in(st: &mut State) {
    st.places
        .retain(|g| !g.iter().any(|p| p.kind == places::Kind::Frequent));
    let f = places::frequent(&st.places, &st.recent_pool);
    if !f.is_empty() {
        let at = st.places.len().min(1);
        st.places.insert(at, f);
    }
}

/// `dir` pinned to the sidebar (GTK's bookmarks, shared with GTK's dialogs, Thunar and Files),
/// then the places read again.
fn pin_dir(st: &mut State, dir: PathBuf) -> Act {
    if places::of(&st.places, &dir).is_some() {
        st.notice = Some(format!("{} is already in the sidebar", folder_name(&dir)));
        return Act::None;
    }
    Act::Run(Task::perform(
        async move {
            let r = tokio::task::spawn_blocking(move || places::pin(&dir))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            let err = r
                .err()
                .map(|e| format!("Couldn’t add it to the sidebar: {e}"));
            (err, places::load().await)
        },
        |(err, p)| Message::Placed(err, p),
    ))
}

/// `paths` thrown away into the desktop's trash (Undo puts them back), off the UI thread.
fn trash(st: &mut State, paths: Vec<PathBuf>) -> Act {
    st.problem = None;
    st.look_away();
    Act::Run(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let mut done = Vec::new();
                for p in &paths {
                    match crate::services::trash::put(p) {
                        Ok(t) => done.push(t),
                        Err(e) => {
                            // What was thrown away before is put back now, so nothing is half
                            // done; one that can't be is named (it stayed in the Trash unsaid).
                            let stuck: Vec<String> = done
                                .iter()
                                .rev()
                                .filter_map(|t| {
                                    crate::services::trash::restore(t).err().map(|e| {
                                        log::error!(
                                            "{} not put back from the Trash: {e}",
                                            t.from.display()
                                        );
                                        format!("“{}”", folder_name(&t.from))
                                    })
                                })
                                .collect();
                            let mut why = format!(
                                "“{}” can’t be moved to the Trash: {}",
                                folder_name(p),
                                cannot(&e)
                            );
                            if !stuck.is_empty() {
                                why.push_str(&format!(
                                    ", and {} {} still in the Trash",
                                    stuck.join(", "),
                                    if stuck.len() == 1 { "is" } else { "are" }
                                ));
                            }
                            return Err(why);
                        }
                    }
                }
                Ok(done)
            })
            .await
            .unwrap_or_else(|e| Err(format!("Moving to the Trash failed inside kestrel ({e})")))
        },
        Message::Trashed,
    ))
}

/// The name typed for a renamed item made so, off the UI thread: never over something there.
fn rename(st: &mut State) -> Act {
    let Some((from, name)) = st.renaming().map(|(p, n)| (p.to_path_buf(), n.to_string())) else {
        return Act::None;
    };
    let name = name.trim().to_string();
    let same = from
        .file_name()
        .is_some_and(|n| n.to_string_lossy() == name);
    if name.is_empty() || same {
        st.shut(|r| matches!(r, Route::Rename(..)));
        return Act::None;
    }
    if name.contains('/') || name == "." || name == ".." {
        st.problem = Some(format!("“{name}” can’t be a name: no “/”, “.” or “..”"));
        return Act::None;
    }
    let to = from.with_file_name(&name);
    Act::Run(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                // Not over what is there (rename(2) would replace a file silently). A name
                // that only changes case on the same file is allowed.
                let clash = std::fs::symlink_metadata(&to).is_ok()
                    && !to
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&from.to_string_lossy());
                if clash {
                    return Err(format!("“{name}” already exists here"));
                }
                std::fs::rename(&from, &to)
                    .map(|()| to)
                    .map_err(|e| format!("Couldn’t rename it: {}", cannot(&e)))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::Renamed,
    ))
}

/// The list scrolled so its row `p` (of those shown) is in view, whole; a group's first row
/// with its heading.
fn reveal(st: &mut State, p: usize) {
    let mut y = line_y(st, p);
    let first_of_group = lines(st)
        .windows(2)
        .any(|w| matches!(w, [Line::Head(..), Line::Row(q)] if *q == p));
    if first_of_group {
        y -= HEAD_H;
    }
    let end = line_y(st, p) + ROW_H;
    if y < st.pos {
        st.pos = y;
    } else if end > st.pos + LIST_H {
        st.pos = end - LIST_H;
    }
    st.pos = st.pos.clamp(0.0, max_pos(st));
}

/// A click when several files may be chosen, as GTK's and macOS's pickers do: alone it picks
/// just that file; with Ctrl it is added or taken away; with Shift every file from the last
/// click to it (in the order shown) is picked.
fn pick(st: &mut State, it: &Item, m: kestrel_runtime::keyboard::Modifiers) {
    // What can be chosen: folders when the app asks for folders, else files (the other kind is
    // gone into, not chosen). Folders were never picked, so several folders came back as one.
    let choosable = |x: &Item| x.dir == st.req.as_ref().is_some_and(|r| r.directory);
    if m.shift()
        && let Some(from) = st.anchor.clone()
    {
        let list: Vec<&Item> = shown(st)
            .into_iter()
            .filter_map(|i| st.items.get(i))
            .collect();
        let a = list.iter().position(|x| x.path == from);
        let b = list.iter().position(|x| x.path == it.path);
        if let (Some(a), Some(b)) = (a, b) {
            let (lo, hi) = (a.min(b), a.max(b));
            st.picked = list[lo..=hi]
                .iter()
                .filter(|x| choosable(x))
                .map(|x| x.path.clone())
                .collect();
            return;
        }
    }
    st.anchor = Some(it.path.clone());
    if m.control() {
        if let Some(at) = st.picked.iter().position(|p| *p == it.path) {
            st.picked.remove(at);
        } else if choosable(it) {
            st.picked.push(it.path.clone());
        }
        return;
    }
    st.picked.clear();
    if choosable(it) {
        st.picked.push(it.path.clone());
    }
}

/// What Tab makes of the typed path, in the form it was typed (`~/Dow` → `~/Downloads/`, not
/// /home/…): as far as every entry shown agrees, any case (the completions are matched so),
/// never shorter than what is typed ("~/d" with Documents and desktop keeps its "d"); a folder
/// that is the only one gets its `/`. None: nothing to add. Tab takes it; the path line shows
/// what it would add, faint after the caret (`view`).
pub(super) fn completion(st: &State) -> Option<String> {
    let typed = st.query.trim().to_string();
    if typed == "~" {
        // A bare `~`: into home.
        return Some(format!("{typed}/"));
    }
    let cut = typed.rfind('/').map_or(0, |i| i + 1);
    let (stem, prefix) = (typed[..cut].to_string(), &typed[cut..]);
    let names: Vec<&Item> = st.items.iter().collect();
    let first = names.first()?;
    let lower = |s: &str| s.to_lowercase();
    let mut common = first.name.clone();
    for it in &names[1..] {
        while !lower(&it.name).starts_with(&lower(&common)) {
            common.pop();
        }
    }
    if common.chars().count() < prefix.chars().count() {
        return None;
    }
    let mut q = format!("{stem}{common}");
    if names.len() == 1 && first.dir {
        q.push('/');
    }
    (q != typed).then_some(q)
}

/// Opens item `i`: into a folder, or chooses the file.
pub(super) fn open(st: &mut State, i: usize) -> Act {
    let Some(it) = st.items.get(i).cloned() else {
        return Act::None;
    };
    let directory = st.req.as_ref().is_some_and(|r| r.directory);
    if it.dir {
        return Act::Run(go(st, it.path));
    }
    if directory {
        return Act::None;
    }
    if st.req.as_ref().is_some_and(|r| r.save) {
        st.name = it.name;
        return accept(st);
    }
    let mut paths = st.picked.clone();
    if !paths.contains(&it.path) {
        paths.push(it.path);
    }
    finish(st, paths)
}

/// What is at a path: there or not, a folder, its folder there (`accept`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct At {
    pub exists: bool,
    pub dir: bool,
    pub parent_dir: bool,
}

/// What the folder's own read says is at `p`, when `p` is in the folder shown and its read is
/// of it; never for a hidden name while hidden files are not listed (it may be there).
fn at_listed(st: &State, p: &Path) -> Option<At> {
    if st.unreadable.is_some() || st.listing_of != st.dir || p.parent() != Some(st.dir.as_path()) {
        return None;
    }
    let name = p.file_name()?.to_string_lossy();
    if !st.hidden && name.starts_with('.') {
        return None;
    }
    let it = st.listing.iter().find(|i| i.name == name);
    Some(At {
        exists: it.is_some(),
        dir: it.is_some_and(|i| i.dir),
        parent_dir: true,
    })
}

/// What the typed path's read found at `p` (`folder::completions`' probe), if it is of `p`.
fn at_typed(st: &State, p: &Path) -> Option<At> {
    let (full, probe, _) = st.typed.as_ref()?;
    (expand(full) == p).then_some(At {
        exists: probe.exists,
        dir: probe.dir,
        parent_dir: probe.parent_dir,
    })
}

/// What the confirm button acts on as a path: the path typed, or (saving) where the name
/// typed saves.
fn candidate(st: &State, r: &Request) -> Option<PathBuf> {
    if st.mode == Mode::Path {
        Some(expand(&typed_path(&st.dir, st.query.trim())))
    } else if r.save {
        target(st)
    } else {
        None
    }
}

/// `path` looked at off the UI thread, then `Message::Checked`: a stat on a dead network mount
/// held the shell (every panel, the bar) for as long as it hung.
fn check(path: PathBuf) -> Act {
    Act::Run(Task::perform(
        async move {
            let p = path.clone();
            let at = super::super::blocking("Looking at the path chosen", move || At {
                exists: std::fs::symlink_metadata(&p).is_ok(),
                dir: p.is_dir(),
                parent_dir: p.parent().is_some_and(Path::is_dir),
            })
            .await
            .unwrap_or_default();
            (path, at)
        },
        |(path, at)| Message::Checked(path, at),
    ))
}

/// The confirm button: the typed name (saving), the chosen files, or this folder. What is at a
/// path is taken from what was read (the folder's list, the typed path's probe), else looked
/// at off the UI thread (`check`) and decided when it is in.
pub(super) fn accept(st: &mut State) -> Act {
    let Some(r) = st.req.clone() else {
        return Act::None;
    };
    if let Some(path) = candidate(st, &r) {
        return match at_listed(st, &path).or_else(|| at_typed(st, &path)) {
            Some(at) => decide(st, &r, path, at),
            None => check(path),
        };
    }
    chosen(st, &r)
}

/// A path's look came in: decided if it is still the one the button acts on.
pub(super) fn checked(st: &mut State, path: PathBuf, at: At) -> Act {
    let Some(r) = st.req.clone() else {
        return Act::None;
    };
    if candidate(st, &r).as_ref() != Some(&path) {
        return Act::None;
    }
    decide(st, &r, path, at)
}

/// The button pressed for `path`, with `at` what is there.
fn decide(st: &mut State, r: &Request, path: PathBuf, at: At) -> Act {
    // A typed or pasted path: a folder opens; a file is chosen (or saved to).
    if st.mode == Mode::Path {
        if at.dir {
            return Act::Run(go(st, path));
        }
        if !r.save && !r.directory && at.exists {
            return finish(st, vec![path]);
        }
        if r.save
            && at.parent_dir
            && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
        {
            // Into its folder, the name there; whether it is there already is looked at anew.
            let (dir, name) = (dir.to_path_buf(), name.to_string_lossy().into_owned());
            let read = go(st, dir);
            st.name = name;
            let again = target(st).map_or(Act::None, check);
            return Act::Run(read).and(again);
        }
        return Act::None;
    }
    // Saving.
    if at.dir {
        // A folder's name (or path) typed: into it, as GTK's name field does; the name to save
        // under is the app's again (the folder's name was only a way there).
        st.name = r.name.clone();
        return Act::Run(go(st, path));
    }
    if !at.parent_dir {
        st.problem = Some(format!(
            "There is no folder {}",
            pretty(path.parent().unwrap_or(&path))
        ));
        return Act::None;
    }
    // Saving over a file asks once: the foot says so, the button says Replace, the next press
    // does it.
    if at.exists && st.replace() != Some(path.as_path()) {
        st.open(Route::Replace(path));
        return Act::None;
    }
    finish(st, vec![path])
}

/// The button with nothing typed to act on: the folder (choosing one), those picked, the
/// selection, or a search's best.
fn chosen(st: &mut State, r: &Request) -> Act {
    if r.directory {
        // Several folders asked for and picked: all of them.
        if r.multiple && !st.picked.is_empty() {
            let p = st.picked.clone();
            return finish(st, p);
        }
        let p = st
            .selected
            .and_then(|i| st.items.get(i))
            .filter(|it| it.dir)
            .map_or_else(|| st.dir.clone(), |it| it.path.clone());
        return finish(st, vec![p]);
    }
    if !st.picked.is_empty() {
        let p = st.picked.clone();
        return finish(st, p);
    }
    match st.selected {
        Some(i) => open(st, i),
        None => {
            // Enter in the search: the first match.
            match shown(st).first().copied() {
                Some(i) => open(st, i),
                None => Act::None,
            }
        }
    }
}

/// The folder shown's menu (`Target::Folder`), under the path bar: the folder being listed,
/// a search's, or a typed path's nearest one that is there. Recent files have none.
fn folder_menu(st: &mut State) -> Act {
    let dir = match st.mode {
        Mode::Recent => return Act::None,
        Mode::Path => match st
            .typed
            .as_ref()
            .and_then(|(_, probe, _)| probe.nearest.clone())
        {
            Some(d) => d,
            None => st.dir.clone(),
        },
        Mode::Folder | Mode::Search => st.dir.clone(),
    };
    update(st, Message::ContextOn(Target::Folder(dir), PATH_X, 0.0))
}

/// Key `k` with modifiers `mods` held (`kestrel_runtime::modifiers`, read as it came: Alt
/// with the arrows goes back, forward and up; Shift with them picks a run, Ctrl moves without
/// choosing).
pub fn key(
    st: &mut State,
    k: crate::panels::Key,
    mods: kestrel_runtime::keyboard::Modifiers,
) -> Act {
    let a = key_inner(st, k, mods);
    // What the keys moved to: its thumbnails near view, its preview beside the list.
    a.and(Act::Run(pictures(st))).and(follow(st))
}

fn key_inner(
    st: &mut State,
    k: crate::panels::Key,
    mods: kestrel_runtime::keyboard::Modifiers,
) -> Act {
    use crate::panels::Key;
    // A foot menu open has the keys: up and down its rows, Enter (or Space) chooses.
    if let Some(m) = st.menu() {
        let (n, now) = (menu_len(st, m), m.at);
        let at = match k {
            Key::Down | Key::Tab => (now + 1).min(n.saturating_sub(1)),
            Key::Up | Key::BackTab => now.saturating_sub(1),
            Key::Home | Key::PageUp => 0,
            Key::End | Key::PageDown => n.saturating_sub(1),
            Key::Enter | Key::Space => return update(st, Message::MenuPick(now)),
            _ => return Act::None,
        };
        if let Some(Route::Menu(m)) = st.nav.find_mut(|r| matches!(r, Route::Menu(_))) {
            m.at = at;
        }
        return Act::None;
    }
    // Back, forward and up, as in every file manager.
    if mods.alt() {
        let m = match k {
            Key::Left => Some(Message::Back),
            Key::Right => Some(Message::Forward),
            Key::Up => Some(Message::Up),
            _ => None,
        };
        return m.map_or(Act::None, |m| update(st, m));
    }
    let list = shown(st);
    let n = list.len();
    let pos = st.selected.and_then(|i| list.iter().position(|&j| j == i));
    let per = 1;
    let page = ROWS - 1;
    let to = match k {
        Key::Down => Some(pos.map_or(0, |p| (p + per).min(n.saturating_sub(1)))),
        Key::Up => Some(pos.map_or(0, |p| p.saturating_sub(per))),
        Key::PageDown => Some(pos.map_or(0, |p| (p + page).min(n.saturating_sub(1)))),
        Key::PageUp => Some(pos.map_or(0, |p| p.saturating_sub(page))),
        Key::Home if st.query.is_empty() => Some(0),
        Key::End if st.query.is_empty() => Some(n.saturating_sub(1)),
        // Enter is handled here only (the text fields do not also submit, which made one
        // press act twice: into a folder, then on its first file).
        Key::Enter if st.renaming().is_some() => return rename(st),
        // The Menu key, Shift+F10, Ctrl+K: the selection's menu, under its row, while the list
        // has the keyboard; else the folder shown's, under the path bar (a typed path's
        // nearest folder too); nothing while a name is being typed or a question asks.
        Key::Actions if keyboard_on_list(st) => {
            if let Some((p, i)) = pos.zip(st.selected)
                && let Some(it) = st.items.get(i)
            {
                let target = Target::Item(it.path.clone());
                let y = (row_y(st, p) + ROW_H).min(BODY_H);
                return update(st, Message::ContextOn(target, CONTEXT_X, y));
            }
            return folder_menu(st);
        }
        Key::Actions if !held(st) || (st.mode == Mode::Path && st.renaming().is_none()) => {
            return folder_menu(st);
        }
        // F2: rename the selection in its row.
        Key::Rename if keyboard_on_list(st) => {
            if let Some(p) = st
                .selected
                .and_then(|i| st.items.get(i))
                .map(|it| it.path.clone())
            {
                return act_on(st, Target::Item(p), Do::Rename);
            }
            return Act::None;
        }
        Key::Ctrl('l') => return update(st, Message::EditPath),
        // The app's file types, from the keys (they were the mouse's only).
        Key::Ctrl('t')
            if !held(st)
                && st
                    .req
                    .as_ref()
                    .is_some_and(|r| !r.directory && filter_names(r).len() > 1) =>
        {
            return update(st, Message::Menu(Which::Type));
        }
        // A new folder where saving or choosing one (where a folder is something to make).
        Key::Ctrl('n') if !held(st) && st.req.as_ref().is_some_and(|r| r.save || r.directory) => {
            return update(st, Message::NewFolder);
        }
        Key::Ctrl('h') => return update(st, Message::Hidden),
        // Ctrl+D, a row's destructive chord everywhere in the shell: the selection (or all
        // picked) to the Trash, only while the list has the keyboard; Delete stays with the
        // search.
        Key::Ctrl('d') if keyboard_on_list(st) => return update(st, Message::TrashSelected),
        // Ctrl+Z: the last thing done put back (the foot's Undo), not while a name is typed.
        Key::Ctrl('z') if !held(st) => return update(st, Message::Undo),
        Key::Ctrl('a') if !held(st) => {
            // Several may be chosen: every one of the kind asked for shown (folders when
            // folders are asked for, else files: the other kind is gone into).
            if let Some(dirs) = st.req.as_ref().filter(|r| r.multiple).map(|r| r.directory) {
                st.picked = list
                    .iter()
                    .filter_map(|&i| st.items.get(i))
                    .filter(|it| it.dir == dirs)
                    .map(|it| it.path.clone())
                    .collect();
                st.list_keys = true;
            }
            return Act::None;
        }
        Key::Enter if st.new_folder().is_some() => return update(st, Message::CreateFolder),
        // The path bar opened but nothing typed: Enter leaves it as it was.
        Key::Enter if st.editing_path() && st.mode != Mode::Path => {
            st.shut(|r| *r == Route::Path);
            st.query.clear();
            return Act::None;
        }
        // Saving, the list has the keyboard on a folder: into it (the name stays).
        Key::Enter
            if st.list_keys
                && st.req.as_ref().is_some_and(|r| r.save)
                && st
                    .selected
                    .and_then(|i| st.items.get(i))
                    .is_some_and(|it| it.dir) =>
        {
            return st.selected.map_or(Act::None, |i| open(st, i));
        }
        Key::Enter => return accept(st),
        // Ctrl+Space: the lit row picked, or let go, where several may be chosen; nothing
        // moves (Ctrl with the arrows moves without choosing: GTK's and Windows' lists). The
        // seat's Ctrl, as a click reads it (a field gives Ctrl+Space over as Space).
        Key::Space
            if kestrel_runtime::modifiers().control()
                && st.req.as_ref().is_some_and(|r| r.multiple) =>
        {
            if let Some(it) = st.selected.and_then(|i| st.items.get(i)).cloned() {
                pick(st, &it, kestrel_runtime::modifiers());
            }
            return Act::None;
        }
        // Space reaches here when no field has the keyboard (the search gives it over itself
        // once the list has it: `view`).
        Key::Space => return update(st, Message::Look),
        Key::Left if st.query.is_empty() && !st.req.as_ref().is_some_and(|r| r.save) => {
            return update(st, Message::Up);
        }
        // Backspace with nothing typed: up a folder, as Finder's and Nautilus' lists take it.
        Key::Backspace if st.query.is_empty() && !held(st) => {
            return update(st, Message::Up);
        }
        // Tab completes a typed path as far as it is unambiguous.
        Key::Tab if st.mode == Mode::Path || st.editing_path() => {
            // The field takes the completed text with its caret at the end.
            if let Some(q) = completion(st) {
                return update(st, Message::Query(q));
            }
            None
        }
        Key::Right => {
            if let Some(i) = st.selected
                && st.items.get(i).is_some_and(|it| it.dir)
            {
                return open(st, i);
            }
            None
        }
        _ => None,
    };
    if let Some(p) = to
        && n > 0
    {
        st.selected = Some(list[p]);
        st.list_keys = true;
        reveal(st, p);
        // Several may be chosen: what the arrows move to is what is chosen (with Shift, the
        // run from where it started), as GTK and Finder do: the clicked file was sent, not
        // the one moved to. Ctrl moves without choosing.
        if st.req.as_ref().is_some_and(|r| r.multiple)
            && !mods.control()
            && let Some(it) = st.items.get(list[p]).cloned()
        {
            pick(st, &it, mods);
        }
        // Quick Look follows the selection.
        if st.look().is_some() {
            return look(st);
        }
    }
    Act::None
}
