//! Developer sources, keyboard first as Raycast's and DMS's: SSH hosts (Enter: `ssh` in the
//! default terminal), Zed's recent projects (Enter: opened in Zed), herdr's workspaces (Enter:
//! that workspace, in the terminal showing herdr) and the git projects under `[agents]
//! projects_dir` (Enter: the project started in place, `start`; Ctrl+K: only Zed, a terminal
//! there or a new Claude session, as a window's actions are shown).
//!
//! `@` lists them all (`@ssh`, `@zed`, `@herdr`, `@git` one kind), and the best two show among
//! everything else a query finds. What they show is read off the UI thread (`load`): the SSH
//! config and Zed's database once inotify says they changed (`services::dev`), herdr's
//! workspaces from its socket each time the launcher opens; the projects with the agents'.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::services::{agents, dev, herdr};

/// One developer source's row.
pub enum Row<'a> {
    Ssh(&'a dev::SshHost),
    Zed(&'a dev::ZedProject),
    Herdr(&'a herdr::Workspace),
    Project(&'a agents::Project),
    /// One of a project's actions, shown instead of the results (Ctrl+K on its row).
    ProjectDo(&'a agents::Project, ProjectDo),
}

/// What can be done with a git project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectDo {
    /// Its herdr workspace and its Zed window, each shown if open, opened if missing (P13).
    Start,
    Zed,
    Terminal,
    Claude,
}

impl ProjectDo {
    fn title(self) -> &'static str {
        match self {
            ProjectDo::Start => "Open project",
            ProjectDo::Zed => "Open in Zed",
            ProjectDo::Terminal => "Open terminal here",
            ProjectDo::Claude => "New Claude session",
        }
    }
}

/// The kinds, in the order `@` lists them, with the word that picks one (`@ssh`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Herdr,
    Zed,
    Git,
    Ssh,
}

const KINDS: [(Kind, &str); 4] = [
    (Kind::Herdr, "herdr"),
    (Kind::Zed, "zed"),
    (Kind::Git, "git"),
    (Kind::Ssh, "ssh"),
];

/// The SSH hosts and Zed's projects (read again only when changed) and herdr's workspaces,
/// off the UI thread.
pub(super) fn load() -> Task<Message> {
    Task::batch([
        Task::perform(dev::sources(), Message::Dev),
        Task::perform(herdr::workspaces(), Message::Herdr),
    ])
}

/// The folder a path is in, home as `~`.
fn place(p: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let d = p.parent().unwrap_or(p).to_string_lossy();
    match d.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => d.into_owned(),
    }
}

impl Row<'_> {
    pub fn title(&self) -> String {
        match self {
            Row::Ssh(h) => h.name.clone(),
            Row::Zed(z) => {
                let names: Vec<String> = z
                    .paths
                    .iter()
                    .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
                    .collect();
                names.join(", ")
            }
            Row::Herdr(w) => w.label.clone(),
            Row::Project(p) => p.name.clone(),
            Row::ProjectDo(_, d) => d.title().to_string(),
        }
    }

    /// The line under the title: what it is, and where (a place alone, in machine text: Zed's
    /// own mark says what it is).
    fn sub(&self) -> String {
        match self {
            Row::Ssh(h) if h.detail.is_empty() => "SSH".into(),
            Row::Ssh(h) => format!("SSH \u{b7} {}", h.detail),
            Row::Zed(z) => z.paths.first().map(|p| place(p)).unwrap_or_default(),
            Row::Herdr(w) => {
                let mut s = format!("herdr \u{b7} Workspace {}", w.number);
                if w.tabs > 1 {
                    s += &format!(" \u{b7} {} tabs", w.tabs);
                }
                let agent = match w.status.as_str() {
                    "working" => "Agent working",
                    "blocked" => "Agent waiting",
                    "done" => "Agent done",
                    _ => "",
                };
                if !agent.is_empty() {
                    s += &format!(" \u{b7} {agent}");
                }
                s
            }
            Row::Project(p) => ui::home_path(&p.dir),
            Row::ProjectDo(p, _) => p.name.clone(),
        }
    }

    /// Its key in the launch counts (most used first).
    fn key(&self) -> Option<String> {
        match self {
            Row::Ssh(h) => Some(format!("dev:ssh:{}", h.name)),
            Row::Zed(z) => z.paths.first().map(|p| format!("dev:zed:{}", p.display())),
            Row::Herdr(w) => Some(format!("dev:herdr:{}", w.label)),
            Row::Project(p) => Some(format!("dev:git:{}", p.dir.display())),
            Row::ProjectDo(..) => None,
        }
    }

    /// The texts it is found by: (counted three times, counted once).
    fn texts(&self) -> (String, String) {
        match self {
            Row::Ssh(h) => (h.name.clone(), h.detail.clone()),
            Row::Zed(z) => (
                self.title(),
                z.paths
                    .first()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ),
            // By name only: their kind's words ("git project") made "pro", "git" or "work"
            // bring up two unrelated projects (`@` picks a kind).
            Row::Herdr(w) => (w.label.clone(), String::new()),
            Row::Project(p) => (p.name.clone(), String::new()),
            Row::ProjectDo(_, d) => (d.title().into(), String::new()),
        }
    }

    /// How well it matches `q` (anything for nothing typed), its launches counting as an
    /// app's do.
    fn score(&self, q: &str, counts: &HashMap<String, u32>) -> Option<i32> {
        let (main, more) = self.texts();
        let best = [
            apps::score_contains(q, &main).map(|v| v * 3),
            apps::score_word(q, &more),
        ]
        .into_iter()
        .flatten()
        .max()?;
        let used = self
            .key()
            .and_then(|k| counts.get(&k).copied())
            .unwrap_or(0) as i32;
        Some(best + used.min(50) * 4)
    }
}

