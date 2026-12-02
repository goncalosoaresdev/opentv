pub mod ast;
pub mod bundle;
pub mod error;
pub mod lexer;
pub mod parser;
pub mod registry;
pub mod style;

pub use ast::{ActionExpr, Attr, Element, Expr, Node, Template};
pub use bundle::{AndroidBladeBundle, BundleUtility, compile_android_bundle};
pub use error::{BladeError, Result, Span};
pub use parser::{parse_expr, parse_template};
pub use registry::TemplateRegistry;
pub use style::{
    Align, Color, Edges, FlexDir, FocusStyle, FontWeight, GradientDir, Justify, NodeStyle,
    SizeSpec, TextAlign, parse_classes, parse_color,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blade_layout_and_sections() {
        let mut reg = TemplateRegistry::new();
        reg.register_source(
            "layouts.tv",
            r#"
            <screen class="bg-zinc-950 safe-area">
                <main class="flex-1">
                    @yield('content')
                </main>
            </screen>
            "#,
        )
        .unwrap();

        reg.register_source(
            "screens.home",
            r#"
            {{-- Main Home Screen --}}
            @extends('layouts.tv')

            @section('content')
                <swimlane remember-focus class="gap-8">
                    @forelse ($shelves as $shelf)
                        <shelf :title="$shelf.title" prefetch="5">
                            @foreach ($shelf.items as $item)
                                <x-poster-card
                                    :item="$item"
                                    @select="go('/movie/' . $item.id)"
                                />
                            @endforeach
                        </shelf>
                    @empty
                        <text class="text-xl text-zinc-400">Empty</text>
                    @endforelse
                </swimlane>
            @endsection
            "#,
        )
        .unwrap();

        let resolved = reg.resolve("screens.home").unwrap();
        assert_eq!(resolved.len(), 1);
        match &resolved[0] {
            Node::Element(el) => {
                assert_eq!(el.tag, "screen");
                assert!(el.style.safe_area);
                assert_eq!(el.children.len(), 1);
            }
            other => panic!("Expected root <screen>, got {other:?}"),
        }
    }

    #[test]
    fn compiles_tv_utility_classes() {
        let style = parse_classes(
            "w-48 h-72 rounded-xl bg-zinc-900 focus:scale-108 focus:ring-4 focus:ring-white focus:glow-white/30 transition-spring",
        );
        assert_eq!(style.width, SizeSpec::Px(192.0));
        assert_eq!(style.height, SizeSpec::Px(288.0));
        assert_eq!(style.radius, 16.0);
        assert_eq!(style.focus.scale, Some(1.08));
        assert_eq!(style.focus.ring_width, Some(4.0));
        assert_eq!(style.focus.ring_color, Some(Color::WHITE));
        assert!(style.focus.glow_color.is_some());
        assert!(style.transition_spring);
    }

    #[test]
    fn parses_blade_expressions() {
        let expr = parse_expr("test", Span::default(), "go('/movie/' . $item.id)").unwrap();
        match expr {
            Expr::Call { name, args } => {
                assert_eq!(name, "go");
                assert_eq!(args.len(), 1);
            }
            other => panic!("Expected call, got {other:?}"),
        }
    }
}
