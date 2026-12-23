//! The user's systemd (the session bus's `org.freedesktop.systemd1`), asked directly: no
//! `systemctl` processes.

/// Restarts a user unit (`kestrel.service`), as `systemctl --user restart` does.
pub async fn restart_user_unit(name: &str) -> zbus::Result<()> {
    let c = crate::dbus::session().await?;
    let _: zbus::zvariant::OwnedObjectPath = crate::dbus::proxy(
        &c,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await?
    .call("RestartUnit", &(name, "replace"))
    .await?;
    Ok(())
}

async fn manager(c: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
    crate::dbus::proxy(
        c,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
}

/// Runs `argv` as a user service of its own (`name`, e.g. `kestrel-prompt.service`), as
/// `systemd-run --user` does: systemd starts it again if it fails, it stops with the graphical
/// session, and it is gone once it ends. Not part of kestrel's service, so a shell restart or
/// crash leaves it running.
pub async fn run_service(name: &str, description: &str, argv: &[&str]) -> zbus::Result<()> {
    run_unit(name, description, argv, "on-failure", &[]).await
}

/// `run_service` with its own restart policy (`"no"`, `"on-failure"`) and environment
/// (`["WAYLAND_DISPLAY=wayland-1"]`, on top of the user manager's). Fails with
/// `org.freedesktop.systemd1.UnitExists` while a unit of that name is still there (`unit_exists`).
pub async fn run_unit(
    name: &str,
    description: &str,
    argv: &[&str],
    restart: &str,
    env: &[String],
) -> zbus::Result<()> {
    let extra = vec![("RestartUSec", zbus::zvariant::Value::from(1_000_000u64))];
    start(name, description, argv, restart, env, extra).await
}

/// `run_unit` for a process that must not stay down or hang: started again 100 ms after it
/// crashed (slowing to 5 s if it keeps crashing), and ended and started again when it stops
/// pinging systemd's watchdog (20 s, `WATCHDOG=1` from its loop). An exit, with an error or
/// not, is its own answer and left alone (`on-abnormal`): a lock the compositor refused
/// because another holds the session would only be refused again.
/// The fallback lock screen (`kestrel idle`): started with no restart and no watchdog, one that
/// crashed or hung while locked left Hyprland's "lock screen died" page with nothing to unlock
/// it; a new one takes the session over (Hyprland's `allow_session_lock_restore`).
pub async fn run_watched_unit(
    name: &str,
    description: &str,
    argv: &[&str],
    env: &[String],
) -> zbus::Result<()> {
    use zbus::zvariant::Value;
    let extra = vec![
        ("RestartUSec", Value::from(100_000u64)),
        ("RestartSteps", Value::from(5u32)),
        ("RestartMaxDelayUSec", Value::from(5_000_000u64)),
        ("WatchdogUSec", Value::from(20_000_000u64)),
        ("NotifyAccess", Value::from("main")),
    ];
    start(name, description, argv, "on-abnormal", env, extra).await
}

/// `run_service` for a service that is ready once it owns `bus_name` on the session bus
/// (`Type=dbus`: the start job ends then), with `env` on top of the user manager's. An exit
/// with status `no_restart` is not restarted (the service found it can't run: another one
/// holds what it needs). Back 100 ms after a failure, slowing to 5 s if it keeps failing, as
/// kestrel.service is; with systemd's watchdog (20 s), which the service pings from its loop
/// (`WATCHDOG=1`): a hung one is ended and started again.
pub async fn run_bus_service(
    name: &str,
    description: &str,
    argv: &[&str],
    bus_name: &str,
    no_restart: i32,
    env: &[String],
) -> zbus::Result<()> {
    use zbus::zvariant::Value;
    let extra = vec![
        ("Type", Value::from("dbus")),
        ("BusName", Value::from(bus_name.to_string())),
        (
            "RestartPreventExitStatus",
            Value::new((vec![no_restart], Vec::<i32>::new())),
        ),
        ("RestartUSec", Value::from(100_000u64)),
        ("RestartSteps", Value::from(5u32)),
        ("RestartMaxDelayUSec", Value::from(5_000_000u64)),
        ("WatchdogUSec", Value::from(20_000_000u64)),
        ("NotifyAccess", Value::from("main")),
    ];
    start(name, description, argv, "on-failure", env, extra).await
}

async fn start(
    name: &str,
    description: &str,
    argv: &[&str],
    restart: &str,
    env: &[String],
    extra: Vec<(&str, zbus::zvariant::Value<'_>)>,
) -> zbus::Result<()> {
    use zbus::zvariant::Value;
    let c = crate::dbus::session().await?;
    let exec: Vec<(String, Vec<String>, bool)> = vec![(
        argv.first().copied().unwrap_or_default().to_string(),
        argv.iter().map(|a| (*a).to_string()).collect(),
        false,
    )];
    let mut props: Vec<(&str, Value<'_>)> = vec![
        ("Description", Value::from(description)),
        ("ExecStart", Value::new(exec)),
        ("Restart", Value::from(restart)),
        ("PartOf", Value::new(vec!["graphical-session.target"])),
        ("After", Value::new(vec!["graphical-session.target"])),
        // Removed once it ends, failed or not, so the name is free to run it again.
        ("CollectMode", Value::from("inactive-or-failed")),
    ];
    if !env.is_empty() {
        props.push(("Environment", Value::new(env.to_vec())));
    }
    props.extend(extra);
    let aux: Vec<(&str, Vec<(&str, Value<'_>)>)> = Vec::new();
    let _: zbus::zvariant::OwnedObjectPath = manager(&c)
        .await?
        .call("StartTransientUnit", &(name, "replace", props, aux))
        .await?;
    Ok(())
}

/// Starts the command line `cmd` (run by `/bin/sh -c`, as a compositor's exec does) as an
/// app unit of its own in `app.slice`, `app-kestrel-<program>-<random>.service`, as GNOME
/// and COSMIC start apps (the systemd desktop-environment spec's naming): systemd starts it,
/// so it is neither kestrel's child nor the compositor's (an app left in the compositor's
/// session scope shared its fate and its accounting, and the memory killer saw one group;
/// research 2026-12-05). It lasts while any of its processes runs (`ExitType=cgroup`: an
/// app whose first process forks and exits keeps its unit), and is gone once it ends. It
/// gets kestrel's environment without the service's own variables, and an activation token
/// when the user just asked for it (`crate::activation`): `XDG_ACTIVATION_TOKEN`, and the same
/// as `DESKTOP_STARTUP_ID` for X apps, as GIO's and KDE's launchers set both. With it the
/// app's window takes the focus however long it takes to come (and an app already running,
/// handed the launch, comes forward); started without, it can only ask for attention.
pub async fn launch(cmd: &str) -> zbus::Result<String> {
    use zbus::zvariant::Value;
    let name = app_unit(cmd, rand_suffix());
    let mut env = app_environment();
    if let Some(t) = crate::activation::token().await {
        env.push(format!("XDG_ACTIVATION_TOKEN={t}"));
        env.push(format!("DESKTOP_STARTUP_ID={t}"));
    }
    let c = crate::dbus::session().await?;
    let exec: Vec<(String, Vec<String>, bool)> = vec![(
        "/bin/sh".into(),
        vec!["/bin/sh".into(), "-c".into(), cmd.to_string()],
        false,
    )];
    let program = program_of(cmd);
    let props: Vec<(&str, Value<'_>)> = vec![
        (
            "Description",
            Value::from(format!("{program}, started by kestrel")),
        ),
        ("ExecStart", Value::new(exec)),
        ("Type", Value::from("exec")),
        ("ExitType", Value::from("cgroup")),
        ("Slice", Value::from("app.slice")),
        ("CollectMode", Value::from("inactive-or-failed")),
        ("Environment", Value::new(env)),
    ];
    let aux: Vec<(&str, Vec<(&str, Value<'_>)>)> = Vec::new();
    let _: zbus::zvariant::OwnedObjectPath = manager(&c)
        .await?
        .call("StartTransientUnit", &(name.as_str(), "fail", props, aux))
        .await?;
    Ok(name)
}

/// The program a command line runs: its first word's file name, after any `VAR=value`
/// words and `env` (`"env FOO=1 /usr/bin/kitty --title x"` is kitty).
fn program_of(cmd: &str) -> String {
    cmd.split_whitespace()
        .find(|w| *w != "env" && !w.contains('=') && !w.starts_with('-'))
        .map(|w| w.trim_matches(|c| c == '"' || c == '\''))
        .and_then(|w| w.rsplit('/').next())
        .filter(|w| !w.is_empty())
        .unwrap_or("app")
        .to_string()
}

/// `app-kestrel-<program>-<suffix>.service`, the program's name kept to letters, digits and
/// `:_.` (anything else `_`, a dash too: dashes part the name's fields).
fn app_unit(cmd: &str, suffix: u32) -> String {
    let program: String = program_of(cmd)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    format!("app-kestrel-{program}-{suffix:08x}.service")
}

fn rand_suffix() -> u32 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    t.subsec_nanos() ^ std::process::id().rotate_left(16) ^ (t.as_secs() as u32)
}

/// kestrel's environment for an app, without what belongs to kestrel's own service (its
/// journal stream, watchdog and notify socket, invocation, memory-pressure hooks) or to
/// kestrel itself, and without an activation token kestrel was started with (spent, or not
/// this launch's).
fn app_environment() -> Vec<String> {
    std::env::vars()
        .filter(|(k, _)| {
            !matches!(
                k.as_str(),
                "INVOCATION_ID"
                    | "JOURNAL_STREAM"
                    | "NOTIFY_SOCKET"
                    | "WATCHDOG_PID"
                    | "WATCHDOG_USEC"
                    | "MANAGERPID"
                    | "MANAGERPIDFDID"
                    | "SYSTEMD_EXEC_PID"
                    | "MEMORY_PRESSURE_WATCH"
                    | "MEMORY_PRESSURE_WRITE"
                    | "RUST_LOG"
                    | "RUST_BACKTRACE"
                    | "XDG_ACTIVATION_TOKEN"
                    | "DESKTOP_STARTUP_ID"
            ) && !k.starts_with("KESTREL_")
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

/// The error says a unit of that name is already loaded (`run_unit` while it still runs).
pub fn unit_exists(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(n, _, _) if n.as_str().ends_with("UnitExists"))
}

/// Stops a user unit (nothing if it is not running).
pub async fn stop_user_unit(name: &str) -> zbus::Result<()> {
    let c = crate::dbus::session().await?;
    let r: zbus::Result<zbus::zvariant::OwnedObjectPath> = manager(&c)
        .await?
        .call("StopUnit", &(name, "replace"))
        .await;
    match r {
        Ok(_) => Ok(()),
        // Not loaded: already stopped.
        Err(zbus::Error::MethodError(n, _, _)) if n.as_str().ends_with("NoSuchUnit") => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_app_unit_is_named_by_its_program() {
        assert_eq!(
            super::app_unit("/usr/bin/kitty --title \"x\"", 0xab),
            "app-kestrel-kitty-000000ab.service"
        );
        assert_eq!(
            super::app_unit("env GDK_BACKEND=x11 zed-editor .", 1),
            "app-kestrel-zed_editor-00000001.service"
        );
        assert_eq!(super::program_of("FOO=1 'my app' x"), "my");
        assert_eq!(super::program_of(""), "app");
    }
}

#[cfg(test)]
mod live {
    /// Restarts the idle prompt process through systemd (by hand: `--ignored`).
    #[tokio::test]
    #[ignore]
    async fn restarts_a_user_unit() {
        super::restart_user_unit("kestrel-prompt.service")
            .await
            .unwrap();
    }
}

#[cfg(test)]
mod live_run {
    /// Starts `sleep 30` as its own unit (by hand: `--ignored`; stop_unit test ends it).
    #[tokio::test]
    #[ignore]
    async fn runs_a_service() {
        super::run_service(
            "kestrel-test-sleep.service",
            "kestrel test",
            &["/usr/bin/sleep", "30"],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn stops_a_service() {
        super::stop_user_unit("kestrel-test-sleep.service")
            .await
            .unwrap();
        super::stop_user_unit("kestrel-test-sleep.service")
            .await
            .unwrap();
    }
}