/// Every row of one kind.
fn rows_of<'a>(k: Kind, st: &'a State) -> Vec<Row<'a>> {
    match k {
        Kind::Herdr => st.herdr.iter().map(Row::Herdr).collect(),
        Kind::Zed => st.dev.zed.iter().map(Row::Zed).collect(),
        Kind::Git => st.projects.iter().map(Row::Project).collect(),
        Kind::Ssh => st.dev.ssh.iter().map(Row::Ssh).collect(),
    }
}

/// Each kind's rows matching `q`, best first (equals in their own order).
fn scored<'a>(q: &str, st: &'a State, only: Option<Kind>) -> Vec<Vec<(i32, Row<'a>)>> {
    KINDS
        .iter()
        .filter(|(k, _)| only.is_none_or(|o| o == *k))
        .map(|(k, _)| {
            let mut v: Vec<(i32, Row<'a>)> = rows_of(*k, st)
                .into_iter()
                .filter_map(|r| Some((r.score(q, &st.counts)?, r)))
                .collect();
            v.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
            v
        })
        .collect()
}

/// `@…`: the developer sources matching what follows (a kind's word first: that kind only).
/// Nothing typed: each kind gets its share of the rows, the most used first, kinds together;
/// else the best of all.
pub(super) fn listed<'a>(f: &str, st: &'a State) -> Vec<Entry<'a>> {
    let f = f.trim();
    let (word, rest) = f.split_once(' ').unwrap_or((f, ""));
    let (only, q) = match KINDS.iter().find(|(_, w)| w.eq_ignore_ascii_case(word)) {
        Some((k, _)) => (Some(*k), rest.trim()),
        None => (None, f),
    };
    let groups = scored(q, st, only);
    if !q.is_empty() {
        let mut all: Vec<(i32, Row<'a>)> = groups.into_iter().flatten().collect();
        all.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
        return all
            .into_iter()
            .take(MAX_RESULTS)
            .map(|(_, r)| Entry::Dev(r))
            .collect();
    }
    // One row to each kind in turn until the list is full.
    let mut share = vec![0; groups.len()];
    let mut left = MAX_RESULTS;
    while left > 0 {
        let mut gave = false;
        for (n, g) in share.iter_mut().zip(&groups) {
            if left > 0 && *n < g.len() {
                *n += 1;
                left -= 1;
                gave = true;
            }
        }
        if !gave {
            break;
        }
    }
    groups
        .into_iter()
        .zip(share)
        .flat_map(|(g, n)| g.into_iter().take(n).map(|(_, r)| Entry::Dev(r)))
        .collect()
}

/// The best two developer sources for a plain query (two letters at least, as typed).
pub(super) fn found<'a>(q: &str, st: &'a State) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let mut all: Vec<(i32, Row<'a>)> = scored(q, st, None).into_iter().flatten().collect();
    all.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    all.into_iter()
        .take(MAX)
        .map(|(_, r)| Entry::Dev(r))
        .collect()
}

/// A project's actions (its folder `dir`), narrowed by what is typed: Zed's only when it is
/// installed.
pub(super) fn project_actions<'a>(q: &str, st: &'a State, dir: &std::path::Path) -> Vec<Entry<'a>> {
    let Some(p) = st.projects.iter().find(|p| p.dir == dir) else {
        return Vec::new();
    };
    [
        ProjectDo::Start,
        ProjectDo::Zed,
        ProjectDo::Terminal,
        ProjectDo::Claude,
    ]
    .into_iter()
    .filter(|d| *d != ProjectDo::Zed || st.dev.zed_bin.is_some())
    .filter(|d| q.is_empty() || apps::score_contains(q, d.title()).is_some())
    .map(|d| Entry::Dev(Row::ProjectDo(p, d)))
    .collect()
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `cmd` (made on a blocking thread: the default terminal is read from disk) started by the
/// compositor; a failure is said on the island.
fn exec_later(cmd: impl FnOnce() -> Result<String, String> + Send + 'static) -> Act {
    Act::Try(
        "Not started",
        Task::future(async move {
            let cmd = tokio::task::spawn_blocking(cmd)
                .await
                .map_err(|e| format!("the command could not be made ({e})"))??;
            crate::services::compositor::run(Action::Exec(cmd)).await
        }),
    )
}

