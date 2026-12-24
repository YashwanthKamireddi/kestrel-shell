//! The System page: the machine at a glance and what uses it, the bar's system monitor's door
//! (macOS's Activity Monitor and Windows 11's Task Manager in one page, as iStat Menus' and
//! Stats' menu-bar pop-ups are: their readings over their recent history, then the top apps).
//! Four readings two to a line, each its name, its figure and its last two minutes as columns
//! (`ui::core::columns`, from the system service's history, one reading every 3 s); then the
//! disks, the network and the temperatures; then the apps using the machine most, by their
//! names and icons (`services::system::AppUse`: a browser's helpers are one Brave, a build is
//! one cargo), each with its share, its memory and End (asked once in its row, as every
//! destructive press). What slows the desktop down, when something does, comes first.
//!
//! Read every 1.5 s while the page shows (`app::route::subscription`), and once as it opens
//! (`shown`), from /proc and sysfs (`services::system::detail`); nothing while it is closed.

#![deny(clippy::disallowed_methods)]

use super::column::{end_slot, line, square, words};
use super::*;
use crate::services::system::{AppKind, AppUse, Detail, Why};
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::core::{self as k, View, send};
use crate::ui::{Kit, fmt};

/// How many apps the page lists (Activity Monitor's window shows about a dozen; a page under
/// the bar fits eight with the readings above).
const APPS: usize = 8;
/// A history column's width (a hair between): 40-odd columns across a half-width tile.
const COLUMN: f32 = tok::XS - tok::HAIR;
/// A reading's chart height.
const CHART_H: f32 = Height::Control.px();
/// An app's picture in its row's mark.
const ICON: f32 = tok::WELL;

pub(super) fn system_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let name = DeskPage::System.name().to_string();
    let Some(d) = &st.machine else {
        // Read in a moment as the page opens: the faint glyph alone (no loading words).
        return (name, None, ui::empty(s, DeskPage::System.icon()));
    };
    let up = ui::text(
        s,
        format!(
            "Up {}",
            fmt::span(std::time::Duration::from_secs(d.uptime)).as_str()
        ),
        Role::Caption,
        Ink::Tertiary,
    );
    let body = ui::sections(
        s,
        [
            slow(cx),
            Some(readings(d, cx)),
            ui::section(s, "Storage and network", None, parts(d, cx)),
            temperatures(d, cx),
            ui::section(
                s,
                "Apps",
                Some(ui::text(s, "By CPU", Role::Caption, Ink::Tertiary)),
                apps(st, d, cx),
            ),
        ],
    );
    (name, Some(up), body)
}

/// What slows the desktop down, while something does: its mark in the warning colour, its
/// name and why (the bar's stall item's words, `command::machine::why_slow`).
fn slow(cx: &Cx<'_>) -> Option<View> {
    let s = cx.scheme;
    let stall = cx.system.stall.as_ref()?;
    let glyph = match stall.why {
        Why::Memory(_) => Icon::MemoryStick,
        Why::Cpu(_) | Why::Holds(_) => Icon::Cpu,
    };
    Some(
        line(Height::Row2)
            .child(ui::Column::DESK.slot(Some(k::icon(
                glyph,
                Role::Body.icon(),
                Mark::Warn.color(s),
            ))))
            .child(words(
                s,
                stall.name.clone(),
                crate::panels::command::machine::why_slow(stall.why),
                Ink::Secondary,
            ))
            .key("slow"),
    )
}

/// The four readings, two to a line: CPU, memory, graphics, the CPU's heat.
fn readings(d: &Detail, cx: &Cx<'_>) -> View {
    let s = cx.scheme;
    let h = &cx.system.history;
    let room = super::column::INNER - 2.0 * Space::Inset.px();
    let w = ((room - Space::Group.px()) / 2.0).floor();
    let pct = |v: u8| f32::from(v) / 100.0;
    let bytes = |b: u64| fmt::bytes(b).as_str().to_string();
    let cpu = tile(
        s,
        w,
        "CPU",
        Ok(fmt::percent(d.load())),
        format!("{} cores", d.cores.len()),
        h.cpu.iter().map(|v| pct(*v)),
    );
    let mem = tile(
        s,
        w,
        "Memory",
        Ok(fmt::percent(d.mem.0 as f32 / d.mem.1.max(1) as f32 * 100.0)),
        format!("{} of {}", bytes(d.mem.0), bytes(d.mem.1)),
        h.mem.iter().map(|v| pct(*v)),
    );
    let gpu = tile(
        s,
        w,
        "Graphics",
        Ok(fmt::percent(d.gpu.map_or(0.0, |g| f32::from(g.busy)))),
        match d.gpu.and_then(|g| g.mhz) {
            Some(m) if m > 0 => fmt::amount(m as f32, 0, "MHz").as_str().to_string(),
            _ => String::new(),
        },
        h.gpu.iter().map(|v| pct(*v)),
    );
    let units = cx.config.weather_units;
    // No CPU package sensor (a virtual machine, a chip hwmon has no driver for): said in the
    // figure's place, its chart only its tracks.
    let heat = match d.temp {
        Some(t) => tile(
            s,
            w,
            "Heat",
            Ok(fmt::temperature(f32::from(t), units)),
            "CPU package".to_string(),
            h.temp.iter().map(|v| pct(*v)),
        ),
        None => tile(
            s,
            w,
            "Heat",
            Err("No CPU sensor"),
            String::new(),
            std::iter::empty(),
        ),
    };
    ui::stack(Space::Group)
        .w_full()
        .inset(Space::Inset, Space::Related)
        .child(ui::row(Space::Group).w_full().child(cpu).child(mem))
        .child(ui::row(Space::Group).w_full().child(gpu).child(heat))
        .key("readings")
}

