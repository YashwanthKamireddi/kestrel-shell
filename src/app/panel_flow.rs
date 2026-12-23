//! Opening, switching and closing panels and the Settings window.

use super::*;
use crate::panels::PanelSpec;
use crate::panels::registry::{Place, Route};

/// The Settings window's app id (Hyprland's class for it).
pub const SETTINGS_CLASS: &str = "kestrel-settings";

impl App {
    /// Opens Settings as an ordinary window, or brings the open one forward.
    pub fn open_settings(&mut self) -> Task<Message> {
        // A panel open over it goes (Settings is not a panel any more).
        let close = if self.panel.as_ref().is_some_and(|p| p.open) {
            self.close()
        } else {
            Task::none()
        };
        if self.settings_window.is_some() {
            return Task::batch([
                close,
                Task::perform(
                    services::compositor::run(services::compositor::Action::FocusApp(
                        SETTINGS_CLASS.into(),
                    )),
                    |r| crate::app::route::failed("Settings not shown", r),
                ),
            ]);
        }
        let (id, task) = kestrel_runtime::task::new_window(kestrel_runtime::WindowSettings {
            title: "Settings".into(),
            app_id: SETTINGS_CLASS.into(),
            size: (980, 660),
            min_size: (760, 480),
        });
        self.settings_window = Some(id);
        Task::batch([close, task, crate::app::route::open_settings(self)])
    }

    /// Closes the Settings window: a toggle while it is in front, `kestrel close settings`, or
    /// one of its buttons that hands over to a terminal. (Its ✕ closes it in the compositor;
    /// `WindowClosed` then forgets it.)
    pub fn close_settings(&mut self) -> Task<Message> {
        match self.settings_window {
            Some(id) => {
                self.settings_gone();
                kestrel_runtime::task::destroy_layer_surface(id)
            }
            None => Task::none(),
        }
    }

    /// The Settings window is gone, however it went (closed here or by the compositor): it is
    /// forgotten and what was half done in it ends (`settings::closed`).
    pub(crate) fn settings_gone(&mut self) {
        self.settings_window = None;
        panels::settings::closed(&mut self.panels.settings);
    }

    /// Settings on `page`: opened, or brought forward on it.
    pub(crate) fn settings_at(&mut self, page: panels::settings::Page) -> Task<Message> {
        let opened = self.open_settings();
        let page = crate::app::route::update(
            self,
            panels::Message::Settings(panels::settings::Message::Show(page)),
        );
        Task::batch([opened, page])
    }

