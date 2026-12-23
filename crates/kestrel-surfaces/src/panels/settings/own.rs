//! Settings' own work: its state and its tasks.

#![deny(clippy::disallowed_methods)]

use super::*;

/// Settings' own work: its state and its tasks (what needs the shell is in `update`).
pub(super) fn own(st: &mut State, m: Message, cx: &Cx<'_>) -> Task<Message> {
    match m {
        // Said on the island by `update` (Act::Failed): never Settings' own work.
        Message::Failed(..) => {}
        Message::Page(p) => return arrive(st, p, false),
        // From outside (a bar item, `kestrel settings <page>`): the window may be opening
        // now, so the page is its first frame's, read as it shows.
        Message::Show(p) => {
            st.arriving = None;
            st.seed(p);
            return shown(st);
        }
        Message::Pick(p) => return arrive(st, p, true),
        Message::Arrived(p) => {
            if let Some((q, seed)) = st.arriving
                && q == p
            {
                st.arriving = None;
                if seed {
                    st.seed(p);
                } else {
                    st.to(p);
                }
            }
        }
        Message::About(a, h) => {
            st.about = Some(a);
            st.health = h;
        }
        Message::Time(t) => st.time = Some(t),
        Message::Ntp(on) => {
            if let Some(t) = &mut st.time {
                t.ntp = on;
            }
            return Task::perform(crate::services::timedate::set_ntp(on), Message::Done);
        }
        Message::ZonesOpen(open) => {
            list(st, Choice::Zone, open);
            st.zone_query.clear();
        }
        Message::ZoneQuery(q) => st.zone_query = q,
        Message::Zone(z) => {
            list(st, Choice::Zone, false);
            if let Some(t) = &mut st.time {
                t.timezone = z.clone();
            }
            return Task::perform(crate::services::timedate::set_timezone(z), |r| {
                Message::Done(r)
            });
        }
        Message::Hypr(v) => {
            st.hypr_read = true;
            st.hypr.extend(v);
        }
        Message::HyprSet(o, v, save) => {
            st.hypr.insert(o.option, v.clone());
            // `save` queues the file change now, in the order the choices were made.
            return if save {
                super::said("Setting not applied", crate::hypr_settings::save(o, v))
            } else {
                super::said("Setting not applied", crate::hypr_settings::apply(o, v))
            };
        }
        Message::HyprKeep(o) => {
            if let Some(v) = st.hypr.get(o.option).cloned() {
                return super::said("Setting not kept", crate::hypr_settings::save(o, v));
            }
        }
        Message::LayoutsOpen(open) => {
            list(st, Choice::Layout, open);
            st.layout_query.clear();
        }
        Message::LayoutQuery(q) => st.layout_query = q,
        Message::Xkb(k, v) => {
            let o = crate::hypr_settings::KB_OPTIONS;
            let now = st
                .hypr
                .get(o.option)
                .map(crate::hypr_settings::Value::as_str)
                .unwrap_or_default();
            let new = crate::hypr_settings::xkb_with(&now, &crate::hypr_settings::XKB[k], &v);
            let v = crate::hypr_settings::Value::Str(new);
            st.hypr.insert(o.option, v.clone());
            return super::said(
                "Keyboard option not changed",
                crate::hypr_settings::save(o, v),
            );
        }
        Message::Defaults(apps, now) => {
            st.apps = apps;
            st.defaults = now;
        }
        Message::DefaultOpen(k) => match k {
            Some(k) => st.open_list(Choice::Default(k)),
            None => st.close_list(|c| matches!(c, Choice::Default(_))),
        },
        Message::Power(c) => st.charging = c,
        Message::Charging(c) => {
            if let Some((_, now)) = &mut st.charging {
                *now = c;
            }
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || crate::services::power::set_charging(c))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                },
                Message::Done,
            );
        }
        Message::Displays(read) => match read {
            Ok(d) => {
                st.displays_why = None;
                if st.pending.is_none() {
                    st.kept = d.clone();
                    st.displays = d;
                }
            }
            // What is shown stays (a read that failed is not "no screens").
            Err(why) => st.displays_why = Some(why),
        },
        Message::ModeOpen(i) => match i {
            Some(i) => st.open_list(Choice::Mode(i)),
            None => st.close_list(|c| matches!(c, Choice::Mode(_))),
        },
        Message::Display(i, change) => return change_display(st, i, change),
        Message::DisplayKeep => {
            st.pending = None;
            st.kept = st.displays.clone();
            let all = st.displays.clone();
            return Task::perform(
                crate::disk::change(move || crate::services::displays::save(&all)),
                Message::Done,
            );
        }
        Message::DisplayRevert => return revert_displays(st),
        Message::DisplayTimeout(n) => {
            if st.pending.is_some_and(|(p, _)| p == n) {
                return revert_displays(st);
            }
        }
        Message::DisplayTick => {}
        Message::Startup(list, apps) => {
            st.startup = list;
            if !apps.is_empty() {
                st.apps = apps;
            }
        }
        Message::StartupOn(id, on) => {
            if let Some(e) = st.startup.iter_mut().find(|e| e.id == id) {
                e.enabled = on;
            }
            return startup_job(move || crate::services::autostart::set_enabled(&id, on));
        }
        Message::StartupRemove(id) => {
            st.startup.retain(|e| e.id != id);
            return startup_job(move || crate::services::autostart::remove(&id));
        }
        Message::StartupAddOpen(open) => {
            list(st, Choice::Startup, open);
            st.startup_query.clear();
        }
        Message::StartupQuery(q) => st.startup_query = q,
        Message::Updates(v) => st.updates = Some(v),
        Message::CheckUpdates => {
            st.updates = None;
            return load(Page::Updates);
        }
        Message::UsageWeek(w) => {
            st.usage_week = w;
            return Task::none();
        }
        Message::Volumes(v) => {
            // udisks not answering is said in the page, never shown as no drives.
            match v {
                Ok(v) => {
                    st.volumes = v;
                    st.volumes_why = None;
                }
                Err(why) => {
                    log::error!("settings: the drives can't be listed: {why}");
                    st.volumes.clear();
                    st.volumes_why = Some(format!("The drives can’t be listed: {why}"));
                }
            }
            // The home folder's use: measured only while Storage is shown (never by the preload),
            // again when the last count is over five minutes old.
            let stale = st
                .measured
                .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(300));
            if st.page() == Page::Storage && stale && !st.measuring {
                st.measuring = true;
                let home = std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_default();
                return Task::perform(crate::services::disks::usage(home), |(t, v)| {
                    Message::Usage(t, v)
                });
            }
        }
        Message::Usage(total, items) => {
            st.measuring = false;
            st.measured = Some(std::time::Instant::now());
            st.usage = Some((total, items));
        }
        Message::Account(a) => st.account = Some(a),
        Message::FullName(t) => match t {
            Some(t) => st.put(Route::FullName(t)),
            None => {
                st.shut(|r| matches!(r, Route::FullName(_)));
            }
        },
        Message::Picture(p) => {
            if let Some(p) = p {
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || set_face(&p))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::Done,
                );
            }
        }
        Message::FullNameSubmit => {
            if let Some(Route::FullName(n)) = st.shut(|r| matches!(r, Route::FullName(_))) {
                return Task::perform(crate::services::about::set_full_name(n), |r| {
                    Message::Done(r)
                });
            }
        }
        Message::VolumeEject(path, drive) => {
            return Task::perform(crate::services::disks::eject(path, drive), |r| {
                Message::Done(r)
            });
        }
        Message::StartupAdd(id) => {
            list(st, Choice::Startup, false);
            return startup_job(move || {
                let f = crate::services::apps::desktop_file(&id).ok_or("app not found")?;
                crate::services::autostart::add(&f)
            });
        }
        Message::Rename(t) => match t {
            Some(t) => st.put(Route::Rename(t)),
            None => {
                st.shut(|r| matches!(r, Route::Rename(_)));
            }
        },
        Message::RenameSubmit => {
            if let Some(Route::Rename(name)) = st.shut(|r| matches!(r, Route::Rename(_)))
                && !name.trim().is_empty()
            {
                return Task::perform(crate::services::about::rename(name), Message::Done);
            }
        }
        Message::QuietOpen(w) => match w {
            Some(w) => st.open_list(Choice::Quiet(w)),
            None => st.close_list(|c| matches!(c, Choice::Quiet(_))),
        },
        Message::Binds(b, kept) => {
            st.binds = b;
            if let Some(kept) = kept {
                st.custom = kept;
            }
        }
        Message::Record(on) => {
            st.recording = on;
            st.rebinding = None;
            if on {
                st.new_keys = None;
            }
        }
        Message::Rebind(old) => {
            st.recording = true;
            st.error = None;
            st.rebinding = Some(old);
        }
        Message::Recorded(k) => {
            st.recording = false;
            if let Some(old) = st.rebinding.take() {
                if let Some(what) = taken_by(st, &k) {
                    st.error = Some(format!("{k} is already {what}"));
                    return Task::none();
                }
                return Task::perform(crate::hypr_settings::rebind(old, k), Message::Done);
            }
            st.new_keys = Some(k);
        }
        Message::NewName(t) => st.new_name = t,
        Message::NewCommand(t) => st.new_command = t,
        Message::AddShortcut => {
            if let Some(keys) = st.new_keys.take()
                && !st.new_command.trim().is_empty()
            {
                let sc = crate::hypr_settings::Shortcut {
                    keys,
                    name: if st.new_name.trim().is_empty() {
                        st.new_command.trim().to_string()
                    } else {
                        st.new_name.trim().to_string()
                    },
                    command: st.new_command.trim().to_string(),
                };
                st.new_name.clear();
                st.new_command.clear();
                // Its file change is queued now; read back once Hyprland has it.
                return super::load::read_binds(crate::hypr_settings::add_shortcut(sc));
            }
        }
        Message::AddSuggested(n) => {
            if let Some(sc) = crate::hypr_settings::suggested(n) {
                return super::load::read_binds(crate::hypr_settings::add_shortcut(sc));
            }
        }
        Message::RemoveShortcut(keys) => {
            st.custom.retain(|c| c.keys != keys);
            return super::load::read_binds(crate::hypr_settings::remove_shortcut(keys));
        }
        Message::TextScale(f) => {
            st.text_scale = Some(f);
            return Task::future(crate::hypr_settings::set_text_scale(f)).discard();
        }
        Message::TextScaleRead(f) => st.text_scale = Some(f),
        Message::NetRead(primary, hot) => {
            let (now, ip) = match primary {
                Some((path, name, ip)) => (Some((path, name)), ip),
                None => (None, Default::default()),
            };
            // What is being typed stays, unless the connection changed or it was saved as is.
            if st.ip_for != now || st.ip_edit == IpEdit::from(&st.ip_saved) {
                st.ip_edit = IpEdit::from(&ip);
            }
            st.ip_for = now;
            st.ip_saved = ip;
            if hot.is_none() && st.hotspot_edit.0.is_empty() {
                st.hotspot_edit = (hostname(), new_password());
            }
            st.hotspot = hot;
        }
        Message::IpEdit(e) => st.ip_edit = e,
        Message::IpApply => {
            let Some((path, _)) = st.ip_for.clone() else {
                return Task::none();
            };
            let ip = st.ip_edit.settings();
            if let Err(e) = crate::services::network::check_ip(&ip) {
                st.error = Some(e);
                return Task::none();
            }
            st.error = None;
            return Task::perform(
                crate::services::network::try_command(crate::services::network::Command::SetIp(
                    path, ip,
                )),
                Message::Done,
            );
        }
        Message::HotspotEdit(n, p) => st.hotspot_edit = (n, p),
        Message::HotspotOn(on) => {
            let (name, pass) = st.hotspot_edit.clone();
            let cmd = if on {
                if name.trim().is_empty() || pass.chars().count() < 8 {
                    st.error = Some("The password needs at least 8 characters".into());
                    return Task::none();
                }
                crate::services::network::Command::Hotspot(Some((name.trim().to_string(), pass)))
            } else {
                crate::services::network::Command::Hotspot(None)
            };
            st.error = None;
            return Task::perform(crate::services::network::try_command(cmd), |r| {
                Message::Done(r)
            });
        }
        Message::Terminals(t, ts, es) => {
            st.terminal = t;
            st.terminals = ts;
            st.editors = es;
        }
        Message::Regions(r, now) => {
            st.regions = r;
            st.region_now = now;
        }
        Message::RegionOpen(open) => {
            list(st, Choice::Region, open);
            st.region_query.clear();
        }
        Message::RegionQuery(q) => st.region_query = q,
        Message::RegionSet(r) => {
            list(st, Choice::Region, false);
            return Task::perform(crate::services::region::set(r), Message::Done);
        }
        Message::RegionReset => {
            list(st, Choice::Region, false);
            return Task::perform(crate::services::region::reset(), Message::Done);
        }
        Message::Pointers(d, sp) => {
            st.pointers = d;
            st.device_speeds = sp;
        }
        Message::DeviceSpeed(name, v, keep) => {
            let d = crate::hypr_settings::DeviceSpeed {
                name: name.clone(),
                sensitivity: v,
            };
            match st.device_speeds.iter_mut().find(|x| x.name == name) {
                Some(x) => x.sensitivity = v,
                None => st.device_speeds.push(d.clone()),
            }
            return super::said(
                "Pointer speed not changed",
                crate::hypr_settings::set_device_speed(d, keep),
            );
        }
        Message::Mono(m) => st.mono = m,
        Message::MonoSet(on) => {
            st.mono = Some(on);
            return super::said(
                "Mono sound not changed",
                crate::services::audio::set_mono(on),
            );
        }
        Message::SpeakerTest => {
            st.speaker_test = true;
            return Task::perform(crate::services::sounds::speaker_test(), |()| {
                Message::SpeakerDone
            });
        }
        Message::SpeakerDone => st.speaker_test = false,
        Message::MicTest => {
            st.mic_test = 1;
            return Task::perform(crate::services::sounds::mic_record(MIC_TEST_SECS), |r| {
                Message::MicRecorded(r)
            });
        }
        Message::MicRecorded(r) => {
            let pcm = match r {
                Ok(p) => p,
                Err(e) => {
                    st.mic_test = 0;
                    st.error = Some(e);
                    return Task::none();
                }
            };
            st.mic_test = 2;
            return Task::perform(crate::services::sounds::mic_playback(pcm), |()| {
                Message::MicDone
            });
        }
        Message::MicDone => st.mic_test = 0,
        Message::AlertPlay => {
            let v = cx.config.sound.alert_volume();
            return Task::future(async move {
                crate::services::sounds::play_now(crate::services::sounds::MESSAGE, v).await;
            })
            .discard();
        }
        Message::Restart => {
            if !st.restart_armed {
                st.restart_armed = true;
                return Task::none();
            }
            st.restart_armed = false;
            return Task::future(async {
                if let Err(e) = crate::services::systemd::restart_user_unit("kestrel.service").await
                {
                    log::warn!("restart: {e}");
                }
            })
            .discard();
        }
        Message::Firmware(v) => {
            st.firmware = Some(v);
            st.firmware_checking = false;
        }
        Message::CheckFirmware => {
            st.firmware_checking = true;
            return Task::perform(crate::services::updates::firmware(), |v| {
                Message::Firmware(v)
            });
        }
        Message::TerminalSet(id) => {
            st.terminal = Some(id.clone());
            return Task::perform(
                crate::disk::change(move || crate::services::defaults::set_terminal(&id)),
                Message::Done,
            );
        }
        Message::Privacy(r, d) => st.privacy = Some((r, d)),
        Message::RememberRecent(on) => {
            if let Some(p) = &mut st.privacy {
                p.0 = on;
            }
            return super::said(
                "Recent files not changed",
                gsettings_privacy(
                    "remember-recent-files",
                    crate::services::gsettings::Set::Bool(on),
                ),
            );
        }
        Message::RecentDays(d) => {
            if let Some(p) = &mut st.privacy {
                p.1 = d;
            }
            return super::said(
                "Recent files not changed",
                gsettings_privacy(
                    "recent-files-max-age",
                    crate::services::gsettings::Set::Int(i64::from(d)),
                ),
            );
        }
        Message::Look(l) => st.look = Some(l),
        Message::LookOpen(which) => {
            match which {
                Some(w) => st.open_list(Choice::Look(w)),
                None => st.close_list(|c| matches!(c, Choice::Look(_))),
            }
            st.look_query.clear();
        }
        Message::LookQuery(q) => st.look_query = q,
        Message::Lid(l) => st.lid = l,
        Message::LowBattery(l) => st.low = l,
        Message::LowSet(warn, action) => {
            if let Some(l) = &mut st.low {
                l.warn_at = warn;
                l.action = action.clone();
            }
            return Task::perform(
                async move { crate::services::power::set_low_battery(warn, &action).await },
                Message::Done,
            );
        }
        Message::LidSet(l) => {
            // Shown at once; logind is changed once the password is given (or it reads back).
            st.lid = Some(l);
            return Task::perform(crate::services::power::set_lid(l), Message::Done);
        }
        Message::Rules(r, a) => {
            // A rule opened before the saved ones were read (from the switcher): its saved
            // form, if it has one.
            let saved = st
                .rule_edit()
                .and_then(|e| r.iter().find(|x| x.class == e.class))
                .cloned();
            if let Some(saved) = saved {
                st.put(Route::Rule(saved));
            }
            st.rules = r;
            st.rule_apps = a;
        }
        Message::RulePick(q) => {
            st.shut(|r| matches!(r, Route::Rule(_)));
            match q {
                Some(q) => st.put(Route::RuleApp(q)),
                None => {
                    st.shut(|r| matches!(r, Route::RuleApp(_)));
                }
            }
        }
        Message::RuleOpen(class) => {
            st.shut(|r| matches!(r, Route::RuleApp(_)));
            match class {
                Some(c) => {
                    let rule = st.rules.iter().find(|r| r.class == c).cloned().unwrap_or(
                        crate::hypr_settings::WindowRule {
                            class: c,
                            ..Default::default()
                        },
                    );
                    st.put(Route::Rule(rule));
                }
                None => {
                    st.shut(|r| matches!(r, Route::Rule(_)));
                }
            }
        }
        Message::RuleSet(r) => {
            match st.rules.iter_mut().find(|x| x.class == r.class) {
                Some(x) => *x = r.clone(),
                None => st.rules.push(r.clone()),
            }
            st.put(Route::Rule(r.clone()));
            return super::said(
                "Window rule not changed",
                crate::hypr_settings::set_window_rule(r),
            );
        }
        Message::RuleRemove(class) => {
            st.rules.retain(|r| r.class != class);
            st.shut(|r| matches!(r, Route::Rule(_)));
            return super::said(
                "Window rule not removed",
                crate::hypr_settings::remove_window_rule(class),
            );
        }
        Message::DefaultSet(k, id) => {
            st.close_list(|c| matches!(c, Choice::Default(_)));
            if let Some(slot) = st.defaults.get_mut(k) {
                *slot = Some(id.clone());
            }
            return Task::perform(
                crate::disk::change(move || {
                    crate::services::defaults::set(&crate::services::defaults::KINDS[k], &id)
                }),
                Message::Done,
            );
        }
        Message::LayoutAdd(code) => return change_layouts(st, code, true),
        Message::LayoutRemove(code) => return change_layouts(st, code, false),
        Message::Done(r) => {
            st.error = r.err();
            return load(st.page());
        }
        Message::Query(q) => {
            // The first letter typed reads the quick system pages, so their settings are found.
            let first = st.query().is_empty() && !q.is_empty();
            if q.is_empty() {
                st.shut(|r| matches!(r, Route::Search(_)));
            } else {
                st.put(Route::Search(q));
            }
            if first {
                return Task::batch([
                    load(Page::Keyboard),
                    load(Page::Mouse),
                    load(Page::Windows),
                    load(Page::Access),
                    load(Page::Power),
                    load(Page::DateTime),
                    load(Page::Displays),
                    load(Page::Privacy),
                    load(Page::Agents),
                ]);
            }
        }
        Message::City(c) => st.city = c,
        Message::Typed(path, t) => {
            st.typed.insert(path, t);
        }
        Message::TypedDone(path) => {
            st.typed.remove(&path);
        }
        Message::OpenKey(k) => match k {
            Some(k) => st.open_list(Choice::Key(k)),
            None => st.close_list(|c| matches!(c, Choice::Key(_))),
        },
        Message::AgentFolders(f) => st.agent_folders = Some(f),
        Message::AgentSetup => {
            return Task::perform(crate::disk::run(crate::agent_setup::setup_all), |r| {
                let (lines, ok) = r.unwrap_or_else(|| {
                    (vec!["not connected: the disk writer stopped".into()], false)
                });
                Message::AgentSetupDone(lines, ok)
            });
        }
        Message::AgentSetupDone(lines, ok) => {
            st.error = (!ok).then(|| lines.join("\n"));
            return load(Page::Agents);
        }
        Message::EntryOpen(array, id) => {
            let e = command::entries_of(array);
            let values = id
                .as_ref()
                .and_then(|id| {
                    command::entries(cx, e)
                        .into_iter()
                        .find(|v| v.first() == Some(id))
                })
                .unwrap_or_else(|| vec![String::new(); e.fields.len()]);
            st.put(Route::Entry((e.array, id, values)));
        }
        Message::EntryField(i, t) => {
            if let Some(Route::Entry((_, _, v))) = st.nav.find_mut(|r| matches!(r, Route::Entry(_)))
                && let Some(slot) = v.get_mut(i)
            {
                *slot = t;
            }
        }
        Message::EntryCancel => {
            st.shut(|r| matches!(r, Route::Entry(_)));
        }
        Message::EntrySave => {
            let Some((array, was, values)) = st.entry_edit().cloned() else {
                return Task::none();
            };
            let e = command::entries_of(array);
            let id = values
                .first()
                .map(|v| v.trim().to_string())
                .unwrap_or_default();
            if id.is_empty() {
                return Task::none();
            }
            let table = command::table_of(e, &values);
            let (field, want) = (e.id, id.clone());
            let taken = e.taken(&id);
            let present = move |c: &crate::config::Config| {
                if array == command::QUICKLINKS.array {
                    c.quicklinks.iter().any(|q| q.key == want)
                } else {
                    c.snippets.iter().any(|n| n.name == want)
                }
            };
            // One edit: a new entry, or the one opened (renamed in its place); refused when
            // another has the name, the file then as it was.
            return Task::perform(
                crate::disk::change_queued(move || {
                    crate::config::save_named_entry(
                        array,
                        field,
                        was.as_deref(),
                        &id,
                        table,
                        &taken,
                        present,
                    )
                }),
                Message::EntryDone,
            );
        }
        Message::EntryRemove(array, id) => {
            let field = command::entries_of(array).id;
            if st
                .entry_edit()
                .is_some_and(|(a, was, _)| *a == array && was.as_deref() == Some(id.as_str()))
            {
                st.shut(|r| matches!(r, Route::Entry(_)));
            }
            return Task::perform(
                crate::disk::change_queued(move || {
                    crate::config::change_entry(array, field, &id, None, |_| true)
                }),
                Message::EntryDone,
            );
        }
        Message::ListEdit(table, key, unset, edit) => {
            return Task::perform(
                crate::disk::change_queued(move || {
                    crate::config::change_list(table, key, &unset, edit)
                }),
                Message::Done,
            );
        }
        Message::EntryDone(r) => match r {
            Ok(()) => {
                st.shut(|r| matches!(r, Route::Entry(_)));
                st.error = None;
            }
            // Kept open, as typed, with why (a mistake elsewhere in the list: "fix it first").
            Err(why) => st.error = Some(why),
        },
        Message::Back => return back(st),
        // Asked of the shell: see `update`.
        Message::Profile(..)
        | Message::SourceProfile(..)
        | Message::SourceLight(..)
        | Message::SourceLights(..)
        | Message::Quiet(..)
        | Message::CursorSize(..)
        | Message::NotifyRule(..)
        | Message::PickPicture
        | Message::OpenFile(..)
        | Message::OpenMade(..)
        | Message::FirmwareUpdate(..)
        | Message::InTerminal(..)
        | Message::EditorSet(..)
        | Message::Clear
        | Message::Cleared(_)
        | Message::LookSet(..)
        | Message::LookSize(..)
        | Message::Accent(..)
        | Message::AccentHue(..)
        | Message::AccentHueDone
        | Message::AccentHex(..)
        | Message::NotifySilent(..)
        | Message::Set(..)
        | Message::SubmitCity
        | Message::CityFound(..)
        | Message::Opt(..)
        | Message::Plugin(..)
        | Message::BarMove(..)
        | Message::BarSection(..)
        | Message::BarRemove(..)
        | Message::BarAddTo(..)
        | Message::BarDrop
        | Message::BarReset
        | Message::VolumeOpen(..)
        | Message::Mounted(..)
        | Message::Copy(..)
        | Message::Change(..)
        | Message::Batch(..)
        | Message::Close
        | Message::OpenWallpaper
        | Message::Desk(..) => {}
        Message::BarPick(id) => match id {
            Some(id) => st.put(Route::Module(id)),
            None => {
                st.shut(|r| matches!(r, Route::Module(_)));
            }
        },
        Message::BarDrag(id) => st.put(Route::Drag(id, None)),
        Message::BarOver(lane, at) => {
            if let Some(Route::Drag(_, to)) = st.nav.find_mut(|r| matches!(r, Route::Drag(..))) {
                *to = Some((lane, at));
            }
        }
        Message::BarAddOpen(lane) => match lane {
            Some(lane) => st.put(Route::BarAdd(lane)),
            None => {
                st.shut(|r| matches!(r, Route::BarAdd(_)));
            }
        },
        Message::ReadDoc | Message::ReadPlugins => return read_doc(),
        Message::Doc(Ok((doc, plugins))) => {
            st.doc = doc;
            st.doc_why = None;
            st.plugins = plugins;
        }
        Message::Doc(Err(why)) => {
            log::error!("settings: {why}");
            st.doc = toml::Table::new();
            st.doc_why = Some(why);
        }
    }
    Task::none()
}

