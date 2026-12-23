//! The panels', banner's and pop-up's cards, each on a render thread with its view.

use super::*;
use crate::panels::PanelSpec;

/// What a card surface on the core shows: a panel, or the notification banner (under the
/// island, as a panel is under its button).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Panel(crate::panels::PanelKind),
    Banner,
    /// The island's card: its flash grown into what can be done with it (`shell::bar`).
    IslandCard,
    /// The shortcuts on screen (`shell::keys`).
    Keys,
    /// A picture pinned on top, by its number (`app::floating`).
    Pin(u64),
    /// The scrolling capture's card (`app::floating`).
    Scrolling,
}

/// What it is, for the log and the notification a failure gives.
impl std::fmt::Display for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Shown::Panel(k) => write!(f, "The {k:?} panel"),
            Shown::Banner => f.write_str("A notification banner"),
            Shown::IslandCard => f.write_str("The island's card"),
            Shown::Keys => f.write_str("The shortcuts on screen"),
            Shown::Pin(_) => f.write_str("A pinned picture"),
            Shown::Scrolling => f.write_str("The scrolling capture"),
        }
    }
}

impl Shown {
    /// The keyboard on its first field or button as it appears (`registry::Keyboard`).
    fn starts_focused(self) -> bool {
        matches!(self, Shown::Panel(k) if k.spec().keyboard.starts_focused)
    }

    /// It handles its keys itself (`registry::Keyboard`).
    fn owns_keys(self) -> bool {
        matches!(self, Shown::Panel(k) if k.spec().keyboard.owns_keys)
    }
}

/// One card surface on the render thread: its card and its content, a view on kestrel's own
/// core.
struct PanelView {
    client: Client,
    _thread: RenderThread,
    size: (u32, u32),
    /// Its surface's last configure: a new one is followed, while a size given ahead of the
    /// compositor (`Panels::resize`) stands until then.
    configured: (u32, u32),
    /// Closed and kept for the next panel (`App::park_panel_surface`): hidden, its view let
    /// go, taking no input.
    parked: bool,
    /// Its size is the one given with its place (`Panels::place`), not the compositor's.
    placed: bool,
    card: LayerId,
    content: LayerId,
    /// Its card's shadow (`Card::lift`): a group clipped to its room, and the box casting it
    /// in it, under the card; and the surface size its room was cut to.
    shade: (LayerId, LayerId),
    shade_size: (u32, u32),
    /// What it shows and its view's state (mounted under `content`).
    core: (Shown, kestrel_ui::Ui<crate::ui::core::Outbox>),
    shown: Card,
    /// Its card and content made, not yet committed: they go to the render thread with its
    /// first content, in one transaction (`Panels::sync`).
    setup: Option<Transaction>,
    /// How far a swipe has moved the card sideways (a banner moves whole: `follow`).
    offset: f32,
    /// Its own view state changed (see `Bars`): committed again at the next sync.
    marked: bool,
    /// Where the pointer rests on it, in the view's coordinates (none while it is elsewhere):
    /// what it is over is checked again after each commit (a list scrolled under it).
    pointer: Option<(f32, f32)>,
    /// A key pressed on it this turn: measured to the screen with its next commit
    /// (`latency`), or let go at the end of the sync.
    key: Option<kestrel_scene::Mark>,
}

/// The panels' surfaces drawn by the render thread (docs/design/FUNCTIONS.md, "Panels"): each
/// card is drawn whole at its place from its first frame and hidden at once when it closes.
/// The content is its view on kestrel's own core.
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
    /// Surfaces whose start failed (tried again within `may_restart`'s limit).
    Starts,
    /// An input that opened a panel (`mark_opening`): measured to the screen with the next
    /// card's first frame, if that comes within `OPENING_WITHIN`.
    Option<kestrel_scene::Mark>,
    /// Where each surface goes with its next shown commit (`place`), kept until then: a surface
    /// not started yet, or kept hidden for the next panel, takes it with its first content.
    HashMap<SurfaceId, kestrel_scene::Place>,
);

