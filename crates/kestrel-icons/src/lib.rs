//! The icon set: Google's Material Symbols Rounded, filled, weight 400 (the text's W1) and grade
//! -25 (Material's advice for light symbols on dark), drawn as glyphs from an embedded font
//! (assets/fonts/kestrel-icons.ttf, cut down to these icons by tools/icons; Apache-2.0,
//! assets/fonts/LICENSE-material-symbols).
//! Glyphs render like text, so they stay crisp and evenly sized. Kept under kestrel's own names
//! (wifi, battery-frame-3, …) for code and Lua.

/// The embedded icon font.
pub const BYTES: &[u8] = include_bytes!("../../../assets/fonts/kestrel-icons.ttf");
/// Its family name (text asks for it by name).
pub const FAMILY: &str = "kestrel Icons";

macro_rules! icons {
    ($($variant:ident => $name:literal, $glyph:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant,)* }
        const NAMES: &[(&str, Icon, char)] = &[$(($name, Icon::$variant, $glyph),)*];
    };
}

icons! {
    Activity => "activity", '\u{f190}',
    Air => "air", '\u{efd8}',
    Alarm => "alarm", '\u{e855}',
    AppWindow => "app-window", '\u{e069}',
    ArrowLeft => "arrow-left", '\u{e5c4}',
    AudioLines => "audio-lines", '\u{e1b8}',
    Battery => "battery", '\u{f0a0}',
    BatteryCharging => "battery-charging", '\u{e1a3}',
    BatteryFrame1 => "battery-frame-1", '\u{f257}',
    BatteryFrame2 => "battery-frame-2", '\u{f256}',
    BatteryFrame3 => "battery-frame-3", '\u{f255}',
    BatteryFrame4 => "battery-frame-4", '\u{f254}',
    BatteryFrame5 => "battery-frame-5", '\u{f253}',
    BatteryFrame6 => "battery-frame-6", '\u{f252}',
    BatteryFrameAlert => "battery-frame-alert", '\u{f251}',
    BatteryFrameBolt => "battery-frame-bolt", '\u{f250}',
    BatteryFrameFull => "battery-frame-full", '\u{f24f}',
    BatteryFull => "battery-full", '\u{e1a5}',
    BatteryLow => "battery-low", '\u{f09d}',
    BatteryMedium => "battery-medium", '\u{f09f}',
    BatteryWarning => "battery-warning", '\u{e19c}',
    Bell => "bell", '\u{e7f5}',
    BellDot => "bell-dot", '\u{f4fe}',
    BellOff => "bell-off", '\u{e7f6}',
    BellRing => "bell-ring", '\u{e7f7}',
    Bitcoin => "bitcoin", '\u{ebc5}',
    Bluetooth => "bluetooth", '\u{e1a7}',
    BluetoothConnected => "bluetooth-connected", '\u{e1a8}',
    BluetoothOff => "bluetooth-off", '\u{e1a9}',
    Cable => "cable", '\u{efe6}',
    Calculator => "calculator", '\u{ea5f}',
    CalendarClock => "calendar-clock", '\u{f540}',
    Camera => "camera", '\u{e412}',
    Check => "check", '\u{e668}',
    // Not Material's: Claude's own mark (tools/icons/claude.svg, simple-icons), on its grid.
    Claude => "claude", '\u{f8fc}',
    ChevronDown => "chevron-down", '\u{e313}',
    ChevronLeft => "chevron-left", '\u{e5cb}',
    ChevronRight => "chevron-right", '\u{e5cc}',
    ChevronUp => "chevron-up", '\u{e316}',
    CircleDot => "circle-dot", '\u{e837}',
    Clipboard => "clipboard", '\u{e14f}',
    Cloud => "cloud", '\u{f15c}',
    CloudDrizzle => "cloud-drizzle", '\u{f61e}',
    CloudFog => "cloud-fog", '\u{e818}',
    CloudLightning => "cloud-lightning", '\u{ebdb}',
    CloudMoon => "cloud-moon", '\u{f174}',
    CloudRain => "cloud-rain", '\u{f176}',
    CloudSnow => "cloud-snow", '\u{e2cd}',
    CloudSun => "cloud-sun", '\u{f172}',
    Code => "code", '\u{e86f}',
    Coffee => "coffee", '\u{efef}',
    Container => "container", '\u{f720}',
    Cpu => "cpu", '\u{f8fa}',
    Download => "download", '\u{f090}',
    Droplet => "droplet", '\u{e798}',
    EarbudCase => "earbud-case", '\u{f327}',
    EarbudLeft => "earbud-left", '\u{f326}',
    EarbudRight => "earbud-right", '\u{f325}',
    Earbuds => "earbuds", '\u{f324}',
    EarbudsBattery => "earbuds-battery", '\u{f004}',
    Ellipsis => "ellipsis", '\u{e5d3}',
    File => "file", '\u{e873}',
    Flame => "flame", '\u{ef55}',
    Flag => "flag", '\u{f0c6}',
    Folder => "folder", '\u{e2c7}',
    Gamepad2 => "gamepad-2", '\u{ea28}',
    Gauge => "gauge", '\u{e9e4}',
    GitBranch => "git-branch", '\u{e97a}',
    Globe => "globe", '\u{ea07}',
    Grip => "grip", '\u{e945}',
    HardDrive => "hard-drive", '\u{f80e}',
    Headphones => "headphones", '\u{f01f}',
    House => "house", '\u{e9b2}',
    Hourglass => "hourglass", '\u{ea5c}',
    Humidity => "humidity", '\u{f87e}',
    Image => "image", '\u{e3f4}',
    Keyboard => "keyboard", '\u{e312}',
    Laptop => "laptop", '\u{e320}',
    LayoutGrid => "layout-grid", '\u{e9b0}',
    Leaf => "leaf", '\u{ea35}',
    Lock => "lock", '\u{e899}',
    LogOut => "log-out", '\u{e9ba}',
    Mail => "mail", '\u{e159}',
    MemoryStick => "memory-stick", '\u{f8f9}',
    Mic => "mic", '\u{e31d}',
    MicOff => "mic-off", '\u{e02b}',
    Monitor => "monitor", '\u{e30c}',
    Moon => "moon", '\u{f036}',
    MoonStar => "moon-star", '\u{f159}',
    Mouse => "mouse", '\u{e323}',
    Music => "music", '\u{e405}',
    Network => "network", '\u{eb2f}',
    Package => "package", '\u{f569}',
    PackageUpdate => "package-update", '\u{f5f4}',
    Pause => "pause", '\u{e034}',
    Pipette => "pipette", '\u{e3b8}',
    Pin => "pin", '\u{f027}',
    PinOff => "pin-off", '\u{e6f9}',
    Play => "play", '\u{e037}',
    PlugZap => "plug-zap", '\u{e63c}',
    Power => "power", '\u{f8c7}',
    Printer => "printer", '\u{e8ad}',
    QrCode => "qr-code", '\u{f206}',
    Repeat => "repeat", '\u{e040}',
    Rocket => "rocket", '\u{eb9b}',
    RotateCcw => "rotate-ccw", '\u{f053}',
    Rss => "rss", '\u{e0e5}',
    ScreenShare => "screen-share", '\u{e0e2}',
    Search => "search", '\u{ef7a}',
    Server => "server", '\u{e875}',
    Settings => "settings", '\u{e8b8}',
    Info => "info", '\u{e88e}',
    Plus => "plus", '\u{e145}',
    Plane => "plane", '\u{e539}',
    Upload => "upload", '\u{f09b}',
    Usb => "usb", '\u{e1e0}',
    Crop => "crop", '\u{f7d2}',
    Eject => "eject", '\u{e8fb}',
    Trash => "trash", '\u{e92e}',
    Pencil => "pencil", '\u{f097}',
    Copy => "copy", '\u{e14d}',
    List => "list", '\u{e8ef}',
    User => "user", '\u{f20b}',
    Accessibility => "accessibility", '\u{e92c}',
    Shield => "shield", '\u{e9e0}',
    Shuffle => "shuffle", '\u{e043}',
    SkipBack => "skip-back", '\u{e045}',
    SkipForward => "skip-forward", '\u{e044}',
    Smartphone => "smartphone", '\u{e7ba}',
    Smile => "smile", '\u{ea22}',
    Snowflake => "snowflake", '\u{eb3b}',
    Sparkles => "sparkles", '\u{f31d}',
    Speaker => "speaker", '\u{e32d}',
    Sun => "sun", '\u{e81a}',
    SunDim => "sun-dim", '\u{e3aa}',
    SunMedium => "sun-medium", '\u{e1ae}',
    Sunset => "sunset", '\u{e1c6}',
    Terminal => "terminal", '\u{eb8e}',
    Thermometer => "thermometer", '\u{f076}',
    Timer => "timer", '\u{e425}',
    Trophy => "trophy", '\u{ea23}',
    Video => "video", '\u{e04b}',
    Volume => "volume", '\u{e04e}',
    Volume1 => "volume-1", '\u{e04d}',
    Volume2 => "volume-2", '\u{e050}',
    VolumeX => "volume-x", '\u{e04f}',
    Watch => "watch", '\u{e334}',
    Wifi => "wifi", '\u{e1ba}',
    Wifi1 => "wifi-1", '\u{ebe4}',
    Wifi2 => "wifi-2", '\u{ebd6}',
    Wifi3 => "wifi-3", '\u{ebe1}',
    WifiOff => "wifi-off", '\u{e648}',
    WifiZero => "wifi-zero", '\u{f0b0}',
    Ban => "ban", '\u{f08c}',
    Fullscreen => "fullscreen", '\u{e5d0}',
    FullscreenExit => "fullscreen-exit", '\u{e5d1}',
    Move => "move", '\u{f1ff}',
    PictureInPicture => "picture-in-picture", '\u{e8aa}',
    // Not Material's: Windows' own mark, four panes (tools/icons/windows.svg), on its grid.
    Windows => "windows", '\u{f8fb}',
    X => "x", '\u{e5cd}',
    Zap => "zap", '\u{ea0b}',
    ArrowOutward => "arrow-outward", '\u{f8ce}',
    Square => "square", '\u{e3c6}',
    Highlighter => "highlighter", '\u{e6d1}',
    Type => "type", '\u{e264}',
    Blur => "blur", '\u{e3a5}',
    Undo => "undo", '\u{e166}',
    Redo => "redo", '\u{e15a}',
    CropMarks => "crop-marks", '\u{e3be}',
}

