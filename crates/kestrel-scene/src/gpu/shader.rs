//! The one GL ES 3 program every layer is drawn with: an instanced quad over the pixels a
//! command may touch, and a fragment shader that works out each pixel's colour from the
//! command's shape (signed distance, as Noctalia's rect program and Zed's GPUI do), so edges
//! are anti-aliased analytically in one pass, without paths.
//!
//! Every formula follows what the CPU path (`compositor::draw`) draws, so both look the same:
//! fill then border, the border over the fill; colours straight, made
//! premultiplied here; gradients mixed straight, then premultiplied (as Skia does).

/// What an instance draws (`params.x`).
pub(crate) mod kind {
    /// A rect or rounded rect: fill (or gradient), border.
    pub const FILL: f32 = 0.0;
    /// A picture in a rounded box (the image texture).
    pub const IMAGE: f32 = 1.0;
    /// A glyph's coverage from the mask atlas, in the instance's colour, corrected for that
    /// colour (`text_cover`).
    pub const MASK: f32 = 2.0;
    /// A colour glyph (emoji) from the colour atlas.
    pub const COLOR: f32 = 3.0;
    /// A ring gauge: track, then the arc with round ends.
    pub const RING: f32 = 4.0;
    /// A ring as thick as its radius: a disc and a wedge.
    pub const PIE: f32 = 5.0;
    /// A concave corner.
    pub const FILLET: f32 = 6.0;
    /// A soft shadow under a box.
    pub const SHADOW: f32 = 7.0;
    /// Pixels drawn by the CPU (a Material shape), copied one to one.
    pub const TEXTURE: f32 = 8.0;
}

pub(crate) const VERTEX: &str = r#"#version 300 es
precision highp float;
layout(location = 0) in vec4 a_bounds;
layout(location = 1) in vec4 a_rect;
layout(location = 2) in vec4 a_radii;
layout(location = 3) in vec4 a_color;
layout(location = 4) in vec4 a_color2;
layout(location = 5) in vec4 a_border;
layout(location = 6) in vec4 a_params;
layout(location = 7) in vec4 a_uv;
// The surface's size, from a buffer each context binds itself: a uniform's value belongs to
// the program, which every render thread shares, so a plain uniform raced between threads
// (one surface drew with another's size: cleared, nothing drawn; the flicker, 2026-11-23).
layout(std140) uniform Frame {
    vec2 u_size;
};
out vec2 v_pos;
flat out vec4 v_rect;
flat out vec4 v_radii;
flat out vec4 v_color;
flat out vec4 v_color2;
flat out vec4 v_border;
flat out vec4 v_params;
flat out vec4 v_uv;
void main() {
    // A triangle strip over the instance's pixels: (0,0) (1,0) (0,1) (1,1).
    vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
    vec2 pos = mix(a_bounds.xy, a_bounds.zw, corner);
    v_pos = pos;
    v_rect = a_rect;
    v_radii = a_radii;
    v_color = a_color;
    v_color2 = a_color2;
    v_border = a_border;
    v_params = a_params;
    v_uv = a_uv;
    // Pixels from the top left; GL's clip space from the bottom left.
    vec2 ndc = pos / u_size * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
}
"#;

pub(crate) const FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
in vec2 v_pos;
flat in vec4 v_rect;
flat in vec4 v_radii;
flat in vec4 v_color;
flat in vec4 v_color2;
flat in vec4 v_border;
flat in vec4 v_params;
flat in vec4 v_uv;
uniform sampler2D u_mask;
uniform sampler2D u_glyphs;
uniform sampler2D u_image;
out vec4 o_color;

const float TAU = 6.283185307179586;

vec4 premul(vec4 c) { return vec4(c.rgb * c.a, c.a); }

// A glyph's coverage `a` as the blend must be given it for the text's colour: Skia's mask gamma
// (SkMaskGamma.cpp, sRGB, contrast 0.5), the same formula as the CPU's (`text::Gamma::correct`),
// from what the instance carries in `v_color2` (`text::Gamma::packed`: the text's luminance,
// it and the guessed background's in linear light, the tapered contrast).
float srgb_encode(float l) {
    return l <= 0.0031308 ? l * 12.92 : 1.055 * pow(l, 1.0 / 2.4) - 0.055;
}
float text_cover(float a) {
    float src = v_color2.x;
    float dst = 1.0 - src;
    float srca = a + (1.0 - a) * v_color2.w * a;
    if (abs(src - dst) < 1.0 / 256.0) return srca;
    float o = srgb_encode(v_color2.y * srca + (1.0 - srca) * v_color2.z);
    return clamp((o - dst) / (src - dst), 0.0, 1.0);
}

