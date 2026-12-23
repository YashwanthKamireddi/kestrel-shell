//! Cloudflare WARP and Tailscale, both started only on demand: the toggle starts the system
//! service (a local polkit rule may allow that without a password) and stops it again.
//! Tailscale is reached through tailscaled's own LocalAPI; WARP through warp-cli, which has no
//! other interface.

use super::dbus;
use futures::{SinkExt, Stream, StreamExt};
use zbus::Connection;
use zbus::zvariant::OwnedObjectPath;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
pub const WARP: &str = "warp-svc.service";
pub const TAILSCALE: &str = "tailscaled.service";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub warp: Option<bool>,
    pub tailscale: Option<bool>,
}

async fn unit_path(c: &Connection, unit: &str) -> zbus::Result<OwnedObjectPath> {
    dbus::proxy(c, SYSTEMD, "/org/freedesktop/systemd1", MANAGER)
        .await?
        .call("LoadUnit", &(unit,))
        .await
}

/// Ok(None) when the unit is not installed (systemd loads it as "not-found"), Ok(on) when it
/// is, an error when systemd did not answer. Before, any error read as "not installed" and a
/// systemd timeout at login hid the Tailscale toggle until the next change.
async fn active(c: &Connection, unit: &str) -> zbus::Result<Option<bool>> {
    let p = unit_path(c, unit).await?;
    let get = |name: &'static str| {
        dbus::get::<String>(
            c,
            SYSTEMD,
            p.as_str(),
            "org.freedesktop.systemd1.Unit",
            name,
        )
    };
    if get("LoadState").await? != "loaded" {
        return Ok(None);
    }
    let st = get("ActiveState").await?;
    Ok(Some(matches!(
        st.as_str(),
        "active" | "activating" | "reloading"
    )))
}

async fn read(c: &Connection) -> zbus::Result<State> {
    Ok(State {
        warp: active(c, WARP).await?,
        tailscale: active(c, TAILSCALE).await?,
    })
}

/// Whether WARP's and Tailscale's services run now, read from systemd: what a refused start or
/// stop shows (no unit changed, so `stream` says nothing).
pub async fn now() -> Result<State, String> {
    let c = dbus::system().await.map_err(|e| e.to_string())?;
    read(&c).await.map_err(|e| e.to_string())
}

async fn unit(start: bool, name: &str) -> Result<(), String> {
    let r = async {
        // The kept system bus, whose calls give up after `dbus::CALL_TIMEOUT` (a plain
        // connection waited forever on a wedged systemd).
        let c = dbus::system().await?;
        let _: OwnedObjectPath = dbus::proxy(&c, SYSTEMD, "/org/freedesktop/systemd1", MANAGER)
            .await?
            .call(
                if start { "StartUnit" } else { "StopUnit" },
                &(name, "replace"),
            )
            .await?;
        zbus::Result::Ok(())
    };
    r.await.map_err(|e| {
        let verb = if start { "start" } else { "stop" };
        log::error!("{verb} {name}: {e}");
        match e {
            zbus::Error::MethodError(_, Some(m), _) => m,
            e => e.to_string(),
        }
    })
}

/// `warp_run` for a read whose failure is an answer (its status while the service is off or
/// still starting): not logged.
async fn warp_read(args: &[&str]) -> Result<String, String> {
    warp_cli(args).await
}

/// `warp-cli <args>` (terms accepted): its output, or why not (its own words on stderr), each
/// failure in the log.
async fn warp_run(args: &[&str]) -> Result<String, String> {
    let r = warp_cli(args).await;
    if let Err(why) = &r {
        log::error!("warp-cli {}: {why}", args.join(" "));
    }
    r
}

