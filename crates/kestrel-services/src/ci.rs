//! The repositories' checks on GitHub (docs/research/WORLD-UX-2026-12-15.md §1 #14): for each
//! project under `[agents] projects_dir` whose remote is on GitHub and that has workflows
//! (`.github/workflows`), its last GitHub Actions run, its pull requests' checks among them
//! (a `pull_request` run is the check a PR shows), passed, failed or running.
//!
//! **Asked only when something was pushed.** Nothing is polled while nothing happens: each
//! repository's remote-tracking refs (`.git/refs/remotes/<remote>/`, where a push or a fetch
//! moves the branch's ref) and HEAD's reflog (`.git/logs/HEAD`) are watched with inotify, and
//! GitHub is asked once at the start, then after a change there whose commit it has not shown
//! yet: a few seconds after, then every 30 s until that commit's runs appear (`TRIES` looks), and
//! every 30 s while a run is under way, until it ends. GitHub's own rules keep it cheap: every
//! ask carries the last answer's ETag (`If-None-Match`), and "making a conditional request does
//! not count against your primary rate limit if a 304 response is returned" (GitHub REST docs,
//! "Best practices for using the REST API"); a rate limit is waited out until its reset
//! (`x-ratelimit-reset`, or `retry-after`, else a minute, as the docs ask), and a network that
//! is not there is tried again after 30 s, doubling up to 10 min, only while a check is owed.
//!
//! **Signed in as gh is.** The token is gh's own: `GH_TOKEN` or `GITHUB_TOKEN` as gh reads them,
//! else `oauth_token` in gh's `hosts.yml`, else the keyring, where gh keeps it by default
//! (go-keyring's Secret Service item, `service=gh:github.com`, `username=` empty for the active
//! account, or its login). It is never written to the log or anywhere else. Whose run it is
//! comes from `hosts.yml`'s `user`: a failure on the user's own run (the user pushed it, or started it) is
//! the island's (`app::attention`); a collaborator's shows only in the Desk.
//!
//! Every failure says why (`Problem`): not signed in, sign-in refused, rate limited, offline.

use futures::{SinkExt, Stream, StreamExt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

/// How a run ended, or that it has not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    Passed,
    Failed,
    /// Cancelled, or stopped short of a verdict (stale, waiting for an approval).
    Cancelled,
}

/// One commit's runs, read as one: failed if any failed, else running if any runs, else passed
/// if any passed.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// The run shown for it (the failed one, else the one under way, else the newest), and its
    /// page on GitHub.
    pub id: u64,
    pub url: String,
    /// That run's workflow ("CI").
    pub workflow: String,
    pub branch: String,
    pub outcome: Outcome,
    /// When it began (running), else when it ended.
    pub since: SystemTime,
    /// The user pushed it or started it (`hosts.yml`'s `user`).
    pub mine: bool,
}

/// A repository and its runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    /// Its folder's name.
    pub name: String,
    /// "owner/name" on GitHub.
    pub slug: String,
    /// The newest commit's runs.
    pub last: Run,
    /// The user's own branch's runs while their newest failed (a newer run on that branch that passed
    /// takes it away).
    pub failed: Option<Run>,
}

/// Why the runs can't be read now.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// gh has no sign-in (`gh auth login` makes one).
    SignedOut,
    /// GitHub refused gh's sign-in (it expired or was revoked).
    Refused,
    /// GitHub's rate limit is reached: asked again at this time.
    Limited(SystemTime),
    /// GitHub can't be reached.
    Offline,
    /// GitHub answered something else ("GitHub answered 502").
    Failed(String),
}

/// The repositories' runs (the newest activity first) and, while asking fails, why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub repos: Vec<Repo>,
    pub problem: Option<Problem>,
}