// How much of the pixel a shape covers, from its signed distance at the pixel's centre.
float cover(float d) { return clamp(0.5 - d, 0.0, 1.0); }

// A box of half size `b` centred on the origin, corners `r` (top left, top right, bottom
// right, bottom left; y down), already fitted to the box. Each corner is a superellipse of
// exponent n inside its r x r square (`compositor::corner_power`: 4, continuous as the user's
// windows' corners, easing to a circle's 2 as the corner becomes a capsule's end); its distance
// is the n-norm's over the norm's gradient, exact on the edge, so anti-aliasing is one pixel.
float sd_box(vec2 p, vec2 b, vec4 r) {
    float rr = p.x < 0.0 ? (p.y < 0.0 ? r.x : r.w) : (p.y < 0.0 ? r.y : r.z);
    vec2 q = abs(p) - b + rr;
    if (rr > 0.0 && q.x > 0.0 && q.y > 0.0) {
        float n = mix(4.0, 2.0, clamp((rr / min(b.x, b.y) - 0.75) * 4.0, 0.0, 1.0));
        vec2 u = q / rr;
        float s = pow(pow(u.x, n) + pow(u.y, n), 1.0 / n);
        vec2 g = pow(u / s, vec2(n - 1.0));
        return rr * (s - 1.0) / length(g);
    }
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - rr;
}

// Evan Wallace's rounded-box shadow, as Zed's GPUI draws it: the box convolved with a
// Gaussian, exact across and sampled four times down.
vec2 erf2(vec2 x) {
    vec2 s = sign(x);
    vec2 a = abs(x);
    x = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}
float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (sqrt(TAU) * sigma);
}
float shadow_x(float x, float y, float sigma, float corner, vec2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    vec2 integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * (sqrt(0.5) / sigma));
    return integral.y - integral.x;
}
float shadow(vec2 p, vec2 half_size, float sigma, float corner) {
    float low = p.y - half_size.y;
    float high = p.y + half_size.y;
    float start = clamp(-3.0 * sigma, low, high);
    float end = clamp(3.0 * sigma, low, high);
    float step = (end - start) / 4.0;
    float y = start + step * 0.5;
    float value = 0.0;
    for (int i = 0; i < 4; i++) {
        value += shadow_x(p.x, p.y - y, sigma, corner, half_size) * gaussian(y, sigma) * step;
        y += step;
    }
    return value;
}

