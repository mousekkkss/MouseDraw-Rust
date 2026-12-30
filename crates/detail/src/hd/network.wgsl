// Cell conversions are selected when creating the pipeline. The accumulator
// remains a full-precision vector in either storage mode.
struct PassData {
    width: u32, height: u32, src: u32, dst: u32,
    groups_in: u32, groups_out: u32, coeff: u32, bias: u32,
    mode: u32, up: u32, outer: u32, trunk: u32,
    gain: f32, pad0: u32, pad1: u32, pad2: u32,
}
@group(0) @binding(0) var<storage, read_write> features: array<Cell>;
@group(0) @binding(1) var<storage, read> weights: array<vec4f>;
@group(0) @binding(2) var<uniform> p: PassData;

fn pixel(start: u32, x: i32, y: u32) -> vec4f {
    if x < 0 || x >= i32(p.width) { return vec4f(0.); }
    let row = (y >> p.up) * (p.width >> p.up);
    return expand(features[start + row + (u32(x) >> p.up)]);
}

fn commit_at(x: u32, y: u32, channel: u32, value: vec4f) {
    if x >= p.width { return; }
    let at = (channel * p.height + y) * p.width + x;
    var v = value;
    switch p.mode {
        // Keep both residual references before the dense stack.
        case 0u: {
            features[p.trunk + at] = compact(v);
            features[p.outer + at] = compact(v);
        }
        case 1u: { v = max(v, 0.2 * v); }
        case 2u, 3u: {
            v = expand(features[p.src + at]) + p.gain * v;
            if p.mode == 3u {
                // No other invocation touches this address in the pass.
                v = expand(features[p.outer + at]) + p.gain * v;
                features[p.outer + at] = compact(v);
            }
        }
        case 4u: { v += expand(features[p.trunk + at]); }
        default: { v.w = 1.; }
    }
    features[p.dst + at] = compact(v);
}

fn accumulate(x: vec4f, a: vec4f, b: vec4f, c: vec4f, d: vec4f) -> vec4f {
    return ((x.x * a + x.y * b) + x.z * c) + x.w * d;
}

// One matrix load serves four neighbouring output pixels. Convolutions
// append to a disjoint range. Every layer gets its own dispatch boundary.
@compute @workgroup_size(8, 8, 1)
fn convolve(@builtin(global_invocation_id) id: vec3u) {
    let channel = id.x;
    let left = id.y * 4u;
    let row = id.z;
    if channel >= p.groups_out || left >= p.width || row >= p.height { return; }
    var a0 = weights[p.bias + channel];
    var a1 = a0;
    var a2 = a0;
    var a3 = a0;
    let plane_size = (p.width >> p.up) * (p.height >> p.up);
    for (var tap = 0u; tap < 9u; tap++) {
        let y = i32(row + tap / 3u) - 1;
        if y < 0 || y >= i32(p.height) { continue; }
        let x = i32(left + tap % 3u) - 1;
        var matrix = p.coeff + channel + tap * p.groups_in * p.groups_out * 4u;
        for (var group = 0u; group < p.groups_in; group++) {
            let base = p.src + group * plane_size;
            let a = weights[matrix];
            let b = weights[matrix + p.groups_out];
            let c = weights[matrix + p.groups_out * 2u];
            let d = weights[matrix + p.groups_out * 3u];
            matrix += p.groups_out * 4u;
            a0 += accumulate(pixel(base, x, u32(y)), a, b, c, d);
            a1 += accumulate(pixel(base, x + 1, u32(y)), a, b, c, d);
            a2 += accumulate(pixel(base, x + 2, u32(y)), a, b, c, d);
            a3 += accumulate(pixel(base, x + 3, u32(y)), a, b, c, d);
        }
    }
    commit_at(left, row, channel, a0);
    commit_at(left + 1u, row, channel, a1);
    commit_at(left + 2u, row, channel, a2);
    commit_at(left + 3u, row, channel, a3);
}