/// `warp-cli <args>`, its output or why not.
async fn warp_cli(args: &[&str]) -> Result<String, String> {
    let mut a = vec!["--accept-tos"];
    a.extend_from_slice(args);
    let out = tokio::process::Command::new("warp-cli")
        .args(&a)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("warp-cli: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.trim();
    let why = if said.is_empty() {
        format!("warp-cli {} failed ({})", args.join(" "), out.status)
    } else {
        said.lines().next().unwrap_or(said).to_string()
    };
    Err(why)
}

/// Turns WARP on (its service started, then connected) or off: Ok, or why not, for the shell
/// to say. Before, nothing came back: a refused start or a failed connect said nothing.
pub async fn set_warp(on: bool) -> Result<(), String> {
    if on {
        unit(true, WARP).await?;
        // The daemon takes a moment before it answers.
        let mut up = false;
        for _ in 0..20 {
            if warp_read(&["status"]).await.is_ok() {
                up = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        if !up {
            return Err("WARP's service started but did not answer".into());
        }
        warp_run(&["connect"]).await.map(drop)
    } else {
        // Both steps of turning it off: the service is stopped even when the disconnect was
        // refused (stopping it ends the tunnel), and the first failure is said.
        let left = warp_run(&["disconnect"]).await.map(drop);
        let stopped = unit(false, WARP).await;
        left.and(stopped)
    }
}

/// Starts or stops tailscaled: Ok, or why not, for the shell to say.
pub async fn set_tailscale(on: bool) -> Result<(), String> {
    unit(on, TAILSCALE).await
}

/// A device on the tailnet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peer {
    pub name: String,
    pub ip: String,
    pub os: String,
    pub online: bool,
    /// It is this device's exit node now.
    pub exit_node: bool,
    /// It offers itself as an exit node.
    pub exit_option: bool,
    /// When it was last seen, "YYYY-MM-DD" or empty while online.
    pub last_seen: String,
}

/// This device on the tailnet, its settings, and the others.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tailnet {
    /// "Running", "NeedsLogin", "Stopped", …
    pub state: String,
    pub name: String,
    pub tailnet: String,
    pub ip: String,
    pub ip6: String,
    pub magic_dns: bool,
    pub ssh: bool,
    pub shields_up: bool,
    pub peers: Vec<Peer>,
}

// --- Tailscale: its LocalAPI --------------------------------------------------------------
//
// tailscaled answers HTTP/1.1 on its Unix socket, the API its own CLI and GUIs use (Tailscale's
// `client/local` package; handlers in `ipn/localapi/localapi.go`). Before, the `tailscale` CLI
// was started for every read, setting, ping and sign-in, and the sign-in link was scraped from
// `tailscale up`'s stderr.

/// tailscaled's socket: the unit's `--socket`, and Tailscale's default on Linux
/// (`paths.DefaultTailscaledSocket`).
const TS_SOCKET: &str = "/run/tailscale/tailscaled.sock";
/// The host every LocalAPI request names: tailscaled refuses any other (`validHost`).
const TS_API: &str = "http://local-tailscaled.sock/localapi/v0";
/// On Linux only root and the operator may change anything (a 403 otherwise).
const OPERATOR: &str = "Needs permission once: sudo tailscale set --operator=$USER";
/// The longest a read or a setting may take: the socket is local, tailscaled answers at once.
const TS_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// A ping's wait for its pong (the CLI's `--timeout 5s`, as before).
const PING_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// Logging out and the sign-in link both wait for Tailscale's control server.
const CONTROL_WAIT: std::time::Duration = std::time::Duration::from_secs(60);
/// The IPN bus's notifications gathered before the tailnet is read again.
const BUS_QUIET: std::time::Duration = std::time::Duration::from_millis(150);
/// The longest bus line kept while it arrives: a Notify is kilobytes (a peer's whole node at
/// most); past this the stream ends and is made again.
const BUS_LINE_MOST: usize = 16 << 20;

/// `ipn.NotifyWatchOpt` bits (`ipn/backend.go`; the same in 1.104 and 1.106).
const NOTIFY_INITIAL_STATE: u64 = 1 << 1;
/// No netmap on the bus (a no-op since tailscaled stopped sending it; older ones still did).
const NOTIFY_NO_NET_MAP: u64 = 1 << 13;
/// Peers coming, going and changing (online, last seen) as narrow patches.
const NOTIFY_PEER_PATCHES: u64 = 1 << 15;

/// Why a LocalAPI request got no answer.
#[derive(Debug, PartialEq)]
enum Fault {
    /// tailscaled is not listening: stopped, or still starting.
    Down,
    /// It is there but said no, or something else went wrong: why, in plain words.
    Other(String),
}

impl Fault {
    fn reason(self) -> String {
        match self {
            Fault::Down => "Tailscale is not running".into(),
            Fault::Other(why) => why,
        }
    }
}

/// The client for tailscaled's socket. No idle connections are kept: a request is a local
/// connect, and a kept one goes stale when tailscaled restarts.
fn ts_client() -> Result<&'static reqwest::Client, Fault> {
    static C: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .unix_socket(TS_SOCKET)
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| log::warn!("tailscale: client: {e}"))
            .ok()
    })
    .as_ref()
    .ok_or_else(|| Fault::Other("Could not reach Tailscale".into()))
}

fn fault(e: &reqwest::Error) -> Fault {
    let mut at: Option<&dyn std::error::Error> = Some(e);
    while let Some(err) = at {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind as K;
            match io.kind() {
                K::NotFound | K::ConnectionRefused => return Fault::Down,
                K::PermissionDenied => return Fault::Other(format!("No access to {TS_SOCKET}")),
                _ => {}
            }
        }
        at = err.source();
    }
    if e.is_connect() {
        Fault::Down
    } else if e.is_timeout() {
        Fault::Other("Tailscale did not answer".into())
    } else {
        Fault::Other(e.to_string())
    }
}

