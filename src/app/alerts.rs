//! What the shell says, around its one door (`app::say`): the notifications server's events,
//! what kestrel's own notices are about and when they hold, the island's card, its pop-up and
//! flash held and expired, and what was copied.

use super::*;

impl App {
    /// The notifications server's events: an app's notification is said as any other thing
    /// (`Said::App`, its app's rules in `App::news`); one closed (by its app, or kestrel's own
    /// taken away by what it was about) goes from the list and its banner.
    pub(crate) fn notify(&mut self, e: notifications::Event) {
        match e {
            notifications::Event::Added(n) => {
                self.say(Said::App(n));
            }
            notifications::Event::Closed(id) => {
                self.notes.list.retain(|n| n.id != id);
                self.notes.passing.retain(|n| n.id != id);
                self.toasts.retain(|t| t.id != id);
                self.notes_changed();
                self.settle_toasts();
            }
        }
    }

    /// A notification event as it comes: a new one (or an update) first has its icon and
    /// picture prepared off the UI thread, then shows (`notify`), so its banner's first frame
    /// is complete and nothing is read from disk while it is drawn; one closed meanwhile never
    /// shows.
    pub(crate) fn notification(&mut self, e: notifications::Event) -> Task<Message> {
        match e {
            notifications::Event::Added(n) => {
                self.notes.seq += 1;
                let seq = self.notes.seq;
                self.notes.pending.insert(n.id, seq);
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            crate::panels::notifications::warm(&n);
                            n
                        })
                        .await
                        .ok()
                    },
                    move |n| match n {
                        Some(n) => Message::NotificationReady(seq, n),
                        None => Message::Tick,
                    },
                )
            }
            notifications::Event::Closed(id) => {
                self.notes.pending.remove(&id);
                self.notify(notifications::Event::Closed(id));
                Task::none()
            }
        }
    }

    /// After every change to the list, however it came (an app, a panel, the 50 limit): the
    /// panel forgets what was about ones now gone, and the server is told which ids are still
    /// shown, so a new one never reuses them.
    pub(super) fn notes_changed(&mut self) {
        self.panels.notifications.keep(&self.notes.list);
        notifications::shown(
            self.notes
                .list
                .iter()
                .chain(&self.notes.passing)
                .map(|n| n.id)
                .chain(self.toasts.iter().map(|t| t.id)),
        );
    }

    /// A change to the list asked by a panel or a banner (`panels::action::Note`).
    pub(crate) fn note(&mut self, n: crate::panels::action::Note) -> Task<Message> {
        use crate::panels::action::Note;
        let task = match n {
            Note::Dismiss(id) => self.dismiss_notes(|n| n.id == id),
            Note::DismissMany(ids) => self.dismiss_notes(|n| ids.contains(&n.id)),
            // What the list shows (`notifications::listed`): the history stays, to be found, and
            // an agent's notice goes with its state.
            Note::ClearAll => self.dismiss_notes(panels::notifications::listed),
            // Kestrel's own entries: open a file or folder, copy it, or save a copied picture.
            Note::Invoke(id, key) if key.starts_with("kestrel-") => {
                self.toasts.retain(|t| t.id != id);
                self.own_action(id, &key)
            }
            Note::Activate(id) => self.activate_note(id),
            // Answering in place: on the Desk's card, where its field opens; pressed on a banner
            // (which takes no keyboard), the Desk opens on the messages, the banner gone.
            Note::Replying(id) => {
                let desk_open = self
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == panels::PanelKind::Desk);
                if desk_open {
                    Task::none()
                } else {
                    self.toasts.retain(|t| t.id != id);
                    Task::done(Message::Command(crate::api::Command::Open(
                        crate::api::Route::Desk(panels::desk::DeskPage::Notifications),
                    )))
                }
            }
            // Sent to its app alone, and taken from the list (KDE closes a message answered).
            Note::Reply(id, text) => {
                let sender = self
                    .notes
                    .list
                    .iter()
                    .chain(&self.notes.passing)
                    .find(|n| n.id == id)
                    .map(|n| n.sender.clone())
                    .unwrap_or_default();
                self.notes.list.retain(|n| n.id != id);
                self.notes.passing.retain(|n| n.id != id);
                self.toasts.retain(|t| t.id != id);
                Task::future(notifications::reply(id, sender, text)).discard()
            }
            // A resident one stays in the list (the spec's `resident` hint); its banner goes.
            Note::Invoke(id, key) => {
                let resident = self
                    .notes
                    .list
                    .iter()
                    .chain(&self.notes.passing)
                    .any(|n| n.id == id && n.resident);
                if !resident {
                    self.notes.list.retain(|n| n.id != id);
                    self.notes.passing.retain(|n| n.id != id);
                }
                self.toasts.retain(|t| t.id != id);
                Task::future(notifications::invoke(id, key, resident)).discard()
            }
            Note::HideBanner(id) => {
                self.toasts.retain(|t| t.id != id);
                Task::none()
            }
            // Set from a notification (as macOS, Windows and DMS offer it on the card): the
            // config's per-app lists, as Settings writes them; turned off, its banners go now.
            // Off for a while (3: an hour, 4: until tomorrow morning) is kept with the shell's
            // state, as a timed Do not disturb is, and lapses by itself (`lapse_mutes`); any
            // other choice ends it.
            Note::AppRule(app, rule) => {
                let until = match rule {
                    3 => Some(unix_now() + 3600),
                    4 => match super::change::dnd_until(u64::MAX) {
                        Some(t) => Some(t),
                        None => {
                            log::error!("notifications: tomorrow 7:00 has no local time");
                            return Task::done(Message::Failed(
                                "Not muted".into(),
                                "tomorrow 7:00 has no local time".into(),
                            ));
                        }
                    },
                    _ => None,
                };
                crate::state::update(|s| match until {
                    Some(t) => {
                        s.muted_until.insert(app.clone(), t);
                    }
                    None => {
                        s.muted_until.remove(&app);
                    }
                });
                let rules = &self.config.notifications;
                let without = |l: &[String]| -> Vec<String> {
                    l.iter().filter(|a| **a != app).cloned().collect()
                };
                let (mut muted, mut quiet) = (without(&rules.muted), without(&rules.quiet));
                match rule {
                    1 => quiet.push(app.clone()),
                    2 => muted.push(app.clone()),
                    _ => {}
                }
                if rule > 0 {
                    let ids: Vec<u32> = self
                        .notes
                        .list
                        .iter()
                        .chain(&self.notes.passing)
                        .filter(|n| n.app == app)
                        .map(|n| n.id)
                        .collect();
                    self.toasts.retain(|t| !ids.contains(&t.id));
                }
                self.change(crate::panels::action::Change::Settings(vec![
                    crate::config::Edit::new(
                        &["notifications"],
                        "muted",
                        crate::config::list(&muted),
                    ),
                    crate::config::Edit::new(
                        &["notifications"],
                        "quiet",
                        crate::config::list(&quiet),
                    ),
                ]))
            }
            // The last dismissal undone (the one undo stack's: `app::undo`).
            Note::Restore => self.undo_dismissal(),
            // Let through Do not disturb by name (POWER-USERS U5), as Settings writes the
            // per-app lists.
            Note::Through(app, on) => {
                let mut through: Vec<String> = self
                    .config
                    .notifications
                    .through
                    .iter()
                    .filter(|a| **a != app)
                    .cloned()
                    .collect();
                if on {
                    through.push(app);
                }
                self.change(crate::panels::action::Change::Settings(vec![
                    crate::config::Edit::new(
                        &["notifications"],
                        "through",
                        crate::config::list(&through),
                    ),
                ]))
            }
            Note::HoldBanner(id, on) => {
                if on {
                    self.toast_hover = Some(id);
                } else if self.toast_hover == Some(id) {
                    self.toast_hover = None;
                    // Its time starts again in full once the pointer leaves (DMS restarts it).
                    if let Some(t) = self.toasts.iter_mut().find(|t| t.id == id) {
                        t.until = Instant::now() + t.secs;
                    }
                }
                Task::none()
            }
        };
        self.notes_changed();
        // The last one gone while the list is open: the list closes (`app::update`).
        task
    }

    /// `kestrel notification act|dismiss|restore` (makoctl's invoke, dismiss and restore): on
    /// the newest banner, or the newest notification in the list when no banner shows. With
    /// nothing to act on, the island says so.
    pub(crate) fn notification_command(&mut self, what: crate::api::Notify) -> Task<Message> {
        use crate::api::Notify;
        use crate::panels::action::Note;
        // The banner showing, else the last one shown if it came in the last few seconds (it
        // just went); never an older one the user may not have seen (CRITIQUE A6).
        let banner = self.toasts.last().map(|t| t.id).or_else(|| {
            self.toast_last.filter(|id| {
                self.notes
                    .list
                    .iter()
                    .find(|n| n.id == *id)
                    .is_some_and(|n| n.time.elapsed().is_ok_and(|d| d <= JUST_SHOWN))
            })
        });
        // The newest in the list (an update keeps its place there, with its new time); with
        // `off_screen`, of those with no banner showing.
        let newest = |app: &App, off_screen: bool| {
            app.notes
                .list
                .iter()
                .filter(|n| !off_screen || !app.toasts.iter().any(|t| t.id == n.id))
                .max_by_key(|n| n.time)
                .map(|n| n.id)
        };
        let note = match what {
            Notify::Act => match banner.and_then(|id| self.shown_note(id)) {
                Some(n) => Some(crate::panels::notifications::pressed(n)),
                None => return self.no_notification("No banner"),
            },
            Notify::Dismiss => match banner {
                Some(id) => Some(Note::HideBanner(id)),
                None => return self.no_notification("No banner"),
            },
            Notify::Restore => {
                let Some(id) = newest(self, true) else {
                    return self.no_notification("No notification to show again");
                };
                self.say(Said::Again(id));
                // The list is open: it shows them there, with no banner.
                if !self.toasts.iter().any(|t| t.id == id) {
                    return self.no_notification("The notifications are open");
                }
                self.notes_changed();
                return Task::none();
            }
        };
        match note {
            Some(n) => self.note(n),
            None => self.no_notification("No notifications"),
        }
    }

    /// The island says why a notification command did nothing.
    fn no_notification(&mut self, why: &str) -> Task<Message> {
        self.say(Said::Reply {
            icon: Icon::Bell,
            title: why.into(),
            sub: String::new(),
        });
        Task::none()
    }

    /// Takes away the notifications `which` picks, and their banners; their apps are told.
    fn dismiss_notes(
        &mut self,
        which: impl Fn(&notifications::Notification) -> bool,
    ) -> Task<Message> {
        let ids: Vec<u32> = self
            .notes
            .list
            .iter()
            .chain(&self.notes.passing)
            .filter(|n| which(n))
            .map(|n| n.id)
            .collect();
        // Kept to be undone (Ctrl+Z, the Desk's Restore): the list's, not passing news.
        let gone: Vec<notifications::Notification> = self
            .notes
            .list
            .iter()
            .filter(|n| which(n))
            .cloned()
            .collect();
        let kept = if gone.is_empty() {
            Task::none()
        } else {
            self.undoable(super::undo::Undo::Notifications(gone))
        };
        self.notes.list.retain(|n| !which(n));
        self.notes.passing.retain(|n| !which(n));
        self.toasts.retain(|t| !ids.contains(&t.id));
        Task::batch(
            ids.into_iter()
                .map(|id| {
                    Task::future(notifications::closed(id, notifications::Reason::Dismissed))
                        .discard()
                })
                .chain([kept]),
        )
    }

    /// A button on kestrel's own notification (a screenshot's, a recording's).
    fn own_action(&mut self, id: u32, key: &str) -> Task<Message> {
        // A health notice's: a page of Settings, or a unit's log in the terminal.
        if let Some(page) = key.strip_prefix("kestrel-settings:") {
            let page = crate::panels::settings::Page::from_slug(page);
            return Task::done(Message::Command(crate::api::Command::Settings(page)));
        }
        if let Some(unit) = key.strip_prefix("kestrel-log:") {
            // A unit name's own characters only: nothing else reaches the shell line.
            let unit: String = unit
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "-_.:@\\".contains(*c))
                .collect();
            return Task::done(
                // This boot's, printed whole (no pager: `-e` closed the window at once with no
                // `less` installed), the window kept open on its end.
                match services::defaults::in_terminal_held(
                    &format!("journalctl --user -b --no-pager -u '{unit}'"),
                    Some(&unit),
                ) {
                    Ok(line) => Message::Dispatch(services::compositor::Action::Exec(line)),
                    Err(why) => Message::Failed("Log not opened".into(), why),
                },
            );
        }
        // A muted microphone's notice: the microphones its apps record from, on again.
        if key == "kestrel-mic-on" {
            let _ = id;
            return self.change(Change::MicOn);
        }
        // A crash's details: coredumpctl's own account of it, in the user's terminal.
        if let Some(pid) = key
            .strip_prefix("kestrel-crash:")
            .and_then(|p| p.parse::<u32>().ok())
        {
            return Task::done(
                match services::defaults::in_terminal_held(
                    &format!("coredumpctl info --no-pager {pid}"),
                    Some("coredumpctl"),
                ) {
                    Ok(line) => Message::Dispatch(services::compositor::Action::Exec(line)),
                    Err(why) => Message::Failed("Details not opened".into(), why),
                },
            );
        }
        // A sign-in page: opened, and NetworkManager asked to look again while it is signed in
        // on (`network::after_sign_in`).
        if let Some(uri) = key.strip_prefix("kestrel-portal:") {
            return Task::batch([
                Task::done(Message::Dispatch(services::compositor::Action::Open(
                    uri.into(),
                ))),
                Task::future(services::network::after_sign_in()).discard(),
            ]);
        }
        if key == "kestrel-restart" {
            return self.ask_restart();
        }
        // A one-time code's Copy (`panels::notifications::one_time_code`): on the clipboard (its
        // button says what it copies: no pop-up, DESIGN-v2 §12 rule 3). Its own key: under
        // "kestrel-copy:" (a file's Copy) it took every screenshot's and recording's Copy,
        // putting the digits of its file name on the clipboard as a "code" (a report
        // 2026-12-04).
        // A secret: marked so no clipboard history keeps it. Letters kept too ("A9F3K2"): the
        // digits alone were copied, a wrong code.
        if let Some(code) = key.strip_prefix("kestrel-code:") {
            let code: String = code.chars().filter(char::is_ascii_alphanumeric).collect();
            let _ = id;
            return Task::future(async move {
                let _ = services::clipboard::copy(
                    services::clipboard::SECRET_TEXT_TYPES,
                    code.into_bytes(),
                )
                .await;
            })
            .discard();
        }
        // An agent's "needs you": its terminal window.
        if let Some(session) = key.strip_prefix("kestrel-agent:") {
            return Task::done(Message::FocusAgent(session.to_string()));
        }
        // A screenshot to mark up: the editor.
        if let Some(path) = key.strip_prefix("kestrel-edit:") {
            return Task::done(Message::EditPicture(path.into()));
        }
        if let Some(path) = key.strip_prefix("kestrel-open:") {
            return Task::done(Message::Dispatch(services::compositor::Action::Open(
                path.into(),
            )));
        }
        // The file is read or copied off the UI thread (a screenshot is megabytes). A failure
        // is said on the island: the buttons did nothing, with no reason (QA 2026-12-05).
        if let Some(path) = key.strip_prefix("kestrel-copy:") {
            let path = path.to_string();
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || copy_file(&path))
                        .await
                        .map_err(|e| e.to_string())
                        .flatten()
                },
                |r| match r {
                    Ok(()) => Message::Batch(Vec::new()),
                    Err(why) => Message::Failed("Not copied".into(), why),
                },
            );
        }
        if let Some(path) = key.strip_prefix("kestrel-save:") {
            let from = path.to_string();
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || save_picture(&from))
                        .await
                        .map_err(|e| e.to_string())
                        .flatten()
                },
                move |saved| match saved {
                    Ok(to) => Message::PictureSaved(id, to),
                    Err(why) => Message::Failed("Picture not saved".into(), why),
                },
            );
        }
        Task::none()
    }

    /// A kept picture was saved: its entry now points at the saved file.
    pub(crate) fn picture_saved(&mut self, id: u32, saved: &std::path::Path) {
        if let Some(n) = self.notes.list.iter_mut().find(|n| n.id == id) {
            n.body = format!(
                "Saved in {}",
                saved
                    .parent()
                    .map_or(String::new(), |p| p.display().to_string())
            );
            n.actions = vec![(format!("kestrel-open:{}", saved.display()), "Open".into())];
        }
    }

    /// Low battery: warned once as UPower's level rises on battery (low, then critical, urgent),
    /// with what is left; the warning goes when the charger is plugged in.
    pub(crate) fn battery_warning(&mut self, s: &power::State) {
        if !s.has_battery {
            return;
        }
        if !s.on_battery {
            if let Some(id) = self.battery_note.take() {
                self.notify(notifications::Event::Closed(id));
            }
            return;
        }
        let before = if self.power.on_battery {
            self.power.warning
        } else {
            1
        };
        if s.warning <= before || s.warning < 3 {
            return;
        }
        let percent = crate::ui::fmt::percent(s.percent);
        let left = if s.time_left > 0 {
            let span =
                crate::ui::fmt::span(std::time::Duration::from_secs(s.time_left.max(0) as u64));
            format!("{} left, about {}", percent.as_str(), span.as_str())
        } else {
            format!("{} left", percent.as_str())
        };
        let critical = s.warning != 3;
        let (summary, body) = if critical {
            (
                "Battery almost empty",
                format!("{left}. Plug in the charger now: the laptop will stop by itself."),
            )
        } else {
            ("Battery low", format!("{left}. Plug in the charger soon."))
        };
        // One warning at a time: the critical one replaces the low one.
        let notice = Notice {
            icon: Some(crate::panels::desk::battery_icon(&self.power)),
            replaces: self.battery_note.take(),
            ..Notice::new(summary, body)
        };
        self.battery_note = self.say(Said::Battery { critical, notice });
    }

    /// A Bluetooth device's battery (AirPods' lowest bud, a mouse, headphones): warned once at
    /// 20 % and again at 10 % (it replaces the first), as iOS and GNOME warn about peripherals;
    /// the warning goes when it charges, climbs back or leaves. Only the laptop's own battery
    /// warned before: AirPods died mid-call unannounced (gap study 2026-12-05).
    pub(crate) fn device_battery(&mut self, name: &str, level: Option<u8>, charging: bool) {
        let stage = match level {
            Some(l) if !charging && l <= crate::modules::battery::DEVICE_CRITICAL => 10,
            Some(l) if !charging && l <= crate::modules::battery::DEVICE_LOW => 20,
            _ => {
                if let Some((_, id)) = self.device_low.remove(name) {
                    self.notify(notifications::Event::Closed(id));
                }
                return;
            }
        };
        let warned = self.device_low.get(name).map(|(s, _)| *s);
        if warned.is_some_and(|w| w <= stage) {
            return;
        }
        let left = level.unwrap_or(stage);
        let almost_empty = stage == 10;
        let summary = if almost_empty {
            format!("{name}: battery almost empty")
        } else {
            format!("{name}: battery low")
        };
        let notice = Notice {
            icon: Some(if almost_empty {
                crate::ui::Icon::BatteryFrameAlert
            } else {
                crate::ui::Icon::BatteryFrame1
            }),
            replaces: self.device_low.remove(name).map(|(_, old)| old),
            ..Notice::new(summary, format!("{left}% left. Charge it soon."))
        };
        if let Some(id) = self.say(Said::DeviceBattery { notice }) {
            self.device_low.insert(name.to_string(), (stage, id));
        }
    }

    /// Every connected device's battery checked (`device_battery`); AirPods are read by their
    /// own buds (`Message::Pods`), so BlueZ's single figure for them is not used twice.
    pub(crate) fn devices_battery(&mut self) {
        let devices: Vec<(String, Option<u8>)> = self
            .bt
            .devices
            .iter()
            .filter(|d| d.connected && !services::airpods::is_airpods(&d.modalias, &d.icon))
            .map(|d| (d.name.clone(), d.battery))
            .collect();
        // Gone: their warnings go with them.
        let gone: Vec<String> = self
            .device_low
            .keys()
            .filter(|k| {
                !devices.iter().any(|(n, _)| n == *k)
                    && crate::panels::desk::column::pods::device(&self.bt)
                        .is_none_or(|d| d.name != **k)
            })
            .cloned()
            .collect();
        for name in gone {
            self.device_battery(&name, None, false);
        }
        for (name, level) in devices {
            self.device_battery(&name, level, false);
        }
    }

    /// The screen is shared, recorded or mirrored and Settings › Notifications holds banners
    /// meanwhile (macOS's Focus "when mirroring or sharing the screen", Windows' "when
    /// duplicating the display"): they wait in the list, silent, and none already out stays;
    /// urgent ones still show.
    pub(crate) fn sharing_quiet(&self) -> bool {
        self.config.notifications.quiet_while_sharing
            && (!self.privacy.screen.is_empty()
                || self.hypr.recording.is_some()
                || self.hypr.mirrored)
    }

    /// Disks nearly full (GNOME's housekeeping rule, `services::housekeeping::is_low`): one
    /// notice for all of them with "Open Storage". Told again only when one got worse by more
    /// than a point since it was told (and ten minutes have passed), or a day later; remembered
    /// across restarts, so neither a restart nor a reboot repeats it. With space back, the
    /// notice goes.
    pub(crate) fn low_space(&mut self, low: &[services::housekeeping::Low]) -> Task<Message> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if low.is_empty() {
            if let Some(id) = self.disk_note.take() {
                self.notify(notifications::Event::Closed(id));
            }
            // What was told is kept for a day: a disk hovering at the line is not told again
            // and again.
            crate::state::update(|s| {
                s.health
                    .disk
                    .retain(|_, (_, at)| now.saturating_sub(*at) < DAY);
            });
            return Task::none();
        }
        let told = crate::state::get(|s| s.health.disk.clone());
        let due = low
            .iter()
            .any(|l| disk_notice_due(told.get(&l.path).copied(), l.fraction(), now));
        if !due {
            return Task::none();
        }
        crate::state::update(|s| {
            for l in low {
                s.health.disk.insert(l.path.clone(), (l.fraction(), now));
            }
        });
        let home = std::env::var("HOME").unwrap_or_default();
        let lines: Vec<String> = low
            .iter()
            .map(|l| {
                let place = if l.path == home {
                    "for your files"
                } else {
                    "on the system disk"
                };
                // In the shell's one form for a size (`fmt::bytes`; it had its own).
                format!(
                    "Only {} left {place}.",
                    crate::ui::fmt::bytes(l.free).as_str()
                )
            })
            .collect();
        let notice = Notice {
            icon: Some(crate::ui::Icon::HardDrive),
            actions: vec![("kestrel-settings:storage".into(), "Open Storage".into())],
            replaces: self.disk_note.take(),
            ..Notice::new("Disk almost full", lines.join(" "))
        };
        self.disk_note = self.say(Said::Disk(notice));
        Task::none()
    }

    /// The user's failed systemd units as read now. The first reading is only remembered (units
    /// already failed before the shell started are never told); each unit that joins the list
    /// later gets one notice naming it, with "Show log"; a unit that leaves the failed state
    /// (restarted, reset) takes its notice with it.
    pub(crate) fn failed_units(
        &mut self,
        now: Vec<services::housekeeping::Failed>,
    ) -> Task<Message> {
        let Some(before) = self.failed.replace(now.clone()) else {
            return Task::none();
        };
        let recovered: Vec<String> = self
            .failed_notes
            .keys()
            .filter(|u| !now.iter().any(|f| f.unit == **u))
            .cloned()
            .collect();
        for u in recovered {
            if let Some(id) = self.failed_notes.remove(&u) {
                self.notify(notifications::Event::Closed(id));
            }
        }
        for f in now
            .iter()
            .filter(|f| !before.iter().any(|b| b.unit == f.unit))
        {
            let name = if f.description.is_empty() {
                f.unit.as_str()
            } else {
                f.description.as_str()
            };
            let notice = Notice {
                icon: Some(crate::ui::Icon::Info),
                actions: vec![(format!("kestrel-log:{}", f.unit), "Show log".into())],
                replaces: self.failed_notes.remove(&f.unit),
                ..Notice::new(
                    format!("{name} failed"),
                    format!("{} stopped with an error.", f.unit),
                )
            };
            if let Some(id) = self.say(Said::Unit(notice)) {
                self.failed_notes.insert(f.unit.clone(), id);
            }
        }
        Task::none()
    }

    /// The running kernel replaced by a package upgrade (`services::upgrade`): one notice, once
    /// per boot (remembered across the shell's restarts), with "Restart", which opens the power
    /// menu with Restart asking (its second click restarts, as in the menu itself; a tap on the
    /// card does the same, never a restart). The kernel back (the same one reinstalled): the
    /// notice goes, and is told again if it goes again.
    pub(crate) fn restart_needed(
        &mut self,
        kernel: Option<&services::upgrade::Kernel>,
    ) -> Task<Message> {
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let Some(k) = kernel else {
            if let Some(id) = self.restart_note.take() {
                self.notify(notifications::Event::Closed(id));
            }
            if crate::state::get(|s| s.health.restart_told == boot) {
                crate::state::update(|s| s.health.restart_told.clear());
            }
            return Task::none();
        };
        if self.restart_note.is_some() || crate::state::get(|s| s.health.restart_told == boot) {
            return Task::none();
        }
        crate::state::update(|s| s.health.restart_told = boot);
        self.restart_note = self.say(Said::Kernel(restart_notice(k)));
        Task::none()
    }

    /// The restart notice's "Restart": the power menu, opened (hung from its button) unless it
    /// is, with Restart armed.
    fn ask_restart(&mut self) -> Task<Message> {
        let arm = Task::done(Message::Panel(panels::Message::Power(
            panels::power::Message::Arm(panels::power::Action::Restart),
        )));
        let open = self
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Power);
        if open {
            arm
        } else {
            Task::done(Message::Command(crate::api::Command::toggle(
                crate::panels::PanelKind::Power,
            )))
            .chain(arm)
        }
    }

    /// A network that wants its sign-in page first (NetworkManager's check found a portal):
    /// one notification, "Sign in to <network>", whose button opens the page in the browser,
    /// as GNOME Shell's CaptivePortalHandler does. Once per connection (each connect is a new
    /// one); taken away once the connection reaches the internet, or is gone.
    pub(crate) fn captive_portal(&mut self) {
        use services::network::Connectivity;
        let primary = self.net.primary.clone();
        let through = match &mut self.portal_note {
            Some((conn, shown))
                if self.net.connectivity == Connectivity::Full || *conn != primary =>
            {
                shown.take()
            }
            _ => None,
        };
        if let Some(id) = through {
            self.notify(notifications::Event::Closed(id));
        }
        let net = &self.net;
        let asked = self
            .portal_note
            .as_ref()
            .is_some_and(|(conn, _)| *conn == primary);
        if net.connectivity != Connectivity::Portal || primary.is_empty() || asked {
            return;
        }
        let name = match (&net.ssid, net.link) {
            (Some(ssid), _) => ssid.clone(),
            (None, services::network::Link::Wired) => "the wired network".into(),
            (None, _) => "the network".into(),
        };
        // NetworkManager's own check address (plain http: the network redirects it to its
        // page). It always has one when it reports a portal, so none means its read failed:
        // said, and nothing opened (GNOME's address stood in and hid it: QA 2026-12-05).
        let uri = net.check_uri.clone();
        if uri.is_none() {
            log::error!(
                "network: a sign-in page is in the way on {name}, but NetworkManager's \
                 ConnectivityCheckUri could not be read: no page to open"
            );
        }
        let body = if uri.is_some() {
            ""
        } else {
            "NetworkManager did not give its check address, so there is no page to open."
        };
        let notice = Notice {
            icon: Some(if net.link == services::network::Link::Wired {
                crate::ui::Icon::Network
            } else {
                crate::ui::Icon::Wifi
            }),
            actions: uri
                .map(|uri| vec![(format!("kestrel-portal:{uri}"), "Sign in".into())])
                .unwrap_or_default(),
            ..Notice::new(format!("Sign in to {name}"), body)
        };
        let id = self.say(Said::Portal(notice));
        self.portal_note = Some((primary, id));
    }

    /// The banner's view: the newest banner's notification (or the last one, kept while it
    /// leaves), drawn as its card (`panels::notifications::banner_core`).
    pub(crate) fn banner_view(&self) -> Option<crate::ui::core::View> {
        let id = self.toasts.last().map(|t| t.id).or(self.toast_last)?;
        let n = self.shown_note(id)?;
        crate::panels::notifications::banner_core(n, &self.panels.notifications, self.scheme)
    }

    /// The island's flash grown into its card (`modules::island::card::expanded_core`), while it is
    /// (`osd_expanded`).
    pub(crate) fn island_card_view(&self) -> Option<crate::ui::core::View> {
        if !self.osd_expanded {
            return None;
        }
        let (p, cx) = crate::app::cx::of(self);
        crate::modules::island::card::expanded_core(p, &cx, self.flash.as_ref(), self.card_width())
    }

    /// Notification `id` as it shows: in the list, or a transient one beside its banner.
    pub fn shown_note(&self, id: u32) -> Option<&notifications::Notification> {
        self.notes
            .list
            .iter()
            .chain(&self.notes.passing)
            .find(|n| n.id == id)
    }

    /// Apps muted for a while (`Note::AppRule` 3 and 4): those whose time has come are heard
    /// again (on the minute; a notification is checked against the time itself as it comes).
    pub(crate) fn lapse_mutes(&mut self) {
        let now = unix_now();
        if crate::state::get(|s| s.muted_until.values().any(|t| *t <= now)) {
            crate::state::update(|s| s.muted_until.retain(|_, t| *t > now));
        }
    }

    /// Banners gone: the last one shown is forgotten (its surface keeps its picture while it
    /// shrinks back into the island).
    pub(crate) fn settle_toasts(&mut self) {
        if self.toasts.is_empty() {
            self.toast_last = None;
        }
    }

    /// Whether a pop-up of `kind` shows now: the one rule for every pop-up (levels and replies
    /// alike), asked when it comes and every time it is drawn (`live_osd`): the island, its one
    /// place (`modules::island`), is in the bar (over a fullscreen window its pop-up shows over
    /// the window, `modules::island::over_fullscreen`); and its home is not open (the Desk on
    /// the page that shows the same thing: a level changed beside its own row says nothing
    /// new, and one showing goes when its home opens).
    pub(crate) fn pop_up_shows(&self, kind: PopUp) -> bool {
        self.island_hosts_osd() && !kind.homes().iter().any(|p| self.desk_on(*p))
    }

    /// Heat or memory at its red level (95 °C, 95 % in use): the island says so once, as an
    /// iPhone's Dynamic Island raises a live moment, and a click on it opens the system
    /// monitor; said again only after `SYSTEM_QUIET`. The CPU busy is not a reason (a build
    /// holds it at 100 %); what slows the desktop down is named in the bar (`modules::system`).
    pub(crate) fn system_alert(&mut self) {
        const SYSTEM_QUIET: Duration = Duration::from_secs(600);
        const HOT: u8 = 95;
        // Memory past the levels' error (`Mark::fullness`: red from 95 %).
        const FULL: u8 = 95;
        let s = crate::services::system::State {
            stall: None,
            ..self.system
        };
        let now = Instant::now();
        let due = |told: Option<Instant>| told.is_none_or(|t| now.duration_since(t) > SYSTEM_QUIET);
        let hot = s.temp.filter(|t| *t >= HOT);
        let full = s.mem >= FULL;
        let (icon, title, detail) = if let Some(t) = hot.filter(|_| due(self.system_told.0)) {
            self.system_told.0 = Some(now);
            (
                Icon::Thermometer,
                "Running hot".to_string(),
                // The user's units and the shell's forms, as the system monitor writes them (it was
                // raw °C and hand-made percents: CONSISTENCY-2026-12-16 B2).
                format!(
                    "{} · CPU {}",
                    crate::ui::fmt::temperature(f32::from(t), self.config.weather_units).as_str(),
                    crate::ui::fmt::percent(f32::from(s.cpu)).as_str()
                ),
            )
        } else if full && due(self.system_told.1) {
            self.system_told.1 = Some(now);
            (
                Icon::MemoryStick,
                "Memory nearly full".to_string(),
                format!(
                    "{} in use",
                    crate::ui::fmt::percent(f32::from(s.mem)).as_str()
                ),
            )
        } else {
            return;
        };
        self.say(Said::SystemRed {
            icon,
            title,
            detail,
        });
    }

    /// Dictation, as voxtype says it (`services::dictation`): its state takes the island's
    /// pop-up (listening while the key is held, writing once let go) and gives it back when the
    /// words are typed; its microphone's level is read as the pop-up is drawn; a session that
    /// ended badly says why, as a reply (voxtype itself sends no notification for any of it).
    pub(crate) fn dictation(&mut self, e: services::dictation::Event) {
        use services::dictation::{Ended, Event, State};
        match e {
            Event::State(s) => {
                let began =
                    s.state == State::Recording && self.dictation.status.state != State::Recording;
                self.dictation.status = s;
                if began {
                    self.dictation.level = 0.0;
                    self.dictation.wave.clear();
                    self.dictation.since = Some(std::time::Instant::now());
                }
                if s.state == State::Idle {
                    if self
                        .osd
                        .as_ref()
                        .is_some_and(|o| o.kind == PopUp::Dictation)
                    {
                        self.osd = None;
                    }
                } else {
                    self.dictation_pop_up();
                }
            }
            Event::Level(v) => {
                self.dictation.level = v;
                self.dictation.wave.push_back(v.clamp(0.0, 1.0));
                while self.dictation.wave.len() > crate::modules::island::DICTATION_WAVE {
                    self.dictation.wave.pop_front();
                }
            }
            Event::Ended(e) => {
                let (icon, title, sub) = match e {
                    Ended::Cut => (
                        Icon::Mic,
                        "Stopped at the time limit",
                        "What was said before it is typed",
                    ),
                    Ended::NoSpeech => (Icon::MicOff, "Heard no speech", ""),
                    Ended::NoInput => (Icon::MicOff, "No sound from the microphone", ""),
                    Ended::Failed => (Icon::Mic, "Couldn't make text", "The speech model failed"),
                    Ended::NotTyped => (
                        Icon::Type,
                        "Couldn't type the words",
                        "Kept in ~/.local/state/voxtype/undelivered",
                    ),
                };
                self.say(Said::Reply {
                    icon,
                    title: title.into(),
                    sub: sub.into(),
                });
            }
        }
    }

    /// Dictation's pop-up for what it does now (none while it is idle).
    fn dictation_pop_up(&mut self) {
        use services::dictation::State;
        let doing = match self.dictation.status.state {
            State::Idle => return,
            State::Recording => Dictating::Listening,
            State::Transcribing => Dictating::Writing,
        };
        self.say(Said::Dictation(doing));
    }

    /// Whether the island shows dictation now (its pop-up, `dictation`): then it is dictation's
    /// one place, and the privacy item leaves its microphone out.
    pub(crate) fn dictation_shown(&self) -> bool {
        self.live_osd().is_some_and(|o| o.kind == PopUp::Dictation)
    }

    /// Whether pop-up `o` still shows at `now`: its time not up; dictation's as long as
    /// dictation is under way, whatever its time.
    pub(crate) fn osd_lasts(&self, o: &Osd, now: Instant) -> bool {
        o.until > now
            || (o.kind == PopUp::Dictation
                && self.dictation.status.state != services::dictation::State::Idle)
    }

    /// Takes the pop-up away now (a capture's countdown, before the capture it would be in).
    pub fn hide_osd(&mut self) {
        self.osd = None;
    }

    /// The pointer moved onto the island: its pop-up or flash stays while it is there (as a
    /// banner under the pointer is held), and an open card stays; it never opens anything
    /// (DESIGN-v2 §12 rule 1: a click opens the card, `Message::ExpandOsd`; opened by the
    /// pointer passing, it came and went as the pointer crossed the bar). Only the pointer's
    /// own motion holds (`on_pointed`): the island grown under a resting pointer, or a pointer
    /// left on it, held every pop-up after it until the pointer moved. Leaving it, see
    /// `leave_moment`.
    pub(crate) fn hold_island(&mut self, on: bool) {
        if self.island_hover == on {
            return;
        }
        self.island_hover = on;
        if on {
            self.expand_grace = None;
        } else {
            self.leave_moment();
        }
    }

    /// The pointer over the island's expanded card holds it.
    pub(crate) fn hold_card(&mut self, on: bool) {
        if self.card_hover == on {
            return;
        }
        self.card_hover = on;
        if on {
            // The pointer on the card is off the island, whether or not the bar heard it go
            // (Hyprland tells a surface the pointer left only when the pointer moves: the
            // island stayed held after the pointer had gone, the card open for good).
            self.island_hover = false;
            self.expand_grace = None;
        } else {
            self.leave_moment();
        }
    }

    /// The island's card opened or closed: whatever closes it, the pointer that was on it is
    /// on it no more (its surface goes, and a surface that goes is never told the pointer left:
    /// a card closed by its own button, or by a new moment, held the island for good).
    pub(crate) fn expand(&mut self, open: bool) {
        self.osd_expanded = open;
        self.expand_grace = None;
        self.card_hover = false;
    }

    /// Something new takes the island: it starts as its pill, any card closed (a screenshot
    /// arriving over the volume's open card put the two in one card: a screenshot), and a
    /// pointer resting on the island since before does not hold it.
    pub(crate) fn new_moment(&mut self) {
        self.expand(false);
        self.island_hover = false;
    }

    /// The island or its card held under the pointer.
    pub(crate) fn island_held(&self) -> bool {
        self.island_hover || self.card_hover
    }

    /// The pointer left the island and its card: the card closes after a moment (crossing
    /// from one to the other keeps it), and the pop-up's time starts again in full (its own
    /// hold, `Osd::hold`: an event's was cut to a level's).
    fn leave_moment(&mut self) {
        if self.island_held() {
            return;
        }
        let now = Instant::now();
        if self.osd_expanded {
            self.expand_grace = Some(now + tok::EXPAND_GRACE);
        }
        if let Some(o) = &mut self.osd {
            o.until = o.until.max(now + o.hold);
        }
        if let Some(f) = &mut self.flash {
            f.until = f.until.max(now + tok::HOLD_FLASH);
        }
    }

    /// Whether the island shows the pop-ups (volume, brightness, a device, Caps Lock…): it is
    /// their one place, in every bar style (one look, the Desk level row's). None show with no
    /// island in the bar (`pop_up_shows`, the one rule).
    pub(crate) fn island_hosts_osd(&self) -> bool {
        self.config.bar.contains("island")
    }

    /// The focused screen has a fullscreen window: its bar, and the island in it, are under it.
    pub(crate) fn island_under_fullscreen(&self) -> bool {
        self.hypr.fullscreen.contains(&self.hypr.focused_monitor)
    }

    /// The island's pop-up shown over a fullscreen window: every pop-up is a key the user pressed
    /// (volume, the microphone, brightness, the keyboard light, Caps Lock, the layout) or its
    /// reply (`app::PopUp`), as macOS shows its volume over a fullscreen video. The island
    /// itself is under the window, so the same pop-up shows at the island's place on the bar's
    /// surface (`modules::island::over_fullscreen_view`, `App::chrome_pop_up`).
    pub(crate) fn pop_up_over_fullscreen(&self) -> Option<&Osd> {
        use crate::panels::registry::{Fullscreen, Layer, rank};
        if rank(Layer::PopUp).fullscreen != Fullscreen::Over || !self.island_under_fullscreen() {
            return None;
        }
        self.live_osd()
    }

    /// Whether a pop-up has the island now, or it is grown into a card (it is not at rest). A
    /// flash is a part of the island at rest (`modules::island`'s `flash_part`).
    pub(crate) fn island_taken(&self) -> bool {
        self.config.bar.contains("island")
            && (self.live_osd().is_some() || (self.osd_expanded && self.expandable()))
    }

    /// The pop-up showing now: its time not up, or held under the pointer (its time stands
    /// still), and it shows at all now (`pop_up_shows`: its home opened since, the island taken
    /// out of the bar). The one answer the island, its copy over a fullscreen window, its card
    /// and `taken` use: the view asking the clock on its own dropped a held pop-up from the
    /// screen when its time ran out.
    pub(crate) fn live_osd(&self) -> Option<&Osd> {
        let now = Instant::now();
        self.osd
            .as_ref()
            .filter(|o| (self.osd_lasts(o, now) || self.island_held()) && self.pop_up_shows(o.kind))
    }

    /// The island's pop-up card's width: the pill's, at least `EXPANDED_MIN` (a "Copied" pill
    /// is far narrower). It lies over the bar under the pill, as a banner does; the island
    /// itself never widens (its neighbours moving read as a glitch: a recording 2026-11-24).
    pub(crate) fn card_width(&self) -> f32 {
        self.focused_output()
            .and_then(|id| self.output(id))
            .map_or(EXPANDED_MIN, |o| o.island_w + 2.0 * tok::L)
            .clamp(EXPANDED_MIN, EXPANDED_WIDTH)
    }

    /// The island's flash has a card to grow into (a screenshot, a colour, a QR code, the
    /// break). A pop-up has none: the volume's home is the Desk's volume row, and the clocks'
    /// is Desk › Now (DESIGN-SYSTEM §11); one showing while the card is open takes the pill
    /// only (`App::say`'s pop-up).
    pub(crate) fn expandable(&self) -> bool {
        self.flash.as_ref().is_some_and(|f| f.card.is_some())
    }

    /// The banners whose time is up go: never the one under the pointer (DMS stops its time
    /// while hovered), nor any while they wait for the open surface over their lane
    /// (`banner_waiting`).
    fn expire_toasts(&mut self, now: Instant) {
        // Away (idle or locked), a banner's time stands still: it is there when the user is back
        // (`away_changed` gives it its whole time again), as GNOME's tray waits for activity.
        if self.banner_waiting || self.is_away() {
            return;
        }
        let before = self.toasts.len();
        let held = self.toast_hover;
        self.toasts.retain(|t| t.until > now || held == Some(t.id));
        if self.toasts.len() != before {
            self.settle_toasts();
        }
    }

    pub(crate) fn expire(&mut self, now: Instant) {
        if self.privacy.hold.is_some_and(|h| h <= now) {
            self.privacy.hold = None;
            self.privacy.on = false;
        }
        if self
            .expand_grace
            .is_some_and(|g| g <= now && !self.island_held())
        {
            self.expand(false);
        }
        self.expire_toasts(now);
        if self.island_held() {
            // Held: the island's flash and pop-up wait (only the banners' times ran, above).
            return;
        }
        if self.flash.as_ref().is_some_and(|f| f.until <= now) {
            self.flash = None;
        }
        // Its time is up: it goes (its card, if it has one, shrinks away on its render thread),
        // and dictation still under way (a volume key pressed while the key is held) takes the
        // island back.
        if self.osd.as_ref().is_some_and(|o| !self.osd_lasts(o, now)) {
            self.osd = None;
            self.dictation_pop_up();
        }
        // Nothing left to show: no card.
        if self.osd_expanded && !self.expandable() {
            self.expand(false);
        }
    }

    /// Something was copied: the island says what kestrel made from the user's key (a colour, a QR
    /// code, text read off the screen, a screenshot, a paste), a click opening its card; an
    /// app's own copy says nothing (DESIGN-v2 §12 rule 3).
    pub(crate) fn copied(&mut self, c: services::clipboard::Copied) {
        use services::clipboard::Copied;
        // A colour kestrel copied (picked, or another of its formats from its card): "Colour
        // copied" and what was copied, the pill led by its swatch, its card its formats.
        let ours = |copied: &Copied| match copied {
            Copied::Text(t) => self
                .colour
                .as_ref()
                .is_some_and(|(at, _, text)| at.elapsed() < Duration::from_secs(4) && t == text),
            _ => false,
        };
        if ours(&c)
            && let Some((_, rgb, text)) = self.colour.take()
        {
            self.say(Said::Colour { rgb, text });
            return;
        }
        // A QR code kestrel read (`kestrel pick qr`): "QR code" and what it holds in a word (a
        // link's site, a network's name), its card the rest with Open or Join.
        // The clipboard reports text's start, whitespace collapsed (`clipboard::describe`).
        let start = |text: &str| -> String {
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(120)
                .collect()
        };
        // kestrel's own paste (`app::paste`): what it did, in "Copied"'s place.
        if !matches!(c, Copied::Other)
            && let Some((_, said)) = self
                .paste
                .said
                .take()
                .filter(|(at, _)| at.elapsed() < Duration::from_secs(4))
        {
            self.say(Said::Reply {
                icon: Icon::Clipboard,
                title: said,
                sub: String::new(),
            });
            return;
        }
        if let Copied::Text(t) = &c
            && self.qr.as_ref().is_some_and(|(at, text)| {
                at.elapsed() < Duration::from_secs(4) && *t == start(text)
            })
            && let Some((_, text)) = self.qr.take()
        {
            let qr = QrCard::of(&text);
            let detail = match &qr {
                QrCard::Wifi(w) => w.ssid.clone(),
                QrCard::Link(l) => l
                    .split_once("://")
                    .map_or(l.as_str(), |(_, rest)| rest)
                    .split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_string(),
                QrCard::Text(_) => String::new(),
            };
            self.say(Said::Qr { qr, detail });
            return;
        }
        // Only what kestrel made from the user's key says so (the text it read off the screen, a
        // screenshot): an app's copy is seen where the user copied it (DESIGN-v2 §12 rule 3).
        match c {
            // Just "Copied" (design call 2026-11-13): the copied text itself was noise.
            // Its card shows its first lines and the clipboard's history.
            Copied::Text(text) => {
                let Some(read) = self.read_for_card(&text) else {
                    return;
                };
                self.say(Said::Copied { text, read });
            }
            Copied::Image {
                width,
                height,
                file,
                ..
            } => {
                // A capture the size of a whole screen is a screenshot.
                let full = self
                    .outputs
                    .iter()
                    .any(|o| (o.size.width as u32, o.size.height as u32) == (width, height));
                // A screenshot (the screen was captured just before) is kept in the list with
                // its picture (`Said::Screenshot`). Other copied pictures are not (every copied
                // image there was clutter). kestrel's own screenshot says where it was saved, if
                // it was, and brings its preview.
                let own = self
                    .shot
                    .take()
                    .filter(|(t, ..)| t.elapsed() < Duration::from_secs(4));
                let saved = own.as_ref().and_then(|(_, p, _)| p.clone());
                let preview = own.as_ref().and_then(|(.., v)| v.clone());
                let file = saved
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .or(file);
                let shot = own.is_some()
                    || self
                        .hypr
                        .captured_at
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|d| d < Duration::from_secs(4));
                if full || shot {
                    self.say(Said::Shutter);
                }
                // Just "Screenshot": taking one always copies it (and saves it unless asked
                // not to), so "Saved" said what was known.
                if shot && let Some(file) = file {
                    self.say(Said::Screenshot {
                        file,
                        saved,
                        preview,
                    });
                }
            }
            Copied::Other => {}
        }
    }
}

