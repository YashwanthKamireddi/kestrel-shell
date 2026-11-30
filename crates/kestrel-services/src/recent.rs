//! Files used lately: the desktop's recently-used list (`$XDG_DATA_HOME/recently-used.xbel`),
//! which GTK apps, KDE's portal and file dialogs all add to. No change signal is watched: it is
//! read when something shows it.

use std::path::PathBuf;

/// The list's file.
pub fn file() -> PathBuf {
    crate::xdg::data_home().join("recently-used.xbel")
}

/// The local files on the list, the most recently used first (by when each was last used or
/// changed in the list), each once, only those still there. Blocking (the list can hold
/// hundreds and each file is looked at): for a background thread.
pub fn files() -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(file()) else {
        return Vec::new();
    };
    parse(&text).into_iter().filter(|p| p.is_file()).collect()
}

/// The local files a list names, newest first, each once.
fn parse(text: &str) -> Vec<PathBuf> {
    let attr = |b: &str, name: &str| -> Option<String> {
        let rest = b.split(&format!("{name}=\"")).nth(1)?;
        Some(rest.split('"').next()?.to_string())
    };
    let mut found: Vec<(String, PathBuf)> = text
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            // Only the bookmark's own tag (its applications carry stamps of their own).
            let tag = b.split('>').next()?;
            let href = attr(tag, "href")?;
            let path = PathBuf::from(crate::open::percent_decode(href.strip_prefix("file://")?));
            // The stamps are all written the same way (ISO 8601 in UTC), so they sort as text.
            let when = [
                attr(tag, "visited"),
                attr(tag, "modified"),
                attr(tag, "added"),
            ]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or_default();
            Some((when, path))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn newest_first_local_files_only_each_once() {
        let text = r#"<?xml version="1.0"?><xbel version="1.0">
  <bookmark href="file:///home/u/a%20b.pdf" added="2026-10-07T11:53:54Z" modified="2026-11-09T02:19:25Z" visited="2026-11-09T02:19:25Z">
    <info><metadata><bookmark:application name="x" modified="2027-01-01T00:00:00Z"/></metadata></info>
  </bookmark>
  <bookmark href="https://example.com/" added="2026-11-20T00:00:00Z" modified="2026-11-20T00:00:00Z" visited="2026-11-20T00:00:00Z"></bookmark>
  <bookmark href="file:///home/u/new.txt" added="2026-11-10T00:00:00Z" modified="2026-11-10T00:00:00Z" visited="2026-11-10T00:00:00Z"></bookmark>
  <bookmark href="file:///home/u/old.txt" added="2026-01-01T00:00:00Z"></bookmark>
</xbel>"#;
        let v = super::parse(text);
        let names: Vec<String> = v.iter().map(|p| p.display().to_string()).collect();
        assert_eq!(
            names,
            ["/home/u/new.txt", "/home/u/a b.pdf", "/home/u/old.txt"]
        );
    }
}
