//! Changing the network: Wi-Fi on or off, joining (saved, new, hidden), leaving, forgetting,
//! auto-join, the hotspot and IP settings, and how a join ended.

use super::*;

pub async fn command(cmd: Command) {
    if let Err(e) = run_command(cmd.clone()).await {
        log::warn!("network {cmd:?}: {e}");
    }
}

/// A command whose failure is shown to the user, in words people use: `outcome`'s, or
/// NetworkManager's refusal put plainly (`plain`).
pub async fn try_command(cmd: Command) -> Result<(), String> {
    run_command(cmd).await.map_err(|e| match e {
        zbus::Error::MethodError(name, m, _) => refusal(name.as_str(), m.as_deref().unwrap_or("")),
        zbus::Error::Failure(m) => m,
        _ => "Could not connect".to_string(),
    })
}

/// NetworkManager's refusal (its D-Bus error name and message) as a short line under the
/// network's name. Its messages are for logs ("Connection 'X' is not available on device
/// wlp0s20f3 because profile is not compatible with device (mismatching interface name)"),
/// so only their meaning is shown, short enough for the row's line; the message itself goes to
/// the log.
pub fn refusal(name: &str, message: &str) -> String {
    log::info!("network: {name}: {message}");
    let what = name.rsplit('.').next().unwrap_or(name);
    match what {
        "ConnectionNotAvailable"
            if message.contains("not compatible") || message.contains("mismatching") =>
        {
            "Saved for another Wi-Fi card; forget it"
        }
        "ConnectionNotAvailable" => "Not in range",
        "PermissionDenied" | "NotAuthorized" => "Not allowed",
        "UnknownConnection" => "No longer saved",
        "UnknownDevice" => "No Wi-Fi here",
        "ConnectionAlreadyActive" => "Already connected",
        "InvalidProperty" | "InvalidConnection" | "MissingProperty" => {
            "These settings were not accepted"
        }
        "NoSecrets" => "Password needed",
        _ => "Could not connect",
    }
    .to_string()
}

/// The Wi-Fi device, or the error said under the row: a command with no Wi-Fi to act on did
/// nothing, and before it answered Ok, so the row looked as if it had worked.
async fn wifi(c: &Connection) -> zbus::Result<OwnedObjectPath> {
    wifi_device(c)
        .await?
        .ok_or_else(|| zbus::Error::Failure("No Wi-Fi here".into()))
}

