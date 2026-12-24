//! What a query finds: apps, open windows, files, paths, links, emoji, clipboard entries,
//! processes and the web, in the order they are shown.

use super::*;
use crate::api::names::DeskPage;

/// A pasted path: "/home/…/a.pdf", "~/Videos", "file:///…" (a file manager's copy, %20 for
/// spaces), in quotes or not. Enter opens it in its default app, a folder in the file manager
/// (xdg-open). Read from the text only: whether it is there is looked at off the UI thread
/// (`pasted`), as a stat here, run for every frame, froze the shell on a dead network mount.
pub(super) fn pasted_target(q: &str) -> Option<PathBuf> {
    let q = q.trim().trim_matches(|c| c == '\'' || c == '"');
    let q = q.strip_prefix("file://").unwrap_or(q);
    if !(q.starts_with('/') || q.starts_with("~/") || q == "~") {
        return None;
    }
    let q = if q.contains('%') {
        crate::services::open::percent_decode(q)
    } else {
        q.to_string()
    };
    let p = match q.strip_prefix('~') {
        Some(rest) => PathBuf::from(std::env::var("HOME").ok()?).join(rest.trim_start_matches('/')),
        None => PathBuf::from(q),
    };
    Some(p)
}

/// `p` if it is there, and whether it is a folder. Blocking (one stat, which a dead mount
/// holds): for a background thread.
pub(super) fn pasted(p: PathBuf) -> Option<(PathBuf, bool)> {
    let dir = std::fs::metadata(&p).ok()?.is_dir();
    Some((p, dir))
}

/// The rows for what is typed, then, under a search, why a read behind it failed (the apps,
/// the files used lately, the time zones…: `State::failed`), so a short list is never taken
/// for all there is. The installed apps' read failing is said with nothing typed too (that
/// list is the apps). Last, so Enter still takes the first result.
/// Under an open action menu, its actions (`actions::list`): the rows the keys move in.
pub fn entries<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    if st.actions().is_some() {
        return actions::list(st, live);
    }
    // "Tell me when it prints…" asked on a pane: its one row, the query its text.
    if let Some(p) = st.asking() {
        return vec![Entry::Pane(p, super::pane::PaneDo::Prints)];
    }
    let mut rows = results(st, live, &st.query);
    if st.dmenu.is_some() {
        return rows;
    }
    let typed = !st.query.trim().is_empty();
    rows.extend(
        [
            (st.apps_why.as_deref(), true),
            (st.programs_why.as_deref(), typed),
            (st.failed.as_deref(), typed),
        ]
        .into_iter()
        .filter_map(|(why, shown)| why.filter(|_| shown))
        .map(Entry::Failed),
    );
    rows
}

/// What `q` (as typed, its prefix and all) finds in the chosen scope, gathered under their
/// sections (`scope::grouped`).
pub fn results<'a>(st: &'a State, live: &'a Live, q: &'a str) -> Vec<Entry<'a>> {
    // A script's lines take the text as it is.
    let (scope, q) = if st.dmenu.is_some() {
        (Scope::All, q.trim())
    } else {
        scope::mode(st.scope(), q.trim())
    };
    if !resting(st, scope, q) {
        // In All, the rows of the project it opened over first among their kind (`context`).
        let first = |e: &Entry<'_>| scope == Scope::All && super::context::belongs(st, e);
        return scope::grouped(found(st, live, scope, q), first);
    }
    // With nothing typed in All: what is waiting for a key, the last things done (U8), the
    // apps the user opens most, the pinned clips. Every app A-Z after them was a wall of what the user
    // never opens (Bulk Rename, CMake, lstopo: 2026-12-15 audit gap 10; the Apps chip lists
    // them all); with no app at all it was an empty box whenever nothing had been done from
    // here but opening apps (the user's report 2026-12-19), which is most of its use. Raycast's
    // suggestions and Spotlight's do this: the few used most, by use faded with time.
    let (waiting, recent) = waiting(st, live);
    let recent = super::context::first(st, recent);
    let mut out: Vec<Entry<'a>> = waiting.into_iter().chain(recent).collect();
    out.extend(used_most(st).into_iter().map(Entry::App));
    let shown: Vec<u64> = out
        .iter()
        .filter_map(|e| match e {
            Entry::Clip(c) => Some(c.entry.id),
            _ => None,
        })
        .collect();
    let mut pinned: Vec<&Clip> = st
        .clips
        .iter()
        .flatten()
        .filter(|c| c.pin.is_some() && !shown.contains(&c.entry.id))
        .collect();
    pinned.sort_by_key(|c| c.pin);
    out.extend(pinned.into_iter().map(Entry::Clip));
    out.truncate(MAX_RESULTS);
    out
}

/// The apps opened most lately (their use faded with time, `load_counts`), at most
/// `SUGGESTED`, the most used first: what the resting list offers to open again. Only apps
/// opened from here at least once, never the rest A-Z; those All leaves out stay out.
const SUGGESTED: usize = 6;
fn used_most(st: &State) -> Vec<&apps::App> {
    let mut v: Vec<(u32, &apps::App)> = st
        .apps
        .iter()
        .filter(|a| !left_out(st, a))
        .filter_map(|a| Some((*st.counts.get(&a.id).filter(|n| **n > 0)?, a)))
        .collect();
    v.sort_by(|(n, a), (m, b)| m.cmp(n).then_with(|| a.name.cmp(&b.name)));
    v.into_iter().take(SUGGESTED).map(|(_, a)| a).collect()
}

/// Whether a query (`q` in `scope`, its prefix taken off) shows the resting list: nothing
/// typed, in All, no script's choice.
fn resting(st: &State, scope: Scope, q: &str) -> bool {
    st.dmenu.is_none() && scope == Scope::All && q.is_empty()
}

/// The resting list's first rows: what is waiting for a key (a selection made since the last
/// opening, the way back after a jump, the paste stack), then the last things done (U8).
fn waiting<'a>(st: &'a State, live: &'a Live) -> (Vec<Entry<'a>>, Vec<Entry<'a>>) {
    let left = live.paste_stack.left();
    let waiting = st
        .picked
        .as_deref()
        .map(Entry::Selection)
        .into_iter()
        .chain(live.back.as_ref().map(Entry::Back))
        .chain((left > 0).then_some(Entry::Stack(left)))
        .collect();
    (waiting, super::recents::rows(st, live))
}

/// Where the last things done are in what `q` shows (`results`), under their own "Recent"
/// heading whatever each is (VS Code's recently used): none unless it shows the resting list.
pub(super) fn done_lately(st: &State, live: &Live, q: &str) -> Option<std::ops::Range<usize>> {
    let (scope, q) = scope::mode(st.scope(), q.trim());
    if !resting(st, scope, q) {
        return None;
    }
    let (waiting, recent) = waiting(st, live);
    Some(waiting.len()..waiting.len() + recent.len())
}

