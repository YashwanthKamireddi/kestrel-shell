//! CPU, memory and CPU temperature from /proc and hwmon (the GPU's load: `gpu`), and
//! what holds the desktop up (`Stall`). These have no change events, so they are sampled every
//! few seconds (`PERIOD`), and only reported when a shown value changes.
//!
//! A busy CPU is not a stall (Apple, WWDC23 10248: "High CPU Usage also doesn't imply that the
//! main thread is unresponsive"): a build on every core leaves the desktop as quick as ever when
//! nothing of the desktop waits. What is measured is the waiting itself, as the kernel counts it:
//! the time the compositor's and the shell's main threads were ready to run with no CPU for them
//! (their run delay, schedstat), and the time every task on the machine waited on memory or the
//! disk (PSI "full", Documentation/accounting/psi.rst). That time per `PERIOD` is put in Apple's
//! hang tiers (`TIERS`: 100 ms a hitch, 250 a microhang, 500 a hang), counted for `kestrel
//! health` (`waits`). From the microhang tier the desktop stalls and the culprit is named: the
//! busiest process (a CPU wait) or the one holding the most memory (a memory or disk wait).
//! Measured 2026-12-15 on the user's machine under a build on every core (load 49): the compositor's
//! main thread waited 4.8 ms in 6 s; a stall is far above that.
//!
//! A process that keeps a whole core busy on its own for long (`HOLD`) is named too, unless it
//! was started from a terminal (`from_terminal`): a build, a test run or an agent the user started
//! there is the user's on purpose; a GUI app or a daemon spinning a core is what the user does not know of.
//!
//! One reader: every `PERIOD` each core's, process's and GPU client's time is read once (`read`,
//! about 6 ms under load for 285 processes; the GPU's clients found once per process,
//! `gpu::Clients`), and kept as the starting point of Command's first reading of the machine
//! (`last`, `detail_now`), so what runs opens over the last few seconds at once instead of
//! waiting 100 ms for a span of its own (the system pop-up took 131 ms to open).

use futures::{SinkExt, Stream};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

mod gpu;
mod group;
mod machine;

pub use group::{AppKind, AppUse};
pub use machine::{Disk, Sensor};

const PERIOD: Duration = Duration::from_secs(3);

/// How many of the last readings the history keeps: two minutes at `PERIOD` (Stats' line
/// chart keeps 60 points, Windows' Task Manager 60 seconds; the bar draws the newest few).
pub const HISTORY: usize = 40;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Percent, rounded.
    pub cpu: u8,
    pub mem: u8,
    /// Degrees C.
    pub temp: Option<u8>,
    /// The GPU's load, percent (its busiest engine), while one draws for this user.
    pub gpu: Option<u8>,
    /// The last `HISTORY` readings, oldest first, one per `PERIOD`: the bar's and the System
    /// page's charts (a chart drawn from the same readings everywhere).
    pub history: History,
    /// What holds the desktop up now, if anything.
    pub stall: Option<Stall>,
}

/// The last readings, oldest first (`HISTORY` at most each): CPU and memory percent, the
/// GPU's load (0 while none draws) and the CPU's temperature (degrees C, 0 unread).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub cpu: std::collections::VecDeque<u8>,
    pub mem: std::collections::VecDeque<u8>,
    pub gpu: std::collections::VecDeque<u8>,
    pub temp: std::collections::VecDeque<u8>,
}

impl History {
    fn push(&mut self, cpu: u8, mem: u8, gpu: u8, temp: u8) {
        for (q, v) in [
            (&mut self.cpu, cpu),
            (&mut self.mem, mem),
            (&mut self.gpu, gpu),
            (&mut self.temp, temp),
        ] {
            if q.len() == HISTORY {
                q.pop_front();
            }
            q.push_back(v);
        }
    }
}

/// What holds the desktop up: the process, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stall {
    pub pid: u32,
    pub name: String,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The compositor or the shell waited this long (ms, over the last `PERIOD`) for a CPU; the
    /// process was the busiest then.
    Cpu(u32),
    /// Every task waited on memory or the disk this long (ms, over the last `PERIOD`); the
    /// process holds the most memory.
    Memory(u32),
    /// It has kept a whole core busy on its own for this many seconds.
    Holds(u32),
}

/// Apple's hang tiers (WWDC23 10248), ms: a hitch, a microhang, a hang.
pub const TIERS: [(u32, &str); 3] = [(100, "hitch"), (250, "microhang"), (500, "hang")];

