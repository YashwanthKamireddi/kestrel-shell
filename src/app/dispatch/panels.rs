//! Opening, routing and closing panels; commands; batches.

use super::super::*;

#[allow(clippy::too_many_lines)]
pub(crate) fn handle(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::Open(route, output, button) => {
            // Clicked: the keyboard stays with the app in use (see `sync_surfaces`). Pressed
            // with Enter while the bar has the keyboard: the panel takes it.
            app.panel_keys = app.bar_keys.is_some();
            app.open_route(route, Some((output, button)))
        }
        Message::BarKey(k) => app.bar_key(k),
        Message::RuleFor(class) => {
            let close = app.close();
            let opened = app.open_settings();
            let page = crate::app::route::update(
                app,
                panels::Message::Settings(panels::settings::Message::Show(
                    panels::settings::Page::Windows,
                )),
            );
            let rule = crate::app::route::update(
                app,
                panels::Message::Settings(panels::settings::Message::RuleOpen(Some(class))),
            );
            // The rule is at the page's end: Settings scrolls there once drawn.
            app.settings_to_end = true;
            Task::batch([close, opened, page, rule])
        }
        // Freed pictures go back to the system by themselves (main.rs, memory_policy).
        Message::Close => app.close(),
        // Esc in Settings' window is Settings' (a list to close, a drag to cancel), never the
        // open panel's.
        Message::Dispatch(a) => {
            // Kestrel moves the keyboard to another window on the user's behalf: where it was is
            // kept to go back to (`kestrel back`, `agent next`, the "Back to" rows). Starting
            // an app or opening a link is no jump: it kept the window it was asked from as the
            // way back, and so lost an `agent next` return (a link opened from the agent's
            // window, its tab in a browser that never took the focus).
            if let crate::services::compositor::Action::FocusWindow(w) = &a {
                app.jumped();
                app.focus_chosen = Some(w.clone());
            }
            dispatch(a)
        }
        // Alt+Tab is its own way back: no jump kept, so the island grows no Back at every
        // switch (app/back.rs). The window chosen counts as used at once (`note_focus`).
        Message::Switched(address) => {
            app.focus_chosen = Some(address.clone());
            dispatch(crate::services::compositor::Action::FocusWindow(address))
        }
        Message::WorkspaceScroll(lines) => app.workspace_scroll(lines),
        Message::DeviceDone(path, r) => app.device_done(path, r),
        Message::Shot(r) => app.shot_taken(r),
        Message::Picked(r) => app.picked(r),
        Message::ShareReady(r) => app.share_ready(r),
        Message::EditPicture(file) => app.markup_open(file),
        Message::MarkupReady(r) => app.markup_ready(r),
        Message::MarkupMade(r) => app.markup_made(r),
        Message::ShootArea(monitor, area, screen, purpose) => {
            app.shoot_area(monitor, area, screen, purpose)
        }
        Message::PickAt(f) => app.pick_at(f),
        Message::ReadArea(monitor, area, screen, qr) => app.read_area(monitor, area, screen, qr),
        Message::TextRead(r) => app.text_read(r),
        Message::QrRead(r) => app.qr_read(r),
        Message::JoinCode(w) => {
            app.qr_join = Some(w.ssid.clone());
            let ssid = w.ssid.clone();
            app.change(Change::Join(
                ssid,
                crate::services::network::Command::JoinCode(w),
            ))
        }
        Message::ColourSample(sample) => {
            if let Some(crate::panels::picker::Choosing::Colour(c)) =
                app.panels.picker.choosing.as_mut()
            {
                c.sampled(sample);
            }
            Task::none()
        }
        Message::CopyColour(rgb, text) => app.copy_colour(rgb, text),
        Message::Break(snooze) => {
            app.break_answered(snooze);
            Task::none()
        }
        Message::Change(c) => app.change(c),
        Message::NetDone(ssid, r) => app.net_done(ssid, r),
        Message::RecordWith(area, audio) => app.record_with(area, audio),
        // voxtype's own cancel, written where it reads it (`services::dictation::cancel`).
        Message::CancelDictation => {
            if let Err(why) = crate::services::dictation::cancel() {
                return Task::done(Message::Failed("Dictation not cancelled".into(), why));
            }
            Task::none()
        }
        Message::StopRecording => {
            // SIGINT, so wf-recorder finishes the file; only this session's recorder (the one
            // Hyprland's state names), never every wf-recorder on the machine.
            if let Some(pid) = app.hypr.recording_pid {
                // Safety: kill(2) on a pid read from this session's Hyprland clients.
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGINT);
                }
            }
            Task::none()
        }
        Message::Panel(m) => match from_surface(m) {
            Message::Panel(m) => crate::app::route::update(app, m),
            asked => super::update_inner(app, asked),
        },
        Message::Ipc(line) => app.ipc(&line),
        Message::Command(c) => {
            // KESTREL_TRACE: when the command reached the UI thread (its socket read is traced
            // in `ipc`), so a key's time to the screen can be read step by step.
            if kestrel_scene::tracing() {
                log::info!("{:.1} ipc handled: {}", kestrel_scene::trace_ms(), c.name());
            }
            app.command(c)
        }
        Message::Asked(id, q) => app.asked(id, q),
        Message::Subscribe(s) => {
            app.touched = Touched::NONE;
            app.subscribe(s);
            Task::none()
        }
        Message::TrayMenu(item, output, rect) => {
            app.panel_keys = app.bar_keys.is_some();
            let same = app
                .panel
                .as_ref()
                .is_some_and(|p| p.open && p.kind == PanelKind::Tray && p.output == output)
                && panels::tray::showing(&app.panels.tray, item.as_ref());
            let known = item
                .as_ref()
                .is_none_or(|i| panels::tray::cached(&app.panels.tray, i));
            let a = panels::tray::open(&mut app.panels.tray, item);
            let task =
                crate::app::route::perform(app, a, |m| Message::Panel(panels::Message::Tray(m)));
            let x = rect.unwrap_or_else(|| {
                let w = app.output(output).map_or(1920.0, |o| o.size.width);
                Rectangle::new(
                    kestrel_runtime::Point::new(w - 160.0, 0.0),
                    Size::new(0.0, tok::BAR),
                )
            });
            app.panels.tray.pending = None;
            // Re-opening the same menu closes it; another one switches in place: at once when
            // its menu is known, else as soon as it has been read (never "Loading…" first).
            let shown = if same {
                app.close()
            } else if known {
                app.show(PanelKind::Tray, output, x)
            } else {
                app.panels.tray.pending = Some((output, x));
                Task::none()
            };
            Task::batch([task, shown])
        }
        Message::Batch(list) => Task::batch(list.into_iter().map(Task::done)),
        Message::Paste(id) => Task::perform(
            async {
                tokio::task::spawn_blocking(crate::services::clipboard::paste_text)
                    .await
                    .ok()
                    .flatten()
            },
            move |t| Message::Pasted(id, t),
        ),
        Message::Pasted(id, Some(text)) => {
            let mut asked = app.panel_host.type_into(id, &text);
            asked.extend(app.windows.type_into(id, &text));
            asked.extend(app.bar_host.type_into(id, &text));
            Task::batch(asked.into_iter().map(Task::done))
        }
        Message::Pasted(_, None) => Task::none(),
        Message::Selected(Ok(text), scope) => app.open_command(Some(text), scope),
        Message::RunningRead(r) => {
            if !crate::panels::command::running::arrived(&mut app.panels.command, *r) {
                return Task::none();
            }
            app.open_command(None, Some(crate::panels::command::Scope::Running))
        }
        Message::MachineRead(d, output, at) => {
            if !panels::desk::system::arrived(&mut app.panels.desk, *d) {
                return Task::none();
            }
            control_at(app, panels::desk::DeskPage::System, output, at)
        }
        Message::Selected(Err(why), _) => {
            Task::done(Message::Failed("Selection not read".into(), why))
        }
        Message::PasteQueue(id) => {
            app.paste_queued(id);
            Task::none()
        }
        Message::PasteDone(r) => app.paste_done(r),
        // Said as KDE says it: the app did not crash, the machine ran out of memory.
        Message::AppKilled(name) => {
            app.say(crate::app::Said::AppKilled(crate::app::Notice {
                icon: Some(crate::ui::Icon::Info),
                ..crate::app::Notice::new(
                    format!("{name} was closed"),
                    "The computer ran out of memory, so the system closed it. Work in it that was not saved may be lost.",
                )
            }));
            Task::none()
        }
        // Told, with its details a press away (`coredumpctl info`, in the user's terminal): before,
        // a crash went untold (Omarchy's crash watch does the same).
        Message::AppCrashed(c) => {
            let body = if c.program == "kestrel" {
                "kestrel stopped unexpectedly and was started again.".to_string()
            } else {
                "It stopped unexpectedly. Work in it that was not saved may be lost.".to_string()
            };
            app.say(crate::app::Said::AppCrashed(crate::app::Notice {
                icon: Some(crate::ui::Icon::Info),
                actions: vec![(format!("kestrel-crash:{}", c.pid), "Details".into())],
                ..crate::app::Notice::new(format!("{} crashed", c.name), body)
            }));
            Task::none()
        }
        Message::Session(c) => {
            use crate::services::logind::Change;
            let what = match c {
                Change::Sleep => "sleep",
                Change::Wake => "wake",
                Change::Lid(true) => "lid-closed",
                Change::Lid(false) => "lid-opened",
            };
            crate::api::emit(crate::api::Kind::Session, || crate::api::Event::Session {
                what,
            });
            Task::none()
        }
        Message::Refused(was, what, why) => {
            app.put_back(was);
            Task::done(Message::Failed(what, why))
        }
        Message::Failed(what, why) => {
            log::error!("{what}: {why}");
            app.say(crate::app::Said::Failed { what, why });
            Task::none()
        }
        _ => unreachable!("routed here by app::dispatch"),
    }
}

