//! Networking through NetworkManager on the system bus: Wi-Fi on/off, networks in range,
//! saved networks (join, forget, auto-join), hidden networks, the active connection's details
//! (addresses, gateway, DNS, band, security, speed), Ethernet, a hotspot, and a connection's
//! IP settings (automatic or manual address, automatic or custom DNS).

use super::dbus;
use futures::{SinkExt, Stream, StreamExt};
use std::collections::HashMap;
use zbus::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

mod agent;
mod commands;
mod ip;
pub use agent::*;
pub use commands::*;
pub use ip::*;

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const DEV: &str = "org.freedesktop.NetworkManager.Device";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const CONN: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
/// The hotspot's saved connection is found by this id.
const HOTSPOT_ID: &str = "Hotspot";
const WIFI: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    None,
    Wifi,
    Wired,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub strength: u8,
    pub secure: bool,
    /// A saved connection exists for this network.
    pub known: bool,
    pub active: bool,
    pub ap: String,
}

/// A saved Wi-Fi network (in range or not).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub ssid: String,
    /// Joined by itself when in range.
    pub auto: bool,
}

/// The active Wi-Fi connection, in detail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// "192.168.1.23/24".
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub gateway: Option<String>,
    pub dns: Vec<String>,
    /// MHz.
    pub frequency: u32,
    /// Mbit/s.
    pub speed: u32,
    pub security: String,
    pub mac: String,
    /// The saved connection in use (its settings path), for its IP settings.
    pub connection: String,
}

/// The Ethernet port.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wired {
    /// A cable is in and the other end answers.
    pub plugged: bool,
    pub connected: bool,
    /// Mbit/s, while plugged.
    pub speed: u32,
    pub mac: String,
    /// Addresses and the connection, while connected.
    pub details: Option<Details>,
}

/// The hotspot while it runs: its name and password, as NetworkManager keeps them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hotspot {
    pub name: String,
    pub password: String,
}

/// A connection's IPv4 settings, as saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IpSettings {
    /// None: from the network (DHCP); Some((address/prefix, router)).
    pub manual: Option<(String, String)>,
    /// Empty: the network's DNS; otherwise these servers only.
    pub dns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub available: bool,
    pub wifi_enabled: bool,
    pub has_wifi: bool,
    pub link: Link,
    pub ssid: Option<String>,
    pub strength: u8,
    /// The connection is being brought up.
    pub connecting: bool,
    pub networks: Vec<Network>,
    /// When the Wi-Fi last finished a scan (NetworkManager's `LastScan`: milliseconds of
    /// CLOCK_BOOTTIME, -1 never): a change says a scan asked for is done, found or not.
    pub last_scan: i64,
    /// Every saved Wi-Fi network, by name.
    pub saved: Vec<Saved>,
    /// The active Wi-Fi connection's details.
    pub details: Option<Details>,
    /// The Ethernet port, when the machine has one.
    pub wired: Option<Wired>,
    /// The Wi-Fi is sharing a connection (hotspot mode).
    pub hotspot: bool,
    /// How far the connection in use reaches, as NetworkManager's own check found (it checks
    /// after every connect and on its own interval; each answer is a property change, so
    /// nothing here polls).
    pub connectivity: Connectivity,
    /// The connection in use (its active connection's object path, a new one each time it
    /// connects; empty when there is none).
    pub primary: String,
    /// The address NetworkManager checks with (`ConnectivityCheckUri`: plain http, so a
    /// network that wants its sign-in page first can redirect it there).
    pub check_uri: Option<String>,
}

/// NetworkManager's connectivity states (NMConnectivityState).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    /// Not checked (the check is off, or has not run yet).
    #[default]
    Unknown,
    None,
    /// Held at a sign-in page (a hotel's, an airport's): NM_CONNECTIVITY_PORTAL.
    Portal,
    /// Connected, but the internet is out of reach.
    Limited,
    Full,
}

