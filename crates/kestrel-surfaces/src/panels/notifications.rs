//! Notifications: the one notification card (`card`: the Desk's section and page draw it, and
//! the banner is it), and the list's model the Desk's Notifications page and section draw
//! (`desk::column::notes`): its groups by app and kind (People, Agents and dev, System, Apps:
//! POWER-USERS U5), its search and its keyboard.

#![deny(clippy::disallowed_methods)]

use super::action::{Action as Act, Note};
use crate::services::icons;
use crate::services::notifications::{Image, Notification};
use crate::theme::{Height, Ink, Role, Scheme, Space, Surface, Width};
use crate::ui::core::View;
use crate::ui::{self, Icon, Kit, Shape};
use std::collections::BTreeSet;
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub enum Message {
    Dismiss(u32),
    Action(u32, String),
    /// The card pressed with no action of its own: its app brought forward.
    Activate(u32),
    ClearAll,
    /// A group (by app) opened to show every message as its own card, or folded back.
    Open(String, bool),
    /// The messages a group's card counts dismissed (its app, to fold it, and their ids: only
    /// those the list shows, never ones a search or a kind hides, nor an agent's own notices).
    DismissGroup(String, Vec<u32>),
    /// A message's cut text shown in full, or cut again (its arrow).
    More(u32, bool),
    /// The pointer came onto a banner or left it: its time stops meanwhile.
    Hover(u32, bool),
    /// An app's notifications set to show (0), quiet (1) or off (2), or off for an hour (3) or
    /// until tomorrow morning (4).
    Rule(String, u8),
    /// The list narrowed to what contains this.
    Query(String),
    /// The search field pressed: typing goes there.
    Search,
    /// The list narrowed to one kind (None: every kind).
    Kind(Option<Kind>),
    /// An app's notifications come through Do not disturb and a focus session, or no longer
    /// (`[notifications] through`).
    Through(String, bool),
    /// What was dismissed last brought back (Restore, Ctrl+Z).
    Restore,
    /// Answer a message in place (its Reply): its field opens on its card.
    Reply(u32),
    /// The answer as typed.
    ReplyTyped(String),
    /// Enter in the answer's field: sent to its app.
    ReplySend,
}

/// What kind of thing a notification is, as the Desk groups them (POWER-USERS U5, after
/// Superhuman's splits): people writing to you, your agents and tools, the system, other apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    People,
    Dev,
    System,
    Apps,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::People, Kind::Dev, Kind::System, Kind::Apps];

    pub fn name(self) -> &'static str {
        match self {
            Kind::People => "People",
            Kind::Dev => "Agents and dev",
            Kind::System => "System",
            Kind::Apps => "Apps",
        }
    }
}

/// `n`'s kind: kestrel's own by what it is about (an agent's, else the system's); then the
/// spec's `category` hint (`im`, `email`, `call`, `presence`: people; `device`, `network`: the
/// system); then its app's desktop entry `Categories` (the freedesktop menu's registered
/// categories); anything else an app's.
pub fn kind_of(n: &Notification) -> Kind {
    if n.app == "kestrel" {
        let agent = n.app_icon == Icon::Claude.name() || n.own.agent();
        return if agent { Kind::Dev } else { Kind::System };
    }
    let c = n.category.as_str();
    let class = |p: &str| c == p || c.strip_prefix(p).is_some_and(|r| r.starts_with('.'));
    if ["im", "email", "call", "presence"].into_iter().any(class) {
        return Kind::People;
    }
    if ["device", "network"].into_iter().any(class) {
        return Kind::System;
    }
    let cats = crate::services::apps::categories_for_class(if n.desktop.is_empty() {
        &n.app
    } else {
        &n.desktop
    });
    let has = |names: &[&str]| cats.split(';').any(|c| names.contains(&c));
    if has(&[
        "InstantMessaging",
        "Chat",
        "Email",
        "Telephony",
        "VideoConference",
        "ContactManagement",
    ]) {
        Kind::People
    } else if has(&[
        "Development",
        "IDE",
        "TerminalEmulator",
        "RevisionControl",
        "Debugger",
    ]) {
        Kind::Dev
    } else if has(&[
        "System",
        "Settings",
        "PackageManager",
        "Monitor",
        "Security",
        "HardwareSettings",
    ]) {
        Kind::System
    } else {
        Kind::Apps
    }
}

/// What a search found in a notification: which of its texts hold the words typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub app: bool,
    pub title: bool,
    pub body: bool,
}

/// Whether `n` is found by `q` (already trimmed; empty finds everything) and where: its app,
/// its title or its text, letters matched whatever their case. In memory, nothing allocated:
/// the list narrows as each key is typed.
pub fn hit(n: &Notification, q: &str) -> Option<Hit> {
    if q.is_empty() {
        return Some(Hit::default());
    }
    let h = Hit {
        app: ui::find_folded(&n.app, q, 0).is_some(),
        title: ui::find_folded(&n.summary, q, 0).is_some(),
        body: ui::find_folded(&n.body, q, 0).is_some(),
    };
    (h.app || h.title || h.body).then_some(h)
}

/// What a notification's group is: its app, or for kestrel's own notices what they are about
/// (their icon: a recording, a screenshot, the battery), since kestrel is the system and its
/// notices are of unrelated kinds ("kestrel · and 18 more" over a recording hid a screenshot).
pub fn source(n: &Notification) -> String {
    if n.app == "kestrel" && !n.app_icon.is_empty() {
        format!("kestrel:{}", n.app_icon)
    } else {
        n.app.clone()
    }
}

/// The list as shown: what `q` finds of `kind` (None: every kind; a search reaches the history
/// too, `shown`), one group per source
/// (`source`), the newest first; with every kind, the kinds in their order (People first), each group in
/// its kind's place, so the keyboard goes down the list as it is drawn.
pub fn groups<'a>(
    list: &'a [Notification],
    q: &str,
    kind: Option<Kind>,
) -> Vec<Vec<&'a Notification>> {
    let mut groups: Vec<Vec<&Notification>> = Vec::new();
    let found = list
        .iter()
        .rev()
        .filter(|n| shown(n, q))
        .filter(|n| hit(n, q).is_some())
        .filter(|n| kind.is_none_or(|k| kind_of(n) == k));
    for n in found {
        match groups.iter_mut().find(|g| source(g[0]) == source(n)) {
            Some(g) => g.push(n),
            None => groups.push(vec![n]),
        }
    }
    // A stable sort: within a kind, newest first as found.
    groups.sort_by_key(|g| Kind::ALL.iter().position(|k| *k == kind_of(g[0])));
    groups
}

