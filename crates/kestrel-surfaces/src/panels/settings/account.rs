//! Settings › Account: the user's picture, full name, user name and account type, and the
//! password.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, View, rgba};
use crate::ui::{Kit, Shape};

/// The account picture's size on the page: a large well's (a `TitleL` icon and `Related`
/// round it), so it sits in a two-line row as a mark does.
pub(super) const FACE: f32 = 40.0;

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

/// The page: User (the picture, pressed to choose another; the full name, pressed to type a
/// new one; the user name and the account type; the password, changed in the terminal).
pub(super) fn account_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, field_focus, group, line, rounded_picture, row_of, send, value_row};
    let s = cx.scheme;
    let Some((login, full, admin)) = &st.account else {
        // Being read (said, never a blank page); a search leaves it out.
        return if super::view::searching() {
            Vec::new()
        } else {
            vec![super::kit::empty(s, Icon::User)]
        };
    };
    let shown = if full.is_empty() {
        login.clone()
    } else {
        full.clone()
    };
    let name_control = match st.full_name() {
        Some(t) => field_focus(
            s,
            "Full name",
            t,
            |t| Message::FullName(Some(t)),
            Some(Message::FullNameSubmit),
            false,
        ),
        None => button(
            s,
            &shown,
            Kind::Ghost,
            Message::FullName(Some(full.clone())),
        ),
    };
    // The picture (round), or the person's glyph in a round well of its size.
    let face = face_path()
        .filter(|p| p.exists())
        .and_then(|p| rounded_picture(&p, FACE, FACE, FACE / 2.0))
        .unwrap_or_else(|| {
            ui::row(Space::None)
                .inset(Space::Related, Space::Related)
                .shaped(Shape::Pill)
                .fill(rgba(Mark::Off.color(s)))
                .child(ui::icon(s, Icon::User, Role::TitleL, Ink::Secondary))
        });
    let picture = super::view::matches("Picture").then(|| {
        line(Height::Row2)
            .child(kestrel_ui::el().grow().child(ui::text_cut(
                s,
                "Picture",
                Role::Body,
                Ink::Primary,
            )))
            .child(
                k::kind(
                    ui::row(Space::None).shaped(Shape::Pill).child(face),
                    s,
                    Kind::Ghost,
                )
                .on_press(send(Message::PickPicture)),
            )
    });
    let kind = if *admin {
        "Administrator"
    } else {
        "Standard user"
    };
    group(
        s,
        Some("User"),
        vec![
            picture,
            row_of(s, "Full name", None, name_control),
            value_row(s, "User name", login.clone()),
            value_row(s, "Account type", kind.into()),
            row_of(
                s,
                "Password",
                None,
                button(
                    s,
                    "Change…",
                    Kind::Ghost,
                    Message::Batch(vec![
                        Message::InTerminal(
                            "sh -c 'passwd; echo; read -r -p \"Done.\" _'",
                            "Password",
                        ),
                        Message::Close,
                    ]),
                ),
            ),
        ],
    )
    .into_iter()
    .collect()
}
