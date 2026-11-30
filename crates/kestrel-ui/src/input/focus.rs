//! The keyboard's place (rune `runtime/input/focus.rs`): an element that can be pressed or
//! stepped, moved along in reading order, kept across commits, handed to a neighbour when its
//! element goes (docs/DESIGN.md, Keyboard).

use kestrel_scene::Rect;

use crate::el::{Handler, ScrollHandler};
use crate::id::Id;
use crate::ui::{Target, Ui};

/// Where the keyboard is.
#[derive(Default)]
pub(crate) struct Focus {
    /// The element the keyboard is on.
    on: Option<Id>,
}

impl<S> Ui<S> {
    /// The keyboard takes the first element that can be pressed (leftmost, then topmost).
    /// True when there is one.
    pub fn focus_first(&mut self) -> bool {
        self.focus.on = self
            .pressable()
            .min_by(|a, b| order(a.rect, b.rect))
            .map(|t| t.id);
        self.focus.on.is_some()
    }

    /// The keyboard moves to the next element that can be pressed `forward` (right) or back
    /// (left) on screen, as GNOME's and KDE's panels move along with the arrows. At the end it
    /// stays. True when it moved.
    pub fn focus_step(&mut self, forward: bool) -> bool {
        let Some(at) = self.focus_rect() else {
            return self.focus_first();
        };
        let beyond = |r: Rect| {
            let o = order(r, at);
            if forward { o.is_gt() } else { o.is_lt() }
        };
        let next = self.pressable().filter(|t| beyond(t.rect)).min_by(|a, b| {
            let o = order(a.rect, b.rect);
            if forward { o } else { o.reverse() }
        });
        match next.map(|t| t.id) {
            Some(p) => {
                self.focus.on = Some(p);
                true
            }
            None => false,
        }
    }

    /// Tab (`forward`) or Shift+Tab: the next control in reading order, as GTK and macOS
    /// move: row by row from the top, left to right in a row (a grid went down its columns).
    /// At the end it stays. True when it moved.
    pub fn focus_tab(&mut self, forward: bool) -> bool {
        let Some(at) = self.focus_rect() else {
            return self.focus_first();
        };
        let next = self
            .pressable()
            .filter(|t| {
                let o = reading(t.rect, at);
                if forward { o.is_gt() } else { o.is_lt() }
            })
            .min_by(|a, b| {
                let o = reading(a.rect, b.rect);
                if forward { o } else { o.reverse() }
            })
            .map(|t| t.id);
        self.go_to(next)
    }

