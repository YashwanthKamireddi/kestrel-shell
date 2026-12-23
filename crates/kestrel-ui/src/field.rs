//! A text field (iced's `text_input`, GTK's GtkText): the text is the app's (it comes in with
//! the view and goes out through `on_change`), the caret, the selection and which field has the
//! keyboard are the core's view state (`Ui`). The caret and the selection are children the
//! commit places by measuring the text before them, so they sit exactly where it is drawn.

use std::rc::Rc;

use kestrel_scene::text::TextRun;

use crate::el::{El, Handler, el, text};

/// What a change of a field's text does: run with the new text.
pub type InputHandler<S> = Rc<dyn Fn(&mut S, String)>;

/// A field's text and what it does (`El::input`).
pub struct Input<S> {
    pub(crate) value: String,
    /// How its text is set (its words replaced by each prefix to place the caret).
    pub(crate) run: TextRun,
    pub(crate) change: InputHandler<S>,
    pub(crate) submit: Option<Handler<S>>,
    /// What Space does instead of typing a space (`on_space`).
    pub(crate) space: Option<Handler<S>>,
    /// What Delete does instead of deleting in the field (`on_field_delete`).
    pub(crate) delete: Option<Handler<S>>,
    /// Shown as dots (a password).
    pub(crate) secret: bool,
    /// Enter with Shift or Ctrl held goes to what the field is in, not to `submit`
    /// (`held_enter_to_panel`).
    pub(crate) held: bool,
}

impl<S> Clone for Input<S> {
    fn clone(&self) -> Self {
        Input {
            value: self.value.clone(),
            run: self.run.clone(),
            change: self.change.clone(),
            submit: self.submit.clone(),
            space: self.space.clone(),
            delete: self.delete.clone(),
            secret: self.secret,
            held: self.held,
        }
    }
}

impl<S> Input<S> {
    /// What the field shows: its text, or a dot for each character of a secret.
    pub(crate) fn shown(&self) -> String {
        if self.secret {
            "•".repeat(self.value.chars().count())
        } else {
            self.value.clone()
        }
    }
}

/// The colours a field draws with (straight RGBA).
#[derive(Clone, Copy, Debug)]
pub struct FieldLook {
    pub text: [f32; 4],
    /// The words shown while it is empty.
    pub placeholder: [f32; 4],
    pub caret: [f32; 4],
    pub selection: [f32; 4],
}

/// A one-line text field showing `value` set as `run` (its text ignored), `placeholder` while
/// empty; typing, deleting and pasting call `change` with the new text. Size it as any box
/// (its text never widens it: give it a width, or grow it); text longer than the box is
/// clipped to it and scrolled sideways to keep the caret in view. `on_submit` for Enter.
pub fn field<S>(
    value: &str,
    run: TextRun,
    placeholder: &str,
    look: FieldLook,
    change: impl Fn(&mut S, String) + 'static,
) -> El<S> {
    make(value, run, placeholder, look, change, false)
}

/// `field` for a secret (a password): its text shown as dots, the caret among them.
pub fn secret_field<S>(
    value: &str,
    run: TextRun,
    placeholder: &str,
    look: FieldLook,
    change: impl Fn(&mut S, String) + 'static,
) -> El<S> {
    make(value, run, placeholder, look, change, true)
}

