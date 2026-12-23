//! Settings › Sound: preferences only (DESIGN-SYSTEM §9 rule 7). The devices, their levels and
//! what is heard, a Bluetooth output's modes and every app's own level are the Desk's Sound
//! page's (one › row away); here stay the tests, the volume keys and the alerts (the QA audit of
//! 2026-12-15: 17 rows to 8).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::core::View;
use crate::ui::fmt;

/// How long the microphone test records, in seconds: its button says it and `Message::MicTest`
/// records it (one number for both).
pub(super) const MIC_TEST_SECS: u32 = 3;

/// The page: Devices (the Desk's Sound page, the tests), Volume keys, Alerts.
pub(super) fn sound_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, link_row, row_of, under_way};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let mut devices = vec![
        link_row(
            s,
            "Devices and apps",
            Message::Desk(crate::panels::desk::DeskPage::Sound),
        ),
        row_of(
            s,
            "Test speakers",
            None,
            if st.speaker_test {
                under_way(s, "Playing…")
            } else {
                button(s, "Play", Kind::Ghost, Message::SpeakerTest)
            },
        ),
    ];
    if cx.audio.source().is_some() {
        devices.push(row_of(
            s,
            "Test microphone",
            None,
            match st.mic_test {
                1 => under_way(s, "Recording…"),
                2 => under_way(s, "Playing back…"),
                _ => button(
                    s,
                    &format!(
                        "Record {}",
                        fmt::span(std::time::Duration::from_secs(u64::from(MIC_TEST_SECS)))
                            .as_str()
                    ),
                    Kind::Ghost,
                    Message::MicTest,
                ),
            },
        ));
    }
    let (table, _) = super::SOUND_KEYS;
    let live = super::schema::live(cx);
    let mut alerts = super::schema::row_with(
        st,
        s,
        &live,
        table,
        "alerts",
        Some(button(s, "Play", Kind::Ghost, Message::AlertPlay)),
    );
    alerts.extend(super::schema::row(st, s, &live, table, "screenshot"));
    [
        group(s, Some("Devices"), devices),
        group(
            s,
            Some("Volume keys"),
            super::schema::rows(st, cx, (table, &["step", "max", "feedback"])),
        ),
        group(s, Some("Alerts"), alerts),
    ]
    .into_iter()
    .flatten()
    .collect()
}
