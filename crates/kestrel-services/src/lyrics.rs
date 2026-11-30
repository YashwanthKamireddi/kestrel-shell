//! Synced lyrics (Caelestia's and p3dro's): from LRCLIB (lrclib.net, free, no key), asked once
//! per song while the media panel shows it, the last `KEEP` songs' kept in memory. The song's
//! title, artist and length go to LRCLIB, nothing else.

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};

/// A song's lines: when each starts (ms) and what it says, in order.
pub type Lines = Vec<(u64, String)>;

/// Asked already: the answer by "artist\ttitle" (none: LRCLIB has no synced lyrics for it),
/// oldest first. Only the last `KEEP` songs: kept for the whole session, a day of music grew
/// it for good.
type Kept = VecDeque<(String, Option<Lines>)>;
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Default::default);
const KEEP: usize = 32;

/// Memory is short (`pressure`): the lyrics kept go (asked again when shown).
pub fn forget() {
    if let Ok(mut k) = KEPT.lock() {
        *k = VecDeque::new();
    }
}

fn key(artist: &str, title: &str) -> String {
    format!("{artist}\t{title}")
}

/// What is kept for a song: Some(answer) when it was asked, None when it was not yet.
pub fn kept(artist: &str, title: &str) -> Option<Option<Lines>> {
    let k = key(artist, title);
    KEPT.lock()
        .ok()?
        .iter()
        .find(|(s, _)| *s == k)
        .map(|(_, l)| l.clone())
}

/// "[01:23.45] words" lines into (ms, words); lines with no words are pauses and kept empty.
pub fn parse(lrc: &str) -> Lines {
    let mut out = Vec::new();
    for line in lrc.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some((stamp, after)) = r.split_once(']') else {
                break;
            };
            let Some((m, s)) = stamp.split_once(':') else {
                break;
            };
            let (Ok(m), Ok(s)) = (m.parse::<u64>(), s.parse::<f64>()) else {
                break;
            };
            stamps.push(m * 60_000 + (s * 1000.0) as u64);
            rest = after;
        }
        for t in stamps {
            out.push((t, rest.trim().to_string()));
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

/// The song's synced lyrics from LRCLIB (`length_s`: its length, which LRCLIB matches within
/// two seconds), kept for the session; none when it has none.
pub async fn fetch(artist: String, title: String, album: String, length_s: u64) -> Option<Lines> {
    if let Some(k) = kept(&artist, &title) {
        return k;
    }
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let base = format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}",
        enc(&artist),
        enc(&title)
    );
    let mut exact = base.clone();
    if !album.is_empty() {
        exact.push_str(&format!("&album_name={}", enc(&album)));
    }
    if length_s > 0 {
        exact.push_str(&format!("&duration={length_s}"));
    }
    // The song as the player names it (its album and length pick the right recording), then
    // by title and artist alone: players round lengths and name albums their own way.
    let mut answer = None;
    for url in [exact, base] {
        // No answer at all (offline): asked again next time, not kept as "none".
        answer = synced(&url).await?;
        if answer.is_some() {
            break;
        }
    }
    if let Ok(mut kept) = KEPT.lock() {
        let k = key(&artist, &title);
        kept.retain(|(s, _)| *s != k);
        if kept.len() >= KEEP {
            kept.pop_front();
        }
        kept.push_back((k, answer.clone()));
    }
    answer
}

/// One LRCLIB answer: its synced lines (none when it has none), or none when it did not
/// answer.
async fn synced(url: &str) -> Option<Option<Lines>> {
    let r = crate::web::client().get(url).send().await.ok()?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Some(None);
    }
    let v: serde_json::Value = r.error_for_status().ok()?.json().await.ok()?;
    let lines = v["syncedLyrics"].as_str().map(parse).unwrap_or_default();
    Some((!lines.is_empty()).then_some(lines))
}

/// The line being sung at `ms` (its index), none before the first.
pub fn at(lines: &Lines, ms: u64) -> Option<usize> {
    lines.iter().rposition(|(t, _)| *t <= ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_synced_lines() {
        let l = parse("[00:01.50] Hello\n[00:04.00] World\n[00:06.25]\n[ar: x]");
        assert_eq!(
            l,
            vec![
                (1500, "Hello".into()),
                (4000, "World".into()),
                (6250, String::new())
            ]
        );
        assert_eq!(at(&l, 1000), None);
        assert_eq!(at(&l, 4500), Some(1));
    }
}