fn make<S>(
    value: &str,
    run: TextRun,
    placeholder: &str,
    look: FieldLook,
    change: impl Fn(&mut S, String) + 'static,
    secret: bool,
) -> El<S> {
    let dots;
    let shown = if value.is_empty() {
        placeholder
    } else if secret {
        dots = "•".repeat(value.chars().count());
        &dots
    } else {
        value
    };
    let words = TextRun {
        text: shown.to_string(),
        ..run.clone()
    };
    let line = words.line_height();
    let mut e = crate::el::row().center_cross().h(line);
    // Never shorter than its line, whatever flex does with it: grown in a column (flex-basis
    // 0), a field was laid out 0 px tall, its parent 0 px tall at the centre line and the text
    // hanging below it, ~9 px low in every search field (2026-11-25).
    e.style.min_size.height = taffy::prelude::length(line);
    // The words are out of the flow, at the field's left edge, as long as they are: a field is
    // as wide as its box gives it, never as its text (an HTML input's width does not follow
    // its value). In the flow, a long query made the field, and the box around it, as wide as
    // the text, and it ran over the capsule's padding to the panel's edge (2026-12-02); out of
    // it, the field clips them and the commit scrolls them sideways to keep the caret in view
    // (`Ui::scroll_field`).
    let mut words = text(
        words,
        if value.is_empty() {
            look.placeholder
        } else {
            look.text
        },
    );
    words.style.position = taffy::prelude::Position::Absolute;
    words.style.inset = taffy::prelude::Rect {
        left: taffy::prelude::length(0.0),
        right: taffy::prelude::auto(),
        // At the top of a field one line tall (`h(line)` above). Left to `center_cross`
        // (`auto`), taffy 0.15 put it as far below the field as the field is down its surface.
        top: taffy::prelude::length(0.0),
        bottom: taffy::prelude::auto(),
    };
    let mut e = e
        .child(words)
        // Placed by the commit (`Ui`): the selection under the words (it hid them, drawn
        // over), the caret over.
        .child(mark(look.selection, Mark::Selection).beneath())
        .child(mark(look.caret, Mark::Caret));
    e.clip = true;
    e.input = Some(Input {
        value: value.to_string(),
        run,
        change: Rc::new(change),
        submit: None,
        space: None,
        delete: None,
        secret,
        held: false,
    });
    e
}

/// The parts of a field the commit places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Caret,
    Selection,
    /// What a completion would add (`El::ghost`), after the words.
    Ghost,
}

fn mark<S>(fill: [f32; 4], m: Mark) -> El<S> {
    let mut e = el().layer().fill(fill);
    e.mark = Some(m);
    e
}

impl<S> El<S> {
    /// What Tab would add to the text, shown faint after it while the caret is at its end (a
    /// shell's autosuggestion, fish's and zsh's): `run` its words in their colour, set as the
    /// field's own. Placed by the commit after the words as they are scrolled; with the caret
    /// anywhere else it is placed past the field's edge, which clips it.
    #[must_use]
    pub fn ghost(mut self, run: TextRun, color: [f32; 4]) -> Self {
        if run.text.is_empty() {
            return self;
        }
        let mut g = text(run, color);
        g.style.position = taffy::prelude::Position::Absolute;
        g.style.inset = taffy::prelude::Rect {
            left: taffy::prelude::length(0.0),
            right: taffy::prelude::auto(),
            top: taffy::prelude::length(0.0),
            bottom: taffy::prelude::auto(),
        };
        g.mark = Some(Mark::Ghost);
        self.children.push(g);
        self
    }

    /// The keyboard types here as soon as this field appears (a new folder's name, a save
    /// dialog's file name), its caret at the end.
    #[must_use]
    pub fn focus_on_arrival(mut self) -> Self {
        self.arrive_focused = true;
        self
    }

    /// `focus_on_arrival`, characters `from..to` of its text selected (a save dialog's name
    /// without its extension, as macOS's and GTK's are: typing replaces the name and keeps
    /// the `.pdf`).
    #[must_use]
    pub fn select_on_arrival(mut self, from: usize, to: usize) -> Self {
        self.arrive_focused = true;
        self.arrive_selected = Some((from.min(to), from.max(to)));
        self
    }

    /// What Enter in this field does (`field`).
    #[must_use]
    pub fn on_submit(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        if let Some(i) = self.input.as_mut() {
            i.submit = Some(Rc::new(f));
        }
        self
    }

    /// Enter with Shift or Ctrl held in this field (itself, or the first field inside it) is
    /// not its `submit`: it goes to what the field is in, as a key of its own (Raycast's
    /// secondary actions: Shift+Enter copies a clip without pasting, Ctrl+Enter opens a new
    /// window of an app that has one). Without it both are the plain Enter, as before.
    #[must_use]
    pub fn held_enter_to_panel(mut self) -> Self {
        if let Some(i) = self.first_input() {
            i.held = true;
        }
        self
    }