/// What `q` finds in `scope` (`q` without the prefix that picked it), best first.
pub(super) fn found<'a>(st: &'a State, live: &'a Live, scope: Scope, q: &'a str) -> Vec<Entry<'a>> {
    // A script's lines only: every word typed in the line, in the script's order.
    if let Some((_, lines, _)) = &st.dmenu {
        let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
        return lines
            .iter()
            .filter(|l| {
                let l = l.to_lowercase();
                words.iter().all(|w| l.contains(w.as_str()))
            })
            .take(MAX_RESULTS)
            .map(|l| Entry::Line(l.as_str()))
            .collect();
    }
    // The query as the searches key their answers (`/notes` in Files, typed or chosen).
    let keyed = scope::join(scope, q);
    // A pasted path that is there: just that, to open (before "/" means a search by name);
    // opened with it (a screenshot's "Send to agent"), it typed into each agent's pane too.
    if let Some((typed, p, dir)) = &st.pasted
        && matches!(scope, Scope::All | Scope::Files)
        && *typed == keyed
    {
        let opened = st.selection.as_ref().filter(|s| s.query == keyed);
        return std::iter::once(Entry::File(p.clone(), *dir))
            .chain(opened.into_iter().flat_map(|s| sends(&s.text, live)))
            .collect();
    }
    // What the query is (a place in a file, a commit, a link…), on top where a text is looked
    // for: in All, and in Files (a compiler's absolute `path:line`). Opened with the selection,
    // the things in it.
    let things: Vec<Entry<'a>> = if matches!(scope, Scope::All | Scope::Files) {
        match st.selection.as_ref().filter(|s| s.query == q) {
            Some(sel) => things(st, &sel.text, plumb::Read::Scan, &keyed),
            None => things(st, &keyed, plumb::Read::Whole, &keyed),
        }
    } else {
        Vec::new()
    };
    match scope {
        Scope::All => {}
        // The paste stack on top while it holds entries (Enter pastes the next).
        Scope::Clipboard => {
            let left = live.paste_stack.left();
            let stack = (left > 0 && q.trim().is_empty()).then_some(Entry::Stack(left));
            return stack
                .into_iter()
                .chain(super::clips::found(st, q))
                .collect();
        }
        Scope::Files => return things.into_iter().chain(files(st, &keyed)).collect(),
        Scope::Apps => return apps_only(st, q.trim()),
        Scope::Windows => return windows(q.trim(), live, usize::MAX),
        Scope::Emoji => return super::emoji::found(st, q),
        Scope::Agents => {
            let q = q.trim();
            let mut v = dev::listed(&format!("herdr {q}"), st);
            if !q.is_empty() {
                v.extend(agents(q, st));
            }
            return v;
        }
        Scope::Settings => return settings_only(q.trim()),
        Scope::Running => return super::running::found(st, q),
        Scope::Shortcuts => return keys(st, q),
        // The prefixed searches below, read from the query in its prefixed form.
        Scope::Calculator | Scope::Snippets | Scope::Dev | Scope::Web | Scope::Run => {}
    }
    let know = convert::Know {
        zones: &st.zones,
        rates: st.rates.as_ref(),
        rates_error: st.rates_error.as_deref(),
        h12: live.h12,
        now: jiff::Timestamp::now(),
    };
    // Opened with the selection and still showing it: what fits it first.
    if let Some(sel) = st.selection.as_ref().filter(|s| s.query == q) {
        return selected(sel, live, things, general(st, live, q, &know, Vec::new()));
    }
    let prefixed = |c: char| (scope.prefix() == Some(c)).then_some(q);
    if let Some(expr) = prefixed('=') {
        return answer(expr, &know, true)
            .map(|a| vec![Entry::Calc(a)])
            .unwrap_or_default();
    }
    // Saved texts: the one named by the first word first, filled with the words after it
    // (`;sig John`); then by name or by what they say.
    if let Some(f) = prefixed(';') {
        let f = f.trim();
        let (word, args) = f
            .split_once(char::is_whitespace)
            .map_or((f, ""), |(w, a)| (w, a.trim()));
        let keyed = |sn: &crate::config::Snippet| {
            sn.name.eq_ignore_ascii_case(word) && (args.is_empty() || sn.text.takes_argument())
        };
        let lower = f.to_lowercase();
        let named = live
            .snippets
            .iter()
            .filter(|sn| keyed(sn))
            .map(|sn| Entry::Snippet(sn, args));
        let found = live
            .snippets
            .iter()
            .filter(|sn| {
                !keyed(sn)
                    && (lower.is_empty()
                        || sn.name.to_lowercase().contains(&lower)
                        || sn.text.raw().to_lowercase().contains(&lower))
            })
            .map(|sn| Entry::Snippet(sn, ""));
        return named.chain(found).collect();
    }
    // Developer sources: SSH hosts, Zed projects, herdr workspaces, git projects.
    if let Some(f) = prefixed('@') {
        return dev::listed(f, st);
    }
    if let Some(term) = prefixed('?') {
        let term = term.trim();
        return if term.is_empty() {
            vec![]
        } else {
            vec![Entry::Web(term.to_string())]
        };
    }
    if let Some(cmd) = prefixed('>') {
        let cmd = cmd.trim();
        return if cmd.is_empty() {
            vec![]
        } else {
            vec![Entry::Run(cmd.to_string())]
        };
    }
    general(st, live, q, &know, things)
}

/// The text selected in the app in front, and what it fits, in this order (Alfred's universal
/// actions, Raycast's `{selection}`): what it is or holds (`things`: a link, a place in a file),
/// its answer (a sum, a conversion), every quicklink that takes an argument filled with it, it
/// copied transformed; then what it finds as any query, its fallbacks last.
fn selected<'a>(
    sel: &'a Selected,
    live: &'a Live,
    things: Vec<Entry<'a>>,
    found: Vec<Entry<'a>>,
) -> Vec<Entry<'a>> {
    use crate::paste::Transform;
    let t = sel.text.trim();
    let (answers, rest): (Vec<Entry<'a>>, Vec<Entry<'a>>) = found
        .into_iter()
        .filter(|e| !matches!(e, Entry::Quicklink(..)))
        .partition(|e| matches!(e, Entry::Calc(_) | Entry::Clock(_)));
    let (fallbacks, rest): (Vec<Entry<'a>>, Vec<Entry<'a>>) = rest
        .into_iter()
        .partition(|e| matches!(e, Entry::Run(_) | Entry::Web(_) | Entry::Files(_)));
    let mut out = things;
    out.extend(answers);
    out.extend(sends(&sel.text, live));
    out.extend(
        live.quicklinks
            .iter()
            .filter(|l| l.url.takes_argument())
            .map(|l| Entry::Quicklink(l, t)),
    );
    out.extend(
        // Pretty JSON when it parses: the one transform of a text kept (DESIGN-v2 §11, B7).
        [Transform::Json]
            .into_iter()
            .filter(|x| x.changes(&sel.text))
            .map(|x| Entry::Transform(x, &sel.text)),
    );
    out.extend(rest);
    out.truncate(MAX_RESULTS.saturating_sub(fallbacks.len()));
    out.extend(fallbacks);
    out
}

