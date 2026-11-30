//! GLSL wallpapers: a fragment shader written for Shadertoy (`mainImage(out vec4, in vec2)`
//! with its inputs `iResolution`, `iTime`, `iTimeDelta`, `iFrameRate`, `iFrame`, `iMouse`,
//! `iDate`) drawn over the whole surface on the GPU, as shaderbg, glpaper and neowall host
//! them. kestrel adds `kAccent` (the theme's accent, linear 0..1 RGB) so a shader can follow
//! the wallpaper colours the rest of the shell uses.
//!
//! Not supported (said in the compile error, never silently black): `iChannel0..3` textures,
//! multi-pass buffers, sound. Errors name the user's own line numbers (`#line 1` before their
//! source).

use glow::HasContext;

/// What a frame of the shader is drawn with.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inputs {
    /// The surface in pixels.
    pub size: (u32, u32),
    /// Seconds of play (only moving while it is shown and playing).
    pub time: f32,
    /// Seconds since the previous frame.
    pub delta: f32,
    pub frame: i32,
    /// Shadertoy's: x, y of the pointer while pressed, then where the press began (sign: held).
    pub mouse: [f32; 4],
    /// Year, month (0-11), day (1-31), seconds into the day.
    pub date: [f32; 4],
    /// The theme's accent, 0..1 RGB.
    pub accent: [f32; 3],
}

/// One compiled shader wallpaper, on the context that made it.
pub struct Shadertoy {
    program: glow::Program,
    vao: glow::VertexArray,
    loc: [Option<glow::UniformLocation>; 8],
}

const VERTEX: &str = "#version 300 es
void main() {
    vec2 p = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const PRELUDE: &str = "#version 300 es
precision highp float;
precision highp int;
uniform vec3 iResolution;
uniform float iTime;
uniform float iTimeDelta;
uniform float iFrameRate;
uniform int iFrame;
uniform vec4 iMouse;
uniform vec4 iDate;
uniform vec3 kAccent;
out vec4 kestrel_colour;
";

const MAIN: &str = "
void main() {
    vec4 c = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(c, gl_FragCoord.xy);
    // A wallpaper is opaque whatever alpha the shader leaves.
    kestrel_colour = vec4(c.rgb, 1.0);
}
";

const NAMES: [&str; 8] = [
    "iResolution",
    "iTime",
    "iTimeDelta",
    "iFrameRate",
    "iFrame",
    "iMouse",
    "iDate",
    "kAccent",
];

impl Shadertoy {
    /// Compiles `source` (a Shadertoy image shader). Err: why, with the shader's own line
    /// numbers, for the journal and a notification.
    pub fn new(gl: &glow::Context, source: &str) -> Result<Shadertoy, String> {
        if source.contains("iChannel") {
            return Err("shader: iChannel textures are not supported".into());
        }
        if !source.contains("mainImage") {
            return Err("shader: no mainImage(out vec4, in vec2)".into());
        }
        let fragment = format!("{PRELUDE}#line 1\n{source}\n{MAIN}");
        // SAFETY: GL calls on the current context.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, fragment.as_str()),
            ] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    let log = gl.get_shader_info_log(s);
                    gl.delete_shader(s);
                    for s in shaders {
                        gl.delete_shader(s);
                    }
                    gl.delete_program(program);
                    return Err(format!("shader: {}", log.trim()));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(format!("shader: {}", log.trim()));
            }
            let vao = gl.create_vertex_array()?;
            Ok(Shadertoy {
                loc: NAMES.map(|n| gl.get_uniform_location(program, n)),
                program,
                vao,
            })
        }
    }

    /// Draws one frame over the bound framebuffer's viewport (`inputs.size`).
    pub fn draw(&self, gl: &glow::Context, i: &Inputs) {
        let (w, h) = (i.size.0 as f32, i.size.1 as f32);
        let l = &self.loc;
        // SAFETY: GL calls on the context that made the program.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_3_f32(l[0].as_ref(), w, h, 1.0);
            gl.uniform_1_f32(l[1].as_ref(), i.time);
            gl.uniform_1_f32(l[2].as_ref(), i.delta);
            let rate = if i.delta > 0.0 { 1.0 / i.delta } else { 0.0 };
            gl.uniform_1_f32(l[3].as_ref(), rate);
            gl.uniform_1_i32(l[4].as_ref(), i.frame);
            let [mx, my, mz, mw] = i.mouse;
            gl.uniform_4_f32(l[5].as_ref(), mx, my, mz, mw);
            let [dy, dm, dd, ds] = i.date;
            gl.uniform_4_f32(l[6].as_ref(), dy, dm, dd, ds);
            let [r, g, b] = i.accent;
            gl.uniform_3_f32(l[7].as_ref(), r, g, b);
            gl.bind_vertex_array(Some(self.vao));
            gl.disable(glow::BLEND);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
        }
    }

    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the context that made them is current.
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gradient by position and a colour by time and accent, drawn on the real GPU and read
    /// back. `cargo test -p kestrel-scene --profile fast shadertoy -- --ignored`
    #[test]
    #[ignore = "needs a GPU with EGL"]
    fn draws_a_shadertoy_shader() {
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let gl = &gpu.gl;
        let src = "void mainImage(out vec4 fragColor, in vec2 fragCoord) {
            vec2 uv = fragCoord / iResolution.xy;
            fragColor = vec4(uv.x, step(1.0, iTime) * kAccent.g, uv.y, 0.0);
        }";
        let s = Shadertoy::new(gl, src).unwrap();
        let (w, h) = (64, 32);
        let mut inputs = Inputs {
            size: (w, h),
            time: 2.0,
            accent: [0.0, 1.0, 0.0],
            ..Default::default()
        };
        let px = gpu.read(w, h, |gl| s.draw(gl, &inputs));
        let at = |px: &[u8], x: u32, y: u32| {
            let o = ((y * w + x) * 4) as usize;
            [px[o], px[o + 1], px[o + 2], px[o + 3]]
        };
        // Left edge: no red; right edge: full red; green from time and accent; opaque.
        let left = at(&px, 0, h / 2);
        let right = at(&px, w - 1, h / 2);
        assert!(left[0] < 8 && right[0] > 245, "{left:?} {right:?}");
        assert_eq!((left[1], left[3]), (255, 255));
        // Shadertoy's y grows upward: the top row has the most blue.
        assert!(at(&px, 0, 0)[2] > at(&px, 0, h - 1)[2]);
        inputs.time = 0.5;
        let px = gpu.read(w, h, |gl| s.draw(gl, &inputs));
        assert_eq!(at(&px, 0, h / 2)[1], 0);
        s.destroy(gl);
    }

    #[test]
    #[ignore = "needs a GPU with EGL"]
    fn says_why_a_shader_does_not_build() {
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let err = Shadertoy::new(
            &gpu.gl,
            "void mainImage(out vec4 c, in vec2 p) {\n  c = vec4(nope);\n}",
        )
        .err()
        .unwrap();
        // Mesa reports "0:2(...)": the user's own second line.
        assert!(err.contains("0:2"), "{err}");
        assert!(
            Shadertoy::new(&gpu.gl, "uniform sampler2D iChannel0;")
                .err()
                .unwrap()
                .contains("iChannel")
        );
    }
}
