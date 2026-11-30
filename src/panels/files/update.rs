//! What the picker does: messages, keys, opening and choosing, the answer to the app.

use super::*;

pub(super) fn finish(st: &mut State, paths: Vec<PathBuf>) -> Act {
    if let Some(r) = st.req.take() {
        // Next time it opens where this file was (a search or a typed path may have found it
        // far from the folder on screen).
        let dir = paths
            .first()
            .and_then(|p| {
                if p.is_dir() {
                    Some(p.as_path())
                } else {
                    p.parent()
                }
            })
            .unwrap_or(&st.dir)
            .to_string_lossy()
            .into_owned();
        crate::state::update(|s| s.files.last_folder = Some(dir));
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

/// Thumbnails for the pictures in view (and a page either side) not made yet, made off the
/// drawing thread: decoding them while drawing stalled every frame of a Pictures folder.
pub(super) fn pictures(st: &State) -> Task<Message> {
    // The size each is shown at: a grid's tile or a list's icon.
    let (w, h) = thumb_size(st);
    let list = shown(st);
    let want: Vec<PathBuf> = list
        .iter()
        .skip(st.top.saturating_sub(ROWS) * per_line(st))
        .take(ROWS * 3 * per_line(st))
        .filter_map(|&i| st.items.get(i))
        .filter(|it| matches!(kind_icon(it), Icon::Image) && it.size < 6_000_000)
        .filter(|it| ui::fitted_file_ready(&it.path, w, h).is_none())
        .map(|it| it.path.clone())
        .collect();
    if want.is_empty() {
        return Task::none();
    }
    Task::perform(
        async move {
            let _ = tokio::task::spawn_blocking(move || {
                for p in want {
                    let _ = ui::fitted_file(&p, w, h, 5.0);
                }
            })
            .await;
        },
        |()| Message::Pictures,
    )
}

pub fn update(st: &mut State, m: Message) -> Act {
    let pics = !matches!(m, Message::Pictures | Message::Mods(_));
    let mut act = update_inner(st, m);
    if pics {
        act = act.and(Act::Run(pictures(st)));
    }
    act
}

/// The size pictures are made at: a grid tile's, or a list row's icon.
pub(super) fn thumb_size(st: &State) -> (f32, f32) {
    if st.grid {
        (THUMB_W, THUMB_H)
    } else {
        (28.0, 28.0)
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
        st.look.close();
        return Act::None;
    };
    Act::Run(st.look.show(path, LOOK_W, LOOK_H, Message::Looked))
}

pub(super) fn update_inner(st: &mut State, m: Message) -> Act {
    match m {
        Message::Pictures => {}
        Message::Look => {
            if st.look.is_open() {
                st.look.close();
            } else {
                return look(st);
            }
        }
        Message::LookAway => st.look.close(),
        Message::Looked(p) => st.look.arrived(p),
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
            st.places = places;
            enter(st, dir);
            listed(st, items);
            if let Some((output, at)) = st.waiting.take() {
                return Act::Open {
                    kind: crate::panels::PanelKind::Files,
                    output,
                    at,
                };
            }
        }
        // A typed path's completions, for the whole path they were read for (a relative one
        // depends on the folder shown, not only on the words).
        Message::Completed(full, items) => {
            if st.mode == Mode::Path && typed_path(&st.dir, st.query.trim()) == full {
                st.items = items;
            }
        }
        Message::RecentRead(token, items) => {
            // Not when another folder was asked for since.
            if token == st.reading {
                st.items = items;
                st.mode = Mode::Recent;
                st.searching = false;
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
            st.new_folder = Some(name);
        }
        Message::Menu(which) => {
            st.menu = match st.menu {
                Some(m) if m.which == which => None,
                _ => Some(Menu {
                    which,
                    at: menu_now(st, which),
                }),
            };
        }
        Message::MenuAway => st.menu = None,
        Message::Pin => return pin_dir(st, st.dir.clone()),
        Message::Placed(err, places) => {
            if !places.is_empty() {
                st.places = places;
            }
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
            st.look.close();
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
            st.context = Some(Context { target, x, y });
            st.menu = Some(Menu {
                which: Which::Context,
                at: 0,
            });
        }
        Message::ContextPick(t, d) => return act_on(st, t, d),
        Message::RenameText(t) => {
            if let Some((_, name)) = st.renaming.as_mut() {
                *name = t;
                st.problem = None;
            }
        }
        Message::Renamed(r) => match r {
            Ok(p) => {
                st.renaming = None;
                st.select = Some(p);
                return Act::Run(refresh(st));
            }
            Err(e) => st.problem = Some(e),
        },
        Message::Trashed(r) => match r {
            Ok(t) => {
                st.notice = Some(match t.as_slice() {
                    [one] => format!(
                        "“{}” moved to the Trash",
                        one.from
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                    ),
                    many => format!("{} items moved to the Trash", many.len()),
                });
                st.undo = t;
                st.picked.clear();
                return Act::Run(refresh(st));
            }
            Err(e) => st.problem = Some(e),
        },
        Message::Grid => {
            st.grid = !st.grid;
            let on = st.grid;
            crate::state::update(|s| s.files.grid = on);
            // The selection stays in view, whatever the lines now are.
            st.pos = 0.0;
            st.top = 0;
            if let Some(at) = st
                .selected
                .and_then(|i| shown(st).iter().position(|&j| j == i))
            {
                reveal(st, at);
            }
        }
        Message::Undo => {
            let undo = std::mem::take(&mut st.undo);
            st.notice = None;
            return Act::Run(Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || {
                        let mut first = None;
                        for t in &undo {
                            crate::services::trash::restore(t).map_err(|e| {
                                format!(
                                    "“{}” can’t be put back: {}",
                                    t.from.file_name().map_or_else(String::new, |n| n
                                        .to_string_lossy()
                                        .into_owned()),
                                    cannot(&e)
                                )
                            })?;
                            first = first.or_else(|| Some(t.from.clone()));
                        }
                        Ok(first)
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                },
                Message::Undone,
            ));
        }
        Message::Undone(r) => match r {
            Ok(first) => {
                st.select = first;
                return Act::Run(refresh(st));
            }
            Err(e) => st.problem = Some(e),
        },
        Message::EditPath => {
            // The folder's path, `~/…/` as people write it, ready to be typed over; what the
            // list shows stays until something is typed.
            if !st.editing_path {
                st.editing_path = true;
                st.look.close();
                let p = pretty(&st.dir);
                st.query = if p.ends_with('/') { p } else { format!("{p}/") };
            }
        }
        Message::MenuPick(i) => {
            if let Some(m) = st.menu.take() {
                return pick_in_menu(st, m.which, i);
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
            sort(&mut st.items, st.sort);
            st.selected = keep.and_then(|p| st.items.iter().position(|i| i.path == p));
            st.top = 0;
            st.pos = 0.0;
        }
        Message::Recent => {
            // A new list, numbered as every other: an older folder read landing later is not
            // applied over it.
            st.reading += 1;
            let token = st.reading;
            return Act::Run(reading(recent, move |items| {
                Message::RecentRead(token, items)
            }));
        }
        Message::Query(q) => {
            // A pasted `file://` URI or quoted path is the path it names, shown as that.
            let q = plain_path(&q).unwrap_or(q);
            new_list(st);
            // Typing: Space types again.
            st.list_keys = false;
            st.query = q.clone();
            st.searching = false;
            let t = q.trim();
            if t.is_empty() {
                st.items = st.listing.clone();
                st.mode = Mode::Folder;
            } else if st.editing_path || t.starts_with('/') || t.starts_with('~') {
                // Typed in the search: it is a path, and the path bar takes it. In the path
                // bar, a name without `/` or `~` is in the folder shown (`typed_path`).
                st.editing_path = true;
                let full = typed_path(&st.dir, t);
                let t = full.as_str();
                // A path, typed or pasted: its folder's entries that start like it, read off
                // the UI thread. Until they are in, those shown that still match stay (so Tab
                // never completes from entries that no longer fit).
                let (dir, prefix) = split_typed(t);
                let low = prefix.to_lowercase();
                let hidden = st.hidden;
                st.items.retain(|it| {
                    it.path.parent() == Some(dir.as_path()) && completes(&it.name, &low, hidden)
                });
                st.mode = Mode::Path;
                let (q2, asked) = (t.to_string(), t.to_string());
                return Act::Run(reading(
                    move || completions(&q2, hidden),
                    move |items| Message::Completed(asked, items),
                ));
            } else {
                // Here first, at once; the folders below follow when the search finishes.
                let low = t.to_lowercase();
                st.items = st
                    .listing
                    .iter()
                    .filter(|it| it.name.to_lowercase().contains(&low))
                    .cloned()
                    .collect();
                st.mode = Mode::Search;
                if t.chars().count() >= 2 {
                    st.searching = true;
                    let (dir, hidden, q2) = (st.dir.clone(), st.hidden, t.to_string());
                    let asked = dir.clone();
                    return Act::Run(Task::perform(
                        search_below(dir, q2.clone(), hidden),
                        move |v| Message::Found(asked, q2, v),
                    ));
                }
            }
        }
        // Results for the folder and words they were searched for: a slow search from a folder
        // left behind (the same words typed again elsewhere) is not merged in.
        Message::Found(dir, q, found) => {
            if st.mode == Mode::Search && st.dir == dir && st.query.trim() == q {
                st.searching = false;
                let here: std::collections::HashSet<PathBuf> =
                    st.items.iter().map(|i| i.path.clone()).collect();
                st.items
                    .extend(found.into_iter().filter(|it| !here.contains(&it.path)));
                // In the order chosen, like the folder itself.
                let keep = st
                    .selected
                    .and_then(|i| st.items.get(i))
                    .map(|i| i.path.clone());
                sort(&mut st.items, st.sort);
                st.selected = keep.and_then(|p| st.items.iter().position(|i| i.path == p));
            }
        }
        Message::NewFolder => {
            // At the top of the list, in view; its field takes the keyboard as it appears.
            st.new_folder = Some(String::new());
            st.problem = None;
            st.pos = 0.0;
            st.top = 0;
            return Act::None;
        }
        Message::FolderName(n) => {
            st.new_folder = Some(n);
            st.problem = None;
        }
        Message::CreateFolder => return create_folder(st),
        Message::Name(n) => {
            st.name = n;
            st.replace = None;
            st.problem = None;
        }
        Message::Filter(i) => {
            // Saving: the name's extension follows the type (macOS's format menu).
            if st.req.as_ref().is_some_and(|r| r.save)
                && let Some(f) = st.req.as_ref().and_then(|r| r.filters.get(i))
                && let Some(n) = retype(st.name.trim(), f)
            {
                st.name = n;
                st.replace = None;
            }
            st.filter = i;
            new_list(st);
        }
        Message::Scroll(lines) => {
            // By the pixel (a wheel's notches arrive already smoothed into small steps).
            st.pos = (st.pos - lines).clamp(0.0, max_pos(st));
            st.top = st.pos.floor() as usize;
        }
        // A click elsewhere while renaming keeps the name typed (Finder, Files).
        Message::Click(path) if st.renaming.as_ref().is_some_and(|(p, _)| *p != path) => {
            let kept = rename(st);
            st.renaming = None;
            return kept.and(update_inner(st, Message::Click(path)));
        }
        Message::Click(path) => {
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
                pick(st, &it);
            }
            if st.req.as_ref().is_some_and(|r| r.save) && !it.dir {
                st.name = it.name.clone();
            }
            if double {
                return open(st, i);
            }
        }
        Message::Mods(m) => st.mods = m,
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
    let Some(n) = st.new_folder.as_ref().map(|n| n.trim().to_string()) else {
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
    st.new_folder = None;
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

/// How many rows a foot menu has.
pub(super) fn menu_len(st: &State, which: Which) -> usize {
    let Some(r) = &st.req else {
        return 0;
    };
    match which {
        Which::Type => filter_names(r).len(),
        Which::Choice(c) => r.choices.get(c).map_or(0, |ch| ch.options.len()),
        Which::Context => st
            .context
            .as_ref()
            .map_or(0, |c| actions(st, &c.target).len()),
    }
}

/// Row `i` of a foot menu chosen.
fn pick_in_menu(st: &mut State, which: Which, i: usize) -> Act {
    match which {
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
            let Some(c) = st.context.take() else {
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
            let mut v = vec![Do::Open, Do::Rename, Do::Trash, Do::CopyPath];
            if dir && places::of(&st.places, p).is_none() {
                v.push(Do::Pin);
            }
            v
        }
        Target::Place(pl) => match (&pl.kind, &pl.path) {
            (places::Kind::Drive { .. }, None) => vec![Do::Mount],
            (places::Kind::Drive { .. }, Some(_)) => vec![Do::Open, Do::Eject, Do::CopyPath],
            (places::Kind::Pinned, _) => vec![Do::Open, Do::Unpin, Do::CopyPath],
            (places::Kind::Fixed, _) => vec![Do::Open, Do::CopyPath],
        },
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
            st.renaming = Some((p, name));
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
        (Do::Pin, Target::Item(p)) => pin_dir(st, p),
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
    st.look.close();
    Act::Run(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let mut done = Vec::new();
                for p in &paths {
                    match crate::services::trash::put(p) {
                        Ok(t) => done.push(t),
                        Err(e) => {
                            // What was thrown away before stays undoable: put back now, so
                            // nothing is half done.
                            for t in done.iter().rev() {
                                let _ = crate::services::trash::restore(t);
                            }
                            return Err(format!(
                                "“{}” can’t be moved to the Trash: {}",
                                folder_name(p),
                                cannot(&e)
                            ));
                        }
                    }
                }
                Ok(done)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::Trashed,
    ))
}

/// The name typed for a renamed item made so, off the UI thread: never over something there.
fn rename(st: &mut State) -> Act {
    let Some((from, name)) = st.renaming.clone() else {
        return Act::None;
    };
    let name = name.trim().to_string();
    let same = from
        .file_name()
        .is_some_and(|n| n.to_string_lossy() == name);
    if name.is_empty() || same {
        st.renaming = None;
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

/// The list scrolled so its row `p` (of those shown) is in view, whole.
fn reveal(st: &mut State, p: usize) {
    let below = usize::from(st.new_folder.is_some());
    let row = (p / per_line(st) + below) as f32;
    let shown = lines_shown(st);
    if row < st.pos {
        st.pos = row;
    } else if row + 1.0 > st.pos + shown {
        st.pos = row + 1.0 - shown;
    }
    st.pos = st.pos.clamp(0.0, max_pos(st));
    st.top = st.pos.floor() as usize;
}

/// A click when several files may be chosen, as GTK's and macOS's pickers do: alone it picks
/// just that file; with Ctrl it is added or taken away; with Shift every file from the last
/// click to it (in the order shown) is picked.
fn pick(st: &mut State, it: &Item) {
    let m = st.mods;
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
                .filter(|x| !x.dir)
                .map(|x| x.path.clone())
                .collect();
            return;
        }
    }
    st.anchor = Some(it.path.clone());
    if m.control() {
        if let Some(at) = st.picked.iter().position(|p| *p == it.path) {
            st.picked.remove(at);
        } else if !it.dir {
            st.picked.push(it.path.clone());
        }
        return;
    }
    st.picked.clear();
    if !it.dir {
        st.picked.push(it.path.clone());
    }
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

/// The confirm button: the typed name (saving), the chosen files, or this folder.
pub(super) fn accept(st: &mut State) -> Act {
    let Some(r) = st.req.clone() else {
        return Act::None;
    };
    // A typed or pasted path: a folder opens; a file is chosen (or saved to).
    if st.mode == Mode::Path {
        let path = expand(&typed_path(&st.dir, st.query.trim()));
        if path.is_dir() {
            return Act::Run(go(st, path));
        }
        if !r.save && !r.directory && path.is_file() {
            return finish(st, vec![path]);
        }
        if r.save
            && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
            && dir.is_dir()
        {
            let (dir, name) = (dir.to_path_buf(), name.to_string_lossy().into_owned());
            let read = go(st, dir);
            st.name = name;
            return Act::Run(read).and(accept(st));
        }
        return Act::None;
    }
    if r.save {
        let Some(path) = target(st) else {
            return Act::None;
        };
        // A folder's name (or path) typed: into it, as GTK's name field does.
        if path.is_dir() {
            // The name to save under is the app's again (the folder's name was only a way
            // there).
            st.name = r.name.clone();
            return Act::Run(go(st, path));
        }
        let Some(dir) = path.parent().filter(|d| d.is_dir()) else {
            st.problem = Some(format!(
                "There is no folder {}",
                pretty(path.parent().unwrap_or(&path))
            ));
            return Act::None;
        };
        let _ = dir;
        // Saving over a file asks once: the foot says so, the button says Replace, the next
        // press does it.
        if path.exists() && st.replace.as_ref() != Some(&path) {
            st.replace = Some(path);
            return Act::None;
        }
        return finish(st, vec![path]);
    }
    if r.directory {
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

pub fn key(st: &mut State, k: crate::panels::Key) -> Act {
    use crate::panels::Key;
    // A foot menu open has the keys: up and down its rows, Enter (or Space) chooses.
    if let Some(m) = st.menu {
        let n = menu_len(st, m.which);
        let at = match k {
            Key::Down | Key::Tab => (m.at + 1).min(n.saturating_sub(1)),
            Key::Up | Key::BackTab => m.at.saturating_sub(1),
            Key::Home | Key::PageUp => 0,
            Key::End | Key::PageDown => n.saturating_sub(1),
            Key::Enter | Key::Space => return update(st, Message::MenuPick(m.at)),
            _ => return Act::None,
        };
        st.menu = Some(Menu { at, ..m });
        return Act::None;
    }
    // Back, forward and up, as in every file manager.
    if st.mods.alt() {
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
    let per = per_line(st);
    let page = per * (lines_shown(st).floor() as usize).max(1);
    let to = match k {
        // A grid: up and down a row of tiles, left and right one tile.
        Key::Down => Some(pos.map_or(0, |p| (p + per).min(n.saturating_sub(1)))),
        Key::Up => Some(pos.map_or(0, |p| p.saturating_sub(per))),
        Key::Left if st.grid => Some(pos.map_or(0, |p| p.saturating_sub(1))),
        Key::Right if st.grid => Some(pos.map_or(0, |p| (p + 1).min(n.saturating_sub(1)))),
        Key::PageDown => Some(pos.map_or(0, |p| (p + page).min(n.saturating_sub(1)))),
        Key::PageUp => Some(pos.map_or(0, |p| p.saturating_sub(page))),
        Key::Home if st.query.is_empty() => Some(0),
        Key::End if st.query.is_empty() => Some(n.saturating_sub(1)),
        // Enter is handled here only (the text fields do not also submit, which made one
        // press act twice: into a folder, then on its first file).
        Key::Enter if st.renaming.is_some() => return rename(st),
        // The Menu key, Shift+F10, Ctrl+K: the selection's menu, under its row.
        Key::Actions => {
            if let Some((p, i)) = pos.zip(st.selected)
                && let Some(it) = st.items.get(i)
            {
                let target = Target::Item(it.path.clone());
                let y = (row_y(st, p) + ROW_H).min(MIDDLE_H);
                return update(st, Message::ContextOn(target, CONTEXT_X, y));
            }
            return Act::None;
        }
        // Delete: the selection (or all picked) to the Trash, once the list has the keyboard.
        Key::Delete if st.list_keys => {
            if let Some(it) = st.selected.and_then(|i| st.items.get(i)) {
                let paths = chosen_for(st, &it.path.clone());
                return trash(st, paths);
            }
            return Act::None;
        }
        // F2: rename the selection in its row.
        Key::Rename => {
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
        Key::Ctrl('h') => return update(st, Message::Hidden),
        Key::Ctrl('d') => return update(st, Message::Pin),
        Key::Ctrl('a') => {
            // Several may be chosen: every file shown (folders are gone into, not chosen).
            if st.req.as_ref().is_some_and(|r| r.multiple) {
                st.picked = list
                    .iter()
                    .filter_map(|&i| st.items.get(i))
                    .filter(|it| !it.dir)
                    .map(|it| it.path.clone())
                    .collect();
                st.list_keys = true;
            }
            return Act::None;
        }
        Key::Enter if st.new_folder.is_some() => return update(st, Message::CreateFolder),
        // The path bar opened but nothing typed: Enter leaves it as it was.
        Key::Enter if st.editing_path && st.mode != Mode::Path => {
            st.editing_path = false;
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
        // Space reaches here when no field has the keyboard (the search gives it over itself
        // once the list has it: `view`).
        Key::Space => return update(st, Message::Look),
        Key::Left if st.query.is_empty() && !st.req.as_ref().is_some_and(|r| r.save) => {
            return update(st, Message::Up);
        }
        // Tab completes a typed path as far as it is unambiguous.
        Key::Tab if st.mode == Mode::Path || st.editing_path => {
            // Completed in the form it was typed (`~/Dow` → `~/Downloads/`, not /home/…).
            let typed = st.query.trim().to_string();
            if typed == "~" {
                // A bare `~`: into home.
                // The field takes the completed text with its caret at the end.
                return update(st, Message::Query(format!("{typed}/")));
            }
            let cut = typed.rfind('/').map_or(0, |i| i + 1);
            let (stem, prefix) = (typed[..cut].to_string(), &typed[cut..]);
            let names: Vec<&Item> = st.items.iter().collect();
            if let Some(first) = names.first() {
                // What they all start with, any case (the completions are matched so): never
                // shorter than what is typed ("~/d" with Documents and desktop kept its "d").
                let lower = |s: &str| s.to_lowercase();
                let mut common = first.name.clone();
                for it in &names[1..] {
                    while !lower(&it.name).starts_with(&lower(&common)) {
                        common.pop();
                    }
                }
                if common.chars().count() < prefix.chars().count() {
                    return Act::None;
                }
                let mut q = format!("{stem}{common}");
                if names.len() == 1 && first.dir {
                    q.push('/');
                }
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
            && !st.mods.control()
            && let Some(it) = st.items.get(list[p]).cloned()
        {
            pick(st, &it);
        }
        // Quick Look follows the selection.
        if st.look.is_open() {
            return look(st);
        }
    }
    Act::None
}
