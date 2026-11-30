//! Ordinary windows drawn on the core (Settings).

use super::*;

/// An ordinary window drawn on the core (Settings): its render thread, size and view state.
struct WindowView {
    client: Client,
    _thread: RenderThread,
    size: (u32, u32),
    ui: kestrel_ui::Ui<crate::ui::core::Outbox>,
    /// Its own view state changed (see `Bars`): committed again at the next sync.
    marked: bool,
}

/// Ordinary windows drawn by kestrel's own core (Settings): each takes over its window once
/// configured, follows the compositor's resizes in place (`Client::resize`: a tiled window
/// resizes often, and a new thread each time would flash), commits its view when the state it
/// shows or its own view state changed, and routes its pointer and keys (`ui_input`). Also
/// counts the views it committed.
#[derive(Default)]
pub struct Windows(HashMap<SurfaceId, WindowView>, u64);

impl Windows {
    /// Every window drawn again (see `Bars::redraw_all`).
    pub fn redraw_all(&self) {
        for w in self.0.values() {
            w.client.redraw_all();
        }
    }

    /// Whether a window's own view state changed since its last commit.
    pub fn marked(&self) -> bool {
        self.0.values().any(|w| w.marked)
    }

    /// Views committed so far.
    pub fn commits(&self) -> u64 {
        self.1
    }

    /// The windows that exist now (`live`), each with its view at its current size
    /// (`view_of`): all of them when `all` (the state they show changed), else those marked by
    /// their own input, resized, or just taken over.
    pub fn sync_changed(
        &mut self,
        live: &[SurfaceId],
        all: bool,
        mut view_of: impl FnMut(SurfaceId, f32, f32) -> crate::ui::core::View,
    ) {
        // A window whose render thread ended on its own is taken over again below.
        self.0.retain(|_, w| !revive("Settings", &w.client));
        let gone: Vec<SurfaceId> = self
            .0
            .keys()
            .filter(|id| !live.contains(id))
            .copied()
            .collect();
        for id in gone {
            if let Some(w) = self.0.remove(&id) {
                w._thread.release(trim);
            }
        }
        for &id in live {
            let win = match self.0.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => match WindowView::start(id) {
                    Some(w) => e.insert(w),
                    None => continue,
                },
            };
            if let Some(size) = kestrel_runtime::configured_size(id)
                && size != win.size
                && size.0 > 0
                && size.1 > 0
            {
                win.client.resize(size.0, size.1);
                win.size = size;
                win.marked = true;
            }
            if !all && !win.marked {
                continue;
            }
            win.marked = false;
            self.1 += 1;
            let (w, h) = (win.size.0 as f32, win.size.1 as f32);
            // Built and committed under a guard: a panic keeps what the window showed.
            let Some(tx) = crate::guard::surface("Settings", || {
                let view = view_of(id, w, h);
                let first = win.ui.placed().is_empty();
                let mut tx = win.ui.commit(&view, w, h);
                // Its first frame: the keyboard in its first field (Settings' search), in the
                // same transaction (see `Panels::sync`).
                if first && win.ui.focus_field() {
                    for op in win.ui.commit(&view, w, h).into_ops() {
                        tx.push(op);
                    }
                }
                tx
            }) else {
                continue;
            };
            win.client.commit(tx);
        }
    }

    /// The page area of the windows in `live` (their right part: Settings' page beside its
    /// sidebar) scrolled to its end, shown at the next commit. False while none is drawn yet.
    pub fn scroll_end(&mut self, live: &[SurfaceId]) -> bool {
        let mut done = false;
        for id in live {
            if let Some(w) = self.0.get_mut(id).filter(|w| !w.ui.placed().is_empty()) {
                let (x, y) = (w.size.0 as f32 - 20.0, w.size.1 as f32 / 2.0);
                w.ui.scroll_view(x, y, f32::MAX / 4.0, true);
                w.marked = true;
                done = true;
            }
        }
        done
    }

    /// A window on surface `id` with no screen behind it (tests).
    #[cfg(test)]
    pub(crate) fn headless(&mut self, id: SurfaceId, size: (u32, u32)) {
        let (client, thread) = super::headless(size.0, size.1);
        self.0.insert(
            id,
            WindowView {
                client,
                _thread: thread,
                size,
                ui: kestrel_ui::Ui::new(),
                marked: true,
            },
        );
    }

    /// Whether surface `id` is a window on the core.
    pub fn has(&self, id: SurfaceId) -> bool {
        self.0.contains_key(&id)
    }

    /// A pointer or key event on window `id`.
    pub fn input(
        &mut self,
        id: SurfaceId,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Vec<crate::app::Message> {
        let Some(w) = self.0.get_mut(&id) else {
            return Vec::new();
        };
        match event {
            // Closed by the compositor (Super+Q, a title bar's button).
            kestrel_runtime::Event::Window(kestrel_runtime::window::Event::CloseRequested) => {
                return vec![crate::app::Message::WindowClosed(id)];
            }
            // Escape belongs to the window's own keys (a panel's closes it; a window stays).
            kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
                key:
                    kestrel_runtime::keyboard::Key::Named(kestrel_runtime::keyboard::key::Named::Escape),
                ..
            }) => return Vec::new(),
            _ => {}
        }
        let (x, y) = at.map_or((-1.0, -1.0), |p| (p.x, p.y));
        let (out, changed) = ui_input(&mut w.ui, id, event, x, y, false);
        w.marked |= changed;
        out
    }
}

impl WindowView {
    fn start(id: SurfaceId) -> Option<WindowView> {
        fonts();
        let h = kestrel_runtime::hand_over(id)?;
        let (w, ht) = h.size;
        let target = Target::new(&h.conn, h.surface, w, ht)
            .map(|t| t.leased(h.lease))
            .inspect_err(|e| log::warn!("core window: not taken over: {e}"))
            .ok()?
            .with_blur();
        let (clock, sink) = target.split();
        let (client, thread) = kestrel_scene::spawn(w, ht, clock, sink)
            .inspect_err(|e| log::warn!("core window: render thread not started: {e}"))
            .ok()?;
        kestrel_runtime::set_committer(id, client.committer());
        log::info!("core window: {w}x{ht} on the render thread");
        Some(WindowView {
            client,
            _thread: thread,
            size: h.size,
            ui: kestrel_ui::Ui::new(),
            marked: true,
        })
    }
}
