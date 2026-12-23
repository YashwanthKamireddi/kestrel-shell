//! The launcher's messages and keys.

use super::*;

/// Quick Look on the selected result if it is a file; else none.
fn look(st: &mut State, live: &Live) -> Act {
    match entries(st, live).get(st.selected) {
        Some(Entry::File(p, _)) => {
            let p = p.clone();
            if st.look().is_none() {
                st.nav
                    .go(Route::Look(super::super::quicklook::Look::default()));
            }
            st.look_mut().map_or(Act::None, |l| {
                Act::Run(l.show(p, LOOK_W, LOOK_H, Message::Looked))
            })
        }
        _ => {
            st.look_away();
            // Closed by the arrow, as by Space: the next key is typed as it is (left set, a
            // space went in before it: "doc" + "u" read "doc u").
            st.spaced = None;
            Act::None
        }
    }
}

/// A `/` query: the files ranked from the home folder's listing, listed first if it is not in.
fn search_files(st: &mut State) -> Act {
    rank_query(st);
    if st.listed.is_none() && !st.listing {
        st.listing = true;
        return Act::Run(list_files());
    }
    Act::None
}

/// The row changed: a row armed to ask ("End Firefox?", "Restart?", "Force quit?") is not
/// asked any more (moving away and back, one Enter ended the process).
fn disarm(st: &mut State) {
    super::arm::disarm(st);
}

pub fn update(st: &mut State, m: Message, live: &Live) -> Act {
    // A row acted on from the list (not a menu's action) is kept to repeat (U8).
    let kept = match &m {
        Message::Launch(i) if st.actions().is_none() && st.dmenu.is_none() => {
            entries(st, live).get(*i).and_then(super::recents::of)
        }
        _ => None,
    };
    // A new query or scope keeps the marks it still finds (`many`); not the menu's own filter.
    let requery = matches!(m, Message::Query(_) | Message::Scope(_)) && st.actions().is_none();
    let act = handle(st, m, live);
    if requery {
        super::many::keep_found(st, live);
    }
    if let Some(r) = kept
        && !matches!(act, Act::None)
    {
        super::recents::push(st, r);
    }
    // What the selected row's detail shows, read in if it is not (a picture's preview): after
    // every change, as the selection or the rows under it may have moved.
    prepared(st, live, act)
}

/// `act`, and what the lit row's detail and the copied pictures in view still need
/// (`detail::prepare`, `clips::pictures`).
fn prepared(st: &mut State, live: &Live, act: Act) -> Act {
    if !st.shown {
        return act;
    }
    // The rows searched once for both (each searched them itself: twice a message, 8-19 ms on
    // the UI thread per message with the clipboard's pictures coming in, a log 2026-12-16).
    let (detail, pictures) = {
        let rows = super::view::rows(st, live);
        (
            super::detail::needs(st, &rows),
            super::clips::wanted(st, live, &rows),
        )
    };
    [
        super::detail::prepare(st, detail),
        super::clips::pictures(st, pictures),
    ]
    .into_iter()
    .fold(act, |act, more| match more {
        Act::None => act,
        more => act.and(more),
    })
}

