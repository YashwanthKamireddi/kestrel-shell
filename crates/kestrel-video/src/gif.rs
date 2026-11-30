//! Animated GIFs (Lively's `gif` wallpapers, plain `.gif` files), decoded on the CPU in pure
//! Rust: the `image` crate's GIF decoder (over the `gif` crate) composes each frame onto the
//! whole canvas (its disposal methods, its transparency), so every picture handed out is a
//! complete RGBA canvas the renderer uploads as one texture.
//!
//! Timing follows the browsers, since GIFs are made for them: a frame delay of 10 ms or less
//! (0 or 1 hundredth: under 20 ms) is shown for 100 ms, as Firefox, Chromium and WebKit do
//! (their comment: "many annoying ads specify a 0 duration to make an image flash as quickly
//! as possible"), and the NETSCAPE2.0 loop count is honoured: none means once, 0 means
//! forever, n means n more times.

use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use image::AnimationDecoder;

/// A delay shorter than this is shown for [`SLOW`] (the browsers' rule).
const FAST: Duration = Duration::from_millis(20);
const SLOW: Duration = Duration::from_millis(100);

/// Whether a file starting with `head` is a GIF (`GIF87a` / `GIF89a`).
pub fn is_gif(head: &[u8]) -> bool {
    head.len() >= 6 && (&head[..6] == b"GIF87a" || &head[..6] == b"GIF89a")
}

/// How many times the animation plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plays {
    Forever,
    /// This many times in all (at least 1).
    Times(u32),
}

/// A frame's delay as it is shown.
pub fn shown_delay(delay: Duration) -> Duration {
    if delay < FAST { SLOW } else { delay }
}

/// One composed frame: the whole canvas, straight RGBA, top row first.
pub struct Canvas {
    pub rgba: Arc<[u8]>,
    pub delay: Duration,
}

/// A GIF's header and its open file. Its frames are read on the thread that plays it
/// (`frames`: the decoder is not `Send`).
pub struct Gif {
    file: File,
    pub size: (u32, u32),
    pub plays: Plays,
}

/// A GIF's frames, one at a time (the decoder keeps only the canvas it composes onto).
pub struct Frames {
    frames: Option<image::Frames<'static>>,
    size: (u32, u32),
}

impl Gif {
    /// Reads `path`'s header: its size and loop count (no frame is decoded yet).
    pub fn open(path: &Path) -> Result<Gif, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let header = gif::DecodeOptions::new()
            .read_info(BufReader::new(file.try_clone().map_err(|e| e.to_string())?))
            .map_err(|e| format!("gif: {e}"))?;
        let size = (u32::from(header.width()), u32::from(header.height()));
        if size.0 == 0 || size.1 == 0 {
            return Err("gif: no picture".into());
        }
        // The `gif` crate says Finite(0) when there is no NETSCAPE2.0 block (play once),
        // Infinite for a loop count of 0, Finite(n) for n more plays.
        let plays = match header.repeat() {
            gif::Repeat::Infinite => Plays::Forever,
            gif::Repeat::Finite(n) => Plays::Times(u32::from(n) + 1),
        };
        Ok(Gif { file, size, plays })
    }

    /// Its frames from the first (the same open file: a deleted or moved file still plays).
    pub fn frames(&self) -> Result<Frames, String> {
        let mut f = self.file.try_clone().map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let decoder = image::codecs::gif::GifDecoder::new(BufReader::new(f))
            .map_err(|e| format!("gif: {e}"))?;
        Ok(Frames {
            frames: Some(decoder.into_frames()),
            size: self.size,
        })
    }
}

impl Iterator for Frames {
    type Item = Result<Canvas, String>;

    /// The next composed frame; `None` at the end of the animation (or after an error).
    fn next(&mut self) -> Option<Result<Canvas, String>> {
        let frame = match self.frames.as_mut()?.next()? {
            Ok(f) => f,
            Err(e) => {
                self.frames = None;
                return Some(Err(format!("gif: {e}")));
            }
        };
        let (n, d) = frame.delay().numer_denom_ms();
        let delay = Duration::from_secs_f64(f64::from(n) / f64::from(d.max(1)) / 1e3);
        let buf = frame.into_buffer();
        if buf.dimensions() != self.size {
            self.frames = None;
            return Some(Err("gif: a frame of another size".into()));
        }
        Some(Ok(Canvas {
            rgba: Arc::from(buf.into_raw()),
            delay: shown_delay(delay),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_delays_are_slowed_as_browsers_do() {
        assert_eq!(shown_delay(Duration::ZERO), SLOW);
        assert_eq!(shown_delay(Duration::from_millis(10)), SLOW);
        assert_eq!(
            shown_delay(Duration::from_millis(20)),
            Duration::from_millis(20)
        );
        assert_eq!(
            shown_delay(Duration::from_millis(70)),
            Duration::from_millis(70)
        );
    }

    #[test]
    fn gif_by_its_first_bytes() {
        assert!(is_gif(b"GIF89a\x01\x00"));
        assert!(is_gif(b"GIF87a"));
        assert!(!is_gif(b"GIF8"));
        assert!(!is_gif(b"\x89PNG\r\n"));
    }
}
