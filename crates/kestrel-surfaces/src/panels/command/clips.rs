//! The Clipboard scope (Super+V, `:` typed first): the whole history, pinned entries first in
//! the order pinned, then newest first, as Windows' Win+V and Raycast's Clipboard History list
//! it; everything the clipboard panel did, on the surface's own keys:
//! - Enter pastes the entry into the app in front, Shift+Enter only copies it;
//! - Ctrl+K: paste it transformed (`paste::Transform`), the paste stack (Ctrl+S), what its text
//!   is (`plumb`: a place opened in the editor, a link, a colour in another form…), the window
//!   it was copied in, typed into an agent's pane, pin it (Ctrl+P), delete it (Ctrl+D; Delete
//!   and Ctrl+X stay the field's), delete all but the pinned (both at once, undone by Ctrl+Z or
//!   the island's Undo: `app::undo`);
//! - each row says the app it was copied in (`source`).
//! - the detail shows its whole text (read off the UI thread, up to 16 KiB) or its picture.
//!
//! The list is the shell's (`App::copied` keeps it current), so it is whole at once.

use super::*;

/// The most whole texts kept read (the clipboard panel's bound).
const TEXTS: usize = 200;

/// The pastes offered (DESIGN-v2 §11, B7): plain text, Markdown while the copy has its HTML,
/// pretty JSON when it parses, a picture as a file path.
const KEPT: [crate::paste::Transform; 4] = [
    crate::paste::Transform::Plain,
    crate::paste::Transform::Markdown,
    crate::paste::Transform::Json,
    crate::paste::Transform::Path,
];

/// A paste's name on its chip under "Paste as".
pub(super) fn short(t: crate::paste::Transform) -> &'static str {
    use crate::paste::Transform;
    match t {
        Transform::Plain => "Plain text",
        Transform::Markdown => "Markdown",
        Transform::Json => "Pretty JSON",
        Transform::Path => "File path",
    }
}

/// The Clipboard scope's rows for `filter`: every entry it finds, pinned first in the order
/// pinned, then newest first; or why the history can't be read.
pub(super) fn found<'a>(st: &'a State, filter: &str) -> Vec<Entry<'a>> {
    if let Some(why) = &st.clips_why {
        return vec![Entry::Failed(why)];
    }
    let filter = filter.trim().to_lowercase();
    let mut v: Vec<&Clip> = st
        .clips
        .iter()
        .flatten()
        .filter(|c| filter.is_empty() || c.found_by(&filter))
        .collect();
    // Stable: the unpinned keep the history's order (newest first).
    v.sort_by_key(|c| c.pin.unwrap_or(usize::MAX));
    v.into_iter().map(Entry::Clip).collect()
}

/// The app an entry was copied in, by name ("kitty", "Firefox").
pub(super) fn source(c: &Clip) -> Option<String> {
    c.entry
        .source
        .as_ref()
        .map(|s| apps::name_for_class(&s.class))
        .filter(|n| !n.is_empty())
}

/// An entry's actions after paste (Enter's): copy (Shift+Enter), its pastes, the stack, what
/// its text is (`plumb`: the first thing's actions, the others' defaults), the window it was
/// copied in, typed into an agent's pane, pin, delete, and delete all but the pinned while
/// there is one to delete.
pub(super) fn actions<'a>(c: &'a Clip, st: &State, live: &'a Live) -> Vec<Entry<'a>> {
    let html = live.html_entry == Some(c.entry.id);
    let mut v = vec![Entry::Clip(c), Entry::ClipDo(c, ClipDo::Copy)];
    v.extend(
        crate::paste::Transform::offered(c.is_image(), &c.preview, html)
            .into_iter()
            .filter(|t| KEPT.contains(t))
            .map(|t| Entry::ClipDo(c, ClipDo::Paste(t))),
    );
    v.push(Entry::ClipDo(
        c,
        ClipDo::Queue(live.paste_stack.place(c.entry.id).is_some()),
    ));
    if !c.is_image() {
        let things: Vec<plumb::Thing> = plumb::read(&c.preview, plumb::Read::Scan)
            .into_iter()
            .filter(plumb::Thing::usable)
            .collect();
        if let Some((first, rest)) = things.split_first() {
            // A link or an address copied as it is would be the clip's own Copy again.
            let same = |vb: &plumb::Verb| {
                *vb == plumb::Verb::Copy
                    && matches!(first, plumb::Thing::Link(_) | plumb::Thing::Email(_))
            };
            v.extend(
                plumb::verbs(first)
                    .into_iter()
                    .filter(|vb| !same(vb))
                    .map(|vb| Entry::ThingDo(first.clone(), vb)),
            );
            v.extend(rest.iter().cloned().map(Entry::Thing));
        }
    }
    if c.entry.source.is_some() {
        v.push(Entry::ClipDo(c, ClipDo::Source));
    }
    if !c.is_image() {
        let text: std::sync::Arc<str> = c.preview.as_str().into();
        v.extend(super::search::sends(&text, live));
    }
    v.extend([
        Entry::ClipDo(c, ClipDo::Pin(c.pin.is_some())),
        Entry::ClipDo(c, ClipDo::Delete),
    ]);
    if cleared(st).0 > 0 {
        v.push(Entry::ClipDo(c, ClipDo::Clear));
    }
    v
}

