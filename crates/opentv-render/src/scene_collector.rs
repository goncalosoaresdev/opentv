use bytemuck::{Pod, Zeroable};
use opentv_blade::{Color, FontWeight, GradientDir, TextAlign};
use opentv_core::{NodeId, NodeKind, Rect, Scene};

/// GPU-packed instance for our single-pass instanced SDF quad + glass + vector icon pipeline.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct QuadInstance {
    pub bounds: [f32; 4],
    pub color_from: [f32; 4],
    pub color_to: [f32; 4],
    pub border_color: [f32; 4],
    pub glow_color: [f32; 4],
    pub params: [f32; 4], // radius, border_width, glow_radius, gradient_mode
    pub extra: [f32; 4],  // glass_amount, icon_id, focus_t, _pad
}

/// Logical text draw item collected from the flat scene graph.
#[derive(Debug, Clone)]
pub struct TextItem {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub max_w: f32,
    pub max_h: f32,
    pub font_size: f32,
    pub weight: FontWeight,
    pub align: TextAlign,
    pub color: Color,
    pub nowrap: bool,
}

/// Logical rounded `<image>` draw item rendered via the VRAM-capped GPU texture pipeline.
#[derive(Debug, Clone)]
pub struct ImageItem {
    pub src: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub opacity: f32,
}

#[derive(Debug, Default)]
pub struct FrameBatch {
    pub quads: Vec<QuadInstance>,
    pub images: Vec<ImageItem>,
    pub texts: Vec<TextItem>,
    pub overlay_quads: Vec<QuadInstance>,
    pub overlay_texts: Vec<TextItem>,
    pub clear_color: Color,
    pub backdrop_path: Option<String>,
    pub backdrop_tint: Color,
}

/// Telemetry displayed inside the toggleable OpenTV Inspector HUD (`I` key).
#[derive(Debug, Clone, Default)]
pub struct InspectorStats {
    pub enabled: bool,
    pub fps: f32,
    pub frame_ms: f32,
    pub node_count: usize,
    pub route: String,
    pub focused_key: String,
    pub blade_revision: u64,
    pub last_reload_ms: f32,
    pub vram_used_mb: f32,
    pub vram_budget_mb: f32,
    pub cached_assets: usize,
    pub companion_url: String,
}

/// Maps semantic Blade `<icon name="..." />` strings to GPU SDF icon IDs.
fn resolve_icon_id(name: &str) -> f32 {
    match name {
        "netflix" => 1.0,
        "youtube" => 2.0,
        "disney" | "disney+" => 3.0,
        "prime" | "prime-video" => 4.0,
        "twitch" => 5.0,
        "jellyfin" | "media" => 6.0,
        "sources" | "hdmi" => 7.0,
        "apps" | "grid" => 8.0,
        "settings" | "gear" => 9.0,
        "play" => 10.0,
        "back" => 11.0,
        _ => 6.0,
    }
}

/// Walks the flat scene graph and emits GPU instances + text batches.
/// Focused items are deferred to the end of their parent container so their
/// spring scale + frosted glass pill float cleanly above neighboring items.
pub fn collect_frame(
    scene: &Scene,
    focused: Option<NodeId>,
    viewport_w: f32,
    viewport_h: f32,
    inspector: &InspectorStats,
) -> FrameBatch {
    let mut batch = FrameBatch {
        quads: Vec::with_capacity(scene.nodes.len()),
        images: Vec::new(),
        texts: Vec::with_capacity(scene.nodes.len()),
        overlay_quads: Vec::new(),
        overlay_texts: Vec::new(),
        clear_color: Color::from_rgb_u8(9, 9, 11),
        backdrop_path: None,
        backdrop_tint: Color::from_rgb_u8(185, 28, 28),
    };

    if let Some(root_id) = scene.root {
        let root = &scene.nodes[root_id];
        if let Some(bg) = root.style.bg {
            batch.clear_color = bg;
        }
        batch.backdrop_path = root.backdrop_path.clone();
        if let Some(tint) = root.backdrop_tint {
            batch.backdrop_tint = tint;
        } else if let Some(fid) = focused
            && let Some(acc) = scene.nodes[fid]
                .accent_color
                .or(scene.nodes[fid].style.focus.bg)
        {
            batch.backdrop_tint = acc;
        }

        visit_node(
            scene, root_id, focused, 0.0, 0.0, 1.0, None, viewport_w, viewport_h, &mut batch,
        );
    }

    if inspector.enabled {
        append_inspector_hud(
            &mut batch, scene, focused, viewport_w, viewport_h, inspector,
        );
    }

    batch
}

