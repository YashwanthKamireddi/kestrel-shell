//! kestrel: a native desktop shell for Hyprland.

mod app;
mod apptheme;
mod clocks;
mod config;
mod disk;
mod guard;
mod history;
mod hypr_settings;
mod idle;
mod ipc;
mod lock;
mod look;
mod lua;
#[cfg(feature = "memtrace")]
mod memtrace;
mod modules;
mod motion;
mod panels;
mod prompt;
mod render;
mod screens;
mod screentime;
mod subs;
// The system-integration crate, under its short name.
pub(crate) use kestrel_services as services;
mod shell;
mod state;
mod theme;
mod ui;
mod watchdog;

/// Asks the running shell which screen, window or region to share, for the portal
/// (xdg-desktop-portal-hyprland's picker contract, read from its source,
/// `src/shared/ScreencopyShared.cpp`): its lists come in the environment
/// (`XDPH_WINDOW_SHARING_LIST`, `XDPH_OUTPUT_SHARING_LIST`), `--allow-token` among the
/// arguments; the answer is one line `[SELECTION]<flags>/<what>` on standard output, nothing
/// when cancelled. Nothing is drawn here: the shell's own picker asks (`App::share_pick`).
fn share_pick(args: &[String]) -> anyhow::Result<()> {
    let ask = serde_json::json!({
        "windows": std::env::var("XDPH_WINDOW_SHARING_LIST").unwrap_or_default(),
        "allow_token": args.iter().any(|a| a == "--allow-token"),
    });
    if !ipc::send(&format!("share-pick {ask}")) {
        eprintln!("[XDPH_PICKER_ERROR] kestrel is not running");
        std::process::exit(1);
    }
    Ok(())
}

/// `kestrel dmenu [prompt]`: the lines on standard input shown in the launcher (Noctalia's
/// dmenu mode, as rofi and fuzzel offer it); the chosen line printed, nothing (exit 1) when
/// cancelled. Scripts pick through the launcher.
fn dmenu(args: &[String]) -> anyhow::Result<()> {
    use std::io::Read;
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let lines: Vec<&str> = input.lines().filter(|l| !l.trim().is_empty()).collect();
    let ask = serde_json::json!({
        "lines": lines,
        "prompt": args.get(1..).map(|a| a.join(" ")).unwrap_or_default(),
    });
    match ipc::ask(&format!("dmenu {ask}")) {
        Some(choice) if !choice.trim().is_empty() => {
            println!("{}", choice.trim_end());
            Ok(())
        }
        Some(_) => std::process::exit(1),
        None => {
            eprintln!("kestrel is not running");
            std::process::exit(2);
        }
    }
}

