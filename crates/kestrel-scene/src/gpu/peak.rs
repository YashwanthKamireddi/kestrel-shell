//! An HDR clip's light measured on each picture, on the GPU, as libplacebo measures it for mpv
//! (`pl_shader_detect_peak` and `update_peak_buf`, libplacebo 7.387 `src/shaders/colorspace.c`;
//! mpv's `--hdr-compute-peak`, on by default): a clip without metadata is not taken at PQ's
//! 10000 cd/m² (and drawn dim), and one with metadata is tone mapped to what each scene really
//! holds.
//!
//! Three steps a picture, all on the GPU, none waited for by the CPU:
//!
//! 1. `measure`: a compute pass over the whole picture (16x16 work groups, as libplacebo's),
//!    each pixel made linear by the clip's transfer exactly as the picture shader does
//!    (`colour::COMMON`): its luminance in 14-bit PQ (summed and maxed) and its brightest
//!    channel in 16-bit linear (summed and maxed), near-black pixels left out by libplacebo's
//!    1 % PQ black cutoff. A work group adds its averages to one of 12 slices of global
//!    counters (libplacebo's way to keep global atomics apart).
//! 2. `finalize`: one invocation reads the counters, turns them into the frame's average and
//!    peak, smooths them over about 20 pictures (an IIR low pass) unless the scene changed (a
//!    jump in average light of 1-3 % PQ blends the smoothing out), zeroes the counters, and
//!    works out the tone curve from the result (`colour::tone`, ported: the dynamic target and
//!    the mastering clip included) into the `Tone` buffer.
//! 3. The picture shader reads its curve from that buffer (`colour::Program::draw`).
//!
//! The measurement is libplacebo's default one: the brightest pixel (percentile 100, no
//! histogram), smoothing period 20, scene thresholds 1 and 3. Needs OpenGL ES 3.1 (compute
//! shaders and storage buffers); without it the curve is the metadata's (`Peak::new` says so).

use super::colour::{self, Grade, Range};
use glow::HasContext;

/// libplacebo's slices of global counters.
const SLICES: usize = 12;
/// The counters (6 x 12 words) and the smoothed state (5 floats, padded to 8).
const COUNTERS: usize = 6 * SLICES;
const STATE_WORDS: usize = COUNTERS + 8;

/// The measuring pass: one invocation a pixel.
const MEASURE_HEAD: &str = "#version 310 es
precision highp float;
precision highp int;
precision highp sampler2D;
layout(local_size_x = 8, local_size_y = 8) in;
uniform sampler2D u_y;
uniform sampler2D u_uv;
uniform mat3 u_yuv;
uniform vec3 u_off;
uniform int u_mode;
uniform int u_layout;
uniform ivec2 u_size;
// The source primaries' luminance coefficients.
uniform vec3 u_luma;
layout(std430, binding = 1) buffer Peak {
    uint wg_count[12];
    uint wg_active[12];
    uint sum_pq[12];
    uint max_pq[12];
    uint sum_lin[12];
    uint max_rgb[12];
    float state[8];
};
// Each invocation's (luma sum, luma max, brightest-channel sum, brightest-channel max) and
// how many of its pixels are black, combined by halving (a tree reduction).
shared uvec4 s_v[64];
shared uint s_b[64];
";

const MEASURE: &str = "
const float PQ_MAX = 16383.0;
const float LIN_MAX = 65535.0;
// libplacebo's black cutoff: 1 % PQ.
const float CUTOFF = 0.01;

