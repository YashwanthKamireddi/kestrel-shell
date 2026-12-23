//! kestrel: a native desktop shell for Hyprland.

// The config and state layer, its own crate (crates/kestrel-config), named as the shell's own.
use kestrel_api as api;
use kestrel_api::paste;
use kestrel_lua as lua;
use kestrel_surfaces::{agent_setup, history, look, modules, panels, screentime, shell, ui};
#[cfg(test)]
mod api_levels;
use kestrel_config::{clocks, config, disk, hypr_settings, state};
mod app;
mod apptheme;
mod guard;
mod idle;
mod ipc;
mod latency;
mod lock;
mod mcp;
#[cfg(feature = "memtrace")]
mod memtrace;
mod prompt;
mod render;
mod screens;
mod subs;
// The system-integration crate, under its short name.
pub(crate) use kestrel_kit::theme;
pub(crate) use kestrel_services as services;
mod tint;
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
    match ipc::send(&format!("share-pick {ask}")) {
        0 => Ok(()),
        ipc::EXIT_NOT_RUNNING => {
            eprintln!("[XDPH_PICKER_ERROR] kestrel is not running");
            std::process::exit(1);
        }
        code => std::process::exit(code),
    }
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

/// `kestrel agent approve [--timeout SECONDS]`: Claude Code's `PermissionRequest` hook. The
/// hook's JSON on standard input goes to the prompt process (panels::approve), which shows the
/// tool call; its decision JSON is printed. No prompt process, no answer within the timeout
/// (120 s unless given), or the card dismissed: nothing printed, exit 0, and Claude Code asks
/// in its terminal as it would without the hook.
fn agent_approve(args: &[String]) -> anyhow::Result<()> {
    use std::io::Read;
    let within = args
        .iter()
        .position(|a| a == "--timeout")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<u64>().ok())
        .map_or(ipc::APPROVE_DEFAULT, std::time::Duration::from_secs)
        .min(ipc::APPROVE_MAX);
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    // One line on the socket: the JSON as Claude Code sent it, made compact, with the session's
    // name added for the card (read here, in the hook's own process, which runs under the
    // session's Claude Code folder; the prompt process never reads an agent's files).
    let Ok(mut hook) = serde_json::from_str::<serde_json::Value>(&input) else {
        return Ok(());
    };
    let transcript = hook
        .get("transcript_path")
        .and_then(serde_json::Value::as_str)
        .map(std::path::PathBuf::from);
    let label = crate::services::agents::label_of(
        transcript.as_deref(),
        crate::services::agents::session_pid_above(std::process::id()),
    );
    if let Some(o) = hook.as_object_mut() {
        o.insert(
            crate::panels::approve::SESSION_LABEL.into(),
            serde_json::Value::String(label),
        );
    }
    if let Some(decision) = ipc::approve(&hook.to_string(), within) {
        println!("{decision}");
    }
    Ok(())
}

/// `kestrel q <what> [n] [--json] [--head]`: desktop state for scripts and agents, answered by
/// the running shell (`app::query`): one tab-separated line per item, or JSON.
fn query(args: &[String]) -> anyhow::Result<()> {
    if args.len() < 2 {
        // The reads and their fields, in the order of a tab-separated line (new fields are
        // only ever added at the end).
        println!("kestrel q <what> [n] [--json] [--head]");
        for q in api::query::QUERIES {
            let fields: Vec<&str> = q.fields().iter().map(|f| f.name).collect();
            println!("  {:<14}{}", q.name(), fields.join("\t"));
            println!("  {:<14}  {}", "", q.doc());
        }
        return Ok(());
    }
    match ipc::ask(&args.join(" ")) {
        Some(reply) => {
            let reply = reply.trim_end();
            if reply.starts_with("denied: ") || reply.starts_with("error: ") {
                eprintln!("{reply}");
                std::process::exit(1);
            }
            if !reply.is_empty() {
                println!("{reply}");
            }
            Ok(())
        }
        None => {
            eprintln!("kestrel is not running");
            std::process::exit(2);
        }
    }
}