/// One reading `w` wide: its name and its note on one line, its figure, its history.
#[expect(
    clippy::disallowed_methods,
    reason = "a tile is half the column; its chart fills it"
)]
fn tile(
    s: Scheme,
    w: f32,
    name: &str,
    figure: Result<ui::Figure, &'static str>,
    note: String,
    history: impl ExactSizeIterator<Item = f32>,
) -> View {
    let slots = ((w + tok::HAIR) / (COLUMN + tok::HAIR)).floor() as usize;
    let skip = history.len().saturating_sub(slots);
    let values: Vec<f32> = history.skip(skip).collect();
    ui::stack(Space::Tight)
        .w(w)
        .child(
            ui::row(Space::Related)
                .w_full()
                .center_cross()
                .child(kestrel_ui::el().grow().child(ui::text(
                    s,
                    name,
                    Role::Label,
                    Ink::Secondary,
                )))
                .child(ui::text_cut(s, note, Role::Caption, Ink::Tertiary)),
        )
        .child(match figure {
            Ok(f) => ui::figures(s, &f, Role::Title, Ink::Primary),
            Err(why) => ui::row(Space::None)
                .tall(Height::Small)
                .center_cross()
                .child(ui::text(s, why, Role::Body, Ink::Secondary)),
        })
        .child(k::columns(
            s,
            values.into_iter(),
            slots,
            COLUMN,
            CHART_H,
            Ink::Primary.color(s),
        ))
        .key(format!("tile-{name}"))
}

/// The disks (each as full as it is) and the drives' and network's traffic now.
fn parts(d: &Detail, cx: &Cx<'_>) -> Vec<View> {
    let s = cx.scheme;
    let bytes = |b: u64| fmt::bytes(b).as_str().to_string();
    let rate = |b: u64| fmt::byte_rate(b as f64).as_str().to_string();
    let mut rows: Vec<View> = d
        .disks
        .iter()
        .map(|disk| {
            let name = if disk.mount == "/" {
                "System disk".to_string()
            } else {
                disk.mount.clone()
            };
            let free = disk.total.saturating_sub(disk.used);
            line(Height::Row2)
                .child(super::column::lead_glyph(
                    s,
                    Icon::HardDrive,
                    Ink::Secondary,
                ))
                .child(words(
                    s,
                    name,
                    format!("{} free of {}", bytes(free), bytes(disk.total)),
                    Ink::Secondary,
                ))
                .child(end_slot(
                    super::column::VALUE_W,
                    ui::figures(
                        s,
                        &fmt::percent(disk.used as f32 / disk.total.max(1) as f32 * 100.0),
                        Role::Caption,
                        Ink::Secondary,
                    ),
                ))
                .key(format!("disk-{}", disk.mount))
        })
        .collect();
    rows.push(
        line(Height::Row2)
            .child(super::column::lead_glyph(s, Icon::Activity, Ink::Secondary))
            .child(words(
                s,
                "Disk activity",
                format!("Reading {} \u{b7} writing {}", rate(d.io.0), rate(d.io.1)),
                Ink::Secondary,
            ))
            .key("io"),
    );
    rows.push(
        line(Height::Row2)
            .child(super::column::lead_glyph(s, Icon::Network, Ink::Secondary))
            .child(words(
                s,
                "Network",
                format!("Down {} \u{b7} up {}", rate(d.net.0), rate(d.net.1)),
                Ink::Secondary,
            ))
            .key("net"),
    );
    rows
}

