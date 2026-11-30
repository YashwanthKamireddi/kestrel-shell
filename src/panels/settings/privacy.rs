//! Settings › privacy: its page.

use super::*;

pub(super) async fn gsettings_privacy(key: &'static str, value: crate::services::gsettings::Set) {
    if let Err(e) = crate::services::gsettings::set("org.gnome.desktop.privacy", key, value).await {
        log::warn!("{e}");
    }
}

/// The page on kestrel's own core.
pub(super) fn privacy_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, group, row_of, segments, switch, value_row};
    use crate::ui::core::label;
    let s = cx.scheme;
    let Some((lock, remember, days)) = st.privacy else {
        return Vec::new();
    };
    let mut out = Vec::new();
    {
        let mut rows = Vec::new();
        let now = |device: &'static str, apps: &[String]| {
            if apps.is_empty() {
                None
            } else {
                value_row(s, device, format!("{} (now)", apps.join(", ")))
            }
        };
        rows.push(now("Camera", cx.camera_apps));
        rows.push(now("Microphone", &cx.audio.recording));
        for (d, n, t) in cx.privacy_recent {
            let what = if *d == crate::ui::Icon::Video {
                "Camera"
            } else {
                "Microphone"
            };
            rows.push(value_row(
                s,
                what,
                format!("{n} · {}", crate::panels::privacy::ago(*t)),
            ));
        }
        if rows.iter().all(Option::is_none) {
            rows = vec![value_row(
                s,
                "Camera and microphone",
                "Not used in the last 10 minutes".into(),
            )];
        }
        out.extend(group(s, Some("Camera and microphone"), rows));
    }
    if let Some(on) = lock {
        out.extend(group(
            s,
            Some("Screen lock"),
            vec![row_of(
                s,
                "Lock when the laptop sleeps",
                None,
                switch(s, on, "lock-sleep", Message::LockOnSleep(!on)),
            )],
        ));
    }
    let clear = |which: u8, what: &'static str| {
        let armed = st.clear_armed == Some(which);
        button_ink(
            s,
            if armed { "Clear?" } else { what },
            if armed { s.bad } else { s.ink },
            Message::Clear(which),
        )
    };
    let mut recent = vec![row_of(
        s,
        "Remember files used",
        None,
        switch(s, remember, "remember", Message::RememberRecent(!remember)),
    )];
    if remember {
        let opts: Vec<(&str, bool, Message)> = [
            ("7 days", 7),
            ("30 days", 30),
            ("A year", 365),
            ("Always", -1),
        ]
        .into_iter()
        .map(|(n, d)| (n, days == d, Message::RecentDays(d)))
        .collect();
        recent.push(row_of(s, "Keep them for", None, segments(s, &opts)));
    }
    recent.push(row_of(s, "Files used", None, clear(0, "Clear")));
    out.extend(group(s, Some("Recent files"), recent));
    out.extend(group(
        s,
        Some("Clipboard"),
        vec![row_of(s, "Clipboard history", None, clear(1, "Clear"))],
    ));
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
