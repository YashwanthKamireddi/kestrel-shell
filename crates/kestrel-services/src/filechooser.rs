//! kestrel's file picker, as the desktop portal's FileChooser backend: when an app asks to
//! open or save a file (a browser's Upload, Save as), xdg-desktop-portal forwards the request
//! to kestrel's portal backend (crate::portal, which serves this interface) and the shell
//! shows its own picker.
//! The call waits until the picker answers: chosen files, or cancelled. Everything the portal
//! asks of a backend is kept (org.freedesktop.impl.portal.FileChooser, version 4): the
//! filters and the one chosen (sent back, so a browser saves in the format picked), the app's
//! own choices (sent back), the file being saved over (`current_file`), several files saved
//! into one folder (`SaveFiles`), and the request's own object, whose `Close` (the app gave up
//! or quit) takes the picker away.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use tokio::sync::{mpsc, oneshot};
use zbus::interface;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

/// A file type an app offers to filter by: its name and glob patterns ("*.png").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub name: String,
    pub globs: Vec<String>,
    /// MIME types ("image/png", "image/*"), matched by a file's type (crate::open::is_a).
    pub mimes: Vec<String>,
}

impl Filter {
    /// As the portal writes it: `(name, [(0, glob) | (1, mime)])`.
    fn wire(&self) -> (String, Vec<(u32, String)>) {
        let rules = self
            .globs
            .iter()
            .map(|g| (0, g.clone()))
            .chain(self.mimes.iter().map(|m| (1, m.clone())))
            .collect();
        (self.name.clone(), rules)
    }
}

/// One of the app's own questions beside the files (GTK's `gtk_file_chooser_add_choice`): a
/// check box when it has no options, else one option of a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// (id, label) of each option; empty: a check box ("true" / "false").
    pub options: Vec<(String, String)>,
    /// The option chosen at first.
    pub initial: String,
}

/// What an app asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    /// Saving (a name to type) rather than opening.
    pub save: bool,
    pub title: String,
    pub multiple: bool,
    /// Choose a folder, not a file.
    pub directory: bool,
    pub filters: Vec<Filter>,
    /// The filter the app wants chosen first (`current_filter`), as an index into `filters`.
    pub current: Option<usize>,
    /// Saving: the suggested name.
    pub name: String,
    /// Where to start.
    pub folder: Option<PathBuf>,
    /// The confirm button's label ("Upload", "Save").
    pub accept: String,
    /// The app's own questions (`Choice`).
    pub choices: Vec<Choice>,
    /// Saving several files (`SaveFiles`): their names, saved into the folder chosen.
    pub files: Vec<String>,
    /// The app asking (the portal's app id, "" when it has none): each remembers its own last
    /// folder.
    pub app: String,
}

/// What was chosen: the files, the filter in use (an index into the request's filters; `None`
/// past them, "All files"), and the answer to each of the app's choices (id, option).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub paths: Vec<PathBuf>,
    pub filter: Option<usize>,
    pub choices: Vec<(String, String)>,
}

impl Chosen {
    /// Just these files.
    pub fn paths(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            ..Self::default()
        }
    }
}

pub enum Answer {
    Cancel,
    Chosen(Chosen),
}

/// What the portal side tells the shell.
#[derive(Clone, Debug)]
pub enum Event {
    /// Show the picker for this.
    Ask(Box<Request>),
    /// The app took request `id` back (`Request.Close`: it gave up, or quit): the picker goes
    /// without an answer.
    Gone(u64),
}

/// The id of a request kestrel makes for itself (choosing the wallpaper folder): answered
/// inside the shell, never sent to an app. Apps' requests count from 1.
pub const OWN: u64 = 0;

static NEXT: AtomicU64 = AtomicU64::new(1);
static WAITING: LazyLock<Mutex<HashMap<u64, oneshot::Sender<Answer>>>> =
    LazyLock::new(Default::default);

/// A request from the shell itself (a picture for the account): the same dialog apps get,
/// answered here instead of over the portal.
pub fn local(
    title: &str,
    filter: Option<Filter>,
    folder: Option<PathBuf>,
) -> (Request, oneshot::Receiver<Answer>) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    if let Ok(mut w) = WAITING.lock() {
        w.insert(id, tx);
    }
    (
        Request {
            id,
            save: false,
            title: title.to_string(),
            multiple: false,
            directory: false,
            filters: filter.into_iter().collect(),
            current: None,
            name: String::new(),
            folder,
            accept: String::new(),
            choices: Vec::new(),
            files: Vec::new(),
            // kestrel's own questions remember their folder together.
            app: "kestrel".into(),
        },
        rx,
    )
}

/// Answers request `id` (the app waiting on it gets the files, or a cancel).
pub fn answer(id: u64, a: Answer) {
    if let Some(tx) = WAITING.lock().ok().and_then(|mut w| w.remove(&id)) {
        let _ = tx.send(a);
    }
}

