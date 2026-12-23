//! The shortcuts being pressed, for showing them on screen (`kestrel keys`, KeyCastr's and Show
//! Me The Key's job). Wayland gives a key only to the focused window, so, as Show Me The Key
//! does, a helper reads the keyboards themselves (`/dev/input`, readable by root only): `kestrel
//! keys-helper`, started through pkexec (polkit action `dev.kestrel.keys`) while the display is
//! on and ending when the shell closes its input.
//!
//! What it passes on is filtered in the helper itself: only shortcuts (a key pressed with
//! Super, Ctrl or Alt held), a lone modifier tapped, and the keys that act on their own (Esc,
//! Enter, Tab, arrows, F-keys, Print…). Plain typing never leaves the privileged process, so
//! nothing typed (a password included) reaches the shell. Keys are named as on a US keyboard
//! (the physical key), as KeyCastr's default.

use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// The modifiers, as their evdev codes (left, right) and the name shown.
const MODS: [(u16, u16, &str); 4] = [
    (29, 97, "Ctrl"),
    (56, 100, "Alt"),
    (42, 54, "Shift"),
    (125, 126, "Super"),
];

/// A key's name, if it is one worth showing (`None`: unnamed).
fn name(code: u16) -> Option<&'static str> {
    const LETTERS: [(u16, &str); 26] = [
        (30, "A"),
        (48, "B"),
        (46, "C"),
        (32, "D"),
        (18, "E"),
        (33, "F"),
        (34, "G"),
        (35, "H"),
        (23, "I"),
        (36, "J"),
        (37, "K"),
        (38, "L"),
        (50, "M"),
        (49, "N"),
        (24, "O"),
        (25, "P"),
        (16, "Q"),
        (19, "R"),
        (31, "S"),
        (20, "T"),
        (22, "U"),
        (47, "V"),
        (17, "W"),
        (45, "X"),
        (21, "Y"),
        (44, "Z"),
    ];
    if let Some((_, n)) = LETTERS.iter().find(|(c, _)| *c == code) {
        return Some(n);
    }
    Some(match code {
        2 => "1",
        3 => "2",
        4 => "3",
        5 => "4",
        6 => "5",
        7 => "6",
        8 => "7",
        9 => "8",
        10 => "9",
        11 => "0",
        12 => "-",
        13 => "=",
        26 => "[",
        27 => "]",
        39 => ";",
        40 => "'",
        41 => "`",
        43 => "\\",
        51 => ",",
        52 => ".",
        53 => "/",
        57 => "Space",
        _ => return special(code),
    })
}

/// Keys that act on their own, shown even with no modifier held.
fn special(code: u16) -> Option<&'static str> {
    Some(match code {
        1 => "Esc",
        14 => "Backspace",
        15 => "Tab",
        28 | 96 => "Enter",
        59 => "F1",
        60 => "F2",
        61 => "F3",
        62 => "F4",
        63 => "F5",
        64 => "F6",
        65 => "F7",
        66 => "F8",
        67 => "F9",
        68 => "F10",
        87 => "F11",
        88 => "F12",
        99 => "Print",
        102 => "Home",
        103 => "↑",
        104 => "Page Up",
        105 => "←",
        106 => "→",
        107 => "End",
        108 => "↓",
        109 => "Page Down",
        110 => "Insert",
        111 => "Delete",
        _ => return None,
    })
}

/// What a stream of key events comes to: the shortcuts to show, as "Super+Shift+S".
#[derive(Default)]
pub struct Shortcuts {
    held: [bool; 4],
    /// A modifier pressed with nothing else since (shown alone when let go).
    lone: Option<usize>,
}

impl Shortcuts {
    /// Key `code` went down (`value` 1), up (0) or repeats (2): the shortcut to show, if any.
    pub fn key(&mut self, code: u16, value: i32) -> Option<String> {
        if let Some(i) = MODS.iter().position(|(l, r, _)| *l == code || *r == code) {
            match value {
                1 => {
                    self.held[i] = true;
                    self.lone = Some(i);
                }
                0 => {
                    self.held[i] = false;
                    // Tapped alone (Super opening the launcher): shown alone, but never Shift.
                    if self.lone.take() == Some(i) && MODS[i].2 != "Shift" {
                        return Some(MODS[i].2.to_string());
                    }
                }
                _ => {}
            }
            return None;
        }
        if value != 1 {
            return None;
        }
        self.lone = None;
        // Ctrl, Alt or Super held: a shortcut; else only a key that acts on its own (Shift
        // with a letter is typing).
        let chord = self.held[0] || self.held[1] || self.held[3];
        let key = if chord { name(code)? } else { special(code)? };
        let mut parts: Vec<&str> = [3, 0, 1, 2]
            .into_iter()
            .filter(|&i| self.held[i])
            .map(|i| MODS[i].2)
            .collect();
        parts.push(key);
        Some(parts.join("+"))
    }
}

/// Whether input device `event` ("event3") is a keyboard: it has letter keys (its key
/// capabilities, from sysfs, include KEY_A and KEY_Z), so mice and buttons are left alone.
fn is_keyboard(event: &str) -> bool {
    let caps = format!("/sys/class/input/{event}/device/capabilities/key");
    let Ok(text) = std::fs::read_to_string(caps) else {
        return false;
    };
    // Hex words, highest first, each 64 bits on this machine.
    let words: Vec<u64> = text
        .split_whitespace()
        .rev()
        .filter_map(|w| u64::from_str_radix(w, 16).ok())
        .collect();
    let has = |code: usize| {
        words
            .get(code / 64)
            .is_some_and(|w| w & (1 << (code % 64)) != 0)
    };
    has(30) && has(44)
}

