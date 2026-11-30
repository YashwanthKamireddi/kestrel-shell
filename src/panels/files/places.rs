//! The sidebar's places: home and its usual folders, the folders pinned there (GTK's bookmarks,
//! shared with GTK's dialogs, Thunar and Files), and the drives (udisks: a USB stick shows
//! whether or not it is mounted; a click mounts it, its eject button lets it go), as GTK's
//! chooser and Finder's sidebar show them.

use super::*;

/// What a place is, for what a click and its menu do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Home, Documents, Downloads…, the whole computer.
    Fixed,
    /// A folder pinned to the sidebar (a line of GTK's bookmarks).
    Pinned,
    /// A drive: its udisks block device and drive (for mounting and ejecting).
    Drive {
        device: String,
        drive: String,
        removable: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    pub icon: Icon,
    /// Where it opens; `None`: a drive not mounted yet (a click mounts it).
    pub path: Option<PathBuf>,
    pub kind: Kind,
}

/// The places in groups (folders, pinned, drives).
pub type Places = Vec<Vec<Place>>;

/// GTK's bookmarks file (GTK 3's: GTK 4's dialogs, Thunar and Files read the same one).
fn bookmarks() -> PathBuf {
    home().join(".config/gtk-3.0/bookmarks")
}

/// The places, the drives as udisks lists them: blocking (it looks at each folder and reads
/// the bookmarks), for a background thread.
pub(super) fn read(volumes: &[crate::services::disks::Volume]) -> Places {
    let h = home();
    let mut v = vec![Place {
        name: "Home".into(),
        icon: Icon::House,
        path: Some(h.clone()),
        kind: Kind::Fixed,
    }];
    for (name, icon, sub) in [
        ("Desktop", Icon::Monitor, "Desktop"),
        ("Documents", Icon::File, "Documents"),
        ("Downloads", Icon::Download, "Downloads"),
        ("Pictures", Icon::Image, "Pictures"),
        ("Videos", Icon::Video, "Videos"),
        ("Music", Icon::Music, "Music"),
    ] {
        let p = h.join(sub);
        if p.is_dir() {
            v.push(Place {
                name: name.into(),
                icon,
                path: Some(p),
                kind: Kind::Fixed,
            });
        }
    }
    let mut marks: Vec<Place> = Vec::new();
    for f in [bookmarks(), h.join(".config/gtk-4.0/bookmarks")] {
        for line in std::fs::read_to_string(f).unwrap_or_default().lines() {
            let mut it = line.splitn(2, ' ');
            let Some(path) = it.next().and_then(|u| u.strip_prefix("file://")) else {
                continue;
            };
            let p = PathBuf::from(decode(path));
            let known = v
                .iter()
                .chain(&marks)
                .any(|q| q.path.as_deref() == Some(p.as_path()));
            if p.is_dir() && !known {
                let name = it
                    .next()
                    .map(str::to_string)
                    .or_else(|| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                marks.push(Place {
                    name,
                    icon: Icon::Pin,
                    path: Some(p),
                    kind: Kind::Pinned,
                });
            }
        }
    }
    // Drives: those you plug in (mounted or not), and others mounted where drives are
    // (/run/media, /media, /mnt: a Windows partition opened there); the system's own
    // (/, /boot, /home) are the computer.
    let mut drives: Vec<Place> = volumes
        .iter()
        .filter(|d| {
            d.removable
                || d.mount.as_deref().is_some_and(|m| {
                    ["/run/media/", "/media/", "/mnt/"]
                        .iter()
                        .any(|r| m.starts_with(r))
                })
        })
        .map(|d| Place {
            name: d.name.clone(),
            icon: Icon::HardDrive,
            path: d.mount.as_ref().map(PathBuf::from),
            kind: Kind::Drive {
                device: d.path.clone(),
                drive: d.drive.clone(),
                removable: d.removable,
            },
        })
        .collect();
    drives.sort_by(|a, b| natural(&a.name, &b.name));
    drives.push(Place {
        name: "Computer".into(),
        icon: Icon::Laptop,
        path: Some(PathBuf::from("/")),
        kind: Kind::Fixed,
    });
    vec![v, marks, drives]
        .into_iter()
        .filter(|g| !g.is_empty())
        .collect()
}

/// The places read again (drives from udisks, then the rest off the UI thread).
pub(super) async fn load() -> Places {
    let volumes = crate::services::disks::list().await;
    tokio::task::spawn_blocking(move || read(&volumes))
        .await
        .unwrap_or_default()
}

/// The place showing `dir`, if one does.
pub(super) fn of<'a>(places: &'a Places, dir: &Path) -> Option<&'a Place> {
    places
        .iter()
        .flatten()
        .find(|p| p.path.as_deref() == Some(dir))
}

/// `dir` added at the end of GTK's bookmarks, as a `file://` URI line.
pub(super) fn pin(dir: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let file = bookmarks();
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let had = std::fs::read_to_string(&file).unwrap_or_default();
    let line = filechooser::uri(dir);
    if had
        .lines()
        .any(|l| l.split(' ').next() == Some(line.as_str()))
    {
        return Ok(());
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)?;
    if !had.is_empty() && !had.ends_with('\n') {
        f.write_all(b"\n")?;
    }
    f.write_all(format!("{line}\n").as_bytes())
}

/// `dir`'s lines taken out of GTK's bookmarks (the others kept as they are), written whole
/// through a temporary file so a reader never sees half of it.
pub(super) fn unpin(dir: &Path) -> std::io::Result<()> {
    let file = bookmarks();
    let had = std::fs::read_to_string(&file)?;
    let kept: String = had
        .lines()
        .filter(|l| {
            l.split(' ')
                .next()
                .and_then(|u| u.strip_prefix("file://"))
                .is_none_or(|u| PathBuf::from(decode(u)) != dir)
        })
        .map(|l| format!("{l}\n"))
        .collect();
    let tmp = file.with_extension("kestrel-new");
    std::fs::write(&tmp, kept)?;
    std::fs::rename(&tmp, &file)
}
