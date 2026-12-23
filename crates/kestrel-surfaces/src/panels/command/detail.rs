//! The detail beside the results: the selected row's thing in full (Raycast's detail, the
//! macOS Spotlight preview). Its head (mark, name, where), what is known of it as labelled
//! readings (a project's branch and remote, a window's workspace and size, an app's program),
//! its latest work (a project's commits) or its preview (a clip's, with what it can be pasted
//! as), and at its foot its first actions with their keys and "All actions" (Ctrl+K), in the
//! action menu's own rows (`crate::ui::core::act_row`).
//! Everything shown is read before it is selected (the projects' summaries with the
//! projects, a picture's preview made off the UI thread: `prepare`), so it is whole on the
//! frame its row is lit. Made from the kit's types only (row C10).

use super::*;
use crate::theme::{Height, Ink, Machine, Mark, Role, Space};
use crate::ui::core::{self as k, Lit, send};
use crate::ui::{Figure, Kit, Well, fmt};
use kestrel_ui::el;

/// The detail's width: the surface's, less the results' and the rule between.
const W: f32 = view::WIDTH - view::LIST_W - tok::HAIR;
/// Its room on every side.
const PAD: Space = Space::Group;
/// What is inside that room.
const INNER: f32 = W - 2.0 * PAD.px();
/// The most actions listed at its foot (then "All actions").
const SHOWN: usize = 3;

/// A clip's preview: the detail's inner width, and the room its head, "Paste as" and its foot
/// (three actions and "All actions") leave.
fn clip_box() -> (f32, f32) {
    let paste_as = Space::Group.px() + Role::Label.line() + Space::Tight.px() + Height::Small.px();
    let foot = tok::HAIR + Space::Related.px() + (SHOWN as f32 + 1.0) * Height::Control.px();
    let h = view::BODY_H - 2.0 * PAD.px() - Well::Large.px() - Space::Group.px() - paste_as - foot;
    (INNER, h)
}

/// What the lit row's detail needs and does not have yet, read in off the UI thread: a copied
/// picture's preview at the detail's size (the projects' summaries come with the projects).
/// What the lit row's detail needs read, from the rows shown (`needs`): the lit row, its picture
/// and every row's clip with whether it is text.
pub(super) struct Needs {
    lit: Option<usize>,
    thumb: Option<std::path::PathBuf>,
    ids: Vec<(u64, bool)>,
}

