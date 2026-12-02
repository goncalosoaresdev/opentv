struct Uniforms {
    viewport: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> uniforms: Uniforms;

struct QuadInstance {
    @location(0) bounds: vec4<f32>,       // x, y, w, h in virtual TV pixels
    @location(1) color_from: vec4<f32>,   // RGBA start color
    @location(2) color_to: vec4<f32>,     // RGBA end color
    @location(3) border_color: vec4<f32>, // RGBA focus ring / border
    @location(4) glow_color: vec4<f32>,   // RGBA outer glow
    @location(5) params: vec4<f32>,       // radius, border_width, glow_radius, gradient_mode
    @location(6) extra: vec4<f32>,        // glass_amount, icon_id, focus_t, _pad
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) half_size: vec2<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color_from: vec4<f32>,
    @location(4) color_to: vec4<f32>,
    @location(5) border_color: vec4<f32>,
    @location(6) glow_color: vec4<f32>,
    @location(7) params: vec4<f32>,
    @location(8) extra: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) v_idx: u32, inst: QuadInstance) -> VsOut {
    let corner = vec2<f32>(f32(v_idx & 1u), f32((v_idx >> 1u) & 1u));

    let glow = inst.params.z;
    let expand = glow + 2.0;

    let origin = inst.bounds.xy;
    let size = inst.bounds.zw;
    let half_size = size * 0.5;
    let center = origin + half_size;

    let expanded_origin = origin - vec2<f32>(expand, expand);
    let expanded_size = size + vec2<f32>(expand * 2.0, expand * 2.0);
    let px = expanded_origin + corner * expanded_size;

    let ndc_x = (px.x / uniforms.viewport.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (px.y / uniforms.viewport.y) * 2.0;

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.local_pos = px - center;
    out.half_size = half_size;
    out.uv = clamp((px - origin) / max(size, vec2<f32>(1.0, 1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    out.color_from = inst.color_from;
    out.color_to = inst.color_to;
    out.border_color = inst.border_color;
    out.glow_color = inst.glow_color;
    out.params = inst.params;
    out.extra = inst.extra;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let clamped_r = min(r, min(b.x, b.y));
    let q = abs(p) - b + vec2<f32>(clamped_r, clamped_r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - clamped_r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 0.0001), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_triangle_right(p: vec2<f32>, s: f32) -> f32 {
    // Pointing right, centered near origin
    let q = vec2<f32>(p.x, abs(p.y));
    let d1 = -p.x - s * 0.55;
    let d2 = dot(q - vec2<f32>(s * 0.65, 0.0), normalize(vec2<f32>(0.65, 1.05)));
    return max(d1, d2);
}

// Analytical 4K-sharp SDF icons (normalized p in -1..1)
fn eval_icon_alpha(icon_id: u32, p: vec2<f32>, px_scale: f32) -> f32 {
    let aa = 1.6 / max(px_scale, 8.0);
    var d = 1.0;

    if (icon_id == 1u) {
        // Netflix-style bold N ribbon with clean flat top/bottom caps
        let left_bar = sd_rounded_box(p - vec2<f32>(-0.34, 0.0), vec2<f32>(0.13, 0.68), 0.02);
        let right_bar = sd_rounded_box(p - vec2<f32>(0.34, 0.0), vec2<f32>(0.13, 0.68), 0.02);
        let diag_raw = sd_segment(p, vec2<f32>(-0.34, -0.66), vec2<f32>(0.34, 0.66)) - 0.13;
        let diag = max(diag_raw, abs(p.y) - 0.68);
        d = min(min(left_bar, right_bar), diag);
    } else if (icon_id == 2u) {
        // YouTube play badge (rounded rectangle with triangle cutout)
        let box_d = sd_rounded_box(p, vec2<f32>(0.78, 0.54), 0.22);
        let tri_d = sd_triangle_right(p - vec2<f32>(0.03, 0.0), 0.36);
        d = max(box_d, -tri_d);
    } else if (icon_id == 3u) {
        // Disney+ stylized arc + D + sparkle
        let stem = sd_rounded_box(p - vec2<f32>(-0.22, 0.12), vec2<f32>(0.10, 0.44), 0.04);
        let loop_outer = length(p - vec2<f32>(-0.08, 0.12)) - 0.44;
        let loop_inner = length(p - vec2<f32>(-0.08, 0.12)) - 0.27;
        let d_curve = max(max(loop_outer, -loop_inner), -(p.x + 0.20));
        let arc_d = abs(length(p - vec2<f32>(0.0, 0.35)) - 0.78) - 0.065;
        let top_arc = max(arc_d, p.y + 0.08);
        // Plus sparkle at top-right
        let sp_h = sd_rounded_box(p - vec2<f32>(0.55, -0.45), vec2<f32>(0.16, 0.045), 0.02);
        let sp_v = sd_rounded_box(p - vec2<f32>(0.55, -0.45), vec2<f32>(0.045, 0.16), 0.02);
        d = min(min(min(stem, d_curve), top_arc), min(sp_h, sp_v));
    } else if (icon_id == 4u) {
        // Prime Video iconic smile arrow
        let arc_c = length(p - vec2<f32>(-0.02, -0.52)) - 0.92;
        let smile = max(abs(arc_c) - 0.095, -p.y + 0.04);
        let smile_clip = max(smile, abs(p.x) - 0.68);
        let tip1 = sd_segment(p, vec2<f32>(0.68, 0.16), vec2<f32>(0.42, 0.10)) - 0.075;
        let tip2 = sd_segment(p, vec2<f32>(0.68, 0.16), vec2<f32>(0.58, 0.44)) - 0.075;
        d = min(smile_clip, min(tip1, tip2));
    } else if (icon_id == 5u) {
        // Twitch chat bubble with two vertical eyes
        let outer = sd_rounded_box(p - vec2<f32>(0.0, -0.05), vec2<f32>(0.64, 0.58), 0.14);
        let inner = sd_rounded_box(p - vec2<f32>(0.03, -0.08), vec2<f32>(0.44, 0.38), 0.08);
        let frame = max(outer, -inner);
        let tail = sd_rounded_box(p - vec2<f32>(-0.22, 0.56), vec2<f32>(0.16, 0.14), 0.04);
        let eye1 = sd_rounded_box(p - vec2<f32>(-0.10, -0.10), vec2<f32>(0.065, 0.18), 0.02);
        let eye2 = sd_rounded_box(p - vec2<f32>(0.20, -0.10), vec2<f32>(0.065, 0.18), 0.02);
        d = min(min(frame, tail), min(eye1, eye2));
    } else if (icon_id == 6u) {
        // Jellyfin / Media geometric play mark
        let ring = abs(length(p) - 0.64) - 0.10;
        let tri = sd_triangle_right(p - vec2<f32>(0.04, 0.0), 0.42);
        d = min(ring, tri);
    } else if (icon_id == 7u) {
        // Sources: TV frame + input arrow
        let outer = sd_rounded_box(p, vec2<f32>(0.72, 0.56), 0.14);
        let inner = sd_rounded_box(p, vec2<f32>(0.56, 0.40), 0.08);
        let frame = max(outer, -inner);
        let stem = sd_segment(p, vec2<f32>(0.0, -0.22), vec2<f32>(0.0, 0.22)) - 0.06;
        let l_wing = sd_segment(p, vec2<f32>(0.0, 0.22), vec2<f32>(-0.18, 0.04)) - 0.06;
        let r_wing = sd_segment(p, vec2<f32>(0.0, 0.22), vec2<f32>(0.18, 0.04)) - 0.06;
        d = min(frame, min(stem, min(l_wing, r_wing)));
    } else if (icon_id == 8u) {
        // All apps: crisp 2x2 rounded square grid
        let q = abs(p) - vec2<f32>(0.34, 0.34);
        let sq_out = sd_rounded_box(q, vec2<f32>(0.24, 0.24), 0.08);
        let sq_in = sd_rounded_box(q, vec2<f32>(0.11, 0.11), 0.03);
        d = max(sq_out, -sq_in);
    } else if (icon_id == 9u) {
        // Settings: crisp 8-tooth hollow gear
        let ang = atan2(p.y, p.x);
        let tooth = 0.095 * cos(ang * 8.0);
        let outer = length(p) - (0.58 + tooth);
        let inner = length(p) - 0.27;
        d = max(outer, -inner);
    } else if (icon_id == 10u) {
        // Play triangle
        d = sd_triangle_right(p, 0.65);
    } else if (icon_id == 11u) {
        // Back chevron
        let top_seg = sd_segment(p, vec2<f32>(0.24, -0.50), vec2<f32>(-0.26, 0.0)) - 0.11;
        let bot_seg = sd_segment(p, vec2<f32>(-0.26, 0.0), vec2<f32>(0.24, 0.50)) - 0.11;
        d = min(top_seg, bot_seg);
    }

    return 1.0 - smoothstep(-aa, aa, d);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let radius = in.params.x;
    let border_w = in.params.y;
    let glow_rad = in.params.z;
    let grad_mode = u32(in.params.w + 0.5);

    let glass_amt = in.extra.x;
    let icon_id = u32(in.extra.y + 0.5);

    // Analytical SDF vector icon path
    if (icon_id > 0u) {
        let min_dim = min(in.half_size.x, in.half_size.y);
        let p = in.local_pos / max(min_dim, 1.0);
        let alpha = eval_icon_alpha(icon_id, p, min_dim * 2.0) * in.color_from.a;
        if (alpha < 0.004) {
            discard;
        }
        return vec4<f32>(in.color_from.rgb, alpha);
    }

    let dist = sd_rounded_box(in.local_pos, in.half_size, radius);

    var t = 0.0;
    if (grad_mode == 1u) {
        t = 1.0 - in.uv.y;
    } else if (grad_mode == 2u) {
        t = in.uv.y;
    } else if (grad_mode == 3u) {
        t = in.uv.x;
    } else if (grad_mode == 4u) {
        t = 1.0 - in.uv.x;
    }
    var fill_col = mix(in.color_from, in.color_to, t);

    // Frosted glass sheen: subtle luminous top highlight + warm horizontal depth
    if (glass_amt > 0.01) {
        let top_sheen = pow(1.0 - in.uv.y, 2.2) * 0.14 * glass_amt;
        let side_depth = (1.0 - in.uv.x) * 0.07 * glass_amt;
        fill_col = vec4<f32>(
            clamp(fill_col.rgb + vec3<f32>(top_sheen + side_depth), vec3<f32>(0.0), vec3<f32>(1.0)),
            fill_col.a
        );
    }

    let aa = 1.0;
    let fill_alpha = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, dist);

    var out_col = vec4<f32>(0.0, 0.0, 0.0, 0.0);

    // 1. Soft outer ambient glow / crisp elevation shadow
    if (glow_rad > 0.5 && in.glow_color.a > 0.001 && dist > -1.0) {
        let g = exp(-max(dist, 0.0) / max(glow_rad * 0.30, 1.0));
        let glow_a = g * in.glow_color.a * (1.0 - fill_alpha * 0.92);
        out_col = vec4<f32>(in.glow_color.rgb * glow_a, glow_a);
    }

    // 2. Main fill
    if (fill_alpha > 0.001 && fill_col.a > 0.001) {
        let fa = fill_col.a * fill_alpha;
        let src = vec4<f32>(fill_col.rgb * fa, fa);
        out_col = src + out_col * (1.0 - src.a);
    }

    // 3. Crisp analytical border / specular frosted-glass rim
    var eff_border_w = border_w;
    var eff_border_col = in.border_color;
    if (glass_amt > 0.01 && eff_border_w < 0.25) {
        eff_border_w = 1.6;
        let rim_strength = mix(0.42, 0.12, in.uv.y) * glass_amt;
        eff_border_col = vec4<f32>(1.0, 1.0, 1.0, rim_strength);
    }

    if (eff_border_w > 0.25 && eff_border_col.a > 0.001) {
        let outer = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, dist);
        let inner = 1.0 - smoothstep(-aa * 0.5, aa * 0.5, dist + eff_border_w);
        let ring_mask = clamp(outer - inner, 0.0, 1.0);
        let ba = eff_border_col.a * ring_mask;
        let b_src = vec4<f32>(eff_border_col.rgb * ba, ba);
        out_col = b_src + out_col * (1.0 - b_src.a);
    }

    if (out_col.a < 0.002) {
        discard;
    }

    return vec4<f32>(out_col.rgb / max(out_col.a, 0.0001), out_col.a);
}
