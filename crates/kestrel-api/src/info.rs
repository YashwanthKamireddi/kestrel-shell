//! The registry as data: `kestrel --api-info` prints it, each released level is saved as
//! `tests/api/level_N.json`, and a test (in `make check`) fails when anything a saved level
//! has is gone or changed (Neovim's `api_level` with its fixtures): a verb or one of its
//! arguments or words, a read or a field at its position, an event or a field of its payload.
//! New things only append; a breaking change needs a new level and the old form kept.

use super::command::VERBS;
use super::event::Kind;
use super::query::{Field, QUERIES};
use serde_json::{Value, json};

fn fields(f: &[Field]) -> Value {
    f.iter()
        .map(|f| json!({ "name": f.name, "type": f.ty.name() }))
        .collect()
}

/// The whole registry: its level, the commands with their arguments, the reads with their
/// fields in order, the events with their payloads.
/// `lua`: the Lua API's functions (`lua::info`), handed in by the shell (the API sits below
/// Lua).
pub fn info(lua: Value) -> Value {
    let commands: Vec<Value> = VERBS
        .iter()
        .map(|v| {
            let args: Vec<Value> = v
                .args
                .iter()
                .map(|a| {
                    json!({ "name": a.name, "type": a.ty.name(), "values": a.ty.values(),
                            "optional": a.optional })
                })
                .collect();
            json!({ "verb": v.name, "since": v.since, "effect": v.effect.name(),
                    "doc": v.doc, "args": args })
        })
        .collect();
    let queries: Vec<Value> = QUERIES
        .iter()
        .map(|q| {
            json!({ "name": q.name(), "since": q.since(), "effect": q.effect().name(),
                    "doc": q.doc(), "fields": fields(q.fields()) })
        })
        .collect();
    let events: Vec<Value> = Kind::all()
        .map(|k| {
            json!({ "name": k.name(), "topic": k.topic().name(), "since": k.since(),
                    "doc": k.doc(), "fields": fields(k.fields()) })
        })
        .collect();
    json!({ "level": super::LEVEL, "commands": commands, "queries": queries, "events": events,
            "lua": lua })
}

/// Whether an argument's type `was` is still taken as `now`: the same, or widened from words to
/// words or something more (`word` to `word|duration`: every word it took is still taken, as
/// the values' check holds).
#[cfg(any(test, feature = "testing"))]
fn widens(was: &Value, now: &Value) -> bool {
    was == now
        || (was == "word"
            && now
                .as_str()
                .is_some_and(|n| n.strip_prefix("word|").is_some_and(|r| !r.is_empty())))
}

/// What a saved level has that `now` lost or changed, in words (empty: compatible).
#[cfg(any(test, feature = "testing"))]
pub fn breaks(saved: &Value, now: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let list = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
    let find = |v: &Value, k: &str, key: &str, name: &Value| {
        list(v, k).into_iter().find(|x| x[key] == *name)
    };
    if now["level"].as_u64() < saved["level"].as_u64() {
        out.push(format!(
            "level {} is older than the saved {}",
            now["level"], saved["level"]
        ));
    }
    for c in list(saved, "commands") {
        let verb = &c["verb"];
        let Some(n) = find(now, "commands", "verb", verb) else {
            out.push(format!("command {verb} is gone"));
            continue;
        };
        if n["effect"] != c["effect"] {
            out.push(format!(
                "command {verb}: effect {} is now {}",
                c["effect"], n["effect"]
            ));
        }
        let (was, is) = (list(&c, "args"), list(&n, "args"));
        for (i, a) in was.iter().enumerate() {
            let Some(b) = is.get(i) else {
                out.push(format!("command {verb}: argument {} is gone", a["name"]));
                continue;
            };
            if b["name"] != a["name"] || !widens(&a["type"], &b["type"]) {
                out.push(format!(
                    "command {verb}: argument {i} was {} ({}), is {} ({})",
                    a["name"], a["type"], b["name"], b["type"]
                ));
            }
            if a["optional"] == true && b["optional"] != true {
                out.push(format!(
                    "command {verb}: argument {} is required now",
                    a["name"]
                ));
            }
            for w in list(a, "values") {
                if !list(b, "values").contains(&w) {
                    out.push(format!("command {verb}: argument {} lost {w}", a["name"]));
                }
            }
        }
        for b in is.iter().skip(was.len()) {
            if b["optional"] != true {
                out.push(format!(
                    "command {verb}: new argument {} is required",
                    b["name"]
                ));
            }
        }
    }
    for (what, key) in [("queries", "query"), ("events", "event")] {
        for q in list(saved, what) {
            let name = &q["name"];
            let Some(n) = find(now, what, "name", name) else {
                out.push(format!("{key} {name} is gone"));
                continue;
            };
            if what == "events" && n["topic"] != q["topic"] {
                out.push(format!(
                    "{key} {name}: topic {} is now {}",
                    q["topic"], n["topic"]
                ));
            }
            if what == "queries" && n["effect"] != q["effect"] {
                out.push(format!(
                    "{key} {name}: effect {} is now {}",
                    q["effect"], n["effect"]
                ));
            }
            let is = list(&n, "fields");
            for (i, f) in list(&q, "fields").iter().enumerate() {
                if is.get(i) != Some(f) {
                    out.push(format!(
                        "{key} {name}: field {i} was {} ({}), is {}",
                        f["name"],
                        f["type"],
                        is.get(i)
                            .map_or("gone".into(), |g| format!("{} ({})", g["name"], g["type"]))
                    ));
                }
            }
        }
    }
    // The `kestrel` table's names a script used (`lua::defs::API`).
    for f in list(saved, "lua") {
        if find(now, "lua", "name", &f["name"]).is_none() {
            out.push(format!("lua function {} is gone", f["name"]));
        }
    }
    out
}