/// kestrel's own notice of an agent's state (its banner): the Desk's Agents section shows the
/// session itself, so it is never also a Notifications row (DESIGN-v2 §11 rule 3).
pub fn agents_own(n: &Notification) -> bool {
    n.own.agent()
}

/// Whether `n` is kept to be found: everything but an agent's own notice (the Agents section
/// shows the session itself), the history included.
pub fn kept(n: &Notification) -> bool {
    !agents_own(n)
}

/// Whether `n` is one the Notifications list shows: the one set the Desk's page and section
/// (empty or not, their count) and the bell's count all read. An agent's own notice is not,
/// nor the history (`history::needs_him`: an ordinary notice read and past its time), which
/// only a search finds (`shown`).
pub fn listed(n: &Notification) -> bool {
    kept(n)
        && n.own != crate::services::notifications::Own::Capture
        && crate::history::needs_him(n, SystemTime::now())
}

/// Whether the list shows `n` while `q` (trimmed) is searched: what is listed, and with a
/// search the history too.
fn shown(n: &Notification, q: &str) -> bool {
    if q.is_empty() { listed(n) } else { kept(n) }
}

/// How many of `list` the Notifications list shows (`listed`).
pub fn listed_count(list: &[Notification]) -> usize {
    list.iter().filter(|n| listed(n)).count()
}

/// How many of `list` are kept to be found (`kept`): the list and its history.
pub fn kept_count(list: &[Notification]) -> usize {
    list.iter().filter(|n| kept(n)).count()
}

/// How many of `list` each kind holds for `q` (the kinds' chips).
pub fn counts(list: &[Notification], q: &str) -> [usize; 4] {
    let mut n = [0; 4];
    for x in list.iter().filter(|x| shown(x, q) && hit(x, q).is_some()) {
        if let Some(i) = Kind::ALL.iter().position(|k| *k == kind_of(x)) {
            n[i] += 1;
        }
    }
    n
}

/// Each card the list shows, in order (a folded group is one, an open group each of its
/// messages), with what a tap or Enter on it does: the order the keyboard's place moves in.
/// Each card's identity, in `taps`' order: an opened group's messages by id, a folded group by
/// its app. The keyboard's place is kept by this, so a card arriving above never moves it
/// onto another (an index kept there let Enter act on a different notification: QA
/// 2026-12-05).
fn card_keys(groups: &[Vec<&Notification>], st: &State) -> Vec<String> {
    let mut out = Vec::new();
    for g in groups {
        if g.len() > 1 && st.open.contains(&source(g[0])) {
            out.extend(g.iter().take(LIMIT).map(|n| format!("n{}", n.id)));
        } else {
            out.push(format!("g{}", source(g[0])));
        }
    }
    out
}

/// Where the keyboard's place is among `keys` now.
fn place_of(st: &State, keys: &[String]) -> Option<usize> {
    match st.selected.as_ref()? {
        Pick::First => (!keys.is_empty()).then_some(0),
        Pick::Card(k) => keys.iter().position(|c| c == k),
    }
}

/// The keyboard's place: the first card found (a search just typed), or a card by identity.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    First,
    Card(String),
}

fn taps(groups: &[Vec<&Notification>], st: &State) -> Vec<Message> {
    let mut out = Vec::new();
    for g in groups {
        if g.len() > 1 && st.open.contains(&source(g[0])) {
            out.extend(g.iter().take(LIMIT).map(|n| tap(n, 1)));
        } else {
            out.push(tap(g[0], g.len()));
        }
    }
    out
}

/// What a press on a card does: a folded group opens; a message runs its own action, else
/// brings its app forward (GNOME Shell's activation).
pub fn tap(n: &Notification, count: usize) -> Message {
    if count > 1 {
        Message::Open(source(n), true)
    } else {
        default_action(n).unwrap_or(Message::Activate(n.id))
    }
}

/// A navigation key typed in the search field (the arrows, Enter): the keyboard's place moves
/// down and up the cards found, and Enter does what a press on the card there does; Tab and
/// Shift+Tab go to the next or previous kind (every kind, People, … Apps); Ctrl+K shows the
/// app's choices under its card (as its right click), Ctrl+D dismisses it (Ctrl+Z undoes it).
pub fn key(st: &mut State, k: super::Key, list: &[Notification]) -> Act<Message> {
    use super::Key;
    if let Key::Tab | Key::BackTab = k {
        // Every kind, then each kind that holds one (an empty one is skipped).
        let q = st.query.trim().to_string();
        let n = counts(list, &q);
        let mut ring: Vec<Option<Kind>> = vec![None];
        ring.extend(
            Kind::ALL
                .iter()
                .zip(n)
                .filter(|(_, c)| *c > 0)
                .map(|(k, _)| Some(*k)),
        );
        let at = ring.iter().position(|r| *r == st.kind).unwrap_or(0);
        let next = if k == Key::Tab {
            (at + 1) % ring.len()
        } else {
            (at + ring.len() - 1) % ring.len()
        };
        return update(st, Message::Kind(ring[next]));
    }
    let q = st.query.trim().to_string();
    let found = groups(list, &q, st.kind);
    let taps = taps(&found, st);
    let keys = card_keys(&found, st);
    let Some(last) = taps.len().checked_sub(1) else {
        st.selected = None;
        return Act::None;
    };
    let at = place_of(st, &keys);
    let now = match k {
        Key::Down => at.map_or(0, |i| (i + 1).min(last)),
        Key::Up => at.map_or(0, |i| i.saturating_sub(1)),
        Key::PageDown => at.map_or(0, |i| (i + PAGE).min(last)),
        Key::PageUp => at.map_or(0, |i| i.saturating_sub(PAGE)),
        Key::Home => 0,
        Key::End => last,
        Key::Enter | Key::ShiftEnter => {
            let Some(i) = at else {
                return Act::None;
            };
            let m = taps[i].clone();
            return update(st, m);
        }
        // The card's dismiss, by its shown chord (Ctrl+D; Delete stays the search's). Undone
        // by Ctrl+Z (the shell's one undo), a group's whole.
        Key::Ctrl('d') => {
            let Some(i) = at else {
                return Act::None;
            };
            // What the card's ✕ and a swipe dismiss, the one target (`dismissal`).
            return match keys[i].strip_prefix('n').and_then(|id| id.parse().ok()) {
                Some(id) => update(st, Message::Dismiss(id)),
                None => match keys[i]
                    .strip_prefix('g')
                    .and_then(|from| found.iter().find(|g| source(g[0]) == from))
                {
                    Some(g) => update(st, dismissal(g)),
                    None => Act::None,
                },
            };
        }
        _ => return Act::None,
    };
    st.selected = keys.get(now).cloned().map(Pick::Card);
    Act::None
}