/// What a query with no prefix finds in All: what the query is (`things`, first of all), a
/// link by its key, apps and what is found like them, then windows, projects, apps' actions,
/// saved texts and files used lately, an answer and a clock on top, the fallbacks under it all.
fn general<'a>(
    st: &'a State,
    live: &'a Live,
    q: &'a str,
    know: &convert::Know<'_>,
    things: Vec<Entry<'a>>,
) -> Vec<Entry<'a>> {
    // A link's key and its words ("gh serde"): that link, first of all.
    let (word, args) = q
        .split_once(char::is_whitespace)
        .map_or((q, ""), |(w, a)| (w, a.trim()));
    let keyed = live.quicklinks.iter().find(|l| {
        !l.key.is_empty()
            && l.key.eq_ignore_ascii_case(word)
            && (args.is_empty() || l.url.takes_argument())
    });
    // Settings pages, scored like apps: the page's name like an app's, its everyday words like
    // an app's keywords ("blu" finds Bluetooth, "wifi" Network). Two letters at least: one
    // matched too much.
    let mut found: Vec<(i32, Entry<'_>)> = scored_apps(st, q, false)
        .into_iter()
        .map(|(v, a)| (v, Entry::App(a)))
        .collect();
    if q.chars().count() >= 2 {
        found.extend(pages(q).into_iter().take(3));
        // The system's switches, the same way: "dnd", "night", "wifi" flip them from here.
        found.extend(switches(q).into_iter().take(2));
        // Things to do, the same way: "airpods", "speakers", "lock", "power saver".
        let mut commands: Vec<(i32, Entry<'_>)> = Command::all(live)
            .into_iter()
            .filter_map(|c| Some((c.score(q)?, Entry::Command(c))))
            .collect();
        commands.sort_by_key(|p| std::cmp::Reverse(p.0));
        found.extend(commands.into_iter().take(3));
        // The registry's commands ("screenshot", "mute", "ocr"), the same way.
        found.extend(
            super::verbs::found(q, live.paste_stack.left())
                .into_iter()
                .take(3),
        );
        // Links by their names ("github"), opened with nothing typed for them.
        let mut links: Vec<(i32, Entry<'_>)> = live
            .quicklinks
            .iter()
            .filter(|l| keyed != Some(*l))
            .filter_map(|l| {
                Some((
                    apps::score_contains(q, &l.name)? * 3,
                    Entry::Quicklink(l, ""),
                ))
            })
            .collect();
        links.sort_by_key(|p| std::cmp::Reverse(p.0));
        found.extend(links.into_iter().take(2));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| title(&a.1).cmp(title(&b.1))));
    // After the apps (and what is found like them), in this order: open windows, the apps'
    // own actions, files used lately. Each kind gets a few rows of its own, so a long list of
    // weak app matches never hides the window that was meant.
    let later: Vec<Vec<Entry<'_>>> = if q.chars().count() >= 2 {
        vec![
            agents(q, st),
            windows(q, live, 3),
            dev::found(q, st),
            app_actions(q, st),
            snippets(q, live),
            recent_files(q, st),
        ]
    } else {
        Vec::new()
    };
    let first: Vec<Entry<'_>> = found.into_iter().map(|(_, e)| e).collect();
    // Never a dead end: what was typed can always be run (when it names a program), looked
    // up on the web or searched for among the files, at the bottom in the order set
    // (`[launcher] fallbacks`), so Enter on a query nothing matched still does something.
    let footer = q.chars().count() >= 2;
    // Not when a result is that program already (btop++ starts btop).
    let word = q.split_whitespace().next().unwrap_or("");
    let exe = footer
        && st.exe
        && !first.iter().take(MAX_RESULTS).any(|e| {
            matches!(e, Entry::App(a)
                if a.exec.split_whitespace().next().and_then(|c| c.rsplit('/').next()) == Some(word))
        });
    // A sum ("2+2") or a conversion ("5 km in mi", "time in tokyo") is answered on top.
    let answered = answer(q, know, false);
    // "timer 25m", "stopwatch", "alarm 7:30", "focus 50m" (and "focus stop"): started from
    // here, on top.
    let clock = crate::clocks::parse(q).filter(|a| {
        use crate::clocks::{Ask, Which};
        matches!(
            a,
            Ask::Timer(_)
                | Ask::Stopwatch
                | Ask::Alarm(..)
                | Ask::Focus(_)
                | Ask::Cancel(Which::Focus)
        )
    });
    // Every row on top or at the bottom takes its room from the results (the clock's did not:
    // nine rows, the panel a row taller).
    let always: Vec<Entry<'_>> = if footer {
        use crate::config::Fallback;
        live.command
            .fallbacks
            .iter()
            .filter_map(|f| match f {
                Fallback::Run => exe.then(|| Entry::Run(q.to_string())),
                Fallback::Web => Some(Entry::Web(q.to_string())),
                Fallback::Files => Some(Entry::Files(q.to_string())),
            })
            .collect()
    } else {
        Vec::new()
    };
    let room = MAX_RESULTS
        .saturating_sub(
            usize::from(answered.is_some())
                + usize::from(clock.is_some())
                + usize::from(keyed.is_some())
                + things.len(),
        )
        .saturating_sub(always.len());
    let mut out = fill(first, later, room);
    out.extend(always);
    if let Some(a) = clock {
        out.insert(0, Entry::Clock(a));
    }
    // "focus" alone: its lengths to start one with (Raycast's arguments as presets), on top.
    if q.trim().eq_ignore_ascii_case("focus") {
        for min in [50, 25] {
            out.insert(0, Entry::Clock(crate::clocks::Ask::Focus(min * 60_000)));
        }
        out.truncate(MAX_RESULTS);
    }
    if let Some(a) = answered {
        out.insert(0, Entry::Calc(a));
    }
    if let Some(l) = keyed {
        out.insert(0, Entry::Quicklink(l, args));
    }
    out.splice(0..0, things);
    out
}