pub(super) async fn run_command(cmd: Command) -> zbus::Result<()> {
    // The kept system bus, whose calls give up after `dbus::CALL_TIMEOUT`: a plain connection
    // waited forever on a hung NetworkManager, the row spun for good and the agent's `joining`
    // guard was never let go.
    let c = dbus::system().await?;
    match cmd {
        Command::SetWifi(on) => dbus::set(&c, NM, NM_PATH, NM, "WirelessEnabled", on).await?,
        Command::Scan => {
            let dev = wifi(&c).await?;
            let opts: HashMap<&str, Value> = HashMap::new();
            let _: () = dbus::proxy(&c, NM, dev.as_str(), WIFI)
                .await?
                .call("RequestScan", &(opts,))
                .await?;
        }
        Command::Connect(ssid) => {
            let _asking = super::agent::joining(&ssid);
            let known = saved_all(&c).await?;
            // Forgotten in between (nmcli, another program): said, not a tap that does nothing.
            let conn = known
                .iter()
                .find(|(k, _, _)| *k == ssid)
                .map(|(_, p, _)| p)
                .ok_or_else(|| zbus::Error::Failure("No longer saved".into()))?;
            let dev = wifi(&c).await?;
            // "/" (zvariant's default path): no specific object.
            let root = OwnedObjectPath::default();
            let ac: OwnedObjectPath = dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("ActivateConnection", &(conn, &dev, &root))
                .await?;
            outcome(&c, &ac).await?;
        }
        Command::ConnectNew { ssid, ap, password } => {
            let _asking = super::agent::joining(&ssid);
            let dev = wifi(&c).await?;
            let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
            let mut wifi = HashMap::new();
            wifi.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
            settings.insert("802-11-wireless", wifi);
            if let Some(psk) = password {
                let mut sec = HashMap::new();
                sec.insert("key-mgmt", Value::from("wpa-psk"));
                sec.insert("psk", Value::from(psk));
                settings.insert("802-11-wireless-security", sec);
            }
            let ap = OwnedObjectPath::try_from(ap).map_err(zbus::Error::from)?;
            let (saved, ac): (OwnedObjectPath, OwnedObjectPath) = dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("AddAndActivateConnection", &(settings, &dev, &ap))
                .await?;
            // A new network that would not join is not kept (a wrong password typed first
            // must not leave a broken saved network behind).
            if let Err(e) = outcome(&c, &ac).await {
                let _: zbus::Result<()> = async {
                    dbus::proxy(&c, NM, saved.as_str(), CONN)
                        .await?
                        .call("Delete", &())
                        .await
                }
                .await;
                return Err(e);
            }
        }
        Command::Disconnect => {
            let dev = wifi(&c).await?;
            let _: () = dbus::proxy(&c, NM, dev.as_str(), DEV)
                .await?
                .call("Disconnect", &())
                .await?;
        }
        Command::Forget(ssid) => {
            for (_, path, _) in saved_all(&c)
                .await?
                .into_iter()
                .filter(|(s, _, _)| *s == ssid)
            {
                let _: () = dbus::proxy(
                    &c,
                    NM,
                    path.as_str(),
                    "org.freedesktop.NetworkManager.Settings.Connection",
                )
                .await?
                .call("Delete", &())
                .await?;
            }
        }
        Command::AutoJoin(ssid, on) => {
            const CONN: &str = "org.freedesktop.NetworkManager.Settings.Connection";
            for (_, path, _) in saved_all(&c)
                .await?
                .into_iter()
                .filter(|(s, _, _)| *s == ssid)
            {
                let proxy = dbus::proxy(&c, NM, path.as_str(), CONN).await?;
                let mut settings: HashMap<String, HashMap<String, OwnedValue>> =
                    proxy.call("GetSettings", &()).await?;
                // Update replaces everything: the saved password goes back in with the change,
                // or it would be dropped.
                // GetSettings leaves the saved password out, and Update keeps the stored one
                // when none is sent (checked 2026-11-14 on a throwaway connection: the psk line
                // and its value stayed). So only the switch changes.
                settings
                    .entry("connection".into())
                    .or_default()
                    .insert("autoconnect".into(), OwnedValue::from(on));
                let _: () = proxy.call("Update", &(settings,)).await?;
            }
        }
        Command::ConnectHidden { ssid, password } => {
            let _asking = super::agent::joining(&ssid);
            let dev = wifi(&c).await?;
            let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
            let mut wifi = HashMap::new();
            wifi.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
            wifi.insert("hidden", Value::from(true));
            settings.insert("802-11-wireless", wifi);
            if let Some(psk) = password.filter(|p| !p.is_empty()) {
                let mut sec = HashMap::new();
                sec.insert("key-mgmt", Value::from("wpa-psk"));
                sec.insert("psk", Value::from(psk));
                settings.insert("802-11-wireless-security", sec);
            }
            let root = OwnedObjectPath::try_from("/").map_err(zbus::Error::from)?;
            let (saved, ac): (OwnedObjectPath, OwnedObjectPath) = dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("AddAndActivateConnection", &(settings, &dev, &root))
                .await?;
            if let Err(e) = outcome(&c, &ac).await {
                let _: zbus::Result<()> = async {
                    dbus::proxy(&c, NM, saved.as_str(), CONN)
                        .await?
                        .call("Delete", &())
                        .await
                }
                .await;
                return Err(e);
            }
        }
        Command::JoinCode(code) => {
            let _asking = super::agent::joining(&code.ssid);
            use crate::qr::Security;
            let dev = wifi(&c).await?;
            let root = OwnedObjectPath::default();
            // Saved already: joined as saved (its own password and settings).
            if let Some((_, conn, _)) = saved_all(&c)
                .await?
                .into_iter()
                .find(|(s, _, _)| *s == code.ssid)
            {
                let ac: OwnedObjectPath = dbus::proxy(&c, NM, NM_PATH, NM)
                    .await?
                    .call("ActivateConnection", &(&conn, &dev, &root))
                    .await?;
                return outcome(&c, &ac).await;
            }
            let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
            let mut wifi = HashMap::new();
            wifi.insert("ssid", Value::from(code.ssid.as_bytes().to_vec()));
            if code.hidden {
                wifi.insert("hidden", Value::from(true));
            }
            settings.insert("802-11-wireless", wifi);
            let password = code.password.clone().unwrap_or_default();
            let mut sec: HashMap<&str, Value> = HashMap::new();
            match code.security {
                Security::Open => {}
                Security::Wpa => {
                    sec.insert("key-mgmt", Value::from("wpa-psk"));
                    sec.insert("psk", Value::from(password));
                }
                Security::Sae => {
                    sec.insert("key-mgmt", Value::from("sae"));
                    sec.insert("psk", Value::from(password));
                }
                Security::Wep => {
                    // A key of 5 or 13 characters or 10 or 26 hex digits (type 1, "key");
                    // NetworkManager checks it.
                    sec.insert("key-mgmt", Value::from("none"));
                    sec.insert("wep-key0", Value::from(password));
                    sec.insert("wep-key-type", Value::from(1u32));
                }
                Security::Other => {
                    return Err(zbus::Error::Failure(
                        "This network needs a sign-in, not just a password".into(),
                    ));
                }
            }
            if !sec.is_empty() {
                settings.insert("802-11-wireless-security", sec);
            }
            // No access point named: NetworkManager finds the network by its name, in range
            // now or (hidden) by asking for it.
            let (saved, ac): (OwnedObjectPath, OwnedObjectPath) = dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("AddAndActivateConnection", &(settings, &dev, &root))
                .await?;
            // A code that would not join leaves no broken saved network behind.
            if let Err(e) = outcome(&c, &ac).await {
                let _: zbus::Result<()> = async {
                    dbus::proxy(&c, NM, saved.as_str(), CONN)
                        .await?
                        .call("Delete", &())
                        .await
                }
                .await;
                return Err(e);
            }
        }
        Command::Hotspot(None) => {
            // Ending the hotspot's active connection; NetworkManager then joins a saved
            // network by itself, as after any disconnect.
            let dev = wifi(&c).await?;
            let ac: OwnedObjectPath =
                dbus::get(&c, NM, dev.as_str(), DEV, "ActiveConnection").await?;
            if ac.as_str() != "/" {
                let _: () = dbus::proxy(&c, NM, NM_PATH, NM)
                    .await?
                    .call("DeactivateConnection", &(&ac,))
                    .await?;
            }
        }
        Command::Hotspot(Some((name, password))) => {
            let dev = wifi(&c).await?;
            let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
            let mut conn = HashMap::new();
            conn.insert("id", Value::from(HOTSPOT_ID));
            conn.insert("type", Value::from("802-11-wireless"));
            conn.insert("autoconnect", Value::from(false));
            settings.insert("connection", conn);
            let mut wifi = HashMap::new();
            wifi.insert("ssid", Value::from(name.as_bytes().to_vec()));
            wifi.insert("mode", Value::from("ap"));
            settings.insert("802-11-wireless", wifi);
            let mut sec = HashMap::new();
            sec.insert("key-mgmt", Value::from("wpa-psk"));
            sec.insert("psk", Value::from(password));
            sec.insert("proto", Value::from(vec!["rsn"]));
            sec.insert("pairwise", Value::from(vec!["ccmp"]));
            sec.insert("group", Value::from(vec!["ccmp"]));
            settings.insert("802-11-wireless-security", sec);
            let mut ip4 = HashMap::new();
            // NetworkManager hands out addresses and routes the wired connection (NAT).
            ip4.insert("method", Value::from("shared"));
            settings.insert("ipv4", ip4);
            let mut ip6 = HashMap::new();
            ip6.insert("method", Value::from("ignore"));
            settings.insert("ipv6", ip6);
            // The one kestrel made before is replaced, so there is only ever one.
            for p in connections_with_id(&c, HOTSPOT_ID).await? {
                let _: () = dbus::proxy(&c, NM, p.as_str(), CONN)
                    .await?
                    .call("Delete", &())
                    .await?;
            }
            let root = OwnedObjectPath::try_from("/").map_err(zbus::Error::from)?;
            let _: (OwnedObjectPath, OwnedObjectPath) = dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("AddAndActivateConnection", &(settings, &dev, &root))
                .await?;
        }
        Command::SetIp(path, ip) => set_ip(&c, &path, &ip).await?,
    }
    Ok(())
}

