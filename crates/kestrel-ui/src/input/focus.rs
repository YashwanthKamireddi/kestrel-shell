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
    /// What the keyboard can reach (pressed or stepped) and its whole box: also what a scroll
    /// box has scrolled out of view, so Tab and the arrows go on down a long page as GTK's and
    /// a browser's do (only what showed could be reached: Tab stopped at a page's fold).
    /// With each, its focus group (`El::focus_group`: the laid index of the group around it
    /// plus one, 0 for none), which Tab reads in tree order before reading order.
    pub(crate) reach: Vec<(Id, Rect, usize)>,
    /// The text fields shown, with their focus groups (`Ui::field_tab` stays in one).
    pub(crate) fields: Vec<(Id, Rect, usize)>,
    /// The keyboard moved: the next layout scrolls its place into view (`lay_out_scrolled`).
    pub(crate) reveal: bool,
    /// Type to find: the letters typed so far and when the last came (`find_typed`).
    find: Option<(String, std::time::Instant)>,
    /// Where the keyboard may go (`Ui::scope_focus`): only what lies in this box is reached
    /// (none: anywhere). A surface showing a sheet over others (the bar with the panel hung
    /// from it) keeps the keyboard in the sheet.
    pub(crate) scope: Option<Rect>,
}

/// Letters typed this close together are one word to find (`Ui::find_typed`): the pause after
/// which a letter starts a new one, as GTK's, Windows' and macOS's list type-ahead time it.
const FIND_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

/// Type to find's choice among `n` things in order, the keyboard on `at`: the first whose
/// words start with `typed` (`starts(i, needle)`, the needle in lower case), from `at` on and
/// round past the end, as Things' Type Travel and GNOME's and Windows' lists jump. A fresh
/// letter (or the same one typed again, "ww" with nothing starting so) goes on to the next
/// thing with it after `at`; more letters stay on `at` while it still fits.
pub fn find_next(
    n: usize,
    at: Option<usize>,
    typed: &str,
    starts: impl Fn(usize, &str) -> bool,
) -> Option<usize> {
    if n == 0 || typed.is_empty() {
        return None;
    }
    let mut needle = typed.to_lowercase();
    let mut chars = needle.chars();
    let first = chars.next()?;
    let same = chars.all(|c| c == first);
    if same && needle.chars().count() > 1 && !(0..n).any(|i| starts(i, &needle)) {
        needle = first.to_string();
    }
    let from = match at {
        Some(i) if needle.chars().count() == 1 => i + 1,
        Some(i) => i,
        None => 0,
    };
    (0..n).map(|k| (from + k) % n).find(|&i| starts(i, &needle))
}

impl<S> Ui<S> {
    /// The keyboard stays in `scope` (none: anywhere) from the next commit: what lies outside
    /// it is not reached by Tab, the arrows or a first field. True when it changed.
    pub fn scope_focus(&mut self, scope: Option<Rect>) -> bool {
        let changed = self.focus.scope != scope;
        self.focus.scope = scope;
        changed
    }

    /// The keyboard takes the first element that can be pressed (leftmost, then topmost).
    /// True when there is one.
    pub fn focus_first(&mut self) -> bool {
        let first = self.pressable().min_by(|a, b| order(a.1, b.1)).map(|t| t.0);
        self.go_to(first)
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
        let next = self.pressable().filter(|t| beyond(t.1)).min_by(|a, b| {
            let o = order(a.1, b.1);
            if forward { o } else { o.reverse() }
        });
        self.go_to(next.map(|t| t.0))
    }

    /// The keyboard takes the first control in reading order (the top line, its leftmost):
    /// where Tab starts in a column of rows, whose leftmost control may sit far down it (a
    /// row's leading button). True when there is one.
    fn focus_reading_first(&mut self) -> bool {
        let first = self
            .focus
            .reach
            .iter()
            .min_by(|a, b| tab_order((a.1, a.2), (b.1, b.2)))
            .map(|t| t.0);
        self.go_to(first)
    }

