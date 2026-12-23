//! The surface registry (docs/ARCHITECTURE-FRONTEND-2026-12-15.md §1.1): one entry per
//! surface, saying once where it stands, what it is made of, whether it is private, how it
//! takes the keyboard, whether a click outside closes it and how wide it is; the ranks of what
//! shows beside it (banners, the island's card and pop-up, the shortcuts strip); and the routes
//! (a surface on a page or in a scope) the bar's items and the released names lead to.
//! Placement, the keyboard, the private layer and closing are read from here by one engine
//! (`app::surfaces`, `app::panel_flow`, `render::panels`), never written per surface: GNOME's
//! panel menus are declared to their `PopupMenuManager` the same way (popupMenu.js:1513).

use super::{PanelKind, auth, capture, command, desk, files, markup, open_with};
use super::{overview, share, tray, wallpaper};
pub use crate::api::names::{Route, named};
use crate::theme::tok;

/// What a surface is, declared once.
pub struct Spec {
    pub kind: PanelKind,
    pub place: Place,
    pub material: Material,
    pub private: Private,
    pub keyboard: Keyboard,
    /// A click outside leaves it open: an app's file dialog, as GTK's and macOS's are modal (a
    /// stray click cancelled a half-typed Save), and the screenshot editor (a stray click would
    /// lose its marks). Esc and Cancel still close it.
    pub modal: bool,
    pub size: Sizes,
    /// Its one way back (`panels::back`) when it has levels on a back stack (`ui::nav::Stack`):
    /// one level popped, with what that shows; None at its root, where Esc closes it. Esc, the
    /// head's ←, the ← key and Backspace on an empty query all come here. None: no levels.
    pub back: Option<Back>,
}

/// A panel's one way back (`Spec::back`), on its own state with what it may see.
pub type Back = fn(&mut super::State, &super::cx::Cx<'_>) -> Option<Backed>;

/// What a panel's way back did: went back a level itself, or asks for its message (the Desk's
/// own Back, which its update carries out with its pages).
pub enum Backed {
    Done,
    Then(Box<super::Message>),
}

/// Where a surface stands on its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Hung from the bar (`shell::hang`, joined to it in the full style) under the item it
    /// was opened from. From a key: under the item that opens it when that is in the bar (the
    /// system pop-up under its dial: `modules::Info::opens`), else from its home.
    Hung(Home),
    /// In the middle of the screen, a little above centre (`SHEET_ABOVE`): Command, centred as
    /// every OS's search is, so where it came from is never a question (DESIGN-v2 §2.3).
    Centred,
    /// In the middle of the screen, under the bar: the markup editor.
    Middle,
    /// Under the bar, across the screen's middle: the password prompt.
    UnderBar,
    /// Over the whole screen, the bar included: the region picker.
    Screen,
}

/// Where a hung surface a key opens drops from when no item of its own is in the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    /// The bar's middle: the sheets of the screen's middle (the wallpapers, the shortcuts, the
    /// overview, files, capture).
    Middle,
    /// The bar's right end: the Desk (DESIGN-v2 §2.3) and the status' panels.
    End,
}

impl Home {
    /// Its point on a screen `width` wide.
    pub fn x(self, width: f32) -> f32 {
        match self {
            Home::Middle => width / 2.0,
            Home::End => width,
        }
    }
}

/// What its card is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    /// The shell's material with the panels' corners (`R_PANEL`); a hung one's corners and join
    /// are `shell::hang`'s.
    Panel,
    /// The hairline sheet's corners (`R_SHEET`): Command and the password prompt.
    Sheet,
    /// No card at all (its picture is all of it): the screen picker.
    Clear,
}

impl Material {
    /// The corners of a card of this material that does not hang.
    pub fn radius(self) -> f32 {
        match self {
            Material::Panel => tok::R_PANEL(),
            Material::Sheet => tok::R_SHEET(),
            Material::Clear => tok::NONE,
        }
    }
}

