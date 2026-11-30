//! The panels', banner's and pop-up's cards, each on a render thread with its view.

use super::*;

/// Where an open panel's card goes, on its surface (`App::panel_morph`): the button it grows
/// out of and shrinks back into, the panel's own box, their corners, its fill and whether the
/// compositor blurs behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Morph {
    pub from: Rect,
    pub from_radius: f32,
    pub to: Rect,
    pub radius: f32,
    pub fill: [f32; 4],
    pub blur: bool,
    /// Closed: shrinking back into the button (the surface goes once it is there).
    pub closing: bool,
}

/// What a card surface on the core shows: a panel, or the notification banner (which grows out
/// of the island as a panel grows out of its button).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Panel(crate::panels::PanelKind),
    Banner,
    /// The drop-down pop-up (volume, brightness, a device), where the island does not host it.
    Osd,
    /// The shortcuts on screen (`shell::keys`).
    Keys,
}

/// What it is, for the log and the notification a failure gives.
impl std::fmt::Display for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Shown::Panel(k) => write!(f, "The {k:?} panel"),
            Shown::Banner => f.write_str("A notification banner"),
            Shown::Osd => f.write_str("The pop-up"),
            Shown::Keys => f.write_str("The shortcuts on screen"),
        }
    }
}

impl Shown {
    /// The keyboard on its first field or button as it appears (`panels::core_starts_focused`).
    fn starts_focused(self) -> bool {
        matches!(self, Shown::Panel(k) if crate::panels::core_starts_focused(k))
    }

    /// It handles its keys itself (`panels::core_owns_keys`).
    fn owns_keys(self) -> bool {
        matches!(self, Shown::Panel(k) if crate::panels::core_owns_keys(k))
    }
}

/// One card surface on the render thread: its card and its content, a view on kestrel's own
/// core.
struct PanelView {
    client: Client,
    _thread: RenderThread,
    size: (u32, u32),
    card: LayerId,
    content: LayerId,
    /// What it shows and its view's state (mounted under `content`).
    core: (Shown, kestrel_ui::Ui<crate::ui::core::Outbox>),
    shown: Morph,
    /// Its card and content made, not yet committed: they go to the render thread with its
    /// first content, in one transaction (`Panels::sync`).
    setup: Option<Transaction>,
    /// How far a swipe has moved the card sideways (a banner moves whole: `follow`).
    offset: f32,
    /// Swiped away: it is off the screen, and goes at once when it closes.
    flung: bool,
    /// Its own view state changed (see `Bars`): committed again at the next sync.
    marked: bool,
    /// Where the pointer rests on it, in the view's coordinates (none while it is elsewhere):
    /// what it is over is checked again after each commit (a list scrolled under it).
    pointer: Option<(f32, f32)>,
}

/// The panels' surfaces drawn by the render thread (docs/design/FUNCTIONS.md, "Panels"): each
/// card grows out of the button it was opened from, its corners, size and place on one spring,
/// and the content grows with it, scaled to the card's width: one object, not a box
/// uncovering a picture; closing plays it back into the button. The content is its view on
/// kestrel's own core, whose parts can move on their own (rows arriving one after another).
/// Nothing is animated on the UI thread.
#[derive(Default)]
pub struct Panels(
    HashMap<SurfaceId, PanelView>,
    /// Where the pointer is on a surface whose view has not started yet (the compositor tells
    /// as soon as the surface maps under it, before its renderer takes it over): heard by the
    /// view once it starts, or a card that grew under a resting pointer never knew it was
    /// there (the island's card closed under the pointer).
    HashMap<SurfaceId, (f32, f32)>,
    /// Views committed so far (what the measurements count).
    u64,
);

/// A core panel's content inside the card: at the panel's own size, where it rests on screen
/// (its place in the card is the panel's place less the card's, linear in `card`, so on the
/// card's spring it stays still on screen). The card grows around it and its clip reveals it;
/// nothing inside ever moves or scales (scaled with the card, the text drifted against the
/// card's edges for a dozen frames while the spring settled: a recording, 2026-11-22).
fn core_frame(card: Rect, to: Rect) -> Rect {
    Rect::new(to.x - card.x, to.y - card.y, to.w, to.h)
}

/// The card's clip, in its own coordinates: all of it.
fn card_clip(card: Rect) -> Rect {
    Rect::new(0.0, 0.0, card.w, card.h)
}