/// Saved texts whose name starts a word with `q` (`;` lists them all): a few, below the apps.
fn snippets<'a>(q: &str, live: &'a Live) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let mut found: Vec<(i32, &crate::config::Snippet)> = live
        .snippets
        .iter()
        .filter_map(|sn| Some((apps::score_word(q, &sn.name)?, sn)))
        .collect();
    found.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    found
        .into_iter()
        .take(MAX)
        .map(|(_, sn)| Entry::Snippet(sn, ""))
        .collect()
}

/// What `text` is or holds (`plumb`), as rows: each thing the text alone tells, in the rules'
/// order, those the disk must make sure of once settled for this query (`State::plumbed`, keyed
/// by `key`). An absolute path with no line is the pasted path's row (`pasted_target`).
fn things<'a>(st: &State, text: &str, how: plumb::Read, key: &str) -> Vec<Entry<'a>> {
    let settled = st
        .plumbed
        .as_ref()
        .filter(|(k, _)| k == key)
        .map_or(&[][..], |(_, v)| v.as_slice());
    plumb::read(text, how)
        .into_iter()
        .filter(|t| {
            !(how == plumb::Read::Whole
                && matches!(t, plumb::Thing::Place { line: None, .. })
                && pasted_target(text).is_some())
        })
        .filter_map(|t| {
            if t.settled() {
                return Some(t);
            }
            settled
                .iter()
                .find(|s| s.kind() == t.kind() && s.text() == t.text())
                .cloned()
        })
        .map(Entry::Thing)
        .collect()
}

/// A desktop entry's categories that mark a developer's tool more than an app (freedesktop's
/// additional categories under Development, an IDE or an editor aside): CMake, a debugger's or
/// a profiler's front end, a translation tool. Left out of All with nothing asked of the user; the
/// Apps chip finds them.
const TOOLS: [&str; 5] = [
    "Building",
    "Debugger",
    "Profiling",
    "GUIDesigner",
    "Translation",
];

/// Whether All leaves `a` out: the user hid it (its menu's "Hide from Command"), or it is a tool.
fn left_out(st: &State, a: &apps::App) -> bool {
    let has = |c: &str| a.categories.split(';').any(|x| x == c);
    st.hidden.contains(&a.id) || (TOOLS.iter().any(|t| has(t)) && !has("IDE") && !has("TextEditor"))
}

/// Every app `q` finds, with its score (unsorted): nothing typed, the apps used most first.
/// `every`: the Apps scope's, the ones All leaves out (`left_out`) too.
fn scored_apps<'a>(st: &'a State, q: &str, every: bool) -> Vec<(i32, &'a apps::App)> {
    st.apps
        .iter()
        .filter(|a| every || !left_out(st, a))
        .filter_map(|a| {
            let count = *st.counts.get(&a.id).unwrap_or(&0) as i32;
            // Nothing typed: the apps you use most first, then the rest by name, so the list
            // is never bare (a new install showed only the search field).
            if q.is_empty() {
                return Some((count, a));
            }
            let best = [
                // Letters picked out in order only in the name ("vsc" finds Visual Studio
                // Code); the rest must contain the text as typed.
                apps::score(q, &a.name).map(|v| v * 3),
                apps::score_word(q, &a.generic),
                apps::score_word(q, &a.keywords),
                // The desktop file's own name, not its reverse-DNS prefix: "git" found every
                // com.github.* app first (Easy Effects, Skykeep: 2026-12-14).
                apps::score_word(q, id_name(&a.id)).map(|v| v / 2),
            ]
            .into_iter()
            .flatten()
            .max()?;
            // The app launched last time for these very words comes first again.
            let learned = st
                .learned
                .get(&q.trim().to_lowercase())
                .is_some_and(|id| *id == a.id);
            Some((
                best + count.min(50) * 4 + if learned { 10_000 } else { 0 },
                a,
            ))
        })
        .collect()
}

/// A desktop file id's own name: its last dotted part without `.desktop`
/// (`com.github.wwmm.easyeffects.desktop` is "easyeffects", `code.desktop` "code").
pub(super) fn id_name(id: &str) -> &str {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    id.rsplit('.').next().unwrap_or(id)
}

/// The Settings pages `q` finds, best first (every page for nothing typed, in their order).
fn pages<'a>(q: &str) -> Vec<(i32, Entry<'a>)> {
    let mut pages: Vec<(i32, Entry<'_>)> = crate::panels::settings::Page::all()
        .filter_map(|p| {
            let best = [
                apps::score_word(q, p.name()).map(|v| v * 3),
                apps::score_word(q, p.words()),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((best, Entry::Setting(p)))
        })
        .collect();
    pages.sort_by_key(|p| std::cmp::Reverse(p.0));
    pages
}

/// The system switches `q` finds, best first.
fn switches<'a>(q: &str) -> Vec<(i32, Entry<'a>)> {
    let mut switches: Vec<(i32, Entry<'_>)> = Switch::ALL
        .into_iter()
        .filter_map(|w| {
            let best = [
                apps::score_word(q, w.name()).map(|v| v * 3),
                apps::score_word(q, w.words()),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((best, Entry::Switch(w)))
        })
        .collect();
    switches.sort_by_key(|p| std::cmp::Reverse(p.0));
    switches
}

/// The Apps scope: every app `q` finds as All ranks them, then their own actions.
fn apps_only<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let mut scored = scored_apps(st, q, true);
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    let first = scored.into_iter().map(|(_, a)| Entry::App(a)).collect();
    let later = if q.chars().count() >= 2 {
        vec![app_actions(q, st)]
    } else {
        Vec::new()
    };
    fill(first, later, usize::MAX)
}

/// The Settings scope: its switches, then its pages.
fn settings_only<'a>(q: &str) -> Vec<Entry<'a>> {
    let sw = if q.is_empty() {
        Vec::new()
    } else {
        switches(q)
    };
    sw.into_iter().chain(pages(q)).map(|(_, e)| e).collect()
}

/// The Files scope: the home folder's files found for `keyed` (`/` and the words), once the
/// search for it is in.
fn files<'a>(st: &'a State, keyed: &str) -> Vec<Entry<'a>> {
    if st.files.0 != keyed {
        return Vec::new();
    }
    // Files only (`services::search::list` skips folders).
    st.files
        .1
        .iter()
        .map(|p| Entry::File(p.clone(), false))
        .collect()
}

