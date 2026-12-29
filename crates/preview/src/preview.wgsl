// This target only lives during the frame. Its contents never become document pixels.
struct Params {
    bounds: vec4f,         // origin and extent of the callback viewport, physical pixels
    rgba: vec4f,           // straight sRGB
    style: vec4f,          // pixels/point, hardness, sRGB surface, reserved
    confirmed: vec4f,      // already visible first cap, physical x/y/r and opacity
    edges: array<vec4f, 4>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var coverage_map: texture_2d<f32>;

struct Sweep {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,
    @location(1) @interpolate(flat) radii: vec4f,
    @location(2) @interpolate(flat) strength: vec2f,
}

fn corner(i: u32) -> vec2f {
    return vec2f(f32(i & 1u), f32(i >> 1u));
}

fn clip_position(uv: vec2f) -> vec4f {
    return vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

@vertex
fn vs_sweep(@builtin(vertex_index) i: u32, @location(0) a: vec4f, @location(1) b: vec4f) -> Sweep {
    let ppp = params.style.x;
    let d = (b.xy - a.xy) * ppp;
    let len = length(d);
    let axis = select(vec2f(1.0, 0.0), d / max(len, 0.00001), len > 0.00001);
    let normal = vec2f(-axis.y, axis.x);
    let r = vec2f(a.z, b.z) * ppp;
    let dr = r.y - r.x;
    // Rasterize an oriented box instead of the diagonal's bounding rectangle.
    let height = max(r.x, r.y) + 1.0;
    let lo = vec2f(min(-r.x, len - r.y) - 1.0, -height);
    let hi = vec2f(max(r.x, len + r.y) + 1.0, height);
    let local = mix(lo, hi, corner(i));
    let pixel = (a.xy * ppp - params.bounds.xy) + axis * local.x + normal * local.y;
    var out: Sweep;
    out.pos = clip_position(pixel / params.bounds.zw);
    out.local = local;
    // Tangent of the cone angle. Precompute once per vertex, not per pixel.
    let slope = dr * inverseSqrt(max(1.0e-10, len * len - dr * dr));
    out.radii = vec4f(r, len, slope);
    out.strength = clamp(vec2f(a.w, b.w), vec2f(0.0), vec2f(1.0));
    return out;
}

fn falloff(distance_px: f32, radius: f32, dot_tip: bool) -> f32 {
    let r = max(radius, 0.5);
    let inner = max(0.0, params.style.y * r - 0.5);
    let outer = r + 0.5;
    let thin = min(radius * 2.0, 1.0);
    let area = select(thin, thin * thin, dot_tip);
    return area * clamp((outer - distance_px) / (outer - inner), 0.0, 1.0);
}

fn coverage(s: Sweep) -> f32 {
    let len = s.radii.z;
    let r = s.radii.xy;
    if abs(r.y - r.x) >= len || len < 0.00001 {
        // Stationary dabs and fully nested circles need no line projection.
        let a = falloff(length(s.local), r.x, len < 0.00001) * s.strength.x;
        let b = falloff(length(s.local - vec2f(len, 0.0)), r.y, len < 0.00001) * s.strength.y;
        return max(a, b);
    }
    // Minimize distance to the centre minus radius along the sweep. Projection
    // onto the centreline alone produces notches when the radius changes.
    let along = clamp(s.local.x + abs(s.local.y) * s.radii.w, 0.0, len);
    let t = along / len;
    let distance_px = length(s.local - vec2f(along, 0.0));
    return falloff(distance_px, mix(r.x, r.y, t), false) * mix(s.strength.x, s.strength.y, t);
}

fn linear_color(rgb: vec3f) -> vec3f {
    let low = rgb / 12.92;
    let high = pow((rgb + vec3f(0.055)) / 1.055, vec3f(2.4));
    return select(high, low, rgb <= vec3f(0.04045));
}

fn tint(pixel: vec2f, weight: f32) -> vec4f {
    // Half planes supplied in pixels, including mirror and paper rotation.
    let p = vec3f(pixel, 1.0);
    let a = min(dot(p, params.edges[0].xyz), dot(p, params.edges[1].xyz));
    let b = min(dot(p, params.edges[2].xyz), dot(p, params.edges[3].xyz));
    let density = params.rgba.a * clamp(min(a, b) + 0.5, 0.0, 1.0);
    let goal = density * weight;
    var alpha = goal;
    var old = 0.0;
    if params.confirmed.w > 0.0 {
        let cap = params.confirmed;
        old = density * cap.w * falloff(length(pixel - cap.xy), cap.z, true);
        // Source-over adds x*(1-old) to the visible coverage. Subtracting
        // old alone leaves a pale ring around partially transparent joins.
        alpha = max(0.0, goal - old) / max(1.0 - old, 1.0e-7);
    }
    if params.style.z > 0.5 {
        // Match egui's premultiplied gamma convention on sRGB surfaces.
        var linear = linear_color(params.rgba.rgb * goal);
        if old > 0.0 {
            linear = max(vec3f(0.0), linear - linear_color(params.rgba.rgb * old) * (1.0 - alpha));
        }
        return vec4f(linear, alpha);
    }
    return vec4f(params.rgba.rgb * alpha, alpha);
}

@fragment
fn fs_direct(s: Sweep) -> @location(0) vec4f {
    return tint(s.pos.xy, coverage(s));
}

@fragment
fn fs_mask(s: Sweep) -> @location(0) f32 {
    return coverage(s);
}

@vertex
fn vs_cover(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return clip_position(corner(i));
}

@fragment
fn fs_cover(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let address = vec2i(pixel.xy - params.bounds.xy);
    return tint(pixel.xy, textureLoad(coverage_map, address, 0).r);
}