    /// An arrow: the nearest control that way (`dx`, `dy`: one of them ±1), as the W3C
    /// spatial navigation and GTK's arrow focus choose: of those wholly past this one's edge
    /// in that direction, the least distance along it plus twice the distance across it (a
    /// control in line wins over a nearer one off to the side). At the edge it stays.
    pub fn focus_move(&mut self, dx: i8, dy: i8) -> bool {
        let Some(at) = self.focus_rect() else {
            return self.focus_first();
        };
        let (cx, cy) = (at.x + at.w / 2.0, at.y + at.h / 2.0);
        let score = |r: Rect| -> Option<f32> {
            let (rx, ry) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            // Along: from this one's edge to the other's near edge, which must be beyond it.
            let (along, across) = match (dx, dy) {
                (1, _) => (r.x - (at.x + at.w), (ry - cy).abs()),
                (-1, _) => (at.x - (r.x + r.w), (ry - cy).abs()),
                (_, 1) => (r.y - (at.y + at.h), (rx - cx).abs()),
                _ => (at.y - (r.y + r.h), (rx - cx).abs()),
            };
            (along > -0.5).then_some(along.max(0.0) + 2.0 * across)
        };
        let next = self
            .pressable()
            .filter_map(|t| score(t.rect).map(|s| (s, t.id)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id);
        self.go_to(next)
    }

    /// The keyboard on `to`, if anything; true when it went.
    fn go_to(&mut self, to: Option<Id>) -> bool {
        match to {
            Some(p) => {
                self.focus.on = Some(p);
                true
            }
            None => false,
        }
    }

    /// The keyboard leaves (Esc, a click): nothing is lit.
    pub fn focus_clear(&mut self) {
        self.focus.on = None;
    }

    /// Enter or Space: the handler of the element the keyboard is on, and its box.
    pub fn activate(&self) -> Option<(Handler<S>, Rect)> {
        self.focus_target()
            .and_then(|t| t.press.clone().map(|h| (h, t.rect)))
    }

    /// What the keyboard is on does on a right click (its menu, its other action), and its
    /// box: the Menu key and Shift+F10 open it, as on Windows, GTK and in WAI-ARIA, so nothing
    /// is reached by the pointer alone.
    pub fn context(&self) -> Option<(Handler<S>, Rect)> {
        self.focus_target()
            .and_then(|t| t.right.clone().map(|h| (h, t.rect)))
    }

    /// Where the keyboard is, if anywhere (`path` reads it).
    pub fn focused(&self) -> Option<Id> {
        self.focus.on
    }

    /// The step handler of what the keyboard is on (`El::on_adjust`), if it can be stepped.
    pub fn adjust(&self) -> Option<ScrollHandler<S>> {
        self.focus_target().and_then(|t| t.adjust.clone())
    }

    /// The target the keyboard is on.
    fn focus_target(&self) -> Option<&Target<S>> {
        let f = self.focus.on?;
        self.targets.iter().find(|t| t.id == f)
    }

    /// What the keyboard can reach: what can be pressed or stepped (`El::on_adjust`).
    fn pressable(&self) -> impl Iterator<Item = &Target<S>> {
        self.targets
            .iter()
            .filter(|t| t.press.is_some() || t.adjust.is_some())
    }

    /// The control that takes the keyboard when the one it was on (at `at`) went, as GNOME's
    /// and macOS's lists do (docs/DESIGN.md, Keyboard): one of the same kind (its size) at or
    /// after its place (the next row, moved up into it), else the nearest before it (it was the
    /// last); none of its kind: nowhere.
    fn keep_focus(&self, at: Rect) -> Option<Id> {
        let near = |a: f32, b: f32| (a - b).abs() <= b.max(1.0) * 0.1;
        let kind: Vec<&Target<S>> = self
            .pressable()
            .filter(|t| near(t.rect.w, at.w) && near(t.rect.h, at.h))
            .collect();
        let after = kind
            .iter()
            .filter(|t| order(t.rect, at).is_ge())
            .min_by(|a, b| order(a.rect, b.rect));
        let before = || {
            kind.iter()
                .filter(|t| order(t.rect, at).is_lt())
                .max_by(|a, b| order(a.rect, b.rect))
        };
        after.or_else(before).map(|t| t.id)
    }

    // --- For the commit ----------------------------------------------------------------------

    /// The box of the element the keyboard is on (among the last commit's targets).
    pub(crate) fn focus_rect(&self) -> Option<Rect> {
        self.focus_target().map(|t| t.rect)
    }

    /// Whether the keyboard is on element `id`.
    pub(crate) fn is_keyed(&self, id: Id) -> bool {
        self.focus.on == Some(id)
    }

    /// After the commit's targets are in: the keyboard stays on what it can still reach
    /// (`pressable`: pressed or stepped), else goes to the neighbour of where it was (`was`).
    /// Only pressable ones kept it, so a slider (stepped, never pressed) lost the keyboard at
    /// the commit after its first arrow step.
    pub(crate) fn settle_focus(&mut self, was: Option<Rect>) {
        if self
            .focus
            .on
            .is_some_and(|f| !self.pressable().any(|t| t.id == f))
        {
            self.focus.on = was.and_then(|at| self.keep_focus(at));
        }
    }
}

/// Reading order on screen: by the centre's x, then by its y.
/// Reading order: `a` and `b` share a row when they overlap by half the shorter one's height
/// (a row of tiles, a label beside its switch); rows from the top, then left to right.
fn reading(a: Rect, b: Rect) -> std::cmp::Ordering {
    let overlap = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if overlap >= a.h.min(b.h) / 2.0 {
        (a.x + a.w / 2.0).total_cmp(&(b.x + b.w / 2.0))
    } else {
        (a.y + a.h / 2.0).total_cmp(&(b.y + b.h / 2.0))
    }
}

fn order(a: Rect, b: Rect) -> std::cmp::Ordering {
    let (ax, bx) = (a.x + a.w / 2.0, b.x + b.w / 2.0);
    let (ay, by) = (a.y + a.h / 2.0, b.y + b.h / 2.0);
    ax.total_cmp(&bx).then(ay.total_cmp(&by))
}

#[cfg(test)]
mod grid_tests {
    use crate::Ui;
    use crate::{col, el, row};