/// The page on top of the back stack is shown: a change that did not happen there is not said
/// on another, an armed Forget or Restart asks again (left armed, it fired on the next visit's
/// first press), and the page reads what it shows. Each page starts at its top: its scroll is
/// its own (`view::core_window`).
/// Page `p` asked for (from the sidebar: `seed`): read first, shown when its reads are in or at
/// `ARRIVE`, whichever is first (a slow read still shows the page, its own glyph where the
/// read goes); the page shown until then stays.
fn arrive(st: &mut State, p: Page, seed: bool) -> Task<Message> {
    st.error = None;
    disarm(st);
    st.arriving = Some((p, seed));
    Task::batch([
        load(p).chain(Task::done(Message::Arrived(p))),
        Task::future(async move {
            tokio::time::sleep(ARRIVE).await;
            Message::Arrived(p)
        }),
    ])
}

/// The longest a page asked for waits for its reads before it shows: under what reads as
/// instant (100 ms), so a read that is quick (they take a few ms) is never seen arriving.
const ARRIVE: std::time::Duration = std::time::Duration::from_millis(100);

fn shown(st: &mut State) -> Task<Message> {
    st.error = None;
    disarm(st);
    load(st.page())
}

/// One level back (Esc, a sub-page's ‹; DESIGN-v2 §4): what was opened last goes (a list, a name
/// or a form being typed, a card dragged, the search), else the page to the one under it. With
/// only the page left the window stays (a window, not a panel).
fn back(st: &mut State) -> Task<Message> {
    match st.nav.pop() {
        Some(Route::Page(_)) => shown(st),
        _ => Task::none(),
    }
}

/// List `c` opened, or closed.
fn list(st: &mut State, c: Choice, open: bool) {
    if open {
        st.open_list(c);
    } else {
        st.close_list(|x| *x == c);
    }
}

/// Every button pressed once to arm it asks again (a page left, Escape).
pub(super) fn disarm(st: &mut State) {
    st.restart_armed = false;
}
