use std::collections::HashMap;

use opentv_core::{NodeId, NodeKind, Rect, Scene};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone)]
pub struct FocusChange {
    pub previous: Option<NodeId>,
    pub current: NodeId,
    pub key: String,
}

/// First-class 10-foot spatial focus engine with scope focus memory and modal focus traps.
#[derive(Debug, Default)]
pub struct FocusManager {
    focused_key: Option<String>,
    focused_node: Option<NodeId>,
    /// Maps `scope_key -> last_focused_child_key`.
    scope_memory: HashMap<String, String>,
}

impl FocusManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focused_node
    }

    pub fn focused_key(&self) -> Option<&str> {
        self.focused_key.as_deref()
    }

    /// Re-bind focus after a scene rebuild or hot-reload.
    /// Keeps exact focus on the same key, or falls back to the first focusable node.
    pub fn sync_with_scene(&mut self, scene: &Scene) -> Option<FocusChange> {
        let prev = self.focused_node;
        let trap_root = find_active_trap(scene);

        if let Some(key) = &self.focused_key
            && let Some(id) = scene.find_by_key(key)
            && scene.nodes[id].focusable
            && is_within_root(scene, id, trap_root)
        {
            self.focused_node = Some(id);
            self.record_scope_memory(scene, id);
            return None;
        }

        // Pick first focusable inside trap (or entire scene)
        let first = find_first_focusable(scene, trap_root);
        self.focused_node = first;
        self.focused_key = first.map(|id| scene.nodes[id].key.clone());
        if let Some(id) = first {
            self.record_scope_memory(scene, id);
            return Some(FocusChange {
                previous: prev,
                current: id,
                key: scene.nodes[id].key.clone(),
            });
        }
        None
    }

    pub fn set_focus_by_key(&mut self, scene: &Scene, key: &str) -> Option<FocusChange> {
        let id = scene.find_by_key(key)?;
        if !scene.nodes[id].focusable {
            return None;
        }
        let prev = self.focused_node;
        self.focused_node = Some(id);
        self.focused_key = Some(key.to_string());
        self.record_scope_memory(scene, id);
        Some(FocusChange {
            previous: prev,
            current: id,
            key: key.to_string(),
        })
    }

    /// Move focus spatially in `dir` using 10-foot weighted geometry + scope memory.
    pub fn move_focus(&mut self, scene: &Scene, dir: Direction) -> Option<FocusChange> {
        let Some(current_id) = self.focused_node else {
            return self.sync_with_scene(scene);
        };
        if !scene.nodes.contains_key(current_id) {
            return self.sync_with_scene(scene);
        }

        let trap_root = find_active_trap(scene);
        let cur_rect = scene.visual_rect(current_id);
        let cur_scope = nearest_remember_scope(scene, current_id);

        let mut best: Option<(NodeId, f32)> = None;

        for (cand_id, cand) in scene.nodes.iter() {
            if cand_id == current_id || !cand.focusable {
                continue;
            }
            if !is_within_root(scene, cand_id, trap_root) {
                continue;
            }

            // Skip siblings in the same scope when moving along the *cross* axis:
            // - Left/Right inside a vertical Rail should always leave the Rail
            // - Up/Down inside a horizontal Shelf should always leave the Shelf
            let cand_scope = nearest_remember_scope(scene, cand_id);
            if let Some(sc_id) = cur_scope
                && cur_scope == cand_scope
            {
                let kind = scene.nodes[sc_id].kind;
                let cross_axis_in_same_scope = (kind == NodeKind::Rail
                    && matches!(dir, Direction::Left | Direction::Right))
                    || (kind == NodeKind::Shelf && matches!(dir, Direction::Up | Direction::Down));
                if cross_axis_in_same_scope {
                    continue;
                }
            }

            let cand_rect = scene.visual_rect(cand_id);
            let Some(mut score) = spatial_score(cur_rect, cand_rect, dir) else {
                continue;
            };

            // Prefer staying inside the same shelf (Left/Right) or same rail (Up/Down)
            if let Some(sc_id) = cur_scope {
                let kind = scene.nodes[sc_id].kind;
                let same_axis_scope = (kind == NodeKind::Shelf
                    && matches!(dir, Direction::Left | Direction::Right))
                    || (kind == NodeKind::Rail && matches!(dir, Direction::Up | Direction::Down));
                if same_axis_scope && cur_scope == cand_scope {
                    score *= 0.65;
                }
            }

            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((cand_id, score));
            }
        }

        let (mut next_id, _) = best?;

        // Scope Focus Memory: entering a different shelf vertically OR a different rail horizontally
        // restores the exact item you last focused inside that scope!
        let next_scope = nearest_remember_scope(scene, next_id);
        if next_scope.is_some()
            && next_scope != cur_scope
            && let Some(scope_id) = next_scope
        {
            let scope_kind = scene.nodes[scope_id].kind;
            let cross_axis_entry = (scope_kind == NodeKind::Shelf
                && matches!(dir, Direction::Up | Direction::Down))
                || (scope_kind == NodeKind::Rail
                    && matches!(dir, Direction::Left | Direction::Right));
            if cross_axis_entry {
                let scope_key = &scene.nodes[scope_id].key;
                if let Some(mem_key) = self.scope_memory.get(scope_key)
                    && let Some(mem_id) = scene.find_by_key(mem_key)
                    && scene.nodes[mem_id].focusable
                    && is_within_root(scene, mem_id, Some(scope_id))
                {
                    next_id = mem_id;
                }
            }
        }

        let prev = self.focused_node;
        self.focused_node = Some(next_id);
        let key = scene.nodes[next_id].key.clone();
        self.focused_key = Some(key.clone());
        self.record_scope_memory(scene, next_id);

        Some(FocusChange {
            previous: prev,
            current: next_id,
            key,
        })
    }

    /// Update scroll-camera targets for ancestor `Shelf` (horizontal) & `Swimlane` (vertical)
    /// so the focused element glides effortlessly into view.
    pub fn update_cameras(&self, scene: &mut Scene, viewport_w: f32, viewport_h: f32) {
        let Some(focused_id) = self.focused_node else {
            return;
        };
        let Some(focused) = scene.nodes.get(focused_id) else {
            return;
        };
        let f_abs = focused.abs_rect;

        let mut ancestors = Vec::new();
        let mut cur = focused.parent;
        while let Some(pid) = cur {
            ancestors.push(pid);
            cur = scene.nodes.get(pid).and_then(|n| n.parent);
        }

        for aid in ancestors {
            let Some(anc) = scene.nodes.get(aid) else {
                continue;
            };
            match anc.kind {
                NodeKind::Shelf => {
                    let shelf_left = anc.abs_rect.x;
                    let safe_left: f32 = 72.0;
                    let safe_right = viewport_w - 96.0;
                    let card_rel_x = f_abs.x - shelf_left;

                    // Keep focused card smoothly inside horizontal safe zone
                    let cur_target = anc.scroll_x.target;
                    let projected_left = shelf_left + card_rel_x - cur_target;
                    let projected_right = projected_left + f_abs.w;

                    let mut new_target = cur_target;
                    if projected_right > safe_right {
                        new_target = (shelf_left + card_rel_x + f_abs.w) - safe_right;
                    } else if projected_left < safe_left.max(shelf_left) {
                        new_target = (card_rel_x - (safe_left - shelf_left).max(0.0)).max(0.0);
                    }
                    // Also compute max horizontal scroll from children
                    let max_right = anc
                        .children
                        .iter()
                        .filter_map(|&cid| scene.nodes.get(cid))
                        .map(|c| c.abs_rect.right() - shelf_left)
                        .fold(0.0f32, f32::max);
                    let max_scroll = (max_right - (viewport_w - shelf_left - 72.0)).max(0.0);
                    let clamped = new_target.clamp(0.0, max_scroll);
                    scene.nodes[aid].scroll_x.set_target(clamped);
                }
                NodeKind::Swimlane => {
                    let lane_top = anc.abs_rect.y;
                    let safe_top = lane_top + 24.0;
                    let safe_bottom = viewport_h - 64.0;
                    let cur_target = anc.scroll_y.target;
                    let proj_top = f_abs.y - cur_target;
                    let proj_bottom = proj_top + f_abs.h;

                    let mut new_target = cur_target;
                    if proj_bottom > safe_bottom {
                        new_target = (f_abs.y + f_abs.h) - safe_bottom;
                    } else if proj_top < safe_top {
                        new_target = (f_abs.y - safe_top).max(0.0);
                    }
                    scene.nodes[aid].scroll_y.set_target(new_target.max(0.0));
                }
                _ => {}
            }
        }
    }

    fn record_scope_memory(&mut self, scene: &Scene, node_id: NodeId) {
        let node_key = scene.nodes[node_id].key.clone();
        let mut cur = scene.nodes[node_id].parent;
        while let Some(pid) = cur {
            if let Some(p) = scene.nodes.get(pid) {
                if p.remember_focus && matches!(p.kind, NodeKind::Shelf | NodeKind::Rail) {
                    self.scope_memory.insert(p.key.clone(), node_key.clone());
                    break;
                }
                cur = p.parent;
            } else {
                break;
            }
        }
    }
}