impl Panels {
    /// Whether surface `id` has its view started (its first content committed to its render
    /// thread).
    pub fn shows(&self, id: SurfaceId) -> bool {
        self.0.contains_key(&id)
    }

    /// Every card drawn again (see `Bars::redraw_all`).
    pub fn redraw_all(&self) {
        for v in self.0.values() {
            v.client.redraw_all();
        }
    }

    /// Whether a card's own view state changed since its last commit.
    pub fn marked(&self) -> bool {
        self.0.values().any(|v| v.marked)
    }

    /// Views committed so far.
    pub fn commits(&self) -> u64 {
        self.2
    }

    /// `sync_changed` with every card's view committed.
    pub fn sync(
        &mut self,
        live: &[(SurfaceId, Morph, Option<Shown>)],
        view_of: impl FnMut(Shown) -> crate::ui::core::View,
    ) -> Vec<crate::app::Message> {
        self.sync_changed(live, true, view_of)
    }

    /// Each card surface that should be drawn here, with where its card goes and what it shows
    /// (none: closing, kept only if already drawn). A surface not listed lets its thread go; a
    /// new one is taken over once configured. A core panel's view is committed (differences
    /// only): every card's when `all` (the state they show changed), else only those marked by
    /// their own input and those just taken over; never while it closes (it keeps what it
    /// showed). Every card follows its morph whatever `all` says.
    pub fn sync_changed(
        &mut self,
        live: &[(SurfaceId, Morph, Option<Shown>)],
        all: bool,
        mut view_of: impl FnMut(Shown) -> crate::ui::core::View,
    ) -> Vec<crate::app::Message> {
        let mut out = crate::ui::core::Outbox::default();
        // Surfaces gone let their threads go, ending on their own (not waited for here). A
        // resized one keeps its thread, drawing at the new size from its next frame
        // (`Client::resize`, as Settings' windows do): ending it and starting another waited
        // for the old one to let go of its GPU context, up to 160 ms on the UI thread when a
        // banner changed height (an updated notification, 2026-11-26).
        // A card whose render thread ended on its own is taken over again below (one closing
        // just goes).
        self.0
            .retain(|_, v| !revive("A panel or banner", &v.client));
        let gone: Vec<SurfaceId> = self
            .0
            .keys()
            .filter(|id| !live.iter().any(|(s, ..)| s == *id))
            .copied()
            .collect();
        for id in gone {
            if let Some(v) = self.0.remove(&id) {
                v._thread.release(trim);
            }
        }
        for (id, v) in &mut self.0 {
            if let Some(size) = kestrel_runtime::configured_size(*id)
                && size != v.size
                && size.0 > 0
                && size.1 > 0
            {
                v.client.resize(size.0, size.1);
                v.size = size;
            }
        }
        for &(id, m, core) in live {
            // A panel is whole on its first frame and gone on the click, in place, as macOS's
            // menus and Control Centre and Spotlight are (the owner's call 2026-11-27: unrolling from
            // under the bar read as slow and sloppy, as growing out of its button did on
            // 2026-11-22). Banners and the pop-up still grow out of the island.
            let panel = |k: Option<Shown>| match k {
                Some(Shown::Panel(k)) => Some(k),
                _ => None,
            };
            let kind = panel(core).or_else(|| self.0.get(&id).and_then(|v| panel(Some(v.core.0))));
            let m = if kind.is_some() {
                Morph {
                    from: m.to,
                    from_radius: m.radius,
                    ..m
                }
            } else {
                m
            };
            let (v, fresh) = match self.0.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    let v = e.into_mut();
                    v.retarget(m);
                    (v, false)
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(v) = core.and_then(|k| PanelView::start(id, m, k)) else {
                        continue;
                    };
                    (e.insert(v), true)
                }
            };
            if m.closing || !(all || fresh || v.marked) {
                continue;
            }
            v.marked = false;
            self.2 += 1;
            {
                let (kind, ui) = &mut v.core;
                let shown = *kind;
                // Built and committed under a guard: a panic keeps what the card showed (a
                // new card shows empty, so it can still be closed as any panel is).
                let content = crate::guard::surface(shown, || {
                    // The caller's view of it (the shell's panels, or the prompt process's).
                    let view = view_of(shown);
                    let first = ui.placed().is_empty();
                    let mut tx = ui.commit(&view, m.to.w, m.to.h);
                    // Its first frame: the keyboard on its first field or button, where the
                    // panel asks. The buttons are known once laid out, so the look is a second
                    // commit, added to the first's transaction: committed apart, the render
                    // thread could draw the first without it (it reached the thread while the
                    // first frame was being drawn: every launcher opening showed its rows
                    // changing on a second frame, 3 ms after the first).
                    if first && shown.starts_focused() && (ui.focus_field() || ui.focus_first()) {
                        for op in ui.commit(&view, m.to.w, m.to.h).into_ops() {
                            tx.push(op);
                        }
                    }
                    // The view kept for this sync's later commits (its look under a pointer).
                    (tx, view)
                })
                .or_else(|| {
                    fresh.then(|| {
                        let empty = kestrel_ui::el();
                        (ui.commit(&empty, m.to.w, m.to.h), empty)
                    })
                });
                let Some((content, view)) = content else {
                    continue;
                };
                // A new card's setup first: committed on its own, the render thread drew and
                // showed it as the surface's first buffer, empty (the card hidden until its
                // content comes), and the content one frame later (every panel, 2026-11-23).
                let mut tx = v.setup.take().unwrap_or_default();
                for op in content.into_ops() {
                    tx.push(op);
                }
                // A new card shows with its first content, in one transaction.
                if fresh {
                    v.retarget_into(m, &mut tx);
                }
                if v.core.0 == Shown::Banner {
                    let swipe = v.core.1.swipe_offset();
                    v.follow(m, swipe, &mut tx);
                }
                v.client.commit(tx);
                // Started under the pointer: it hears the pointer arrive now (`Panels::1`).
                if fresh && let Some((px, py)) = self.1.remove(&id) {
                    let (kind, ui) = &mut v.core;
                    let owns_keys = kind.owns_keys();
                    let arrived =
                        kestrel_runtime::Event::Mouse(kestrel_runtime::mouse::Event::CursorMoved {
                            position: kestrel_runtime::Point { x: px, y: py },
                        });
                    let (asked, changed) = super::input::ui_input(
                        ui,
                        id,
                        &arrived,
                        px - m.to.x,
                        py - m.to.y,
                        owns_keys,
                    );
                    out.messages.extend(asked);
                    v.pointer = Some((px - m.to.x, py - m.to.y));
                    // Its look under the pointer, on the next frame (kept for a later sync,
                    // it waited for whatever came next).
                    if changed
                        && let Some(tx) =
                            crate::guard::surface(shown, || ui.commit(&view, m.to.w, m.to.h))
                    {
                        v.client.commit(tx);
                    }
                }
                // The view moved under a resting pointer: what is under it now is marked (its
                // handler told, as iced's `on_enter` did) and its look shown at once. Left for
                // a later sync, it waited for one: a pointer move that changes nothing makes
                // none.
                if let Some((x, y)) = v.pointer {
                    let (_, ui) = &mut v.core;
                    if ui.pointer_move(x, y) {
                        if let Some(h) = ui.hover_handler() {
                            h(&mut out);
                        }
                        if let Some(tx) =
                            crate::guard::surface(shown, || ui.commit(&view, m.to.w, m.to.h))
                        {
                            v.client.commit(tx);
                        }
                    }
                }
            }
        }
        // Surfaces gone before their view started: what was known of the pointer goes too.
        self.1.retain(|id, _| live.iter().any(|(s, ..)| s == id));
        out.messages
    }

    /// A pointer or key event on a core panel's surface: hover and press
    /// change its looks (shown at the next sync), a click returns what its handler asks for.
    pub fn input(
        &mut self,
        id: SurfaceId,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Vec<crate::app::Message> {
        let Some(v) = self.0.get_mut(&id) else {
            use kestrel_runtime::mouse::Event as M;
            match (event, at) {
                (
                    kestrel_runtime::Event::Mouse(M::CursorMoved { .. } | M::CursorEntered),
                    Some(p),
                ) => {
                    self.1.insert(id, (p.x, p.y));
                }
                (kestrel_runtime::Event::Mouse(M::CursorLeft), _) => {
                    self.1.remove(&id);
                }
                _ => {}
            }
            return Vec::new();
        };
        let to = v.shown.to;
        if v.shown.closing {
            return Vec::new();
        }
        let (kind, ui) = &mut v.core;
        let owns_keys = kind.owns_keys();
        // Surface coordinates; the view's are the panel's own (where it rests).
        let (x, y) = at.map_or((-1.0, -1.0), |p| (p.x - to.x, p.y - to.y));
        let (out, changed) = ui_input(ui, id, event, x, y, owns_keys);
        v.marked |= changed;
        {
            use kestrel_runtime::mouse::Event as M;
            match event {
                kestrel_runtime::Event::Mouse(M::CursorMoved { .. } | M::CursorEntered) => {
                    v.pointer = at.map(|_| (x, y));
                }
                kestrel_runtime::Event::Mouse(M::CursorLeft) => v.pointer = None,
                _ => {}
            }
        }
        out
    }
}

