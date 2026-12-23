//! Activation tokens (xdg-activation-v1) for apps started or woken on the user's behalf: an
//! app started with one (`systemd::launch`), or handed one before a D-Bus call wakes it
//! (a notification's action, a tray icon's click), takes the focus when its window comes; one
//! started without cannot take it. The process's Wayland loop asks the compositor for them and
//! provides them here (`provide`, at its start: kestrel-runtime's `activation::token`); a
//! process without one (the command line, a helper) has none to give.

use futures::future::BoxFuture;

/// Where tokens come from in this process.
pub type Source = fn() -> BoxFuture<'static, Option<String>>;

static SOURCE: std::sync::OnceLock<Source> = std::sync::OnceLock::new();

/// Tokens come from `source` from now on (set once, by the process's Wayland loop).
pub fn provide(source: Source) {
    let _ = SOURCE.set(source);
}

/// A token for what is being started or woken now, if the user just asked for it (pressed a
/// key or a button on one of the shell's surfaces) and the compositor gave one.
pub async fn token() -> Option<String> {
    match SOURCE.get() {
        Some(source) => source().await,
        None => None,
    }
}
