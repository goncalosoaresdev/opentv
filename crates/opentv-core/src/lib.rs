pub mod channel;
pub mod config;
pub mod evaluator;
pub mod layout;
pub mod router;
pub mod scene;
pub mod spring;
pub mod store;
pub mod value;

pub use channel::{Channel, ChannelItem, ChannelRegistry, ChannelShelf};
pub use config::{CacheConfig, CompanionConfig, DisplayConfig, TvConfig};
pub use evaluator::build_scene;
pub use layout::compute_layout;
pub use router::{RouteMatch, Router};
pub use scene::{BoundAction, NodeId, NodeKind, Rect, SavedNodeMotion, Scene, SceneNode};
pub use spring::Spring;
pub use store::Store;
pub use value::{Scope, Value, eval_expr};

#[cfg(test)]
mod tests {
    use super::*;
    use opentv_blade::TemplateRegistry;

    #[test]
    fn spring_is_unconditionally_stable_at_large_dt() {
        for dt in [0.001f32, 0.016, 0.05, 0.1, 0.5] {
            let mut s = Spring::snappy(1.0);
            s.set_target(1.08);
            let steps = ((0.6 / dt.min(0.1)).ceil() as usize).max(10);
            for _ in 0..steps {
                s.step(dt);
                assert!(
                    s.value >= 0.999 && s.value <= 1.081,
                    "Spring overshot/blew up at dt={dt}: {}",
                    s.value
                );
            }
            assert!((s.value - 1.08).abs() < 0.005);
        }
    }

    #[test]
    fn router_matches_params_and_restores_focus() {
        let mut router = Router::new();
        router
            .screen("/", "screens.home")
            .screen("/movie/{id}", "screens.detail");

        router.go("/", None);
        router.go("/movie/dune-2", Some("card-dune-2".into()));

        let m = router.resolve_current().unwrap();
        assert_eq!(m.screen, "screens.detail");
        assert_eq!(m.params.get("id").map(String::as_str), Some("dune-2"));

        let restored = router.back().unwrap();
        assert_eq!(restored.as_deref(), Some("card-dune-2"));
        assert_eq!(router.resolve_current().unwrap().screen, "screens.home");
    }

    #[test]
    fn builds_and_lays_out_blade_scene() {
        let mut reg = TemplateRegistry::new();
        reg.register_source(
            "screens.home",
            r#"
            <screen class="bg-zinc-950 safe-area">
                <shelf title="Trending" class="gap-6">
                    @foreach ($movies as $m)
                        <card :key="$m.id" class="w-48 h-72 rounded-xl bg-zinc-800">
                            <text>{{ $m.title }}</text>
                        </card>
                    @endforeach
                </shelf>
            </screen>
            "#,
        )
        .unwrap();

        let mut scope = Scope::new();
        scope.set(
            "movies",
            vec![
                Value::object([
                    ("id", Value::from("m1")),
                    ("title", Value::from("Inception")),
                ]),
                Value::object([
                    ("id", Value::from("m2")),
                    ("title", Value::from("Interstellar")),
                ]),
            ],
        );

        let mut scene = build_scene(&reg, "screens.home", &scope, &Default::default()).unwrap();
        compute_layout(&mut scene, 1920.0, 1080.0);

        let m1 = scene.find_by_key("m1").expect("m1 card");
        let m2 = scene.find_by_key("m2").expect("m2 card");
        assert!(scene.nodes[m2].abs_rect.x > scene.nodes[m1].abs_rect.x);
        assert_eq!(scene.nodes[m1].abs_rect.w, 192.0);
        assert_eq!(scene.nodes[m1].abs_rect.h, 288.0);
    }
}