fn handle(st: &mut State, m: Message, live: &Live) -> Act {
    // KESTREL_TRACE: a keystroke's arrival, to read its time to the screen against the next
    // "frame" line (U9: at most 50 ms per keystroke and per move).
    if kestrel_scene::tracing() && matches!(m, Message::Query(_) | Message::Move(_)) {
        log::info!("{:.1} command key", kestrel_scene::trace_ms());
    }
    // What the searches read may change with anything but a move, the pointer or the query
    // (which keys the counts itself).
    if !matches!(
        m,
        Message::Move(_)
            | Message::Hover(_)
            | Message::LeaveRows
            | Message::Scroll(_)
            | Message::ScrollTo(_)
            | Message::Look
            | Message::Prepared
            | Message::Pictured(_)
            | Message::Query(_)
    ) {
        st.generation += 1;
    }
    match m {
        Message::Keys(read) => st.keys = Some(read),
        Message::Look => {
            if st.look().is_some() {
                st.look_away();
                st.spaced = None;
            } else {
                st.spaced = Some(st.query.clone());
                return look(st, live);
            }
        }
        Message::Listed(l) => {
            st.listing = false;
            st.listed = Some(l);
            rank_query(st);
        }
        // An answer for an older query is dropped.
        Message::Pasted(typed, Some((p, dir))) if scope::effective(st) == typed => {
            st.pasted = Some((typed, p, dir));
        }
        Message::Pasted(..) => {}
        Message::Looked(p) => {
            if let Some(l) = st.look_mut() {
                l.arrived(p);
            }
        }
        Message::Filled(Use::Paste, Ok(f)) => return Act::Type(f.text).and(Act::Close),
        Message::Filled(Use::Open, Ok(f)) => {
            return Act::Dispatch(Action::Open(f.text)).and(Act::Close);
        }
        Message::Filled(how, Err(why)) => {
            let what = match how {
                Use::Paste => "Not pasted",
                Use::Open => "Not opened",
            };
            return Act::Failed(what.into(), why).and(Act::Close);
        }
        Message::Clips(Err(why)) => {
            st.clips_why = Some(why);
            st.clips = Some(Vec::new());
        }
        // The pictures of its first screen made off the UI thread as the list comes in, so the
        // clipboard opens whole; the others as they scroll into view (`prepared`). The rows
        // only look the pictures up (`fitted_file_ready`), never decode them while drawing.
        Message::Clips(Ok(c)) => {
            st.clips_why = None;
            st.clips = Some(c);
            st.picturing.clear();
            let first = super::clips::first_screen(st);
            return super::clips::pictures(st, first);
        }
        Message::Failed(why) => st.failed = Some(why),
        Message::Recent(v) => st.recent = v,
        Message::Projects(v) => {
            // Each one's summary for the detail, read with them (a few small files each).
            let dirs: Vec<PathBuf> = v.iter().map(|p| p.dir.clone()).collect();
            st.projects = v;
            return Act::Run(read(
                "Reading the projects' summaries",
                move || {
                    dirs.into_iter()
                        .map(|d| {
                            let s = crate::services::git::summary(&d);
                            (d, s)
                        })
                        .collect()
                },
                Message::Gits,
            ));
        }
        Message::Dev(v) => st.dev = v,
        Message::Herdr(v) => st.herdr = v,
        Message::Panes(v) => st.panes = v,
        Message::PaneErrors(pane, r) => return super::pane::found(st, live, pane, r),
        Message::DropContext => {
            st.nav.remove(|r| matches!(r, Route::Project(_)));
        }
        Message::Places(places, local) => {
            st.zones.places = places;
            st.zones.local = local;
            // A query typed before they were in.
            return zones_for(st);
        }
        Message::Zones(v) => st.zones.loaded.extend(v),
        Message::KeptRates(r) => {
            // Never over newer ones from the bank.
            if st.rates.is_none() {
                st.rates = r;
            }
            return rates_for(st);
        }
        Message::Rates(Ok(r)) => {
            st.rates = Some(r);
            st.rates_error = None;
        }
        Message::Rates(Err(why)) => st.rates_error = Some(why),
        Message::AppsFailed(why) => st.apps_why = Some(why),
        Message::ProgramsFailed(why) => st.programs_why = Some(why),
        Message::Programs(p) => {
            st.programs = p;
            st.programs_why = None;
            // A query typed before the list was in.
            st.exe = on_path(st, st.query.split_whitespace().next().unwrap_or(""));
        }
        Message::Apps(v) => {
            st.apps_why = None;
            if st.apps != v {
                st.apps = v;
            }
            // Every app's icon made in the background the first time the list is in (drawing
            // them when a keystroke first showed them cost 6–10 ms on the UI thread, a dropped
            // frame per letter). Here, not on the first open: the list may not be read yet.
            static WARMED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !st.apps.is_empty() && !WARMED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                // Their own actions' icons too (most have none: the app's is used).
                let icons: Vec<String> = st
                    .apps
                    .iter()
                    .flat_map(|a| {
                        std::iter::once(a.icon.clone()).chain(
                            a.actions
                                .iter()
                                .filter(|x| !x.icon.is_empty())
                                .map(|x| x.icon.clone()),
                        )
                    })
                    .collect();
                return Act::Run(warm(icons, false).discard());
            }
        }
        Message::Machine(d) => super::running::machine(st, d, live),
        Message::Show(pid) => st.on = Some(pid),
        // Settled for an older query: dropped.
        Message::Plumbed(key, v) => {
            if key == scope::effective(st) {
                st.plumbed = Some((key, v));
            }
        }
        Message::ClipText(id, t) => super::clips::text_read(st, id, t),
        Message::Pictured(made) => super::clips::pictured(st, made),
        // The list holds still under an open action menu (its view takes no wheel then).
        Message::Scroll(_) | Message::ScrollTo(_) if st.actions().is_some() => {}
        Message::Scroll(px) => {
            st.scroll = (st.scroll - px).clamp(0.0, super::view::max_scroll(st, live));
        }
        Message::ScrollTo(f) => {
            st.scroll = f.clamp(0.0, 1.0) * super::view::max_scroll(st, live);
        }
        Message::Group(g) => {
            let at = entries(st, live).iter().position(
                |e| matches!(e, Entry::Emoji(x, _, false) if super::emoji::group_of(x) == g),
            );
            if let Some(i) = at {
                st.selected = i;
                st.touched = true;
                st.by_pointer = false;
                super::view::settle(st, live);
            }
        }
        // A selection read for an earlier opening, or none to read: nothing to offer.
        Message::Picked(opening, Ok(t)) if opening == st.opening && !t.trim().is_empty() => {
            st.picked = Some(t.into());
        }
        Message::Picked(..) => {}
        Message::Binds(b) => st.binds = b,
        Message::Ports(v) => {
            st.ports = Some(v);
            disarm(st);
        }
        Message::Containers(r) => {
            st.containers = Some(r);
            st.container_busy = None;
        }
        Message::ContainerDone(r) => {
            if let Err(why) = r {
                st.container_busy = None;
                return Act::Failed("Not done".into(), why);
            }
            return Act::Run(super::running::read_containers());
        }
        // Typed over a window's actions: it narrows them.
        Message::Query(q) if st.actions().is_some() => {
            st.query = q;
            st.selected = 0;
            disarm(st);
        }
        Message::Actions(i) => {
            if st.actions().is_some() || st.dmenu.is_some() || st.asking().is_some() {
                return Act::None;
            }
            let i = match i {
                Some(i) => i,
                None if shown(st) => st.selected,
                // Nothing chosen: the terminal window it opened over (a pane's output, `pane`).
                None => return over_menu(st, live),
            };
            // While rows are marked, the menu is theirs, whichever row it opens on (`many`).
            let target = if super::many::marked(st, live).is_empty() {
                entries(st, live).get(i).and_then(actions::target)
            } else {
                Some(Target::Marked)
            };
            let Some(target) = target else {
                return Act::None;
            };
            let query = std::mem::take(&mut st.query);
            st.open_menu((target, query, i));
            st.selected = 0;
            st.touched = true;
            st.by_pointer = false;
            st.menus += 1;
            disarm(st);
            st.look_away();
        }
        Message::Back => {
            close_menu(st);
        }
        Message::Do(n) => {
            close_menu(st);
            if !shown(st) {
                return Act::None;
            }
            let i = st.selected;
            let _ = handle(st, Message::Actions(Some(i)), live);
            if st.actions().is_none() {
                return Act::None;
            }
            return handle(st, Message::Launch(n), live);
        }
        Message::Scope(s) => return scope::choose(st, s, live),
        // Kept for this opening (read again at the next: they change as the user works).
        Message::Gits(v) => st.git = v.into_iter().collect(),
        Message::Prepared => {}
        Message::Query(q) => {
            // Typed on after Space opened Quick Look: the space was a space (a second word).
            let q = match st.spaced.take() {
                Some(base) if q.len() > base.len() && q.starts_with(&base) => {
                    let rest = &q[base.len()..];
                    if rest.starts_with(' ') {
                        q
                    } else {
                        format!("{base} {rest}")
                    }
                }
                _ => q,
            };
            st.query = q;
            st.selected = 0;
            st.scroll = 0.0;
            st.look_away();
            disarm(st);
            // What is searched: in its scope's prefixed form (`/notes` for "notes" in Files,
            // typed or chosen), so every search below reads the one text.
            let (now, _) = scope::mode(st.scope(), st.query.trim());
            // The machine's readings are the Running scope's alone: read again when it shows
            // again (`running::read_machine`), never an older showing's pids.
            if now != Scope::Running {
                st.machine = None;
            }
            let q = scope::effective(st);
            let wants_clips = now == Scope::Clipboard && st.clips.is_none();
            st.exe = on_path(st, q.split_whitespace().next().unwrap_or(""));
            // A pasted path: looked at off the UI thread (a dead mount holds a stat); one that
            // is there takes the rows when the answer comes (`Message::Pasted`). Meanwhile a
            // `/` query is the search by name it is if no such path is there.
            let path = matches!(now, Scope::All | Scope::Files)
                .then(|| pasted_target(&q))
                .flatten();
            if let Some(target) = path {
                let typed = q.trim().to_string();
                let look = Act::Run(Task::perform(
                    super::super::blocking("Looking at a pasted path", move || pasted(target)),
                    move |r| {
                        Message::Pasted(
                            typed.clone(),
                            // The job failing is said in the journal (`blocking`); the text
                            // stays a search by name, as one not there.
                            r.ok().flatten(),
                        )
                    },
                ));
                return if now == Scope::Files {
                    search_files(st).and(look)
                } else {
                    look
                };
            }
            if now == Scope::Files {
                return search_files(st).and(plumb_query(st, live, now));
            }
            // What runs: the processes for what is typed, the ports and the containers once
            // per opening (asking the engine starts podman's socket-activated service: only
            // when this scope is chosen).
            if now == Scope::Running {
                let mut tasks = Vec::new();
                if st.machine.is_none() {
                    tasks.push(super::running::read_machine(st));
                }
                if st.ports.is_none() {
                    tasks.push(super::running::read_ports());
                }
                if st.containers.is_none() {
                    tasks.push(super::running::read_containers());
                }
                return Act::Run(Task::batch(tasks));
            }
            if wants_clips {
                st.clips = Some(Vec::new());
                return Act::Run(Task::perform(clip_list(), Message::Clips));
            }
            // A typed query (no prefix): the files used lately and the projects, once.
            // Only where they are searched: All, Agents and Developer (a prefix picks its own
            // scope, which reads what it needs itself).
            let more = if !scope::typed(st).is_empty()
                && matches!(now, Scope::All | Scope::Agents | Scope::Dev)
            {
                more(st)
            } else {
                Act::None
            };
            // A conversion: the time zones it names loaded, the rates read when old. What the
            // query is, made sure of on the disk.
            let plumbing = plumb_query(st, live, now);
            return more.and(zones_for(st)).and(rates_for(st)).and(plumbing);
        }
        Message::LeaveRows => {
            if st.by_pointer && st.query.trim().is_empty() {
                st.touched = false;
            }
        }
        Message::Hover(i) => {
            if i != st.selected {
                disarm(st);
            }
            super::many::end_run(st);
            st.selected = i;
            st.touched = true;
            st.by_pointer = true;
        }
        Message::Move(d) => {
            super::many::end_run(st);
            let n = entries(st, live).len();
            if n > 0 {
                disarm(st);
                // From the row shown (the list may have shrunk under the index).
                st.selected = st.selected.min(n - 1);
                // The first press shows where you are (the top, or the bottom going up).
                st.selected = if st.touched || st.dmenu.is_some() || !st.query.trim().is_empty() {
                    (st.selected as i32 + d).rem_euclid(n as i32) as usize
                } else if d > 0 {
                    0
                } else {
                    n - 1
                };
                st.touched = true;
                st.by_pointer = false;
                // In the menu its own rows move; the results' column keeps the lit row in view.
                if st.actions().is_none() {
                    super::view::settle(st, live);
                }
                // Quick Look follows (and goes on a result that is no file).
                if st.look().is_some() {
                    return look(st, live);
                }
            }
        }
        Message::Submit => {
            // Enter starts the row shown highlighted: none shown (nothing typed, no key moved
            // yet), nothing (it started the most used app unseen); the list shrunk under the
            // index (a late read), the last row, as shown (it did nothing).
            let n = entries(st, live).len();
            if !shown(st) || n == 0 {
                return Act::None;
            }
            let i = st.selected.min(n - 1);
            return handle(st, Message::Launch(i), live);
        }
        // A row's default from its menu: the menu goes, and the row does what Enter does.
        Message::Launch(0) if matches!(st.actions(), Some((Target::Row, ..))) => {
            let row = st.actions().map_or(0, |a| a.2);
            close_menu(st);
            return handle(st, Message::Launch(row), live);
        }
        Message::Launch(i) => {
            // A pane's output (`pane`); its text asked for, watched.
            let pane = match entries(st, live).get(i) {
                Some(Entry::Pane(p, d)) => Some(((*p).clone(), d.clone())),
                _ => None,
            };
            if let Some((p, d)) = pane {
                return if st.asking().is_some() {
                    super::pane::ask(st)
                } else {
                    super::pane::act(st, live, p, d)
                };
            }
            // A developer source: counted as a use, as an app is.
            let dev = match entries(st, live).get(i) {
                Some(Entry::Dev(r)) => Some(dev::act(r, st)),
                _ => None,
            };
            if let Some((key, act)) = dev {
                if let Some(key) = key {
                    super::used(st, key);
                }
                return act;
            }
            // A destructive one asks first, once, where it was pressed (`arm`): this press
            // only asks; the menu it is in stays.
            let what = entries(st, live).get(i).and_then(super::arm::arm_of);
            if super::arm::asks(st, what, i) {
                return Act::None;
            }
            let action = match entries(st, live).get(i) {
                // Its most recently used window when it has one (GNOME, Spotlight, Raycast:
                // the commonest intent is "go to my browser"), else started (U2).
                Some(Entry::App(a)) => match actions::app_windows(a, &live.windows).first() {
                    Some(w) => {
                        let (id, to) = (a.id.clone(), w.address.clone());
                        super::used(st, id);
                        return Act::CloseThen(Action::FocusWindow(to));
                    }
                    None => match apps::command_line(a) {
                        Ok(line) => Some((Some(a.id.clone()), Action::Exec(line))),
                        Err(why) => return Act::Failed("Not started".into(), why),
                    },
                },
                // Another window of it (Ctrl+Enter, its menu's "New window").
                Some(Entry::AppNew(a)) => match apps::command_line(a) {
                    Ok(line) => Some((Some(a.id.clone()), Action::Exec(line))),
                    Err(why) => return Act::Failed("Not started".into(), why),
                },
                Some(Entry::Verb(v)) => {
                    let c = (v.command)();
                    return Act::CloseThenDo(c);
                }
                Some(Entry::FileDo(p, FileDo::CopyPath)) => {
                    let p = p.to_string_lossy().into_owned();
                    return Act::Run(
                        Task::future(crate::panels::clipboard::copy_text_logged(p)).discard(),
                    )
                    .and(Act::Close);
                }
                Some(Entry::FileDo(p, FileDo::Reveal)) => {
                    let folder = p
                        .parent()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Some((None, Action::Open(folder)))
                }
                Some(Entry::OpenWith(p, a)) => {
                    let (id, path) = (a.id.clone(), p.to_string_lossy().into_owned());
                    super::used(st, id.clone());
                    return Act::Try(
                        "Not opened",
                        Task::future(async move {
                            let line = super::super::blocking("Reading the app", move || {
                                crate::services::defaults::command_of(&id, &path)
                                    .ok_or_else(|| format!("{id} can't be started"))
                            })
                            .await??;
                            crate::services::compositor::run(Action::Exec(line)).await
                        }),
                    )
                    .and(Act::Close);
                }
                // Typed into the agent's pane, not sent: the user presses Enter there.
                // Never while the session is locked or the screen is shared (`agents_refused`).
                Some(Entry::SendTo(..)) if live.agents_refused.is_some() => {
                    let why = live.agents_refused.unwrap_or_default();
                    return Act::Failed("Not sent".into(), why.into());
                }
                Some(Entry::SendTo(text, a)) => {
                    let (text, pane) = (text.clone(), a.pane.clone());
                    return Act::Try(
                        "Not sent",
                        Task::future(
                            async move { crate::services::herdr::paste(&pane, &text).await },
                        ),
                    )
                    .and(Act::Close);
                }
                Some(Entry::Back(_)) => return Act::CloseThenDo(crate::api::Command::Back),
                // Every marked row at once (asked first above, when it can't be undone).
                Some(Entry::Many(b)) => {
                    let b = b.clone();
                    return super::many::act(st, live, b);
                }
                // Done above, before any row is asked about.
                Some(Entry::Pane(..)) => None,
                // A shortcut is read, not run: its keys are the way to it.
                Some(Entry::Key(..)) => return Act::None,
                Some(Entry::Stack(_)) => {
                    return Act::CloseThenDo(crate::api::Command::Paste(crate::api::Paste::Next));
                }
                // The selection: what it is done (`plumb`), anything else looked up on the web.
                Some(Entry::Selection(t)) => match super::search::selection_thing(t) {
                    Some(thing) => {
                        let v = plumb::verbs(&thing).first().copied();
                        return thing_do(st, live, &thing, v);
                    }
                    None => Some((
                        None,
                        Action::Open(format!("{SEARCH_URL}{}", encode(t.trim()))),
                    )),
                },
                Some(Entry::Thing(t)) => {
                    let t = t.clone();
                    let v = plumb::verbs(&t).first().copied();
                    return thing_do(st, live, &t, v);
                }
                Some(Entry::ThingDo(t, v)) => {
                    let (t, v) = (t.clone(), *v);
                    return thing_do(st, live, &t, Some(v));
                }
                Some(Entry::AppDo(a, d)) => {
                    let (id, d) = (a.id.clone(), *d);
                    return app_do(st, id, d);
                }
                // Focused once the launcher is gone (Hyprland gives the keyboard back to the
                // window it had when the panel's layer goes), as the overview does.
                Some(Entry::Window(w)) => {
                    return Act::CloseThen(Action::FocusWindow(w.address.clone()));
                }
                Some(Entry::WindowDo(w, d)) => {
                    return Act::Close.and(d.act(w));
                }
                // Started as the app is, and counted as a use of the app.
                Some(Entry::AppAction(a, act)) => match apps::action_line(a, act) {
                    Ok(line) => Some((Some(a.id.clone()), Action::Exec(line))),
                    Err(why) => return Act::Failed("Not started".into(), why),
                },
                Some(Entry::Run(c)) => {
                    let gui = gui_program(st, c);
                    return Act::Try("Not run", Task::future(run_command(c.clone(), gui)))
                        .and(Act::Close);
                }
                // Pasted into the app in front (the clipboard panel's Enter, Windows' Win+V).
                Some(Entry::Clip(c)) => return super::clips::paste(c),
                Some(Entry::Failed(_)) => return Act::None,
                // The selection copied transformed (the clipboard then holds it).
                Some(Entry::Transform(t, text)) => {
                    return match crate::paste::text(*t, text) {
                        Ok(v) => Act::Run(
                            Task::future(crate::panels::clipboard::copy_text_logged(v)).discard(),
                        )
                        .and(Act::Close),
                        Err(why) => Act::Failed("Not copied".into(), why),
                    };
                }
                // `kestrel paste …`: pasted into the window in front, or the stack changed (the
                // menu goes back to the results, to queue the next).
                // The menu goes back to the results (to queue the next, see the pin), then the
                // entry's action (Delete all asked first, above).
                Some(Entry::ClipDo(c, d)) => {
                    let (id, d) = (c.entry.id, *d);
                    close_menu(st);
                    return super::clips::act(st, live, id, d);
                }
                Some(Entry::Port(p)) => {
                    let url = format!("http://localhost:{}", p.port);
                    return Act::Dispatch(Action::Open(url)).and(Act::Close);
                }
                Some(Entry::PortDo(p, d)) => {
                    let (p, d) = ((*p).clone(), *d);
                    close_menu(st);
                    return super::running::port_do(&p, d);
                }
                Some(Entry::Container(c)) => {
                    let c = (*c).clone();
                    let d = super::running::container_default(&c);
                    return super::running::container_do(st, &c, d);
                }
                Some(Entry::ContainerDo(c, d)) => {
                    let (c, d) = ((*c).clone(), *d);
                    close_menu(st);
                    return super::running::container_do(st, &c, d);
                }
                // Typed into the window that had focus, as an emoji is.
                // The script hears the line chosen.
                Some(Entry::Line(l)) => {
                    let line = l.to_string();
                    return match st.dmenu.take() {
                        Some((id, _, _)) => Act::Answer(id, line).and(Act::Close),
                        None => Act::Close,
                    };
                }
                Some(Entry::Agent(p, r)) => {
                    let start =
                        crate::services::agents::start(p.dir.clone(), r.map(|(id, _)| id.clone()));
                    return Act::Try("Not started", Task::future(start)).and(Act::Close);
                }
                Some(Entry::Snippet(sn, args)) => return fill(&sn.text, args, Use::Paste),
                // The `/` search for it, in the launcher's field.
                Some(Entry::Files(q)) => {
                    let q = format!("/{q}");
                    return handle(st, Message::Query(q), live);
                }
                Some(Entry::Quicklink(l, args)) => return fill(&l.url, args, Use::Open),
                Some(Entry::EmojiCopy(e)) => {
                    let e = e.to_string();
                    close_menu(st);
                    super::emoji::used(st, &e);
                    return Act::Run(
                        Task::future(crate::panels::clipboard::copy_text_logged(e)).discard(),
                    )
                    .and(Act::Close);
                }
                Some(Entry::Emoji(e, _, _)) => {
                    let e = e.to_string();
                    super::emoji::used(st, &e);
                    // Copied, and pasted into the window that had focus.
                    return Act::Type(e).and(Act::Close);
                }
                Some(Entry::Web(t)) => {
                    let url = format!("{SEARCH_URL}{}", encode(t));
                    Some((None, Action::Open(url)))
                }
                Some(Entry::File(p, _)) => Some((None, Action::Open(p.to_string_lossy().into()))),
                Some(Entry::Setting(p)) => {
                    let p = *p;
                    return Act::Close.and(Act::Settings(p));
                }
                Some(Entry::Switch(w)) => {
                    let w = *w;
                    return Act::Close.and(Act::Change(w.change()));
                }
                // One that asks ("Restart?") was asked first, above, as the power menu does.
                Some(Entry::Command(c)) => {
                    let c = c.clone();
                    // A panel opens once the launcher is gone: closed after it (a queued close
                    // and an immediate toggle), the new panel was opened and closed at once.
                    if let Command::Open(_) = c {
                        return match c.panel().and_then(crate::panels::registry::named) {
                            // One of its own scopes (the shortcuts, what runs): shown here, as
                            // its chip would, what was typed to find it gone.
                            Some(crate::api::Route::Command(s)) => {
                                st.query.clear();
                                super::scope::in_scope(st, s, live)
                            }
                            Some(p) => Act::CloseThenDo(crate::api::Command::Toggle(p)),
                            None => Act::Close,
                        };
                    }
                    return Act::Close.and(command(&c, live));
                }
                Some(Entry::Dev(_)) => None,
                // Asked first ("End …?", above): one stray Enter used to end an app on the
                // spot, unsaved work and all.
                Some(Entry::Process(p)) => {
                    let p = (*p).clone();
                    close_menu(st);
                    return super::running::process_do(st, &p, true);
                }
                Some(Entry::ProcessEnds(p)) => {
                    let p = (*p).clone();
                    close_menu(st);
                    return super::running::process_do(st, &p, false);
                }
                // `kestrel timer 25m` does the same (`App::ipc`).
                // The typed command, not the typed text (`kestrel timer 25m` sends the same).
                Some(Entry::Clock(a)) => {
                    return Act::CloseThenDo(crate::api::Command::Clock(a.clone()));
                }
                // A reason there is no answer ("No exchange rates yet") is not copied.
                Some(Entry::Calc(a)) if !a.copy => return Act::None,
                Some(Entry::Calc(a)) => {
                    let v = a.text.clone();
                    return Act::Run(
                        Task::future(crate::panels::clipboard::copy_text_logged(v)).discard(),
                    )
                    .and(Act::Close);
                }
                None => None,
            };
            if let Some((id, act)) = action {
                if let Some(id) = id {
                    super::used(st, id);
                }
                return Act::Dispatch(act).and(Act::Close);
            }
        }
    }
    Act::None
}