/// While a run is under way, or a pushed commit's runs have not appeared, asked again this
/// often.
const FOLLOW: Duration = Duration::from_secs(30);
/// The first look after a push: GitHub makes its runs within a few seconds.
const PUSHED: Duration = Duration::from_secs(5);
/// Looks for a pushed commit's runs before it is taken to have none (a branch no workflow runs
/// on): the first, then three 30 s apart.
const TRIES: u8 = 4;
/// Commits kept as having no runs.
const RUNLESS: usize = 8;
/// GitHub's longest job: a run "under way" longer than this is stuck, not followed.
const LONGEST: Duration = Duration::from_secs(6 * 3600);
/// The most waited between tries while GitHub can't be reached.
const OFFLINE_MOST: Duration = Duration::from_secs(600);
/// Runs read per ask: the newest, enough for a few commits' workflows.
const PAGE: usize = 20;
/// A burst of ref changes (a fetch moves many) is read once it is this quiet.
const QUIET: Duration = Duration::from_millis(300);
/// A new folder in the projects folder (a clone) is looked at once this quiet.
const CLONED: Duration = Duration::from_secs(10);

// --- gh's sign-in -----------------------------------------------------------------------------

/// gh's token and the user's login. Its Debug never shows the token.
struct Login {
    token: String,
    user: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").field("user", &self.user).finish()
    }
}

/// gh's configuration folder: `GH_CONFIG_DIR`, else `$XDG_CONFIG_HOME/gh`, else `~/.config/gh`
/// (gh's own order).
fn gh_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GH_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    crate::xdg::config_home().join("gh")
}

/// `github.com`'s user and token in gh's `hosts.yml`: the host's own `user:` and
/// `oauth_token:` (the active account), else the token under `users: <user>:`. Read by its
/// indents: gh writes this one shape.
fn hosts(text: &str) -> (Option<String>, Option<String>) {
    let value = |l: &str, key: &str| -> Option<String> {
        let v = l.trim().strip_prefix(key)?.strip_prefix(':')?.trim();
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        (!v.is_empty()).then(|| v.to_string())
    };
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut in_host = false;
    let mut host_indent: Option<usize> = None;
    let (mut user, mut token, mut users_token) = (None, None, None);
    for l in text.lines() {
        if l.trim().is_empty() || l.trim_start().starts_with('#') {
            continue;
        }
        if indent(l) == 0 {
            in_host = l
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim_end_matches(':')
                == "github.com";
            host_indent = None;
            continue;
        }
        if !in_host {
            continue;
        }
        let at = *host_indent.get_or_insert(indent(l));
        if indent(l) == at {
            user = user.or(value(l, "user"));
            token = token.or(value(l, "oauth_token"));
        } else if indent(l) > at {
            users_token = users_token.or(value(l, "oauth_token"));
        }
    }
    (user, token.or(users_token))
}

/// gh's sign-in, as gh finds it (the module's notes).
async fn sign_in() -> Result<Login, Problem> {
    let text = tokio::fs::read_to_string(gh_dir().join("hosts.yml"))
        .await
        .unwrap_or_default();
    let (user, kept) = hosts(&text);
    let user = user.unwrap_or_default();
    let env = ["GH_TOKEN", "GITHUB_TOKEN"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|t| !t.trim().is_empty()));
    if let Some(token) = env.or(kept) {
        return Ok(Login { token, user });
    }
    if user.is_empty() {
        return Err(Problem::SignedOut);
    }
    // The active account's item first (go-keyring's, as gh reads it), then the one by login.
    for name in [String::new(), user.clone()] {
        let name = name.as_str();
        let found = crate::vault::secret(&[("service", "gh:github.com"), ("username", name)])
            .await
            .map_err(|why| {
                log::warn!("ci: gh's sign-in can't be read from the keyring: {why}");
                Problem::Failed(format!("gh\u{2019}s sign-in can\u{2019}t be read: {why}"))
            })?;
        if let Some(bytes) = found {
            let text = String::from_utf8_lossy(&bytes).trim().to_string();
            // go-keyring marks a value it had to encode.
            let token = match text.strip_prefix("go-keyring-base64:") {
                Some(b) => {
                    use base64::Engine;
                    let raw = base64::engine::general_purpose::STANDARD
                        .decode(b)
                        .map_err(|_| {
                            Problem::Failed("gh\u{2019}s sign-in can\u{2019}t be read".into())
                        })?;
                    String::from_utf8_lossy(&raw).trim().to_string()
                }
                None => text,
            };
            if !token.is_empty() {
                return Ok(Login { token, user });
            }
        }
    }
    Err(Problem::SignedOut)
}

