struct BackdropUniforms {
    tint: vec4<f32>,         // RGB ambient accent tint + intensity
    params: vec4<f32>,       // x = time, y = has_texture (0 or 1), z = img_aspect, w = view_aspect
};

@group(0) @binding(0)
var<uniform> u: BackdropUniforms;

@group(0) @binding(1)
var backdrop_tex: texture_2d<f32>;

@group(0) @binding(2)
var backdrop_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) v_idx: u32) -> VsOut {
    let x = f32(v_idx & 1u) * 2.0 - 1.0;
    let y = 1.0 - f32((v_idx >> 1u) & 1u) * 2.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(f32(v_idx & 1u), f32((v_idx >> 1u) & 1u));
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let t = u.params.x;
    let has_tex = u.params.y;
    let img_aspect = max(u.params.z, 0.1);
    let view_aspect = max(u.params.w, 0.1);
    let accent = u.tint.rgb;

    var col = vec3<f32>(0.02, 0.02, 0.03);

    if (has_tex > 0.5) {
        // Object-cover UV mapping so any wallpaper fills 16:9 TV without distortion
        var sample_uv = uv;
        if (img_aspect > view_aspect) {
            let scale = view_aspect / img_aspect;
            sample_uv.x = (uv.x - 0.5) * scale + 0.5;
        } else {
            let scale = img_aspect / view_aspect;
            sample_uv.y = (uv.y - 0.5) * scale + 0.5;
        }
        col = textureSample(backdrop_tex, backdrop_sampler, sample_uv).rgb;
        // Subtle ambient tint blend
        col = mix(col, col * (0.75 + accent * 0.5), 0.18);
    } else {
        // Cinematic live ambient theater/arena glow backdrop (zero asset weight!)
        let p = vec2<f32>((uv.x - 0.54) * view_aspect, uv.y - 0.48);

        // Deep warm-dark base
        col = vec3<f32>(0.025, 0.022, 0.030);

        // Main radial cinema light dome centered slightly right of the menu rail
        let d_center = length(p * vec2<f32>(0.78, 1.05));
        let main_glow = exp(-d_center * 2.1) * 0.72;
        col += accent * main_glow;

        // Sweeping stadium/cinema architectural light arcs
        let arc_r = length(p * vec2<f32>(0.72, 1.25));
        let ring1 = exp(-abs(arc_r - 0.42) * 18.0) * 0.24;
        let ring2 = exp(-abs(arc_r - 0.68) * 14.0) * 0.16;
        let ring3 = exp(-abs(arc_r - 0.92) * 10.0) * 0.10;
        let shimmer = 0.88 + 0.12 * sin(atan2(p.y, p.x) * 6.0 + t * 0.35);
        col += (accent * 1.15 + vec3<f32>(0.18, 0.12, 0.08)) * (ring1 + ring2 + ring3) * shimmer;

        // Warm stage spotlight beam from top-center
        let beam_x = abs(uv.x - 0.52);
        let beam = exp(-beam_x * 6.5) * exp(-abs(uv.y - 0.28) * 3.8) * 0.35;
        col += mix(accent, vec3<f32>(1.0, 0.85, 0.72), 0.45) * beam;

        // Subtle atmospheric horizon glow at bottom-right
        let br = length((uv - vec2<f32>(0.78, 0.85)) * vec2<f32>(1.3, 1.0));
        col += accent * exp(-br * 3.2) * 0.22;
    }

    // Cinematic readability vignettes: keep left rail & corners crisp and legible
    let left_vignette = smoothstep(0.0, 0.48, uv.x);
    col *= mix(0.42, 1.0, left_vignette);

    let edge_v = 1.0 - 0.42 * pow(length((uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(1.15, 1.25)), 2.2);
    col *= clamp(edge_v, 0.35, 1.0);

    return vec4<f32>(col, 1.0);
}
