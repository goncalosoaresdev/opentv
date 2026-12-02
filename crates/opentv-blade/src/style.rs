/// Linear RGBA color in 0.0..=1.0 range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);
    pub const WHITE: Self = Self::rgba(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::rgba(0.0, 0.0, 0.0, 1.0);

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_rgb_u8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let h = hex.strip_prefix('#').unwrap_or(hex);
        match h.len() {
            6 => {
                let r = u8::from_str_radix(&h[0..2], 16).ok()?;
                let g = u8::from_str_radix(&h[2..4], 16).ok()?;
                let b = u8::from_str_radix(&h[4..6], 16).ok()?;
                Some(Self::from_rgb_u8(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&h[0..2], 16).ok()?;
                let g = u8::from_str_radix(&h[2..4], 16).ok()?;
                let b = u8::from_str_radix(&h[4..6], 16).ok()?;
                let a = u8::from_str_radix(&h[6..8], 16).ok()?;
                Some(Self::from_rgb_u8(r, g, b).with_alpha(a as f32 / 255.0))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SizeSpec {
    Auto,
    Px(f32),
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDir {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientDir {
    None,
    ToTop,
    ToBottom,
    ToRight,
    ToLeft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontWeight {
    Normal,
    Medium,
    SemiBold,
    Bold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for Edges {
    fn default() -> Self {
        Self {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }
    }
}

impl Edges {
    pub fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FocusStyle {
    pub scale: Option<f32>,
    pub bg: Option<Color>,
    pub text_color: Option<Color>,
    pub ring_width: Option<f32>,
    pub ring_color: Option<Color>,
    pub glow_color: Option<Color>,
    pub glow_radius: Option<f32>,
    pub glass: bool,
}

/// Compile-time parsed style for a Blade TV element.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeStyle {
    pub width: SizeSpec,
    pub height: SizeSpec,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub direction: Option<FlexDir>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub justify_content: Option<Justify>,
    pub padding: Edges,
    pub margin: Edges,
    pub gap: f32,
    pub bg: Option<Color>,
    pub gradient_dir: GradientDir,
    pub gradient_from: Option<Color>,
    pub gradient_to: Option<Color>,
    pub radius: f32,
    pub ring_width: f32,
    pub ring_color: Color,
    pub glow_color: Color,
    pub glow_radius: f32,
    pub glass: bool,
    pub text_color: Color,
    pub text_align: TextAlign,
    pub font_size: f32,
    pub font_weight: FontWeight,
    pub opacity: f32,
    pub truncate: bool,
    pub safe_area: bool,
    pub video_hole: bool,
    pub transition_spring: bool,
    pub focus: FocusStyle,
}

impl Default for NodeStyle {
    fn default() -> Self {
        Self {
            width: SizeSpec::Auto,
            height: SizeSpec::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            direction: None,
            align_items: None,
            align_self: None,
            justify_content: None,
            padding: Edges::default(),
            margin: Edges::default(),
            gap: 0.0,
            bg: None,
            gradient_dir: GradientDir::None,
            gradient_from: None,
            gradient_to: None,
            radius: 0.0,
            ring_width: 0.0,
            ring_color: Color::TRANSPARENT,
            glow_color: Color::TRANSPARENT,
            glow_radius: 0.0,
            glass: false,
            text_color: Color::WHITE,
            text_align: TextAlign::Left,
            font_size: 20.0,
            font_weight: FontWeight::Normal,
            opacity: 1.0,
            truncate: false,
            safe_area: false,
            video_hole: false,
            transition_spring: false,
            focus: FocusStyle::default(),
        }
    }
}

/// Compile Tailwind-like TV utility classes into a flat `NodeStyle`.
pub fn parse_classes(class_str: &str) -> NodeStyle {
    let mut style = NodeStyle::default();
    for raw in class_str.split_whitespace() {
        if let Some(tok) = raw.strip_prefix("focus:") {
            apply_focus_token(&mut style.focus, tok);
        } else {
            apply_base_token(&mut style, raw);
        }
    }
    style
}

fn apply_focus_token(f: &mut FocusStyle, tok: &str) {
    if tok == "glass" {
        f.glass = true;
    } else if let Some(s) = tok.strip_prefix("scale-") {
        if let Ok(v) = s.parse::<f32>() {
            f.scale = Some(v / 100.0);
        }
    } else if let Some(c) = tok.strip_prefix("bg-") {
        if let Some(col) = parse_color(c) {
            f.bg = Some(col);
        }
    } else if let Some(c) = tok.strip_prefix("text-") {
        if let Some(col) = parse_color(c) {
            f.text_color = Some(col);
        }
    } else if let Some(r) = tok.strip_prefix("ring-") {
        if let Ok(w) = r.parse::<f32>() {
            f.ring_width = Some(w);
        } else if let Some(col) = parse_color(r) {
            f.ring_color = Some(col);
        }
    } else if let Some(g) = tok.strip_prefix("glow-") {
        if let Ok(rad) = g.parse::<f32>() {
            f.glow_radius = Some(rad);
        } else if let Some(col) = parse_color(g) {
            f.glow_color = Some(col);
            if f.glow_radius.is_none() {
                f.glow_radius = Some(26.0);
            }
        }
    }
}

fn apply_base_token(s: &mut NodeStyle, tok: &str) {
    match tok {
        "flex" => {}
        "flex-row" => s.direction = Some(FlexDir::Row),
        "flex-col" => s.direction = Some(FlexDir::Column),
        "flex-1" => {
            s.flex_grow = 1.0;
            s.flex_shrink = 1.0;
        }
        "shrink-0" => s.flex_shrink = 0.0,
        "items-start" => s.align_items = Some(Align::Start),
        "items-center" => s.align_items = Some(Align::Center),
        "items-end" => s.align_items = Some(Align::End),
        "items-stretch" => s.align_items = Some(Align::Stretch),
        "self-start" => s.align_self = Some(Align::Start),
        "self-center" => s.align_self = Some(Align::Center),
        "self-end" => s.align_self = Some(Align::End),
        "self-stretch" => s.align_self = Some(Align::Stretch),
        "glass" => s.glass = true,
        "justify-start" => s.justify_content = Some(Justify::Start),
        "justify-center" => s.justify_content = Some(Justify::Center),
        "justify-end" => s.justify_content = Some(Justify::End),
        "justify-between" => s.justify_content = Some(Justify::SpaceBetween),
        "justify-around" => s.justify_content = Some(Justify::SpaceAround),
        "w-full" => s.width = SizeSpec::Full,
        "h-full" => s.height = SizeSpec::Full,
        "w-auto" => s.width = SizeSpec::Auto,
        "h-auto" => s.height = SizeSpec::Auto,
        "bg-gradient-to-t" => s.gradient_dir = GradientDir::ToTop,
        "bg-gradient-to-b" => s.gradient_dir = GradientDir::ToBottom,
        "bg-gradient-to-r" => s.gradient_dir = GradientDir::ToRight,
        "bg-gradient-to-l" => s.gradient_dir = GradientDir::ToLeft,
        "rounded-none" => s.radius = 0.0,
        "rounded-sm" => s.radius = 4.0,
        "rounded" | "rounded-md" => s.radius = 8.0,
        "rounded-lg" => s.radius = 12.0,
        "rounded-xl" => s.radius = 16.0,
        "rounded-2xl" => s.radius = 24.0,
        "rounded-3xl" => s.radius = 32.0,
        "rounded-full" => s.radius = 999.0,
        "font-normal" => s.font_weight = FontWeight::Normal,
        "font-medium" => s.font_weight = FontWeight::Medium,
        "font-semibold" => s.font_weight = FontWeight::SemiBold,
        "font-bold" => s.font_weight = FontWeight::Bold,
        "text-left" => s.text_align = TextAlign::Left,
        "text-center" => s.text_align = TextAlign::Center,
        "text-right" => s.text_align = TextAlign::Right,
        "text-xs" => s.font_size = 13.0,
        "text-sm" => s.font_size = 15.0,
        "text-base" => s.font_size = 18.0,
        "text-lg" => s.font_size = 21.0,
        "text-xl" => s.font_size = 25.0,
        "text-2xl" => s.font_size = 30.0,
        "text-3xl" => s.font_size = 38.0,
        "text-4xl" => s.font_size = 48.0,
        "text-5xl" => s.font_size = 58.0,
        "text-6xl" => s.font_size = 72.0,
        "truncate" | "whitespace-nowrap" => s.truncate = true,
        "safe-area" => s.safe_area = true,
        "video-hole" => s.video_hole = true,
        "transition-spring" => s.transition_spring = true,
        _ => {
            if let Some(v) = tok.strip_prefix("w-") {
                if let Some(px) = parse_spacing(v) {
                    s.width = SizeSpec::Px(px);
                }
            } else if let Some(v) = tok.strip_prefix("h-") {
                if let Some(px) = parse_spacing(v) {
                    s.height = SizeSpec::Px(px);
                }
            } else if let Some(v) = tok.strip_prefix("gap-") {
                if let Some(px) = parse_spacing(v) {
                    s.gap = px;
                }
            } else if let Some(v) = tok.strip_prefix("p-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding = Edges::all(px);
                }
            } else if let Some(v) = tok.strip_prefix("px-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.left = px;
                    s.padding.right = px;
                }
            } else if let Some(v) = tok.strip_prefix("py-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.top = px;
                    s.padding.bottom = px;
                }
            } else if let Some(v) = tok.strip_prefix("pt-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.top = px;
                }
            } else if let Some(v) = tok.strip_prefix("pb-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.bottom = px;
                }
            } else if let Some(v) = tok.strip_prefix("pl-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.left = px;
                }
            } else if let Some(v) = tok.strip_prefix("pr-") {
                if let Some(px) = parse_spacing(v) {
                    s.padding.right = px;
                }
            } else if let Some(v) = tok.strip_prefix("m-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin = Edges::all(px);
                }
            } else if let Some(v) = tok.strip_prefix("mx-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.left = px;
                    s.margin.right = px;
                }
            } else if let Some(v) = tok.strip_prefix("my-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.top = px;
                    s.margin.bottom = px;
                }
            } else if let Some(v) = tok.strip_prefix("mt-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.top = px;
                }
            } else if let Some(v) = tok.strip_prefix("mb-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.bottom = px;
                }
            } else if let Some(v) = tok.strip_prefix("ml-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.left = px;
                }
            } else if let Some(v) = tok.strip_prefix("mr-") {
                if let Some(px) = parse_spacing(v) {
                    s.margin.right = px;
                }
            } else if let Some(c) = tok.strip_prefix("bg-") {
                if let Some(col) = parse_color(c) {
                    s.bg = Some(col);
                }
            } else if let Some(c) = tok.strip_prefix("from-") {
                if let Some(col) = parse_color(c) {
                    s.gradient_from = Some(col);
                }
            } else if let Some(c) = tok.strip_prefix("to-") {
                if let Some(col) = parse_color(c) {
                    s.gradient_to = Some(col);
                }
            } else if let Some(c) = tok.strip_prefix("text-") {
                if let Some(col) = parse_color(c) {
                    s.text_color = col;
                }
            } else if let Some(r) = tok.strip_prefix("ring-") {
                if let Ok(w) = r.parse::<f32>() {
                    s.ring_width = w;
                } else if let Some(col) = parse_color(r) {
                    s.ring_color = col;
                }
            } else if let Some(g) = tok.strip_prefix("glow-") {
                if let Ok(rad) = g.parse::<f32>() {
                    s.glow_radius = rad;
                } else if let Some(col) = parse_color(g) {
                    s.glow_color = col;
                    if s.glow_radius == 0.0 {
                        s.glow_radius = 20.0;
                    }
                }
            } else if let Some(o) = tok.strip_prefix("opacity-")
                && let Ok(v) = o.parse::<f32>()
            {
                s.opacity = (v / 100.0).clamp(0.0, 1.0);
            }
        }
    }
}

