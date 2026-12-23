//! config.toml in today's terms: an ordered, dated list of pure rewrites of the document, as
//! Zed's `migrator` keeps its own. Each one is run on every read, in memory, before the file is
//! typed (`config::parse`), and on the document Settings changes before it is written
//! (`config::edited`): the file converges on today's keys the next time Settings writes it,
//! never by a rewrite of its own. A rewrite that finds nothing of its kind changes nothing, so
//! running them all again is harmless; each has its test (old text to new text).
//!
//! A new one goes at the end, dated, saying what it replaces and why. One is never edited
//! after it ships: a file written in between already holds what it wrote.
//!
//! A rewrite of something the user may choose again later (an entry it drops that the user can add
//! back) runs only until the file is first written in today's terms, then never: once Settings
//! has written the file without it, the user's later choice sticks. Which ones are done is kestrel's
//! state (`state.toml`'s `migrated`), never config.toml's.

use toml_edit::{Array, Item, Key, Table, Value};

/// One rewrite of config.toml.
pub struct Migration {
    /// When the old form stopped being written (YYYY-MM-DD).
    pub date: &'static str,
    /// What it rewrites, in a few words.
    pub what: &'static str,
    /// The rewrite, on the document's root table: true when it changed anything.
    pub run: fn(&mut Table) -> bool,
    /// Some for one that runs only until the file is first written in today's terms (module
    /// docs), with whether it may run now: a layout Lua sets is not the file's to rewrite.
    pub once: Option<fn() -> bool>,
}

/// Every migration, oldest first.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        date: "2026-11-13",
        what: "material \"glass\" reads as \"frosted\"",
        run: glass_is_frosted,
        once: None,
    },
    Migration {
        date: "2026-11-14",
        what: "the bar's combined `status` button becomes its separate buttons",
        run: status_is_its_buttons,
        once: None,
    },
    Migration {
        date: "2026-12-14",
        what: "`[motion]` goes: kestrel has no motion to tune",
        run: no_motion,
        once: None,
    },
    Migration {
        date: "2026-12-14",
        what: "`[notifications] urgent_in_dnd` goes: kestrel decides what comes through \
               (`through`, by app), not the sender's urgency",
        run: no_urgent_in_dnd,
        once: None,
    },
    Migration {
        date: "2026-12-14",
        what: "`[launcher]` is `[command]`: the Command surface's one name",
        run: launcher_is_command,
        once: None,
    },
    Migration {
        date: "2026-12-14",
        what: "the colour picker leaves the bar (Command's \"Pick a colour\" row does it)",
        run: picker_leaves_the_bar,
        once: None,
    },
    Migration {
        date: "2026-12-15",
        what: "`[control]` is `[desk]`: the Desk's one name",
        run: control_is_desk,
        once: None,
    },
    Migration {
        date: "2026-12-15",
        what: "with the island in the bar, its `clock` and `notifications` entries go (the \
               island holds the time and the bell; they drew nothing)",
        run: island_holds_clock_and_bell,
        once: Some(centre_is_the_file_s),
    },
    Migration {
        date: "2026-12-15",
        what: "`[bar] workspace_icons` goes: a workspace is its number (an app's icon on the \
               accent circle read as a new app, and every switch waited on an icon being read)",
        run: no_workspace_icons,
        once: None,
    },
    Migration {
        date: "2026-12-15",
        what: "the pill bar style goes (the chosen design: Full and Bubbles); `style = \"pills\"` becomes \
               \"bubbles\", the floating style there is",
        run: pills_are_bubbles,
        once: None,
    },
    Migration {
        date: "2026-12-15",
        what: "the bar's `ports` and `containers` are one `running` item (what of yours runs, \
               opening Command on it)",
        run: ports_and_containers_are_running,
        once: None,
    },
    Migration {
        date: "2026-12-15",
        what: "`[notifications] pop_ups_off` goes: only keys whose result shows nowhere else pop \
               up (volume, brightness, the microphone, Caps and Num Lock, the layout), so there \
               are no kinds to turn off",
        run: no_pop_up_kinds,
        once: None,
    },
];

