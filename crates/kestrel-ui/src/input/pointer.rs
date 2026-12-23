//! The pointer on a committed view: what it is over (hover), what is held (left, right and
//! middle presses), swipes, drags and the wheel's handlers. Hit tests use the boxes of the last
//! commit (`Ui::hit`).

use kestrel_scene::Rect;

use crate::el::{CarryHandler, Handler, ScrollHandler};
use crate::id::Id;
use crate::layout::Laid;
use crate::ui::{Target, Ui};

/// The pointer's state, kept across commits.
#[derive(Default)]
pub(crate) struct Pointer {
    hovered: Option<Id>,
    /// The element hovered and every element it sits in, innermost first (`is_over`): an
    /// element's ancestors never change while it is the same element, so they are read once,
    /// when it comes under the pointer.
    hover_line: Vec<Id>,
    pub(crate) pressed: Option<Id>,
    /// Held with the right button (a right click is down and up on the same element too).
    right_pressed: Option<Id>,
    /// Held with the middle button.
    middle_pressed: Option<Id>,
    /// Where the pointer last was (to tell what it has left).
    at: Option<(f32, f32)>,
    /// The pointer itself moved on its last event (`left`): not a view drawn again under it,
    /// and not its arrival on a surface (a panel opened under a resting pointer). Only its own
    /// motion tells what selects under it (`El::on_pointed`), as Raycast's and Spotlight's
    /// lists keep the keys' row until the pointer moves: a list drawn again under a still
    /// pointer told the row now under it, which took the selection, and Ctrl+X deleted that
    /// clip, not the one the keys were on (QA C §2, row C2).
    moved: bool,
    /// The elements the pointer is in (every target whose box holds it), by identity, as of
    /// its last event or the view's last settling under it (`left`, `rest`); and those it was
    /// in before, for `arrived`. By identity, not by box: an element that changed size or place
    /// under a still pointer (the island narrowing as its attention item went) was left by box,
    /// never told the pointer went, and stayed "under the pointer" for good (its flash never
    /// expired, rig 2026-12-14).
    inside: Vec<Id>,
    was_inside: Vec<Id>,
    /// Those of `inside` told the pointer moved onto them (`El::on_pointed`): one it came into
    /// without moving is told at its next move, if it is still in it.
    told: Vec<Id>,
    /// A swipe (`El::on_swipe`) under way or let go past its threshold.
    swipe: Option<Swipe>,
    /// A swipe moves the whole surface's card (`swipe_offset`), not the element: a banner is
    /// one card, and moving only its content inside it showed two cards, the inner one cut
    /// square at the outer one's edge.
    swipe_moves_surface: bool,
}

/// An element being swiped: where the press began, how far it has moved, and, once let go
/// past its threshold, where it is put (off its side).
#[derive(Clone, Debug)]
struct Swipe {
    id: Id,
    from: f32,
    dx: f32,
    moving: bool,
    gone: Option<f32>,
}

/// How far a press moves sideways before it is a swipe rather than a tap.
const SWIPE_SLOP: f32 = 8.0;
/// How much of its width a swipe must cover to send it away.
const SWIPE_AWAY: f32 = 1.0 / 3.0;

impl<S> Ui<S> {
    /// The pointer moved to (`x`, `y`), or left the surface (`None`): what the elements it has
    /// just left do (`El::on_leave`), to run with the state.
    pub fn left(&mut self, to: Option<(f32, f32)>) -> Vec<Handler<S>> {
        let p = &mut self.pointer;
        p.moved = matches!((p.at, to), (Some(a), Some(b)) if a != b);
        p.at = to;
        self.inside_now()
    }

    /// The elements the pointer's place is in now, by the last commit's boxes: `inside` and
    /// `was_inside` brought up to date, `told` kept to what it is still in, and what it has
    /// left told (`El::on_leave`).
    fn inside_now(&mut self) -> Vec<Handler<S>> {
        let now: Vec<Id> = match self.pointer.at {
            Some((x, y)) => self
                .targets
                .iter()
                .filter(|t| t.rect.contains(x, y))
                .map(|t| t.id)
                .collect(),
            None => Vec::new(),
        };
        let was = std::mem::replace(&mut self.pointer.inside, now);
        let gone: Vec<Handler<S>> = self
            .targets
            .iter()
            .filter(|t| was.contains(&t.id) && !self.pointer.inside.contains(&t.id))
            .filter_map(|t| t.leave.clone())
            .collect();
        let p = &mut self.pointer;
        p.told.retain(|id| p.inside.contains(id));
        p.was_inside = was;
        gone
    }