/// The highest tier `ms` of waiting reaches (its place in `TIERS`).
pub fn tier(ms: u32) -> Option<usize> {
    TIERS.iter().rposition(|(at, _)| ms >= *at)
}

/// The desktop stalls from this much waiting in one `PERIOD` (the microhang tier), and still
/// does while a period's waiting stays at a hitch or more.
const STALL_MS: u32 = TIERS[1].0;
const STILL_MS: u32 = TIERS[0].0;

/// The desktop's waits counted per tier since kestrel started (`kestrel health`).
static WAITS: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

/// The desktop's waits counted per tier (`TIERS`) since kestrel started.
pub fn waits() -> [u32; 3] {
    WAITS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// A process holding at least this share of one core in every period…
const HOLD_SHARE: f32 = 90.0;
/// …for this long holds the CPU.
const HOLD: Duration = Duration::from_secs(60);

fn cpu_times() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    let line = s.lines().next()?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    let idle = v.get(3)? + v.get(4).unwrap_or(&0);
    Some((v.iter().sum(), idle))
}

fn mem() -> Option<u8> {
    let s = std::fs::read_to_string("/proc/meminfo").ok()?;
    let get = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))?
            .split_whitespace()
            .nth(1)?
            .parse::<f64>()
            .ok()
    };
    let total = get("MemTotal:")?;
    let avail = get("MemAvailable:")?;
    Some(((1.0 - avail / total) * 100.0).round() as u8)
}

/// The CPU package's temperature now, degrees C (`temp_file`, found once).
fn temp_now() -> Option<u8> {
    static FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let v = std::fs::read_to_string(FILE.get_or_init(temp_file).as_ref()?).ok()?;
    Some((v.trim().parse::<u32>().ok()? / 1000).min(255) as u8)
}

/// The CPU package sensor (coretemp "Package id 0", or k10temp "Tctl").
fn temp_file() -> Option<PathBuf> {
    for e in std::fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
        if !matches!(name.trim(), "coretemp" | "k10temp" | "zenpower") {
            continue;
        }
        for i in 1..10 {
            let label = std::fs::read_to_string(e.path().join(format!("temp{i}_label")))
                .unwrap_or_default();
            if label.starts_with("Package")
                || label.starts_with("Tctl")
                || i == 1 && label.is_empty()
            {
                return Some(e.path().join(format!("temp{i}_input")));
            }
        }
    }
    None
}

/// A PSI file's stalled time so far, µs, on its `kind` line ("some" or "full").
fn psi_total(path: &std::path::Path, kind: &str) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    psi_parse(&text, kind)
}

fn psi_parse(text: &str, kind: &str) -> Option<u64> {
    text.lines()
        .find(|l| l.starts_with(kind))?
        .split_whitespace()
        .find_map(|f| f.strip_prefix("total="))?
        .parse()
        .ok()
}

/// The compositor's pid: Hyprland writes it first in its instance's lock file.
fn compositor_pid() -> Option<String> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let run = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let lock = std::fs::read_to_string(format!("{run}/hypr/{sig}/hyprland.lock")).ok()?;
    let pid = lock.lines().next()?.trim();
    (!pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())).then(|| pid.to_string())
}

/// The desktop's main threads' scheduler files: the compositor's and this shell's
/// (`/proc/PID/task/PID/schedstat`). Threads, not cgroups: a cgroup holds whatever was started
/// in it (the rig's shell shares one with the builds started beside it, and read their wait as
/// its own).
fn desktop_threads() -> Vec<PathBuf> {
    [Some(std::process::id().to_string()), compositor_pid()]
        .into_iter()
        .flatten()
        .map(|p| PathBuf::from(format!("/proc/{p}/task/{p}/schedstat")))
        .filter(|f| f.exists())
        .collect()
}

/// A thread's run delay so far, µs: the time it was ready to run with no CPU for it
/// (schedstat's second field, ns; Documentation/scheduler/sched-stats.rst).
fn run_delay(f: &std::path::Path) -> Option<u64> {
    let text = std::fs::read_to_string(f).ok()?;
    let ns: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    Some(ns / 1000)
}

/// The waiting so far, µs: each of the desktop's main threads' for a CPU, and every task's on
/// memory and on the disk.
#[derive(Clone, Default)]
struct Waited {
    cpu: Vec<u64>,
    memory: u64,
}

