//! The system's questions, one panel: the password prompt for administrator rights (kestrel's
//! own polkit agent: what is asking, whose password, a password field, Cancel and
//! Authenticate; a wrong password asks again with one quiet line), and Bluetooth pairing
//! (kestrel's own BlueZ agent: confirm the code, type a PIN, or type a code on a keyboard),
//! and the keyring's (kestrel is GNOME Keyring's system prompter: unlock a keyring, choose a
//! new one's password, or confirm).
//! Opened by the agents; the keyboard goes straight to it.
//!
//! A self-contained component (its own state, messages and view, nothing of the shell's):
//! the prompt process (prompt.rs) shows it in a window of its own, so a shell that crashes or
//! freezes never takes a password, Wi-Fi or pairing question down with it.

use crate::services::{bluetooth, keyring, network, polkit};
use crate::theme::tok;
use crate::theme::{self, Scheme, text};
use crate::ui::Icon;

pub const WIDTH: f32 = crate::theme::tok::PANEL_M;

#[derive(Default)]
pub struct State {
    pub request: Option<polkit::Request>,
    password: String,
    /// The password was sent; waiting for polkit's answer.
    checking: bool,
    /// A Bluetooth pairing question (when there is no password request).
    pub bt: Option<bluetooth::Ask>,
    /// A Wi-Fi password NetworkManager needs (when nothing else is asked).
    pub wifi: Option<network::Ask>,
    /// A keyring's question (when nothing else is asked).
    pub keyring: Option<keyring::Prompt>,
    /// A new password typed again, to be sure of it.
    again: String,
    /// The keyring question's check box ("Automatically unlock…").
    choice: bool,
}

#[derive(Clone, Debug)]
pub enum Message {
    Password(String),
    Submit,
    Cancel,
    /// A new password typed again.
    Again(String),
    /// The keyring question's check box.
    Choice(bool),
}

/// What an update asks of the window holding the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Keep showing.
    Stay,
    /// The question is over: close the window.
    Close,
}

impl State {
    /// Nothing is being asked.
    pub fn is_empty(&self) -> bool {
        self.request.is_none()
            && self.bt.is_none()
            && wifi_id(self).is_none()
            && self.keyring.is_none()
    }

    /// A keyring's question arrived (or asks again, with why). False when something else is
    /// being asked: it is declined, and the app asks again when it needs the keyring.
    pub fn ask_keyring(&mut self, p: keyring::Prompt) -> bool {
        let same = self.keyring.as_ref().is_some_and(|k| k.id == p.id);
        if !same && (self.request.is_some() || self.bt.is_some() || wifi_id(self).is_some()) {
            keyring::answer(p.id, None);
            return false;
        }
        self.password.clear();
        self.again.clear();
        self.checking = false;
        self.choice = p.choice.as_ref().is_some_and(|c| c.1);
        self.keyring = Some(p);
        true
    }

    pub fn ended_keyring(&mut self, id: u64) -> Outcome {
        if self.keyring.as_ref().is_some_and(|k| k.id == id) {
            self.keyring = None;
            self.password.clear();
            self.again.clear();
            self.checking = false;
        }
        if self.is_empty() {
            Outcome::Close
        } else {
            Outcome::Stay
        }
    }

    /// A password request (or a retry) arrived: shown with an empty field.
    pub fn ask(&mut self, r: polkit::Request) {
        self.password.clear();
        self.checking = false;
        self.request = Some(r);
    }

    /// A pairing question arrived. False when an administrator password is being asked: the
    /// pairing is declined (it can be tried again).
    pub fn ask_bt(&mut self, a: bluetooth::Ask) -> bool {
        if self.request.is_some() {
            bluetooth::answer(a.id(), false);
            return false;
        }
        self.password.clear();
        self.bt = Some(a);
        true
    }

    /// A Wi-Fi password question arrived. False when something else is being asked: the
    /// network then fails with "Password needed" and can be joined again.
    pub fn ask_wifi(&mut self, a: network::Ask) -> bool {
        if self.request.is_some() || self.bt.is_some() {
            network::answer(a.id(), None);
            return false;
        }
        self.password.clear();
        self.wifi = Some(a);
        true
    }