// --- Asking GitHub ----------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct Page {
    #[serde(default)]
    workflow_runs: Vec<Wire>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Wire {
    id: u64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    head_branch: Option<String>,
    head_sha: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    conclusion: Option<String>,
    html_url: String,
    updated_at: String,
    #[serde(default)]
    run_started_at: Option<String>,
    #[serde(default)]
    actor: Option<Who>,
    #[serde(default)]
    triggering_actor: Option<Who>,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct Who {
    login: String,
}

/// What an ask brought.
enum Answer {
    /// Nothing new (304).
    Same,
    /// The newest runs, and the ETag to send next time.
    Runs(Vec<Wire>, Option<String>),
    /// The repository can't be read with this sign-in (404, or a refusal that is no limit): left
    /// out until the stream starts again.
    Gone(u16),
}

/// A response header's text.
fn header<'a>(r: &'a reqwest::Response, name: &str) -> Option<&'a str> {
    r.headers().get(name).and_then(|v| v.to_str().ok())
}

/// The newest runs of `slug`, sent with the last answer's ETag.
async fn ask(login: &Login, slug: &str, etag: Option<&str>) -> Result<Answer, Problem> {
    let url = format!("https://api.github.com/repos/{slug}/actions/runs?per_page={PAGE}");
    let mut req = crate::web::client()
        .get(url)
        .header("Authorization", format!("Bearer {}", login.token))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(e) = etag {
        req = req.header("If-None-Match", e);
    }
    let r = req.send().await.map_err(|e| {
        if e.is_connect() || e.is_timeout() || e.is_request() {
            Problem::Offline
        } else {
            Problem::Failed("GitHub can\u{2019}t be read".into())
        }
    })?;
    let code = r.status().as_u16();
    match code {
        304 => return Ok(Answer::Same),
        200 => {}
        401 => return Err(Problem::Refused),
        403 | 429 => {
            let now = SystemTime::now();
            let reset = header(&r, "x-ratelimit-reset")
                .and_then(|v| v.parse::<u64>().ok())
                .map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s));
            let after = header(&r, "retry-after")
                .and_then(|v| v.parse::<u64>().ok())
                .map(|s| now + Duration::from_secs(s));
            let spent = header(&r, "x-ratelimit-remaining") == Some("0");
            return match (after, spent, reset) {
                (Some(t), _, _) => Err(Problem::Limited(t)),
                (None, true, Some(t)) => Err(Problem::Limited(t.max(now))),
                // A secondary limit without a time: a minute, as GitHub asks.
                _ if code == 429 => Err(Problem::Limited(now + Duration::from_secs(60))),
                _ => Ok(Answer::Gone(code)),
            };
        }
        404 | 410 => return Ok(Answer::Gone(code)),
        _ => return Err(Problem::Failed(format!("GitHub answered {code}"))),
    }
    let etag = header(&r, "etag").map(str::to_string);
    let page: Page = r
        .json()
        .await
        .map_err(|_| Problem::Failed("GitHub\u{2019}s answer can\u{2019}t be read".into()))?;
    Ok(Answer::Runs(page.workflow_runs, etag))
}

// --- Reading the runs -------------------------------------------------------------------------

fn time(s: &str) -> Option<SystemTime> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(SystemTime::from)
}

fn outcome(w: &Wire) -> Outcome {
    if w.status.as_deref() != Some("completed") {
        return Outcome::Running;
    }
    match w.conclusion.as_deref() {
        Some("failure" | "timed_out" | "startup_failure") => Outcome::Failed,
        Some("success" | "neutral" | "skipped") => Outcome::Passed,
        _ => Outcome::Cancelled,
    }
}

