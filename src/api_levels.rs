//! The API's saved levels are still served (`api::info`), with Lua's functions: tested in the
//! shell, where both are.

use crate::api::Kind;
use crate::api::info::*;
use crate::api::query::QUERIES;
use serde_json::{Value, json};

fn saved() -> Vec<(String, Value)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/api");
    let mut levels: Vec<(String, Value)> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (
                p.display().to_string(),
                serde_json::from_str(&text).unwrap(),
            )
        })
        .collect();
    levels.sort_by(|a, b| a.0.cmp(&b.0));
    levels
}

/// Every saved level is still served: nothing it has is gone or changed type.
#[test]
fn every_saved_level_is_still_served() {
    let now = info(crate::lua::info());
    let levels = saved();
    assert!(
        levels.iter().any(|(_, l)| l["level"] == crate::api::LEVEL),
        "the current level ({}) is saved in tests/api",
        crate::api::LEVEL
    );
    for (file, level) in levels {
        let broken = breaks(&level, &now);
        assert!(broken.is_empty(), "{file}:\n{}", broken.join("\n"));
    }
}

/// The comparison catches what it is there for.
#[test]
fn a_change_that_breaks_a_saved_level_is_named() {
    let saved = info(crate::lua::info());
    let mut now = saved.clone();
    now["commands"][0]["args"][0]["type"] = json!("text");
    now["queries"][0]["fields"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    now["events"].as_array_mut().unwrap().remove(1);
    now["commands"][1]["args"][0]["values"] = json!([]);
    let b = breaks(&saved, &now).join("\n");
    for said in [
        "command \"toggle\": argument 0 was \"panel\" (\"panel\"), is \"panel\" (\"text\")",
        "query \"windows\": field 0 was \"address\"",
        "event \"window\" is gone",
        "command \"open\": argument \"what\" lost \"settings\"",
    ] {
        assert!(b.contains(said), "{said}:\n{b}");
    }
    // Appending is not a break, nor a type widened from words to words or more.
    let mut more = saved.clone();
    more["commands"][1]["args"][0]["type"] = json!("word|duration");
    more["queries"][0]["fields"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "new", "type": "string" }));
    more["commands"][0]["args"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "x", "type": "word", "values": [], "optional": true }));
    assert!(breaks(&saved, &more).is_empty());
}

#[test]
fn everything_came_in_a_level_that_exists() {
    let level = crate::api::LEVEL;
    for q in QUERIES {
        assert!((1..=level).contains(&q.since()), "{}", q.name());
    }
    for k in Kind::all() {
        assert!((1..=level).contains(&k.since()), "{}", k.name());
    }
}