impl Connectivity {
    fn from_nm(v: u32) -> Connectivity {
        match v {
            1 => Connectivity::None,
            2 => Connectivity::Portal,
            3 => Connectivity::Limited,
            4 => Connectivity::Full,
            _ => Connectivity::Unknown,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    SetWifi(bool),
    Scan,
    Connect(String),
    ConnectNew {
        ssid: String,
        ap: String,
        password: Option<String>,
    },
    Disconnect,
    /// Remove every saved connection for this network.
    Forget(String),
    /// Join this saved network by itself when in range (or not).
    AutoJoin(String, bool),
    /// Join a network that does not announce its name.
    ConnectHidden {
        ssid: String,
        password: Option<String>,
    },
    /// Join the network a QR code gives (`qr::parse_wifi`): a saved one by its saved
    /// connection, otherwise a new connection with the code's security and password, found by
    /// its name (announced or not).
    JoinCode(crate::qr::Wifi),
    /// Share the wired connection over Wi-Fi with this name and password (WPA2), or stop.
    Hotspot(Option<(String, String)>),
    /// A connection's (settings path) IPv4 settings, then applied to it at once.
    SetIp(String, IpSettings),
}

async fn wifi_device(c: &Connection) -> zbus::Result<Option<OwnedObjectPath>> {
    let devices: Vec<OwnedObjectPath> = dbus::proxy(c, NM, NM_PATH, NM)
        .await?
        .call("GetDevices", &())
        .await?;
    for d in devices {
        let t: u32 = dbus::get(c, NM, d.as_str(), DEV, "DeviceType").await?;
        if t == 2 {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// Saved Wi-Fi connections: (ssid, connection path, auto-join).
async fn saved_all(c: &Connection) -> zbus::Result<SavedAll> {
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
        let settings: HashMap<String, HashMap<String, OwnedValue>> = dbus::proxy(
            c,
            NM,
            p.as_str(),
            "org.freedesktop.NetworkManager.Settings.Connection",
        )
        .await?
        .call("GetSettings", &())
        .await?;
        if let Some(w) = settings.get("802-11-wireless")
            && let Some(ssid) = w.get("ssid")
            && let Ok(bytes) = Vec::<u8>::try_from(ssid.clone())
            // The hotspot kestrel made is not a network to join.
            && w.get("mode")
                .and_then(|m| String::try_from(m.clone()).ok())
                .is_none_or(|m| m != "ap")
        {
            let auto = settings
                .get("connection")
                .and_then(|c| c.get("autoconnect"))
                .and_then(|v| bool::try_from(v.clone()).ok())
                .unwrap_or(true);
            out.push((String::from_utf8_lossy(&bytes).into_owned(), p, auto));
        }
    }
    Ok(out)
}

/// The Wi-Fi and Ethernet devices (the first of each).
async fn devices(
    c: &Connection,
) -> zbus::Result<(Option<OwnedObjectPath>, Option<OwnedObjectPath>)> {
    let all: Vec<OwnedObjectPath> = dbus::proxy(c, NM, NM_PATH, NM)
        .await?
        .call("GetDevices", &())
        .await?;
    kinds(c, all).await
}

/// The first Wi-Fi and the first Ethernet device of `all`.
async fn kinds(
    c: &Connection,
    all: Vec<OwnedObjectPath>,
) -> zbus::Result<(Option<OwnedObjectPath>, Option<OwnedObjectPath>)> {
    let (mut wifi, mut wired) = (None, None);
    for d in all {
        match dbus::get::<u32>(c, NM, d.as_str(), DEV, "DeviceType").await? {
            2 if wifi.is_none() => wifi = Some(d),
            1 if wired.is_none() => wired = Some(d),
            _ => {}
        }
    }
    Ok((wifi, wired))
}

fn prop<T: TryFrom<OwnedValue>>(m: &HashMap<String, OwnedValue>, k: &str) -> Option<T> {
    m.get(k).and_then(|v| T::try_from(v.clone()).ok())
}

/// The saved Wi-Fi connections: (ssid, connection path, auto-join).
type SavedAll = Vec<(String, OwnedObjectPath, bool)>;

/// The Wi-Fi and the Ethernet device.
type Devices = (Option<OwnedObjectPath>, Option<OwnedObjectPath>);

/// What a read keeps from the one before, read again only when it changes: which devices are
/// the Wi-Fi and the Ethernet port (kept with NetworkManager's device list), and the saved
/// connections (until NetworkManager's settings signal). Every read asked each device for its
/// type and each saved connection for its settings: ~35 calls, and ~75 wakeups of the shell,
/// each time the link's speed or signal changed (every few seconds at idle, 2026-11-25).
#[derive(Default)]
struct Kept {
    devices: Option<(Vec<OwnedObjectPath>, Devices)>,
    saved: Option<SavedAll>,
    /// Access points not in use, as last read, by path: one is read again only when it says
    /// it changed (`Stale`). Every signal read all of them again (a dozen calls at each
    /// strength change in a scan, every few seconds); libnm keeps its objects the same way.
    aps: HashMap<String, Ap>,
}

/// What a network row needs from an access point.
#[derive(Clone)]
struct Ap {
    ssid: String,
    secure: bool,
    strength: u8,
}

/// Access points that said they changed since the last read, or all of them (`all`: the
/// machine woke, NetworkManager restarted).
#[derive(Default)]
struct Stale {
    paths: std::collections::HashSet<String>,
    all: bool,
}

const AP_PATH: &str = "/org/freedesktop/NetworkManager/AccessPoint/";

async fn read(
    c: &Connection,
    kept: &mut Kept,
    stale: &std::sync::Mutex<Stale>,
) -> zbus::Result<State> {
    // Access points that changed are read again; the rest as kept.
    if let Ok(mut st) = stale.lock() {
        if std::mem::take(&mut st.all) {
            kept.aps.clear();
        }
        for p in st.paths.drain() {
            kept.aps.remove(&p);
        }
    }
    let nm = dbus::get_all(c, NM, NM_PATH, NM).await?;
    let wifi_enabled: bool = prop(&nm, "WirelessEnabled").unwrap_or(false);
    let kind: String = prop(&nm, "PrimaryConnectionType").unwrap_or_default();
    let nm_state: u32 = prop(&nm, "State").unwrap_or(0);
    let mut s = State {
        available: true,
        wifi_enabled,
        link: match kind.as_str() {
            "802-11-wireless" => Link::Wifi,
            "802-3-ethernet" => Link::Wired,
            _ => Link::None,
        },
        // NM_STATE_CONNECTING
        connecting: nm_state == 40,
        connectivity: Connectivity::from_nm(prop(&nm, "Connectivity").unwrap_or(0)),
        primary: prop::<OwnedObjectPath>(&nm, "PrimaryConnection")
            .map(|p| p.to_string())
            .filter(|p| p != "/")
            .unwrap_or_default(),
        check_uri: prop::<String>(&nm, "ConnectivityCheckUri").filter(|u| !u.is_empty()),
        ..State::default()
    };
    // NetworkManager's device list (its `Devices`, what GetDevices answers): the kinds are
    // asked again only when it changes.
    let list: Vec<OwnedObjectPath> = prop(&nm, "Devices").unwrap_or_default();
    let (wifi, wired) = match kept.devices.as_ref() {
        Some((was, found)) if *was == list => found.clone(),
        _ => {
            let found = kinds(c, list.clone()).await?;
            kept.devices = Some((list, found.clone()));
            found
        }
    };
    if let Some(dev) = wired {
        s.wired = Some(read_wired(c, &dev).await?);
    }
    let Some(dev) = wifi else {
        return Ok(s);
    };
    s.has_wifi = true;
    let w = dbus::get_all(c, NM, dev.as_str(), WIFI).await?;
    // NM_802_11_MODE_AP
    s.hotspot = prop::<u32>(&w, "Mode") == Some(3);
    s.last_scan = prop(&w, "LastScan").unwrap_or(-1);
    let active: OwnedObjectPath = prop(&w, "ActiveAccessPoint").unwrap_or_default();
    let aps: Vec<OwnedObjectPath> = prop(&w, "AccessPoints").unwrap_or_default();
    let saved = match kept.saved.as_ref() {
        Some(saved) => saved.clone(),
        // A failed read fails the whole read (`dbus::follow` keeps what is shown and asks
        // again): read as none saved, the home network showed as new and a tap asked for its
        // password again.
        None => kept.saved.insert(saved_all(c).await?).clone(),
    };
    let mut best: HashMap<String, Network> = HashMap::new();
    // What the access point in use says (its band and security, for the details).
    let mut in_use = None;
    kept.aps
        .retain(|p, _| aps.iter().any(|a| a.as_str() == p.as_str()));
    for ap in aps {
        let row = match kept.aps.get(ap.as_str()) {
            // The one in use is always read (its strength is the bar's icon).
            Some(row) if ap != active => row.clone(),
            _ => {
                // One call per access point for everything it says.
                let Ok(a) = dbus::get_all(c, NM, ap.as_str(), AP).await else {
                    continue;
                };
                let wpa: u32 = prop(&a, "WpaFlags").unwrap_or(0);
                let rsn: u32 = prop(&a, "RsnFlags").unwrap_or(0);
                let row = Ap {
                    ssid: String::from_utf8_lossy(&prop::<Vec<u8>>(&a, "Ssid").unwrap_or_default())
                        .into_owned(),
                    secure: wpa != 0 || rsn != 0,
                    strength: prop(&a, "Strength").unwrap_or(0),
                };
                if ap == active {
                    in_use = Some(a);
                } else {
                    kept.aps.insert(ap.to_string(), row.clone());
                }
                row
            }
        };
        let Ap {
            ssid,
            secure,
            strength,
        } = row;
        if ssid.is_empty() {
            continue;
        }
        let n = Network {
            known: saved.iter().any(|(k, _, _)| *k == ssid),
            ssid: ssid.clone(),
            strength,
            secure,
            active: ap == active,
            ap: ap.to_string(),
        };
        // One row per SSID: the active access point, otherwise the strongest.
        let replace = best
            .get(&ssid)
            .is_none_or(|b| (n.active && !b.active) || (!b.active && n.strength > b.strength));
        if replace {
            best.insert(ssid, n);
        }
    }
    let mut networks: Vec<Network> = best.into_values().collect();
    // A steady order (rows must not jump under the pointer as signal strength wobbles with
    // every scan): the one in use, then saved ones, each group by signal in the icon's bars
    // (the same steps as `strength_icon`), then by name.
    let bars = |n: &Network| match n.strength {
        0..=15 => 0,
        16..=35 => 1,
        36..=55 => 2,
        56..=75 => 3,
        _ => 4,
    };
    networks.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.known.cmp(&a.known))
            .then(bars(b).cmp(&bars(a)))
            .then(a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    if let Some(a) = networks.iter().find(|n| n.active) {
        s.ssid = Some(a.ssid.clone());
        s.strength = a.strength;
    }
    // The hotspot's own access point is not a network in range.
    if s.hotspot {
        networks.retain(|n| !n.active);
        s.ssid = None;
    }
    s.networks = networks;
    let mut all: Vec<Saved> = saved
        .into_iter()
        .map(|(ssid, _, auto)| Saved { ssid, auto })
        .collect();
    all.sort_by_key(|a| a.ssid.to_lowercase());
    all.dedup_by(|a, b| a.ssid == b.ssid);
    s.saved = all;
    if active.as_str() != "/" && !s.hotspot {
        let ap = match in_use {
            Some(a) => Ok(a),
            None => dbus::get_all(c, NM, active.as_str(), AP).await,
        };
        s.details = match ap {
            Ok(ap) => details(c, &dev, &w, &ap).await.ok(),
            Err(_) => None,
        };
    }
    Ok(s)
}

/// The wired device as it is; an error when it did not answer (read as empty, a connected
/// cable showed as unplugged).
async fn read_wired(c: &Connection, dev: &OwnedObjectPath) -> zbus::Result<Wired> {
    let w = dbus::get_all(c, NM, dev.as_str(), WIRED).await?;
    let device = dbus::get_all(c, NM, dev.as_str(), DEV).await?;
    let state: u32 = prop(&device, "State").unwrap_or(0);
    let plugged = prop(&w, "Carrier").unwrap_or(false);
    // NM_DEVICE_STATE_ACTIVATED
    let connected = state == 100;
    Ok(Wired {
        plugged,
        connected,
        speed: if plugged {
            prop(&w, "Speed").unwrap_or(0)
        } else {
            0
        },
        mac: prop(&w, "HwAddress")
            .or_else(|| prop(&w, "PermHwAddress"))
            .unwrap_or_default(),
        details: if connected {
            ip_details(c, &device).await.ok()
        } else {
            None
        },
    })
}

/// The active connection's details: from the Wi-Fi device (`wifi`: its Wireless properties),
/// its IP configs, and the access point in use (`ap`: its properties).
async fn details(
    c: &Connection,
    dev: &OwnedObjectPath,
    wifi: &HashMap<String, OwnedValue>,
    ap: &HashMap<String, OwnedValue>,
) -> zbus::Result<Details> {
    let device = dbus::get_all(c, NM, dev.as_str(), DEV).await?;
    let mut d = ip_details(c, &device).await?;
    d.frequency = prop(ap, "Frequency").unwrap_or(0);
    // Kbit/s.
    d.speed = prop::<u32>(wifi, "Bitrate").unwrap_or(0) / 1000;
    d.mac = prop(wifi, "HwAddress").unwrap_or_default();
    let rsn: u32 = prop(ap, "RsnFlags").unwrap_or(0);
    let wpa: u32 = prop(ap, "WpaFlags").unwrap_or(0);
    // NM_802_11_AP_SEC_KEY_MGMT_SAE (WPA3 personal) is 0x400, _PSK 0x100, _802_1X 0x200.
    d.security = if rsn & 0x400 != 0 {
        "WPA3".into()
    } else if rsn & 0x200 != 0 || wpa & 0x200 != 0 {
        "WPA2 Enterprise".into()
    } else if rsn != 0 {
        "WPA2".into()
    } else if wpa != 0 {
        "WPA".into()
    } else {
        "None".into()
    };
    Ok(d)
}

/// A device's addresses, router and DNS, and the saved connection it runs, from its Device
/// properties (`device`): one call per IP config, not one per property.
async fn ip_details(c: &Connection, device: &HashMap<String, OwnedValue>) -> zbus::Result<Details> {
    let mut d = Details::default();
    let ac: OwnedObjectPath = prop(device, "ActiveConnection")
        .ok_or_else(|| zbus::Error::Failure("the device has no ActiveConnection".into()))?;
    if ac.as_str() != "/" {
        d.connection = dbus::get::<OwnedObjectPath>(c, NM, ac.as_str(), ACTIVE, "Connection")
            .await
            .map(|p| p.to_string())
            .unwrap_or_default();
    }
    type AddressData = Vec<HashMap<String, OwnedValue>>;
    let address = |data: &AddressData| {
        data.first().and_then(|a| {
            let addr = String::try_from(a.get("address")?.clone()).ok()?;
            let prefix = u32::try_from(a.get("prefix")?.clone()).ok()?;
            Some(format!("{addr}/{prefix}"))
        })
    };
    let config = |name: &str| {
        prop::<OwnedObjectPath>(device, name)
            .ok_or_else(|| zbus::Error::Failure(format!("the device has no {name}")))
    };
    let ip4 = config("Ip4Config")?;
    if ip4.as_str() != "/" {
        const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
        let p = dbus::get_all(c, NM, ip4.as_str(), IP4)
            .await
            .unwrap_or_default();
        let data: AddressData = prop(&p, "AddressData").unwrap_or_default();
        d.ipv4 = address(&data);
        d.gateway = prop::<String>(&p, "Gateway").filter(|g| !g.is_empty());
        let dns: AddressData = prop(&p, "NameserverData").unwrap_or_default();
        d.dns = dns
            .iter()
            .filter_map(|a| String::try_from(a.get("address")?.clone()).ok())
            .collect();
    }
    let ip6 = config("Ip6Config")?;
    if ip6.as_str() != "/" {
        const IP6: &str = "org.freedesktop.NetworkManager.IP6Config";
        let p = dbus::get_all(c, NM, ip6.as_str(), IP6)
            .await
            .unwrap_or_default();
        let data: AddressData = prop(&p, "AddressData").unwrap_or_default();
        // The global address, not the link-local one.
        d.ipv6 = data
            .iter()
            .filter_map(|a| {
                let addr = String::try_from(a.get("address")?.clone()).ok()?;
                let prefix = u32::try_from(a.get("prefix")?.clone()).ok()?;
                (!addr.starts_with("fe80")).then(|| format!("{addr}/{prefix}"))
            })
            .next();
    }
    Ok(d)
}

/// NetworkManager's settings: saved connections are added, changed and removed under it.
const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";

/// One item for each signal after which what a read keeps (`Kept`) is read again:
/// NetworkManager's settings changed, or NetworkManager started again (its objects are new).
async fn settings_changes(c: &Connection) -> zbus::Result<impl Stream<Item = ()> + Unpin> {
    use zbus::{MatchRule, MessageStream};
    let settings = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NM)?
        .path_namespace(SETTINGS)?
        .build();
    let owner = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, NM)?
        .build();
    let settings = MessageStream::for_match_rule(settings, c, Some(16)).await?;
    let owner = MessageStream::for_match_rule(owner, c, Some(4)).await?;
    Ok(futures::stream::select(settings, owner).map(|_| ()))
}

/// The service's state stream: a snapshot on start and after every change (`dbus::follow`:
/// "not available" when NetworkManager is not on the bus, the last state kept through a
/// passing failure). Before, any failed read kept the last state for good: with
/// NetworkManager stopped, the bar went on showing the Wi-Fi it had been connected to.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(4, async |mut out| {
        use futures::FutureExt;
        let Ok(c) = dbus::connect(dbus::Bus::System).await else {
            log::warn!("network: no system bus");
            return;
        };
        // Listening before the change signals: a settings signal is always in by the time the
        // (debounced) change it belongs to asks for a read.
        let Ok(stale) = settings_changes(&c).await else {
            log::warn!("network: NetworkManager not available");
            return;
        };
        let changed = std::sync::Arc::new(std::sync::Mutex::new(Stale::default()));
        let mark = changed.clone();
        let Ok(mut changes) = dbus::changes_seen(&c, NM, move |seen| {
            let Ok(mut st) = mark.lock() else {
                return;
            };
            match seen {
                dbus::Seen::Signal(m) => {
                    if let Some(p) = m.header().path().filter(|p| p.starts_with(AP_PATH)) {
                        st.paths.insert(p.to_string());
                    }
                }
                dbus::Seen::Anew => st.all = true,
            }
        })
        .await
        else {
            log::warn!("network: NetworkManager not available");
            return;
        };
        let changed = &changed;
        // What a read keeps (`Kept`) and the settings signals that make it stale, shared by
        // the reads `dbus::follow` makes.
        let kept = tokio::sync::Mutex::new((Kept::default(), stale));
        let c = &c;
        let kept = &kept;
        dbus::follow(
            "network",
            &mut changes,
            || async move {
                let mut held = kept.lock().await;
                let (kept, stale) = &mut *held;
                // Settings changed since the last read: everything kept is read again.
                let mut settings = false;
                while let Some(Some(())) = stale.next().now_or_never() {
                    settings = true;
                }
                if settings {
                    *kept = Kept::default();
                }
                let r = read(c, kept, changed).await;
                if r.is_err() {
                    // Nothing kept from a read that failed half way.
                    *kept = Kept::default();
                }
                r
            },
            &mut out,
        )
        .await;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_typed_settings() {
        let ok = IpSettings {
            manual: Some(("192.168.1.50/24".into(), "192.168.1.1".into())),
            dns: vec!["1.1.1.1".into()],
        };
        assert!(check_ip(&ok).is_ok());
        let no_prefix = IpSettings {
            manual: Some(("192.168.1.50".into(), String::new())),
            dns: vec![],
        };
        assert!(check_ip(&no_prefix).is_err());
        let bad_dns = IpSettings {
            manual: None,
            dns: vec!["1.1.1".into()],
        };
        assert!(check_ip(&bad_dns).is_err());
    }

    #[test]
    fn each_typed_field_says_what_is_wrong() {
        let manual = |addr: &str, gw: &str| IpSettings {
            manual: Some((addr.into(), gw.into())),
            dns: vec![],
        };
        assert!(
            check_ip(&manual("10.0.0.2/8", "")).is_ok(),
            "no router is fine"
        );
        assert!(check_ip(&manual("10.0.0.2/32", "10.0.0.1")).is_ok());
        for p in ["0", "33", "x", ""] {
            let e = check_ip(&manual(&format!("10.0.0.2/{p}"), "")).unwrap_err();
            assert!(e.contains("is not a prefix"), "/{p}: {e}");
        }
        let e = check_ip(&manual("10.0.0.256/24", "")).unwrap_err();
        assert_eq!(e, "10.0.0.256 is not an IPv4 address");
        let e = check_ip(&manual("10.0.0.2/24", "router")).unwrap_err();
        assert_eq!(e, "router is not a router address");
        let e = check_ip(&IpSettings {
            manual: None,
            dns: vec!["9.9.9.9".into(), "::1".into()],
        })
        .unwrap_err();
        assert_eq!(e, "::1 is not a DNS server address");
        assert!(check_ip(&IpSettings::default()).is_ok(), "automatic");
    }

    /// Writes IP settings into a throwaway saved connection named by `KESTREL_TEST_CONN` (its
    /// settings path) and reads them back. Run by hand: it changes NetworkManager's settings.
    #[test]
    #[ignore]
    fn writes_ip_settings() {
        let Ok(path) = std::env::var("KESTREL_TEST_CONN") else {
            return;
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let c = Connection::system().await.unwrap();
            let want = IpSettings {
                manual: Some(("10.20.30.40/24".into(), "10.20.30.1".into())),
                dns: vec!["1.1.1.1".into(), "9.9.9.9".into()],
            };
            set_ip(&c, &path, &want).await.unwrap();
            assert_eq!(ip_settings_on(&c, &path).await, Some(want));
            let auto = IpSettings::default();
            set_ip(&c, &path, &auto).await.unwrap();
            assert_eq!(ip_settings_on(&c, &path).await, Some(auto));
        });
    }
}
