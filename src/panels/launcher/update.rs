//! The launcher's messages and keys.

use super::*;

/// Quick Look on the selected result if it is a file; else none.
fn look(st: &mut State, live: &Live) -> Act {
    match entries(st, live).get(st.selected) {
        Some(Entry::File(p)) => {
            let p = p.clone();
            Act::Run(st.look.show(p, LOOK_W, LOOK_H, Message::Looked))
        }
        _ => {
            st.look.close();
            Act::None
        }
    }
}

pub fn update(st: &mut State, m: Message, live: &Live) -> Act {
    match m {
        Message::Look => {
            if st.look.is_open() {
                st.look.close();
                st.spaced = None;
            } else {
                st.spaced = Some(st.query.clone());
                return look(st, live);
            }
        }
        Message::LookAway => {
            st.look.close();
            st.spaced = None;
        }
        Message::Listed(l) => {
            st.listing = false;
            st.listed = Some(l);
            rank_query(st);
        }
        Message::Looked(p) => st.look.arrived(p),
        Message::Clips(c) => st.clips = Some(c),
        Message::Recent(v) => st.recent = v,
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
        Message::Programs(p) => {
            st.programs = p;
            // A query typed before the list was in.
            st.exe = on_path(st, st.query.split_whitespace().next().unwrap_or(""));
        }
        Message::Apps(v) => {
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
        Message::Procs(name, v) => {
            // Results for an older query are dropped.
            if st.query.trim().strip_prefix('!').map(str::trim) == Some(name.as_str()) {
                st.procs = (name, v);
            }
        }
        // Typed over a window's actions: it narrows them.
        Message::Query(q) if st.actions.is_some() => {
            st.query = q;
            st.selected = 0;
            st.armed_do = None;
        }
        Message::Actions(i) => {
            let shown = st.touched || st.dmenu.is_some() || !st.query.trim().is_empty();
            let i = match i {
                Some(i) => i,
                None if shown => st.selected,
                None => return Act::None,
            };
            if st.actions.is_some() {
                return Act::None;
            }
            let address = match entries(st, live).get(i) {
                Some(Entry::Window(w)) => w.address.clone(),
                _ => return Act::None,
            };
            let query = std::mem::take(&mut st.query);
            st.actions = Some((address, query, i));
            st.selected = 0;
            st.touched = true;
            st.by_pointer = false;
            st.armed_do = None;
        }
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
            let wants_clips = q.starts_with(':') && st.clips.is_none();
            st.query = q.clone();
            st.selected = 0;
            st.look.close();
            st.armed = None;
            st.armed_command = None;
            st.exe = on_path(st, q.split_whitespace().next().unwrap_or(""));
            if q.trim().starts_with('/') && pasted_path(&q).is_none() {
                rank_query(st);
                if st.listed.is_none() && !st.listing {
                    st.listing = true;
                    return Act::Run(Task::perform(list_files(), Message::Listed));
                }
                return Act::None;
            }
            if let Some(name) = q.trim().strip_prefix('!') {
                let name = name.trim().to_string();
                return Act::Run(Task::perform(find_processes(name.clone()), move |v| {
                    Message::Procs(name.clone(), v)
                }));
            }
            if wants_clips {
                st.clips = Some(Vec::new());
                return Act::Run(Task::perform(clip_list(), Message::Clips));
            }
            // A conversion: the time zones it names loaded, the rates read when old.
            return zones_for(st).and(rates_for(st));
        }
        Message::LeaveRows => {
            if st.by_pointer && st.query.trim().is_empty() {
                st.touched = false;
            }
        }
        Message::Hover(i) => {
            st.selected = i;
            st.touched = true;
            st.by_pointer = true;
        }
        Message::Move(d) => {
            let n = entries(st, live).len();
            if n > 0 {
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
                // It moves at once: a gliding highlight lagged behind the keys.
                // Quick Look follows (and goes on a result that is no file).
                if st.look.is_open() {
                    return look(st, live);
                }
            }
        }
        Message::Submit => {
            let i = st.selected;
            return update(st, Message::Launch(i), live);
        }
        Message::Launch(i) => {
            let action = match entries(st, live).get(i) {
                Some(Entry::App(a)) => {
                    Some((Some(a.id.clone()), Action::Exec(apps::command_line(a))))
                }
                // Focused once the launcher is gone (Hyprland gives the keyboard back to the
                // window it had when the panel's layer goes), as the overview does.
                Some(Entry::Window(w)) => {
                    return Act::CloseThen(Action::FocusWindow(w.address.clone()));
                }
                Some(Entry::WindowDo(w, d)) => {
                    let d = *d;
                    // Asked once when it asks ("Force quit Firefox?").
                    if d.confirm(w).is_some() && st.armed_do != Some(d) {
                        st.armed_do = Some(d);
                        return Act::None;
                    }
                    let act = d.act(w);
                    st.armed_do = None;
                    return Act::Close.and(act);
                }
                // Started as the app is, and counted as a use of the app.
                Some(Entry::AppAction(a, act)) => {
                    Some((Some(a.id.clone()), Action::Exec(apps::action_line(a, act))))
                }
                Some(Entry::Run(c)) => Some((None, Action::Exec(c.clone()))),
                Some(Entry::Clip(c)) => {
                    let line = c.id().to_string();
                    return Act::Run(Task::future(clip_copy(line)).discard()).and(Act::Close);
                }
                // Typed into the window that had focus, as an emoji is.
                // The script hears the line chosen.
                Some(Entry::Line(l)) => {
                    let line = l.to_string();
                    if let Some((id, _, _)) = st.dmenu.take() {
                        crate::ipc::answer(id, line);
                    }
                    return Act::Close;
                }
                Some(Entry::Snippet(sn)) => {
                    return Act::Type(sn.expanded()).and(Act::Close);
                }
                Some(Entry::Emoji(e, _)) => {
                    let e = e.to_string();
                    // Copied, and pasted into the window that had focus.
                    return Act::Type(e).and(Act::Close);
                }
                Some(Entry::Web(t)) => {
                    let url = format!("{SEARCH_URL}{}", encode(t));
                    Some((None, Action::Open(url)))
                }
                Some(Entry::File(p)) => Some((None, Action::Open(p.to_string_lossy().into()))),
                Some(Entry::Setting(p)) => {
                    let p = *p;
                    return Act::Close.and(Act::Settings(p));
                }
                Some(Entry::Switch(w)) => {
                    let w = *w;
                    return Act::Close.and(Act::Change(w.change()));
                }
                Some(Entry::Command(c)) => {
                    let c = c.clone();
                    // Asked once when it asks ("Restart?"), as the power menu does.
                    if c.confirm().is_some() && st.armed_command.as_ref() != Some(&c) {
                        st.armed_command = Some(c);
                        return Act::None;
                    }
                    st.armed_command = None;
                    return Act::Close.and(command(&c, live));
                }
                Some(Entry::Process(pid, _, _)) => {
                    // Asked once: the first press arms it ("End …?"), the second ends it. One
                    // stray Enter used to end an app on the spot, unsaved work and all.
                    let pid = *pid;
                    if st.armed != Some(pid) {
                        st.armed = Some(pid);
                        return Act::None;
                    }
                    st.armed = None;
                    // Safety: plain kill(2) with SIGTERM on a pid of this user.
                    unsafe {
                        libc::kill(pid as i32, libc::SIGTERM);
                    }
                    // Read again (it went, or is going).
                    let q = st.query.clone();
                    st.procs.1.retain(|p| p.0 != pid);
                    return Act::Run(Task::done(Message::Query(q)));
                }
                // `kestrel timer 25m` does the same (`App::ipc`).
                Some(Entry::Clock(_)) => {
                    return Act::Close.and(Act::Command(st.query.trim().to_string()));
                }
                // A reason there is no answer ("No exchange rates yet") is not copied.
                Some(Entry::Calc(a)) if !a.copy => return Act::None,
                Some(Entry::Calc(a)) => {
                    let v = a.text.clone();
                    return Act::Run(
                        Task::future(crate::panels::clipboard::copy_text(v)).discard(),
                    )
                    .and(Act::Close);
                }
                None => None,
            };
            if let Some((id, act)) = action {
                if let Some(id) = id {
                    *st.counts.entry(id).or_insert(0) += 1;
                    save_counts(&st.counts);
                }
                return Act::Dispatch(act).and(Act::Close);
            }
        }
    }
    Act::None
}

