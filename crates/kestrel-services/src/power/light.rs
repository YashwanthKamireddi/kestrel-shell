//! The keyboard backlight and the screen brightness (sysfs to read, logind to write).

use super::*;

// --- Keyboard backlight ------------------------------------------------------------------

const KBD_PATH: &str = "/org/freedesktop/UPower/KbdBacklight";
const KBD_IFACE: &str = "org.freedesktop.UPower.KbdBacklight";

/// The keyboard's backlight, each time its own key changes it: UPower's
/// `BrightnessChangedWithSource` with the source "internal" (a change made by the firmware or
/// the hardware key, as GNOME shows its pop-up for). The level is read back from UPower, not
/// taken from the signal: (level, top). Nothing on a machine without one.
pub fn keyboard_light() -> impl Stream<Item = (i32, i32)> {
    crate::stream::channel(4, async |mut out| {
        let Ok(c) = dbus::connect(dbus::Bus::System).await else {
            return;
        };
        let Ok(rule) = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(UPOWER)
            .and_then(|r| r.interface(KBD_IFACE))
            .and_then(|r| r.member("BrightnessChangedWithSource"))
            .map(zbus::match_rule::Builder::build)
        else {
            return;
        };
        let Ok(mut signals) = zbus::MessageStream::for_match_rule(rule, &c, Some(16)).await else {
            return;
        };
        while let Some(m) = signals.next().await {
            let Ok(m) = m else { continue };
            let by_key = m
                .body()
                .deserialize::<(i32, String)>()
                .is_ok_and(|(_, source)| source == "internal");
            if !by_key {
                continue;
            }
            let Ok(p) = dbus::proxy(&c, UPOWER, KBD_PATH, KBD_IFACE).await else {
                continue;
            };
            let level: zbus::Result<i32> = p.call("GetBrightness", &()).await;
            let top: zbus::Result<i32> = p.call("GetMaxBrightness", &()).await;
            if let (Ok(level), Ok(top)) = (level, top)
                && top > 0
                && out.send((level, top)).await.is_err()
            {
                return;
            }
        }
    })
}

// --- Brightness ---------------------------------------------------------------------------

fn backlight() -> Option<PathBuf> {
    let dir = std::fs::read_dir("/sys/class/backlight").ok()?;
    let mut all: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
    // Prefer the vendor/firmware device over generic ACPI ones.
    all.sort_by_key(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("acpi"))
    });
    all.into_iter().next()
}

fn read_num(p: &std::path::Path) -> Option<f32> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// Current brightness 0..1, if there is a backlight.
pub fn brightness() -> Option<f32> {
    let b = backlight()?;
    let max = read_num(&b.join("max_brightness"))?;
    let cur = read_num(&b.join("brightness"))?;
    (max > 0.0).then(|| cur / max)
}

/// The laptop screen's backlight (0..1) each time it changes, whoever changed it (kestrel's
/// keys through logind, the firmware's own key, another program): the kernel's backlight class
/// notifies its `actual_brightness` attribute on every change (`backlight_generate_event`,
/// checked here 2026-12-15: a logind `SetBrightness` wakes a `POLLPRI` poll on it), as GNOME's
/// settings daemon follows the class's change events. No polling: a thread waits on the
/// attribute. The level is read back from `brightness` (`actual_brightness` reads 0 on some
/// panels, intel_backlight here). Nothing on a machine without one.
pub fn backlight_changes() -> impl Stream<Item = f32> {
    crate::stream::channel(4, async |mut out| {
        let Some(dir) = backlight() else {
            return;
        };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let watched = dir.join("actual_brightness");
        let waiter = std::thread::Builder::new()
            .name("kestrel-backlight".into())
            .spawn(move || {
                use std::io::{Read, Seek};
                use std::os::fd::AsRawFd;
                let Ok(mut f) = std::fs::File::open(&watched) else {
                    return;
                };
                let mut buf = [0u8; 32];
                loop {
                    // Read through: the next change is then told by POLLPRI.
                    let _ = f.seek(std::io::SeekFrom::Start(0));
                    let _ = f.read(&mut buf);
                    let mut p = libc::pollfd {
                        fd: f.as_raw_fd(),
                        events: libc::POLLPRI | libc::POLLERR,
                        revents: 0,
                    };
                    // SAFETY: one valid pollfd, for the call's length. The minute's timeout
                    // only lets the thread see the stream gone.
                    let n = unsafe { libc::poll(&mut p, 1, 60_000) };
                    if tx.is_closed() {
                        return;
                    }
                    if n > 0 && tx.unbounded_send(()).is_err() {
                        return;
                    }
                    if n < 0
                        && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                    {
                        log::warn!("backlight: its changes can't be followed");
                        return;
                    }
                }
            });
        if let Err(e) = waiter {
            log::warn!("backlight: no thread to follow it ({e})");
            return;
        }
        while rx.next().await.is_some() {
            if let Some(v) = brightness()
                && out.send(v).await.is_err()
            {
                return;
            }
        }
    })
}

/// Sets the screen's backlight: Ok, or why not (logged), for the shell to say.
pub async fn set_brightness(v: f32) -> Result<(), String> {
    let r = async {
        let b = backlight().ok_or_else(|| zbus::Error::Failure("no backlight".into()))?;
        let name = b
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        // Its real range or nothing: a made-up range of 1 set the wrong level.
        let max = read_num(&b.join("max_brightness"))
            .filter(|m| *m > 0.0)
            .ok_or_else(|| zbus::Error::Failure("the backlight's range can't be read".into()))?;
        // Never fully dark: 1 % is the floor.
        let raw = (v.clamp(0.01, 1.0) * max).round() as u32;
        // The kept connection (a key press each step), made again if it closed.
        let c = dbus::system().await?;
        let _: () = dbus::proxy(
            &c,
            "org.freedesktop.login1",
            "/org/freedesktop/login1/session/auto",
            "org.freedesktop.login1.Session",
        )
        .await?
        .call("SetBrightness", &("backlight", name.as_str(), raw))
        .await?;
        zbus::Result::Ok(())
    }
    .await;
    r.map_err(|e| {
        log::error!("brightness: {e}");
        match e {
            zbus::Error::Failure(m) => m,
            e => e.to_string(),
        }
    })
}