pub fn key(st: &mut State, k: crate::panels::Key, live: &Live) -> Act {
    use crate::panels::Key;
    // In the action menu and a script's choice, Tab moves along the rows; else it moves
    // between the chips.
    let rows_only = st.actions().is_some() || st.dmenu.is_some();
    let grid = super::view::grid(st);
    match k {
        // Again: back to the results.
        Key::Actions if st.actions().is_some() => {
            close_menu(st);
            Act::None
        }
        Key::Actions => update(st, Message::Actions(None), live),
        // In the open menu, a chord is the menu's own row with it (the lit thing's): done there,
        // the keys put on it. One that asks first ("Close Firefox?") asks; the same chord
        // again, or Enter, does it.
        k if st.actions().is_some() && actions::Chord::of(k).is_some() => {
            let chord = actions::Chord::of(k);
            let Some(n) = entries(st, live)
                .iter()
                .position(|a| actions::chord(a) == chord)
            else {
                return Act::None;
            };
            st.selected = n;
            st.touched = true;
            st.by_pointer = false;
            let a = update(st, Message::Launch(n), live);
            let rows = entries(st, live).len();
            st.selected = st.selected.min(rows.saturating_sub(1));
            prepared(st, live, a)
        }
        // The lit thing's own chords (the Thing → Actions table, `actions::chord`): Ctrl+Enter a
        // new window or a terminal, Ctrl+N a new session, Ctrl+C a path copied, Ctrl+O its
        // folder, Shift+Enter a copy without pasting, Ctrl+S the paste stack, Ctrl+P a pin,
        // Ctrl+D its destructive one. A chord the thing has not: Shift+Enter and Ctrl+Enter
        // are Enter (Ctrl+Enter starts an app that has no window yet).
        k if st.actions().is_none() && actions::Chord::of(k).is_some() => {
            let chord = actions::Chord::of(k);
            // While rows are marked, a chord is theirs (`many`): Ctrl+D closes or ends them
            // all (asked once), Ctrl+C copies their paths.
            let lit_row = {
                let marked = super::many::actions(st, live);
                if !marked.is_empty() {
                    marked
                } else {
                    shown(st)
                        .then(|| {
                            entries(st, live)
                                .get(st.selected)
                                .map(|e| actions::of_row(e, st, live))
                        })
                        .flatten()
                        .unwrap_or_default()
                }
            };
            let n = lit_row.iter().position(|a| actions::chord(a) == chord);
            drop(lit_row);
            match n {
                Some(n) => {
                    let a = update(st, Message::Do(n), live);
                    // Done: the menu it went through goes. One that asks first keeps it open
                    // with its question, the keys on it: the chord again or Enter does it.
                    if !matches!(a, Act::None) {
                        close_menu(st);
                    } else if st.actions().is_some() {
                        st.selected = n;
                    }
                    // Deleted: the keys stay where it was (the next row).
                    let rows = entries(st, live).len();
                    st.selected = st.selected.min(rows.saturating_sub(1));
                    super::view::settle(st, live);
                    prepared(st, live, a)
                }
                None if matches!(k, Key::ShiftEnter | Key::CtrlEnter) => {
                    update(st, Message::Submit, live)
                }
                None => Act::None,
            }
        }
        // Shift+↑/↓: the rows passed over marked (`many`).
        Key::Mark(d) => {
            let a = super::many::extend(st, live, d);
            prepared(st, live, a)
        }
        // Alt+N: the Nth row shown, whether or not it is highlighted.
        Key::Nth(i) if i < entries(st, live).len() => update(st, Message::Launch(i), live),
        // Another scope keeps the marks it still finds (`many`), as a new query does.
        Key::Tab | Key::BackTab if !rows_only => {
            let a = scope::step(st, if k == Key::Tab { 1 } else { -1 }, live);
            super::many::keep_found(st, live);
            a
        }
        // The emoji grid: up and down to the cell above or below as drawn, the sides along a
        // line (with nothing typed: the field has nowhere to move its caret), a page a group.
        Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown if grid => {
            let to = super::view::grid_step(st, live, k);
            if let Some(i) = to {
                st.selected = i;
                st.touched = true;
                st.by_pointer = false;
                super::view::settle(st, live);
            }
            prepared(st, live, Act::None)
        }
        Key::Up | Key::BackTab => update(st, Message::Move(-1), live),
        Key::Down | Key::Tab => update(st, Message::Move(1), live),
        // A long list: a page at a time, or to either end (the clipboard panel's keys).
        Key::PageUp | Key::PageDown | Key::Home | Key::End if !rows_only => {
            let n = entries(st, live).len();
            if n == 0 {
                return Act::None;
            }
            let page = super::view::page_rows() as i32;
            let to = match k {
                Key::PageUp => st.selected as i32 - page,
                Key::PageDown => st.selected as i32 + page,
                Key::Home => 0,
                _ => n as i32 - 1,
            };
            st.selected = to.clamp(0, n as i32 - 1) as usize;
            st.touched = true;
            st.by_pointer = false;
            disarm(st);
            super::view::settle(st, live);
            prepared(st, live, Act::None)
        }
        _ => Act::None,
    }
}