    /// Where `route` leads, opened, or closed when it shows there already (every bar item and
    /// `kestrel toggle` toggle what they open): under the bar item pressed (`at`: its output
    /// and its box), or, from a key (None), on the focused screen under the item that opens it
    /// there (`modules::anchors`: the weather's page under the weather, the system pop-up
    /// under its dial), else from its home (DESIGN-v2 §12 rule 2: attached to what opens it).
    pub(crate) fn open_route(
        &mut self,
        route: Route,
        at: Option<(OutputId, Rectangle)>,
    ) -> Task<Message> {
        let kind = match route {
            Route::Settings(page) => return self.settings_at(page),
            Route::Command(scope) => return self.toggle_scope(scope),
            Route::Surface(kind) => kind,
            Route::Desk(_) => PanelKind::Desk,
            Route::Menu(_) => PanelKind::Menu,
        };
        let (output, at) = match at.map_or_else(|| self.key_place(route, kind), Ok) {
            Ok(place) => place,
            Err(why) => return Task::done(Message::Failed("Not opened".into(), why)),
        };
        match route {
            // A bar item's menu: closed when open on that item, else opened (or moved) to it.
            Route::Menu(item) => {
                let open_here = self
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == PanelKind::Menu && p.output == output)
                    && self.panels.menu.item == Some(item);
                if open_here {
                    return self.close();
                }
                self.panels.menu.item = Some(item);
                self.open_panel(PanelKind::Menu, output, at)
            }
            // The Desk on a page: opened there, or moved there when open on another page, or
            // closed when open there already (through the page message, so Wi-Fi scans and
            // Bluetooth searches as when opened by hand).
            Route::Desk(page) => super::dispatch::panels::control_at(self, page, output, at),
            // The overview (the switcher, sticky) opens once its pictures are current (a frame
            // or so); its cards are sized from the room on its screen (`overview::fit`).
            Route::Surface(PanelKind::Overview)
                if !self
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == kind && p.output == output) =>
            {
                let Some(size) = self.output(output).map(|o| o.size) else {
                    return Task::none();
                };
                let floating = self.config.bar.style.floating();
                let room = panels::overview::Room::on(floating, self.frame(), size);
                let a = panels::overview::prepare(
                    &mut self.panels.overview,
                    &self.hypr,
                    output,
                    at,
                    room,
                    self.config.workspaces,
                );
                crate::app::route::perform(self, a, |m| {
                    Message::Panel(panels::Message::Overview(m))
                })
            }
            _ => {
                // The tray opens on its list of apps (its icons open their own menus:
                // `Message::TrayMenu`).
                if kind == PanelKind::Tray {
                    let _ = panels::tray::open(&mut self.panels.tray, None);
                }
                self.toggle(kind, output, at)
            }
        }
    }

    /// Where a key opens `route` (a page of surface `kind`): the focused screen, under the
    /// first item in its bar that opens it (`modules::anchors`), as a click there would; with
    /// none there, or for a surface that does not hang, from its home (`registry::Place`).
    fn key_place(&self, route: Route, kind: PanelKind) -> Result<(OutputId, Rectangle), String> {
        let o = self.focused()?;
        let home = match kind.spec().place {
            Place::Hung(home) => {
                if let Some(item) =
                    crate::modules::anchors(route).find_map(|k| self.bar_host.button(o.bar, &k))
                {
                    return Ok((o.id, item));
                }
                home.x(o.size.width)
            }
            _ => o.size.width / 2.0,
        };
        let at = Rectangle::new(
            kestrel_runtime::Point::new(home, 0.0),
            Size::new(0.0, tok::BAR),
        );
        Ok((o.id, at))
    }

    /// The Command surface in a scope (`toggle clipboard`, `toggle emoji`, the Running item):
    /// closed when it shows that scope, moved to it when open in another, else opened in it.
    fn toggle_scope(&mut self, scope: panels::command::Scope) -> Task<Message> {
        let open = self
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Command);
        if open && panels::command::scope_now(&self.panels.command) == scope {
            return self.close();
        }
        if open {
            let live = panels::command::Live::of(&crate::app::cx::of(self).1);
            let a = panels::command::in_scope(&mut self.panels.command, scope, &live);
            return crate::app::route::perform(self, a, |m| {
                Message::Panel(panels::Message::Command(m))
            });
        }
        self.panel_keys = true;
        self.open_command(None, Some(scope))
    }

    pub(crate) fn toggle(
        &mut self,
        kind: PanelKind,
        output: OutputId,
        button: Rectangle,
    ) -> Task<Message> {
        if let Some(p) = &mut self.panel
            && p.output == output
            && p.kind == kind
            && p.open
        {
            return self.close();
        }
        self.show(kind, output, button)
    }

    /// The bar item a surface opened from `button` (its box on output `output`'s bar) hangs
    /// under (`shell::hang::place`): in the floating styles the bubble round it, whose edge the
    /// sheet lines up with (DESIGN-v2 §12 rule 2); else the button itself. As its left edge and
    /// width on the screen.
    pub(crate) fn item_of(&self, output: OutputId, button: Rectangle) -> (f32, f32) {
        let b = if self.config.bar.style.floating() {
            self.output(output)
                .and_then(|o| self.bar_host.bubble(o.bar, button))
                .unwrap_or(button)
        } else {
            button
        };
        (b.x, b.width)
    }

    /// Asked to open `kind` under `button`, or move the open panel there.
    pub(crate) fn show(
        &mut self,
        kind: PanelKind,
        output: OutputId,
        button: Rectangle,
    ) -> Task<Message> {
        self.open_panel(kind, output, button)
    }

    /// Opens `kind` under `button` now (a waiting panel's `Action::Open` comes here), or moves
    /// the open panel there.
    pub fn open_panel(
        &mut self,
        kind: PanelKind,
        output: OutputId,
        button: Rectangle,
    ) -> Task<Message> {
        // Another panel in a question's place: its question is answered "cancelled".
        if let Some(old) = self
            .panel
            .as_ref()
            .filter(|p| p.open && p.kind != kind)
            .map(|p| p.kind)
        {
            crate::app::route::closed(self, old);
        }
        if self.output(output).is_none() {
            return Task::none();
        }
        // Under its item: where it stands is `shell::hang`'s (`App::panel_place`).
        let item = self.item_of(output, button);
        // A core panel's height, its view's, measured through the update's own `Measurer`:
        // the commit after this handler finds the same layout kept (measured here and again
        // there, opening laid the panel out twice).
        let view = crate::app::route::core_view(self, kind);
        let h = self.measured.0.measure(&view, kind.spec().width());
        self.core_height = Some((kind, h));
        match &mut self.panel {
            // The same panel, reopened while it was closing.
            Some(p) if p.output == output && p.kind == kind => {
                p.open = true;
                p.item = item;
            }
            // Anything else, a switch included: the panel is there in its own place under the
            // bar, at once; the old panel is simply replaced.
            _ => {
                self.panel = Some(Panel {
                    kind,
                    output,
                    open: true,
                    item,
                    h,
                });
            }
        }
        let surface = self.sync_panel_surface();
        Task::batch([surface, crate::app::route::opened(self, kind)])
    }

    /// The Command surface opened on the focused screen, centred (`kestrel open command`);
    /// with `selection`, that text as its query and what fits it first. Whatever was open goes
    /// (a launcher already asking answers "cancelled").
    pub(crate) fn open_command(
        &mut self,
        selection: Option<String>,
        scope: Option<panels::command::Scope>,
    ) -> Task<Message> {
        // On what runs: read whole first, opened once it is in (`command::running::read_all`).
        if selection.is_none() && scope == Some(panels::command::Scope::Running) {
            if panels::command::running::ask(&mut self.panels.command) {
                let keep = panels::command::running::kept(&self.panels.command);
                return Task::perform(panels::command::running::read_all(keep), |r| {
                    Message::RunningRead(Box::new(r))
                });
            }
            // Asked again while it reads: opened once, when it is in.
            if panels::command::running::waiting(&self.panels.command) {
                return Task::none();
            }
        }
        let close = if self.panel.as_ref().is_some_and(|p| p.open) {
            self.close()
        } else {
            Task::none()
        };
        let (out, w) = match self.focused() {
            Ok(o) => (o.id, o.size.width),
            Err(why) => {
                let said = Task::done(Message::Failed("Not opened".into(), why));
                return Task::batch([close, said]);
            }
        };
        let mid = Rectangle {
            x: w / 2.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let open = self.open_panel(PanelKind::Command, out, mid);
        // After the launcher's own opening reset its query: its scope.
        let live = panels::command::Live::of(&crate::app::cx::of(self).1);
        let scoped = match scope {
            Some(s) => {
                let a = panels::command::in_scope(&mut self.panels.command, s, &live);
                crate::app::route::perform(self, a, |m| Message::Panel(panels::Message::Command(m)))
            }
            None => Task::none(),
        };
        let Some(text) = selection else {
            return Task::batch([close, open, scoped]);
        };
        let a = panels::command::with_selection(&mut self.panels.command, text, &live);
        let selected =
            crate::app::route::perform(self, a, |m| Message::Panel(panels::Message::Command(m)));
        Task::batch([close, open, scoped, selected])
    }

    pub(crate) fn close(&mut self) -> Task<Message> {
        // A question closed without an answer (a file, "Open with", a password): whoever
        // waits on it hears "cancelled".
        if let Some(kind) = self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            crate::app::route::closed(self, kind);
        }
        // One asked for but still waiting for its content stays closed too.
        crate::app::route::cancel(self);
        // Gone on the click (design call 2026-11-13: any delay closing felt slow): its card is
        // hidden at once and its surface kept for the next panel (`park_panel_surface`).
        self.panel = None;
        if self.after_close.is_some() {
            // What waits for the panel to be gone (a window to focus, a capture) waits until
            // Hyprland shows no panel layer, when it has given the keyboard back: the surface
            // goes, and the kept ones with it.
            let kept = self.unpark(|_| true);
            Task::batch([self.drop_panel_surface(), kept])
        } else {
            self.park_panel_surface()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::settings;

    /// Records new keys for one of the user's shortcuts in Settings › Shortcuts.
    fn rebinding(app: &mut App) {
        let _ = app.open_settings();
        // The page is shown once its reads are in (`Arrived`).
        for m in [
            settings::Message::Page(settings::Page::Shortcuts),
            settings::Message::Arrived(settings::Page::Shortcuts),
            settings::Message::Rebind("SUPER + T".into()),
        ] {
            let _ = crate::app::route::update(app, panels::Message::Settings(m));
        }
        assert!(settings::recording(&app.panels.settings));
    }

    #[test]
    fn closing_settings_stops_recording_a_shortcut() {
        // Closed by a toggle or `kestrel close settings`.
        let (mut app, _) = crate::app::boot();
        rebinding(&mut app);
        let _ = app.close_settings();
        assert!(app.settings_window.is_none());
        assert!(!settings::recording(&app.panels.settings));

        // Closed by its ✕ (the compositor).
        rebinding(&mut app);
        let id = app.settings_window;
        let _ = crate::app::update(&mut app, Message::WindowClosed(id.unwrap()));
        assert!(app.settings_window.is_none());
        assert!(!settings::recording(&app.panels.settings));
    }

    #[test]
    fn settings_closes_itself_not_the_panel() {
        // Storage › a drive's Open hands over to the file manager and closes Settings.
        let (mut app, _) = crate::app::boot();
        let _ = app.open_settings();
        let _ = crate::app::route::update(
            &mut app,
            panels::Message::Settings(settings::Message::VolumeOpen(
                "/dev/null".into(),
                Some("/tmp".into()),
            )),
        );
        assert!(app.settings_window.is_none());
    }

    #[test]
    fn control_centre_gear_keeps_settings_open() {
        // Settings is the window in front; the gear in the control centre brings it forward.
        let (mut app, _) = crate::app::boot();
        let _ = app.open_settings();
        app.hypr.window_class = SETTINGS_CLASS.into();
        let _ = crate::app::route::update(
            &mut app,
            panels::Message::Desk(panels::desk::Message::Open(crate::api::Command::Settings(
                None,
            ))),
        );
        assert!(app.settings_window.is_some());
    }

    #[test]
    fn keys_typed_in_settings_are_its_own() {
        // The open panel's keys (and Esc) ignore what is typed in Settings' window.
        let (mut app, _) = crate::app::boot();
        let other = SurfaceId::unique();
        assert!(!crate::app::route::in_settings(&app, other));
        let _ = app.open_settings();
        let settings = app.settings_window.unwrap();
        assert!(crate::app::route::in_settings(&app, settings));
        assert!(!crate::app::route::in_settings(&app, other));
    }

    /// A 1920×1080 monitor, as the compositor would announce it.
    fn monitor(app: &mut App) -> OutputId {
        let id = OutputId::for_tests(1);
        let _ = crate::app::update(
            app,
            Message::Output(OutputEvent::Added(kestrel_runtime::OutputInfo {
                id,
                name: "eDP-1".into(),
                description: None,
                scale_factor: 1,
                logical_size: Some((1920, 1080)),
                make: String::new(),
                model: String::new(),
            })),
        );
        id
    }

    #[test]
    fn space_typed_in_settings_leaves_the_music_panel_alone() {
        // Settings open, then the Desk's Now opened with the mouse: the keyboard stays with
        // Settings, whose search is where Space is typed.
        let (mut app, _) = crate::app::boot();
        app.media.players.push(crate::services::mpris::Player {
            bus: "org.mpris.MediaPlayer2.test".into(),
            ..Default::default()
        });
        let out = monitor(&mut app);
        let _ = app.open_settings();
        let settings = app.settings_window.unwrap();
        let _ = app.open_panel(
            PanelKind::Desk,
            out,
            Rectangle::new(kestrel_runtime::Point::ORIGIN, Size::ZERO),
        );
        let _ = crate::app::route::update(
            &mut app,
            panels::Message::Desk(panels::desk::Message::Page(panels::desk::DeskPage::Now)),
        );
        assert!(app.desk_on(panels::desk::DeskPage::Now));

        let space = |w| Message::Panel(panels::Message::Key(w, panels::Key::Space));
        let _ = crate::app::update(&mut app, space(settings));
        assert!(!panels::media::asked(&app.panels.media));
        // Typed in the panel itself it plays or pauses.
        let panel = SurfaceId::unique();
        let _ = crate::app::update(&mut app, space(panel));
        assert!(panels::media::asked(&app.panels.media));
    }

    #[test]
    fn a_kept_panel_surface_takes_no_click_and_no_key() {
        use kestrel_runtime::KeyboardInteractivity as K;
        let (mut app, _) = crate::app::boot();
        let out = monitor(&mut app);
        let key = Rectangle::new(kestrel_runtime::Point::ORIGIN, Size::ZERO);
        // The markup editor, a panel with a surface of its own (one hung from the bar is drawn on
        // the bar's surface, `App::chrome_panel`; a private one is never kept, `park`).
        let _ = app.open_panel(PanelKind::Markup, out, key);
        let (id, ..) = app.panel_surface.expect("the editor has its surface");

        // Closed: kept, with an empty input region (not `None`: that is all of it) and no
        // keyboard.
        let task = app.close();
        assert!(!task.destroys(id), "kept, not destroyed");
        assert!(app.parked.iter().any(|p| p.id == id && p.output == out));
        assert_eq!(task.input_given(id), (Some(Some(vec![])), Some(K::None)));
        // Nothing after gives it either back while it is kept: the syncs, the overlay's plan.
        let task = crate::app::sync(&mut app);
        assert_eq!(task.input_given(id), (None, None));
        assert!(app.parked.iter().any(|p| p.id == id), "kept");

        // The next panel, of another kind, takes it: its input region and its keyboard are
        // given before it shows (`PanelReady`).
        let task = app.open_panel(PanelKind::Picker, out, key);
        assert_eq!(app.panel_surface.map(|p| p.0), Some(id));
        assert!(app.parked.is_empty());
        let (region, keyboard) = task.input_given(id);
        assert!(region.is_some_and(|r| r.is_some_and(|r| r.len() == 1)));
        assert!(
            keyboard.is_some_and(|k| k != K::None),
            "its keyboard, given before it shows"
        );
        assert!(app.panel_waiting.is_some());
        let _ = crate::app::update(&mut app, Message::PanelReady(id));
        assert!(app.panel_waiting.is_none(), "shown");

        // Closed for something that waits until Hyprland shows no panel (a window to focus):
        // it goes.
        app.after_close = Some(Message::Batch(Vec::new()));
        let task = app.close();
        assert!(task.destroys(id));
        assert!(app.parked.is_empty());

        // A kept one goes under memory pressure (not after a while unused: `park`).
        app.after_close = None;
        let cases: [fn(&mut App, SurfaceId) -> Task<Message>; 1] =
            [|app, _| crate::app::update(app, Message::Pressure)];
        for gone in cases {
            let _ = app.open_panel(PanelKind::Markup, out, key);
            let (id, ..) = app.panel_surface.expect("a new surface");
            let _ = app.close();
            assert_eq!(app.parked.len(), 1);
            assert!(gone(&mut app, id).destroys(id));
            assert!(app.parked.is_empty());
        }

        // A kept one goes with its output.
        let _ = app.open_panel(PanelKind::Markup, out, key);
        let (id, ..) = app.panel_surface.expect("a new surface");
        let _ = app.close();
        let task = crate::app::update(&mut app, Message::Output(OutputEvent::Removed(out)));
        assert!(task.destroys(id));
        assert!(app.parked.is_empty());
    }

    #[test]
    fn only_keys_typed_in_settings_are_recorded() {
        // Recording new keys; Shift+A typed into the launcher is not them.
        let (mut app, _) = crate::app::boot();
        let _ = app.open_settings();
        let settings = app.settings_window.unwrap();
        // Recording happens on the Shortcuts page.
        for m in [
            settings::Message::Page(settings::Page::Shortcuts),
            settings::Message::Arrived(settings::Page::Shortcuts),
            settings::Message::Record(true),
        ] {
            let _ = crate::app::route::update(&mut app, panels::Message::Settings(m));
        }
        assert!(
            settings::recording(&app.panels.settings),
            "recording started"
        );
        let launcher = SurfaceId::unique();
        let _ = crate::app::route::update(
            &mut app,
            panels::Message::Combo(launcher, "SHIFT + A".into()),
        );
        assert!(settings::recording(&app.panels.settings));
        let _ = crate::app::route::update(
            &mut app,
            panels::Message::Combo(settings, "SUPER + Y".into()),
        );
        assert!(!settings::recording(&app.panels.settings));
    }
}
