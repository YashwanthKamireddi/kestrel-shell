//! The bars, one per output, each on a render thread with its view.

use super::*;

/// One bar surface on the core: its output, render thread and view state.
struct BarView {
    output: kestrel_runtime::OutputId,
    client: Client,
    _thread: RenderThread,
    size: (u32, u32),
    ui: kestrel_ui::Ui<crate::ui::core::Outbox>,
    /// Its own view state changed (hover, press, the keyboard's place): its view is committed
    /// again at the next sync, whatever the app's state did.
    marked: bool,
    /// The music visualiser's bars, moved by this bar's render thread.
    vis: super::vis::Visualiser,
}

/// The bars drawn on kestrel's own core (`shell::core_bar`), one per output: each takes over
/// its bar surface once configured, commits the bar's view when the app's state it shows
/// changed or its own view state did (differences only), and routes the surface's pointer and
/// keys. The bar acts the moment a button goes down, as iced's controls did (and menus do).
pub struct Bars {
    surfaces: HashMap<SurfaceId, BarView>,
    /// Views committed so far (what the measurements count).
    commits: u64,
    /// What its surfaces are, for the log ("bar"; "lock" for the lock screen's screens, which
    /// use this host for drawing only: their keys go to the lock's own handling).
    what: &'static str,
}

impl Bars {
    /// Every bar drawn again (the system's fonts are in: text that needed one gets it).
    pub fn redraw_all(&self) {
        for b in self.surfaces.values() {
            b.client.redraw_all();
        }
    }

    /// Whether the music plays, for the visualiser's bars on every bar's render thread
    /// (`render::Visualiser`): they dance with the sound, or settle flat.
    pub fn set_playing(&self, playing: bool) {
        for b in self.surfaces.values() {
            b.vis.set_playing(playing);
        }
    }
}

/// The layer of the visualiser's bar `i` (`modules::island::visualiser`: the element keyed
/// `vis`, its children) in a bar's view as last committed.
fn vis_layer(ui: &kestrel_ui::Ui<crate::ui::core::Outbox>, i: usize) -> Option<LayerId> {
    let id = ui.find(&format!("vis/#{i}"))?;
    ui.placed().iter().find(|p| p.id == id).map(|p| p.layer)
}

impl Default for Bars {
    fn default() -> Self {
        Bars::named("bar")
    }
}

/// A box as the shell's messages carry it.
fn rectangle(r: Rect) -> kestrel_runtime::Rectangle {
    kestrel_runtime::Rectangle::new(
        kestrel_runtime::Point::new(r.x, r.y),
        kestrel_runtime::Size::new(r.w, r.h),
    )
}

/// Runs a bar handler (with the box of the element it is on) and returns what it asks for.
fn run_at(
    h: Option<(kestrel_ui::Handler<crate::ui::core::Outbox>, Rect)>,
) -> Vec<crate::app::Message> {
    h.map_or_else(Vec::new, |(h, r)| {
        let mut out = crate::ui::core::Outbox {
            messages: Vec::new(),
            at: rectangle(r),
        };
        h(&mut out);
        out.messages
    })
}

impl Bars {
    /// A host for surfaces of one kind, `what` in the log.
    pub fn named(what: &'static str) -> Bars {
        Bars {
            surfaces: HashMap::new(),
            commits: 0,
            what,
        }
    }

    /// Whether a bar's own view state changed since its last commit (`BarView::marked`).
    pub fn marked(&self) -> bool {
        self.surfaces.values().any(|b| b.marked)
    }

    /// Views committed so far.
    pub fn commits(&self) -> u64 {
        self.commits
    }

    /// `sync_changed` with every bar's view committed.
    pub fn sync(
        &mut self,
        live: &[(SurfaceId, kestrel_runtime::OutputId)],
        view_of: impl FnMut(kestrel_runtime::OutputId, f32, f32) -> Option<crate::ui::core::View>,
    ) -> Vec<(kestrel_runtime::OutputId, f32)> {
        self.sync_changed(live, true, view_of)
    }

