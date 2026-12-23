//! Scopes and sections: how the Command surface narrows and orders what a query finds
//! (docs/DESIGN-v2-2026-12-14.md §2.2, §4).
//!
//! A scope is a chip under the query: All, then the eight kinds of thing (Apps · Windows ·
//! Clipboard · Files · Agents · Running · Settings · Emoji; WORLD-UX §2 cut C1: Spotlight has
//! four, a novice's search time grows with every item). Tab and Shift+Tab move between them; a
//! prefix typed first picks the matching one (`:` the clipboard, `/` files, `!` what runs), so a
//! typed prefix and a chosen chip are one thing: the scope shown is the chip chosen, or the one
//! the query's first character picks (`mode`). Each chip shows how many rows it holds for what
//! is typed.
//!
//! Five more prefixes narrow to what has no chip of its own (`=` sums, `;` snippets, `@`
//! developer sources, `?` the web, `>` a command line): kept as typed shortcuts, the user's muscle
//! memory, while All answers each without them (the sum inline, a snippet and a project by
//! name, the web and the command line as the last rows). Typed, its name shows as the chip in
//! use until Esc.
//!
//! A section is the small heading a run of rows sits under (Projects, Windows, Commands…).
//! The rows keep their ranking; they are gathered under their sections in the order each
//! section's best row came (`grouped`), so the best row stays first and Enter still takes it.

use super::*;
pub use crate::api::names::Scope;

/// The scope shown and what is searched in it: the chip chosen, or in All the one the query's
/// first character picks (`Scope::prefix`), that character taken off.
pub fn mode(chosen: Scope, q: &str) -> (Scope, &str) {
    if chosen != Scope::All {
        return (chosen, q);
    }
    for s in Scope::every() {
        if let Some(rest) = s.prefix().and_then(|c| q.strip_prefix(c)) {
            return (s, rest);
        }
    }
    (Scope::All, q)
}

/// `q` in `scope` as the prefixed query the searches key their answers by (`/notes` for
/// "notes" in Files): the same text whether the chip was chosen or the prefix typed.
pub fn join(scope: Scope, q: &str) -> String {
    match scope.prefix() {
        Some(c) => format!("{c}{q}"),
        None => q.to_string(),
    }
}

/// The query as typed, in its scope's prefixed form (`join`).
pub fn effective(st: &State) -> String {
    let (scope, rest) = mode(st.scope(), st.query.trim());
    join(scope, rest)
}

/// What is typed, without the prefix that picked its scope.
pub fn typed(st: &State) -> &str {
    mode(st.scope(), st.query.trim()).1.trim()
}

/// The scope shown now.
pub fn current(st: &State) -> Scope {
    mode(st.scope(), st.query.trim()).0
}

/// Tab (`d` 1) or Shift+Tab (-1): the next chip, what is typed kept (without the prefix that
/// picked the one before).
pub fn step(st: &mut State, d: i32, live: &Live) -> Act {
    let i = Scope::CHIPS
        .iter()
        .position(|s| *s == current(st))
        .unwrap_or(0) as i32;
    let next = Scope::CHIPS[(i + d).rem_euclid(Scope::CHIPS.len() as i32) as usize];
    choose(st, next, live)
}

/// `scope` chosen (a chip pressed, Tab): what is typed searched there, read in if it needs to
/// be (the clipboard history, the home folder's files).
pub fn choose(st: &mut State, scope: Scope, live: &Live) -> Act {
    let q = typed(st).to_string();
    st.set_scope(scope);
    st.touched = false;
    let a = update(st, Message::Query(q), live);
    // The shortcuts read as their scope shows (Hyprland's, one request): a bind added since the
    // last showing is there.
    if scope == Scope::Shortcuts {
        return a.and(Act::Run(kestrel_runtime::Task::perform(
            crate::services::hyprland::binds(),
            Message::Keys,
        )));
    }
    a
}

/// The scope the surface shows now (`toggle clipboard` closes it when it is the clipboard's).
pub fn scope_now(st: &State) -> Scope {
    current(st)
}

/// The surface moved to `scope` from outside it (`toggle emoji` while it shows another, `open
/// command/clipboard`): its action menu put away, what is typed kept.
pub fn in_scope(st: &mut State, scope: Scope, live: &Live) -> Act {
    super::update::close_menu(st);
    st.look_away();
    let a = choose(st, scope, live);
    // Opened on a process (the bar's slowdown item): its row lit.
    if scope == Scope::Running
        && let Some(pid) = st.on
    {
        super::running::light(st, pid, live);
    }
    a
}

