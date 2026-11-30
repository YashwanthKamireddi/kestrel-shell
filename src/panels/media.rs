//! Now playing: artwork, title, artist, progress, transport. Chips to switch only when two
//! different things are playing.

use super::action::Action;
use super::cx::Cx;
use crate::services::mpris::{self, Player};
use crate::theme::Color;
use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::{self, Icon};
use kestrel_runtime::Task;

#[derive(Default)]
pub struct State {
    /// Player chosen with the chips (bus name).
    pub selected: Option<String>,
    /// Last read position (µs) and when it was read.
    pub position: Option<(i64, std::time::Instant)>,
    /// Play or pause pressed (the player's bus, playing wanted, when): shown at once, until
    /// the player says so itself or for at most `WANT`. The player's own state is never
    /// written ahead of it (it is the truth; this is only what was asked).
    want: Option<(String, bool, std::time::Instant)>,
    /// The song whose synced lyrics were asked for ("artist\ttitle") and the answer, once it
    /// came (`services::lyrics`; kept there for the session, so a reopen has them at once).
    lyrics: Option<(String, Option<Option<Lyrics>>)>,
}

type Lyrics = std::sync::Arc<crate::services::lyrics::Lines>;

/// What a song is known by for its lyrics.
fn song(p: &Player) -> String {
    format!("{}\t{}", p.artist, p.title)
}

const WANT: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether `p` shows as playing: what was just asked, until the player agrees.
pub fn playing(st: &State, p: &Player) -> bool {
    match &st.want {
        Some((bus, want, at)) if *bus == p.bus && at.elapsed() < WANT => *want,
        _ => p.playing,
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    Select(String),
    PlayPause(String),
    Next(String),
    Previous(String),
    Seek(String, f32),
    Position(Option<i64>),
    /// A song's synced lyrics came (none: it has none).
    Lyrics(String, Option<Lyrics>),
    Poll,
    /// Redraw the moving progress between position reads.
    Tick,
    /// The "Lyrics" switch: lyrics shown (and asked for) or not, kept across restarts.
    ShowLyrics(bool),
}

/// Whether lyrics are on (the panel's "Lyrics" switch, kept in state.toml).
fn lyrics_on() -> bool {
    !crate::state::get(|s| s.toggles.lyrics_off)
}

/// How far a read position may be from where the panel's clock has the song before it is
/// taken as a jump (a seek elsewhere): players answer a little late, and taking every read
/// as it came moved the song back and forth by a fraction of a second, so a lyric line could
/// come, go and come again.
const DRIFT_US: i64 = 400_000;

/// The player shown: the one picked in the panel, else the main one.
pub fn current<'a>(st: &State, media: &'a mpris::State) -> Option<&'a Player> {
    let sel = st.selected.as_ref();
    sel.and_then(|b| media.players.iter().find(|p| &p.bus == b))
        .or_else(|| media.main())
}

