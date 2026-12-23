//! A row's real shortcut (U1): the user's own Hyprland bind that does what the row does, read
//! from the user's config (`keymap`): a bind running `kestrel-msg <the row's command>`, a bind
//! starting the row's app, or Hyprland's own dispatcher for a window's action (Super+Q for
//! Close). Drawn at the row's right in place of its Alt+N, and beside the action in the menu
//! and the detail: the shortcut learned from the path already taken, with no hint text.

use super::*;
use crate::keymap::{Bind, Run};

/// The keys of the bind that does what `e` does, if the user has one.
pub(super) fn of<'b>(e: &Entry<'_>, binds: &'b [Bind]) -> Option<&'b [String]> {
    use crate::api::Command as Api;
    let api: Option<Api> = match e {
        Entry::Command(c @ Command::Open(_)) => c
            .panel()
            .and_then(crate::panels::registry::named)
            .map(Api::Toggle),
        Entry::Verb(v) => Some((v.command)()),
        Entry::Setting(p) => Some(Api::Settings(Some(*p))),
        Entry::Switch(Switch::GameMode) => Some(Api::GameMode),
        Entry::Back(_) => Some(Api::Back),
        Entry::Stack(_) => Some(Api::Paste(crate::api::Paste::Next)),
        Entry::Clock(a) => Some(Api::Clock(a.clone())),
        _ => None,
    };
    if let Some(api) = api {
        return binds
            .iter()
            .find(|b| crate::keymap::command(&b.run).as_ref() == Some(&api))
            .map(|b| b.keys.as_slice());
    }
    match e {
        // `kestrel app <id>`, or a bind starting its program.
        Entry::App(a) => {
            let app = Api::App(a.id.clone());
            let program = program(&a.exec);
            binds
                .iter()
                .find(|b| {
                    crate::keymap::command(&b.run).as_ref() == Some(&app)
                        || matches!(&b.run, Run::Exec(line)
                            if program.is_some() && super::shortcuts::program(line) == program)
                })
                .map(|b| b.keys.as_slice())
        }
        // One table for Command and the overview (`window_menu::Do::keys`).
        Entry::WindowDo(_, d) => d.keys(binds),
        _ => None,
    }
}

/// A command line's program: its first word that is no variable or `env`, its folder taken
/// off ("brave-origin --profile-directory=…" is "brave-origin").
pub(super) fn program(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|w| !w.contains('=') && *w != "env")
        .map(|w| w.rsplit('/').next().unwrap_or(w).to_string())
}

/// The binds, read off the UI thread (`keymap::read`); a config that can't be read is said in
/// the journal and shows no shortcuts (it is no failure of a search).
pub(super) fn read() -> Task<Message> {
    Task::perform(
        super::super::blocking("Reading the key bindings", crate::keymap::read),
        |r| match r.and_then(|r| r) {
            Ok(b) => Message::Binds(std::sync::Arc::new(b)),
            Err(why) => {
                log::warn!("launcher: no shortcuts shown: {why}");
                Message::Binds(std::sync::Arc::new(Vec::new()))
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_finds_the_bind_that_does_what_it_does() {
        let binds = vec![
            Bind {
                keys: vec!["Super".into(), "V".into()],
                run: Run::Exec("kestrel-msg toggle clipboard".into()),
            },
            Bind {
                keys: vec!["Super".into(), "Q".into()],
                run: Run::Dispatch("window.close".into(), None),
            },
            Bind {
                keys: vec!["Super".into(), "W".into()],
                run: Run::Exec("brave-origin --profile-directory=\"Profile 1\"".into()),
            },
        ];
        // The panel row "Clipboard" runs `toggle clipboard`.
        let i = (0..PANELS.len())
            .find(|i| PANELS[*i].0 == "clipboard")
            .unwrap();
        assert_eq!(
            of(&Entry::Command(Command::Open(i)), &binds),
            Some(&binds[0].keys[..])
        );
        let w = crate::services::hyprland::Window::default();
        assert_eq!(
            of(
                &Entry::WindowDo(&w, crate::panels::window_menu::Do::Close),
                &binds
            ),
            Some(&binds[1].keys[..])
        );
        let mut brave = apps::App {
            id: "brave-origin.desktop".into(),
            name: "Brave".into(),
            generic: String::new(),
            comment: String::new(),
            icon: String::new(),
            exec: "/usr/bin/brave-origin %U".into(),
            keywords: String::new(),
            terminal: false,
            wm_class: String::new(),
            mime: String::new(),
            actions: Vec::new(),
            categories: String::new(),
        };
        assert_eq!(of(&Entry::App(&brave), &binds), Some(&binds[2].keys[..]));
        brave.exec = "firefox".into();
        assert_eq!(of(&Entry::App(&brave), &binds), None);
    }
}