impl App {
    /// The wheel or touchpad over the workspaces: a step per notch (a touchpad: per 40 px),
    /// each from the workspace last asked for while Hyprland has not answered yet (notches
    /// that came before its answer all went to the same workspace: audit 2026-12-03).
    pub(crate) fn workspace_scroll(&mut self, lines: f32) -> Task<Message> {
        // How long an asked-for workspace stands in for Hyprland's answer.
        const PENDING: std::time::Duration = std::time::Duration::from_millis(250);
        let (acc, asked) = &mut self.ws_scroll;
        // A change of direction starts the count again.
        if acc.signum() != lines.signum() {
            *acc = 0.0;
        }
        *acc += lines;
        let steps = acc.trunc() as i32;
        if steps == 0 {
            return Task::none();
        }
        *acc -= steps as f32;
        let now = std::time::Instant::now();
        // The workspace shown on the focused screen, as Hyprland says: not yet said, nothing
        // moves (workspace 1 stood in for it).
        let Some(shown) = self.hypr.active_on(&self.hypr.focused_monitor) else {
            log::warn!(
                "workspaces: no active workspace known on {:?}; the scroll is not acted on",
                self.hypr.focused_monitor
            );
            return Task::none();
        };
        let from = match *asked {
            Some((id, at)) if now.duration_since(at) < PENDING && id != shown => id,
            _ => shown,
        };
        // A wheel down (positive lines) goes back, as the bar always did; every whole step
        // counts (a fast wheel event carrying three notches moved one: QA 2026-12-05).
        let to = crate::shell::bar::scroll_target(&self.hypr, from, self.config.workspaces, -steps);
        *asked = Some((to, now));
        Task::perform(
            crate::services::compositor::run(crate::services::compositor::Action::FocusWorkspace(
                to,
            )),
            |r| crate::app::route::failed("Workspace not changed", r),
        )
    }
}

