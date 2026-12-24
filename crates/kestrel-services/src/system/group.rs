//! The processes as the apps they make up, for the System page: a browser's dozens of helper
//! processes are one Brave, a build's compilers one cargo. Windows' Task Manager groups a
//! process tree under its app ("Apps", expandable to its processes); GNOME System Monitor
//! names and draws a process by the desktop entry its program is the `Exec=` of
//! (prettytable.cpp, `get_icon_from_gio`). Both here: each process is walked up its parents
//! to the app it belongs to, the highest one with a desktop entry, below what launched it (the
//! compositor, the shell, systemd); a terminal's children are not the terminal: a command run
//! in it is its own (cargo with its rustc, an agent with its tools), its shell the terminal's.
//! Nothing is read here but what the reading took (`Read::ppid`) and the desktop entries.

use super::{Proc, Procs, readable};
use std::collections::HashMap;
use std::path::PathBuf;

/// An app as the System page lists it: its processes counted together.
#[derive(Clone, Debug, PartialEq)]
pub struct AppUse {
    /// The process at its top: the one End asks to quit (a browser's main process takes its
    /// helpers with it; a command's, its children).
    pub pid: u32,
    /// Its desktop entry's name ("Brave", "kitty"), else its program's ("cargo", "java").
    pub name: String,
    /// Its desktop entry's icon, found in the icon theme.
    pub icon: Option<PathBuf>,
    pub kind: AppKind,
    /// Percent of the whole machine, its processes' together (`Proc::cpu`).
    pub cpu: f32,
    /// Resident memory, its processes' together, bytes (shared pages counted in each, as
    /// GNOME System Monitor's "Resident Memory" column).
    pub rss: u64,
    /// How many processes it is.
    pub count: u32,
    /// It can be ended from here: the user's own, and not what the session is made of
    /// (`system::vital`).
    pub endable: bool,
}

/// What an `AppUse` is, for the glyph drawn when it has no icon of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppKind {
    /// A program with a desktop entry.
    App,
    /// A command run in a terminal.
    Command,
    /// A program running in the background (a service, a daemon).
    Background,
    /// The kernel's own threads, together.
    Kernel,
}

/// The kernel's thread parent (kthreadd): its children are the kernel's own work.
const KTHREADD: u32 = 2;

/// What starts the apps: walking up stops below these (Hyprland's `exec`, the shell's launch,
/// a systemd unit, the session's login).
fn launcher(name: &str) -> bool {
    matches!(
        name,
        "systemd"
            | "Hyprland"
            | "start-hyprland"
            | "kestrel"
            | "uwsm"
            | "init"
            | "login"
            | "greetd"
            | "sddm-helper"
            | "gdm-session-wor"
            | "dbus-daemon"
            | "dbus-broker"
            | "dbus-broker-lau"
            | "dbus-run-session"
    )
}

/// Shells: a terminal's, never an app of their own (fish ships a desktop entry).
fn shell(name: &str) -> bool {
    matches!(
        name,
        "fish" | "bash" | "zsh" | "sh" | "dash" | "nu" | "xonsh" | "elvish"
    )
}

type Entry = (String, String, String);

/// `top` (every process with its share: `between`) as the apps it makes up, busiest first,
/// then by memory.
pub(super) fn group(top: &[Proc], procs: &Procs) -> Vec<AppUse> {
    let programs = crate::apps::by_program();
    let mut entries: HashMap<u32, Option<Entry>> = HashMap::new();
    let mut entry = |pid: u32| -> Option<Entry> {
        entries
            .entry(pid)
            .or_insert_with(|| {
                let comm = procs.get(&pid)?.name.clone();
                if shell(&comm) || launcher(&comm) {
                    return None;
                }
                let name = readable(pid, comm).to_lowercase();
                programs
                    .get(&name)
                    .cloned()
                    .or_else(|| crate::apps::entry_for_class(&name))
            })
            .clone()
    };
    let mut groups: HashMap<u32, AppUse> = HashMap::new();
    for p in top {
        let Some((root, kind, found)) = root_of(p.pid, procs, &mut entry) else {
            continue;
        };
        let g = groups.entry(root).or_insert_with(|| {
            let (name, icon) = match (&found, kind) {
                (_, AppKind::Kernel) => ("Linux kernel".to_string(), None),
                (Some((name, icon, _)), _) => (name.clone(), crate::icons::lookup(icon)),
                (None, _) => {
                    let comm = procs.get(&root).map(|r| r.name.clone()).unwrap_or_default();
                    (readable(root, comm), None)
                }
            };
            AppUse {
                pid: root,
                name,
                icon,
                kind,
                cpu: 0.0,
                rss: 0,
                count: 0,
                endable: kind != AppKind::Kernel
                    && procs
                        .get(&root)
                        .is_some_and(|r| r.own && !super::vital(&readable(root, r.name.clone()))),
            }
        });
        g.cpu += p.cpu;
        g.rss += p.rss;
        g.count += 1;
    }
    let mut v: Vec<AppUse> = groups.into_values().collect();
    v.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.rss.cmp(&a.rss)));
    v
}

/// The process `pid` belongs to, what that is, and its desktop entry if it has one.
fn root_of(
    pid: u32,
    procs: &Procs,
    entry: &mut impl FnMut(u32) -> Option<Entry>,
) -> Option<(u32, AppKind, Option<Entry>)> {
    let me = procs.get(&pid)?;
    if pid == KTHREADD || me.ppid == KTHREADD {
        return Some((KTHREADD, AppKind::Kernel, None));
    }
    // Its line of parents, itself first, up to (not into) what launched it.
    let mut chain = vec![pid];
    let mut at = me.ppid;
    while chain.len() < 64 && at > 1 {
        let Some(up) = procs.get(&at) else { break };
        if launcher(&up.name) {
            break;
        }
        chain.push(at);
        at = up.ppid;
    }
    let found: Vec<Option<Entry>> = chain.iter().map(|p| entry(*p)).collect();
    let terminal = found.iter().position(|e| {
        e.as_ref()
            .is_some_and(|(_, _, cats)| cats.split(';').any(|c| c == "TerminalEmulator"))
    });
    let at = match terminal {
        // Run in a terminal through its shell: the command the shell started.
        Some(t) if t >= 2 => {
            let root = chain[t - 2];
            let e = found[t - 2].clone();
            return Some((
                root,
                if e.is_some() {
                    AppKind::App
                } else {
                    AppKind::Command
                },
                e,
            ));
        }
        // The terminal itself, or its shell.
        Some(t) => t,
        // The highest with a desktop entry, else the top of the line.
        None => match found.iter().rposition(Option::is_some) {
            Some(i) => i,
            None => {
                let top = chain.len() - 1;
                return Some((chain[top], AppKind::Background, None));
            }
        },
    };
    Some((chain[at], AppKind::App, found[at].clone()))
}
