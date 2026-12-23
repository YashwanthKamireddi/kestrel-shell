//! Every agent in herdr (`with_herdr`): herdr's own agents merged into the sessions.

use super::*;

// --- Every agent in herdr ------------------------------------------------------------------------

/// A herdr agent's state as a session's: blocked is waiting for the user; idle and done
/// (finished, not yet seen) are done.
pub(super) fn herdr_status(s: &str) -> Status {
    match s {
        "working" => Status::Working,
        "blocked" => Status::Waiting,
        _ => Status::Done,
    }
}

/// When each herdr agent entered its state, as far as kestrel saw (herdr gives no times): kept
/// when its state is the same, now when it changed or the agent is new.
pub(super) fn herdr_since(
    agents: &[crate::herdr::Agent],
    before: &[(crate::herdr::Agent, SystemTime)],
    now: SystemTime,
) -> Vec<(crate::herdr::Agent, SystemTime)> {
    agents
        .iter()
        .map(|a| {
            let since = before
                .iter()
                .find(|(b, _)| b.pane == a.pane && b.agent == a.agent && b.status == a.status)
                .map_or(now, |(_, at)| *at);
            (a.clone(), since)
        })
        .collect()
}

/// herdr's agents added to `sessions` as sessions of their own (`herdr:<pane>`), except those a
/// session already shows: one running in that pane (its `HERDR_PANE_ID`), or one that told
/// herdr its session id. kestrel's own reading of those (files, hooks, transcripts) has times
/// and more states, so it stays. Their agents' names go in `names`. Sorted again by project,
/// then id.
pub fn with_herdr(
    sessions: &mut Vec<Session>,
    herdr: &[(crate::herdr::Agent, SystemTime)],
    names: &mut HashMap<SessionId, String>,
) {
    for (a, since) in herdr {
        let shown = sessions.iter().any(|s| {
            s.herdr_pane.as_deref() == Some(a.pane.as_str())
                || (!a.session.is_empty() && s.id == a.session)
        });
        if shown {
            continue;
        }
        let id = format!("herdr:{}", a.pane);
        names.insert(id.clone(), a.agent.clone());
        sessions.push(Session {
            id,
            pid: 0,
            cwd: PathBuf::from(&a.cwd),
            name: String::new(),
            status: herdr_status(&a.status),
            since: *since,
            message: String::new(),
            tool: String::new(),
            parents: Vec::new(),
            herdr_pane: Some(a.pane.clone()),
            title: a.title.clone(),
            activity: None,
            agents: Vec::new(),
        });
    }
    sessions.sort_by(|a, b| a.project().cmp(&b.project()).then(a.id.cmp(&b.id)));
}
