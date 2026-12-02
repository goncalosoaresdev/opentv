use slotmap::{SlotMap, new_key_type};

use opentv_blade::{Color, NodeStyle};

use crate::spring::Spring;
use crate::value::Value;

new_key_type! {
    /// Arena handle for a node inside the flat OpenTV scene graph.
    pub struct NodeId;
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center_x(&self) -> f32 {
        self.x + self.w * 0.5
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Screen,
    Container,
    Swimlane,
    Shelf,
    Rail,
    Hero,
    Card,
    Button,
    Icon,
    Image,
    QrCode,
    Text,
    Clock,
    Overlay,
    VideoHole,
    Modal,
}

/// Concrete evaluated action attached to a node's remote event (`@select`, `@focus`, `@back`).
#[derive(Debug, Clone)]
pub struct BoundAction {
    pub name: String,
    pub args: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct SceneNode {
    pub key: String,
    pub tag: String,
    pub kind: NodeKind,
    pub style: NodeStyle,
    pub text: Option<String>,
    pub icon_name: Option<String>,
    pub image_src: Option<String>,
    pub qr_value: Option<String>,
    pub backdrop_path: Option<String>,
    pub backdrop_tint: Option<Color>,
    pub accent_color: Option<Color>,
    pub badge: Option<String>,
    pub focusable: bool,
    pub focus_scope: bool,
    pub remember_focus: bool,
    pub focus_trap: bool,
    pub on_select: Option<BoundAction>,
    pub on_focus: Option<BoundAction>,
    pub on_back: Option<BoundAction>,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    /// Computed layout rect relative to parent.
    pub local_rect: Rect,
    /// Computed absolute screen rect (before scroll offsets).
    pub abs_rect: Rect,
    /// Horizontal & vertical camera springs (active on Shelf / Swimlane).
    pub scroll_x: Spring,
    pub scroll_y: Spring,
    /// Animated 0..1 focus progress & scale springs.
    pub focus_t: Spring,
    pub scale_t: Spring,
}

/// Preserved animation state keyed by stable node key so hot-reload keeps springs silky.
#[derive(Debug, Clone, Copy)]
pub struct SavedNodeMotion {
    pub scroll_x: Spring,
    pub scroll_y: Spring,
    pub focus_t: Spring,
    pub scale_t: Spring,
}

/// Flat arena-backed TV scene graph.
#[derive(Debug, Default)]
pub struct Scene {
    pub nodes: SlotMap<NodeId, SceneNode>,
    pub root: Option<NodeId>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, node: SceneNode) -> NodeId {
        self.nodes.insert(node)
    }

    pub fn add_child(&mut self, parent: NodeId, child: NodeId) {
        if let Some(c) = self.nodes.get_mut(child) {
            c.parent = Some(parent);
        }
        if let Some(p) = self.nodes.get_mut(parent) {
            p.children.push(child);
        }
    }

    pub fn find_by_key(&self, key: &str) -> Option<NodeId> {
        self.nodes
            .iter()
            .find_map(|(id, n)| if n.key == key { Some(id) } else { None })
    }

    /// Compute the effective screen-space rect accounting for all ancestor scroll springs.
    pub fn visual_rect(&self, id: NodeId) -> Rect {
        let Some(node) = self.nodes.get(id) else {
            return Rect::default();
        };
        let mut ox = 0.0f32;
        let mut oy = 0.0f32;
        let mut cur = node.parent;
        while let Some(pid) = cur {
            if let Some(p) = self.nodes.get(pid) {
                ox -= p.scroll_x.value;
                oy -= p.scroll_y.value;
                cur = p.parent;
            } else {
                break;
            }
        }
        Rect {
            x: node.abs_rect.x + ox,
            y: node.abs_rect.y + oy,
            w: node.abs_rect.w,
            h: node.abs_rect.h,
        }
    }

    /// Snapshot current spring animations before rebuilding the scene tree.
    pub fn snapshot_motion(&self) -> std::collections::HashMap<String, SavedNodeMotion> {
        self.nodes
            .values()
            .map(|n| {
                (
                    n.key.clone(),
                    SavedNodeMotion {
                        scroll_x: n.scroll_x,
                        scroll_y: n.scroll_y,
                        focus_t: n.focus_t,
                        scale_t: n.scale_t,
                    },
                )
            })
            .collect()
    }

    /// Advance all springs by `dt` seconds. Returns `true` if any spring is active.
    pub fn step_animations(&mut self, focused: Option<NodeId>, dt: f32) -> bool {
        let mut any_moving = false;
        for (id, node) in self.nodes.iter_mut() {
            let is_focused = Some(id) == focused;
            node.focus_t.set_target(if is_focused { 1.0 } else { 0.0 });
            let target_scale = if is_focused {
                node.style.focus.scale.unwrap_or(1.0)
            } else {
                1.0
            };
            node.scale_t.set_target(target_scale);

            any_moving |= node.focus_t.step(dt);
            any_moving |= node.scale_t.step(dt);
            any_moving |= node.scroll_x.step(dt);
            any_moving |= node.scroll_y.step(dt);
        }
        any_moving
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}