    /// A question ended elsewhere (answered by the service, or it gave up): Close when nothing
    /// is left to ask.
    pub fn ended_wifi(&mut self, id: u64) -> Outcome {
        if wifi_id(self) == Some(id) {
            self.wifi = None;
        }
        if self.is_empty() {
            Outcome::Close
        } else {
            Outcome::Stay
        }
    }
    pub fn ended_bt(&mut self, id: u64) -> Outcome {
        if bt_id(self) == Some(id) {
            self.bt = None;
        }
        if self.is_empty() {
            Outcome::Close
        } else {
            Outcome::Stay
        }
    }
    pub fn ended_polkit(&mut self, cookie: &str) -> Outcome {
        if self.request.as_ref().is_some_and(|r| r.cookie == cookie) {
            self.request = None;
        }
        if self.is_empty() {
            Outcome::Close
        } else {
            Outcome::Stay
        }
    }

    pub fn update(&mut self, m: Message) -> Outcome {
        let st = self;
        if st.request.is_none()
            && st.bt.is_none()
            && wifi_id(st).is_none()
            && let Some(k) = st.keyring.clone()
        {
            match m {
                Message::Password(p) => st.password = p,
                Message::Again(p) => st.again = p,
                Message::Choice(on) => st.choice = on,
                Message::Submit if keyring_ready(st, &k) && !st.checking => {
                    keyring::answer(
                        k.id,
                        Some(keyring::Reply {
                            password: std::mem::take(&mut st.password),
                            choice: st.choice,
                        }),
                    );
                    st.again.clear();
                    // The keyring says when it is over (it may ask again: a wrong password).
                    st.checking = true;
                    return Outcome::Stay;
                }
                Message::Submit => {}
                Message::Cancel => {
                    keyring::answer(k.id, None);
                    st.keyring = None;
                    st.password.clear();
                    st.again.clear();
                    return if st.is_empty() {
                        Outcome::Close
                    } else {
                        Outcome::Stay
                    };
                }
            }
            return Outcome::Stay;
        }
        if st.request.is_none()
            && st.bt.is_none()
            && let Some(id) = wifi_id(st)
        {
            match m {
                Message::Password(p) => st.password = p,
                // WPA passwords are 8 to 63 characters: shorter is never sent.
                Message::Submit if st.password.chars().count() >= 8 => {
                    network::answer(id, Some(std::mem::take(&mut st.password)));
                    st.wifi = None;
                    return Outcome::Close;
                }
                Message::Submit | Message::Again(_) | Message::Choice(_) => {}
                Message::Cancel => {
                    network::answer(id, None);
                    st.wifi = None;
                    return Outcome::Close;
                }
            }
            return Outcome::Stay;
        }
        if st.request.is_none()
            && let Some(a) = st.bt.clone()
        {
            match (m, a) {
                (Message::Password(p), _) => st.password = p,
                (Message::Submit, bluetooth::Ask::Confirm { id, .. }) => {
                    bluetooth::answer(id, true);
                    st.bt = None;
                    return Outcome::Close;
                }
                (Message::Submit, bluetooth::Ask::Pin { id, .. }) if !st.password.is_empty() => {
                    bluetooth::answer_pin(id, std::mem::take(&mut st.password));
                    st.bt = None;
                    return Outcome::Close;
                }
                (Message::Cancel, a) => {
                    bluetooth::answer(a.id(), false);
                    st.bt = None;
                    return Outcome::Close;
                }
                _ => {}
            }
            return Outcome::Stay;
        }
        match m {
            Message::Password(p) => st.password = p,
            Message::Again(_) | Message::Choice(_) => {}
            Message::Submit => {
                if let Some(r) = &st.request
                    && !st.password.is_empty()
                    && !st.checking
                {
                    st.checking = true;
                    polkit::respond(&r.cookie, std::mem::take(&mut st.password));
                }
            }
            Message::Cancel => {
                if let Some(r) = st.request.take() {
                    polkit::cancel(&r.cookie);
                }
                return Outcome::Close;
            }
        }
        Outcome::Stay
    }

    /// The window closed without an answer: every question asked is declined.
    pub fn closed(&mut self) {
        if let Some(r) = self.request.take() {
            polkit::cancel(&r.cookie);
        }
        if let Some(id) = bt_id(self) {
            bluetooth::answer(id, false);
        }
        self.bt = None;
        if let Some(id) = wifi_id(self) {
            network::answer(id, None);
        }
        self.wifi = None;
        if let Some(k) = self.keyring.take() {
            keyring::answer(k.id, None);
        }
        self.password.clear();
        self.again.clear();
    }
}