/// `kestrel subscribe <topic…> [--json]`: each topic's rows, then a line for every change, as
/// the running shell sends them (`api::event`), until it ends or this is stopped. A wrong
/// topic: the shell's `error: …` on standard error, exit 1; exit 2 when kestrel is not running.
fn subscribe(args: &[String]) -> anyhow::Result<()> {
    use std::io::{BufRead, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(ipc::socket()) else {
        eprintln!("kestrel is not running");
        std::process::exit(ipc::EXIT_NOT_RUNNING);
    };
    // The connection stays open both ways: closing it ends the subscription.
    s.write_all(format!("{}\n", args.join(" ")).as_bytes())?;
    let mut out = std::io::stdout().lock();
    for (i, line) in std::io::BufReader::new(s).lines().enumerate() {
        let line = line?;
        if i == 0 && line.starts_with("error: ") {
            eprintln!("{line}");
            std::process::exit(ipc::EXIT_ERROR);
        }
        // Each line as it comes (a reader that went away ends this quietly).
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    Ok(())
}

/// `kestrel agent event <json>`: an agent's event as JSON (docs/CUSTOMIZE.md); or
/// `kestrel agent event <kind>` (working, waiting, done, failed, ended) with a Claude Code
/// hook's JSON on standard input, the session's pid found among this process's parents. Sent
/// as one line; a hook never fails or waits long because kestrel is not running.
fn agent_event(args: &[String]) -> anyhow::Result<()> {
    use crate::services::agents;
    let arg = args.join(" ");
    let event = match agents::kind_named(arg.trim()) {
        Some(kind) => {
            use std::io::Read;
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            // A notification that asks nothing of the user: nothing sent.
            let Some(mut e) = agents::from_hook(kind, &input).map_err(anyhow::Error::msg)? else {
                return Ok(());
            };
            e.pid = agents::session_pid_above(std::process::id());
            e
        }
        None => agents::parse_event(&arg).map_err(anyhow::Error::msg)?,
    };
    let _ = ipc::ask_within(
        &format!("agent event {}", event.to_json()),
        std::time::Duration::from_secs(2),
    );
    Ok(())
}

/// `kestrel agent status [--then <command>]`: Claude Code's `statusLine.command`. Its JSON on
/// standard input: the statusline's own line printed first (Claude Code shows nothing for an
/// empty one), then the session's context and its account's plan limits sent to the shell as
/// one line (`services::agents::push_usage`). With `--then`, the line is the user's own status line's:
/// `command` run with the same input, its output printed unchanged and its exit status kept
/// (`agent_setup` passes the user's through kestrel, never replaces it). Never fails the statusline
/// for kestrel's sake: with kestrel not running, or JSON it cannot read, the line still prints
/// and the shell is waited on 1 s at most.
fn agent_status(args: &[String]) -> anyhow::Result<()> {
    use crate::services::agents;
    use std::io::{Read, Write};
    let then = match args {
        [] => None,
        [flag, command] if flag == "--then" => Some(command.as_str()),
        _ => anyhow::bail!("usage: kestrel agent status [--then <command>]"),
    };
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let mut out = std::io::stdout().lock();
    let code = match then {
        Some(command) => {
            let (printed, code) = agent_setup::run_through(command, input.as_bytes())?;
            out.write_all(&printed)?;
            code
        }
        None => {
            writeln!(out, "{}", agents::statusline_text(&input))?;
            0
        }
    };
    out.flush()?;
    drop(out);
    match agents::usage_from_statusline(&input, &agents::account()) {
        Ok(u) => {
            let _ = ipc::ask_within(
                &format!("agent status {}", u.to_json()),
                std::time::Duration::from_secs(1),
            );
        }
        Err(e) => eprintln!("kestrel agent status: {e}"),
    }
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

/// `kestrel config schema`: config.toml's JSON Schema on standard output. `kestrel config check
/// [file]`: every mistake in config.toml (or `file`), each with its line, on standard error,
/// and exit status 1 when there is one; keys kestrel does not know are said too, but are no
/// mistake (a newer kestrel's file).
fn config_verb(args: &[String]) -> anyhow::Result<()> {
    match (
        args.first().map(String::as_str),
        args.get(1..).unwrap_or_default(),
    ) {
        (Some("schema"), []) => {
            println!("{}", serde_json::to_string_pretty(&config::schema())?);
            Ok(())
        }
        (Some("check"), rest @ ([] | [_])) => {
            let path = match rest.first() {
                Some(f) => std::path::PathBuf::from(f),
                None => {
                    config::check_home().map_err(anyhow::Error::msg)?;
                    config::path()
                }
            };
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let text = std::fs::read_to_string(&path)
                .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
            let (mistakes, unknown) = config::check(&name, &text);
            for k in &unknown {
                eprintln!("{name}: unknown key `{k}`, ignored");
            }
            for m in &mistakes {
                eprintln!("{m}");
            }
            if mistakes.is_empty() {
                println!("{name}: no mistakes");
                Ok(())
            } else {
                std::process::exit(1)
            }
        }
        _ => anyhow::bail!("usage: kestrel config schema | kestrel config check [file]"),
    }
}

/// `kestrel --help`: the commands from the registry (`api::VERBS`, so the list cannot drift
/// from what is read), then the programs this binary also is.
fn help() {
    println!("kestrel                    run the shell");
    for v in api::VERBS.iter().filter(|v| !v.fronted) {
        let line = format!("kestrel {} {}", v.name, v.usage());
        if line.chars().count() < 40 {
            println!("{line:<40}{}", v.doc);
        } else {
            println!("{line}\n{:<40}{}", "", v.doc);
        }
    }
    println!("  panels: {}", api::names::panels().join(" "));
    let pages: Vec<String> = panels::settings::Page::all()
        .map(panels::settings::Page::slug)
        .collect();
    println!("  Settings pages: {}", pages.join(" "));
    println!();
    for (line, what) in [
        (
            "kestrel lock",
            "lock the session (the lock screen, docs/LOCK.md)",
        ),
        (
            "kestrel idle status",
            "the idle manager: what it will do, what holds it off (docs/IDLE.md)",
        ),
        (
            "kestrel idle inhibit",
            "Caffeine on, off or toggle (default) in the idle manager",
        ),
        (
            "kestrel dmenu [prompt]",
            "choose one of the lines on standard input in the launcher",
        ),
        (
            "kestrel agent approve [--timeout S]",
            "Claude Code's PermissionRequest hook (docs/CUSTOMIZE.md)",
        ),
        (
            "kestrel agent event <json | kind>",
            "an agent's state, from its hooks (docs/CUSTOMIZE.md)",
        ),
        (
            "kestrel agent status [--then CMD]",
            "Claude Code's statusLine.command: context and plan limits; CMD your own line",
        ),
        (
            "kestrel agent setup",
            "connect every Claude Code folder: kestrel's hooks, your status line kept",
        ),
        (
            "kestrel mcp",
            "an MCP server on stdio for AI agents (docs/CUSTOMIZE.md)",
        ),
        (
            "kestrel config check [file]",
            "every mistake in config.toml (or file), each with its line; exit 1 if any",
        ),
        (
            "kestrel config schema",
            "config.toml's JSON Schema (installed as /usr/share/kestrel/config.schema.json)",
        ),
        (
            "kestrel --api-info",
            "the registry as JSON: level, commands, reads and their fields, events",
        ),
        (
            "kestrel --api-info --lua",
            "the Lua API as lua-language-server definitions (kestrel.d.lua)",
        ),
    ] {
        println!("{line:<40}{what}");
    }
    println!();
    println!("A command prints nothing when done; a wrong one prints \"error: <why> (one of …)\"");
    println!(
        "on standard error and exits 1. Exit 2: kestrel is not running. kestrel-msg is the same."
    );
}

fn main() -> anyhow::Result<()> {
    // First light is counted from here (`latency`).
    latency::start();
    // config.toml's `kestrel:` mouse actions are read with the command API's check.
    config::set_action_check(api::check_action);
    // The events Lua's handlers listen to go to Lua (the API sits below it).
    api::event::set_lua(lua::event);
    // A Lua widget may not take a built-in bar item's name (Lua sits below the modules).
    lua::set_builtin(modules::known);
    // The shortcuts helper (`services::keys`), run as root through pkexec: nothing else of the
    // shell is touched before it (no config, no logging, no TLS).
    if std::env::args().nth(1).is_some_and(|a| a == "keys-helper") {
        return Ok(services::keys::helper()?);
    }
    // The registry (commands, reads, events), from this binary alone.
    if std::env::args().nth(1).is_some_and(|a| a == "--api-info") {
        // `--lua`: the Lua API as lua-language-server's definitions (the package installs it).
        if std::env::args().nth(2).is_some_and(|a| a == "--lua") {
            print!("{}", lua::definitions());
            return Ok(());
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&api::info::info(lua::info()))?
        );
        return Ok(());
    }
    // config.toml's schema, from this binary alone (the package installs it: PKGBUILD).
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|a| a == "config") {
            return config_verb(&args[1..]);
        }
    }
    // Where the config and state are: known, or kestrel ends saying so.
    config::check_home().map_err(anyhow::Error::msg)?;
    // An agent's tool call to approve (run by Claude Code for each one): nothing else started.
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.len() >= 2 && args[0] == "agent" && args[1] == "approve" {
            return agent_approve(&args[2..]);
        }
        // The approval card's keyboard: straight to the prompt process, never through the
        // shell (a key the user binds; nothing else started).
        if args.len() == 2 && args[0] == "agent" && args[1] == "answer" {
            let reply = ipc::agent_answer_now();
            if let Some(why) = reply.strip_prefix("error: ") {
                eprintln!("error: {why}");
                std::process::exit(ipc::EXIT_ERROR);
            }
            return Ok(());
        }
        // Each session's statusline, on every answer: a small client, nothing else started.
        if args.len() >= 2 && args[0] == "agent" && args[1] == "status" {
            return agent_status(&args[2..]);
        }
        // Claude Code connected: kestrel's hooks and status line merged into each of its
        // config folders (`agent_setup`), idempotent; what it did, a line a folder.
        if args.len() == 2 && args[0] == "agent" && args[1] == "setup" {
            let (lines, ok) = agent_setup::setup_all();
            for l in lines {
                println!("{l}");
            }
            if !ok {
                std::process::exit(ipc::EXIT_ERROR);
            }
            return Ok(());
        }
    }
    // Agents' reads and tool calls: small clients of the running shell, nothing else started.
    match std::env::args().nth(1).as_deref() {
        Some("q") => return query(&std::env::args().skip(1).collect::<Vec<_>>()),
        Some("subscribe") => return subscribe(&std::env::args().skip(1).collect::<Vec<_>>()),
        Some("mcp") => return mcp::run(),
        _ => {}
    }
    memory_policy();
    // The update count's first look-up stays out of the shell's first minute from here.
    services::updates::started();
    // TLS (weather, updates, CI, lyrics) through ring, installed once before any request.
    // rustls 0.23.49 deprecates ring's provider for its lack of post-quantum key exchange;
    // aws-lc-rs has it, but its C build re-ran on every build (Cargo.toml), so ring stays.
    #[expect(deprecated)]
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
    // The screen's tint (night light, dim): its own process (src/tint.rs, kestrel-tint.service,
    // started by the shell), as Hyprland resets the colour matrix when its holder goes.
    if args.first().is_some_and(|a| a == "tint") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,kestrel_services=info,warn") };
        }
        env_logger();
        return tint::main(&args[1..]);
    }
    // The lock screen: its own process (src/lock), started by the idle manager (kestrel idle).
    if args.first().is_some_and(|a| a == "lock") {
        if std::env::var_os("RUST_LOG").is_none() {
            // Safety: single-threaded at this point.
            unsafe { std::env::set_var("RUST_LOG", "kestrel=info,warn") };
        }
        env_logger();
        return lock::run(args.iter().any(|a| a == "--standby"));
    }
    if args.first().is_some_and(|a| a == "agent") && args.get(1).is_some_and(|a| a == "event") {
        return agent_event(&args[2..]);
    }
    if !args.is_empty() {
        if args[0] == "--help" || args[0] == "-h" {
            help();
            return Ok(());
        }
        let code = ipc::send(&args.join(" "));
        if code == ipc::EXIT_NOT_RUNNING {
            eprintln!("kestrel is not running");
        }
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    if std::env::var_os("RUST_LOG").is_none() {
        // Safety: single-threaded at this point.
        unsafe { std::env::set_var("RUST_LOG", "kestrel=info,warn") };
    }
    env_logger();
    // The apps the shell starts or wakes get activation tokens from its own connection.
    services::activation::provide(|| Box::pin(kestrel_runtime::activation::token()));
    let ran = kestrel_runtime::application(app::boot, app::update)
        .on_sync(app::sync)
        .subscription(app::subscription)
        .on_input(app::Message::CoreInput)
        .on_configured(|_| app::Message::Configured)
        .on_output(app::Message::Output)
        // The async workers read the IPC socket (every kestrel-msg key), Hyprland's events
        // and every bus before the UI thread hears of them: raised as it is, or a key waited
        // behind the builds (320 ms in one 20 s window, BACKEND-2026-12-14 gap 5). The
        // blocking pool's threads are left as they are.
        .on_worker_start(services::rtkit::raise_this_thread)
        .run();
    // The scripts' kept state written and their watched commands stopped before the end.
    lua::stop();
    ran?;
    Ok(())
}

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
            // systemd's watchdog (kestrel-tray.service), pinged from this loop: the one
            // thread that serves the watcher on the bus.
            let mut beat = watchdog::ticks();
            loop {
                tokio::select! {
                    w = watcher.next() => if w.is_none() { break },
                    () = watchdog::beat(&mut beat) => watchdog::notify("WATCHDOG=1"),
                }
            }
        });
    Ok(())
}