void main() {
    uint local = gl_LocalInvocationIndex;
    // Each invocation measures a 2x2 block of pixels (all four, none skipped): one thread a
    // pixel cost 0.69 ns a pixel in thread overhead alone (5.7 ms a 4K picture on Iris Xe).
    ivec2 base = ivec2(gl_GlobalInvocationID.xy) * 2;
    uvec4 acc = uvec4(0u);
    uint black = 0u;
    for (int k = 0; k < 4; k++) {
        ivec2 p = base + ivec2(k & 1, k >> 1);
        // A pixel outside the picture (the last groups' overhang) counts as black: left out.
        uint y_pq = 0u;
        uint m_lin = 0u;
        if (p.x < u_size.x && p.y < u_size.y) {
            // Read as the picture shader reads it (`colour::COMMON`): chroma interpolated as
            // libplacebo's does (unfiltered, the measurement drifted from libplacebo's).
            vec3 yuv = sample_yuv(u_y, u_uv, (vec2(p) + 0.5) / vec2(u_size));
            vec3 c = linearize(clamp(u_yuv * yuv - u_off, 0.0, 1.0), u_mode);
            float luma = clamp(dot(u_luma, c) * WHITE, 0.0, 1.0);
            float mrgb = clamp(WHITE * max(c.r, max(c.g, c.b)), 0.0, 1.0);
            m_lin = uint(LIN_MAX * mrgb);
            luma = pq_enc(vec3(luma)).x;
            luma *= smoothstep(0.0, CUTOFF, luma);
            y_pq = uint(PQ_MAX * luma);
        }
        acc = uvec4(acc.x + y_pq, max(acc.y, y_pq), acc.z + m_lin, max(acc.w, m_lin));
        black += y_pq == 0u ? 1u : 0u;
    }
    s_v[local] = acc;
    s_b[local] = black;
    barrier();
    for (uint n = 32u; n > 0u; n >>= 1u) {
        if (local < n) {
            uvec4 a = s_v[local];
            uvec4 b = s_v[local + n];
            s_v[local] = uvec4(a.x + b.x, max(a.y, b.y), a.z + b.z, max(a.w, b.w));
            s_b[local] += s_b[local + n];
        }
        barrier();
    }
    if (local == 0u) {
        uvec4 v = s_v[0];
        uint wg = gl_WorkGroupID.y * gl_NumWorkGroups.x + gl_WorkGroupID.x;
        uint slice = wg % 12u;
        uint num = 256u - s_b[0];
        atomicAdd(wg_count[slice], 1u);
        atomicAdd(wg_active[slice], min(num, 1u));
        if (num > 0u) {
            atomicAdd(sum_pq[slice], v.x / num);
            atomicAdd(sum_lin[slice], v.z / num);
            atomicMax(max_pq[slice], v.y);
            atomicMax(max_rgb[slice], v.w);
        }
    }
}
";

/// The finishing pass: the frame's numbers, smoothed, then the tone curve (`colour::tone`).
const FINALIZE: &str = "#version 310 es
precision highp float;
precision highp int;
layout(local_size_x = 1) in;
layout(std430, binding = 1) buffer Peak {
    uint wg_count[12];
    uint wg_active[12];
    uint sum_pq[12];
    uint max_pq[12];
    uint sum_lin[12];
    uint max_rgb[12];
    // avg, max, scene avg, scene max, max Y (PQ); 0 until the first picture.
    float state[8];
};
layout(std430, binding = 2) buffer Tone {
    vec4 t[4];
};
// The Range: source black, its metadata's peak, the screen's black and white (PQ), the
// mastering peak (cd/m2, 0: none).
// colour.rs's constants:
uniform vec4 u_range;
uniform float u_master;

const float PQ_MAX = 16383.0;
const float LIN_MAX = 65535.0;
const float HDR_BLACK = 1e-6;
const float M1 = 2610.0 / 16384.0;
const float M2 = 2523.0 / 4096.0 * 128.0;
const float C1 = 3424.0 / 4096.0;
const float C2 = 2413.0 / 4096.0 * 32.0;
const float C3 = 2392.0 / 4096.0 * 32.0;

float pq(float l) {
    float p = pow(max(l, 0.0), M1);
    return pow((C1 + C2 * p) / (1.0 + C3 * p), M2);
}
float unpq(float e) {
    float p = pow(max(e, 0.0), 1.0 / M2);
    return pow(max(p - C1, 0.0) / (C2 - C3 * p), 1.0 / M1);
}
float nits_pq(float n) { return pq(n / 10000.0); }
float pq_nits(float p) { return unpq(p) * 10000.0; }

// colour::bt2390 (PQ in and out).
float eetf(float x, vec4 a, vec3 b) {
    float range = a.y - a.x;
    float minl = (a.z - a.x) / range;
    float maxl = (a.w - a.x) / range;
    float ks = b.x;
    x = (clamp(x, a.x, a.y) - a.x) / range;
    if (ks < 1.0 && x >= ks) {
        float tb = (x - ks) / (1.0 - ks);
        float tb2 = tb * tb;
        float tb3 = tb2 * tb;
        x = (2.0 * tb3 - 3.0 * tb2 + 1.0) * ks + (tb3 - 2.0 * tb2 + tb) * (1.0 - ks)
            + (-2.0 * tb3 + 3.0 * tb2) * maxl;
    }
    if (x < 1.0) {
        x += minl * pow(max(1.0 - x, 0.0), b.y);
        x = b.z * (x - minl) + minl;
    }
    return clamp(x * range + a.x, a.z, a.w);
}