/// The answer to `q`: its calculation when it is one (`calc::bare` says when a query typed
/// without `=` is; with it, `explicit`, any is), else the conversion it asks for.
fn answer(q: &str, know: &convert::Know<'_>, explicit: bool) -> Option<convert::Answer> {
    let q = q.trim();
    (explicit || calc::bare(q))
        .then(|| calc::solve(q, know))
        .flatten()
        .or_else(|| convert::convert(q, know))
}

/// A project whose name matches `q` (two letters at least): a new Claude Code session in it,
/// and its recent sessions to resume, for the best-matching project only.
fn agents<'a>(q: &str, st: &'a State) -> Vec<Entry<'a>> {
    let Some((_, p)) = st
        .projects
        .iter()
        .filter_map(|p| Some((apps::score_contains(q, &p.name)?, p)))
        .max_by_key(|(v, _)| *v)
    else {
        return Vec::new();
    };
    std::iter::once(Entry::Agent(p, None))
        .chain(p.recent.iter().take(2).map(|r| Entry::Agent(p, Some(r))))
        .collect()
}

/// The open windows whose title or app matches `q`, best first (the most recently used of
/// equal ones), a few at most: KRunner's Windows runner and GNOME's window search find them the
/// same way. Only the text as typed counts (scattered letters found nearly every title).
fn windows<'a>(q: &str, live: &'a Live, max: usize) -> Vec<Entry<'a>> {
    let mut found: Vec<(i32, &crate::services::hyprland::Window)> = live
        .windows
        .iter()
        .filter_map(|w| {
            let best = [
                apps::score_contains(q, &w.title).map(|v| v * 2),
                apps::score_contains(q, &apps::name_for_class(&w.class)).map(|v| v * 2),
                apps::score_word(q, &w.class),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((best, w))
        })
        .collect();
    found.sort_by_key(|(v, w)| (std::cmp::Reverse(*v), w.focus));
    found
        .into_iter()
        .take(max)
        .map(|(_, w)| Entry::Window(w))
        .collect()
}

/// Apps' own actions ("New Private Window") that match `q`, a few at most, as KRunner's and
/// Windows' jump lists find them: by the action's own name ("private", three letters at
/// least), by the app's name and then the action's ("firefox priv"), or every action of an
/// app whose name starts with what is typed ("firefox"), below the app itself. The apps used
/// most come first among equals.
fn app_actions<'a>(q: &str, st: &'a State) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let long = q.chars().count() >= 3;
    let ql = q.to_lowercase();
    let mut found: Vec<(i32, Entry<'a>)> = Vec::new();
    for a in st.apps.iter().filter(|a| !a.actions.is_empty()) {
        let used = (*st.counts.get(&a.id).unwrap_or(&0) as i32).min(50) * 4;
        let under = (long && a.name.to_lowercase().starts_with(&ql)).then_some(400);
        for act in &a.actions {
            let own = long.then(|| apps::score_word(q, &act.name)).flatten();
            let pair = q.split_once(' ').and_then(|(app, rest)| {
                let app = apps::score_word(app, &a.name)?;
                let act = apps::score_word(rest.trim(), &act.name)?;
                Some((app + act) / 2)
            });
            if let Some(best) = [own, pair, under].into_iter().flatten().max() {
                found.push((best + used, Entry::AppAction(a, act)));
            }
        }
    }
    // Stable: an app's actions keep their own order among equals.
    found.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    found.into_iter().take(MAX).map(|(_, e)| e).collect()
}

/// Files used lately whose name contains `q`, the most recently used first among equals: found
/// by name in the desktop's recently-used list, never by searching the disk (`/` does that).
fn recent_files<'a>(q: &str, st: &State) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let mut found: Vec<(i32, &PathBuf)> = st
        .recent
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy();
            Some((apps::score_contains(q, &name)?, p))
        })
        .collect();
    found.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    found
        .into_iter()
        .take(MAX)
        // Files only (`services::recent::files` keeps files).
        .map(|(_, p)| Entry::File(p.clone(), false))
        .collect()
}

/// The rows shown, `room` at most: the apps (and what is found like them) first, then each
/// later kind in order. Every kind with matches keeps its rows; the apps give up the room the others need,
/// down to a few of their own.
pub(super) fn fill<'a>(
    first: Vec<Entry<'a>>,
    later: Vec<Vec<Entry<'a>>>,
    room: usize,
) -> Vec<Entry<'a>> {
    /// The apps keep at least this many rows when they have them.
    const KEEP: usize = 3;
    let others: usize = later.iter().map(Vec::len).sum();
    let take = room.saturating_sub(others).max(KEEP.min(room));
    let mut out: Vec<Entry<'a>> = first.into_iter().take(take).collect();
    for kind in later {
        out.extend(kind);
    }
    out.truncate(room);
    out
}

/// An entry's name, for ordering equal scores.
pub(super) fn title<'a>(e: &'a Entry<'_>) -> &'a str {
    match e {
        Entry::App(a) => &a.name,
        Entry::Setting(p) => p.name(),
        Entry::Switch(w) => w.name(),
        Entry::Quicklink(l, _) => &l.name,
        Entry::Command(c) => c.panel().unwrap_or(""),
        _ => "",
    }
}

/// Whether `word` is a program on PATH (in the list `apps::programs` keeps).
pub(super) fn on_path(st: &State, word: &str) -> bool {
    !word.is_empty() && !word.contains('/') && st.programs.contains(word)
}

pub(super) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The home folder's files, listed off the UI thread (`services::search::list`). Without HOME
/// there is no home folder to list, and that is said (an empty one listed the folder the
/// shell started in).
pub(super) fn list_files() -> Task<Message> {
    let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) else {
        return Task::done(Message::Failed(
            "HOME is not set: there is no home folder to search".into(),
        ));
    };
    let _ = home;
    read(
        "Listing the home folder's files",
        // One listing for the shell's searches, walked again past a few seconds old.
        || crate::services::search::home_listing(HOME_FRESH).unwrap_or_default(),
        Message::Listed,
    )
}

/// The `/` query's files, ranked from the listing (`rank_files`), kept for the query they
/// answer; before the listing is in, the last results narrowed to what still matches, so the
/// list never empties between keystrokes.
pub(super) fn rank_query(st: &mut State) {
    // Keyed as the Files scope keys it (`/` and the words), the chip chosen or `/` typed.
    if scope::current(st) != Scope::Files {
        return;
    }
    let q = scope::effective(st);
    let Some(term) = q.strip_prefix('/') else {
        return;
    };
    let found = match &st.listed {
        Some(l) => crate::services::search::rank(l, term, std::time::SystemTime::now(), FILES_MAX)
            .into_iter()
            .map(|l| l.path.clone())
            .collect(),
        None => {
            let words = words(term);
            st.files
                .1
                .iter()
                .filter(|p| {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    !words.is_empty() && words.iter().all(|w| name.contains(w.as_str()))
                })
                .cloned()
                .collect()
        }
    };
    st.files = (q, found);
}

