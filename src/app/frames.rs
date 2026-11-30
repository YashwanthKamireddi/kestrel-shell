//! The music visualiser: whether its bars are on screen. They move on each bar's render thread
//! (`render::Visualiser`, a `kestrel_scene::Driver` reading `services::level::latest` every
//! frame), never by a timer on this thread.

use super::*;

impl App {
    /// Whether the visualiser's bars are on screen: music playing, the visualiser on, and the
    /// island showing its resting content (a pop-up, a flash or its card hides them). Nothing
    /// listens to the sound while they are not: a pop-up over the island kept 30 readings a
    /// second going for bars nobody saw.
    pub(crate) fn vis_shown(&self) -> bool {
        !crate::motion::still()
            && self.config.bar.visualiser
            && self.config.bar.contains("island")
            && !crate::modules::island::taken(self)
            && self.media.main().is_some_and(|p| p.playing)
    }

    /// Whether the visualiser's bars dance (a player playing) or settle flat.
    pub(crate) fn vis_playing(&self) -> bool {
        self.media.main().is_some_and(|p| p.playing)
    }
}
