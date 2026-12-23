//! Screenshots and colours apps ask for, as the desktop portal's Screenshot backend
//! (`org.freedesktop.impl.portal.Screenshot`, version 2; served by crate::portal): an image
//! editor's "Screenshot", an app's "pick a colour from the screen". The shell answers with its
//! own region picker and colour loupe, as GNOME's and KDE's portals answer with their shells'
//! own tools (before, xdg-desktop-portal-hyprland ran slurp, grim and hyprpicker for them).
//!
//! - `Screenshot`: `interactive` → a part of the screen chosen in kestrel's picker; otherwise
//!   the whole screen with the focus. Saved as a file, answered with its `uri`.
//! - `PickColor`: kestrel's colour loupe, answered with `color` as `(ddd)`, each 0 to 1.
//!
//! The call waits until the shell answers (or the app takes the request back through its
//! Request object's `Close`). Responses as the portal spec has them: 0 done, 1 cancelled,
//! 2 failed.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use tokio::sync::{mpsc, oneshot};
use zbus::interface;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

/// What an app wants from the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// The whole screen, at once.
    Screen,
    /// A part of the screen, chosen in the picker.
    Area,
    /// The colour of one pixel, chosen with the loupe.
    Colour,
}

/// A question for the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: u64,
    pub want: Want,
}

/// What the portal hands the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Ask(Ask),
    /// The app took question `id` back (`Request.Close`): a picker open for it goes.
    Gone(u64),
}

/// The shell's answer to a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Cancel,
    /// The picture could not be taken or saved (said in the shell's log).
    Failed,
    /// The picture, saved there.
    Saved(PathBuf),
    /// The pixel's colour, 8-bit sRGB.
    Colour([u8; 3]),
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static WAITING: LazyLock<Mutex<HashMap<u64, oneshot::Sender<Answer>>>> =
    LazyLock::new(Default::default);

/// Answers question `id`; the first answer counts (a later one, such as the cancel a closing
/// picker sends, finds nobody waiting).
pub fn answer(id: u64, a: Answer) {
    if let Some(tx) = WAITING.lock().ok().and_then(|mut w| w.remove(&id)) {
        let _ = tx.send(a);
    }
}

/// Whether question `id` still waits for its answer: false once answered or taken back by the
/// app (`Close`). Work for a question asked earlier (a picker about to open, a picture about
/// to be saved) asks first, so nothing is done for a request nobody waits on.
pub fn waiting(id: u64) -> bool {
    WAITING.lock().is_ok_and(|w| w.contains_key(&id))
}

/// The response and results the portal spec asks for, for `a`.
fn reply(a: Answer) -> (u32, HashMap<String, OwnedValue>) {
    let mut out = HashMap::new();
    let mut put = |k: &str, v: Value<'_>| {
        if let Ok(v) = OwnedValue::try_from(v) {
            out.insert(k.to_string(), v);
        }
    };
    let code = match a {
        Answer::Cancel => 1,
        Answer::Failed => 2,
        Answer::Saved(p) => {
            put("uri", Value::from(crate::filechooser::uri(&p)));
            0
        }
        Answer::Colour(rgb) => {
            put("color", Value::from(unit(rgb)));
            0
        }
    };
    (code, out)
}

/// An 8-bit colour as the portal writes it: each channel from 0 to 1.
fn unit([r, g, b]: [u8; 3]) -> (f64, f64, f64) {
    let f = |c: u8| f64::from(c) / 255.0;
    (f(r), f(g), f(b))
}

/// The request's own object (`org.freedesktop.impl.portal.Request`), at the handle the portal
/// gave: its `Close` cancels the question and takes the picker away.
struct Handle {
    id: u64,
    tx: mpsc::UnboundedSender<Event>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Handle {
    fn close(&self) {
        answer(self.id, Answer::Cancel);
        let _ = self.tx.send(Event::Gone(self.id));
    }
}

/// The Screenshot interface; its questions go to `tx` (served by crate::portal).
pub(crate) struct Shooter {
    tx: mpsc::UnboundedSender<Event>,
}

impl Shooter {
    pub(crate) fn new(tx: mpsc::UnboundedSender<Event>) -> Self {
        Self { tx }
    }

    async fn ask(
        &self,
        server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        want: Want,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut w) = WAITING.lock() {
            w.insert(id, tx);
        }
        // The request's own object, for its Close; gone again with the answer.
        let served = server
            .at(
                &handle,
                Handle {
                    id,
                    tx: self.tx.clone(),
                },
            )
            .await
            .unwrap_or(false);
        if self.tx.send(Event::Ask(Ask { id, want })).is_err() {
            answer(id, Answer::Cancel);
        }
        let got = rx.await.unwrap_or(Answer::Cancel);
        if served {
            let _ = server.remove::<Handle, _>(&handle).await;
        }
        reply(got)
    }
}

#[interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Shooter {
    #[zbus(property)]
    fn version(&self) -> u32 {
        2
    }

    async fn screenshot(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let interactive = options
            .get("interactive")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(false);
        let want = if interactive {
            Want::Area
        } else {
            Want::Screen
        };
        self.ask(server, handle, want).await
    }

    async fn pick_color(
        &self,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        handle: OwnedObjectPath,
        _app_id: String,
        _parent_window: String,
        _options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.ask(server, handle, Want::Colour).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_out_from_0_to_1() {
        assert_eq!(unit([0, 255, 51]), (0.0, 1.0, 0.2));
        let (code, out) = reply(Answer::Colour([255, 0, 0]));
        assert_eq!(code, 0);
        let c: (f64, f64, f64) = out["color"].clone().try_into().unwrap();
        assert_eq!(c, (1.0, 0.0, 0.0));
    }

    #[test]
    fn answers_follow_the_spec() {
        let (code, out) = reply(Answer::Saved("/tmp/a b.png".into()));
        assert_eq!(code, 0);
        let uri: String = out["uri"].clone().try_into().unwrap();
        assert_eq!(uri, "file:///tmp/a%20b.png");
        assert_eq!(reply(Answer::Cancel), (1, HashMap::new()));
        assert_eq!(reply(Answer::Failed), (2, HashMap::new()));
    }
}