    /// The view was drawn again under a resting pointer: what it has left is told (its
    /// `on_leave`), what it is in now hears it is there (its `on_hover`: a card grown under the
    /// pointer holds itself open), and nothing selects (`on_pointed` waits for a move). The
    /// handlers, to run with the state.
    pub fn rest(&mut self) -> Vec<Handler<S>> {
        self.pointer.moved = false;
        let mut out = self.inside_now();
        out.extend(self.arrived());
        out
    }

    /// The pointer moved to `x` with the button held: a swipe under way follows it. True when
    /// what is shown changed (commit again).
    pub fn swipe_move(&mut self, x: f32) -> bool {
        let Some(s) = self.pointer.swipe.as_mut().filter(|s| s.gone.is_none()) else {
            return false;
        };
        let dx = x - s.from;
        if !s.moving && dx.abs() < SWIPE_SLOP {
            return false;
        }
        // A swipe now, not a tap: the press is let go of.
        s.moving = true;
        s.dx = dx;
        self.pointer.pressed = None;
        true
    }

    /// A swipe moves the surface's whole card instead of the element (see `swipe_offset`).
    pub fn swipe_moves_surface(&mut self, on: bool) {
        self.pointer.swipe_moves_surface = on;
    }

    /// How far the swiped element is moved sideways, and whether it follows the pointer (false:
    /// let go past its threshold, off its side); none while nothing is swiped.
    pub fn swipe_offset(&self) -> Option<(f32, bool)> {
        let s = self.pointer.swipe.as_ref()?;
        match s.gone {
            Some(g) => Some((g, false)),
            None if s.moving => Some((s.dx, true)),
            None => None,
        }
    }

    /// Whether a swipe is under way (the pointer moves it, not the press).
    pub fn swiping(&self) -> bool {
        self.pointer
            .swipe
            .as_ref()
            .is_some_and(|s| s.moving && s.gone.is_none())
    }

    /// The topmost element the pointer can land on at (`x`, `y`), by the boxes of the last
    /// commit.
    pub fn hit(&self, x: f32, y: f32) -> Option<Id> {
        self.targets
            .iter()
            .rev()
            .find(|t| t.rect.contains(x, y))
            .map(|t| t.id)
    }

