//! What plays, as the Desk's Now (its section and page) and the island show it: the player
//! chosen, where its song is, what was asked of it, its synced lyrics and its artwork (decoded,
//! trimmed and kept off the UI thread).

use super::action::Action;
use super::cx::Cx;
use crate::services::mpris::{self, Player};
use crate::theme::Color;
use kestrel_runtime::Task;

#[derive(Default)]
pub struct State {
    /// Player chosen with the chips (bus name).
    pub selected: Option<String>,
    /// Where the song is, as the page's own clock has it (none before the first read).
    pub position: Option<Clock>,
    /// Play or pause pressed (the player's bus, playing wanted, when): shown at once, until
    /// the player says so itself or for at most `WANT`. The player's own state is never
    /// written ahead of it (it is the truth; this is only what was asked).
    want: Option<(String, bool, std::time::Instant)>,
    /// The song's place being dragged (the player's bus, how far along): shown, its lyrics
    /// too, while the player is told only once, when it is let go (as Spotify's and Apple
    /// Music's sliders). Told on every pointer move, the player's late answers to the earlier
    /// moves moved the place and the lyric line back and forth (a report 2026-12-16).
    scrub: Option<(String, f32)>,
    /// A seek asked (when): reads that disagree are the player's answers from before it,
    /// not taken for `SEEK_HOLD`, until one agrees.
    sought: Option<std::time::Instant>,
    /// The song whose synced lyrics were asked for ("artist\ttitle") and the answer, once it
    /// came (`services::lyrics`; kept there for the session, so a reopen has them at once).
    lyrics: Option<(String, Option<Option<Lyrics>>)>,
}

type Lyrics = std::sync::Arc<crate::services::lyrics::Lines>;

/// The page's clock of the song: where it was (µs) at `at`, and whether it runs from there.
/// Set again at each read, at a play or pause pressed and at a seek, each time from where it
/// is then: a pause kept the last read position, up to 2 s old (the time, the place and the
/// lyric line went back, then forward when the player answered), and a play counted the
/// whole pause as played (forward, then back) (a report 2026-12-16).
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pos: i64,
    at: std::time::Instant,
    running: bool,
}

impl Clock {
    fn new(pos: i64, running: bool) -> Clock {
        Clock {
            pos,
            at: std::time::Instant::now(),
            running,
        }
    }

    /// Where the song is now.
    fn now(self) -> i64 {
        if self.running {
            self.pos + self.at.elapsed().as_micros() as i64
        } else {
            self.pos
        }
    }
}

/// What a song is known by for its lyrics.
fn song(p: &Player) -> String {
    format!("{}\t{}", p.artist, p.title)
}

/// `p`'s synced lyrics, once they came and its place is known (none: it has none, or they are
/// still asked for, or where the song is is not read yet).
pub fn lyrics<'a>(st: &'a State, p: &Player) -> Option<&'a crate::services::lyrics::Lines> {
    match st.lyrics.as_ref()? {
        (key, Some(Some(lines)))
            if *key == song(p) && (st.position.is_some() || scrubbing(st, p)) =>
        {
            Some(lines)
        }
        _ => None,
    }
}

/// Whether the lyrics have their room for `p`'s song: they are on, and the song has some or
/// they are still asked for. The room stays while they come and while the song's place is
/// read (after a skip or another player chosen), so the page never shrinks and grows back
/// under them; only a song found to have none gives it up.
pub fn lyrics_room(st: &State, p: &Player) -> bool {
    lyrics_on()
        && st
            .lyrics
            .as_ref()
            .is_some_and(|(key, lines)| *key == song(p) && !matches!(lines, Some(None)))
}

/// The Desk closed: a drag of the song's place still held goes with it, untold (closed
/// mid-drag, the place stayed where it was dragged).
pub fn closed(st: &mut State) {
    st.scrub = None;
}

/// Whether `p`'s place is being dragged.
fn scrubbing(st: &State, p: &Player) -> bool {
    st.scrub.as_ref().is_some_and(|(bus, _)| *bus == p.bus)
}

const WANT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long after a seek a read that disagrees is taken as the player's answer from before it
/// (a browser lands a seek only once the video has buffered there: seconds).
const SEEK_HOLD: std::time::Duration = std::time::Duration::from_secs(4);