/// Ctrl+K with nothing chosen: the menu of the window it opened over, when that is a terminal
/// (a herdr pane's output: `pane`). Opened on no row (`actions::NO_ROW`).
fn over_menu(st: &mut State, live: &Live) -> Act {
    let Some(w) = st
        .over
        .as_ref()
        .and_then(|a| live.windows.iter().find(|w| w.address == *a))
    else {
        return Act::None;
    };
    if !super::context::is_terminal(st, w) && super::pane::of_window(st, w).is_none() {
        return Act::None;
    }
    let target = Target::Window(w.address.clone());
    let query = std::mem::take(&mut st.query);
    st.open_menu((target, query, actions::NO_ROW));
    st.selected = 0;
    st.touched = true;
    st.by_pointer = false;
    st.menus += 1;
    disarm(st);
    st.look_away();
    Act::None
}

/// Whether a row is shown lit (and Enter takes it): once the keys or the pointer have chosen
/// one, with anything typed, or for a script's choice. Until then the most used app is not
/// started unseen.
pub(super) fn shown(st: &State) -> bool {
    st.touched || st.dmenu.is_some() || !st.query.trim().is_empty()
}

/// `t` filled in off the UI thread, with `args` (what was typed after its keyword): the
/// clipboard is read there, and only when it has `{clipboard}` (a read waits for the copying
/// app). The launcher closes once it is done (`Message::Filled`), so a failure is said.
pub(super) fn fill(t: &crate::placeholders::Template, args: &str, how: Use) -> Act {
    let t = t.clone();
    let args = args.to_string();
    Act::Run(Task::perform(
        super::super::blocking("Filling in placeholders", move || {
            let clipboard = if t.needs_clipboard() {
                crate::services::clipboard::paste_text()
            } else {
                None
            };
            // Read only when asked for, never kept (`clipboard::selection_text`).
            let selection = if t.needs_selection() {
                Some(
                    crate::services::clipboard::selection_text()
                        .map_err(|why| format!("{{selection}}: {why}"))?,
                )
            } else {
                None
            };
            t.expand(&crate::placeholders::Fill {
                clipboard: clipboard.as_deref(),
                selection: selection.as_deref(),
                args: &args,
                now: chrono::Local::now(),
                url: how == Use::Open,
            })
        }),
        move |r| Message::Filled(how, r.and_then(|f| f)),
    ))
}

