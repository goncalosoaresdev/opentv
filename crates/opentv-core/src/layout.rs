use std::cell::RefCell;
use std::collections::HashMap;

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight, Wrap};
use taffy::prelude::*;

use opentv_blade::{Align, FlexDir, FontWeight, Justify, SizeSpec};

use crate::scene::{NodeId, NodeKind, Rect, Scene};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MeasureKey {
    text: String,
    font_size_q: u16,
    weight: u8,
    wrap_w_q: u32,
}

struct TextMeasurer {
    font_system: FontSystem,
    cache: HashMap<MeasureKey, (f32, f32)>,
}

impl TextMeasurer {
    fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            cache: HashMap::with_capacity(256),
        }
    }

    /// Measures exact shaped text width & height using the same `cosmic-text` font metrics
    /// that `glyphon` renders with, guaranteeing pixel-exact alignment across all labels.
    fn measure(
        &mut self,
        text: &str,
        font_size: f32,
        weight: FontWeight,
        max_w: Option<f32>,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, font_size * 1.26);
        }

        let weight_u8 = match weight {
            FontWeight::Normal => 0,
            FontWeight::Medium => 1,
            FontWeight::SemiBold => 2,
            FontWeight::Bold => 3,
        };
        let key = MeasureKey {
            text: text.to_string(),
            font_size_q: (font_size * 2.0).round() as u16,
            weight: weight_u8,
            wrap_w_q: max_w.map(|w| w.round() as u32).unwrap_or(u32::MAX),
        };

        if let Some(&cached) = self.cache.get(&key) {
            return cached;
        }

        let line_h = font_size * 1.26;
        let mut buf = Buffer::new(&mut self.font_system, Metrics::new(font_size, line_h));
        buf.set_wrap(if max_w.is_some() {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        });
        buf.set_size(max_w, None);

        let ct_weight = match weight {
            FontWeight::Normal => Weight::NORMAL,
            FontWeight::Medium => Weight::MEDIUM,
            FontWeight::SemiBold => Weight::SEMIBOLD,
            FontWeight::Bold => Weight::BOLD,
        };
        let shaping = if text.is_ascii() {
            Shaping::Basic
        } else {
            Shaping::Advanced
        };

        buf.set_text(
            text,
            &Attrs::new().family(Family::SansSerif).weight(ct_weight),
            shaping,
            None,
        );
        buf.shape_until_scroll(&mut self.font_system, false);

        let mut measured_w = 0.0f32;
        let mut line_count = 0usize;
        for run in buf.layout_runs() {
            measured_w = measured_w.max(run.line_w);
            line_count += 1;
        }

        let w = (measured_w.ceil() + 2.0).max(4.0);
        let h = ((line_count.max(1) as f32) * line_h).ceil();

        if self.cache.len() > 2048 {
            self.cache.clear();
        }
        self.cache.insert(key, (w, h));
        (w, h)
    }
}

thread_local! {
    static TEXT_MEASURER: RefCell<TextMeasurer> = RefCell::new(TextMeasurer::new());
}

/// Computes crisp pixel layout rects for the entire flat scene graph using Taffy + exact font metrics.
pub fn compute_layout(scene: &mut Scene, viewport_w: f32, viewport_h: f32) {
    let Some(root_id) = scene.root else {
        return;
    };

    let mut taffy: TaffyTree<()> = TaffyTree::new();
    let mut map: HashMap<NodeId, taffy::NodeId> = HashMap::with_capacity(scene.nodes.len());

    let root_taffy = build_taffy_node(scene, root_id, &mut taffy, &mut map);

    let avail = Size {
        width: AvailableSpace::Definite(viewport_w),
        height: AvailableSpace::Definite(viewport_h),
    };
    let _ = taffy.compute_layout(root_taffy, avail);

    write_back_layout(scene, root_id, &taffy, &map, 0.0, 0.0);
}

