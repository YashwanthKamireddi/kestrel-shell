//! What the shell says: notifications arriving, kestrel's own entries, the island's card,
//! levels and events (the OSD), flashes (copied, recorded) and their expiry.

use super::*;

impl App {
    /// Something kestrel itself did (a recording saved, an image copied), kept in the
    /// notification list so it can be found and opened later. The island already said it, so
    /// no banner and no unread count. Ids count down from the top, apart from the apps' ones.
    pub fn remember(
        &mut self,
        app_icon: &str,
        summary: String,
        body: String,
        image: Option<notifications::Image>,
        actions: Vec<(String, String)>,
    ) -> u32 {
        let id = own_id();
        self.notifications.push(notifications::Notification {
            desktop: String::new(),
            id,
            app: "kestrel".into(),
            app_icon: app_icon.into(),
            summary,
            body,
            actions,
            image,
            urgency: 1,
            timeout: 0,
            time: std::time::SystemTime::now(),
            sound: services::sounds::Sound::Silent,
            replaced: false,
        });
        if self.notifications.len() > 50 {
            self.notifications.remove(0);
        }
        self.notes_changed();
        id
    }

    /// Notification `id` shows as a banner out of the island for `secs` (held while the pointer
    /// is on it). At most three at once; none while the notification list is open (it shows
    /// there).
    pub(crate) fn show_banner(&mut self, id: u32, secs: Duration) {
        let centre_open = self
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Notifications);
        if centre_open {
            return;
        }
        self.toasts.retain(|t| t.id != id);
        self.toast_last = Some(id);
        self.toasts.push(Toast {
            id,
            until: Instant::now() + secs,
            secs,
        });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub(crate) fn notify(&mut self, e: notifications::Event) -> Task<Message> {
        match e {
            notifications::Event::Added(n) => {
                // Remembered for Settings, then the app's rule: muted ones are dropped.
                if !n.app.is_empty() && !crate::state::get(|s| s.notifiers.contains(&n.app)) {
                    let app = n.app.clone();
                    crate::state::update(|s| {
                        s.notifiers.insert(app);
                    });
                }
                let rules = &self.config.notifications;
                if rules.muted.contains(&n.app) {
                    return Task::none();
                }
                let quiet = rules.quiet.contains(&n.app);
                let silent = !rules.sound || rules.silent.contains(&n.app) || n.replaced;
                let urgent_in_dnd = rules.urgent_in_dnd;
                let banner_secs = rules.banner.clamp(2, 30);
                let sound = n.sound.clone();
                let app_name = n.app.clone();
                crate::lua::event(
                    "notification",
                    vec![
                        ("app", crate::lua::Val::Str(n.app.clone())),
                        ("summary", crate::lua::Val::Str(n.summary.clone())),
                        ("body", crate::lua::Val::Str(n.body.clone())),
                    ],
                );
                let id = n.id;
                let urgent = n.urgency >= 2;
                let timeout = n.timeout;
                // An update to one already listed (a download's progress, a changed message)
                // changes it where it is (Noctalia); anything else goes on top.
                let replaced = n.replaced;
                match self.notifications.iter_mut().find(|x| x.id == id) {
                    Some(old) if replaced => *old = *n,
                    _ => {
                        self.notifications.retain(|x| x.id != id);
                        self.notifications.push(*n);
                    }
                }
                if self.notifications.len() > 50 {
                    self.notifications.remove(0);
                }
                let centre_open = self
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == PanelKind::Notifications);
                if !centre_open {
                    self.unread = true;
                    self.unseen += 1;
                    self.rang += 1;
                }
                // A fullscreen app (a video, a game) is not interrupted by banners; they wait in
                // the list. Urgent ones still show.
                let fullscreen = self.hypr.fullscreen.contains(&self.hypr.focused_monitor);
                // Nor is a shared, recorded or mirrored screen (`sharing_quiet`).
                let sharing = self.sharing_quiet();
                let through = !self.dnd || (urgent && urgent_in_dnd);
                let heard = through && (!quiet && !fullscreen && !sharing || urgent);
                // The sound goes with what would show (with the centre open too: the list
                // takes it there); never for quiet or muted apps, in Do not disturb, or over a
                // fullscreen app.
                if heard && !silent {
                    services::sounds::play(&sound, self.config.sound.alert_volume());
                }
                // Why one was heard or not, in the journal (the app only, never the message):
                // "sometimes I hear it, sometimes not" is answered from there.
                let asked_none = sound == services::sounds::Sound::Silent;
                let why = if heard && !silent && !asked_none {
                    "played"
                } else if !rules.sound {
                    "silent: sounds are off"
                } else if self.dnd && !(urgent && urgent_in_dnd) {
                    "silent: do not disturb"
                } else if replaced {
                    "silent: an update to one already shown"
                } else if rules.silent.contains(&app_name) || rules.quiet.contains(&app_name) {
                    "silent: this app is set quiet"
                } else if fullscreen {
                    "silent: a fullscreen app"
                } else if sharing {
                    "silent: the screen is shared"
                } else {
                    "silent: the app asked for none"
                };
                log::info!("notification from {app_name}: {why}");
                if heard && !centre_open {
                    let secs = if timeout > 0 {
                        (timeout as u64 / 1000).clamp(2, 30)
                    } else {
                        banner_secs
                    };
                    self.show_banner(id, Duration::from_secs(if urgent { 3600 } else { secs }));
                }
            }
            notifications::Event::Closed(id) => {
                self.notifications.retain(|n| n.id != id);
                self.toasts.retain(|t| t.id != id);
            }
        }
        self.notes_changed();
        self.settle_toasts();
        Task::none()
    }

    /// A notification event as it comes: a new one (or an update) first has its icon and
    /// picture prepared off the UI thread, then shows (`notify`), so its banner's first frame
    /// is complete and nothing is read from disk while it is drawn; one closed meanwhile never
    /// shows.
    pub(crate) fn notification(&mut self, e: notifications::Event) -> Task<Message> {
        match e {
            notifications::Event::Added(n) => {
                self.notes_pending.insert(n.id);
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            crate::panels::notifications::warm(&n);
                            n
                        })
                        .await
                        .ok()
                    },
                    |n| match n {
                        Some(n) => Message::NotificationReady(n),
                        None => Message::Breathe,
                    },
                )
            }
            notifications::Event::Closed(id) => {
                self.notes_pending.remove(&id);
                self.notify(notifications::Event::Closed(id))
            }
        }
    }

    /// After every change to the list, however it came (an app, a panel, the 50 limit): the
    /// panel forgets what was about ones now gone, and the server is told which ids are still
    /// shown, so a new one never reuses them.
    fn notes_changed(&mut self) {
        self.panels.notifications.keep(&self.notifications);
        notifications::shown(
            self.notifications
                .iter()
                .map(|n| n.id)
                .chain(self.toasts.iter().map(|t| t.id)),
        );
    }

    /// A change to the list asked by a panel or a banner (`panels::action::Note`).
    pub(crate) fn note(&mut self, n: crate::panels::action::Note) -> Task<Message> {
        use crate::panels::action::Note;
        let task = match n {
            Note::Dismiss(id) => self.dismiss_notes(|n| n.id == id),
            Note::DismissApp(app) => self.dismiss_notes(|n| n.app == app),
            Note::ClearAll => self.dismiss_notes(|_| true),
            // Kestrel's own entries: open a file or folder, copy it, or save a copied picture.
            Note::Invoke(id, key) if key.starts_with("kestrel-") => {
                self.toasts.retain(|t| t.id != id);
                self.own_action(id, &key)
            }
            Note::Activate(id) => self.activate_note(id),
            Note::Invoke(id, key) => {
                self.notifications.retain(|n| n.id != id);
                self.toasts.retain(|t| t.id != id);
                Task::future(notifications::invoke(id, key)).discard()
            }
            Note::HideBanner(id) => {
                self.toasts.retain(|t| t.id != id);
                Task::none()
            }
            // Set from a notification (as macOS, Windows and DMS offer it on the card): the
            // config's per-app lists, as Settings writes them; turned off, its banners go now.
            Note::AppRule(app, rule) => {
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
                        .notifications
                        .iter()
                        .filter(|n| n.app == app)
                        .map(|n| n.id)
                        .collect();
                    self.toasts.retain(|t| !ids.contains(&t.id));
                }
                self.change(crate::app::Change::Settings(vec![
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

    /// Takes away the notifications `which` picks, and their banners; their apps are told.
    fn dismiss_notes(
        &mut self,
        which: impl Fn(&notifications::Notification) -> bool,
    ) -> Task<Message> {
        let ids: Vec<u32> = self
            .notifications
            .iter()
            .filter(|n| which(n))
            .map(|n| n.id)
            .collect();
        self.notifications.retain(|n| !which(n));
        self.toasts.retain(|t| !ids.contains(&t.id));
        Task::batch(ids.into_iter().map(|id| {
            Task::future(notifications::closed(id, notifications::Reason::Dismissed)).discard()
        }))
    }

    /// A button on kestrel's own notification (a screenshot's, a recording's).
    fn own_action(&mut self, id: u32, key: &str) -> Task<Message> {
        // A health notice's: a page of Settings, or a unit's log in the terminal.
        if let Some(page) = key.strip_prefix("kestrel-settings:") {
            return Task::done(Message::Ipc(format!("settings {page}")));
        }
        if let Some(unit) = key.strip_prefix("kestrel-log:") {
            // A unit name's own characters only: nothing else reaches the shell line.
            let unit: String = unit
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "-_.:@\\".contains(*c))
                .collect();
            let line = services::defaults::in_terminal(
                &format!("journalctl --user -e -u '{unit}'"),
                Some(&unit),
            );
            return Task::done(Message::Dispatch(services::compositor::Action::Exec(line)));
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
        if let Some(path) = key.strip_prefix("kestrel-open:") {
            return Task::done(Message::Dispatch(services::compositor::Action::Open(
                path.into(),
            )));
        }
        // The file is read or copied off the UI thread (a screenshot is megabytes).
        if let Some(path) = key.strip_prefix("kestrel-copy:") {
            let path = path.to_string();
            return Task::future(async move {
                let _ = tokio::task::spawn_blocking(move || copy_file(&path)).await;
            })
            .discard();
        }
        if let Some(path) = key.strip_prefix("kestrel-save:") {
            let from = path.to_string();
            return Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || save_picture(&from))
                        .await
                        .ok()
                        .flatten()
                },
                move |saved| match saved {
                    Some(to) => Message::PictureSaved(id, to),
                    None => Message::Batch(Vec::new()),
                },
            );
        }
        Task::none()
    }

    /// A kept picture was saved: its entry now points at the saved file.
    pub(crate) fn picture_saved(&mut self, id: u32, saved: &std::path::Path) {
        if let Some(n) = self.notifications.iter_mut().find(|n| n.id == id) {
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
        let left = if s.time_left > 0 {
            format!(
                "{:.0}% left, about {}",
                s.percent,
                panels::control::duration(s.time_left)
            )
        } else {
            format!("{:.0}% left", s.percent)
        };
        let (summary, body, urgency) = match s.warning {
            3 => (
                "Battery low",
                format!("{left}. Plug in the charger soon."),
                1,
            ),
            _ => (
                "Battery almost empty",
                format!("{left}. Plug in the charger now: the laptop will stop by itself."),
                2,
            ),
        };
        let mut n = own_notification(summary, &body);
        n.urgency = urgency;
        n.app_icon = "battery-caution".into();
        n.sound = services::sounds::Sound::Named("dialog-warning".into());
        // One warning at a time: the critical one replaces the low one.
        if let Some(old) = self.battery_note.take() {
            self.notify(notifications::Event::Closed(old));
        }
        self.battery_note = Some(n.id);
        let _ = self.notify(notifications::Event::Added(n));
    }

    /// The screen is shared, recorded or mirrored and Settings › Notifications holds banners
    /// meanwhile (macOS's Focus "when mirroring or sharing the screen", Windows' "when
    /// duplicating the display"): they wait in the list, silent, and none already out stays;
    /// urgent ones still show.
    pub(crate) fn sharing_quiet(&self) -> bool {
        self.config.notifications.quiet_while_sharing
            && (!self.screen_apps.is_empty() || self.hypr.recording.is_some() || self.hypr.mirrored)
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
                let _ = self.notify(notifications::Event::Closed(id));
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
                format!(
                    "Only {} left {place}.",
                    services::housekeeping::left(l.free)
                )
            })
            .collect();
        let mut n = own_notification("Disk almost full", &lines.join(" "));
        n.app_icon = "drive-harddisk".into();
        n.actions = vec![("kestrel-settings:storage".into(), "Open Storage".into())];
        if let Some(old) = self.disk_note.take() {
            let _ = self.notify(notifications::Event::Closed(old));
        }
        self.disk_note = Some(n.id);
        self.notify(notifications::Event::Added(n))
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
                let _ = self.notify(notifications::Event::Closed(id));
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
            let mut n = own_notification(
                &format!("{name} failed"),
                &format!("{} stopped with an error.", f.unit),
            );
            n.app_icon = "dialog-warning".into();
            n.actions = vec![(format!("kestrel-log:{}", f.unit), "Show log".into())];
            if let Some(old) = self.failed_notes.insert(f.unit.clone(), n.id) {
                let _ = self.notify(notifications::Event::Closed(old));
            }
            let _ = self.notify(notifications::Event::Added(n));
        }
        Task::none()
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
            let _ = self.notify(notifications::Event::Closed(id));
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
        // page); GNOME's when it says none.
        let uri = net
            .check_uri
            .clone()
            .unwrap_or_else(|| PORTAL_FALLBACK.into());
        let mut n = own_notification(&format!("Sign in to {name}"), "");
        // kestrel's own icons, by name (`panels::notifications`).
        n.app_icon = if net.link == services::network::Link::Wired {
            "network"
        } else {
            "wifi"
        }
        .into();
        n.actions = vec![(format!("kestrel-portal:{uri}"), "Sign in".into())];
        self.portal_note = Some((primary, Some(n.id)));
        let _ = self.notify(notifications::Event::Added(n));
    }

    /// Banners gone: the last one shown is forgotten (its surface keeps its picture while it
    /// shrinks back into the island).
    pub(crate) fn settle_toasts(&mut self) {
        if self.toasts.is_empty() {
            self.toast_last = None;
        }
    }

    /// Whether pop-ups of `kind` show (Settings › Notifications › Pop-ups).
    pub(crate) fn pop_up_on(&self, kind: PopUp) -> bool {
        kind == PopUp::Reply
            || !self
                .config
                .notifications
                .pop_ups_off
                .iter()
                .any(|k| k == kind.id())
    }

    /// The island's pop-up now: a level or an event. The newest moment takes the island, as
    /// on macOS and iOS: a flash still showing goes (an older pop-up held the island over a
    /// newer one: "Caffeine Off" kept showing over the "Copied" after it, a recording 2026-12-01).
    pub(crate) fn put_osd(&mut self, o: Osd) {
        self.flash = None;
        self.osd = Some(o);
    }

    /// The island's flash now (something copied, a screenshot, a timer): the newest moment,
    /// so a pop-up still showing goes (`put_osd`).
    pub(crate) fn put_flash(&mut self, f: Flash) {
        self.osd = None;
        self.flash = Some(f);
    }

    pub fn show_osd(&mut self, kind: PopUp, icon: Icon, value: f32) {
        self.put_level(kind, icon, value, None, false);
    }

    /// The sound output's level, with the output it plays on ("AirPods").
    pub fn show_volume(&mut self, kind: PopUp, icon: Icon, value: f32, of: Option<String>) {
        self.put_level(kind, icon, value, of, true);
    }

    /// A level, with what it is the level of when that is worth saying.
    fn put_level(&mut self, kind: PopUp, icon: Icon, value: f32, of: Option<String>, volume: bool) {
        // The control centre already shows the level being changed.
        if self.panel.as_ref().is_some_and(|p| p.open) || !self.pop_up_on(kind) {
            return;
        }
        // The same level changing (dragged in its own card) keeps its card; anything else is
        // a new moment. The volume is the same level whatever its icon (it changes with it).
        let same = self
            .live_osd()
            .is_some_and(|o| o.text.is_none() && o.volume == volume && (volume || o.icon == icon));
        if !same {
            self.new_moment();
        }
        self.put_osd(Osd {
            icon,
            volume,
            value,
            text: None,
            sub: of,
            until: Instant::now() + tok::HOLD_OSD,
            // A click opens the control centre, where the level is set.
            action: Some(Message::Ipc("toggle control".into())),
        });
    }

    /// An event rather than a level: a title and a line under it (a device connecting, the
    /// charger). Shown longer than a level change, since it has more to read.
    pub fn show_event(&mut self, kind: PopUp, icon: Icon, title: String, sub: String) {
        if !self.pop_up_on(kind) {
            return;
        }
        self.new_moment();
        self.put_osd(Osd {
            volume: false,
            icon,
            value: 0.0,
            text: Some(title),
            // No second line when there is nothing to say on it.
            sub: (!sub.is_empty()).then_some(sub),
            until: Instant::now() + tok::HOLD_EVENT,
            action: Some(Message::Ipc("toggle control".into())),
        });
    }

    /// Do not disturb, airplane mode, Caffeine and the power mode, as they are now.
    pub(crate) fn modes(&self) -> (bool, bool, bool, Option<services::power::Profile>) {
        (
            self.dnd,
            crate::state::get(|s| s.toggles.airplane.is_some()),
            self.caffeine,
            self.power.profile,
        )
    }

    /// One of the modes changed (`modes` before this update): said in the island, as macOS
    /// says a Focus turned on by its key, unless the control centre is open (its tile already
    /// shows it) or the shell has just started (state read back, nothing pressed).
    pub(crate) fn modes_changed(
        &mut self,
        before: (bool, bool, bool, Option<services::power::Profile>),
    ) {
        let now = self.modes();
        if now == before
            || self.born.elapsed() < Duration::from_secs(3)
            || self
                .panel
                .as_ref()
                .is_some_and(|p| p.open && p.kind == PanelKind::Control)
        {
            return;
        }
        let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
        let (icon, title, sub) = if now.0 != before.0 {
            (
                if now.0 { Icon::BellOff } else { Icon::Bell },
                "Do not disturb",
                on_off(now.0),
            )
        } else if now.1 != before.1 {
            (Icon::Plane, "Airplane mode", on_off(now.1))
        } else if now.2 != before.2 {
            (Icon::Coffee, "Caffeine", on_off(now.2))
        } else {
            use services::power::Profile;
            // Read back at start (none before): nothing changed by anyone.
            if before.3.is_none() {
                return;
            }
            match now.3 {
                Some(Profile::PowerSaver) => (Icon::Leaf, "Power saver", String::new()),
                Some(Profile::Balanced) => (Icon::Gauge, "Balanced", String::new()),
                Some(Profile::Performance) => (Icon::Rocket, "Performance", String::new()),
                None => return,
            }
        };
        self.show_event(PopUp::Modes, icon, title.to_string(), sub);
    }

    /// The main player's song: its player and title, while it plays.
    pub(crate) fn song(&self) -> Option<(String, String)> {
        self.media
            .main()
            .filter(|p| p.playing && !p.title.is_empty())
            .map(|p| (p.bus.clone(), p.title.clone()))
    }

    /// A new song on the same player (`song` before this update): its title and artist in the
    /// island for a moment, as macOS's Now Playing and Android's media notice show a track
    /// change. Not when the island shows the song anyway (music inside it), the media panel is
    /// open, playback just started (pressing play is not news) or the shell just started.
    pub(crate) fn song_changed(&mut self, before: Option<(String, String)>) {
        let Some(now) = self.song() else {
            return;
        };
        let Some(before) = before else {
            return;
        };
        if now == before
            || now.0 != before.0
            || self.born.elapsed() < Duration::from_secs(3)
            || !self.config.bar.stands_alone("media")
            || self
                .panel
                .as_ref()
                .is_some_and(|p| p.open && p.kind == PanelKind::Media)
        {
            return;
        }
        let artist = self
            .media
            .main()
            .map(|p| p.artist.clone())
            .unwrap_or_default();
        self.show_event(PopUp::Music, Icon::Music, now.1, artist);
        // Pressed, it opens the player's panel (not the control centre).
        if let Some(o) = self.osd.as_mut() {
            o.action = Some(Message::Ipc("toggle media".into()));
        }
    }

    /// A drive plugged in: its name in the island for a moment, pressed it opens (as GNOME's
    /// "drive connected" and macOS's volume on the desktop).
    pub(crate) fn drive_plugged(&mut self, v: crate::services::disks::Volume) {
        if !self.pop_up_on(PopUp::Devices) {
            return;
        }
        self.new_moment();
        self.put_osd(Osd {
            volume: false,
            icon: Icon::Usb,
            value: 0.0,
            text: Some(v.name.clone()),
            sub: Some("Click to open".into()),
            until: Instant::now() + tok::HOLD_EVENT,
            action: Some(Message::OpenDrive(v.path, v.mount)),
        });
    }

    /// Opens a drive in the file manager, mounting it first when it is not.
    pub(crate) fn open_drive(&mut self, path: String, mount: Option<String>) -> Task<Message> {
        self.osd = None;
        match mount {
            Some(m) => Task::done(Message::Dispatch(services::compositor::Action::Open(m))),
            None => Task::perform(services::disks::mount(path), |r| match r {
                Ok(m) => Message::Dispatch(services::compositor::Action::Open(m)),
                Err(e) => {
                    log::warn!("open drive: {e}");
                    Message::Breathe
                }
            }),
        }
    }

    /// Takes the OSD away now (before a screenshot it would be in).
    pub fn hide_osd(&mut self) {
        self.osd = None;
    }

    /// The pointer over the island holds its pop-up or flash (as a banner under the pointer
    /// is held) and grows it into its card when it has one; leaving it, see `leave_moment`.
    pub(crate) fn hold_island(&mut self, on: bool) {
        if self.island_hover == on {
            return;
        }
        self.island_hover = on;
        if on {
            if self.expandable() {
                self.osd_expanded = true;
            }
            self.expand_grace = None;
        } else if !self.osd_expanded {
            // Grown into its card, the card lies over the island (as a banner does): leaving
            // the island is going into the card, and only leaving the card closes it.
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
            // The card lies over the island, so the pointer on it is off the island, whether
            // or not the bar heard it go (Hyprland tells a surface the pointer left only when
            // the pointer moves: the card grew under a resting pointer, and the island stayed
            // held after the pointer had gone, the card open for good).
            self.island_hover = false;
            self.expand_grace = None;
        } else {
            self.leave_moment();
        }
    }

    /// Something new takes the island: it starts as its pill, any card closed (a screenshot
    /// arriving over the volume's open card put the two in one card: a screenshot).
    pub(crate) fn new_moment(&mut self) {
        self.osd_expanded = false;
        self.expand_grace = None;
        self.clock_card = None;
    }

    /// The island or its card held under the pointer.
    pub(crate) fn island_held(&self) -> bool {
        self.island_hover || self.card_hover
    }

    /// The pointer left the island and its card: the card closes after a moment (crossing
    /// from one to the other keeps it), and the pop-up's time starts again in full.
    fn leave_moment(&mut self) {
        if self.island_held() {
            return;
        }
        let now = Instant::now();
        if self.osd_expanded {
            self.expand_grace = Some(now + tok::EXPAND_GRACE);
        }
        if let Some(o) = &mut self.osd {
            o.until = o.until.max(now + tok::HOLD_OSD);
        }
        if let Some(f) = &mut self.flash {
            f.until = f.until.max(now + tok::HOLD_FLASH);
        }
    }

    /// The pop-up showing now: its time not up, or held under the pointer (its time stands
    /// still). The one answer the island, its card and `expandable` use: the view asking the
    /// clock on its own dropped a held pop-up from the screen when its time ran out.
    pub(crate) fn live_osd(&self) -> Option<&Osd> {
        let now = Instant::now();
        self.osd
            .as_ref()
            .filter(|o| o.until > now || self.island_held())
    }

    /// The island's pop-up card's width: the pill's, at least `EXPANDED_MIN` (a "Copied" pill
    /// is far narrower). It grows out of the pill over the bar, as a banner does; the island
    /// itself never widens (its neighbours sliding read as sloppy: design call 2026-11-22, and
    /// snapping read as a glitch: a recording 2026-11-24).
    pub(crate) fn card_width(&self) -> f32 {
        self.focused_output()
            .and_then(|id| self.output(id))
            .map_or(EXPANDED_MIN, |o| o.island_w + 2.0 * tok::L)
            .clamp(EXPANDED_MIN, EXPANDED_WIDTH)
    }

    /// What the island shows now has a card to grow into: the volume (its outputs), a flash
    /// with one (a screenshot), or at rest the timer, stopwatch or alarms.
    pub(crate) fn expandable(&self) -> bool {
        if crate::modules::island::hosts_osd(self)
            && let Some(o) = self.live_osd()
        {
            return o.volume;
        }
        if let Some(f) = &self.flash {
            return f.card.is_some();
        }
        // At rest: the timer, stopwatch or alarms the pointer went on (`App::clock_card_open`).
        crate::modules::island::hosts_osd(self)
            && self.live_osd().is_none()
            && self.clock_card.is_some_and(|w| self.clocks.has(w))
    }

    pub(crate) fn expire(&mut self, now: Instant) {
        if self.privacy_hold.is_some_and(|h| h <= now) {
            self.privacy_hold = None;
            self.privacy_on = false;
        }
        if self
            .expand_grace
            .is_some_and(|g| g <= now && !self.island_held())
        {
            self.osd_expanded = false;
            self.expand_grace = None;
            self.clock_card = None;
        }
        if self.island_held() {
            // Held: only the banners' times run.
            let held = self.toast_hover;
            let before = self.toasts.len();
            self.toasts.retain(|t| t.until > now || held == Some(t.id));
            if self.toasts.len() != before {
                self.settle_toasts();
            }
            return;
        }
        if self.flash.as_ref().is_some_and(|f| f.until <= now) {
            self.flash = None;
        }
        let before = self.toasts.len();
        // The one under the pointer stays (DMS stops its time while hovered).
        let held = self.toast_hover;
        self.toasts.retain(|t| t.until > now || held == Some(t.id));
        if self.toasts.len() != before {
            self.settle_toasts();
        }
        // Its time is up: it goes (its card, if it has one, shrinks away on its render thread).
        if self.osd.as_ref().is_some_and(|o| o.until <= now) {
            self.osd = None;
        }
        // Nothing left to show: no card.
        if self.osd.is_none() && self.flash.is_none() && !self.expandable() {
            self.osd_expanded = false;
            self.expand_grace = None;
            self.clock_card = None;
        }
    }

    /// Something was copied: say so in the island.
    pub(crate) fn copied(&mut self, c: services::clipboard::Copied) {
        use services::clipboard::Copied;
        let mut action = Some(Message::Ipc("toggle clipboard".into()));
        // A screenshot: the island's pill says so ("Screenshot · Saved"), and grows into a card
        // with its picture and what can be done with it (Open, Copy, Save) under the pointer or
        // on a click (`shell::bar::expanded_core`).
        let mut card = None;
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
            // Copied from its own card: the card stays open, saying what was copied now.
            if let Some(f) = self.flash.as_mut()
                && matches!(f.card, Some(FlashCard::Colour { rgb: was }) if was == rgb)
            {
                f.detail = text;
                f.until = Instant::now() + tok::HOLD_FLASH;
                return;
            }
            if self.pop_up_on(PopUp::Copied) {
                self.new_moment();
                self.put_flash(Flash {
                    icon: Icon::Clipboard,
                    title: "Colour copied".into(),
                    detail: text,
                    until: Instant::now() + tok::HOLD_FLASH,
                    action: Some(Message::ExpandOsd),
                    card: Some(FlashCard::Colour { rgb }),
                });
            }
            return;
        }
        let (icon, title, detail) = match c {
            // Just "Copied" (design call 2026-11-13): the copied text itself was noise.
            // Its card shows its first lines and the clipboard's history.
            Copied::Text(t) => {
                card = Some(FlashCard::Copied { text: t });
                action = Some(Message::ExpandOsd);
                (Icon::Clipboard, "Copied".to_string(), String::new())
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
                // its picture: a click opens it, "Save" puts it in Pictures/Screenshots. Other
                // copied pictures are not (every copied image there was clutter). kestrel's own
                // screenshot says where it was saved, if it was, and brings its preview.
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
                if (full || shot) && self.config.sound.screenshot {
                    services::sounds::play(
                        &services::sounds::Sound::Named("screen-capture".into()),
                        self.config.sound.alert_volume(),
                    );
                }
                if shot && let Some(f) = file {
                    let mut actions = vec![
                        (format!("kestrel-open:{f}"), "Open".into()),
                        (format!("kestrel-copy:{f}"), "Copy".into()),
                    ];
                    // Already in Pictures/Screenshots: no "Save".
                    if saved.is_none() {
                        actions.push((format!("kestrel-save:{f}"), "Save".into()));
                    }
                    let note = self.remember(
                        "camera",
                        "Screenshot".into(),
                        saved
                            .as_ref()
                            .and_then(|p| p.parent())
                            .map_or(String::new(), |d| format!("Saved in {}", d.display())),
                        Some(notifications::Image::Path(f.clone())),
                        actions,
                    );
                    // A click on the pill grows it into its card (as the pointer does).
                    action = Some(Message::ExpandOsd);
                    card = Some(FlashCard::Shot {
                        note,
                        file: f,
                        saved: saved.is_some(),
                        preview,
                    });
                    // Just "Screenshot": taking one always copies it (and saves it unless
                    // asked not to), so "Saved" said what was known; the card's buttons tell
                    // the rest (a "Save" only when it was not).
                    (Icon::Camera, "Screenshot".to_string(), String::new())
                } else if full {
                    (Icon::Camera, "Screenshot copied".to_string(), String::new())
                } else {
                    (Icon::Image, "Image copied".to_string(), String::new())
                }
            }
            Copied::Other => (Icon::Clipboard, "Copied".to_string(), String::new()),
        };
        if self.pop_up_on(PopUp::Copied) {
            self.new_moment();
            self.put_flash(Flash {
                icon,
                title,
                detail,
                until: Instant::now() + tok::HOLD_FLASH,
                action,
                card,
            });
        }
    }
}

