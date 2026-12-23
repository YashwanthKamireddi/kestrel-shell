//! The paste transforms and the paste stack in the shell (`crate::paste` is their pure part):
//! `kestrel paste …`, and the clipboard panel's and the Command surface's actions, which send
//! the same command. An entry is read off the UI thread, what it becomes is put on the
//! clipboard (kestrel's own data-control source, offered only as text or as its picture), and
//! paste is pressed in the window in front, as a history entry's Enter does. All in-process:
//! nothing is spawned. The stack is the shell's (`App::paste_stack`); the island says where it
//! stands as it goes ("Pasted 2 of 5"), when the copy lands, in "Copied"'s place
//! (`App::pasting`, `alerts::copied`).

use super::*;
use crate::api::Paste;
use crate::paste::{Making, NotPasted, Transform};

impl App {
    /// `kestrel paste …`.
    pub(crate) fn paste(&mut self, p: Paste) -> Task<Message> {
        // One paste at a time: a second press while one is being made would put its copy on
        // the clipboard under the first one's Ctrl+V.
        if matches!(p, Paste::Next | Paste::As(..)) && self.paste.making.is_some() {
            self.say_paste("Still pasting the one before".into());
            return Task::none();
        }
        match p {
            // Left on the stack until its paste worked (`paste_done`).
            Paste::Next => {
                let Some((id, n, total)) = self.paste.stack.next() else {
                    self.say_paste("Nothing queued to paste".into());
                    return Task::none();
                };
                self.paste.making = Some(Making { stacked: Some(id) });
                self.paste_entry(Source::Entry(None, id), format!("Pasted {n} of {total}"))
            }
            Paste::As(how, entry) => {
                let said = how.title().replacen("Paste", "Pasted", 1);
                let from = match entry {
                    Some(id) => Source::Entry(Some(how), id),
                    // No number: the copy on the clipboard now, never the history's newest
                    // (a password manager's copy is not in it, nor one made a moment ago).
                    None => Source::Live(how),
                };
                self.paste.making = Some(Making { stacked: None });
                self.paste_entry(from, said)
            }
            // The newest entry is found in the history off the UI thread (its lock is held while
            // a copy is written).
            Paste::Queue(Some(id)) => {
                self.paste_queued(Some(id));
                Task::none()
            }
            Paste::Queue(None) => Task::perform(
                async {
                    tokio::task::spawn_blocking(|| services::clips::list().first().map(|e| e.id))
                        .await
                        .ok()
                        .flatten()
                },
                Message::PasteQueue,
            ),
            Paste::Clear => {
                self.paste.stack.clear();
                self.say_paste("Paste stack emptied".into());
                Task::none()
            }
        }
    }

    /// Entry `id` put on the paste stack, or taken off it (none: the history is empty).
    pub(crate) fn paste_queued(&mut self, id: Option<u64>) {
        let Some(id) = id else {
            self.say_paste("Nothing copied to queue".into());
            return;
        };
        let words = if self.paste.stack.toggle(id) {
            format!("Queued {} to paste", self.paste.stack.left())
        } else {
            "Taken off the paste stack".into()
        };
        self.say_paste(words);
    }

    fn say_paste(&mut self, words: String) {
        self.say(Said::Reply {
            icon: Icon::Clipboard,
            title: words,
            sub: String::new(),
        });
    }

    /// The paste being made ended: the next may be made, and a stack's entry that worked is
    /// counted. One that failed stays next and the island says why; one whose entry is gone
    /// from the history can never paste, and is taken off.
    pub(crate) fn paste_done(&mut self, r: Result<(), NotPasted>) -> Task<Message> {
        let stacked = self.paste.making.take().and_then(|m| m.stacked);
        match (r, stacked) {
            (Ok(()), Some(id)) => {
                self.paste.stack.pasted(id);
                Task::none()
            }
            (Ok(()), None) => Task::none(),
            (Err(n), stacked) => {
                self.paste.said = None;
                let mut why = n.why;
                if let Some(id) = stacked.filter(|_| n.gone) {
                    self.paste.stack.forget(id);
                    why.push_str("; taken off the paste stack");
                }
                Task::done(Message::Failed("Not pasted".into(), why))
            }
        }
    }

    /// What `from` makes, put on the clipboard and pasted into the window in front; the island
    /// says `said` when the copy lands, or why it failed (`paste_done`).
    fn paste_entry(&mut self, from: Source, said: String) -> Task<Message> {
        self.paste.said = Some((Instant::now(), said));
        let (address, class) = (
            self.hypr.window_address.clone(),
            self.hypr.window_class.clone(),
        );
        Task::perform(
            async move {
                let (mimes, data) = tokio::task::spawn_blocking(move || made(from))
                    .await
                    .map_err(|e| NotPasted::from(e.to_string()))??;
                let mimes: Vec<&str> = mimes.iter().map(String::as_str).collect();
                services::clipboard::copy(&mimes, data)
                    .await
                    .map_err(|_| "the clipboard did not take it".to_string())?;
                if !class.is_empty() {
                    crate::panels::clipboard::paste_into(&address, &class).await?;
                }
                Ok(())
            },
            Message::PasteDone,
        )
    }
}

/// What is pasted: a history entry by its number, as it is or made into what the transform
/// asks (none: as it is), or the copy on the clipboard now made into what it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Entry(Option<Transform>, u64),
    Live(Transform),
}

