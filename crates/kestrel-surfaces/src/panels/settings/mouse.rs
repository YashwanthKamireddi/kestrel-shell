//! Settings › Mouse and touchpad, in named groups: Mouse, Touchpad (Hyprland's input
//! options) and the speed of each pointing device.

#![deny(clippy::disallowed_methods)]

use super::*;

/// "logitech-m185-usb-optical-mouse" as "Logitech M185 USB Optical Mouse"; a
/// touchpad as "Touchpad".
pub(super) fn device_name(n: &str) -> String {
    if n.ends_with("touchpad") {
        return "Touchpad".into();
    }
    n.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            // Model numbers and USB in capitals ("M185"), words capitalised.
            if w == "usb" || w.chars().any(|c| c.is_ascii_digit()) {
                return w.to_uppercase();
            }
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The page.
pub(super) fn mouse_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{group, hypr_row, row_of, slider_row};
    let s = cx.scheme;
    if let Some(why) = super::kit::hypr_absent(st, s) {
        return vec![why];
    }
    let global = st
        .hypr
        .get("input:sensitivity")
        .map_or(0.0, crate::hypr_settings::Value::as_num);
    let devices = st
        .pointers
        .iter()
        .map(|name| {
            let now = st
                .device_speeds
                .iter()
                .find(|d| d.name == *name)
                .map_or(global, |d| d.sensitivity);
            let (n1, n2) = (name.clone(), name.clone());
            row_of(
                s,
                &device_name(name),
                None,
                slider_row(
                    s,
                    ((now + 1.0) / 2.0).clamp(0.0, 1.0),
                    crate::ui::fmt::signed(now, 2).as_str().to_string(),
                    move |t| {
                        let v = ((t * 2.0 - 1.0) / 0.05).round() * 0.05;
                        Message::DeviceSpeed(n1.clone(), v.clamp(-1.0, 1.0), false)
                    },
                    Some(Message::DeviceSpeed(n2, now, true)),
                ),
            )
        })
        .collect();
    [
        group(
            s,
            Some("Mouse"),
            crate::hypr_settings::MOUSE
                .iter()
                .map(|o| hypr_row(st, cx, *o))
                .collect(),
        ),
        // Only with a touchpad (Hyprland lists it among the pointing devices).
        st.pointers
            .iter()
            .any(|p| p.ends_with("touchpad"))
            .then(|| {
                group(
                    s,
                    Some("Touchpad"),
                    crate::hypr_settings::TOUCHPAD
                        .iter()
                        .map(|o| hypr_row(st, cx, *o))
                        .collect(),
                )
            })
            .flatten(),
        group(s, Some("Speed of each device"), devices),
    ]
    .into_iter()
    .flatten()
    .collect()
}