pub fn update(st: &mut State, m: Message, cx: &Cx) -> Action<Message> {
    let run = |c: mpris::Command| Action::Run(Task::future(mpris::command(c)).discard());
    match m {
        Message::Select(b) => {
            st.selected = Some(b);
            st.position = None;
            return Action::Run(Task::done(Message::Poll));
        }
        Message::PlayPause(b) => {
            if let Some(p) = cx.media.players.iter().find(|p| p.bus == b) {
                st.want = Some((b.clone(), !playing(st, p), std::time::Instant::now()));
            }
            return run(mpris::Command::PlayPause(b));
        }
        Message::Next(b) => {
            st.position = None;
            return run(mpris::Command::Next(b));
        }
        Message::Previous(b) => {
            st.position = None;
            return run(mpris::Command::Previous(b));
        }
        Message::Seek(b, frac) => {
            if let Some(p) = cx.media.players.iter().find(|p| p.bus == b) {
                let pos = (frac.clamp(0.0, 1.0) as f64 * p.length as f64) as i64;
                st.position = Some((pos, std::time::Instant::now()));
                return run(mpris::Command::Seek(b, pos));
            }
        }
        Message::Position(p) => {
            let now = std::time::Instant::now();
            let playing = current(st, cx.media).is_some_and(|q| playing(st, q));
            let ours = st.position.map(|(pos, at)| {
                if playing {
                    pos + at.elapsed().as_micros() as i64
                } else {
                    pos
                }
            });
            st.position = match (p, ours) {
                // Close to the panel's own clock: the clock goes on unbroken.
                (Some(read), Some(ours)) if (read - ours).abs() < DRIFT_US => st.position,
                (read, _) => read.map(|r| (r, now)),
            };
        }
        Message::Tick => {}
        Message::ShowLyrics(on) => {
            crate::state::update(|s| s.toggles.lyrics_off = !on);
            if on && let Some(p) = current(st, cx.media) {
                // Asked for now that they are wanted.
                let p = p.clone();
                st.lyrics = None;
                if let Some(ask) = lyrics_for(st, &p) {
                    return Action::Run(ask);
                }
            }
        }
        Message::Lyrics(key, lines) => {
            if st.lyrics.as_ref().is_some_and(|(k, _)| *k == key) {
                st.lyrics = Some((key, Some(lines)));
            }
        }
        Message::Poll => {
            if let Some(p) = current(st, cx.media) {
                let position = Task::perform(mpris::position(p.bus.clone()), Message::Position);
                return Action::Run(match lyrics_for(st, p) {
                    Some(ask) => Task::batch([position, ask]),
                    None => position,
                });
            }
        }
    }
    Action::None
}

/// Synced lyrics asked for `p`'s song, unless they are asked already: from memory when known
/// this session, else from LRCLIB (`services::lyrics`).
fn lyrics_for(st: &mut State, p: &Player) -> Option<Task<Message>> {
    use crate::services::lyrics;
    let key = song(p);
    if !lyrics_on()
        || p.title.is_empty()
        || p.artist.is_empty()
        || st.lyrics.as_ref().is_some_and(|(k, _)| *k == key)
    {
        return None;
    }
    if let Some(kept) = lyrics::kept(&p.artist, &p.title) {
        st.lyrics = Some((key, Some(kept.map(std::sync::Arc::new))));
        return None;
    }
    st.lyrics = Some((key.clone(), None));
    let ask = lyrics::fetch(
        p.artist.clone(),
        p.title.clone(),
        p.album.clone(),
        (p.length / 1_000_000).max(0) as u64,
    );
    Some(Task::perform(ask, move |l| {
        Message::Lyrics(key.clone(), l.map(std::sync::Arc::new))
    }))
}

/// A new song playing: its lyrics are asked for now, so the media panel opens with them on
/// its first frame (asked when it opened, they came a moment later and the panel grew).
pub fn prefetch(st: &mut State, media: &mpris::State) -> Option<Task<Message>> {
    let p = current(st, media).filter(|p| p.playing)?;
    lyrics_for(st, p)
}

fn clock(us: i64) -> String {
    let s = (us / 1_000_000).max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Artwork with flat bars cut away: video thumbnails (Shorts, portrait clips) often come as a
/// 16:9 frame with filled sides, which a square crop shows as a picture cut off at the edges.
/// Decoded once per file, downscaled, and kept.
/// The artwork at one display size: trimmed, square, corners rounded. Kept per size.
/// Covers rounded and sized (`art_at`), by bytes, least used first (`ui::Kept`): 64 at the
/// panel's size were ~20 MB.
static SIZED: std::sync::LazyLock<std::sync::Mutex<crate::ui::Kept<(String, u32, u32)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(crate::ui::Kept::new(6 << 20)));

/// Memory is short (`services::pressure`): the sized covers keep only the last used.
pub fn shrink_caches() {
    if let Ok(mut c) = SIZED.lock() {
        c.shrink();
    }
}

pub(crate) fn art_at(path: &str, size: f32, radius: f32) -> Option<crate::ui::Picture> {
    let key = (path.to_string(), size as u32, radius as u32);
    if let Some(hit) = SIZED.lock().ok()?.get(&key) {
        return hit;
    }
    let made = art_pixels(path).and_then(|img| {
        let r = crate::ui::rounded_cover(&img, size, size, radius);
        crate::ui::picture_rgba(r.width(), r.height(), r.into_raw())
    });
    SIZED.lock().ok()?.put(key, made.clone());
    made
}