void main() {
    // --- update_peak_buf
    uint count = 0u;
    uint act = 0u;
    uint spq = 0u;
    uint slin = 0u;
    uint my = 0u;
    uint mrgb = 0u;
    for (int k = 0; k < 12; k++) {
        count += wg_count[k];
        act += wg_active[k];
        spq += sum_pq[k];
        slin += sum_lin[k];
        my = max(my, max_pq[k]);
        mrgb = max(mrgb, max_rgb[k]);
        wg_count[k] = 0u;
        wg_active[k] = 0u;
        sum_pq[k] = 0u;
        sum_lin[k] = 0u;
        max_pq[k] = 0u;
        max_rgb[k] = 0u;
    }
    float f[5];
    if (act > 0u) {
        float n = float(act);
        f[0] = float(spq) / (n * PQ_MAX);
        f[1] = nits_pq(10000.0 * float(mrgb) / LIN_MAX);
        f[2] = nits_pq(10000.0 * float(slin) / (n * LIN_MAX));
        f[3] = f[1];
        f[4] = float(my) / PQ_MAX;
    } else {
        // A black picture.
        for (int i = 0; i < 5; i++) f[i] = HDR_BLACK;
    }
    if (state[0] == 0.0) {
        for (int i = 0; i < 5; i++) state[i] = f[i];
    } else {
        // Rounding-sized changes ignored, then the low pass (period 20 pictures).
        const float EPS = 1.0 / PQ_MAX;
        const float COEFF = 1.0 - exp(-1.0 / 20.0);
        float before = state[0];
        for (int i = 0; i < 5; i++) {
            if (abs(f[i] - state[i]) < EPS) f[i] = state[i];
            state[i] += COEFF * (f[i] - state[i]);
        }
        // A new scene (its average 1-3 % PQ away) is taken at once, gradually over that
        // window so a fade does not jump.
        float bias = count > 0u ? float(act) / float(count) : 0.0;
        float delta = bias * abs(f[0] - state[0]);
        float mixc = smoothstep(0.01, 0.03, delta);
        for (int i = 0; i < 5; i++) state[i] = mix(state[i], f[i], mixc);
    }

    // --- colour::tone, measured
    float in_min = u_range.x;
    float out_min_phys = u_range.z;
    float out_min = out_min_phys;
    float out_max = u_range.w;
    float in_max = clamp(min(state[4], state[1]), nits_pq(HDR_BLACK), 1.0);
    float avg = state[0];
    if (avg > 0.0) avg = clamp(avg, in_min, in_max);
    in_max = max(in_max, out_max);
    float scene_max = pq_nits(state[3]);
    if (scene_max > 0.0) in_max = max(in_max, nits_pq(scene_max));
    float scene_avg = pq_nits(state[2]);
    float exposure = 1.0;
    if (scene_avg > 0.0 && in_max > out_max + 1e-4) {
        float p = out_max;
        float s = in_max;
        float u = p;
        float v = nits_pq(scene_avg) - 0.09;
        float h = 0.5 * (u - v);
        float tt = clamp(0.5 * (u + v) + sqrt(h * h + 0.04 * 0.04), p, s);
        if (tt > p + 1e-4 && tt < s - 1e-4) {
            exposure = pq_nits(p) / pq_nits(tt);
            out_max = tt;
            out_min = nits_pq(pq_nits(out_min_phys) / exposure);
        }
    }
    float range = in_max - in_min;
    float minl = (out_min - in_min) / range;
    float maxl = (out_max - in_min) / range;
    float ks = (1.0 + KNEE_OFFSET) * maxl - KNEE_OFFSET;
    float bp = minl > 0.0 ? min(1.0 / minl, 4.0) : 4.0;
    float gain = maxl < 1.0 ? 1.0 / (1.0 + minl / maxl * pow(1.0 - maxl, bp)) : 1.0;
    vec4 a = vec4(in_min, in_max, out_min, out_max);
    vec3 b = vec3(ks, bp, gain);
    float knee = avg > 0.0 ? avg : in_min + range * KNEE_DEFAULT;
    knee = clamp(knee, in_min + range * KNEE_MINIMUM, in_min + range * KNEE_MAXIMUM);
    float flare = unpq(out_min);
    float knee_in = unpq(knee);
    float knee_out = unpq(eetf(knee, a, b));
    bool tone_map = in_max > out_max + 1e-6 || exposure != 1.0;
    float clip = 0.0;
    if (u_master > 0.0 && u_master < 9999.0 && state[4] > 0.0) {
        clip = 1.0 - smoothstep(1.1, 1.4, pq_nits(state[4]) / u_master);
    }
    t[0] = a;
    t[1] = vec4(b, knee_in);
    t[2] = vec4(max(knee_out - flare, 1e-9) / max(knee_in, 1e-9), FILM, flare,
        tone_map ? 1.0 : 0.0);
    t[3] = vec4(exposure, clip, u_master / 203.0, 0.0);
}
";