/// Runs every migration on `root`, in order (a one-time one only while it is not done and may
/// run): the ones that changed it.
pub fn run(root: &mut Table) -> Vec<&'static Migration> {
    MIGRATIONS
        .iter()
        .filter(|m| m.once.is_none_or(|ready| ready() && !done(m)))
        .filter(|m| (m.run)(root))
        .collect()
}

/// The bar Lua sets (`kestrel.bar{ style, left, center, right }`) in today's terms, by the same
/// rewrites config.toml's bar is read with (a released item or style name keeps working in a
/// script as in the file): the style and the three lists, each as given (None: not set). The
/// one-time rewrites are config.toml's own and are not run here. Lua kept a copy of one of
/// these ("pills") and none of the rest (STRUCTURE-AUDIT 2026-12-17 #8).
pub fn bar(
    style: Option<String>,
    lists: [Option<Vec<String>>; 3],
) -> (Option<String>, [Option<Vec<String>>; 3]) {
    const SIDES: [&str; 3] = ["left", "center", "right"];
    let mut bar = Table::new();
    if let Some(s) = &style {
        bar.insert("style", toml_edit::value(s.as_str()));
    }
    for (side, list) in SIDES.iter().zip(&lists) {
        if let Some(l) = list {
            bar.insert(side, toml_edit::value(l.iter().collect::<Array>()));
        }
    }
    let mut root = Table::new();
    root.insert("bar", Item::Table(bar));
    for m in MIGRATIONS.iter().filter(|m| m.once.is_none()) {
        (m.run)(&mut root);
    }
    let bar = root.get("bar").and_then(Item::as_table_like);
    let style = bar
        .and_then(|b| b.get("style"))
        .and_then(Item::as_str)
        .map(str::to_string);
    let lists = SIDES.map(|side| {
        bar.and_then(|b| b.get(side))
            .and_then(Item::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
    });
    (style, lists)
}

/// Whether one-time migration `m` has run its course.
fn done(m: &Migration) -> bool {
    crate::state::get(|s| s.migrated.contains(&key(m)))
}

fn key(m: &Migration) -> String {
    format!("{} {}", m.date, m.what)
}

/// config.toml was just written by Settings, every migration run on it first: each one-time
/// one that could run is done, so what it dropped and the user adds again stays.
pub fn written() {
    let fresh: Vec<String> = MIGRATIONS
        .iter()
        .filter(|m| m.once.is_some_and(|ready| ready()) && !done(m))
        .map(key)
        .collect();
    if !fresh.is_empty() {
        crate::state::update(|s| s.migrated.extend(fresh));
    }
}

/// Whether the bar's centre is config.toml's: `kestrel.bar{ center = … }` in init.lua sets it
/// over the file's (`lua::Bar::apply`), and then what the file's centre holds says nothing about
/// what the bar shows.
static LUA_CENTRE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The Lua script (re)loaded: whether it sets the bar's centre.
pub fn lua_sets_centre(sets: bool) {
    LUA_CENTRE.store(sets, std::sync::atomic::Ordering::Relaxed);
}

fn centre_is_the_file_s() -> bool {
    !LUA_CENTRE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Says once per process that the file was read in today's terms, and how: the journal tells
/// why a key reads differently from what the file says until Settings next writes it.
pub fn say(applied: &[&'static Migration]) {
    // By what it does: two can share a day.
    static SAID: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut said) = SAID.lock() else { return };
    for m in applied {
        if !said.contains(&m.what) {
            said.push(m.what);
            log::info!("config.toml read in today's terms: {} ({})", m.what, m.date);
        }
    }
}

/// 2026-11-13: "glass" was a second, clearer look for a while; the one frosted look replaced it.
fn glass_is_frosted(root: &mut Table) -> bool {
    let Some(v) = root.get_mut("material").and_then(Item::as_value_mut) else {
        return false;
    };
    if v.as_str() != Some("glass") {
        return false;
    }
    let decor = v.decor().clone();
    *v = Value::from("frosted");
    *v.decor_mut() = decor;
    true
}

/// 2026-11-14: the bar's one `status` button (network, Bluetooth, sound and battery, with the
/// notifications bell inside it) became a button each. In each section and group that held
/// it, `status` becomes those buttons and the bell; a separate `notifications` entry there,
/// which drew nothing beside it then, goes (one bell, not two). A bell anywhere else stays.
fn status_is_its_buttons(root: &mut Table) -> bool {
    const BUTTONS: [&str; 5] = ["network", "bluetooth", "volume", "battery", "notifications"];
    let Some(bar) = root.get_mut("bar").and_then(Item::as_table_like_mut) else {
        return false;
    };
    let held = |a: &Array| a.iter().any(|v| v.as_str() == Some("status"));
    let expand = |a: &mut Array| -> bool {
        if !held(a) {
            return false;
        }
        let ids: Vec<String> = a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let mut out = Array::new();
        for id in ids {
            if id == "status" {
                BUTTONS.iter().for_each(|b| out.push(*b));
            } else if id != "notifications" {
                out.push(id);
            }
        }
        *out.decor_mut() = a.decor().clone();
        *a = out;
        true
    };
    let mut changed = false;
    for k in ["left", "center", "right"] {
        if let Some(a) = bar.get_mut(k).and_then(Item::as_array_mut) {
            changed |= expand(a);
        }
    }
    if let Some(groups) = bar.get_mut("groups").and_then(Item::as_array_mut) {
        for g in groups.iter_mut() {
            if let Some(a) = g.as_array_mut() {
                changed |= expand(a);
            }
        }
    }
    changed
}

/// 2026-12-15: two bar styles, Full and Bubbles (a pick); a bar set to the pills floats as
/// bubbles, its value rewritten in place with its comments.
fn pills_are_bubbles(root: &mut Table) -> bool {
    let Some(style) = root
        .get_mut("bar")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.get_mut("style"))
    else {
        return false;
    };
    if style.as_str() != Some("pills") {
        return false;
    }
    let decor = style.as_value().map(|v| v.decor().clone());
    *style = toml_edit::value("bubbles");
    if let (Some(d), Some(v)) = (decor, style.as_value_mut()) {
        *v.decor_mut() = d;
    }
    true
}

/// 2026-12-15: the Ports and Containers sheets went (WORLD-UX §2 C2: Command lists both, each a
/// thing with a pid and an End); the bar's one `running` item shows while a dev server or a
/// container runs. In each list and group, the first `ports` or `containers` becomes `running`
/// in its place, its comments kept; the other goes, as does either where `running` is already.
fn ports_and_containers_are_running(root: &mut Table) -> bool {
    let Some(bar) = root.get_mut("bar").and_then(Item::as_table_like_mut) else {
        return false;
    };
    let fold = |a: &mut Array| -> bool {
        let old = |v: &Value| matches!(v.as_str(), Some("ports" | "containers"));
        if !a.iter().any(old) {
            return false;
        }
        let mut has = a.iter().any(|v| v.as_str() == Some("running"));
        let mut i = 0;
        while i < a.len() {
            if a.get(i).is_some_and(old) {
                if has {
                    a.remove(i);
                    continue;
                }
                if let Some(v) = a.get_mut(i) {
                    let decor = v.decor().clone();
                    *v = Value::from("running");
                    *v.decor_mut() = decor;
                }
                has = true;
            }
            i += 1;
        }
        true
    };
    let mut changed = false;
    for k in ["left", "center", "right"] {
        if let Some(a) = bar.get_mut(k).and_then(Item::as_array_mut) {
            changed |= fold(a);
        }
    }
    if let Some(groups) = bar.get_mut("groups").and_then(Item::as_array_mut) {
        for g in groups.iter_mut() {
            if let Some(a) = g.as_array_mut() {
                changed |= fold(a);
            }
        }
    }
    changed
}

/// 2026-12-15: a workspace is its number, always (a report: the active workspace drawn as
/// kitty's icon on the accent circle looked like a new app had opened a new workspace).
fn no_workspace_icons(root: &mut Table) -> bool {
    root.get_mut("bar")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.remove("workspace_icons"))
        .is_some()
}