impl PanelView {
    fn start(id: SurfaceId, m: Morph, shown: Shown) -> Option<PanelView> {
        fonts();
        if kestrel_scene::tracing() {
            log::info!("{:.1} panel surface configured", kestrel_scene::trace_ms());
        }
        let h = kestrel_runtime::hand_over(id)?;
        let (w, ht) = h.size;
        let target = Target::new(&h.conn, h.surface, w, ht)
            .map(|t| t.leased(h.lease))
            .inspect_err(|e| log::warn!("panel: surface not taken over: {e}"))
            .ok()?
            .with_blur();
        let (clock, sink) = target.split();
        let (client, thread) = kestrel_scene::spawn(w, ht, clock, sink)
            .inspect_err(|e| log::warn!("panel: render thread not started: {e}"))
            .ok()?;
        kestrel_runtime::set_committer(id, client.committer());
        let mut tx = Transaction::new();
        // The view and its card share one id allocator (the view's `Ui`).
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let card = ui.create(&mut tx, None, Content::RoundedRect);
        // Inside the card: it moves, scales and is clipped with it.
        let content = ui.create(&mut tx, Some(card), Content::Group);
        ui.mount_under(content);
        // A banner is one card: swiped, the card moves whole (`follow`), not its content in it.
        if shown == Shown::Banner {
            ui.swipe_moves_surface(true);
        }
        // The card starts as the button, the content hidden inside it.
        tx.frame(card, m.from, None);
        tx.radius(card, [m.from_radius; 4], None);
        tx.color(card, m.fill, None);
        if m.blur {
            tx.push(Op::Blur(card, true));
        }
        tx.set(card, kestrel_scene::Prop::Opacity, 0.0);
        tx.clip(card, card_clip(m.from), None);
        tx.frame(content, core_frame(m.from, m.to), None);
        tx.set(content, kestrel_scene::Prop::Opacity, 0.0);
        let v = PanelView {
            client,
            _thread: thread,
            size: h.size,
            card,
            content,
            core: (shown, ui),
            shown: Morph { closing: true, ..m },
            setup: Some(tx),
            offset: 0.0,
            flung: false,
            marked: false,
            pointer: None,
        };
        // Not shown yet: the card becomes visible in the same transaction as its first content
        // (`Panels::sync`), never a frame before it (an empty card for one frame).
        Some(v)
    }

