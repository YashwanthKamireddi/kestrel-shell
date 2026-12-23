//! `kestrel-msg <command…>`: sends one command line to the running shell, as `kestrel <command…>`
//! does for the commands the shell answers (toggle, volume, brightness, media, osd, screenshot,
//! pick, record, …), without loading the shell's program. Key bindings use it: Hyprland runs a
//! binding through a shell, and starting the 45 MB `kestrel` binary to write one line cost about
//! 7-9 ms of CPU and ~570 page faults on every key press (measured 2026-12-02), more under load,
//! before the shell even heard of it. This one is the standard library only (as `hyprctl` and
//! `swaymsg` are small clients of their compositors' sockets).
//!
//! Same socket, protocol and exit statuses as `ipc::send`: `$KESTREL_SOCKET`, else
//! `$XDG_RUNTIME_DIR/kestrel.sock`; one line, then the reply: nothing printed for `ok`, an
//! `error: …` (a command the shell does not know, said with what it could be) on standard
//! error with exit status 1, anything else on standard output. Exit status 2 when no shell is
//! running.
//!
//! The line starts with `t=<ns> `: CLOCK_MONOTONIC at this program's start, so the shell can
//! measure a key press to the screen from the moment the binding ran (`api::stamp` strips it;
//! `latency`), spawn included.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// `struct timespec` on 64-bit Linux, for `clock_gettime`.
#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

unsafe extern "C" {
    /// The C library's, which the standard library links already.
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
}

/// CLOCK_MONOTONIC now, in nanoseconds (0 if it cannot be read).
fn monotonic_ns() -> u64 {
    const CLOCK_MONOTONIC: i32 = 1;
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: a valid clock id and a timespec to write into.
    if unsafe { clock_gettime(CLOCK_MONOTONIC, &raw mut ts) } != 0 {
        return 0;
    }
    ts.sec as u64 * 1_000_000_000 + ts.nsec as u64
}

fn socket() -> PathBuf {
    if let Some(p) = std::env::var_os("KESTREL_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join("kestrel.sock")
}

fn main() {
    let started = monotonic_ns();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        eprintln!(
            "kestrel-msg <command…>   sends a command to the running kestrel (see kestrel --help)"
        );
        std::process::exit(2);
    }
    let Ok(mut s) = UnixStream::connect(socket()) else {
        eprintln!("kestrel is not running");
        std::process::exit(2);
    };
    // As long as `ipc::send` waits: a question the shell answers later (a picker) is let be.
    let _ = s.set_read_timeout(Some(Duration::from_secs(305)));
    let _ = s.write_all(format!("t={started} {}\n", args.join(" ")).as_bytes());
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    let reply = reply.trim_end();
    if reply.starts_with("error: ") {
        eprintln!("{reply}");
        std::process::exit(1);
    }
    if !reply.is_empty() && reply != "ok" {
        println!("{reply}");
    }
}
