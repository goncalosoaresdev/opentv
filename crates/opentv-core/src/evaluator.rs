use std::collections::HashMap;

use opentv_blade::{
    ActionExpr, Align, Attr, BladeError, Color, Element, FlexDir, Justify, Node, NodeStyle,
    SizeSpec, TemplateRegistry, parse_classes, parse_color,
};

use crate::scene::{BoundAction, NodeId, NodeKind, SavedNodeMotion, Scene, SceneNode};
use crate::spring::Spring;
use crate::value::{Scope, Value, eval_expr};

/// Evaluates a Blade template + Scope into a flat arena `Scene`, preserving
/// spring motion state across hot-reloads and state updates.
pub fn build_scene(
    registry: &TemplateRegistry,
    template_name: &str,
    scope: &Scope,
    prev_motion: &HashMap<String, SavedNodeMotion>,
) -> Result<Scene, BladeError> {
    let resolved_nodes = registry.resolve(template_name)?;
    let mut builder = SceneBuilder {
        registry,
        scene: Scene::new(),
        prev_motion,
        key_counter: HashMap::new(),
    };

    let mut eval_scope = scope.clone();
    let roots = builder.eval_nodes(&resolved_nodes, &mut eval_scope, &[], "root")?;

    let root_id = if roots.len() == 1 {
        roots[0]
    } else {
        let style = NodeStyle {
            width: SizeSpec::Full,
            height: SizeSpec::Full,
            direction: Some(FlexDir::Column),
            ..NodeStyle::default()
        };
        let wrapper = builder.make_node("root".into(), "screen", NodeKind::Screen, style);
        for c in roots {
            builder.scene.add_child(wrapper, c);
        }
        wrapper
    };

    builder.scene.root = Some(root_id);
    Ok(builder.scene)
}

struct SceneBuilder<'a> {
    registry: &'a TemplateRegistry,
    scene: Scene,
    prev_motion: &'a HashMap<String, SavedNodeMotion>,
    key_counter: HashMap<String, usize>,
}

impl<'a> SceneBuilder<'a> {
    fn unique_key(&mut self, base: String) -> String {
        let entry = self.key_counter.entry(base.clone()).or_insert(0);
        let idx = *entry;
        *entry += 1;
        if idx == 0 {
            base
        } else {
            format!("{base}#{idx}")
        }
    }

    fn make_node(&mut self, key: String, tag: &str, kind: NodeKind, style: NodeStyle) -> NodeId {
        let key = self.unique_key(key);
        let (scroll_x, scroll_y, focus_t, scale_t) = match self.prev_motion.get(&key) {
            Some(saved) => (saved.scroll_x, saved.scroll_y, saved.focus_t, saved.scale_t),
            None => (
                Spring::camera(0.0),
                Spring::camera(0.0),
                Spring::snappy(0.0),
                Spring::snappy(1.0),
            ),
        };

        self.scene.insert(SceneNode {
            key,
            tag: tag.to_string(),
            kind,
            style,
            text: None,
            icon_name: None,
            image_src: None,
            qr_value: None,
            backdrop_path: None,
            backdrop_tint: None,
            accent_color: None,
            badge: None,
            focusable: matches!(kind, NodeKind::Card | NodeKind::Button),
            focus_scope: matches!(
                kind,
                NodeKind::Shelf | NodeKind::Swimlane | NodeKind::Rail | NodeKind::Modal
            ),
            remember_focus: matches!(kind, NodeKind::Shelf | NodeKind::Swimlane | NodeKind::Rail),
            focus_trap: matches!(kind, NodeKind::Modal),
            on_select: None,
            on_focus: None,
            on_back: None,
            parent: None,
            children: Vec::new(),
            local_rect: Default::default(),
            abs_rect: Default::default(),
            scroll_x,
            scroll_y,
            focus_t,
            scale_t,
        })
    }

