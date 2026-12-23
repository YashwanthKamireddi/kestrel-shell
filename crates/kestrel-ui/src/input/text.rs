//! Text fields on a committed view (`field`): which field the keyboard types into, each field's
//! caret and selection, and the edits sent to the app and not yet shown by the view. The text
//! itself is the app's (it comes in with the view); this is the view state around it.

use kestrel_scene::Rect;

use crate::el::{El, Handler};
use crate::field::{Caret, Input, InputHandler, Mark};
use crate::id::Id;
use crate::layout::Laid;
use crate::ui::{Target, Ui};

// The compiler's own hasher (see `ui.rs`).
use rustc_hash::FxHashMap as HashMap;

/// The text fields' state, kept across commits.
#[derive(Default)]
pub(crate) struct Typing {
    /// The text field the keyboard types into (`field`).
    pub(crate) field: Option<Id>,
    /// The fields that had the keyboard before a field took it by arriving (newest last): it
    /// goes back to the newest still there when that field goes (the file picker's path bar
    /// put away, its search typing again, as GTK gives focus back when a popover closes).
    before: Vec<Id>,
    /// Each field's caret.
    carets: HashMap<Id, Caret>,
    /// A field's texts as edited here and sent, oldest first, until the view shows them: keys
    /// come faster than the app takes the change, and each must edit what the one before made
    /// ("heart" typed fast became "hat"). A text the view shows that is none of them is the
    /// app's own change (a completed path): the field takes it, its caret at the end.
    pending: HashMap<Id, Vec<String>>,
    /// Each field's text as the view showed it at the last commit (to tell the app's own change
    /// from a view still behind the keys).
    shown: HashMap<Id, String>,
    /// A field pressed and still held: moving selects from where it went down.
    pub(crate) selecting: bool,
    /// The last press on a field, to count double and triple clicks.
    clicks: Option<Clicks>,
    /// How far each field's text is scrolled left (px), to keep its caret in view
    /// (`scroll_field`); a field not here is not scrolled.
    scrolled: HashMap<Id, f32>,
}

/// The caret's width: what of it must stay inside the field when its text is scrolled.
const CARET_W: f32 = 2.0;

/// Presses on a field in quick succession: where, when and how many (1 to 3).
#[derive(Clone, Debug)]
struct Clicks {
    id: Id,
    at: std::time::Instant,
    x: f32,
    y: f32,
    count: u8,
}

/// Presses this close in time and place count as one double or triple click (GTK's default
/// `gtk-double-click-time` and `-distance`).
const CLICK_TIME: std::time::Duration = std::time::Duration::from_millis(400);
const CLICK_DISTANCE: f32 = 5.0;

impl<S> Ui<S> {
    /// The keyboard types into the view's first text field, its caret at the end. True when
    /// there is one.
    pub fn focus_field(&mut self) -> bool {
        // A field that took the keyboard as it arrived keeps it, with the caret and selection
        // it arrived with (a save dialog's name, its extension left out).
        if self
            .typing
            .field
            .is_some_and(|f| self.targets.iter().any(|t| t.id == f && t.input.is_some()))
        {
            return true;
        }
        // The first field the keyboard may reach (`Ui::scope_focus`).
        let reachable = |id: crate::id::Id| self.focus.fields.iter().any(|f| f.0 == id);
        let Some((id, len)) = self
            .targets
            .iter()
            .filter(|t| reachable(t.id))
            .find_map(|t| t.input.as_ref().map(|i| (t.id, i.value.chars().count())))
        else {
            return false;
        };
        self.typing.carets.insert(
            id,
            Caret {
                at: len,
                anchor: len,
            },
        );
        self.typing.field = Some(id);
        true
    }