/// What dismissing a card dismisses, the one target its ✕, a swipe, Ctrl+D and its menu all
/// send: a lone message (a group showing one) by its id, a group the messages it counts, by id
/// (`group` is the list as shown: what a search or a kind hides is never in it).
pub fn dismissal(group: &[&Notification]) -> Message {
    match group {
        [one] => Message::Dismiss(one.id),
        many => Message::DismissGroup(
            many.first().map(|n| source(n)).unwrap_or_default(),
            many.iter().map(|n| n.id).collect(),
        ),
    }
}

/// Cards a Page Up or Down moves the keyboard's place by (about what the list shows).
const PAGE: usize = 4;

/// The panel's own state: how the list is shown. The notifications themselves are the
/// shell's (the bar's banners, the history and Lua see them too); dismissing, clearing and an
/// app's buttons are asked of the shell (`Note`).
#[derive(Debug, Default)]
pub struct State {
    /// The groups open (each message its own card), by `source`.
    open: BTreeSet<String>,
    /// Messages whose cut text is shown in full.
    more: BTreeSet<u32>,
    /// What the list is narrowed to.
    query: String,
    /// The keyboard's place among the cards shown: set as a search is typed (on the first card
    /// found) or by the arrows; none at rest.
    selected: Option<Pick>,
    /// The search field was pressed: the panel takes the keyboard (opened with the mouse it
    /// leaves the app in front focused until then).
    pub searching: bool,
    /// The kind the list is narrowed to (None: every kind).
    pub kind: Option<Kind>,
    /// A message being answered in place: its id and the answer as typed (the Desk takes the
    /// keyboard meanwhile, and is kept out of a screen share).
    pub replying: Option<(u32, String)>,
}

impl State {
    /// Forgets what is about notifications no longer listed (called by the shell after every
    /// change to the list, however it changed).
    pub fn keep(&mut self, list: &[Notification]) {
        self.open
            .retain(|from| list.iter().any(|n| &source(n) == from));
        self.more.retain(|id| list.iter().any(|n| n.id == *id));
        // Its message gone (closed by its app, dismissed): nothing left to answer.
        if self
            .replying
            .as_ref()
            .is_some_and(|(id, _)| !list.iter().any(|n| n.id == *id))
        {
            self.replying = None;
        }
    }

    /// Opened again: the list whole.
    pub fn opened(&mut self) {
        self.query.clear();
        self.searching = false;
        self.selected = None;
        self.kind = None;
    }

    /// What the list shows now: its search, trimmed, and its kind.
    pub fn filter(&self) -> (&str, Option<Kind>) {
        (self.query.trim(), self.kind)
    }

    /// Whether `id`'s cut text is shown in full.
    pub fn more(&self, id: u32) -> bool {
        self.more.contains(&id)
    }

    /// Whether the group of `source` is open (each message its own card).
    pub fn open(&self, source: &str) -> bool {
        self.open.contains(source)
    }

    /// The query typed.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The card the keyboard is on among `list` as shown (`groups`): its key (`card_keys`).
    pub fn selected_key(&self, list: &[Notification]) -> Option<String> {
        let (q, kind) = self.filter();
        let keys = card_keys(&groups(list, q, kind), self);
        place_of(self, &keys).map(|i| keys[i].clone())
    }
}

pub fn update(st: &mut State, m: Message) -> Act<Message> {
    match m {
        Message::Dismiss(id) => Act::Note(Note::Dismiss(id)),
        Message::Action(id, key) => Act::Note(Note::Invoke(id, key)),
        // Its field opens where the card is; a banner's opens the Desk on it (`Note::Replying`).
        Message::Reply(id) => {
            st.replying = Some((id, String::new()));
            Act::Note(Note::Replying(id))
        }
        Message::ReplyTyped(t) => {
            if let Some((_, typed)) = &mut st.replying {
                *typed = t;
            }
            Act::None
        }
        Message::ReplySend => match st.replying.take() {
            Some((id, text)) if !text.trim().is_empty() => Act::Note(Note::Reply(id, text)),
            // Nothing typed: the field stays.
            kept => {
                st.replying = kept;
                Act::None
            }
        },
        Message::Activate(id) => Act::Note(Note::Activate(id)),
        Message::Open(group, on) => {
            if on {
                st.open.insert(group);
            } else {
                st.open.remove(&group);
            }
            Act::None
        }
        Message::DismissGroup(group, ids) => {
            st.open.remove(&group);
            Act::Note(Note::DismissMany(ids))
        }
        Message::More(id, on) => {
            if on {
                st.more.insert(id);
            } else {
                st.more.remove(&id);
            }
            Act::None
        }
        Message::Hover(id, on) => Act::Note(Note::HoldBanner(id, on)),
        // At once, never asked: undone by Ctrl+Z or the Desk's Restore (`app::undo`).
        Message::ClearAll => Act::Note(Note::ClearAll),
        Message::Rule(app, rule) => Act::Note(Note::AppRule(app, rule)),
        Message::Query(q) => {
            // Typing puts the keyboard's place on the first card found (Enter opens it), as
            // the launcher's and Spotlight's do; an emptied field leaves the list at rest.
            st.selected = (!q.trim().is_empty()).then_some(Pick::First);
            st.query = q;
            Act::None
        }
        Message::Search => {
            st.searching = true;
            Act::None
        }
        Message::Kind(k) => {
            st.kind = k;
            // The keyboard's place on the first of what shows now (as a scope chip does).
            st.selected = Some(Pick::First);
            Act::None
        }
        Message::Through(app, on) => Act::Note(Note::Through(app, on)),
        Message::Restore => Act::Note(Note::Restore),
    }
}