    /// The pointer moved to (`x`, `y`). True when what it is over changed (commit again).
    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let now = self.hit(x, y);
        self.hover(now)
    }

    /// The pointer is over `now` (an element of the last commit). True when that changed.
    fn hover(&mut self, now: Option<Id>) -> bool {
        if now == self.pointer.hovered {
            return false;
        }
        self.pointer.hovered = now;
        self.pointer.hover_line.clear();
        let mut at = now;
        while let Some(a) = at {
            self.pointer.hover_line.push(a);
            at = self.mounted.get(&a).and_then(|m| m.up);
        }
        true
    }

    /// Whether the pointer is over a text field (its image is then the text beam).
    pub fn over_field(&self) -> bool {
        self.pointer.hovered.is_some_and(|over| {
            self.targets
                .iter()
                .any(|t| t.id == over && t.input.is_some())
        })
    }

    /// What the elements the pointer has come into do, after `left` (or `rest`), as two kinds,
    /// never one inferred from the other:
    /// - presence (`El::on_hover`, a card held open while the pointer is on it): every element
    ///   its place came into, its parents too (as the web's `mouseenter`, the twin of `left`),
    ///   whether the pointer moved or the element came under it (a panel opened under it);
    /// - selection (`El::on_pointed`, a row the keys move in): only when the pointer itself
    ///   moved, every element its place is in that was not told yet; one it came into without
    ///   moving is told at its next move.
    ///
    /// Asking only the element the pointer is over, a card whose own child was under the
    /// pointer (a slider) never heard the pointer arrive.
    pub fn arrived(&mut self) -> Vec<Handler<S>> {
        let p = &mut self.pointer;
        let came: Vec<Id> = p
            .inside
            .iter()
            .filter(|id| !p.was_inside.contains(id))
            .copied()
            .collect();
        // Told once per coming in (a second call for the same event tells nothing again).
        p.was_inside.clone_from(&p.inside);
        let pointed: Vec<Id> = if std::mem::take(&mut p.moved) {
            let new: Vec<Id> = p
                .inside
                .iter()
                .filter(|id| !p.told.contains(id))
                .copied()
                .collect();
            p.told.extend(&new);
            new
        } else {
            Vec::new()
        };
        let presence = self
            .targets
            .iter()
            .filter(|t| came.contains(&t.id))
            .filter_map(|t| t.hover.clone());
        let selection = self
            .targets
            .iter()
            .filter(|t| pointed.contains(&t.id))
            .filter_map(|t| t.pointed.clone());
        presence.chain(selection).collect()
    }

    /// The pointer left the surface. True when something was hovered or held.
    pub fn pointer_leave(&mut self) -> bool {
        let changed = self.pointer.hovered.is_some() || self.pointer.pressed.is_some();
        self.hover(None);
        let p = &mut self.pointer;
        p.pressed = None;
        p.right_pressed = None;
        p.middle_pressed = None;
        changed
    }

    /// The button went down at (`x`, `y`). True when something is now held.
    pub fn button_down(&mut self, x: f32, y: f32) -> bool {
        self.pointer.pressed = self.hit(x, y);
        // A text field pressed: the keyboard types there (`input/text.rs`).
        self.press_field(x, y);
        // Pressed on something that can be swiped away (or inside it): a swipe may begin.
        self.pointer.swipe = self
            .targets
            .iter()
            .rev()
            .filter(|t| t.swipe.is_some() && t.rect.contains(x, y))
            .map(|t| Swipe {
                id: t.id,
                from: x,
                dx: 0.0,
                moving: false,
                gone: None,
            })
            .next();
        self.pointer.pressed.is_some()
    }

    /// The button came up at (`x`, `y`): a click when it is still over the element it went
    /// down on (as on every platform: moving off before letting go cancels). The handler to run
    /// with the state, and the element's box (a panel opens under the button pressed); then
    /// commit again.
    pub fn button_up(&mut self, x: f32, y: f32) -> Option<(Handler<S>, Rect)> {
        self.typing.selecting = false;
        // A swipe let go: past its threshold it is put off its side and its handler runs; short
        // of it, it is back at its place. Either way no tap.
        if let Some(s) = self
            .pointer
            .swipe
            .as_mut()
            .filter(|s| s.moving && s.gone.is_none())
        {
            let t = self.targets.iter().find(|t| t.id == s.id)?;
            if s.dx.abs() > t.rect.w * SWIPE_AWAY {
                s.gone = Some(s.dx.signum() * (t.rect.w + 2.0 * SWIPE_SLOP));
                return t.swipe.clone().map(|h| (h, t.rect));
            }
            self.pointer.swipe = None;
            return None;
        }
        if self
            .pointer
            .swipe
            .as_ref()
            .is_some_and(|s| s.gone.is_none())
        {
            self.pointer.swipe = None;
        }
        let held = self.pointer.pressed.take()?;
        if self.hit(x, y) != Some(held) {
            return None;
        }
        self.targets
            .iter()
            .find(|t| t.id == held)
            .and_then(|t| t.press.clone().map(|h| (h, t.rect)))
    }

    /// While the button is held on an element that follows drags (`El::on_drag`): its handler
    /// and how far along its width (`x`) is, 0 to 1. Call on the press and on every move.
    pub fn drag(&mut self, x: f32, y: f32) -> Option<(ScrollHandler<S>, f32, Rect)> {
        let held = self.pointer.pressed?;
        let t = self.targets.iter().find(|t| t.id == held)?;
        let h = t.drag.clone()?;
        let (at, from, len) = if t.drag_down {
            (y, t.rect.y, t.rect.h)
        } else {
            (x, t.rect.x, t.rect.w)
        };
        let rect = t.rect;
        let f = if len > 0.0 {
            ((at - from) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((h, f, rect))
    }

    /// While the button is held on an element that is carried (`El::on_carry`): its handler and
    /// where (`x`, `y`) is from the element's top-left corner. Call on the press and on every
    /// move.
    pub fn carry(&self, x: f32, y: f32) -> Option<(CarryHandler<S>, f32, f32)> {
        let held = self.pointer.pressed?;
        let t = self.targets.iter().find(|t| t.id == held)?;
        let h = t.carry.clone()?;
        Some((h, x - t.rect.x, y - t.rect.y))
    }

    /// The drag's end handler, if the held element follows drags and has one: call before
    /// `button_up`.
    pub fn drag_end(&self) -> Option<(Handler<S>, Rect)> {
        let held = self.pointer.pressed?;
        let t = self.targets.iter().find(|t| t.id == held)?;
        t.drag_end.clone().map(|h| (h, t.rect))
    }

    /// The right button went down at (`x`, `y`): on the topmost element there that takes a
    /// right click (one above that does not lets it through, as iced's widgets pass on what
    /// they do not use: a module's configured right click around its buttons).
    pub fn right_down(&mut self, x: f32, y: f32) {
        self.pointer.right_pressed = self.taker(x, y, |t| t.right.is_some());
    }

    /// The right button came up at (`x`, `y`): a right click when still over the element it
    /// went down on. Its handler and box, if it has one.
    pub fn right_up(&mut self, x: f32, y: f32) -> Option<(Handler<S>, Rect)> {
        let held = self.pointer.right_pressed.take()?;
        let t = self.targets.iter().find(|t| t.id == held)?;
        t.rect
            .contains(x, y)
            .then(|| t.right.clone().map(|h| (h, t.rect)))
            .flatten()
    }

    /// The middle button went down at (`x`, `y`), as `right_down`.
    pub fn middle_down(&mut self, x: f32, y: f32) {
        self.pointer.middle_pressed = self.taker(x, y, |t| t.middle.is_some());
    }

    /// The middle button came up at (`x`, `y`), as `right_up`.
    pub fn middle_up(&mut self, x: f32, y: f32) -> Option<(Handler<S>, Rect)> {
        let held = self.pointer.middle_pressed.take()?;
        let t = self.targets.iter().find(|t| t.id == held)?;
        t.rect
            .contains(x, y)
            .then(|| t.middle.clone().map(|h| (h, t.rect)))
            .flatten()
    }

    /// The topmost element at (`x`, `y`) that `takes` the event.
    fn taker(&self, x: f32, y: f32, takes: impl Fn(&Target<S>) -> bool) -> Option<Id> {
        self.targets
            .iter()
            .rev()
            .find(|t| t.rect.contains(x, y) && takes(t))
            .map(|t| t.id)
    }

    /// What the element just pressed (`button_down`) does, and its box: for a surface that acts
    /// the moment the button goes down, as menus and the bar do (`button_up` then only ends the
    /// press).
    pub fn held(&self) -> Option<(Handler<S>, Rect)> {
        let held = self.pointer.pressed?;
        self.targets
            .iter()
            .find(|t| t.id == held)
            .and_then(|t| t.press.clone().map(|h| (h, t.rect)))
    }

    /// Scrolling at (`x`, `y`): the handler of the topmost element there that takes scrolling
    /// (an element above that does not take it lets it through to one that does).
    pub fn scroll(&self, x: f32, y: f32) -> Option<(crate::el::WheelHandler<S>, Rect)> {
        self.targets
            .iter()
            .rev()
            .filter(|t| t.rect.contains(x, y))
            .find_map(|t| t.scroll.clone().map(|h| (h, t.rect)))
    }

    // --- For the commit ----------------------------------------------------------------------

    /// A swiped element no longer in the view: its swipe is over.
    pub(crate) fn end_gone_swipe(&mut self, laid: &[Laid<'_, S>]) {
        if self
            .pointer
            .swipe
            .as_ref()
            .is_some_and(|s| !laid.iter().any(|l| l.id == s.id))
        {
            self.pointer.swipe = None;
        }
    }

    /// Whether element `id` is held down.
    pub(crate) fn is_held(&self, id: Id) -> bool {
        self.pointer.pressed == Some(id)
    }

    /// Whether element `id` is under the pointer: the element the pointer is on, or one it
    /// sits in (CSS's :hover): a pill lit under the pointer went dark over each button inside
    /// it, a flicker once hover showed at once (a recording 2026-11-25).
    pub(crate) fn is_over(&self, id: Id) -> bool {
        self.pointer.hover_line.contains(&id)
    }

    /// How far element `id` is moved sideways by a swipe, when it moves itself (not the
    /// surface's card: `swipe_moves_surface`).
    pub(crate) fn swipe_dx(&self, id: Id) -> Option<f32> {
        let s = self.pointer.swipe.as_ref().filter(|s| s.id == id)?;
        (!self.pointer.swipe_moves_surface).then(|| s.gone.unwrap_or(s.dx))
    }
}

#[cfg(test)]
mod swipe_tests {
    use crate::Ui;
    use crate::{col, el};

    /// A 300 wide card: a tap sets 1, swiped away sets 2.
    fn card() -> crate::El<u32> {
        col().w_full().child(
            el().w(300.0)
                .h(60.0)
                .on_press(|s: &mut u32| *s = 1)
                .on_swipe(|s: &mut u32| *s = 2),
        )
    }

    fn up(ui: &mut Ui<u32>, x: f32) -> u32 {
        let mut s = 0;
        if let Some((h, _)) = ui.button_up(x, 30.0) {
            h(&mut s);
        }
        s
    }

    #[test]
    fn a_card_is_tapped_swiped_back_or_swiped_away() {
        let mut ui: Ui<u32> = Ui::new();
        let v = card();
        let _ = ui.commit(&v, 400.0, 100.0);
        // Pressed and let go in place: a tap.
        ui.button_down(100.0, 30.0);
        assert!(!ui.swipe_move(104.0), "within the slop");
        assert_eq!(up(&mut ui, 104.0), 1);
        // Moved a little sideways and let go: no tap, it is back at its place.
        ui.button_down(100.0, 30.0);
        assert!(ui.swipe_move(150.0));
        assert!(ui.swiping());
        assert_eq!(up(&mut ui, 150.0), 0);
        assert!(!ui.swiping());
        // Past a third of its width: it goes.
        ui.button_down(100.0, 30.0);
        assert!(ui.swipe_move(220.0));
        assert_eq!(up(&mut ui, 220.0), 2);
    }
}

#[cfg(test)]
mod still_tests {
    use crate::Ui;
    use crate::{col, el};

    /// Two rows, each telling its number when the pointer moves onto it (`on_pointed`), in a
    /// card counting the pointer coming onto it (`on_hover`, presence). Neither the pointer's
    /// arrival nor a view drawn again under it (the rows trading places) tells a row; the
    /// pointer's own next move tells the row now under it (row C2: Ctrl+X acted on the row
    /// under a resting pointer, not on the keys' row). The card hears the pointer on arrival.
    #[test]
    fn only_the_pointers_own_motion_tells_a_row() {
        #[derive(Default)]
        struct Told {
            row: u32,
            card: u32,
        }
        let rows = |top: &'static str, under: &'static str| {
            let row = |key: &'static str| {
                let n = if key == "a" { 1 } else { 2 };
                el().key(key)
                    .size(100.0, 20.0)
                    .on_pointed(move |s: &mut Told| s.row = n)
            };
            col()
                .key("card")
                .on_hover(|s: &mut Told| s.card += 1)
                .child(row(top))
                .child(row(under))
        };
        let mut ui: Ui<Told> = Ui::new();
        let mut told = Told::default();
        let at = |ui: &mut Ui<Told>, x: f32, told: &mut Told| {
            let _ = ui.left(Some((x, 5.0)));
            let _ = ui.pointer_move(x, 5.0);
            for h in ui.arrived() {
                h(told);
            }
        };
        let _ = ui.commit(&rows("a", "b"), 100.0, 40.0);
        at(&mut ui, 10.0, &mut told);
        assert_eq!(
            (told.row, told.card),
            (0, 1),
            "arrived still: the card only"
        );
        at(&mut ui, 11.0, &mut told);
        assert_eq!((told.row, told.card), (1, 1), "moved onto a");
        // Drawn again with b where a was, the pointer still.
        let _ = ui.commit(&rows("b", "a"), 100.0, 40.0);
        let _ = ui.pointer_move(11.0, 5.0);
        for h in ui.rest() {
            h(&mut told);
        }
        at(&mut ui, 11.0, &mut told);
        assert_eq!(told.row, 1, "a still pointer tells b nothing");
        at(&mut ui, 12.0, &mut told);
        assert_eq!(told.row, 2, "its next move tells b");
        assert_eq!(told.card, 1, "the card was told once");
    }
}

#[cfg(test)]
mod hidden_tests {
    use crate::Ui;
    use crate::{col, el};

    #[test]
    fn what_is_faded_out_takes_no_pointer_and_what_is_under_it_does() {
        // A pill under a faded neighbour lying over it, as the island's pop-up under the pills
        // stepped back beside it.
        let view = |faded: f32| {
            el().size(200.0, 50.0)
                .child(el().size(200.0, 50.0).on_press(|s: &mut u32| *s = 1))
                .child(
                    col()
                        .layer()
                        .opacity(faded)
                        .child(el().size(200.0, 50.0).on_press(|s: &mut u32| *s = 2)),
                )
        };
        let press = |ui: &mut Ui<u32>| {
            ui.button_down(10.0, 10.0);
            let mut picked = 0;
            if let Some((h, _)) = ui.button_up(10.0, 10.0) {
                h(&mut picked);
            }
            picked
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view(1.0), 200.0, 50.0);
        assert_eq!(press(&mut ui), 2, "shown, the one on top takes it");
        let _ = ui.commit(&view(0.0), 200.0, 50.0);
        assert_eq!(
            press(&mut ui),
            1,
            "faded out, the press goes to what is under it"
        );
    }
}