/// What Enter on a row does, and its key in the launch counts.
pub(super) fn act(r: &Row<'_>, st: &State) -> (Option<String>, Act) {
    let zed = |paths: &[PathBuf]| {
        let bin = st.dev.zed_bin.clone().unwrap_or_else(|| "zed".into());
        let args: Vec<String> = paths.iter().map(|p| quote(&p.to_string_lossy())).collect();
        Act::Dispatch(Action::Exec(format!("{bin} {}", args.join(" "))))
    };
    let project = |p: &agents::Project, d: ProjectDo| match d {
        ProjectDo::Start => Act::Try(
            "Not started",
            Task::future(start(p.dir.clone(), st.dev.zed_bin.clone())),
        ),
        ProjectDo::Zed => zed(std::slice::from_ref(&p.dir)),
        ProjectDo::Terminal => {
            let dir = p.dir.clone();
            exec_later(move || crate::services::defaults::terminal_in(&dir))
        }
        ProjectDo::Claude => Act::Try(
            "Not started",
            Task::future(agents::start(p.dir.clone(), None)),
        ),
    };
    let act = match r {
        Row::Ssh(h) => {
            let name = h.name.clone();
            exec_later(move || {
                crate::services::defaults::in_terminal(
                    &format!("ssh {}", quote(&name)),
                    Some(&name),
                )
            })
        }
        Row::Zed(z) => zed(&z.paths),
        Row::Herdr(w) => Act::Try(
            "Not shown",
            Task::future(agents::focus_herdr_workspace(w.id.clone())),
        ),
        Row::Project(p) => project(p, ProjectDo::Start),
        Row::ProjectDo(p, d) => project(p, *d),
    };
    (r.key(), act.and(Act::Close))
}

/// Starts a project in place (P13; PowerToys Workspaces' "move existing windows" instead of
/// opening new ones): its herdr workspace (`herdr_workspace`), then its Zed window, each shown
/// when it is open and opened only when it is missing, Zed last so it ends in front. Each is
/// found from its real source when Enter is pressed: herdr's lists, and Hyprland's windows by
/// Zed's title (its default `window_title_format`, "${projectName} — ${fileName}"). One that
/// fails never stops the other: what can be opened is, then what failed is said. Without herdr
/// the folder's terminal can't be told from any other, so it is opened only when there is no
/// Zed either (the row's own action, Ctrl+Enter, opens one any time).
async fn start(dir: PathBuf, zed: Option<String>) -> Result<(), String> {
    use crate::services::compositor::{self, Action};
    let label = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let herdr_on = herdr::running();
    let terminal = if herdr_on {
        herdr_workspace(&dir, &label)
            .await
            .map_err(|e| format!("herdr: {e}"))
    } else {
        Ok(())
    };
    let editor = match zed {
        None if herdr_on => Ok(()),
        None => {
            let dir = dir.clone();
            match tokio::task::spawn_blocking(move || crate::services::defaults::terminal_in(&dir))
                .await
            {
                Ok(Ok(cmd)) => compositor::run(Action::Exec(cmd)).await,
                Ok(Err(e)) => Err(e),
                Err(e) => Err(format!("the command could not be made ({e})")),
            }
        }
        Some(bin) => {
            let named = |t: &str| t == label || t.starts_with(&format!("{label} \u{2014} "));
            let open = crate::services::hyprland::snapshot().await.and_then(|s| {
                s.windows
                    .into_iter()
                    .filter(|w| w.class.to_ascii_lowercase().contains("zed") && named(&w.title))
                    .min_by_key(|w| w.focus)
            });
            match open {
                Some(w) => compositor::run(Action::FocusWindow(w.address)).await,
                None => {
                    compositor::run(Action::Exec(format!(
                        "{bin} {}",
                        quote(&dir.to_string_lossy())
                    )))
                    .await
                }
            }
        }
    };
    match (editor, terminal) {
        (Ok(()), r) | (r, Ok(())) => r,
        (Err(e), Err(t)) => Err(format!("{e}; {t}")),
    }
}

