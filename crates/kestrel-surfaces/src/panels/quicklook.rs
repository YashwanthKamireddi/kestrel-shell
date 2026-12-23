//! Quick Look, as macOS has it (and GNOME's Sushi, PowerToys Peek): with a file selected in
//! the file picker or the launcher, Space shows it large in a card over the list, Space or Esc
//! takes it away, and the arrows move the selection with the card following.
//!
//! What it shows, made off the UI thread at the card's size before the card appears (so it
//! opens complete, and the card of the last file stays until the next one is ready):
//! - a picture: the thumbnail the desktop already made when one is valid and large enough
//!   (`services::thumbnails`), else the picture itself, decoded small and turned the way the
//!   camera was held;
//! - text and code: the first lines, from the first 32 KB only (never a whole log);
//! - anything else (video, music, a PDF, an archive): its thumbnail when the desktop has one,
//!   else its card: icon, name, kind, size, modified, and a picture's pixel size;
//! - a folder: how many items it holds and their size.
//!
//! Nothing asks a thumbnailer (tumbler can be failed or absent) and nothing is spawned.
//! Sizes and dimensions through `ui::fmt` (decimal kB, MB), the card on the design system.
#![deny(clippy::disallowed_methods)]

use crate::services::{open, thumbnails};
use crate::theme::{Height, Ink, Machine, Role, Scheme, Space, Surface, tok};
use crate::ui::{self, Icon, Kit, Picture, Shape};
use kestrel_runtime::Task;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How much of a text file is read.
const TEXT_BYTES: u64 = 32 * 1024;
/// A text preview's longest line (the card clips the rest; set text never runs on).
const LINE_CHARS: usize = 240;
/// A text preview's most lines (more than any card holds).
const TEXT_LINES: usize = 120;
/// Items counted in a folder, at most (a folder of a million files is not walked).
const FOLDER_ITEMS: usize = 50_000;
/// The name line under a picture or text.
const FOOT: Height = Height::Small;
/// The most of that line the name takes (the facts have the rest).
const NAME_SHARE: f32 = 0.35;

/// A file as the card shows it.
#[derive(Debug)]
pub struct Preview {
    pub path: PathBuf,
    name: String,
    icon: Icon,
    /// What it is, in words ("JPEG image", "Folder"), or why nothing more is known.
    kind: String,
    /// What else is known, in order: size, pixel size, items, modified.
    facts: Vec<String>,
    body: Body,
}

#[derive(Debug)]
enum Body {
    /// Ready to draw, and the size it is drawn at.
    Picture(Picture, f32, f32),
    /// The first lines.
    Text(String),
    /// Nothing to show but the facts.
    Card,
}

impl Preview {
    /// Its name and `kind` only, on a card.
    fn plain(path: &Path, kind: String) -> Preview {
        Preview {
            path: path.to_path_buf(),
            name: path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            ),
            icon: Icon::File,
            kind,
            facts: Vec::new(),
            body: Body::Card,
        }
    }
}

/// The card's state in a panel: which file is asked for and what is shown. A panel holds it in
/// its Quick Look route (`ui::nav::Stack`): open while the route is there.
#[derive(Clone, Debug, Default)]
pub struct Look {
    /// The file asked for (Space, or the selection moved while open); `None`: closed.
    want: Option<PathBuf>,
    /// The newest preview made of a file asked for: it stays while the next one is made, so
    /// moving the selection never blanks the card.
    shown: Option<Arc<Preview>>,
}

/// The same card: the same file asked for.
impl PartialEq for Look {
    fn eq(&self, other: &Look) -> bool {
        self.want == other.want
    }
}

impl Look {
    /// What the card shows now (`None` until the first preview asked for is in).
    pub fn shown(&self) -> Option<&Preview> {
        self.want.as_ref().and(self.shown.as_deref())
    }