#[allow(clippy::too_many_arguments)]
fn visit_node(
    scene: &Scene,
    id: NodeId,
    focused: Option<NodeId>,
    scroll_ox: f32,
    scroll_oy: f32,
    inherited_scale: f32,
    scale_pivot: Option<(f32, f32)>,
    viewport_w: f32,
    viewport_h: f32,
    batch: &mut FrameBatch,
) {
    let Some(node) = scene.nodes.get(id) else {
        return;
    };

    let base_rect = Rect {
        x: node.abs_rect.x - scroll_ox,
        y: node.abs_rect.y - scroll_oy,
        w: node.abs_rect.w,
        h: node.abs_rect.h,
    };

    let node_scale = node.scale_t.value.clamp(0.5, 1.5);
    let my_scale = (node_scale * inherited_scale).clamp(0.5, 1.5);
    let pivot = if (node_scale - 1.0).abs() > 0.001 {
        // Keep left rails left-anchored and right-aligned utility pills right-anchored during scale!
        let px = if node.tag == "rail-item" {
            base_rect.x + base_rect.w * 0.22
        } else if node.style.justify_content == Some(opentv_blade::Justify::End) {
            base_rect.right() - base_rect.w * 0.18
        } else {
            base_rect.center_x()
        };
        Some((px, base_rect.center_y()))
    } else {
        scale_pivot
    };

    let rect = if let Some((px, py)) = pivot {
        scale_rect_around(base_rect, px, py, my_scale)
    } else {
        base_rect
    };

    let margin = 120.0;
    let visible = rect.right() >= -margin
        && rect.x <= viewport_w + margin
        && rect.bottom() >= -margin
        && rect.y <= viewport_h + margin;

    let ft = node.focus_t.value.clamp(0.0, 1.0);
    let s = &node.style;

    // Emit analytical GPU SDF vector icon
    if visible && node.kind == NodeKind::Icon {
        if let Some(icon_name) = &node.icon_name {
            let parent_ft = node
                .parent
                .and_then(|pid| scene.nodes.get(pid))
                .map(|p| p.focus_t.value.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let col = if let Some(fc) = s.focus.text_color {
                s.text_color.lerp(fc, parent_ft.max(ft))
            } else {
                s.text_color
            };
            let alpha = col.a * s.opacity * (0.82 + 0.18 * parent_ft);
            batch.quads.push(QuadInstance {
                bounds: [rect.x, rect.y, rect.w, rect.h],
                color_from: col.with_alpha(alpha).to_array(),
                color_to: col.with_alpha(alpha).to_array(),
                border_color: [0.0; 4],
                glow_color: [0.0; 4],
                params: [0.0, 0.0, 0.0, 0.0],
                extra: [0.0, resolve_icon_id(icon_name), parent_ft, 0.0],
            });
        }
        return;
    }

    // Emit `<image>` rounded GPU texture item (with subtle placeholder quad underneath while decoding)
    if visible && node.kind == NodeKind::Image {
        if rect.w > 0.5 && rect.h > 0.5 {
            batch.quads.push(QuadInstance {
                bounds: [rect.x, rect.y, rect.w, rect.h],
                color_from: Color::from_rgb_u8(28, 28, 34).with_alpha(0.75).to_array(),
                color_to: Color::from_rgb_u8(20, 20, 26).with_alpha(0.75).to_array(),
                border_color: [0.0; 4],
                glow_color: [0.0; 4],
                params: [s.radius * my_scale, 0.0, 0.0, 2.0],
                extra: [0.0; 4],
            });
            if let Some(src) = &node.image_src {
                batch.images.push(ImageItem {
                    src: src.clone(),
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    radius: s.radius * my_scale,
                    opacity: s.opacity,
                });
            }
        }
        return;
    }

    // Emit crisp analytical `<qr-code>` modules directly into the single instanced SDF quad pass!
    if visible && node.kind == NodeKind::QrCode {
        if rect.w > 4.0 && rect.h > 4.0 {
            let bg = s.bg.unwrap_or(Color::WHITE);
            batch.quads.push(QuadInstance {
                bounds: [rect.x, rect.y, rect.w, rect.h],
                color_from: bg.to_array(),
                color_to: bg.to_array(),
                border_color: Color::WHITE.with_alpha(0.35).to_array(),
                glow_color: [0.0; 4],
                params: [s.radius * my_scale, 1.5, 0.0, 0.0],
                extra: [0.0; 4],
            });
            if let Some(val) = &node.qr_value {
                emit_qr_modules(val, rect, &mut batch.quads);
            }
        }
        return;
    }

    // Do not draw an opaque root Screen quad over the live ambient Backdrop pass!
    let skip_root_fill = node.kind == NodeKind::Screen;

    if visible && !skip_root_fill && !matches!(node.kind, NodeKind::Text | NodeKind::Clock) {
        let base_bg = s.bg.unwrap_or(Color::TRANSPARENT);
        let fill_from = if let Some(fbg) = s.focus.bg {
            base_bg.lerp(fbg, ft)
        } else if s.gradient_dir != GradientDir::None {
            s.gradient_from.unwrap_or(base_bg)
        } else {
            base_bg
        };

        let fill_to = if s.gradient_dir != GradientDir::None {
            s.gradient_to.unwrap_or(fill_from)
        } else if (s.glass || s.focus.glass) && fill_from.a > 0.01 {
            // Subtle darker-to-warmer horizontal gradient across frosted glass pill
            Color::rgba(
                (fill_from.r * 1.18).min(1.0),
                (fill_from.g * 1.10).min(1.0),
                (fill_from.b * 1.10).min(1.0),
                fill_from.a,
            )
        } else {
            fill_from
        };

        let grad_mode = if s.gradient_dir != GradientDir::None {
            match s.gradient_dir {
                GradientDir::None => 0.0,
                GradientDir::ToTop => 1.0,
                GradientDir::ToBottom => 2.0,
                GradientDir::ToRight => 3.0,
                GradientDir::ToLeft => 4.0,
            }
        } else if s.glass || (s.focus.glass && ft > 0.01) {
            3.0 // Horizontal glass gradient
        } else {
            0.0
        };

        let glass_amt = if s.glass {
            1.0
        } else if s.focus.glass {
            ft
        } else {
            0.0
        };

        let target_ring_w = s.focus.ring_width.unwrap_or(s.ring_width);
        let ring_w = s.ring_width + (target_ring_w - s.ring_width) * ft;

        let ring_col = if let Some(fc) = s.focus.ring_color {
            s.ring_color.lerp(fc, ft)
        } else {
            s.ring_color
        };

        let target_glow_rad = s.focus.glow_radius.unwrap_or(s.glow_radius);
        let glow_rad = s.glow_radius + (target_glow_rad - s.glow_radius) * ft;
        let glow_col = if let Some(gc) = s.focus.glow_color {
            s.glow_color.lerp(gc, ft)
        } else {
            s.glow_color
        };
        let effective_glow_rad = if glow_col.a > 0.001 { glow_rad } else { 0.0 };

        let has_visual = fill_from.a > 0.001
            || fill_to.a > 0.001
            || ring_w > 0.1
            || effective_glow_rad > 0.5
            || glass_amt > 0.01;

        if has_visual && rect.w > 0.5 && rect.h > 0.5 {
            batch.quads.push(QuadInstance {
                bounds: [rect.x, rect.y, rect.w, rect.h],
                color_from: fill_from.with_alpha(fill_from.a * s.opacity).to_array(),
                color_to: fill_to.with_alpha(fill_to.a * s.opacity).to_array(),
                border_color: ring_col.to_array(),
                glow_color: glow_col.to_array(),
                params: [s.radius * my_scale, ring_w, effective_glow_rad, grad_mode],
                extra: [glass_amt, 0.0, ft, 0.0],
            });
        }
    }

    if visible
        && matches!(node.kind, NodeKind::Text | NodeKind::Clock)
        && let Some(txt) = &node.text
        && !txt.is_empty()
    {
        let parent_ft = node
            .parent
            .and_then(|pid| scene.nodes.get(pid))
            .map(|p| p.focus_t.value.clamp(0.0, 1.0))
            .unwrap_or(0.0);
        let txt_col = if let Some(fc) = s.focus.text_color {
            s.text_color.lerp(fc, parent_ft.max(ft))
        } else {
            s.text_color
        };
        let focus_opacity = if node
            .parent
            .and_then(|pid| scene.nodes.get(pid))
            .is_some_and(|p| p.focusable)
        {
            0.78 + 0.22 * parent_ft
        } else {
            1.0
        };
        let in_single_line_control = node
            .parent
            .and_then(|pid| scene.nodes.get(pid))
            .is_some_and(|p| p.kind == NodeKind::Button);
        batch.texts.push(TextItem {
            text: txt.clone(),
            x: rect.x,
            y: rect.y,
            max_w: rect.w.max(20.0),
            max_h: rect.h.max(s.font_size * 1.5),
            font_size: (s.font_size * my_scale).clamp(10.0, 120.0),
            weight: s.font_weight,
            align: s.text_align,
            color: txt_col.with_alpha(txt_col.a * s.opacity * focus_opacity),
            nowrap: s.truncate || in_single_line_control,
        });
    }

    let child_ox = scroll_ox + node.scroll_x.value;
    let child_oy = scroll_oy + node.scroll_y.value;

    let mut deferred_focused = None;
    for &cid in &node.children {
        if Some(cid) == focused {
            deferred_focused = Some(cid);
            continue;
        }
        visit_node(
            scene, cid, focused, child_ox, child_oy, my_scale, pivot, viewport_w, viewport_h, batch,
        );
    }

    if let Some(fid) = deferred_focused {
        visit_node(
            scene, fid, focused, child_ox, child_oy, my_scale, pivot, viewport_w, viewport_h, batch,
        );
    }
}

fn scale_rect_around(r: Rect, px: f32, py: f32, scale: f32) -> Rect {
    if (scale - 1.0).abs() < 0.0005 {
        return r;
    }
    Rect {
        x: px + (r.x - px) * scale,
        y: py + (r.y - py) * scale,
        w: r.w * scale,
        h: r.h * scale,
    }
}

fn append_inspector_hud(
    batch: &mut FrameBatch,
    scene: &Scene,
    focused: Option<NodeId>,
    viewport_w: f32,
    viewport_h: f32,
    stats: &InspectorStats,
) {
    if let Some(fid) = focused {
        let vr = scene.visual_rect(fid);
        batch.overlay_quads.push(QuadInstance {
            bounds: [vr.x - 4.0, vr.y - 4.0, vr.w + 8.0, vr.h + 8.0],
            color_from: Color::TRANSPARENT.to_array(),
            color_to: Color::TRANSPARENT.to_array(),
            border_color: Color::from_rgb_u8(34, 211, 238).with_alpha(0.7).to_array(),
            glow_color: Color::TRANSPARENT.to_array(),
            params: [20.0, 2.0, 0.0, 0.0],
            extra: [0.0; 4],
        });
    }

    // Top-center compact glass HUD pill so it never collides with clock or bottom-right utilities!
    let hud_w = 460.0;
    let hud_h = 264.0;
    let hud_x = (viewport_w - hud_w) * 0.5;
    let hud_y = 28.0;

    batch.overlay_quads.push(QuadInstance {
        bounds: [hud_x, hud_y, hud_w, hud_h],
        color_from: Color::from_rgb_u8(12, 14, 22).with_alpha(0.88).to_array(),
        color_to: Color::from_rgb_u8(20, 24, 38).with_alpha(0.88).to_array(),
        border_color: Color::from_rgb_u8(56, 189, 248).with_alpha(0.55).to_array(),
        glow_color: Color::from_rgb_u8(0, 0, 0).with_alpha(0.4).to_array(),
        params: [20.0, 1.5, 22.0, 2.0],
        extra: [1.0, 0.0, 1.0, 0.0],
    });

    let line1 = format!("FPS: {:5.1}   Frame: {:.2} ms", stats.fps, stats.frame_ms);
    let line2 = format!(
        "Quads/Icons: {}   Images: {}   Text: {}",
        batch.quads.len(),
        batch.images.len(),
        batch.texts.len()
    );
    let line3 = format!("Scene Nodes: {}   Route: {}", stats.node_count, stats.route);
    let line4 = format!("Focus: {}", stats.focused_key);
    let line5 = format!(
        "VRAM Cache: {:.1} / {:.0} MB ({} assets)",
        stats.vram_used_mb, stats.vram_budget_mb, stats.cached_assets
    );
    let line6 = format!(
        "Blade Rev: #{}   Reload: {:.2} ms",
        stats.blade_revision, stats.last_reload_ms
    );
    let line7 = if stats.companion_url.is_empty() {
        "Companion: disabled".to_string()
    } else {
        format!("Phone Remote: {}", stats.companion_url)
    };

    let lines: [(&str, Color, FontWeight); 9] = [
        (
            "OPENTV INSPECTOR  [I to hide]",
            Color::from_rgb_u8(56, 189, 248),
            FontWeight::Bold,
        ),
        (
            &line1,
            Color::from_rgb_u8(52, 211, 153),
            FontWeight::SemiBold,
        ),
        (
            &line2,
            Color::from_rgb_u8(228, 228, 231),
            FontWeight::Normal,
        ),
        (
            &line3,
            Color::from_rgb_u8(212, 212, 216),
            FontWeight::Normal,
        ),
        (
            &line4,
            Color::from_rgb_u8(251, 191, 36),
            FontWeight::SemiBold,
        ),
        (
            &line5,
            Color::from_rgb_u8(129, 140, 248),
            FontWeight::Normal,
        ),
        (
            &line6,
            Color::from_rgb_u8(165, 180, 252),
            FontWeight::Normal,
        ),
        (&line7, Color::from_rgb_u8(52, 211, 153), FontWeight::Normal),
        (
            "Arrows=D-Pad  Enter=OK  Esc=Back  R=Reload",
            Color::from_rgb_u8(161, 161, 170),
            FontWeight::Normal,
        ),
    ];

    for (i, (text, color, weight)) in lines.iter().enumerate() {
        batch.overlay_texts.push(TextItem {
            text: (*text).to_string(),
            x: hud_x + 20.0,
            y: hud_y + 16.0 + (i as f32) * 26.0,
            max_w: hud_w - 40.0,
            max_h: 26.0,
            font_size: if i == 0 { 15.5 } else { 14.5 },
            weight: *weight,
            align: TextAlign::Left,
            color: *color,
            nowrap: true,
        });
    }
    let _ = viewport_h;
}

fn emit_qr_modules(value: &str, rect: Rect, quads: &mut Vec<QuadInstance>) {
    let Ok(code) = qrcode::QrCode::new(value.as_bytes()) else {
        return;
    };
    let width = code.width();
    if width == 0 {
        return;
    }
    let pad = (rect.w.min(rect.h) * 0.09).max(10.0);
    let inner = (rect.w.min(rect.h) - pad * 2.0).max(16.0);
    let cell = inner / width as f32;
    let ox = rect.x + (rect.w - inner) * 0.5;
    let oy = rect.y + (rect.h - inner) * 0.5;
    let ink = Color::from_rgb_u8(12, 12, 16).to_array();

    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == qrcode::Color::Dark {
                quads.push(QuadInstance {
                    bounds: [
                        ox + x as f32 * cell,
                        oy + y as f32 * cell,
                        cell + 0.35,
                        cell + 0.35,
                    ],
                    color_from: ink,
                    color_to: ink,
                    border_color: [0.0; 4],
                    glow_color: [0.0; 4],
                    params: [cell * 0.16, 0.0, 0.0, 0.0],
                    extra: [0.0; 4],
                });
            }
        }
    }
}