    /// Tab (`forward`) or Shift+Tab in a field: the next field in reading order takes the
    /// keyboard, its caret at the end (a form's fields, as GTK and macOS go). False when there
    /// is none that way (the keyboard then leaves for the controls: `field_leave`).
    pub fn field_tab(&mut self, forward: bool) -> bool {
        let Some(&(_, at, group)) = self
            .typing
            .field
            .and_then(|f| self.focus.fields.iter().find(|x| x.0 == f))
        else {
            return false;
        };
        // In its own focus group only: Tab from a window's search goes to its sidebar's
        // controls, never to a field on the page beside it.
        let next = self
            .focus
            .fields
            .iter()
            .filter(|x| x.2 == group)
            .filter(|x| {
                let o = super::focus::reading(x.1, at);
                if forward { o.is_gt() } else { o.is_lt() }
            })
            .min_by(|a, b| {
                let o = super::focus::reading(a.1, b.1);
                if forward { o } else { o.reverse() }
            })
            .map(|x| x.0);
        let Some(id) = next else {
            return false;
        };
        let len = self
            .targets
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.input.as_ref())
            .map_or(0, |i| i.value.chars().count());
        self.typing.carets.insert(
            id,
            Caret {
                at: len,
                anchor: len,
            },
        );
        self.typing.field = Some(id);
        true
    }

    /// The field with the keyboard lets it go (Tab or Down out of a window's search, onto its
    /// controls, as GTK's and macOS's fields do): typing goes nowhere until a field takes it
    /// again (`focus_field`, a click on one).
    pub fn field_leave(&mut self) {
        self.typing.field = None;
        self.typing.before.clear();
    }

    /// Whether a text field has the keyboard.
    pub fn field_focused(&self) -> bool {
        self.typing.field.is_some()
    }

    /// The field with the keyboard: its target, its handlers, its text (as last edited here)
    /// and its caret.
    fn typed(&self) -> Option<(&Target<S>, &Input<S>, String, Caret)> {
        let id = self.typing.field?;
        let t = self.targets.iter().find(|t| t.id == id)?;
        let i = t.input.as_ref()?;
        let value = self
            .typing
            .pending
            .get(&id)
            .and_then(|q| q.last())
            .cloned()
            .unwrap_or_else(|| i.value.clone());
        Some((
            t,
            i,
            value,
            self.typing.carets.get(&id).copied().unwrap_or_default(),
        ))
    }

    /// `text` typed (or pasted) into the field that has the keyboard: its change handler and
    /// the new text, to run with the state (then commit again).
    pub fn type_text(&mut self, text: &str) -> Option<(InputHandler<S>, String)> {
        let (t, i, now, c) = self.typed()?;
        let (value, c) = crate::field::insert(&now, c, text);
        let (id, change) = (t.id, i.change.clone());
        self.typing.carets.insert(id, c);
        self.typing
            .pending
            .entry(id)
            .or_default()
            .push(value.clone());
        Some((change, value))
    }

    /// A key that edits or moves in the field that has the keyboard (`shift` selects, `word`
    /// by words): its change handler and the new text when the text changed. The caret moves
    /// either way (commit again).
    pub fn field_edit(
        &mut self,
        key: crate::field::Edit,
        shift: bool,
        word: bool,
    ) -> Option<(InputHandler<S>, String)> {
        let (t, i, now, c) = self.typed()?;
        let (value, c) = crate::field::edit(&now, c, key, shift, word);
        let (id, change) = (t.id, i.change.clone());
        self.typing.carets.insert(id, c);
        if let Some(v) = &value {
            self.typing.pending.entry(id).or_default().push(v.clone());
        }
        value.map(|v| (change, v))
    }

    /// What Enter does in the field that has the keyboard.
    pub fn field_submit(&self) -> Option<Handler<S>> {
        self.typed().and_then(|(_, i, _, _)| i.submit.clone())
    }

    /// Whether Enter with Shift or Ctrl held in the field that has the keyboard goes to what it
    /// is in (`held_enter_to_panel`).
    pub fn field_held_enter(&self) -> bool {
        self.typed().is_some_and(|(_, i, _, _)| i.held)
    }

    /// What Space does in the field that has the keyboard, when it does not type (`on_space`).
    pub fn field_space(&self) -> Option<Handler<S>> {
        self.typed().and_then(|(_, i, _, _)| i.space.clone())
    }

    /// What Delete does in the field that has the keyboard, when it does not delete
    /// (`on_field_delete`).
    pub fn field_delete(&self) -> Option<Handler<S>> {
        self.typed().and_then(|(_, i, _, _)| i.delete.clone())
    }

    /// Whether the field that has the keyboard holds no text.
    pub fn field_empty(&self) -> bool {
        self.typed()
            .is_some_and(|(_, _, value, _)| value.is_empty())
    }

    /// The selected text of the field that has the keyboard (to copy).
    pub fn field_selection(&self) -> Option<String> {
        let (_, i, value, c) = self.typed()?;
        // A secret is never copied.
        if i.secret {
            return None;
        }
        let (a, b) = c.selection();
        (a != b).then(|| value.chars().skip(a).take(b - a).collect())
    }

    /// While the button is held on a text field: the selection runs from where it went down
    /// to the pointer at `x`. True when it changed (draw again).
    pub fn field_drag(&mut self, x: f32) -> bool {
        if !self.typing.selecting {
            return false;
        }
        let Some(id) = self.typing.field else {
            return false;
        };
        let Some(at) = self.targets.iter().find(|t| t.id == id).and_then(|t| {
            let i = t.input.as_ref()?;
            let x = x - t.rect.x + self.field_scroll(id);
            Some(crate::field::nearest(&i.shown(), &i.run, x))
        }) else {
            return false;
        };
        match self.typing.carets.get_mut(&id) {
            Some(c) if c.at != at => {
                c.at = at;
                true
            }
            _ => false,
        }
    }

    /// The button went down at (`x`, `y`) on what is now held (`button_down`): a text field
    /// pressed takes the keyboard, the caret where it was pressed; a second press soon after
    /// selects the word there, a third the whole text (GTK); held and moved, it selects from
    /// where it went down.
    pub(crate) fn press_field(&mut self, x: f32, y: f32) {
        self.typing.selecting = false;
        let Some((id, at, shown)) = self.pointer.pressed.and_then(|p| {
            let t = self.targets.iter().find(|t| t.id == p)?;
            let i = t.input.as_ref()?;
            let shown = i.shown();
            let at = crate::field::nearest(&shown, &i.run, x - t.rect.x + self.field_scroll(p));
            Some((p, at, shown))
        }) else {
            return;
        };
        let now = std::time::Instant::now();
        let count = match &self.typing.clicks {
            Some(c)
                if c.id == id
                    && now.duration_since(c.at) < CLICK_TIME
                    && (c.x - x).abs() <= CLICK_DISTANCE
                    && (c.y - y).abs() <= CLICK_DISTANCE =>
            {
                c.count % 3 + 1
            }
            _ => 1,
        };
        self.typing.clicks = Some(Clicks {
            id,
            at: now,
            x,
            y,
            count,
        });
        let caret = match count {
            1 => Caret { at, anchor: at },
            2 => {
                let (a, b) = crate::field::word_at(&shown, at);
                Caret { at: b, anchor: a }
            }
            _ => Caret {
                at: shown.chars().count(),
                anchor: 0,
            },
        };
        self.typing.carets.insert(id, caret);
        // Chosen by hand: nothing to hand it back to later.
        self.typing.before.clear();
        self.typing.field = Some(id);
        self.typing.selecting = count == 1;
    }

    // --- For the commit ----------------------------------------------------------------------

    /// Before the commit's diff: a field the view now shows as edited here has caught up to
    /// that edit. A text it shows that was never sent from here: the app changed it; it stands,
    /// the caret at its end.
    pub(crate) fn catch_up_fields(&mut self, laid: &[Laid<'_, S>]) {
        let t = &mut self.typing;
        let mut changed_by_app = Vec::new();
        let before = std::mem::take(&mut t.shown);
        for l in laid {
            let Some(i) = l.el.input.as_ref() else {
                continue;
            };
            let now = &i.value;
            t.shown.insert(l.id, now.clone());
            let sent = t.pending.entry(l.id).or_default();
            match sent.iter().position(|v| v == now) {
                Some(at) => {
                    sent.drain(..=at);
                }
                // The view shows new text, none of what was sent: the app's own.
                None if before.get(&l.id).is_some_and(|b| b != now) => {
                    changed_by_app.push((l.id, now.chars().count()));
                    sent.clear();
                }
                // The view still shows what it did: the edits are on their way.
                None => {}
            }
        }
        t.pending.retain(|_, sent| !sent.is_empty());
        for (id, end) in changed_by_app {
            t.carets.insert(
                id,
                Caret {
                    at: end,
                    anchor: end,
                },
            );
        }
    }

    /// How far a field's text is scrolled left (px): its words and marks sit that much left of
    /// where the field starts, and a press at `x` is at `x` plus this in the text.
    pub(crate) fn field_scroll(&self, field: Id) -> f32 {
        self.typing.scrolled.get(&field).copied().unwrap_or(0.0)
    }

    /// In the commit, once a field is placed (and has taken the keyboard if it arrives with
    /// it): its text scrolled sideways just enough that the caret, while it has the keyboard,
    /// is inside the field, and never further than to show the text's end at its right edge
    /// (deleting brings the start back). As GtkText's `gtk_text_adjust_scroll` does: the scroll
    /// moves only as far as the caret left the box, so moving inside what shows never scrolls.
    pub(crate) fn scroll_field(&mut self, field: &Laid<'_, S>) {
        let Some(i) = field.el.input.as_ref() else {
            return;
        };
        // The placeholder never scrolls.
        if i.value.is_empty() {
            self.typing.scrolled.remove(&field.id);
            return;
        }
        let shown = i.shown();
        let w = |s: &str| {
            kestrel_scene::text::measure(&kestrel_scene::text::TextRun {
                text: s.to_string(),
                ..i.run.clone()
            })
            .0
        };
        let room = field.rect.w;
        let mut off = self.field_scroll(field.id);
        if self.typing.field == Some(field.id) {
            let at = self
                .typing
                .carets
                .get(&field.id)
                .map_or(0, |c| c.at)
                .min(i.value.chars().count());
            let x = w(crate::field::prefix(&shown, at));
            if x < off {
                off = x;
            } else if x + CARET_W > off + room {
                off = x + CARET_W - room;
            }
        }
        let off = off.clamp(0.0, (w(&shown) + CARET_W - room).max(0.0));
        if off > 0.0 {
            self.typing.scrolled.insert(field.id, off);
        } else {
            self.typing.scrolled.remove(&field.id);
        }
    }

    /// A field's caret or selection (`m`, a child of `field`): where the text before them
    /// ends (less the field's scroll), shown (`fill`) while the field has the keyboard. Not in
    /// a field: as it is.
    pub(crate) fn place_mark(
        &self,
        m: Mark,
        field: &Laid<'_, S>,
        rect: Rect,
        fill: Option<[f32; 4]>,
    ) -> (Rect, Option<[f32; 4]>) {
        let shown = self.typing.field == Some(field.id);
        let Some(i) = field.el.input.as_ref() else {
            return (rect, fill);
        };
        let c = self
            .typing
            .carets
            .get(&field.id)
            .copied()
            .unwrap_or_default();
        let off = self.field_scroll(field.id);
        let w = |at: usize| {
            kestrel_scene::text::measure(&kestrel_scene::text::TextRun {
                text: crate::field::prefix(&i.shown(), at).to_string(),
                ..i.run.clone()
            })
            .0 - off
        };
        let (a, b) = c.selection();
        let h = field.rect.h;
        match m {
            Mark::Caret => (
                Rect::new(w(c.at.min(i.value.chars().count())), 0.0, 2.0, h),
                fill.filter(|_| shown),
            ),
            Mark::Selection => (
                Rect::new(w(a), 0.0, w(b) - w(a), h),
                fill.filter(|_| shown && a != b),
            ),
            // After the words, while the caret is at their end and nothing is chosen; else past
            // the field's edge, where its clip hides it.
            Mark::Ghost => {
                let len = i.value.chars().count();
                let x = if shown && c.at == len && a == b && len > 0 {
                    w(len)
                } else {
                    field.rect.w + 1.0
                };
                (Rect::new(x, 0.0, rect.w, h), fill)
            }
        }
    }

    /// An element mounted new (`id`): a field that takes the keyboard on arrival
    /// (`focus_on_arrival`) gets it now; the field that had it is remembered, to have it back
    /// when this one goes.
    pub(crate) fn arrive_field(&mut self, id: Id, e: &El<S>) {
        if !(e.arrive_focused && e.input.is_some()) {
            return;
        }
        let len = e.input.as_ref().map_or(0, |i| i.value.chars().count());
        let (anchor, at) = e
            .arrive_selected
            .map_or((len, len), |(a, b)| (a.min(len), b.min(len)));
        self.typing.carets.insert(id, Caret { at, anchor });
        if let Some(was) = self.typing.field.take().filter(|w| *w != id) {
            self.typing.before.push(was);
        }
        self.typing.field = Some(id);
    }

    /// After the commit's targets are in: the field typing went, the keyboard goes back to the
    /// one before it if still there, else to the view's first field. Edits on their way and
    /// carets are kept only for what is still there.
    pub(crate) fn settle_typing(&mut self) {
        let targets = &self.targets;
        let t = &mut self.typing;
        let is_field = |f: Id| targets.iter().any(|t| t.id == f && t.input.is_some());
        if t.field.is_some_and(|f| !is_field(f)) {
            let mut back = None;
            while let Some(was) = t.before.pop() {
                if is_field(was) {
                    back = Some(was);
                    break;
                }
            }
            // Nothing earlier to go back to (the field was clicked into, not arrived at): the
            // view's first field, as when it opened. It pointed at the gone field before, and
            // every key typed went nowhere until a click (the file picker's path bar closed by
            // Enter).
            let back = back.or_else(|| targets.iter().find(|t| t.input.is_some()).map(|t| t.id));
            if let Some(f) = back
                && !t.carets.contains_key(&f)
            {
                let end = targets
                    .iter()
                    .find(|t| t.id == f)
                    .and_then(|t| t.input.as_ref())
                    .map_or(0, |i| i.value.chars().count());
                t.carets.insert(
                    f,
                    Caret {
                        at: end,
                        anchor: end,
                    },
                );
            }
            t.field = back;
        }
        // Edits still on their way are kept only for the field that has the keyboard: one the
        // keyboard left keeps none, so an edit its app refused (the picker's search handing a
        // typed `/` to the path bar) never comes back as the base of later typing there.
        let typing = t.field;
        t.pending.retain(|f, _| typing == Some(*f));
        // Carets of fields no longer in the view go too (they were kept forever).
        t.carets.retain(|f, _| is_field(*f));
        t.scrolled.retain(|f, _| is_field(*f));
        t.before.retain(|f| is_field(*f));
    }
}