    fn eval_nodes(
        &mut self,
        nodes: &[Node],
        scope: &mut Scope,
        slot_nodes: &[Node],
        path_prefix: &str,
    ) -> Result<Vec<NodeId>, BladeError> {
        let mut out = Vec::new();
        for (idx, node) in nodes.iter().enumerate() {
            let child_path = format!("{path_prefix}/{idx}");
            match node {
                Node::Element(el) => {
                    if el.is_component {
                        let rendered = self.eval_component(el, scope, &child_path)?;
                        out.extend(rendered);
                    } else {
                        let id = self.eval_element(el, scope, slot_nodes, &child_path)?;
                        out.push(id);
                    }
                }
                Node::Text(t) => {
                    let style = NodeStyle {
                        font_size: 20.0,
                        ..NodeStyle::default()
                    };
                    let id =
                        self.make_node(format!("{child_path}:text"), "text", NodeKind::Text, style);
                    self.scene.nodes[id].text = Some(t.clone());
                    out.push(id);
                }
                Node::Interpolation(expr) => {
                    let val = eval_expr(expr, scope).to_display_string();
                    let style = NodeStyle {
                        font_size: 20.0,
                        ..NodeStyle::default()
                    };
                    let id =
                        self.make_node(format!("{child_path}:echo"), "text", NodeKind::Text, style);
                    self.scene.nodes[id].text = Some(val);
                    out.push(id);
                }
                Node::If {
                    branches,
                    else_branch,
                    ..
                } => {
                    let mut matched = false;
                    for (cond, body) in branches {
                        if eval_expr(cond, scope).is_truthy() {
                            out.extend(self.eval_nodes(body, scope, slot_nodes, &child_path)?);
                            matched = true;
                            break;
                        }
                    }
                    if !matched {
                        out.extend(self.eval_nodes(else_branch, scope, slot_nodes, &child_path)?);
                    }
                }
                Node::ForEach {
                    collection,
                    item_var,
                    index_var,
                    body,
                    ..
                } => {
                    let list = eval_expr(collection, scope);
                    if let Some(items) = list.as_list() {
                        for (i, item) in items.iter().enumerate() {
                            scope.push_frame();
                            scope.set(item_var.clone(), item.clone());
                            if let Some(idx_v) = index_var {
                                scope.set(idx_v.clone(), Value::Number(i as f64));
                            }
                            let item_key = item
                                .get("id")
                                .as_str()
                                .map(|s| format!("{child_path}[{s}]"))
                                .unwrap_or_else(|| format!("{child_path}[{i}]"));
                            out.extend(self.eval_nodes(body, scope, slot_nodes, &item_key)?);
                            scope.pop_frame();
                        }
                    }
                }
                Node::ForElse {
                    collection,
                    item_var,
                    index_var,
                    body,
                    empty,
                    ..
                } => {
                    let list = eval_expr(collection, scope);
                    if let Some(items) = list.as_list() {
                        if items.is_empty() {
                            out.extend(self.eval_nodes(empty, scope, slot_nodes, &child_path)?);
                        } else {
                            for (i, item) in items.iter().enumerate() {
                                scope.push_frame();
                                scope.set(item_var.clone(), item.clone());
                                if let Some(idx_v) = index_var {
                                    scope.set(idx_v.clone(), Value::Number(i as f64));
                                }
                                let item_key = item
                                    .get("id")
                                    .as_str()
                                    .map(|s| format!("{child_path}[{s}]"))
                                    .unwrap_or_else(|| format!("{child_path}[{i}]"));
                                out.extend(self.eval_nodes(body, scope, slot_nodes, &item_key)?);
                                scope.pop_frame();
                            }
                        }
                    } else {
                        out.extend(self.eval_nodes(empty, scope, slot_nodes, &child_path)?);
                    }
                }
                Node::Slot { .. } => {
                    out.extend(self.eval_nodes(slot_nodes, scope, &[], &child_path)?);
                }
                Node::Section { body, .. } => {
                    out.extend(self.eval_nodes(body, scope, slot_nodes, &child_path)?);
                }
                Node::Yield { default, .. } => {
                    if let Some(def) = default {
                        let id = self.make_node(
                            format!("{child_path}:yield"),
                            "text",
                            NodeKind::Text,
                            NodeStyle::default(),
                        );
                        self.scene.nodes[id].text = Some(def.clone());
                        out.push(id);
                    }
                }
            }
        }
        Ok(out)
    }