/// Characters kept before a search's match when a text is shown from near it.
const EXCERPT_LEAD: usize = 16;

/// Characters of a search an empty result repeats (the rest cut).
pub const QUERY_SHOWN: usize = 24;

// --- The card: one for the Desk's section and page and the banner (DESIGN-SYSTEM §14, K20) --
//
// A banner is the notification it becomes in the list, at the Desk's width: the same card, so
// the two are one object (macOS's banner is its Notification Center row). The app's icon on a
// mark's well; its title (`BodyStrong`) and its age; who sent it (`Caption`); its text, two lines
// (`Body`, all of it opened); its picture; its one-time code and its app's buttons; its ✕.
// ✕, a swipe and Ctrl+D do one thing, dismiss (CRITIQUE A15); Ctrl+Z brings it back.

/// The app's icon, a mark's well across (the lock's cards too).
pub const AVATAR: f32 = 32.0;
/// A picture beside a message: a two-line row tall.
const THUMB: f32 = crate::theme::Height::Row2.px();
/// Messages an open group shows.
const LIMIT: usize = 10;
/// The words' room in a card: the Desk's column less the card's sides, the icon, the ✕ and
/// the gaps between them.
const WORDS_W: f32 = crate::panels::desk::column::INNER
    - 2.0 * crate::theme::Space::Inset.px()
    - AVATAR
    - crate::theme::Height::Control.px()
    - 2.0 * crate::theme::Space::Inset.px();

