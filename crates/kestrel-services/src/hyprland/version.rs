//! Which Hyprland this is, and whether kestrel is made for it. What kestrel reads and writes is
//! Hyprland's own: its Lua config (0.56 onward), the `hl.*` names, its events and its JSON. A
//! release that changes one shows up as wrong data, not as a reason (STRUCTURE-AUDIT 2026-12-17
//! B3), so the version is read once at start (`check`), said once when it is not the one kestrel
//! is made for, and shown in `kestrel health`.

use std::sync::Mutex;

/// The Hyprland release kestrel is made and tested for (major, minor): its point releases are
/// the same to kestrel.
pub const MADE_FOR: (u32, u32) = (0, 57);

/// The last check's line for `kestrel health`.
static LINE: Mutex<Option<String>> = Mutex::new(None);

/// `version` ("0.57.2") judged: Ok when it is the release kestrel is made for, else why not.
pub fn judge(version: &str) -> Result<(), String> {
    let mut parts = version
        .trim_start_matches('v')
        .split('.')
        .map(|p| p.parse::<u32>().ok());
    let (Some(Some(major)), Some(Some(minor))) = (parts.next(), parts.next()) else {
        return Err(format!(
            "Hyprland's version \"{version}\" could not be read"
        ));
    };
    let made = format!("{}.{}", MADE_FOR.0, MADE_FOR.1);
    match (major, minor).cmp(&MADE_FOR) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Less => Err(format!(
            "Hyprland {version} is older than kestrel needs ({made}): update Hyprland"
        )),
        std::cmp::Ordering::Greater => Err(format!(
            "Hyprland {version} is newer than kestrel is made for ({made}): some of what kestrel \
             reads from it may be wrong until kestrel is updated"
        )),
    }
}

/// Reads Hyprland's version (off the UI thread) and judges it: Ok(version), or why it is not
/// the one kestrel is made for. `kestrel health` shows the result.
pub async fn check() -> Result<String, String> {
    let read = tokio::task::spawn_blocking(|| super::request_blocking("j/version"))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
        .and_then(|j| {
            serde_json::from_str::<serde_json::Value>(&j)
                .ok()
                .and_then(|v| Some(v.get("version")?.as_str()?.to_string()))
                .ok_or_else(|| "Hyprland did not say its version".to_string())
        });
    let r = read.and_then(|v| judge(&v).map(|()| v));
    let line = match &r {
        Ok(v) => format!(
            "Hyprland {v} (kestrel is made for {}.{})",
            MADE_FOR.0, MADE_FOR.1
        ),
        Err(why) => why.clone(),
    };
    if let Ok(mut l) = LINE.lock() {
        *l = Some(line);
    }
    r
}

/// The last check's line (`kestrel health`).
pub fn line() -> Option<String> {
    LINE.lock().ok().and_then(|l| l.clone())
}

#[cfg(test)]
mod tests {
    use super::judge;

    #[test]
    fn the_release_it_is_made_for_and_no_other() {
        assert!(judge("0.57.2").is_ok());
        assert!(judge("v0.57.0").is_ok());
        assert!(judge("0.56.1").unwrap_err().contains("older"));
        assert!(judge("0.58.0").unwrap_err().contains("newer"));
        assert!(judge("1.0").unwrap_err().contains("newer"));
        assert!(judge("git").unwrap_err().contains("could not be read"));
    }
}