    /// Two rows of two 100x40 tiles, keyed a b / c d.
    fn grid() -> crate::El<u32> {
        let tile = |k: &'static str| el().key(k).size(100.0, 40.0).on_press(|_: &mut u32| {});
        col()
            .size(200.0, 80.0)
            .child(row().child(tile("a")).child(tile("b")))
            .child(row().child(tile("c")).child(tile("d")))
    }

    fn on(ui: &Ui<u32>) -> String {
        ui.focused().map(|f| ui.path(f)).unwrap_or_default()
    }

    #[test]
    fn tab_reads_rows_and_arrows_go_their_way() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&grid(), 200.0, 80.0);
        assert!(ui.focus_first());
        assert!(on(&ui).ends_with("/a"));
        assert!(ui.focus_tab(true));
        assert!(
            on(&ui).ends_with("/b"),
            "Tab goes along the row: {}",
            on(&ui)
        );
        assert!(ui.focus_tab(true));
        assert!(on(&ui).ends_with("/c"), "then the next row: {}", on(&ui));
        assert!(ui.focus_move(0, -1));
        assert!(on(&ui).ends_with("/a"), "up from c is a: {}", on(&ui));
        assert!(ui.focus_move(1, 0));
        assert!(on(&ui).ends_with("/b"));
        assert!(ui.focus_move(0, 1));
        assert!(on(&ui).ends_with("/d"));
        assert!(!ui.focus_move(1, 0), "the right edge stays");
    }
}

#[cfg(test)]
mod context_tests {
    use crate::Ui;
    use crate::{col, el};

    /// What a right click does is reached from the keyboard too (the Menu key, Shift+F10): a
    /// tray app's menu, a window's rules.
    #[test]
    fn the_keyboard_reaches_a_right_click() {
        let mut ui: Ui<u32> = Ui::new();
        let v = col().child(
            el().w(40.0)
                .h(20.0)
                .on_press(|s: &mut u32| *s = 1)
                .on_right_press(|s: &mut u32| *s = 2),
        );
        let _ = ui.commit(&v, 100.0, 40.0);
        assert!(ui.context().is_none(), "nothing focused, nothing opened");
        assert!(ui.focus_first());
        let mut s = 0;
        if let Some((h, _)) = ui.context() {
            h(&mut s);
        }
        assert_eq!(s, 2, "its right click ran");
    }
}

#[cfg(test)]
mod focus_tests {
    use crate::Ui;
    use crate::{col, el};

    /// A list of `rows` keyed rows of one size, pressable.
    fn list(rows: &[&str]) -> crate::El<u32> {
        let mut c = col().size(200.0, 200.0);
        for r in rows {
            c = c.child(el().key(*r).size(200.0, 30.0).on_press(|_: &mut u32| {}));
        }
        c
    }

    /// The row with the keyboard removed: the next row takes it; the last removed: the one
    /// before (docs/DESIGN.md, Keyboard).
    #[test]
    fn a_removed_rows_keyboard_goes_to_its_neighbour() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&list(&["a", "b", "c"]), 200.0, 200.0);
        ui.focus_first();
        assert!(ui.focus_step(true));
        let at = |ui: &Ui<u32>| ui.focused().map(|f| ui.path(f));
        assert!(at(&ui).is_some_and(|f| f.ends_with("/b")));
        let _ = ui.commit(&list(&["a", "c"]), 200.0, 200.0);
        assert!(at(&ui).is_some_and(|f| f.ends_with("/c")), "{:?}", at(&ui));
        let _ = ui.commit(&list(&["a"]), 200.0, 200.0);
        assert!(at(&ui).is_some_and(|f| f.ends_with("/a")), "{:?}", at(&ui));
        let _ = ui.commit(&list(&[]), 200.0, 200.0);
        assert!(ui.focused().is_none());
    }

    /// A slider (stepped by the arrows, never pressed) keeps the keyboard across commits.
    #[test]
    fn a_stepped_element_keeps_the_keyboard() {
        let view = || {
            col().size(200.0, 100.0).child(
                el().key("slider")
                    .size(100.0, 20.0)
                    .on_adjust(|_: &mut u32, _| {}),
            )
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view(), 200.0, 100.0);
        assert!(ui.focus_first(), "the slider can take the keyboard");
        let _ = ui.commit(&view(), 200.0, 100.0);
        assert!(
            ui.focused().is_some_and(|f| ui.path(f).ends_with("slider")),
            "still on the slider after a commit: {:?}",
            ui.focused().map(|f| ui.path(f))
        );
    }
}