/// How long an opening's mark waits for its card's first frame (a configure round trip, and
/// a turn or two of the loop).
const OPENING_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// A box's own area, in its own coordinates: the card's clip, and its content's place in it.
fn own_box(r: Rect) -> Rect {
    Rect::new(0.0, 0.0, r.w, r.h)
}

/// A card as `c` places it, in `tx`, its content inside it, both hidden until its first content
/// comes (`Panels::sync`), never a frame before it.
fn seed(
    tx: &mut Transaction,
    card: LayerId,
    content: LayerId,
    shade: (LayerId, LayerId),
    c: Card,
    size: (u32, u32),
) {
    tx.frame(card, c.rect);
    tx.radius(card, [c.radius; 4]);
    tx.color(card, c.fill);
    tx.push(Op::Blur(card, c.blur));
    tx.set(card, kestrel_scene::Prop::Opacity, 0.0);
    tx.clip(card, own_box(c.rect));
    tx.frame(content, own_box(c.rect));
    tx.set(content, kestrel_scene::Prop::Opacity, 0.0);
    shadow(tx, shade, c.lift, size);
    tx.set(shade.0, kestrel_scene::Prop::Opacity, 0.0);
}

/// The shadow `lift` asks for on a surface `size` big, on the shade's group and the box
/// casting it (none: nothing).
fn shadow(
    tx: &mut Transaction,
    (group, cast): (LayerId, LayerId),
    lift: Option<Lift>,
    size: (u32, u32),
) {
    use crate::theme::tok;
    use kestrel_scene::Prop;
    let Some(l) = lift else {
        tx.set(cast, Prop::ShadowAlpha, 0.0);
        return;
    };
    // The group is the surface (a clip past the surface, as large as a shadow anywhere asks,
    // overflowed the CPU's path rasteriser).
    let room = Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
    tx.frame(group, room);
    tx.clip(group, own_box(room));
    tx.frame(cast, l.cast);
    tx.radius(cast, l.radius);
    tx.color(cast, [0.0; 4]);
    let [top, right, bottom, left] = l.inset;
    tx.set(cast, Prop::ShadowBlur, tok::LIFT_BLUR)
        .set(cast, Prop::ShadowY, tok::LIFT_FALL)
        .set(cast, Prop::ShadowAlpha, tok::LIFT_SHADOW)
        .set(cast, Prop::ShadowTop, top)
        .set(cast, Prop::ShadowRight, right)
        .set(cast, Prop::ShadowBottom, bottom)
        .set(cast, Prop::ShadowLeft, left);
}

impl Panels {
    /// Whether surface `id` shows its view (its first content committed to its render thread;
    /// not kept hidden for the next panel).
    pub fn shows(&self, id: SurfaceId) -> bool {
        self.0.get(&id).is_some_and(|v| !v.parked)
    }

    /// Surface `id` goes to `place` (its size and margins: `kestrel_scene::Place`) with its
    /// next commit that shows its card, in that one commit with the picture made for it: a
    /// panel moved to another item (the Desk from the clock to the weather) showed at its new
    /// place a frame before its new picture, or the other way round, when the loop committed
    /// the place and the render thread the picture. A kept surface takes it with the next
    /// panel's first content (an empty frame of its own at the new size took the frame the
    /// panel then waited a refresh for: rig, 2026-12-02).
    pub fn place(&mut self, id: SurfaceId, place: kestrel_scene::Place) {
        if place.size.0 > 0 && place.size.1 > 0 {
            self.5.insert(id, place);
        }
    }

    /// Surface `id`'s card goes as `c` (closed) says now, not at the next sync: a panel
    /// surface kept for the next panel once another took its place hides in the sync that
    /// showed that one (left to the next, the two showed together).
    pub fn hide(&mut self, id: SurfaceId, c: Card) {
        if let Some(v) = self.0.get_mut(&id) {
            v.retarget(c);
        }
    }