#[cfg(test)]
mod typing_tests {
    use crate::Ui;
    use crate::{FieldLook, col, field};
    use kestrel_scene::text::TextRun;

    /// A field that arrives takes the keyboard; when it goes, the field before has it again.
    #[test]
    fn the_keyboard_goes_back_when_an_arrived_field_goes() {
        let look = FieldLook {
            text: [1.0; 4],
            placeholder: [1.0; 4],
            caret: [1.0; 4],
            selection: [1.0; 4],
        };
        let view = |path_bar: bool| {
            let mut c = col().size(200.0, 100.0).child(
                field(
                    "",
                    TextRun::new("", 14.0, 400),
                    "",
                    look,
                    |_: &mut u32, _| {},
                )
                .key("search")
                .w(100.0),
            );
            if path_bar {
                c = c.child(
                    field(
                        "~/",
                        TextRun::new("", 14.0, 400),
                        "",
                        look,
                        |_: &mut u32, _| {},
                    )
                    .key("path")
                    .w(100.0)
                    .focus_on_arrival(),
                );
            }
            c
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view(false), 200.0, 100.0);
        assert!(ui.focus_field());
        let _ = ui.commit(&view(true), 200.0, 100.0);
        assert!(
            ui.typing
                .field
                .map(|f| ui.path(f))
                .is_some_and(|p: String| p.ends_with("path"))
        );
        let _ = ui.commit(&view(false), 200.0, 100.0);
        assert!(
            ui.typing
                .field
                .map(|f| ui.path(f))
                .is_some_and(|p: String| p.ends_with("search")),
            "back in the search: {:?}",
            ui.typing.field
        );
    }

