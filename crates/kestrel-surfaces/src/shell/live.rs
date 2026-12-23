//! What a live wallpaper is, read off its file (a clip, a shader), and where it is decoded:
//! the wallpaper picker, the shell's wallpaper and the lock screen read it alike.

use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A live wallpaper's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A clip (MP4, MOV, MKV, WebM, decoded by the GPU; or an animated GIF, by the CPU).
    Video,
    /// A Shadertoy image shader (`.frag`, `.glsl`).
    Shader,
}

/// What `path` is as a wallpaper: a clip by its first bytes (not its name), a shader by its
/// name; none: a picture. Reads 12 bytes: call it off the UI thread.
pub fn kind_of(path: &Path) -> Option<Kind> {
    use std::io::Read;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "frag" | "glsl" | "fs") {
        return Some(Kind::Shader);
    }
    let mut head = [0u8; 12];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    kestrel_video::is_clip(&head[..n]).then_some(Kind::Video)
}

/// The render node VA-API decodes on (`[live] render_node`; "auto": the first there is).
pub fn render_node(config: &crate::config::LiveConfig) -> PathBuf {
    if config.render_node != "auto" && !config.render_node.is_empty() {
        return PathBuf::from(&config.render_node);
    }
    kestrel_video::caps::default_node()
}

/// A shader's source, read whole (a wallpaper shader is a few kilobytes; more is refused).
pub fn read_shader(path: &Path) -> Result<Arc<str>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > 1 << 20 {
        return Err("the shader file is over 1 MiB".into());
    }
    std::fs::read_to_string(path)
        .map(Arc::from)
        .map_err(|e| e.to_string())
}
