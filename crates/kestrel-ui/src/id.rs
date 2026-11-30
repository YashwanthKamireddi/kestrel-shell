//! Element identity across commits (Zed's GPUI `GlobalElementId`, Compose's stable keys): an
//! element is its parent's identity and its own name under it, the key it was given or its
//! place among its parent's children, hashed once into a `u64` as the layout lists it. Maps
//! are keyed by that number; no element builds a string per commit.
//!
//! A key and a place are told apart by construction: each is mixed in with its own seed, so the
//! key `"1"` (a notification's id) and the parent's second child never name one element (they
//! did once as strings, 2026-11-23), and a key is hashed whole, whatever it holds (a file's
//! path as a key once read as a row inside the row keyed with its folder, 2026-11-29).
//!
//! The readable path (`/stack/#1`, keys with `/` written `%2F`) is kept for people only: the
//! shots' element lists, `KESTREL_TRACE`, warnings and `Ui::find`. `Ui::path` builds it from
//! each mounted element's `Name`.

/// An element's identity in a view: the same element in the same place under the same name is
/// the same `Id` in every commit.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(u64);

impl std::fmt::Debug for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Id({:016x})", self.0)
    }
}

// wyhash's constants: odd, well mixed. Each kind of name has its own seed, so a key and a place
// are never the same input.
const ROOT: u64 = 0xa076_1d64_78bd_642f;
const KEY: u64 = 0xe703_7ed1_a0b4_28db;
const PLACE: u64 = 0x8ebc_6af0_9c88_c6e3;
const SPREAD: u64 = 0x5899_65cc_7537_4cc3;

/// wyhash's mix: the 128-bit product of the two, folded to 64 bits.
fn mix(a: u64, b: u64) -> u64 {
    let p = u128::from(a).wrapping_mul(u128::from(b));
    (p as u64) ^ ((p >> 64) as u64)
}

/// A key's own hash (whole: a `/` in it is just a byte).
pub(crate) fn key_hash(key: &str) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    h.write(key.as_bytes());
    // Its length too, so no key is another with trailing bytes that hash to nothing.
    h.write_usize(key.len());
    h.finish()
}

impl Id {
    /// The view's root element.
    pub(crate) const ROOT: Id = Id(ROOT);

    /// The child of this element keyed `key`.
    pub(crate) fn keyed(self, key: &str) -> Id {
        Id(mix(self.0 ^ KEY, key_hash(key) ^ SPREAD))
    }

    /// The unkeyed child of this element at place `i` among its children.
    pub(crate) fn placed(self, i: usize) -> Id {
        Id(mix(self.0 ^ PLACE, (i as u64) ^ SPREAD))
    }

    /// The child of this element at place `i`: by its key if it has one.
    pub(crate) fn child(self, i: usize, key: Option<&str>) -> Id {
        match key {
            Some(k) => self.keyed(k),
            None => self.placed(i),
        }
    }
}

/// An element's name under its parent, kept with what is mounted for its readable path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Name {
    /// The view's root (an empty name: paths start `/`).
    Root,
    Key(Box<str>),
    Place(u32),
}

impl Name {
    /// The name as a path writes it: a key as it is, but `%` as `%25`, `/` as `%2F`, and the
    /// `#` of a key that is `#` and digits as `%23` (so it never reads as a place; a colour
    /// key, `#4c8df6`, stays as it was); a place as `#` and the number.
    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Name::Root => {}
            Name::Key(k) => {
                for piece in escaped(k) {
                    out.push_str(piece);
                }
            }
            Name::Place(i) => {
                use std::fmt::Write;
                let _ = write!(out, "#{i}");
            }
        }
    }

    /// Whether the name is written `seg` (`write`), without writing it.
    pub(crate) fn is_written(&self, seg: &str) -> bool {
        match self {
            Name::Root => seg.is_empty(),
            Name::Key(k) => {
                let mut rest = seg;
                for piece in escaped(k) {
                    match rest.strip_prefix(piece) {
                        Some(r) => rest = r,
                        None => return false,
                    }
                }
                rest.is_empty()
            }
            Name::Place(i) => seg.strip_prefix('#').is_some_and(|n| {
                !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
                    && (n == "0" || !n.starts_with('0'))
                    && n.parse::<u64>().is_ok_and(|n| n == u64::from(*i))
            }),
        }
    }
}

/// A key in pieces as a path writes it (`Name::write`).
fn escaped(k: &str) -> impl Iterator<Item = &str> {
    let like_place = k
        .strip_prefix('#')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    k.char_indices().map(move |(at, c)| match c {
        '%' => "%25",
        '/' => "%2F",
        '#' if at == 0 && like_place => "%23",
        _ => &k[at..at + c.len_utf8()],
    })
}

#[cfg(test)]
mod tests {
    use super::{Id, Name};

    #[test]
    fn a_key_and_a_place_are_never_one_name() {
        let p = Id::ROOT.keyed("stack");
        assert_ne!(p.keyed("1"), p.placed(1));
        assert_ne!(p.keyed("#1"), p.placed(1));
        assert_ne!(p.keyed("0"), p.placed(0));
        // A key holding a `/` is one name, not a name inside another.
        assert_ne!(Id::ROOT.keyed("/a/b"), Id::ROOT.keyed("/a").keyed("b"));
        assert_ne!(Id::ROOT.keyed("a/b"), Id::ROOT.keyed("a").keyed("b"));
        // The same name under the same parent is the same element.
        assert_eq!(p.keyed("x"), Id::ROOT.keyed("stack").keyed("x"));
        assert_ne!(
            Id::ROOT.keyed("x").keyed("y"),
            Id::ROOT.keyed("y").keyed("x")
        );
    }

    #[test]
    fn a_name_is_written_as_paths_were() {
        let w = |n: Name| {
            let mut s = String::new();
            n.write(&mut s);
            assert!(n.is_written(&s), "{n:?} reads back from {s}");
            s
        };
        assert_eq!(w(Name::Key("at-/a/b".into())), "at-%2Fa%2Fb");
        assert_eq!(w(Name::Key("50%".into())), "50%25");
        assert_eq!(w(Name::Key("#0".into())), "%230");
        assert_eq!(w(Name::Key("a#0".into())), "a#0");
        assert_eq!(w(Name::Key("#4c8df6".into())), "#4c8df6");
        assert_eq!(w(Name::Place(12)), "#12");
        assert_eq!(w(Name::Root), "");
        assert!(!Name::Place(1).is_written("#01"));
        assert!(!Name::Place(1).is_written("#+1"));
        assert!(!Name::Key("#0".into()).is_written("#0"));
    }
}