/// Where `p`'s song is (µs): where it is dragged to, else the page's clock (0 before the
/// first read).
pub fn position(st: &State, p: &Player) -> i64 {
    if let Some((_, f)) = st.scrub.as_ref().filter(|(bus, _)| *bus == p.bus) {
        return (f64::from(*f) * p.length as f64) as i64;
    }
    st.position.map_or(0, Clock::now)
}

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
    /// The song's place dragged this far along (0 to 1): shown, not told yet.
    Seek(String, f32),
    /// The drag let go: the player is told where.
    SeekDone(String),
    Position(Option<i64>),
    /// A song's synced lyrics came (none: it has none).
    Lyrics(String, Option<Lyrics>),
    Poll,
    /// Where the song is read, and nothing else: on every change of the players (a play, a
    /// pause, a new song, a seek made in the player), whatever shows, so the song's clock is
    /// right before anything shows it. The Desk opened with no clock read showed 0:00 on its
    /// first frame and the real place 16 ms later (rig 2026-12-18, reported as "the media player
    /// glitches when opened").
    Locate,
    /// Redraw the moving progress between position reads.
    Tick,
    /// The "Lyrics" switch: lyrics shown (and asked for) or not, kept across restarts.
    ShowLyrics(bool),
}

/// When the next lyric line of `p`'s song starts: the line (what the wake is known by, with
/// the song) and how long until it, while its lyrics are shown and it plays. The page wakes
/// then (`time::once_at`), so a line comes on time; on the second's tick it came up to a
/// second late.
pub fn next_line(st: &State, p: &Player) -> Option<(String, usize, std::time::Duration)> {
    if !playing(st, p) || scrubbing(st, p) {
        return None;
    }
    let lines = lyrics(st, p)?;
    let ms = (position(st, p) / 1000).max(0) as u64;
    let next = crate::services::lyrics::at(lines, ms).map_or(0, |i| i + 1);
    let (start, _) = lines.get(next)?;
    Some((
        song(p),
        next,
        std::time::Duration::from_millis(start.saturating_sub(ms)),
    ))
}

/// Whether lyrics are on (the Now page's "Lyrics" switch, kept in state.toml).
pub fn lyrics_on() -> bool {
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
            st.scrub = None;
            return Action::Run(Task::done(Message::Poll));
        }
        Message::PlayPause(b) => {
            if let Some(p) = cx.media.players.iter().find(|p| p.bus == b) {
                let want = !playing(st, p);
                st.want = Some((b.clone(), want, std::time::Instant::now()));
                // The clock stops or starts where the song is now.
                st.position = st.position.map(|c| Clock::new(c.now(), want));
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
        Message::Seek(b, frac) => st.scrub = Some((b, frac.clamp(0.0, 1.0))),
        Message::SeekDone(b) => {
            let to = st.scrub.take().filter(|(bus, _)| *bus == b);
            if let Some((_, frac)) = to
                && let Some(p) = cx.media.players.iter().find(|p| p.bus == b)
            {
                let pos = (f64::from(frac) * p.length as f64) as i64;
                st.position = Some(Clock::new(pos, playing(st, p)));
                st.sought = Some(std::time::Instant::now());
                return run(mpris::Command::Seek(b, pos));
            }
        }
        Message::Position(p) => {
            let playing = current(st, cx.media).is_some_and(|q| playing(st, q));
            let ours = st.position.map(Clock::now);
            let held = st.sought.is_some_and(|at| at.elapsed() < SEEK_HOLD);
            // Set again from where it is, running as the player is now (a play or pause made
            // elsewhere, a media key, the browser's page, is taken up here).
            st.position = match (p, ours) {
                // Close to the page's own clock: the clock goes on unbroken, and a seek is
                // done (the player is where it was sent).
                (Some(read), Some(ours)) if (read - ours).abs() < DRIFT_US => {
                    st.sought = None;
                    Some(Clock::new(ours, playing))
                }
                // Just after a seek: the player's answer from before it.
                (Some(_), Some(ours)) if held => Some(Clock::new(ours, playing)),
                (read, _) => read.map(|r| Clock::new(r, playing)),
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
        Message::Locate => {
            if let Some(p) = current(st, cx.media) {
                return Action::Run(Task::perform(
                    mpris::position(p.bus.clone()),
                    Message::Position,
                ));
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

/// A new song playing: its lyrics are asked for now, so Desk › Now opens with them on its
/// first frame (asked when it opened, they came a moment later and the page grew).
pub fn prefetch(st: &mut State, media: &mpris::State) -> Option<Task<Message>> {
    let p = current(st, media).filter(|p| p.playing)?;
    lyrics_for(st, p)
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

pub fn art_at(path: &str, size: f32, radius: f32) -> Option<crate::ui::Picture> {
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
pub fn art_pixmap(p: &Player, size: f32, radius: f32) -> Option<crate::ui::Picture> {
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
#[cfg(any(test, feature = "testing"))]
pub fn asked(st: &State) -> bool {
    st.want.is_some()
}

/// Space plays or pauses the player shown; the arrows go to the previous or next track.
pub fn key(st: &mut State, k: super::Key, cx: &Cx) -> Action<Message> {
    use super::Key;
    let Some(bus) = current(st, cx.media).map(|p| p.bus.clone()) else {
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