/// The temperatures worth naming, each its name over its figure, side by side (the Desk's
/// Today line's look).
fn temperatures(d: &Detail, cx: &Cx<'_>) -> Option<View> {
    let s = cx.scheme;
    // The CPU's is the Heat reading's, above.
    let named: Vec<_> = d.sensors.iter().filter(|t| t.name != "CPU").collect();
    if named.is_empty() {
        return None;
    }
    let units = cx.config.weather_units;
    let cells = named.into_iter().map(|t| {
        ui::stack(Space::None)
            .grow()
            .child(ui::text(s, t.name, Role::Label, Ink::Secondary))
            .child(ui::figures(
                s,
                &fmt::temperature(f32::from(t.celsius), units),
                Role::Body,
                Ink::Primary,
            ))
    });
    ui::section(
        s,
        "Temperatures",
        None,
        vec![
            ui::row(Space::Related)
                .w_full()
                .inset(Space::Inset, Space::None)
                .children(cells)
                .key("temps"),
        ],
    )
}

/// The apps using the machine most: each its icon, its name over its processes and memory, its
/// share of the machine, and End (asked once in its row) when it can be ended here.
fn apps(st: &State, d: &Detail, cx: &Cx<'_>) -> Vec<View> {
    let s = cx.scheme;
    d.apps
        .iter()
        .take(APPS)
        .map(|a| app_row(st, s, a))
        .collect()
}

fn app_row(st: &State, s: Scheme, a: &AppUse) -> View {
    let fallback = match a.kind {
        AppKind::App => Icon::AppWindow,
        AppKind::Command => Icon::Terminal,
        AppKind::Background => Icon::Server,
        AppKind::Kernel => Icon::Cpu,
    };
    let picture = k::app_picture(
        s,
        a.icon.as_ref().and_then(|p| ui::sharp_file(p, ICON)),
        ICON,
        fallback,
    );
    let asked = st.asked.is(&end_key(a.pid));
    let title = if asked {
        format!("End {}?", a.name)
    } else {
        a.name.clone()
    };
    let processes = match a.count {
        1 => "1 process".to_string(),
        n => format!("{n} processes"),
    };
    let sub = format!("{processes} \u{b7} {}", fmt::bytes(a.rss).as_str());
    let end = if a.endable {
        let ink = if asked {
            Mark::Bad.color(s)
        } else {
            Ink::Tertiary.color(s)
        };
        k::kind(
            square(Height::Control)
                .shaped(ui::Shape::Sized(Height::Control))
                .child(k::icon(Icon::X, Role::Body.icon(), ink)),
            s,
            crate::ui::control::Kind::Ghost,
        )
        .key("end")
        .on_press(send(wrap(Message::End(a.pid, a.name.clone()))))
    } else {
        square(Height::Control)
    };
    line(Height::Row2)
        .child(ui::Column::DESK.slot(Some(picture)))
        .child(words(s, title, sub, Ink::Secondary))
        .child(end_slot(
            super::column::VALUE_W,
            ui::figures(s, &share(a.cpu), Role::Body, Ink::Primary),
        ))
        .child(end)
        .key(format!("app-{}", a.pid))
}

/// What End asks under (`State::asked`): the app's process, so a press on another row asks
/// again.
pub(super) fn end_key(pid: u32) -> (String, String) {
    ("end".to_string(), pid.to_string())
}

/// A share of the machine as Activity Monitor writes it: a tenth of a percent while small ("0.4%":
/// on twelve cores most apps use under one), whole from ten.
fn share(v: f32) -> ui::Figure {
    if v < 9.95 {
        fmt::amount(v, 1, "%")
    } else {
        fmt::percent(v)
    }
}

/// Asked to open on the System page from outside (a bar item, a key): true when its first
/// reading is to be taken now (not already on its way, not read already for this opening).
pub fn ask(st: &mut State) -> bool {
    if st.machine.is_some() || st.machine_asked {
        return false;
    }
    st.machine_asked = true;
    true
}

/// The first reading came: kept for the opening that comes next, true when it is still asked
/// for (not closed or another panel opened meanwhile: `cancel`).
pub fn arrived(st: &mut State, d: Detail) -> bool {
    if !std::mem::take(&mut st.machine_asked) || d.cores.is_empty() {
        return false;
    }
    st.machine = Some(d);
    true
}

/// Its first reading is on its way.
pub fn waiting(st: &State) -> bool {
    st.machine_asked
}

/// Not opening on the System page after all: a reading on its way is dropped when it comes.
pub fn cancel(st: &mut State) {
    st.machine_asked = false;
}

/// The System page left (another page shown, the Desk closed): its reading goes, so the next
/// opening reads the machine anew rather than showing an old reading.
pub fn left(st: &mut State) {
    st.machine = None;
}