fn waited(threads: &[PathBuf]) -> Waited {
    let root = std::path::Path::new("/proc/pressure");
    Waited {
        cpu: threads.iter().map(|f| run_delay(f).unwrap_or(0)).collect(),
        memory: psi_total(&root.join("memory"), "full").unwrap_or(0)
            + psi_total(&root.join("io"), "full").unwrap_or(0),
    }
}

impl Waited {
    /// The waiting between `self` and `now`, ms: the desktop's thread that waited longest for a
    /// CPU, and the wait on memory and the disk.
    fn since(&self, now: &Waited) -> (u32, u32) {
        let ms = |a: u64, b: u64| (b.saturating_sub(a) / 1000).min(u64::from(u32::MAX)) as u32;
        let cpu = self
            .cpu
            .iter()
            .zip(&now.cpu)
            .map(|(a, b)| ms(*a, *b))
            .max()
            .unwrap_or(0);
        (cpu, ms(self.memory, now.memory))
    }
}

/// Whether process `pid` was started from a terminal: it or a process above it has a
/// pseudo-terminal as its terminal (Unix98 pty majors 136-143). An agent's shell has none of its
/// own (setsid) but its agent has. A daemon that left its parent (sccache) and an app the
/// compositor started have none.
pub fn from_terminal(pid: u32) -> bool {
    let mut pid = pid;
    for _ in 0..64 {
        if pid <= 1 {
            return false;
        }
        let Some((ppid, tty)) = parent_and_tty(pid) else {
            return false;
        };
        if (136..=143).contains(&((tty >> 8) & 0xfff)) {
            return true;
        }
        pid = ppid;
    }
    false
}

/// A process's parent and its terminal (`/proc/PID/stat`'s 4th and 7th fields).
fn parent_and_tty(pid: u32) -> Option<(u32, u32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let f: Vec<&str> = stat[stat.rfind(')')? + 2..].split_whitespace().collect();
    Some((
        f.get(1)?.parse().ok()?,
        f.get(4)?.parse::<i64>().ok()? as u32,
    ))
}

/// What the periods so far say about stalls: whether the desktop stalls now, and since when each
/// process has held a whole core.
#[derive(Default)]
struct Watch {
    stalled: bool,
    holding: HashMap<u32, Instant>,
}

impl Watch {
    /// The stall over one period `secs` long, from the waiting in it (ms) and each process's
    /// CPU in it (`procs`, the busiest first: pid, name, percent of one core, resident bytes).
    fn stall(
        &mut self,
        cpu_ms: u32,
        memory_ms: u32,
        procs: &[(u32, String, f32, u64)],
    ) -> Option<Stall> {
        let now = Instant::now();
        // Who has held a whole core through every period since.
        self.holding
            .retain(|pid, _| procs.iter().any(|p| p.0 == *pid && p.2 >= HOLD_SHARE));
        for p in procs.iter().filter(|p| p.2 >= HOLD_SHARE) {
            self.holding.entry(p.0).or_insert(now);
        }
        let worst = cpu_ms.max(memory_ms);
        self.stalled = worst >= STALL_MS || (self.stalled && worst >= STILL_MS);
        if self.stalled {
            let named = if memory_ms > cpu_ms {
                procs
                    .iter()
                    .max_by_key(|p| p.3)
                    .map(|p| (p, Why::Memory(memory_ms)))
            } else {
                procs.first().map(|p| (p, Why::Cpu(cpu_ms)))
            };
            if let Some((p, why)) = named {
                return Some(Stall {
                    pid: p.0,
                    name: readable(p.0, p.1.clone()),
                    why,
                });
            }
        }
        let (pid, since) = self
            .holding
            .iter()
            .filter(|(_, since)| now.saturating_duration_since(**since) >= HOLD)
            .min_by_key(|(_, since)| **since)?;
        let p = procs.iter().find(|p| p.0 == *pid)?;
        if from_terminal(*pid) {
            return None;
        }
        Some(Stall {
            pid: *pid,
            name: readable(*pid, p.1.clone()),
            why: Why::Holds(now.saturating_duration_since(*since).as_secs() as u32),
        })
    }
}