/// Names that were a second variant for a glyph another variant has: one variant per glyph,
/// so two things can't look alike unnoticed (the bar's updates and Command's containers were
/// one glyph under two names: CONSISTENCY-2026-12-16 B5). Lua's names keep working.
const FORMER: [(&str, Icon); 5] = [
    ("arrow-down-to-line", Icon::Download),
    ("cube", Icon::Container),
    ("trash-2", Icon::Trash),
    ("wifi-high", Icon::Wifi3),
    ("wifi-low", Icon::Wifi1),
];

impl Icon {
    /// The icon with this name ("hard-drive"), for the Lua layer; a former second name of a
    /// glyph (`FORMER`) still finds it.
    pub fn named(name: &str) -> Option<Icon> {
        NAMES
            .iter()
            .find(|(n, _, _)| *n == name)
            .map(|(_, i, _)| *i)
            .or_else(|| FORMER.iter().find(|(n, _)| *n == name).map(|(_, i)| *i))
    }

    /// Its name ("hard-drive"), as `named` reads it: how kestrel's own notifications carry
    /// their icon in the list.
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(_, i, _)| *i == self)
            .map_or("", |(n, _, _)| n)
    }

    /// A file's glyph, one mapping for every place that lists files (the file dialog, Quick
    /// Look, Command's file rows): a folder; else by its name's suffix; else by its type
    /// (`mime`, when it is known). There were three: `.json` was code in one and a document in
    /// another, any plain text code in Quick Look, every file a page in Command
    /// (CONSISTENCY-2026-12-16 B4).
    pub fn file(name: &str, dir: bool, mime: Option<&str>) -> Icon {
        if dir {
            return Icon::Folder;
        }
        let ext = name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        let by_name = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic" => {
                Some(Icon::Image)
            }
            "mp4" | "mkv" | "webm" | "mov" | "avi" => Some(Icon::Video),
            "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => Some(Icon::Music),
            "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" | "msix" | "msixbundle" | "appx"
            | "appxbundle" | "msi" | "exe" | "deb" | "rpm" | "apk" | "appimage" | "dmg" | "iso" => {
                Some(Icon::Package)
            }
            "rs" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "go" | "lua" | "sh" | "toml"
            | "json" => Some(Icon::Code),
            _ => None,
        };
        if let Some(i) = by_name {
            return i;
        }
        let mime = mime.unwrap_or_default();
        match mime.split('/').next().unwrap_or_default() {
            "image" => Icon::Image,
            "video" => Icon::Video,
            "audio" => Icon::Music,
            _ if ["zip", "tar", "compressed", "archive"]
                .iter()
                .any(|k| mime.contains(k)) =>
            {
                Icon::Package
            }
            _ => Icon::File,
        }
    }

    /// Its glyph in `FONT`.
    pub fn glyph(self) -> char {
        NAMES
            .iter()
            .find(|(_, i, _)| *i == self)
            .map_or(' ', |(_, _, g)| *g)
    }
}

#[cfg(test)]
mod tests {
    /// One variant per glyph: a second name for a glyph let the bar's updates and Command's
    /// containers draw the same picture unnoticed (CONSISTENCY-2026-12-16 B5).
    #[test]
    fn every_glyph_is_one_icon() {
        let mut seen = std::collections::HashMap::new();
        for (name, _, glyph) in super::NAMES {
            if let Some(other) = seen.insert(*glyph, *name) {
                panic!("{name} and {other} are one glyph");
            }
        }
    }
}