    fn eval_component(
        &mut self,
        el: &Element,
        caller_scope: &mut Scope,
        path_prefix: &str,
    ) -> Result<Vec<NodeId>, BladeError> {
        let Some(comp_tpl) = self.registry.get_component(&el.tag).cloned() else {
            return Err(BladeError::NotFound {
                name: format!("components.{}", el.tag),
                path: self
                    .registry
                    .views_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<in-memory>".into()),
            });
        };

        let mut comp_scope = Scope::new();
        // Bind attributes passed into the component
        let mut forwarded_select = None;
        let mut forwarded_focus = None;
        let mut forwarded_back = None;
        let mut extra_class: Option<String> = None;

        for attr in &el.attrs {
            match attr {
                Attr::Static { name, value } => {
                    if name == "class" {
                        extra_class = Some(value.clone());
                    } else {
                        comp_scope.set(name.clone(), Value::String(value.clone()));
                    }
                }
                Attr::Flag { name } => {
                    comp_scope.set(name.clone(), Value::Bool(true));
                }
                Attr::Dynamic { name, expr } => {
                    let v = eval_expr(expr, caller_scope);
                    comp_scope.set(name.clone(), v);
                }
                Attr::Event { name, action } => {
                    let bound = bind_action(action, caller_scope);
                    match name.as_str() {
                        "select" => forwarded_select = Some(bound),
                        "focus" => forwarded_focus = Some(bound),
                        "back" => forwarded_back = Some(bound),
                        _ => {}
                    }
                }
            }
        }

        let rendered =
            self.eval_nodes(&comp_tpl.nodes, &mut comp_scope, &el.children, path_prefix)?;

        // Forward events & extra classes onto the component's root node (Laravel Blade style!)
        if let Some(&root_id) = rendered.first()
            && let Some(node) = self.scene.nodes.get_mut(root_id)
        {
            if let Some(act) = forwarded_select {
                node.on_select = Some(act);
                node.focusable = true;
            }
            if let Some(act) = forwarded_focus {
                node.on_focus = Some(act);
                node.focusable = true;
            }
            if let Some(act) = forwarded_back {
                node.on_back = Some(act);
            }
            if let Some(cls) = extra_class {
                let extra = parse_classes(&cls);
                merge_style_overrides(&mut node.style, &extra);
            }
        }

        Ok(rendered)
    }

    fn eval_element(
        &mut self,
        el: &Element,
        scope: &mut Scope,
        slot_nodes: &[Node],
        path_prefix: &str,
    ) -> Result<NodeId, BladeError> {
        let kind = match el.tag.as_str() {
            "screen" => NodeKind::Screen,
            "swimlane" => NodeKind::Swimlane,
            "shelf" => NodeKind::Shelf,
            "rail" => NodeKind::Rail,
            "hero" => NodeKind::Hero,
            "card" | "poster-card" => NodeKind::Card,
            "button" | "nav-pill" | "rail-item" => NodeKind::Button,
            "icon" => NodeKind::Icon,
            "image" | "img" => NodeKind::Image,
            "qr-code" | "qr" => NodeKind::QrCode,
            "text" => NodeKind::Text,
            "clock" => NodeKind::Clock,
            "overlay" => NodeKind::Overlay,
            "video" | "video-surface" => NodeKind::VideoHole,
            "modal" => NodeKind::Modal,
            _ => NodeKind::Container,
        };

        let mut style = el.style.clone();
        apply_default_tag_style(kind, &el.tag, &mut style);

        // Dynamic `:accent` / `:color` attribute for vibrant cards & hero banners
        let accent_color = el
            .dynamic_attr("accent")
            .or_else(|| el.dynamic_attr("color"))
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| {
                el.static_attr("accent")
                    .or_else(|| el.static_attr("color"))
                    .map(String::from)
            })
            .and_then(|s| parse_color(&s).or_else(|| Color::from_hex(&s)));