/// What the detail of the lit row among `rows` needs read in.
pub(super) fn needs(st: &State, rows: &[Entry<'_>]) -> Needs {
    let lit = view::lit(st, rows.len());
    let thumb = match lit.and_then(|i| rows.get(i)) {
        Some(Entry::Clip(c)) if c.is_image() => c.thumb.clone(),
        _ => None,
    };
    let ids = rows
        .iter()
        .map(|e| match e {
            Entry::Clip(c) => (c.entry.id, !c.is_image()),
            _ => (0, false),
        })
        .collect();
    Needs { lit, thumb, ids }
}

pub(super) fn prepare(st: &mut State, n: Needs) -> Act {
    let Needs { lit, thumb, ids } = n;
    // A text clip's whole text (and its neighbours'), read once.
    let texts = super::clips::read_texts(st, &ids, lit);
    let (w, h) = clip_box();
    let picture = match thumb.and_then(|t| super::super::clipboard::prepare_preview(t, w, h)) {
        Some(job) => Act::Run(Task::perform(job, |()| Message::Prepared)),
        None => Act::None,
    };
    picture.and(texts)
}

/// The detail of `e` (none lit: a faint mark, nothing to say).
#[expect(
    clippy::disallowed_methods,
    reason = "the detail is W wide, what the results leave of the surface"
)]
pub(super) fn view(
    st: &State,
    live: &Live,
    cx: &Cx<'_>,
    e: Option<&Entry<'_>>,
    msg: impl Fn(Message) -> crate::panels::Message + Copy + 'static,
) -> crate::ui::core::View {
    let s = cx.scheme;
    // Rows marked (`many`): what the keys act on is them, so the detail is theirs.
    let marked = super::many::marked(st, live);
    if !marked.is_empty() {
        return marks(st, live, s, &marked, msg);
    }
    let Some(e) = e else {
        return el().w(W).h_full().center().child(ui::icon(
            s,
            Icon::Search,
            Role::Display,
            Ink::Disabled,
        ));
    };
    let (title, sub) = view::describe(e, st, live, cx);
    // What it is, or where: a place is machine text, cut in the middle, by the results' own
    // rule (`view::is_place`).
    let place = view::is_place(e);
    let (title, sub) = match e {
        Entry::Window(w) => (w.title.clone(), apps::name_for_class(&w.class)),
        Entry::App(a) => (
            title,
            if a.generic.is_empty() {
                a.comment.clone()
            } else {
                a.generic.clone()
            },
        ),
        Entry::Clip(c) if !c.is_image() => ("Text".into(), c.text_info()),
        _ => (title, sub),
    };
    let words_w = INNER - Well::Large.px() - Space::Inset.px();
    let sub = (!sub.is_empty()).then(|| {
        if place {
            let cut = fmt::middle_machine(&sub, Machine::Caption, words_w);
            ui::machine_cut(s, cut, Machine::Caption, Ink::Secondary)
        } else {
            ui::text_cut(s, sub, Role::Caption, Ink::Secondary)
        }
    });
    let head = ui::row(Space::Inset)
        .w_full()
        .center_cross()
        .child(mark(e, st, s))
        .child(
            ui::stack(Space::None)
                .grow()
                .child(ui::text_cut(s, title, Role::Title, Ink::Primary))
                .children(sub),
        );
    let mut middle = ui::stack(Space::None)
        .w_full()
        .h_full()
        .child(middle(e, st, live, s, msg));
    // The machine under whatever runs (the scope's context, as Activity Monitor's footer).
    if let Some(d) = &st.machine
        && scope::current(st) == Scope::Running
    {
        middle = middle
            .child(el().w_full().grow())
            .child(super::machine::view(d, cx, INNER));
    }
    // Its first actions, with their keys: Enter the default; the rest from the menu. A clip's:
    // paste, copy and the paste stack (its pastes are the chips above).
    let acts = super::actions::shown(e, st, live);
    let picks: Vec<usize> = match e {
        Entry::Clip(_) => {
            let all = super::actions::of_row(e, st, live);
            let stack = all
                .iter()
                .position(|a| matches!(a, Entry::ClipDo(_, ClipDo::Queue(_))));
            [Some(0), Some(1), stack].into_iter().flatten().collect()
        }
        _ => (0..acts.len().min(SHOWN)).collect(),
    };
    let mut foot: Vec<crate::ui::core::View> = picks
        .into_iter()
        .filter_map(|n| {
            let (i, words, keys) = acts.get(n)?;
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            Some(
                crate::ui::core::act_row(s, *i, words, &keys, false, Lit::Rest)
                    .on_press(send(msg(Message::Do(n)))),
            )
        })
        .collect();
    if matches!(e, Entry::File(..)) {
        foot.push(
            crate::ui::core::act_row(s, Icon::Image, "Quick Look", &["Space"], false, Lit::Rest)
                .on_press(send(msg(Message::Look))),
        );
    }
    if !acts.is_empty() {
        foot.push(
            crate::ui::core::act_row(
                s,
                Icon::Ellipsis,
                "All actions",
                &["Ctrl", "K"],
                false,
                Lit::Rest,
            )
            .on_press(send(msg(Message::Actions(None)))),
        );
    }
    ui::stack(Space::None)
        .w(W)
        .h_full()
        .inset(PAD, PAD)
        .child(head)
        .child(el().w_full().grow().child(middle))
        .child(
            ui::stack(Space::Related)
                .w_full()
                .child(k::rule(s))
                .child(ui::stack(Space::None).w_full().children(foot)),
        )
}