/// While someone signs in on a network's sign-in page: NetworkManager is asked to check again
/// every few seconds (its `CheckConnectivity`) until it is past the page or a few minutes
/// went by, so "Sign in" goes as soon as the page lets them through instead of at its next
/// check (5 minutes on). GNOME Shell's portal handler asks the same once its window closes;
/// here the page is in the browser, whose closing is not seen.
pub async fn after_sign_in() {
    const PORTAL: u32 = 2;
    const EVERY: std::time::Duration = std::time::Duration::from_secs(5);
    const TRIES: u32 = 36;
    for _ in 0..TRIES {
        tokio::time::sleep(EVERY).await;
        let state: zbus::Result<u32> = async {
            let c = dbus::system().await?;
            dbus::proxy(&c, NM, NM_PATH, NM)
                .await?
                .call("CheckConnectivity", &())
                .await
        }
        .await;
        match state {
            Ok(PORTAL) => {}
            Ok(_) => return,
            Err(e) => {
                log::warn!("network: connectivity check: {e}");
                return;
            }
        }
    }
}

/// Waits for an activation to end: connected, or why not (in words people use). A password
/// being asked for counts as waiting, so this can take as long as the person types.
pub(super) async fn outcome(c: &Connection, ac: &OwnedObjectPath) -> zbus::Result<()> {
    const ACTIVATED: u32 = 2;
    const DEACTIVATED: u32 = 4;
    let proxy = dbus::proxy(c, NM, ac.as_str(), ACTIVE).await?;
    let mut changes = proxy.receive_signal("StateChanged").await?;
    // Already over before the signal was watched.
    match proxy.get_property::<u32>("State").await {
        Ok(ACTIVATED) => return Ok(()),
        Ok(DEACTIVATED) | Err(_) => return Err(zbus::Error::Failure("Could not connect".into())),
        Ok(_) => {}
    }
    let wait = async {
        while let Some(m) = changes.next().await {
            let Ok((state, reason)) = m.body().deserialize::<(u32, u32)>() else {
                continue;
            };
            match state {
                ACTIVATED => return Ok(()),
                DEACTIVATED => {
                    // NM_ACTIVE_CONNECTION_STATE_REASON_*
                    let why = match reason {
                        9 => "Password needed",
                        10 => "Wrong password",
                        6 => "Took too long to connect",
                        2 => "Cancelled",
                        _ => "Could not connect",
                    };
                    return Err(zbus::Error::Failure(why.into()));
                }
                _ => {}
            }
        }
        Err(zbus::Error::Failure("Could not connect".into()))
    };
    tokio::time::timeout(std::time::Duration::from_secs(180), wait)
        .await
        .unwrap_or_else(|_| Err(zbus::Error::Failure("Took too long to connect".into())))
}