/// What "Delete all but the pinned" deletes and keeps: (the unpinned, the pinned).
pub(super) fn cleared(st: &State) -> (usize, usize) {
    let all = st.clips.as_deref().unwrap_or_default();
    let kept = all.iter().filter(|c| c.pin.is_some()).count();
    (all.len() - kept, kept)
}

impl ClipDo {
    /// Its words in the menu. Delete and Delete all act at once, never asked: undone by
    /// Ctrl+Z or the island's Undo (`app::undo`).
    pub(super) fn title(self) -> String {
        match self {
            ClipDo::Copy => "Copy".into(),
            ClipDo::Paste(t) => t.title().into(),
            ClipDo::Queue(false) => "Add to the paste stack".into(),
            ClipDo::Queue(true) => "Take off the paste stack".into(),
            ClipDo::Source => "Go to where it was copied".into(),
            ClipDo::Pin(false) => "Pin".into(),
            ClipDo::Pin(true) => "Unpin".into(),
            ClipDo::Delete => "Delete".into(),
            ClipDo::Clear => "Delete all but the pinned".into(),
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            ClipDo::Copy => Icon::Copy,
            ClipDo::Paste(crate::paste::Transform::Json) => Icon::Code,
            ClipDo::Paste(crate::paste::Transform::Markdown) => Icon::Pencil,
            ClipDo::Paste(crate::paste::Transform::Path) => Icon::File,
            ClipDo::Paste(_) => Icon::Type,
            ClipDo::Queue(_) => Icon::List,
            ClipDo::Source => Icon::AppWindow,
            ClipDo::Pin(false) => Icon::Pin,
            ClipDo::Pin(true) => Icon::PinOff,
            ClipDo::Delete | ClipDo::Clear => Icon::Trash,
        }
    }
}

/// Enter on an entry: back on the clipboard and pasted into the app in front (Windows' Win+V).
pub(super) fn paste(c: &Clip) -> Act {
    Act::PasteClip {
        key: c.id().to_string(),
        paste: true,
    }
    .and(Act::Close)
}

/// `d` done to entry `id`. The list changes here at once (a delete, a pin, a clear) and in the
/// history by the disk writer, in order.
pub(super) fn act(st: &mut State, live: &Live, id: u64, d: ClipDo) -> Act {
    let Some(c) = st
        .clips
        .iter()
        .flatten()
        .find(|c| c.entry.id == id)
        .cloned()
    else {
        return Act::None;
    };
    use crate::api::{Command, Paste};
    match d {
        ClipDo::Copy => Act::PasteClip {
            key: c.id().to_string(),
            paste: false,
        }
        .and(Act::Close),
        ClipDo::Paste(t) => Act::Do(Command::Paste(Paste::As(t, Some(id)))).and(Act::Close),
        ClipDo::Queue(_) => Act::Do(Command::Paste(Paste::Queue(Some(id)))),
        // Its window, or its app's latest once that one is gone (focused once the surface is).
        ClipDo::Source => {
            let Some(src) = c.entry.source.as_ref() else {
                return Act::None;
            };
            let window = live
                .windows
                .iter()
                .find(|w| w.address == src.address)
                .or_else(|| {
                    live.windows
                        .iter()
                        .filter(|w| w.class == src.class)
                        .min_by_key(|w| w.focus)
                });
            match window {
                Some(w) => Act::CloseThen(Action::FocusWindow(w.address.clone())),
                None => Act::Failed(
                    "Not shown".into(),
                    format!("{} has no window open", apps::name_for_class(&src.class)),
                ),
            }
        }
        ClipDo::Pin(_) => {
            let on = c.pin.is_none();
            if let Some(clips) = st.clips.as_mut() {
                let next = clips
                    .iter()
                    .filter_map(|c| c.pin)
                    .max()
                    .map_or(0, |m| m + 1);
                if let Some(x) = clips.iter_mut().find(|x| x.entry.id == id) {
                    x.pin = on.then_some(next);
                }
            }
            follow(st, id);
            Act::Run(
                Task::future(crate::disk::run(move || {
                    crate::services::clips::set_pinned(id, on);
                }))
                .discard(),
            )
        }
        // Out of the list at once, set aside in the history (its thumbnail goes with the
        // history's next read), and kept to be undone.
        ClipDo::Delete => {
            if let Some(clips) = st.clips.as_mut() {
                clips.retain(|x| x.entry.id != id);
            }
            st.texts.remove(&id);
            set_aside(crate::services::clips::Delete::These(vec![id]), 1)
        }
        ClipDo::Clear => {
            // Everything but the pinned entries.
            let (keep, gone): (Vec<Clip>, Vec<Clip>) = st
                .clips
                .take()
                .unwrap_or_default()
                .into_iter()
                .partition(|c| c.pin.is_some());
            st.clips = Some(keep);
            st.texts.clear();
            set_aside(crate::services::clips::Delete::Unpinned, gone.len())
        }
    }
}