pub fn flat(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn title_of(n: &Notification) -> &str {
    let t = n.summary.trim();
    if t.is_empty() { &n.app } else { t }
}

pub fn app_name(n: &Notification) -> &str {
    if n.app.is_empty() {
        "Notification"
    } else {
        &n.app
    }
}

/// The app's buttons the card shows ("default" is the card's own tap).
fn actions(n: &Notification) -> impl Iterator<Item = &(String, String)> {
    n.actions
        .iter()
        .filter(|(k, l)| k != "default" && !l.is_empty())
}

/// A one-time code in a notification ("Your code is 482 913", "G-123456 is your Google
/// verification code", "Your code: A9F3K2"), for its Copy button, as iOS and Omarchy offer.
/// Omarchy's rules (`shell/plugins/notifications/Detect.js`), where a false code is worse than
/// none: a code is one only near a whole word that says so (24 characters before it to 72 after:
/// "Claude Code" offered the next build number in its body, "pinned" read as "pin"), "Claude
/// Code" and "VS Code" are names, not that word; 4 to 8 digits (two groups with a space or dash
/// between, a letter prefix dropped), never a year, or else 5 to 8 capitals with a digit and a
/// letter. And kestrel's own: never a price or a number with decimals.
pub fn one_time_code(summary: &str, body: &str) -> Option<String> {
    let text: Vec<char> = format!("{summary}\n{body}").chars().collect();
    let windows = code_windows(&text);
    if windows.is_empty() {
        return None;
    }
    let inside = |at: usize| windows.iter().any(|(a, b)| at >= *a && at < *b);
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let free_before = |i: usize| i == 0 || !(word(text[i - 1]) || text[i - 1] == '-');
    let free_after = |j: usize| text.get(j).is_none_or(|c| !(word(*c) || *c == '-'));
    let digits_from = |i: usize| text[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let digit_at = |k: usize| text.get(k).is_some_and(char::is_ascii_digit);
    // Digits first, then capitals (Omarchy's order).
    for i in (0..text.len()).filter(|&i| free_before(i) && inside(i)) {
        let p = if text[i].is_ascii_alphabetic() && text.get(i + 1) == Some(&'-') {
            i + 2
        } else {
            i
        };
        let first = digits_from(p.min(text.len()));
        if first == 0 {
            continue;
        }
        let mid = p + first;
        let second = text
            .get(mid)
            .filter(|c| c.is_whitespace() || **c == '-')
            .map(|_| digits_from(mid + 1))
            .unwrap_or(0);
        let end = if (2..=4).contains(&first)
            && (2..=5).contains(&second)
            && free_after(mid + 1 + second)
        {
            mid + 1 + second
        } else if (4..=8).contains(&first) && free_after(mid) {
            mid
        } else {
            continue;
        };
        let value: String = text[p..end].iter().filter(|c| c.is_ascii_digit()).collect();
        let year = value.len() == 4 && (value.starts_with("19") || value.starts_with("20"));
        let before = i.checked_sub(1).map(|b| text[b]);
        let money = before.is_some_and(|c| "$€£₹¥".contains(c))
            || before.is_some_and(|c| c == '.' || c == ',') && i >= 2 && digit_at(i - 2)
            || text.get(end).is_some_and(|c| *c == '.' || *c == ',') && digit_at(end + 1)
            || text.get(end) == Some(&'%');
        if (4..=8).contains(&value.len()) && !year && !money {
            return Some(value);
        }
    }
    for i in (0..text.len()).filter(|&i| free_before(i) && inside(i)) {
        let n = text[i..]
            .iter()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            .count();
        let run = &text[i..i + n];
        if (5..=8).contains(&n)
            && free_after(i + n)
            && run.iter().any(char::is_ascii_digit)
            && run.iter().any(char::is_ascii_uppercase)
        {
            return Some(run.iter().collect());
        }
    }
    None
}

/// The words that say a code is near (Omarchy's `CODE_WORDS`), each matched as a whole word.
const CODE_WORDS: [&str; 16] = [
    "code",
    "otp",
    "one-time",
    "one time",
    "onetime",
    "verification",
    "verify",
    "passcode",
    "pin",
    "2fa",
    "two-factor",
    "two factor",
    "twofactor",
    "security key",
    "confirm",
    "confirmation",
];

/// Where a code may stand: 24 characters before each word that says so to 72 after it
/// (`windows`), "Code" after a capitalised name ("Claude Code", "VS Code") not counted.
fn code_windows(text: &[char]) -> Vec<(usize, usize)> {
    const BEFORE: usize = 24;
    const AFTER: usize = 72;
    let lower: Vec<char> = text.iter().map(char::to_ascii_lowercase).collect();
    let word = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
    let mut out = Vec::new();
    for w in CODE_WORDS {
        let w: Vec<char> = w.chars().collect();
        for at in 0..lower.len().saturating_sub(w.len() - 1) {
            let end = at + w.len();
            if lower[at..end] != w[..]
                || at > 0 && word(&lower[at - 1])
                || lower.get(end).is_some_and(word)
            {
                continue;
            }
            if w[..] == ['c', 'o', 'd', 'e'] && product_name(text, at) {
                continue;
            }
            out.push((at.saturating_sub(BEFORE), end + AFTER));
        }
    }
    out
}

/// "Code" at `at` is a product's name: capitalised, after a capitalised word ("Claude",
/// "VS") that is not itself a code word ("Your Verification Code" is a code's).
fn product_name(text: &[char], at: usize) -> bool {
    if !text[at].is_ascii_uppercase() {
        return false;
    }
    let before: String = text[at.saturating_sub(20)..at].iter().collect();
    let Some(head) = before.strip_suffix(char::is_whitespace) else {
        return false;
    };
    let head = head.trim_end();
    let tail: String = head
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let name = tail.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
    let capitalised = name.len() > 1
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && (name[1..].chars().all(|c| c.is_ascii_lowercase())
            || name.chars().all(|c| c.is_ascii_uppercase()));
    capitalised && code_windows(&name.chars().collect::<Vec<_>>()).is_empty()
}

/// What a press on `n`'s own card does, as a change to the list (`kestrel notification act`
/// does the same): its default action, else its app brought forward.
pub fn pressed(n: &Notification) -> Note {
    match default_action(n) {
        Some(Message::Action(id, key)) => Note::Invoke(id, key),
        _ => Note::Activate(n.id),
    }
}

/// What a tap on a card does: the app's "default" action (the spec's click), else none (the
/// tap brings the app forward). Never its first button: on a mail whose actions are delete
/// and mark-read, a tap meant to open it deleted it (QA 2026-12-05). kestrel's own "needs you"
/// goes to its agent (it looked for an app called "kestrel": CRITIQUE A6).
fn default_action(n: &Notification) -> Option<Message> {
    n.actions
        .iter()
        .find(|(k, _)| {
            k == "default"
                || k.starts_with("kestrel-open:")
                || k.starts_with("kestrel-portal:")
                || k.starts_with("kestrel-agent:")
        })
        .map(|(k, _)| Message::Action(n.id, k.clone()))
}

// --- On kestrel's own core ------------------------------------------------------------------

/// A notification's icon file, as the spec gives it: its `app_icon`, else the icon of the app
/// its `desktop-entry` hint names; nothing else. Icons guessed from the app's shown name
/// (lowercased, with hyphens) could pick an unrelated theme icon: "Signal Beta" took
/// `signal-beta` (QA 2026-12-05). `app_icon` is a theme icon's name, an absolute path, or a
/// `file://` URI (the spec's three), each found as `icons::lookup` finds names and paths; a name
/// in no theme falls to the app's own icon, then to none.
fn icon_file(n: &Notification) -> Option<std::path::PathBuf> {
    crate::services::notifications::file_of(&n.app_icon).or_else(|| {
        Some(&n.desktop)
            .filter(|d| !d.is_empty())
            .and_then(|d| crate::services::apps::icon_for_class(d))
            .and_then(|i| icons::lookup(&i))
    })
}

/// Prepares what `n`'s card shows from files (its icon, its picture), so drawing the list
/// only finds them kept. Blocking: for a background thread. (Decoded while the list was drawn,
/// its first open after a reboot waited 26 ms on the disk, 2026-11-23.)
pub fn warm(n: &Notification) {
    if n.app != "kestrel"
        && let Some(p) = icon_file(n)
    {
        crate::ui::warm_picture(&p, AVATAR);
    }
    if let Some(i) = &n.image {
        warm_image(i);
    }
}

/// A notification's picture made as its card shows it, off the UI thread.
pub fn warm_image(i: &Image) {
    match i {
        Image::Path(p) => {
            let _ = picture(p);
        }
        // Pixels sent with it (a chat app's picture): converted here, not while drawing.
        Image::Rgba(p) => {
            let _ = ui::pixels(p);
        }
    }
}

/// How a notification card sits where it is drawn.
#[derive(Clone, Copy, Default)]
pub struct Look<'q> {
    /// Its cut text shown in full.
    pub more: bool,
    /// What the list is searched for (trimmed; empty: no search): marked where it shows.
    pub query: &'q str,
    /// The keyboard's place is on it (scrolled into view as it moves).
    pub keyboard: bool,
    /// A banner: the pointer on it holds it.
    pub banner: bool,
    /// Its message being answered: the answer as typed (its field shown in place of its
    /// buttons).
    pub replying: Option<&'q str>,
}

/// A message's picture, a rounded square beside its words.
#[expect(
    clippy::disallowed_methods,
    reason = "a picture is drawn at its own pixel size, THUMB across"
)]
fn thumb(n: &Notification) -> Option<View> {
    let p = match n.image.as_ref()? {
        Image::Path(p) => picture(p)?,
        Image::Rgba(p) => ui::pixels(p)?,
    };
    Some(
        kestrel_ui::image(p)
            .size(THUMB, THUMB)
            .radius(Shape::Sized(Height::Row2).radius()),
    )
}

/// A picture given as a path, a URI or a theme icon's name (`notifications::file_of`), as the
/// card shows it: a photo or a PNG cut to a rounded square; an SVG (most theme icons are)
/// drawn as app icons are, through the SVG renderer (the photo decoder can't read one).
fn picture(given: &str) -> Option<ui::Picture> {
    let file = crate::services::notifications::file_of(given)?;
    // A kept notice's picture may be gone for good (a copied screenshot in the runtime folder,
    // pruned to the newest ten or cleared at boot): no picture then, and no error logged for
    // each notice at every start (eleven lines in the user's log, 2026-12-15).
    if !file.exists() {
        return None;
    }
    if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return ui::sharp_file(&file, THUMB);
    }
    ui::rounded_file(&file, THUMB, THUMB, Shape::Sized(Height::Row2).radius())
}

