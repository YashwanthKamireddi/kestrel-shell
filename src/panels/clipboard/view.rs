//! How the clipboard panel looks: the list, its rows, the preview and the scrollbar.

use super::*;

/// The clipboard on kestrel's own core: the same header, search, rows (only those in view,
/// moved by the panel's own scroll), scrollbar (pressed or dragged down its length) and
/// preview with its actions; the keyboard starts in the search.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.clipboard;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(crate::panels::Message::Clipboard(m));
    let list = filtered(st);
    let total = st.clips.as_ref().map_or(0, Vec::len);
    let field = k::search_field(
        s,
        "Search",
        &st.query,
        move |o, q| o.messages.push(msg(Message::Query(q))),
        None,
    );
    // Asked once: the confirm is the danger fill.
    let clear = if st.confirm_clear {
        k::kind(
            row()
                .h(28.0)
                .padding(tok::L, tok::NONE)
                .center()
                .radius(tok::FULL)
                .child(k::label_w(
                    format!("Delete all {total}?"),
                    text::SMALL,
                    s.on_accent,
                    theme::SEMIBOLD,
                )),
            s,
            Kind::Danger,
        )
        .on_press(send(msg(Message::Clear)))
    } else {
        let on = total > 0;
        let b = k::kind(
            row()
                .h(28.0)
                .padding(tok::L, tok::NONE)
                .center()
                .radius(tok::FULL)
                .child(k::label(
                    "Clear all",
                    text::SMALL,
                    if on {
                        s.ink_dim
                    } else {
                        s.ink.scale_alpha(tok::DISABLED * s.opacity)
                    },
                )),
            s,
            Kind::Ghost,
        );
        if on {
            b.on_press(send(msg(Message::Clear)))
        } else {
            b
        }
    };
    let header = k::panel_header(s, "Clipboard", tok::NONE, [clear]);
    let area_h = VIEW_H;
    let body = match &st.clips {
        Some(_) if list.is_empty() && !st.query.trim().is_empty() => col()
            .w_full()
            .h(area_h)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::label(
                format!("No matches for “{}”", st.query.trim()),
                text::BODY,
                s.ink_dim,
            )),
        Some(clips) if !list.is_empty() => {
            // Where the list is going (the scroll's target): each row placed by its own index
            // from there and keyed by its entry, so a scroll moves every row on the render
            // thread with its spring (the UI thread steps no frames: a glide stepped there
            // stuck, then jumped). A screen of rows
            // above and below is kept (clipped), so rows slide in rather than appear.
            let px = st.glide.target.clamp(0.0, max_scroll(list.len()));
            let first = (px / STRIDE).floor() as usize;
            let row_w = rows_w(list.len());
            let from = first.saturating_sub(ROWS);
            let rows = list
                .iter()
                .enumerate()
                .skip(from)
                .take(3 * ROWS + 1)
                .map(|(pos, &i)| {
                    // The place glides on the scroll's spring; inside, the row keeps the kit's
                    // quick highlight (one motion for both made the old highlight linger).
                    el().key(format!("at-{}", clips[i].id()))
                        .layer()
                        .w_full()
                        .h(ROW_H)
                        .at(0.0, pos as f32 * STRIDE - px)
                        .glide(k::scroll_motion())
                        .child(clip_row_core(s, &clips[i], pos, pos == st.selected, row_w))
                });
            let shown = list.len().min(ROWS);
            let mut area = row()
                .w(LIST_W)
                .gap(tok::S)
                .child(el().grow().h(shown as f32 * STRIDE).clip().children(rows));
            let n = list.len();
            if n > ROWS {
                // A slim bar on a faint track, in a wide grab area: press to jump, drag along.
                let at = st.glide.target / max_scroll(n).max(1.0);
                let thumb = (VIEW_H * ROWS as f32 / n as f32).clamp(40.0, VIEW_H);
                let y = (VIEW_H - thumb) * at.clamp(0.0, 1.0);
                let held = st.dragging;
                area = area.child(
                    el().w(BAR_W)
                        .h(area_h)
                        .center_cross()
                        .child(
                            el().w(6.0)
                                .h(VIEW_H)
                                .radius(tok::FULL)
                                .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
                                .child(
                                    el().key("thumb")
                                        .w(6.0)
                                        .h(thumb)
                                        .at(0.0, y)
                                        .glide(k::scroll_motion())
                                        .radius(tok::FULL)
                                        .fill(rgba(s.ink.scale_alpha(
                                            if held { 0.5 } else { 0.24 } * s.opacity,
                                        ))),
                                ),
                        )
                        .drag_down()
                        .on_drag(move |o: &mut k::Outbox, f| {
                            if !held {
                                o.messages.push(msg(Message::BarPress));
                            }
                            o.messages.push(msg(Message::BarMove(f)));
                        })
                        .on_drag_end(send(msg(Message::BarRelease))),
                );
            }
            let area = area
                .on_leave(send(msg(Message::LeaveRows)))
                // A wheel notch glides 1.5 rows; a touchpad moves by its own pixels (as
                // `view`: treating its many small steps as notches flew through the list).
                .on_scroll(move |o, w| {
                    o.messages.push(msg(match w {
                        kestrel_ui::Wheel::Lines(y) => Message::Scroll(y * STRIDE * 1.5, true),
                        kestrel_ui::Wheel::Pixels(y) => Message::Scroll(y, false),
                    }));
                });
            row()
                .w_full()
                .h(area_h)
                .gap(PAD)
                .child(area)
                .child(preview_core(s, st))
        }
        // Nothing (yet): the list's space stays, empty.
        _ => el().w_full().h(area_h),
    };
    col().w_full().padding(PAD, PAD).gap(tok::L).children(
        [("header", header), ("field", field), ("body", body)]
            .into_iter()
            .map(|(key, e)| section(e, key)),
    )
}