        if let Some(acc) = accent_color
            && style.bg.is_none()
            && matches!(kind, NodeKind::Card | NodeKind::Hero)
        {
            style.bg = Some(acc);
            if style.gradient_dir == opentv_blade::GradientDir::None {
                // Rich Apple TV style dark-bottom gradient so white 10-foot typography pops
                style.gradient_dir = opentv_blade::GradientDir::ToTop;
                style.gradient_from =
                    Some(Color::rgba(acc.r * 0.24, acc.g * 0.24, acc.b * 0.28, 1.0));
                style.gradient_to =
                    Some(Color::rgba(acc.r * 0.82, acc.g * 0.82, acc.b * 0.86, 1.0));
            }
        }

        // Dynamic `:focus-bg` / `:tint` for per-item brand-tinted frosted glass pills!
        let focus_bg_attr = el
            .dynamic_attr("focus-bg")
            .or_else(|| el.dynamic_attr("tint"))
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| {
                el.static_attr("focus-bg")
                    .or_else(|| el.static_attr("tint"))
                    .map(String::from)
            })
            .and_then(|s| parse_color(&s).or_else(|| Color::from_hex(&s)));

        if let Some(fbg) = focus_bg_attr
            && matches!(kind, NodeKind::Button | NodeKind::Card)
        {
            style.focus.bg = Some(fbg);
        }

        let backdrop_path = el
            .dynamic_attr("backdrop")
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| el.static_attr("backdrop").map(String::from))
            .filter(|s| !s.is_empty());

        let icon_name = el
            .dynamic_attr("name")
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| el.static_attr("name").map(String::from))
            .filter(|s| !s.is_empty());

        let image_src = el
            .dynamic_attr("src")
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| el.static_attr("src").map(String::from))
            .filter(|s| !s.is_empty());

        let qr_value = el
            .dynamic_attr("value")
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| el.static_attr("value").map(String::from))
            .filter(|s| !s.is_empty());

        // Dynamic `:key` or `:id` for rock-solid focus stability
        let explicit_key = el
            .dynamic_attr("key")
            .or_else(|| el.dynamic_attr("id"))
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| {
                el.static_attr("key")
                    .or_else(|| el.static_attr("id"))
                    .map(String::from)
            });

        let key = explicit_key.unwrap_or_else(|| format!("{path_prefix}:{}", el.tag));

        // Special composite: `<shelf :title="...">` wraps a title label + horizontal scrollable track!
        if kind == NodeKind::Shelf {
            return self.build_shelf(el, scope, slot_nodes, path_prefix, key, style);
        }

        let id = self.make_node(key, &el.tag, kind, style);

        // Attach remote event handlers
        if let Some(act) = el.event_attr("select") {
            self.scene.nodes[id].on_select = Some(bind_action(act, scope));
            self.scene.nodes[id].focusable = true;
        }
        if let Some(act) = el.event_attr("focus") {
            self.scene.nodes[id].on_focus = Some(bind_action(act, scope));
            self.scene.nodes[id].focusable = true;
        }
        if let Some(act) = el.event_attr("back") {
            self.scene.nodes[id].on_back = Some(bind_action(act, scope));
        }

        if el.has_flag("focusable") {
            self.scene.nodes[id].focusable = true;
        }
        if el.has_flag("remember-focus") {
            self.scene.nodes[id].remember_focus = true;
            self.scene.nodes[id].focus_scope = true;
        }
        if el.has_flag("focus-trap") {
            self.scene.nodes[id].focus_trap = true;
            self.scene.nodes[id].focus_scope = true;
        }

        self.scene.nodes[id].accent_color = accent_color;
        self.scene.nodes[id].backdrop_path = backdrop_path;
        if kind == NodeKind::Screen {
            self.scene.nodes[id].backdrop_tint = focus_bg_attr.or(accent_color);
        }
        if kind == NodeKind::Icon {
            self.scene.nodes[id].icon_name = icon_name;
            return Ok(id);
        }
        if kind == NodeKind::Image {
            self.scene.nodes[id].image_src = image_src;
            return Ok(id);
        }
        if kind == NodeKind::QrCode {
            self.scene.nodes[id].qr_value = qr_value;
            return Ok(id);
        }

        // Clock updates live
        if kind == NodeKind::Clock {
            let now = chrono::Local::now().format("%H:%M").to_string();
            self.scene.nodes[id].text = Some(now);
            return Ok(id);
        }

        // Text nodes collapse inline text & interpolations cleanly into one string
        if kind == NodeKind::Text {
            let mut combined = String::new();
            for child in &el.children {
                match child {
                    Node::Text(t) => combined.push_str(t),
                    Node::Interpolation(expr) => {
                        combined.push_str(&eval_expr(expr, scope).to_display_string());
                    }
                    _ => {}
                }
            }
            if combined.is_empty()
                && let Some(v) = el.dynamic_attr("value")
            {
                combined = eval_expr(v, scope).to_display_string();
            }
            self.scene.nodes[id].text = Some(combined);
            return Ok(id);
        }

        // Hero shortcut if `:item="$focused"` is passed without manual children
        if kind == NodeKind::Hero
            && el.children.is_empty()
            && let Some(item_expr) = el.dynamic_attr("item")
        {
            let item = eval_expr(item_expr, scope);
            self.populate_default_hero(id, &item, path_prefix);
            return Ok(id);
        }

        let child_ids = self.eval_nodes(&el.children, scope, slot_nodes, path_prefix)?;
        for cid in child_ids {
            self.scene.add_child(id, cid);
        }

        Ok(id)
    }

    fn build_shelf(
        &mut self,
        el: &Element,
        scope: &mut Scope,
        slot_nodes: &[Node],
        path_prefix: &str,
        key: String,
        shelf_style: NodeStyle,
    ) -> Result<NodeId, BladeError> {
        let title = el
            .dynamic_attr("title")
            .map(|e| eval_expr(e, scope).to_display_string())
            .or_else(|| el.static_attr("title").map(String::from));

        // Outer column wrapper (title + track)
        let mut wrap_style = NodeStyle {
            direction: Some(FlexDir::Column),
            width: SizeSpec::Full,
            gap: 14.0,
            margin: shelf_style.margin,
            ..NodeStyle::default()
        };
        wrap_style.padding.left = shelf_style.padding.left;
        wrap_style.padding.right = shelf_style.padding.right;

        let wrapper_id = self.make_node(
            format!("{key}:wrap"),
            "shelf-wrap",
            NodeKind::Container,
            wrap_style,
        );

        if let Some(t) = title
            && !t.is_empty()
        {
            let ts = NodeStyle {
                font_size: 24.0,
                font_weight: opentv_blade::FontWeight::SemiBold,
                text_color: Color::from_rgb_u8(228, 228, 231),
                ..NodeStyle::default()
            };
            let title_id = self.make_node(format!("{key}:title"), "text", NodeKind::Text, ts);
            self.scene.nodes[title_id].text = Some(t);
            self.scene.add_child(wrapper_id, title_id);
        }

        // Scrollable horizontal track (the actual Shelf focus scope)
        let mut track_style = shelf_style;
        track_style.direction = Some(FlexDir::Row);
        track_style.width = SizeSpec::Full;
        track_style.padding.left = 0.0;
        track_style.padding.right = 0.0;
        track_style.margin = Default::default();
        if track_style.gap == 0.0 {
            track_style.gap = 24.0;
        }
        let track_id = self.make_node(key, "shelf", NodeKind::Shelf, track_style);
        self.scene.nodes[track_id].focus_scope = true;
        self.scene.nodes[track_id].remember_focus = true;

        let children = self.eval_nodes(&el.children, scope, slot_nodes, path_prefix)?;
        for cid in children {
            self.scene.add_child(track_id, cid);
        }
        self.scene.add_child(wrapper_id, track_id);
        Ok(wrapper_id)
    }

    fn populate_default_hero(&mut self, hero_id: NodeId, item: &Value, path_prefix: &str) {
        if let Some(accent) = item
            .get("accent")
            .as_str()
            .and_then(|s| parse_color(s).or_else(|| Color::from_hex(s)))
        {
            self.scene.nodes[hero_id].style.bg = Some(accent.with_alpha(0.35));
            self.scene.nodes[hero_id].style.gradient_dir = opentv_blade::GradientDir::ToRight;
            self.scene.nodes[hero_id].style.gradient_from = Some(Color::from_rgb_u8(14, 14, 20));
            self.scene.nodes[hero_id].style.gradient_to = Some(accent.with_alpha(0.55));
        }

        let title = item.get("title").to_display_string();
        let meta = item.get("meta").to_display_string();
        let synopsis = item.get("synopsis").to_display_string();

        if !meta.is_empty() {
            let ms = NodeStyle {
                font_size: 15.0,
                font_weight: opentv_blade::FontWeight::SemiBold,
                text_color: Color::from_rgb_u8(165, 180, 252),
                ..NodeStyle::default()
            };
            let mid = self.make_node(
                format!("{path_prefix}:hero-meta"),
                "text",
                NodeKind::Text,
                ms,
            );
            self.scene.nodes[mid].text = Some(meta);
            self.scene.add_child(hero_id, mid);
        }
        if !title.is_empty() {
            let ts = NodeStyle {
                font_size: 44.0,
                font_weight: opentv_blade::FontWeight::Bold,
                text_color: Color::WHITE,
                ..NodeStyle::default()
            };
            let tid = self.make_node(
                format!("{path_prefix}:hero-title"),
                "text",
                NodeKind::Text,
                ts,
            );
            self.scene.nodes[tid].text = Some(title);
            self.scene.add_child(hero_id, tid);
        }
        if !synopsis.is_empty() {
            let ss = NodeStyle {
                font_size: 19.0,
                text_color: Color::from_rgb_u8(212, 212, 216),
                width: SizeSpec::Px(720.0),
                ..NodeStyle::default()
            };
            let sid = self.make_node(
                format!("{path_prefix}:hero-synopsis"),
                "text",
                NodeKind::Text,
                ss,
            );
            self.scene.nodes[sid].text = Some(synopsis);
            self.scene.add_child(hero_id, sid);
        }
    }
}

