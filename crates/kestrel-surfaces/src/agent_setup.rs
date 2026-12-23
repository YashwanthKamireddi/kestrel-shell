//! Connecting Claude Code to kestrel (critique A2; DESIGN-v2 §11 rule 10, "setup is a step"):
//! each Claude Code config folder Claude Code really uses (`~/.claude`, `$CLAUDE_CONFIG_DIR`,
//! and every folder a running Claude Code session was seen using: `seen`) gets kestrel's hooks
//! (session events and the approval card) and its status line (plan limits and context) merged
//! into its settings.json. `kestrel agent setup`
//! does it, and Settings › Agents shows each folder Connected or not and runs it.
//!
//! The merge edits only what is kestrel's, and is idempotent: a hook already there is left as
//! it is, a kestrel hook with an older command is brought up to date, the user's own hooks stay.
//! The user's status line is never replaced: Claude Code runs one command, so the user's is passed through
//! kestrel, `kestrel agent status --then '<their command>'`, which runs it with the same input and
//! prints its output unchanged (kestrel reads the same JSON on the way); one already passed
//! through stays as it is. Every other key and field (`refreshInterval`, anything kestrel does
//! not know) stays, in the user's order (serde_json's `preserve_order`). The file is written only when
//! it changes, whole (atomic), to the real file behind a link (folders that share one
//! settings.json by links are one file, written once), and the original is kept beside that
//! file the first time (`settings.json.before-kestrel`, never overwritten after).
//!
//! It replaced the user's own `jq` status line with kestrel's and dropped its `refreshInterval`, and
//! each run copied the file over the kept one (critique of 2026-12-14).

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// kestrel's hooks: the event, a matcher (None: none), the command, and its timeout.
const HOOKS: [(&str, Option<&str>, &str, Option<u64>); 6] = [
    ("SessionStart", None, "kestrel agent event working", None),
    (
        "UserPromptSubmit",
        None,
        "kestrel agent event working",
        None,
    ),
    ("Notification", None, "kestrel agent event waiting", None),
    ("Stop", None, "kestrel agent event done", None),
    ("SessionEnd", None, "kestrel agent event ended", None),
    (
        "PermissionRequest",
        Some("*"),
        "kestrel agent approve --timeout 120",
        Some(150),
    ),
];

/// The status line's command (the user's own, when the user has one, after `--then`).
const STATUS: &str = "kestrel agent status";

/// Where the original settings.json is kept, beside the real file, once.
const KEPT: &str = "settings.json.before-kestrel";

/// A Claude Code config folder and how connected it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub dir: PathBuf,
    /// Every kestrel hook is there.
    pub hooks: bool,
    /// The status line passes through kestrel (kestrel's alone, or the user's own run by kestrel).
    pub status: bool,
    /// Why its settings.json can't be read (not JSON): said, never overwritten.
    pub why: Option<String>,
}

impl Folder {
    pub fn connected(&self) -> bool {
        self.hooks && self.status && self.why.is_none()
    }
}

/// The Claude Code config folders here: `$CLAUDE_CONFIG_DIR`, `~/.claude` (Claude Code's
/// own default), and those running sessions were seen using (state.toml, `seen`), each while
/// it exists. A `~/.claude*` folder is never taken by its name: one with a `sessions/` folder
/// was, so a backup copy was set up as if it were in use.
pub fn folders(home: &Path) -> Vec<PathBuf> {
    let seen: Vec<PathBuf> =
        crate::state::get(|s| s.agents.config_dirs.iter().map(PathBuf::from).collect());
    folders_from(
        home,
        std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
        seen,
    )
}

