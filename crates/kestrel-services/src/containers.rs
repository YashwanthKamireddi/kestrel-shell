//! Containers (p3dro's Docker panel, native): podman's (rootless, the user's) or Docker's, through
//! their own API socket (Docker's REST API, which podman serves too), never their command line.
//!
//! How many run is read from the process table: every running container has its monitor
//! process (podman's `conmon`, Docker's `containerd-shim`), so the bar can count them every few
//! seconds without waking podman, whose API is socket-activated: asking it starts a service
//! (tens of MB) that a held event stream would keep alive all day. The full list and the
//! actions go through the socket only while the panel is open.

use serde::Deserialize;

/// One container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// "running", "exited", "created", "paused".
    pub state: String,
    /// What the engine says ("Up 3 minutes", "Exited (0) 2 hours ago").
    pub status: String,
    /// Ports published on this computer.
    pub ports: Vec<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Raw {
    id: String,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    image: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    ports: Option<Vec<RawPort>>,
}

#[derive(Deserialize)]
struct RawPort {
    #[serde(rename = "PublicPort", default)]
    public: Option<u16>,
}

/// The engines' sockets, podman's (rootless) first.
fn sockets() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
        v.push(std::path::PathBuf::from(run).join("podman/podman.sock"));
    }
    v.push("/run/docker.sock".into());
    v.push("/var/run/docker.sock".into());
    v.into_iter().filter(|p| p.exists()).collect()
}

/// One HTTP/1.1 request over the engine's socket: the body of its answer, or why not.
async fn request(method: &str, path: &str) -> Result<String, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = sockets()
        .into_iter()
        .next()
        .ok_or_else(|| "No container engine (podman or Docker) is set up".to_string())?;
    let mut s = tokio::net::UnixStream::connect(&socket)
        .await
        .map_err(|e| format!("{}: {e}", socket.display()))?;
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: engine\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(10), s.read_to_end(&mut raw))
        .await
        .map_err(|_| "The container engine did not answer".to_string())?
        .map_err(|e| e.to_string())?;
    // Bytes until the body is whole: a chunk ends at any byte (Go's server cuts every 4 KB),
    // so text decoded before joining split characters and its slices fell inside them.
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "A broken answer".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let body = &raw[split + 4..];
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| "An answer without a status".to_string())?;
    let body = if head.contains("transfer-encoding: chunked") {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    let body = String::from_utf8(body).map_err(|e| format!("The answer is not text: {e}"))?;
    if (200..300).contains(&status) {
        Ok(body)
    } else {
        Err(format!("The engine said {status}"))
    }
}

/// A chunked body joined back into one, as bytes; a broken one is an error.
fn dechunk(body: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let line = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or("A chunked answer cut short")?;
        let size = std::str::from_utf8(&rest[..line]).map_err(|e| e.to_string())?;
        // A size may carry extensions after ';'.
        let size = size.split(';').next().unwrap_or("").trim();
        let n =
            usize::from_str_radix(size, 16).map_err(|_| format!("A bad chunk size {size:?}"))?;
        let after = &rest[line + 2..];
        if n == 0 {
            return Ok(out);
        }
        if after.len() < n {
            return Err("A chunked answer cut short".into());
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
}

/// Every container, running ones first.
pub async fn list() -> Result<Vec<Container>, String> {
    let body = request("GET", "/containers/json?all=true").await?;
    let raw: Vec<Raw> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let mut v: Vec<Container> = raw
        .into_iter()
        .map(|r| {
            let mut ports: Vec<u16> = r
                .ports
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| p.public)
                .collect();
            ports.sort_unstable();
            ports.dedup();
            Container {
                id: r.id,
                name: r
                    .names
                    .first()
                    .map(|n| n.trim_start_matches('/').to_string())
                    .unwrap_or_default(),
                image: r.image,
                state: r.state.to_lowercase(),
                status: r.status,
                ports,
            }
        })
        .collect();
    v.sort_by(|a, b| {
        (b.state == "running")
            .cmp(&(a.state == "running"))
            .then(a.name.cmp(&b.name))
    });
    Ok(v)
}

/// Starts, stops or restarts container `id` (`what`: "start", "stop", "restart").
pub async fn act(id: String, what: &'static str) -> Result<(), String> {
    request("POST", &format!("/containers/{id}/{what}"))
        .await
        .map(|_| ())
}

/// How many containers run now: their monitor processes (podman's `conmon`, Docker's
/// `containerd-shim*`), this user's for podman.
pub fn running() -> usize {
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return 0;
    };
    procs
        .flatten()
        .filter(|p| {
            p.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter(|p| {
            std::fs::read_to_string(p.path().join("comm")).is_ok_and(|c| {
                let c = c.trim();
                c == "conmon" || c.starts_with("containerd-shim")
            })
        })
        .count()
}

/// The count, read now and every 5 s, sent when it changed.
pub fn count() -> impl futures::Stream<Item = usize> {
    use futures::SinkExt;
    crate::stream::channel(2, async |mut out| {
        let mut last = None;
        loop {
            let n = tokio::task::spawn_blocking(running).await.unwrap_or(0);
            if last != Some(n) {
                if out.send(n).await.is_err() {
                    return;
                }
                last = Some(n);
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunked_body_is_joined() {
        assert_eq!(
            dechunk(b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n").as_deref(),
            Ok(&b"hello world"[..])
        );
    }

    #[test]
    fn a_character_split_across_chunks_is_whole_and_a_cut_answer_is_an_error() {
        // "é" is two bytes, here in two chunks.
        let body = b"2\r\na\xc3\r\n1\r\n\xa9\r\n0\r\n\r\n";
        assert_eq!(
            String::from_utf8(dechunk(body).unwrap()).unwrap(),
            "a\u{e9}"
        );
        assert!(dechunk(b"5\r\nhel").is_err());
    }
}
