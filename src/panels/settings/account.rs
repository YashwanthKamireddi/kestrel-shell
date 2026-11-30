//! Settings › account: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// The account picture's size on the page.
pub(super) const FACE: f32 = 56.0;

/// The account picture: `~/.face` (what login screens, lock screens and GTK read).
pub(super) fn face_path() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".face"))
}

/// Makes `src` the account picture: a centred square, 256 px, as PNG at ~/.face.
pub(super) fn set_face(src: &std::path::Path) -> Result<(), String> {
    let img = ::image::open(src).map_err(|e| e.to_string())?;
    let side = img.width().min(img.height());
    let sq = img.crop_imm(
        (img.width() - side) / 2,
        (img.height() - side) / 2,
        side,
        side,
    );
    let small = sq.resize_exact(256, 256, ::image::imageops::FilterType::Lanczos3);
    let out = face_path().ok_or("no home folder")?;
    // Written whole: login and lock screens read it.
    let mut png = std::io::Cursor::new(Vec::new());
    small
        .write_to(&mut png, ::image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    crate::services::files::write_atomic(&out, png.get_ref()).map_err(|e| e.to_string())?;
    ui::forget_picture(&out);
    Ok(())
}

/// The page on kestrel's own core.
pub(super) fn account_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, field_focus, group, rounded_picture, row_of, send, value_row};
    use crate::ui::core::{icon, label, label_w};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let Some((login, full, admin)) = &st.account else {
        return Vec::new();
    };
    let shown = if full.is_empty() {
        login.clone()
    } else {
        full.clone()
    };
    let name_control = match &st.full_name {
        Some(t) => field_focus(
            s,
            "Full name",
            t,
            |t| Message::FullName(Some(t)),
            Some(Message::FullNameSubmit),
            false,
        ),
        None => button_ink(s, &shown, s.ink, Message::FullName(Some(full.clone()))),
    };
    // The picture (round) or the person icon; a click chooses a new one.
    let face = face_path()
        .filter(|p| p.exists())
        .and_then(|p| rounded_picture(&p, FACE, FACE, FACE / 2.0))
        .unwrap_or_else(|| {
            el().size(FACE, FACE)
                .center()
                .child(icon(Icon::User, tok::ICON_HERO, s.ink_dim))
        });
    let head = row()
        .padding(tok::XS, tok::XS)
        .gap(tok::L)
        .center_cross()
        .child(
            crate::ui::core::kind(
                el().radius(tok::FULL).child(face),
                s,
                crate::ui::control::Kind::Ghost,
            )
            .on_press(send(Message::PickPicture)),
        )
        .child(
            col()
                .gap(tok::XXS)
                .child(label_w(shown.clone(), text::BODY, s.ink, theme::SEMIBOLD))
                .child(label(
                    if *admin {
                        "Administrator"
                    } else {
                        "Standard user"
                    },
                    text::SMALL,
                    s.ink_dim,
                )),
        );
    let mut out = vec![head];
    out.extend(group(
        s,
        None,
        vec![
            row_of(s, "Full name", None, name_control),
            value_row(s, "User name", login.clone()),
            row_of(
                s,
                "Password",
                None,
                button_ink(
                    s,
                    "Change…",
                    s.ink,
                    Message::Batch(vec![
                        Message::InTerminal(
                            "sh -c 'passwd; echo; read -p \"Press Enter to close.\" _'",
                            "Password",
                        ),
                        Message::Close,
                    ]),
                ),
            ),
        ],
    ));
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
