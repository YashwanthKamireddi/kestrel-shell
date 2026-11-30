//! The pointer on a committed view: what it is over (hover), what is held (left, right and
//! middle presses), swipes, drags and the wheel's handlers. Hit tests use the boxes of the last
//! commit (`Ui::hit`) or what the render thread presents (`Ui::pointer_over`).

use kestrel_scene::{LayerId, Rect};

use crate::el::{Handler, ScrollHandler};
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
    /// Where the last press landed (surface coordinates) and which press it was: a ripple
    /// starts from there, again for every new press.
    pub(crate) pressed_at: (f32, f32),
    pub(crate) press_serial: u64,
    /// Held with the right button (a right click is down and up on the same element too).
    right_pressed: Option<Id>,
    /// Held with the middle button.
    middle_pressed: Option<Id>,
    /// Where the pointer last was (to tell what it has left).
    at: Option<(f32, f32)>,
    /// Where the pointer was before its last move (`left`), for `arrived`.
    came_from: Option<(f32, f32)>,
    /// A swipe (`El::on_swipe`) under way or played out.
    swipe: Option<Swipe>,
    /// A swipe moves the whole surface's card (`swipe_offset`), not the element: a banner is
    /// one card, and moving only its content inside it showed two cards, the inner one cut
    /// square at the outer one's edge.
    swipe_moves_surface: bool,
}

/// An element being swiped: where the press began, how far it has moved, and, once let go
/// past its threshold, where it flies to.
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

/// How an element is being swiped, for the commit (`Ui::swiped`).
pub(crate) struct Swiped {
    /// How far sideways it is moved now, when it moves itself (not the surface's card).
    pub(crate) dx: Option<f32>,
    /// It follows the pointer (not let go).
    pub(crate) follows: bool,
    /// Moved by a swipe: following the pointer, or let go flying out.
    pub(crate) moved: bool,
}

impl<S> Ui<S> {
    /// The pointer moved to (`x`, `y`), or left the surface (`None`): what the elements it has
    /// just left do (`El::on_leave`), to run with the state.
    pub fn left(&mut self, to: Option<(f32, f32)>) -> Vec<Handler<S>> {
        let from = std::mem::replace(&mut self.pointer.at, to);
        self.pointer.came_from = from;
        let Some((fx, fy)) = from else {
            return Vec::new();
        };
        self.targets
            .iter()
            .filter(|t| t.rect.contains(fx, fy) && !to.is_some_and(|(x, y)| t.rect.contains(x, y)))
            .filter_map(|t| t.leave.clone())
            .collect()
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
    /// let go, flying out); none while nothing is swiped.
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

    /// The topmost element the pointer can land on at (`x`, `y`). Boxes are those of the last
    /// commit; a surface on the render thread passes what is presented instead
    /// (`pointer_over`), so a click during motion lands on what is seen.
    pub fn hit(&self, x: f32, y: f32) -> Option<Id> {
        self.targets
            .iter()
            .rev()
            .find(|t| t.rect.contains(x, y))
            .map(|t| t.id)
    }

    /// The interactive element a presented layer belongs to: the layer's own element, or the
    /// nearest interactive one around it (a label inside a button is the button).
    pub fn target_of(&self, layer: LayerId) -> Option<Id> {
        let mut at = Some(self.placed.iter().find(|p| p.layer == layer)?.id);
        while let Some(a) = at {
            if self.targets.iter().any(|t| t.id == a) {
                return Some(a);
            }
            at = self.mounted.get(&a).and_then(|m| m.up);
        }
        None
    }

    /// The pointer is over the presented `layer` (the render thread's hit test: what is on
    /// screen now, mid-animation included). True when what it is over changed.
    pub fn pointer_over(&mut self, layer: Option<LayerId>) -> bool {
        let now = layer.and_then(|l| self.target_of(l));
        self.hover(now)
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

    /// What the elements the pointer has just come into do (`El::on_hover`), after `left`: every
    /// one whose box it entered, its parents too (as the web's `mouseenter`, the twin of
    /// `left`). Asking only the element the pointer is over, a card whose own child was under
    /// the pointer (a slider) never heard the pointer arrive.
    pub fn arrived(&self) -> Vec<Handler<S>> {
        let Some((x, y)) = self.pointer.at else {
            return Vec::new();
        };
        let from = self.pointer.came_from;
        self.targets
            .iter()
            .filter(|t| {
                t.rect.contains(x, y) && !from.is_some_and(|(fx, fy)| t.rect.contains(fx, fy))
            })
            .filter_map(|t| t.hover.clone())
            .collect()
    }

    /// What the element the pointer is over does when the pointer arrives (`El::on_hover`):
    /// asked after `pointer_move` says what it is over changed.
    pub fn hover_handler(&self) -> Option<Handler<S>> {
        let over = self.pointer.hovered?;
        self.targets
            .iter()
            .find(|t| t.id == over)
            .and_then(|t| t.hover.clone())
    }

    /// After a commit: what the pointer rests on now, if the view moved under it (a list
    /// scrolled under a still pointer marks the row now there, as iced's `on_enter` did). The
    /// handler of the element newly under it, if it has one.
    pub fn rehover(&mut self) -> Option<Handler<S>> {
        let (x, y) = self.pointer.at?;
        let now = self.hit(x, y);
        if !self.hover(now) {
            return None;
        }
        self.hover_handler()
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
        self.pointer.pressed_at = (x, y);
        self.pointer.press_serial += 1;
        self.pointer.pressed.is_some()
    }

    /// The button came up at (`x`, `y`): a click when it is still over the element it went
    /// down on (as on every platform: moving off before letting go cancels). The handler to run
    /// with the state, and the element's box (a panel opens under the button pressed); then
    /// commit again.
    pub fn button_up(&mut self, x: f32, y: f32) -> Option<(Handler<S>, Rect)> {
        self.typing.selecting = false;
        // A swipe let go: past its threshold it flies out and its handler runs; short of it, it
        // springs back. Either way no tap.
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
    /// and how far along its width (`x`) is, 0 to 1. Call on the press and on every move. A
    /// drag is the hand moving things directly: what glides follows it at once (`set_direct`).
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
        self.scroll.direct = true;
        let f = if len > 0.0 {
            ((at - from) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Some((h, f, rect))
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

    /// How element `id` is being swiped, if it is.
    pub(crate) fn swiped(&self, id: Id) -> Option<Swiped> {
        let s = self.pointer.swipe.as_ref().filter(|s| s.id == id)?;
        Some(Swiped {
            dx: (!self.pointer.swipe_moves_surface).then(|| s.gone.unwrap_or(s.dx)),
            follows: s.moving && s.gone.is_none(),
            moved: s.moving || s.gone.is_some(),
        })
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
        // Moved a little sideways and let go: no tap, it springs back.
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