/// `folders` from this process's `CLAUDE_CONFIG_DIR` `env` and the folders `seen`.
fn folders_from(home: &Path, env: Option<PathBuf>, seen: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in env
        .into_iter()
        .chain(std::iter::once(home.join(".claude")))
        .chain(seen)
    {
        if d.is_dir() && !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

/// The folders running Claude Code sessions use now (`agents::Snapshot::config_dirs`): kept in
/// state.toml (written only when one is new), so Settings › Agents and `kestrel agent
/// setup` know them after the sessions end.
pub fn seen(dirs: &[PathBuf]) {
    let new: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .filter(|d| crate::state::get(|s| !s.agents.config_dirs.contains(d)))
        .collect();
    if new.is_empty() {
        return;
    }
    crate::state::update(|s| {
        s.agents.config_dirs.extend(new);
        s.agents.config_dirs.sort();
        s.agents.config_dirs.dedup();
    });
}

/// How connected `dir` is (its settings.json read).
pub fn status(dir: &Path) -> Folder {
    let mut f = Folder {
        dir: dir.to_path_buf(),
        hooks: false,
        status: false,
        why: None,
    };
    match read(dir) {
        Ok(v) => {
            f.hooks = HOOKS.iter().all(|h| has_hook(&v, h.0, h.2));
            f.status = v
                .pointer("/statusLine/command")
                .and_then(Value::as_str)
                .is_some_and(passes_through);
        }
        Err(why) => f.why = Some(why),
    }
    f
}

/// Every folder found and how connected it is.
pub fn all() -> Vec<Folder> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    folders(&home).iter().map(|d| status(d)).collect()
}

/// settings.json in `dir`: its JSON (an empty object when there is none yet).
fn read(dir: &Path) -> Result<Value, String> {
    read_file(&dir.join("settings.json")).map(|(v, _)| v)
}

/// The settings file `p`: its JSON (an empty object when there is none yet) and its bytes as
/// read (None: it does not exist), to know whether it changed before it is replaced.
fn read_file(p: &Path) -> Result<(Value, Option<Vec<u8>>), String> {
    let bytes = match std::fs::read(p) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let text = bytes
        .as_deref()
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    let v = if text.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str::<Value>(&text)
            .map_err(|e| format!("{} is not JSON ({e}); not changed", p.display()))?
    };
    if !v.is_object() {
        return Err(format!("{} is not a JSON object; not changed", p.display()));
    }
    Ok((v, bytes))
}

/// Whether event `event` has a hook running `command`.
fn has_hook(v: &Value, event: &str, command: &str) -> bool {
    commands(v, event).any(|c| c.trim() == command)
}

/// Every hook command under `event`.
fn commands<'a>(v: &'a Value, event: &str) -> impl Iterator<Item = &'a str> {
    v.pointer(&format!("/hooks/{event}"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| g.get("hooks").and_then(Value::as_array))
        .flatten()
        .filter_map(|h| h.get("command").and_then(Value::as_str))
}

/// `v` with kestrel's hooks and status line merged in (`merge`'s rules in the module doc);
/// whether it changed.
pub fn merge(v: &mut Value) -> bool {
    let before = v.clone();
    let Some(root) = v.as_object_mut() else {
        return false;
    };
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    if !hooks.is_object() {
        *hooks = Value::Object(Map::new());
    }
    if let Some(hooks) = hooks.as_object_mut() {
        for (event, matcher, command, timeout) in HOOKS {
            let groups = hooks
                .entry(event)
                .or_insert_with(|| Value::Array(Vec::new()));
            if !groups.is_array() {
                *groups = Value::Array(Vec::new());
            }
            let Some(groups) = groups.as_array_mut() else {
                continue;
            };
            // A kestrel hook already here (perhaps an older command) is brought up to date.
            let mut found = false;
            for g in groups.iter_mut() {
                let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                    continue;
                };
                for h in list.iter_mut() {
                    let ours = h
                        .get("command")
                        .and_then(Value::as_str)
                        .is_some_and(|c| c.trim().starts_with(own_prefix(command)));
                    if ours && !found {
                        found = true;
                        if let Some(o) = h.as_object_mut() {
                            o.insert("type".into(), json!("command"));
                            o.insert("command".into(), json!(command));
                            if let Some(t) = timeout {
                                o.insert("timeout".into(), json!(t));
                            }
                        }
                    }
                }
            }
            if !found {
                let mut hook = json!({ "type": "command", "command": command });
                if let (Some(t), Some(o)) = (timeout, hook.as_object_mut()) {
                    o.insert("timeout".into(), json!(t));
                }
                let mut group = json!({ "hooks": [hook] });
                if let (Some(m), Some(o)) = (matcher, group.as_object_mut()) {
                    o.insert("matcher".into(), json!(m));
                }
                groups.push(group);
            }
        }
    }
    status_line(root);
    *v != before
}

/// Whether status line command `c` already passes through kestrel (`kestrel agent status`,
/// alone or with `--then`).
fn passes_through(c: &str) -> bool {
    let c = c.trim();
    c == STATUS || c.strip_prefix(STATUS).is_some_and(|r| r.starts_with(' '))
}

/// `command` run by kestrel's status line: `kestrel agent status --then '<command>'`, quoted
/// for the shell Claude Code runs it in.
fn through(command: &str) -> String {
    format!("{STATUS} --then '{}'", command.replace('\'', "'\\''"))
}