void main() {
    int k = int(v_params.x + 0.5);
    vec2 half_size = v_rect.zw * 0.5;
    vec2 p = v_pos - (v_rect.xy + half_size);
    if (k == 0) {
        float d = sd_box(p, half_size, v_radii);
        float cov = cover(d);
        vec4 fill = v_color;
        if (v_params.w > 0.5) {
            float t = v_params.z > 0.5 ? (v_pos.x - v_rect.x) / v_rect.z
                                       : (v_pos.y - v_rect.y) / v_rect.w;
            fill = mix(v_color, v_color2, clamp(t, 0.0, 1.0));
        }
        vec4 c = premul(fill) * cov;
        float bw = v_params.y;
        if (bw > 0.0) {
            // The border is the band inside the edge, `bw` deep, drawn over the fill.
            vec4 b = premul(v_border) * (cov - cover(d + bw));
            c = b + c * (1.0 - b.a);
        }
        o_color = c;
    } else if (k == 1) {
        vec2 uv = (v_pos - v_rect.xy) / v_rect.zw;
        vec4 c = texture(u_image, uv) * v_color.a;
        o_color = c * cover(sd_box(p, half_size, v_radii));
    } else if (k == 2) {
        ivec2 t = ivec2(v_uv.xy + floor(v_pos - v_rect.xy));
        o_color = premul(v_color) * text_cover(texelFetch(u_mask, t, 0).r);
    } else if (k == 3) {
        ivec2 t = ivec2(v_uv.xy + floor(v_pos - v_rect.xy));
        o_color = texelFetch(u_glyphs, t, 0) * v_color.a;
    } else if (k == 4) {
        float w = v_params.y;
        float r = min(v_rect.z, v_rect.w) * 0.5 - w * 0.5 - 0.5;
        float dt = abs(length(p) - r) - w * 0.5;
        vec4 c = premul(v_color2) * cover(dt);
        float v = v_params.z;
        if (v > 0.002 && r > 0.0) {
            // From the top, clockwise; round ends.
            float sweep = min(v, 0.995) * TAU;
            float ang = atan(p.x, -p.y);
            if (ang < 0.0) {
                ang += TAU;
            }
            float da = dt;
            if (ang > sweep) {
                vec2 e0 = vec2(0.0, -r);
                vec2 e1 = r * vec2(sin(sweep), -cos(sweep));
                da = min(length(p - e0), length(p - e1)) - w * 0.5;
            }
            vec4 a = premul(v_color) * cover(da);
            c = a + c * (1.0 - a.a);
        }
        o_color = c;
    } else if (k == 5) {
        float r = min(v_rect.z, v_rect.w) * 0.5;
        float dd = length(p) - r;
        vec4 c = premul(v_color2) * cover(dd);
        float v = v_params.z;
        if (v > 0.002) {
            float sweep = v * TAU;
            float dw = dd;
            if (sweep < TAU - 0.0001) {
                // A sector about its bisector (Inigo Quilez's sdPie).
                float hb = sweep * 0.5;
                vec2 axis = vec2(sin(hb), -cos(hb));
                vec2 q = vec2(abs(p.x * axis.y - p.y * axis.x), dot(p, axis));
                vec2 cs = vec2(sin(hb), cos(hb));
                float l = length(q) - r;
                float m = length(q - cs * clamp(dot(q, cs), 0.0, r));
                dw = max(l, m * sign(cs.y * q.x - cs.x * q.y));
            }
            vec4 a = premul(v_color) * cover(dw);
            c = a + c * (1.0 - a.a);
        }
        o_color = c;
    } else if (k == 6) {
        // Filled at the corner `v_params.zw` points to, cut by a circle as big as the square,
        // centred on the opposite corner.
        float s = min(v_rect.z, v_rect.w);
        float dsq = sd_box(p, vec2(s * 0.5), vec4(0.0));
        // The continuous corner's quarter (superellipse, exponent 4, as every rounded box's
        // corner and the compositor's windows), not a circle.
        vec2 u = abs(p + v_params.zw * s * 0.5) / s;
        float m = pow(pow(u.x, 4.0) + pow(u.y, 4.0), 0.25);
        vec2 g = pow(u / max(m, 1e-4), vec2(3.0));
        float dc = s * (1.0 - m) / max(length(g), 1e-4);
        o_color = premul(v_color) * cover(max(dsq, dc));
    } else if (k == 7) {
        float sigma = v_params.y;
        float largest = max(max(v_radii.x, v_radii.y), max(v_radii.z, v_radii.w));
        float corner = min(largest, min(half_size.x, half_size.y));
        float a = sigma < 0.5 ? cover(sd_box(p, half_size, v_radii))
                              : shadow(p, half_size, sigma, corner);
        // Never under the box that casts it (`v_params.z` above the shadow's), in its own
        // shape, each corner its own, as CSS's box-shadow: seen through a see-through box, it
        // darkened the glass near its edges; with one radius for all four, a sliver at each
        // square corner showed as a second curve.
        // The box left out is the whole one, the shadow's grown back by its insets
        // (`v_color2`: top, right, bottom, left).
        vec4 ins = v_color2;
        vec2 whole = half_size + 0.5 * vec2(ins.w + ins.y, ins.x + ins.z);
        vec2 q = p + vec2(0.5 * (ins.w - ins.y), v_params.z + 0.5 * (ins.x - ins.z));
        a *= 1.0 - cover(sd_box(q, whole, v_radii));
        o_color = vec4(0.0, 0.0, 0.0, v_color.a * a);
    } else {
        o_color = texelFetch(u_image, ivec2(floor(v_pos - v_uv.xy)), 0);
    }
}
"#;