/// The Wi-Fi question's id, if one is shown.
pub fn wifi_id(st: &State) -> Option<u64> {
    match st.wifi.as_ref()? {
        network::Ask::Password { id, .. } => Some(*id),
        network::Ask::Done(_) => None,
    }
}

/// The pairing question's id, if one is shown.
pub fn bt_id(st: &State) -> Option<u64> {
    match st.bt.as_ref()? {
        bluetooth::Ask::Confirm { id, .. }
        | bluetooth::Ask::Pin { id, .. }
        | bluetooth::Ask::Show { id, .. } => Some(*id),
        bluetooth::Ask::Done(_) => None,
    }
}

/// Whether the keyring's question can be answered: a password typed (a new one, twice the
/// same), or a yes/no.
fn keyring_ready(st: &State, k: &keyring::Prompt) -> bool {
    match k.kind {
        Some(keyring::Kind::Password) if k.new_password => {
            !st.password.is_empty() && st.password == st.again
        }
        Some(keyring::Kind::Password) => !st.password.is_empty(),
        _ => true,
    }
}

// --- On kestrel's own core ---------------------------------------------------------------------

/// The prompt on kestrel's own core: the same four questions as `view`. Its presses come out
/// as the shell's `Panel(Auth(..))` messages; the prompt process takes them as its own. The
/// keyboard starts in the first field.
pub fn core_view(st: &State, s: Scheme) -> crate::ui::core::View {
    use crate::ui::core::section;
    use kestrel_ui::col;
    let parts = match (&st.request, &st.bt, &st.wifi, &st.keyring) {
        (Some(r), _, _, _) => polkit_core(st, r, s),
        (None, Some(a), _, _) => bt_core(st, a, s),
        (None, None, Some(network::Ask::Password { ssid, wrong, .. }), _) => {
            wifi_core(st, ssid, *wrong, s)
        }
        (None, None, _, Some(kp)) => keyring_core(st, kp, s),
        _ => Vec::new(),
    };
    col()
        .w_full()
        .padding(tok::XXL, tok::XXL)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, &key)))
}

fn to_app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Auth(m))
}

/// The round mark and the titles at a prompt's top.
fn head_core(s: Scheme, i: Icon, title: String, sub: Option<String>) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{col, el, row};
    let mut words =
        col()
            .gap(tok::XXS)
            .child(k::label_w(title, text::BODY, s.ink, theme::SEMIBOLD));
    if let Some(sub) = sub {
        words = words.child(k::label(sub, text::SMALL, s.ink_dim));
    }
    row()
        .w_full()
        .gap(tok::L)
        .center_cross()
        .child(
            el().size(40.0, 40.0)
                .center()
                .radius(tok::FULL)
                .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG * s.opacity)))
                .child(k::icon(i, tok::ICON_L, s.ink)),
        )
        .child(words)
}

/// Cancel and the primary button (`ui::button`: its disabled look while not ready).
fn buttons_core(s: Scheme, cancel: &str, primary: Option<(&str, bool)>) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{el, row};
    let mut r = row()
        .w_full()
        .gap(tok::M)
        .center_cross()
        .child(el().grow())
        .child(
            k::pill(
                s,
                k::label_w(cancel.to_string(), text::SMALL, s.ink, theme::MEDIUM),
                Kind::Tonal,
            )
            .on_press(send(to_app(Message::Cancel))),
        );
    if let Some((words, ready)) = primary {
        let label = k::label_w(
            words.to_string(),
            text::SMALL,
            if ready {
                s.on_accent
            } else {
                s.ink.scale_alpha(tok::DISABLED * s.opacity)
            },
            theme::SEMIBOLD,
        );
        r = r.child(if ready {
            k::pill(s, label, Kind::Primary).on_press(send(to_app(Message::Submit)))
        } else {
            k::pill(s, label, Kind::Still).fill(rgba(
                s.ink.scale_alpha(crate::ui::DISABLED_FILL * s.opacity),
            ))
        });
    }
    r
}

/// A password field (dots), its text `Password`, Enter submits; the first takes the keyboard.
fn secret_core(
    s: Scheme,
    hint: &str,
    v: &str,
    on: fn(String) -> Message,
    first: bool,
) -> crate::ui::core::View {
    crate::ui::core::input(
        s,
        hint,
        v,
        true,
        move |o, p| o.messages.push(to_app(on(p))),
        Some(to_app(Message::Submit)),
        first,
    )
}

