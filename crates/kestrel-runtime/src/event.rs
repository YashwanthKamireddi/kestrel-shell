//! Input as the app hears it: keys, the pointer and windows' close buttons, for the surface
//! they happened on.

/// An input event on one surface.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Keyboard(keyboard::Event),
    Mouse(mouse::Event),
    Window(window::Event),
}

pub mod keyboard {
    /// A key event, for the surface with the keyboard.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Event {
        KeyPressed {
            /// The key, before modifiers (Ctrl+C is `Character("c")`).
            key: Key,
            modifiers: Modifiers,
            /// What it types, if it types anything (never a control character).
            text: Option<String>,
            /// A repeat while held.
            repeat: bool,
        },
        KeyReleased {
            key: Key,
            modifiers: Modifiers,
        },
        /// Shift, Ctrl, Alt, Super or Caps Lock changed.
        ModifiersChanged(Modifiers),
        /// The surface got the keyboard (`wl_keyboard.enter`): keys come to it from now on.
        Entered,
        /// The surface lost the keyboard (`wl_keyboard.leave`).
        Left,
    }

    /// A key: a named one, or the character it stands for.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Key {
        Named(key::Named),
        Character(String),
        Unidentified,
    }

    pub mod key {
        /// The keys with names.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Named {
            Backspace,
            Tab,
            Enter,
            Escape,
            Delete,
            Home,
            ArrowLeft,
            ArrowUp,
            ArrowRight,
            ArrowDown,
            PageUp,
            PageDown,
            End,
            Shift,
            Control,
            CapsLock,
            Super,
            Alt,
            Insert,
            Space,
            F1,
            F2,
            F3,
            F4,
            F5,
            F6,
            F7,
            F8,
            F9,
            F10,
            F11,
            F12,
            AudioVolumeDown,
            AudioVolumeMute,
            AudioVolumeUp,
            MediaPlayPause,
            MediaStop,
            MediaTrackPrevious,
            MediaTrackNext,
            PrintScreen,
            Pause,
            ScrollLock,
            ContextMenu,
            NumLock,
        }
    }

    /// The modifier keys held (and whether Caps Lock is on).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Modifiers(u8);

    impl Modifiers {
        pub const SHIFT: Self = Self(1);
        pub const CTRL: Self = Self(2);
        pub const ALT: Self = Self(4);
        pub const LOGO: Self = Self(8);
        pub const CAPS_LOCK: Self = Self(16);

        #[must_use]
        pub const fn empty() -> Self {
            Self(0)
        }
        /// Its flags as bits (for keeping it in an atomic).
        #[must_use]
        pub const fn bits(self) -> u8 {
            self.0
        }
        /// From `bits`; bits of no flag are dropped.
        #[must_use]
        pub const fn from_bits(bits: u8) -> Self {
            Self(bits & 31)
        }
        #[must_use]
        pub const fn contains(self, other: Self) -> bool {
            self.0 & other.0 == other.0
        }
        #[must_use]
        pub const fn shift(self) -> bool {
            self.contains(Self::SHIFT)
        }
        #[must_use]
        pub const fn control(self) -> bool {
            self.contains(Self::CTRL)
        }
        #[must_use]
        pub const fn alt(self) -> bool {
            self.contains(Self::ALT)
        }
        #[must_use]
        pub const fn logo(self) -> bool {
            self.contains(Self::LOGO)
        }
        /// Caps Lock is on (a lock, not a held key: a lock screen shows it).
        #[must_use]
        pub const fn caps_lock(self) -> bool {
            self.contains(Self::CAPS_LOCK)
        }
    }

    impl std::ops::BitOr for Modifiers {
        type Output = Self;
        fn bitor(self, rhs: Self) -> Self {
            Self(self.0 | rhs.0)
        }
    }

    impl std::ops::BitOrAssign for Modifiers {
        fn bitor_assign(&mut self, rhs: Self) {
            self.0 |= rhs.0;
        }
    }
}

pub mod mouse {
    use crate::geom::Point;

    /// A pointer event, for the surface under it.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Event {
        CursorEntered,
        CursorLeft,
        CursorMoved { position: Point },
        ButtonPressed(Button),
        ButtonReleased(Button),
        WheelScrolled { delta: ScrollDelta },
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum Button {
        Left,
        Right,
        Middle,
        Other(u16),
    }

    /// How far the wheel moved: notches of a wheel, or a touchpad's pixels. Positive y is up
    /// (the content moves down).
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum ScrollDelta {
        Lines { x: f32, y: f32 },
        Pixels { x: f32, y: f32 },
    }
}

pub mod window {
    /// Something that happened to an ordinary window.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Event {
        /// The user closed it (Super+Q, a title bar's button): it is gone by now.
        CloseRequested,
    }
}