    /// Show `path` in a card `w` × `h`: its preview is made off the UI thread and comes back
    /// through `then` (`arrived`). Nothing to do when it is already asked for.
    pub fn show<M: Send + 'static>(
        &mut self,
        path: PathBuf,
        w: f32,
        h: f32,
        then: fn(Arc<Preview>) -> M,
    ) -> Task<M> {
        if self.want.as_ref() == Some(&path) {
            return Task::none();
        }
        self.want = Some(path.clone());
        if self.shown.as_ref().is_some_and(|p| p.path == path) {
            return Task::none();
        }
        Task::perform(
            async move {
                let at = path.clone();
                tokio::task::spawn_blocking(move || prepare(&at, w, h))
                    .await
                    // Its making panicked: the card says so rather than never coming.
                    .unwrap_or_else(|_| Preview::plain(&path, "Can’t be shown".into()))
            },
            move |p| then(Arc::new(p)),
        )
    }

    /// A preview is in: shown if its file is still the one asked for.
    pub fn arrived(&mut self, p: Arc<Preview>) {
        if self.want.as_ref() == Some(&p.path) {
            self.shown = Some(p);
        }
    }

    /// `path` shown now, made on this thread (the screen pictures).
    #[cfg(any(test, feature = "testing"))]
    pub fn now(&mut self, path: PathBuf, w: f32, h: f32) {
        self.shown = Some(Arc::new(prepare(&path, w, h)));
        self.want = Some(path);
    }
}

/// The picture's box in a card `w` × `h`: the card's body, inside its padding.
fn picture_box(w: f32, h: f32) -> (f32, f32) {
    let pad = Space::Inset.px();
    (
        (w - 2.0 * pad).max(1.0),
        (h - FOOT.px() - pad - 2.0 * pad).max(1.0),
    )
}

/// `path` made ready for a card `w` × `h`. Blocking (stats, small reads, a decode): for a
/// background thread.
pub fn prepare(path: &Path, w: f32, h: f32) -> Preview {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            return Preview::plain(
                path,
                if e.kind() == std::io::ErrorKind::NotFound {
                    "No longer there".into()
                } else {
                    format!("Can’t be read: {e}")
                },
            );
        }
    };
    let mut p = Preview::plain(path, String::new());
    let modified = meta.modified().ok();
    if meta.is_dir() {
        p.icon = Icon::Folder;
        p.kind = "Folder".into();
        p.facts = folder_facts(path);
        p.facts.extend(modified_fact(modified));
        return p;
    }
    let mime = open::type_of(path);
    p.icon = Icon::file(&path.to_string_lossy(), false, Some(&mime));
    p.kind = open::describe(&mime).unwrap_or_else(|| mime.clone());
    p.facts
        .push(ui::fmt::bytes(meta.len()).as_str().to_string());
    let (bw, bh) = picture_box(w, h);
    if mime.starts_with("image/") {
        let own = pixel_size(path);
        if let Some((pw, ph)) = own {
            p.facts
                .push(ui::fmt::dimensions(pw, ph).as_str().to_string());
        }
        p.body = picture(path, own, bw, bh, &mime)
            .map_or(Body::Card, |(pic, w, h)| Body::Picture(pic, w, h));
    } else if let Some(t) = (!is_media(&mime)).then(|| text_head(path)).flatten() {
        p.body = Body::Text(t);
    } else if let Some((thumb, _)) = thumbnails::find(path, u32::MAX) {
        // A video's frame, a PDF's first page: what the desktop's thumbnailers made of it.
        let own = ::image::image_dimensions(&thumb).ok();
        if let Some((pic, w, h)) = fitted(&thumb, own, bw, bh) {
            p.body = Body::Picture(pic, w, h);
        }
    }
    p.facts.extend(modified_fact(modified));
    p
}

