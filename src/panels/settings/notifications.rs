//! Settings › notifications: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// The page on kestrel's own core.
pub(super) fn notifications_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{dropdown_text, group, plain_row, row_of, segments, send, switch};
    use crate::ui::control::Kind;
    use crate::ui::core::{app_icon, icon, kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let c = &cx.config;
    let quiet = c
        .quiet_from
        .clone()
        .filter(|t| !t.is_empty())
        .zip(c.quiet_to.clone().filter(|t| !t.is_empty()));
    let mut dnd_rows = vec![
        row_of(
            s,
            "Do not disturb",
            None,
            switch(s, cx.dnd, "dnd", Message::Change(crate::app::Change::Dnd)),
        ),
        row_of(
            s,
            "Quiet hours",
            None,
            switch(
                s,
                quiet.is_some(),
                "quiet",
                Message::Quiet(if quiet.is_some() {
                    None
                } else {
                    Some(("22:00".into(), "07:00".into()))
                }),
            ),
        ),
    ];
    if let Some((from, to)) = &quiet {
        for (which, name, now) in [(0u8, "From", from), (1u8, "Until", to)] {
            let open = st.quiet_open == Some(which);
            dnd_rows.push(row_of(
                s,
                name,
                None,
                dropdown_text(
                    s,
                    now.clone(),
                    open,
                    Message::QuietOpen((!open).then_some(which)),
                ),
            ));
            if open {
                // Every half hour of the day, a few per line.
                let times: Vec<String> = (0..48)
                    .map(|h| format!("{:02}:{:02}", h / 2, (h % 2) * 30))
                    .collect();
                let mut grid = col().w_full().gap(tok::XXS);
                for chunk in times.chunks(6) {
                    grid =
                        grid.child(row().w_full().gap(tok::XXS).children(chunk.iter().map(|t| {
                            let on = t == now;
                            let pick = if which == 0 {
                                (t.clone(), to.clone())
                            } else {
                                (from.clone(), t.clone())
                            };
                            kind(
                                row()
                                    .key(t.clone())
                                    .grow()
                                    .padding(tok::NONE, tok::S)
                                    .center()
                                    .radius(tok::FULL)
                                    .child(label(t.clone(), text::SMALL, s.ink)),
                                s,
                                if on { Kind::Chosen } else { Kind::Ghost },
                            )
                            .on_press(send(Message::Quiet(Some(pick))))
                        })));
                }
                dnd_rows.push(Some(el().w_full().padding(tok::L, tok::XS).child(grid)));
            }
        }
    }
    let dnd = group(s, None, dnd_rows);
    let rules = &cx.config.notifications;
    let banner_opts: Vec<(&str, bool, Message)> = [("Short", 3i64), ("Normal", 5), ("Long", 10)]
        .into_iter()
        .map(|(l, secs)| {
            (
                l,
                rules.banner == secs as u64,
                Message::NotifyOpt("banner", secs.into()),
            )
        })
        .collect();
    let banners = group(
        s,
        None,
        vec![
            row_of(
                s,
                "Sound",
                None,
                switch(
                    s,
                    rules.sound,
                    "sound",
                    Message::NotifyOpt("sound", (!rules.sound).into()),
                ),
            ),
            row_of(s, "Banner time", None, segments(s, &banner_opts)),
            row_of(
                s,
                "Urgent ones in Do not disturb",
                None,
                switch(
                    s,
                    rules.urgent_in_dnd,
                    "urgent",
                    Message::NotifyOpt("urgent_in_dnd", (!rules.urgent_in_dnd).into()),
                ),
            ),
            row_of(
                s,
                "Quiet while sharing the screen",
                Some("Banners wait in the list while the screen is shared, recorded or mirrored"),
                switch(
                    s,
                    rules.quiet_while_sharing,
                    "sharing",
                    Message::NotifyOpt("quiet_while_sharing", (!rules.quiet_while_sharing).into()),
                ),
            ),
            row_of(
                s,
                "Disk space and failed services",
                Some("Tells when a disk is nearly full or one of your services stops"),
                switch(
                    s,
                    rules.health,
                    "health",
                    Message::NotifyOpt("health", (!rules.health).into()),
                ),
            ),
        ],
    );
    // Each kind of pop-up on or off (a reply to something just done always shows).
    let pop_rows = crate::app::PopUp::CHOICES
        .iter()
        .map(|&(_, id, name)| {
            let on = !rules.pop_ups_off.iter().any(|k| k == id);
            row_of(s, name, None, switch(s, on, id, Message::PopUp(id, !on)))
        })
        .collect();
    let pop_ups = group(s, Some("Pop-ups"), pop_rows);
    let apps = crate::state::get(|st| st.notifiers.clone());
    let rows = apps
        .into_iter()
        .filter(|name| matches(name) || matches("notifications"))
        .map(|name| {
            let now = if rules.muted.contains(&name) {
                2
            } else if rules.quiet.contains(&name) {
                1
            } else {
                0
            };
            let opts: Vec<(&str, bool, Message)> = [("Show", 0u8), ("Quiet", 1), ("Off", 2)]
                .into_iter()
                .map(|(l, r)| (l, now == r, Message::NotifyRule(name.clone(), r)))
                .collect();
            // An app's sound on/off (only for apps whose banners show, with sounds on); the
            // same space otherwise, so the rows line up.
            let sound = if now != 0 || !rules.sound {
                el().w(tok::ICON + 2.0 * tok::S)
            } else {
                let on = !rules.silent.contains(&name);
                kind(
                    el().padding(tok::S, tok::S).radius(tok::FULL).child(icon(
                        if on { Icon::Volume2 } else { Icon::VolumeX },
                        tok::ICON,
                        if on { s.ink } else { s.ink_dim },
                    )),
                    s,
                    Kind::Ghost,
                )
                .on_press(send(Message::NotifySilent(name.clone(), !on)))
            };
            Some(
                plain_row(
                    row()
                        .w_full()
                        .gap(tok::L)
                        .center_cross()
                        .child(app_icon(s, &name, super::NOTIFIER_ICON, Icon::Bell))
                        .child(el().grow().child(label(name.clone(), text::BODY, s.ink)))
                        .child(sound)
                        .child(segments(s, &opts)),
                    46.0,
                )
                .key(name),
            )
        })
        .collect();
    [dnd, banners, pop_ups, group(s, Some("Apps"), rows)]
        .into_iter()
        .flatten()
        .collect()
}