fn words(term: &str) -> Vec<String> {
    term.split_whitespace().map(str::to_lowercase).collect()
}

/// How old the home listing may be before a search walks it again (`search::home_listing`).
pub const HOME_FRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// The most files a search lists (its list scrolls).
const FILES_MAX: usize = 100;

/// A system switch the launcher flips: one of the shell's changes (app::Change), so it acts
/// exactly as the control centre's tile does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Wifi,
    Bluetooth,
    Airplane,
    Dnd,
    NightLight,
    Caffeine,
    GameMode,
    Present,
}

impl Switch {
    pub const ALL: [Switch; 8] = [
        Switch::Wifi,
        Switch::Bluetooth,
        Switch::Airplane,
        Switch::Dnd,
        Switch::NightLight,
        Switch::Caffeine,
        Switch::GameMode,
        Switch::Present,
    ];

    /// Its Desk tile's name (`quick::TILES`): one name in both places.
    pub fn name(self) -> &'static str {
        crate::panels::desk::column::quick::name(self.tile())
    }

    /// Everyday words it is found by.
    pub fn words(self) -> &'static str {
        match self {
            Switch::Wifi => "wifi wireless internet network",
            Switch::Bluetooth => "bt headphones airpods",
            Switch::Airplane => "flight plane offline radios",
            Switch::Dnd => "dnd quiet silence focus notifications",
            Switch::NightLight => "warm blue light eyes evening",
            Switch::Caffeine => "awake sleep coffee stay on",
            Switch::GameMode => "games gaming performance",
            Switch::Present => "present presentation projector mirror duplicate screen slides",
        }
    }

    pub fn icon(self) -> crate::ui::Icon {
        use crate::ui::Icon;
        match self {
            Switch::Wifi => Icon::Wifi,
            Switch::Bluetooth => Icon::Bluetooth,
            Switch::Airplane => Icon::Plane,
            Switch::Dnd => Icon::BellOff,
            Switch::NightLight => Icon::Sunset,
            Switch::Caffeine => Icon::Coffee,
            Switch::GameMode => Icon::Gamepad2,
            Switch::Present => Icon::ScreenShare,
        }
    }

    /// Its glyph as its Desk tile draws it now (`quick::icon`); its own when the tile is not
    /// there (Present with one screen). Command's rows drew full bars for Wi-Fi joined to
    /// nothing, beside the tile's state in words (CONSISTENCY-2026-12-16 A6).
    pub fn icon_now(self, cx: &Cx<'_>) -> crate::ui::Icon {
        crate::panels::desk::column::quick::icon(cx, self.tile()).unwrap_or(self.icon())
    }

    /// Its Desk tile's id (`desk::TILES`).
    fn tile(self) -> &'static str {
        match self {
            Switch::Wifi => "wifi",
            Switch::Bluetooth => "bluetooth",
            Switch::Airplane => "airplane",
            Switch::Dnd => "dnd",
            Switch::NightLight => "night-light",
            Switch::Caffeine => "caffeine",
            Switch::GameMode => "game",
            Switch::Present => "present",
        }
    }

    /// Its row's second line: its Desk tile's state line, word for word ("Home", "Until
    /// 2:30 PM", "AirPods · 80%", "Off"), so the two places say one thing one way
    /// (DESIGN-SYSTEM §9 rule 9). They differed: "On · Home" here, the time in 24 h against the user's
    /// 12 h clock, "4500 K" written by hand, "2 devices" against the tile's "2 connected". Off
    /// with no tile now (Present with one screen, which cannot be on).
    pub fn status(self, cx: &Cx<'_>) -> String {
        crate::panels::desk::column::quick::state(cx, self.tile())
            .unwrap_or_else(|| "Off".to_string())
    }

    pub fn change(self) -> crate::panels::action::Change {
        use crate::panels::action::Change;
        match self {
            Switch::Wifi => Change::FlipWifi,
            Switch::Bluetooth => Change::FlipBluetooth,
            Switch::Airplane => Change::Airplane,
            Switch::Dnd => Change::Dnd,
            Switch::NightLight => Change::NightLight,
            Switch::Caffeine => Change::Caffeine,
            Switch::GameMode => Change::GameMode,
            Switch::Present => Change::Present,
        }
    }
}

/// The shell's live state the launcher's commands are made from, read from the shell at the
/// moment the list is made (by the view and by the update alike, so row `i` is the same in
/// both): paired devices, sound outputs, networks it can join at once, the power mode.
#[derive(Clone, Debug, Default)]
pub struct Live {
    /// Paired Bluetooth devices: (path, name, connected, its glyph).
    pub devices: Vec<(String, String, bool, Icon)>,
    /// Sound outputs: (node name, what it is, in use, its glyph).
    pub outputs: Vec<(String, String, bool, Icon)>,
    /// Wi-Fi networks in range it can join without a password (saved or open).
    pub networks: Vec<crate::services::network::Network>,
    /// The power mode now (none: no power-profiles service).
    pub profile: Option<crate::services::power::Profile>,
    /// The open windows (special workspaces' too), as the compositor last reported them.
    pub windows: Vec<crate::services::hyprland::Window>,
    /// Times read as 1:05 pm (`[clock] format = "12h"`).
    pub h12: bool,
    /// Where a window can be moved: the workspaces there are and the other monitors.
    pub places: crate::panels::window_menu::Places,
    /// Saved texts (`[[snippets]]`).
    pub snippets: Vec<crate::config::Snippet>,
    /// Links (`[[quicklinks]]`).
    pub quicklinks: Vec<crate::config::Quicklink>,
    /// `[launcher]`: the rows always offered, in order.
    pub command: crate::config::CommandConfig,
    /// The clipboard entries queued to paste.
    pub paste_stack: crate::paste::Stack,
    /// The clipboard entry whose copy still has its HTML (pasted as Markdown).
    pub html_entry: Option<u64>,
    /// Where `kestrel back` goes after a jump kestrel made (`app::back::after_jump`).
    pub back: Option<crate::services::hyprland::Window>,
    /// The coding agents in herdr panes that text can be sent to.
    pub agents: Vec<AgentPane>,
    /// Why nothing may be sent to them now (locked, or the screen shared).
    pub agents_refused: Option<&'static str>,
    /// The editor a place in a file opens in (`editor` in config.toml, else $VISUAL, $EDITOR).
    pub editor: Option<String>,
}

