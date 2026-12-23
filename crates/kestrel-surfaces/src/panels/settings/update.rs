//! What a message asks of the shell, and the rest handed to `own`.

use super::*;

/// One setting in config.toml, changed by the shell (written, then applied at once).
pub(super) fn setting(table: &[&str], key: &str, value: toml_edit::Item) -> Action {
    Act::Change(Change::Settings(vec![config::Edit::new(table, key, value)]))
}

/// A name added to or taken from one of `[notifications]`' lists (each empty when unset), in
/// place (`Message::ListEdit`).
pub(super) fn in_list(key: &'static str, edit: config::ListEdit) -> Message {
    Message::ListEdit(&["notifications"], key, Vec::new(), edit)
}

/// `name` in a list (`on`) or out of it.
pub(super) fn toggled(name: String, on: bool) -> config::ListEdit {
    if on {
        config::ListEdit::Add(name)
    } else {
        config::ListEdit::Remove(name)
    }
}

/// Settings is a window, not a panel: its "close" closes that window. `Act::Close` means the
/// open panel to the shell, so a page that closed Settings after handing over to another app
/// (Storage's Open) closed whatever panel was open instead, and Settings stayed.
pub fn own_window(a: Action) -> Action {
    match a {
        Act::Close => Act::Do(crate::api::Command::CloseSettings),
        Act::Many(v) => Act::Many(v.into_iter().map(own_window).collect()),
        a => a,
    }
}