/// Saved connections whose id is `id`.
pub(super) async fn connections_with_id(
    c: &Connection,
    id: &str,
) -> zbus::Result<Vec<OwnedObjectPath>> {
    let list: Vec<OwnedObjectPath> = dbus::proxy(
        c,
        NM,
        "/org/freedesktop/NetworkManager/Settings",
        "org.freedesktop.NetworkManager.Settings",
    )
    .await?
    .call("ListConnections", &())
    .await?;
    let mut out = Vec::new();
    for p in list {
        let settings: HashMap<String, HashMap<String, OwnedValue>> =
            dbus::proxy(c, NM, p.as_str(), CONN)
                .await?
                .call("GetSettings", &())
                .await?;
        if settings
            .get("connection")
            .and_then(|s| prop::<String>(s, "id"))
            .is_some_and(|i| i == id)
        {
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod plain_tests {
    #[test]
    fn refusals_are_put_plainly() {
        assert_eq!(
            super::refusal(
                "org.freedesktop.NetworkManager.ConnectionNotAvailable",
                "Connection 'Home_5G' is not available on device wlp0s20f3 because profile \
                 is not compatible with device (mismatching interface name)"
            ),
            "Saved for another Wi-Fi card; forget it"
        );
        assert_eq!(
            super::refusal(
                "org.freedesktop.NetworkManager.ConnectionNotAvailable",
                "no AP"
            ),
            "Not in range"
        );
        assert_eq!(super::refusal("org.example.Odd", "x"), "Could not connect");
    }
}