fn polkit_core(st: &State, r: &polkit::Request, s: Scheme) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core as k;
    let mut parts = vec![
        (
            "head".to_string(),
            head_core(
                s,
                Icon::Lock,
                "Authentication required".into(),
                Some(format!("Password for {}", r.user)),
            ),
        ),
        (
            "message".to_string(),
            k::paragraph(
                r.message.clone(),
                text::BODY,
                s.ink,
                WIDTH - 2.0 * tok::XXL,
                1.35,
            ),
        ),
        (
            "field".to_string(),
            secret_core(s, "Password", &st.password, Message::Password, true),
        ),
    ];
    if r.retry && !st.checking {
        parts.push((
            "wrong".into(),
            k::label("That password was not right", text::SMALL, s.bad),
        ));
    }
    parts.push((
        "buttons".into(),
        buttons_core(
            s,
            "Cancel",
            Some((
                if st.checking {
                    "Checking…"
                } else {
                    "Authenticate"
                },
                !st.password.is_empty() && !st.checking,
            )),
        ),
    ));
    parts
}

fn bt_core(st: &State, a: &bluetooth::Ask, s: Scheme) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core as k;
    let (title, code, pin, primary): (String, Option<&str>, bool, Option<&str>) = match a {
        bluetooth::Ask::Confirm { device, code, .. } => (
            format!("Pair with {device}?"),
            code.as_deref(),
            false,
            Some("Pair"),
        ),
        bluetooth::Ask::Pin { device, .. } => {
            (format!("PIN for {device}"), None, true, Some("Pair"))
        }
        bluetooth::Ask::Show { device, code, .. } => (
            format!("Type this on {device}"),
            Some(code.as_str()),
            false,
            None,
        ),
        bluetooth::Ask::Done(_) => return Vec::new(),
    };
    let mut parts = vec![(
        "head".to_string(),
        head_core(s, Icon::Bluetooth, title, None),
    )];
    if let Some(c) = code {
        // The code as it reads on the device: digits spaced, large.
        let spaced = c
            .chars()
            .map(|ch| format!("{ch} "))
            .collect::<String>()
            .trim_end()
            .to_string();
        parts.push((
            "code".into(),
            kestrel_ui::row()
                .w_full()
                .padding(tok::NONE, tok::S)
                .center()
                .child(k::label_w(spaced, text::DISPLAY, s.ink, theme::SEMIBOLD)),
        ));
    }
    if pin {
        parts.push((
            "pin".into(),
            k::input(
                s,
                "PIN",
                &st.password,
                false,
                |o, p| o.messages.push(to_app(Message::Password(p))),
                Some(to_app(Message::Submit)),
                true,
            ),
        ));
    }
    parts.push((
        "buttons".into(),
        buttons_core(
            s,
            if primary.is_some() { "Cancel" } else { "Done" },
            primary.map(|p| (p, !pin || !st.password.is_empty())),
        ),
    ));
    parts
}

fn wifi_core(
    st: &State,
    ssid: &str,
    wrong: bool,
    s: Scheme,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core as k;
    let mut parts = vec![
        (
            "head".to_string(),
            head_core(
                s,
                Icon::Wifi,
                ssid.to_string(),
                Some("Wi-Fi password".into()),
            ),
        ),
        (
            "field".to_string(),
            secret_core(s, "Password", &st.password, Message::Password, true),
        ),
    ];
    if wrong {
        parts.push((
            "wrong".into(),
            k::label("The saved password did not work", text::SMALL, s.bad),
        ));
    }
    parts.push((
        "buttons".into(),
        buttons_core(
            s,
            "Cancel",
            Some(("Join", st.password.chars().count() >= 8)),
        ),
    ));
    parts
}

