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
    /// A folder the files used lately are in most (`frequent`).
    Frequent,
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

/// The sidebar as read: its places, and why some or all of them could not be read (a
/// bookmarks file, the drives, the read itself), said under them (`view`) and in the journal.
#[derive(Clone, Debug, Default)]
pub struct Sidebar {
    pub places: Places,
    pub why: Option<String>,
}

/// GTK's bookmarks file (GTK 3's: GTK 4's dialogs, Thunar and Files read the same one).
fn bookmarks() -> PathBuf {
    home().join(".config/gtk-3.0/bookmarks")
}

/// The places, the drives as udisks lists them: blocking (it looks at each folder and reads
/// the bookmarks), for a background thread. A bookmarks file there but unreadable is said
/// (`Sidebar::why`), never shown as nothing pinned; one not there is none pinned.
pub(super) fn read(volumes: &[crate::services::disks::Volume]) -> Sidebar {
    let mut why = Vec::new();
    let h = home();
    let mut v = vec![Place {
        name: "Home".into(),
        icon: Icon::House,
        path: Some(h.clone()),
        kind: Kind::Fixed,
    }];
    // The user's folders where user-dirs.dirs puts them, named as they are on disk (a renamed
    // or translated Downloads is still its place: the names were English ones under home,
    // and a folder put elsewhere was missing). Templates and Public left out, as GNOME does;
    // Projects too where it is set.
    for (key, icon) in [
        ("DESKTOP", Icon::Monitor),
        ("DOCUMENTS", Icon::File),
        ("DOWNLOAD", Icon::Download),
        ("PROJECTS", Icon::Code),
        ("PICTURES", Icon::Image),
        ("VIDEOS", Icon::Video),
        ("MUSIC", Icon::Music),
    ] {
        let p = crate::services::xdg::user_dir(key);
        let known = v.iter().any(|q| q.path.as_deref() == Some(p.as_path()));
        if p != h && !known && p.is_dir() {
            v.push(Place {
                name: p
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                icon,
                path: Some(p),
                kind: Kind::Fixed,
            });
        }
    }
    let mut marks: Vec<Place> = Vec::new();
    for f in [bookmarks(), h.join(".config/gtk-4.0/bookmarks")] {
        let text = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                log::error!("file picker: {}: {e}", f.display());
                why.push(format!(
                    "The pinned folders in {} can’t be read: {e}",
                    ui::home_path(&f)
                ));
                continue;
            }
        };
        for line in text.lines() {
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
    Sidebar {
        places: vec![v, marks, drives]
            .into_iter()
            .filter(|g| !g.is_empty())
            .collect(),
        why: (!why.is_empty()).then(|| why.join("\n")),
    }
}

/// The places read again (drives from udisks, then the rest off the UI thread).
pub(super) async fn load() -> Sidebar {
    load_from(crate::services::disks::list().await).await
}

/// The places with these drives (or why udisks could not list them), read off the UI thread.
/// The drives not listed and a panic in the read are said under the places (`Sidebar::why`):
/// the sidebar is never shown short or empty as if that were all there is.
pub(super) async fn load_from(
    volumes: Result<Vec<crate::services::disks::Volume>, String>,
) -> Sidebar {
    let (volumes, drives_why) = match volumes {
        Ok(v) => (v, None),
        Err(e) => {
            log::error!("file picker: the drives can't be listed: {e}");
            (Vec::new(), Some(format!("The drives can’t be listed: {e}")))
        }
    };
    let mut sb = super::super::blocking("Reading the file picker's places", move || read(&volumes))
        .await
        .unwrap_or_else(|why| Sidebar {
            places: Vec::new(),
            why: Some(why),
        });
    if let Some(d) = drives_why {
        sb.why = Some(sb.why.map_or_else(|| d.clone(), |w| format!("{w}\n{d}")));
    }
    sb
}

/// The folders the files used lately are in most (three, most first), those not places already:
/// where one goes back to (Finder's Recents and GNOME's "Frequent" folders). Read from the
/// files used lately, nothing else kept.
pub(super) fn frequent(places: &Places, recent: &[Item]) -> Vec<Place> {
    let mut count: std::collections::HashMap<&Path, usize> = std::collections::HashMap::new();
    for it in recent {
        if let Some(d) = it.path.parent() {
            *count.entry(d).or_default() += 1;
        }
    }
    let h = home();
    let mut v: Vec<(&Path, usize)> = count
        .into_iter()
        .filter(|(d, n)| {
            *n >= 2
                && *d != h
                && places
                    .iter()
                    .flatten()
                    .all(|p| p.kind == Kind::Frequent || p.path.as_deref() != Some(*d))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter()
        .take(3)
        .map(|(d, _)| Place {
            name: d
                .file_name()
                .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned()),
            icon: Icon::Folder,
            path: Some(d.to_path_buf()),
            kind: Kind::Frequent,
        })
        .collect()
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
    // No file yet: none pinned. Any other failure is said (appending blind could pin twice).
    let had = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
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