/// One commit's runs (`page`'s, newest first) as one `Run` (its rule on `Run`).
fn commit(runs: &[&Wire], user: &str) -> Option<Run> {
    let outcomes: Vec<Outcome> = runs.iter().map(|w| outcome(w)).collect();
    let has = |o: Outcome| outcomes.contains(&o);
    let verdict = if has(Outcome::Failed) {
        Outcome::Failed
    } else if has(Outcome::Running) {
        Outcome::Running
    } else if has(Outcome::Passed) {
        Outcome::Passed
    } else {
        Outcome::Cancelled
    };
    let shown = runs
        .iter()
        .zip(&outcomes)
        .find(|(_, o)| **o == verdict)
        .map(|(w, _)| *w)?;
    let since = if verdict == Outcome::Running {
        runs.iter()
            .zip(&outcomes)
            .filter(|(_, o)| **o == Outcome::Running)
            .filter_map(|(w, _)| w.run_started_at.as_deref().and_then(time))
            .min()
    } else {
        runs.iter().filter_map(|w| time(&w.updated_at)).max()
    }
    .unwrap_or(SystemTime::UNIX_EPOCH);
    let his = |w: &Wire| {
        !user.is_empty()
            && [&w.actor, &w.triggering_actor]
                .into_iter()
                .flatten()
                .any(|a| a.login.eq_ignore_ascii_case(user))
    };
    Some(Run {
        id: shown.id,
        url: shown.html_url.clone(),
        workflow: shown.name.clone().unwrap_or_default(),
        branch: shown.head_branch.clone().unwrap_or_default(),
        outcome: verdict,
        since,
        mine: runs.iter().any(|w| his(w)),
    })
}

/// The page's commits, newest first, each with its runs.
fn commits(page: &[Wire], user: &str) -> Vec<Run> {
    let mut order: Vec<&str> = Vec::new();
    let mut by: HashMap<&str, Vec<&Wire>> = HashMap::new();
    for w in page {
        if !by.contains_key(w.head_sha.as_str()) {
            order.push(&w.head_sha);
        }
        by.entry(&w.head_sha).or_default().push(w);
    }
    order
        .into_iter()
        .filter_map(|sha| commit(by.get(sha)?, user))
        .collect()
}

/// The newest commit's runs; the user's own branch's while its newest failed; whether a run worth
/// following is under way (one on any branch's newest commit, begun within `LONGEST`).
fn read(page: &[Wire], user: &str, now: SystemTime) -> (Option<Run>, Option<Run>, bool) {
    let all = commits(page, user);
    let mut seen: Vec<&str> = Vec::new();
    let mut failed = None;
    let mut running = false;
    for r in &all {
        if seen.contains(&r.branch.as_str()) {
            continue;
        }
        seen.push(&r.branch);
        if r.outcome == Outcome::Running
            && now.duration_since(r.since).unwrap_or_default() < LONGEST
        {
            running = true;
        }
        if failed.is_none() && r.mine && r.outcome == Outcome::Failed {
            failed = Some(r.clone());
        }
    }
    (all.into_iter().next(), failed, running)
}

// --- The repositories -------------------------------------------------------------------------

/// A repository found under the projects folder, and what is watched of it.
struct Found {
    name: String,
    slug: String,
    dir: PathBuf,
    /// The tracking refs' folders (or the refs folder, before a first push made them).
    refs: Vec<PathBuf>,
    head_log: Option<PathBuf>,
}

/// `p` and every folder under it.
fn folders(p: &Path) -> Vec<PathBuf> {
    let mut out = vec![p.to_path_buf()];
    let mut i = 0;
    while i < out.len() {
        if let Ok(rd) = std::fs::read_dir(&out[i]) {
            out.extend(
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path()),
            );
        }
        i += 1;
    }
    out
}

/// What `dir`'s refs are watched by: its tracking refs' folders, else its refs folder.
fn ref_folders(dir: &Path) -> Vec<PathBuf> {
    match crate::git::tracking_dir(dir).filter(|d| d.is_dir()) {
        Some(d) => folders(&d),
        None => crate::git::refs_dir(dir).into_iter().collect(),
    }
}

/// The git projects under `root` with a GitHub remote and workflows. Blocking.
fn discover(root: &Path) -> Vec<Found> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut v: Vec<Found> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|d| d.join(".git").exists() && d.join(".github").join("workflows").is_dir())
        .filter_map(|dir| {
            let slug = crate::git::github(&dir)?;
            Some(Found {
                name: dir.file_name()?.to_string_lossy().into_owned(),
                refs: ref_folders(&dir),
                head_log: crate::git::head_log(&dir).filter(|p| p.is_file()),
                slug,
                dir,
            })
        })
        .collect();
    v.sort_by_key(|f| f.name.to_lowercase());
    // One repository followed once: two folders cloned from it (a test copy beside the
    // project) have the same runs, and were two rows of one name, one of them not drawn (a
    // journal, 2026-12-17). The first by name is followed.
    let mut seen = std::collections::HashSet::new();
    v.retain(|f| seen.insert(f.slug.clone()));
    v
}