/// The service's state stream: a snapshot on start and after every change.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(1, async |mut out| {
        let temp = temp_file();
        let threads = desktop_threads();
        let mut prev = cpu_times();
        let mut clients = gpu::Clients::default();
        let Ok((mut before, c)) = tokio::task::spawn_blocking(move || {
            let r = read_cpu();
            clients.update(own(&r.1));
            (r, clients)
        })
        .await
        else {
            return;
        };
        clients = c;
        let mut gpu_before = clients.times();
        let mut history = History::default();
        let mut was = waited(&threads);
        let mut at = Instant::now();
        let mut watch = Watch::default();
        let mut last = None;
        loop {
            tokio::time::sleep(PERIOD).await;
            let now = cpu_times();
            let cpu = match (prev, now) {
                (Some((t0, i0)), Some((t1, i1))) if t1 > t0 => {
                    (100.0 * (1.0 - (i1 - i0) as f64 / (t1 - t0) as f64)).round() as u8
                }
                _ => 0,
            };
            prev = now;
            let threads2 = threads.clone();
            let Ok((taken, g, counted, w, c)) = tokio::task::spawn_blocking(move || {
                let (cores, procs, g, counted) = read(&mut clients);
                ((cores, procs), g, counted, waited(&threads2), clients)
            })
            .await
            else {
                return;
            };
            let secs = at.elapsed().as_secs_f32().max(0.001);
            at = Instant::now();
            let (cpu_ms, memory_ms) = was.since(&w);
            was = w;
            if let Some(t) = tier(cpu_ms.max(memory_ms)) {
                WAITS[t].fetch_add(1, Ordering::Relaxed);
            }
            let busiest = busiest(&before, &taken, secs);
            let gpu = gpu::busy(&gpu_before, &g, secs);
            gpu_before = g.clone();
            keep(Sample {
                at,
                taken: (taken.0.clone(), taken.1.clone(), g, counted),
                clients: c.clone(),
            });
            clients = c;
            before = taken;
            let mem = mem().unwrap_or(0);
            let temp = temp
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|v| v.trim().parse::<u32>().ok())
                .map(|m| (m / 1000).min(255) as u8);
            history.push(cpu, mem, gpu.unwrap_or(0), temp.unwrap_or(0));
            let s = State {
                cpu,
                mem,
                temp,
                gpu,
                history: history.clone(),
                stall: watch.stall(cpu_ms, memory_ms, &busiest),
            };
            if last.as_ref() != Some(&s) {
                last = Some(s.clone());
                if out.send(s).await.is_err() {
                    return;
                }
            }
        }
    })
}

/// Every process's CPU between two readings `secs` apart, the busiest first: pid, its name,
/// percent of one core, resident bytes.
fn busiest(a: &(Cores, Procs), b: &(Cores, Procs), secs: f32) -> Vec<(u32, String, f32, u64)> {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f32;
    let mut v: Vec<(u32, String, f32, u64)> =
        b.1.iter()
            .filter_map(|(pid, p)| {
                let before = a.1.get(pid)?;
                let cpu = p.ticks.saturating_sub(before.ticks) as f32 / hz / secs * 100.0;
                Some((*pid, p.name.clone(), cpu, p.rss))
            })
            .collect();
    v.sort_by(|x, y| y.2.total_cmp(&x.2));
    v
}

/// The machine as Command's Running scope and the Desk's System page show it: each core's load,
/// memory and swap, its processes and the apps they make up, its disks, sensors and traffic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    /// Percent per core.
    pub cores: Vec<u8>,
    /// Bytes: memory used and total, swap used and total.
    pub mem: (u64, u64),
    pub swap: (u64, u64),
    /// Every process of this user's that holds memory, and the busiest of everyone's (the
    /// system's too), busiest first (`between`).
    pub procs: Vec<Proc>,
    /// The CPU package's temperature, degrees C.
    pub temp: Option<u8>,
    /// The GPU, when one is drawing for the user's programs.
    pub gpu: Option<Gpu>,
    /// The processes as the apps they make up, busiest first (`group`): an app's helpers and
    /// children counted in it, a command run in a terminal on its own.
    pub apps: Vec<AppUse>,
    /// The filesystems on the machine's own drives, as full as they are.
    pub disks: Vec<Disk>,
    /// Bytes a second read from and written to the drives, and received and sent over the real
    /// network links, over the reading's span.
    pub io: (u64, u64),
    pub net: (u64, u64),
    /// The temperatures worth naming (the CPU, the graphics, the drive, the Wi-Fi card, the
    /// battery), as their drivers report them.
    pub sensors: Vec<Sensor>,
    /// Seconds since the machine started.
    pub uptime: u64,
}

impl Detail {
    /// The whole machine's load, percent: the cores' mean (what each process's `cpu` is a share
    /// of, so the rows and the header are in one unit).
    pub fn load(&self) -> f32 {
        self.cores.iter().map(|&c| f32::from(c)).sum::<f32>() / self.cores.len().max(1) as f32
    }
}