/// The app's icon on its well (`AVATAR` across): its own picture, else kestrel's glyph or the
/// bell on the quiet well.
pub fn icon_core(s: Scheme, n: &Notification, size: f32) -> View {
    use crate::ui::core as k;
    // The kit's one look for an app's icon, and for one without (`app_picture`).
    if n.app == "kestrel" {
        // Its icon by kestrel's own name (`Icon::name`, typed where it is said); none: ⓘ.
        let glyph = Icon::named(&n.app_icon).unwrap_or(Icon::Info);
        return k::app_picture(s, None, size, glyph);
    }
    k::app_picture(
        s,
        icon_file(n).and_then(|p| ui::sharp_file(&p, size)),
        size,
        Icon::Bell,
    )
}

/// `words` with `q` marked where it shows, in `role` and `ink`.
fn marked(s: Scheme, words: &str, q: &str, role: Role, ink: Ink) -> View {
    crate::ui::core::marked(s, words, q, role.size(), ink.color(s), role.weight())
}

/// The one notification card (see above): drawn for the Desk's section and page and for the
/// banner, a press doing what the list's does (its own action, else its app; a group opens),
/// ✕, a swipe and Ctrl+D dismissing it.
pub fn card(s: Scheme, group: &[&Notification], l: Look) -> View {
    use crate::ui::core::{self as k, send};
    let msg = super::Message::Notifications;
    let Some(n) = group.first().copied() else {
        return ui::stack(Space::None);
    };
    let count = group.len();
    let q = l.query;
    let title = title_of(n).to_string();
    let title = if q.is_empty() {
        ui::text_cut(s, title, Role::BodyStrong, Ink::Primary)
    } else {
        // Searched: what was found marked, the title shown from near it.
        let near = match ui::find_folded(&title, q, 0) {
            Some(r) => ui::excerpt(&title, r.start, EXCERPT_LEAD),
            None => title,
        };
        marked(
            s,
            &ui::fit(&near, Role::BodyStrong.size(), WORDS_W),
            q,
            Role::BodyStrong,
            Ink::Primary,
        )
    };
    let head = ui::row(Space::Related)
        .w_full()
        .center_cross()
        .child(ui::row(Space::None).grow().child(title))
        .child(ui::figures(
            s,
            &ui::fmt::age(n.time, SystemTime::now()),
            Role::Caption,
            Ink::Tertiary,
        ));
    // A folded group: the same notice again (each recording saved) says how many times; a
    // mix says how many others.
    let who = if count > 1 && group.iter().all(|m| title_of(m) == title_of(n)) {
        format!("{} · {count} times", app_name(n))
    } else if count > 1 {
        format!("{} · and {} more", app_name(n), count - 1)
    } else {
        app_name(n).to_string()
    };
    let mut words = ui::stack(Space::None).grow().child(head).child(
        if !q.is_empty() && ui::find_folded(&who, q, 0).is_some() {
            marked(s, &who, q, Role::Caption, Ink::Secondary)
        } else {
            ui::text_cut(s, who, Role::Caption, Ink::Secondary)
        },
    );
    let mut more = None;
    if count == 1 {
        let body = flat(&n.body);
        if !body.is_empty() {
            let size = Role::Body.size();
            let found = (!q.is_empty() && !l.more)
                .then(|| ui::find_folded(&body, q, 0))
                .flatten();
            let from = match &found {
                // Found in its text: the lines from near the words.
                Some(r) => ui::excerpt(&body, r.start, EXCERPT_LEAD),
                None => body.clone(),
            };
            let cut = ui::two_lines(&from, size, WORDS_W);
            if cut.replace('\n', " ") != body {
                more = Some(l.more);
            }
            words = words.child(if found.is_some() {
                ui::stack(Space::None).children(
                    cut.lines()
                        .map(|t| marked(s, t, q, Role::Body, Ink::Secondary)),
                )
            } else if l.more {
                ui::paragraph(s, body, Role::Body, Ink::Secondary, WORDS_W)
            } else {
                ui::stack(Space::None).children(
                    cut.lines()
                        .map(|t| ui::text(s, t.to_string(), Role::Body, Ink::Secondary)),
                )
            });
        }
        if let Some(pic) = thumb(n) {
            words = words.child(
                ui::row(Space::None)
                    .inset(Space::None, Space::Tight)
                    .child(pic),
            );
        }
        // A one-time code: Copy first (as iOS offers it), then the app's own (three at most).
        let code = one_time_code(&n.summary, &n.body)
            .map(|c| (format!("kestrel-code:{c}"), format!("Copy {c}")));
        // An answer in place (KDE's inline reply): its Reply first, as the thing most done with
        // a message; while answered, its field instead of the buttons.
        let reply = n.reply.as_ref().map(|r| {
            (
                "inline-reply".to_string(),
                if r.label.is_empty() {
                    "Reply".to_string()
                } else {
                    r.label.clone()
                },
            )
        });
        if let (Some(typed), Some(r)) = (l.replying, &n.reply) {
            let f = kestrel_ui::field(
                typed,
                crate::theme::text::run("", Role::Body.size(), Role::Body.weight()),
                if r.placeholder.is_empty() {
                    "Reply"
                } else {
                    r.placeholder.as_str()
                },
                crate::panels::desk::column::field_look(s),
                move |o: &mut crate::ui::core::Outbox, v| {
                    o.messages.push(msg(Message::ReplyTyped(v)));
                },
            )
            .on_submit(crate::ui::core::send(msg(Message::ReplySend)))
            .focus_on_arrival();
            words = words.child(
                ui::row(Space::None)
                    .key("reply")
                    .inset(Space::None, Space::Tight)
                    .child(crate::panels::desk::column::field(s, WORDS_W, f)),
            );
        }
        let acts: Vec<(String, String)> = code
            .into_iter()
            .chain(reply.filter(|_| l.replying.is_none()))
            .chain(actions(n).cloned())
            .take(3)
            .collect();
        if !acts.is_empty() && l.replying.is_none() {
            // Side by side while every label fits whole at an equal share; else one under
            // another, each the card's width, so none is cut ("Mark as…", "Remind…", "Remind…"
            // on Skykeep's reminder: the user's report 2026-12-24).
            let pad = 2.0 * Space::Related.px();
            let share = WORDS_W / acts.len() as f32 - pad;
            let size = Role::Body.size();
            let side_by_side = acts.iter().all(|(_, t)| ui::fit(t, size, share) == *t);
            let room = if side_by_side { share } else { WORDS_W - pad };
            let holder = if side_by_side {
                ui::row(Space::Tight)
            } else {
                ui::stack(Space::Tight)
            };
            words = words.child(holder.inset(Space::None, Space::Tight).children(
                acts.into_iter().map(move |(key, t)| {
                    // The kit's button (an app's own action, a one-time code's Copy): tonal
                    // on the card, as a card's button is.
                    // Named by its action's key: two cut to the same words ("Remind…",
                    // "Remind…") were one name, and one of them was not drawn (the user's
                    // journal, 2026-12-17).
                    let name = format!("act-{key}");
                    ui::button_at(
                        s,
                        Height::Small,
                        &ui::fit(&t, Role::Body.size(), room),
                        crate::ui::control::Kind::Tonal,
                        None,
                        Some(msg(if key == "inline-reply" {
                            Message::Reply(n.id)
                        } else {
                            Message::Action(n.id, key)
                        })),
                    )
                    .key(name)
                }),
            ));
        }
    }
    let dismiss = dismissal(group);
    // Its ✕ in sight, the same on a banner: dismissing is a button, not only a gesture.
    let end = ui::stack(Space::None)
        .child(crate::panels::desk::column::button(s, Icon::X, Some(msg(dismiss.clone()))).key("x"))
        .children(more.map(|open| {
            crate::panels::desk::column::button(
                s,
                if open {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                Some(msg(Message::More(n.id, !open))),
            )
            .key("more")
        }));
    let r = ui::row(Space::Inset)
        .w_full()
        .inset(Space::Inset, Space::Related)
        .start_cross()
        .child(icon_core(s, n, AVATAR))
        .child(words)
        .child(end);
    let lit = if l.keyboard {
        crate::ui::core::Lit::Keyboard
    } else {
        crate::ui::core::Lit::Rest
    };
    let mut card = k::hairline(s, r, lit)
        .on_press(send(msg(tap(n, count))))
        .on_delete(send(msg(dismiss.clone())))
        .on_swipe(send(msg(dismiss)));
    if l.keyboard {
        card = card.reveal();
    }
    // A banner holds while the pointer is on it (its time starts again once it leaves).
    if l.banner {
        card = card
            .on_hover(send(msg(Message::Hover(n.id, true))))
            .on_leave(send(msg(Message::Hover(n.id, false))));
    }
    card
}

/// The banner (`popup`): the newest notification as its card, the Desk row's (one card
/// shape: DESIGN-SYSTEM §14), on the Desk's width and inset, on the banner's surface. Its
/// sheet, edge and material are where it hangs from the island (`shell::hang::from_island`).
/// None when there is none to show.
pub fn banner_core(
    n: &crate::services::notifications::Notification,
    st: &State,
    s: Scheme,
) -> Option<View> {
    let card = card(
        s,
        &[n],
        Look {
            more: st.more(n.id),
            banner: true,
            ..Look::default()
        },
    )
    .key(n.id.to_string());
    Some(
        ui::stack(Space::None)
            .wide(Width::Panel)
            .inset(Surface::Sheet.inset(), Surface::Sheet.inset())
            .child(card),
    )
}

#[cfg(test)]
mod code_tests {
    use super::one_time_code as code;

    #[test]
    fn finds_one_time_codes_and_nothing_else() {
        assert_eq!(
            code("Google", "G-482913 is your Google verification code."),
            Some("482913".into())
        );
        assert_eq!(
            code("Bank", "Your OTP is 482 913. Do not share it."),
            Some("482913".into())
        );
        assert_eq!(code("", "Your sign-in code is 7731"), Some("7731".into()));
        assert_eq!(code("Shop", "Your order of ₹1299 is confirmed"), None);
        assert_eq!(code("Calendar", "Standup in 10 minutes"), None);
        assert_eq!(code("Call", "Missed call from 9876543210, code red"), None);
        assert_eq!(
            code("Login", "Verify the new login in 2026 from Firefox"),
            None
        );
        assert_eq!(
            code("Verify", "Order #48291 shipped, verify address"),
            Some("48291".into())
        );
        assert_eq!(
            code("Steam", "Your Steam Guard code: A9F3K2"),
            Some("A9F3K2".into())
        );
        assert_eq!(
            code("Bank", "Confirm the THANKS offer"),
            None,
            "capitals need a digit"
        );
    }

    /// Omarchy's two misses kestrel had: a product named Code, and a code word inside another.
    #[test]
    fn a_product_named_code_and_a_word_inside_one_are_not_codes() {
        assert_eq!(code("Claude Code", "Build 48213 finished"), None);
        assert_eq!(code("Editor", "VS Code updated to 19243"), None);
        assert_eq!(code("Notes", "You pinned 48213 to the top"), None);
        assert_eq!(
            code("Account", "Your Verification Code is 482913"),
            Some("482913".into())
        );
        // Far from its word: a number 80 characters after "code" is not the code.
        let far = format!("Your code is below.{}Ticket 48213", " ".repeat(80));
        assert_eq!(code("", &far), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, app: &str) -> Notification {
        Notification {
            desktop: String::new(),
            id,
            app: app.into(),
            app_icon: String::new(),
            summary: String::new(),
            body: String::new(),
            actions: Vec::new(),
            image: None,
            urgency: 1,
            timeout: -1,
            time: SystemTime::now(),
            sound: Default::default(),
            replaced: false,
            resident: false,
            progress: false,
            transient: false,
            category: String::new(),
            own: crate::services::notifications::Own::None,
            sender: String::new(),
            reply: None,
        }
    }

    /// Open groups and expanded texts go with their notifications, however those went.
    #[test]
    fn keeps_only_what_is_listed() {
        let mut st = State::default();
        let _ = update(&mut st, Message::Open("Mail".into(), true));
        let _ = update(&mut st, Message::Open("Signal".into(), true));
        let _ = update(&mut st, Message::More(1, true));
        let _ = update(&mut st, Message::More(2, true));
        st.keep(&[note(2, "Signal")]);
        assert_eq!(st.open.iter().collect::<Vec<_>>(), ["Signal"]);
        assert_eq!(st.more.iter().collect::<Vec<_>>(), [&2]);
    }

    fn said(id: u32, app: &str, summary: &str, body: &str) -> Notification {
        Notification {
            summary: summary.into(),
            body: body.into(),
            ..note(id, app)
        }
    }

    /// A search finds a notification by its app, its title or its text, whatever the case,
    /// and says which.
    #[test]
    fn search_finds_by_app_title_or_text() {
        let n = said(
            1,
            "Firefox",
            "Download finished",
            "report.PDF saved to Downloads",
        );
        assert_eq!(hit(&n, ""), Some(Hit::default()));
        assert_eq!(
            hit(&n, "fire"),
            Some(Hit {
                app: true,
                ..Hit::default()
            })
        );
        assert_eq!(
            hit(&n, "DOWNLOAD"),
            Some(Hit {
                title: true,
                body: true,
                ..Hit::default()
            })
        );
        assert_eq!(
            hit(&n, "report.pdf"),
            Some(Hit {
                body: true,
                ..Hit::default()
            })
        );
        assert_eq!(hit(&n, "chromium"), None);
    }

    /// The list shows only what is found, still one group per app, the newest first.
    #[test]
    fn search_narrows_the_groups() {
        let list = [
            said(1, "Zzmail", "Invoice", "Your invoice for March"),
            said(2, "Zzsignal", "Ana", "lunch?"),
            said(3, "Zzmail", "Newsletter", "Weekly digest"),
            said(4, "Zzmail", "Receipt", "Invoice paid"),
        ];
        let g = groups(&list, "invoice", None);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].iter().map(|n| n.id).collect::<Vec<_>>(), [4, 1]);
        assert_eq!(groups(&list, "", None).len(), 2);
        assert!(groups(&list, "nothing like it", None).is_empty());
    }

    /// Typed in the search, the arrows move along the cards found (never past either end),
    /// and Enter does what pressing the card there does.
    #[test]
    fn keys_move_along_what_is_found() {
        use super::super::Key;
        let mut list = vec![
            said(1, "Zzmail", "Invoice", ""),
            said(2, "Zzsignal", "Invoice from Ana", ""),
            said(3, "Zzslack", "Invoice due", ""),
        ];
        list[0].actions = vec![("default".into(), "Open".into())];
        let mut st = State::default();
        let at = |st: &State, list: &[Notification]| {
            let q = st.query.trim().to_string();
            place_of(st, &card_keys(&groups(list, &q, None), st))
        };
        let _ = update(&mut st, Message::Query("invoice".into()));
        assert_eq!(at(&st, &list), Some(0));
        let _ = key(&mut st, Key::Down, &list);
        let _ = key(&mut st, Key::Down, &list);
        let _ = key(&mut st, Key::Down, &list);
        assert_eq!(at(&st, &list), Some(2));
        let _ = key(&mut st, Key::Up, &list);
        assert_eq!(at(&st, &list), Some(1));
        let _ = key(&mut st, Key::End, &list);
        // Newest first: the last card is the oldest, Mail's, whose own action Enter runs.
        assert!(matches!(
            key(&mut st, Key::Enter, &list),
            Act::Note(Note::Invoke(1, ref k)) if k == "default"
        ));
        // A new matching one arriving: the place stays on the same card (Mail's).
        let on = at(&st, &list).map(|i| card_keys(&groups(&list, "invoice", None), &st)[i].clone());
        list.push(said(4, "Zzteams", "Invoice approved", ""));
        let moved =
            at(&st, &list).map(|i| card_keys(&groups(&list, "invoice", None), &st)[i].clone());
        assert_eq!(moved, on);
        assert!(matches!(
            key(&mut st, Key::Enter, &list),
            Act::Note(Note::Invoke(1, ref k)) if k == "default"
        ));
        // Nothing found: no place, and Enter does nothing.
        let _ = update(&mut st, Message::Query("zzz".into()));
        assert!(matches!(key(&mut st, Key::Enter, &list), Act::None));
        assert_eq!(st.selected, None);
    }

    /// kestrel's own notices go by what they are about; an app by the spec's category hint.
    #[test]
    fn kinds_come_from_kestrel_the_hint_then_the_app() {
        let mut agent = note(1, "kestrel");
        agent.actions = vec![("kestrel-agent:s1".into(), "Show".into())];
        agent.own = crate::services::notifications::Own::AgentDone;
        assert_eq!(kind_of(&agent), Kind::Dev);
        assert_eq!(kind_of(&note(2, "kestrel")), Kind::System);
        let mut chat = note(3, "Zzchat");
        chat.category = "im.received".into();
        assert_eq!(kind_of(&chat), Kind::People);
        let mut plug = note(4, "Zzdisks");
        plug.category = "device.added".into();
        assert_eq!(kind_of(&plug), Kind::System);
        // "imaging" is not "im".
        let mut odd = note(5, "Zzscan");
        odd.category = "imaging".into();
        assert_eq!(kind_of(&odd), Kind::Apps);
    }

    /// Tab goes to the next kind that holds one, then back to every kind; Shift+Tab the
    /// other way.
    #[test]
    fn tab_goes_along_the_kinds_that_hold_one() {
        use super::super::Key;
        let mut chat = said(1, "Zzchat", "Ana", "lunch?");
        chat.category = "im".into();
        let list = vec![chat, said(2, "Zzapp", "Done", "")];
        let mut st = State::default();
        let _ = key(&mut st, Key::Tab, &list);
        assert_eq!(st.kind, Some(Kind::People));
        let _ = key(&mut st, Key::Tab, &list);
        assert_eq!(
            st.kind,
            Some(Kind::Apps),
            "Agents and dev and System hold none"
        );
        let _ = key(&mut st, Key::Tab, &list);
        assert_eq!(st.kind, None);
        let _ = key(&mut st, Key::BackTab, &list);
        assert_eq!(st.kind, Some(Kind::Apps));
        assert_eq!(groups(&list, "", st.kind).len(), 1);
    }
}