impl Live {
    pub fn of(cx: &Cx<'_>) -> Live {
        Live {
            devices: cx
                .bt
                .devices
                .iter()
                .filter(|d| d.paired)
                .map(|d| {
                    (
                        d.path.clone(),
                        d.name.clone(),
                        d.connected,
                        crate::panels::desk::bt_page::device_icon(d),
                    )
                })
                .collect(),
            outputs: cx
                .audio
                .sinks
                .iter()
                .map(|d| {
                    (
                        d.name.clone(),
                        d.description.clone(),
                        d.name == cx.audio.default_sink,
                        crate::panels::desk::sound::output_icon(d),
                    )
                })
                .collect(),
            networks: cx
                .net
                .networks
                .iter()
                .filter(|n| crate::panels::action::Change::join(n).is_some())
                .cloned()
                .collect(),
            profile: cx.power.profile,
            windows: cx.hypr.windows.clone(),
            h12: cx.config.clock.format == crate::ui::fmt::ClockFormat::H12,
            places: crate::panels::window_menu::Places::of(cx.hypr),
            snippets: cx.config.snippets.clone(),
            quicklinks: cx.config.quicklinks.clone(),
            command: cx.config.command.clone(),
            paste_stack: cx.paste_stack.clone(),
            html_entry: crate::services::clipboard::html_entry(),
            back: crate::panels::cx::after_jump(cx.back, cx.hypr).cloned(),
            agents_refused: cx.agents_refused,
            editor: super::plumb::editor(cx.config.editor.as_deref()),
            agents: cx
                .agents
                .iter()
                .filter_map(|s| {
                    let pane = s.herdr_pane.clone()?;
                    let label = [&s.name, &s.title]
                        .into_iter()
                        .find(|n| !n.is_empty())
                        .cloned()
                        .unwrap_or_else(|| {
                            s.cwd
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        });
                    let detail = format!("Pane {pane}");
                    Some(AgentPane {
                        label,
                        pane,
                        detail,
                    })
                })
                .collect(),
        }
    }
}

/// The apps other than by default that open `p`'s kind (by its name: nothing is read), a few
/// at most, by name.
pub(super) fn opens<'a>(st: &'a State, p: &std::path::Path) -> Vec<&'a apps::App> {
    const MAX: usize = 3;
    let Some(kind) = p
        .file_name()
        .and_then(|n| crate::services::open::type_by_name(&n.to_string_lossy()))
    else {
        return Vec::new();
    };
    let mut v: Vec<&apps::App> = st
        .apps
        .iter()
        .filter(|a| {
            a.mime
                .split(';')
                .any(|m| !m.is_empty() && crate::services::open::is_a(&kind, m))
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(st.counts.get(&a.id).copied().unwrap_or(0)));
    v.truncate(MAX);
    v
}

/// What the selection is or holds first (`plumb`): what Enter does with it. A thing that needs
/// a repository to be sure of (a commit, `#123`) is not taken from it unasked.
pub(super) fn selection_thing(t: &str) -> Option<plumb::Thing> {
    plumb::read(t, plumb::Read::Scan)
        .into_iter()
        .find(plumb::Thing::usable)
}

/// What Enter does with the selection, in words: its thing's default, else a web search.
pub(super) fn selection_default(t: &str, live: &Live) -> String {
    match selection_thing(t) {
        Some(thing) => match plumb::verbs(&thing).first() {
            Some(v) => plumb::label(&thing, *v, live.editor.as_deref()),
            None => "Search the web".into(),
        },
        None => "Search the web".into(),
    }
}

/// The selection's actions (Alfred's universal actions, Raycast's `{selection}`): its default
/// (`selection_default`), its thing's other actions and the other things in it, then the web
/// search, pretty JSON when it parses, each quicklink that takes an argument filled with it,
/// and typed into a coding agent's pane.
pub(super) fn selection_actions<'a>(
    text: &'a std::sync::Arc<str>,
    live: &'a Live,
) -> Vec<Entry<'a>> {
    let t: &str = text;
    let t_trim = t.trim();
    let mut v = vec![Entry::Selection(t)];
    let things: Vec<plumb::Thing> = plumb::read(t, plumb::Read::Scan)
        .into_iter()
        .filter(plumb::Thing::usable)
        .collect();
    if let Some((first, rest)) = things.split_first() {
        v.extend(
            plumb::verbs(first)
                .into_iter()
                .skip(1)
                .map(|vb| Entry::ThingDo(first.clone(), vb)),
        );
        v.extend(rest.iter().cloned().map(Entry::Thing));
        v.push(Entry::Web(t_trim.to_string()));
    }
    if crate::paste::Transform::Json.changes(t) {
        v.push(Entry::Transform(crate::paste::Transform::Json, t));
    }
    v.extend(
        live.quicklinks
            .iter()
            .filter(|l| l.url.takes_argument())
            .map(|l| Entry::Quicklink(l, t_trim)),
    );
    v.extend(sends(text, live));
    v
}

/// `text` pasted into each coding agent's pane (`herdr::paste`, never submitted: P4), one row
/// per pane, each sharing the one copy of it.
pub(super) fn sends<'a>(
    text: &std::sync::Arc<str>,
    live: &'a Live,
) -> impl Iterator<Item = Entry<'a>> {
    let text = text.clone();
    live.agents
        .iter()
        .map(move |a| Entry::SendTo(text.clone(), a))
}

/// The panels a command opens: (`kestrel toggle` name, what it is, everyday words, icon).
pub(super) const PANELS: [(&str, &str, &str, Icon); 13] = [
    (
        "desk",
        DeskPage::Main.name(),
        "control centre quick settings toggles volume brightness",
        DeskPage::Main.icon(),
    ),
    (
        "notifications",
        DeskPage::Notifications.name(),
        "messages alerts history",
        DeskPage::Notifications.icon(),
    ),
    (
        "clipboard",
        "Clipboard",
        "copied paste history",
        Icon::Clipboard,
    ),
    ("emoji", "Emoji", "smiley emoticon symbols", Icon::Smile),
    (
        "wallpaper",
        "Wallpaper",
        "background picture desktop",
        Icon::Image,
    ),
    (
        "calendar",
        DeskPage::Calendar.name(),
        "date month events",
        DeskPage::Calendar.icon(),
    ),
    (
        "weather",
        DeskPage::Weather.name(),
        "forecast temperature rain",
        DeskPage::Weather.icon(),
    ),
    // The Desk's pages by their one name and icon (`DeskPage::name`, DESIGN-SYSTEM §9 rule 9).
    (
        "media",
        DeskPage::Now.name(),
        "music player song media",
        DeskPage::Now.icon(),
    ),
    (
        "overview",
        "Overview",
        "windows workspaces",
        Icon::AppWindow,
    ),
    // The machine and the apps using it: the Desk's System page (the bar's system monitor's
    // door, 2026-12-24; Command's Running scope until then), by its one name and icon.
    (
        "monitor",
        DeskPage::System.name(),
        "system monitor cpu memory apps processes usage temperature disk task manager",
        DeskPage::System.icon(),
    ),
    // Its one name and glyph, as the island says a screenshot taken (DESIGN-SYSTEM §10 #17).
    (
        "capture",
        "Screenshot",
        "screen capture record snip",
        Icon::Camera,
    ),
    (
        "keys",
        "Shortcuts",
        "keyboard keybinds cheatsheet keys",
        Icon::Keyboard,
    ),
    ("power", "Power menu", "session", Icon::Power),
];