    /// What Space does in this field (itself, or the first field inside it) instead of
    /// typing a space: a list under a search field that has the keyboard's attention (Finder's
    /// Quick Look on the selected file). Set only while that applies; otherwise Space types.
    #[must_use]
    pub fn on_space(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        if let Some(i) = self.first_input() {
            i.space = Some(Rc::new(f));
        }
        self
    }

    /// What Delete does in this field (itself, or the first field inside it) instead of
    /// deleting: the list under it, while the list has the keyboard (a file manager's Delete on
    /// the selected file once the arrows chose it). Set only while that applies; otherwise
    /// Delete edits the text, and at its end deletes nothing: a field never hands a text key
    /// to the list by itself.
    #[must_use]
    pub fn on_field_delete(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        if let Some(i) = self.first_input() {
            i.delete = Some(Rc::new(f));
        }
        self
    }

    /// This element's field, or the first one inside it.
    fn first_input(&mut self) -> Option<&mut Input<S>> {
        if self.input.is_some() {
            return self.input.as_mut();
        }
        self.children.iter_mut().find_map(El::first_input)
    }
}

// --- Editing: (text, caret, anchor) in characters --------------------------------------------

/// A field's caret and the other end of its selection (equal: nothing selected), in
/// characters from the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub at: usize,
    pub anchor: usize,
}

impl Caret {
    pub fn selection(self) -> (usize, usize) {
        (self.at.min(self.anchor), self.at.max(self.anchor))
    }

    fn clamp(self, len: usize) -> Caret {
        Caret {
            at: self.at.min(len),
            anchor: self.anchor.min(len),
        }
    }
}

fn byte(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(b, _)| b)
}

/// A key that edits or moves in a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    SelectAll,
}

/// `t` typed (or pasted) at the caret, replacing the selection.
pub fn insert(value: &str, c: Caret, t: &str) -> (String, Caret) {
    let len = value.chars().count();
    let c = c.clamp(len);
    let (a, b) = c.selection();
    let mut out = String::with_capacity(value.len() + t.len());
    out.push_str(&value[..byte(value, a)]);
    // One line: the line breaks a copied line ends (or starts) with are not its text (a path
    // copied from a terminal ended in a space and named no folder); those inside it become
    // spaces.
    let t = t.trim_matches(['\n', '\r']);
    out.extend(
        t.chars()
            .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch }),
    );
    out.push_str(&value[byte(value, b)..]);
    let at = a + t.chars().count();
    (out, Caret { at, anchor: at })
}