/// `art_at` for kestrel's own core: the same cover, rounded and sized, as a scene picture.
pub(crate) fn art_pixmap(p: &Player, size: f32, radius: f32) -> Option<crate::ui::Picture> {
    let path = p.art.as_deref()?;
    art_at(path, size, radius)
}

/// The artwork's pixels with flat bars cut away (cached by `art_data`).
fn art_pixels(path: &str) -> Option<::image::RgbaImage> {
    art_data(path).map(|(img, _)| img)
}

/// Whether the player shows real artwork (a file that decodes and is not a browser's icon).
pub fn has_art(p: &Player) -> bool {
    p.art.as_deref().is_some_and(|a| art_data(a).is_some())
}

/// Something a browser plays with no picture of its own (a muted hover preview, a page with no
/// artwork): not worth a music bubble.
pub fn is_bare_browser(p: &Player) -> bool {
    let b = p.bus.to_lowercase();
    [
        "chromium",
        "chrome",
        "brave",
        "firefox",
        "edge",
        "vivaldi",
        "kestrel_browser",
    ]
    .iter()
    .any(|n| b.contains(n))
        && !has_art(p)
}

/// The artwork's average colour, for tinting what surrounds it.
pub fn art_colour(p: &Player) -> Option<Color> {
    art_data(p.art.as_deref()?).map(|(_, c)| c)
}