/// What a message asks of the shell (settings, the power mode, joining, files, terminals),
/// and everything else as Settings' own work.
pub fn update(st: &mut State, m: Message, cx: &Cx<'_>) -> Action {
    let run = |t: Task<Message>| Act::Run(t);
    match m {
        Message::Profile(p) => Act::Change(Change::Profile(p)),
        // The source the laptop is on is the live mode (kept for it when it is left:
        // `app::power_source`); the other is written for its next time.
        Message::SourceProfile(battery, p) if battery == cx.power.on_battery => {
            Act::Change(Change::Profile(p))
        }
        Message::SourceProfile(battery, p) => setting(
            &["power"],
            config::PowerConfig::keys(battery).0,
            toml_edit::value(p.as_str()),
        ),
        Message::SourceLight(battery, v, _) if battery == cx.power.on_battery => {
            st.source_light = None;
            Act::Change(Change::Brightness(v.clamp(0.01, 1.0)))
        }
        Message::SourceLight(battery, v, false) => {
            st.source_light = Some((battery, v));
            Act::None
        }
        Message::SourceLight(battery, _, true) => match st.source_light.take() {
            Some((b, v)) if b == battery => setting(
                &["power"],
                config::PowerConfig::keys(battery).1,
                toml_edit::value(i64::from((v * 100.0).round().clamp(1.0, 100.0) as u32)),
            ),
            _ => Act::None,
        },
        Message::SourceLights(on) => {
            // Both start from the brightness now; off: brightness is left alone again.
            let now = match cx.light {
                crate::panels::cx::Light::Backlight(v) => (v * 100.0).round().clamp(1.0, 100.0),
                _ => 100.0,
            } as i64;
            let value = || {
                if on {
                    toml_edit::value(now)
                } else {
                    toml_edit::Item::None
                }
            };
            Act::Change(Change::Settings(vec![
                config::Edit::new(&["power"], "plugged_in_brightness", value()),
                config::Edit::new(&["power"], "on_battery_brightness", value()),
            ]))
        }
        Message::Quiet(q) => {
            st.close_list(|c| matches!(c, Choice::Quiet(_)));
            let (from, to) = q.unzip();
            Act::Change(Change::Settings(vec![
                config::Edit::new(
                    &[],
                    "quiet_from",
                    toml_edit::value(from.unwrap_or_default()),
                ),
                config::Edit::new(&[], "quiet_to", toml_edit::value(to.unwrap_or_default())),
            ]))
        }
        Message::CursorSize(n) => {
            setting(&[], "cursor_size", toml_edit::value(i64::from(n)))
                .and(run(
                    Task::future(crate::hypr_settings::apply_cursor(n)).discard()
                ))
        }
        // An app's or a pop-up's place in `[notifications]`' lists, each list edited in place
        // (`config::change_list`: the user's order, names kestrel does not know and comments kept;
        // refused while the key holds a mistake).
        //
        // An app's rule is one write against the file as it is then (`config::change_lists`):
        // out of every rule list, into the chosen one. Two writes from the shell's copy left an
        // app in both lists after a quick Quiet then Off, or after one list's mistake refused
        // its half; now either all of it lands or none, said with why.
        Message::NotifyRule(name, rule) => {
            let none: Vec<String> = Vec::new();
            run(Task::perform(
                crate::disk::change_queued(move || {
                    let edit = |key: &'static str, into: bool| {
                        (
                            &["notifications"][..],
                            key,
                            &none[..],
                            toggled(name.clone(), into),
                        )
                    };
                    config::change_lists(&[edit("quiet", rule == 1), edit("muted", rule == 2)])
                }),
                Message::Done,
            ))
        }
        Message::NotifySilent(name, sound) => {
            update(st, in_list("silent", toggled(name, !sound)), cx)
        }
        Message::PickPicture => {
            let filter = crate::services::filechooser::Filter {
                name: "Pictures".into(),
                globs: vec![],
                mimes: vec!["image/png".into(), "image/jpeg".into(), "image/webp".into()],
            };
            let pics =
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join("Pictures"));
            let (req, rx) =
                crate::services::filechooser::local("Choose a picture", Some(filter), pics);
            Act::Ask(req).and(run(Task::perform(rx, |a| {
                Message::Picture(match a {
                    Ok(crate::services::filechooser::Answer::Chosen(c)) => {
                        c.paths.into_iter().next()
                    }
                    _ => None,
                })
            })))
        }
        Message::OpenFile(path) => {
            // A file not made yet is made empty (a folder, made), so it opens: by the disk
            // writer, then opened.
            run(Task::perform(
                crate::disk::run(move || {
                    let shown = path.display().to_string();
                    let made = (|| {
                        if path.exists() {
                            return Ok(());
                        }
                        if path.extension().is_none() {
                            return std::fs::create_dir_all(&path);
                        }
                        if let Some(d) = path.parent() {
                            std::fs::create_dir_all(d)?;
                        }
                        // Never over a file made meanwhile (by an editor, say).
                        match std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&path)
                        {
                            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
                            Err(_) => Ok(()),
                            // A new init.lua gets its editor's `.luarc.json`.
                            Ok(_) => {
                                crate::lua::made(&path);
                                Ok(())
                            }
                        }
                    })();
                    // Not made: said on the page (pressing Open did nothing, unsaid).
                    made.map(|()| path)
                        .map_err(|e| format!("{shown} can't be made: {e}"))
                }),
                |r| match r {
                    Some(Ok(p)) => Message::OpenMade(p),
                    Some(Err(why)) => Message::Done(Err(why)),
                    None => Message::Done(Err("not opened: the disk writer stopped".into())),
                },
            ))
        }
        Message::OpenMade(path) => Act::Dispatch(crate::services::compositor::Action::Open(
            path.to_string_lossy().into(),
        )),
        Message::FirmwareUpdate(id) => {
            // The device id is fwupd's hex: nothing else reaches the shell.
            let id: String = id.chars().filter(char::is_ascii_hexdigit).collect();
            match crate::services::defaults::in_terminal(
                &format!("sh -c 'fwupdmgr update {id}; echo; read -r -p \"Done.\" _'"),
                Some("Firmware"),
            ) {
                Ok(line) => Act::Dispatch(crate::services::compositor::Action::Exec(line)),
                Err(why) => Act::Failed("Not updated".into(), why),
            }
        }
        Message::InTerminal(cmd, title) => {
            match crate::services::defaults::in_terminal(cmd, Some(title)) {
                Ok(line) => Act::Dispatch(crate::services::compositor::Action::Exec(line)),
                Err(why) => Act::Failed("Not opened".into(), why),
            }
        }
        Message::EditorSet(e) => {
            setting(&[], "editor", toml_edit::value(e.clone())).and(run(super::said(
                "Editor not set",
                async move {
                    // settings.lua is written from config.toml either way: the live change
                    // is only for this session.
                    let live = crate::services::hyprland::set_env(&[
                        ("EDITOR", e.as_str()),
                        ("VISUAL", e.as_str()),
                    ])
                    .await;
                    crate::hypr_settings::write_lua();
                    live
                },
            )))
        }
        // At once, never asked: what the list held kept (in memory) to be undone
        // (`app::undo`).
        Message::Clear => run(Task::perform(
            async move {
                // GTK keeps them in one file; it starts a new one when it is gone.
                let f = crate::services::recent::file();
                // On a blocking thread: a task runs on the UI thread until it waits.
                tokio::task::spawn_blocking(move || {
                    let held = match std::fs::read(&f) {
                        Ok(b) => b,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                        Err(e) => return Err(e.to_string()),
                    };
                    match std::fs::remove_file(f) {
                        Ok(()) => Ok(Some(held)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                        Err(e) => Err(e.to_string()),
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::Cleared,
        )),
        Message::Cleared(r) => {
            let read = run(Task::done(Message::Done(
                r.as_ref().map(|_| ()).map_err(Clone::clone),
            )));
            match r {
                Ok(Some(held)) => {
                    Act::Undoable(crate::panels::action::Undo::RecentFiles(held)).and(read)
                }
                _ => read,
            }
        }
        Message::LookSet(which, name) => {
            st.close_list(|c| matches!(c, Choice::Look(_)));
            let key = ["font", "mono", "cursor"][usize::from(which.min(2))];
            let look = {
                let mut l = cx.config.look.clone();
                // The other font (and sizes) stay as they are in use now.
                let now = st.look.as_ref();
                if let Some((f, fs)) = now.and_then(|x| x.font_now.clone()) {
                    l.font.get_or_insert(f);
                    l.font_size.get_or_insert(fs);
                }
                if let Some((m, ms)) = now.and_then(|x| x.mono_now.clone()) {
                    l.mono.get_or_insert(m);
                    l.mono_size.get_or_insert(ms);
                }
                match which {
                    0 => l.font = Some(name.clone()),
                    1 => l.mono = Some(name.clone()),
                    _ => l.cursor = Some(name.clone()),
                }
                l
            };
            if which == 2
                && let Some(lists) = &mut st.look
            {
                lists.cursor_now = name.clone();
            }
            let size = cx.config.cursor_size.unwrap_or(24);
            setting(&["look"], key, toml_edit::value(name.clone())).and(run(Task::future(
                async move {
                    match which {
                        0 | 1 => {
                            let ((f, fs), (m, ms)) = (look.font(), look.mono());
                            crate::look::apply_fonts(f, fs, m, ms).await;
                        }
                        _ => {
                            crate::look::apply_cursor(name, size).await;
                            crate::hypr_settings::write_lua();
                        }
                    }
                },
            )
            .discard()))
        }
        // One size for both faces: the app font's, which the monospace one follows (a
        // `mono_size` set by hand is taken out, so the one row sets both).
        Message::LookSize(n) => {
            let mut l = cx.config.look.clone();
            // A size alone keeps the font in use (not kestrel's default in its place).
            let now = st.look.as_ref();
            if l.font.is_none()
                && let Some((f, _)) = now.and_then(|x| x.font_now.clone())
            {
                l.font = Some(f);
            }
            if l.mono.is_none()
                && let Some((m, _)) = now.and_then(|x| x.mono_now.clone())
            {
                l.mono = Some(m);
            }
            l.font_size = Some(n);
            l.mono_size = None;
            Act::Change(Change::Settings(vec![
                config::Edit::new(&["look"], "font_size", toml_edit::value(i64::from(n))),
                config::Edit::new(&["look"], "mono_size", toml_edit::Item::None),
            ]))
            .and(run(Task::future(async move {
                let ((f, fs), (m, ms)) = (l.font(), l.mono());
                crate::look::apply_fonts(f, fs, m, ms).await;
            })
            .discard()))
        }
        Message::Accent(a) => {
            st.accent_hue = None;
            st.accent_typed = None;
            setting(
                &[],
                "accent",
                match a {
                    Some(v) => toml_edit::value(v),
                    None => toml_edit::Item::None,
                },
            )
        }
        Message::AccentHue(h) => {
            st.accent_hue = Some(h);
            st.accent_typed = None;
            Act::None
        }
        Message::AccentHueDone => match st.accent_hue.take() {
            Some(h) => setting(&[], "accent", toml_edit::value(crate::theme::vivid_hex(h))),
            None => Act::None,
        },
        Message::AccentHex(t) => {
            let hex = crate::theme::parse_hex(&t);
            st.accent_typed = Some(t);
            match hex {
                Some(h) => setting(&[], "accent", toml_edit::value(h)),
                None => Act::None,
            }
        }
        Message::Set(table, key, v) => setting(table, key, v.item()),
        // Looked up first: a city with no place kept the last city's weather on screen.
        Message::SubmitCity => {
            let c = st.city.trim().to_string();
            if c.is_empty() {
                st.error = None;
                return setting(&[], "weather_city", toml_edit::Item::None);
            }
            st.finding_city = true;
            run(Task::perform(
                async move {
                    let found = crate::services::web::find_place(&c).await;
                    (c, found)
                },
                |(c, found)| Message::CityFound(c, found),
            ))
        }
        Message::CityFound(c, found) => {
            st.finding_city = false;
            match found {
                Ok(Some(_)) => {
                    st.error = None;
                    setting(&[], "weather_city", toml_edit::value(c))
                }
                Ok(None) => {
                    st.error = Some(format!("No place called “{c}” was found"));
                    Act::None
                }
                // Offline: kept as typed (looked up again by the weather when it can be),
                // and said.
                Err(why) => {
                    st.error = Some(format!("{why}: “{c}” is kept, not checked"));
                    setting(&[], "weather_city", toml_edit::value(c))
                }
            }
        }
        Message::Opt(m, o, v) => {
            let Some(opt) = crate::modules::MODULES
                .get(m)
                .and_then(|m| m.options.get(o))
            else {
                return Act::None;
            };
            Act::ChangeThen(
                Change::Settings(vec![config::Edit::new(
                    opt.table,
                    opt.key,
                    toml_edit::value(v),
                )]),
                Message::ReadDoc,
            )
        }
        Message::Plugin(id, on) => Act::ChangeThen(
            Change::Settings(vec![config::Edit::new(
                &["plugins", &id],
                "enabled",
                toml_edit::value(on),
            )]),
            Message::ReadPlugins,
        ),
        Message::BarMove(id, d) => {
            moved(&layout(cx), &id, d).map_or(Act::None, |l| save_layout(&l))
        }
        Message::BarSection(id, d) => {
            to_section(&layout(cx), &id, d).map_or(Act::None, |l| save_layout(&l))
        }
        Message::BarRemove(id) => {
            if st.bar_pick() == Some(id.as_str()) {
                st.shut(|r| matches!(r, Route::Module(_)));
            }
            save_layout(&removed(&layout(cx), &id))
        }
        Message::BarAddTo(lane, id) => {
            st.shut(|r| matches!(r, Route::BarAdd(_)));
            added(&layout(cx), lane, &id).map_or(Act::None, |l| save_layout(&l))
        }
        Message::BarDrop => {
            let Some(Route::Drag(id, Some((lane, to)))) = st.shut(|r| matches!(r, Route::Drag(..)))
            else {
                return Act::None;
            };
            dropped(&layout(cx), &id, lane, to).map_or(Act::None, |l| save_layout(&l))
        }
        // At once, the layout before kept to be undone (`app::undo`).
        Message::BarReset => {
            let d = crate::config::BarConfig::default();
            Act::Undoable(crate::panels::action::Undo::Config {
                said: "Bar layout reset",
                back: layout_edits(&layout(cx)),
            })
            .and(save_layout(&[d.left, d.center, d.right]))
        }
        Message::VolumeOpen(path, mount) => match mount {
            Some(m) => open_folder(m),
            None => run(Task::perform(
                crate::services::disks::mount(path),
                Message::Mounted,
            )),
        },
        Message::Mounted(r) => match r {
            Ok(m) => open_folder(m).and(run(load(Page::Storage))),
            Err(e) => {
                st.error = Some(e);
                Act::None
            }
        },
        Message::Change(c) => Act::Change(c),
        Message::Failed(what, why) => Act::Failed(what.to_string(), why),
        Message::Batch(v) => Act::Many(v.into_iter().map(|m| update(st, m, cx)).collect()),
        // The Settings window, not a panel (Settings is no panel).
        Message::Close => Act::Do(crate::api::Command::CloseSettings),
        Message::OpenWallpaper => Act::Do(crate::api::Command::toggle(
            crate::panels::PanelKind::Wallpaper,
        )),
        Message::Desk(p) => Act::Do(crate::api::Command::Open(crate::api::Route::Desk(p))),
        Message::Copy(text) => {
            run(Task::future(crate::panels::clipboard::copy_text_logged(text)).discard())
        }
        m => run(own(st, m, cx)),
    }
}