fn bind_action(action: &ActionExpr, scope: &Scope) -> BoundAction {
    BoundAction {
        name: action.name.clone(),
        args: action.args.iter().map(|a| eval_expr(a, scope)).collect(),
    }
}

fn apply_default_tag_style(kind: NodeKind, tag: &str, s: &mut NodeStyle) {
    match kind {
        NodeKind::Screen => {
            if s.width == SizeSpec::Auto {
                s.width = SizeSpec::Full;
            }
            if s.height == SizeSpec::Auto {
                s.height = SizeSpec::Full;
            }
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
            if s.safe_area {
                s.padding.top = s.padding.top.max(36.0);
                s.padding.bottom = s.padding.bottom.max(36.0);
                s.padding.left = s.padding.left.max(48.0);
                s.padding.right = s.padding.right.max(48.0);
            }
        }
        NodeKind::Swimlane => {
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
            if s.width == SizeSpec::Auto {
                s.width = SizeSpec::Full;
            }
            if s.flex_grow == 0.0 {
                s.flex_grow = 1.0;
            }
        }
        NodeKind::Hero => {
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
            if s.justify_content.is_none() {
                s.justify_content = Some(Justify::End);
            }
            if s.padding.left == 0.0 {
                s.padding = opentv_blade::Edges::all(32.0);
            }
            if s.gap == 0.0 {
                s.gap = 10.0;
            }
            if s.radius == 0.0 {
                s.radius = 24.0;
            }
        }
        NodeKind::Card => {
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
            if s.justify_content.is_none() {
                s.justify_content = Some(Justify::End);
            }
            s.flex_shrink = 0.0;
            if s.focus.scale.is_none() {
                s.focus.scale = Some(1.07);
            }
            if s.focus.ring_width.is_none() {
                s.focus.ring_width = Some(3.5);
            }
            if s.focus.ring_color.is_none() {
                s.focus.ring_color = Some(Color::WHITE);
            }
        }
        NodeKind::Rail => {
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
        }
        NodeKind::Icon => {
            if s.width == SizeSpec::Auto {
                s.width = SizeSpec::Px(40.0);
            }
            if s.height == SizeSpec::Auto {
                s.height = SizeSpec::Px(40.0);
            }
            s.flex_shrink = 0.0;
        }
        NodeKind::Image => {
            if s.width == SizeSpec::Auto {
                s.width = SizeSpec::Px(280.0);
            }
            if s.height == SizeSpec::Auto {
                s.height = SizeSpec::Px(160.0);
            }
            s.flex_shrink = 0.0;
        }
        NodeKind::QrCode => {
            if s.width == SizeSpec::Auto {
                s.width = SizeSpec::Px(220.0);
            }
            if s.height == SizeSpec::Auto {
                s.height = SizeSpec::Px(220.0);
            }
            if s.radius == 0.0 {
                s.radius = 20.0;
            }
            if s.bg.is_none() {
                s.bg = Some(Color::WHITE);
            }
            s.flex_shrink = 0.0;
        }
        NodeKind::Button => {
            if s.direction.is_none() {
                s.direction = Some(FlexDir::Row);
            }
            if s.align_items.is_none() {
                s.align_items = Some(Align::Center);
            }
            if s.justify_content.is_none() && tag != "rail-item" {
                s.justify_content = Some(Justify::Center);
            }
            s.flex_shrink = 0.0;
            if s.focus.scale.is_none() {
                s.focus.scale = Some(1.06);
            }
            if s.focus.ring_width.is_none() && !s.focus.glass {
                s.focus.ring_width = Some(2.5);
            }
            if s.focus.ring_color.is_none() && !s.focus.glass {
                s.focus.ring_color = Some(Color::WHITE);
            }
        }
        NodeKind::Container => {
            if tag == "status-bar" || tag == "nav" || tag == "row" {
                if s.direction.is_none() {
                    s.direction = Some(FlexDir::Row);
                }
            } else if s.direction.is_none() {
                s.direction = Some(FlexDir::Column);
            }
        }
        _ => {}
    }
}

fn merge_style_overrides(dst: &mut NodeStyle, src: &NodeStyle) {
    if src.width != SizeSpec::Auto {
        dst.width = src.width;
    }
    if src.height != SizeSpec::Auto {
        dst.height = src.height;
    }
    if src.bg.is_some() {
        dst.bg = src.bg;
    }
    if src.radius > 0.0 {
        dst.radius = src.radius;
    }
    if src.focus.scale.is_some() {
        dst.focus.scale = src.focus.scale;
    }
    if src.focus.ring_width.is_some() {
        dst.focus.ring_width = src.focus.ring_width;
    }
    if src.focus.ring_color.is_some() {
        dst.focus.ring_color = src.focus.ring_color;
    }
    if src.focus.glow_color.is_some() {
        dst.focus.glow_color = src.focus.glow_color;
        dst.focus.glow_radius = src.focus.glow_radius;
    }
}