/// Whether `img` is a browser's own icon rather than artwork: compared, small and blurred, with
/// the installed icons of the browsers that do this.
fn is_browser_logo(img: &::image::RgbaImage) -> bool {
    use std::sync::LazyLock;
    const N: u32 = 24;
    let shrink = |i: &::image::RgbaImage| {
        ::image::imageops::resize(i, N, N, ::image::imageops::FilterType::Triangle)
    };
    static LOGOS: LazyLock<Vec<::image::RgbaImage>> = LazyLock::new(|| {
        [
            "chromium",
            "google-chrome",
            "brave-browser",
            "microsoft-edge",
        ]
        .iter()
        .filter_map(|name| {
            let p = format!("/usr/share/icons/hicolor/256x256/apps/{name}.png");
            ::image::open(p).ok().map(|i| {
                ::image::imageops::resize(
                    &i.into_rgba8(),
                    N,
                    N,
                    ::image::imageops::FilterType::Triangle,
                )
            })
        })
        .collect()
    });
    // A logo is square-ish; artwork of other shapes is never one.
    let (w, h) = img.dimensions();
    if w.abs_diff(h) > w.max(h) / 8 {
        return false;
    }
    let small = shrink(img);
    LOGOS.iter().any(|logo| {
        // Mean colour difference over the opaque parts of the logo.
        let (mut diff, mut n) = (0u64, 0u64);
        for (a, b) in small.pixels().zip(logo.pixels()) {
            if b[3] < 128 {
                continue;
            }
            n += 1;
            diff += (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>();
        }
        n > 0 && diff / (n * 3) < 28
    })
}

type ArtEntry = Option<(::image::RgbaImage, Color)>;

/// Decoded artwork by file, oldest first: the current covers and the last few.
static ART: std::sync::LazyLock<std::sync::Mutex<Vec<(String, ArtEntry)>>> =
    std::sync::LazyLock::new(Default::default);

/// Whether `path`'s artwork is decoded already (drawing it is then only a look-up).
pub fn art_ready(path: &str) -> bool {
    ART.lock().is_ok_and(|c| c.iter().any(|(p, _)| p == path))
}

/// Decodes `path`'s artwork ahead of time, off the UI thread (a cover's decode took 11-21 ms
/// there, from the journal's slow-update lines).
pub fn warm_art(path: &str) {
    let _ = art_data(path);
}

fn art_data(path: &str) -> ArtEntry {
    if let Some((_, hit)) = ART.lock().ok()?.iter().find(|(p, _)| p == path) {
        return hit.clone();
    }
    crate::ui::read_on_ui_thread(path);
    let made = (|| {
        // By content, not by name (a file can be named anything).
        let img = ::image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .decode()
            .ok()?
            .thumbnail(512, 512)
            .into_rgba8();
        if img.width() == 0 || img.height() == 0 {
            return None;
        }
        // A browser with nothing to show (a muted hover preview, a page without artwork) hands
        // over its own app icon as the "cover": that is not artwork, so none is shown.
        if is_browser_logo(&img) {
            return None;
        }
        let (x, y, w, h) = content_box(&img);
        let cut = ::image::imageops::crop_imm(&img, x, y, w, h).to_image();
        let n = u64::from((cut.width() * cut.height()).max(1));
        let sum = cut.pixels().fold([0u64; 3], |a, p| {
            [
                a[0] + u64::from(p[0]),
                a[1] + u64::from(p[1]),
                a[2] + u64::from(p[2]),
            ]
        });
        let avg = Color::from_rgb8((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8);
        Some((cut, avg))
    })();
    let mut cache = ART.lock().ok()?;
    // Each entry is up to 512 × 512 pixels (~1 MB): the newest four. The oldest goes first
    // (clearing them all dropped the covers on screen too, decoded again while drawing).
    if !cache.iter().any(|(p, _)| p == path) {
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push((path.to_string(), made.clone()));
    }
    made
}

/// The part of an image inside uniform bars on its edges (at most 40 % cut from each side).
fn content_box(img: &::image::RgbaImage) -> (u32, u32, u32, u32) {
    let (w, h) = img.dimensions();
    let flat = |pixels: &mut dyn Iterator<Item = &::image::Rgba<u8>>| {
        let v: Vec<[i32; 3]> = pixels
            .map(|p| [i32::from(p[0]), i32::from(p[1]), i32::from(p[2])])
            .collect();
        let n = v.len().max(1) as i32;
        let mean = v
            .iter()
            .fold([0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
        let mean = mean.map(|c| c / n);
        // Nearly every pixel within a small distance of the line's mean colour.
        let off = v
            .iter()
            .filter(|p| (0..3).map(|i| (p[i] - mean[i]).abs()).sum::<i32>() > 36)
            .count();
        (off as f32) < v.len() as f32 * 0.02
    };
    let col = |x: u32| flat(&mut (0..h).map(|y| img.get_pixel(x, y)));
    let row = |y: u32| flat(&mut (0..w).map(|x| img.get_pixel(x, y)));
    let (mut l, mut r, mut t, mut b) = (0, w, 0, h);
    while l < w * 2 / 5 && col(l) {
        l += 1;
    }
    while r > w * 3 / 5 && col(r - 1) {
        r -= 1;
    }
    while t < h * 2 / 5 && row(t) {
        t += 1;
    }
    while b > h * 3 / 5 && row(b - 1) {
        b -= 1;
    }
    (l, t, (r - l).max(1), (b - t).max(1))
}

/// Panel width: room for a large cover beside the text.
pub const WIDTH: f32 = crate::theme::tok::PANEL_M;
/// The panel's width with nothing playing.
pub const EMPTY_WIDTH: f32 = 240.0;

/// `a` mixed toward `b` by `t` (0 = a, 1 = b).
fn mix(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgb(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
    )
}

#[cfg(test)]
mod tests {
    use super::content_box;

    #[test]
    fn side_bars_are_cut() {
        // A 160x90 frame: brown bars 50 px wide each side, a varied picture between.
        let img = ::image::RgbaImage::from_fn(160, 90, |x, y| {
            if !(50..110).contains(&x) {
                ::image::Rgba([90, 60, 40, 255])
            } else {
                ::image::Rgba([(x * 3) as u8, (y * 2) as u8, 128, 255])
            }
        });
        let (x, y, w, h) = content_box(&img);
        assert_eq!((x, w), (50, 60));
        assert_eq!((y, h), (0, 90));
    }
}

#[cfg(test)]
mod logo_tests {
    #[test]
    fn the_browsers_icon_is_not_artwork() {
        let Ok(logo) = ::image::open("/usr/share/icons/hicolor/128x128/apps/chromium.png") else {
            return; // Not installed here.
        };
        assert!(super::is_browser_logo(&logo.into_rgba8()));
        let mut photo = ::image::RgbaImage::new(64, 64);
        for (x, y, p) in photo.enumerate_pixels_mut() {
            *p = ::image::Rgba([(x * 4) as u8, (y * 4) as u8, 90, 255]);
        }
        assert!(!super::is_browser_logo(&photo));
    }
}

/// Whether play or pause was asked for and its answer is awaited (tests).
#[cfg(test)]
pub(crate) fn asked(st: &State) -> bool {
    st.want.is_some()
}

/// Space plays or pauses the player in front; the arrows go to the previous or next track.
pub fn key(st: &mut State, k: super::Key, cx: &Cx) -> Action<Message> {
    use super::Key;
    let Some(bus) = cx.media.main().map(|p| p.bus.clone()) else {
        return Action::None;
    };
    let m = match k {
        Key::Space | Key::Enter => Message::PlayPause(bus),
        Key::Left => Message::Previous(bus),
        Key::Right => Message::Next(bus),
        _ => return Action::None,
    };
    update(st, m, cx)
}

/// The media panel on kestrel's own core: the same chips, artwork, words, progress and
/// controls on the artwork's tint, arriving in turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let (panels, cx) = super::cx::of(app);
    let st = &panels.media;
    let s = cx.scheme;
    let msg = |m: Message| App::Panel(super::Message::Media(m));
    let Some(p) = current(st, cx.media) else {
        // Says why it is empty in the panel itself (`ui::empty_reason`).
        return col()
            .w_full()
            .h(96.0)
            .padding(tok::L, tok::NONE)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::label("Nothing is playing", text::BODY, s.ink_dim));
    };
    let bus = p.bus.clone();
    let mut parts = Vec::new();
    if cx.media.players.len() > 1 {
        // Named by app, unless two come from the same app: then by what they play.
        let same_app = |q: &Player| {
            cx.media
                .players
                .iter()
                .filter(|o| o.identity == q.identity)
                .count()
                > 1
        };
        let chips = row().gap(tok::S).children(cx.media.players.iter().map(|q| {
            let on = q.bus == p.bus;
            k::kind(
                row()
                    .key(q.bus.clone())
                    .padding(tok::L, tok::XS)
                    .radius(tok::FULL)
                    .child(k::label(
                        ui::ellipsize(
                            if q.identity.is_empty() || same_app(q) {
                                &q.title
                            } else {
                                &q.identity
                            },
                            22,
                        ),
                        text::SMALL,
                        if on { s.on_accent } else { s.ink_dim },
                    )),
                s,
                if on { Kind::Primary } else { Kind::Tonal },
            )
            .on_press(send(msg(Message::Select(q.bus.clone()))))
        }));
        parts.push(("chips", chips));
    }
    const ART: f32 = 136.0;
    const ART_ROUND: f32 = 16.0;
    // The column beside the artwork, as laid out below (the panel's padding, the artwork and
    // the gap after it): the words and the progress bar fill it. The words were cut 8 px short
    // of it (an older padding).
    let meta_w = WIDTH - 2.0 * tok::PANEL_PAD - ART - tok::XL;
    let text_w = meta_w;
    let mut meta = col().grow().gap(tok::XS);
    // The player's name, and the "Lyrics" switch at the row's end: shown while lyrics are off
    // (to turn them on) or when this song has some (as Apple Music's lyrics button).
    let lyrics = lyrics_on();
    let has_lyrics = st
        .lyrics
        .as_ref()
        .is_some_and(|(key, l)| *key == song(p) && matches!(l, Some(Some(_))));
    let mut tags = row().w_full().center_cross();
    if !p.identity.is_empty() {
        tags = tags.child(
            el().padding(tok::M, tok::XXS)
                .radius(tok::R_CONTROL())
                .fill(rgba(s.ink.scale_alpha(tok::FILL)))
                .child(k::label(p.identity.clone(), text::CAPTION, s.ink_dim)),
        );
    }
    if !lyrics || has_lyrics {
        tags = tags.child(el().grow()).child(
            k::kind(
                el().padding(tok::M, tok::XXS)
                    .radius(tok::R_CONTROL())
                    .child(k::label(
                        "Lyrics",
                        text::CAPTION,
                        if lyrics { s.on_accent } else { s.ink_dim },
                    )),
                s,
                if lyrics { Kind::Primary } else { Kind::Tonal },
            )
            .key("lyrics-switch")
            .on_press(send(msg(Message::ShowLyrics(!lyrics)))),
        );
    }
    if !p.identity.is_empty() || !lyrics || has_lyrics {
        meta = meta.child(tags);
    }
    meta = meta.children(
        ui::two_lines(&p.title, text::BODY, text_w)
            .lines()
            .map(|l| k::label_w(l.to_string(), text::BODY, s.ink, theme::SEMIBOLD))
            .collect::<Vec<_>>(),
    );
    if !p.artist.is_empty() {
        meta = meta.child(k::label(
            ui::fit(&p.artist, text::SMALL, text_w),
            text::SMALL,
            s.ink_dim,
        ));
    }
    // Where the song is: the last read position, moved on by the time since while it plays.
    let pos = st
        .position
        .map(|(pos, at)| {
            if playing(st, p) {
                pos + at.elapsed().as_micros() as i64
            } else {
                pos
            }
        })
        .unwrap_or(0);
    // Progress, when the player reports a length.
    if p.length > 0 && !cx.length_unreliable.contains(&p.bus) {
        let pos = pos.min(p.length);
        let frac = pos as f32 / p.length as f32;
        let b2 = bus.clone();
        meta = meta.child(el().h(tok::XS)).child(
            col()
                .w_full()
                .gap(tok::XS)
                .child(k::slider(
                    frac,
                    meta_w,
                    6.0,
                    (s.ink.scale_alpha(tok::SELECTED), s.accent),
                    move |o, f| o.messages.push(msg(Message::Seek(b2.clone(), f))),
                ))
                .child(
                    row()
                        .w_full()
                        .child(k::figures(
                            clock(pos),
                            text::CAPTION,
                            s.ink_faint,
                            theme::MEDIUM,
                        ))
                        .child(el().grow())
                        .child(k::figures(
                            clock(p.length),
                            text::CAPTION,
                            s.ink_faint,
                            theme::MEDIUM,
                        )),
                ),
        );
    }
    let side = |i: Icon, m: Option<Message>| {
        let b = k::kind(
            el().size(36.0, 36.0)
                .center()
                .radius(tok::FULL)
                .child(k::icon(
                    i,
                    tok::ICON_M,
                    if m.is_some() { s.ink } else { s.ink_faint },
                )),
            s,
            Kind::Ghost,
        );
        match m {
            Some(m) => b.on_press(send(msg(m))),
            None => b,
        }
    };
    let play = k::kind(
        el().size(48.0, 48.0)
            .center()
            .radius(tok::FULL)
            .child(k::icon(
                if playing(st, p) {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                tok::ICON_L,
                s.on_accent,
            )),
        s,
        Kind::Primary,
    )
    .on_press(send(msg(Message::PlayPause(bus.clone()))));
    meta = meta.child(
        row()
            .w_full()
            .gap(tok::L)
            .center()
            .child(side(
                Icon::SkipBack,
                p.can_prev.then(|| Message::Previous(bus.clone())),
            ))
            .child(play)
            .child(side(
                Icon::SkipForward,
                p.can_next.then(|| Message::Next(bus.clone())),
            )),
    );
    let art = art_pixmap(p, ART, ART_ROUND).map_or_else(
        || {
            // No cover: a quiet square with the music glyph (an empty grey square read as a
            // picture that failed to load).
            el().size(ART, ART)
                .radius(ART_ROUND)
                .fill(rgba(s.ink.scale_alpha(tok::FILL)))
                .center()
                .child(k::icon(Icon::Music, tok::ICON_HERO, s.ink_faint))
        },
        kestrel_ui::image,
    );
    parts.push((
        "now",
        row()
            .w_full()
            .gap(tok::XL)
            .center_cross()
            .child(art)
            .child(meta),
    ));
    if let Some(block) = lyrics.then(|| lyrics_view(st, p, pos, s)).flatten() {
        parts.push(("lyrics", block));
    }
    // The panel takes a deep tint of the artwork's own colour (right) into the panel's base
    // (left); frosted, a soft wash over the real blur.
    let tint = art_colour(p).map(|c| {
        if crate::theme::glass() {
            s.fade(c.scale_alpha(0.32))
        } else {
            s.fade(mix(c, s.base, 0.72))
        }
    });
    let base = if crate::theme::glass() {
        Color::TRANSPARENT
    } else {
        s.fade(s.base)
    };
    let mut root = col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .radius(tok::R_PANEL());
    if let Some(deep) = tint {
        root = root.fill(rgba(base)).gradient_across(rgba(deep));
    }
    root.children(parts.into_iter().map(|(key, e)| section(e, key)))
}

/// The synced lyrics under the song (Apple Music's and Spotify's): the line being sung, bright,
/// and the next one, faint, in two fixed rows; when a line ends, the old one fades away
/// upwards as the new one rises into its place (each row a whole: a row that changed its
/// words in place had its wrapped lines slide over each other), so the words scroll as the
/// song goes. Only for a
/// song that has synced lyrics, once the position is known.
fn lyrics_view(
    st: &State,
    p: &Player,
    pos_us: i64,
    s: crate::theme::Scheme,
) -> Option<crate::ui::core::View> {
    use crate::modules::kit::spring;
    use crate::ui::core::{self as k};
    use kestrel_ui::{Motion, col};
    let (key, Some(Some(lines))) = st.lyrics.as_ref()? else {
        return None;
    };
    if *key != song(p) || st.position.is_none() {
        return None;
    }
    let ms = (pos_us / 1000).max(0) as u64;
    let now = crate::services::lyrics::at(lines, ms);
    // Before the first line, the first waits in the second row.
    let first = now.unwrap_or(0);
    let width = WIDTH - 2.0 * tok::PANEL_PAD;
    // One line of words' height.
    const LINE: f32 = text::BODY * 1.45;
    let line = |i: usize, current: bool| {
        // A pause in the song shows as a quiet dot, not an empty row; after the last line,
        // nothing.
        let words = lines.get(i).map_or(
            "",
            |(_, w)| {
                if w.is_empty() { "\u{2022}" } else { w.as_str() }
            },
        );
        // The line being sung wraps onto a second line rather than being cut; the next one
        // shows how it starts.
        let shown: Vec<String> = if current {
            ui::two_lines(words, text::BODY, width)
                .lines()
                .map(str::to_string)
                .collect()
        } else {
            vec![ui::fit(words, text::BODY, width)]
        };
        let mut e = col()
            // Keyed by its line alone: as the song goes on, the next line rises into the
            // sung line's place and brightens (one element, gliding), instead of vanishing
            // and coming back a moment later in the other row.
            .key(format!("line-{i}"))
            .w_full()
            .h(if current { 2.0 * LINE } else { LINE })
            .center()
            .children(shown.into_iter().map(|t| {
                k::label_w(
                    t,
                    text::BODY,
                    if current { s.ink } else { s.ink_faint },
                    theme::SEMIBOLD,
                )
            }))
            .away(kestrel_ui::Away::FADE.rise(tok::S))
            .exit(kestrel_ui::Away::FADE.rise(-tok::S));
        if let Some(m) = spring(tok::SPRING_SNAP) {
            let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
            e = e
                .motion(m)
                .tones(Motion::EaseOut(secs(tok::MORPH_IN)))
                // The new next line waits until the risen one has left its row.
                .enter(Motion::EaseOut(secs(tok::MORPH_IN)).after(secs(tok::MORPH_WAIT)))
                .leave(Motion::EaseOut(secs(tok::MORPH_OUT)));
        }
        e
    };
    let rows: Vec<_> = match now {
        Some(i) => vec![line(i, true), line(i + 1, false)],
        None => vec![
            col().key("before").w_full().h(text::BODY * 1.6),
            line(first, false),
        ],
    };
    Some(col().w_full().gap(tok::XXS).children(rows))
}