/// The GPU's load (`gpu::busy`: its busiest engine, percent) and its clock (MHz, if said).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gpu {
    pub busy: u8,
    pub mhz: Option<u32>,
}

/// A process as Command's Running scope shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    /// Percent of the whole machine (every core: GNOME System Monitor's default, btop's,
    /// Windows' Task Manager's), so the rows add up to the machine's load.
    pub cpu: f32,
    /// Resident memory, bytes.
    pub rss: u64,
    /// The user's own (only those can be ended from here).
    pub own: bool,
}

/// Per-core (total, idle) jiffies.
fn core_times() -> Vec<(u64, u64)> {
    std::fs::read_to_string("/proc/stat")
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).is_some_and(u8::is_ascii_digit))
        .map(|l| {
            let v: Vec<u64> = l
                .split_whitespace()
                .skip(1)
                .filter_map(|x| x.parse().ok())
                .collect();
            (
                v.iter().sum(),
                v.get(3).unwrap_or(&0) + v.get(4).unwrap_or(&0),
            )
        })
        .collect()
}

/// A process as read: its kernel name (`readable` makes it one people know, for the few shown),
/// CPU ticks so far, resident bytes, whether it is the user's own.
#[derive(Clone, Debug, Default)]
struct Read {
    name: String,
    ticks: u64,
    rss: u64,
    own: bool,
    /// Its parent's pid (0 for the kernel's first ones).
    ppid: u32,
}

/// Each process, everyone's.
fn processes() -> HashMap<u32, Read> {
    let uid = unsafe { libc::getuid() };
    let page = 4096u64;
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        use std::os::unix::fs::MetadataExt;
        let own = e.metadata().map(|m| m.uid()).ok() == Some(uid);
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        // The name is in parentheses and may hold spaces: split after the last ')'.
        let (Some(a), Some(b)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = stat[a + 1..b].to_string();
        let f: Vec<&str> = stat[b + 2..].split_whitespace().collect();
        // Fields after the name: state(0) ... utime(11) stime(12) ... rss(21).
        let ticks = f.get(11).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0)
            + f.get(12).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let rss = f.get(21).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * page;
        let ppid = f.get(1).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        out.insert(
            pid,
            Read {
                name,
                ticks,
                rss,
                own,
                ppid,
            },
        );
    }
    out
}

/// A name people know: the kernel cuts names at 15 characters ("xdg-desktop-por") and some
/// apps name their main thread ("MainThread"); then the program's file from its command line.
fn readable(pid: u32, comm: String) -> String {
    if comm.len() < 15 && comm != "MainThread" {
        return comm;
    }
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .ok()
        .and_then(|b| {
            let first = b.split(|c| *c == 0).next()?.to_vec();
            let path = String::from_utf8_lossy(&first).into_owned();
            let base = path.rsplit('/').next()?.to_string();
            (!base.is_empty()).then_some(base)
        })
        .unwrap_or(comm)
}

fn meminfo() -> ((u64, u64), (u64, u64)) {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| -> u64 {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let (mt, ma) = (get("MemTotal:"), get("MemAvailable:"));
    let (st, sf) = (get("SwapTotal:"), get("SwapFree:"));
    ((mt.saturating_sub(ma), mt), (st.saturating_sub(sf), st))
}

type Cores = Vec<(u64, u64)>;
type Procs = HashMap<u32, Read>;

/// How many of the busiest processes of other users (the system's) a reading lists, those busy
/// at all (the user's own are all listed).
const TOP: usize = 10;

/// What happened between two readings `secs` apart: each core's load and the processes (each
/// one's share of the whole machine), busiest first: every one of the user's own that holds
/// memory (a zombie holds none), the busiest others' (`TOP`, busy at all: what slows the machine
/// may be the system's) and process `keep` whatever it is (the one Command was opened on).
fn between(
    cores: &Cores,
    procs: &Procs,
    c2: &Cores,
    p2: &Procs,
    secs: f32,
    keep: Option<u32>,
) -> Detail {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f32;
    let load: Vec<u8> = cores
        .iter()
        .zip(c2)
        .map(|((t0, i0), (t1, i1))| {
            // No ticks between the readings (an offline core, a counter that went back): no
            // load. It read as 100 % (no time and no idle time came out as fully busy).
            let dt = t1.saturating_sub(*t0);
            if dt == 0 {
                return 0;
            }
            let dt = dt as f32;
            ((1.0 - i1.saturating_sub(*i0) as f32 / dt) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8
        })
        .collect();
    let n = load.len().max(1) as f32;
    let mut top: Vec<Proc> = p2
        .iter()
        .map(|(pid, p)| {
            let before = procs.get(pid).map_or(p.ticks, |b| b.ticks);
            let cpu = p.ticks.saturating_sub(before) as f32 / hz / secs * 100.0 / n;
            Proc {
                pid: *pid,
                name: p.name.clone(),
                cpu,
                rss: p.rss,
                own: p.own,
            }
        })
        .collect();
    top.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.rss.cmp(&a.rss)));
    let apps = group::group(&top, p2);
    let mut others = 0;
    top.retain(|p| {
        let busy = !p.own && p.cpu > 0.0 && others < TOP;
        others += usize::from(busy);
        (p.own && p.rss > 0) || busy || keep == Some(p.pid)
    });
    for p in &mut top {
        p.name = readable(p.pid, std::mem::take(&mut p.name));
    }
    let (mem, swap) = meminfo();
    Detail {
        cores: load,
        mem,
        swap,
        procs: top,
        temp: None,
        gpu: None,
        apps,
        ..Detail::default()
    }
}

