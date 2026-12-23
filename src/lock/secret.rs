//! The typed password: one page of its own, kept in RAM, wiped whenever it is cleared, taken
//! or dropped.
//!
//! The page is allocated once and never grows, so no reallocation can leave a copy of the
//! password behind in freed memory. A character that would not fit is refused (PAM takes no
//! answer longer than `PAM_MAX_RESP_SIZE`, 512 bytes, either). It is `mlock`ed, so it is never
//! swapped out (the development machine has a swapfile on disk behind zram): a whole page per buffer, as
//! swaylock's `password-buffer.c` does, because locks are not counted and unlocking a page
//! shared with another buffer would unlock that one too. It is never printed: its `Debug`
//! shows nothing of it.

use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

use zeroize::Zeroize;

/// Room for the password, in bytes of UTF-8 (`PAM_MAX_RESP_SIZE` in Linux-PAM's
/// `_pam_types.h`, less the terminating NUL).
pub const CAPACITY: usize = 511;

pub struct Secret {
    /// The page, `layout()`: zeroed beyond `len`.
    page: NonNull<u8>,
    len: usize,
    /// Kept in RAM (`mlock` succeeded).
    locked: bool,
}

// Safety: the page is owned by this value alone, as a `Vec`'s buffer is.
unsafe impl Send for Secret {}

/// One page, page-aligned (so it shares its page with nothing).
fn layout() -> Layout {
    // Safety: sysconf has no preconditions.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
    let page = page.max(4096).next_power_of_two();
    Layout::from_size_align(page, page).unwrap_or_else(|_| unreachable!("a power of two"))
}

impl Secret {
    pub fn new() -> Self {
        let l = layout();
        // Safety: the layout's size is not zero.
        let Some(page) = NonNull::new(unsafe { alloc_zeroed(l) }) else {
            handle_alloc_error(l)
        };
        // Safety: the page is this allocation, `l.size()` bytes.
        let locked = unsafe { libc::mlock(page.as_ptr().cast(), l.size()) } == 0;
        if !locked {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                log::warn!(
                    "lock: the password's page is not kept in RAM ({}); it could be swapped out",
                    std::io::Error::last_os_error()
                );
            }
        }
        Self {
            page,
            len: 0,
            locked,
        }
    }

    /// The whole page.
    fn room(&mut self) -> &mut [u8] {
        // Safety: the page is `layout().size()` bytes, owned by `self`, borrowed mutably here.
        unsafe { std::slice::from_raw_parts_mut(self.page.as_ptr(), layout().size()) }
    }

    /// Adds a character; false (and nothing added) when it would not fit or is a control
    /// character.
    pub fn push(&mut self, c: char) -> bool {
        if c.is_control() {
            return false;
        }
        let mut buf = [0u8; 4];
        let bytes = c.encode_utf8(&mut buf).as_bytes();
        let (len, n) = (self.len, bytes.len());
        let fits = len + n <= CAPACITY;
        if fits {
            self.room()[len..len + n].copy_from_slice(bytes);
            self.len += n;
        }
        buf.zeroize();
        fits
    }

    /// Removes the last character, wiping its bytes.
    pub fn pop(&mut self) {
        let Some(start) = self
            .bytes()
            .iter()
            .rposition(|b| b & 0b1100_0000 != 0b1000_0000)
        else {
            return;
        };
        let len = self.len;
        self.room()[start..len].zeroize();
        self.len = start;
    }

    /// Wipes everything typed.
    pub fn clear(&mut self) {
        // Zeroes every byte of the page and empties it; the page stays.
        self.room().zeroize();
        self.len = 0;
    }

    /// Moves the password out into a new buffer and wipes this one.
    pub fn take(&mut self) -> Secret {
        let mut out = Secret::new();
        let len = self.len;
        out.room()[..len].copy_from_slice(self.bytes());
        out.len = len;
        self.clear();
        out
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// How many characters were typed (what the dots show).
    pub fn chars(&self) -> usize {
        self.bytes()
            .iter()
            .filter(|b| *b & 0b1100_0000 != 0b1000_0000)
            .count()
    }

    /// The password's bytes (UTF-8, no NUL), to hand to PAM.
    pub fn bytes(&self) -> &[u8] {
        // Safety: the first `len` bytes of the owned page, `len <= CAPACITY`.
        unsafe { std::slice::from_raw_parts(self.page.as_ptr(), self.len) }
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
        let l = layout();
        // Safety: the page was allocated with `l` (and locked with its size) in `new`.
        unsafe {
            if self.locked {
                libc::munlock(self.page.as_ptr().cast(), l.size());
            }
            dealloc(self.page.as_ptr(), l);
        }
    }
}

impl Default for Secret {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> Secret {
        let mut p = Secret::new();
        for c in s.chars() {
            assert!(p.push(c));
        }
        p
    }

    #[test]
    fn types_and_deletes_whole_characters() {
        let mut p = typed("aé€😀");
        assert_eq!(p.chars(), 4);
        p.pop();
        assert_eq!(p.bytes(), "aé€".as_bytes());
        p.pop();
        p.pop();
        assert_eq!(p.bytes(), b"a");
        p.pop();
        p.pop();
        assert!(p.is_empty());
    }

    #[test]
    fn never_grows_past_its_room() {
        let mut p = Secret::new();
        while p.push('x') {}
        assert_eq!(p.bytes().len(), CAPACITY);
        assert!(!p.push('y'));
        // Its own page, kept in RAM.
        assert_eq!(p.page.as_ptr() as usize % layout().align(), 0);
        assert!(p.locked);
    }

    #[test]
    fn refuses_control_characters() {
        let mut p = Secret::new();
        assert!(!p.push('\n'));
        assert!(!p.push('\u{8}'));
        assert!(p.is_empty());
    }

    #[test]
    fn take_moves_and_wipes() {
        let mut p = typed("hunter2");
        let ptr = p.page.as_ptr();
        let out = p.take();
        assert_eq!(out.bytes(), b"hunter2");
        assert!(p.is_empty());
        // The old buffer's bytes are zero (read through the spare room).
        // Safety: `ptr` is p's live allocation of at least 7 bytes; reading u8s is valid.
        let old = unsafe { std::slice::from_raw_parts(ptr, 7) };
        assert_eq!(old, &[0u8; 7]);
    }

    #[test]
    fn pop_wipes_the_removed_bytes() {
        let mut p = typed("ab€");
        let ptr = p.page.as_ptr();
        p.pop();
        // Safety: as above, within the allocation.
        let raw = unsafe { std::slice::from_raw_parts(ptr, 5) };
        assert_eq!(raw, b"ab\0\0\0");
    }

    #[test]
    fn debug_shows_nothing() {
        let p = typed("secret");
        assert_eq!(format!("{p:?}"), "Secret(..)");
    }
}
