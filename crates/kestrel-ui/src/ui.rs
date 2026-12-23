//! A surface's view on the scene (`Ui`): what is mounted and the ids it hands out (the commit,
//! `commit.rs`), what the pointer can land on, and the view state input keeps across commits,
//! one owner each (rune `runtime/input`): the pointer (`input/pointer.rs`), scroll boxes
//! (`input/scroll.rs`), the keyboard's place (`input/focus.rs`) and the text fields
//! (`input/text.rs`).

// The compiler's own hasher (rustc-hash): these maps are keyed by element ids that kestrel
// makes itself (`Id`), so a hash that resists crafted keys (std's SipHash) buys nothing and was
// a fifth of committing an unchanged bar (perf, 2026-11-22).
use rustc_hash::FxHashMap as HashMap;

use kestrel_scene::{Ids, LayerId, Rect, Transaction};

use crate::commit::Mounted;
use crate::el::{CarryHandler, Handler, ScrollHandler};
use crate::id::Id;
use crate::input::{Focus, Pointer, Scroll, Typing};

/// An element as committed: its identity and box in the surface's coordinates (for hit
/// testing and tests; `Ui::path` reads its identity as a path).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub rect: Rect,
    pub layer: LayerId,
}

/// An element the pointer can land on: where it is and what it does.
pub(crate) struct Target<S> {
    pub(crate) id: Id,
    pub(crate) rect: Rect,
    pub(crate) press: Option<Handler<S>>,
    pub(crate) hover: Option<Handler<S>>,
    pub(crate) pointed: Option<Handler<S>>,
    pub(crate) swipe: Option<Handler<S>>,
    pub(crate) leave: Option<Handler<S>>,
    pub(crate) input: Option<crate::field::Input<S>>,
    pub(crate) right: Option<Handler<S>>,
    pub(crate) middle: Option<Handler<S>>,
    pub(crate) delete: Option<Handler<S>>,
    pub(crate) scroll: Option<crate::el::WheelHandler<S>>,
    pub(crate) drag: Option<ScrollHandler<S>>,
    pub(crate) drag_end: Option<Handler<S>>,
    pub(crate) carry: Option<CarryHandler<S>>,
    pub(crate) drag_down: bool,
    pub(crate) adjust: Option<ScrollHandler<S>>,
}

/// A surface's view on the scene: what is mounted, the ids it hands out, and the input state
/// (rune `runtime/input`): which element the pointer is over and which is held.
pub struct Ui<S> {
    pub(crate) ids: Ids,
    pub(crate) mounted: HashMap<Id, Mounted>,
    /// Each parent's children as the scene stacks them (bottom to top).
    pub(crate) stacks: HashMap<Option<LayerId>, Vec<LayerId>>,
    pub(crate) placed: Vec<Placed>,
    /// The elements the pointer can land on, in paint order.
    pub(crate) targets: Vec<Target<S>>,
    /// The layer the view's root goes in (`mount_under`); none: the scene's root.
    pub(crate) mount: Option<LayerId>,
    /// The last layout and what decided it (`layout::lay_out_kept`).
    pub(crate) layout: crate::layout::Memo,
    /// Hover, presses, swipes (`input/pointer.rs`).
    pub(crate) pointer: Pointer,
    /// The scroll boxes and how far each is scrolled (`input/scroll.rs`).
    pub(crate) scroll: Scroll,
    /// The keyboard's place (`input/focus.rs`).
    pub(crate) focus: Focus,
    /// The field the keyboard types into, carets, edits on their way (`input/text.rs`).
    pub(crate) typing: Typing,
}

impl<S> Default for Ui<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> Ui<S> {
    pub fn new() -> Ui<S> {
        Ui {
            ids: Ids::new(),
            mounted: HashMap::default(),
            stacks: HashMap::default(),
            placed: Vec::new(),
            targets: Vec::new(),
            mount: None,
            layout: crate::layout::Memo::default(),
            pointer: Pointer::default(),
            scroll: Scroll::default(),
            focus: Focus::default(),
            typing: Typing::default(),
        }
    }

