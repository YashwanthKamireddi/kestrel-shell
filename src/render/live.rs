//! Live wallpaper surfaces: each output's wallpaper surface handed to a thread of its own
//! (`kestrel_scene::live`) while the wallpaper is a video or a shader. The thread shows the
//! still (the clip's first picture) until its first live picture, and whenever it has nothing
//! live to show. Beside `Stills`, which keeps the still wallpaper's surfaces with no thread.

use super::*;
use kestrel_scene::live::{Event, Live, Show, Start};

/// What a live surface should show (the app's side: `App::live_wants`).
#[derive(Clone)]
pub struct Want {
    pub show: Show,
    pub poster: Option<Arc<Pixmap>>,
    /// Held on this output (the pause policy); the clip's clock is held by the app.
    pub paused: bool,
    pub fps: u32,
    pub accent: [f32; 3],
    /// Read back its first live picture (the still and the colours, when none is cached).
    pub want_poster: bool,
}

struct View {
    live: Live,
    size: (u32, u32),
    want: Want,
}

/// The live surfaces by id, and those that start see-through (a cross-fade's incoming).
#[derive(Default)]
pub struct Lives {
    views: HashMap<SurfaceId, View>,
    fading: Vec<SurfaceId>,
}

impl Lives {
    /// Lets go of every surface `keep` says no to. Its thread ends; it is waited for only
    /// when `reused` says the surface is taken over next (a still one in the same update), so
    /// a surface that is going never holds the UI thread while its GPU context is let go.
    pub fn retain(&mut self, keep: impl Fn(SurfaceId) -> bool, reused: impl Fn(SurfaceId) -> bool) {
        let gone: Vec<SurfaceId> = self.views.keys().copied().filter(|id| !keep(*id)).collect();
        for id in gone {
            if let Some(v) = self.views.remove(&id) {
                if reused(id) {
                    drop(v);
                } else {
                    v.live.release();
                }
            }
        }
        self.fading.retain(|id| keep(*id));
    }

    /// Each wanted surface taken over once configured (or changed to what it should show);
    /// `events`: where a surface's thread tells what happened.
    pub fn sync(
        &mut self,
        wanted: Vec<(SurfaceId, Want)>,
        events: impl Fn(SurfaceId) -> Box<dyn Fn(Event) + Send>,
    ) {
        for (id, want) in wanted {
            // A thread that ended on its own (a panic) is started again, within the limit.
            if self.views.get(&id).is_some_and(|v| !v.live.alive()) {
                if !super::may_restart("The live wallpaper") {
                    continue;
                }
                log::warn!("live wallpaper: its thread ended; the surface is started again");
                self.views.remove(&id);
            }
            if let Some(v) = self.views.get_mut(&id) {
                if let Some(size) = kestrel_runtime::configured_size(id)
                    && size != v.size
                    && size.0 > 0
                    && size.1 > 0
                {
                    v.live.resize(size.0, size.1);
                    v.size = size;
                }
                let w = &mut v.want;
                if !w.show.same(&want.show) {
                    v.live.set_show(want.show.clone());
                }
                let same_poster = match (&w.poster, &want.poster) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                if !same_poster {
                    v.live.set_poster(want.poster.clone());
                }
                if w.paused != want.paused {
                    v.live.set_paused(want.paused);
                }
                if w.fps != want.fps {
                    v.live.set_fps(want.fps);
                }
                if w.accent != want.accent {
                    v.live.set_accent(want.accent);
                }
                if want.want_poster && !w.want_poster {
                    v.live.want_poster();
                }
                *w = want;
                continue;
            }
            let Some(h) = kestrel_runtime::hand_over(id) else {
                continue;
            };
            let (conn, surface) = (h.conn.clone(), h.surface.clone());
            kestrel_runtime::set_committer(id, move || {
                surface.commit();
                let _ = conn.flush();
            });
            let Ok(mut target) = Target::new(&h.conn, h.surface, h.size.0, h.size.1)
                .map(|t| t.leased(h.lease))
                .inspect_err(|e| log::warn!("live wallpaper: surface not taken over: {e}"))
            else {
                continue;
            };
            if self.fading.contains(&id) {
                target.set_alpha(0.0, false);
            }
            let start = Start {
                show: want.show.clone(),
                poster: want.poster.clone(),
                fps: want.fps,
                paused: want.paused,
                accent: want.accent,
                want_poster: want.want_poster,
            };
            match Live::spawn(target, start, events(id)) {
                Ok(live) => {
                    self.views.insert(
                        id,
                        View {
                            live,
                            size: h.size,
                            want,
                        },
                    );
                }
                Err(e) => log::warn!("live wallpaper: no thread: {e}"),
            }
        }
    }

    /// Surface `id` holds the picture it shows (a cross-fade's outgoing clip: it fades out as
    /// a still, as macOS fades its desktop picture, and its decoder stops once its pictures
    /// ahead are ready). Two clips decoding through the fade, a 4K one included, filled the
    /// GPU's video engine (measured 100 % busy for a quarter second at each change).
    pub fn hold(&mut self, id: SurfaceId) {
        if let Some(v) = self.views.get_mut(&id)
            && !v.want.paused
        {
            v.want.paused = true;
            v.live.set_paused(true);
        }
    }

    /// Surface `id` starts fully see-through (a cross-fade's incoming picture).
    pub fn fade_in(&mut self, id: SurfaceId) {
        self.fading.push(id);
    }

    /// Surface `id` at `opacity` (the compositor blends it); false when it shows nothing yet.
    /// The opacity is set either way: a fade that ends before the surface shows anything
    /// leaves it whole, not see-through for good.
    pub fn set_alpha(&mut self, id: SurfaceId, opacity: f32) -> bool {
        if opacity >= 1.0 {
            self.fading.retain(|s| *s != id);
        }
        match self.views.get(&id) {
            Some(v) => {
                v.live.set_alpha(opacity);
                v.live.shown()
            }
            None => false,
        }
    }

    /// Whether surface `id` shows something (its still or a live picture).
    pub fn shown(&self, id: SurfaceId) -> bool {
        self.views.get(&id).is_some_and(|v| v.live.shown())
    }

    pub fn has(&self, id: SurfaceId) -> bool {
        self.views.contains_key(&id)
    }

    /// The surfaces held now, and how many there are.
    pub fn len(&self) -> usize {
        self.views.len()
    }
}
