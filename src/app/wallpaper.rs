//! The wallpaper: reading and scaling the picture off the UI thread, and its cache. The
//! picture is kept while shown (it was let go after a guessed 3 s to save 8 MB, which left the
//! GPU renderer, that uploads pictures in the background, with nothing to draw).

use super::*;

/// Where the screen-sized copy of `path` is kept: named by the file, its size and its time, so
/// an edited or replaced picture is never shown stale.
pub(crate) fn wallpaper_cache_path(path: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok()?.hash(&mut h);
    Some(wallpaper_cache_dir()?.join(format!("wallpaper-{:016x}.rgba", h.finish())))
}

/// The cached copy: "KWP2", width, height, the colour seed (three f32 and the source colour as
/// a u32, 0xFFFFFFFF for none), then RGBA pixels.
pub(crate) fn wallpaper_cache_read(
    path: &std::path::Path,
) -> Option<(image::DynamicImage, crate::theme::Seed)> {
    cache_file_read(&wallpaper_cache_path(path)?)
}

/// The last picture kestrel showed as a wallpaper (its newest cached copy), other than
/// `except`'s: what stays on screen when the wallpaper asked for cannot show anything yet or
/// at all (a clip never played that fails before its first picture, a file deleted or on a
/// drive not mounted). The cache keeps one wallpaper's copy, so this is the one before the
/// current, until the current has its own.
pub(crate) fn wallpaper_cache_last(
    except: Option<&std::path::Path>,
) -> Option<(image::DynamicImage, crate::theme::Seed)> {
    let own = except.and_then(wallpaper_cache_path);
    cache_file_read(&newest_cache(&wallpaper_cache_dir()?, own.as_deref())?)
}

/// The newest wallpaper copy in `dir` other than `own`.
fn newest_cache(
    dir: &std::path::Path,
    own: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("wallpaper-") && n.ends_with(".rgba") && Some(e.path().as_path()) != own
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()
        .map(|(_, p)| p)
}

fn wallpaper_cache_dir() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| std::path::PathBuf::from(p).join(".cache")))?;
    Some(base.join("kestrel"))
}

fn cache_file_read(file: &std::path::Path) -> Option<(image::DynamicImage, crate::theme::Seed)> {
    let bytes = std::fs::read(file).ok()?;
    let rest = bytes.strip_prefix(b"KWP2")?;
    let u = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(rest.get(i..i + 4)?.try_into().ok()?))
    };
    let f = |i: usize| -> Option<f32> {
        Some(f32::from_le_bytes(rest.get(i..i + 4)?.try_into().ok()?))
    };
    let (w, h) = (u(0)?, u(4)?);
    let seed = crate::theme::Seed {
        hue: f(8)?,
        chroma: f(12)?,
        coverage: f(16)?,
        source: Some(u(20)?).filter(|&s| s != u32::MAX),
    };
    let px = rest.get(24..)?.to_vec();
    let img = image::RgbaImage::from_raw(w, h, px)?;
    Some((image::DynamicImage::ImageRgba8(img), seed))
}