    /// Where surface `id`'s panel lies on it (its view's (0, 0)), once its view started.
    pub fn origin(&self, id: SurfaceId) -> Option<(f32, f32)> {
        self.0.get(&id).map(|v| (v.shown.rect.x, v.shown.rect.y))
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
        live: &[(SurfaceId, Card, Option<Shown>)],
        view_of: impl FnMut(Shown) -> crate::ui::core::View,
    ) -> Vec<crate::app::Message> {
        self.sync_changed(live, true, view_of)
    }

    /// Each card surface that should be drawn here, with where its card goes and what it shows
    /// (none: closing, kept only if already drawn). A surface not listed lets its thread go; a
    /// new one is taken over once configured. A core panel's view is committed (differences
    /// only): every card's when `all` (the state they show changed), else only those marked by
    /// their own input and those just taken over; never while it closes or is handed over
    /// (it keeps what it showed). Every card follows its `Card` whatever `all` says.
    pub fn sync_changed(
        &mut self,
        live: &[(SurfaceId, Card, Option<Shown>)],
        all: bool,
        mut view_of: impl FnMut(Shown) -> crate::ui::core::View,
    ) -> Vec<crate::app::Message> {
        // What the views asked, in the order they asked it.
        let mut shell = Vec::new();
        // Surfaces gone let their threads go (not waited for here): one is kept, parked, for
        // the next card (`kestrel_scene::spawn`), the others end. A resized one keeps its
        // thread, drawing at the new size from its next frame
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
        self.3.keep(|id| live.iter().any(|(s, ..)| *s == id));
        self.5.retain(|id, _| live.iter().any(|(s, ..)| s == id));
        // A surface placed by its view (`place`) keeps the size it was given: the compositor's
        // configure only echoes it, and one for an older place, still on its way, drew a
        // frame at that size.
        for (id, v) in self.0.iter_mut().filter(|(_, v)| !v.placed) {
            if let Some(size) = kestrel_runtime::configured_size(*id)
                && size != v.configured
                && size.0 > 0
                && size.1 > 0
            {
                v.configured = size;
                if size != v.size {
                    v.client.resize(size.0, size.1);
                    v.size = size;
                }
            }
        }
        for &(id, m, core) in live {
            let (v, fresh) = match self.0.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    let v = e.into_mut();
                    match core {
                        // A kept surface given to a panel: a fresh view on it, shown with its
                        // first content in one transaction, as on a new surface.
                        Some(shown) if v.parked && !m.closing => {
                            v.reopen(shown, m);
                            (v, true)
                        }
                        // A kept one shows nothing until a panel is given to it.
                        _ if v.parked => {
                            v.retarget(Card { closing: true, ..m });
                            continue;
                        }
                        _ => (v, false),
                    }
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(v) =
                        core.and_then(|k| self.3.start("panel", id, || PanelView::start(id, m, k)))
                    else {
                        continue;
                    };
                    (e.insert(v), true)
                }
            };
            // Its card where `m` says and its place, in the commit with its content (committed
            // apart, the render thread could show one a frame before the other).
            let mut tx = v.setup.take().unwrap_or_default();
            if !m.closing
                && let Some(p) = self.5.remove(&id)
            {
                tx.place(p);
                v.size = p.size;
                v.placed = true;
            }
            if !fresh {
                v.retarget_into(m, &mut tx);
                if m.closing && !v.parked && matches!(v.core.0, Shown::Panel(_)) {
                    v.park(&mut tx);
                }
            }
            // Closing, or handed over to the panel that took its place (`core` none: it stays
            // as it was until that one shows, `App::hand_over_panel_surface`), it keeps what it
            // showed: built again from the state now, a panel no longer open lost its sheet
            // (its place, material and blur) and showed its rows over the bare screen for a
            // frame whenever another took its place (the region key over the Desk: a
            // recording 2026-12-15 18:53).
            if m.closing || core.is_none() || !(all || fresh || v.marked) {
                v.client.commit(tx);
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
                    let mut tx = ui.commit(&view, m.rect.w, m.rect.h);
                    // Its first frame: the keyboard on its first field or button, where the
                    // panel asks. The buttons are known once laid out, so the look is a second
                    // commit, added to the first's transaction: committed apart, the render
                    // thread could draw the first without it (it reached the thread while the
                    // first frame was being drawn: every launcher opening showed its rows
                    // changing on a second frame, 3 ms after the first).
                    if first && shown.starts_focused() && (ui.focus_field() || ui.focus_first()) {
                        for op in ui.commit(&view, m.rect.w, m.rect.h).into_ops() {
                            tx.push(op);
                        }
                    }
                    // The view kept for this sync's later commits (its look under a pointer).
                    (tx, view)
                })
                .or_else(|| {
                    fresh.then(|| {
                        let empty = kestrel_ui::el();
                        (ui.commit(&empty, m.rect.w, m.rect.h), empty)
                    })
                });
                let Some((content, view)) = content else {
                    v.client.commit(tx);
                    continue;
                };
                // A new card's setup goes with its content: committed on its own, the render
                // thread drew and showed it as the surface's first buffer, empty (the card
                // hidden until its content comes), and the content one frame later (every
                // panel, 2026-11-23).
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
                // An opening's first frame, or a key's: measured to the screen (`latency`).
                let mark = if fresh {
                    self.4
                        .take()
                        .filter(|o| o.update.elapsed() < OPENING_WITHIN)
                } else {
                    None
                };
                // A key's mark goes with a commit that changes something (an empty one leaves
                // it for the next).
                let mark = match mark {
                    Some(m) => Some(m),
                    None if !tx.is_empty() => v.key.take(),
                    None => None,
                };
                v.client.commit_marked(tx, mark);
                // Started under the pointer: it hears the pointer arrive now (`Panels::1`):
                // presence is told, a selection waits for the pointer to move.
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
                        px - m.rect.x,
                        py - m.rect.y,
                        owns_keys,
                    );
                    shell.extend(asked);
                    v.pointer = Some((px - m.rect.x, py - m.rect.y));
                    // Its look under the pointer, on the next frame (kept for a later sync,
                    // it waited for whatever came next).
                    if changed
                        && let Some(tx) =
                            crate::guard::surface(shown, || ui.commit(&view, m.rect.w, m.rect.h))
                    {
                        v.client.commit(tx);
                    }
                }
                // The view moved under a resting pointer: what it left and what it is on now
                // are told (presence: a card grown under it holds itself open), and what is
                // under it is lit at once (left for a later sync, it waited for one). Nothing
                // selects: only the pointer's own motion does (`Ui::rest`, row C2).
                if let Some((x, y)) = v.pointer {
                    let (_, ui) = &mut v.core;
                    let mut out = crate::ui::core::Outbox::default();
                    for h in ui.rest() {
                        h(&mut out);
                    }
                    shell.extend(super::asked(out));
                    if ui.pointer_move(x, y)
                        && let Some(tx) =
                            crate::guard::surface(shown, || ui.commit(&view, m.rect.w, m.rect.h))
                    {
                        v.client.commit(tx);
                    }
                }
            }
        }
        // Surfaces gone before their view started: what was known of the pointer goes too.
        self.1.retain(|id, _| live.iter().any(|(s, ..)| s == id));
        // A key's change may come a turn later (results read off the UI thread): it waits for
        // its card's next commit, but not for long (`latency::MARK_WITHIN`).
        for v in self.0.values_mut() {
            if v.key
                .is_some_and(|m| m.update.elapsed() > crate::latency::MARK_WITHIN)
            {
                v.key = None;
            }
        }
        shell
    }

    /// An input opened a panel: its card's first frame is measured to the screen with it
    /// (`latency`).
    pub fn mark_opening(&mut self, mark: kestrel_scene::Mark) {
        self.4 = Some(mark);
    }

    /// Text pasted into the field with the keyboard on panel surface `id`: what its handler
    /// asks for. Nothing when the panel went meanwhile.
    pub fn type_into(&mut self, id: SurfaceId, text: &str) -> Vec<crate::app::Message> {
        let Some(v) = self
            .0
            .get_mut(&id)
            .filter(|v| !v.parked && !v.shown.closing)
        else {
            return Vec::new();
        };
        let (_, ui) = &mut v.core;
        v.marked = true;
        super::input::typed(ui, text)
    }

    /// A pointer or key event on a core panel's surface: hover and press
    /// change its looks (shown at the next sync), a click returns what its handler asks for.
    pub fn input(
        &mut self,
        id: SurfaceId,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Vec<crate::app::Message> {
        // Not started, or kept hidden for the next panel: it takes nothing, but where the
        // pointer is is kept for the view shown next.
        let Some(v) = self.0.get_mut(&id).filter(|v| !v.parked) else {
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
        let to = v.shown.rect;
        if v.shown.closing {
            return Vec::new();
        }
        let (kind, ui) = &mut v.core;
        let owns_keys = kind.owns_keys();
        // Surface coordinates; the view's are the panel's own (where it rests).
        let (x, y) = at.map_or((-1.0, -1.0), |p| (p.x - to.x, p.y - to.y));
        let (out, changed) = ui_input(ui, id, event, x, y, owns_keys);
        v.marked |= changed;
        if let kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            repeat: false,
            ..
        }) = event
        {
            let now = std::time::Instant::now();
            v.key = Some(kestrel_scene::Mark {
                what: crate::latency::PANEL_KEY,
                tag: 0,
                input: kestrel_runtime::last_press().unwrap_or(now),
                update: now,
            });
        }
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
    fn start(id: SurfaceId, m: Card, shown: Shown) -> Result<PanelView, NotStarted> {
        if kestrel_scene::tracing() {
            log::info!("{:.1} panel surface configured", kestrel_scene::trace_ms());
        }
        let (client, thread, size) = take_over("panel", id)?;
        let mut tx = Transaction::new();
        // The view and its card share one id allocator (the view's `Ui`).
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        // Under the card: its shadow (`Card::lift`).
        let group = ui.create(&mut tx, None, Content::Group);
        let cast = ui.create(&mut tx, Some(group), Content::RoundedRect);
        let card = ui.create(&mut tx, None, Content::RoundedRect);
        // Inside the card: clipped with it.
        let content = ui.create(&mut tx, Some(card), Content::Group);
        ui.mount_under(content);
        // A banner is one card: swiped, the card moves whole (`follow`), not its content in it.
        if shown == Shown::Banner {
            ui.swipe_moves_surface(true);
        }
        seed(&mut tx, card, content, (group, cast), m, size);
        let v = PanelView {
            client,
            _thread: thread,
            size,
            configured: size,
            parked: false,
            placed: false,
            card,
            content,
            shade: (group, cast),
            shade_size: size,
            core: (shown, ui),
            shown: Card { closing: true, ..m },
            setup: Some(tx),
            offset: 0.0,
            marked: false,
            pointer: None,
            key: None,
        };
        // Not shown yet: the card becomes visible in the same transaction as its first content
        // (`Panels::sync`), never a frame before it (an empty card for one frame).
        Ok(v)
    }

    /// A kept surface (`parked`) given to panel `shown`: its fresh view is shown with its
    /// first content, in one transaction (`Panels::sync`), as a new surface's is.
    fn reopen(&mut self, shown: Shown, m: Card) {
        let mut tx = self.setup.take().unwrap_or_default();
        seed(&mut tx, self.card, self.content, self.shade, m, self.size);
        self.shade_size = self.size;
        self.core.0 = shown;
        self.shown = Card { closing: true, ..m };
        self.offset = 0.0;
        self.parked = false;
        self.setup = Some(tx);
    }

    /// A panel closed in place is kept for the next panel: hidden (`retarget_into` set the
    /// card and content to nothing), and its view let go in `tx` (its layers, text and
    /// pictures) for an empty one under the card, so the kept surface holds its card only.
    fn park(&mut self, tx: &mut Transaction) {
        let ui = &mut self.core.1;
        ui.remove(tx, self.content);
        ui.renew();
        self.content = ui.create(tx, Some(self.card), Content::Group);
        ui.mount_under(self.content);
        tx.set(self.content, kestrel_scene::Prop::Opacity, 0.0);
        self.pointer = None;
        self.marked = false;
        self.parked = true;
    }

    /// A banner being swiped: the whole card follows the pointer (glass and all: the
    /// compositor blurs only whole layers), is back at its place when let go short, and is off
    /// the screen's edge when let go past the threshold. The banner's surface spans the screen,
    /// so nothing cuts it on the way.
    fn follow(&mut self, m: Card, swipe: Option<(f32, bool)>, tx: &mut Transaction) {
        let dx = match swipe {
            // Let go past the threshold: out past the screen's edge, not just its own width.
            Some((g, false)) => {
                let out = self.size.0 as f32 - m.rect.x + crate::theme::tok::XL;
                g.signum() * out.max(m.rect.x + m.rect.w + crate::theme::tok::XL)
            }
            Some((d, true)) => d,
            None => 0.0,
        };
        if dx == self.offset {
            return;
        }
        tx.frame(
            self.card,
            Rect::new(m.rect.x + dx, m.rect.y, m.rect.w, m.rect.h),
        );
        // Its shadow with it.
        if let Some(l) = m.lift {
            tx.frame(
                self.shade.1,
                Rect::new(l.cast.x + dx, l.cast.y, l.cast.w, l.cast.h),
            );
        }
        self.offset = dx;
    }

    /// Shows the card as `c` says: whole at the panel's box, or hidden when closed.
    fn retarget(&mut self, c: Card) {
        // Its setup, if no content has gone yet (it closed before its first).
        let mut tx = self.setup.take().unwrap_or_default();
        self.retarget_into(c, &mut tx);
        // A panel closed shows nothing any more: kept for the next panel.
        if c.closing && !self.parked && matches!(self.core.0, Shown::Panel(_)) {
            self.park(&mut tx);
        }
        self.client.commit(tx);
    }

    /// `retarget`, its changes added to `tx` (committed by the caller with other changes).
    fn retarget_into(&mut self, c: Card, tx: &mut Transaction) {
        if c == self.shown {
            return;
        }
        // A frosted card is whole or gone: the compositor blurs a region wholly or not at all. A
        // card is whole, blur and all, from its first frame, and gone at once when it closes.
        if c.rect != self.shown.rect {
            // Placed at rest: a swipe under way is placed again by its next `follow`, which
            // compares against this (kept, the next move equal to the old offset was skipped and
            // the card stayed at rest under the dragging pointer: review 2026-12-14).
            tx.frame(self.card, c.rect);
            self.offset = 0.0;
            tx.clip(self.card, own_box(c.rect));
            tx.frame(self.content, own_box(c.rect));
        }
        if c.radius != self.shown.radius {
            tx.radius(self.card, [c.radius; 4]);
        }
        if c.fill != self.shown.fill {
            tx.color(self.card, c.fill);
        }
        if c.blur != self.shown.blur {
            tx.push(Op::Blur(self.card, c.blur));
        }
        if c.lift != self.shown.lift || self.shade_size != self.size {
            shadow(tx, self.shade, c.lift, self.size);
            self.shade_size = self.size;
        }
        if c.closing != self.shown.closing {
            let o = if c.closing { 0.0 } else { 1.0 };
            tx.set(self.card, kestrel_scene::Prop::Opacity, o);
            tx.set(self.content, kestrel_scene::Prop::Opacity, o);
            tx.set(self.shade.0, kestrel_scene::Prop::Opacity, o);
        }
        self.shown = c;
    }
}