pub fn key(st: &mut State, k: crate::panels::Key, live: &Live) -> Act {
    use crate::panels::Key;
    match k {
        // Again: back to the results.
        Key::Actions if st.actions.is_some() => {
            back(st);
            Act::None
        }
        Key::Actions => update(st, Message::Actions(None), live),
        Key::Up | Key::BackTab => update(st, Message::Move(-1), live),
        Key::Down | Key::Tab => update(st, Message::Move(1), live),
        _ => Act::None,
    }
}

/// What a command does: the change the control centre or the power menu makes for it.
fn command(c: &Command, live: &Live) -> Act {
    use crate::app::Change;
    match c {
        Command::Open(_) => match c.panel() {
            Some(p) => Act::Command(format!("toggle {p}")),
            None => Act::None,
        },
        Command::Session(a) => Act::Run(crate::panels::power::run(*a).discard()),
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
                let i = if classes { apps::icon_for_class(&n) } else { n };
                if let Some(p) = icons::lookup(&i) {
                    ui::warm_picture(&p, 28.0);
                }
            }
        })
        .await;
    })
}

/// The time zones the query names that are not loaded yet, loaded off the UI thread (each is
/// a file in the time zone database).
fn zones_for(st: &State) -> Act {
    let names = convert::zones_wanted(&st.query, &st.zones);
    if names.is_empty() {
        return Act::None;
    }
    Act::Run(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                names
                    .into_iter()
                    .filter_map(|n| Some((n.clone(), jiff::tz::TimeZone::get(&n).ok()?)))
                    .collect()
            })
            .await
            .unwrap_or_default()
        },
        Message::Zones,
    ))
}

/// The bank asked for today's rates when the query converts money and the rates kept are
/// older than a day (or there are none): once per opening, never blocking the typing (the
/// rates kept answer meanwhile).
fn rates_for(st: &mut State) -> Act {
    if st.rates_asked
        || !convert::wants_rates(&st.query)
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

/// Escape over a window's actions: back to the results as they were (the query and the row).
/// False when there is nothing to go back from (Escape closes the launcher).
pub fn back(st: &mut State) -> bool {
    let Some((_, query, row)) = st.actions.take() else {
        return false;
    };
    st.query = query;
    st.selected = row;
    st.armed_do = None;
    true
}