/// 2026-12-14: no animations or transitions anywhere (a order), so `[motion] speed` and
/// `reduce` set nothing.
fn no_motion(root: &mut Table) -> bool {
    root.remove("motion").is_some()
}

/// 2026-12-14: an app marking a message urgent no longer breaks Do not disturb (POWER-USERS
/// U5: chat apps mark everything urgent); the apps that may come through are named in
/// `through`, so the switch sets nothing.
fn no_urgent_in_dnd(root: &mut Table) -> bool {
    root.get_mut("notifications")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.remove("urgent_in_dnd"))
        .is_some()
}

/// 2026-12-15: a pop-up only for a key press whose result is otherwise unseen (DESIGN-v2 §12
/// rule 3); the pop-ups for devices, the charger, songs, modes, the sound output, copies and
/// replies are gone, so the switch for each kind sets nothing.
fn no_pop_up_kinds(root: &mut Table) -> bool {
    root.get_mut("notifications")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.remove("pop_ups_off"))
        .is_some()
}

/// 2026-12-14: the launcher is the Command surface (DESIGN-v2 §11 rule 6: `command` and `desk`
/// are the names everywhere). `[launcher]` becomes `[command]` (`renamed`: since 2026-12-15
/// with every comment kept, and a non-table left as written instead of written over).
fn launcher_is_command(root: &mut Table) -> bool {
    renamed(root, "launcher", "command")
}

