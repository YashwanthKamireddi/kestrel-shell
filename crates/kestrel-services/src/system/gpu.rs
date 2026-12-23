//! The GPU's load for Command's readings of the machine, read as nvtop and GNOME's Resources read it: each
//! DRM client's engine time from `/proc/PID/fdinfo` (the kernel's `drm-engine-<name>: N ns`,
//! Documentation/gpu/drm-usage-stats.rst: i915, xe, amdgpu, nouveau, msm, panfrost…), the
//! clients told apart by `drm-pdev` and `drm-client-id` (one client is often open on several
//! descriptors and processes). The load is the busiest engine's share of the time, as
//! Windows' Task Manager shows a GPU's (3D, video decode, copy: whichever is highest), each
//! engine's time over the engines of its kind (`drm-engine-capacity-<name>`). Only the user's
//! own processes can be read, which on a desktop is every client that draws (the compositor
//! and the apps). No privilege, no perf counters.

use std::collections::HashMap;

/// Engine times so far, per client: (`drm-pdev`, `drm-client-id`) -> engine -> ns; and how
/// many engines of each kind there are.
#[derive(Clone, Debug, Default)]
pub struct Times {
    clients: HashMap<(String, u64), HashMap<String, u64>>,
    capacity: HashMap<String, u32>,
}

/// One client's fields from its fdinfo text.
fn parse(text: &str, times: &mut Times) {
    let (mut pdev, mut id) = (String::new(), None);
    let mut engines = HashMap::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim();
        if k == "drm-pdev" {
            pdev = v.to_string();
        } else if k == "drm-client-id" {
            id = v.parse::<u64>().ok();
        } else if let Some(name) = k.strip_prefix("drm-engine-capacity-") {
            if let Ok(n) = v.parse::<u32>() {
                times.capacity.insert(name.to_string(), n.max(1));
            }
        } else if let Some(name) = k.strip_prefix("drm-engine-")
            && let Some(ns) = v
                .strip_suffix(" ns")
                .and_then(|n| n.trim().parse::<u64>().ok())
        {
            engines.insert(name.to_string(), ns);
        }
    }
    if let Some(id) = id
        && !engines.is_empty()
    {
        times.clients.insert((pdev, id), engines);
    }
}

/// Where the GPU's clients are read: each of the user's processes' DRM descriptors' fdinfo
/// files. Finding them reads every descriptor of every process (a link each: 1172 of them, about
/// 6 ms, on the development machine 2026-12-15), so a process's are found once, when it is first seen, and
/// all again every `RESCAN` updates (a process that opens the GPU late is found then); reading
/// the times is then a few small files.
#[derive(Clone, Debug, Default)]
pub struct Clients {
    fdinfo: HashMap<u32, Vec<std::path::PathBuf>>,
    updates: u32,
}

/// Every this many `Clients::update`s, every process's descriptors are looked at again.
const RESCAN: u32 = 20;

impl Clients {
    /// The user's processes now are `own`: the new ones' DRM descriptors found, the gone ones
    /// dropped.
    pub fn update(&mut self, own: impl Iterator<Item = u32>) {
        self.updates += 1;
        if self.updates >= RESCAN {
            self.updates = 0;
            self.fdinfo.clear();
        }
        let own: std::collections::HashSet<u32> = own.collect();
        self.fdinfo.retain(|pid, _| own.contains(pid));
        for pid in own {
            self.fdinfo.entry(pid).or_insert_with(|| drm_fdinfo(pid));
        }
    }

    /// Every client's engine times now.
    pub fn times(&self) -> Times {
        let mut t = Times::default();
        for text in self
            .fdinfo
            .values()
            .flatten()
            .filter_map(|f| std::fs::read_to_string(f).ok())
        {
            parse(&text, &mut t);
        }
        t
    }
}

/// Process `pid`'s DRM descriptors' fdinfo files.
fn drm_fdinfo(pid: u32) -> Vec<std::path::PathBuf> {
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return Vec::new();
    };
    fds.flatten()
        .filter(|fd| {
            std::fs::read_link(fd.path())
                .is_ok_and(|p| p.as_os_str().as_encoded_bytes().starts_with(b"/dev/dri/"))
        })
        .map(|fd| format!("/proc/{pid}/fdinfo/{}", fd.file_name().to_string_lossy()).into())
        .collect()
}

/// The busiest engine's share between two readings `secs` apart, in percent. A client not in
/// the first reading counts nothing yet (as a new process's CPU); none at all: no GPU reading.
pub fn busy(before: &Times, after: &Times, secs: f32) -> Option<u8> {
    if after.clients.is_empty() {
        return None;
    }
    let mut spent: HashMap<&str, u64> = HashMap::new();
    for (client, engines) in &after.clients {
        let Some(was) = before.clients.get(client) else {
            continue;
        };
        for (name, ns) in engines {
            let d = ns.saturating_sub(was.get(name).copied().unwrap_or(*ns));
            *spent.entry(name.as_str()).or_default() += d;
        }
    }
    let span = f64::from(secs.max(0.001)) * 1e9;
    let top = spent
        .iter()
        .map(|(name, ns)| {
            let n = after.capacity.get(*name).copied().unwrap_or(1);
            *ns as f64 / (span * f64::from(n))
        })
        .fold(0.0, f64::max);
    Some((top * 100.0).round().clamp(0.0, 100.0) as u8)
}

/// The GPU's clock now, MHz: i915's `gt_act_freq_mhz`, xe's `act_freq` (0 while it sleeps).
pub fn mhz() -> Option<u32> {
    let rd = std::fs::read_dir("/sys/class/drm").ok()?;
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // The cards, not their connectors ("card1-HDMI-A-1").
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        for f in ["gt_act_freq_mhz", "device/tile0/gt0/freq0/act_freq"] {
            if let Some(v) = std::fs::read_to_string(e.path().join(f))
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok())
            {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\n\
        drm-total-system0:\t255100 KiB\ndrm-engine-render:\t1000000000 ns\ndrm-engine-copy:\t0 ns\n\
        drm-engine-video:\t0 ns\ndrm-engine-capacity-video:\t2\n";

    fn after(render: u64, video: u64) -> String {
        format!(
            "drm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\ndrm-engine-render:\t{render} ns\n\
             drm-engine-video:\t{video} ns\ndrm-engine-capacity-video:\t2\n"
        )
    }

    #[test]
    fn the_busiest_engine_over_its_engines_is_the_load() {
        let mut a = Times::default();
        parse(ONE, &mut a);
        // The same client again (another descriptor): counted once.
        parse(ONE, &mut a);
        let mut b = Times::default();
        // In one second: render 0.25 s, video 1.2 s over two engines (60 %).
        parse(&after(1_250_000_000, 1_200_000_000), &mut b);
        assert_eq!(busy(&a, &b, 1.0), Some(60));
    }

    #[test]
    fn a_new_client_counts_nothing_yet_and_no_client_is_no_reading() {
        let a = Times::default();
        let mut b = Times::default();
        parse(&after(9_000_000_000, 0), &mut b);
        assert_eq!(busy(&a, &b, 1.0), Some(0));
        assert_eq!(busy(&a, &Times::default(), 1.0), None);
    }

    #[test]
    fn never_past_full() {
        let mut a = Times::default();
        parse(&after(0, 0), &mut a);
        let mut b = Times::default();
        parse(&after(3_000_000_000, 0), &mut b);
        assert_eq!(busy(&a, &b, 1.0), Some(100));
    }
}