/// What the query is, made sure of off the UI thread (`plumb::settle`: the file is there, the
/// commit is in a repository the user has) against where the text came from: the window in front's
/// folders, then the user's projects. Only for the query that has such a thing, once per query.
fn plumb_query(st: &State, live: &Live, now: Scope) -> Act {
    if !matches!(now, Scope::All | Scope::Files) || st.dmenu.is_some() {
        return Act::None;
    }
    let key = scope::effective(st);
    if st.plumbed.as_ref().is_some_and(|(k, _)| *k == key) {
        return Act::None;
    }
    let found = match st.selection.as_ref().filter(|s| s.query == key) {
        Some(sel) => plumb::read(&sel.text, plumb::Read::Scan),
        None => plumb::read(&key, plumb::Read::Whole),
    };
    let unsettled: Vec<plumb::Thing> = found.into_iter().filter(|t| !t.settled()).collect();
    if unsettled.is_empty() {
        return Act::None;
    }
    let bases = plumb::Bases::of(st, live, None);
    Act::Run(read(
        "Reading what the text is",
        move || plumb::settle(unsettled, &bases),
        move |v| Message::Plumbed(key, v),
    ))
}

/// The window a thing's text came from: a clip's, while its menu is open (its source), else the
/// window in front (`Bases::of`).
fn source_pid(st: &State, live: &Live) -> Option<u32> {
    let Some((Target::Clip(id), ..)) = st.actions() else {
        return None;
    };
    let source = st
        .clips
        .iter()
        .flatten()
        .find(|c| c.entry.id == *id)?
        .entry
        .source
        .as_ref()?;
    live.windows
        .iter()
        .find(|w| w.address == source.address)
        .map(|w| w.pid)
}