/// Every core's and process's time now.
fn read_cpu() -> (Cores, Procs) {
    (core_times(), processes())
}

/// The user's own processes (only their GPU clients can be read).
fn own(procs: &Procs) -> impl Iterator<Item = u32> + '_ {
    procs.iter().filter(|(_, p)| p.own).map(|(pid, _)| *pid)
}

/// Everything a reading takes, at one moment: each core's and process's time, the GPU's
/// clients' engine time (`clients` brought up to date first) and the drives' and links' byte
/// counts.
fn read(clients: &mut gpu::Clients) -> (Cores, Procs, gpu::Times, machine::Counters) {
    let (cores, procs) = read_cpu();
    clients.update(own(&procs));
    let g = clients.times();
    (cores, procs, g, machine::Counters::now())
}

/// `between` (process `keep` listed whatever its share), with the GPU's load over `gpu` (its
/// two readings and the span between), the drives' and links' traffic over `counted`, and the
/// temperatures, disks and uptime now.
fn reading(
    a: (&Cores, &Procs),
    b: (&Cores, &Procs),
    secs: f32,
    gpu: (&gpu::Times, &gpu::Times, f32),
    counted: (&machine::Counters, &machine::Counters),
    keep: Option<u32>,
) -> Detail {
    let mut d = between(a.0, a.1, b.0, b.1, secs, keep);
    d.temp = temp_now();
    d.gpu = gpu::busy(gpu.0, gpu.1, gpu.2).map(|busy| Gpu {
        busy,
        mhz: gpu::mhz(),
    });
    (d.io, d.net) = counted.0.rates(counted.1, secs);
    d.disks = machine::disks();
    d.sensors = machine::sensors();
    d.uptime = machine::uptime();
    d
}

/// The shortest span a CPU share is read over: one clock tick is 10 ms, so a process's share
/// over 100 ms is within a few percent.
const FIRST: Duration = Duration::from_millis(100);
/// Then a reading every so often while it is open.
const STEP: Duration = Duration::from_millis(1500);

/// A reading's starting point: every core's, process's and GPU client's time when it was
/// taken, and where the GPU's clients are read (so the reading that ends its span reads the same
/// few files, not every descriptor again). The service keeps its own every `PERIOD` (`last`).
#[derive(Clone, Debug)]
struct Sample {
    at: Instant,
    taken: (Cores, Procs, gpu::Times, machine::Counters),
    clients: gpu::Clients,
}

/// A sample older than this is taken again: a CPU share over many seconds is not "now".
const SAMPLE_FRESH: Duration = Duration::from_secs(5);

impl Sample {
    /// Still good as a starting point (`SAMPLE_FRESH`).
    fn fresh(&self) -> bool {
        self.at.elapsed() <= SAMPLE_FRESH
    }
}

/// The service's last two readings (`stream`), newest last: the first reading's starting point
/// (`detail_now`). Two, so one just taken (under `FIRST` old) never makes it wait: the one before
/// it is a `PERIOD` older.
static LAST: std::sync::Mutex<[Option<Sample>; 2]> = std::sync::Mutex::new([None, None]);

fn keep(s: Sample) {
    if let Ok(mut l) = LAST.lock() {
        l[0] = l[1].take();
        l[1] = Some(s);
    }
}

