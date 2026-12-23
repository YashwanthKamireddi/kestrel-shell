//! `kestrel idle`, the idle manager (src/idle, docs/IDLE.md): its bus API as the shell uses it
//! (Caffeine, who holds the screen on). Its times live in config.toml's `[idle]`.

/// `kestrel idle`'s name, object and interface on the session bus.
pub const BUS: &str = "dev.kestrel.Idle";
pub const OBJECT: &str = "/dev/kestrel/Idle";
pub const IFACE: &str = "dev.kestrel.Idle";

/// Turns kestrel idle's caffeine on or off.
pub async fn set_caffeine(on: bool) -> zbus::Result<()> {
    let c = crate::dbus::session().await?;
    crate::dbus::proxy(&c, BUS, OBJECT, IFACE)
        .await?
        .call::<_, _, ()>("SetCaffeine", &(on,))
        .await
}

/// Who keeps the screen on through kestrel idle now: (app, why), apps through
/// org.freedesktop.ScreenSaver and programs through logind's idle block inhibitors; or why it
/// could not be asked (not running, an older build without `Holders`).
pub async fn holders() -> Result<Vec<(String, String)>, String> {
    let c = crate::dbus::session().await.map_err(|e| e.to_string())?;
    crate::dbus::proxy(&c, BUS, OBJECT, IFACE)
        .await
        .map_err(|e| e.to_string())?
        .call::<_, _, Vec<(String, String)>>("Holders", &())
        .await
        .map_err(|e| format!("kestrel idle did not answer: {e}"))
}

/// kestrel idle's caffeine as it holds it, now and after every change; None while kestrel idle
/// is not running (then nothing holds Caffeine).
pub fn caffeine() -> impl futures::Stream<Item = Option<bool>> {
    crate::stream::channel(4, async |mut out| {
        // Each early end says why (health showed only "ended before its first reading").
        let setup = async {
            let c = crate::dbus::connect(crate::dbus::Bus::Session).await?;
            let changes = crate::dbus::changes(&c, BUS).await?;
            zbus::Result::Ok((c, changes))
        };
        let (c, mut changes) = match setup.await {
            Ok(v) => v,
            Err(e) => {
                log::error!("idle: kestrel idle's changes can't be followed ({e})");
                return;
            }
        };
        crate::dbus::follow(
            "idle",
            &mut changes,
            || async {
                crate::dbus::get::<bool>(&c, BUS, OBJECT, IFACE, "Caffeine")
                    .await
                    .map(Some)
            },
            &mut out,
        )
        .await;
    })
}

/// What happens after a while without input: the steps Settings › Power sets in config.toml's
/// `[idle]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Lock,
    ScreenOff,
    Suspend,
}