/// `preview_pane` on the core.
fn preview_core(s: Scheme, st: &State) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{col, el, row};
    let msg = |m: Message| crate::app::Message::Panel(crate::panels::Message::Clipboard(m));
    let Some(c) = selected_clip(st) else {
        return el().grow();
    };
    let (pw, ph) = preview_size();
    let body = if c.is_image() {
        let pic = c
            .thumb
            .as_ref()
            .and_then(|t| ui::fitted_file_ready(t, pw - 24.0, ph - 24.0).flatten());
        let inner = match pic {
            Some((p, w, ht)) => kestrel_ui::image(p).size(w, ht).opacity(s.opacity),
            None => k::icon(Icon::Image, tok::ICON_XXL, s.ink_faint),
        };
        el().w_full().grow().center().child(inner)
    } else {
        let full = st
            .preview
            .as_ref()
            .filter(|(id, _)| id == c.id())
            .map_or(c.preview.as_str(), |(_, t)| t.as_str());
        let shown: String = full.chars().take(3000).collect();
        el().w_full().grow().scroll(ph).child(
            el().key("text")
                .w_full()
                .padding(tok::L, tok::L)
                .glide(k::scroll_motion())
                .child(k::paragraph(
                    shown,
                    text::BODY,
                    s.ink,
                    pw - 2.0 * tok::L,
                    1.45,
                )),
        )
    }
    .radius(tok::R_CARD())
    .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)));
    let info = if c.is_image() {
        c.image_info()
    } else {
        c.text_info()
    };
    let pos = st.selected;
    let button = |name: &'static str, primary: bool, m: Message| {
        k::pill(
            s,
            k::label_w(
                name,
                text::SMALL,
                if primary { s.on_accent } else { s.ink },
                theme::MEDIUM,
            ),
            if primary { Kind::Primary } else { Kind::Tonal },
        )
        .on_press(send(msg(m)))
    };
    // What it is offers what it can do: a link opens, a path opens or shows its folder. Those,
    // Pin and Delete are round icon buttons; Copy and Paste keep their words (macOS's sheets: the
    // actions named, the rest as symbols). Six worded pills did not fit beside the preview: a
    // path's "Paste" was cut off at the panel's edge (a screenshot 2026-12-01).
    let acts: Vec<(Icon, Message)> = if c.is_image() {
        Vec::new()
    } else {
        match kind_of(&c.preview) {
            Copied::Link(url) => vec![(Icon::Globe, Message::Open(url))],
            Copied::Path(p) => {
                let folder = std::path::Path::new(&p)
                    .parent()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                vec![
                    (Icon::File, Message::Open(p)),
                    (Icon::Folder, Message::Open(folder)),
                ]
            }
            Copied::Other => Vec::new(),
        }
    };
    let round = |i: Icon, m: Message| k::icon_button(s, i, send(msg(m)));
    let foot = row()
        .w_full()
        .gap(tok::S)
        .center_cross()
        .child(el().grow().child(k::label(info, text::CAPTION, s.ink_dim)))
        .children(acts.into_iter().map(|(i, m)| round(i, m)))
        .child(round(
            if c.pin.is_some() {
                Icon::PinOff
            } else {
                Icon::Pin
            },
            Message::Pin(pos),
        ))
        .child(round(Icon::Trash, Message::Delete(pos)))
        .child(button("Copy", false, Message::CopyOnly(pos)))
        .child(button("Paste", true, Message::Copy(pos)));
    col().grow().h_full().gap(tok::L).child(body).child(foot)
}