/// What a refused request means: the operator rule for a 403, else the first line of the
/// error tailscaled gave (`{"Error": …}` from most handlers, plain text from `http.Error`).
fn refusal(status: u16, body: &[u8]) -> String {
    let text = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("Error")?.as_str().map(String::from))
        .unwrap_or_else(|| String::from_utf8_lossy(body).trim().to_string());
    if status == 403 || text.to_ascii_lowercase().contains("access denied") {
        return OPERATOR.into();
    }
    text.lines()
        .next()
        .filter(|l| !l.trim().is_empty())
        .unwrap_or("Failed")
        .to_string()
}

/// One LocalAPI request: the body when it answers `want`.
async fn ts_request(
    method: reqwest::Method,
    path: &str,
    body: Option<&serde_json::Value>,
    want: u16,
    wait: std::time::Duration,
) -> Result<Vec<u8>, Fault> {
    let mut r = ts_client()?
        .request(method, format!("{TS_API}/{path}"))
        .timeout(wait);
    if let Some(b) = body {
        r = r.json(b);
    }
    let res = r.send().await.map_err(|e| fault(&e))?;
    let status = res.status().as_u16();
    let bytes = res.bytes().await.map_err(|e| fault(&e))?;
    if status != want {
        return Err(Fault::Other(refusal(status, &bytes)));
    }
    Ok(bytes.to_vec())
}

/// The whole lines once `more` has come: the bus writes one JSON Notify per line (Go's
/// `json.Encoder`); a line still arriving stays in `buf` (the body's chunks are cut anywhere).
fn bus_lines(buf: &mut Vec<u8>, more: &[u8]) -> Vec<Vec<u8>> {
    buf.extend_from_slice(more);
    let mut out = Vec::new();
    while let Some(i) = buf.iter().position(|&b| b == b'\n') {
        let line: Vec<u8> = buf.drain(..=i).collect();
        let line = line.trim_ascii();
        if !line.is_empty() {
            out.push(line.to_vec());
        }
    }
    out
}

/// tailscaled's IPN bus (`watch-ipn-bus`): its notifications, a line each, until it goes.
/// Returns once tailscaled holds the watch (it answers only after adding the watcher), so
/// nothing that happens after this returns is missed.
async fn watch(mask: u64) -> Result<impl Stream<Item = Vec<u8>> + Send, Fault> {
    let res = ts_client()?
        .get(format!("{TS_API}/watch-ipn-bus?mask={mask}"))
        .send()
        .await
        .map_err(|e| fault(&e))?;
    let status = res.status().as_u16();
    if status != 200 {
        let body = res.bytes().await.unwrap_or_default();
        return Err(Fault::Other(refusal(status, &body)));
    }
    let start = (res, Vec::new(), std::collections::VecDeque::new());
    Ok(futures::stream::unfold(
        start,
        |(mut res, mut buf, mut ready)| async move {
            loop {
                if let Some(line) = ready.pop_front() {
                    return Some((line, (res, buf, ready)));
                }
                match res.chunk().await {
                    Ok(Some(more)) if buf.len() + more.len() <= BUS_LINE_MOST => {
                        ready.extend(bus_lines(&mut buf, &more));
                    }
                    Ok(Some(_)) => {
                        log::warn!("tailscale: a bus line over {BUS_LINE_MOST} bytes");
                        return None;
                    }
                    Ok(None) | Err(_) => return None,
                }
            }
        },
    ))
}

/// The sign-in link a notification carries (`Notify.BrowseToURL`), if any.
fn browse_url(line: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    let u = v.get("BrowseToURL")?.as_str()?;
    u.starts_with("https://").then(|| u.to_string())
}