pub(crate) fn wallpaper_cache_write(
    path: &std::path::Path,
    img: &image::DynamicImage,
    seed: crate::theme::Seed,
) {
    let Some(file) = wallpaper_cache_path(path) else {
        return;
    };
    let Some(dir) = file.parent() else {
        return;
    };
    // One wallpaper's copy at a time: older ones go.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name();
            if n.to_string_lossy().starts_with("wallpaper-") && e.path() != file {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let rgba = img.to_rgba8();
    let mut out = Vec::with_capacity(24 + rgba.len());
    out.extend_from_slice(b"KWP2");
    out.extend_from_slice(&rgba.width().to_le_bytes());
    out.extend_from_slice(&rgba.height().to_le_bytes());
    for v in [seed.hue, seed.chroma, seed.coverage] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&seed.source.unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(rgba.as_raw());
    // Whole (its temporary name is hidden, so the clean-up above never takes another load's).
    if let Err(e) = crate::services::files::write_atomic(&file, &out) {
        log::warn!("wallpaper cache: {e}");
    }
}

/// A new wallpaper fading in over the old one, as macOS changes its desktop picture: the new
/// picture on a surface of its own above the old, the compositor blending it in on its GPU
/// (`wp-alpha-modifier-v1`, `Stills::set_alpha`), so nothing is redrawn during the fade (each
/// frame is one commit); then the old surface goes. Hyprland draws later surfaces of one layer
/// above earlier ones.
pub(crate) struct WallpaperFade {
    /// The new picture's surfaces, one per screen.
    incoming: Vec<SurfaceId>,
    /// The old picture's, kept as they are under the new until covered.
    leaving: Vec<SurfaceId>,
    /// When it began: the fade starts once the new picture is on every screen.
    made: Instant,
    start: Option<Instant>,
}

/// The longest a new picture's surfaces are waited for before the old ones go anyway.
const FADE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The same for a live wallpaper with no still yet: its first picture is decoded first (0.2-1 s
/// cold, more under load), shown over the old picture as soon as it is. Past this (or when it
/// fails) the last picture shown stands in for its still (`App::live_fallback_due`), and the
/// fade waits `FADE_WAIT` more for that: the old surfaces never go before the new ones show
/// something.
pub(crate) const LIVE_FADE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl App {
    /// The wallpaper is about to change to a new picture: each screen's wallpaper surface
    /// is kept as the old one, and a new one made above it that the picture fades in on.
    /// Nothing when the wallpaper was not on screen yet, or motion is off (it changes at once).
    pub(crate) fn fade_wallpaper(&mut self) -> Task<Message> {
        let finished = self.end_wallpaper_fade();
        let shown: Vec<SurfaceId> = self
            .roles
            .iter()
            .filter(|(id, (_, r))| *r == Role::Wallpaper && self.wall_shown(**id))
            .map(|(id, _)| *id)
            .collect();
        if self.wallpaper_id == 0
            || shown.is_empty()
            || crate::motion::secs(crate::theme::tok::WALLPAPER_FADE) <= 0.0
        {
            return finished;
        }
        let mut tasks = vec![finished];
        let mut incoming = Vec::new();
        for old in &shown {
            let Some((out, _)) = self.roles.get(old).copied() else {
                continue;
            };
            self.roles.insert(*old, (out, Role::WallpaperOld));
            // The outgoing clip fades out as a still: one clip decodes through the fade.
            self.lives.hold(*old);
            let (id, task) = new_layer_surface(surfaces::wallpaper_settings(out));
            self.roles.insert(id, (out, Role::Wallpaper));
            if let Some(o) = self.outputs.iter_mut().find(|o| o.id == out) {
                o.surfaces.push(id);
            }
            // Still or live, whichever it turns out to be.
            self.stills.fade_in(id);
            self.lives.fade_in(id);
            incoming.push(id);
            tasks.push(task);
        }
        self.wallpaper_fade = Some(WallpaperFade {
            incoming,
            leaving: shown,
            made: Instant::now(),
            start: None,
        });
        Task::batch(tasks)
    }

    /// A frame of the fade: the new picture's opacity, eased (in and out, as a cross-fade);
    /// at its end, or when the compositor cannot fade, the old surfaces go.
    pub(crate) fn wallpaper_fade_frame(&mut self) -> Task<Message> {
        // Whether the incoming wallpaper is live: from what the wallpaper is, not from whether
        // the live host holds the new surface yet (it takes it only once configured; asked
        // before that, a slow start was taken for a still, given only `FADE_WAIT`, and the
        // fade gave up before the clip's first picture).
        let live_in = self.wallpaper_fade.is_some() && self.live.current.is_some();
        let wait = if live_in {
            LIVE_FADE_WAIT + FADE_WAIT
        } else {
            FADE_WAIT
        };
        let all_shown = self
            .wallpaper_fade
            .as_ref()
            .is_some_and(|f| f.incoming.iter().all(|id| self.wall_shown(*id)));
        let Some(f) = self.wallpaper_fade.as_mut() else {
            return Task::none();
        };
        let start = match f.start {
            Some(t) => t,
            None if all_shown => {
                f.start = Some(Instant::now());
                Instant::now()
            }
            None if f.made.elapsed() > wait => return self.end_wallpaper_fade(),
            None => return Task::none(),
        };
        let total = crate::motion::secs(crate::theme::tok::WALLPAPER_FADE).max(0.001);
        let t = (start.elapsed().as_secs_f32() / total).min(1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let incoming = f.incoming.clone();
        let faded = incoming.iter().all(|id| self.wall_alpha(*id, eased));
        if t >= 1.0 || !faded {
            return self.end_wallpaper_fade();
        }
        Task::none()
    }

    /// Whether wallpaper surface `id` shows its picture (a still one, or a live one's still or
    /// first live picture).
    pub(crate) fn wall_shown(&self, id: SurfaceId) -> bool {
        self.stills.shown(id).is_some() || self.lives.shown(id)
    }

    /// Whether a live wallpaper with no still of its own shows the last picture in its place
    /// now: with no cross-fade under way (at start, after one), once the fade has waited
    /// `LIVE_FADE_WAIT` for its first picture, or when it failed. During the wait the old
    /// picture is still on screen below, and the new one fades in over it when decoded.
    pub(crate) fn live_fallback_due(&self) -> bool {
        self.live.failed.is_some()
            || self
                .wallpaper_fade
                .as_ref()
                .is_none_or(|f| f.made.elapsed() >= LIVE_FADE_WAIT)
    }

    /// Wallpaper surface `id` at `opacity`, still or live; false when it cannot be.
    pub(crate) fn wall_alpha(&mut self, id: SurfaceId, opacity: f32) -> bool {
        // Both hosts hear it, whichever holds the surface now: a clip slower to its first
        // picture than the fade fades in as its still (the still host's), and its live thread
        // takes the surface over afterwards. Told only to the still host, the live host still
        // had it as fading and started it see-through, with nothing left to raise it: a black
        // wallpaper "playing" until a restart (a report 2026-12-01, a clip that took 1 s).
        let live = self.lives.set_alpha(id, opacity);
        let still = self.stills.set_alpha(id, opacity);
        if self.lives.has(id) { live } else { still }
    }

    /// The fade ends: the new picture whole, the old surfaces gone.
    pub(crate) fn end_wallpaper_fade(&mut self) -> Task<Message> {
        let Some(f) = self.wallpaper_fade.take() else {
            return Task::none();
        };
        for id in &f.incoming {
            self.wall_alpha(*id, 1.0);
        }
        Task::batch(f.leaving.into_iter().map(|id| {
            self.roles.remove(&id);
            for o in &mut self.outputs {
                o.surfaces.retain(|s| *s != id);
            }
            destroy_layer_surface(id)
        }))
    }
}

/// The configured wallpaper read off the UI thread. The accent chosen in Settings, if any:
/// the colours are worked out here too and arrive with the picture. A clip is checked against
/// the GPU that decodes it (`[live] render_node`) before it replaces the wallpaper.
pub(crate) fn load_wallpaper(config: &config::Config) -> Task<Message> {
    let Some(path) = config.wallpaper.clone() else {
        return Task::none();
    };
    let accent = config.accent.clone();
    let node = super::live::render_node(&config.live);
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let path = config::expand(&path);
                let picture = |(img, seed): (image::DynamicImage, crate::theme::Seed)| {
                    let rgba = img.into_rgba8();
                    let (w, h) = rgba.dimensions();
                    let pixels = crate::render::pixmap(w, h, rgba.into_raw())?;
                    let colours = super::system::colours(seed, accent.as_deref());
                    Some((seed, Arc::new(Wallpaper { pixels }), colours))
                };
                // Not there (deleted, renamed, on a drive not mounted): the last picture shown
                // stays on screen, and says why.
                if let Err(e) = std::fs::metadata(&path) {
                    let last = wallpaper_cache_last(None).and_then(picture);
                    return Some(Message::Live(super::live::Msg::Missing(
                        path,
                        e.to_string(),
                        last.map(Box::new),
                    )));
                }
                // A video, a GIF or a shader: live (`app::live`), its still from the cache if
                // the first picture was read back before.
                if let Some(kind) = super::live::kind_of(&path) {
                    let poster = wallpaper_cache_read(&path).and_then(picture);
                    // A clip never played (no still yet) is checked before it replaces the
                    // wallpaper: one that cannot be read leaves the old one up.
                    if kind == super::live::Kind::Video
                        && poster.is_none()
                        && let Err(why) = kestrel_video::playable(&path, &node)
                    {
                        return Some(Message::Live(super::live::Msg::Unplayable(path, why)));
                    }
                    // Without a still of its own, the last picture shown stands in for one
                    // until its first picture, and for good if it never has one.
                    let fallback = poster
                        .is_none()
                        .then(|| wallpaper_cache_last(Some(&path)).and_then(picture))
                        .flatten()
                        .map(|(_, wall, _)| wall);
                    let shader = (kind == super::live::Kind::Shader)
                        .then(|| super::live::read_shader(&path));
                    return Some(Message::Live(super::live::Msg::Loaded(
                        super::live::Shared(Arc::new(super::live::Loaded {
                            path,
                            kind,
                            poster,
                            fallback,
                            shader,
                        })),
                    )));
                }
                // The screen-sized picture and its colour are kept in the cache, so the
                // wallpaper is up as fast as the bar (decoding and scaling a 4K photo took
                // about a second on every start).
                let (img, seed) = match wallpaper_cache_read(&path) {
                    Some(hit) => hit,
                    None => {
                        // Decode once, cover 1920x1080, and keep only that: a 5K original
                        // would otherwise hold ~60 MB.
                        let img = image::open(&path).ok()?.resize_to_fill(
                            1920,
                            1080,
                            image::imageops::FilterType::CatmullRom,
                        );
                        let seed = crate::theme::seed_from_image(&img)?;
                        wallpaper_cache_write(&path, &img, seed);
                        (img, seed)
                    }
                };
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                let pixels = crate::render::pixmap(w, h, rgba.into_raw())?;
                let colours = super::system::colours(seed, accent.as_deref());
                Some(Message::WallpaperLoaded(Some((
                    seed,
                    Arc::new(Wallpaper { pixels }),
                    colours,
                ))))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or(Message::WallpaperLoaded(None))
        },
        |m| m,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_wallpaper_is_the_newest_copy_but_the_clips_own() {
        let dir = std::env::temp_dir().join(format!("kestrel-wall-last-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |name: &str, secs: u64| {
            let p = dir.join(name);
            std::fs::write(&p, b"KWP2").unwrap();
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .and_then(|f| f.set_modified(t))
                .unwrap();
            p
        };
        let old = at("wallpaper-1.rgba", 1_000);
        let new = at("wallpaper-2.rgba", 2_000);
        at(".wallpaper-3.rgba.tmp", 3_000);
        at("thumbs-4.rgba", 4_000);
        assert_eq!(newest_cache(&dir, None), Some(new.clone()));
        // A clip's own copy is not a stand-in for itself.
        assert_eq!(newest_cache(&dir, Some(&new)), Some(old.clone()));
        std::fs::remove_file(&old).unwrap();
        assert_eq!(newest_cache(&dir, Some(&new)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