/// The page opened to sign in when NetworkManager has no check address of its own: GNOME's
/// (its portal helper's default).
const PORTAL_FALLBACK: &str = "http://nmcheck.gnome.org/";

/// A notification from kestrel itself (ids from the top of the range, clear of the server's).
pub(crate) fn own_notification(summary: &str, body: &str) -> Box<notifications::Notification> {
    Box::new(notifications::Notification {
        desktop: String::new(),
        id: own_id(),
        app: "kestrel".into(),
        app_icon: String::new(),
        summary: summary.into(),
        body: body.into(),
        actions: Vec::new(),
        image: None,
        urgency: 1,
        timeout: -1,
        time: std::time::SystemTime::now(),
        sound: services::sounds::Sound::Default,
        replaced: false,
    })
}

/// Ids for kestrel's own notifications: one counter from the top of the range (clear of the
/// server's, which count up), shared by every kind so two never get the same id.
pub(crate) fn own_id() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
    NEXT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed)
}

/// The icon for a BlueZ device class name.
pub(crate) fn device_icon(bluez: &str) -> Icon {
    match bluez {
        "audio-headset" | "audio-headphones" => Icon::Headphones,
        "audio-card" | "audio-speakers" => Icon::Speaker,
        "input-mouse" | "input-tablet" => Icon::Mouse,
        "input-keyboard" => Icon::Keyboard,
        "input-gaming" => Icon::Gamepad2,
        "phone" => Icon::Smartphone,
        _ if bluez.contains("watch") => Icon::Watch,
        _ => Icon::Bluetooth,
    }
}

