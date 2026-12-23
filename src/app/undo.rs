//! One Undo for the whole shell (WORLD-UX §1 #7, §3 rules 4 and 6): what can be put back is
//! done at once, never asked first, and kept here to be undone: Ctrl+Z on any kestrel surface
//! (`panels::update`), or a click on the island's reply that says what was done. Questions stay
//! only where nothing can be put back (a session ended, a process or container stopped, a
//! network or device forgotten, a window closed): Raskin's "never use a warning when you mean
//! undo" (A List Apart, 2007), Gmail's Undo Send, Superhuman's Z.
//!
//! One stack, in one place: each entry says what to put back as data, never a closure, so it
//! can be read (the Desk's Restore row shows the last dismissal), let go (a deleted clip's
//! content is deleted only once its entry falls off the stack) and reversed by this file alone.
//! Before, each surface kept its own (the Desk's dismissals, the file picker's Trash batches)
//! and Ctrl+Z reached only the Desk's, and only in the Desk.

use super::*;
pub use crate::panels::action::Undo;
use crate::services::notifications::Notification;

/// How many things done can be undone, newest first (the Desk's dismissals kept 5, the file
/// picker's Trash batches 10: one stack now holds both).
const KEPT: usize = 10;

/// What can be undone, newest last.
#[derive(Default)]
pub struct Stack {
    done: Vec<Undo>,
}

impl Stack {
    /// The last dismissal that can be undone (the Desk's Restore row names it).
    pub fn dismissal(&self) -> Option<&[Notification]> {
        self.done.iter().rev().find_map(|u| match u {
            Undo::Notifications(n) => Some(n.as_slice()),
            _ => None,
        })
    }

    /// The last dismissal, taken off the stack to be put back.
    fn take_dismissal(&mut self) -> Option<Vec<Notification>> {
        let i = self
            .done
            .iter()
            .rposition(|u| matches!(u, Undo::Notifications(_)))?;
        match self.done.remove(i) {
            Undo::Notifications(n) => Some(n),
            _ => None,
        }
    }
}

impl App {
    /// `u` was just done: kept to be undone, and the island says what was done with Undo on
    /// it (a click undoes) unless its surface shows its own. What falls off the stack is let
    /// go (a deleted clip's content deleted then).
    pub(crate) fn undoable(&mut self, u: Undo) -> Task<Message> {
        if let Some(said) = u.said() {
            self.say(Said::Undo(said));
        }
        self.keep_undo(u)
    }

    /// `u` back on the stack, said nowhere (what was left of an undo that stopped part way).
    fn keep_undo(&mut self, u: Undo) -> Task<Message> {
        self.undo.done.push(u);
        let over = self.undo.done.len().saturating_sub(KEPT);
        let gone: Vec<Undo> = self.undo.done.drain(..over).collect();
        Task::batch(gone.into_iter().map(let_go))
    }

    /// Ctrl+Z, or the island's Undo: the last thing done put back. With nothing to undo, the
    /// island says so.
    pub(crate) fn undo(&mut self) -> Task<Message> {
        match self.undo.done.pop() {
            Some(u) => self.reverse(u),
            None => {
                self.say(Said::Reply {
                    icon: crate::ui::Icon::Undo,
                    title: "Nothing to undo".into(),
                    sub: String::new(),
                });
                Task::none()
            }
        }
    }

    /// The Desk's Restore: the last dismissal put back, whatever was done since.
    pub(crate) fn undo_dismissal(&mut self) -> Task<Message> {
        match self.undo.take_dismissal() {
            Some(n) => self.reverse(Undo::Notifications(n)),
            None => {
                self.say(Said::Reply {
                    icon: crate::ui::Icon::Bell,
                    title: "Nothing to restore".into(),
                    sub: String::new(),
                });
                Task::none()
            }
        }
    }

    /// An undo that stopped part way (`Message::Undone`): why, said; what is left of it kept
    /// to be tried again.
    pub(crate) fn undone(&mut self, r: Option<(String, Undo)>) -> Task<Message> {
        let Some((why, left)) = r else {
            return Task::none();
        };
        let kept = self.keep_undo(left);
        Task::batch([kept, Task::done(Message::Failed("Not undone".into(), why))])
    }

    /// `u` put back.
    fn reverse(&mut self, u: Undo) -> Task<Message> {
        match u {
            // Back in the list where their time puts them, with kestrel's own buttons only:
            // their apps were told they went, so an app's own buttons would reach nothing (a
            // press brings the app forward, as a notification restored after a restart does).
            Undo::Notifications(back) => {
                for mut n in back {
                    n.actions.retain(|(k, _)| k.starts_with("kestrel-"));
                    self.notes.list.retain(|x| x.id != n.id);
                    self.notes.list.push(n);
                }
                self.notes.list.sort_by_key(|n| n.time);
                self.notes_changed();
                Task::none()
            }
            // On the disk writer, after the delete it undoes; the list read again with them.
            Undo::Clips { batch, .. } => Task::perform(
                async move {
                    let back =
                        crate::disk::run(move || crate::services::clips::put_back(batch)).await;
                    (back, crate::panels::clipboard::clip_list().await)
                },
                move |(back, list)| match back {
                    Some(0) | None => Message::Failed(
                        "Not undone".into(),
                        "the clipboard history no longer holds them".into(),
                    ),
                    Some(_) => Message::Panel(crate::panels::Message::Command(
                        crate::panels::command::Message::Clips(list),
                    )),
                },
            ),
            // Each file where it was; one that can't be stops it, and what is left of the
            // batch stays to be undone again.
            Undo::Trash(batch) => Task::perform(
                crate::panels::blocking("Putting files back", move || {
                    for (i, t) in batch.iter().enumerate() {
                        if let Err(e) = crate::services::trash::restore(t) {
                            let name = t
                                .from
                                .file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            return Some((
                                format!("\u{201c}{name}\u{201d} can\u{2019}t be put back: {e}"),
                                Undo::Trash(batch[i..].to_vec()),
                            ));
                        }
                    }
                    None
                }),
                |r| match r {
                    Ok(left) => Message::Undone(left),
                    Err(why) => Message::Failed("Not undone".into(), why),
                },
            ),
            Undo::Config { back, .. } => self.change(Change::Settings(back)),
            // Written back whole (GTK reads it again as it changes).
            Undo::RecentFiles(bytes) => Task::perform(
                crate::disk::change(move || {
                    crate::services::files::write_atomic(&crate::services::recent::file(), &bytes)
                        .map_err(|e| format!("the recent files' list can't be written: {e}"))
                }),
                |r| match r {
                    Ok(()) => Message::Undone(None),
                    Err(why) => Message::Failed("Not undone".into(), why),
                },
            ),
        }
    }
}

/// `u` can no longer be undone: what it kept is let go (a deleted clip's content deleted, in
/// order with the history's other writes).
fn let_go(u: Undo) -> Task<Message> {
    match u {
        Undo::Clips { batch, .. } => Task::future(crate::disk::run(move || {
            crate::services::clips::let_go(batch);
        }))
        .discard(),
        Undo::Notifications(_) | Undo::Trash(_) | Undo::Config { .. } | Undo::RecentFiles(_) => {
            Task::none()
        }
    }
}