/// The status line passed through kestrel: none, kestrel's; the user's own command, run by kestrel
/// (`through`); one that already passes through, as it is. Its other fields stay as written.
fn status_line(root: &mut Map<String, Value>) {
    let line = root
        .entry("statusLine")
        .or_insert_with(|| json!({ "type": "command", "command": STATUS }));
    // Not an object: Claude Code reads none from it either (the kept file has it).
    if !line.is_object() {
        *line = json!({ "type": "command", "command": STATUS });
    }
    let Some(o) = line.as_object_mut() else {
        return;
    };
    let now = match o.get("command").and_then(Value::as_str) {
        Some(c) if passes_through(c) => return,
        Some(c) if !c.trim().is_empty() => through(c),
        _ => STATUS.to_string(),
    };
    o.insert("command".into(), json!(now));
    o.entry("type").or_insert_with(|| json!("command"));
}

/// `kestrel agent status --then <command>`: the user's own status line `command` run in the shell
/// Claude Code runs it in (`sh -c`), with the same `input` on its standard input; what it
/// printed, and its exit status (1 when a signal ended it). Its errors go to this process's.
pub fn run_through(command: &str, input: &[u8]) -> std::io::Result<(Vec<u8>, i32)> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    // Fed on its own thread: a command that prints before it reads never waits on this one.
    let feed = child.stdin.take().map(|mut stdin| {
        let input = input.to_vec();
        std::thread::spawn(move || {
            // One that never reads its input closes the pipe early: not an error.
            let _ = stdin.write_all(&input);
        })
    });
    let out = child.wait_with_output()?;
    if let Some(f) = feed {
        let _ = f.join();
    }
    Ok((out.stdout, out.status.code().unwrap_or(1)))
}

/// What marks a command as kestrel's own for that hook ("kestrel agent event", "kestrel agent
/// approve"): its first three words.
fn own_prefix(command: &str) -> &str {
    let mut ends = command.match_indices(' ').map(|(i, _)| i);
    let _ = ends.next();
    let _ = ends.next();
    ends.next().map_or(command, |i| &command[..i])
}

/// The file behind `dir`'s settings.json: a link's target, followed (folders that share one
/// settings.json by links are one file).
fn real_file(dir: &Path) -> PathBuf {
    let p = dir.join("settings.json");
    std::fs::canonicalize(&p).unwrap_or(p)
}

/// How many times a file changed by another program meanwhile is read and merged again
/// before setup gives up on it.
const TRIES: usize = 3;

/// Connects `dir`: merges, keeps the original beside the real file the first time, writes the
/// new one whole. Whether anything was written.
///
/// Claude Code (and the user) edit the same file: it is replaced only if it still holds what
/// was read, else read and merged again (`TRIES`), else left with why. It was written over
/// whatever had changed since it was read.
pub fn setup(dir: &Path) -> Result<bool, String> {
    setup_with(dir, || {})
}

/// `setup`, `meanwhile` run after each read (a test's concurrent writer).
fn setup_with(dir: &Path, mut meanwhile: impl FnMut()) -> Result<bool, String> {
    let p = real_file(dir);
    for _ in 0..TRIES {
        let (mut v, was) = read_file(&p)?;
        if !merge(&mut v) {
            return Ok(false);
        }
        if let Some(original) = &was {
            keep(&p, original)?;
        }
        meanwhile();
        let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())? + "\n";
        match crate::services::files::replace_if_unchanged(&p, was.as_deref(), text.as_bytes()) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => return Err(format!("{}: {e}", p.display())),
        }
    }
    Err(format!(
        "{}: changed by another program each time it was read; not changed (try again)",
        p.display()
    ))
}

/// The user's original settings file `p` (its bytes `original`) kept beside it as `KEPT`, the first
/// time only: a later run never copies a connected file over it.
fn keep(p: &Path, original: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let kept = p.with_file_name(KEPT);
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&kept)
        .and_then(|mut f| f.write_all(original).and_then(|()| f.sync_all()));
    match made {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&kept);
            Err(format!("{}: not kept ({e}); not changed", p.display()))
        }
    }
}