/// Offered as text: every text type, and its bytes.
fn text(t: String) -> (Vec<String>, Vec<u8>) {
    let types = services::clipboard::TEXT_TYPES
        .iter()
        .map(|t| (*t).to_string());
    (types.collect(), t.into_bytes())
}

/// What `from` makes: the types to offer it as and its content. Blocking (the history's lock,
/// its sealed files, the copying app's pipe, a picture written): for a background thread.
fn made(from: Source) -> Result<(Vec<String>, Vec<u8>), NotPasted> {
    let (how, id) = match from {
        Source::Entry(how, id) => (how, id),
        Source::Live(how) => return Ok(made_live(how)?),
    };
    let gone = |why: &str| NotPasted {
        why: why.into(),
        gone: true,
    };
    let e = services::clips::list()
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| gone("the entry is no longer in the clipboard history"))?;
    let data =
        services::clips::data(e.id).ok_or_else(|| gone("its saved content can't be read"))?;
    match how {
        None if e.is_image() => Ok((vec![e.mime.clone()], data)),
        None => Ok(text(String::from_utf8_lossy(&data).into_owned())),
        Some(Transform::Path) if e.is_image() => Ok(text(
            picture_file(&e.mime, e.hash, &data)?
                .to_string_lossy()
                .into_owned(),
        )),
        Some(_) if e.is_image() => Err("a picture has no text to paste that way".into()),
        // Asked of its app while it is still the clipboard: the history keeps only its text.
        Some(Transform::Markdown) => {
            if services::clipboard::html_entry() != Some(e.id) {
                return Err(
                    "only the copy on the clipboard now has its HTML (a page's copy, \
                            while its app is open)"
                        .into(),
                );
            }
            let html = services::clipboard::html_of(e.id)?;
            Ok(text(crate::paste::markdown(&html)))
        }
        Some(t) => Ok(text(crate::paste::text(
            t,
            &String::from_utf8_lossy(&data),
        )?)),
    }
}

/// What `how` makes of the copy on the clipboard now (`clipboard::now`: read from its app,
/// never the history's newest entry, which a password manager's copy never is): its HTML as
/// Markdown, its text as text or JSON, its picture as a file's path. Err says why not (a
/// password manager's copy is refused, never replaced by another).
fn made_live(how: Transform) -> Result<(Vec<String>, Vec<u8>), String> {
    use services::clipboard::{Now, Want};
    // Each reads what it makes: HTML for Markdown, the picture for a path, else the text.
    let want = match how {
        Transform::Markdown => Want::Html,
        Transform::Path => Want::Content,
        _ => Want::Text,
    };
    match (how, services::clipboard::now(want)?) {
        (Transform::Markdown, Now::Text(html)) => Ok(text(crate::paste::markdown(&html))),
        (Transform::Path, Now::Picture { mime, data }) => {
            let hash = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                data.hash(&mut h);
                h.finish()
            };
            Ok(text(
                picture_file(&mime, hash, &data)?
                    .to_string_lossy()
                    .into_owned(),
            ))
        }
        (_, Now::Picture { .. }) => Err("a picture has no text to paste that way".into()),
        (t, Now::Text(s)) => Ok(text(crate::paste::text(t, &s)?)),
    }
}

/// How many pictures pasted as paths are kept (the newest).
const PICTURES_KEPT: usize = 10;

/// A picture (`mime`, its content's digest `hash`) saved as a file in
/// `$XDG_RUNTIME_DIR/kestrel/pasted` (memory, gone at logout; the newest ten kept), named by
/// its content, for pasting as a path.
fn picture_file(mime: &str, hash: u64, data: &[u8]) -> Result<std::path::PathBuf, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| std::path::PathBuf::from(d).join("kestrel").join("pasted"))
        .ok_or("XDG_RUNTIME_DIR is not set: no folder to save the picture in")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{} can't be made: {e}", dir.display()))?;
    let ext = match mime.strip_prefix("image/").unwrap_or("png") {
        "jpeg" => "jpg",
        "svg+xml" => "svg",
        x => x,
    };
    let path = dir.join(format!("{hash:016x}.{ext}"));
    if !path.is_file() {
        services::files::write_atomic(&path, data)
            .map_err(|e| format!("{} can't be written: {e}", path.display()))?;
    }
    // The oldest go past the newest ten (by when they were last pasted).
    let _ = filetime_touch(&path);
    if let Ok(read) = std::fs::read_dir(&dir) {
        let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = read
            .flatten()
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
            .collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, old) in files.into_iter().skip(PICTURES_KEPT) {
            let _ = std::fs::remove_file(old);
        }
    }
    Ok(path)
}

/// `path`'s modification time set to now (pasted again: the newest).
fn filetime_touch(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::File::options()
        .append(true)
        .open(path)?
        .set_modified(std::time::SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Critique A4: with no entry number, every transform reads the copy on the clipboard now,
    /// never the history's newest entry (a password manager's copy is never in the history, so
    /// the one before it was pasted in its place). With no clipboard connection, as in a test,
    /// that is said: before, the history's head was pasted.
    #[test]
    fn a_transform_with_no_number_reads_the_live_copy_never_the_history() {
        for how in Transform::ALL {
            assert_eq!(
                made(Source::Live(how)).map_err(|n| n.why),
                Err("the clipboard connection is not up".to_string()),
                "{how:?}"
            );
        }
    }
}