/// A repository being followed.
struct Followed {
    found: Found,
    etag: Option<String>,
    page: Vec<Wire>,
    /// A commit pushed whose runs have not appeared yet, and how many looks it has had.
    expect: Option<(String, u8)>,
    /// Commits looked for `TRIES` times with no runs (a branch no workflow runs on): not looked
    /// for again (a local commit on such a branch moves HEAD's reflog each time). The newest few.
    runless: Vec<String>,
    /// When GitHub is asked next (none: only after a push).
    due: Option<Instant>,
    /// Read: the newest commit's runs, and the user's branch's failure.
    last: Option<Run>,
    failed: Option<Run>,
    /// It can't be read with this sign-in (`Answer::Gone`).
    gone: bool,
}

impl Followed {
    fn new(found: Found, now: Instant) -> Self {
        Self {
            found,
            etag: None,
            page: Vec::new(),
            expect: None,
            runless: Vec::new(),
            due: Some(now),
            last: None,
            failed: None,
            gone: false,
        }
    }

    /// An answer taken in; when to ask again.
    fn took(&mut self, a: Answer, user: &str, now: Instant) {
        match a {
            Answer::Same => {}
            Answer::Runs(page, etag) => {
                self.page = page;
                self.etag = etag;
            }
            Answer::Gone(code) => {
                log::info!(
                    "ci: {} can\u{2019}t be read with gh\u{2019}s sign-in ({code}): left out",
                    self.found.slug
                );
                self.gone = true;
                self.due = None;
                self.expect = None;
                return;
            }
        }
        if let Some((sha, looks)) = self.expect.take() {
            let there = self.page.iter().any(|w| w.head_sha == sha);
            if !there && looks + 1 < TRIES {
                self.expect = Some((sha, looks + 1));
            } else if !there {
                self.runless.insert(0, sha);
                self.runless.truncate(RUNLESS);
            }
        }
        let (last, failed, running) = read(&self.page, user, SystemTime::now());
        self.last = last;
        self.failed = failed;
        self.due = (self.expect.is_some() || running).then_some(now + FOLLOW);
    }

    /// Its refs moved to commit `sha`: asked soon, unless GitHub already showed its runs or it
    /// is awaited already.
    fn pushed(&mut self, sha: String, now: Instant) {
        if self.gone
            || self.page.iter().any(|w| w.head_sha == sha)
            || self.expect.as_ref().is_some_and(|(s, _)| *s == sha)
            || self.runless.contains(&sha)
        {
            return;
        }
        self.expect = Some((sha, 0));
        let soon = now + PUSHED;
        self.due = Some(self.due.map_or(soon, |d| d.min(soon)));
    }
}

/// What a watch is on.
#[derive(Clone, Debug)]
enum Watch {
    /// A repository's refs folder (its index, the folder).
    Refs(usize, PathBuf),
    /// A repository's HEAD reflog.
    Head(usize),
    /// gh's configuration (a sign-in made or changed).
    Login,
    /// The projects folder (a repository cloned).
    Projects,
}

struct Watcher {
    watches: Option<inotify::Watches>,
    on: HashMap<inotify::WatchDescriptor, Watch>,
}

impl Watcher {
    fn add(&mut self, p: &Path, mask: inotify::WatchMask, w: Watch) {
        let Some(ws) = self.watches.as_mut() else {
            return;
        };
        match ws.add(p, mask) {
            Ok(wd) => {
                self.on.insert(wd, w);
            }
            Err(e) => log::warn!("ci: {} can\u{2019}t be watched: {e}", p.display()),
        }
    }

    fn refs(&mut self, i: usize, dirs: &[PathBuf]) {
        use inotify::WatchMask as M;
        for d in dirs {
            self.add(d, M::MOVED_TO | M::CREATE, Watch::Refs(i, d.clone()));
        }
    }
}

