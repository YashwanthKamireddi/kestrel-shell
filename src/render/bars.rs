//! The bars, one per output, each on a render thread with its view.

use super::*;
use crate::panels::PanelSpec;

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
    /// A click on it this turn: measured to the screen with its next commit (`latency`), or
    /// let go at the end of the sync.
    click: Option<kestrel_scene::Mark>,
    /// The panel hung from it that it shows (`Chrome::panel`): its input goes as a panel's
    /// does (`input::ui_input`), the keyboard kept on its sheet.
    hosting: Option<crate::panels::PanelKind>,
    /// Its height is the one given with its place (`Chrome::height`), not the compositor's.
    placed: bool,
    /// Something hangs from the island on it (`Chrome::sheets`): off the strip, input goes as
    /// a panel's does (a banner swiped away, its buttons acting when let go).
    sheets: bool,
}

/// What a bar surface holds besides the bar (docs/design/CHROME-2026-12-16.md): its height (the
/// bar's strip, or the screen's while a panel hangs from it) and the panel hung from it with
/// its sheet's box (where the keyboard stays), in the surface's coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Chrome {
    pub height: u32,
    pub panel: Option<(crate::panels::PanelKind, Rect)>,
    /// What hangs from the island there (a banner, the island's card): their boxes.
    pub sheets: Vec<Rect>,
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
    /// Surfaces whose start failed (tried again within `may_restart`'s limit).
    starts: Starts,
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
        super::asked(out)
    })
}