/// The tailnet from `/localapi/v0/status` (`ipnstate.Status`) and `/localapi/v0/prefs`
/// (`ipn.Prefs`): the same objects `tailscale status --json` and `tailscale debug prefs` print.
fn parse_tailnet(v: &serde_json::Value, prefs: &serde_json::Value) -> Tailnet {
    use serde_json::Value;
    let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let bool_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    let ips = |v: &Value| -> Vec<String> {
        v.get("TailscaleIPs")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    let me = v.get("Self");
    let my_ips = me.map(ips).unwrap_or_default();
    let mut peers: Vec<Peer> = v
        .get("Peer")
        .and_then(Value::as_object)
        .map(|m| {
            m.values()
                .map(|p| {
                    let online = bool_of(p, "Online");
                    let seen = str_of(p, "LastSeen");
                    Peer {
                        name: str_of(p, "HostName"),
                        ip: ips(p).into_iter().next().unwrap_or_default(),
                        os: str_of(p, "OS"),
                        online,
                        exit_node: bool_of(p, "ExitNode"),
                        exit_option: bool_of(p, "ExitNodeOption"),
                        last_seen: if online || seen.starts_with("0001") {
                            String::new()
                        } else {
                            seen.get(..10).unwrap_or("").to_string()
                        },
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    peers.sort_by(|a, b| b.online.cmp(&a.online).then(a.name.cmp(&b.name)));
    Tailnet {
        state: str_of(v, "BackendState"),
        name: me.map(|m| str_of(m, "HostName")).unwrap_or_default(),
        tailnet: v
            .get("CurrentTailnet")
            .map(|t| str_of(t, "Name"))
            .unwrap_or_default(),
        ip: my_ips
            .iter()
            .find(|i| !i.contains(':'))
            .cloned()
            .unwrap_or_default(),
        ip6: my_ips
            .iter()
            .find(|i| i.contains(':'))
            .cloned()
            .unwrap_or_default(),
        magic_dns: bool_of(prefs, "CorpDNS"),
        ssh: bool_of(prefs, "RunSSH"),
        shields_up: bool_of(prefs, "ShieldsUp"),
        peers,
    }
}

/// The tailnet and this device's settings, read from tailscaled.
async fn read_tailnet() -> Result<Tailnet, Fault> {
    let status = ts_request(reqwest::Method::GET, "status", None, 200, TS_WAIT).await?;
    let prefs = ts_request(reqwest::Method::GET, "prefs", None, 200, TS_WAIT).await?;
    let status: serde_json::Value = serde_json::from_slice(&status)
        .map_err(|e| Fault::Other(format!("Tailscale's status: {e}")))?;
    // Unreadable settings are an error, not "all off" (Magic DNS, SSH and Shields showed off).
    let prefs = serde_json::from_slice(&prefs)
        .map_err(|e| Fault::Other(format!("Tailscale's settings: {e}")))?;
    Ok(parse_tailnet(&status, &prefs))
}

/// The tailnet, live while it is watched (its page open): read on start and again after each
/// burst of tailscaled's notifications (state, settings, this device, peers coming, going and
/// changing). A notification only means "read again" (docs/ARCHITECTURE.md, truth over events).
/// While tailscaled is not listening (stopped, or still starting) it ends without a reading, so
/// the supervisor's backoff waits for it; a refusal is said once and then nothing changes
/// until it is watched again.
pub fn tailnet() -> impl Stream<Item = Result<Tailnet, String>> {
    crate::stream::channel(4, async |mut out| {
        let bus = match watch(NOTIFY_NO_NET_MAP | NOTIFY_PEER_PATCHES).await {
            Ok(b) => b,
            Err(Fault::Down) => return,
            Err(Fault::Other(why)) => {
                let _ = out.send(Err(why)).await;
                std::future::pending::<()>().await;
                return;
            }
        };
        let mut bus = Box::pin(bus);
        let mut last = None;
        loop {
            let read = read_tailnet().await.map_err(Fault::reason);
            if last.as_ref() != Some(&read) {
                last = Some(read.clone());
                if out.send(read).await.is_err() {
                    return;
                }
            }
            if bus.next().await.is_none() {
                return;
            }
            let start = tokio::time::Instant::now();
            loop {
                match crate::stream::in_burst(&mut bus, start, BUS_QUIET).await {
                    Some(Some(_)) => {}
                    Some(None) => return,
                    None => break,
                }
            }
        }
    })
}

/// A change to the tailnet the page makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TsCommand {
    /// Connect again after a disconnect (tailscaled up, `WantRunning` off): what Tailscale's
    /// own tray's Connect sends (`client/systray`).
    Connect,
    MagicDns(bool),
    Ssh(bool),
    ShieldsUp(bool),
    /// Internet out through this peer (its Tailscale address), or from here.
    ExitNode(Option<String>),
    Logout,
}

/// The `ipn.MaskedPrefs` a setting sends: each field with its `…Set` flag, as `tailscale set`
/// sends it (`cmd/tailscale/cli/set.go`). An exit node goes by its address with the ID cleared
/// (tailscaled resolves the address to its node); none clears both.
fn masked_prefs(c: &TsCommand) -> Option<serde_json::Value> {
    use serde_json::json;
    Some(match c {
        TsCommand::Connect => json!({ "WantRunning": true, "WantRunningSet": true }),
        TsCommand::MagicDns(on) => json!({ "CorpDNS": on, "CorpDNSSet": true }),
        TsCommand::Ssh(on) => json!({ "RunSSH": on, "RunSSHSet": true }),
        TsCommand::ShieldsUp(on) => json!({ "ShieldsUp": on, "ShieldsUpSet": true }),
        TsCommand::ExitNode(ip) => json!({
            "ExitNodeIP": ip.as_deref().unwrap_or(""),
            "ExitNodeIPSet": true,
            "ExitNodeID": "",
            "ExitNodeIDSet": true,
        }),
        TsCommand::Logout => return None,
    })
}

/// Makes the change: Ok, or why not (e.g. that it needs an operator). What changed comes back
/// through `tailnet()`: tailscaled announces it on its bus.
pub async fn tailscale(cmd: TsCommand) -> Result<(), String> {
    if let TsCommand::ExitNode(Some(ip)) = &cmd
        && ip.parse::<std::net::IpAddr>().is_err()
    {
        return Err(format!("Not an address: {ip}"));
    }
    let r = match masked_prefs(&cmd) {
        Some(p) => ts_request(reqwest::Method::PATCH, "prefs", Some(&p), 200, TS_WAIT).await,
        None => ts_request(reqwest::Method::POST, "logout", None, 204, CONTROL_WAIT).await,
    };
    r.map(|_| ()).map_err(Fault::reason)
}

/// A ping's answer (`ipnstate.PingResult`): the round trip, "23 ms", or None.
fn ping_reply(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    if v.get("Err")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|e| !e.is_empty())
    {
        return None;
    }
    let s = v.get("LatencySeconds")?.as_f64()?;
    Some(format!("{} ms", (s * 1000.0).round() as u64))
}

/// The round trip to a peer, "23 ms", or None: one disco ping, the CLI's default kind.
pub async fn tailscale_ping(ip: String) -> Option<String> {
    let ip: std::net::IpAddr = ip.parse().ok()?;
    let path = format!("ping?ip={ip}&size=0&type=disco");
    let body = ts_request(reqwest::Method::POST, &path, None, 200, PING_WAIT)
        .await
        .ok()?;
    ping_reply(&body)
}

/// Starts signing in and opens Tailscale's sign-in page: the link comes on the bus
/// (`Notify.BrowseToURL`) once tailscaled has it from its control server, as `tailscale up`
/// waits for it. Finishing the sign-in starts the tailnet (tailscaled sets WantRunning).
pub async fn tailscale_login() -> Result<(), String> {
    // Watched first, so the link cannot come before anyone listens; a sign-in already under
    // way hands its link in the first notification.
    let mut bus = Box::pin(watch(NOTIFY_INITIAL_STATE).await.map_err(Fault::reason)?);
    ts_request(
        reqwest::Method::POST,
        "login-interactive",
        None,
        204,
        TS_WAIT,
    )
    .await
    .map_err(Fault::reason)?;
    let link = tokio::time::timeout(CONTROL_WAIT, async {
        while let Some(line) = bus.next().await {
            if let Some(u) = browse_url(&line) {
                return Some(u);
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| "Tailscale sent no sign-in link".to_string())?;
    crate::compositor::run(crate::compositor::Action::Open(link)).await
}

/// What WARP says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Warp {
    /// "Connected", "Disconnected", "Connecting", …
    pub status: String,
    pub reason: String,
    /// The mode as warp-cli names it ("warp+doh", "tunnel_only", …) when known.
    pub mode: String,
    pub account: String,
    /// Tunnel figures (protocol, endpoint, handshake, traffic), as warp-cli words them.
    pub stats: Vec<(String, String)>,
}

/// warp-cli's "key: value" lines as pairs. A settings line starts with where its value came
/// from in parentheses ("(user set)", "(consumer overrides)", "(default)"…, then a tab: the
/// 2026 client's form), which is not part of the key: read with it, "Mode" was never found
/// and no mode showed as chosen.
fn pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            let k = k.trim();
            let k = match k.strip_prefix('(').and_then(|r| r.split_once(')')) {
                Some((_, rest)) => rest.trim(),
                None => k,
            };
            let v = v.trim();
            (!k.is_empty() && !v.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// How often the WARP page reads WARP again while it shows: warp-cli is WARP's only interface
/// and its `--listen` stream's output is not documented, so its state and the tunnel's figures
/// are read as the Caffeine page reads its list (`HOLDERS_EVERY`). Before, the page read once
/// when it opened: switched on, it said "Connecting" until it was opened again.
const WARP_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

fn value_of(v: &[(String, String)], k: &str) -> String {
    v.iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(k))
        .map(|(_, b)| b.clone())
        .unwrap_or_default()
}

/// "32ms" as "32 ms", "142.8MB" as "142.8 MB": a figure and its unit apart.
fn spaced(v: &str) -> String {
    match v.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) if i > 0 && v[..i].ends_with(|c: char| c.is_ascii_digit()) => {
            format!("{} {}", &v[..i], &v[i..])
        }
        _ => v.to_string(),
    }
}

/// `warp-cli tunnel stats` in plain words, the figures a person reads: the protocol, the
/// Cloudflare address it reaches (an unused "::" or "0.0.0.0" side dropped), latency, loss
/// and the traffic both ways ("Sent: 142.8MB; Received: 339.6MB" is one line). The time since
/// the last handshake and the TLS details are left out.
fn tunnel_figures(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.starts_with(char::is_whitespace)) {
        for part in line.split("; ") {
            let Some((k, v)) = part.split_once(':') else {
                continue;
            };
            let v = v.trim();
            let (name, value) = match k.trim() {
                "Tunnel Protocol" => ("Protocol", v.to_string()),
                "Endpoints" => (
                    "Endpoint",
                    v.split(", ")
                        .filter(|a| !matches!(*a, "::" | "0.0.0.0" | ""))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                "Estimated latency" => ("Latency", spaced(v)),
                "Estimated loss" => ("Loss", v.to_string()),
                "Sent" => ("Sent", spaced(v)),
                "Received" => ("Received", spaced(v)),
                _ => continue,
            };
            if !value.is_empty() {
                out.push((name.to_string(), value));
            }
        }
    }
    out
}

/// WARP's state and its tunnel's figures over what was known (`w`'s mode and account): None
/// while its service does not answer (off, or still starting). A tunnel not up has no
/// figures; one that can't be read has none either (before, its failure hid the whole page).
async fn warp_now(mut w: Warp) -> Option<Warp> {
    // Not answering is the service off (or still starting): said by the page, not logged.
    let status = pairs(&warp_read(&["status"]).await.ok()?);
    w.status = value_of(&status, "Status update");
    w.reason = value_of(&status, "Reason");
    w.stats = if w.status.starts_with("Connected") {
        warp_read(&["tunnel", "stats"])
            .await
            .map(|t| tunnel_figures(&t))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Some(w)
}

/// WARP's status, mode, account and tunnel figures: None while its service is off (`status`
/// can't reach its daemon), an error when its settings could not be read.
pub async fn warp() -> Result<Option<Warp>, String> {
    let Some(w) = warp_now(Warp::default()).await else {
        return Ok(None);
    };
    let settings = pairs(&warp_run(&["settings"]).await?);
    let mode = match value_of(&settings, "Mode").as_str() {
        "WarpWithDnsOverHttps" => "warp+doh",
        "WarpWithDnsOverTls" => "warp+dot",
        "Warp" => "warp",
        "DnsOverHttps" => "doh",
        "DnsOverTls" => "dot",
        "WarpProxy" | "Proxy" => "proxy",
        "TunnelOnly" | "WarpTunnelOnly" => "tunnel_only",
        _ => "",
    }
    .to_string();
    let reg = pairs(&warp_run(&["registration", "show"]).await?);
    Ok(Some(Warp {
        mode,
        account: value_of(&reg, "Account type"),
        ..w
    }))
}

/// WARP while its page shows: read whole at first (and again whenever its service was not
/// answering), then its state and figures every `WARP_EVERY`; each change is sent.
pub fn warp_live() -> impl Stream<Item = Result<Option<Warp>, String>> {
    crate::stream::channel(4, async |mut out| {
        let mut last: Option<Result<Option<Warp>, String>> = None;
        loop {
            let now = match &last {
                Some(Ok(Some(w))) => Ok(warp_now(w.clone()).await),
                _ => warp().await,
            };
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                if out.send(now).await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(WARP_EVERY).await;
        }
    })
}

/// Sets WARP's mode (`warp-cli mode <mode>`): Ok, or why not.
pub async fn warp_mode(mode: String) -> Result<(), String> {
    warp_run(&["mode", &mode]).await.map(drop)
}

/// The service's state stream: a snapshot on start and after every change.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(4, async |mut out| {
        // Every step is needed to follow the units, so each failure ends the stream with its
        // reason (the supervisor tries again and health shows it). Before, a refused
        // `Subscribe` was thrown away and the toggles never moved again.
        let setup = async {
            let c = dbus::connect(dbus::Bus::System).await?;
            // systemd only signals unit changes to subscribers.
            let _: () = dbus::proxy(&c, SYSTEMD, "/org/freedesktop/systemd1", MANAGER)
                .await?
                .call("Subscribe", &())
                .await?;
            let mut streams = Vec::new();
            for u in [WARP, TAILSCALE] {
                let p = unit_path(&c, u).await?;
                let rule = zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .interface("org.freedesktop.DBus.Properties")?
                    .path(p.to_string())?
                    .build();
                let s = zbus::MessageStream::for_match_rule(rule, &c, Some(16)).await?;
                streams.push(s.map(|_| ()));
            }
            zbus::Result::Ok((c, streams))
        };
        let (c, streams) = match setup.await {
            Ok(v) => v,
            Err(e) => {
                log::error!("vpn: WARP's and Tailscale's units can't be followed ({e})");
                return;
            }
        };
        // Each unit's stream ends when the connection closes: then this starts over.
        let mut changes = Box::pin(dbus::debounce(
            futures::stream::select_all(streams),
            std::time::Duration::from_millis(150),
        ));
        dbus::follow("vpn", &mut changes, || read(&c), &mut out).await;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warp_output_becomes_pairs() {
        let text = "Status update: Connected\n\
                    (consumer overrides)\tMode: WarpWithDnsOverHttps\n\
                    Reason:\n\
                    : orphan value\n\
                    Endpoint: 162.159.193.1:2408\n\
                    not a pair\n";
        assert_eq!(
            pairs(text),
            [
                ("Status update".to_string(), "Connected".to_string()),
                ("Mode".to_string(), "WarpWithDnsOverHttps".to_string()),
                // Only the first colon splits: an address keeps its port.
                ("Endpoint".to_string(), "162.159.193.1:2408".to_string()),
            ]
        );
        assert!(pairs("").is_empty());
    }

    /// `warp-cli tunnel stats` from the 2026 client (taken 2026-12-18).
    #[test]
    fn tunnel_stats_read_plainly() {
        let text = "Tunnel Protocol: MASQUE (HTTPS via UDP)\n\
                    Endpoints: 162.159.198.2, ::\n\
                    Time since last handshake: 500s\n\
                    Sent: 142.8MB; Received: 339.6MB\n\
                    Estimated latency: 32ms\n\
                    Estimated loss: 0.00%\n\
                    TLS Handshake:\n\
                    \tVersion: TLSv1.3\n\
                    \tSNI: consumer-masque.cloudflareclient.com\n";
        let f = tunnel_figures(text);
        let f: Vec<(&str, &str)> = f.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            f,
            [
                ("Protocol", "MASQUE (HTTPS via UDP)"),
                ("Endpoint", "162.159.198.2"),
                ("Sent", "142.8 MB"),
                ("Received", "339.6 MB"),
                ("Latency", "32 ms"),
                ("Loss", "0.00%"),
            ]
        );
        assert!(tunnel_figures("").is_empty());
    }

    /// A made-up `ipnstate.Status` (the shape `/localapi/v0/status` answers) and `ipn.Prefs`.
    #[test]
    fn status_and_prefs_become_the_tailnet() {
        let status = serde_json::json!({
            "Version": "1.106.3",
            "BackendState": "Running",
            "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"],
            "Self": {
                "HostName": "laptop",
                "OS": "linux",
                "TailscaleIPs": ["100.64.0.1", "fd7a:115c:a1e0::1"],
                "Online": true
            },
            "CurrentTailnet": { "Name": "example.ts.net", "MagicDNSEnabled": true },
            "Peer": {
                "nodekey:a": {
                    "HostName": "server",
                    "OS": "linux",
                    "TailscaleIPs": ["100.64.0.2"],
                    "Online": false,
                    "LastSeen": "2026-11-01T10:00:00Z",
                    "ExitNodeOption": true
                },
                "nodekey:b": {
                    "HostName": "phone",
                    "OS": "android",
                    "TailscaleIPs": ["100.64.0.3", "fd7a:115c:a1e0::3"],
                    "Online": true,
                    "LastSeen": "0001-01-01T00:00:00Z",
                    "ExitNode": true,
                    "ExitNodeOption": true
                },
                "nodekey:c": {
                    "HostName": "old",
                    "OS": "windows",
                    "TailscaleIPs": ["100.64.0.4"],
                    "LastSeen": "0001-01-01T00:00:00Z"
                }
            }
        });
        let prefs = serde_json::json!({ "CorpDNS": true, "RunSSH": false, "ShieldsUp": true });
        let t = parse_tailnet(&status, &prefs);
        assert_eq!(t.state, "Running");
        assert_eq!(t.name, "laptop");
        assert_eq!(t.tailnet, "example.ts.net");
        assert_eq!(
            (t.ip.as_str(), t.ip6.as_str()),
            ("100.64.0.1", "fd7a:115c:a1e0::1")
        );
        assert!(t.magic_dns && !t.ssh && t.shields_up);
        // Online first, then by name; an offline peer keeps the day it was last seen, a
        // never-seen one (Go's zero time) none.
        let names: Vec<&str> = t.peers.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["phone", "old", "server"]);
        assert_eq!(t.peers[0].ip, "100.64.0.3");
        assert!(t.peers[0].exit_node && t.peers[0].exit_option && t.peers[0].online);
        assert_eq!(t.peers[0].last_seen, "");
        assert_eq!(t.peers[1].last_seen, "");
        assert_eq!(t.peers[2].last_seen, "2026-11-01");
        assert!(!t.peers[2].exit_node && t.peers[2].exit_option);
        // Signed out: no Self, no peers, no prefs read.
        let t = parse_tailnet(
            &serde_json::json!({ "BackendState": "NeedsLogin", "Self": null, "Peer": null }),
            &serde_json::Value::Null,
        );
        assert_eq!(t.state, "NeedsLogin");
        assert!(t.name.is_empty() && t.ip.is_empty() && t.peers.is_empty() && !t.magic_dns);
    }

    /// The bus body comes in pieces cut anywhere: only whole lines come out, blank ones never.
    #[test]
    fn bus_body_becomes_lines() {
        let mut buf = Vec::new();
        assert!(bus_lines(&mut buf, b"{\"Version\":\"1\"").is_empty());
        assert_eq!(
            bus_lines(&mut buf, b",\"State\":6}\n\n{\"Prefs\":{}}\n{\"Brow"),
            [
                b"{\"Version\":\"1\",\"State\":6}".to_vec(),
                b"{\"Prefs\":{}}".to_vec()
            ]
        );
        assert_eq!(buf, b"{\"Brow");
        assert_eq!(
            bus_lines(&mut buf, b"seToURL\":null}\r\n"),
            [b"{\"BrowseToURL\":null}".to_vec()]
        );
        assert!(buf.is_empty());
    }

    #[test]
    fn notify_lines_give_the_sign_in_link() {
        assert_eq!(
            browse_url(br#"{"Version":"1.106.3","BrowseToURL":"https://login.example/a/1"}"#),
            Some("https://login.example/a/1".to_string())
        );
        assert_eq!(browse_url(br#"{"Version":"1.106.3","State":2}"#), None);
        assert_eq!(browse_url(br#"{"BrowseToURL":null}"#), None);
        // Only a web page is opened.
        assert_eq!(browse_url(br#"{"BrowseToURL":"file:///etc/passwd"}"#), None);
        assert_eq!(browse_url(b"not json"), None);
    }

    #[test]
    fn settings_become_masked_prefs() {
        use serde_json::json;
        assert_eq!(
            masked_prefs(&TsCommand::MagicDns(false)),
            Some(json!({ "CorpDNS": false, "CorpDNSSet": true }))
        );
        assert_eq!(
            masked_prefs(&TsCommand::Ssh(true)),
            Some(json!({ "RunSSH": true, "RunSSHSet": true }))
        );
        assert_eq!(
            masked_prefs(&TsCommand::ShieldsUp(true)),
            Some(json!({ "ShieldsUp": true, "ShieldsUpSet": true }))
        );
        assert_eq!(
            masked_prefs(&TsCommand::ExitNode(Some("100.64.0.2".into()))),
            Some(json!({
                "ExitNodeIP": "100.64.0.2", "ExitNodeIPSet": true,
                "ExitNodeID": "", "ExitNodeIDSet": true
            }))
        );
        assert_eq!(
            masked_prefs(&TsCommand::ExitNode(None)),
            Some(json!({
                "ExitNodeIP": "", "ExitNodeIPSet": true,
                "ExitNodeID": "", "ExitNodeIDSet": true
            }))
        );
        assert_eq!(
            masked_prefs(&TsCommand::Connect),
            Some(json!({ "WantRunning": true, "WantRunningSet": true }))
        );
        assert_eq!(masked_prefs(&TsCommand::Logout), None);
    }

    #[test]
    fn ping_results_and_refusals_read_plainly() {
        assert_eq!(
            ping_reply(br#"{"IP":"100.64.0.2","Err":"","LatencySeconds":0.0234}"#),
            Some("23 ms".to_string())
        );
        assert_eq!(
            ping_reply(br#"{"IP":"100.64.0.2","Err":"no matching peer","LatencySeconds":0}"#),
            None
        );
        assert_eq!(ping_reply(b"{}"), None);
        assert_eq!(refusal(403, b"prefs write access denied\n"), OPERATOR);
        assert_eq!(
            refusal(400, br#"{"Error":"Access denied: checkprefs"}"#),
            OPERATOR
        );
        assert_eq!(
            refusal(400, br#"{"Error":"exit node cannot be changed\nmore"}"#),
            "exit node cannot be changed"
        );
        assert_eq!(refusal(500, b""), "Failed");
    }
}
