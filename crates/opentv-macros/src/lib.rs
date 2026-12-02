use std::path::PathBuf;

use opentv_blade::{
    ActionExpr, Align, Attr, Color, Edges, Element, Expr, FlexDir, FocusStyle, FontWeight,
    GradientDir, Justify, Node, NodeStyle, SizeSpec, Span, TemplateRegistry, TextAlign,
};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{ItemStruct, LitStr, Token, parse_macro_input};

/// Laravel-style screen attribute:
/// ```ignore
/// #[opentv::screen("screens.home")]
/// pub struct HomeScreen;
/// ```
#[proc_macro_attribute]
pub fn screen(attr: TokenStream, item: TokenStream) -> TokenStream {
    let view_name = parse_macro_input!(attr as LitStr);
    let input = parse_macro_input!(item as ItemStruct);
    let ident = &input.ident;

    quote! {
        #input

        impl #ident {
            pub const VIEW_NAME: &'static str = #view_name;
        }
    }
    .into()
}

/// Laravel-style channel attribute:
/// ```ignore
/// #[opentv::channel("jellyfin")]
/// pub struct JellyfinChannel;
/// ```
#[proc_macro_attribute]
pub fn channel(attr: TokenStream, item: TokenStream) -> TokenStream {
    let channel_id = parse_macro_input!(attr as LitStr);
    let input = parse_macro_input!(item as ItemStruct);
    let ident = &input.ident;

    quote! {
        #input

        impl #ident {
            pub const CHANNEL_ID: &'static str = #channel_id;
        }
    }
    .into()
}

