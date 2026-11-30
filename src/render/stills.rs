//! Still surfaces: the wallpaper, the screen frame, the space reservations, the click
//! catcher, drawn once per change with no thread.

use super::*;

/// A still surface: its target (no thread: it is drawn here, once per change), its size and
/// what it shows (a number that changes with its content).
struct StillView {
    target: Target,
    size: (u32, u32),
    shown: Option<u64>,
}

/// Surfaces that show a still picture or nothing (the wallpaper, the screen frame's strips, the
/// space reservations, the click catcher): each drawn once per change straight into its buffer
/// and committed, no render thread, no copy kept (the wallpaper on a render thread held ~15 MB
/// more, measured 2026-11-22).
#[derive(Default)]
pub struct Stills(HashMap<SurfaceId, StillView>, Vec<SurfaceId>);

impl Stills {
    /// After every update: each still surface (`live`: the surface and a number for what it
    /// shows) is taken over once configured, follows its size, and is drawn (`draw`: its
    /// picture at a size, `Some(None)` for nothing, or `None`: not yet, it keeps what it shows
    /// and is asked again at the next update) when what it shows or its size changed.
    pub fn sync<'a>(
        &mut self,
        live: &[(SurfaceId, u64)],
        mut draw: impl FnMut(SurfaceId, u32, u32) -> Option<Option<std::borrow::Cow<'a, Pixmap>>>,
    ) {
        self.0.retain(|id, _| live.iter().any(|(s, _)| s == id));
        self.1.retain(|id| live.iter().any(|(s, _)| s == id));
        for &(id, key) in live {
            let v = match self.0.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(h) = kestrel_runtime::hand_over(id) else {
                        continue;
                    };
                    // Its input region or keyboard changed elsewhere reaches the screen with a
                    // commit at once (`kestrel_runtime::set_committer`).
                    let (conn, surface) = (h.conn.clone(), h.surface.clone());
                    kestrel_runtime::set_committer(id, move || {
                        surface.commit();
                        let _ = conn.flush();
                    });
                    let Ok(mut target) = Target::new(&h.conn, h.surface, h.size.0, h.size.1)
                        .map(|t| t.leased(h.lease))
                        .inspect_err(|e| log::warn!("still surface: not taken over: {e}"))
                    else {
                        continue;
                    };
                    // One that fades in shows its first picture see-through.
                    if self.1.contains(&id) {
                        target.set_alpha(0.0, false);
                    }
                    e.insert(StillView {
                        target,
                        size: h.size,
                        shown: None,
                    })
                }
            };
            if let Some(size) = kestrel_runtime::configured_size(id)
                && size != v.size
                && size.0 > 0
                && size.1 > 0
            {
                v.target.resize(size.0, size.1);
                v.size = size;
                v.shown = None;
            }
            if v.shown != Some(key) {
                let Some(picture) = draw(id, v.size.0, v.size.1) else {
                    continue;
                };
                if v.target.show(picture.as_deref()) {
                    v.shown = Some(key);
                }
            }
        }
    }

    /// Surface `id` (not yet shown) shows its first picture fully see-through, for its fade
    /// in (`set_alpha`).
    pub fn fade_in(&mut self, id: SurfaceId) {
        self.1.push(id);
    }

    /// Surface `id` drawn at `opacity` by the compositor (`Target::set_alpha`), committed now;
    /// false when it is not shown yet or the compositor cannot.
    pub fn set_alpha(&mut self, id: SurfaceId, opacity: f32) -> bool {
        if opacity >= 1.0 {
            self.1.retain(|s| *s != id);
        }
        self.0
            .get_mut(&id)
            .filter(|v| v.shown.is_some())
            .is_some_and(|v| v.target.set_alpha(opacity, true))
    }

    /// What surface `id` shows now (the number it was drawn for), none before its first
    /// picture.
    pub fn shown(&self, id: SurfaceId) -> Option<u64> {
        self.0.get(&id).and_then(|v| v.shown)
    }

    /// Whether surface `id` is a still surface.
    pub fn has(&self, id: SurfaceId) -> bool {
        self.0.contains_key(&id)
    }
}
