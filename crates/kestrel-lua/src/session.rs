//! The script thread's session: one Lua state per script (init.lua, each plugin), each with its
//! own memory cap and its own `kestrel` table, and what they made (widgets, handlers, timers,
//! watched commands), run when due or asked.

use super::*;

/// The script thread: load, then run what is due (widgets, timers, watched commands, the kept
/// state's write) and what is asked (clicks, events, lines). With nothing due it sleeps until
/// asked: no idle wakeups. It ends (state written, children stopped) when asked to stop or
/// when the shell's side is gone; a panic ends only it, and `services::stream::forever`
/// ("lua", `subs::lua`) starts it again.
pub(super) fn run(rx: &mpsc::Receiver<Command>, emit: &(impl Fn(Event) + Clone + 'static)) {
    let mut session = Session::load(emit);
    loop {
        let wait = session
            .next_due()
            .map(|t| t.saturating_duration_since(Instant::now()));
        let got = match wait {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(Command::Reload) => {
                // The old session's state is on disk before the new one reads it.
                session.end(emit);
                drop(session);
                session = Session::load(emit);
            }
            Ok(Command::Click(name)) => session.click(&name, emit),
            Ok(Command::Event(name, fields)) => session.dispatch(name, &fields, emit),
            Ok(Command::Lines(run)) => session.lines(run, emit),
            Ok(Command::Ended(run, how)) => session.ended(run, &how, emit),
            Ok(Command::Stop(done)) => {
                session.end(emit);
                drop(session);
                let _ = done.send(());
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                session.end(emit);
                return;
            }
        }
        session.tick(emit);
        session.publish();
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// The thread's processor time so far.
fn thread_cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid clock id and a timespec to write into.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// A number of seconds a script gave, as a duration between `least` and a day: never a panic
/// (`Duration::from_secs_f64` panics on a negative, huge or NaN number).
pub(super) fn seconds(x: f64, least: Duration) -> mlua::Result<Duration> {
    if !x.is_finite() {
        return Err(mlua::Error::runtime(format!(
            "{x} is not a number of seconds"
        )));
    }
    Ok(Duration::from_secs_f64(
        x.clamp(least.as_secs_f64(), LONGEST.as_secs_f64()),
    ))
}

/// One call's budget: when it started (by the clock and by the thread's processor time) and
/// how much processor time it may use.
#[derive(Clone, Copy)]
struct Budget {
    wall: Instant,
    cpu: Duration,
    limit: Duration,
}

impl Budget {
    fn start(limit: Duration) -> Self {
        Self {
            wall: Instant::now(),
            cpu: thread_cpu(),
            limit,
        }
    }

    /// Whether it is spent. The processor time is read only once the clock says the budget
    /// could be spent (a thread uses no more processor time than time passes), so most hooks
    /// cost one clock read (Noctalia #5618).
    fn spent(&self) -> bool {
        self.wall.elapsed() >= self.limit && thread_cpu().saturating_sub(self.cpu) >= self.limit
    }

    fn over(&self) -> mlua::Error {
        mlua::Error::runtime(format!(
            "used more than {} ms {OVER}",
            self.limit.as_millis()
        ))
    }
}

/// Whether `e` is a call over its budget (time or memory), not a mistake in the script.
fn over_budget(e: &mlua::Error) -> bool {
    let s = e.to_string();
    s.contains(OVER) || s.contains("not enough memory")
}

/// A script's calls over budget (time or memory): in a row, and in the last minute. Only
/// these turn a script off; a mistake in it is said and it goes on (it may work next time).
#[derive(Default)]
struct Strikes {
    in_a_row: u32,
    over: VecDeque<Instant>,
}

impl Strikes {
    /// A call's result counted; why the script is to be turned off, when it is.
    fn record(&mut self, r: Result<(), &mlua::Error>) -> Option<&'static str> {
        let now = Instant::now();
        while self
            .over
            .front()
            .is_some_and(|t| now.duration_since(*t) > MINUTE)
        {
            self.over.pop_front();
        }
        match r {
            Ok(()) => {
                self.in_a_row = 0;
                None
            }
            Err(e) if over_budget(e) => {
                self.in_a_row += 1;
                self.over.push_back(now);
                if self.in_a_row >= IN_A_ROW {
                    Some("it went over its budget 3 times in a row")
                } else if self.over.len() >= PER_MINUTE {
                    Some("it went over its budget 5 times in a minute")
                } else {
                    None
                }
            }
            Err(_) => None,
        }
    }
}

/// Says `what` once: again only when it is a different error, or after the thing worked
/// (`said` cleared).
fn say_once(said: &mut Option<String>, what: String, emit: &impl Fn(Event)) {
    if said.as_deref() != Some(what.as_str()) {
        emit(Event::Error(what.clone()));
        *said = Some(what);
    }
}

/// init.lua or a plugin: one script, in its own Lua state, with its own `kestrel` table,
/// budget count and kept state.
pub(super) struct Owner {
    /// "init.lua", or the plugin's folder name.
    pub(super) id: String,
    plugin: bool,
    /// Its own state (its globals, its memory cap).
    pub(super) lua: Lua,
    /// Its `kestrel` table (its `state` is read from it).
    pub(super) api: Option<Table>,
    /// Why it is turned off.
    pub(super) off: Option<String>,
    strikes: Strikes,
    /// Its last failure, and when.
    last_error: Option<(String, SystemTime)>,
    /// `kestrel.state` as last written (TOML; empty: nothing kept), and whether that is still
    /// to be written.
    saved: String,
    dirty: bool,
    /// Its state file could not be read: it is never written over this session.
    keep_file: bool,
    /// Why its state can't be kept, said once until it can.
    state_said: Option<String>,
}

impl Owner {
    /// As messages name it: "init.lua", "plugin disk".
    fn label(&self) -> String {
        if self.plugin {
            format!("plugin {}", self.id)
        } else {
            self.id.clone()
        }
    }

    /// Where its `kestrel.state` is kept.
    fn state_file(&self) -> PathBuf {
        let dir = crate::config::state_dir().join("lua");
        if self.plugin {
            dir.join("plugins").join(format!("{}.toml", self.id))
        } else {
            dir.join("init.toml")
        }
    }
}

pub(super) struct Widget {
    owner: usize,
    pub(super) name: String,
    pub(super) interval: Duration,
    update: Option<Function>,
    click: Option<Value>,
    /// When `update` runs next (None: it has none, so it never wakes the thread).
    due: Option<Instant>,
    /// The error last said for it (quiet until it differs or it works again).
    said: Option<String>,
}

struct Handler {
    id: u64,
    owner: usize,
    event: String,
    f: Function,
    said: Option<String>,
}

struct Timer {
    id: u64,
    owner: usize,
    due: Instant,
    /// `kestrel.every`'s interval (None: `kestrel.after`, once).
    every: Option<Duration>,
    f: Function,
    said: Option<String>,
}

struct Watch {
    id: u64,
    owner: usize,
    cmd: String,
    f: Function,
    run: Option<Running>,
    /// When it is (re)started (None: running, or stopped).
    start_at: Option<Instant>,
    /// The wait before its next start after an end.
    delay: Duration,
    restarts: u32,
    /// How it last ended, and when.
    ended: Option<(String, SystemTime)>,
    /// Its end was said; quiet until it prints again.
    ending_said: bool,
    said: Option<String>,
}

/// One run of a watched command.
struct Running {
    id: u64,
    started: Instant,
    proc: Proc,
    lines: Arc<Mutex<VecDeque<String>>>,
}

/// A started command, in a process group of its own; its reader thread reaps it.
struct Proc {
    pid: i32,
    /// Taken (and reaped) by the reader once it has ended: until then its pid, and so its
    /// group's id, are its own, so a signal to the group can't reach anything else.
    child: Arc<Mutex<Option<std::process::Child>>>,
}

impl Proc {
    /// SIGTERM to its group, then SIGKILL 2 s later if it is still there: never waited on.
    fn stop(&self) {
        let held = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_none() {
            return;
        }
        // SAFETY: a plain signal to its own process group, not yet reaped (held above).
        unsafe { libc::kill(-self.pid, libc::SIGTERM) };
        drop(held);
        let (pid, child) = (self.pid, self.child.clone());
        let _ = std::thread::Builder::new()
            .name("kestrel-lua-kill".into())
            .spawn(move || {
                std::thread::sleep(STOP_GRACE);
                if child
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
                {
                    // SAFETY: as above: not reaped while the lock holds it.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
            });
    }
}

/// What the scripts made: shared by their `kestrel` functions and the thread's loop. Never
/// borrowed while a script runs (a callback may define more).
#[derive(Default)]
pub(super) struct Reg {
    pub(super) widgets: Vec<Widget>,
    handlers: Vec<Handler>,
    timers: Vec<Timer>,
    watches: Vec<Watch>,
    /// Each script's name for messages, by its index (a widget's name taken by another).
    labels: Vec<String>,
}

/// What `kestrel.after`, `kestrel.every` and `kestrel.watch` return: `stop()` ends it.
struct Handle {
    id: u64,
    reg: Weak<RefCell<Reg>>,
}

impl UserData for Handle {
    fn add_methods<M: mlua::UserDataMethods<Self>>(m: &mut M) {
        m.add_method("stop", |_, this, ()| {
            if let Some(reg) = this.reg.upgrade() {
                let mut r = reg.borrow_mut();
                r.timers.retain(|t| t.id != this.id);
                if let Some(i) = r.watches.iter().position(|w| w.id == this.id) {
                    let w = r.watches.remove(i);
                    if let Some(run) = w.run {
                        run.proc.stop();
                    }
                }
            }
            Ok(())
        });
    }
}

/// One row of `kestrel health` for the Lua layer.
#[derive(Clone, PartialEq)]
pub(super) struct Row {
    pub(super) name: String,
    pub(super) state: &'static str,
    pub(super) restarts: u32,
    pub(super) error: Option<(String, SystemTime)>,
}

pub(super) struct Session {
    budget: Rc<Cell<Budget>>,
    pub(super) reg: Rc<RefCell<Reg>>,
    pub(super) owners: Vec<Owner>,
    /// When the kept states are written next.
    save_due: Option<Instant>,
}

impl Drop for Session {
    fn drop(&mut self) {
        for w in &self.reg.borrow().watches {
            if let Some(run) = &w.run {
                run.proc.stop();
            }
        }
    }
}

impl Session {
    pub(super) fn load(emit: &(impl Fn(Event) + Clone + 'static)) -> Self {
        // The new scripts' `kestrel.on` handlers say what they listen to.
        crate::api::event::hub().lua_reset();
        let file = path();
        let (plugins, mut notices) = plugins();
        for p in &plugins {
            notices.extend(p.mistakes.iter().map(|m| format!("plugin {}: {m}", p.id)));
        }
        // Said once per distinct notice: a broken plugin.toml is not said again on every
        // reload, only when its mistake changes or comes back after it was fixed.
        let said_before = std::mem::replace(
            &mut *NOTICES.lock().unwrap_or_else(PoisonError::into_inner),
            notices.clone(),
        );
        for n in notices {
            if !said_before.contains(&n) {
                emit(Event::Error(n));
            }
        }
        let session = Self::start(emit, std::fs::read_to_string(&file).ok(), plugins);
        log::info!(
            "lua: loaded {} ({} widgets)",
            file.display(),
            session.reg.borrow().widgets.len()
        );
        session
    }

    /// Fresh states running `init` (init.lua's text, if there is one), then `plugins`.
    pub(super) fn start(
        emit: &(impl Fn(Event) + Clone + 'static),
        init: Option<String>,
        plugins: Vec<Plugin>,
    ) -> Self {
        OFF.lock().unwrap_or_else(PoisonError::into_inner).clear();
        let bar = Rc::new(RefCell::new(Bar::default()));
        let mut session = Self {
            budget: Rc::new(Cell::new(Budget::start(LOAD_BUDGET))),
            reg: Rc::default(),
            owners: Vec::new(),
            save_due: None,
        };
        // init.lua first (it may set the layout), then every plugin. A script that fails to
        // load is said by name, nothing of it stays, and the others still load.
        if let Some(source) = init {
            let o = session.owner("init.lua", false, emit, &bar);
            let lua = session.owners[o].lua.clone();
            let loaded = session.call(o, LOAD_BUDGET, emit, || {
                lua.load(source).set_name("@init.lua").exec()
            });
            if let Err(e) = loaded {
                emit(Event::Error(short(&e)));
                *bar.borrow_mut() = Bar::default();
                session.turn_off(o, short(&e), false, emit);
            }
        }
        for plugin in plugins {
            let o = session.owner(&plugin.id, true, emit, &bar);
            if let Err(e) = session.load_plugin(o, &plugin, emit) {
                let why = short(&e);
                emit(Event::Error(format!("plugin {}: {why}", plugin.id)));
                session.turn_off(o, why, false, emit);
            }
        }
        let widgets = session
            .reg
            .borrow()
            .widgets
            .iter()
            .map(|w| w.name.clone())
            .collect();
        emit(Event::Loaded {
            bar: bar.borrow().clone(),
            widgets,
        });
        // Settings › Plugins reads which scripts run again.
        emit(Event::Scripts);
        session.publish();
        session
    }

    /// A new script's place: its own Lua state (with its memory cap and the time hook), its
    /// `kestrel` table as the global `kestrel`, its kept state read into it.
    fn owner(
        &mut self,
        id: &str,
        plugin: bool,
        emit: &(impl Fn(Event) + Clone + 'static),
        bar: &Rc<RefCell<Bar>>,
    ) -> usize {
        let i = self.owners.len();
        let lua = Lua::new();
        if let Err(e) = lua.set_memory_limit(MEMORY) {
            log::warn!("lua: no memory limit for {id}: {e}");
        }
        let b = self.budget.clone();
        let hooked = lua.set_hook(
            HookTriggers::new().every_nth_instruction(10_000),
            move |_, _| {
                let b = b.get();
                if b.spent() {
                    Err(b.over())
                } else {
                    Ok(VmState::Continue)
                }
            },
        );
        if let Err(e) = hooked {
            log::warn!("lua: no time limit for {id}: {e}");
        }
        let mut o = Owner {
            id: id.to_string(),
            plugin,
            lua,
            api: None,
            off: None,
            strikes: Strikes::default(),
            last_error: None,
            saved: String::new(),
            dirty: false,
            keep_file: false,
            state_said: None,
        };
        let state = match read_state(&o.state_file()) {
            Ok(t) => t,
            Err(why) => {
                emit(Event::Error(format!(
                    "{}: kestrel.state: {why}; it starts empty and the file is left as it is",
                    o.label()
                )));
                o.keep_file = true;
                toml::Table::new()
            }
        };
        o.saved = state_text(&state);
        self.reg.borrow_mut().labels.push(o.label());
        let made = install_api(&o.lua, &self.reg, i, emit, bar.clone()).and_then(|k| {
            k.set("state", toml_to_lua(&o.lua, &toml::Value::Table(state))?)?;
            o.lua.globals().set("kestrel", k.clone())?;
            Ok(k)
        });
        match made {
            Ok(k) => o.api = Some(k),
            Err(e) => log::warn!("lua: {}: {e}", o.label()),
        }
        self.owners.push(o);
        i
    }

    /// Runs a plugin's script in its own state, with its settings as the global `config`
    /// and its folder as `plugin_dir`.
    fn load_plugin(
        &mut self,
        o: usize,
        p: &Plugin,
        emit: &(impl Fn(Event) + Clone + 'static),
    ) -> mlua::Result<()> {
        let lua = self.owners[o].lua.clone();
        let config = lua.create_table()?;
        for (k, v) in &p.settings {
            config.set(k.as_str(), toml_to_lua(&lua, v)?)?;
        }
        lua.globals().set("config", config)?;
        lua.globals()
            .set("plugin_dir", p.dir.to_string_lossy().into_owned())?;
        let source = std::fs::read_to_string(p.dir.join(&p.main))
            .map_err(|e| mlua::Error::runtime(format!("{}: {e}", p.main)))?;
        let name = format!("@{}/{}", p.id, p.main);
        self.call(o, LOAD_BUDGET, emit, || {
            lua.load(source).set_name(name).exec()
        })
    }

    pub(super) fn is_off(&self, owner: usize) -> bool {
        self.owners.get(owner).is_none_or(|o| o.off.is_some())
    }

    /// init.lua's globals (tests).
    #[cfg(test)]
    pub(super) fn globals(&self) -> Table {
        self.owners[0].lua.globals()
    }

    /// Runs `f` (a call into script `owner`) within `limit` of processor time, counts a call
    /// over budget against the script (turning it off, said, when it keeps going over) and
    /// notes what it did to its kept state.
    fn call<R>(
        &mut self,
        owner: usize,
        limit: Duration,
        emit: &impl Fn(Event),
        f: impl FnOnce() -> mlua::Result<R>,
    ) -> mlua::Result<R> {
        self.budget.set(Budget::start(limit));
        let r = f();
        if let Err(e) = &r {
            if e.to_string().contains("not enough memory") {
                let _ = self.owners[owner].lua.gc_collect();
            }
            self.owners[owner].last_error = Some((short(e), SystemTime::now()));
        }
        let why = self.owners[owner].strikes.record(r.as_ref().map(|_| ()));
        self.keep_state(owner, emit);
        if let Some(why) = why {
            let last = r.as_ref().err().map(short).unwrap_or_default();
            self.turn_off(owner, format!("{why} (last: {last})"), true, emit);
        }
        r
    }

    /// Script `owner` turned off: its widgets shown as unavailable, its handlers, timers and
    /// watched commands gone, why kept for Settings and health (Settings told), and (`say`)
    /// said in a notification.
    fn turn_off(&mut self, owner: usize, why: String, say: bool, emit: &impl Fn(Event)) {
        let label = self.owners[owner].label();
        if say {
            emit(Event::Error(format!(
                "{label} is turned off until it is saved again: {why}"
            )));
        }
        let mut r = self.reg.borrow_mut();
        for w in r.widgets.iter_mut().filter(|w| w.owner == owner) {
            w.update = None;
            w.click = None;
            w.due = None;
            emit(Event::Widget(
                w.name.clone(),
                Some(Chip {
                    text: String::new(),
                    icon: Some(UNAVAILABLE.into()),
                }),
            ));
        }
        r.handlers.retain(|h| h.owner != owner);
        r.timers.retain(|t| t.owner != owner);
        for w in r.watches.iter().filter(|w| w.owner == owner) {
            if let Some(run) = &w.run {
                run.proc.stop();
            }
        }
        r.watches.retain(|w| w.owner != owner);
        drop(r);
        let o = &mut self.owners[owner];
        OFF.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((o.id.clone(), why.clone()));
        o.off = Some(why);
        emit(Event::Scripts);
    }

    /// The soonest thing due: a widget's update, a timer, a watched command's start, the kept
    /// state's write. None: nothing until asked.
    fn next_due(&self) -> Option<Instant> {
        let r = self.reg.borrow();
        r.widgets
            .iter()
            .filter_map(|w| w.due)
            .chain(r.timers.iter().map(|t| t.due))
            .chain(r.watches.iter().filter_map(|w| w.start_at))
            .chain(self.save_due)
            .min()
    }

    /// Everything due now.
    fn tick(&mut self, emit: &impl Fn(Event)) {
        let now = Instant::now();
        let (widgets, timers, watches) = {
            let r = self.reg.borrow();
            (
                r.widgets
                    .iter()
                    .filter(|w| w.due.is_some_and(|d| d <= now))
                    .map(|w| w.name.clone())
                    .collect::<Vec<_>>(),
                r.timers
                    .iter()
                    .filter(|t| t.due <= now)
                    .map(|t| t.id)
                    .collect::<Vec<_>>(),
                r.watches
                    .iter()
                    .filter(|w| w.start_at.is_some_and(|d| d <= now))
                    .map(|w| w.id)
                    .collect::<Vec<_>>(),
            )
        };
        for name in widgets {
            if let Some(i) = self.widget(&name) {
                self.update(i, emit);
            }
        }
        for id in timers {
            self.fire(id, emit);
        }
        for id in watches {
            self.start_watch(id);
        }
        if self.save_due.is_some_and(|d| d <= now) {
            self.flush();
        }
    }

    /// Run every widget whose update is due.
    #[cfg(test)]
    pub(super) fn update_due(&mut self, emit: &impl Fn(Event)) {
        let now = Instant::now();
        let due: Vec<String> = self
            .reg
            .borrow()
            .widgets
            .iter()
            .filter(|w| w.due.is_some_and(|d| d <= now))
            .map(|w| w.name.clone())
            .collect();
        for name in due {
            if let Some(i) = self.widget(&name) {
                self.update(i, emit);
            }
        }
    }

    fn widget(&self, name: &str) -> Option<usize> {
        self.reg
            .borrow()
            .widgets
            .iter()
            .position(|w| w.name == name)
    }

    pub(super) fn update(&mut self, i: usize, emit: &impl Fn(Event)) {
        let (owner, name, f) = {
            let mut r = self.reg.borrow_mut();
            let Some(w) = r.widgets.get_mut(i) else {
                return;
            };
            w.due = w.update.is_some().then(|| Instant::now() + w.interval);
            (w.owner, w.name.clone(), w.update.clone())
        };
        let Some(f) = f else {
            return;
        };
        if self.is_off(owner) {
            return;
        }
        let r = self.call(owner, CALL_BUDGET, emit, || {
            f.call::<Value>(()).and_then(chip)
        });
        if self.is_off(owner) {
            return;
        }
        let mut reg = self.reg.borrow_mut();
        let Some(w) = reg.widgets.iter_mut().find(|w| w.name == name) else {
            return;
        };
        match r {
            Ok(c) => {
                w.said = None;
                emit(Event::Widget(name, c));
            }
            Err(e) => say_once(&mut w.said, format!("widget {name:?}: {}", short(&e)), emit),
        }
    }

    /// Run every handler for `name` with the event's table (made in each script's own
    /// state). A failing handler is said once per distinct error and keeps listening.
    pub(super) fn dispatch(&mut self, name: &str, fields: &crate::api::Row, emit: &impl Fn(Event)) {
        let todo: Vec<(u64, usize, Function)> = self
            .reg
            .borrow()
            .handlers
            .iter()
            .filter(|h| h.event == name)
            .map(|h| (h.id, h.owner, h.f.clone()))
            .collect();
        for (id, owner, f) in todo {
            if self.is_off(owner) {
                continue;
            }
            let Ok(t) = row_table(&self.owners[owner].lua, fields) else {
                continue;
            };
            let r = self.call(owner, CALL_BUDGET, emit, || f.call::<()>(t));
            if self.is_off(owner) {
                continue;
            }
            let mut reg = self.reg.borrow_mut();
            let Some(h) = reg.handlers.iter_mut().find(|h| h.id == id) else {
                continue;
            };
            match r {
                Ok(()) => h.said = None,
                Err(e) => say_once(
                    &mut h.said,
                    format!("kestrel.on({name:?}): {}", short(&e)),
                    emit,
                ),
            }
        }
    }

    pub(super) fn click(&mut self, name: &str, emit: &impl Fn(Event)) {
        let Some(i) = self.widget(name) else {
            return;
        };
        let (owner, click) = {
            let r = self.reg.borrow();
            (r.widgets[i].owner, r.widgets[i].click.clone())
        };
        if self.is_off(owner) {
            return;
        }
        let result = match click {
            Some(Value::String(cmd)) => {
                emit(Event::Exec(cmd.to_string_lossy()));
                Ok(())
            }
            Some(Value::Function(f)) => self.call(owner, CALL_BUDGET, emit, || f.call::<()>(())),
            _ => Ok(()),
        };
        if let Err(e) = result
            && !self.is_off(owner)
        {
            emit(Event::Error(format!(
                "widget {name:?} click: {}",
                short(&e)
            )));
        }
        // A click usually changes what the widget shows.
        if let Some(i) = self.widget(name) {
            self.update(i, emit);
        }
    }

    /// A timer due: `after`'s goes, `every`'s comes round again.
    fn fire(&mut self, id: u64, emit: &impl Fn(Event)) {
        let (owner, f, every) = {
            let mut r = self.reg.borrow_mut();
            let Some(i) = r.timers.iter().position(|t| t.id == id) else {
                return;
            };
            let t = &mut r.timers[i];
            let got = (t.owner, t.f.clone(), t.every);
            match t.every {
                Some(e) => t.due = Instant::now() + e,
                None => {
                    r.timers.remove(i);
                }
            }
            got
        };
        if self.is_off(owner) {
            return;
        }
        let r = self.call(owner, CALL_BUDGET, emit, || f.call::<()>(()));
        if self.is_off(owner) {
            return;
        }
        let which = if every.is_some() { "every" } else { "after" };
        let mut reg = self.reg.borrow_mut();
        match (r, reg.timers.iter_mut().find(|t| t.id == id)) {
            (Ok(()), Some(t)) => t.said = None,
            (Ok(()), None) => {}
            (Err(e), Some(t)) => {
                say_once(&mut t.said, format!("kestrel.{which}: {}", short(&e)), emit)
            }
            (Err(e), None) => emit(Event::Error(format!("kestrel.{which}: {}", short(&e)))),
        }
    }

    /// Starts a watched command (`sh -c`, its own process group, standard output read line
    /// by line on a thread of its own, which reaps it when it ends).
    fn start_watch(&mut self, id: u64) {
        let mut r = self.reg.borrow_mut();
        let Some(w) = r.watches.iter_mut().find(|w| w.id == id) else {
            return;
        };
        w.start_at = None;
        if self.owners.get(w.owner).is_none_or(|o| o.off.is_some()) {
            return;
        }
        let run = next_id();
        match spawn(&w.cmd) {
            Ok((child, out)) => {
                let pid = child.id() as i32;
                let lines = Arc::new(Mutex::new(VecDeque::new()));
                let child = Arc::new(Mutex::new(Some(child)));
                let (q, c) = (lines.clone(), child.clone());
                let reader = std::thread::Builder::new()
                    .name("kestrel-lua-watch".into())
                    .spawn(move || watch_reader(out, &q, run, &c, pid));
                if let Err(e) = reader {
                    // No reader: the process can't be heard or reaped, so it goes now.
                    // SAFETY: its own group, not reaped (held in `child`).
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                    if let Some(mut c) = child.lock().unwrap_or_else(PoisonError::into_inner).take()
                    {
                        let _ = c.wait();
                    }
                    drop(r);
                    self.ended_now(id, &format!("could not be read ({e})"));
                    return;
                }
                w.run = Some(Running {
                    id: run,
                    started: Instant::now(),
                    proc: Proc { pid, child },
                    lines,
                });
            }
            Err(e) => {
                drop(r);
                self.ended_now(id, &format!("could not start ({e})"));
            }
        }
    }

    /// A watched command's run printed: its function gets each line.
    pub(super) fn lines(&mut self, run: u64, emit: &impl Fn(Event)) {
        let (id, owner, f, cmd, lines) = {
            let r = self.reg.borrow();
            let Some(w) = r
                .watches
                .iter()
                .find(|w| w.run.as_ref().is_some_and(|x| x.id == run))
            else {
                return;
            };
            let Some(x) = &w.run else {
                return;
            };
            let lines: Vec<String> = x
                .lines
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .drain(..)
                .collect();
            (w.id, w.owner, w.f.clone(), w.cmd.clone(), lines)
        };
        for line in lines {
            if self.is_off(owner) {
                return;
            }
            let r = self.call(owner, CALL_BUDGET, emit, || f.call::<()>(line));
            if self.is_off(owner) {
                return;
            }
            let mut reg = self.reg.borrow_mut();
            let Some(w) = reg.watches.iter_mut().find(|w| w.id == id) else {
                return;
            };
            w.ending_said = false;
            match r {
                Ok(()) => w.said = None,
                Err(e) => say_once(
                    &mut w.said,
                    format!("kestrel.watch({cmd:?}): {}", short(&e)),
                    emit,
                ),
            }
        }
    }

    /// A watched command's run ended: it is started again after its wait, said once until it
    /// prints again.
    pub(super) fn ended(&mut self, run: u64, how: &str, emit: &impl Fn(Event)) {
        let found = self
            .reg
            .borrow()
            .watches
            .iter()
            .find(|w| w.run.as_ref().is_some_and(|x| x.id == run))
            .map(|w| w.id);
        let Some(id) = found else {
            return;
        };
        // What it printed before it ended still counts.
        self.lines(run, emit);
        if let Some((cmd, wait, false)) = self.ended_now(id, how) {
            emit(Event::Error(format!(
                "kestrel.watch({cmd:?}): it {how}; started again in {}\u{202f}s",
                wait.as_secs()
            )));
        }
    }

    /// `id`'s run is over (`how`): its next start set. Its command, the wait, and whether its
    /// end was already said.
    fn ended_now(&mut self, id: u64, how: &str) -> Option<(String, Duration, bool)> {
        let mut r = self.reg.borrow_mut();
        let w = r.watches.iter_mut().find(|w| w.id == id)?;
        let ran = w.run.take().map_or(Duration::ZERO, |x| x.started.elapsed());
        w.delay = if ran >= WATCH_SETTLED {
            WATCH_FIRST
        } else {
            (w.delay * 2).clamp(WATCH_FIRST, WATCH_LAST)
        };
        w.start_at = Some(Instant::now() + w.delay);
        w.restarts += 1;
        w.ended = Some((how.to_string(), SystemTime::now()));
        let said = w.ending_said;
        w.ending_said = true;
        Some((w.cmd.clone(), w.delay, said))
    }

    /// Notes what a call did to script `owner`'s `kestrel.state`: changed, it is written at
    /// most once a second (`STATE_SETTLE`). One that can't be kept (not a table, a function
    /// in it, over `STATE_MAX`) is said once, and the file keeps what it last held.
    fn keep_state(&mut self, owner: usize, emit: &impl Fn(Event)) {
        let o = &mut self.owners[owner];
        if o.keep_file {
            return;
        }
        let Some(api) = &o.api else {
            return;
        };
        let text = match api.get::<Value>("state") {
            Ok(Value::Table(t)) => lua_table_to_toml(&t, 0).map(|t| state_text(&t)),
            Ok(other) => Err(format!(
                "it is {}; a table is kept",
                if other.is_nil() {
                    "nil".to_string()
                } else {
                    format!("a {}", other.type_name())
                }
            )),
            Err(e) => Err(short(&e)),
        }
        .and_then(|t| {
            if t.len() > STATE_MAX {
                Err(format!("it is over {} MiB written out", STATE_MAX >> 20))
            } else {
                Ok(t)
            }
        });
        match text {
            Ok(text) => {
                o.state_said = None;
                if text != o.saved {
                    o.saved = text;
                    o.dirty = true;
                    self.save_due
                        .get_or_insert_with(|| Instant::now() + STATE_SETTLE);
                }
            }
            Err(why) => {
                let what = format!("{}: kestrel.state can't be kept: {why}", o.label());
                say_once(&mut o.state_said, what, emit);
            }
        }
    }

    /// Every changed kept state written, whole, here on the script thread: the only writer
    /// of these files, so a reload always reads what the session before it left. One kept
    /// as an empty table is removed.
    fn flush(&mut self) {
        self.save_due = None;
        for o in &mut self.owners {
            if !o.dirty {
                continue;
            }
            o.dirty = false;
            let file = o.state_file();
            let done = if o.saved.is_empty() {
                match std::fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                }
            } else {
                file.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| crate::services::files::write_atomic(&file, o.saved.as_bytes()))
            };
            if let Err(e) = done {
                log::warn!("lua: {}: {e}", file.display());
            }
        }
    }

    /// The session ends (a reload, the shell stopping): its widgets' chips cleared, its kept
    /// state written now (its watched commands are stopped when it is dropped).
    pub(super) fn end(&mut self, emit: &impl Fn(Event)) {
        for w in &self.reg.borrow().widgets {
            emit(Event::Widget(w.name.clone(), None));
        }
        self.flush();
    }

    /// The scripts' rows for `kestrel health`.
    pub(super) fn publish(&self) {
        let r = self.reg.borrow();
        let mut rows: Vec<Row> = Vec::new();
        for (i, o) in self.owners.iter().enumerate() {
            rows.push(Row {
                name: o.label(),
                state: if o.off.is_some() { "off" } else { "running" },
                restarts: 0,
                error: o.off.as_ref().map_or_else(
                    || o.last_error.clone(),
                    |why| {
                        Some((
                            why.clone(),
                            o.last_error.as_ref().map_or_else(SystemTime::now, |e| e.1),
                        ))
                    },
                ),
            });
            for w in r.watches.iter().filter(|w| w.owner == i) {
                rows.push(Row {
                    name: format!("  watch {:?}", cut(&w.cmd, 40)),
                    state: if w.run.is_some() {
                        "running"
                    } else {
                        "restarting"
                    },
                    restarts: w.restarts,
                    error: w.ended.clone(),
                });
            }
        }
        let mut h = HEALTH.lock().unwrap_or_else(PoisonError::into_inner);
        if *h != rows {
            *h = rows;
        }
    }
}

/// The `kestrel` table of script `owner`, made in its state `lua`.
fn install_api(
    lua: &Lua,
    reg: &Rc<RefCell<Reg>>,
    owner: usize,
    emit: &(impl Fn(Event) + Clone + 'static),
    bar: Rc<RefCell<Bar>>,
) -> mlua::Result<Table> {
    let k = lua.create_table()?;

    k.set(
        "bar",
        lua.create_function(move |_, t: Table| {
            let list = |key: &str| -> mlua::Result<Option<Vec<String>>> { t.get(key) };
            // In today's terms by config.toml's own rewrites (a released style or item name
            // works in a script as in the file: "pills", "ports", "status"…).
            let (style, [left, center, right]) = kestrel_config::config::migrate_bar(
                t.get::<Option<String>>("style")?,
                [list("left")?, list("center")?, list("right")?],
            );
            let mut guard = bar.borrow_mut();
            let b = &mut *guard;
            b.style = match style.as_deref() {
                None => b.style,
                Some("full") => Some(BarStyle::Full),
                Some("bubbles") => Some(BarStyle::Bubbles),
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "bar style {other:?}: use \"full\" or \"bubbles\""
                    )));
                }
            };
            for (v, slot) in [
                (left, &mut b.left),
                (center, &mut b.center),
                (right, &mut b.right),
            ] {
                if let Some(v) = v {
                    *slot = Some(v);
                }
            }
            Ok(())
        })?,
    )?;

    // `kestrel.widget(name, spec)` defines one (a table called as a function, so
    // `kestrel.widget.set` can sit on it). A name another script's widget has is refused.
    let widget = lua.create_table()?;
    let r = reg.clone();
    let define = lua.create_function(move |_, (_, name, t): (Value, String, Table)| {
        if crate::builtin(&name) {
            return Err(mlua::Error::runtime(format!(
                "widget {name:?}: that name belongs to a built-in module"
            )));
        }
        let interval = seconds(t.get::<Option<f64>>("interval")?.unwrap_or(10.0), SHORTEST)?;
        let update: Option<Function> = t.get("update")?;
        let click = t.get::<Option<Value>>("click")?;
        let mut r = r.borrow_mut();
        if let Some(other) = r
            .widgets
            .iter()
            .find(|w| w.name == name && w.owner != owner)
        {
            let by = r.labels.get(other.owner).cloned().unwrap_or_default();
            return Err(mlua::Error::runtime(format!(
                "widget {name:?}: {by} has a widget of that name"
            )));
        }
        r.widgets.retain(|w| w.name != name);
        r.widgets.push(Widget {
            owner,
            name,
            interval,
            due: update.is_some().then(Instant::now),
            update,
            click,
            said: None,
        });
        Ok(())
    })?;
    let meta = lua.create_table()?;
    meta.set("__call", define)?;
    widget.set_metatable(Some(meta))?;
    let (r, e) = (reg.clone(), emit.clone());
    widget.set(
        "set",
        lua.create_function(move |_, (name, v): (String, Value)| {
            let mine = r
                .borrow()
                .widgets
                .iter()
                .any(|w| w.name == name && w.owner == owner);
            if !mine {
                return Err(mlua::Error::runtime(format!(
                    "kestrel.widget.set: this script has no widget {name:?}"
                )));
            }
            e(Event::Widget(name, chip(v)?));
            Ok(())
        })?,
    )?;
    k.set("widget", widget)?;

    let r = reg.clone();
    k.set(
        "on",
        lua.create_function(move |_, (name, f): (String, Function)| {
            use crate::api::Kind;
            let Some(kind) = Kind::named(&name) else {
                let all: Vec<&str> = Kind::all().map(Kind::name).collect();
                return Err(mlua::Error::runtime(format!(
                    "kestrel.on: no event {name:?} (events: {})",
                    all.join(", ")
                )));
            };
            crate::api::event::hub().lua_listens(kind);
            r.borrow_mut().handlers.push(Handler {
                id: next_id(),
                owner,
                event: name,
                f,
                said: None,
            });
            Ok(())
        })?,
    )?;

    // `kestrel.query(what, n)`: a read's rows (as `kestrel q`), each a table by field name.
    let e = emit.clone();
    k.set(
        "query",
        lua.create_function(move |lua, (what, n): (String, Option<usize>)| {
            let Some(q) = crate::api::Query::named(&what) else {
                return Err(mlua::Error::runtime(format!(
                    "kestrel.query: no read {what:?} (one of {})",
                    crate::api::query::names()
                )));
            };
            let (tx, rx) = mpsc::sync_channel(1);
            e(Event::Query(q, n, tx));
            let rows = rx.recv_timeout(QUERY_LIMIT).map_err(|_| {
                mlua::Error::runtime("kestrel.query: the shell did not answer in time")
            })?;
            let t = lua.create_table()?;
            for (i, row) in rows.iter().enumerate() {
                t.set(i + 1, row_table(lua, row)?)?;
            }
            Ok(t)
        })?,
    )?;

    // `kestrel.call(…)`: a command of the registry, read here (so a wrong one is answered at
    // once), done by the shell. Never raises: `true`, or nil and why.
    let e = emit.clone();
    k.set(
        "call",
        lua.create_function(move |lua, (first, rest): (String, mlua::Variadic<Value>)| {
            let no = |why: String| Ok((Value::Nil, Value::String(lua.create_string(why)?)));
            let line = match command_line(&first, &rest) {
                Ok(l) => l,
                Err(why) => return no(why),
            };
            match crate::api::parse(&line) {
                Ok(crate::api::Request::Do(c)) => {
                    e(Event::Call(c));
                    Ok((Value::Boolean(true), Value::Nil))
                }
                Ok(_) => no(format!(
                    "\"{line}\" is not a command kestrel.call does (reads: kestrel.query)"
                )),
                Err(why) => no(why),
            }
        })?,
    )?;

    // Timers: one deadline list the thread sleeps on (no tick).
    for every in [false, true] {
        let r = reg.clone();
        k.set(
            if every { "every" } else { "after" },
            lua.create_function(move |_, (secs, f): (f64, Function)| {
                let wait = seconds(secs, if every { SHORTEST } else { SOONEST })?;
                let id = next_id();
                r.borrow_mut().timers.push(Timer {
                    id,
                    owner,
                    due: Instant::now() + wait,
                    every: every.then_some(wait),
                    f,
                    said: None,
                });
                Ok(Handle {
                    id,
                    reg: Rc::downgrade(&r),
                })
            })?,
        )?;
    }

    let r = reg.clone();
    k.set(
        "watch",
        lua.create_function(move |_, (cmd, f): (String, Function)| {
            let id = next_id();
            r.borrow_mut().watches.push(Watch {
                id,
                owner,
                cmd,
                f,
                run: None,
                // Started once the script has loaded (`tick`), so a script that fails to load
                // starts nothing.
                start_at: Some(Instant::now()),
                delay: Duration::ZERO,
                restarts: 0,
                ended: None,
                ending_said: false,
                said: None,
            });
            Ok(Handle {
                id,
                reg: Rc::downgrade(&r),
            })
        })?,
    )?;

    let e = emit.clone();
    k.set(
        "island",
        lua.create_function(move |_, t: Table| {
            e(Event::Island(
                t.get::<Option<String>>("icon")?,
                t.get::<Option<String>>("title")?.unwrap_or_default(),
                t.get::<Option<String>>("detail")?.unwrap_or_default(),
            ));
            Ok(())
        })?,
    )?;

    let e = emit.clone();
    k.set(
        "exec",
        lua.create_function(move |_, cmd: String| {
            e(Event::Exec(cmd));
            Ok(())
        })?,
    )?;

    // Waiting for the command uses no processor time, so it counts against no budget.
    k.set(
        "read",
        lua.create_function(|_, cmd: String| Ok(read(&cmd)))?,
    )?;

    let e = emit.clone();
    k.set(
        "notify",
        lua.create_function(move |_, (title, body): (String, Option<String>)| {
            e(Event::Notify(title, body.unwrap_or_default()));
            Ok(())
        })?,
    )?;

    // The live wallpaper, as `kestrel wallpaper …`: pause(true|false) (no value: true),
    // play(), toggle(), and status() (a table: state, reason, path).
    let w = lua.create_table()?;
    let e = emit.clone();
    w.set(
        "pause",
        lua.create_function(move |_, on: Option<bool>| {
            e(Event::Wallpaper(if on.unwrap_or(true) {
                crate::api::Live::Pause
            } else {
                crate::api::Live::Play
            }));
            Ok(())
        })?,
    )?;
    for what in [crate::api::Live::Play, crate::api::Live::Toggle] {
        let name = what.word();
        let e = emit.clone();
        w.set(
            name,
            lua.create_function(move |_, ()| {
                e(Event::Wallpaper(what));
                Ok(())
            })?,
        )?;
    }
    w.set(
        "status",
        lua.create_function(|lua, ()| {
            let (state, reason, path) = WALLPAPER.lock().map(|w| w.clone()).unwrap_or((
                "still",
                String::new(),
                String::new(),
            ));
            let t = lua.create_table()?;
            t.set("state", state)?;
            t.set("reason", reason)?;
            t.set("path", path)?;
            Ok(t)
        })?,
    )?;
    k.set("wallpaper", w)?;
    Ok(k)
}
