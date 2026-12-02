use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ast::{Element, Node};
use crate::error::Result;
use crate::registry::TemplateRegistry;
use crate::style::SizeSpec;

/// Compact compiled `.blade.tv` layout & theme bundle consumed by the 36 KB Android TV Shell
/// (so editing `.blade.tv` views directly drives both Desktop/Linux AND GLES 2.0 TV sticks!).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AndroidBladeBundle {
    pub schema: String,
    pub revision: u64,
    pub safe_padding_px: f32,
    pub show_clock: bool,
    pub clock_font_size: f32,
    pub rail_item_width: f32,
    pub rail_item_radius: f32,
    pub rail_font_size: f32,
    pub rail_focus_scale: f32,
    pub rail_gap: f32,
    pub glass_dark_alpha: u8,
    pub glass_white_alpha: u8,
    pub glass_rim_alpha: u8,
    pub utilities: Vec<BundleUtility>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleUtility {
    pub id: String,
    pub label: String,
    pub icon: String,
}

impl Default for AndroidBladeBundle {
    fn default() -> Self {
        Self {
            schema: "opentv-android-bundle/v1".into(),
            revision: 1,
            safe_padding_px: 72.0,
            show_clock: true,
            clock_font_size: 46.0,
            rail_item_width: 500.0,
            rail_item_radius: 28.0,
            rail_font_size: 46.0,
            rail_focus_scale: 1.085,
            rail_gap: 14.0,
            glass_dark_alpha: 88,
            glass_white_alpha: 30,
            glass_rim_alpha: 112,
            utilities: vec![
                BundleUtility {
                    id: "sources".into(),
                    label: "Sources".into(),
                    icon: "sources".into(),
                },
                BundleUtility {
                    id: "settings".into(),
                    label: "Settings".into(),
                    icon: "settings".into(),
                },
            ],
        }
    }
}

/// Compiles `.blade.tv` views from `views_dir` into a compact `AndroidBladeBundle`
/// extracting screen padding, clock size, rail pill radius, scale, typography, and glass tuning.
pub fn compile_android_bundle(views_dir: &Path) -> Result<AndroidBladeBundle> {
    let reg = TemplateRegistry::from_dir(views_dir)?;
    let mut bundle = AndroidBladeBundle {
        revision: reg.revision(),
        ..Default::default()
    };

    // Inspect resolved `screens.home` layout & clock
    if let Ok(nodes) = reg.resolve("screens.home") {
        let mut has_clock = false;
        walk_elements(&nodes, &mut |el| {
            if el.tag == "screen" && el.style.padding.left > 0.0 {
                bundle.safe_padding_px = el.style.padding.left;
            }
            if el.tag == "clock" {
                has_clock = true;
                if el.style.font_size > 0.0 {
                    bundle.clock_font_size = el.style.font_size;
                }
            }
            if el.tag == "rail" && el.style.gap > 0.0 {
                bundle.rail_gap = el.style.gap;
            }
        });
        bundle.show_clock = has_clock;
    }

    // Inspect `components.rail-item` for exact Blade pill radius, width, scale, and typography!
    if let Some(comp) = reg.get_component("rail-item") {
        walk_elements(&comp.nodes, &mut |el| {
            if el.tag == "rail-item" || el.tag == "button" || el.tag == "card" {
                if let SizeSpec::Px(w) = el.style.width {
                    bundle.rail_item_width = w.max(360.0);
                }
                if el.style.radius > 0.0 {
                    bundle.rail_item_radius = el.style.radius;
                }
                if let Some(sc) = el.style.focus.scale {
                    bundle.rail_focus_scale = sc.clamp(1.0, 1.18);
                }
                if let Some(fbg) = el.style.focus.bg {
                    bundle.glass_dark_alpha = (fbg.a * 160.0).clamp(40.0, 180.0) as u8;
                }
            }
            if el.tag == "text" && el.style.font_size > 0.0 {
                bundle.rail_font_size = el.style.font_size;
            }
        });
    }

    Ok(bundle)
}

fn walk_elements(nodes: &[Node], f: &mut impl FnMut(&Element)) {
    for node in nodes {
        match node {
            Node::Element(el) => {
                f(el);
                walk_elements(&el.children, f);
            }
            Node::If {
                branches,
                else_branch,
                ..
            } => {
                for (_, b) in branches {
                    walk_elements(b, f);
                }
                walk_elements(else_branch, f);
            }
            Node::ForEach { body, .. } | Node::Section { body, .. } => walk_elements(body, f),
            Node::ForElse { body, empty, .. } => {
                walk_elements(body, f);
                walk_elements(empty, f);
            }
            _ => {}
        }
    }
}