fn spatial_score(cur: Rect, cand: Rect, dir: Direction) -> Option<f32> {
    let dx = cand.center_x() - cur.center_x();
    let dy = cand.center_y() - cur.center_y();

    let (primary, ortho, overlap) = match dir {
        Direction::Right => {
            if dx <= 4.0 {
                return None;
            }
            let overlap = (cur.bottom().min(cand.bottom()) - cur.y.max(cand.y)).max(0.0);
            (dx, dy.abs(), overlap > 0.0)
        }
        Direction::Left => {
            if dx >= -4.0 {
                return None;
            }
            let overlap = (cur.bottom().min(cand.bottom()) - cur.y.max(cand.y)).max(0.0);
            (-dx, dy.abs(), overlap > 0.0)
        }
        Direction::Down => {
            if dy <= 4.0 {
                return None;
            }
            let overlap = (cur.right().min(cand.right()) - cur.x.max(cand.x)).max(0.0);
            (dy, dx.abs(), overlap > 0.0)
        }
        Direction::Up => {
            if dy >= -4.0 {
                return None;
            }
            let overlap = (cur.right().min(cand.right()) - cur.x.max(cand.x)).max(0.0);
            (-dy, dx.abs(), overlap > 0.0)
        }
    };

    // Weight orthogonal drift heavily so D-pad stays intuitive on grids & shelves
    let ortho_weight = if overlap { 1.4 } else { 3.5 };
    Some(primary + ortho * ortho_weight)
}