/// 2026-12-15: the control centre is the Desk (DESIGN-v2 §11 rule 6: `command` and `desk` are
/// the names everywhere). `[control]` becomes `[desk]` (`renamed`).
fn control_is_desk(root: &mut Table) -> bool {
    renamed(root, "control", "desk")
}

/// The table `from` read as `to`, nothing lost: every key it holds, with its comments and the
/// table's own, in whatever form it was written (`[from]`, `from = { … }`, `from.key = …`).
/// Where `to` is there too, a key in both keeps `to`'s value (the newer name, so the later
/// choice) and gains the old key's comments above it; the old header's comments go above `to`'s.
/// A `from` or `to` that is not a table (a mistake) leaves both as written, for the mistake to
/// be said with its line.
fn renamed(root: &mut Table, from: &str, to: &str) -> bool {
    let table = |k: &str, root: &Table| root.get(k).map(Item::is_table_like);
    if table(from, root) != Some(true) || table(to, root) == Some(false) {
        return false;
    }
    let Some((old_key, old)) = root.remove_entry(from) else {
        return false;
    };
    let Some(new) = root.get_mut(to) else {
        // The new name takes the old one's place and its comments.
        let mut key = Key::new(to);
        *key.leaf_decor_mut() = old_key.leaf_decor().clone();
        *key.dotted_decor_mut() = old_key.dotted_decor().clone();
        root.insert_formatted(&key, old);
        return true;
    };
    let (header, entries) = entries_of(old);
    match new {
        Item::Table(new) => {
            let prefix = joined(header, new.decor().prefix());
            new.decor_mut().set_prefix(prefix);
            for (key, item) in entries {
                match new.get_key_value_mut(key.get()) {
                    Some((mut k, _)) => {
                        let prefix = joined(comments(key.leaf_decor()), k.leaf_decor().prefix());
                        k.leaf_decor_mut().set_prefix(prefix);
                    }
                    None => {
                        new.insert_formatted(&key, item);
                    }
                }
            }
        }
        Item::Value(Value::InlineTable(new)) => {
            let prefix = joined(header, new.decor().prefix());
            new.decor_mut().set_prefix(prefix);
            for (key, item) in entries {
                match new.get_key_value_mut(key.get()) {
                    Some((mut k, _)) => {
                        let prefix = joined(comments(key.leaf_decor()), k.leaf_decor().prefix());
                        k.leaf_decor_mut().set_prefix(prefix);
                    }
                    None => {
                        // A sub-table into an inline table: inline too.
                        if let Ok(v) = item.into_value() {
                            new.insert_formatted(&key, v);
                        }
                    }
                }
            }
        }
        // Checked above: `to` is a table.
        _ => {}
    }
    true
}

/// What comments a decor's prefix holds (none: only blank space).
fn comments(d: &toml_edit::Decor) -> Option<String> {
    d.prefix()
        .and_then(|p| p.as_str())
        .filter(|p| p.contains('#'))
        .map(str::to_string)
}

