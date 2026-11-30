//! Decode speed and cost of a clip on this machine's GPU, for docs/LIVE-WALLPAPER.md:
//! `cargo run -p kestrel-video --profile fast --example bench -- CLIP [SECONDS]`
//!
//! Two runs: as fast as the decoder goes (the clock jumps to each next picture), then in real
//! time for SECONDS (default 10) as a wallpaper plays it, with the process's CPU time over that
//! wall time (decode only: no drawing). Memory is the process's peak resident size; the decode
//! buffers themselves are GPU memory (printed by the player's log line).

use std::time::{Duration, Instant};

use kestrel_video::{Options, Player, Status};

/// The process's CPU time so far (user + system), from /proc/self/stat (in clock ticks of
/// 1/100 s).
fn cpu() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    // Fields 14 and 15 (utime, stime) are the 12th and 13th after the name's ')' (the first
    // after it is field 3, the state letter).
    let n = |i: usize| f.get(i).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let ticks = n(11) + n(12);
    Duration::from_millis(ticks * 10)
}

/// A size line of /proc/self/status, in KiB (`VmHWM:` the peak resident, `VmRSS:` now).
fn status_kib(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap_or(0)
}

/// The player's log lines (buffer layout, start-up times) on stderr, with when they came.
struct Stderr(Instant);

impl log::Log for Stderr {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info && m.target().starts_with("kestrel_video")
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!(
                "[{:8.1} ms] {}",
                self.0.elapsed().as_secs_f64() * 1e3,
                r.args()
            );
        }
    }
    fn flush(&self) {}
}

fn main() {
    let logger = Box::leak(Box::new(Stderr(Instant::now())));
    let _ = log::set_logger(logger).map(|()| log::set_max_level(log::LevelFilter::Info));
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: bench CLIP [SECONDS] [--plain]");
        std::process::exit(2);
    };
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let path = std::path::PathBuf::from(path);
    // The decode thread raised as the shell raises it (a short EEVDF slice, then rtkit's
    // priority: `services::rtkit`), unless `--plain`.
    if !args.any(|a| a == "--plain") {
        kestrel_video::on_thread_start(kestrel_services::rtkit::raise_this_thread);
        std::thread::spawn(|| {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                rt.block_on(kestrel_services::rtkit::serve());
            }
        });
        println!("decode thread raised (short slice + rtkit)");
    } else {
        println!("decode thread at normal priority");
    }

    let rss_before = status_kib("VmRSS:");
    // As fast as it decodes: one loop of the clip.
    let opened = Instant::now();
    let player = Player::open(&path, Options::default()).unwrap_or_else(|e| panic!("{e}"));
    let info = player.info().clone();
    println!(
        "{info:?}; container read in {:.2} ms",
        opened.elapsed().as_secs_f64() * 1e3
    );
    let (t0, c0) = (Instant::now(), cpu());
    let mut now = Instant::now();
    let mut n = 0u64;
    let mut last = 0;
    let mut first = None;
    let limit = info
        .duration
        .zip(info.fps)
        .map(|(d, f)| (d.as_secs_f64() * f).round() as u64)
        .unwrap_or(300);
    while n < limit {
        if let Status::Failed(e) = player.status() {
            panic!("{e}");
        }
        match player.frame(now) {
            Some(f) if f.seq() != last => {
                last = f.seq();
                first.get_or_insert_with(|| t0.elapsed());
                n += 1;
            }
            _ => match player.next_due() {
                Some(d) => now += d.max(Duration::from_nanos(1)),
                None => std::thread::yield_now(),
            },
        }
    }
    let (wall, used) = (t0.elapsed(), cpu() - c0);
    println!(
        "fastest: {n} pictures in {:.2} s = {:.0} fps; first picture after {:.1} ms; CPU {:.0} % \
         of one core",
        wall.as_secs_f64(),
        n as f64 / wall.as_secs_f64(),
        first.unwrap_or_default().as_secs_f64() * 1e3,
        used.as_secs_f64() / wall.as_secs_f64() * 100.0
    );
    drop(player);

    // Real time, asked at 60 Hz as frame callbacks would; measured from the first picture on
    // (start-up is the line above).
    let player = Player::open(&path, Options::default()).unwrap_or_else(|e| panic!("{e}"));
    while player.frame(Instant::now()).is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let (t0, c0) = (Instant::now(), cpu());
    let mut shown = 0u64;
    let mut last = 0;
    let tick = Duration::from_micros(16_667);
    let mut next = t0;
    while t0.elapsed() < Duration::from_secs(secs) {
        let now = Instant::now();
        if let Some(f) = player.frame(now)
            && f.seq() != last
        {
            last = f.seq();
            shown += 1;
        }
        // Absolute deadlines, as vsync: a sleep of 16.7 ms each time drifts.
        next += tick;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    let (wall, used) = (t0.elapsed(), cpu() - c0);
    println!(
        "real time: {shown} pictures in {:.1} s ({:.1} fps), {} not decoded in time; CPU {:.2} % \
         of one core; resident {} MiB before, {} MiB while playing (peak {} MiB)",
        wall.as_secs_f64(),
        shown as f64 / wall.as_secs_f64(),
        player.late(),
        used.as_secs_f64() / wall.as_secs_f64() * 100.0,
        rss_before / 1024,
        status_kib("VmRSS:") / 1024,
        status_kib("VmHWM:") / 1024
    );
    drop(player);
    // The decode thread frees its decoder and buffers on its own after the drop.
    std::thread::sleep(Duration::from_millis(300));
    println!("after: resident {} MiB", status_kib("VmRSS:") / 1024);
}