fn nearest_remember_scope(scene: &Scene, id: NodeId) -> Option<NodeId> {
    let mut cur = scene.nodes.get(id)?.parent;
    while let Some(pid) = cur {
        let p = scene.nodes.get(pid)?;
        if p.remember_focus && matches!(p.kind, NodeKind::Shelf | NodeKind::Rail) {
            return Some(pid);
        }
        cur = p.parent;
    }
    None
}

fn find_active_trap(scene: &Scene) -> Option<NodeId> {
    scene
        .nodes
        .iter()
        .find_map(|(id, n)| if n.focus_trap { Some(id) } else { None })
}

fn is_within_root(scene: &Scene, node_id: NodeId, root: Option<NodeId>) -> bool {
    let Some(root_id) = root else {
        return true;
    };
    let mut cur = Some(node_id);
    while let Some(id) = cur {
        if id == root_id {
            return true;
        }
        cur = scene.nodes.get(id).and_then(|n| n.parent);
    }
    false
}

fn find_first_focusable(scene: &Scene, root: Option<NodeId>) -> Option<NodeId> {
    let start = root.or(scene.root)?;
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if node.focusable {
            return Some(id);
        }
        for &cid in node.children.iter().rev() {
            stack.push(cid);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentv_blade::TemplateRegistry;
    use opentv_core::{Scope, Value, build_scene, compute_layout};

    #[test]
    fn spatial_dpad_and_shelf_focus_memory_work() {
        let mut reg = TemplateRegistry::new();
        reg.register_source(
            "screens.test",
            r#"
            <screen class="bg-zinc-950 safe-area">
                <swimlane class="gap-8">
                    <shelf key="row1" title="Row 1" class="gap-6">
                        <card key="r1c1" class="w-48 h-48"></card>
                        <card key="r1c2" class="w-48 h-48"></card>
                        <card key="r1c3" class="w-48 h-48"></card>
                    </shelf>
                    <shelf key="row2" title="Row 2" class="gap-6">
                        <card key="r2c1" class="w-48 h-48"></card>
                        <card key="r2c2" class="w-48 h-48"></card>
                    </shelf>
                </swimlane>
            </screen>
            "#,
        )
        .unwrap();

        let scope = Scope::new();
        let mut scene = build_scene(&reg, "screens.test", &scope, &Default::default()).unwrap();
        compute_layout(&mut scene, 1920.0, 1080.0);

        let mut fm = FocusManager::new();
        fm.sync_with_scene(&scene);
        assert_eq!(fm.focused_key(), Some("r1c1"));

        // Move right twice -> r1c3
        fm.move_focus(&scene, Direction::Right);
        assert_eq!(fm.focused_key(), Some("r1c2"));
        fm.move_focus(&scene, Direction::Right);
        assert_eq!(fm.focused_key(), Some("r1c3"));

        // Move down -> enters row2 (r2c2 is closest horizontally)
        fm.move_focus(&scene, Direction::Down);
        assert_eq!(fm.focused_key(), Some("r2c2"));

        // Move left in row2 -> r2c1
        fm.move_focus(&scene, Direction::Left);
        assert_eq!(fm.focused_key(), Some("r2c1"));

        // Move up -> focus memory restores r1c3 in row1!
        fm.move_focus(&scene, Direction::Up);
        assert_eq!(fm.focused_key(), Some("r1c3"));
        let _ = Value::Null;
    }
}