/// Connects every folder found: one line each (for `kestrel agent setup`), and whether all
/// went well.
pub fn setup_all() -> (Vec<String>, bool) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return (vec!["no home folder".into()], false);
    };
    let dirs = folders(&home);
    if dirs.is_empty() {
        return (
            vec![
                "No Claude Code folder found (~/.claude, $CLAUDE_CONFIG_DIR, or one a running \
                 session used)."
                    .into(),
            ],
            false,
        );
    }
    let mut ok = true;
    // Each real file once: a folder whose settings.json links to one already done says so.
    let mut done: Vec<(PathBuf, &Path)> = Vec::new();
    let lines = dirs
        .iter()
        .map(|d| {
            let file = real_file(d);
            if let Some((_, first)) = done.iter().find(|(f, _)| *f == file) {
                return format!(
                    "{}: the same settings.json as {}",
                    d.display(),
                    first.display()
                );
            }
            done.push((file, d));
            match setup(d) {
                Ok(true) => format!("{}: connected", d.display()),
                Ok(false) => format!("{}: already connected", d.display()),
                Err(why) => {
                    ok = false;
                    why
                }
            }
        })
        .collect();
    (lines, ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The user's own hooks and keys stay; kestrel's are added once; a second run changes nothing; an
    /// older kestrel command is brought up to date; the user's status line is passed through.
    #[test]
    fn merging_is_idempotent_and_keeps_his_own() {
        let mut v = json!({
            "model": "opus",
            "statusLine": { "type": "command", "command": "jq -r .model" },
            "hooks": {
                "Stop": [{ "hooks": [{ "type": "command", "command": "notify-send done" }] }],
                "PermissionRequest": [{ "matcher": "*", "hooks": [
                    { "type": "command", "command": "kestrel agent approve --timeout 60" }
                ] }]
            }
        });
        assert!(merge(&mut v));
        assert_eq!(v["model"], "opus");
        assert_eq!(
            v["statusLine"]["command"],
            "kestrel agent status --then 'jq -r .model'"
        );
        let stop: Vec<&str> = commands(&v, "Stop").collect();
        assert_eq!(stop, ["notify-send done", "kestrel agent event done"]);
        let approve: Vec<&str> = commands(&v, "PermissionRequest").collect();
        assert_eq!(
            approve,
            ["kestrel agent approve --timeout 120"],
            "updated, not doubled"
        );
        for (event, _, command, _) in HOOKS {
            assert!(has_hook(&v, event, command), "{event}");
        }
        let once = v.clone();
        assert!(!merge(&mut v), "a second run changes nothing");
        assert_eq!(v, once);
    }

    /// A folder is set up whole, its old file kept; one that is not JSON is said and left.
    #[test]
    fn setup_keeps_the_old_file_and_never_overwrites_a_broken_one() {
        let dir = std::env::temp_dir().join(format!("kestrel-agent-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{\"model\": \"opus\"}").unwrap();
        assert!(!status(&dir).connected());
        assert_eq!(setup(&dir), Ok(true));
        assert!(status(&dir).connected());
        assert!(
            std::fs::read_to_string(dir.join("settings.json.before-kestrel"))
                .unwrap()
                .contains("opus")
        );
        assert_eq!(setup(&dir), Ok(false), "idempotent");
        std::fs::write(dir.join("settings.json"), "{ not json").unwrap();
        assert!(setup(&dir).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json")).unwrap(),
            "{ not json"
        );
        assert!(status(&dir).why.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The user's settings.json as it is (critique 2026-12-14: setup replaced the user's jq status line with
    /// kestrel's and dropped `refreshInterval`; the keys came back sorted): the user's command is run
    /// by kestrel's, every other field and key stays, in the user's order, and a second run changes
    /// nothing.
    #[test]
    fn his_status_line_is_passed_through_and_nothing_else_of_his_changes() {
        let jq = r#"jq -r '[.model.display_name, (.effort.level // empty)] | join("  ·  ")'"#;
        let text = format!(
            r#"{{
  "permissions": {{ "allow": ["Bash(cat:*)"], "defaultMode": "auto" }},
  "hooks": {{}},
  "statusLine": {{ "type": "command", "command": {}, "refreshInterval": 60, "padding": 0 }},
  "enabledPlugins": {{ "b@x": true, "a@x": false }},
  "tui": {{ "zeta": 1, "alpha": 2 }},
  "theme": "dark"
}}"#,
            serde_json::to_string(jq).unwrap()
        );
        let mut v: Value = serde_json::from_str(&text).unwrap();
        assert!(merge(&mut v));
        let line = &v["statusLine"];
        assert_eq!(line["command"], format!("{STATUS} --then {}", quoted(jq)));
        assert_eq!(line["refreshInterval"], 60);
        assert_eq!(line["padding"], 0);
        assert_eq!(line["type"], "command");
        let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
        assert_eq!(
            keys(&v),
            [
                "permissions",
                "hooks",
                "statusLine",
                "enabledPlugins",
                "tui",
                "theme"
            ]
        );
        assert_eq!(keys(&v["tui"]), ["zeta", "alpha"], "own order, not sorted");
        assert_eq!(keys(&v["enabledPlugins"]), ["b@x", "a@x"]);
        assert_eq!(
            keys(line),
            ["type", "command", "refreshInterval", "padding"]
        );
        let once = v.clone();
        assert!(!merge(&mut v), "already passed through: unchanged");
        assert_eq!(v, once);
        // None at all: kestrel's alone.
        let mut bare = json!({});
        assert!(merge(&mut bare));
        assert_eq!(bare["statusLine"]["command"], STATUS);
    }

    /// `quoted` as the test spells it: the shell's single quotes.
    fn quoted(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    /// What Claude Code runs (`sh -c` on the command) hands `--then` the user's command exactly, and
    /// `run_through` runs it with the same input, its output and exit status unchanged.
    #[test]
    fn the_status_line_runs_his_command_with_the_same_input() {
        let his = r#"printf '%s|' "it's" && sed 's/a/b/'"#;
        let line = through(his);
        // The shell's word for `--then`, as kestrel's argv gets it.
        let echoed = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(line.replacen(&format!("{STATUS} --then "), "printf %s ", 1))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(echoed.stdout).unwrap(), his);
        let (out, code) = run_through(his, b"a-json\n").unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "it's|b-json\n");
        assert_eq!(code, 0);
        assert_eq!(run_through("cat >/dev/null; exit 3", b"{}").unwrap().1, 3);
    }

    /// Folders sharing one settings.json by links (three on the development machine): the real file is written, the
    /// links stay links, the original is kept beside it once and never copied over.
    #[test]
    fn a_shared_file_is_written_through_its_links_and_kept_once() {
        let root = std::env::temp_dir().join(format!("kestrel-agent-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (main, other) = (root.join(".claude"), root.join(".claude-personal"));
        std::fs::create_dir_all(&main).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let original = "{\"statusLine\": {\"type\": \"command\", \"command\": \"jq .\"}}";
        std::fs::write(main.join("settings.json"), original).unwrap();
        std::os::unix::fs::symlink(main.join("settings.json"), other.join("settings.json"))
            .unwrap();
        assert_eq!(setup(&other), Ok(true));
        assert!(
            std::fs::symlink_metadata(other.join("settings.json"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(status(&main).connected());
        assert_eq!(setup(&main), Ok(false), "one file, written once");
        assert!(!other.join(KEPT).exists(), "kept beside the real file");
        assert_eq!(std::fs::read_to_string(main.join(KEPT)).unwrap(), original);
        // Changed since (a hook taken out by hand) and connected again: the user's original stays.
        let mut v = read(&main).unwrap();
        v["hooks"]["Stop"] = json!([]);
        std::fs::write(main.join("settings.json"), v.to_string()).unwrap();
        assert_eq!(setup(&main), Ok(true));
        assert_eq!(std::fs::read_to_string(main.join(KEPT)).unwrap(), original);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A backup folder with `sessions/` is never set up: only `~/.claude`, the environment's
    /// and the folders running sessions were seen using (critique of 2026-12-14).
    #[test]
    fn only_folders_claude_code_uses_are_set_up() {
        let home = std::env::temp_dir().join(format!("kestrel-agent-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in [".claude", ".claude.bak/sessions", ".claude-work/sessions"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        let found = folders_from(&home, None, vec![home.join(".claude-work")]);
        assert_eq!(found, [home.join(".claude"), home.join(".claude-work")]);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A change made by another program between the read and the write is never written
    /// over: read and merged again, both kept; one that keeps changing is left with why.
    #[test]
    fn a_change_made_meanwhile_is_kept() {
        let dir = std::env::temp_dir().join(format!("kestrel-agent-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{\"model\": \"opus\"}").unwrap();
        let mut once = true;
        let r = setup_with(&dir, || {
            if std::mem::take(&mut once) {
                std::fs::write(&file, "{\"model\": \"opus\", \"theme\": \"dark\"}").unwrap();
            }
        });
        assert_eq!(r, Ok(true));
        let v = read(&dir).unwrap();
        assert_eq!(v["theme"], "dark", "the change made meanwhile stays");
        assert!(status(&dir).connected());
        std::fs::write(&file, "{}").unwrap();
        let mut n = 0;
        let r = setup_with(&dir, || {
            n += 1;
            std::fs::write(&file, format!("{{\"n\": {n}}}")).unwrap();
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"n\": 3}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn own_prefix_is_its_first_three_words() {
        assert_eq!(
            own_prefix("kestrel agent event working"),
            "kestrel agent event"
        );
        assert_eq!(
            own_prefix("kestrel agent approve --timeout 120"),
            "kestrel agent approve"
        );
        assert_eq!(own_prefix("kestrel agent status"), "kestrel agent status");
    }
}