/// `v` (none: nothing applies) done to thing `t`: Running narrowed to a port, or what `plumb`
/// does with it.
fn thing_do(st: &mut State, live: &Live, t: &plumb::Thing, v: Option<plumb::Verb>) -> Act {
    let Some(v) = v else {
        return Act::None;
    };
    if let (plumb::Verb::ShowRunning, plumb::Thing::Port(n)) = (v, t) {
        close_menu(st);
        st.set_scope(Scope::All);
        return handle(st, Message::Query(format!("!{n}")), live);
    }
    let bases = plumb::Bases::of(st, live, source_pid(st, live));
    plumb::act(t, v, live.editor.clone(), bases)
}

/// `d` done to the app `id`: its desktop entry's folder shown, or it hidden from All (kept
/// across openings: `state::Launcher::hidden`) or shown there again.
fn app_do(st: &mut State, id: String, d: AppDo) -> Act {
    match d {
        AppDo::ShowInFiles => Act::Try(
            "Not shown",
            Task::future(async move {
                let shown = id.clone();
                let folder = super::super::blocking("Finding the app's entry", move || {
                    apps::desktop_file(&id)
                        .and_then(|f| f.parent().map(|p| p.to_string_lossy().into_owned()))
                })
                .await?
                .ok_or_else(|| format!("{shown} has no desktop entry"))?;
                crate::services::compositor::run(Action::Open(folder)).await
            }),
        )
        .and(Act::Close),
        AppDo::Hide(hidden) => {
            if hidden {
                st.hidden.remove(&id);
            } else {
                st.hidden.insert(id);
            }
            let kept = st.hidden.clone();
            crate::state::update(|s| s.command.hidden = kept);
            close_menu(st);
            Act::None
        }
    }
}

