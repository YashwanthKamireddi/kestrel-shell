//! The clipboard history as the shell shows it: each entry (`Clip`) with what it is (a link, a
//! path, text, a picture), its thumbnail and pin, its preview, and putting one back or pasting
//! it (`store`). It has no panel of its own since kestrel 2: the Command surface's Clipboard
//! scope (Super+V, `:` typed first) lists it (`command::clips`), as Raycast's Clipboard
//! History and Windows' Win+V do.

mod store;
pub use store::*;

use crate::theme::tok;
use crate::theme::{Scheme, text};
use crate::ui::{self, Icon};
use std::path::PathBuf;

/// The room around a picture's big preview inside its box (`prepare_preview` makes it at the
/// size `clip_preview` looks it up at).
const PREVIEW_INSET: f32 = 2.0 * tok::L;

/// One clipboard history entry; images get a small thumbnail so they can be told apart.
#[derive(Clone, Debug)]
pub struct Clip {
    /// The history's id for it, as text (how the caches name it).
    key: String,
    pub entry: crate::services::clips::Entry,
    pub preview: String,
    pub thumb: Option<PathBuf>,
    /// Its place among the pinned entries (pinned first, in the order pinned), read with the
    /// list: the history's pins were read (locked and copied) for every row drawn.
    pub pin: Option<usize>,
    /// What the filter looks in: the preview lowercased, once, when the list is read (every
    /// preview was lowercased for each filtering, several times per key typed and per frame).
    search: String,
}

impl Clip {
    /// The entry as it is listed: its id as text, its preview, thumbnail and pin.
    pub fn new(
        entry: crate::services::clips::Entry,
        thumb: Option<PathBuf>,
        pin: Option<usize>,
    ) -> Clip {
        Clip {
            key: entry.id.to_string(),
            search: entry.preview.to_lowercase(),
            preview: entry.preview.clone(),
            thumb,
            pin,
            entry,
        }
    }
    pub fn id(&self) -> &str {
        &self.key
    }
    pub fn is_image(&self) -> bool {
        self.entry.is_image()
    }
    /// Whether a filter (`q`, already lowercased, not empty) finds it: in its text, read once
    /// lowercased with the list; a picture also by "image", "picture" or "screenshot".
    pub fn found_by(&self, q: &str) -> bool {
        (self.is_image() && "image picture screenshot".contains(q)) || self.search.contains(q)
    }
    /// "PNG · 562 × 850 · 254 kB" (its size decimal, as `ui::fmt` writes every size).
    pub fn image_info(&self) -> String {
        let kind = self.entry.mime.trim_start_matches("image/").to_uppercase();
        let bytes = crate::ui::fmt::bytes(self.entry.bytes);
        let amount = bytes.as_str();
        match self.entry.size {
            Some((w, h)) => format!("{kind} · {w} × {h} · {amount}"),
            None => format!("{kind} · {amount}"),
        }
    }
    /// What a text entry is: a link (and where to), a file path, or text and its length.
    pub fn text_info(&self) -> String {
        let t = self.preview.trim();
        if let Some(rest) = t
            .strip_prefix("https://")
            .or_else(|| t.strip_prefix("http://"))
            .filter(|_| !t.contains(char::is_whitespace))
        {
            let host = rest.split('/').next().unwrap_or(rest);
            return format!("Link · {}", host.trim_start_matches("www."));
        }
        if (t.starts_with('/') || t.starts_with("~/")) && !t.contains('\n') && t.len() < 300 {
            return "Path".into();
        }
        let n = t.chars().count();
        let lines = t.lines().count();
        if lines > 1 {
            format!("Text · {lines} lines · {n} characters")
        } else {
            format!("Text · {n} characters")
        }
    }
}

/// A picture clip's preview (`clip_preview`, `pw` × `ph`) made off the drawing thread, when it
/// is not made yet: the job to wait for (decoding it in a view froze input for a moment on
/// every new picture while moving with the keys).
pub fn prepare_preview(
    t: PathBuf,
    pw: f32,
    ph: f32,
) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
    if ui::fitted_file_ready(&t, pw - PREVIEW_INSET, ph - PREVIEW_INSET).is_some() {
        return None;
    }
    Some(async move {
        let _ = tokio::task::spawn_blocking(move || {
            ui::fitted_file(&t, pw - PREVIEW_INSET, ph - PREVIEW_INSET, tok::R_CONTROL())
        })
        .await;
    })
}

/// A clip's own preview in a box `pw` wide and up to `ph` tall: its picture fitted (made off
/// the UI thread: `prepare_preview`) or its text (`full`, as much as was read), on the kit's
/// tonal card. The Command surface's detail for a clip.
pub fn clip_preview(s: Scheme, c: &Clip, full: &str, pw: f32, ph: f32) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::el;
    if c.is_image() {
        let pic = c.thumb.as_ref().and_then(|t| {
            ui::fitted_file_ready(t, pw - PREVIEW_INSET, ph - PREVIEW_INSET).flatten()
        });
        let inner = match pic {
            Some((p, w, ht)) => kestrel_ui::image(p).size(w, ht),
            None => k::icon(Icon::Image, tok::ICON_XXL, s.ink_faint),
        };
        el().w_full().grow().center().child(inner)
    } else {
        let shown: String = full.chars().take(3000).collect();
        el().w_full().grow().scroll(ph).child(
            el().key("text")
                .w_full()
                .padding(tok::L, tok::L)
                .child(k::mono_paragraph(
                    shown,
                    text::SMALL,
                    s.ink,
                    pw - 2.0 * tok::L,
                )),
        )
    }
    .radius(tok::R_CARD())
    .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_told_from_text() {
        use crate::services::clips::Entry;
        let c = Clip::new(
            Entry {
                id: 1,
                mime: "image/png".into(),
                size: Some((562, 850)),
                bytes: 248 * 1024,
                ..Entry::default()
            },
            None,
            None,
        );
        assert!(c.is_image());
        assert_eq!(c.image_info(), "PNG · 562 × 850 · 254\u{202f}kB");
        let t = Clip::new(
            Entry {
                id: 2,
                mime: "text/plain;charset=utf-8".into(),
                preview: "https://www.github.com/anomalyco/rune".into(),
                ..Entry::default()
            },
            None,
            None,
        );
        assert!(!t.is_image());
        assert_eq!(t.text_info(), "Link · github.com");
        assert!(t.found_by("anomalyco") && !t.found_by("image"));
        assert!(c.found_by("pic") && c.found_by("screenshot"));
    }

    #[test]
    fn what_a_text_entry_is() {
        let info = |s: &str| {
            Clip::new(
                crate::services::clips::Entry {
                    preview: s.into(),
                    mime: "text/plain".into(),
                    ..Default::default()
                },
                None,
                None,
            )
            .text_info()
        };
        assert_eq!(info("http://example.org/a b"), "Text · 22 characters");
        assert_eq!(info("http://www.example.org/x"), "Link · example.org");
        assert_eq!(info("~/Pictures/a.png"), "Path");
        assert_eq!(
            info("/etc/hosts\n/etc/passwd"),
            "Text · 2 lines · 22 characters"
        );
        assert_eq!(info("héllo"), "Text · 5 characters");
    }

    #[test]
    fn a_big_picture_is_counted_in_megabytes() {
        let c = Clip::new(
            crate::services::clips::Entry {
                mime: "image/png".into(),
                size: Some((10, 10)),
                bytes: 3 * 1024 * 1024 / 2,
                ..Default::default()
            },
            None,
            None,
        );
        assert_eq!(c.image_info(), "PNG · 10 × 10 · 1.6\u{202f}MB");
    }
}