/// The newest of the service's readings at least `FIRST` old and still fresh.
fn last() -> Option<Sample> {
    let l = LAST.lock().ok()?;
    l.iter()
        .rev()
        .flatten()
        .find(|s| s.at.elapsed() >= FIRST && s.fresh())
        .cloned()
}

/// A starting point now (`Sample`).
async fn sample() -> Sample {
    let at = Instant::now();
    let (taken, clients) = tokio::task::spawn_blocking(|| {
        let mut c = gpu::Clients::default();
        (read(&mut c), c)
    })
    .await
    .unwrap_or_default();
    Sample { at, taken, clients }
}

/// A reading now, what Command's Running scope opens with: over the span since the service's
/// last reading (at most a `PERIOD` old, so it opens at once: one read of every process), else
/// over a fresh `FIRST`. Process `keep` listed whatever its share.
pub async fn detail_now(keep: Option<u32>) -> Detail {
    let from = match last() {
        Some(s) => s,
        None => sample().await,
    };
    if let Some(left) = FIRST.checked_sub(from.at.elapsed()) {
        tokio::time::sleep(left).await;
    }
    let Sample {
        at,
        taken: (cores, procs, gpu_from, counted_from),
        clients,
    } = from;
    tokio::task::spawn_blocking(move || {
        // The same clients as the start (a client that came since counts nothing yet).
        let now = read_cpu();
        let gpu_now = clients.times();
        let counted_now = machine::Counters::now();
        let secs = at.elapsed().as_secs_f32().max(0.001);
        reading(
            (&cores, &procs),
            (&now.0, &now.1),
            secs,
            (&gpu_from, &gpu_now, secs),
            (&counted_from, &counted_now),
            keep,
        )
    })
    .await
    .unwrap_or_default()
}

/// Readings every `STEP` while polled, process `keep` listed in each.
pub fn detail(keep: Option<u32>) -> impl Stream<Item = Detail> {
    crate::stream::channel(1, async move |mut out| {
        let mut clients = gpu::Clients::default();
        let Ok((mut last, c)) = tokio::task::spawn_blocking(move || {
            let r = read(&mut clients);
            (r, clients)
        })
        .await
        else {
            return;
        };
        clients = c;
        let mut at = Instant::now();
        loop {
            tokio::time::sleep(STEP).await;
            let Ok((now, c)) = tokio::task::spawn_blocking(move || {
                let r = read(&mut clients);
                (r, clients)
            })
            .await
            else {
                return;
            };
            clients = c;
            let secs = at.elapsed().as_secs_f32();
            at = Instant::now();
            let d = reading(
                (&last.0, &last.1),
                (&now.0, &now.1),
                secs,
                (&last.2, &now.2, secs),
                (&last.3, &now.3),
                keep,
            );
            last = now;
            if out.send(d).await.is_err() {
                return;
            }
        }
    })
}

/// The processes the session itself is made of: ending one ends the desktop (the compositor,
/// the shell, sound, the bus, the portals). The one list both the bar's slowdown item and Command's
/// Processes scope ask, so no surface offers to end them.
pub fn vital(name: &str) -> bool {
    matches!(
        name,
        "Hyprland"
            | "kestrel"
            | "systemd"
            | "pipewire"
            | "pipewire-pulse"
            | "wireplumber"
            | "dbus-broker"
            | "dbus-daemon"
            | "Xwayland"
            | "xdg-desktop-portal"
            | "xdg-desktop-portal-hyprland"
    )
}