    fn look() -> FieldLook {
        FieldLook {
            text: [1.0; 4],
            placeholder: [1.0; 4],
            caret: [1.0; 4],
            selection: [1.0; 4],
        }
    }

    /// A field clicked into and then gone (the picker's path bar closed by Enter): the keyboard
    /// goes to the view's first field, never stays on the one that went.
    #[test]
    fn a_clicked_field_that_goes_hands_the_keyboard_on() {
        let view = |second: bool| {
            let mut c = col().size(200.0, 100.0).child(
                field(
                    "",
                    TextRun::new("", 14.0, 400),
                    "",
                    look(),
                    |_: &mut u32, _| {},
                )
                .key("search")
                .size(100.0, 20.0),
            );
            if second {
                c = c.child(
                    field(
                        "~/",
                        TextRun::new("", 14.0, 400),
                        "",
                        look(),
                        |_: &mut u32, _| {},
                    )
                    .key("path")
                    .size(100.0, 20.0),
                );
            }
            c
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view(true), 200.0, 100.0);
        // A click in the path field (the second, 20 px down).
        ui.button_down(10.0, 30.0);
        let _ = ui.button_up(10.0, 30.0);
        assert!(
            ui.typing
                .field
                .map(|f| ui.path(f))
                .is_some_and(|p: String| p.ends_with("path")),
            "{:?}",
            ui.typing.field
        );
        let _ = ui.commit(&view(false), 200.0, 100.0);
        assert!(
            ui.typing
                .field
                .map(|f| ui.path(f))
                .is_some_and(|p: String| p.ends_with("search")),
            "the keyboard went back to the search: {:?}",
            ui.typing.field
        );
    }