/// Minimal stderr logger honouring RUST_LOG's level for kestrel: "error", "warn", "info",
/// "debug" or "trace" (anywhere in it, as "kestrel=debug"; the most verbose named wins), info
/// when unset. Only debug was known, so warn and trace both read as info (QA 2026-12-05).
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
            // The video decoder warns about every live wallpaper's H.265 stream layout ("total
            // RPS length", "a reference pic may be in") while decoding it fine: 648 lines a day.
            let noise = (r.target().starts_with("usvg") || r.target().starts_with("cros_codecs"))
                && r.level() > log::Level::Error;
            if !noise && (ours || r.level() <= log::Level::Warn) {
                eprintln!("{} {}: {}", r.level(), r.target(), r.args());
            }
        }
        fn flush(&self) {}
    }
    let level = std::env::var("RUST_LOG").map_or(log::LevelFilter::Info, |v| log_level(&v));
    let _ = log::set_boxed_logger(Box::new(L(level)));
    log::set_max_level(level);
}

/// The most verbose level `RUST_LOG` names; info when it names none ("off" turns logging off).
fn log_level(v: &str) -> log::LevelFilter {
    let v = v.to_ascii_lowercase();
    let named = |l: &str| v.split([',', '=']).any(|part| part.trim() == l);
    use log::LevelFilter as F;
    [
        ("trace", F::Trace),
        ("debug", F::Debug),
        ("info", F::Info),
        ("warn", F::Warn),
        ("error", F::Error),
        ("off", F::Off),
    ]
    .into_iter()
    .find(|(n, _)| named(n))
    .map_or(F::Info, |(_, l)| l)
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