/// Asks process `pid` to end (SIGTERM, as a window's close button asks), never one the session
/// is made of (`vital`, read from the process itself, so no caller can skip it): the one way
/// kestrel ends a process. The kernel refuses another user's; either refusal is said.
pub fn end(pid: u32) -> Result<(), String> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map_err(|_| "It has ended already".to_string())?;
    let name = readable(pid, comm.trim().to_string());
    if vital(&name) {
        return Err(format!("{name} is part of the desktop"));
    }
    // Safety: a signal to a pid; the kernel refuses another user's.
    if unsafe { libc::kill(pid as i32, libc::SIGTERM) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// When process `pid` started (`/proc/PID/stat`'s 22nd field, clock ticks since boot): with its
/// pid, which process it is (a pid is given to another once it ends).
pub fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat[stat.rfind(')')? + 2..]
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

/// Done when process `pid`, the one started at `start` (`started`), has ended: its pidfd
/// (pidfd_open(2)) turns readable as it exits, so nothing is polled. Gone already, or its pid
/// another process's now: done at once.
pub async fn ended(pid: u32, start: u64) {
    use std::os::fd::{FromRawFd, OwnedFd};
    use tokio::io::{Interest, unix::AsyncFd};
    // Safety: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return;
    }
    // Safety: a descriptor just made here, owned by nothing else.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    // Checked after the descriptor holds the process: a pid given to another since is not it.
    if started(pid) != Some(start) {
        return;
    }
    // Safety: an owned descriptor, held by the AsyncFd for its whole life.
    let Ok(fd) = (unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }) else {
        return;
    };
    let _ = fd.readable().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hz() -> u64 {
        unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64
    }

    fn p(name: &str, ticks: u64, rss: u64) -> Read {
        Read {
            name: name.to_string(),
            ticks,
            rss,
            own: true,
            ppid: 1,
        }
    }

    #[test]
    fn core_load_is_the_share_not_idle() {
        // (total, idle) ticks per core, before and after.
        let before = vec![(1000, 800), (1000, 1000), (5, 5)];
        let after = vec![(1100, 825), (1100, 1100), (5, 5)];
        let d = between(&before, &Procs::new(), &after, &Procs::new(), 1.0, None);
        assert_eq!(
            d.cores,
            [75, 0, 0],
            "a core with no ticks between is idle, not NaN"
        );
    }

    #[test]
    fn a_counter_that_went_backwards_reads_as_nothing() {
        let d = between(
            &vec![(1000, 900)],
            &Procs::new(),
            &vec![(900, 950)],
            &Procs::new(),
            1.0,
            None,
        );
        assert_eq!(
            d.cores,
            [0],
            "no time between the readings: no load, never wrapped round"
        );
    }

    #[test]
    fn busiest_processes_first_as_shares_of_the_whole_machine() {
        let hz = hz();
        let before: Procs = [(1, p("a", 0, 1)), (2, p("b", 0, 5)), (3, p("c", 0, 9))].into();
        // In one second on two cores: a used half a core, b a whole one, c nothing; d is new.
        let after: Procs = [
            (1, p("a", hz / 2, 1)),
            (2, p("b", hz, 5)),
            (3, p("c", 0, 9)),
            (4, p("d", 3 * hz, 2)),
        ]
        .into();
        let cores = vec![(0, 0), (0, 0)];
        let cores2 = vec![(100, 0), (100, 50)];
        let d = between(&cores, &before, &cores2, &after, 1.0, None);
        let names: Vec<&str> = d.procs.iter().map(|p| p.name.as_str()).collect();
        // A process not seen before counts nothing yet; equal shares go by memory.
        assert_eq!(names, ["b", "a", "c", "d"]);
        assert!(
            (d.procs[0].cpu - 50.0).abs() < 0.01,
            "a core of two is half"
        );
        assert!((d.procs[1].cpu - 25.0).abs() < 0.01);
        // The rows add up to the machine's load (one core full, one half: 75 %).
        let rows: f32 = d.procs.iter().map(|p| p.cpu).sum();
        assert!((rows - 75.0).abs() < 0.01 && (d.load() - 75.0).abs() < 0.01);
    }

    #[test]
    fn the_users_own_and_the_ten_busiest_others() {
        let other = |ticks: u64| Read {
            own: false,
            ..p("root", ticks, 1)
        };
        // Thirty of the system's, ten of them idle; three of the user's, one a zombie.
        let before: Procs = (0..30)
            .map(|i| (i, other(0)))
            .chain((30..33).map(|i| (i, p("mine", 0, 0))))
            .collect();
        let after: Procs = (0u32..30)
            .map(|i| (i, other(u64::from(i.saturating_sub(10)))))
            .chain([(30, p("mine", 0, 4)), (31, p("mine", 0, 4))])
            .chain([(32, p("zombie", 0, 0))])
            .collect();
        let d = between(&vec![], &before, &vec![], &after, 2.0, Some(3));
        let others: Vec<u32> = d.procs.iter().filter(|p| !p.own).map(|p| p.pid).collect();
        assert_eq!(others[..10], [29, 28, 27, 26, 25, 24, 23, 22, 21, 20]);
        // The one it was opened on, idle as it is.
        assert_eq!(others[10..], [3]);
        let mine: Vec<u32> = d.procs.iter().filter(|p| p.own).map(|p| p.pid).collect();
        assert_eq!(mine.len(), 2, "a zombie holds no memory: not listed");
    }
}