/// The project's herdr workspace shown, made when it has none. Its workspace is the one whose
/// git checkout is the folder, else one with a pane in the folder, else the one labelled as the
/// folder (as `herdr::open` labels it): by path first, so two projects of one name in
/// different folders never share one.
async fn herdr_workspace(dir: &std::path::Path, label: &str) -> Result<(), String> {
    use serde_json::{Value, json};
    let path = dir.to_string_lossy().into_owned();
    let list = herdr::call("workspace.list", json!({})).await?;
    let workspaces = list.get("workspaces").and_then(Value::as_array);
    let id_of = |w: &Value| {
        w.get("workspace_id")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let by_checkout = workspaces.into_iter().flatten().find_map(|w| {
        let tree = w.get("worktree")?;
        ["checkout_path", "repo_root"]
            .iter()
            .any(|k| tree.get(*k).and_then(Value::as_str) == Some(path.as_str()))
            .then(|| id_of(w))
            .flatten()
    });
    let by_pane = match by_checkout {
        Some(_) => None,
        None => herdr::call("pane.list", json!({}))
            .await
            .ok()
            .and_then(|panes| {
                panes
                    .get("panes")?
                    .as_array()?
                    .iter()
                    .find(|p| {
                        ["foreground_cwd", "cwd"]
                            .iter()
                            .any(|k| p.get(*k).and_then(Value::as_str) == Some(path.as_str()))
                    })?
                    .get("workspace_id")?
                    .as_str()
                    .map(str::to_string)
            }),
    };
    let id = match by_checkout
        .or(by_pane)
        .or_else(|| herdr::workspace_labelled(&list, label))
    {
        Some(id) => id,
        None => herdr::call(
            "workspace.create",
            json!({ "cwd": path, "label": label, "focus": true }),
        )
        .await?
        .pointer("/workspace/workspace_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "herdr made no workspace".to_string())?,
    };
    agents::focus_herdr_workspace(id).await
}

/// A row's title and the line beside it.
pub(super) fn words(r: &Row<'_>) -> (String, String) {
    (r.title(), r.sub())
}

/// Zed's own icon (its app's) at `px`, as its window shows it.
pub(super) fn zed_picture(st: &State, px: f32) -> Option<ui::Picture> {
    st.apps
        .iter()
        .find(|a| {
            let bin = a.exec.split_whitespace().next().unwrap_or("");
            matches!(bin.rsplit('/').next(), Some("zeditor" | "zed"))
        })
        .and_then(|a| icons::lookup(&a.icon))
        .and_then(|p| ui::sharp_file(&p, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_sources() -> State {
        State {
            dev: std::sync::Arc::new(dev::Sources {
                ssh: vec![
                    dev::SshHost {
                        name: "build-box".into(),
                        detail: "ci@build.test".into(),
                    },
                    dev::SshHost {
                        name: "lab".into(),
                        detail: String::new(),
                    },
                ],
                zed: vec![dev::ZedProject {
                    paths: vec!["/home/u/Projects/orbit".into()],
                }],
                zed_bin: Some("zeditor".into()),
            }),
            herdr: vec![herdr::Workspace {
                id: "w1".into(),
                label: "orbit".into(),
                number: 1,
                focused: true,
                tabs: 2,
                status: "working".into(),
            }],
            projects: vec![agents::Project {
                name: "orbit".into(),
                dir: "/home/u/Projects/orbit".into(),
                recent: Vec::new(),
            }],
            ..State::default()
        }
    }

    fn titles(st: &State) -> Vec<String> {
        entries(st, &Live::default())
            .iter()
            .map(|e| match e {
                Entry::Dev(r) => r.title(),
                _ => "other".into(),
            })
            .collect()
    }

    #[test]
    fn at_lists_every_kind_and_a_word_picks_one() {
        let mut st = with_sources();
        st.query = "@".into();
        assert_eq!(titles(&st), ["orbit", "orbit", "orbit", "build-box", "lab"]);
        st.query = "@ssh".into();
        assert_eq!(titles(&st), ["build-box", "lab"]);
        st.query = "@ssh la".into();
        assert_eq!(titles(&st), ["lab"]);
        st.query = "@build".into();
        assert_eq!(titles(&st), ["build-box"]);
    }

    #[test]
    fn a_project_has_its_actions() {
        let mut st = with_sources();
        st.query = "@git".into();
        let _ = update(&mut st, Message::Actions(Some(0)), &Live::default());
        assert_eq!(
            titles(&st),
            [
                "Open project",
                "Open in Zed",
                "Open terminal here",
                "New Claude session"
            ]
        );
        let _ = update(&mut st, Message::Query("term".into()), &Live::default());
        assert_eq!(titles(&st), ["Open terminal here"]);
        assert!(back(&mut st));
        assert_eq!(st.query, "@git");
    }
}