/// What a command does: the change the control centre or the power menu makes for it.
fn command(c: &Command, live: &Live) -> Act {
    use crate::panels::action::Change;
    match c {
        // Opened after the launcher closes (`Submit`).
        Command::Open(_) => Act::None,
        Command::Session(a) => crate::panels::power::run(*a),
        Command::Device {
            path, connected, ..
        } => Act::Change(Change::Device {
            path: path.clone(),
            connect: !connected,
        }),
        Command::Output { name, .. } => Act::Change(Change::Sink(name.clone())),
        Command::Network(ssid) => live
            .networks
            .iter()
            .find(|n| n.ssid == *ssid)
            .and_then(Change::join)
            .map_or(Act::None, Act::Change),
        Command::Profile(p, _) => Act::Change(Change::Profile(*p)),
    }
}

/// Icons drawn at a row's size on a blocking thread, so a keystroke that first shows them never
/// draws them on the UI thread: by icon name, or (`classes`) the icons of these window classes'
/// apps.
pub(super) fn warm(names: Vec<String>, classes: bool) -> Task<()> {
    Task::future(async move {
        let _ = tokio::task::spawn_blocking(move || {
            for n in names {
                let i = if classes {
                    apps::icon_for_class(&n)
                } else {
                    Some(n)
                };
                if let Some(p) = i.and_then(|i| icons::lookup(&i)) {
                    // At the sizes they are drawn: a result's mark and the detail's.
                    ui::warm_picture(&p, ui::Well::Small.px());
                    ui::warm_picture(&p, ui::Well::Large.px());
                }
            }
        })
        .await;
    })
}

