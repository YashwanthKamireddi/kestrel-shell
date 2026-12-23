//! What runs: the Running scope (`!`), one kind of thing in three sections, each with a pid
//! and an end (WORLD-UX §2 cut C1): the ports this user's programs listen on (a dev server
//! first: the commonest reason to look), the containers, then the processes, each with its
//! share of the machine and its memory, busiest first, as KRunner's process runner, Raycast's
//! port and Docker extensions and Activity Monitor list them; the machine's own readings in
//! the detail beside them (`machine`). Every list is read from its source when it is asked for
//! (the process table and the kernel's TCP tables off the UI thread, the container engine
//! through its own socket), never kept from an earlier opening: a pid, a port or a container
//! may be another one's since. The processes are read again every 1.5 s while the scope shows
//! (`Message::Machine`), in the order they had (a row never moves under the pointer or the
//! keys; one that ended goes, a new one comes last).
//!
//! The data is the services' (`services::ports`, `services::containers`,
//! `services::system::Detail`); the bar's Running chip opens this scope with
//! `open command/running`, its slowdown item on the process it names.

use super::*;
use crate::services::containers::Container;
use crate::services::ports::Port;
use crate::services::system::{Detail, Proc};

/// The ports, read off the UI thread (`services::ports`: the kernel's tables, nothing spawned).
pub(super) fn read_ports() -> Task<Message> {
    read(
        "Reading the ports",
        || crate::services::ports::Scanner::default().scan(),
        Message::Ports,
    )
}

/// The containers, from the engine's socket.
pub(super) fn read_containers() -> Task<Message> {
    Task::perform(crate::services::containers::list(), Message::Containers)
}

/// What runs, read whole: the ports, the containers and every process of this user, each as
/// the scope reads it. A failed read is None, read again by the opening as usual.
#[derive(Clone, Debug)]
pub struct Read {
    pub(super) ports: Option<Vec<Port>>,
    /// None: the engine did not answer within `ENGINE_WAIT` (read by the opening as usual).
    pub(super) containers: Option<Result<Vec<Container>, String>>,
    /// None: the reading found no cores (/proc unreadable).
    pub(super) machine: Option<Detail>,
}

/// How long the opening waits for the container engine: podman's socket-activated service took
/// 80-130 ms on a cold start (rig 2026-12-15), the ports and processes 5-15 ms. Past it, Command
/// opens without the containers and their section is read as it opens.
const ENGINE_WAIT: std::time::Duration = std::time::Duration::from_millis(60);

/// Command opened on what runs (the bar's Running item, `toggle running`) reads it all first
/// and opens once it is in: opened first, its first frame had no rows and they came 5-15 ms
/// later, two frames apart (rig trace 2026-12-15, reported as "the panel glitches"). Process `keep`
/// listed whatever its share (`State::on`).
pub async fn read_all(keep: Option<u32>) -> Read {
    let ports = crate::panels::blocking("Reading the ports", || {
        crate::services::ports::Scanner::default().scan()
    });
    let machine = crate::services::system::detail_now(keep);
    let containers = tokio::time::timeout(ENGINE_WAIT, crate::services::containers::list());
    let (ports, machine, containers) = futures::join!(ports, machine, containers);
    Read {
        ports: ports.ok(),
        containers: containers.ok(),
        machine: reading(machine),
    }
}

/// A reading that found no cores is none (/proc unreadable): the faint glyph until the next.
fn reading(d: Detail) -> Option<Detail> {
    (!d.cores.is_empty()).then_some(d)
}

/// The machine read now, for the scope just chosen (the stream's first reading comes 1.5 s
/// later).
pub(super) fn read_machine(st: &State) -> Task<Message> {
    Task::perform(crate::services::system::detail_now(st.on), Message::Machine)
}

/// The process the readings keep listed (`State::on`), for the stream's key.
pub fn kept(st: &State) -> Option<u32> {
    st.on
}

/// A new reading `d` of the machine: its processes in the order the rows had (a new one last,
/// busiest first among the new), the lit row kept on its process when rows above it went.
pub(super) fn machine(st: &mut State, d: Detail, live: &Live) {
    let Some(mut d) = reading(d) else {
        return;
    };
    let lit = lit_process(st, live);
    if let Some(old) = &st.machine {
        let at: HashMap<u32, usize> = old
            .procs
            .iter()
            .enumerate()
            .map(|(i, p)| (p.pid, i))
            .collect();
        d.procs
            .sort_by_key(|p| at.get(&p.pid).copied().unwrap_or(usize::MAX));
    }
    st.machine = Some(d);
    if let Some(pid) = lit {
        light(st, pid, live);
    }
}