/// `clip_row` on the core, `row_w` wide.
fn clip_row_core(
    s: Scheme,
    c: &Clip,
    pos: usize,
    selected: bool,
    row_w: f32,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let msg = |m: Message| crate::app::Message::Panel(crate::panels::Message::Clipboard(m));
    let thumb = match (&c.thumb, c.is_image()) {
        (Some(t), _) => Some(
            ui::fitted_file_ready(t, THUMB_W, THUMB_H)
                .flatten()
                .map_or_else(
                    || {
                        el().size(THUMB_W, THUMB_H).center().child(k::icon(
                            Icon::Image,
                            tok::ICON_M,
                            s.ink_faint,
                        ))
                    },
                    |(p, w, ht)| {
                        el().size(THUMB_W, THUMB_H)
                            .center()
                            .child(kestrel_ui::image(p).size(w, ht).opacity(s.opacity))
                    },
                ),
        ),
        (None, true) => Some(el().size(THUMB_W, THUMB_H).center().child(k::icon(
            Icon::Image,
            tok::ICON_M,
            s.ink_faint,
        ))),
        (None, false) => None,
    };
    // The words' room in the row as laid out below: its sides, the remove button and the gap
    // before it, and the picture and the pin beside them (it was the list's width less older
    // numbers, 24 px wider than the row, so a long line ran under the remove button).
    let text_w = row_w
        - 2.0 * tok::XL
        - tok::L
        - tok::H_SMALL
        - if thumb.is_some() {
            THUMB_W + tok::L
        } else {
            0.0
        }
        - if c.pin.is_some() {
            tok::ICON_S + tok::L
        } else {
            0.0
        };
    let words = if c.is_image() {
        col()
            .gap(tok::XXS)
            .child(k::label_w("Image", text::BODY, s.ink, theme::MEDIUM))
            .child(k::label(c.image_info(), text::CAPTION, s.ink_dim))
    } else {
        let flat = c.preview.split_whitespace().collect::<Vec<_>>().join(" ");
        col()
            .gap(tok::XXS)
            .child(k::label(
                ui::fit(&flat, text::BODY, text_w),
                text::BODY,
                s.ink,
            ))
            .child(k::label(c.text_info(), text::CAPTION, s.ink_dim))
    };
    let mut content = row().grow().gap(tok::L).center_cross();
    if let Some(th) = thumb {
        content = content.child(th);
    }
    content = content.child(words);
    if c.pin.is_some() {
        content = content.child(k::icon(Icon::Pin, tok::ICON_S, s.ink_dim));
    }
    // Remove: only on the selected row, so the list stays calm.
    let delete = if selected {
        k::kind(
            el().padding(tok::S, tok::S)
                .radius(tok::FULL)
                .child(k::icon(Icon::X, tok::ICON, s.ink_dim)),
            s,
            Kind::Ghost,
        )
        .on_press(send(msg(Message::Delete(pos))))
    } else {
        el().w(tok::H_SMALL)
    };
    k::kind(
        row()
            .key(c.id().to_string())
            .w_full()
            .h(ROW_H)
            .padding(tok::XL, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .radius(ROW_H / 2.0)
            .child(content)
            .child(delete),
        s,
        if selected { Kind::Chosen } else { Kind::Ghost },
    )
    .on_hover(send(msg(Message::Hover(pos))))
    .on_press(send(msg(Message::Copy(pos))))
}
