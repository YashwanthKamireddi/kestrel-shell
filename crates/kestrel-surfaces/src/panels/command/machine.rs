//! The machine in the Running scope's detail, under whatever row is lit (Activity Monitor's
//! footer, Task Manager's Performance): its load and heat, what slows the desktop down when
//! something does (`services::system::Stall`), memory, swap and graphics as `Label` names over
//! their figures and levels, and every core one short level in a strip. Live every 1.5 s while
//! the scope shows (`app::route::subscription`), nothing otherwise. It was the system pop-up's
//! top half; the pop-up's process table is the scope's Processes section (the user's yes 2026-12-17,
//! AUDIT-SURFACES §3 #9).
#![deny(clippy::disallowed_methods)]

use crate::panels::cx::Cx;
use crate::services::system::{Detail, Why};
use crate::theme::{Ink, Mark, Role, Space};
use crate::ui::{self, Icon, fmt};
use kestrel_ui::el;

/// Why the desktop is slow, in words, under the name of what slows it.
pub(crate) fn why_slow(why: Why) -> String {
    let ms = |v: u32| fmt::amount(v as f32, 0, "ms").as_str().to_string();
    match why {
        Why::Cpu(v) => format!(
            "The desktop waited {} for a CPU; this was the busiest",
            ms(v)
        ),
        Why::Memory(v) => format!(
            "The desktop waited {} on memory and the disk; this holds the most",
            ms(v)
        ),
        Why::Holds(s) => format!(
            "It has kept a whole core busy on its own for {}",
            fmt::span(std::time::Duration::from_secs(u64::from(s))).as_str()
        ),
    }
}

/// The machine's readings `w` wide: what slows the desktop down first, then the readings two to
/// a line (the CPU's load and heat, memory, swap, graphics), each a `Label` name and its figures
/// over its level, then every core one short level in a strip.
#[expect(
    clippy::disallowed_methods,
    reason = "two readings to a line, half the room each; the cores' strip divides the room"
)]
pub(super) fn view(d: &Detail, cx: &Cx<'_>, w: f32) -> crate::ui::core::View {
    use crate::ui::core as k;
    let s = cx.scheme;
    let level = |v: f32, w: f32| {
        let v = v.clamp(0.0, 1.0);
        let fill = Mark::fullness(v).map_or(s.accent, |m| m.color(s));
        k::level_line(s, v, w, fill, false)
    };
    let half = (w - Space::Group.px()) / 2.0;
    // A reading: its name and figures over its level, half the width.
    let reading = |name: &str, said: String, v: f32| {
        ui::stack(Space::Tight)
            .w(half)
            .child(
                ui::row(Space::Related)
                    .w_full()
                    .center_cross()
                    .child(
                        el().grow()
                            .child(ui::text(s, name, Role::Label, Ink::Secondary)),
                    )
                    .child(ui::text(s, said, Role::Caption, Ink::Secondary)),
            )
            .child(level(v, half))
    };
    let mut cpu = fmt::percent(d.load()).as_str().to_string();
    if let Some(t) = d.temp {
        cpu = format!(
            "{cpu} \u{b7} {}",
            fmt::temperature(f32::from(t), cx.config.weather_units).as_str()
        );
    }
    let bytes = |b: u64| fmt::bytes(b).as_str().to_string();
    let memory = |name: &str, (used, total): (u64, u64)| {
        reading(
            name,
            format!("{} of {}", bytes(used), bytes(total)),
            used as f32 / total.max(1) as f32,
        )
    };
    let mut all = vec![
        reading("CPU", cpu, d.load() / 100.0),
        memory("Memory", d.mem),
    ];
    if d.swap.1 > 0 {
        all.push(memory("Swap", d.swap));
    }
    // The GPU: its busiest engine's share (as Windows' Task Manager) and its clock.
    if let Some(g) = d.gpu {
        let busy = fmt::percent(f32::from(g.busy)).as_str().to_string();
        let said = match g.mhz {
            Some(m) if m > 0 => {
                format!("{busy} \u{b7} {}", fmt::amount(m as f32, 0, "MHz").as_str())
            }
            _ => busy,
        };
        all.push(reading("Graphics", said, f32::from(g.busy) / 100.0));
    }
    let mut v = ui::stack(Space::Group).w_full();
    // What slows the desktop down: its mark, its name, why.
    if let Some(stall) = &cx.system.stall {
        let glyph = match stall.why {
            Why::Memory(_) => Icon::MemoryStick,
            Why::Cpu(_) | Why::Holds(_) => Icon::Cpu,
        };
        v = v.child(
            ui::row(Space::Related)
                .w_full()
                .child(k::icon(glyph, Role::Body.icon(), Mark::Warn.color(s)))
                .child(
                    ui::stack(Space::None)
                        .grow()
                        .child(ui::text_cut(
                            s,
                            stall.name.clone(),
                            Role::Body,
                            Ink::Primary,
                        ))
                        .child(ui::paragraph(
                            s,
                            why_slow(stall.why),
                            Role::Caption,
                            Ink::Secondary,
                            w - Role::Body.icon() - Space::Related.px(),
                        )),
                )
                .key("slow"),
        );
    }
    let mut all = all.into_iter().peekable();
    while all.peek().is_some() {
        v = v.child(
            ui::row(Space::Group)
                .w_full()
                .children(all.by_ref().take(2)),
        );
    }
    // Every core one short level in a single strip (12 rows of cores said less than one line).
    let n = d.cores.len().max(1);
    let gap = Space::Tight.px();
    let core_w = ((w - (n - 1) as f32 * gap) / n as f32).floor();
    v.child(
        ui::stack(Space::Tight)
            .w_full()
            .child(ui::text(
                s,
                format!("{} cores", d.cores.len()),
                Role::Label,
                Ink::Secondary,
            ))
            .child(
                ui::row(Space::Tight)
                    .w_full()
                    .children(d.cores.iter().map(|&c| level(f32::from(c) / 100.0, core_w))),
            ),
    )
    .key("machine")
}