/// "Modified today", "Modified 12 Nov", when the time is known (an unknown one is left out):
/// the day only, made off the UI thread where the user's 12/24 h choice is not at hand.
fn modified_fact(t: Option<std::time::SystemTime>) -> Option<String> {
    // "today" and "yesterday" read on in the sentence; a date keeps its month's capital
    // (the whole day lower-cased wrote "Modified 12 nov").
    t.map(|t| {
        let day = super::files::day(t);
        match day.as_str() {
            "Today" | "Yesterday" => format!("Modified {}", day.to_lowercase()),
            _ => format!("Modified {day}"),
        }
    })
}

/// Types whose bytes are never shown as text, even when they would read as such.
fn is_media(mime: &str) -> bool {
    ["image/", "video/", "audio/", "font/"]
        .iter()
        .any(|f| mime.starts_with(f))
        || mime == "application/pdf"
}

/// A picture's own size in pixels, as shown (a quarter turn swaps its sides), read from its
/// header only.
fn pixel_size(path: &Path) -> Option<(u32, u32)> {
    use ::image::ImageDecoder;
    use ::image::metadata::Orientation;
    let mut d = ::image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (w, h) = d.dimensions();
    let turned = matches!(
        d.orientation().ok()?,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    Some(if turned { (h, w) } else { (w, h) })
}

/// A picture file ready to draw inside `bw` × `bh`: the desktop's thumbnail of it when one is
/// valid and at least as large as it will be shown, else the file decoded.
fn picture(
    path: &Path,
    own: Option<(u32, u32)>,
    bw: f32,
    bh: f32,
    mime: &str,
) -> Option<(Picture, f32, f32)> {
    if mime == "image/svg+xml" {
        let side = bw.min(bh);
        return ui::svg_pixels(path, side).map(|p| (p, side, side));
    }
    // How large it will be drawn: its box, or its own size if smaller (never blown up).
    let need = own.map_or(bw.max(bh), |(w, h)| {
        let k = (bw / w as f32).min(bh / h as f32).min(1.0);
        (w.max(h) as f32 * k).ceil()
    }) as u32;
    if let Some((thumb, size)) = thumbnails::find(path, need)
        && size >= need
    {
        let t = ::image::image_dimensions(&thumb).ok();
        if let Some(made) = fitted(&thumb, t, bw, bh) {
            return Some(made);
        }
    }
    fitted(path, own, bw, bh)
}

/// `path` decoded to fit `bw` × `bh`, at most its own size (`own`), its corners rounded.
fn fitted(path: &Path, own: Option<(u32, u32)>, bw: f32, bh: f32) -> Option<(Picture, f32, f32)> {
    let (w, h) = own.map_or((bw, bh), |(w, h)| {
        let k = (bw / w as f32).min(bh / h as f32).min(1.0);
        ((w as f32 * k).max(1.0), (h as f32 * k).max(1.0))
    });
    ui::fitted_file(path, w, h, Height::Control.radius())
}

/// A text file's first lines as they are in the file, one row each in `[look] mono` (a text
/// run is one line: a file's lines as one run were drawn as one line, run off the card's edge).
/// An empty line keeps its height.
fn text_lines(s: crate::theme::Scheme, t: &str) -> crate::ui::core::View {
    kestrel_ui::col().children(t.lines().map(|l| {
        ui::machine(
            s,
            if l.is_empty() { " " } else { l }.to_string(),
            Machine::Caption,
            Ink::Primary,
        )
    }))
}

/// The first lines of a text file, if it is text: no NUL bytes and UTF-8 in the first 32 KB
/// (a character cut at the end is still text). Tabs set as four spaces, long lines cut.
fn text_head(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(TEXT_BYTES)
        .read_to_end(&mut head)
        .ok()?;
    if head.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(&head) {
        Ok(t) => t,
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&head[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    let lines: Vec<String> = text
        .lines()
        .take(TEXT_LINES)
        .map(|l| l.replace('\t', "    ").chars().take(LINE_CHARS).collect())
        .collect();
    Some(lines.join("\n"))
}

/// A folder's items (as the picker lists them: hidden ones left out) and the size of the
/// files directly in it.
fn folder_facts(path: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(path) else {
        return vec!["Can’t be read".into()];
    };
    let (mut n, mut bytes, mut more) = (0usize, 0u64, false);
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if n == FOLDER_ITEMS {
            more = true;
            break;
        }
        n += 1;
        if let Ok(m) = e.metadata()
            && m.is_file()
        {
            bytes += m.len();
        }
    }
    let items = match (n, more) {
        (_, true) => format!("{n}+ items"),
        (0, _) => "Empty".into(),
        (1, _) => "1 item".into(),
        _ => format!("{n} items"),
    };
    let mut v = vec![items];
    if bytes > 0 {
        v.push(format!("{} in files here", ui::fmt::bytes(bytes).as_str()));
    }
    v
}

/// The card, `w` × `h`: the picture or the text on the kit's card fill, its name and facts
/// under it; a file with nothing to show is its icon, name and facts. Text files are machine
/// text in `[look] mono` (`ui::machine`, the face `_mono` names too).
#[expect(
    clippy::disallowed_methods,
    reason = "the card is the size its panel gives it; a picture is drawn at its own size"
)]
pub fn view(s: Scheme, p: &Preview, w: f32, h: f32, _mono: &str) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    use kestrel_ui::el;
    // The hairline look's room (the Command surface's detail): a faint fill with a rule's
    // edge, concentric with the sheet it sits in.
    let card = |e: crate::ui::core::View| {
        e.shaped(Shape::On(Surface::Sheet))
            .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
    };
    let facts = || {
        std::iter::once(p.kind.clone())
            .chain(p.facts.iter().cloned())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let body = match &p.body {
        Body::Card => {
            let mut words = ui::stack(Space::Tight)
                .w_full()
                .inset(Space::Section, Space::None)
                .center_cross()
                .child(ui::text_cut(s, p.name.clone(), Role::Title, Ink::Primary))
                .child(ui::text(s, p.kind.clone(), Role::Body, Ink::Secondary));
            for f in &p.facts {
                words = words.child(ui::text(s, f.clone(), Role::Caption, Ink::Secondary));
            }
            return card(
                ui::stack(Space::Group)
                    .key("look")
                    .size(w, h)
                    .center()
                    .child(ui::icon(s, p.icon, Role::Display, Ink::Secondary))
                    .child(words),
            );
        }
        Body::Picture(pic, pw, ph) => el()
            .w_full()
            .grow()
            .center()
            .child(kestrel_ui::image(pic.clone()).size(*pw, *ph)),
        Body::Text(t) => {
            // Clipped inside the card's padding: a long line or the last one stops short of
            // the edge.
            let (tw, th) = picture_box(w, h);
            el().w_full()
                .grow()
                .inset(Space::Inset, Space::Inset)
                .child(el().size(tw, th).clip().child(text_lines(s, t)))
        }
    };
    let (_, bh) = picture_box(w, h);
    let foot = ui::row(Space::Related)
        .w_full()
        .tall(FOOT)
        .inset(Space::Tight, Space::None)
        .center_cross()
        .child(ui::icon(s, p.icon, Role::Body, Ink::Secondary))
        .child(el().w(NAME_SHARE * w).child(ui::text_cut(
            s,
            p.name.clone(),
            Role::Body,
            Ink::Primary,
        )))
        .child(
            el().grow()
                .child(ui::text_cut(s, facts(), Role::Caption, Ink::Secondary)),
        );
    ui::stack(Space::Inset)
        .key("look")
        .size(w, h)
        .child(card(body.h(bh + 2.0 * Space::Inset.px())))
        .child(foot)
}