    /// Each output's bar surface (`live`: surface and output) is taken over once configured and
    /// gets its view (`view_of`: the output and the surface's size): every bar when `all` (the
    /// state they show changed), else only those marked by their own input, and any just taken
    /// over. A surface gone or resized lets its thread go (a resized one starts again). Returns
    /// the island's content width of each bar committed (what the banners grow out of).
    pub fn sync_changed(
        &mut self,
        live: &[(SurfaceId, kestrel_runtime::OutputId)],
        all: bool,
        mut view_of: impl FnMut(kestrel_runtime::OutputId, f32, f32) -> Option<crate::ui::core::View>,
    ) -> Vec<(kestrel_runtime::OutputId, f32)> {
        let what = self.what;
        self.surfaces.retain(|id, b| {
            live.iter().any(|(s, o)| s == id && *o == b.output)
                && kestrel_runtime::configured_size(*id).is_none_or(|s| s == b.size)
                && !revive(what, &b.client)
        });
        let mut islands = Vec::new();
        for &(id, output) in live {
            let bar = match self.surfaces.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    match BarView::start(id, output, self.what) {
                        Some(b) => e.insert(b),
                        // Not configured yet: tried again after the next update.
                        None => continue,
                    }
                }
            };
            if !all && !bar.marked {
                continue;
            }
            let (w, h) = (bar.size.0 as f32, bar.size.1 as f32);
            // Built and committed under a guard: a panic keeps what the bar showed.
            let Some(tx) = crate::guard::surface(format_args!("The {}", self.what), || {
                view_of(output, w, h).map(|view| bar.ui.commit(&view, w, h))
            })
            .flatten() else {
                continue;
            };
            bar.marked = false;
            self.commits += 1;
            let mut tx = tx;
            // The visualiser's bars (new ones, or none) get their drivers in the same frame.
            let ui = &bar.ui;
            bar.vis.attach(|i| vis_layer(ui, i), &mut tx);
            bar.client.commit(tx);
            let island = bar.ui.find(crate::shell::core_bar::ISLAND);
            if let Some(p) = bar.ui.placed().iter().find(|p| Some(p.id) == island) {
                islands.push((output, p.rect.w - 2.0 * crate::theme::tok::L));
            }
        }
        islands
    }

    /// The box of `module`'s first button on bar `id` as last committed, in the bar's (the
    /// screen's) coordinates: where a click on it would hang its panel from.
    pub fn button(&self, id: SurfaceId, module: &str) -> Option<kestrel_runtime::Rectangle> {
        let ui = &self.surfaces.get(&id)?.ui;
        let found = ui.find(&crate::modules::item_key(module, 0))?;
        let r = ui.placed().iter().find(|p| p.id == found)?.rect;
        Some(kestrel_runtime::Rectangle::new(
            kestrel_runtime::Point::new(r.x, r.y),
            kestrel_runtime::Size::new(r.w, r.h),
        ))
    }

    /// A bar on surface `id` with no screen behind it (tests: what syncs commit is counted).
    #[cfg(test)]
    pub(crate) fn headless(
        &mut self,
        id: SurfaceId,
        output: kestrel_runtime::OutputId,
        size: (u32, u32),
    ) {
        let (client, thread) = super::headless(size.0, size.1);
        let vis = super::vis::Visualiser::new(&client);
        self.surfaces.insert(
            id,
            BarView {
                output,
                client,
                _thread: thread,
                size,
                ui: kestrel_ui::Ui::new(),
                marked: true,
                vis,
            },
        );
    }

    /// What the pointer would land on at (`x`, `y`) on bar `id` (tests).
    #[cfg(test)]
    pub(crate) fn hit(&self, id: SurfaceId, x: f32, y: f32) -> Option<String> {
        let ui = &self.surfaces.get(&id)?.ui;
        ui.hit(x, y).map(|hit| ui.path(hit))
    }

    /// Commits surface `id` with a pixel of damage from its render thread, without drawing
    /// (`Client::toucher`): for a surface under it whose commits the compositor does not see
    /// (Hyprland repaints a lock screen only for the lock surface's own damage: `lock::live`).
    pub fn toucher(&self, id: SurfaceId) -> Option<impl Fn() + Send + Sync + 'static> {
        self.surfaces.get(&id).map(|b| b.client.toucher())
    }

    /// Whether surface `id` is a bar on the core.
    pub fn has(&self, id: SurfaceId) -> bool {
        self.surfaces.contains_key(&id)
    }

    /// The keyboard on bar `id` (`kestrel focus bar`): its first button lit (`Some(None)`), the
    /// next one that way (`Some(Some(forward))`), or none (`None`). Shown at the next sync.
    pub fn focus(&mut self, id: SurfaceId, step: Option<Option<bool>>) {
        if let Some(b) = self.surfaces.get_mut(&id) {
            b.marked = true;
            match step {
                Some(None) => {
                    b.ui.focus_first();
                }
                Some(Some(forward)) => {
                    b.ui.focus_step(forward);
                }
                None => b.ui.focus_clear(),
            }
        }
    }

    /// A pointer or key event on bar `id`: hover and press change its looks (the bar is
    /// marked, and committed again at the turn's sync: a pointer move that changed nothing it
    /// shows marks nothing); a press returns what its button asks for.
    pub fn input(
        &mut self,
        id: SurfaceId,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Vec<crate::app::Message> {
        use kestrel_runtime::Event as E;
        use kestrel_runtime::keyboard::key::Named as N;
        use kestrel_runtime::mouse::{Button, Event as M};
        let Some(b) = self.surfaces.get_mut(&id) else {
            return Vec::new();
        };
        // Anything but a move or a leave may change a look (a press, a key): marked. Those two
        // say whether they did (`Ui::pointer_move`, `Ui::pointer_leave`), as GPUI's hover
        // notifies its view only when the hover changed (`div.rs`, `hovered != was_hovered`).
        if !matches!(
            event,
            E::Mouse(M::CursorMoved { .. } | M::CursorEntered | M::CursorLeft)
        ) {
            b.marked = true;
        }
        let ui = &mut b.ui;
        let (x, y) = at.map_or((-1.0, -1.0), |p| (p.x, p.y));
        match event {
            E::Mouse(M::CursorMoved { .. } | M::CursorEntered) => {
                let mut out = crate::ui::core::Outbox::default();
                // What the pointer has left (`El::on_leave`), as panels do: the bar never ran
                // these, so a part told "the pointer is here" was never told it went.
                for h in ui.left(Some((x, y))) {
                    h(&mut out);
                }
                // What the pointer came into, parents too (`Ui::arrived`, `El::on_hover`).
                b.marked |= ui.pointer_move(x, y);
                for h in ui.arrived() {
                    h(&mut out);
                }
                if !out.messages.is_empty() {
                    return out.messages;
                }
            }
            E::Mouse(M::CursorLeft) => {
                b.marked |= ui.pointer_leave();
                let mut out = crate::ui::core::Outbox::default();
                for h in ui.left(None) {
                    h(&mut out);
                }
                return out.messages;
            }
            E::Mouse(M::ButtonPressed(button)) => {
                // A click while the keyboard is on the bar: the pointer took over, the keyboard
                // leaves, and the click still does what it does.
                let mut out = if ui.focused().is_some() {
                    vec![crate::app::Message::BarKey(None)]
                } else {
                    Vec::new()
                };
                match button {
                    Button::Left => {
                        ui.button_down(x, y);
                        out.extend(run_at(ui.held()));
                    }
                    Button::Right => ui.right_down(x, y),
                    Button::Middle => ui.middle_down(x, y),
                    _ => {}
                }
                return out;
            }
            E::Mouse(M::ButtonReleased(button)) => match button {
                // It acted on the press; letting go only ends it.
                Button::Left => {
                    let _ = ui.button_up(x, y);
                }
                Button::Right => return run_at(ui.right_up(x, y)),
                Button::Middle => return run_at(ui.middle_up(x, y)),
                _ => {}
            },
            E::Mouse(M::WheelScrolled { delta }) => {
                let wheel = match delta {
                    kestrel_runtime::mouse::ScrollDelta::Lines { y, .. } => {
                        kestrel_ui::Wheel::Lines(*y)
                    }
                    kestrel_runtime::mouse::ScrollDelta::Pixels { y, .. } => {
                        kestrel_ui::Wheel::Pixels(*y)
                    }
                };
                if let Some((h, r)) = ui.scroll(x, y) {
                    let mut out = crate::ui::core::Outbox {
                        messages: Vec::new(),
                        at: rectangle(r),
                    };
                    h(&mut out, wheel);
                    return out.messages;
                }
            }
            // The bar from the keyboard (app/bar_keys.rs): the keys that move along it and Esc
            // go to the app; Enter and Space press the lit button here.
            E::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
                key: kestrel_runtime::keyboard::Key::Named(k),
                modifiers,
                ..
            }) => {
                use crate::panels::Key;
                let key = match k {
                    N::Escape => None,
                    N::Tab if modifiers.shift() => Some(Key::BackTab),
                    N::Tab => Some(Key::Tab),
                    N::ArrowLeft => Some(Key::Left),
                    N::ArrowRight => Some(Key::Right),
                    N::ArrowUp => Some(Key::Up),
                    N::ArrowDown => Some(Key::Down),
                    N::Enter | N::Space => return run_at(ui.activate()),
                    // Its right click (a tray app's menu, Do not disturb on the bell).
                    N::ContextMenu => return run_at(ui.context()),
                    N::F10 if modifiers.shift() => return run_at(ui.context()),
                    _ => return Vec::new(),
                };
                return vec![crate::app::Message::BarKey(key)];
            }
            _ => {}
        }
        Vec::new()
    }
}

impl BarView {
    fn start(id: SurfaceId, output: kestrel_runtime::OutputId, what: &str) -> Option<BarView> {
        fonts();
        let h = kestrel_runtime::hand_over(id)?;
        let (w, ht) = h.size;
        let target = Target::new(&h.conn, h.surface, w, ht)
            .map(|t| t.leased(h.lease))
            .inspect_err(|e| log::warn!("core {what}: surface not taken over: {e}"))
            .ok()?
            .with_blur();
        let (clock, sink) = target.split();
        let (client, thread) = kestrel_scene::spawn(w, ht, clock, sink)
            .inspect_err(|e| log::warn!("core {what}: render thread not started: {e}"))
            .ok()?;
        // Its keyboard or input region changed here reaches the screen with a commit from its
        // thread at once (`kestrel_runtime::set_committer`).
        kestrel_runtime::set_committer(id, client.committer());
        log::info!("core {what}: {w}x{ht} on the render thread");
        let vis = super::vis::Visualiser::new(&client);
        Some(BarView {
            output,
            client,
            _thread: thread,
            size: h.size,
            ui: kestrel_ui::Ui::new(),
            // Committed at the first sync that finds it.
            marked: true,
            vis,
        })
    }
}