    /// Mounts the view inside `layer` (a card that places and clips it, made with `create`)
    /// instead of at the scene's root. Set before the first commit.
    pub fn mount_under(&mut self, layer: LayerId) {
        self.mount = Some(layer);
    }

    /// A layer of the caller's own on this view's scene (the card a view is mounted in): its
    /// id comes from the same allocator as the view's, as one scene needs (two allocators gave
    /// the view's first layer the card's id).
    pub fn create(
        &mut self,
        tx: &mut Transaction,
        parent: Option<LayerId>,
        content: kestrel_scene::Content,
    ) -> LayerId {
        self.ids.create(tx, parent, content)
    }

    /// Removes a layer of the caller's own (`create`) and everything in it: the view too, when
    /// it is mounted there.
    pub fn remove(&mut self, tx: &mut Transaction, layer: LayerId) {
        self.ids.remove(tx, layer);
    }

    /// Starts over as a fresh view on the same scene, for other content on the same surface (a
    /// kept panel surface shown with another panel): nothing mounted, no hover, focus, scroll
    /// or typing, not mounted anywhere. The id allocator stays, so no id still on the scene is
    /// handed out again. What this view mounted must be removed first (`remove` the layer it
    /// was mounted under).
    pub fn renew(&mut self) {
        *self = Ui {
            ids: std::mem::take(&mut self.ids),
            ..Ui::new()
        };
    }

    /// The element (of the last commit) whose path ends in `suffix` (after a `/`, as `path`
    /// writes it): `"vis/#0"` (an element keyed `vis`, its first child). The first in paint
    /// order when more than one does.
    pub fn find(&self, suffix: &str) -> Option<Id> {
        self.placed
            .iter()
            .map(|p| p.id)
            .find(|id| self.ends_in(*id, suffix))
    }

    /// Whether the path of `id` ends in `suffix` at a name's start (`find`), read name by name
    /// from the mounted elements without writing the path.
    fn ends_in(&self, id: Id, suffix: &str) -> bool {
        let mut at = Some(id);
        let mut names = suffix.rsplit('/').peekable();
        while let Some(seg) = names.next() {
            let Some(m) = at.and_then(|a| self.mounted.get(&a)) else {
                return false;
            };
            if !m.name.is_written(seg) {
                return false;
            }
            // The suffix's first name may be all of the path or follow a `/` in it.
            if names.peek().is_none() {
                return true;
            }
            at = m.up;
        }
        true
    }

    /// The readable path of a mounted element: its ancestors' names and its own, each after a
    /// `/` (`/stack/#1`; a key's `/` written `%2F`). For people: element lists, traces,
    /// warnings, tests.
    pub fn path(&self, id: Id) -> String {
        let mut line = Vec::new();
        let mut at = Some(id);
        while let Some(a) = at {
            match self.mounted.get(&a) {
                Some(m) => {
                    line.push(&m.name);
                    at = m.up;
                }
                // Not mounted (yet): only the number.
                None => return format!("{a:?}"),
            }
        }
        let mut out = String::new();
        for (n, name) in line.iter().rev().enumerate() {
            if n > 0 {
                out.push('/');
            }
            name.write(&mut out);
        }
        out
    }

    /// A mounted element's own key, if it was given one (`El::key`).
    pub fn key_of(&self, id: Id) -> Option<&str> {
        match &self.mounted.get(&id)?.name {
            crate::id::Name::Key(k) => Some(k),
            _ => None,
        }
    }

    /// A mounted element's box, in the box of the element it sits in.
    pub fn rect_of(&self, id: Id) -> Option<Rect> {
        self.mounted.get(&id).map(|m| m.look.rect)
    }

    /// What the last commit placed, in paint order.
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    /// The text a mounted element draws itself (a run, a glyph), if it draws one: for element
    /// lists and layout checks (where its words start).
    pub fn text_of(&self, id: Id) -> Option<&kestrel_scene::text::TextRun> {
        self.mounted.get(&id)?.look.text()
    }

    /// Whether a mounted element paints a box of its own at rest (a fill, an edge or a
    /// picture that can be seen), not counting what it holds: for layout checks.
    pub fn paints(&self, id: Id) -> bool {
        self.mounted.get(&id).is_some_and(|m| m.look.paints())
    }
}