/// A table's comments (above its header, or before an inline one) and its entries, each with
/// its key as written.
fn entries_of(old: Item) -> (Option<String>, Vec<(Key, Item)>) {
    match old {
        Item::Table(mut t) => {
            let header = comments(t.decor());
            let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
            let entries = keys.iter().filter_map(|k| t.remove_entry(k)).collect();
            (header, entries)
        }
        Item::Value(Value::InlineTable(mut t)) => {
            let header = comments(t.decor());
            let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).collect();
            let entries = keys
                .iter()
                .filter_map(|k| t.remove_entry(k))
                .map(|(k, v)| (k, Item::Value(v)))
                .collect();
            (header, entries)
        }
        _ => (None, Vec::new()),
    }
}

/// The comments `first` above what `then` (a decor's prefix) holds, after its blank lines: the
/// space that parts it from what is above stays above both.
fn joined(first: Option<String>, then: Option<&toml_edit::RawString>) -> String {
    let then = then.and_then(|p| p.as_str()).unwrap_or_default();
    match first {
        Some(f) => {
            let rest = then.trim_start_matches(['\n', '\r']);
            let lead = &then[..then.len() - rest.len()];
            format!("{lead}{}{rest}", f.trim_start_matches(['\n', '\r']))
        }
        None => then.to_string(),
    }
}

/// 2026-12-14: the calm bar (docs/research/COMMUNITY-2026-12-14.md §6.1): the colour picker
/// button is a Command row now ("Pick a colour", `command::verbs`), so `picker` goes from
/// the bar's lists and groups instead of standing there as an unknown module.
fn picker_leaves_the_bar(root: &mut Table) -> bool {
    let Some(bar) = root.get_mut("bar").and_then(Item::as_table_like_mut) else {
        return false;
    };
    let drop = |a: &mut Array| -> bool {
        let before = a.len();
        a.retain(|v| v.as_str() != Some("picker"));
        a.len() != before
    };
    let mut changed = false;
    for k in ["left", "center", "right"] {
        if let Some(a) = bar.get_mut(k).and_then(Item::as_array_mut) {
            changed |= drop(a);
        }
    }
    if let Some(groups) = bar.get_mut("groups").and_then(Item::as_array_mut) {
        for g in groups.iter_mut() {
            if let Some(a) = g.as_array_mut() {
                changed |= drop(a);
            }
        }
    }
    changed
}