/// The pid of the lit row when it is a process.
fn lit_process(st: &State, live: &Live) -> Option<u32> {
    let rows = super::view::rows(st, live);
    match rows.get(super::view::lit(st, rows.len())?) {
        Some(Entry::Process(p)) => Some(p.pid),
        _ => None,
    }
}

/// Process `pid`'s row lit and scrolled to, if it is listed.
pub(super) fn light(st: &mut State, pid: u32, live: &Live) {
    let at = super::view::rows(st, live)
        .iter()
        .position(|e| matches!(e, Entry::Process(p) if p.pid == pid));
    if let Some(i) = at {
        st.selected = i;
        super::view::settle(st, live);
    }
}

/// Whether process `p` can be ended from here: the user's own, and not one the session is made
/// of (`system::vital`).
pub(super) fn endable(p: &Proc) -> bool {
    p.own && !crate::services::system::vital(&p.name)
}

/// Why process `p` cannot be ended from here, if it cannot.
pub(super) fn kept_why(p: &Proc) -> Option<&'static str> {
    if !p.own {
        Some("Another user's: it can't be ended from here")
    } else if crate::services::system::vital(&p.name) {
        Some("The desktop runs on it: it can't be ended from here")
    } else {
        None
    }
}

/// Asked to open on what runs: true when its read is to start (not already on its way, and
/// not read already for this opening).
pub fn ask(st: &mut State) -> bool {
    if st.prepared.is_some() || st.running_asked {
        return false;
    }
    st.running_asked = true;
    true
}

/// The read came: kept for the opening that comes next (`open`), true when it is still asked
/// for (not closed or another panel opened meanwhile: `cancel`).
pub fn arrived(st: &mut State, r: Read) -> bool {
    if !std::mem::take(&mut st.running_asked) {
        return false;
    }
    st.prepared = Some(r);
    true
}

/// Its read is on its way.
pub fn waiting(st: &State) -> bool {
    st.running_asked
}

/// Not opening on what runs after all: a read on its way is dropped when it comes.
pub fn cancel(st: &mut State) {
    st.running_asked = false;
}

/// The Running scope's rows for `q`: the ports, the containers, the processes (each section
/// in its order, `scope::grouped` keeps it).
pub(super) fn found<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let mut v = ports(st, q);
    v.extend(containers(st, q));
    v.extend(processes(st, q));
    v
}

/// The processes whose name has what is typed, in the reading's order (`machine`). The ones the
/// session is made of are listed too (what slows the machine may be one), without End.
fn processes<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let name = q.trim().to_lowercase();
    st.machine
        .iter()
        .flat_map(|d| &d.procs)
        .filter(|p| name.is_empty() || p.name.to_lowercase().contains(&name))
        .map(Entry::Process)
        .collect()
}

/// A process's line beside its name: its share of the machine, its memory, its pid.
pub(super) fn process_line(p: &Proc) -> String {
    format!(
        "{} CPU \u{b7} {} \u{b7} pid {}",
        crate::ui::fmt::percent(p.cpu).as_str(),
        crate::ui::fmt::bytes(p.rss).as_str(),
        p.pid
    )
}

/// Process `p` ended (asked first: `arm`), or told when it ends: Enter's for one that can't be
/// ended here. Ended, it leaves the rows at once.
pub(super) fn process_do(st: &mut State, p: &Proc, end: bool) -> Act {
    if !end || !endable(p) {
        return Act::TellWhen(crate::panels::action::Ask::Ends(p.pid, p.name.clone()))
            .and(Act::Close);
    }
    // Refused (gone already, part of the desktop, not ours: read from the process itself, so
    // a pid reused since the reading is checked again): said, not lost.
    if let Err(why) = crate::services::system::end(p.pid) {
        return Act::Failed("Not ended".into(), why);
    }
    let pid = p.pid;
    if let Some(d) = &mut st.machine {
        d.procs.retain(|p| p.pid != pid);
    }
    Act::None
}

/// The ports whose number or program has what is typed, by number.
fn ports<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let q = q.trim().to_lowercase();
    let mut v: Vec<&Port> = st
        .ports
        .iter()
        .flatten()
        .filter(|p| {
            q.is_empty() || p.port.to_string().contains(&q) || p.program.to_lowercase().contains(&q)
        })
        .collect();
    v.sort_by_key(|p| p.port);
    v.into_iter().map(Entry::Port).collect()
}