use crate::ui::Icon;

/// Something the launcher does in the system, found by typing: open a panel, a session action,
/// connect a device, change the sound output, join a network, set the power mode. Each is the
/// change the control centre or the power menu makes, so it acts exactly as they do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A panel (`PANELS[i]`).
    Open(usize),
    Session(crate::panels::power::Action),
    Device {
        path: String,
        name: String,
        connected: bool,
        /// Its glyph (`bt_page::device_icon`).
        icon: Icon,
    },
    Output {
        name: String,
        description: String,
        current: bool,
        /// Its glyph (`sound::output_icon`).
        icon: Icon,
    },
    Network(String),
    Profile(crate::services::power::Profile, bool),
}

impl Command {
    /// Every command there is now.
    pub fn all(live: &Live) -> Vec<Command> {
        use crate::panels::power::Action;
        use crate::services::power::Profile;
        let mut v: Vec<Command> = (0..PANELS.len()).map(Command::Open).collect();
        v.extend(
            [
                Action::Lock,
                Action::Sleep,
                Action::LogOut,
                Action::Restart,
                Action::ShutDown,
            ]
            .map(Command::Session),
        );
        v.extend(
            live.devices
                .iter()
                .map(|(path, name, connected, icon)| Command::Device {
                    path: path.clone(),
                    name: name.clone(),
                    connected: *connected,
                    icon: *icon,
                }),
        );
        v.extend(
            live.outputs
                .iter()
                .map(|(name, description, current, icon)| Command::Output {
                    name: name.clone(),
                    description: description.clone(),
                    current: *current,
                    icon: *icon,
                }),
        );
        v.extend(
            live.networks
                .iter()
                .map(|n| Command::Network(n.ssid.clone())),
        );
        if let Some(now) = live.profile {
            v.extend(
                [Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                    .map(|p| Command::Profile(p, p == now)),
            );
        }
        v
    }

    pub fn title(&self) -> String {
        match self {
            Command::Open(i) => PANELS[*i].1.to_string(),
            Command::Session(a) => a.label().to_string(),
            Command::Device {
                name, connected, ..
            } => format!(
                "{} {name}",
                if *connected { "Disconnect" } else { "Connect" }
            ),
            Command::Output { description, .. } => description.clone(),
            Command::Network(ssid) => format!("Join {ssid}"),
            Command::Profile(p, _) => p.label().to_string(),
        }
    }

    /// Its row's second line: what kind of thing it is (and whether it is the one in use).
    pub fn kind(&self) -> &'static str {
        match self {
            Command::Open(_) => "Open",
            Command::Session(_) => "Session",
            Command::Device { .. } => "Bluetooth",
            Command::Output { current: true, .. } => "Sound output \u{b7} In use",
            Command::Output { .. } => "Sound output",
            Command::Network(_) => "Wi-Fi",
            Command::Profile(_, true) => "Power mode \u{b7} In use",
            Command::Profile(..) => "Power mode",
        }
    }

    /// Everyday words it is found by, beside its title.
    fn words(&self) -> &'static str {
        match self {
            Command::Open(i) => PANELS[*i].2,
            Command::Session(_) => "session power computer",
            Command::Device { .. } => "bluetooth device headphones",
            Command::Output { .. } => "sound output audio speakers headphones",
            Command::Network(_) => "wifi network wireless join",
            Command::Profile(..) => "power mode profile battery performance saver",
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Command::Open(i) => PANELS[*i].3,
            Command::Session(a) => a.icon(),
            Command::Device { icon, .. } | Command::Output { icon, .. } => *icon,
            Command::Network(_) => Icon::Wifi,
            Command::Profile(p, _) => crate::panels::desk::profile_icon(*p),
        }
    }

    /// What it asks before it acts ("Restart?"): the first press arms it, the second does it,
    /// as the power menu asks.
    pub fn confirm(&self) -> Option<&'static str> {
        match self {
            Command::Session(a) => a.confirm(),
            _ => None,
        }
    }

    /// The `kestrel toggle` name of the panel it opens.
    pub fn panel(&self) -> Option<&'static str> {
        match self {
            Command::Open(i) => Some(PANELS[*i].0),
            _ => None,
        }
    }

    /// How well it matches `q`, scored as switches are (its title counts most).
    pub fn score(&self, q: &str) -> Option<i32> {
        [
            apps::score_word(q, &self.title()).map(|v| v * 3),
            apps::score_word(q, self.words()),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

/// The Shortcuts scope's rows: every described shortcut whose words, category or keys hold
/// `q` (all of them with nothing typed), under its category, in the order read.
fn keys<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let groups = match st.keys.as_ref() {
        // Not read yet: a moment (the list fills as the answer comes).
        None => return Vec::new(),
        // Said, never an empty list (as the shortcuts sheet said it).
        Some(Err(why)) => return vec![Entry::Failed(why.as_str())],
        Some(Ok(g)) if g.is_empty() => {
            return vec![Entry::Failed(
                "No shortcut in the Hyprland configuration has a description",
            )];
        }
        Some(Ok(g)) => g,
    };
    let q = q.trim();
    let finds = |s: &str| q.is_empty() || crate::ui::find_folded(s, q, 0).is_some();
    groups
        .iter()
        .enumerate()
        .flat_map(|(g, (name, binds))| {
            let all = finds(name);
            binds
                .iter()
                .filter(move |b| all || finds(&b.what) || finds(&b.keys.join(" ")))
                .map(move |b| Entry::Key(b, g))
        })
        .collect()
}

/// A Shortcuts heading's name: its category as read.
pub(super) fn key_heading(st: &State, s: super::scope::Section) -> Option<String> {
    let super::scope::Section::Keys(g) = s else {
        return None;
    };
    match st.keys.as_ref() {
        Some(Ok(groups)) => groups.get(g).map(|(name, _)| name.clone()),
        _ => None,
    }
}