    /// An edit the app refused (the view kept its text) never comes back once the keyboard
    /// left the field: typing there later builds on what it shows.
    #[test]
    fn a_refused_edit_does_not_come_back() {
        let view = |path: bool| {
            let mut c = col().size(200.0, 100.0).child(
                field(
                    "",
                    TextRun::new("", 14.0, 400),
                    "",
                    look(),
                    |_: &mut u32, _| {},
                )
                .key("search")
                .size(100.0, 20.0),
            );
            if path {
                c = c.child(
                    field(
                        "/",
                        TextRun::new("", 14.0, 400),
                        "",
                        look(),
                        |_: &mut u32, _| {},
                    )
                    .key("path")
                    .size(100.0, 20.0)
                    .focus_on_arrival(),
                );
            }
            c
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view(false), 200.0, 100.0);
        assert!(ui.focus_field());
        // "/" typed; the app refuses it (the search keeps "") and opens the path field.
        let _ = ui.type_text("/");
        let _ = ui.commit(&view(true), 200.0, 100.0);
        // Esc: the path field goes, the search has the keyboard again.
        let _ = ui.commit(&view(false), 200.0, 100.0);
        let (_, sent) = ui.type_text("d").expect("the search takes it");
        assert_eq!(
            sent, "d",
            "built on what the search shows, not on the refused /"
        );
    }
}
