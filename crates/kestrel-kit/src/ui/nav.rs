//! The back stack of a surface with levels (docs/ARCHITECTURE-FRONTEND-2026-12-15.md §1.2): the
//! routes from its root to the level shown, as data. A level is a page, a sub-page, a list or a
//! menu opened over it, a scope, Quick Look: each is one route, and the route holds what its
//! level is (the window a menu is for, the letters a find has typed), so whether it is open has
//! one answer, the stack. Opened on a page from outside (a bar item, a key, a command), the stack
//! is seeded from the pages' declared parents, so the same route always gives the same stack
//! (Flutter's declarative `Navigator.pages`); moving inside the surface records where the user came
//! from. One rule moves back: the head's ←, the ← key, Esc and Backspace on an empty query pop
//! one route (Raycast's Navigation: "When a user presses ESC, we automatically pop to the
//! previous component"); at the root Esc closes the surface (a window stays). A route change is
//! one whole frame: no push or pop motion.

#![deny(clippy::disallowed_methods)]

/// The routes from a surface's root (first) to the level shown (last); never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack<R> {
    routes: Vec<R>,
}

impl<R: Default> Default for Stack<R> {
    fn default() -> Self {
        Stack {
            routes: vec![R::default()],
        }
    }
}

impl<R: Clone + PartialEq> Stack<R> {
    /// The stack that leads to `route` by its declared parents (`parent`: the level one up,
    /// None at the root), as if reached by hand.
    pub fn seeded(route: R, parent: impl Fn(&R) -> Option<R>) -> Self {
        let mut routes = vec![route];
        while let Some(up) = routes.last().and_then(&parent) {
            // A table that loops would never end: it stops at a route it has passed.
            if routes.contains(&up) {
                break;
            }
            routes.push(up);
        }
        routes.reverse();
        Stack { routes }
    }

    /// The level shown.
    pub fn top(&self) -> &R {
        &self.routes[self.routes.len() - 1]
    }

    /// The level shown, to change what it holds (a menu's keyboard place, a find's letters).
    pub fn top_mut(&mut self) -> &mut R {
        let last = self.routes.len() - 1;
        &mut self.routes[last]
    }

    /// Whether it shows its root (nothing to go back to: Esc closes the surface).
    pub fn at_root(&self) -> bool {
        self.routes.len() == 1
    }

    /// To `route` from inside the surface: back down to it when it is on the stack (a page's
    /// way to the page it came from), else one more on top.
    pub fn go(&mut self, route: R) {
        match self.routes.iter().position(|r| *r == route) {
            Some(i) => self.routes.truncate(i + 1),
            None => self.routes.push(route),
        }
    }

    /// One route back, the one left; None at the root (nothing popped).
    pub fn pop(&mut self) -> Option<R> {
        if self.at_root() {
            return None;
        }
        self.routes.pop()
    }

    /// The routes from the root up.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &R> {
        self.routes.iter()
    }

    /// The newest route `f` picks, to change what it holds.
    pub fn find_mut(&mut self, f: impl Fn(&R) -> bool) -> Option<&mut R> {
        self.routes.iter_mut().rev().find(|r| f(r))
    }

    /// The newest route `f` picks taken off (a list or a question closed wherever it stands),
    /// what it held; None when there is none. The root never goes.
    pub fn remove(&mut self, f: impl Fn(&R) -> bool) -> Option<R> {
        let i = self.routes.iter().rposition(f).filter(|i| *i > 0)?;
        Some(self.routes.remove(i))
    }
}
