struct ImageUniforms {
    viewport: vec4<f32>,  // x = vw, y = vh, z = radius, w = opacity
    bounds: vec4<f32>,    // x, y, w, h in virtual TV pixels
    aspect: vec4<f32>,    // x = img_aspect, y = box_aspect, z = 0, w = 0
};

@group(0) @binding(0)
var<uniform> u: ImageUniforms;

@group(0) @binding(1)
var img_tex: texture_2d<f32>;

@group(0) @binding(2)
var img_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) v_idx: u32) -> VsOut {
    let corner = vec2<f32>(f32(v_idx & 1u), f32((v_idx >> 1u) & 1u));
    let origin = u.bounds.xy;
    let size = u.bounds.zw;
    let half_size = size * 0.5;
    let center = origin + half_size;
    let px = origin + corner * size;

    let ndc_x = (px.x / u.viewport.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (px.y / u.viewport.y) * 2.0;

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.local_pos = px - center;
    out.half_size = half_size;
    out.uv = corner;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let cr = min(r, min(b.x, b.y));
    let q = abs(p) - b + vec2<f32>(cr, cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - cr;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dist = sd_rounded_box(in.local_pos, in.half_size, u.viewport.z);
    let mask = 1.0 - smoothstep(-0.6, 0.6, dist);
    if (mask < 0.004) {
        discard;
    }

    // Object-cover UV crop so posters never stretch or distort
    let img_aspect = max(u.aspect.x, 0.01);
    let box_aspect = max(u.aspect.y, 0.01);
    var suv = in.uv;
    if (img_aspect > box_aspect) {
        let s = box_aspect / img_aspect;
        suv.x = (in.uv.x - 0.5) * s + 0.5;
    } else {
        let s = img_aspect / box_aspect;
        suv.y = (in.uv.y - 0.5) * s + 0.5;
    }

    let texel = textureSample(img_tex, img_sampler, suv);
    return vec4<f32>(texel.rgb, texel.a * mask * u.viewport.w);
}