    /// Tab (`forward`) or Shift+Tab: the next control in reading order, as GTK and macOS
    /// move: row by row from the top, left to right in a row (a grid went down its columns).
    /// At the end it stays. True when it moved.
    /// A window's columns marked as focus groups (`El::focus_group`: a sidebar, a page) are
    /// read one after the other, as GTK's containers chain focus (rows side by side in two
    /// columns were read across both).
    pub fn focus_tab(&mut self, forward: bool) -> bool {
        let Some(f) = self.focus.on else {
            return self.focus_reading_first();
        };
        let Some(at) = self
            .focus
            .reach
            .iter()
            .find(|t| t.0 == f)
            .map(|t| (t.1, t.2))
        else {
            return self.focus_reading_first();
        };
        let next = self
            .focus
            .reach
            .iter()
            .filter(|t| {
                let o = tab_order((t.1, t.2), at);
                if forward { o.is_gt() } else { o.is_lt() }
            })
            .min_by(|a, b| {
                let o = tab_order((a.1, a.2), (b.1, b.2));
                if forward { o } else { o.reverse() }
            })
            .map(|t| t.0);
        self.go_to(next)
    }

    /// An arrow: the nearest control that way (`dx`, `dy`: one of them ±1), as the W3C
    /// spatial navigation and GTK's arrow focus choose: of those wholly past this one's edge
    /// in that direction, the least distance along it plus twice the distance across it (a
    /// control in line wins over a nearer one off to the side). At the edge it stays.
    pub fn focus_move(&mut self, dx: i8, dy: i8) -> bool {
        let Some(at) = self.focus_rect() else {
            // Down or up into a column starts at its top, as Tab does; sideways, at its left.
            return if dy != 0 {
                self.focus_reading_first()
            } else {
                self.focus_first()
            };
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
            .filter_map(|t| score(t.1).map(|s| (s, t.0)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id);
        self.go_to(next)
    }

    /// The keyboard on `to`, if anything (scrolled into view at the next layout); true when
    /// it went.
    fn go_to(&mut self, to: Option<Id>) -> bool {
        match to {
            Some(p) => {
                self.focus.on = Some(p);
                self.focus.reveal = true;
                true
            }
            None => false,
        }
    }

    /// A printable `text` typed with no field to take it: the letters typed so far, `text`
    /// added to those that came within `FIND_PAUSE` (`find_next` reads them).
    pub fn find_typed(&mut self, text: &str) -> String {
        let now = std::time::Instant::now();
        let mut word = match self.focus.find.take() {
            Some((w, at)) if now.duration_since(at) <= FIND_PAUSE => w,
            _ => String::new(),
        };
        word.push_str(text);
        self.focus.find = Some((word.clone(), now));
        word
    }

    /// Type to find on what the keyboard can reach: it goes to the first control, in Tab's
    /// order from where it is, whose words start with `typed` (`find_next`); a control's words
    /// are the first text drawn inside it that is not an icon's glyph. True when it moved.
    pub fn focus_find(&mut self, typed: &str) -> bool {
        let mut list: Vec<(Id, Rect, usize)> = self.focus.reach.clone();
        list.sort_by(|a, b| tab_order((a.1, a.2), (b.1, b.2)));
        let labels = self.labels(&list);
        let at = self
            .focus
            .on
            .and_then(|f| list.iter().position(|t| t.0 == f));
        let next = find_next(list.len(), at, typed, |i, needle| {
            labels[i]
                .as_deref()
                .is_some_and(|l| l.to_lowercase().starts_with(needle))
        });
        self.go_to(next.map(|i| list[i].0))
    }

    /// Each of `list`'s controls' words: the first text drawn inside it (in the tree's order)
    /// that does not start with an icon's glyph (the icon fonts' private-use characters).
    fn labels(&self, list: &[(Id, Rect, usize)]) -> Vec<Option<String>> {
        let mut out: Vec<Option<String>> = vec![None; list.len()];
        let index: rustc_hash::FxHashMap<Id, usize> =
            list.iter().enumerate().map(|(i, t)| (t.0, i)).collect();
        for p in &self.placed {
            let Some(run) = self.mounted.get(&p.id).and_then(|m| m.look.text()) else {
                continue;
            };
            let words = run.text.trim_start();
            if words.chars().next().is_none_or(is_glyph) {
                continue;
            }
            // The nearest control it is inside.
            let mut up = Some(p.id);
            while let Some(id) = up {
                if let Some(&i) = index.get(&id) {
                    if out[i].is_none() {
                        out[i] = Some(words.to_string());
                    }
                    break;
                }
                up = self.mounted.get(&id).and_then(|m| m.up);
            }
        }
        out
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

    /// What the keyboard is on does on Delete (`El::on_delete`), and its box.
    pub fn delete(&self) -> Option<(Handler<S>, Rect)> {
        self.focus_target()
            .and_then(|t| t.delete.clone().map(|h| (h, t.rect)))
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

    /// What the keyboard can reach: what can be pressed or stepped (`El::on_adjust`), with
    /// its whole box, scrolled out of view or not (`Focus::reach`).
    fn pressable(&self) -> impl Iterator<Item = (Id, Rect)> + '_ {
        self.focus.reach.iter().map(|t| (t.0, t.1))
    }

    /// The control that takes the keyboard when the one it was on (at `at`) went, as GNOME's
    /// and macOS's lists do (docs/DESIGN.md, Keyboard): one of the same kind (its size) at or
    /// after its place (the next row, moved up into it), else the nearest before it (it was the
    /// last); none of its kind: nowhere.
    fn keep_focus(&self, at: Rect) -> Option<Id> {
        let near = |a: f32, b: f32| (a - b).abs() <= b.max(1.0) * 0.1;
        let kind: Vec<(Id, Rect)> = self
            .pressable()
            .filter(|t| near(t.1.w, at.w) && near(t.1.h, at.h))
            .collect();
        let after = kind
            .iter()
            .filter(|t| order(t.1, at).is_ge())
            .min_by(|a, b| order(a.1, b.1));
        let before = || {
            kind.iter()
                .filter(|t| order(t.1, at).is_lt())
                .max_by(|a, b| order(a.1, b.1))
        };
        after.or_else(before).map(|t| t.0)
    }

    // --- For the commit ----------------------------------------------------------------------

    /// The whole box of the element the keyboard is on (as the last commit laid it out).
    pub(crate) fn focus_rect(&self) -> Option<Rect> {
        let f = self.focus.on?;
        self.pressable().find(|t| t.0 == f).map(|t| t.1)
    }

    /// The element to scroll into view at this layout: the keyboard's place, once after it
    /// moved (a wheel scrolling it out of view later leaves it there).
    pub(crate) fn take_reveal(&mut self) -> Option<Id> {
        std::mem::take(&mut self.focus.reveal)
            .then_some(self.focus.on)
            .flatten()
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
            .is_some_and(|f| !self.pressable().any(|t| t.0 == f))
        {
            self.focus.on = was.and_then(|at| self.keep_focus(at));
        }
    }
}

/// Whether `c` is an icon font's glyph (Unicode's private-use areas), not a word's letter.
fn is_glyph(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}')
}

/// Reading order on screen: by the centre's x, then by its y.
/// Reading order: `a` and `b` share a row when they overlap by half the shorter one's height
/// (a row of tiles, a label beside its switch); rows from the top, then left to right.
pub(crate) fn reading(a: Rect, b: Rect) -> std::cmp::Ordering {
    let overlap = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if overlap >= a.h.min(b.h) / 2.0 {
        (a.x + a.w / 2.0).total_cmp(&(b.x + b.w / 2.0))
    } else {
        (a.y + a.h / 2.0).total_cmp(&(b.y + b.h / 2.0))
    }
}

/// Tab's order: by focus group in tree order, then by reading order inside it.
fn tab_order(a: (Rect, usize), b: (Rect, usize)) -> std::cmp::Ordering {
    a.1.cmp(&b.1).then_with(|| reading(a.0, b.0))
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

#[cfg(test)]
mod reach_tests {
    use crate::Ui;
    use crate::{col, el, row};

    fn on(ui: &Ui<u32>) -> String {
        ui.focused().map(|f| ui.path(f)).unwrap_or_default()
    }

    /// Tab goes on past a scroll box's fold, and the box scrolls to show where it went (it
    /// stopped at the last row in view: a long Settings page could not be reached).
    #[test]
    fn tab_reaches_rows_scrolled_out_and_scrolls_to_them() {
        let v = col()
            .w_full()
            .child(
                el().w_full()
                    .scroll(100.0)
                    .child(col().w_full().children((0..10).map(|i| {
                        el().key(format!("r{i}"))
                            .w_full()
                            .h(50.0)
                            .on_press(move |s: &mut u32| *s = i)
                    }))),
            );
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&v, 200.0, 400.0);
        assert!(ui.focus_tab(true));
        for _ in 0..4 {
            assert!(ui.focus_tab(true), "past the fold: {}", on(&ui));
            let _ = ui.commit(&v, 200.0, 400.0);
        }
        assert!(on(&ui).ends_with("/r4"), "{}", on(&ui));
        // Scrolled just enough to show r4 whole (200..250 in the list, the box 150..250): a
        // press 60 down the box lands on r4, not r1.
        ui.button_down(10.0, 60.0);
        let mut got = 99;
        if let Some((h, _)) = ui.button_up(10.0, 60.0) {
            h(&mut got);
        }
        assert_eq!(got, 4);
    }

    /// Tab in a field goes to the next field of its own focus group (a form's), never to one
    /// in another (a window's search beside its page).
    #[test]
    fn tab_goes_field_to_field_within_its_group() {
        let f = |k: &'static str| {
            el().key(k).size(80.0, 20.0).child(crate::field(
                "",
                crate::TextRun::new("", 12.0, 400),
                "",
                crate::FieldLook {
                    text: [1.0; 4],
                    placeholder: [1.0; 4],
                    caret: [1.0; 4],
                    selection: [1.0; 4],
                },
                |_: &mut u32, _| {},
            ))
        };
        let v = row()
            .child(col().focus_group().child(f("search")))
            .child(col().focus_group().child(f("a")).child(f("b")));
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&v, 200.0, 100.0);
        assert!(ui.focus_field(), "the search takes the keyboard");
        assert!(!ui.field_tab(true), "nothing after the search in its group");
        ui.field_leave();
        assert!(!ui.field_focused());
        // A press on the form's first field, then Tab: its second.
        ui.button_down(100.0, 10.0);
        let _ = ui.button_up(100.0, 10.0);
        assert!(ui.field_focused());
        assert!(ui.field_tab(true), "a to b");
        assert!(!ui.field_tab(true), "b is the last");
        assert!(ui.field_tab(false), "back to a");
    }

    /// Focus groups: Tab finishes the first column before the second, though their rows sit
    /// side by side.
    #[test]
    fn tab_reads_one_focus_group_before_the_next() {
        let cell = |k: &'static str| el().key(k).size(80.0, 30.0).on_press(|_: &mut u32| {});
        let v = row()
            .child(col().focus_group().child(cell("a1")).child(cell("a2")))
            .child(col().focus_group().child(cell("b1")).child(cell("b2")));
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&v, 200.0, 100.0);
        let mut seen = Vec::new();
        assert!(ui.focus_tab(true));
        seen.push(on(&ui));
        while ui.focus_tab(true) {
            seen.push(on(&ui));
        }
        let names: Vec<&str> = seen
            .iter()
            .map(|p| p.rsplit('/').next().unwrap_or(""))
            .collect();
        assert_eq!(names, ["a1", "a2", "b1", "b2"]);
    }
}
