//! Scroll boxes (`El::scroll`): how far each is scrolled, view state kept across commits
//! (GPUI's scroll handles), moved by the wheel, a touchpad, the keys, or to keep a marked
//! element in view (`El::reveal`).

use kestrel_scene::Rect;

use crate::el::El;
use crate::id::Id;
use crate::layout::{Laid, lay_out_kept};
use crate::ui::Ui;

/// The scroll boxes' state.
#[derive(Default)]
pub(crate) struct Scroll {
    /// How far each scroll box (`El::scroll`) is scrolled, by its id: view state, kept
    /// across commits (GPUI's scroll handles).
    pub(crate) offsets: crate::layout::Offsets,
    /// The scroll boxes of the last commit, in paint order: id, box, farthest offset.
    scrollers: Vec<(Id, Rect, f32)>,
    /// The last scroll followed a hand directly (a touchpad's fingers, a dragged scrollbar):
    /// what glides (`El::glide`) moves at once, 1:1, until a wheel notch or a key scrolls.
    pub(crate) direct: bool,
}

impl<S> Ui<S> {
    /// Whether the scroll now under way follows a hand directly (a touchpad's pixels, a
    /// dragged scrollbar: true) or steps (a wheel's notches, keys: false). Set before the
    /// scroll's handler runs; what glides (`El::glide`) moves at once while it is true.
    pub fn set_direct(&mut self, direct: bool) {
        self.scroll.direct = direct;
    }

    /// The wheel over (`x`, `y`) moves the innermost scroll box there by `dy` pixels (positive:
    /// on down the content); `direct`: a touchpad's fingers, followed 1:1. True when it moved
    /// (commit again).
    pub fn scroll_view(&mut self, x: f32, y: f32, dy: f32, direct: bool) -> bool {
        self.scroll.direct = direct;
        let Some((id, _, max)) = self
            .scroll
            .scrollers
            .iter()
            .rev()
            .find(|(_, r, _)| r.contains(x, y))
            .copied()
        else {
            return false;
        };
        self.scroll_by(id, dy, max)
    }

    /// The keys move the view's first scroll box by `dy` pixels, or (`to_end`: `Some`) to its
    /// start or end. True when it moved.
    pub fn scroll_keys(&mut self, dy: f32, to_end: Option<bool>) -> bool {
        self.scroll.direct = false;
        let Some((id, _, max)) = self.scroll.scrollers.first().copied() else {
            return false;
        };
        match to_end {
            Some(end) => {
                let now = self.scroll.offsets.get(&id).copied().unwrap_or(0.0);
                let to = if end { max } else { 0.0 };
                self.scroll_by(id, to - now, max)
            }
            None => self.scroll_by(id, dy, max),
        }
    }

    fn scroll_by(&mut self, id: Id, dy: f32, max: f32) -> bool {
        let now = self.scroll.offsets.get(&id).copied().unwrap_or(0.0);
        let to = (now + dy).clamp(0.0, max);
        // KESTREL_TRACE: every scroll step, to find a scroll that moves where it should not.
        if kestrel_scene::tracing() {
            log::info!(
                "{:.1} scroll {}: {now:.1} + {dy:.1} -> {to:.1} (max {max:.1}, direct {})",
                kestrel_scene::trace_ms(),
                self.path(id),
                self.scroll.direct
            );
        }
        self.scroll.offsets.insert(id, to);
        to != now
    }

    /// `root` laid out in `width` × `height` with every scroll box at its offset: one scrolled
    /// past its content's end (the content shrank) comes back to it, and one holding an element
    /// to keep in view (`El::reveal`) moves just enough to show it; then the view is laid out
    /// again.
    pub(crate) fn lay_out_scrolled<'a>(
        &mut self,
        root: &'a El<S>,
        width: f32,
        height: f32,
    ) -> Vec<Laid<'a, S>> {
        let mut laid = lay_out_kept(root, width, height, &self.scroll.offsets, &mut self.layout);
        // Each scroll box and how far it can go; one scrolled past its content's end (the
        // content shrank) comes back to it, and the view is laid out again.
        let scrollers = |laid: &[Laid<'_, S>]| -> Vec<(Id, Rect, f32)> {
            laid.iter()
                .enumerate()
                .filter(|(_, l)| l.el.scroll.is_some())
                .map(|(i, l)| {
                    let content = laid
                        .iter()
                        .find(|c| c.parent == Some(i))
                        .map_or(0.0, |c| c.rect.h);
                    (l.id, l.rect, (content - l.rect.h).max(0.0))
                })
                .collect()
        };
        self.scroll.scrollers = scrollers(&laid);
        let mut clamped = false;
        for (id, _, max) in &self.scroll.scrollers {
            if let Some(o) = self.scroll.offsets.get_mut(id)
                && *o > *max
            {
                *o = *max;
                clamped = true;
            }
        }
        // Boxes put back to their end are laid out there first: the places `reveal` reads below
        // were at the old offset, and its move, added to the new one, missed (a list that
        // shrank and kept a row in view in the same commit showed the wrong rows).
        if clamped {
            laid = lay_out_kept(root, width, height, &self.scroll.offsets, &mut self.layout);
            self.scroll.scrollers = scrollers(&laid);
            clamped = false;
        }
        // An element to keep in view (`El::reveal`) partly out of its scroll box: the box
        // moves just enough to show it whole.
        for (n, l) in laid.iter().enumerate() {
            if !l.el.reveal {
                continue;
            }
            let mut up = l.parent;
            while let Some(p) = up {
                if laid[p].el.scroll.is_some() {
                    break;
                }
                up = laid[p].parent;
            }
            let Some(p) = up else { continue };
            let Some((id, view, max)) = self
                .scroll
                .scrollers
                .iter()
                .find(|(id, ..)| *id == laid[p].id)
                .copied()
            else {
                continue;
            };
            let r = laid[n].rect;
            let by = if r.y < view.y {
                r.y - view.y
            } else if r.y + r.h > view.y + view.h {
                (r.y + r.h - (view.y + view.h)).min(r.y - view.y)
            } else {
                0.0
            };
            if by != 0.0 && self.scroll_by(id, by, max) {
                clamped = true;
            }
        }
        if clamped {
            laid = lay_out_kept(root, width, height, &self.scroll.offsets, &mut self.layout);
            self.scroll.scrollers = scrollers(&laid);
        }
        laid
    }
}