/// Puts a file on the clipboard: a picture as the picture itself (pastes into any chat or
/// editor), anything else (a recording) as the file (pastes into a chat, a folder, an upload).
fn copy_file(path: &str) {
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
        Some(mime) => match std::fs::read(p) {
            Ok(d) => (mime, d),
            Err(_) => return,
        },
        None => (
            "text/uri-list",
            format!("{}\r\n", services::filechooser::uri(p)).into_bytes(),
        ),
    };
    services::clipboard::copy(&[mime], data);
}

/// Copies a kept picture into Pictures/Screenshots under a dated name.
fn save_picture(from: &str) -> Option<std::path::PathBuf> {
    let dir = services::xdg::user_dir("PICTURES").join("Screenshots");
    std::fs::create_dir_all(&dir).ok()?;
    let ext = std::path::Path::new(from)
        .extension()
        .map_or("png".into(), |e| e.to_string_lossy().into_owned());
    let to = dir.join(format!(
        "Screenshot_{}.{ext}",
        chrono::Local::now().format("%Y-%m-%d_%H.%M.%S")
    ));
    let picture = std::fs::read(from).ok()?;
    services::files::write_atomic(&to, &picture).ok()?;
    Some(to)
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
        let Some(n) = self.notifications.iter().find(|n| n.id == id) else {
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
            return Task::batch([gone, crate::panels::action::close_then(self, focus)]);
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
                Some(a) => Message::Dispatch(services::compositor::Action::Exec(
                    services::apps::command_line(&a),
                )),
                None => {
                    log::info!("notification {id}: no app found to bring forward");
                    Message::Close
                }
            },
        );
        Task::batch([gone, self.close(), start])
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