/// A change the watch saw, gathered over a burst.
#[derive(Default)]
struct Changes {
    /// Per repository: the ref files that moved (none: HEAD's reflog grew).
    repos: HashMap<usize, Vec<PathBuf>>,
    login: bool,
    projects: bool,
}

impl Changes {
    fn take(&mut self, w: &mut Watcher, e: inotify::Event<std::ffi::OsString>, all: &[Followed]) {
        use inotify::EventMask as E;
        let Some(on) = w.on.get(&e.wd).cloned() else {
            return;
        };
        match on {
            Watch::Refs(i, dir) => {
                let Some(name) = e.name else { return };
                let p = dir.join(&name);
                if e.mask.contains(E::ISDIR) {
                    // A new branch folder ("feat/"), or the tracking folder a first push made.
                    let more = match all.get(i) {
                        Some(f)
                            if crate::git::tracking_dir(&f.found.dir)
                                .is_some_and(|t| p.starts_with(&t)) =>
                        {
                            folders(&p)
                        }
                        Some(f) => ref_folders(&f.found.dir),
                        None => Vec::new(),
                    };
                    w.refs(i, &more);
                    self.repos.entry(i).or_default();
                } else if !name.to_string_lossy().ends_with(".lock") {
                    self.repos.entry(i).or_default().push(p);
                }
            }
            Watch::Head(i) => {
                self.repos.entry(i).or_default();
            }
            Watch::Login => self.login |= e.name.is_some_and(|n| n == "hosts.yml"),
            Watch::Projects => self.projects |= e.mask.contains(E::ISDIR),
        }
    }
}

/// The commits a repository's moved refs name: each moved tracking ref's, and the tip the
/// remote has of the branch checked out. Blocking.
fn moved(dir: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut v: Vec<String> = files
        .iter()
        .filter_map(|f| crate::git::tracked(dir, f))
        .collect();
    v.extend(crate::git::pushed_tip(dir));
    v.dedup();
    v
}

fn snapshot(all: &[Followed], problem: &Option<Problem>) -> Snapshot {
    let mut repos: Vec<Repo> = all
        .iter()
        .filter(|f| !f.gone)
        .filter_map(|f| {
            Some(Repo {
                name: f.found.name.clone(),
                slug: f.found.slug.clone(),
                last: f.last.clone()?,
                failed: f.failed.clone(),
            })
        })
        .collect();
    repos.sort_by_key(|r| std::cmp::Reverse(r.last.since));
    Snapshot {
        repos,
        problem: problem.clone(),
    }
}

/// `t` as a moment on the monotonic clock (now, if it has passed).
fn instant_at(t: SystemTime) -> Instant {
    Instant::now() + t.duration_since(SystemTime::now()).unwrap_or_default()
}

