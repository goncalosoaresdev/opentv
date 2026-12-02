use std::path::PathBuf;

use opentv::prelude::*;

#[opentv::channel("jellyfin")]
pub struct JellyfinChannel;

impl Channel for JellyfinChannel {
    fn id(&self) -> &str {
        Self::CHANNEL_ID
    }

    fn name(&self) -> &str {
        "Jellyfin Native"
    }

    fn icon(&self) -> &str {
        "jellyfin"
    }

    fn shelves(&self, _store: &Store) -> Vec<ChannelShelf> {
        vec![ChannelShelf {
            id: "jellyfin-continue".into(),
            title: "Continue Watching".into(),
            items: vec![
                ChannelItem {
                    id: "dune-2".into(),
                    title: "Dune: Part Two".into(),
                    subtitle: "4K HDR10 • Direct Play".into(),
                    poster: String::new(),
                    accent: "amber-600".into(),
                    stream_url: None,
                },
                ChannelItem {
                    id: "severance".into(),
                    title: "Severance".into(),
                    subtitle: "4K Dolby Vision • S2 E4".into(),
                    poster: String::new(),
                    accent: "cyan-600".into(),
                    stream_url: None,
                },
            ],
        }]
    }
}

fn apps() -> Vec<Value> {
    vec![
        app_entry(
            "netflix",
            "Netflix",
            "netflix",
            "STREAMING • 4K DOLBY VISION",
            "Instant launch into your profile with zero home-screen ad bloat.",
            "red-900/72",
            "red-700",
        ),
        app_entry(
            "youtube",
            "YouTube",
            "youtube",
            "4K60 AV1 • HARDWARE DECODED",
            "Ultra-fast living room YouTube with instant scrubbing and zero frame drops.",
            "red-800/68",
            "red-600",
        ),
        app_entry(
            "disney",
            "Disney+",
            "disney",
            "STREAMING • IMAX ENHANCED",
            "Cinema-grade HDR10 and Dolby Atmos playback powered by OpenTV.",
            "blue-900/72",
            "blue-600",
        ),
        app_entry(
            "prime",
            "Prime Video",
            "prime",
            "STREAMING • 4K HDR10+",
            "Direct-to-content playback with instant D-pad focus memory.",
            "sky-900/72",
            "sky-500",
        ),
        app_entry(
            "twitch",
            "Twitch",
            "twitch",
            "LIVE • 1080P60 ULTRA-LOW LATENCY",
            "Watch esports, arenas, and live creators with silky 120Hz UI overlays.",
            "violet-900/72",
            "violet-600",
        ),
    ]
}

fn utilities() -> Vec<Value> {
    vec![
        Value::object([
            ("id", Value::from("util-sources")),
            ("label", Value::from("Sources")),
            ("icon", Value::from("sources")),
            ("route", Value::from("/utility/sources")),
        ]),
        Value::object([
            ("id", Value::from("util-apps")),
            ("label", Value::from("All apps")),
            ("icon", Value::from("apps")),
            ("route", Value::from("/utility/apps")),
        ]),
        Value::object([
            ("id", Value::from("util-settings")),
            ("label", Value::from("Settings")),
            ("icon", Value::from("settings")),
            ("route", Value::from("/utility/settings")),
        ]),
    ]
}

fn utility_panel(kind: &str, store: &Store, channels: &ChannelRegistry) -> Value {
    match kind {
        "sources" => Value::object([
            ("title", Value::from("Sources")),
            ("icon", Value::from("sources")),
            (
                "options",
                Value::from(vec![
                    opt("hdmi-1", "HDMI 1 — PlayStation 5", "4K 120Hz VRR", "/"),
                    opt("hdmi-2", "HDMI 2 — Apple TV / eARC", "Connected", "/"),
                    opt("hdmi-3", "HDMI 3 — PC Gaming", "Ready", "/"),
                    opt("usb-media", "Local NAS / Jellyfin", "Online", "/companion"),
                ]),
            ),
        ]),
        "apps" => {
            let mut list = vec![
                opt("all-stremio", "Stremio Engine", "Installed", "/"),
                opt("all-moonlight", "Moonlight 4K120", "Ready", "/"),
                opt("all-iptv", "OpenTV Live EPG", "480 Channels", "/"),
            ];
            for ch in channels.list() {
                list.insert(
                    0,
                    opt(
                        &format!("ch-{}", ch.id()),
                        ch.name(),
                        "Native Channel",
                        "/companion",
                    ),
                );
            }
            Value::object([
                ("title", Value::from("All apps")),
                ("icon", Value::from("apps")),
                ("options", Value::from(list)),
            ])
        }
        _ => {
            let wp_label = if store.get_str("wallpaper").is_some() {
                "Custom Wallpaper"
            } else {
                "Live Ambient Glow"
            };
            Value::object([
                ("title", Value::from("Settings")),
                ("icon", Value::from("settings")),
                (
                    "options",
                    Value::from(vec![
                        opt(
                            "set-companion",
                            "Phone Remote & QR Pairing",
                            "Scan QR →",
                            "/companion",
                        ),
                        opt("set-wallpaper", "Wallpaper Mode", wp_label, "/companion"),
                        opt(
                            "set-display",
                            "Display & HDR",
                            "4K 120Hz • Dolby Vision",
                            "/",
                        ),
                        opt("set-cache", "Anti-Rot VRAM Ceiling", "96 MB Cap", "/"),
                        opt(
                            "set-ota",
                            "OpenTV OS Updates",
                            "A/B Immutable • Up to date",
                            "/",
                        ),
                    ]),
                ),
            ])
        }
    }
}