fn build_taffy_node(
    scene: &Scene,
    node_id: NodeId,
    taffy: &mut TaffyTree<()>,
    map: &mut HashMap<NodeId, taffy::NodeId>,
) -> taffy::NodeId {
    let node = &scene.nodes[node_id];
    let child_ids: Vec<taffy::NodeId> = node
        .children
        .iter()
        .map(|&cid| build_taffy_node(scene, cid, taffy, map))
        .collect();

    let s = &node.style;
    let mut style = Style {
        display: Display::Flex,
        flex_direction: match s.direction.unwrap_or(FlexDir::Column) {
            FlexDir::Row => FlexDirection::Row,
            FlexDir::Column => FlexDirection::Column,
        },
        flex_grow: s.flex_grow,
        flex_shrink: s.flex_shrink,
        ..Style::default()
    };

    if let Some(a) = s.align_items {
        style.align_items = match a {
            Align::Start => AlignItems::FLEX_START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::FLEX_END,
            Align::Stretch => AlignItems::STRETCH,
        };
    }

    if let Some(a) = s.align_self {
        style.align_self = Some(match a {
            Align::Start => AlignItems::FLEX_START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::FLEX_END,
            Align::Stretch => AlignItems::STRETCH,
        });
    }

    if let Some(j) = s.justify_content {
        style.justify_content = match j {
            Justify::Start => JustifyContent::FLEX_START,
            Justify::Center => JustifyContent::CENTER,
            Justify::End => JustifyContent::FLEX_END,
            Justify::SpaceBetween => JustifyContent::SPACE_BETWEEN,
            Justify::SpaceAround => JustifyContent::SPACE_AROUND,
        };
    }

    style.size = Size {
        width: size_to_dim(s.width),
        height: size_to_dim(s.height),
    };

    // Exact shaped font measurement for Text & Clock nodes (pixel-perfect alignment!)
    if matches!(node.kind, NodeKind::Text | NodeKind::Clock) {
        let txt = node.text.as_deref().unwrap_or("");
        let wrap_constraint = match s.width {
            SizeSpec::Px(px) if px > 0.0 && !s.truncate => Some(px),
            _ => None,
        };
        let (exact_w, exact_h) = TEXT_MEASURER.with(|m| {
            m.borrow_mut()
                .measure(txt, s.font_size, s.font_weight, wrap_constraint)
        });

        if s.width == SizeSpec::Auto {
            style.size.width = Dimension::length(exact_w);
            if s.truncate {
                style.flex_shrink = 0.0;
            } else {
                style.max_size.width = LengthPercentageAuto::percent(1.0);
            }
        }
        if s.height == SizeSpec::Auto {
            style.size.height = Dimension::length(exact_h);
        }
    }

    style.padding = taffy::Rect {
        top: LengthPercentage::length(s.padding.top),
        right: LengthPercentage::length(s.padding.right),
        bottom: LengthPercentage::length(s.padding.bottom),
        left: LengthPercentage::length(s.padding.left),
    };

    style.margin = taffy::Rect {
        top: LengthPercentageAuto::length(s.margin.top),
        right: LengthPercentageAuto::length(s.margin.right),
        bottom: LengthPercentageAuto::length(s.margin.bottom),
        left: LengthPercentageAuto::length(s.margin.left),
    };

    style.gap = Size {
        width: LengthPercentage::length(s.gap),
        height: LengthPercentage::length(s.gap),
    };

    let tid = taffy
        .new_with_children(style, &child_ids)
        .expect("taffy node allocation");
    map.insert(node_id, tid);
    tid
}

fn size_to_dim(spec: SizeSpec) -> Dimension {
    match spec {
        SizeSpec::Auto => Dimension::auto(),
        SizeSpec::Px(px) => Dimension::length(px),
        SizeSpec::Full => Dimension::percent(1.0),
    }
}

fn write_back_layout(
    scene: &mut Scene,
    node_id: NodeId,
    taffy: &TaffyTree<()>,
    map: &HashMap<NodeId, taffy::NodeId>,
    parent_x: f32,
    parent_y: f32,
) {
    let tid = map[&node_id];
    let layout = taffy.layout(tid).expect("taffy layout");
    let local = Rect {
        x: layout.location.x,
        y: layout.location.y,
        w: layout.size.width,
        h: layout.size.height,
    };
    let abs = Rect {
        x: parent_x + local.x,
        y: parent_y + local.y,
        w: local.w,
        h: local.h,
    };

    let children = {
        let node = &mut scene.nodes[node_id];
        node.local_rect = local;
        node.abs_rect = abs;
        node.children.clone()
    };

    for cid in children {
        write_back_layout(scene, cid, taffy, map, abs.x, abs.y);
    }
}
