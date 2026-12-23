//! The screenshot editor's flow (`panels::markup`): a picture opened in it (read and fitted off
//! the UI thread), the pointer and keys on it, and what it makes (copied through kestrel's
//! clipboard, or saved in Pictures/Screenshots), composed off the UI thread.
//!
//! A pointer move while a mark is drawn appends one point to the marks and wakes the panel's
//! render thread (`Ink::extend`); nothing is built or laid out for it (`Touched::NONE`), so a
//! stroke follows the pointer at the screen's rate whatever the UI thread is doing.

use super::*;
use crate::panels::markup::{self, Tool};

impl App {
    /// "Edit" on a screenshot: `file` is read and fitted to the focused screen off the UI
    /// thread, then the editor opens with it (`markup_ready`).
    pub(crate) fn markup_open(&mut self, file: std::path::PathBuf) -> Task<Message> {
        let monitor = self.hypr.focused_monitor.clone();
        let o = match self.focused() {
            Ok(o) => o,
            Err(why) => return Task::done(Message::Failed("Not opened".into(), why)),
        };
        let screen = (o.size.width, o.size.height);
        let unit = self
            .hypr
            .scales
            .iter()
            .find(|(n, _)| *n == monitor)
            .map_or(1.0, |(_, s)| *s);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || markup::load(file, screen, unit))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
                    .map(std::sync::Arc::new)
            },
            Message::MarkupReady,
        )
    }

    /// The picture is read: the editor opens in the middle of the focused screen, whole.
    pub(crate) fn markup_ready(
        &mut self,
        r: Result<std::sync::Arc<markup::Loaded>, String>,
    ) -> Task<Message> {
        let loaded = match r {
            Ok(l) => std::sync::Arc::unwrap_or_clone(l),
            Err(e) => {
                log::warn!("markup: {e}");
                self.say(Said::Reply {
                    icon: Icon::Image,
                    title: "Not opened".into(),
                    sub: e,
                });
                return Task::none();
            }
        };
        let (out, w) = match self.focused() {
            Ok(o) => (o.id, o.size.width),
            Err(why) => return Task::done(Message::Failed("Not opened".into(), why)),
        };
        self.panels.markup.editing = Some(markup::Editing::new(loaded));
        let mid = Rectangle {
            x: w / 2.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        self.open_panel(PanelKind::Markup, out, mid)
    }

    /// The colour chosen for the next mark, straight RGBA.
    fn markup_colour(&self) -> [f32; 4] {
        let i = self.panels.markup.editing.as_ref().map_or(0, |e| e.colour);
        let c = markup::palette(self.scheme)[i.min(markup::palette(self.scheme).len() - 1)];
        [c.r, c.g, c.b, c.a]
    }

    /// A button or key in the editor.
    pub(crate) fn markup_message(&mut self, m: markup::Message) -> Task<Message> {
        use markup::Message as M;
        let colour = self.markup_colour();
        let Some(e) = self.panels.markup.editing.as_mut() else {
            return Task::none();
        };
        let save_to = match &m {
            M::Copy => None,
            M::Save if e.in_shots => Some(Some(e.file.clone())),
            M::Save | M::SaveNew => Some(None),
            other => {
                markup::update(e, other, colour);
                return Task::none();
            }
        };
        // Words still being typed are part of it.
        e.end_typing(colour);
        let (full, marks, crop) = e.export();
        // It goes at once (the picture is made from what was there); what it made follows.
        let close = self.close();
        let work = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let picture = kestrel_scene::ink::compose(&full, &marks, crop)
                        .ok_or("the picture could not be made")?;
                    let png = picture
                        .encode_png()
                        .map_err(|e| format!("the picture could not be encoded: {e}"))?;
                    let Some(to) = save_to else {
                        return Ok((png, None));
                    };
                    let path = match to {
                        Some(p) => p,
                        None => super::capture::new_shot()?,
                    };
                    services::files::write_atomic(&path, &png)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    Ok((png, Some(path)))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::MarkupMade,
        );
        Task::batch([close, work])
    }

    /// The edited picture is made: copied, or saved, or why not (said in the island).
    pub(crate) fn markup_made(
        &mut self,
        r: Result<(Vec<u8>, Option<std::path::PathBuf>), String>,
    ) -> Task<Message> {
        match r {
            // Copied: on the clipboard, seen where it is pasted (DESIGN-v2 §12 rule 3).
            Ok((png, None)) => {
                Task::future(services::clipboard::copy(&["image/png"], png)).discard()
            }
            // Saved: its file is where it was asked to go (no pop-up, DESIGN-v2 §12 rule 3).
            Ok((_, Some(_))) => Task::none(),
            Err(e) => {
                log::warn!("markup: {e}");
                self.say(Said::Reply {
                    icon: Icon::Image,
                    title: "Not saved".into(),
                    sub: e,
                });
                Task::none()
            }
        }
    }

    /// The pointer or a key on the editor's surface. On the picture with a drawing tool the
    /// pointer draws (a move while drawing only appends its point: see the module docs); Ctrl+Z,
    /// Ctrl+Shift+Z (or Ctrl+Y), Ctrl+C and Ctrl+S are the editor's while no words are typed;
    /// everything else is the view's (the toolbar, the buttons, the words' field).
    pub(crate) fn markup_input(
        &mut self,
        id: kestrel_runtime::SurfaceId,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Task<Message> {
        use kestrel_runtime::Event as E;
        use kestrel_runtime::mouse::{Button, Event as Mouse};
        let local = at
            .zip(self.panel_host.origin(id))
            .map(|(p, o)| (p.x - o.0, p.y - o.1));
        let colour = self.markup_colour();
        if let Some(e) = self.panels.markup.editing.as_mut() {
            match event {
                E::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
                    key: kestrel_runtime::keyboard::Key::Character(c),
                    modifiers,
                    ..
                }) if modifiers.control() && e.typing.is_none() && !e.drawing => {
                    let m = match (c.to_lowercase().as_str(), modifiers.shift()) {
                        ("z", false) => Some(markup::Message::Undo),
                        ("z", true) | ("y", _) => Some(markup::Message::Redo),
                        ("c", _) => Some(markup::Message::Copy),
                        ("s", _) => Some(markup::Message::Save),
                        _ => None,
                    };
                    if let Some(m) = m {
                        return self.markup_message(m);
                    }
                }
                // Drawing: the point, and nothing else.
                E::Mouse(Mouse::CursorMoved { .. }) if e.drawing => {
                    if let Some(p) = local {
                        e.ink.extend(e.geometry().to_picture(p));
                    }
                    self.touched = Touched::NONE;
                    return Task::none();
                }
                E::Mouse(Mouse::ButtonReleased(Button::Left)) if e.drawing => {
                    if let Some(p) = local {
                        e.ink.extend(e.geometry().to_picture(p));
                    }
                    e.finish();
                    // Undo is there now: the toolbar shows it.
                    self.touched = Touched::PANELS;
                    return Task::none();
                }
                E::Mouse(Mouse::ButtonPressed(Button::Left))
                    if local.is_some_and(|p| e.geometry().on_picture(p) && !e.on_typing(p)) =>
                {
                    let p = e.geometry().to_picture(local.unwrap_or_default());
                    // Words being typed go on the picture first.
                    e.end_typing(colour);
                    if e.tool == Tool::Text {
                        e.start_typing(p);
                    } else {
                        e.begin(p, colour);
                    }
                    self.touched = Touched::PANELS;
                    return Task::none();
                }
                _ => {}
            }
        }
        // The view's: hover and press on the toolbar and buttons, typing in the field (as any
        // panel's input: it marks its own surface).
        self.touched = Touched::NONE;
        let out = self.panel_host.input(id, event, at);
        // Over the picture the pointer shows what a press does there.
        if matches!(event, E::Mouse(_))
            && let Some(e) = self.panels.markup.editing.as_ref()
            && let Some(p) = local
            && e.geometry().on_picture(p)
            && !e.on_typing(p)
        {
            kestrel_runtime::set_cursor(if e.tool == Tool::Text {
                kestrel_runtime::CursorShape::Text
            } else {
                kestrel_runtime::CursorShape::Crosshair
            });
        }
        Task::batch(out.into_iter().map(Task::done))
    }
}