/// Whether it shows what must never reach a screen share or a screenshot; its surface is then
/// on the private namespace (`services::hyprland::PRIVATE_LAYER`).
#[derive(Clone, Copy)]
pub enum Private {
    Never,
    /// Command (what the user types, the user's clipboard history, the user's files), the password prompt.
    Always,
    /// While what it shows now is (the Desk asking for or showing a network's password, the
    /// region picker over a picture of a private surface).
    While(fn(&super::State, &super::cx::Cx<'_>) -> bool),
}

/// How it takes the keyboard.
#[derive(Clone, Copy)]
pub struct Keyboard {
    pub take: Take,
    /// The keyboard on its first text field (typing searches at once), else its first button
    /// (a list a choice is made from: Enter takes the suggested one), as it appears.
    pub starts_focused: bool,
    /// It handles its keys itself (`render::input`): the wallpaper grid and the overview move
    /// their own mark with the arrows and take Enter; only Escape stays with the core.
    pub owns_keys: bool,
}

/// When it takes the keyboard from the app in use. Taking it makes that app lose focus (it
/// greys out), so a surface takes it at once only when it is for typing or a question answered
/// with the keys (Esc and the arrows expected there), or was opened from a key; opened with the
/// mouse, it is on demand: the app keeps the keyboard until the user clicks into the surface.
#[derive(Clone, Copy)]
pub enum Take {
    OnDemand,
    Always,
    /// While it waits for typing (the Desk's Wi-Fi password, its notifications' search).
    While(fn(&super::State, &super::cx::Cx<'_>) -> bool),
}

/// How big it is.
#[derive(Clone, Copy)]
pub struct Sizes {
    /// Its width token: what its view is laid out and measured at.
    pub width: fn() -> f32,
    /// Its width on screen when that follows what it shows (the overview's cards, a share's
    /// windows, the shortcuts' room, the editor's picture); else `width`.
    pub width_now: Option<fn(&super::State, &super::cx::Cx<'_>) -> f32>,
    /// Its height when that is not its view's measure: the editor's, its picture's.
    pub height: Option<fn(&super::State, &super::cx::Cx<'_>) -> Option<f32>>,
}

const ON_DEMAND: Keyboard = Keyboard {
    take: Take::OnDemand,
    starts_focused: false,
    owns_keys: false,
};

/// A sheet for typing: it takes the keyboard, in its field.
const TYPING: Keyboard = Keyboard {
    take: Take::Always,
    starts_focused: true,
    owns_keys: false,
};

const fn fixed(width: fn() -> f32) -> Sizes {
    Sizes {
        width,
        width_now: None,
        height: None,
    }
}

/// Every surface, in `PanelKind`'s order (checked below: `of` indexes it).
#[rustfmt::skip]
const SPECS: [Spec; 14] = [
    Spec {
        kind: PanelKind::Desk,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        // An answer being typed to a message is kept out of a screen share too.
        private: Private::While(|p, _| desk::secret(&p.desk) || p.notifications.replying.is_some()),
        keyboard: Keyboard {
            take: Take::While(|p, _| {
                desk::typing(&p.desk)
                    || p.notifications.replying.is_some()
                    || (p.desk.page() == desk::DeskPage::Notifications
                        && p.notifications.searching)
            }),
            ..ON_DEMAND
        },
        modal: false,
        size: fixed(|| desk::column::WIDTH),
        back: Some(|p, _| {
            (!p.desk.nav.at_root())
                .then(|| Backed::Then(Box::new(super::Message::Desk(desk::Message::Back))))
        }),
    },
    Spec {
        kind: PanelKind::Power,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        private: Private::Never,
        keyboard: ON_DEMAND,
        modal: false,
        size: fixed(|| tok::PANEL_S),
        back: None,
    },
    Spec {
        kind: PanelKind::Tray,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        private: Private::Never,
        keyboard: ON_DEMAND,
        modal: false,
        size: fixed(|| tok::PANEL_S),
        back: Some(|p, _| tray::back(&mut p.tray).then_some(Backed::Done)),
    },
    Spec {
        kind: PanelKind::Command,
        place: Place::Centred,
        material: Material::Sheet,
        private: Private::Always,
        keyboard: TYPING,
        modal: false,
        size: fixed(|| command::WIDTH),
        back: Some(|p, _| command::back(&mut p.command).then_some(Backed::Done)),
    },
    Spec {
        kind: PanelKind::Wallpaper,
        place: Place::Hung(Home::Middle),
        material: Material::Panel,
        private: Private::Never,
        keyboard: Keyboard { owns_keys: true, ..ON_DEMAND },
        modal: false,
        size: fixed(|| wallpaper::WIDTH),
        back: None,
    },
    Spec {
        kind: PanelKind::Overview,
        place: Place::Hung(Home::Middle),
        material: Material::Panel,
        private: Private::Never,
        keyboard: Keyboard { take: Take::Always, starts_focused: false, owns_keys: true },
        modal: false,
        size: Sizes {
            width: || overview::WIDTH,
            width_now: Some(|p, cx| overview::width(&p.overview, cx.hypr)),
            height: None,
        },
        back: Some(|p, _| overview::back(&mut p.overview).then_some(Backed::Done)),
    },
    Spec {
        kind: PanelKind::Files,
        // A centred sheet, as Command: a dialog with three columns, not a panel off the bar.
        place: Place::Centred,
        material: Material::Sheet,
        private: Private::Never,
        keyboard: TYPING,
        modal: true,
        size: fixed(|| files::WIDTH),
        back: Some(|p, _| files::back(&mut p.files).then_some(Backed::Done)),
    },
    Spec {
        kind: PanelKind::Auth,
        place: Place::UnderBar,
        material: Material::Sheet,
        private: Private::Always,
        keyboard: TYPING,
        modal: false,
        size: fixed(|| auth::WIDTH),
        back: None,
    },
    Spec {
        kind: PanelKind::Capture,
        place: Place::Hung(Home::Middle),
        material: Material::Panel,
        private: Private::Never,
        keyboard: ON_DEMAND,
        modal: false,
        size: fixed(|| capture::WIDTH),
        back: None,
    },
    Spec {
        kind: PanelKind::OpenWith,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        private: Private::Never,
        keyboard: TYPING,
        modal: false,
        size: fixed(|| open_with::WIDTH),
        back: None,
    },
    Spec {
        kind: PanelKind::Picker,
        place: Place::Screen,
        material: Material::Clear,
        private: Private::While(|p, _| p.picker.area().is_some_and(|a| a.private)),
        keyboard: Keyboard { take: Take::Always, starts_focused: false, owns_keys: false },
        modal: false,
        size: fixed(|| tok::PANEL_M),
        back: None,
    },
    Spec {
        kind: PanelKind::Share,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        private: Private::Never,
        keyboard: TYPING,
        modal: false,
        size: Sizes {
            width: share::width,
            width_now: Some(|p, _| share::width_for(&p.share)),
            height: None,
        },
        back: None,
    },
    Spec {
        kind: PanelKind::Markup,
        place: Place::Middle,
        material: Material::Panel,
        private: Private::Never,
        keyboard: Keyboard { take: Take::Always, starts_focused: false, owns_keys: false },
        modal: true,
        size: Sizes {
            width: || tok::PANEL_XL,
            width_now: Some(|p, _| {
                p.markup.editing.as_ref().map_or(tok::PANEL_XL, markup::Editing::width)
            }),
            // Its measures are its picture's (`markup::Geometry`).
            height: Some(|p, _| p.markup.editing.as_ref().map(markup::Editing::height)),
        },
        // Words being typed are put on the picture first.
        back: Some(|p, cx| markup::back(&mut p.markup, cx.scheme).then_some(Backed::Done)),
    },
    // A bar item's action menu: under the item it was opened on, as the power menu.
    Spec {
        kind: PanelKind::Menu,
        place: Place::Hung(Home::End),
        material: Material::Panel,
        private: Private::Never,
        keyboard: ON_DEMAND,
        modal: false,
        size: fixed(|| tok::PANEL_S),
        back: None,
    },
];

// `of` indexes the table by kind: each entry stands at its kind's place.
const _: () = {
    let mut i = 0;
    while i < SPECS.len() {
        assert!(SPECS[i].kind as usize == i, "SPECS is in PanelKind's order");
        i += 1;
    }
};

/// Surface `kind`'s entry.
pub fn of(kind: PanelKind) -> &'static Spec {
    &SPECS[kind as usize]
}

/// What shows beside the open surface, each on a card surface of its own above the apps
/// (`app::surfaces::sync_card`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// A notification's banner, hung from the island.
    Banner,
    /// The island's flash grown into its card.
    IslandCard,
    /// The island's pop-up on a strip of its own over a fullscreen window.
    PopUp,
    /// The shortcuts pressed, on screen.
    Keys,
}

/// A layer's rank among what is open at once: what it gives way to, and how it stands to a
/// fullscreen window. Declared here, read by the one engine (`App::gives_way`,
/// `modules::island::over_fullscreen`, `App::news`), as GNOME's message tray reads its
/// `bannerBlocked` (panel.js:755-768) instead of each banner checking what is open.
pub struct Rank {
    pub layer: Layer,
    pub yields: Yields,
    pub fullscreen: Fullscreen,
}

/// What a layer gives way to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Yields {
    /// Nothing: drawn over whatever is open.
    Nothing,
    /// An open surface over its lane (a sheet hung from the island's parts, or a bubble beside
    /// it, stands where the banner would): it waits in the queue, its time still, and shows its
    /// whole time once the lane is clear. GNOME blocks its banners the same way while a panel
    /// menu is open in their box, and blocked banners wait, never dropped
    /// (messageTray.js:1060-1064). A "Recording saved" banner drew over the open AirPods page
    /// (a report 2026-12-15); hidden instead, its time ran out unseen.
    Lane,
    /// Any open surface: it shows only while none is.
    Surface,
}

/// How a layer stands to a fullscreen window on the focused screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fullscreen {
    /// As anywhere.
    Same,
    /// A new one is not raised over it (a video, a game is not interrupted): it goes to the
    /// list, unheard; an urgent one still shows.
    Quiet,
    /// Shown over the window on a strip of its own at the island's place (the island is under
    /// the window), as macOS shows its volume over a fullscreen video. Declared, so a rewrite
    /// cannot drop it unseen (it vanished once between 4 and 15 Dec).
    Over,
}

/// Every layer, in `Layer`'s order (checked below: `rank` indexes it).
#[rustfmt::skip]
const RANKS: [Rank; 4] = [
    Rank { layer: Layer::Banner, yields: Yields::Lane, fullscreen: Fullscreen::Quiet },
    // Nothing to grow from with a panel open: the island's card is a click on the island.
    Rank { layer: Layer::IslandCard, yields: Yields::Surface, fullscreen: Fullscreen::Same },
    // The user's key's answer: over whatever is open.
    Rank { layer: Layer::PopUp, yields: Yields::Nothing, fullscreen: Fullscreen::Over },
    // At the screen's foot, under nothing.
    Rank { layer: Layer::Keys, yields: Yields::Nothing, fullscreen: Fullscreen::Same },
];

const _: () = {
    let mut i = 0;
    while i < RANKS.len() {
        assert!(RANKS[i].layer as usize == i, "RANKS is in Layer's order");
        i += 1;
    }
};

/// Layer `layer`'s rank.
pub fn rank(layer: Layer) -> &'static Rank {
    &RANKS[layer as usize]
}

impl Spec {
    /// Whether it hangs from the bar (`shell::hang`).
    pub fn hangs(&self) -> bool {
        matches!(self.place, Place::Hung(_))
    }

    /// Its width token (`Sizes::width`).
    pub fn width(&self) -> f32 {
        (self.size.width)()
    }

    /// Its width on screen now (`Sizes::width_now`).
    pub fn width_now(&self, p: &super::State, cx: &super::cx::Cx<'_>) -> f32 {
        self.size
            .width_now
            .map_or_else(self.size.width, |f| f(p, cx))
    }

    /// Whether it shows something private now (`Private`).
    pub fn private(&self, p: &super::State, cx: &super::cx::Cx<'_>) -> bool {
        match self.private {
            Private::Never => false,
            Private::Always => true,
            Private::While(f) => f(p, cx),
        }
    }

    /// Whether it takes the keyboard now, as it would opened with the mouse (`Take`).
    pub fn typing(&self, p: &super::State, cx: &super::cx::Cx<'_>) -> bool {
        match self.keyboard.take {
            Take::OnDemand => false,
            Take::Always => true,
            Take::While(f) => f(p, cx),
        }
    }
}