    /// A banner being swiped: the whole card follows the pointer (glass and all: a card fading
    /// as it moved lost its blur at once, the compositor blurring only whole layers), springs
    /// back when let go short, and flies off the screen's edge when let go past the threshold.
    /// The banner's surface spans the screen, so nothing cuts it on the way.
    fn follow(&mut self, m: Morph, swipe: Option<(f32, bool)>, tx: &mut Transaction) {
        let dx = match swipe {
            // Let go past the threshold: out past the screen's edge, not just its own width.
            Some((g, false)) => {
                self.flung = true;
                let out = self.size.0 as f32 - m.to.x + crate::theme::tok::XL;
                g.signum() * out.max(m.to.x + m.to.w + crate::theme::tok::XL)
            }
            Some((d, true)) => d,
            None => 0.0,
        };
        if dx == self.offset {
            return;
        }
        let follows = matches!(swipe, Some((_, true)));
        let motion = if follows {
            None
        } else {
            spring(crate::theme::tok::SPRING_SNAP)
        };
        tx.frame(
            self.card,
            Rect::new(m.to.x + dx, m.to.y, m.to.w, m.to.h),
            motion,
        );
        self.offset = dx;
    }

    /// Plays the card to where `m` says: open to the panel's box, closed back into the button.
    fn retarget(&mut self, m: Morph) {
        // Its setup, if no content has gone yet (it closed before its first).
        let mut tx = self.setup.take().unwrap_or_default();
        self.retarget_into(m, &mut tx);
        self.client.commit(tx);
    }

