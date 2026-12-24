//! How fast the network is moving now (HyprPanel's and p3dro's network speed): bytes in and
//! out per second over the real links, read from `/proc/net/dev` once a second while
//! something shows it. The loopback and virtual links (containers' bridges and veths, VPN
//! tunnels carrying traffic the real link carries again) are left out, so nothing is counted
//! twice.

/// Received and sent bytes so far over the real links.
pub(crate) fn totals(text: &str) -> (u64, u64) {
    let mut rx = 0;
    let mut tx = 0;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let virtual_link = name == "lo"
            || [
                "veth",
                "docker",
                "br-",
                "virbr",
                "podman",
                "cni",
                "tun",
                "tailscale",
                "wg",
                "CloudflareWARP",
            ]
            .iter()
            .any(|p| name.starts_with(p));
        if virtual_link {
            continue;
        }
        let f: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect();
        if f.len() >= 9 {
            rx += f[0];
            tx += f[8];
        }
    }
    (rx, tx)
}

/// Bytes per second down and up, every second.
pub fn stream() -> impl futures::Stream<Item = (u64, u64)> {
    use futures::SinkExt;
    crate::stream::channel(2, async |mut out| {
        let read = || {
            std::fs::read_to_string("/proc/net/dev")
                .map(|t| totals(&t))
                .ok()
        };
        let mut last = read();
        let mut at = std::time::Instant::now();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let now = read();
            let secs = at.elapsed().as_secs_f64().max(0.001);
            at = std::time::Instant::now();
            if let (Some((r0, t0)), Some((r1, t1))) = (last, now) {
                let rate = |a: u64, b: u64| (b.saturating_sub(a) as f64 / secs) as u64;
                if out.send((rate(r0, r1), rate(t0, t1))).await.is_err() {
                    return;
                }
            }
            last = now;
        }
    })
}

/// A rate as people read it: "0 KB/s", "640 KB/s", "1.2 MB/s".
pub fn rate(bytes: u64) -> String {
    let kb = bytes as f64 / 1000.0;
    if kb < 1000.0 {
        format!("{kb:.0} KB/s")
    } else if kb < 10_000.0 {
        format!("{:.1} MB/s", kb / 1000.0)
    } else {
        format!("{:.0} MB/s", kb / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_real_links_only() {
        let t = "Inter-|   Receive  |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n    lo: 500 5 0 0 0 0 0 0 500 5 0 0 0 0 0 0\n wlan0: 1000 10 0 0 0 0 0 0 200 2 0 0 0 0 0 0\nveth1: 77 1 0 0 0 0 0 0 77 1 0 0 0 0 0 0\n";
        assert_eq!(totals(t), (1000, 200));
        assert_eq!(rate(640_000), "640 KB/s");
        assert_eq!(rate(1_250_000), "1.2 MB/s");
    }
}