/// Validates EVERY `.blade.tv` file in a directory at compile time and embeds them
/// into the binary as `&[(&'static str, &'static str)]` for zero-file single-binary OS builds!
#[proc_macro]
pub fn include_blade_views(input: TokenStream) -> TokenStream {
    let dir_lit = parse_macro_input!(input as LitStr);
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let root = PathBuf::from(manifest_dir).join(dir_lit.value());

    let mut entries: Vec<(String, String)> = Vec::new();
    if let Err(err) = collect_and_validate(&root, &root, &mut entries) {
        let msg = err.to_string();
        return quote! { compile_error!(#msg) }.into();
    }

    let pairs = entries.iter().map(|(k, v)| quote! { (#k, #v) });
    quote! {
        &[#(#pairs),*]
    }
    .into()
}

struct CompileScreenInput {
    views_dir: LitStr,
    screen_name: LitStr,
}

impl Parse for CompileScreenInput {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let views_dir: LitStr = input.parse()?;
        let _comma: Token![,] = input.parse()?;
        let screen_name: LitStr = input.parse()?;
        Ok(Self {
            views_dir,
            screen_name,
        })
    }
}

/// True AOT Blade-to-Rust compiler!
///
/// Parses `.blade.tv` templates, resolves `@extends`/`@section`/`@yield`, and compiles EVERY
/// utility `class="..."` string into static Rust `NodeStyle` structs AT COMPILE TIME.
/// Zero runtime lexer, zero runtime parser, zero runtime CSS/class parsing on the TV stick!
#[proc_macro]
pub fn compile_blade_screen(input: TokenStream) -> TokenStream {
    let args = parse_macro_input!(input as CompileScreenInput);
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let root = PathBuf::from(manifest_dir).join(args.views_dir.value());
    let screen_name = args.screen_name.value();

    let reg = match TemplateRegistry::from_dir(&root) {
        Ok(r) => r,
        Err(err) => {
            let msg = err.to_string();
            return quote! { compile_error!(#msg) }.into();
        }
    };

    let nodes = match reg.resolve(&screen_name) {
        Ok(n) => n,
        Err(err) => {
            let msg = err.to_string();
            return quote! { compile_error!(#msg) }.into();
        }
    };

    let node_tokens: Vec<TokenStream2> = nodes.iter().map(emit_node).collect();
    quote! {
        vec![#(#node_tokens),*]
    }
    .into()
}

fn emit_span(s: Span) -> TokenStream2 {
    let line = s.line;
    let col = s.col;
    quote! { ::opentv_blade::Span { line: #line, col: #col } }
}

fn emit_color(c: Color) -> TokenStream2 {
    let (r, g, b, a) = (c.r, c.g, c.b, c.a);
    quote! { ::opentv_blade::Color::rgba(#r, #g, #b, #a) }
}

fn emit_opt_color(c: Option<Color>) -> TokenStream2 {
    match c {
        Some(col) => {
            let t = emit_color(col);
            quote! { ::core::option::Option::Some(#t) }
        }
        None => quote! { ::core::option::Option::None },
    }
}

fn emit_opt_f32(v: Option<f32>) -> TokenStream2 {
    match v {
        Some(x) => quote! { ::core::option::Option::Some(#x) },
        None => quote! { ::core::option::Option::None },
    }
}

fn emit_size(s: SizeSpec) -> TokenStream2 {
    match s {
        SizeSpec::Auto => quote! { ::opentv_blade::SizeSpec::Auto },
        SizeSpec::Px(px) => quote! { ::opentv_blade::SizeSpec::Px(#px) },
        SizeSpec::Full => quote! { ::opentv_blade::SizeSpec::Full },
    }
}

fn emit_edges(e: Edges) -> TokenStream2 {
    let (t, r, b, l) = (e.top, e.right, e.bottom, e.left);
    quote! { ::opentv_blade::Edges { top: #t, right: #r, bottom: #b, left: #l } }
}

fn emit_opt_align(a: Option<Align>) -> TokenStream2 {
    match a {
        None => quote! { ::core::option::Option::None },
        Some(Align::Start) => quote! { ::core::option::Option::Some(::opentv_blade::Align::Start) },
        Some(Align::Center) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Align::Center) }
        }
        Some(Align::End) => quote! { ::core::option::Option::Some(::opentv_blade::Align::End) },
        Some(Align::Stretch) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Align::Stretch) }
        }
    }
}

fn emit_opt_dir(d: Option<FlexDir>) -> TokenStream2 {
    match d {
        None => quote! { ::core::option::Option::None },
        Some(FlexDir::Row) => quote! { ::core::option::Option::Some(::opentv_blade::FlexDir::Row) },
        Some(FlexDir::Column) => {
            quote! { ::core::option::Option::Some(::opentv_blade::FlexDir::Column) }
        }
    }
}

fn emit_opt_justify(j: Option<Justify>) -> TokenStream2 {
    match j {
        None => quote! { ::core::option::Option::None },
        Some(Justify::Start) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Justify::Start) }
        }
        Some(Justify::Center) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Justify::Center) }
        }
        Some(Justify::End) => quote! { ::core::option::Option::Some(::opentv_blade::Justify::End) },
        Some(Justify::SpaceBetween) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Justify::SpaceBetween) }
        }
        Some(Justify::SpaceAround) => {
            quote! { ::core::option::Option::Some(::opentv_blade::Justify::SpaceAround) }
        }
    }
}

fn emit_grad(g: GradientDir) -> TokenStream2 {
    match g {
        GradientDir::None => quote! { ::opentv_blade::GradientDir::None },
        GradientDir::ToTop => quote! { ::opentv_blade::GradientDir::ToTop },
        GradientDir::ToBottom => quote! { ::opentv_blade::GradientDir::ToBottom },
        GradientDir::ToRight => quote! { ::opentv_blade::GradientDir::ToRight },
        GradientDir::ToLeft => quote! { ::opentv_blade::GradientDir::ToLeft },
    }
}

fn emit_weight(w: FontWeight) -> TokenStream2 {
    match w {
        FontWeight::Normal => quote! { ::opentv_blade::FontWeight::Normal },
        FontWeight::Medium => quote! { ::opentv_blade::FontWeight::Medium },
        FontWeight::SemiBold => quote! { ::opentv_blade::FontWeight::SemiBold },
        FontWeight::Bold => quote! { ::opentv_blade::FontWeight::Bold },
    }
}

fn emit_text_align(a: TextAlign) -> TokenStream2 {
    match a {
        TextAlign::Left => quote! { ::opentv_blade::TextAlign::Left },
        TextAlign::Center => quote! { ::opentv_blade::TextAlign::Center },
        TextAlign::Right => quote! { ::opentv_blade::TextAlign::Right },
    }
}

fn emit_focus_style(f: &FocusStyle) -> TokenStream2 {
    let scale = emit_opt_f32(f.scale);
    let bg = emit_opt_color(f.bg);
    let text_color = emit_opt_color(f.text_color);
    let ring_width = emit_opt_f32(f.ring_width);
    let ring_color = emit_opt_color(f.ring_color);
    let glow_color = emit_opt_color(f.glow_color);
    let glow_radius = emit_opt_f32(f.glow_radius);
    let glass = f.glass;
    quote! {
        ::opentv_blade::FocusStyle {
            scale: #scale,
            bg: #bg,
            text_color: #text_color,
            ring_width: #ring_width,
            ring_color: #ring_color,
            glow_color: #glow_color,
            glow_radius: #glow_radius,
            glass: #glass,
        }
    }
}

fn emit_style(s: &NodeStyle) -> TokenStream2 {
    let width = emit_size(s.width);
    let height = emit_size(s.height);
    let flex_grow = s.flex_grow;
    let flex_shrink = s.flex_shrink;
    let direction = emit_opt_dir(s.direction);
    let align_items = emit_opt_align(s.align_items);
    let align_self = emit_opt_align(s.align_self);
    let justify_content = emit_opt_justify(s.justify_content);
    let padding = emit_edges(s.padding);
    let margin = emit_edges(s.margin);
    let gap = s.gap;
    let bg = emit_opt_color(s.bg);
    let gradient_dir = emit_grad(s.gradient_dir);
    let gradient_from = emit_opt_color(s.gradient_from);
    let gradient_to = emit_opt_color(s.gradient_to);
    let radius = s.radius;
    let ring_width = s.ring_width;
    let ring_color = emit_color(s.ring_color);
    let glow_color = emit_color(s.glow_color);
    let glow_radius = s.glow_radius;
    let glass = s.glass;
    let text_color = emit_color(s.text_color);
    let text_align = emit_text_align(s.text_align);
    let font_size = s.font_size;
    let font_weight = emit_weight(s.font_weight);
    let opacity = s.opacity;
    let truncate = s.truncate;
    let safe_area = s.safe_area;
    let video_hole = s.video_hole;
    let transition_spring = s.transition_spring;
    let focus = emit_focus_style(&s.focus);

    quote! {
        ::opentv_blade::NodeStyle {
            width: #width,
            height: #height,
            flex_grow: #flex_grow,
            flex_shrink: #flex_shrink,
            direction: #direction,
            align_items: #align_items,
            align_self: #align_self,
            justify_content: #justify_content,
            padding: #padding,
            margin: #margin,
            gap: #gap,
            bg: #bg,
            gradient_dir: #gradient_dir,
            gradient_from: #gradient_from,
            gradient_to: #gradient_to,
            radius: #radius,
            ring_width: #ring_width,
            ring_color: #ring_color,
            glow_color: #glow_color,
            glow_radius: #glow_radius,
            glass: #glass,
            text_color: #text_color,
            text_align: #text_align,
            font_size: #font_size,
            font_weight: #font_weight,
            opacity: #opacity,
            truncate: #truncate,
            safe_area: #safe_area,
            video_hole: #video_hole,
            transition_spring: #transition_spring,
            focus: #focus,
        }
    }
}

fn emit_expr(e: &Expr) -> TokenStream2 {
    match e {
        Expr::Var(v) => quote! { ::opentv_blade::Expr::Var(#v.to_string()) },
        Expr::Field(obj, f) => {
            let o = emit_expr(obj);
            quote! { ::opentv_blade::Expr::Field(::std::boxed::Box::new(#o), #f.to_string()) }
        }
        Expr::StringLit(s) => quote! { ::opentv_blade::Expr::StringLit(#s.to_string()) },
        Expr::NumberLit(n) => quote! { ::opentv_blade::Expr::NumberLit(#n) },
        Expr::BoolLit(b) => quote! { ::opentv_blade::Expr::BoolLit(#b) },
        Expr::Null => quote! { ::opentv_blade::Expr::Null },
        Expr::Not(inner) => {
            let i = emit_expr(inner);
            quote! { ::opentv_blade::Expr::Not(::std::boxed::Box::new(#i)) }
        }
        Expr::Concat(a, b) => {
            let ea = emit_expr(a);
            let eb = emit_expr(b);
            quote! { ::opentv_blade::Expr::Concat(::std::boxed::Box::new(#ea), ::std::boxed::Box::new(#eb)) }
        }
        Expr::Eq(a, b) => {
            let ea = emit_expr(a);
            let eb = emit_expr(b);
            quote! { ::opentv_blade::Expr::Eq(::std::boxed::Box::new(#ea), ::std::boxed::Box::new(#eb)) }
        }
        Expr::Neq(a, b) => {
            let ea = emit_expr(a);
            let eb = emit_expr(b);
            quote! { ::opentv_blade::Expr::Neq(::std::boxed::Box::new(#ea), ::std::boxed::Box::new(#eb)) }
        }
        Expr::Call { name, args } => {
            let ea: Vec<TokenStream2> = args.iter().map(emit_expr).collect();
            quote! { ::opentv_blade::Expr::Call { name: #name.to_string(), args: vec![#(#ea),*] } }
        }
    }
}

fn emit_action(a: &ActionExpr) -> TokenStream2 {
    let name = &a.name;
    let args: Vec<TokenStream2> = a.args.iter().map(emit_expr).collect();
    quote! { ::opentv_blade::ActionExpr { name: #name.to_string(), args: vec![#(#args),*] } }
}

fn emit_attr(a: &Attr) -> TokenStream2 {
    match a {
        Attr::Static { name, value } => {
            quote! { ::opentv_blade::Attr::Static { name: #name.to_string(), value: #value.to_string() } }
        }
        Attr::Flag { name } => quote! { ::opentv_blade::Attr::Flag { name: #name.to_string() } },
        Attr::Dynamic { name, expr } => {
            let ex = emit_expr(expr);
            quote! { ::opentv_blade::Attr::Dynamic { name: #name.to_string(), expr: #ex } }
        }
        Attr::Event { name, action } => {
            let act = emit_action(action);
            quote! { ::opentv_blade::Attr::Event { name: #name.to_string(), action: #act } }
        }
    }
}

fn emit_element(el: &Element) -> TokenStream2 {
    let tag = &el.tag;
    let is_component = el.is_component;
    let attrs: Vec<TokenStream2> = el.attrs.iter().map(emit_attr).collect();
    let style = emit_style(&el.style);
    let children: Vec<TokenStream2> = el.children.iter().map(emit_node).collect();
    let span = emit_span(el.span);
    quote! {
        ::opentv_blade::Element {
            tag: #tag.to_string(),
            is_component: #is_component,
            attrs: vec![#(#attrs),*],
            style: #style,
            children: vec![#(#children),*],
            span: #span,
        }
    }
}

fn emit_opt_string(s: &Option<String>) -> TokenStream2 {
    match s {
        Some(v) => quote! { ::core::option::Option::Some(#v.to_string()) },
        None => quote! { ::core::option::Option::None },
    }
}

fn emit_node(node: &Node) -> TokenStream2 {
    match node {
        Node::Element(el) => {
            let e = emit_element(el);
            quote! { ::opentv_blade::Node::Element(#e) }
        }
        Node::Text(t) => quote! { ::opentv_blade::Node::Text(#t.to_string()) },
        Node::Interpolation(e) => {
            let ex = emit_expr(e);
            quote! { ::opentv_blade::Node::Interpolation(#ex) }
        }
        Node::If {
            branches,
            else_branch,
            span,
        } => {
            let br: Vec<TokenStream2> = branches
                .iter()
                .map(|(c, b)| {
                    let ec = emit_expr(c);
                    let eb: Vec<TokenStream2> = b.iter().map(emit_node).collect();
                    quote! { (#ec, vec![#(#eb),*]) }
                })
                .collect();
            let eb: Vec<TokenStream2> = else_branch.iter().map(emit_node).collect();
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::If {
                    branches: vec![#(#br),*],
                    else_branch: vec![#(#eb),*],
                    span: #sp,
                }
            }
        }
        Node::ForEach {
            collection,
            item_var,
            index_var,
            body,
            span,
        } => {
            let col = emit_expr(collection);
            let idx = emit_opt_string(index_var);
            let bd: Vec<TokenStream2> = body.iter().map(emit_node).collect();
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::ForEach {
                    collection: #col,
                    item_var: #item_var.to_string(),
                    index_var: #idx,
                    body: vec![#(#bd),*],
                    span: #sp,
                }
            }
        }
        Node::ForElse {
            collection,
            item_var,
            index_var,
            body,
            empty,
            span,
        } => {
            let col = emit_expr(collection);
            let idx = emit_opt_string(index_var);
            let bd: Vec<TokenStream2> = body.iter().map(emit_node).collect();
            let em: Vec<TokenStream2> = empty.iter().map(emit_node).collect();
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::ForElse {
                    collection: #col,
                    item_var: #item_var.to_string(),
                    index_var: #idx,
                    body: vec![#(#bd),*],
                    empty: vec![#(#em),*],
                    span: #sp,
                }
            }
        }
        Node::Section { name, body, span } => {
            let bd: Vec<TokenStream2> = body.iter().map(emit_node).collect();
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::Section {
                    name: #name.to_string(),
                    body: vec![#(#bd),*],
                    span: #sp,
                }
            }
        }
        Node::Yield {
            name,
            default,
            span,
        } => {
            let def = emit_opt_string(default);
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::Yield {
                    name: #name.to_string(),
                    default: #def,
                    span: #sp,
                }
            }
        }
        Node::Slot { name, span } => {
            let nm = emit_opt_string(name);
            let sp = emit_span(*span);
            quote! {
                ::opentv_blade::Node::Slot {
                    name: #nm,
                    span: #sp,
                }
            }
        }
    }
}

fn collect_and_validate(
    root: &PathBuf,
    dir: &PathBuf,
    out: &mut Vec<(String, String)>,
) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!("Views directory not found: {}", dir.display()));
    }
    let read_dir = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            collect_and_validate(root, &path, out)?;
        } else if let Some(fname) = path.file_name().and_then(|s| s.to_str())
            && fname.ends_with(".blade.tv")
        {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel_str = rel.to_string_lossy();
            let key = rel_str
                .strip_suffix(".blade.tv")
                .unwrap_or(&rel_str)
                .replace(['/', '\\'], ".");
            let source =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            opentv_blade::parse_template(&key, &source).map_err(|e| e.to_string())?;
            out.push((key, source));
        }
    }
    Ok(())
}