/// The marked rows' detail: how many and of what ("4 windows", the head's place a row's name
/// has), then at its foot what can be done to all of them with its chord, and All actions.
#[expect(
    clippy::disallowed_methods,
    reason = "the detail is W wide, what the results leave of the surface"
)]
fn marks(
    st: &State,
    live: &Live,
    s: crate::theme::Scheme,
    marked: &[Entry<'_>],
    msg: impl Fn(Message) -> crate::panels::Message + Copy + 'static,
) -> crate::ui::core::View {
    let (title, glyph) = super::many::summary(marked);
    let head = ui::row(Space::Inset)
        .w_full()
        .center_cross()
        .child(ui::mark(s, glyph, Well::Large, Mark::Off))
        .child(
            ui::stack(Space::None)
                .grow()
                .child(ui::text_cut(s, title, Role::Title, Ink::Primary))
                .child(ui::text_cut(s, "Marked", Role::Caption, Ink::Secondary)),
        );
    let acts = super::many::actions(st, live);
    let mut foot: Vec<crate::ui::core::View> = acts
        .iter()
        .take(SHOWN)
        .enumerate()
        .map(|(n, a)| {
            let keys: Vec<&str> = super::actions::chord(a)
                .map(|c| c.keys().to_vec())
                .unwrap_or_default();
            let words = super::actions::label(a, st, live);
            let dim = matches!(a, Entry::Failed(_));
            crate::ui::core::act_row(s, super::actions::glyph(a), &words, &keys, dim, Lit::Rest)
                .on_press(send(msg(Message::Do(n))))
        })
        .collect();
    foot.push(
        crate::ui::core::act_row(
            s,
            Icon::Ellipsis,
            "All actions",
            &["Ctrl", "K"],
            false,
            Lit::Rest,
        )
        .on_press(send(msg(Message::Actions(None)))),
    );
    ui::stack(Space::None)
        .w(W)
        .h_full()
        .inset(PAD, PAD)
        .child(head)
        .child(el().w_full().grow())
        .child(
            ui::stack(Space::Related)
                .w_full()
                .child(k::rule(s))
                .child(ui::stack(Space::None).w_full().children(foot)),
        )
}

/// The detail's own mark, `Well::Large` square: an app's or a window's picture (prepared at
/// this size with the row's, `update::warm`), an emoji large, else its glyph on its well.
#[expect(clippy::disallowed_methods, reason = "a picture fills its mark's well")]
fn mark(e: &Entry<'_>, st: &State, s: crate::theme::Scheme) -> crate::ui::core::View {
    let px = Well::Large.px();
    let pic = match e {
        Entry::App(a) => icons::lookup(&a.icon).and_then(|p| ui::sharp_file(&p, px)),
        Entry::Window(w) => k::app_icon_picture(&w.class, px),
        Entry::Dev(dev::Row::Zed(_)) => dev::zed_picture(st, px),
        Entry::Emoji(e, ..) => {
            return super::emoji::picture(s, e, super::emoji::GLYPH_L, px);
        }
        _ => None,
    };
    match pic {
        Some(p) => kestrel_ui::image(p).size(px, px),
        None => ui::mark(s, super::actions::glyph(e), Well::Large, Mark::Off),
    }
}

/// A reading's value: words, machine text (a branch, a class, an id) or a figure.
enum Value {
    Words(String),
    Machine(String),
    Figure(Figure),
}

impl Value {
    fn is_empty(&self) -> bool {
        match self {
            Value::Words(t) | Value::Machine(t) => t.is_empty(),
            Value::Figure(_) => false,
        }
    }
}

/// A labelled reading: its `Label` name over its value (DESIGN-v2 §8, C's one idea).
fn reading(s: crate::theme::Scheme, name: &str, value: Value) -> crate::ui::core::View {
    ui::stack(Space::Tight)
        .grow()
        .child(ui::text_cut(s, name, Role::Label, Ink::Secondary))
        .child(match value {
            Value::Words(t) => ui::text_cut(s, t, Role::Body, Ink::Primary),
            Value::Machine(t) => ui::machine_cut(s, t, Machine::Body, Ink::Primary),
            Value::Figure(f) => ui::figures(s, &f, Role::Body, Ink::Primary),
        })
}

/// Readings two to a line; one with nothing to say is left out.
#[expect(
    clippy::disallowed_methods,
    reason = "two readings to a line, half the room each"
)]
fn readings(s: crate::theme::Scheme, items: Vec<(&str, Value)>) -> crate::ui::core::View {
    let half = (INNER - Space::Group.px()) / 2.0;
    let mut lines = ui::stack(Space::Group)
        .w_full()
        .inset(Space::None, Space::Group);
    let mut items = items.into_iter().filter(|(_, v)| !v.is_empty()).peekable();
    while items.peek().is_some() {
        let mut line = ui::row(Space::Group).w_full();
        for (name, value) in items.by_ref().take(2) {
            line = line.child(el().w(half).child(reading(s, name, value)));
        }
        lines = lines.child(line);
    }
    lines
}