/// The time zones the query names that are not loaded yet, loaded off the UI thread (each is
/// a file in the time zone database).
fn zones_for(st: &State) -> Act {
    let names = convert::zones_wanted(conversion(&st.query), &st.zones);
    if names.is_empty() {
        return Act::None;
    }
    Act::Run(read(
        "Loading time zones",
        move || {
            names
                .into_iter()
                .filter_map(|n| match jiff::tz::TimeZone::get(&n) {
                    Ok(z) => Some((n, z)),
                    // A zone the list names but the database can't load: said, and that
                    // conversion has no answer.
                    Err(e) => {
                        log::error!("launcher: time zone {n} can't be loaded: {e}");
                        None
                    }
                })
                .collect()
        },
        Message::Zones,
    ))
}

/// The query as the converter reads it: without the calculator's "=" (with it, "=100 usd in
/// inr" and "=5pm london in tokyo" never asked for the rates or the zones they need).
fn conversion(q: &str) -> &str {
    let q = q.trim();
    q.strip_prefix('=').map_or(q, str::trim_start)
}

/// The bank asked for today's rates when the query converts money and the rates kept are
/// older than a day (or there are none): once per opening, never blocking the typing (the
/// rates kept answer meanwhile).
fn rates_for(st: &mut State) -> Act {
    if st.rates_asked
        || !convert::wants_rates(conversion(&st.query))
        || st.rates.as_ref().is_some_and(|r| !r.stale())
    {
        return Act::None;
    }
    st.rates_asked = true;
    Act::Run(Task::perform(
        crate::services::rates::fetch(),
        Message::Rates,
    ))
}

/// One level back (DESIGN-v2 §4; `panels::back`, for Esc and Backspace on the empty field): the
/// newest level goes with what it held. The action menu to the results as they were (the query
/// and the row), Quick Look, a pane's question, the marks (`many`), the scope (to All, what is
/// typed kept), then on the empty field the project chip (`context`). False when there is
/// nothing to go back from (Esc closes the surface).
pub fn back(st: &mut State) -> bool {
    if matches!(st.nav.top(), Route::Results | Route::Project(_)) {
        // A scope its typed prefix picked (`=`, `/`…): left, the words kept.
        if scope::current(st) != Scope::All {
            st.query = scope::typed(st).to_string();
            st.selected = 0;
            return true;
        }
        // The chip is the empty field's: with words typed, Esc closes the surface.
        if !st.query.trim().is_empty() {
            return false;
        }
    }
    let typed = scope::typed(st).to_string();
    match st.nav.pop() {
        None => return false,
        Some(Route::Menu((_, query, row))) => restore(st, query, row),
        Some(Route::Look(_)) => st.spaced = None,
        Some(Route::Asking(_)) => {
            st.query.clear();
            st.selected = 0;
            st.touched = false;
        }
        Some(Route::Marks(_)) => st.marking = None,
        Some(Route::Scope(_)) => {
            st.query = typed;
            st.selected = 0;
        }
        Some(Route::Project(_) | Route::Results) => {}
    }
    true
}

/// The action menu put away: the results as they were (the query and the row). False when
/// none was open.
pub(super) fn close_menu(st: &mut State) -> bool {
    let Some((_, query, row)) = st.take_menu() else {
        return false;
    };
    restore(st, query, row);
    true
}

/// The results as they were under the menu that went: the query and the row it was opened on.
fn restore(st: &mut State, query: String, row: usize) {
    st.query = query;
    // Opened on no row (`over_menu`): back to the results as they were, none lit.
    if row == actions::NO_ROW {
        st.selected = 0;
        st.touched = false;
    } else {
        st.selected = row;
    }
    st.menus += 1;
    disarm(st);
}

/// Whether `cmd` starts a graphical app (its program is an installed app's, not a terminal
/// one's): started as it is. Anything else runs in a terminal (`run_command`).
fn gui_program(st: &State, cmd: &str) -> bool {
    let program = |line: &str| {
        line.split_whitespace()
            .find(|w| !w.contains('=') && *w != "env")
            .map(|w| w.rsplit('/').next().unwrap_or(w).to_string())
    };
    let Some(word) = program(cmd) else {
        return false;
    };
    st.apps
        .iter()
        .any(|a| !a.terminal && program(&a.exec).as_deref() == Some(word.as_str()))
}

/// A typed command (`>`, or a program's name): a graphical app is started as it is; anything
/// else runs in the default terminal in the user's shell, which stays open on its output (as
/// Albert's and KRunner's runners do). Started through the compositor with no terminal,
/// `htop` or `ls` ran unseen and a failure said nothing: "running commands does not work"
/// (a report 2026-12-04).
async fn run_command(cmd: String, gui: bool) -> Result<(), String> {
    let line = if gui {
        cmd
    } else {
        super::super::blocking("Starting the command", move || {
            let shell = std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            // One argument for the shell, quoted for the `sh -c` that starts the terminal.
            let script = format!("{cmd}; exec {shell}").replace('\'', "'\\''");
            crate::services::defaults::in_terminal(&format!("{shell} -ic '{script}'"), Some(&cmd))
        })
        .await
        .map_err(|e| format!("the terminal could not be found ({e})"))??
    };
    crate::services::compositor::run(Action::Exec(line)).await
}