/// Where a word starts before `at` (Ctrl+Backspace, Ctrl+Left).
fn word_before(value: &str, at: usize) -> usize {
    let chars: Vec<char> = value.chars().collect();
    let mut i = at.min(chars.len());
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !chars[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

/// The word (or the run of spaces) the character at `at` belongs to, as (start, end): what a
/// double click selects (GTK, browsers).
pub(crate) fn word_at(value: &str, at: usize) -> (usize, usize) {
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    // A press past the last character means the last one.
    let i = at.min(chars.len() - 1);
    let space = chars[i].is_whitespace();
    let same = |c: &char| c.is_whitespace() == space;
    let start = chars[..i].iter().rev().take_while(|c| same(c)).count();
    let end = chars[i..].iter().take_while(|c| same(c)).count();
    (i - start, i + end)
}

/// Where a word ends after `at` (Ctrl+Delete, Ctrl+Right).
fn word_after(value: &str, at: usize) -> usize {
    let chars: Vec<char> = value.chars().collect();
    let mut i = at.min(chars.len());
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    while i < chars.len() && !chars[i].is_whitespace() {
        i += 1;
    }
    i
}

/// The character index of the grapheme boundary before `at` (what reads as one character: an
/// emoji with a skin tone or ZWJ, a letter with a combining accent), or 0.
fn grapheme_before(value: &str, at: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    let mut chars = 0;
    let mut last = 0;
    for g in value.graphemes(true) {
        if chars >= at {
            break;
        }
        last = chars;
        chars += g.chars().count();
    }
    if chars < at { chars } else { last }
}

/// The character index of the grapheme boundary after `at`, or the end.
fn grapheme_after(value: &str, at: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    let mut chars = 0;
    for g in value.graphemes(true) {
        chars += g.chars().count();
        if chars > at {
            return chars;
        }
    }
    chars
}

/// A key in a field: the new text if it changed, and the new caret. `shift` extends the
/// selection; `word` (Ctrl) moves or deletes by words.
pub fn edit(value: &str, c: Caret, key: Edit, shift: bool, word: bool) -> (Option<String>, Caret) {
    let len = value.chars().count();
    let c = c.clamp(len);
    let (a, b) = c.selection();
    let moved = |to: usize| {
        let to = to.min(len);
        if shift {
            Caret {
                at: to,
                anchor: c.anchor,
            }
        } else {
            Caret { at: to, anchor: to }
        }
    };
    match key {
        Edit::SelectAll => (None, Caret { at: len, anchor: 0 }),
        Edit::Home => (None, moved(0)),
        Edit::End => (None, moved(len)),
        // With a selection and no Shift, the caret goes to its end.
        Edit::Left if a != b && !shift => (None, Caret { at: a, anchor: a }),
        Edit::Right if a != b && !shift => (None, Caret { at: b, anchor: b }),
        Edit::Left => (
            None,
            moved(if word {
                word_before(value, c.at)
            } else {
                grapheme_before(value, c.at)
            }),
        ),
        Edit::Right => (
            None,
            moved(if word {
                word_after(value, c.at)
            } else {
                grapheme_after(value, c.at)
            }),
        ),
        Edit::Backspace | Edit::Delete if a != b => {
            let (v, c) = insert(value, c, "");
            (Some(v), c)
        }
        Edit::Backspace if c.at == 0 => (None, c),
        Edit::Delete if c.at == len => (None, c),
        Edit::Backspace => {
            let from = if word {
                word_before(value, c.at)
            } else {
                grapheme_before(value, c.at)
            };
            let (v, c) = insert(
                value,
                Caret {
                    at: c.at,
                    anchor: from,
                },
                "",
            );
            (Some(v), c)
        }
        Edit::Delete => {
            let to = if word {
                word_after(value, c.at)
            } else {
                grapheme_after(value, c.at)
            };
            let (v, c) = insert(
                value,
                Caret {
                    at: c.at,
                    anchor: to,
                },
                "",
            );
            (Some(v), c)
        }
    }
}

/// The text before character `at` (for measuring where the caret is).
pub(crate) fn prefix(value: &str, at: usize) -> &str {
    &value[..byte(value, at)]
}

/// The gap the pointer is nearest at `x` from the text's start, among the grapheme boundaries
/// (never inside what reads as one character). A prefix's width only grows with it, so the gap
/// is found by halving: a few measures, not one per character for every pair compared (it
/// shaped ~80k characters per pointer move while selecting in a long path).
pub(crate) fn nearest(value: &str, run: &TextRun, x: f32) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    let mut gaps = vec![0usize];
    let mut chars = 0;
    for g in value.graphemes(true) {
        chars += g.chars().count();
        gaps.push(chars);
    }
    let width = |i: usize| {
        kestrel_scene::text::measure(&TextRun {
            text: prefix(value, i).to_string(),
            ..run.clone()
        })
        .0
    };
    // The first gap at or past `x`, then whichever of it and the one before is closer.
    let (mut lo, mut hi) = (0usize, gaps.len() - 1);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if width(gaps[mid]) < x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo > 0 && (x - width(gaps[lo - 1])).abs() <= (width(gaps[lo]) - x).abs() {
        gaps[lo - 1]
    } else {
        gaps[lo]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Backspace and the arrows step over what reads as one character.
    #[test]
    fn the_caret_steps_over_whole_graphemes() {
        // "a" + thumbs-up with a skin tone (2 chars) + "e" with a combining accent (2 chars).
        let v = "a\u{1F44D}\u{1F3FD}e\u{301}";
        assert_eq!(v.chars().count(), 5);
        let end = c(5);
        let (left, _) = (edit(v, end, Edit::Left, false, false).1, ());
        assert_eq!(left.at, 3, "over e + accent");
        assert_eq!(
            edit(v, c(3), Edit::Left, false, false).1.at,
            1,
            "over the emoji"
        );
        assert_eq!(edit(v, c(1), Edit::Right, false, false).1.at, 3);
        let (after, _) = edit(v, end, Edit::Backspace, false, false);
        assert_eq!(after.as_deref(), Some("a\u{1F44D}\u{1F3FD}"));
        let (after, _) = edit(v, c(1), Edit::Delete, false, false);
        assert_eq!(after.as_deref(), Some("ae\u{301}"));
    }

    fn c(at: usize) -> Caret {
        Caret { at, anchor: at }
    }

    #[test]
    fn a_grown_field_keeps_its_line_and_sits_on_the_centre() {
        let look = FieldLook {
            text: [1.0; 4],
            placeholder: [1.0; 4],
            caret: [1.0; 4],
            selection: [1.0; 4],
        };
        let run = TextRun::new("", 14.0, 500);
        let line = run.line_height();
        // Grown in a column (its `grow` is then a height), in a 44 px row centring it.
        let f: El<()> = field("", run, "Search", look, |_, _| {}).grow();
        let v: El<()> = crate::row()
            .w(300.0)
            .h(44.0)
            .center_cross()
            .child(crate::col().grow().child(f));
        let laid = crate::layout::lay_out(&v, 300.0, 44.0, &Default::default());
        let field = laid.iter().find(|l| l.el.input.is_some()).unwrap();
        assert_eq!(field.rect.h, line);
        assert!(
            (field.rect.y + field.rect.h / 2.0 - 22.0).abs() < 0.5,
            "{:?}",
            field.rect
        );
        // Its words (out of the flow) on its line, at its left edge.
        let words = laid.iter().find(|l| l.el.text.is_some()).unwrap();
        assert_eq!((words.rect.x, words.rect.y), (field.rect.x, field.rect.y));
    }

    #[test]
    fn a_double_click_takes_the_word_under_it() {
        assert_eq!(word_at("open the door", 6), (5, 8));
        // On the space between: the spaces.
        assert_eq!(word_at("open  the", 4), (4, 6));
        // Past the end: the last word.
        assert_eq!(word_at("open the", 99), (5, 8));
        assert_eq!(word_at("", 0), (0, 0));
    }

    #[test]
    fn typing_deleting_and_moving() {
        let (v, k) = insert("héllo", c(1), "XY");
        assert_eq!((v.as_str(), k), ("hXYéllo", c(3)));
        // Typing over a selection replaces it.
        let (v, k) = insert("hello world", Caret { at: 5, anchor: 0 }, "bye");
        assert_eq!((v.as_str(), k), ("bye world", c(3)));
        // Pasted line breaks become spaces.
        assert_eq!(insert("", c(0), "a\nb").0, "a b");
        // A copied line's own line ending is not pasted.
        assert_eq!(insert("x", c(1), "/a b\r\n"), ("x/a b".into(), c(5)));
        assert_eq!(
            edit("abc", c(2), Edit::Backspace, false, false)
                .0
                .as_deref(),
            Some("ac")
        );
        assert_eq!(edit("abc", c(0), Edit::Backspace, false, false).0, None);
        assert_eq!(
            edit("abc", c(1), Edit::Delete, false, false).0.as_deref(),
            Some("ac")
        );
        assert_eq!(
            edit("one two three", c(13), Edit::Backspace, false, true)
                .0
                .as_deref(),
            Some("one two ")
        );
        assert_eq!(
            edit("abc", c(1), Edit::Right, true, false).1,
            Caret { at: 2, anchor: 1 }
        );
        assert_eq!(
            edit("abc", c(1), Edit::SelectAll, false, false).1,
            Caret { at: 3, anchor: 0 }
        );
        // A selection and Left: the caret to its start.
        assert_eq!(
            edit("abc", Caret { at: 3, anchor: 1 }, Edit::Left, false, false).1,
            c(1)
        );
        assert_eq!(edit("one two", c(7), Edit::Left, false, true).1, c(4));
    }
}