/// The size to ask `Look::show` for so its picture is made for `detail`'s box `w` × `pic_h`.
pub fn detail_ask(w: f32, pic_h: f32) -> (f32, f32) {
    // `picture_box` takes the card's padding off both: the box's own room inside its edge.
    let pad = Space::Inset.px();
    (w, pic_h + FOOT.px() + 3.0 * pad)
}

/// A preview as a detail column `w` wide (the file dialog's pane, Command's detail): its
/// picture, text or icon in a box `pic_h` tall, then its name, what it is, and each fact on a
/// line of its own (the card's one foot line was cut to nothing at a pane's width).
#[expect(
    clippy::disallowed_methods,
    reason = "the column and its box are the caller's named measures"
)]
pub fn detail(s: Scheme, p: &Preview, w: f32, pic_h: f32) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    use kestrel_ui::el;
    let pad = Space::Inset.px();
    let shown = match &p.body {
        Body::Card => ui::icon(s, p.icon, Role::Display, Ink::Secondary),
        Body::Picture(pic, pw, ph) => kestrel_ui::image(pic.clone()).size(*pw, *ph),
        Body::Text(t) => el()
            .size(w - 2.0 * pad, pic_h)
            .clip()
            .child(text_lines(s, t)),
    };
    let boxed = el()
        .size(w, pic_h + 2.0 * pad)
        .center()
        .shaped(Shape::On(Surface::Sheet))
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
        .child(shown);
    let mut words = ui::stack(Space::Tight)
        .w(w)
        .child(ui::paragraph(
            s,
            p.name.clone(),
            Role::Title,
            Ink::Primary,
            w,
        ))
        .child(ui::text_cut(s, p.kind.clone(), Role::Body, Ink::Secondary));
    for f in &p.facts {
        words = words.child(ui::text_cut(s, f.clone(), Role::Caption, Ink::Secondary));
    }
    ui::stack(Space::Section)
        .key("detail")
        .w(w)
        .child(boxed)
        .child(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-look-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn text_shows_its_first_lines_only() {
        let d = dir("text");
        let f = d.join("big.log");
        let long = "\tword ".repeat(100);
        std::fs::write(&f, format!("{long}\n{}", "line\n".repeat(5000))).unwrap();
        let t = text_head(&f).expect("text");
        assert_eq!(t.lines().count(), TEXT_LINES);
        assert!(t.lines().all(|l| l.chars().count() <= LINE_CHARS));
        assert!(t.starts_with("    word"), "tabs set as spaces");
        let bin = d.join("a.bin");
        std::fs::write(&bin, [1u8, 0, 2, 3]).unwrap();
        assert!(text_head(&bin).is_none(), "bytes are not text");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_folder_says_what_it_holds() {
        let d = dir("folder");
        std::fs::write(d.join("a"), [0u8; 1500]).unwrap();
        std::fs::write(d.join(".hidden"), [0u8; 10]).unwrap();
        std::fs::create_dir(d.join("sub")).unwrap();
        let p = prepare(&d, 400.0, 300.0);
        assert_eq!(p.kind, "Folder");
        assert_eq!(p.facts[0], "2 items");
        assert_eq!(
            p.facts[1],
            format!("{} in files here", ui::fmt::bytes(1500).as_str())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_picture_is_made_at_most_its_own_size() {
        let d = dir("pic");
        let f = d.join("small.png");
        ::image::RgbaImage::from_pixel(40, 20, ::image::Rgba([200, 30, 30, 255]))
            .save(&f)
            .unwrap();
        let p = prepare(&f, 400.0, 300.0);
        let size = ui::fmt::dimensions(40, 20).as_str().to_string();
        assert!(p.facts.contains(&size), "{:?}", p.facts);
        match p.body {
            Body::Picture(_, w, h) => assert_eq!((w, h), (40.0, 20.0)),
            other => panic!("not a picture: {other:?}"),
        }
        let gone = prepare(&d.join("nothing"), 400.0, 300.0);
        assert_eq!(gone.kind, "No longer there");
        let _ = std::fs::remove_dir_all(&d);
    }
}