/// 2026-12-15: the island is the bar's time and its bell (DESIGN-SYSTEM §13): with it in the
/// bar, a `clock` or `notifications` entry draws nothing (`modules::clock::level`,
/// `modules::notifications::level`), so both go from the bar's lists and groups; nothing seen
/// changes. The island is in the bar when a list names it, or when the centre is not written
/// (the centre's default is the island). Without it, they are the bar's time and bell, and stay.
fn island_holds_clock_and_bell(root: &mut Table) -> bool {
    let Some(bar) = root.get_mut("bar").and_then(Item::as_table_like_mut) else {
        return false;
    };
    let names = |a: &Array, id: &str| a.iter().any(|v| v.as_str() == Some(id));
    let island = bar.get("center").is_none()
        || ["left", "center", "right"].iter().any(|k| {
            bar.get(k)
                .and_then(Item::as_array)
                .is_some_and(|a| names(a, "island"))
        });
    if !island {
        return false;
    }
    let drop = |a: &mut Array| -> bool {
        let before = a.len();
        // The first entry's lead (none, or a line break and indent) stays the first's: the one
        // after a dropped first kept its own space (`[ "media"]`).
        let lead = a.get(0).map(|v| v.decor().prefix().cloned());
        a.retain(|v| !matches!(v.as_str(), Some("clock" | "notifications")));
        if let (Some(lead), Some(first)) = (lead, a.get_mut(0)) {
            match lead {
                Some(p) => first.decor_mut().set_prefix(p),
                None => first.decor_mut().set_prefix(""),
            }
        }
        a.len() != before
    };
    let mut changed = false;
    for k in ["left", "center", "right"] {
        if let Some(a) = bar.get_mut(k).and_then(Item::as_array_mut) {
            changed |= drop(a);
        }
    }
    if let Some(groups) = bar.get_mut("groups").and_then(Item::as_array_mut) {
        for g in groups.iter_mut() {
            if let Some(a) = g.as_array_mut() {
                changed |= drop(a);
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    /// Lua's bar is read by config.toml's own rewrites: a released style and items work in a
    /// script as in the file.
    #[test]
    fn luas_bar_is_read_in_todays_terms() {
        let (style, [left, center, right]) = super::bar(
            Some("pills".into()),
            [
                Some(vec!["ports".into(), "status".into(), "picker".into()]),
                None,
                Some(vec!["clock".into()]),
            ],
        );
        assert_eq!(style.as_deref(), Some("bubbles"));
        assert_eq!(
            left.unwrap(),
            [
                "running",
                "network",
                "bluetooth",
                "volume",
                "battery",
                "notifications"
            ]
        );
        assert_eq!(center, None);
        assert_eq!(
            right.unwrap(),
            ["clock"],
            "the one-time rewrites are the file's own"
        );
    }

    use super::*;

    /// The user's layout loses only the two entries that drew nothing; a bar without the island keeps
    /// its clock and bell.
    #[test]
    fn the_island_holds_the_clock_and_the_bell() {
        let (out, changed) = after(
            island_holds_clock_and_bell,
            "[bar]\ncenter = [\"media\", \"island\", \"clock\", \"weather\", \"notifications\"]\n\
             right = [\"privacy\", \"power\"]\ngroups = [[\"battery\", \"notifications\"]]\n",
        );
        assert!(changed);
        assert_eq!(
            out,
            "[bar]\ncenter = [\"media\", \"island\", \"weather\"]\n\
             right = [\"privacy\", \"power\"]\ngroups = [[\"battery\"]]\n"
        );
        let own = "[bar]\ncenter = [\"clock\"]\nright = [\"notifications\"]\n";
        assert_eq!(after(island_holds_clock_and_bell, own), (own.into(), false));
        // No centre written: the island's, by default. A dropped first entry's space goes too.
        assert_eq!(
            after(
                island_holds_clock_and_bell,
                "[bar]\nright = [\"clock\", \"power\"]\n"
            ),
            ("[bar]\nright = [\"power\"]\n".into(), true)
        );
        // Once Settings has written the file, a clock the user adds again stays.
        let text = "[bar]\ncenter = [\"island\", \"clock\"]\n";
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        assert_eq!(run(doc.as_table_mut()).len(), 1);
        written();
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        assert!(run(doc.as_table_mut()).is_empty());
        assert_eq!(doc.to_string(), text);
    }

    /// `text` after `m`, and whether it said it changed it.
    fn after(m: fn(&mut Table) -> bool, text: &str) -> (String, bool) {
        let mut doc: toml_edit::DocumentMut = text.parse().unwrap();
        let changed = m(doc.as_table_mut());
        (doc.to_string(), changed)
    }

    #[test]
    fn glass_becomes_frosted() {
        assert_eq!(
            after(
                glass_is_frosted,
                "material = \"glass\" # clearer\nworkspaces = 4\n"
            ),
            (
                "material = \"frosted\" # clearer\nworkspaces = 4\n".into(),
                true
            )
        );
        let today = "material = \"black\"\n";
        assert_eq!(after(glass_is_frosted, today), (today.into(), false));
    }

    #[test]
    fn status_becomes_its_buttons() {
        let (text, changed) = after(
            status_is_its_buttons,
            concat!(
                "[bar]\n",
                "right = [\"updates\", \"privacy\", \"status\", \"power\", \"notifications\"]\n",
                "groups = [[\"privacy\", \"status\", \"power\"], [\"battery\", \"notifications\"]]\n",
            ),
        );
        assert!(changed);
        assert_eq!(
            text,
            concat!(
                "[bar]\n",
                "right = [\"updates\", \"privacy\", \"network\", \"bluetooth\", \"volume\", \"battery\", \"notifications\", \"power\"]\n",
                "groups = [[\"privacy\", \"network\", \"bluetooth\", \"volume\", \"battery\", \"notifications\", \"power\"], [\"battery\", \"notifications\"]]\n",
            )
        );
        // Already in today's terms: unchanged, to the byte.
        assert_eq!(after(status_is_its_buttons, &text), (text.clone(), false));
        // A group's `status` with none in the sections: its buttons too, the bell once.
        assert_eq!(
            after(
                status_is_its_buttons,
                "[bar]\nright = [\"power\"]\ngroups = [[\"status\", \"notifications\"]]\n"
            ),
            (
                "[bar]\nright = [\"power\"]\ngroups = [[\"network\", \"bluetooth\", \"volume\", \"battery\", \"notifications\"]]\n".into(),
                true
            )
        );
    }

    #[test]
    fn pills_become_bubbles_keeping_the_comment() {
        assert_eq!(
            after(pills_are_bubbles, "[bar]\nstyle = \"pills\" # floating\n"),
            ("[bar]\nstyle = \"bubbles\" # floating\n".into(), true)
        );
        let today = "[bar]\nstyle = \"bubbles\"\n";
        assert_eq!(after(pills_are_bubbles, today), (today.into(), false));
        assert!(!after(pills_are_bubbles, "[clock]\nformat = \"12h\"\n").1);
    }

    /// The first of `ports` and `containers` becomes `running` in its place, the other goes, and
    /// either goes where `running` already is; groups alike.
    #[test]
    fn ports_and_containers_become_running() {
        let (out, changed) = after(
            ports_and_containers_are_running,
            "[bar]\nleft = [\"ports\", \"workspaces\", \"containers\"]\n\
             right = [\"running\", \"containers\", \"tray\"]\n\
             groups = [[\"containers\", \"network\"]]\n",
        );
        assert!(changed);
        let doc: toml::Table = out.parse().unwrap();
        let bar = doc["bar"].as_table().unwrap();
        assert_eq!(
            bar["left"],
            toml::Value::from(vec!["running", "workspaces"])
        );
        assert_eq!(bar["right"], toml::Value::from(vec!["running", "tray"]));
        assert_eq!(
            bar["groups"],
            toml::Value::from(vec![vec!["running", "network"]])
        );
        let today = "[bar]\nright = [\"running\", \"tray\"]\n";
        assert_eq!(
            after(ports_and_containers_are_running, today),
            (today.into(), false)
        );
    }

    #[test]
    fn workspace_icons_go() {
        assert_eq!(
            after(
                no_workspace_icons,
                "[bar]\nworkspace_icons = true\nstyle = \"bubbles\"\n"
            ),
            ("[bar]\nstyle = \"bubbles\"\n".into(), true)
        );
        assert!(!after(no_workspace_icons, "[bar]\nstyle = \"bubbles\"\n").1);
    }

    #[test]
    fn pop_up_kinds_go() {
        assert_eq!(
            after(
                no_pop_up_kinds,
                "[notifications]\nbanner = 5\npop_ups_off = [\"songs\"]\n"
            ),
            ("[notifications]\nbanner = 5\n".into(), true)
        );
        assert!(!after(no_pop_up_kinds, "[notifications]\nbanner = 5\n").1);
    }

    #[test]
    fn urgent_in_dnd_goes() {
        assert_eq!(
            after(
                no_urgent_in_dnd,
                "[notifications]\nbanner = 5\nurgent_in_dnd = true\nquiet = []\n"
            ),
            ("[notifications]\nbanner = 5\nquiet = []\n".into(), true)
        );
        let today = "[notifications]\nthrough = [\"Signal\"]\n";
        assert_eq!(after(no_urgent_in_dnd, today), (today.into(), false));
    }

    #[test]
    fn the_picker_leaves_the_bar() {
        let (out, changed) = after(
            picker_leaves_the_bar,
            "[bar]\nright = [\"ports\", \"picker\", \"tray\"]\ngroups = [[\"picker\", \"tray\"]]\n",
        );
        assert!(changed);
        let doc: toml::Table = out.parse().unwrap();
        let bar = doc["bar"].as_table().unwrap();
        assert_eq!(bar["right"], toml::Value::from(vec!["ports", "tray"]));
        assert_eq!(bar["groups"], toml::Value::from(vec![vec!["tray"]]));
        assert!(!after(picker_leaves_the_bar, "[bar]\nright = [\"tray\"]\n").1);
    }

    #[test]
    fn motion_goes() {
        assert_eq!(
            after(
                no_motion,
                "workspaces = 4\n\n[motion]\nspeed = 2.0\nreduce = true\n\n[bar]\nstyle = \"full\"\n"
            ),
            ("workspaces = 4\n\n[bar]\nstyle = \"full\"\n".into(), true)
        );
        assert_eq!(
            after(no_motion, "workspaces = 4\n"),
            ("workspaces = 4\n".into(), false)
        );
    }

    #[test]
    fn launcher_becomes_command() {
        assert_eq!(
            after(launcher_is_command, "[launcher]\nfallbacks = [\"web\"]\n"),
            ("[command]\nfallbacks = [\"web\"]\n".into(), true)
        );
        let (text, _) = after(
            launcher_is_command,
            "[command]\nfallbacks = [\"run\"]\n[launcher]\nfallbacks = [\"web\"]\n",
        );
        assert!(text.contains("fallbacks = [\"run\"]") && !text.contains("launcher"));
        assert!(!after(launcher_is_command, "x = 1\n").1);
    }

    /// `[control]` reads as `[desk]` and no key is lost: every key either table held is in
    /// `[desk]` after, `[desk]`'s own value kept where both had one, comments with them; a
    /// `control` or `desk` that is not a table is left as written.
    #[test]
    fn control_becomes_desk_and_keeps_every_key() {
        let (text, changed) = after(
            control_is_desk,
            "# tiles I use\n[control]\ntiles = [\"wifi\", \"dnd\"] # mine\nfuture = 1\n",
        );
        assert!(changed);
        assert_eq!(
            text,
            "# tiles I use\n[desk]\ntiles = [\"wifi\", \"dnd\"] # mine\nfuture = 1\n"
        );
        // Both: `[desk]`'s value stays; every key and every comment of both is kept.
        let (text, changed) = after(
            control_is_desk,
            "# mine first\n[desk]\n# chosen later\ntiles = [\"caffeine\"]\n\n# from before\n\
             [control]\n# the old list\ntiles = [\"wifi\"]\n# kept\nold = true\n",
        );
        assert!(changed);
        assert_eq!(
            text,
            "# from before\n# mine first\n[desk]\n# the old list\n# chosen later\n\
             tiles = [\"caffeine\"]\n# kept\nold = true\n"
        );
        // Inline or dotted, with their comments.
        let (text, _) = after(
            control_is_desk,
            "# my tiles\ncontrol = { tiles = [\"wifi\"] }\n",
        );
        assert_eq!(text, "# my tiles\ndesk = { tiles = [\"wifi\"] }\n");
        let (text, _) = after(control_is_desk, "control.tiles = [\"wifi\"] # dotted\n");
        assert_eq!(text, "desk.tiles = [\"wifi\"] # dotted\n");
        // Mistakes stay as written, both of them.
        for mistake in ["control = 3\n", "desk = 3\n[control]\ntiles = [\"wifi\"]\n"] {
            assert_eq!(after(control_is_desk, mistake), (mistake.into(), false));
        }
        assert!(!after(control_is_desk, "[desk]\ntiles = []\n").1);
    }

    #[test]
    fn they_are_in_date_order_and_run_twice_change_nothing() {
        assert!(MIGRATIONS.windows(2).all(|w| w[0].date <= w[1].date));
        let mut doc: toml_edit::DocumentMut =
            "material = \"glass\"\n[motion]\nspeed = 1.0\n[bar]\nleft = [\"status\", \"picker\"]\n"
                .parse()
                .unwrap();
        // The old `status` button's bell beside the island (the centre's default) goes too.
        assert_eq!(run(doc.as_table_mut()).len(), 5);
        assert!(!doc.to_string().contains("notifications"));
        let mut doc: toml_edit::DocumentMut = "[launcher]\nfallbacks = []\n".parse().unwrap();
        assert_eq!(run(doc.as_table_mut()).len(), 1);
        let once = doc.to_string();
        assert!(run(doc.as_table_mut()).is_empty());
        assert_eq!(doc.to_string(), once);
    }
}
