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
    // KWP3: the wallpaper's accent choices after its source (KWP2 files are read again).
    let rest = bytes.strip_prefix(b"KWP3")?;
    let u = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(rest.get(i..i + 4)?.try_into().ok()?))
    };
    let f = |i: usize| -> Option<f32> {
        Some(f32::from_le_bytes(rest.get(i..i + 4)?.try_into().ok()?))
    };
    let (w, h) = (u(0)?, u(4)?);
    let mut choices = [0u32; crate::theme::MAX_CHOICES];
    for (i, c) in choices.iter_mut().enumerate() {
        *c = u(28 + 4 * i)?;
    }
    let seed = crate::theme::Seed {
        hue: f(8)?,
        chroma: f(12)?,
        coverage: f(16)?,
        source: Some(u(20)?).filter(|&s| s != u32::MAX),
        n_choices: (u(24)? as usize).min(crate::theme::MAX_CHOICES) as u8,
        choices,
    };
    let px = rest.get(28 + 4 * crate::theme::MAX_CHOICES..)?.to_vec();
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
    let mut out = Vec::with_capacity(48 + rgba.len());
    out.extend_from_slice(b"KWP3");
    out.extend_from_slice(&rgba.width().to_le_bytes());
    out.extend_from_slice(&rgba.height().to_le_bytes());
    for v in [seed.hue, seed.chroma, seed.coverage] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&seed.source.unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(&u32::from(seed.n_choices).to_le_bytes());
    for c in seed.choices {
        out.extend_from_slice(&c.to_le_bytes());
    }
    out.extend_from_slice(rgba.as_raw());
    // Whole (its temporary name is hidden, so the clean-up above never takes another load's).
    if let Err(e) = crate::services::files::write_atomic(&file, &out) {
        log::warn!("wallpaper cache: {e}");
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
                    let pixels = crate::ui::picture_rgba(w, h, rgba.into_raw())?;
                    let colours = super::system::colours(seed, accent.as_deref());
                    Some((seed, Arc::new(Wallpaper::new(pixels)), colours))
                };
                let shown = |p: &std::path::Path, e: &dyn std::fmt::Display| {
                    Some(format!("{}: {e}", p.display()))
                };
                // Not there (deleted, renamed, on a drive not mounted): the last picture shown
                // stays on screen, and says why.
                if let Err(e) = std::fs::metadata(&path) {
                    let last = wallpaper_cache_last(None).and_then(picture);
                    return Ok(Message::Live(super::live::Msg::Missing(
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
                        return Ok(Message::Live(super::live::Msg::Unplayable(path, why)));
                    }
                    // Without a still of its own, the last picture shown stays up until the
                    // clip's first picture (a transition: a clip that fails or never shows a
                    // picture says so, `App::live_failed`).
                    let shown_until_first = poster
                        .is_none()
                        .then(|| wallpaper_cache_last(Some(&path)).and_then(picture))
                        .flatten()
                        .map(|(_, wall, _)| wall);
                    let shader = (kind == super::live::Kind::Shader)
                        .then(|| super::live::read_shader(&path));
                    return Ok(Message::Live(super::live::Msg::Loaded(
                        super::live::Shared(Arc::new(super::live::Loaded {
                            path,
                            kind,
                            poster,
                            shown_until_first,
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
                        let img = image::open(&path)
                            .map_err(|e| shown(&path, &e))?
                            .resize_to_fill(1920, 1080, image::imageops::FilterType::CatmullRom);
                        let seed = crate::theme::seed_from_image(&img)
                            .ok_or_else(|| shown(&path, &"no colours read from it"))?;
                        wallpaper_cache_write(&path, &img, seed);
                        (img, seed)
                    }
                };
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                let pixels = crate::ui::picture_rgba(w, h, rgba.into_raw())
                    .ok_or_else(|| shown(&path, &"too large to draw"))?;
                let colours = super::system::colours(seed, accent.as_deref());
                Ok(Message::WallpaperLoaded(Ok((
                    seed,
                    Arc::new(Wallpaper::new(pixels)),
                    colours,
                ))))
            })
            .await
            .map_err(|e| Some(e.to_string()))
            .and_then(|r| r)
            .unwrap_or_else(|why| Message::WallpaperLoaded(Err(why)))
        },
        |m| m,
    )
}

impl App {
    /// The next wallpaper in its folder once `wallpaper_every` minutes have passed since the
    /// last was set (the folder's order, round again from the first), as macOS's and GNOME's
    /// "change picture every". Read off the UI thread; nothing while it is never.
    pub(crate) fn turn_wallpaper(&mut self) -> Task<Message> {
        let every = self.config.wallpaper_every;
        if every == 0 {
            self.wall.next = None;
            return Task::none();
        }
        let now = Instant::now();
        let due = *self
            .wall
            .next
            .get_or_insert(now + std::time::Duration::from_secs(u64::from(every) * 60));
        if now < due {
            return Task::none();
        }
        self.wall.next = Some(now + std::time::Duration::from_secs(u64::from(every) * 60));
        let dir = crate::panels::wallpaper::folder(&self.config);
        let current = self.config.wallpaper.as_deref().map(crate::config::expand);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
                        .ok()?
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.is_file() && crate::services::wallpapers::classify(p).is_some()
                        })
                        .collect();
                    files.sort();
                    let at = current
                        .and_then(|c| files.iter().position(|f| *f == c))
                        .map_or(0, |i| i + 1);
                    // One picture alone: nothing to turn to.
                    (files.len() > 1).then(|| files[at % files.len()].clone())
                })
                .await
                .ok()
                .flatten()
            },
            |p| match p {
                Some(p) => Message::NextWallpaper(p),
                None => Message::Tick,
            },
        )
    }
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