/// The chips in the row and how many rows each holds for what is typed (none with nothing
/// typed, or none found): every chip, then the prefixed scope typed when it is one (`=`, `;`…). Each scope's own search, as Tab would show it, run once for a query and the
/// data it searches (`State::generation`): the view, drawn again for the pointer and the keys, reads
/// the counts kept (a search per chip per frame ran ~16 searches a frame: QA A23).
pub fn counts(st: &State, live: &Live) -> Vec<(Scope, Option<usize>)> {
    // Under the action menu, the query it was opened on (what is typed then narrows the menu).
    let saved = st.actions().map(|(_, q, _)| q.as_str());
    let (now, q) = mode(st.scope(), saved.unwrap_or(&st.query).trim());
    let q = q.trim();
    let key = Counted {
        query: q.to_string(),
        scope: now,
        generation: st.generation,
        windows: live.windows.len(),
        shown: Vec::new(),
    };
    if let Some(c) = st.counted.borrow().as_ref()
        && c.same(&key)
    {
        return c.shown.clone();
    }
    let chips = Scope::CHIPS
        .into_iter()
        .chain((!Scope::CHIPS.contains(&now)).then_some(now));
    let shown: Vec<(Scope, Option<usize>)> = chips
        .map(|s| {
            let n = if q.is_empty() || st.dmenu.is_some() {
                0
            } else {
                found(st, live, s, q).len()
            };
            (s, (n > 0).then_some(n))
        })
        .collect();
    *st.counted.borrow_mut() = Some(Counted {
        shown: shown.clone(),
        ..key
    });
    shown
}

/// The chips' counts kept, with what they were counted for.
pub struct Counted {
    query: String,
    scope: Scope,
    generation: u64,
    windows: usize,
    shown: Vec<(Scope, Option<usize>)>,
}

impl Counted {
    fn same(&self, o: &Counted) -> bool {
        self.query == o.query
            && self.scope == o.scope
            && self.generation == o.generation
            && self.windows == o.windows
    }
}

/// The heading a row sits under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// The text selected in an app since the surface last opened.
    Picked,
    /// Back to where the last jump left.
    Back,
    /// The paste stack while it holds entries.
    Stack,
    Answer,
    Commands,
    /// The system's switches, named as the Desk names them (DESIGN-SYSTEM §12 #10).
    Quick,
    Apps,
    Projects,
    Agents,
    Hosts,
    Windows,
    Settings,
    /// Clipboard entries kept at the top.
    Pinned,
    Clipboard,
    Files,
    /// Used lately: the last things done (with nothing typed, `sections`) and the emoji used
    /// lately.
    Recent,
    /// An emoji group (`emoji::GROUPS`).
    Group(usize),
    Processes,
    Ports,
    Containers,
    /// What a text is (`plumb`): a place in a file, a commit, a link…
    Thing(super::plumb::Kind),
    /// The selection copied transformed.
    Selection,
    /// A script's lines (`kestrel dmenu`): no heading.
    Lines,
    /// A category of shortcuts (the Shortcuts scope), by its place in the list read.
    Keys(usize),
    /// What is always offered for what is typed (`[launcher] fallbacks`).
    Fallbacks,
    Unavailable,
}

impl Section {
    pub fn of(e: &Entry<'_>) -> Section {
        match e {
            Entry::Selection(_) => Section::Picked,
            Entry::Back(_) => Section::Back,
            Entry::Stack(_) => Section::Stack,
            Entry::Calc(_) | Entry::Clock(_) => Section::Answer,
            Entry::App(_) | Entry::AppAction(..) | Entry::AppNew(_) | Entry::AppDo(..) => {
                Section::Apps
            }
            Entry::Verb(_) => Section::Commands,
            Entry::FileDo(..) | Entry::OpenWith(..) => Section::Files,
            Entry::SendTo(..) => Section::Agents,
            Entry::Window(_) | Entry::WindowDo(..) => Section::Windows,
            Entry::Dev(dev::Row::Ssh(_)) => Section::Hosts,
            Entry::Dev(dev::Row::Herdr(_)) | Entry::Agent(..) => Section::Agents,
            Entry::Dev(_) => Section::Projects,
            Entry::Switch(_) => Section::Quick,
            Entry::Command(_) | Entry::Quicklink(..) | Entry::Snippet(..) => Section::Commands,
            Entry::Setting(_) => Section::Settings,
            Entry::Clip(c) if c.pin.is_some() => Section::Pinned,
            Entry::Clip(_) | Entry::ClipDo(..) => Section::Clipboard,
            Entry::Thing(t) | Entry::ThingDo(t, _) => Section::Thing(t.kind()),
            Entry::Transform(..) => Section::Selection,
            Entry::File(..) => Section::Files,
            Entry::Emoji(_, _, true) => Section::Recent,
            Entry::EmojiCopy(_) => Section::Recent,
            Entry::Emoji(e, _, false) => Section::Group(super::emoji::group_of(e)),
            Entry::Process(..) | Entry::ProcessEnds(_) => Section::Processes,
            Entry::Port(_) | Entry::PortDo(..) => Section::Ports,
            Entry::Container(_) | Entry::ContainerDo(..) => Section::Containers,
            Entry::Line(_) => Section::Lines,
            Entry::Run(_) | Entry::Web(_) | Entry::Files(_) => Section::Fallbacks,
            Entry::Failed(_) => Section::Unavailable,
            // Only in the marked rows' menu, never among the results.
            Entry::Many(_) => Section::Commands,
            // A pane's actions, in its window's menu; asked for its text, its one row.
            Entry::Pane(..) => Section::Lines,
            Entry::Key(_, g) => Section::Keys(*g),
        }
    }