    /// `retarget`, its changes added to `tx` (committed by the caller with other changes).
    fn retarget_into(&mut self, m: Morph, tx: &mut Transaction) {
        if m == self.shown {
            return;
        }
        // Swiped off the screen: it goes from there, at once (not back into the island).
        if m.closing && self.flung {
            tx.set(self.card, kestrel_scene::Prop::Opacity, 0.0);
            self.shown = m;
            return;
        }
        // A frosted card never fades: the compositor blurs a region wholly or not at all, so a
        // fading card showed the wallpaper sharp through its glass until the blur came on
        // whole (and the reverse leaving): the background visibly changed a moment after every
        // panel opened (a recording, 2026-11-23). So a card is whole, blur and all, from its
        // first frame. A panel in place is complete at once and gone at once (design calls: no
        // fades that read as lag; gone on the click); a card that grows out of the island and
        // back (a banner, the pop-up) stays whole while it moves, content and all, and goes
        // with its surface once landed on the island's pill.
        let in_place = m.from == m.to;
        let (rect, radius, motion) = if m.closing {
            (
                m.from,
                m.from_radius,
                spring(crate::theme::tok::SPRING_CLOSE),
            )
        } else {
            (m.to, m.radius, spring(crate::theme::tok::SPRING_OPEN))
        };
        // The card's opacity: whole while shown or moving; gone at once when a panel in place
        // closes. A moving one lands on the island's pill exactly and stays whole until its
        // surface goes, when the island shows again (`modules::island`: hidden while a card
        // lies over it): fading on the island, the two glasses made a darker pill.
        let card = if m.closing && in_place { 0.0 } else { 1.0 };
        let (content, fading) = match (m.closing, in_place) {
            (false, true) => (1.0, None),
            (true, true) => (0.0, None),
            // Growing into place, its content is there from the first frame, revealed by the
            // card as it grows: faded in, the card showed as empty glass first (recordings).
            (false, false) => (1.0, None),
            // Going back, its content stays whole and is clipped away as the card shrinks:
            // faded first, the card was empty glass on its way (recordings).
            (true, false) => (1.0, None),
        };
        tx.frame(self.card, rect, motion);
        tx.radius(self.card, [radius; 4], motion);
        tx.clip(self.card, card_clip(rect), motion);
        tx.frame(self.content, core_frame(rect, m.to), motion);
        if m.fill != self.shown.fill {
            tx.color(self.card, m.fill, None);
        }
        if m.blur != self.shown.blur {
            tx.push(Op::Blur(self.card, m.blur));
        }
        if m.closing != self.shown.closing {
            tx.set(self.card, kestrel_scene::Prop::Opacity, card);
            tx.push(Op::Set {
                id: self.content,
                prop: kestrel_scene::Prop::Opacity,
                to: content,
                motion: fading,
            });
            // What a card adds under the row it grew from (`CARD_BODY`: the screenshot, the
            // outputs) goes quickly as the card heads back (`CARD_BODY_OUT`), and comes in once
            // the card is over half open (`CARD_BODY_WAIT`, then `CARD_BODY_IN`): kept, the
            // shrinking edge cut through it, and set whole at once on opening, the small
            // growing card sliced the picture square (a recording 2026-11-24; filmed
            // 2026-11-26). The row it grew from stays, so the card is never empty glass.
            let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
            let (to, motion) = if m.closing {
                (
                    0.0,
                    kestrel_scene::Motion::EaseOut(secs(crate::theme::tok::CARD_BODY_OUT)),
                )
            } else {
                (
                    1.0,
                    kestrel_scene::Motion::EaseOut(secs(crate::theme::tok::CARD_BODY_IN))
                        .after(secs(crate::theme::tok::CARD_BODY_WAIT)),
                )
            };
            let motion = Some(motion);
            let (_, ui) = &self.core;
            for p in ui.placed().iter().filter(|p| {
                ui.key_of(p.id)
                    .is_some_and(|k| k.ends_with(super::CARD_BODY))
            }) {
                tx.push(Op::Set {
                    id: p.layer,
                    prop: kestrel_scene::Prop::Opacity,
                    to,
                    motion,
                });
            }
        }
        self.shown = m;
    }
}