/// The notice for a replaced kernel: what was updated, and what that means until a restart.
pub(crate) fn restart_notice(k: &services::upgrade::Kernel) -> Notice {
    let what = match (&k.package, &k.installed) {
        (Some(p), Some(new)) => format!("{p} was updated to {new}."),
        (Some(p), None) => format!("{p} was removed."),
        (None, _) => "The kernel was updated.".to_string(),
    };
    Notice {
        icon: Some(crate::ui::Icon::RotateCcw),
        actions: vec![("kestrel-restart".into(), "Restart".into())],
        ..Notice::new(
            "Restart to finish the update",
            format!(
                "{what} Until a restart, the running kernel ({}) cannot load new modules: some \
                 USB devices and drives may not work.",
                k.running
            ),
        )
    }
}

/// Seconds since 1970 now.
/// How long after a banner went `notification act` and `dismiss` still take it (one just
/// gone as the key was pressed).
const JUST_SHOWN: Duration = Duration::from_secs(8);

/// Puts a file on the clipboard: a picture as the picture itself (pastes into any chat or
/// editor), anything else (a recording) as the file (pastes into a chat, a folder, an upload).
fn copy_file(path: &str) -> Result<(), String> {
    let p = std::path::Path::new(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    let picture = match ext.as_deref() {
        Some("png") => Some("image/png"),
        Some("webp") => Some("image/webp"),
        Some("jpg" | "jpeg") => Some("image/jpeg"),
        _ => None,
    };
    let (mime, data) = match picture {
        Some(mime) => (mime, std::fs::read(p).map_err(|e| format!("{path}: {e}"))?),
        None => (
            "text/uri-list",
            format!("{}\r\n", services::filechooser::uri(p)).into_bytes(),
        ),
    };
    // The answer (the compositor has it) is not waited for: the clipboard says its own
    // failures in its log.
    drop(services::clipboard::copy(&[mime], data));
    Ok(())
}

/// Copies a kept picture into Pictures/Screenshots under a dated name.
fn save_picture(from: &str) -> Result<std::path::PathBuf, String> {
    let dir = services::xdg::user_dir("PICTURES").join("Screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let ext = std::path::Path::new(from)
        .extension()
        .map_or("png".into(), |e| e.to_string_lossy().into_owned());
    let to = dir.join(format!(
        "Screenshot_{}.{ext}",
        chrono::Local::now().format("%Y-%m-%d_%H.%M.%S")
    ));
    let picture = std::fs::read(from).map_err(|e| format!("{from}: {e}"))?;
    services::files::write_atomic(&to, &picture).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(to)
}

/// A day, in seconds.
const DAY: u64 = 24 * 60 * 60;

/// Whether a disk low on space is worth telling (again): never told, or worse by more than a
/// point of its size since it was told and at least ten minutes later (gsd-disk-space.c's
/// `free_percent_notify_again` and `min_notify_period`), or a day later.
fn disk_notice_due(told: Option<(f64, u64)>, free: f64, now: u64) -> bool {
    match told {
        None => true,
        Some((then, at)) => {
            let since = now.saturating_sub(at);
            (then - free > 0.01 && since >= 10 * 60) || since >= DAY
        }
    }
}

impl App {
    /// A notification pressed that has no action of its own (GNOME Shell's activation): its
    /// app's window comes forward, or the app starts when none is open, and it goes from the
    /// list. Its app is found by its desktop entry (the `desktop-entry` hint), else its name,
    /// matched against the windows' classes and then the installed apps.
    pub(crate) fn activate_note(&mut self, id: u32) -> Task<Message> {
        let Some(n) = self.shown_note(id) else {
            return Task::none();
        };
        let names: Vec<String> = [n.desktop.as_str(), n.app.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches(".desktop").to_lowercase())
            .collect();
        let matches = |class: &str| {
            let c = class.to_lowercase();
            names
                .iter()
                .any(|w| c == *w || c.rsplit('.').next() == Some(w.as_str()))
        };
        let window = self
            .hypr
            .windows
            .iter()
            .find(|w| matches(&w.class))
            .map(|w| w.address.clone());
        let gone = self.dismiss_notes(|n| n.id == id);
        if let Some(address) = window {
            let focus = Message::Dispatch(services::compositor::Action::FocusWindow(address));
            return Task::batch([gone, crate::app::route::close_then(self, focus)]);
        }
        // No window: the app started from its entry, found off the UI thread (reading the
        // entries took 16 ms).
        let start = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    services::apps::load().into_iter().find(|a| {
                        let id = a.id.trim_end_matches(".desktop").to_lowercase();
                        names.iter().any(|w| {
                            id == *w
                                || id.rsplit('.').next() == Some(w.as_str())
                                || a.wm_class.to_lowercase() == *w
                                || a.name.to_lowercase() == *w
                        })
                    })
                })
                .await
                .ok()
                .flatten()
            },
            move |app| match app {
                Some(a) => match services::apps::command_line(&a) {
                    Ok(line) => Message::Dispatch(services::compositor::Action::Exec(line)),
                    Err(why) => Message::Failed("Not started".into(), why),
                },
                None => {
                    log::info!("notification {id}: no app found to bring forward");
                    Message::Close
                }
            },
        );
        Task::batch([gone, self.close(), start])
    }

    /// Once a minute: the break reminder shows when it is due (`screentime::Breaks`), unless
    /// something must not be interrupted: game mode, the screen shared or recorded, or a
    /// video playing fullscreen (a window fullscreen while a player plays), a focus session
    /// (which ends with this card itself).
    pub(crate) fn break_check(&mut self) {
        let (after, brk) = self.config.screentime.secs();
        let video =
            !self.hypr.fullscreen.is_empty() && self.media.players.iter().any(|p| p.playing);
        let held = self.switches.game_mode
            || self.hypr.screencast
            || !self.privacy.screen.is_empty()
            || video
            || self.focusing();
        if !self
            .breaks
            .due(crate::screentime::wall_secs(), after, brk, held)
        {
            return;
        }
        log::info!("screentime: break reminder after {after} s of use");
        self.say(Said::Break(format!(
            "{} on screen",
            crate::ui::fmt::span(std::time::Duration::from_secs(after)).as_str()
        )));
    }

    /// The break reminder's Snooze (asked again in ten minutes) or Done (the count starts
    /// again); its card goes.
    pub(crate) fn break_answered(&mut self, snooze: bool) {
        let now = crate::screentime::wall_secs();
        if snooze {
            self.breaks.snooze(now);
        } else {
            self.breaks.done(now);
        }
        if self
            .flash
            .as_ref()
            .is_some_and(|f| matches!(f.card, Some(FlashCard::Break)))
        {
            self.flash = None;
            self.expand(false);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_low_disk_is_told_again_only_when_worse_or_a_day_later() {
        use super::{DAY, disk_notice_due as due};
        assert!(due(None, 0.04, 0));
        let told = Some((0.04, 1000));
        assert!(!due(told, 0.039, 1000 + 3600), "barely changed");
        assert!(!due(told, 0.02, 1000 + 60), "worse, but too soon");
        assert!(due(told, 0.02, 1000 + 601));
        assert!(due(told, 0.04, 1000 + DAY));
    }
}
