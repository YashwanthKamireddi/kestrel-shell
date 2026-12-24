//! The machine's parts besides its CPU and memory, as the System page shows them, each read
//! from the kernel's own files when a reading is taken (nothing spawned, nothing kept): the
//! drives' and the network links' byte counts (`/proc/diskstats`, `/proc/net/dev`), the
//! filesystems on the machine's own drives (`/proc/self/mounts`, statvfs), the temperatures
//! its drivers report (`/sys/class/hwmon`) and how long it has been up (`/proc/uptime`).
//! GNOME System Monitor's Resources and File Systems tabs read the same files (libgtop's
//! sysdeps/linux: fsusage.c, netload.c), as noctalia's system monitor does (its docs: "only
//! physical interfaces, so tunnels and bridges are not double counted").

use std::path::Path;

/// Bytes so far: read from and written to the drives, received and sent over the real links.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    read: u64,
    written: u64,
    rx: u64,
    tx: u64,
}

impl Counters {
    pub fn now() -> Counters {
        let (read, written) = disk_bytes();
        let (rx, tx) = std::fs::read_to_string("/proc/net/dev")
            .map(|t| crate::netspeed::totals(&t))
            .unwrap_or_default();
        Counters {
            read,
            written,
            rx,
            tx,
        }
    }

    /// Bytes a second from `self` to `later`, `secs` apart: ((read, written), (received, sent)).
    pub fn rates(&self, later: &Counters, secs: f32) -> ((u64, u64), (u64, u64)) {
        let per = |a: u64, b: u64| (b.saturating_sub(a) as f32 / secs.max(0.001)) as u64;
        (
            (per(self.read, later.read), per(self.written, later.written)),
            (per(self.rx, later.rx), per(self.tx, later.tx)),
        )
    }
}

/// Bytes read and written so far by the whole drives (`/proc/diskstats`, sectors of 512 bytes
/// whatever the drive's own: Documentation/admin-guide/iostats.rst), not their partitions
/// (counted again in their drive) nor loop, RAM or zram devices (their bytes are a file's or
/// memory's).
fn disk_bytes() -> (u64, u64) {
    let Ok(text) = std::fs::read_to_string("/proc/diskstats") else {
        return (0, 0);
    };
    let mut read = 0;
    let mut written = 0;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let Some(name) = f.get(2) else { continue };
        let virtual_dev = ["loop", "ram", "zram", "dm-", "md"]
            .iter()
            .any(|p| name.starts_with(p));
        // A whole drive has its own folder under /sys/block; a partition is inside its drive's.
        if virtual_dev || !Path::new("/sys/block").join(name).exists() {
            continue;
        }
        let n = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        read += n(5) * 512;
        written += n(9) * 512;
    }
    (read, written)
}

/// A filesystem on one of the machine's own drives.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    /// Where it is mounted ("/", "/home").
    pub mount: String,
    /// Bytes used (of what the user can have: as `df` counts) and its size.
    pub used: u64,
    pub total: u64,
}

/// The filesystems on block devices, each device once (a btrfs subvolume mounted twice is one
/// drive), without the boot partition (a few hundred megabytes of the firmware's, never the user's
/// files) or a drive plugged in (the Files sidebar's, with Eject).
pub fn disks() -> Vec<Disk> {
    let Ok(text) = std::fs::read_to_string("/proc/self/mounts") else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(dev), Some(mount)) = (f.first(), f.get(1)) else {
            continue;
        };
        let mount = mount.replace("\\040", " ");
        if !dev.starts_with("/dev/")
            || seen.contains(dev)
            || ["/boot", "/efi", "/run/media", "/media", "/mnt"]
                .iter()
                .any(|p| mount.starts_with(p))
        {
            continue;
        }
        seen.push(*dev);
        let Some((free, total)) = statvfs(&mount) else {
            continue;
        };
        if total == 0 {
            continue;
        }
        out.push(Disk {
            used: total.saturating_sub(free),
            total,
            mount,
        });
    }
    out
}

/// (bytes free to the user, size) of the filesystem at `mount`.
fn statvfs(mount: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(mount).ok()?;
    // Safety: a zeroed plain C struct the call fills.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // Safety: a valid C string and the struct above.
    (unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0).then(|| {
        let unit = st.f_frsize;
        (st.f_bavail * unit, st.f_blocks * unit)
    })
}

/// A temperature worth naming: what it is of, in words, and degrees C.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sensor {
    pub name: &'static str,
    pub celsius: u8,
}

/// The temperatures worth naming, one each: the CPU's package (coretemp, k10temp, zenpower), a
/// graphics card's edge (amdgpu, nouveau, radeon), the drive's (nvme's composite), the Wi-Fi
/// card's (iwlwifi, ath, mt76) and the battery's, in that order. The laptop's own vendor
/// sensors (dell_smm, thinkpad) repeat these under no names: left out, as Vitals' and
/// macOS's monitors name parts, not sensor chips.
pub fn sensors() -> Vec<Sensor> {
    let Ok(rd) = std::fs::read_dir("/sys/class/hwmon") else {
        return Vec::new();
    };
    let mut found: Vec<(usize, Sensor)> = Vec::new();
    for e in rd.flatten() {
        let dir = e.path();
        let chip = std::fs::read_to_string(dir.join("name")).unwrap_or_default();
        let chip = chip.trim();
        let (rank, name, label) = match chip {
            "coretemp" => (0, "CPU", Some("Package")),
            "k10temp" | "zenpower" => (0, "CPU", Some("Tctl")),
            "amdgpu" | "nouveau" | "radeon" => (1, "Graphics", None),
            "nvme" => (2, "Drive", Some("Composite")),
            c if c.starts_with("iwlwifi") || c.starts_with("ath") || c.starts_with("mt7") => {
                (3, "Wi-Fi", None)
            }
            c if c.starts_with("BAT") => (4, "Battery", None),
            _ => continue,
        };
        if found.iter().any(|(r, _)| *r == rank) {
            continue;
        }
        let Some(c) = temp_of(&dir, label) else {
            continue;
        };
        found.push((rank, Sensor { name, celsius: c }));
    }
    found.sort_by_key(|(r, _)| *r);
    found.into_iter().map(|(_, s)| s).collect()
}

/// A hwmon chip's temperature: its input labelled `label` (by its start), else its first.
fn temp_of(dir: &Path, label: Option<&str>) -> Option<u8> {
    let input = (1..16)
        .find(|i| {
            let named =
                std::fs::read_to_string(dir.join(format!("temp{i}_label"))).unwrap_or_default();
            match label {
                Some(l) => named.starts_with(l),
                None => dir.join(format!("temp{i}_input")).exists(),
            }
        })
        .or_else(|| label.and(dir.join("temp1_input").exists().then_some(1)))?;
    let milli: i64 = std::fs::read_to_string(dir.join(format!("temp{input}_input")))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    // A sensor that reads nothing (0) or nonsense says nothing.
    (1000..=125_000)
        .contains(&milli)
        .then_some((milli / 1000) as u8)
}

/// Seconds since the machine started (`/proc/uptime`'s first figure).
pub fn uptime() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(0, |s| s as u64)
}
