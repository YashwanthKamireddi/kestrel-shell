//! Where the music's song is and its synced lyrics, for the lock's music card: the place read
//! from the player (`mpris::position`) and run on from there by the lock's own clock, as the
//! Desk's Now does (`panels::media::Clock`), and the lines from LRCLIB (`services::lyrics`,
//! kept per song for the session), asked only while lyrics are on (the Now page's switch).
//! None of it is on the password's path: a player or LRCLIB that never answers leaves the card
//! without a line or a place.

use crate::services::lyrics::{self, Lines};
use crate::services::mpris::{self, Player};
use std::sync::Arc;
use std::time::Instant;

use super::Message;
use kestrel_runtime::Task;

/// The song followed: what it is known by, where it was at `at` (µs) and whether it runs from
/// there, and its lines once they came.
#[derive(Default)]
pub struct Song {
    key: String,
    pos: i64,
    at: Option<Instant>,
    running: bool,
    lyrics: Option<Arc<Lines>>,
}

/// What a song is known by ("artist\ttitle").
fn key(p: &Player) -> String {
    format!("{}\t{}", p.artist, p.title)
}

impl Song {
    /// The player's state came: a new song is followed from its start (its place and lines
    /// asked), the same one has its place read again (a pause, a seek, a play elsewhere).
    pub fn follow(&mut self, p: Option<&Player>) -> Task<Message> {
        let Some(p) = p.filter(|p| !p.title.is_empty()) else {
            *self = Song::default();
            return Task::none();
        };
        let k = key(p);
        let bus = p.bus.clone();
        let read = {
            let k = k.clone();
            Task::perform(mpris::position(bus), move |at| {
                Message::Position(k.clone(), at)
            })
        };
        if k == self.key {
            self.running = p.playing;
            return read;
        }
        *self = Song {
            key: k.clone(),
            running: p.playing,
            ..Song::default()
        };
        if !crate::panels::media::lyrics_on() || p.artist.is_empty() {
            return read;
        }
        if let Some(kept) = lyrics::kept(&p.artist, &p.title) {
            self.lyrics = kept.map(Arc::new);
            return read;
        }
        let ask = lyrics::fetch(
            p.artist.clone(),
            p.title.clone(),
            p.album.clone(),
            (p.length / 1_000_000).max(0) as u64,
        );
        Task::batch([
            read,
            Task::perform(ask, move |l| Message::Lyrics(k.clone(), l)),
        ])
    }

    /// The player said where its song is.
    pub fn placed(&mut self, k: &str, at: Option<i64>) {
        if k == self.key
            && let Some(at) = at
        {
            self.pos = at;
            self.at = Some(Instant::now());
        }
    }

    /// LRCLIB answered.
    pub fn lines(&mut self, k: &str, lines: Option<Lines>) {
        if k == self.key {
            self.lyrics = lines.map(Arc::new);
        }
    }

    /// Where the song is now (µs), once its place was read.
    pub fn now(&self) -> Option<i64> {
        let at = self.at?;
        Some(if self.running {
            self.pos + at.elapsed().as_micros() as i64
        } else {
            self.pos
        })
    }

    /// The line being sung now, if it has lyrics and one has started (an empty line is a
    /// pause: none).
    pub fn line(&self) -> Option<&str> {
        let lines = self.lyrics.as_ref()?;
        let ms = (self.now()? / 1000).max(0) as u64;
        let (_, words) = lines.get(lyrics::at(lines, ms)?)?;
        (!words.is_empty()).then_some(words.as_str())
    }
}