/// The Desk on `page` on `output`, under `button`: closed when it is open there already, else
/// opened (or moved to that page and under that button when open on another), as a bar button
/// and `kestrel toggle <page>` ask.
pub(crate) fn control_at(
    app: &mut App,
    page: panels::desk::DeskPage,
    output: OutputId,
    button: Rectangle,
) -> Task<Message> {
    let open_here = app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Desk && p.output == output);
    if open_here && app.panels.desk.page() == page {
        return app.close();
    }
    // The System page opens once the machine is read (Command's Running scope does the same:
    // opened first, its first frame had nothing and its readings came a frame later).
    if page == panels::desk::DeskPage::System {
        if panels::desk::system::ask(&mut app.panels.desk) {
            return Task::perform(crate::services::system::detail_now(None), move |d| {
                Message::MachineRead(Box::new(d), output, button)
            });
        }
        // Asked again while it reads: opened once, when it is in.
        if panels::desk::system::waiting(&app.panels.desk) {
            return Task::none();
        }
    }
    let shown = if open_here {
        // Open from another item (the time's, now the weather's): it moves under this one,
        // attached to what opened it (DESIGN-v2 §12 rule 2).
        let item = app.item_of(output, button);
        if let Some(p) = app.panel.as_mut() {
            p.item = item;
        }
        Task::none()
    } else {
        app.toggle(PanelKind::Desk, output, button)
    };
    let page = crate::app::route::update(
        app,
        panels::Message::Desk(panels::desk::Message::Show(page)),
    );
    Task::batch([shown, page])
}