    /// Its heading for what is typed (`q`); none for a script's lines.
    pub fn heading(self, q: &str) -> Option<String> {
        Some(
            match self {
                Section::Picked => "Selection",
                Section::Back => "Back",
                Section::Stack => "Paste stack",
                Section::Answer => "Answer",
                Section::Commands => "Commands",
                Section::Quick => "Quick",
                Section::Apps => "Apps",
                Section::Projects => "Projects",
                Section::Agents => "Agents",
                Section::Hosts => "SSH hosts",
                Section::Windows => "Windows",
                Section::Settings => "Settings",
                Section::Pinned => "Pinned",
                Section::Clipboard => "Clipboard",
                Section::Files => "Files",
                Section::Recent => "Recent",
                Section::Group(g) => super::emoji::GROUPS.get(g).map_or("Emoji", |g| g.2),
                // Named by the rows under it (`view` reads the category off the first row).
                Section::Keys(_) => "Shortcuts",
                Section::Processes => "Processes",
                Section::Ports => "Ports",
                Section::Containers => "Containers",
                Section::Thing(k) => k.name(),
                Section::Selection => "Copy the selection",
                Section::Lines => return None,
                Section::Fallbacks => return Some(format!("Use \u{201c}{q}\u{201d} with")),
                Section::Unavailable => "Not available",
            }
            .to_string(),
        )
    }
}

/// The section of each row of `list`, what `q` (as typed) shows: its own (`Section::of`), but
/// the last things done under "Recent" whatever each is (`search::done_lately`).
pub fn sections(st: &State, live: &Live, q: &str, list: &[Entry<'_>]) -> Vec<Section> {
    let mut v: Vec<Section> = list.iter().map(Section::of).collect();
    if let Some(done) = super::search::done_lately(st, live, q) {
        for s in v.iter_mut().take(done.end).skip(done.start) {
            *s = Section::Recent;
        }
    }
    v
}

/// `rows` gathered under their sections, each section where its first (best) row was, the
/// rows in their own order inside it, those `first` says before the rest (the project it was
/// opened over: `context`): the sections keep their order, so the best row's kind stays first.
pub fn grouped<'a>(rows: Vec<Entry<'a>>, first: impl Fn(&Entry<'_>) -> bool) -> Vec<Entry<'a>> {
    let mut order: Vec<Section> = Vec::new();
    let mut buckets: Vec<Vec<Entry<'_>>> = Vec::new();
    for r in rows {
        let s = Section::of(&r);
        match order.iter().position(|o| *o == s) {
            Some(i) => buckets[i].push(r),
            None => {
                order.push(s);
                buckets.push(vec![r]);
            }
        }
    }
    buckets
        .into_iter()
        .flat_map(|b| {
            let (mine, rest): (Vec<Entry<'a>>, Vec<Entry<'a>>) = b.into_iter().partition(&first);
            mine.into_iter().chain(rest)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_picks_its_chip_and_a_chip_its_prefix() {
        assert_eq!(mode(Scope::All, ":git"), (Scope::Clipboard, "git"));
        assert_eq!(mode(Scope::All, "/notes"), (Scope::Files, "notes"));
        assert_eq!(mode(Scope::All, "git"), (Scope::All, "git"));
        // A chosen chip takes the text as it is.
        assert_eq!(mode(Scope::Apps, ":x"), (Scope::Apps, ":x"));
        assert_eq!(join(Scope::Files, "notes"), "/notes");
        assert_eq!(join(Scope::Apps, "fire"), "fire");
    }

    #[test]
    fn tab_steps_the_chips_and_keeps_what_is_typed() {
        let mut st = State {
            query: ":git".into(),
            ..State::default()
        };
        let live = Live::default();
        assert_eq!(current(&st), Scope::Clipboard);
        let _ = step(&mut st, 1, &live);
        assert_eq!((current(&st), st.query.as_str()), (Scope::Files, "git"));
        let _ = step(&mut st, -2, &live);
        assert_eq!((current(&st), st.query.as_str()), (Scope::Windows, "git"));
        // Esc: back to All, the text kept; again, nothing to leave.
        assert!(back(&mut st));
        assert_eq!((current(&st), st.query.as_str()), (Scope::All, "git"));
        assert!(!back(&mut st));
    }

    #[test]
    fn sections_gather_rows_where_their_best_one_was() {
        let a = |s: &'static str| Entry::Web(s.to_string());
        let rows = vec![
            Entry::Setting(crate::panels::settings::Page::all().next().unwrap()),
            a("x"),
            Entry::Failed("why"),
            Entry::Setting(crate::panels::settings::Page::all().nth(1).unwrap()),
        ];
        let got: Vec<Section> = grouped(rows, |_| false).iter().map(Section::of).collect();
        assert_eq!(
            got,
            [
                Section::Settings,
                Section::Settings,
                Section::Fallbacks,
                Section::Unavailable
            ]
        );
    }
}