/// `d` set aside in the history on the disk writer (in order with the pins, and with its undo
/// after it), and kept to be undone (`app::undo`): `count` entries.
pub(super) fn set_aside(d: crate::services::clips::Delete, count: usize) -> Act {
    let batch = crate::panels::action::batch();
    Act::Run(
        Task::future(crate::disk::run(move || {
            crate::services::clips::set_aside(batch, &d);
        }))
        .discard(),
    )
    .and(Act::Undoable(crate::panels::action::Undo::Clips {
        batch,
        count,
    }))
}

/// A copied picture to make: its entry id and its thumbnail, if one is made already.
type Want = (u64, Option<std::path::PathBuf>);

/// Whether clip `c` is a picture whose row picture (`view::clip_picture`) is not made, never
/// or no longer (its cache lets pictures go past a size), and no job has it.
fn unmade(st: &State, c: &Clip) -> Option<Want> {
    if !c.is_image() || st.picturing.contains(&c.entry.id) {
        return None;
    }
    let (w, h, _) = super::view::clip_picture();
    match &c.thumb {
        Some(t) if ui::fitted_file_ready(t, w, h).is_some() => None,
        t => Some((c.entry.id, t.clone())),
    }
}

/// The copied pictures in view among `rows` not made yet: made off the UI thread and the list
/// drawn again with them (`Message::Pictured`), so a row never shows "Image" for a picture
/// that can be made. One job per picture at a time (`State::picturing`).
pub(super) fn wanted(st: &State, live: &Live, rows: &[Entry<'_>]) -> Vec<Want> {
    super::view::in_view(st, live, rows)
        .into_iter()
        .filter_map(|i| match rows.get(i)? {
            Entry::Clip(c) => unmade(st, c),
            _ => None,
        })
        .collect()
}

/// The pictures the clipboard's first screen shows (its unfiltered list's first rows, pinned
/// first), made as the history is read so it opens whole. Only those: every picture of the
/// history was made at each start, and its thumbnail read (1,322 pictures, 184 MB, at every
/// shell start, 2026-12-16), into a cache that holds ~24 MB and starts over when full, so most
/// were made for nothing; the history is never trimmed, so that grew without end.
pub(super) fn first_screen(st: &State) -> Vec<Want> {
    found(st, "")
        .into_iter()
        .take(super::view::page_rows() + 2)
        .filter_map(|e| match e {
            Entry::Clip(c) => unmade(st, c),
            _ => None,
        })
        .collect()
}

/// A job making `want`'s pictures: each one's thumbnail first if none is made (from the sealed
/// history, kept in /run), then its row picture.
pub(super) fn pictures(st: &mut State, want: Vec<Want>) -> Act {
    let (w, h, r) = super::view::clip_picture();
    if want.is_empty() {
        return Act::None;
    }
    st.picturing.extend(want.iter().map(|(id, _)| *id));
    let ids: Vec<u64> = want.iter().map(|(id, _)| *id).collect();
    Act::Run(Task::perform(
        super::super::blocking("Making the clipboard's pictures", move || {
            want.into_iter()
                .map(|(id, thumb)| {
                    // One that can't be made is said where it failed.
                    let thumb =
                        thumb.or_else(|| super::super::clipboard::thumbnail(&id.to_string()).ok());
                    if let Some(t) = &thumb {
                        let _ = ui::fitted_file(t, w, h, r);
                    }
                    (id, thumb)
                })
                .collect()
        }),
        // A job that failed (said in the journal by `blocking`): none of its thumbnails made.
        move |made| {
            Message::Pictured(
                made.unwrap_or_else(|_| ids.into_iter().map(|id| (id, None)).collect()),
            )
        },
    ))
}

/// A `pictures` job answered: each thumbnail made is the clip's, and a picture made (or found
/// unreadable, which the cache keeps) may be asked for again when the cache lets it go. One
/// another job was making at the same time stays asked for until that job's answer, so it is
/// never asked for in a loop meanwhile; one whose thumbnail could not be made stays too, until
/// the history is read again (`Message::Clips`).
pub(super) fn pictured(st: &mut State, made: Vec<(u64, Option<std::path::PathBuf>)>) {
    let (w, h, _) = super::view::clip_picture();
    for (id, thumb) in made {
        let Some(c) = st.clips.iter_mut().flatten().find(|c| c.entry.id == id) else {
            st.picturing.remove(&id);
            continue;
        };
        if thumb.is_some() {
            c.thumb = thumb;
        }
        let done = c
            .thumb
            .as_ref()
            .is_some_and(|t| ui::fitted_file_ready(t, w, h).is_some());
        if done {
            st.picturing.remove(&id);
        }
    }
}

/// After a pin: the keys stay on entry `id` at its new place (they stayed on the old place, so
/// the next key acted on whatever moved into it).
fn follow(st: &mut State, id: u64) {
    let q = scope::typed(st).to_string();
    let at = found(st, &q)
        .iter()
        .position(|e| matches!(e, Entry::Clip(c) if c.entry.id == id));
    if let Some(i) = at {
        st.selected = i;
    }
}

/// The lit entry's whole text, read off the UI thread when it is not in (a picture's preview is
/// `detail::prepare`'s). The rows near it too, so moving onto them shows theirs at once.
/// `rows` are the list's clips as (id, a text); others are (0, false).
pub(super) fn read_texts(st: &mut State, rows: &[(u64, bool)], lit: Option<usize>) -> Act {
    let Some(at) = lit.filter(|i| rows.get(*i).is_some_and(|r| r.1)) else {
        return Act::None;
    };
    let want: Vec<u64> = rows
        .iter()
        .skip(at.saturating_sub(2))
        .take(8)
        .filter(|(_, text)| *text)
        .map(|(id, _)| *id)
        .filter(|id| !st.texts.contains_key(id) && !st.reading.contains(id))
        .collect();
    if want.is_empty() {
        return Act::None;
    }
    st.reading.extend(&want);
    Act::Run(Task::batch(want.into_iter().map(|id| {
        Task::perform(
            crate::panels::clipboard::clip_text(id.to_string()),
            move |t| Message::ClipText(id, t),
        )
    })))
}

/// A whole text read: kept (at most `TEXTS`).
pub(super) fn text_read(st: &mut State, id: u64, text: String) {
    st.reading.remove(&id);
    if st.texts.len() >= TEXTS {
        st.texts.clear();
    }
    st.texts.insert(id, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(n: u64) -> State {
        State {
            clips: Some(crate::panels::clipboard::sample_clips(n)),
            ..State::default()
        }
    }

    fn ids(st: &State, q: &str) -> Vec<u64> {
        found(st, q)
            .iter()
            .filter_map(|e| match e {
                Entry::Clip(c) => Some(c.entry.id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_whole_history_is_listed_pinned_first() {
        let mut st = loaded(40);
        assert_eq!(ids(&st, "").len(), 40, "every entry, not the best ten");
        if let Some(c) = st.clips.as_mut() {
            c[30].pin = Some(1);
            c[7].pin = Some(0);
        }
        assert_eq!(&ids(&st, "")[..3], [8, 31, 1]);
        // A filter keeps the pins first among what it finds.
        assert!(ids(&st, "example.com/page/3").iter().all(|id| id % 3 == 0));
    }

    #[test]
    fn pin_delete_and_delete_all() {
        let mut st = loaded(6);
        let _ = act(&mut st, &Live::default(), 4, ClipDo::Pin(false));
        assert_eq!(ids(&st, "")[0], 4);
        let _ = act(&mut st, &Live::default(), 2, ClipDo::Delete);
        assert!(!ids(&st, "").contains(&2));
        // Everything but the pinned, at once (undone by the shell's one undo).
        let _ = act(&mut st, &Live::default(), 1, ClipDo::Clear);
        assert_eq!(ids(&st, ""), [4]);
    }

    #[test]
    fn enter_pastes_shift_enter_copies() {
        let st = loaded(3);
        let c = st.clips.as_ref().unwrap()[0].clone();
        match paste(&c) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [Act::PasteClip { paste: true, .. }, Act::Close]
            )),
            _ => panic!("not pasted"),
        }
        let mut st = st;
        match act(&mut st, &Live::default(), c.entry.id, ClipDo::Copy) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [Act::PasteClip { paste: false, .. }, Act::Close]
            )),
            _ => panic!("not copied"),
        }
    }
}
