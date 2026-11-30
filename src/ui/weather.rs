//! The weather's icons and colours: the condition's glyph and tint, the sky behind it, and a
//! temperature's colour.

use super::*;

/// The icon for a weather condition (WMO code).
pub fn weather_icon(w: &crate::services::web::Weather) -> Icon {
    weather_icon_for(w.code, w.is_day)
}

/// The icon for WMO code `code`, by day or night (for forecasts).
pub fn weather_icon_for(code: u32, day: bool) -> Icon {
    match code {
        0 | 1 if day => Icon::Sun,
        0 | 1 => Icon::Moon,
        2 if day => Icon::CloudSun,
        2 => Icon::CloudMoon,
        3 => Icon::Cloud,
        45 | 48 => Icon::CloudFog,
        51..=57 => Icon::CloudDrizzle,
        61..=67 | 80..=82 => Icon::CloudRain,
        71..=77 | 85 | 86 => Icon::CloudSnow,
        95..=99 => Icon::CloudLightning,
        _ => Icon::Cloud,
    }
}

/// The illustrated icon (Meteocons fill, MIT: assets/weather) for WMO code `code`, by day or
/// night, as Open-Meteo reports it.
fn meteocon(code: u32, day: bool) -> (&'static str, &'static [u8]) {
    macro_rules! svg {
        ($n:literal) => {
            (
                $n,
                include_bytes!(concat!("../../assets/weather/", $n, ".svg")).as_slice(),
            )
        };
    }
    match (code, day) {
        (0, true) => svg!("clear-day"),
        (0, false) => svg!("clear-night"),
        (1, true) => svg!("mostly-clear-day"),
        (1, false) => svg!("mostly-clear-night"),
        (2, true) => svg!("partly-cloudy-day"),
        (2, false) => svg!("partly-cloudy-night"),
        (3, true) => svg!("overcast-day"),
        (3, false) => svg!("overcast-night"),
        (45 | 48, true) => svg!("fog-day"),
        (45 | 48, false) => svg!("fog-night"),
        (51..=55, _) => svg!("drizzle"),
        (56 | 57 | 66 | 67, _) => svg!("sleet"),
        (61..=65, _) => svg!("rain"),
        (71..=77, _) => svg!("snow"),
        (80..=82, true) => svg!("partly-cloudy-day-rain"),
        (80..=82, false) => svg!("partly-cloudy-night-rain"),
        (85 | 86, true) => svg!("partly-cloudy-day-snow"),
        (85 | 86, false) => svg!("partly-cloudy-night-snow"),
        (95, true) => svg!("thunderstorms-day-rain"),
        (95, false) => svg!("thunderstorms-night-rain"),
        (96..=99, true) => svg!("thunderstorms-day-hail"),
        (96..=99, false) => svg!("thunderstorms-night-hail"),
        _ => svg!("cloudy"),
    }
}

/// The weather's illustrated icon at `size` logical px: drawn once per icon and size, then
/// kept (`warm_weather` draws a forecast's ahead of time, off the UI thread).
pub fn weather_picture(code: u32, day: bool, size: f32) -> Option<crate::ui::Picture> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    type Kept = Mutex<HashMap<(&'static str, u32), Option<crate::ui::Picture>>>;
    static DRAWN: LazyLock<Kept> = LazyLock::new(Default::default);
    let (name, data) = meteocon(code, day);
    let key = (name, size.to_bits());
    if let Some(hit) = DRAWN.lock().ok()?.get(&key) {
        return hit.clone();
    }
    let made = crate::ui::svg_data(data, size);
    DRAWN.lock().ok()?.insert(key, made.clone());
    made
}

/// Every icon `w` shows, drawn ahead of time at the sizes the bar and the panel use.
pub fn warm_weather(w: &crate::services::web::Weather, sizes: &[f32]) {
    let codes = std::iter::once((w.code, w.is_day))
        .chain(w.hours.iter().map(|&(_, _, c, day)| (c, day)))
        .chain(w.days.iter().map(|d| (d.1, true)));
    for (code, day) in codes {
        for &size in sizes {
            let _ = weather_picture(code, day, size);
        }
    }
}

/// `weather_tint` for WMO code `code`, by day or night (for forecasts).
pub fn weather_tint_for(code: u32, day: bool) -> Color {
    let rgb = |r, g, b| Color::from_rgb8(r, g, b);
    match code {
        0 | 1 if day => rgb(0xFF, 0xC2, 0x4D),
        0 | 1 => rgb(0xC8, 0xC4, 0xFF),
        2 if day => rgb(0xFF, 0xD7, 0x8A),
        2 => rgb(0xC5, 0xCC, 0xE8),
        45 | 48 | 3 => rgb(0xB8, 0xC0, 0xCC),
        51..=67 | 80..=82 => rgb(0x7C, 0xB8, 0xFF),
        71..=77 | 85 | 86 => rgb(0xE6, 0xF2, 0xFF),
        95..=99 => rgb(0xB9, 0x9C, 0xFF),
        _ => rgb(0xB8, 0xC0, 0xCC),
    }
}

/// Temperature as a colour: cool blue, mild white, warm amber, hot orange.
pub fn temperature_tint(c: f32) -> Color {
    let rgb = |r, g, b| Color::from_rgb8(r, g, b);
    match c {
        t if t < 12.0 => rgb(0x8E, 0xC5, 0xFF),
        t if t < 22.0 => rgb(0xD8, 0xF0, 0xFF),
        t if t < 30.0 => rgb(0xFF, 0xD0, 0x80),
        _ => rgb(0xFF, 0x9A, 0x6B),
    }
}