/// The time `at` (seconds since 1970) was, as a moment.
fn moment(at: i64) -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(at.max(0) as u64)
}

/// What the detail shows between its head and its foot, for each kind of thing.
#[expect(
    clippy::disallowed_methods,
    reason = "a clip's preview is its box (clip_box), the room above it as clip_box counts it"
)]
fn middle(
    e: &Entry<'_>,
    st: &State,
    live: &Live,
    s: crate::theme::Scheme,
    msg: impl Fn(Message) -> crate::panels::Message + Copy + 'static,
) -> crate::ui::core::View {
    use Value::{Machine as Code, Words};
    match e {
        // The emoji's group, its code points, and every group to go to (Page Up and Page Down
        // do it from the keys).
        Entry::Emoji(em, _, _) => {
            let code = em
                .chars()
                .filter(|c| !matches!(*c as u32, 0xFE0F | 0x200D))
                .map(|c| format!("U+{:04X}", c as u32))
                .collect::<Vec<_>>()
                .join(" ");
            let group = super::emoji::GROUPS
                .get(super::emoji::group_of(em))
                .map_or("", |g| g.2);
            let groups = ui::row(Space::Tight).w_full().children(
                super::emoji::GROUPS
                    .iter()
                    .enumerate()
                    .map(|(g, (_, glyph, name))| {
                        let side = Height::Control.px();
                        let picture = super::emoji::picture(s, glyph, Role::Body.icon(), side);
                        let lit = if *name == group {
                            Lit::Chosen
                        } else {
                            Lit::Rest
                        };
                        k::hairline(s, picture, lit).on_press(send(msg(Message::Group(g))))
                    }),
            );
            ui::stack(Space::None)
                .w_full()
                .child(readings(
                    s,
                    vec![("Group", Words(group.to_string())), ("Code", Code(code))],
                ))
                .child(
                    ui::stack(Space::Tight)
                        .w_full()
                        .child(ui::text(s, "Groups", Role::Label, Ink::Secondary))
                        .child(groups),
                )
        }
        Entry::Port(p) => readings(
            s,
            vec![
                ("Program", Words(p.program.clone())),
                (
                    "Reached from",
                    Words(
                        if p.exposed {
                            "The network"
                        } else {
                            "This computer"
                        }
                        .into(),
                    ),
                ),
                (
                    "Connections",
                    Value::Figure(fmt::count(p.connections as usize)),
                ),
                (
                    "Process",
                    Code(p.pid.map(|n| n.to_string()).unwrap_or_default()),
                ),
            ],
        ),
        // Its share and memory, its pid; why it can't be ended here, when it can't.
        Entry::Process(p) => {
            let facts = readings(
                s,
                vec![
                    ("CPU", Value::Figure(fmt::percent(p.cpu))),
                    ("Memory", Value::Figure(fmt::bytes(p.rss))),
                    ("Process", Code(p.pid.to_string())),
                ],
            );
            match super::running::kept_why(p) {
                None => facts,
                Some(why) => ui::stack(Space::None).w_full().child(facts).child(
                    ui::row(Space::Related)
                        .w_full()
                        .center_cross()
                        .child(ui::icon(s, Icon::Lock, Role::Caption, Ink::Tertiary))
                        .child(ui::text_cut(s, why, Role::Caption, Ink::Secondary)),
                ),
            }
        }
        Entry::Container(c) => readings(
            s,
            vec![
                ("Image", Code(c.image.clone())),
                ("State", Words(c.status.clone())),
                (
                    "Ports",
                    Code(
                        c.ports
                            .iter()
                            .map(u16::to_string)
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                ),
                ("Id", Code(c.id.chars().take(12).collect())),
            ],
        ),
        Entry::Dev(dev::Row::Project(p)) => {
            let g = st.git.get(&p.dir);
            let now = std::time::SystemTime::now();
            let remote = g
                .and_then(|g| g.remote.as_ref())
                .map(|(n, h)| format!("{n} \u{b7} {h}"))
                .unwrap_or_default();
            let sessions = match p.recent.len() {
                0 => String::new(),
                1 => "1 recent".into(),
                n => format!("{n} recent"),
            };
            let last = g
                .and_then(|g| g.commits.first())
                .map_or(Words(String::new()), |c| {
                    Value::Figure(fmt::age(moment(c.at), now))
                });
            let facts = readings(
                s,
                vec![
                    (
                        "Branch",
                        Code(g.and_then(|g| g.branch.clone()).unwrap_or_default()),
                    ),
                    ("Last commit", last),
                    ("Remote", Words(remote)),
                    ("Agent sessions", Words(sessions)),
                ],
            );
            let commits = g.map(|g| g.commits.as_slice()).unwrap_or_default();
            let mut c = ui::stack(Space::None).w_full().child(facts);
            if !commits.is_empty() {
                c = c.child(k::rule(s)).child(
                    ui::stack(Space::Tight)
                        .w_full()
                        .inset(Space::None, Space::Group)
                        .child(ui::text(s, "Recent", Role::Label, Ink::Secondary))
                        .children(commits.iter().map(|c| {
                            ui::row(Space::Inset)
                                .w_full()
                                .tall(Height::Small)
                                .center_cross()
                                .child(ui::machine(
                                    s,
                                    c.hash.clone(),
                                    Machine::Caption,
                                    Ink::Secondary,
                                ))
                                .child(el().grow().child(ui::text_cut(
                                    s,
                                    c.subject.clone(),
                                    Role::Body,
                                    Ink::Primary,
                                )))
                                .child(ui::figures(
                                    s,
                                    &fmt::age(moment(c.at), now),
                                    Role::Caption,
                                    Ink::Tertiary,
                                ))
                        })),
                );
            }
            c
        }
        Entry::Window(w) => {
            let state = if w.fullscreen == 2 {
                "Fullscreen"
            } else if w.floating {
                "Floating"
            } else {
                "Tiled"
            };
            let state = if w.pinned {
                format!("{state} \u{b7} Pinned")
            } else {
                state.to_string()
            };
            readings(
                s,
                vec![
                    (
                        "Workspace",
                        Words(if w.special.is_empty() {
                            w.workspace.to_string()
                        } else {
                            "Scratchpad".into()
                        }),
                    ),
                    ("State", Words(state)),
                    (
                        "Size",
                        Words(format!("{} \u{d7} {}", w.w.round(), w.h.round())),
                    ),
                    ("Class", Code(w.class.clone())),
                ],
            )
        }
        Entry::App(a) => {
            let program = super::shortcuts::program(&a.exec).unwrap_or_default();
            let mut c = ui::stack(Space::None).w_full().child(readings(
                s,
                vec![
                    ("Program", Code(program)),
                    (
                        "Opens in",
                        Words(if a.terminal {
                            "A terminal".into()
                        } else {
                            String::new()
                        }),
                    ),
                ],
            ));
            if !a.comment.is_empty() && a.comment != a.generic {
                c = c.child(ui::paragraph(
                    s,
                    a.comment.clone(),
                    Role::Body,
                    Ink::Secondary,
                    INNER,
                ));
            }
            c
        }
        // Its preview (the whole text once read), in a box its size, then what it can be
        // pasted as: each a chip, its press the paste (`kestrel paste <how> <id>`).
        Entry::Clip(c) => {
            let full = st
                .texts
                .get(&c.entry.id)
                .map_or(c.preview.as_str(), String::as_str);
            let acts = super::clips::actions(c, st, live);
            let chips = acts.iter().enumerate().filter_map(|(n, a)| match a {
                Entry::ClipDo(_, ClipDo::Paste(t)) => Some(
                    view::chip(s, super::clips::short(*t), None, None, false)
                        .key(format!("as{n}"))
                        .on_press(send(msg(Message::Do(n)))),
                ),
                _ => None,
            });
            let (w, h) = clip_box();
            // The room above it, as `clip_box` counts it (none under "Paste as": the foot's).
            let above = Space::Group.px();
            ui::stack(Space::Group)
                .w_full()
                .pad(Space::None.px(), above, Space::None.px(), Space::None.px())
                .child(
                    el().w(w)
                        .h(h)
                        .child(super::super::clipboard::clip_preview(s, c, full, w, h)),
                )
                .child(
                    ui::stack(Space::Tight)
                        .w_full()
                        .child(ui::text(s, "Paste as", Role::Label, Ink::Secondary))
                        .child(ui::row(Space::Related).w_full().children(chips)),
                )
        }
        _ => el(),
    }
}
