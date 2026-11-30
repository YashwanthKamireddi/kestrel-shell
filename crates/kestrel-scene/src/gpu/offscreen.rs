//! A GL ES 3 context with no window, for the tests that need the real GPU and for pictures made
//! off screen (a video's first picture as a thumbnail): a surfaceless EGL display (Mesa's
//! EGL_MESA_platform_surfaceless: no Wayland, no window), drawing into a framebuffer object
//! that is read back.

use std::ffi::c_void;

use glow::HasContext;
use khronos_egl as k;

use super::dmabuf::Egl;

/// `EGL_PLATFORM_SURFACELESS_MESA`.
const PLATFORM_SURFACELESS: k::Enum = 0x31DD;

pub struct Offscreen {
    pub egl: Egl,
    pub display: k::Display,
    context: k::Context,
    pub gl: glow::Context,
}

impl Offscreen {
    /// The context, current on this thread.
    pub fn new() -> Result<Offscreen, String> {
        // SAFETY: loads libEGL.so.1.
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
        // SAFETY: the surfaceless platform takes the default display.
        let display = unsafe {
            egl.get_platform_display(
                PLATFORM_SURFACELESS,
                std::ptr::null_mut(),
                &[k::ATTRIB_NONE],
            )
        }
        .map_err(|e| e.to_string())?;
        egl.initialize(display).map_err(|e| e.to_string())?;
        egl.bind_api(k::OPENGL_ES_API).map_err(|e| e.to_string())?;
        let config = egl
            .choose_first_config(
                display,
                // Any surface type (the default asks for windows, which this display has none
                // of): it draws into a framebuffer object.
                &[
                    k::SURFACE_TYPE,
                    0,
                    k::RENDERABLE_TYPE,
                    k::OPENGL_ES3_BIT,
                    k::NONE,
                ],
            )
            .map_err(|e| e.to_string())?
            .ok_or("no GL ES 3 config")?;
        let context = egl
            .create_context(
                display,
                config,
                None,
                &[k::CONTEXT_MAJOR_VERSION, 3, k::NONE],
            )
            .map_err(|e| e.to_string())?;
        egl.make_current(display, None, None, Some(context))
            .map_err(|e| e.to_string())?;
        // SAFETY: EGL's own GL ES function pointers.
        let gl = unsafe {
            glow::Context::from_loader_function(|n| {
                egl.get_proc_address(n)
                    .map_or(std::ptr::null(), |f| f as *const c_void)
            })
        };
        Ok(Offscreen {
            egl,
            display,
            context,
            gl,
        })
    }

    /// Runs `draw` into a `w` x `h` RGBA target and returns its pixels, top row first (tests).
    #[cfg(test)]
    pub fn read(&self, w: u32, h: u32, draw: impl FnOnce(&glow::Context)) -> Vec<u8> {
        read_back(&self.gl, w, h, draw).expect("read back")
    }
}

/// Runs `draw` into a `w` x `h` RGBA framebuffer object on the context current on this
/// thread and returns its pixels (straight RGBA, top row first).
pub fn read_back(
    gl: &glow::Context,
    w: u32,
    h: u32,
    draw: impl FnOnce(&glow::Context),
) -> Result<Vec<u8>, String> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    // SAFETY: GL calls on the current context.
    unsafe {
        let rb = gl.create_renderbuffer()?;
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, w as i32, h as i32);
        let fb = match gl.create_framebuffer() {
            Ok(f) => f,
            Err(e) => {
                gl.delete_renderbuffer(rb);
                return Err(e);
            }
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fb));
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::RENDERBUFFER,
            Some(rb),
        );
        gl.viewport(0, 0, w as i32, h as i32);
        draw(gl);
        gl.read_pixels(
            0,
            0,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut px)),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.delete_framebuffer(fb);
        gl.delete_renderbuffer(rb);
    }
    // GL's rows start at the bottom.
    let row = (w * 4) as usize;
    Ok(px.chunks_exact(row).rev().flatten().copied().collect())
}

impl Drop for Offscreen {
    fn drop(&mut self) {
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
    }
}