/// A clip's measured light and the tone curve made from it, on the GPU.
pub struct Peak {
    measure: glow::Program,
    finalize: glow::Program,
    /// Counters and smoothed state (`Peak` in the shaders).
    state: glow::Buffer,
    /// The tone curve (`Tone`: written here, read by the picture shader as its uniform block).
    tone: glow::Buffer,
    m: [Option<glow::UniformLocation>; 8],
    f: [Option<glow::UniformLocation>; 2],
}

/// The luminance coefficients (CIE Y of each primary) of BT.2020 and BT.709.
fn luma(p: kestrel_video::colour::Primaries) -> [f32; 3] {
    use kestrel_video::colour::Primaries;
    match p {
        Primaries::Bt709 | Primaries::Bt601 => [0.2126, 0.7152, 0.0722],
        Primaries::Bt2020 | Primaries::Unknown => [0.2627, 0.6780, 0.0593],
    }
}

fn compile(gl: &glow::Context, src: &str) -> Result<glow::Program, String> {
    // SAFETY: GL calls on the current context.
    unsafe {
        let program = gl.create_program()?;
        let s = gl.create_shader(glow::COMPUTE_SHADER)?;
        gl.shader_source(s, src);
        gl.compile_shader(s);
        if !gl.get_shader_compile_status(s) {
            let log = gl.get_shader_info_log(s);
            gl.delete_shader(s);
            gl.delete_program(program);
            return Err(format!("peak shader: {log}"));
        }
        gl.attach_shader(program, s);
        gl.link_program(program);
        gl.detach_shader(program, s);
        gl.delete_shader(s);
        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(format!("peak program: {log}"));
        }
        Ok(program)
    }
}