impl Bars {
    /// A host for surfaces of one kind, `what` in the log.
    pub fn named(what: &'static str) -> Bars {
        Bars {
            surfaces: HashMap::new(),
            commits: 0,
            what,
            starts: Starts::default(),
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

    /// `sync_changed` with every bar's view committed, each its strip alone (the lock's
    /// screens, the tests).
    pub fn sync(
        &mut self,
        live: &[(SurfaceId, kestrel_runtime::OutputId)],
        view_of: impl FnMut(kestrel_runtime::OutputId, f32, f32) -> Option<crate::ui::core::View>,
    ) -> Vec<(kestrel_runtime::OutputId, f32)> {
        self.sync_changed(live, true, |_| None, view_of)
    }

    /// Each output's bar surface (`live`: surface and output) is taken over once configured and
    /// gets its view (`view_of`: the output and the surface's size): every bar when `all` (the
    /// state they show changed), else only those marked by their own input, and any just taken
    /// over. A surface gone lets its thread go, ending on its own (not waited for here); a
    /// resized one keeps its thread, drawing at the new size from its next frame
    /// (`Client::resize`, as panels and Settings' windows do): ending it and starting another
    /// joined the old thread on the UI thread while it let go of its GPU context (a
    /// `Configured` held the UI thread 210 ms in the bars, the 2026-11-30 audit). Returns the
    /// island's content width of each bar committed (what the banners hang from).
    /// `chrome_of` says what each output's surface holds (none: the bar's strip as configured):
    /// a new height goes with the picture drawn for it (`kestrel_scene::Place`), so the surface
    /// never shows a frame stretched or empty when a panel opens or closes.
    pub fn sync_changed(
        &mut self,
        live: &[(SurfaceId, kestrel_runtime::OutputId)],
        all: bool,
        chrome_of: impl Fn(kestrel_runtime::OutputId) -> Option<Chrome>,
        mut view_of: impl FnMut(kestrel_runtime::OutputId, f32, f32) -> Option<crate::ui::core::View>,
    ) -> Vec<(kestrel_runtime::OutputId, f32)> {
        let what = self.what;
        // One whose render thread ended on its own is taken over again below (already ended:
        // dropping it waits for nothing).
        self.surfaces.retain(|_, b| !revive(what, &b.client));
        let gone: Vec<SurfaceId> = self
            .surfaces
            .iter()
            .filter(|(id, b)| !live.iter().any(|(s, o)| s == *id && *o == b.output))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(b) = self.surfaces.remove(&id) {
                // A surface still there (moved to another output) is taken over again below,
                // which must wait for this thread to let go of it; one destroyed is not.
                if live.iter().any(|(s, _)| *s == id) {
                    drop(b);
                } else {
                    b._thread.release(|| {});
                }
            }
        }
        for (id, b) in &mut self.surfaces {
            if let Some(size) = kestrel_runtime::configured_size(*id)
                && size.0 > 0
                && size.1 > 0
            {
                // A surface placed by its view keeps the height it was given (a configure only
                // echoes it, one for an older place still on its way); its width is the
                // screen's, followed.
                let size = if b.placed { (size.0, b.size.1) } else { size };
                if size != b.size {
                    b.client.resize(size.0, size.1);
                    b.size = size;
                    b.marked = true;
                }
            }
        }
        self.starts.keep(|id| live.iter().any(|(s, _)| *s == id));
        let mut islands = Vec::new();
        for &(id, output) in live {
            let bar = match self.surfaces.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    // Not configured yet: tried again after the next update; a failure is said
                    // once and tried again within the restart limit.
                    match self
                        .starts
                        .start(what, id, || BarView::start(id, output, what))
                    {
                        Some(b) => e.insert(b),
                        None => continue,
                    }
                }
            };
            // What it holds now: a new height goes with this commit's picture.
            let chrome = chrome_of(output);
            let mut place = None;
            let mut opened = false;
            if let Some(c) = &chrome {
                if bar.sheets != !c.sheets.is_empty() {
                    bar.sheets = !c.sheets.is_empty();
                    bar.marked = true;
                }
                let size = (bar.size.0, c.height.max(1));
                if size != bar.size {
                    place = Some(kestrel_scene::Place {
                        size,
                        margin: (0, 0, 0, 0),
                    });
                    bar.size = size;
                    bar.placed = true;
                    bar.marked = true;
                }
                let hosting = c.panel.map(|p| p.0);
                if hosting != bar.hosting {
                    opened = hosting.is_some();
                    bar.hosting = hosting;
                    bar.marked = true;
                }
                bar.marked |= bar.ui.scope_focus(c.panel.map(|p| p.1));
            }
            if !all && !bar.marked {
                continue;
            }
            let (w, h) = (bar.size.0 as f32, bar.size.1 as f32);
            // A panel hung from it as it opens: the keyboard on its first field or button,
            // where the panel asks (`registry::Keyboard`), in the commit that shows it.
            let opening = chrome
                .as_ref()
                .and_then(|c| c.panel)
                .filter(|(k, _)| opened && k.spec().keyboard.starts_focused);
            // Built and committed under a guard: a panic keeps what the bar showed.
            let Some(tx) = crate::guard::surface(format_args!("The {}", self.what), || {
                view_of(output, w, h).map(|view| {
                    let mut tx = bar.ui.commit(&view, w, h);
                    if opening.is_some() && (bar.ui.focus_field() || bar.ui.focus_first()) {
                        for op in bar.ui.commit(&view, w, h).into_ops() {
                            tx.push(op);
                        }
                    }
                    tx
                })
            })
            .flatten() else {
                continue;
            };
            let mut tx = tx;
            if let Some(p) = place {
                tx.place(p);
            }
            bar.marked = false;
            self.commits += 1;
            // The visualiser's bars (new ones, or none) get their drivers in the same frame.
            let ui = &bar.ui;
            bar.vis.attach(|i| vis_layer(ui, i), &mut tx);
            // The click's mark goes with a commit that changes something; an empty one (a
            // press with no look of its own) leaves it for the next.
            let click = if tx.is_empty() {
                None
            } else {
                bar.click.take()
            };
            bar.client.commit_marked(tx, click);
            let island = bar.ui.find(crate::shell::core_bar::ISLAND);
            if let Some(p) = bar.ui.placed().iter().find(|p| Some(p.id) == island) {
                islands.push((output, p.rect.w - 2.0 * crate::theme::tok::L));
            }
        }
        // A click's change often comes a turn later (a workspace switched by Hyprland's own
        // event): it waits for the bar's next commit, but not for long (`latency::MARK_WITHIN`).
        for b in self.surfaces.values_mut() {
            if b.click
                .is_some_and(|m| m.update.elapsed() > crate::latency::MARK_WITHIN)
            {
                b.click = None;
            }
        }
        islands
    }

    /// The box of the bar item keyed `key` on bar `id` as last committed (a module's button,
    /// `modules::item_key`, or a part of one: `modules::anchors`), in the bar's (the screen's)
    /// coordinates: where a click on it would hang its panel from.
    pub fn button(&self, id: SurfaceId, key: &str) -> Option<kestrel_runtime::Rectangle> {
        let ui = &self.surfaces.get(&id)?.ui;
        let found = ui.find(key)?;
        let r = ui.placed().iter().find(|p| p.id == found)?.rect;
        Some(kestrel_runtime::Rectangle::new(
            kestrel_runtime::Point::new(r.x, r.y),
            kestrel_runtime::Size::new(r.w, r.h),
        ))
    }

    /// The bubble (a floating style's pill) holding the button at `button` on bar `id` as last
    /// committed, in the bar's (the screen's) coordinates: what a surface opened from that
    /// button lines up with (`App::item_of`). None in the full style (no bubbles) or off every
    /// pill. Never the island: each of its parts (the time, the music, the bell, the weather)
    /// opens its own home and is itself the item that home hangs under; taken as the whole
    /// island, Weather hung under the island's middle, not under the weather (a report
    /// 2026-12-15).
    pub fn bubble(
        &self,
        id: SurfaceId,
        button: kestrel_runtime::Rectangle,
    ) -> Option<kestrel_runtime::Rectangle> {
        let ui = &self.surfaces.get(&id)?.ui;
        let (x, y) = (button.center_x(), button.center_y());
        ui.placed()
            .iter()
            .filter(|p| ui.key_of(p.id).is_some_and(|k| k.starts_with("pill-")))
            .map(|p| p.rect)
            .filter(|r| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
            .min_by(|a, b| a.w.total_cmp(&b.w))
            .map(rectangle)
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
                click: None,
                hosting: None,
                placed: false,
                sheets: false,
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

    /// Text pasted into the field with the keyboard on bar surface `id` (a panel hung from the
    /// bar has it): what its handler asks for.
    pub fn type_into(&mut self, id: SurfaceId, text: &str) -> Vec<crate::app::Message> {
        let Some(b) = self.surfaces.get_mut(&id).filter(|b| b.hosting.is_some()) else {
            return Vec::new();
        };
        b.marked = true;
        super::input::typed(&mut b.ui, text)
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
        // A panel hung from it: on the panel, input goes as a panel's does (fields, drags, a
        // button acting when let go, the panel's keys); on the bar's strip the bar's buttons act
        // as they always do, on the press (a press that opened a panel and its release taken
        // the panel's way pressed the same button again and closed it).
        let on_strip =
            at.is_some_and(|p| p.y < crate::theme::tok::BAR) && matches!(event, E::Mouse(_));
        if !on_strip && (b.hosting.is_some() || b.sheets) {
            let (x, y) = at.map_or((-1.0, -1.0), |p| (p.x, p.y));
            let owns_keys = b.hosting.is_some_and(|k| k.spec().keyboard.owns_keys);
            let (out, changed) = super::input::ui_input(&mut b.ui, id, event, x, y, owns_keys);
            b.marked |= changed;
            return out;
        }
        // Anything but a move or a leave may change a look (a press, a key): marked. Those two
        // say whether they did (`Ui::pointer_move`, `Ui::pointer_leave`), as GPUI's hover
        // notifies its view only when the hover changed (`div.rs`, `hovered != was_hovered`).
        if !matches!(
            event,
            E::Mouse(M::CursorMoved { .. } | M::CursorEntered | M::CursorLeft)
        ) {
            b.marked = true;
        }
        // A click on the shell's bar is measured to the screen (`latency`).
        if matches!(event, E::Mouse(M::ButtonPressed(_))) && self.what == "bar" {
            let now = std::time::Instant::now();
            b.click = Some(kestrel_scene::Mark {
                what: crate::latency::BAR_CLICK,
                tag: 0,
                input: kestrel_runtime::last_press().unwrap_or(now),
                update: now,
            });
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
                    return super::asked(out);
                }
            }
            E::Mouse(M::CursorLeft) => {
                b.marked |= ui.pointer_leave();
                let mut out = crate::ui::core::Outbox::default();
                for h in ui.left(None) {
                    h(&mut out);
                }
                return super::asked(out);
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
                    return super::asked(out);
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
    fn start(
        id: SurfaceId,
        output: kestrel_runtime::OutputId,
        what: &str,
    ) -> Result<BarView, NotStarted> {
        let (client, thread, size) = take_over(what, id)?;
        log::info!("core {what}: {}x{} on the render thread", size.0, size.1);
        // The shell's bar: its first frame says when this output first lit (READY=1 once
        // every output's has: `latency`). The lock screen's surfaces are not measured.
        if what == "bar" {
            let now = std::time::Instant::now();
            client.mark(kestrel_scene::Mark {
                what: crate::latency::BAR_FIRST,
                tag: crate::latency::tag(output),
                input: now,
                update: now,
            });
        }
        let vis = super::vis::Visualiser::new(&client);
        Ok(BarView {
            output,
            client,
            _thread: thread,
            size,
            ui: kestrel_ui::Ui::new(),
            // Committed at the first sync that finds it.
            marked: true,
            vis,
            click: None,
            hosting: None,
            placed: false,
            sheets: false,
        })
    }
}