fn main() -> anyhow::Result<()> {
    // The shortcuts helper (`services::keys`), run as root through pkexec: nothing else of the
    // shell is touched before it (no config, no logging, no TLS).
    if std::env::args().nth(1).is_some_and(|a| a == "keys-helper") {
        return Ok(services::keys::helper()?);
    }
    memory_policy();
    // The update count's first look-up stays out of the shell's first minute from here.
    services::updates::started();
    // TLS (weather, updates) through ring, installed once before any request.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The screen-share picker xdg-desktop-portal-hyprland starts (`custom_picker_binary`,
    // ~/.config/hypr/xdph.conf): the running shell asks, its answer goes to the portal.
    let called = std::env::args_os()
        .next()
        .map(std::path::PathBuf::from)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    if called == "kestrel-share-picker" || args.first().is_some_and(|a| a == "share-pick") {
        return share_pick(&args);
    }
    if args.first().is_some_and(|a| a == "dmenu") {
        return dmenu(&args);
    }
    // Started by the browser for the "kestrel media" extension (it passes its origin).
    if args
        .first()
        .is_some_and(|a| a.starts_with("chrome-extension://"))
    {
        services::browser_host::run();
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "prompt") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,warn") };
        }
        env_logger();
        return prompt::run();
    }
    // The tray's watcher: its own process (kestrel-tray.service), as KDE keeps it in kded
    // apart from the shell. It holds which apps are in the tray; never restarted by an update
    // of the shell or the prompts, so no tray-resident app ever sees the tray go (Spotify then
    // shows its window).
    if args.first().is_some_and(|a| a == "tray") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,kestrel_services=info,warn") };
        }
        env_logger();
        return tray_watcher();
    }
    // The idle manager: its own process (src/idle, kestrel-idle.service), as COSMIC runs
    // cosmic-idle apart from its shell: the lock and suspend triggers never die with the shell.
    // `kestrel idle status | inhibit …` ask the running one.
    if args.first().is_some_and(|a| a == "idle") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,kestrel_services=info,warn") };
        }
        env_logger();
        return idle::main(&args[1..]);
    }
    // The lock screen: its own process (src/lock), started by the idle manager (kestrel idle,
    // or hypridle's lock_cmd).
    if args.first().is_some_and(|a| a == "lock") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,warn") };
        }
        env_logger();
        return lock::run();
    }
    if !args.is_empty() {
        if args[0] == "--help" || args[0] == "-h" {
            println!("kestrel                 run the shell");
            println!(
                "kestrel toggle <panel>  launcher | control | media | calendar | notifications | power"
            );
            println!("kestrel close           close the open panel");
            println!("kestrel lock            lock the session (the lock screen, docs/LOCK.md)");
            println!(
                "kestrel idle status     the idle manager: what it will do, what holds it off (docs/IDLE.md)"
            );
            println!(
                "kestrel idle inhibit    Caffeine on, off or toggle (default) in the idle manager"
            );
            println!(
                "kestrel health          what each service is doing (running, restarting, failed)"
            );
            println!("kestrel focus bar       move along the bar's buttons with the keys");
            println!(
                "kestrel wallpaper play | pause | toggle | status   the live wallpaper (docs/LIVE-WALLPAPER.md)"
            );
            println!(
                "kestrel dmenu [prompt]  choose one of the lines on standard input in the launcher"
            );
            return Ok(());
        }
        if !ipc::send(&args.join(" ")) {
            eprintln!("kestrel is not running");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::var_os("RUST_LOG").is_none() {
        // Safety: single-threaded at this point.
        unsafe { std::env::set_var("RUST_LOG", "kestrel=info,warn") };
    }
    env_logger();
    kestrel_runtime::application(app::boot, app::update)
        .on_sync(app::sync)
        .subscription(app::subscription)
        .on_input(app::Message::CoreInput)
        .on_configured(|_| app::Message::Configured)
        .on_output(app::Message::Output)
        .run()?;
    Ok(())
}

/// Minimal stderr logger honouring RUST_LOG's level for kestrel.
/// `kestrel tray`: the tray's watcher and nothing else, until the session ends.
fn tray_watcher() -> anyhow::Result<()> {
    use futures::StreamExt;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut watcher = std::pin::pin!(services::stream::forever(
                "tray-watcher",
                services::tray::watcher
            ));
            while watcher.next().await.is_some() {}
        });
    Ok(())
}

fn env_logger() {
    struct L(log::LevelFilter);
    impl log::Log for L {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= self.0
        }
        fn log(&self, r: &log::Record) {
            // kestrel's own messages at the chosen level; everyone else's warnings and errors.
            // Also which renderer was chosen (GPU or CPU, API, alpha mode): the first thing to
            // know when something draws wrong.
            let ours = self.enabled(r.metadata())
                && (r.target().starts_with("kestrel") || r.target().starts_with("iced_wgpu"));
            // The SVG parser warns about attributes it skips (`marker-start="none"` in icon
            // files) while drawing them fine: only its errors are worth a line.
            let noise = r.target().starts_with("usvg") && r.level() > log::Level::Error;
            if !noise && (ours || r.level() <= log::Level::Warn) {
                eprintln!("{} {}: {}", r.level(), r.target(), r.args());
            }
        }
        fn flush(&self) {}
    }
    let level = if std::env::var("RUST_LOG").is_ok_and(|v| v.contains("debug")) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    };
    let _ = log::set_boxed_logger(Box::new(L(level)));
    log::set_max_level(level);
}

/// How freed memory goes back to the system, set once before any thread starts.
///
/// glibc gives every thread that allocates its own arena, and after a large buffer is freed
/// it raises its mmap threshold, so later large buffers (decoded pictures, image scaling)
/// are carved from those arenas and stay there once freed. 2026-11-18 the live shell held
/// 475 MB in 12 arenas with 41 MB in use, after thumbnails had been made on background
/// threads; `malloc_trim` after each job got little of it back.
/// - Two arenas at most: threads share them instead of each keeping its own.
/// - A fixed 1 MiB mmap threshold: every buffer that size or larger is its own mapping,
///   returned to the system the moment it is freed. (Fixing it also stops glibc raising it.)
fn memory_policy() {
    // SAFETY: mallopt only changes the allocator's tuning; called first in main, before any
    // other thread exists.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
}