/// The containers whose name or image has what is typed (running ones first, as the engine
/// lists them), or why they can't be listed.
fn containers<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let q = q.trim().to_lowercase();
    match &st.containers {
        None => Vec::new(),
        Some(Err(why)) => vec![Entry::Failed(why)],
        Some(Ok(list)) => list
            .iter()
            .filter(|c| {
                q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || c.image.to_lowercase().contains(&q)
            })
            .map(Entry::Container)
            .collect(),
    }
}

/// A port's line beside its number: its program, who can reach it, its connections.
pub(super) fn port_line(p: &Port) -> String {
    let mut parts = vec![if p.program.is_empty() {
        "Unknown program".to_string()
    } else {
        p.program.clone()
    }];
    parts.push(
        if p.exposed {
            "Network"
        } else {
            "This computer"
        }
        .into(),
    );
    match p.connections {
        0 => {}
        1 => parts.push("1 connection".into()),
        n => parts.push(format!("{n} connections")),
    }
    parts.join(" \u{b7} ")
}

/// A container's line beside its name: its image and what the engine says of it.
pub(super) fn container_line(c: &Container) -> String {
    [c.image.as_str(), c.status.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

/// What Enter does to a container: start it when stopped; running, open its first port, else
/// stop it.
pub(super) fn container_default(c: &Container) -> ContainerDo {
    match (c.state == "running", c.ports.first()) {
        (false, _) => ContainerDo::Start,
        (true, Some(p)) => ContainerDo::Open(*p),
        (true, None) => ContainerDo::Stop,
    }
}

/// A container's actions, its default first.
pub(super) fn container_actions(c: &Container) -> Vec<ContainerDo> {
    let mut v = vec![container_default(c)];
    if c.state == "running" {
        v.extend(c.ports.iter().map(|p| ContainerDo::Open(*p)));
        v.extend([ContainerDo::Restart, ContainerDo::Stop]);
    } else {
        v.push(ContainerDo::Start);
    }
    let mut seen = Vec::new();
    v.retain(|d| {
        let new = !seen.contains(d);
        seen.push(*d);
        new
    });
    v
}

impl ContainerDo {
    pub(super) fn title(self) -> String {
        match self {
            ContainerDo::Start => "Start".into(),
            ContainerDo::Stop => "Stop".into(),
            ContainerDo::Restart => "Restart".into(),
            ContainerDo::Open(p) => format!("Open localhost:{p}"),
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            ContainerDo::Start => Icon::Play,
            ContainerDo::Stop => Icon::Square,
            ContainerDo::Restart => Icon::RotateCcw,
            ContainerDo::Open(_) => Icon::Globe,
        }
    }

    /// The engine's word for it (none: it opens a page).
    fn word(self) -> Option<&'static str> {
        match self {
            ContainerDo::Start => Some("start"),
            ContainerDo::Stop => Some("stop"),
            ContainerDo::Restart => Some("restart"),
            ContainerDo::Open(_) => None,
        }
    }
}

/// `d` done to container `c`: a page opened (the surface closes), or the engine asked and the
/// list read again when it answers (the surface stays, the row showing it under way).
pub(super) fn container_do(st: &mut State, c: &Container, d: ContainerDo) -> Act {
    match d.word() {
        None => {
            let ContainerDo::Open(port) = d else {
                return Act::None;
            };
            Act::Dispatch(Action::Open(format!("http://localhost:{port}"))).and(Act::Close)
        }
        Some(what) => {
            st.container_busy = Some(c.id.clone());
            Act::Run(Task::perform(
                crate::services::containers::act(c.id.clone(), what),
                Message::ContainerDone,
            ))
        }
    }
}

/// `d` done to port `p`: its address copied, or its program stopped (asked once first:
/// `arm`; the list read again after).
pub(super) fn port_do(p: &Port, d: PortDo) -> Act {
    match d {
        PortDo::Copy => Act::Run(
            Task::future(crate::panels::clipboard::copy_text_logged(format!(
                "localhost:{}",
                p.port
            )))
            .discard(),
        )
        .and(Act::Close),
        PortDo::TellWhenFree => {
            Act::TellWhen(crate::panels::action::Ask::Frees(p.port)).and(Act::Close)
        }
        PortDo::Stop => {
            let Some(pid) = p.pid else {
                return Act::Failed(
                    "Not stopped".into(),
                    "The program listening on it is not known".into(),
                );
            };
            match crate::services::ports::stop(pid, false) {
                Ok(()) => Act::Run(read_ports()),
                Err(why) => Act::Failed("Not stopped".into(), why),
            }
        }
    }
}

impl PortDo {
    pub(super) fn title(self, p: &Port, armed: bool) -> String {
        match self {
            PortDo::Copy => "Copy address".into(),
            PortDo::Stop if armed => format!("Stop {}?", p.program),
            PortDo::Stop => "Stop its program".into(),
            PortDo::TellWhenFree => "Tell me when it frees".into(),
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            PortDo::Copy => Icon::Copy,
            PortDo::Stop => Icon::Square,
            PortDo::TellWhenFree => Icon::Bell,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(state: &str, ports: Vec<u16>) -> Container {
        Container {
            id: "c1".into(),
            name: "db".into(),
            image: "postgres:16".into(),
            state: state.into(),
            status: "Up 3 minutes".into(),
            ports,
        }
    }

    #[test]
    fn enter_starts_a_stopped_container_and_opens_a_running_ones_port() {
        assert_eq!(
            container_default(&container("exited", vec![])),
            ContainerDo::Start
        );
        assert_eq!(
            container_default(&container("running", vec![5432])),
            ContainerDo::Open(5432)
        );
        assert_eq!(
            container_actions(&container("running", vec![5432, 8080])),
            [
                ContainerDo::Open(5432),
                ContainerDo::Open(8080),
                ContainerDo::Restart,
                ContainerDo::Stop
            ]
        );
        assert_eq!(
            container_actions(&container("exited", vec![])),
            [ContainerDo::Start]
        );
    }

    fn proc(pid: u32, cpu: f32) -> Proc {
        Proc {
            pid,
            name: format!("p{pid}"),
            cpu,
            rss: 1,
            own: true,
        }
    }

    fn reading(procs: Vec<Proc>) -> Detail {
        Detail {
            cores: vec![10],
            procs,
            ..Detail::default()
        }
    }

    /// A new reading keeps the rows where they were (a row never moves under the pointer or
    /// the keys): one that ended goes, a new one comes last, and the lit row stays on its
    /// process when a row above it went.
    #[test]
    fn readings_keep_the_rows_in_place() {
        let live = Live::default();
        let mut st = State::default();
        super::update(&mut st, Message::Query("!".into()), &live);
        machine(
            &mut st,
            reading(vec![proc(1, 9.0), proc(2, 5.0), proc(3, 1.0)]),
            &live,
        );
        st.selected = 2;
        machine(
            &mut st,
            reading(vec![proc(4, 50.0), proc(3, 20.0), proc(2, 1.0)]),
            &live,
        );
        let pids: Vec<u32> = found(&st, "")
            .iter()
            .filter_map(|e| match e {
                Entry::Process(p) => Some(p.pid),
                _ => None,
            })
            .collect();
        assert_eq!(pids, [2, 3, 4]);
        assert_eq!(st.selected, 1, "still on process 3");
        // A reading that found no cores is none: the rows stay.
        machine(&mut st, Detail::default(), &live);
        assert_eq!(found(&st, "").len(), 3);
    }

    /// Opened from the bar's slowdown item: the process it names is lit.
    #[test]
    fn opened_on_a_process_lights_it() {
        let live = Live::default();
        let mut st = State::default();
        super::update(&mut st, Message::Show(3), &live);
        st.machine = Some(reading(vec![proc(1, 9.0), proc(2, 5.0), proc(3, 1.0)]));
        let _ = super::scope::in_scope(&mut st, Scope::Running, &live);
        assert_eq!(st.selected, 2);
        assert_eq!(kept(&st), Some(3), "its readings keep it listed");
    }

    #[test]
    fn ports_are_found_by_number_or_program() {
        let port = |n: u16, prog: &str| Port {
            port: n,
            exposed: false,
            pid: Some(1),
            program: prog.into(),
            connections: 0,
        };
        let st = State {
            ports: Some(vec![
                port(8080, "node"),
                port(3000, "vite"),
                port(5432, "postgres"),
            ]),
            ..State::default()
        };
        let n: Vec<u16> = ports(&st, "")
            .iter()
            .filter_map(|e| match e {
                Entry::Port(p) => Some(p.port),
                _ => None,
            })
            .collect();
        assert_eq!(n, [3000, 5432, 8080]);
        assert_eq!(ports(&st, "VITE").len(), 1);
        assert_eq!(ports(&st, "54").len(), 1);
        assert_eq!(
            port_line(&port(1, "")),
            "Unknown program \u{b7} This computer"
        );
    }
}