impl Peak {
    /// The measuring programs and buffers, on a context of OpenGL ES 3.1 or later (else an
    /// error saying so: the curve is then the metadata's).
    pub fn new(gl: &glow::Context) -> Result<Peak, String> {
        let v = gl.version();
        if !v.is_embedded || (v.major, v.minor) < (3, 1) {
            return Err(format!(
                "OpenGL ES {}.{} has no compute shaders (3.1 needed)",
                v.major, v.minor
            ));
        }
        let constants = format!(
            "const float KNEE_OFFSET = {:?};\nconst float KNEE_DEFAULT = {:?};\n\
             const float KNEE_MINIMUM = {:?};\nconst float KNEE_MAXIMUM = {:?};\n\
             const float FILM = {:?};\n",
            colour::KNEE_OFFSET,
            colour::KNEE_DEFAULT,
            colour::KNEE_MINIMUM,
            colour::KNEE_MAXIMUM,
            colour::FILM,
        );
        let measure = compile(gl, &format!("{MEASURE_HEAD}{}{MEASURE}", colour::COMMON))?;
        let finalize = match compile(
            gl,
            &FINALIZE.replacen("// colour.rs's constants:\n", &constants, 1),
        ) {
            Ok(p) => p,
            Err(e) => {
                // SAFETY: made above on this context.
                unsafe { gl.delete_program(measure) };
                return Err(e);
            }
        };
        // SAFETY: GL calls on the current context.
        unsafe {
            let state = gl.create_buffer()?;
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(state));
            gl.buffer_data_u8_slice(
                glow::SHADER_STORAGE_BUFFER,
                &[0u8; STATE_WORDS * 4],
                glow::DYNAMIC_COPY,
            );
            let tone = gl.create_buffer()?;
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(tone));
            gl.buffer_data_u8_slice(glow::SHADER_STORAGE_BUFFER, &[0u8; 64], glow::DYNAMIC_COPY);
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, None);
            let m = [
                "u_y", "u_uv", "u_yuv", "u_off", "u_mode", "u_size", "u_luma", "u_layout",
            ]
            .map(|n| gl.get_uniform_location(measure, n));
            let f = ["u_range", "u_master"].map(|n| gl.get_uniform_location(finalize, n));
            Ok(Peak {
                measure,
                finalize,
                state,
                tone,
                m,
                f,
            })
        }
    }

    /// Forgets what was measured (a new clip): the next picture starts the smoothing afresh.
    pub fn reset(&self, gl: &glow::Context) {
        // SAFETY: the buffer is this context's.
        unsafe {
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(self.state));
            gl.buffer_sub_data_u8_slice(glow::SHADER_STORAGE_BUFFER, 0, &[0u8; STATE_WORDS * 4]);
            gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, None);
        }
    }

    /// Measures the picture in `y` (and `uv`, two planes) as `grade` reads it, at `size` points
    /// over it (its own pixels, or the points it is shown at when it is drawn smaller: what
    /// is seen, read as the picture shader reads it), and makes the tone curve from it (and the
    /// pictures before), ready for the next draw.
    pub fn run(
        &self,
        gl: &glow::Context,
        y: glow::Texture,
        uv: Option<glow::Texture>,
        size: (u32, u32),
        grade: &Grade,
        primaries: kestrel_video::colour::Primaries,
    ) {
        let cols = |m: &[[f32; 3]; 3]| {
            [
                m[0][0], m[1][0], m[2][0], m[0][1], m[1][1], m[2][1], m[0][2], m[1][2], m[2][2],
            ]
        };
        let l = &self.m;
        let Range {
            in_min,
            in_max,
            out_min,
            out_max,
            master,
        } = grade.range;
        // SAFETY: GL calls on the context that made the programs, buffers and textures.
        unsafe {
            gl.use_program(Some(self.measure));
            gl.uniform_1_i32(l[0].as_ref(), 0);
            gl.uniform_1_i32(l[1].as_ref(), 1);
            gl.uniform_matrix_3_f32_slice(l[2].as_ref(), false, &cols(&grade.yuv));
            let [a, b, c] = grade.off;
            gl.uniform_3_f32(l[3].as_ref(), a, b, c);
            gl.uniform_1_i32(l[4].as_ref(), grade.mode as i32);
            gl.uniform_2_i32(l[5].as_ref(), size.0 as i32, size.1 as i32);
            let [r, g, bl] = luma(primaries);
            gl.uniform_3_f32(l[6].as_ref(), r, g, bl);
            gl.uniform_1_i32(l[7].as_ref(), grade.layout);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(y));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(uv.unwrap_or(y)));
            gl.bind_buffer_base(glow::SHADER_STORAGE_BUFFER, 1, Some(self.state));
            // A group a 16x16 block of pixels, as libplacebo groups them (its averages are
            // of these blocks): 8x8 invocations, each a 2x2 block.
            gl.dispatch_compute(size.0.div_ceil(16), size.1.div_ceil(16), 1);
            gl.memory_barrier(glow::SHADER_STORAGE_BARRIER_BIT);
            gl.use_program(Some(self.finalize));
            gl.uniform_4_f32(self.f[0].as_ref(), in_min, in_max, out_min, out_max);
            gl.uniform_1_f32(self.f[1].as_ref(), master);
            gl.bind_buffer_base(glow::SHADER_STORAGE_BUFFER, 2, Some(self.tone));
            gl.dispatch_compute(1, 1, 1);
            // The picture shader reads the curve as its uniform block.
            gl.memory_barrier(glow::UNIFORM_BARRIER_BIT | glow::SHADER_STORAGE_BARRIER_BIT);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
        }
    }

    /// The tone curve's buffer, for `colour::Program::draw`.
    pub fn tone(&self) -> glow::Buffer {
        self.tone
    }

    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the context that made them is current.
        unsafe {
            gl.delete_program(self.measure);
            gl.delete_program(self.finalize);
            gl.delete_buffer(self.state);
            gl.delete_buffer(self.tone);
        }
    }

    /// The smoothed state and the curve, read back (tests only: a stall).
    #[cfg(test)]
    pub(crate) fn read(&self, gl: &glow::Context) -> (colour::Measured, [[f32; 4]; 4]) {
        let get = |b: glow::Buffer, words: usize| -> Vec<f32> {
            // SAFETY: a buffer of this context, mapped and unmapped here.
            unsafe {
                gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, Some(b));
                let p = gl.map_buffer_range(
                    glow::SHADER_STORAGE_BUFFER,
                    0,
                    (words * 4) as i32,
                    glow::MAP_READ_BIT,
                );
                let v = std::slice::from_raw_parts(p.cast::<f32>(), words).to_vec();
                gl.unmap_buffer(glow::SHADER_STORAGE_BUFFER);
                gl.bind_buffer(glow::SHADER_STORAGE_BUFFER, None);
                v
            }
        };
        let st = get(self.state, STATE_WORDS);
        let s = &st[COUNTERS..];
        let t = get(self.tone, 16);
        (
            colour::Measured {
                avg_pq: s[0],
                max_pq: s[1],
                scene_avg_pq: s[2],
                scene_max_pq: s[3],
                max_y_pq: s[4],
            },
            [0, 1, 2, 3].map(|i| [t[4 * i], t[4 * i + 1], t[4 * i + 2], t[4 * i + 3]]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The GPU's curve is `colour::tone`'s for what it measured, and a PQ clip without
    /// metadata is no longer taken at 10000 cd/m²: its measured peak is far below.
    /// `cargo test -p kestrel-scene --profile fast peak -- --ignored`
    #[test]
    #[ignore = "needs a VA-API GPU and EGL"]
    fn the_measured_curve_is_the_cpu_one_and_finds_the_real_peak() {
        let (gpu, planes, grade, colour) = colour::tests::first_picture_planes("hevc10-pq.mp4");
        let gl = &gpu.gl;
        let peak = Peak::new(gl).unwrap();
        let ((y, uv), (w, h)) = planes;
        peak.run(
            gl,
            y.texture,
            uv.as_ref().map(|u| u.texture),
            (w, h),
            &grade,
            colour.primaries,
        );
        let (m, t) = peak.read(gl);
        eprintln!(
            "measured {m:?}; peak {:.0} cd/m²",
            colour::pq_inv(f64::from(m.max_pq)) * 1e4
        );
        assert!(m.max_pq > 0.0 && m.max_pq < 1.0, "{m:?}");
        let want = colour::tone(&grade.range, Some(&m));
        for i in 0..4 {
            for j in 0..4 {
                assert!(
                    (t[i][j] - want[i][j]).abs() < 2e-3 * want[i][j].abs().max(1.0),
                    "t[{i}][{j}]: gpu {} cpu {}",
                    t[i][j],
                    want[i][j]
                );
            }
        }
        // A second, same picture: the smoothing keeps it.
        peak.run(
            gl,
            y.texture,
            uv.as_ref().map(|u| u.texture),
            (w, h),
            &grade,
            colour.primaries,
        );
        let (m2, _) = peak.read(gl);
        assert!((m2.max_pq - m.max_pq).abs() < 1e-4, "{m:?} {m2:?}");
        peak.reset(gl);
        assert_eq!(peak.read(gl).0, colour::Measured::default());
        peak.destroy(gl);
        y.destroy(&gpu.egl, gpu.display, gl);
        if let Some(uv) = uv {
            uv.destroy(&gpu.egl, gpu.display, gl);
        }
    }

    /// What a measured HDR picture costs the GPU: a 4K picture at its own pixels and at the
    /// 1080p points it is shown at on a 1080p screen. `KESTREL_PEAK_CLIP` names a 4K PQ clip
    /// (made with `ffmpeg -f lavfi -i testsrc2=size=3840x2160 -frames:v 3 -c:v libx265
    /// -x265-params colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc -pix_fmt
    /// yuv420p10le -profile:v main10`).
    #[test]
    #[ignore = "needs a VA-API GPU, EGL and KESTREL_PEAK_CLIP"]
    fn what_measuring_costs() {
        use glow::HasContext;
        let Some(clip) = std::env::var_os("KESTREL_PEAK_CLIP") else {
            return;
        };
        let (gpu, ((y, uv), (w, h)), grade, colour) =
            colour::tests::first_picture_planes_at(std::path::Path::new(&clip));
        let gl = &gpu.gl;
        let peak = Peak::new(gl).unwrap();
        let uv_t = uv.as_ref().map(|u| u.texture);
        for (gw, gh) in [(w, h), (w / 2, h / 2)] {
            for _ in 0..20 {
                peak.run(gl, y.texture, uv_t, (gw, gh), &grade, colour.primaries);
            }
            // SAFETY: a call on the current context.
            unsafe { gl.finish() };
            let n = 200;
            let t = std::time::Instant::now();
            for _ in 0..n {
                peak.run(gl, y.texture, uv_t, (gw, gh), &grade, colour.primaries);
            }
            // SAFETY: as above.
            unsafe { gl.finish() };
            eprintln!(
                "{w}x{h} measured at {gw}x{gh}: {:.2} ms a picture",
                t.elapsed().as_secs_f64() * 1e3 / f64::from(n)
            );
        }
        peak.destroy(gl);
    }
}