/// Asks the compositor; a failure is said on the island.
fn dispatch(a: crate::services::compositor::Action) -> Task<Message> {
    let what = a.failed_words();
    Task::perform(crate::services::compositor::run(a), move |r| {
        crate::app::route::failed(what, r)
    })
}

/// A surface's message as the shell takes it: what it asks of the shell beyond itself is the
/// shell's message of the same name; the rest is the surface's own (`panels::update`).
fn from_surface(m: panels::Message) -> Message {
    use panels::Message as P;
    match m {
        P::Open(route, output, at) => Message::Open(route, output, at),
        P::Close => Message::Close,
        P::Run(c) => Message::Command(c),
        P::Dispatch(a) => Message::Dispatch(a),
        P::Change(c) => Message::Change(c),
        P::Batch(v) => Message::Batch(v.into_iter().map(Message::Panel).collect()),
        P::TrayMenu(item, output, at) => Message::TrayMenu(item, output, at),
        P::VolumeStep(step) => Message::VolumeStep(step),
        P::WorkspaceScroll(lines) => Message::WorkspaceScroll(lines),
        P::IslandHover(on) => Message::IslandHover(on),
        P::CardHover(on) => Message::CardHover(on),
        P::FocusAgent(id) => Message::FocusAgent(id),
        P::Break(snooze) => Message::Break(snooze),
        P::StopRecording => Message::StopRecording,
        P::CancelDictation => Message::CancelDictation,
        P::SleepTold => Message::SleepTold,
        P::DigestRead => Message::DigestRead,
        P::LuaClick(id) => Message::LuaClick(id),
        P::Clock(ask) => Message::Clock(ask),
        P::TellWhen(ask) => Message::TellWhen(ask),
        P::CopyColour(rgb, text) => Message::CopyColour(rgb, text),
        P::JoinCode(wifi) => Message::JoinCode(wifi),
        P::Ipc(line) => Message::Ipc(line),
        P::ExpandOsd => Message::ExpandOsd,
        P::Undo => Message::Undo,
        m @ (P::Calendar(_)
        | P::Power(_)
        | P::Capture(_)
        | P::Desk(_)
        | P::Media(_)
        | P::Notifications(_)
        | P::Tray(_)
        | P::Command(_)
        | P::Wallpaper(_)
        | P::Overview(_)
        | P::Share(_)
        | P::Markup(_)
        | P::Settings(_)
        | P::Files(_)
        | P::OpenWith(_)
        | P::Auth(_)
        | P::Approve(_)
        | P::Key(..)
        | P::Find(..)
        | P::Escape
        | P::Combo(..)
        | P::TrayActivate(_)) => Message::Panel(m),
    }
}