fn keyring_core(
    st: &State,
    kp: &keyring::Prompt,
    s: Scheme,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{el, row};
    let heading = [&kp.message, &kp.title]
        .into_iter()
        .find(|t| !t.is_empty())
        .map_or("Keyring", |t| t.as_str())
        .to_string();
    let sub = (!kp.title.is_empty() && kp.title != heading).then(|| kp.title.clone());
    let mut parts = vec![("head".to_string(), head_core(s, Icon::Lock, heading, sub))];
    if !kp.description.is_empty() {
        parts.push((
            "description".into(),
            k::paragraph(
                kp.description.clone(),
                text::BODY,
                s.ink,
                WIDTH - 2.0 * tok::XXL,
                1.35,
            ),
        ));
    }
    let ready = keyring_ready(st, kp) && !st.checking;
    if kp.kind == Some(keyring::Kind::Password) {
        parts.push((
            "field".into(),
            secret_core(s, "Password", &st.password, Message::Password, true),
        ));
        if kp.new_password {
            parts.push((
                "again".into(),
                secret_core(s, "Password again", &st.again, Message::Again, false),
            ));
            if !st.again.is_empty() && st.again != st.password {
                parts.push((
                    "differ".into(),
                    k::label("The passwords are not the same", text::SMALL, s.bad),
                ));
            }
        }
    }
    if !kp.warning.is_empty() {
        parts.push((
            "warning".into(),
            k::label(kp.warning.clone(), text::SMALL, s.bad),
        ));
    }
    if let Some((what, _)) = &kp.choice {
        parts.push((
            "choice".into(),
            row()
                .w_full()
                .gap(tok::L)
                .center_cross()
                .child(el().grow().child(k::paragraph(
                    what.clone(),
                    text::SMALL,
                    s.ink_dim,
                    // Wrapped beside its switch (on one line it pushed the switch out).
                    WIDTH - 2.0 * tok::XXL - 36.0 - tok::L,
                    1.3,
                )))
                .child(k::switch(
                    s,
                    st.choice,
                    "choice",
                    send(to_app(Message::Choice(!st.choice))),
                )),
        ));
    }
    let or = |t: &str, d: &str| {
        if t.is_empty() {
            d.to_string()
        } else {
            t.to_string()
        }
    };
    let cont = if st.checking {
        "Checking…".to_string()
    } else {
        or(&kp.continue_label, "Continue")
    };
    parts.push((
        "buttons".into(),
        buttons_core(s, &or(&kp.cancel_label, "Cancel"), Some((&cont, ready))),
    ));
    parts
}

/// A made-up question for screen tests (devtools builds only): the shell's `preview` command
/// and the prompt process's `KESTREL_PREVIEW`. polkit only asks the live session (and a local
/// rule may let it through without asking), so the real ones cannot be called up at will.
#[cfg(feature = "devtools")]
pub enum Preview {
    Polkit(polkit::Request),
    Wifi(network::Ask),
    Bt(bluetooth::Ask),
    Keyring(keyring::Prompt),
}

#[cfg(feature = "devtools")]
pub fn preview(which: &str) -> Option<Preview> {
    use bluetooth::Ask as Bt;
    use network::Ask as Net;
    let req = |retry| polkit::Request {
        cookie: "kestrel-preview".into(),
        message: "Authentication is required to install packages".into(),
        action: "org.archlinux.pkexec.pacman".into(),
        user: "user".into(),
        retry,
    };
    let id = 0xfeed;
    Some(match which {
        "password" => Preview::Polkit(req(false)),
        "password-wrong" => Preview::Polkit(req(true)),
        "wifi" | "wifi-wrong" => Preview::Wifi(Net::Password {
            id,
            ssid: "Home Wi-Fi".into(),
            wrong: which == "wifi-wrong",
        }),
        "pair-confirm" => Preview::Bt(Bt::Confirm {
            id,
            device: "AirPods".into(),
            code: Some("482913".into()),
        }),
        "pair-pin" => Preview::Bt(Bt::Pin {
            id,
            device: "Keychron K2".into(),
        }),
        "pair-show" => Preview::Bt(Bt::Show {
            id,
            device: "Keychron K2".into(),
            code: "771204".into(),
        }),
        // GNOME Keyring's own words for the login keyring (and a new keyring's, with its
        // check box).
        "keyring" | "keyring-wrong" => Preview::Keyring(keyring::Prompt {
            id,
            kind: Some(keyring::Kind::Password),
            title: "Unlock Login Keyring".into(),
            message: "Authentication required".into(),
            description: "The login keyring did not get unlocked when you logged into your \
                          computer."
                .into(),
            warning: if which == "keyring-wrong" {
                "The unlock password was incorrect".into()
            } else {
                String::new()
            },
            continue_label: "Unlock".into(),
            ..Default::default()
        }),
        "keyring-new" => Preview::Keyring(keyring::Prompt {
            id,
            kind: Some(keyring::Kind::Password),
            title: "New Keyring Password".into(),
            message: "Choose password for new keyring".into(),
            description: "An application wants to create a new keyring called “Default \
                          keyring”. Choose the password you want to use for it."
                .into(),
            new_password: true,
            choice: Some((
                "Automatically unlock this keyring whenever I’m logged in".into(),
                true,
            )),
            continue_label: "Continue".into(),
            ..Default::default()
        }),
        _ => return None,
    })
}