fn parse_spacing(v: &str) -> Option<f32> {
    if let Some(inner) = v.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let trimmed = inner.strip_suffix("px").unwrap_or(inner);
        return trimmed.parse::<f32>().ok();
    }
    v.parse::<f32>().ok().map(|n| n * 4.0)
}

pub fn parse_color(spec: &str) -> Option<Color> {
    let (base, alpha) = match spec.split_once('/') {
        Some((b, a)) => {
            let alpha_val = a.parse::<f32>().ok()? / 100.0;
            (b, Some(alpha_val))
        }
        None => (spec, None),
    };

    let color = if let Some(hex) = base.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Color::from_hex(hex)?
    } else {
        named_color(base)?
    };

    Some(match alpha {
        Some(a) => color.with_alpha(a),
        None => color,
    })
}

fn named_color(name: &str) -> Option<Color> {
    let rgb = match name {
        "transparent" => return Some(Color::TRANSPARENT),
        "white" => (255, 255, 255),
        "black" => (0, 0, 0),
        // Zinc (signature dark TV OS palette)
        "zinc-950" => (9, 9, 11),
        "zinc-900" => (24, 24, 27),
        "zinc-800" => (39, 39, 42),
        "zinc-700" => (63, 63, 70),
        "zinc-600" => (82, 82, 91),
        "zinc-500" => (113, 113, 122),
        "zinc-400" => (161, 161, 170),
        "zinc-300" => (212, 212, 216),
        "zinc-200" => (228, 228, 231),
        "zinc-100" => (244, 244, 245),
        // Slate
        "slate-950" => (2, 6, 23),
        "slate-900" => (15, 23, 42),
        "slate-800" => (30, 41, 59),
        "slate-700" => (51, 65, 85),
        "slate-400" => (148, 163, 184),
        "slate-200" => (226, 232, 240),
        // Accents
        "indigo-950" => (30, 27, 75),
        "indigo-900" => (49, 46, 129),
        "indigo-600" => (79, 70, 229),
        "indigo-500" => (99, 102, 241),
        "indigo-400" => (129, 140, 248),
        "violet-900" => (76, 29, 149),
        "violet-600" => (124, 58, 237),
        "violet-500" => (139, 92, 246),
        "violet-400" => (167, 139, 250),
        "purple-900" => (88, 28, 135),
        "purple-600" => (147, 51, 234),
        "purple-500" => (168, 85, 247),
        "blue-900" => (30, 58, 138),
        "blue-600" => (37, 99, 235),
        "blue-500" => (59, 130, 246),
        "blue-400" => (96, 165, 250),
        "sky-500" => (14, 165, 233),
        "sky-400" => (56, 189, 248),
        "cyan-600" => (8, 145, 178),
        "cyan-500" => (6, 182, 212),
        "cyan-400" => (34, 211, 238),
        "teal-600" => (13, 148, 136),
        "teal-500" => (20, 184, 166),
        "emerald-900" => (6, 78, 59),
        "emerald-600" => (5, 150, 105),
        "emerald-500" => (16, 185, 129),
        "emerald-400" => (52, 211, 153),
        "amber-600" => (217, 119, 6),
        "amber-500" => (245, 158, 11),
        "amber-400" => (251, 191, 36),
        "orange-600" => (234, 88, 12),
        "orange-500" => (249, 115, 22),
        "rose-900" => (136, 19, 55),
        "rose-600" => (225, 29, 72),
        "rose-500" => (244, 63, 94),
        "rose-400" => (251, 113, 133),
        "red-950" => (69, 10, 10),
        "red-900" => (127, 29, 29),
        "red-800" => (153, 27, 27),
        "red-700" => (185, 28, 28),
        "red-600" => (220, 38, 38),
        "red-500" => (239, 68, 68),
        "blue-950" => (23, 37, 84),
        "sky-900" => (12, 74, 110),
        "violet-950" => (46, 16, 101),
        "purple-950" => (59, 7, 100),
        "emerald-950" => (2, 44, 34),
        "amber-900" => (120, 53, 15),
        "pink-600" => (219, 39, 119),
        "pink-500" => (236, 72, 153),
        _ => return None,
    };
    Some(Color::from_rgb_u8(rgb.0, rgb.1, rgb.2))
}