/// The keyboards now, by device name, opened for reading (without blocking).
fn keyboards(open: &mut HashMap<String, OwnedFd>) {
    let Ok(dir) = std::fs::read_dir("/dev/input") else {
        return;
    };
    let now: Vec<String> = dir
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with("event") && is_keyboard(n))
        .collect();
    open.retain(|n, _| now.contains(n));
    for n in now {
        if open.contains_key(&n) {
            continue;
        }
        let path = std::ffi::CString::new(format!("/dev/input/{n}")).unwrap_or_default();
        // Safety: a plain open of a device node; the descriptor is owned at once.
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd >= 0 {
            open.insert(n, unsafe { OwnedFd::from_raw_fd(fd) });
        }
    }
}

/// `kestrel keys-helper`, as root: the shortcuts pressed on every keyboard, a line each on
/// stdout, until stdin closes (the shell let go) or stdout does. Keyboards plugged in later are
/// picked up within two seconds.
pub fn helper() -> std::io::Result<()> {
    use std::io::Write;
    let mut open: HashMap<String, OwnedFd> = HashMap::new();
    let mut found = std::time::Instant::now();
    keyboards(&mut open);
    let mut shortcuts = Shortcuts::default();
    let mut out = std::io::stdout().lock();
    // struct input_event on 64-bit Linux: a timeval (16 bytes), type, code (u16 each), value.
    const SIZE: usize = 24;
    const EV_KEY: u16 = 1;
    loop {
        if found.elapsed() > std::time::Duration::from_secs(2) {
            keyboards(&mut open);
            found = std::time::Instant::now();
        }
        let mut fds: Vec<libc::pollfd> = std::iter::once(libc::STDIN_FILENO)
            .chain(open.values().map(AsRawFd::as_raw_fd))
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // Safety: an array of pollfds of its own length.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 2000) };
        if n < 0 {
            continue;
        }
        // The shell closed its end (or went away): done.
        if fds[0].revents != 0 {
            let mut b = [0u8; 64];
            // Safety: reading into a buffer of its own size.
            let r = unsafe { libc::read(libc::STDIN_FILENO, b.as_mut_ptr().cast(), b.len()) };
            if r <= 0 {
                return Ok(());
            }
        }
        for p in fds.iter().skip(1).filter(|p| p.revents & libc::POLLIN != 0) {
            let mut buf = [0u8; SIZE * 64];
            // Safety: reading into a buffer of its own size.
            let r = unsafe { libc::read(p.fd, buf.as_mut_ptr().cast(), buf.len()) };
            if r <= 0 {
                continue;
            }
            for ev in buf[..r as usize].as_chunks::<SIZE>().0 {
                let kind = u16::from_ne_bytes([ev[16], ev[17]]);
                if kind != EV_KEY {
                    continue;
                }
                let code = u16::from_ne_bytes([ev[18], ev[19]]);
                let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                if let Some(s) = shortcuts.key(code, value) {
                    writeln!(out, "{s}")?;
                    out.flush()?;
                }
            }
        }
    }
}

/// The shortcuts pressed, from the helper (started through pkexec) for as long as the stream
/// is held: dropping it closes the helper's input, and it ends.
pub fn stream() -> impl futures::Stream<Item = String> {
    use futures::SinkExt;
    use tokio::io::AsyncBufReadExt;
    crate::stream::channel(8, async |mut out| {
        // The installed path, as the polkit policy names it (its exec.path annotation):
        // pkexec allows only that program.
        let child = tokio::process::Command::new("pkexec")
            .args(["/usr/bin/kestrel", "keys-helper"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                log::error!("keys: the helper did not start: {e}");
                return;
            }
        };
        // Held until this ends: its closing is what ends the helper.
        let _input = child.stdin.take();
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            log::error!("keys: the helper's output can't be read");
            return;
        };
        // What pkexec or the helper says (a refusal, the helper's error) goes to the log:
        // before, it went nowhere and the key overlay never showed, unsaid. A task of its own,
        // which ends when the helper does (its pipe closes).
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                log::error!("keys helper: {l}");
            }
        });
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            if out.send(l).await.is_err() {
                return;
            }
        }
        match child.wait().await {
            Ok(s) if s.success() => log::info!("keys: the helper ended"),
            Ok(s) => log::error!("keys: the helper ended with {s}"),
            Err(e) => log::error!("keys: the helper's end can't be read: {e}"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shortcuts_are_passed_on() {
        let mut s = Shortcuts::default();
        // Typing "Hi": nothing.
        assert_eq!(s.key(42, 1), None);
        assert_eq!(s.key(35, 1), None);
        assert_eq!(s.key(42, 0), None);
        assert_eq!(s.key(23, 1), None);
        // Super+Shift+S.
        s.key(125, 1);
        s.key(42, 1);
        assert_eq!(s.key(31, 1).as_deref(), Some("Super+Shift+S"));
        s.key(31, 0);
        s.key(42, 0);
        assert_eq!(s.key(125, 0), None, "not alone: a key went with it");
        // Super tapped alone; Shift tapped alone is not shown.
        s.key(125, 1);
        assert_eq!(s.key(125, 0).as_deref(), Some("Super"));
        s.key(42, 1);
        assert_eq!(s.key(42, 0), None);
        // Keys that act on their own.
        assert_eq!(s.key(1, 1).as_deref(), Some("Esc"));
        assert_eq!(s.key(103, 1).as_deref(), Some("↑"));
        // Repeats are not shown again.
        assert_eq!(s.key(103, 2), None);
    }
}