/// The FileChooser interface; its requests go to `tx` (served by crate::portal).
pub(crate) struct Chooser {
    tx: mpsc::UnboundedSender<Event>,
}

impl Chooser {
    pub(crate) fn new(tx: mpsc::UnboundedSender<Event>) -> Self {
        Self { tx }
    }
}

fn get<T: TryFrom<OwnedValue>>(o: &HashMap<String, OwnedValue>, k: &str) -> Option<T> {
    o.get(k).and_then(|v| T::try_from(v.clone()).ok())
}

/// A path as a file:// URI.
pub fn uri(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                s.push(b as char);
            }
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

/// A byte path as apps send it (`ay`, NUL-terminated).
fn byte_path(b: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let b: Vec<u8> = b.into_iter().take_while(|&c| c != 0).collect();
    PathBuf::from(std::ffi::OsString::from_vec(b))
}

/// A GTK label as shown: its mnemonic mark (`_` before the access key) taken out, a doubled
/// `__` kept as one `_` ("_Upload" is "Upload"; "Save__as" is "Save_as"). Taking every `_` out
/// lost real ones.
pub fn without_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut c = label.chars().peekable();
    while let Some(ch) = c.next() {
        if ch == '_' {
            if c.peek() == Some(&'_') {
                c.next();
                out.push('_');
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// Where each of `names` goes in `dir`, as GTK's backend does for `SaveFiles`: a name already
/// there (or given twice) gets " (2)", " (3)"… before its extension, so nothing is overwritten.
/// Only a name's last part is taken: an app's "../x" or "/etc/x" went outside the folder chosen;
/// a name with nothing left ("..", "") is saved as "Untitled".
pub fn unique_in(dir: &std::path::Path, names: &[String]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::with_capacity(names.len());
    for n in names {
        let n = &std::path::Path::new(n).file_name().map_or_else(
            || "Untitled".to_string(),
            |f| f.to_string_lossy().into_owned(),
        );
        let base = std::path::Path::new(n);
        let stem = base
            .file_stem()
            .map_or_else(|| n.clone(), |s| s.to_string_lossy().into_owned());
        let ext = base
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let mut p = dir.join(n);
        let mut k = 2;
        while p.exists() || out.contains(&p) {
            p = dir.join(format!("{stem} ({k}){ext}"));
            k += 1;
        }
        out.push(p);
    }
    out
}

/// The request's own object (`org.freedesktop.impl.portal.Request`), at the handle the portal
/// gave: its `Close` cancels the request and takes the picker away.
struct Handle {
    id: u64,
    tx: mpsc::UnboundedSender<Event>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Handle {
    fn close(&self) {
        answer(self.id, Answer::Cancel);
        let _ = self.tx.send(Event::Gone(self.id));
    }
}

/// How a request asks: open, save one, or save several into a folder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Open,
    Save,
    SaveMany,
}

impl Chooser {
    async fn ask(
        &self,
        server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        how: Ask,
        app: String,
        title: String,
        o: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let filter = |(name, rules): (String, Vec<(u32, String)>)| Filter {
            name,
            globs: rules
                .iter()
                .filter(|(k, _)| *k == 0)
                .map(|(_, g)| g.clone())
                .collect(),
            mimes: rules
                .iter()
                .filter(|(k, _)| *k == 1)
                .map(|(_, m)| m.clone())
                .collect(),
        };
        let mut filters: Vec<Filter> = if how == Ask::SaveMany {
            Vec::new()
        } else {
            get::<Vec<(String, Vec<(u32, String)>)>>(&o, "filters")
                .unwrap_or_default()
                .into_iter()
                .map(filter)
                .collect()
        };
        // The one the app wants chosen first: one of its filters, or (the spec allows it) one
        // of its own, added to the list.
        let current = get::<(String, Vec<(u32, String)>)>(&o, "current_filter")
            .filter(|_| how != Ask::SaveMany)
            .map(filter)
            .map(|c| match filters.iter().position(|f| *f == c) {
                Some(i) => i,
                None => {
                    filters.push(c);
                    filters.len() - 1
                }
            });
        let choices: Vec<Choice> =
            get::<Vec<(String, String, Vec<(String, String)>, String)>>(&o, "choices")
                .unwrap_or_default()
                .into_iter()
                .map(|(id, label, options, initial)| Choice {
                    id,
                    label,
                    options,
                    initial,
                })
                .collect();
        // A folder asked for that can't be used is said (it opened home without a word).
        let asked = get::<Vec<u8>>(&o, "current_folder").map(byte_path);
        if asked.is_none()
            && let Some(v) = o.get("current_folder")
        {
            log::warn!("file picker: {app}'s current_folder is not bytes: {v:?}");
        }
        let mut folder = asked.filter(|p| {
            let there = p.is_dir();
            if !there {
                log::warn!("file picker: {app} asked for {}: not a folder", p.display());
            }
            there
        });
        let mut name: String = get(&o, "current_name").unwrap_or_default();
        // Saving a file that is already somewhere: there, under its name.
        if how == Ask::Save
            && let Some(f) = get::<Vec<u8>>(&o, "current_file").map(byte_path)
        {
            if let Some(d) = f.parent().filter(|d| d.is_dir()) {
                folder = Some(d.to_path_buf());
            }
            if let Some(n) = f.file_name() {
                name = n.to_string_lossy().into_owned();
            }
        }
        let files: Vec<String> = if how == Ask::SaveMany {
            get::<Vec<Vec<u8>>>(&o, "files")
                .unwrap_or_default()
                .into_iter()
                .map(|b| byte_path(b).to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        let req = Request {
            id,
            save: how == Ask::Save,
            title,
            multiple: how == Ask::Open && get(&o, "multiple").unwrap_or(false),
            directory: how == Ask::SaveMany || get(&o, "directory").unwrap_or(false),
            filters: filters.clone(),
            current,
            name,
            folder,
            accept: get::<String>(&o, "accept_label")
                .map(|l| without_mnemonic(&l))
                .unwrap_or_default(),
            choices,
            files: files.clone(),
            app,
        };
        let (tx, rx) = oneshot::channel();
        if let Ok(mut w) = WAITING.lock() {
            w.insert(id, tx);
        }
        // The request's own object, for its Close; gone again with the answer.
        let served = server
            .at(
                &handle,
                Handle {
                    id,
                    tx: self.tx.clone(),
                },
            )
            .await
            .unwrap_or(false);
        if self.tx.send(Event::Ask(Box::new(req))).is_err() {
            answer(id, Answer::Cancel);
        }
        let got = rx.await;
        if served {
            let _ = server.remove::<Handle, _>(&handle).await;
        }
        match got {
            Ok(Answer::Chosen(c)) if !c.paths.is_empty() => {
                let paths = match (how, c.paths.first()) {
                    (Ask::SaveMany, Some(dir)) => unique_in(dir, &files),
                    _ => c.paths,
                };
                let uris: Vec<String> = paths.iter().map(|p| uri(p)).collect();
                let mut out = HashMap::new();
                if let Ok(v) = OwnedValue::try_from(Value::from(uris)) {
                    out.insert("uris".to_string(), v);
                }
                if let Some(f) = c.filter.and_then(|i| filters.get(i))
                    && let Ok(v) = OwnedValue::try_from(Value::from(f.wire()))
                {
                    out.insert("current_filter".to_string(), v);
                }
                if !c.choices.is_empty()
                    && let Ok(v) = OwnedValue::try_from(Value::from(c.choices))
                {
                    out.insert("choices".to_string(), v);
                }
                (0, out)
            }
            _ => (1, HashMap::new()),
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }

    async fn open_file(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.ask(server, handle, Ask::Open, app_id, title, options)
            .await
    }

    async fn save_file(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.ask(server, handle, Ask::Save, app_id, title, options)
            .await
    }

    async fn save_files(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.ask(server, handle, Ask::SaveMany, app_id, title, options)
            .await
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn saved_files_never_overwrite() {
        let d = std::env::temp_dir().join(format!("kestrel-unique-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "").unwrap();
        // Never outside the folder.
        let out = super::unique_in(&d, &["../x".into(), "/etc/y".into(), "..".into()]);
        assert!(
            out.iter().all(|p| p.parent() == Some(d.as_path())),
            "{out:?}"
        );
        let got = super::unique_in(&d, &["a.txt".into(), "b".into(), "b".into()]);
        assert_eq!(got, [d.join("a (2).txt"), d.join("b"), d.join("b (2)")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mnemonic_marks_go_real_underscores_stay() {
        assert_eq!(super::without_mnemonic("_Upload"), "Upload");
        assert_eq!(super::without_mnemonic("Save__as_copy"), "Save_ascopy");
        assert_eq!(super::without_mnemonic("my__file"), "my_file");
    }

    #[test]
    fn paths_become_uris() {
        assert_eq!(
            super::uri(std::path::Path::new("/home/a/My File#1.png")),
            "file:///home/a/My%20File%231.png"
        );
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;
    use zbus::zvariant::{OwnedValue, Value};

    /// `current_folder` as apps send it: a byte array ending in a NUL.
    #[test]
    fn reads_current_folder_bytes() {
        let bytes = b"/tmp\0".to_vec();
        let v = OwnedValue::try_from(Value::from(bytes)).unwrap();
        let mut o = HashMap::new();
        o.insert("current_folder".to_string(), v);
        let got = get::<Vec<u8>>(&o, "current_folder");
        assert_eq!(got.as_deref(), Some(&b"/tmp\0"[..]));
    }
}