/// The runs of the repositories under `root`, sent after every change (the module's notes).
/// It ends when a folder is made in `root` (a clone), to be made again with it (`forever`).
pub fn stream(root: PathBuf) -> impl Stream<Item = Snapshot> {
    crate::stream::channel(1, async move |mut out| {
        use inotify::WatchMask as M;
        let scan = root.clone();
        let found = tokio::task::spawn_blocking(move || discover(&scan))
            .await
            .unwrap_or_default();
        let start = Instant::now();
        let mut all: Vec<Followed> = found.into_iter().map(|f| Followed::new(f, start)).collect();
        let ino = inotify::Inotify::init()
            .map_err(|e| log::warn!("ci: no inotify, nothing is watched: {e}"))
            .ok();
        let mut w = Watcher {
            watches: ino.as_ref().map(|i| i.watches()),
            on: HashMap::new(),
        };
        w.add(&root, M::CREATE | M::MOVED_TO | M::ONLYDIR, Watch::Projects);
        let gh = gh_dir();
        if gh.is_dir() {
            w.add(&gh, M::CLOSE_WRITE | M::MOVED_TO, Watch::Login);
        }
        for (i, p) in all.iter().enumerate() {
            let refs = p.found.refs.clone();
            w.refs(i, &refs);
            if let Some(log) = p.found.head_log.clone() {
                w.add(&log, M::MODIFY, Watch::Head(i));
            }
        }
        let mut events = ino.and_then(|i| i.into_event_stream([0u8; 4096]).ok());
        let mut login: Option<Login> = None;
        let mut problem: Option<Problem> = None;
        let mut hold: Option<Instant> = None;
        let mut wait = FOLLOW;
        let mut sent: Option<Snapshot> = None;
        loop {
            // Every repository due is asked, unless a limit or the network holds them all.
            let now = Instant::now();
            if hold.is_none_or(|h| h <= now) {
                hold = None;
                for i in 0..all.len() {
                    if !all[i].due.is_some_and(|d| d <= now) {
                        continue;
                    }
                    if login.is_none() {
                        match sign_in().await {
                            Ok(l) => login = Some(l),
                            // Asked again once gh's sign-in changes, or after a push.
                            Err(Problem::SignedOut) => {
                                problem = Some(Problem::SignedOut);
                                all.iter_mut().for_each(|f| f.due = None);
                                break;
                            }
                            // The keyring could not be read (locked): tried again later.
                            Err(p) => {
                                hold = Some(Instant::now() + wait);
                                wait = (wait * 2).min(OFFLINE_MOST);
                                problem = Some(p);
                                break;
                            }
                        }
                    }
                    let Some(l) = login.as_ref() else { break };
                    let etag = all[i].etag.clone();
                    match ask(l, &all[i].found.slug, etag.as_deref()).await {
                        Ok(a) => {
                            problem = None;
                            wait = FOLLOW;
                            all[i].took(a, &l.user, Instant::now());
                        }
                        Err(Problem::Refused) => {
                            login = None;
                            problem = Some(Problem::Refused);
                            all.iter_mut().for_each(|f| f.due = None);
                            break;
                        }
                        Err(Problem::Limited(t)) => {
                            hold = Some(instant_at(t) + Duration::from_secs(1));
                            problem = Some(Problem::Limited(t));
                            break;
                        }
                        Err(p) => {
                            // Offline, or GitHub not answering: tried again later, longer
                            // each time, only while something is owed.
                            hold = Some(Instant::now() + wait);
                            wait = (wait * 2).min(OFFLINE_MOST);
                            problem = Some(p);
                            break;
                        }
                    }
                }
            }
            let snap = snapshot(&all, &problem);
            if sent.as_ref() != Some(&snap) {
                if out.send(snap.clone()).await.is_err() {
                    return;
                }
                sent = Some(snap);
            }
            // Asleep until the next ask is due, or something is pushed.
            let next = hold.or_else(|| all.iter().filter_map(|f| f.due).min());
            let sleep = async {
                match next {
                    Some(t) => tokio::time::sleep_until(t).await,
                    None => std::future::pending().await,
                }
            };
            let event = async {
                match events.as_mut() {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            };
            let first = tokio::select! {
                () = sleep => None,
                e = event => match e {
                    Some(Ok(e)) => Some(e),
                    // The watch ended: started again (`forever`).
                    _ => return,
                },
            };
            let Some(first) = first else { continue };
            let mut changes = Changes::default();
            changes.take(&mut w, first, &all);
            if let Some(s) = events.as_mut() {
                let burst = Instant::now();
                while let Some(Some(Ok(e))) = crate::stream::in_burst(s, burst, QUIET).await {
                    changes.take(&mut w, e, &all);
                }
            }
            if changes.projects {
                // A clone: looked at once it is written, with every repository found again.
                tokio::time::sleep(CLONED).await;
                return;
            }
            let now = Instant::now();
            if changes.login {
                login = None;
                if matches!(problem, Some(Problem::SignedOut | Problem::Refused)) {
                    problem = None;
                }
                all.iter_mut()
                    .filter(|f| !f.gone)
                    .for_each(|f| f.due = Some(now));
            }
            let work: Vec<(usize, PathBuf, Vec<PathBuf>)> = changes
                .repos
                .into_iter()
                .filter_map(|(i, files)| Some((i, all.get(i)?.found.dir.clone(), files)))
                .collect();
            let shas = tokio::task::spawn_blocking(move || {
                work.into_iter()
                    .map(|(i, dir, files)| (i, moved(&dir, &files)))
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default();
            for (i, v) in shas {
                for sha in v {
                    all[i].pushed(sha, now);
                }
            }
        }
    })
}