#[cfg(test)]
mod scroll_tests {
    use crate::Ui;
    use crate::{col, el};

    fn list() -> crate::El<u32> {
        col().w_full().child(el().w_full().scroll(100.0).child(
            col().w_full().children(
                (0..6).map(|i| el().w_full().h(50.0).on_press(move |s: &mut u32| *s = i)),
            ),
        ))
    }

    #[test]
    fn a_scroll_box_moves_its_content_and_stops_at_its_end() {
        let mut ui: Ui<u32> = Ui::new();
        let v = list();
        let _ = ui.commit(&v, 200.0, 400.0);
        // The box is 100 tall over 300 of rows: it scrolls at most 200.
        assert!(ui.scroll_view(10.0, 10.0, 120.0, false));
        let _ = ui.commit(&v, 200.0, 400.0);
        assert!(ui.scroll_view(10.0, 10.0, 500.0, false));
        assert!(
            !ui.scroll_view(10.0, 10.0, 10.0, false),
            "already at the end"
        );
        let _ = ui.commit(&v, 200.0, 400.0);
        // Scrolled to the end: rows 4 and 5 show; a press at the box's top lands on row 4.
        ui.button_down(10.0, 10.0);
        let mut picked = 99;
        if let Some((h, _)) = ui.button_up(10.0, 10.0) {
            h(&mut picked);
        }
        assert_eq!(picked, 4);
        // Below the box nothing of the list can be pressed (row 5's place unscrolled is not it).
        ui.button_down(10.0, 150.0);
        assert!(ui.button_up(10.0, 150.0).is_none());
        // Back to the start by the keys.
        assert!(ui.scroll_keys(0.0, Some(false)));
    }
}

#[cfg(test)]
mod shrink_reveal_tests {
    use crate::Ui;
    use crate::{col, el};

    fn grid(rows: usize, marked: Option<usize>) -> crate::El<u32> {
        col()
            .w_full()
            .child(
                el().w_full()
                    .scroll(100.0)
                    .child(col().w_full().children((0..rows).map(|i| {
                        let r = el()
                            .w_full()
                            .h(50.0)
                            .on_press(move |s: &mut u32| *s = i as u32);
                        if Some(i) == marked { r.reveal() } else { r }
                    }))),
            )
    }

    /// The content shrinks under a scrolled box and a row is kept in view in the same commit:
    /// that row shows (bug hunt #7).
    #[test]
    fn reveal_after_the_content_shrank_shows_the_marked_row() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&grid(20, None), 200.0, 400.0);
        assert!(ui.scroll_view(10.0, 10.0, 900.0, false));
        let _ = ui.commit(&grid(20, None), 200.0, 400.0);
        // Now 6 rows (max offset 200), row 5 (250..300) kept in view.
        let _ = ui.commit(&grid(6, Some(5)), 200.0, 400.0);
        ui.button_down(10.0, 60.0);
        let mut picked = 99;
        if let Some((h, _)) = ui.button_up(10.0, 60.0) {
            h(&mut picked);
        }
        assert_eq!(picked, 5, "row 5 is the lower of the two rows shown");
    }
}

#[cfg(test)]
mod reveal_tests {
    use crate::Ui;
    use crate::{col, el};

    fn list(marked: usize) -> crate::El<u32> {
        col()
            .w_full()
            .child(
                el().w_full()
                    .scroll(100.0)
                    .child(col().w_full().children((0..6).map(|i| {
                        let row = el()
                            .w_full()
                            .h(50.0)
                            .on_press(move |s: &mut u32| *s = i as u32);
                        if i == marked { row.reveal() } else { row }
                    }))),
            )
    }

    fn pressed_at(ui: &mut Ui<u32>, y: f32) -> u32 {
        ui.button_down(10.0, y);
        let mut picked = 99;
        if let Some((h, _)) = ui.button_up(10.0, y) {
            h(&mut picked);
        }
        picked
    }

    #[test]
    fn a_marked_element_is_scrolled_into_view_just_enough() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&list(5), 200.0, 400.0);
        // Row 5 (250..300) shown at the bottom of the 100 px box: offset 200, rows 4 and 5.
        assert_eq!(pressed_at(&mut ui, 60.0), 5);
        // Marking row 1 brings it back in at the top (offset 50).
        let _ = ui.commit(&list(1), 200.0, 400.0);
        assert_eq!(pressed_at(&mut ui, 10.0), 1);
        // Row 2 is already in view: nothing moves.
        let _ = ui.commit(&list(2), 200.0, 400.0);
        assert_eq!(pressed_at(&mut ui, 10.0), 1);
    }
}