fn opt(id: &str, label: &str, value: &str, route: &str) -> Value {
    Value::object([
        ("id", Value::from(id)),
        ("label", Value::from(label)),
        ("value", Value::from(value)),
        ("route", Value::from(route)),
    ])
}

fn app_entry(
    id: &str,
    name: &str,
    icon: &str,
    category: &str,
    tagline: &str,
    pill: &str,
    ambient: &str,
) -> Value {
    Value::object([
        ("id", Value::from(id)),
        ("name", Value::from(name)),
        ("icon", Value::from(icon)),
        ("category", Value::from(category)),
        ("tagline", Value::from(tagline)),
        ("pill", Value::from(pill)),
        ("ambient", Value::from(ambient)),
    ])
}

fn find_app(list: &[Value], id: &str) -> Option<Value> {
    list.iter()
        .find(|a| a.get("id").as_str() == Some(id))
        .cloned()
}

fn find_wallpaper(manifest_dir: &str) -> String {
    let assets = PathBuf::from(manifest_dir).join("assets");
    for candidate in [
        "wallpaper.jpg",
        "wallpaper.jpeg",
        "wallpaper.png",
        "wallpaper.webp",
    ] {
        let p = assets.join(candidate);
        if p.exists() {
            return p.to_string_lossy().to_string();
        }
    }
    String::new()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Compile-time validation & embedding of all `.blade.tv` views (also hot-reloads in dev!)
    let embedded = include_blade_views!("resources/views");

    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let views_dir = PathBuf::from(manifest_dir).join("resources/views");
    let config_path = PathBuf::from(manifest_dir).join("config/tv.toml");
    let store_path = PathBuf::from(manifest_dir).join("data/store.json");
    let backdrop = find_wallpaper(manifest_dir);

    let app_list = apps();
    let initial_focus = app_list[1].clone();
    let apps_for_detail = app_list.clone();
    let apps_for_player = app_list.clone();

    OpenTv::app("OpenTV — Ambient OS")
        .embedded_views(embedded)
        .views_dir(views_dir)
        .config_path(config_path)
        .store_path(store_path)
        .channel(JellyfinChannel)
        .inspector(false)
        .routes(|r| {
            r.screen("/", "screens.home")
                .screen("/app/{id}", "screens.detail")
                .screen("/play/{id}", "screens.player")
                .screen("/utility/{kind}", "screens.utility")
                .screen("/companion", "screens.companion")
                .fallback("screens.home");
        })
        .state(|s| {
            s.set("backdrop", backdrop);
            s.set("apps", app_list);
            s.set("utilities", utilities());
            s.set("focused", initial_focus.clone());
            s.set("selected", initial_focus);
        })
        .action("set_focused", |cx, args| {
            if let Some(item) = args.first() {
                cx.set("focused", item.clone());
            }
        })
        .on_screen("screens.detail", move |scope, _store, _ch, params| {
            if let Some(id) = params.get("id")
                && let Some(app) = find_app(&apps_for_detail, id)
            {
                scope.set("selected", app);
            }
        })
        .on_screen("screens.player", move |scope, _store, _ch, params| {
            if let Some(id) = params.get("id")
                && let Some(app) = find_app(&apps_for_player, id)
            {
                scope.set("selected", app);
            }
        })
        .on_screen("screens.utility", |scope, store, channels, params| {
            let kind = params.get("kind").map(String::as_str).unwrap_or("settings");
            scope.set("panel", utility_panel(kind, store, channels));
        })
        .run()
}
