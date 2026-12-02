// One pipeline draws everything: flat rects, images, discs, rings and
// image-textured discs. Vertices arrive in clip space; `mode` picks the shape.
//
//   mode 0  flat colour
//   mode 1  image (uv is the texture coordinate)
//   mode 2  disc (uv is -1..1 across the disc)
//   mode 3  ring (as a disc; `param` is the inner radius as a fraction of the outer)
//   mode 4  disc textured with the image (texture coordinate = uv * 0.5 + 0.5)
//   mode 5  soft glow (uv is -1..1; brightest in the middle)
//   mode 6  soft ring (`param` is the ring radius as a fraction of the quad)
//   mode 7  streak (uv.x is -L..L along it, uv.y -1..1 across; `param` is L;
//           brighter towards +x, the head)
//   mode 8  slash arc (as a ring near the edge; `param` is the sweep 0..1)
// Modes 5-8 are drawn with either pipeline: additive for light, alpha
// blended for the dark pulse.

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) extra: vec2<f32>, // x = mode, y = param
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extra: vec2<f32>,
};

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    o.clip = vec4<f32>(v.pos, 0.0, 1.0);
    o.uv = v.uv;
    o.color = v.color;
    o.extra = v.extra;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    // Derivatives and sampling stay in uniform control flow, so do them first.
    let d = length(i.uv);
    let aa = max(fwidth(d), 0.0001);
    let outer = clamp(0.5 + (1.0 - d) / aa, 0.0, 1.0);
    let inner = clamp(0.5 + (d - i.extra.y) / aa, 0.0, 1.0);
    let uv = select(i.uv, i.uv * 0.5 + vec2<f32>(0.5, 0.5), i.extra.x > 3.5);
    let t = textureSample(tex, samp, uv);

    let mode = i.extra.x;
    if (mode > 4.5) {
        return vec4<f32>(i.color.rgb, i.color.a * glow_alpha(mode, i.uv, i.extra.y));
    }
    if (mode < 0.5) {
        return i.color;
    } else if (mode < 1.5) {
        return t * i.color;
    } else if (mode < 2.5) {
        return vec4<f32>(i.color.rgb, i.color.a * outer);
    } else if (mode < 3.5) {
        return vec4<f32>(i.color.rgb, i.color.a * outer * inner);
    }
    return vec4<f32>(t.rgb * i.color.rgb, t.a * i.color.a * outer);
}

// Coverage of the procedural effect shapes, 0..1. No derivatives or
// sampling here, so it is safe outside uniform control flow.
fn glow_alpha(mode: f32, uv: vec2<f32>, param: f32) -> f32 {
    let d = length(uv);
    if (mode < 5.5) {
        let k = clamp(1.0 - d, 0.0, 1.0);
        return k * k;
    } else if (mode < 6.5) {
        let x = (d - param) / 0.13;
        return exp(-x * x) * step(d, 1.0);
    } else if (mode < 7.5) {
        let len = max(param, 1.0);
        let dx = max(abs(uv.x) - (len - 1.0), 0.0);
        let k = clamp(1.0 - length(vec2<f32>(dx, uv.y)), 0.0, 1.0);
        let head = 0.3 + 0.7 * clamp((uv.x + len) / (2.0 * len), 0.0, 1.0);
        return k * k * head;
    }
    // Arc: a band near the edge, swept clockwise from -1.3 rad as param grows,
    // brightest at the leading edge.
    let band = (d - 0.78) / 0.12;
    let a = atan2(uv.y, uv.x);
    let start = -1.3;
    let lead = start + 2.6 * clamp(param, 0.0, 1.0);
    let behind = clamp((a - start) / max(lead - start, 0.001), 0.0, 1.0);
    let inside = step(start, a) * step(a, lead);
    return exp(-band * band) * inside * (0.25 + 0.75 * behind);
}
