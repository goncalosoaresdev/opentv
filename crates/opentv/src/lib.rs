use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use opentv_assets::AssetBudget;
use opentv_blade::TemplateRegistry;
use opentv_companion::{CompanionEvent, CompanionServer, RemoteCommand};
use opentv_core::{
    BoundAction, Channel, ChannelRegistry, Router, Scene, Scope, Store, TvConfig, Value,
    build_scene, compute_layout,
};
use opentv_focus::{Direction, FocusManager};
use opentv_media::{MediaController, PlayState, PlaybackStatus};
use opentv_platform::{InputHub, RemoteKey};
use opentv_render::{
    InspectorStats, TvRenderer, VIRTUAL_TV_HEIGHT, VIRTUAL_TV_WIDTH, collect_frame,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::Window;

pub use opentv_macros::{channel, compile_blade_screen, include_blade_views, screen};

/// Action context passed into custom Blade event handlers (`@select`, `@focus`, `@back`).
pub struct ActionContext<'a> {
    pub scope: &'a mut Scope,
    pub router: &'a mut Router,
    pub store: &'a mut Store,
    pub channels: &'a ChannelRegistry,
    pub focus_key: Option<String>,
    pub dirty: &'a mut bool,
}

impl<'a> ActionContext<'a> {
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        self.scope.set(key, value);
        *self.dirty = true;
    }

    pub fn get(&self, key: &str) -> Value {
        self.scope.get(key)
    }

    pub fn store(&mut self) -> &mut Store {
        self.store
    }

    pub fn channels(&self) -> &ChannelRegistry {
        self.channels
    }

    pub fn go(&mut self, path: impl Into<String>) {
        self.router.go(path, self.focus_key.clone());
        *self.dirty = true;
    }

    pub fn back(&mut self) -> Option<Option<String>> {
        let res = self.router.back();
        if res.is_some() {
            *self.dirty = true;
        }
        res
    }
}

type ActionHandler = Box<dyn FnMut(&mut ActionContext<'_>, &[Value])>;
type RouteHook = Box<dyn FnMut(&mut Scope, &Store, &ChannelRegistry, &HashMap<String, String>)>;

/// Main builder for an OpenTV OS or TV App — designed with Laravel-style ergonomics.
pub struct OpenTv {
    title: String,
    views_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    store_path: Option<PathBuf>,
    inline_views: Vec<(String, String)>,
    router: Router,
    scope: Scope,
    channels: ChannelRegistry,
    actions: HashMap<String, ActionHandler>,
    on_route_hooks: HashMap<String, RouteHook>,
    inspector_open: bool,
    companion_enabled: Option<bool>,
    window_size: (u32, u32),
}

impl OpenTv {
    pub fn app(title: impl Into<String>) -> Self {
        let mut router = Router::new();
        router.go("/", None);
        Self {
            title: title.into(),
            views_dir: None,
            config_path: None,
            store_path: None,
            inline_views: Vec::new(),
            router,
            scope: Scope::new(),
            channels: ChannelRegistry::new(),
            actions: HashMap::new(),
            on_route_hooks: HashMap::new(),
            inspector_open: true,
            companion_enabled: None,
            window_size: (1280, 720),
        }
    }

    /// Directory containing `.blade.tv` files (enables <10ms live hot-reload automatically).
    pub fn views_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.views_dir = Some(dir.as_ref().to_path_buf());
        self
    }

    /// Load `config/tv.toml` for display settings, anti-rot cache caps, and companion port.
    pub fn config_path(mut self, path: impl AsRef<Path>) -> Self {
        self.config_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Persistent JSON KV store path (`data/store.json`) surviving restarts & power-loss safely.
    pub fn store_path(mut self, path: impl AsRef<Path>) -> Self {
        self.store_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Register compile-time embedded `.blade.tv` views produced by `include_blade_views!`.
    pub fn embedded_views(mut self, views: &[(&str, &str)]) -> Self {
        for &(name, src) in views {
            self.inline_views.push((name.to_string(), src.to_string()));
        }
        self
    }

    /// Register an inline `.blade.tv` view (handy for single-file prototypes or tests).
    pub fn view(mut self, name: impl Into<String>, source: impl Into<String>) -> Self {
        self.inline_views.push((name.into(), source.into()));
        self
    }

    /// Register a Laravel-style pluggable `Channel` media provider.
    pub fn channel<C: Channel + 'static>(mut self, ch: C) -> Self {
        self.channels.register(ch);
        self
    }

    /// Enable or disable the built-in QR Phone Companion server.
    pub fn companion(mut self, enabled: bool) -> Self {
        self.companion_enabled = Some(enabled);
        self
    }

    /// Define Laravel-style TV routes.
    pub fn routes(mut self, f: impl FnOnce(&mut Router)) -> Self {
        f(&mut self.router);
        self
    }

    /// Seed initial reactive state exposed to `.blade.tv` views as `$var`.
    pub fn state(mut self, f: impl FnOnce(&mut Scope)) -> Self {
        f(&mut self.scope);
        self
    }

    /// Register a custom action callable from Blade (`@select="my_action($item)"`).
    pub fn action(
        mut self,
        name: impl Into<String>,
        handler: impl FnMut(&mut ActionContext<'_>, &[Value]) + 'static,
    ) -> Self {
        self.actions.insert(name.into(), Box::new(handler));
        self
    }

    /// Run a data loader whenever navigating to a specific screen (e.g. `"screens.detail"`).
    pub fn on_screen(
        mut self,
        screen_name: impl Into<String>,
        hook: impl FnMut(&mut Scope, &Store, &ChannelRegistry, &HashMap<String, String>) + 'static,
    ) -> Self {
        self.on_route_hooks
            .insert(screen_name.into(), Box::new(hook));
        self
    }

    pub fn window_size(mut self, w: u32, h: u32) -> Self {
        self.window_size = (w, h);
        self
    }

    pub fn inspector(mut self, open: bool) -> Self {
        self.inspector_open = open;
        self
    }

    /// Boot the OpenTV runtime & 60/120fps TV Simulator window.
    pub fn run(mut self) -> Result<(), Box<dyn std::error::Error>> {
        let config = self
            .config_path
            .as_deref()
            .map(TvConfig::load_or_default)
            .unwrap_or_default();

        let mut store = self
            .store_path
            .as_deref()
            .map(Store::open)
            .unwrap_or_else(Store::in_memory);

        // Restore persisted custom wallpaper if set via Phone Companion
        if let Some(saved_wp) = store.get_str("wallpaper")
            && !saved_wp.is_empty()
            && Path::new(&saved_wp).exists()
        {
            self.scope.set("backdrop", saved_wp);
        }
        let paired_status = store
            .get_str("paired_service")
            .unwrap_or_else(|| "Not paired yet — scan QR with your phone".into());
        self.scope.set("paired_service", paired_status);

        // Expose registered channels & cached shelves automatically to Blade views
        if !self.channels.list().is_empty() {
            let shelves = self
                .channels
                .cached_shelves(&mut store, Duration::from_secs(300));
            self.scope.set("channel_shelves", shelves);
            self.scope
                .set("channels", self.channels.channels_as_value());
        }

        // Start Zero-Typing Phone Companion Server if enabled
        let enable_companion = self.companion_enabled.unwrap_or(config.companion.enabled);
        let companion = if enable_companion {
            let upload_dir = self
                .store_path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.join("uploads")))
                .unwrap_or_else(|| std::env::temp_dir().join("opentv-uploads"));
            match CompanionServer::start(config.companion.port, upload_dir) {
                Ok(srv) => {
                    println!(
                        "[OpenTV Companion] Phone remote & wallpaper pairing ready at {}",
                        srv.url()
                    );
                    self.scope.set("companion_url", srv.url().to_string());
                    Some(srv)
                }
                Err(err) => {
                    eprintln!("[OpenTV Companion] Could not start companion server: {err}");
                    self.scope.set("companion_url", "");
                    None
                }
            }
        } else {
            self.scope.set("companion_url", "");
            None
        };

        let mut registry = TemplateRegistry::new();
        for (name, src) in &self.inline_views {
            registry.register_source(name, src)?;
        }
        if let Some(dir) = &self.views_dir
            && dir.exists()
        {
            registry = TemplateRegistry::from_dir(dir)?;
        }

        // Start file watcher for live <10ms .blade.tv hot-reload!
        let (reload_tx, reload_rx) = mpsc::channel::<()>();
        let mut _watcher: Option<RecommendedWatcher> = None;
        if let Some(dir) = &self.views_dir
            && dir.exists()
        {
            let tx = reload_tx.clone();
            let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
                if let Ok(ev) = res {
                    let is_blade = ev
                        .paths
                        .iter()
                        .any(|p| p.to_string_lossy().ends_with(".blade.tv"));
                    if is_blade {
                        let _ = tx.send(());
                    }
                }
            })?;
            watcher.watch(dir, RecursiveMode::Recursive)?;
            _watcher = Some(watcher);
        }

        let asset_budget = AssetBudget {
            max_vram_bytes: config.cache.max_vram_mb * 1024 * 1024,
            max_disk_bytes: config.cache.max_disk_cache_mb * 1024 * 1024,
            max_concurrent_decodes: config.cache.max_concurrent_decodes,
            ..AssetBudget::default()
        };

        let event_loop = EventLoop::new()?;
        event_loop.set_control_flow(ControlFlow::Wait);

        let mut runtime = TvRuntime {
            title: self.title,
            window_size: self.window_size,
            asset_budget,
            registry,
            router: self.router,
            scope: self.scope,
            store,
            channels: self.channels,
            actions: self.actions,
            on_route_hooks: self.on_route_hooks,
            companion,
            media: MediaController::auto(),
            input_hub: InputHub::start(),
            last_playback_second: u64::MAX,
            focus: FocusManager::new(),
            scene: Scene::new(),
            renderer: None,
            reload_rx,
            _watcher,
            dirty: true,
            animating: true,
            last_frame: Instant::now(),
            smooth_fps: 60.0,
            last_frame_ms: 0.0,
            last_reload_ms: 0.0,
            inspector_open: self.inspector_open,
            pending_restore_focus: None,
        };

        runtime.sync_playback_scope();
        runtime.run_route_hook();
        runtime.rebuild_scene();

        event_loop.run_app(&mut runtime)?;
        Ok(())
    }
}

struct TvRuntime {
    title: String,
    window_size: (u32, u32),
    asset_budget: AssetBudget,
    registry: TemplateRegistry,
    router: Router,
    scope: Scope,
    store: Store,
    channels: ChannelRegistry,
    actions: HashMap<String, ActionHandler>,
    on_route_hooks: HashMap<String, RouteHook>,
    companion: Option<CompanionServer>,
    media: MediaController,
    input_hub: InputHub,
    last_playback_second: u64,
    focus: FocusManager,
    scene: Scene,
    renderer: Option<TvRenderer>,
    reload_rx: Receiver<()>,
    _watcher: Option<RecommendedWatcher>,
    dirty: bool,
    animating: bool,
    last_frame: Instant,
    smooth_fps: f32,
    last_frame_ms: f32,
    last_reload_ms: f32,
    inspector_open: bool,
    pending_restore_focus: Option<String>,
}

impl TvRuntime {
    fn sync_playback_scope(&mut self) {
        let st = self.media.status();
        self.scope.set("playback", playback_to_value(&st));
    }

    fn run_route_hook(&mut self) {
        if let Some(rm) = self.router.resolve_current() {
            for (k, v) in &rm.params {
                self.scope.set(k.clone(), Value::String(v.clone()));
            }
            if let Some(hook) = self.on_route_hooks.get_mut(&rm.screen) {
                hook(&mut self.scope, &self.store, &self.channels, &rm.params);
            }
            // Auto-start playback plane when navigating into a `/play/*` route
            if rm.path.starts_with("/play/") {
                let selected = self.scope.get("selected");
                let name_val = selected.get("name");
                let title_val = selected.get("title");
                let stream_val = selected.get("stream");
                let title = name_val
                    .as_str()
                    .or_else(|| title_val.as_str())
                    .unwrap_or("Live Stream")
                    .to_string();
                let stream_url = stream_val.as_str().unwrap_or("").to_string();
                self.media.load(&stream_url, &title);
                self.sync_playback_scope();
            } else if self.media.status().state != PlayState::Idle {
                self.media.stop();
                self.sync_playback_scope();
            }
        }
    }

    fn rebuild_scene(&mut self) {
        let Some(rm) = self.router.resolve_current() else {
            return;
        };
        let motion = self.scene.snapshot_motion();
        match build_scene(&self.registry, &rm.screen, &self.scope, &motion) {
            Ok(mut next_scene) => {
                compute_layout(&mut next_scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                self.scene = next_scene;
                if let Some(restore_key) = self.pending_restore_focus.take() {
                    if self
                        .focus
                        .set_focus_by_key(&self.scene, &restore_key)
                        .is_none()
                    {
                        self.focus.sync_with_scene(&self.scene);
                    }
                } else {
                    let change = self.focus.sync_with_scene(&self.scene);
                    if let Some(ch) = change {
                        self.trigger_focus_action(ch.current);
                    }
                }
                self.focus
                    .update_cameras(&mut self.scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                self.dirty = false;
            }
            Err(err) => {
                eprintln!("[OpenTV Blade Error] {err}");
                self.dirty = false;
            }
        }
    }

    fn trigger_focus_action(&mut self, node_id: opentv_core::NodeId) {
        if let Some(action) = self
            .scene
            .nodes
            .get(node_id)
            .and_then(|n| n.on_focus.clone())
        {
            self.dispatch_action(&action);
        }
    }

    fn dispatch_action(&mut self, action: &BoundAction) {
        match action.name.as_str() {
            "go" => {
                if let Some(path) = action.args.first().map(Value::to_display_string) {
                    let cur_key = self.focus.focused_key().map(String::from);
                    self.router.go(path, cur_key);
                    self.run_route_hook();
                    self.dirty = true;
                }
                return;
            }
            "back" => {
                self.handle_back();
                return;
            }
            "reset_wallpaper" => {
                self.store.remove("wallpaper");
                self.scope.set("backdrop", "");
                self.dirty = true;
                return;
            }
            "play_pause" => {
                self.media.toggle_pause();
                self.sync_playback_scope();
                self.dirty = true;
                return;
            }
            "seek" => {
                let delta = match action.args.first() {
                    Some(Value::Number(n)) => *n,
                    Some(Value::String(s)) => s.parse::<f64>().unwrap_or(10.0),
                    _ => 10.0,
                };
                self.media.seek_relative(delta);
                self.sync_playback_scope();
                self.dirty = true;
                return;
            }
            "stop_media" => {
                self.media.stop();
                self.sync_playback_scope();
                self.handle_back();
                return;
            }
            "play_media" => {
                let url = action
                    .args
                    .first()
                    .map(Value::to_display_string)
                    .unwrap_or_default();
                let title = action
                    .args
                    .get(1)
                    .map(Value::to_display_string)
                    .unwrap_or_else(|| "Stream".into());
                self.media.load(&url, &title);
                self.sync_playback_scope();
                self.dirty = true;
                return;
            }
            _ => {}
        }

        let focus_key = self.focus.focused_key().map(String::from);
        let mut dirty = false;
        let prev_path = self.router.current_path().to_string();

        if let Some(handler) = self.actions.get_mut(&action.name) {
            let mut cx = ActionContext {
                scope: &mut self.scope,
                router: &mut self.router,
                store: &mut self.store,
                channels: &self.channels,
                focus_key,
                dirty: &mut dirty,
            };
            handler(&mut cx, &action.args);
        }

        if self.router.current_path() != prev_path {
            self.run_route_hook();
            dirty = true;
        }
        if dirty {
            self.dirty = true;
        }
    }

    fn handle_back(&mut self) {
        if let Some(fid) = self.focus.focused()
            && let Some(back_act) = self.scene.nodes.get(fid).and_then(|n| n.on_back.clone())
        {
            self.dispatch_action(&back_act);
            return;
        }
        if let Some(restored_focus) = self.router.back() {
            self.pending_restore_focus = restored_focus;
            self.run_route_hook();
            self.dirty = true;
        }
    }

    fn handle_remote_key(&mut self, key: RemoteKey) {
        match key {
            RemoteKey::Up => self.handle_key(KeyCode::ArrowUp),
            RemoteKey::Down => self.handle_key(KeyCode::ArrowDown),
            RemoteKey::Left => self.handle_key(KeyCode::ArrowLeft),
            RemoteKey::Right => self.handle_key(KeyCode::ArrowRight),
            RemoteKey::Select => self.handle_key(KeyCode::Enter),
            RemoteKey::Back => self.handle_key(KeyCode::Escape),
            RemoteKey::Home => {
                let cur = self.focus.focused_key().map(String::from);
                self.router.go("/", cur);
                self.run_route_hook();
                self.dirty = true;
            }
            RemoteKey::PlayPause => {
                self.media.toggle_pause();
                self.sync_playback_scope();
                self.dirty = true;
            }
            RemoteKey::Rewind => {
                self.media.seek_relative(-15.0);
                self.sync_playback_scope();
                self.dirty = true;
            }
            RemoteKey::FastForward => {
                self.media.seek_relative(15.0);
                self.sync_playback_scope();
                self.dirty = true;
            }
            RemoteKey::Inspector => self.handle_key(KeyCode::KeyI),
            RemoteKey::VolumeUp | RemoteKey::VolumeDown | RemoteKey::Mute => {}
        }
    }

    fn poll_hardware_input(&mut self) {
        for key in self.input_hub.poll() {
            self.handle_remote_key(key);
        }
    }

    fn tick_media(&mut self) {
        self.media.tick();
        let st = self.media.status();
        if st.state == PlayState::Playing {
            let sec = st.position_secs.floor() as u64;
            if sec != self.last_playback_second {
                self.last_playback_second = sec;
                self.scope.set("playback", playback_to_value(&st));
                self.dirty = true;
            }
        }
    }

    fn handle_remote_command(&mut self, cmd: RemoteCommand) {
        match cmd {
            RemoteCommand::Up => self.handle_remote_key(RemoteKey::Up),
            RemoteCommand::Down => self.handle_remote_key(RemoteKey::Down),
            RemoteCommand::Left => self.handle_remote_key(RemoteKey::Left),
            RemoteCommand::Right => self.handle_remote_key(RemoteKey::Right),
            RemoteCommand::Select => self.handle_remote_key(RemoteKey::Select),
            RemoteCommand::Back => self.handle_remote_key(RemoteKey::Back),
            RemoteCommand::ToggleInspector => self.handle_remote_key(RemoteKey::Inspector),
        }
    }

    fn poll_companion(&mut self) {
        let events = match &self.companion {
            Some(srv) => srv.poll_events(),
            None => return,
        };
        for ev in events {
            match ev {
                CompanionEvent::Remote(cmd) => self.handle_remote_command(cmd),
                CompanionEvent::SetWallpaper(path) => {
                    println!("[OpenTV Companion] Updated live wallpaper -> {path}");
                    if let Some(r) = &mut self.renderer {
                        r.invalidate_asset(&path);
                    }
                    self.store.set_str("wallpaper", &path);
                    self.scope.set("backdrop", path);
                    self.dirty = true;
                }
                CompanionEvent::ClearWallpaper => {
                    println!("[OpenTV Companion] Reset wallpaper to Live Ambient Glow");
                    self.store.remove("wallpaper");
                    self.scope.set("backdrop", "");
                    self.dirty = true;
                }
                CompanionEvent::PairCredentials {
                    service,
                    url,
                    token,
                } => {
                    let summary = format!("Connected: {service} ({url})");
                    println!("[OpenTV Companion] Paired {service} at {url}");
                    self.store.set_str("paired_service", &summary);
                    self.store.set_str(format!("cred:{service}:url"), &url);
                    self.store.set_str(format!("cred:{service}:token"), &token);
                    self.scope.set("paired_service", summary);
                    self.dirty = true;
                }
            }
        }
    }

    fn handle_key(&mut self, code: KeyCode) {
        self.animating = true;
        self.last_frame = Instant::now();
        match code {
            KeyCode::ArrowUp | KeyCode::KeyW | KeyCode::KeyK => {
                if let Some(ch) = self.focus.move_focus(&self.scene, Direction::Up) {
                    self.focus
                        .update_cameras(&mut self.scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                    self.trigger_focus_action(ch.current);
                }
            }
            KeyCode::ArrowDown | KeyCode::KeyS | KeyCode::KeyJ => {
                if let Some(ch) = self.focus.move_focus(&self.scene, Direction::Down) {
                    self.focus
                        .update_cameras(&mut self.scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                    self.trigger_focus_action(ch.current);
                }
            }
            KeyCode::ArrowLeft | KeyCode::KeyA | KeyCode::KeyH => {
                if let Some(ch) = self.focus.move_focus(&self.scene, Direction::Left) {
                    self.focus
                        .update_cameras(&mut self.scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                    self.trigger_focus_action(ch.current);
                }
            }
            KeyCode::ArrowRight | KeyCode::KeyD | KeyCode::KeyL => {
                if let Some(ch) = self.focus.move_focus(&self.scene, Direction::Right) {
                    self.focus
                        .update_cameras(&mut self.scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
                    self.trigger_focus_action(ch.current);
                }
            }
            KeyCode::Enter | KeyCode::Space => {
                if let Some(fid) = self.focus.focused()
                    && let Some(act) = self.scene.nodes.get(fid).and_then(|n| n.on_select.clone())
                {
                    self.dispatch_action(&act);
                }
            }
            KeyCode::Escape | KeyCode::Backspace => {
                self.handle_back();
            }
            KeyCode::KeyI => {
                self.inspector_open = !self.inspector_open;
            }
            KeyCode::KeyP => {
                self.media.toggle_pause();
                self.sync_playback_scope();
                self.dirty = true;
            }
            KeyCode::BracketLeft => {
                self.media.seek_relative(-15.0);
                self.sync_playback_scope();
                self.dirty = true;
            }
            KeyCode::BracketRight => {
                self.media.seek_relative(15.0);
                self.sync_playback_scope();
                self.dirty = true;
            }
            KeyCode::KeyR => {
                self.hot_reload_templates();
            }
            _ => {}
        }
    }

    fn hot_reload_templates(&mut self) {
        let t0 = Instant::now();
        match self.registry.reload_all() {
            Ok(count) => {
                self.last_reload_ms = t0.elapsed().as_secs_f32() * 1000.0;
                println!(
                    "[OpenTV Hot-Reload] Reloaded {count} .blade.tv template(s) in {:.2} ms (rev #{})",
                    self.last_reload_ms,
                    self.registry.revision()
                );
                self.dirty = true;
            }
            Err(err) => {
                eprintln!("[OpenTV Hot-Reload Error] {err}");
            }
        }
    }
}

impl ApplicationHandler for TvRuntime {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(LogicalSize::new(
                self.window_size.0 as f64,
                self.window_size.1 as f64,
            ));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("Failed to create OpenTV simulator window"),
        );
        self.renderer = Some(TvRenderer::new(
            window,
            event_loop,
            self.asset_budget.clone(),
        ));
        self.last_frame = Instant::now();
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                self.handle_key(code);
            }
            WindowEvent::RedrawRequested => {
                // 1. Poll Phone Companion & Hardware Remote (HDMI-CEC / evdev) + Media Engine
                self.poll_companion();
                self.poll_hardware_input();
                self.tick_media();

                // 2. Drain live .blade.tv hot-reload events
                let mut should_reload = false;
                while self.reload_rx.try_recv().is_ok() {
                    should_reload = true;
                }
                if should_reload {
                    self.hot_reload_templates();
                }

                if self.dirty {
                    self.rebuild_scene();
                }

                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
                self.last_frame = now;
                let instant_fps = 1.0 / dt;
                self.smooth_fps = self.smooth_fps * 0.9 + instant_fps * 0.1;

                let frame_start = Instant::now();
                let springs_moving = self.scene.step_animations(self.focus.focused(), dt);
                self.animating = springs_moving
                    || self.media.status().state == PlayState::Playing
                    || self.inspector_open;

                let asset_stats = self
                    .renderer
                    .as_ref()
                    .map(TvRenderer::asset_stats)
                    .unwrap_or_default();

                let inspector = InspectorStats {
                    enabled: self.inspector_open,
                    fps: self.smooth_fps,
                    frame_ms: self.last_frame_ms,
                    node_count: self.scene.node_count(),
                    route: self.router.current_path().to_string(),
                    focused_key: self.focus.focused_key().unwrap_or("<none>").to_string(),
                    blade_revision: self.registry.revision(),
                    last_reload_ms: self.last_reload_ms,
                    vram_used_mb: asset_stats.used_bytes as f32 / (1024.0 * 1024.0),
                    vram_budget_mb: asset_stats.budget_bytes as f32 / (1024.0 * 1024.0),
                    cached_assets: asset_stats.cached_count,
                    companion_url: self
                        .companion
                        .as_ref()
                        .map(|c| c.url().to_string())
                        .unwrap_or_default(),
                };

                let batch = collect_frame(
                    &self.scene,
                    self.focus.focused(),
                    VIRTUAL_TV_WIDTH,
                    VIRTUAL_TV_HEIGHT,
                    &inspector,
                );

                if let Some(r) = &mut self.renderer {
                    r.render(&batch);
                }

                self.last_frame_ms = frame_start.elapsed().as_secs_f32() * 1000.0;
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Poll Companion/CEC/hot-reload even when idle without spinning CPU at 100%!
        let prev_dirty = self.dirty;
        self.poll_companion();
        self.poll_hardware_input();
        while self.reload_rx.try_recv().is_ok() {
            self.hot_reload_templates();
        }
        if self.dirty != prev_dirty {
            self.animating = true;
        }

        if self.animating || self.dirty {
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Some(r) = &self.renderer {
                r.window().request_redraw();
            }
        } else {
            // Low-power idle sleep (wakes immediately on keyboard/window events or every 40ms for phone/CEC)
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(40),
            ));
        }
    }
}

pub mod prelude {
    pub use crate::{
        ActionContext, OpenTv, channel, compile_blade_screen, include_blade_views, screen,
    };
    pub use opentv_blade::{Color, TemplateRegistry};
    pub use opentv_core::{
        Channel, ChannelItem, ChannelRegistry, ChannelShelf, Router, Scope, Store, TvConfig, Value,
    };
    pub use opentv_focus::Direction;
    pub use opentv_media::{MediaController, PlayState, PlaybackStatus};
    pub use opentv_platform::{RemoteKey, TargetHardware};
}

fn playback_to_value(st: &PlaybackStatus) -> Value {
    let toggle_label = if st.state == PlayState::Playing {
        "Pause"
    } else {
        "Play"
    };
    Value::object([
        ("title", Value::from(st.title.as_str())),
        ("state", Value::from(st.state.as_str())),
        ("toggle_label", Value::from(toggle_label)),
        ("position", Value::from(st.formatted_position())),
        ("duration", Value::from(st.formatted_duration())),
        ("backend", Value::from(st.backend.as_str())),
        ("hw_decoder", Value::from(st.hw_decoder.as_str())),
        (
            "progress_pct",
            Value::Number((st.progress_pct() * 100.0) as f64),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aot_compile_blade_screen_produces_prestyled_ast() {
        // Compiled completely at Rust build time — ZERO runtime lexer/parser/class parsing!
        let nodes =
            compile_blade_screen!("../../examples/livingroom/resources/views", "screens.home");
        assert_eq!(nodes.len(), 1);
        let mut reg = TemplateRegistry::new();
        reg.register_compiled("screens.home", nodes);
        let resolved = reg.resolve("screens.home").unwrap();
        assert_eq!(resolved.len(), 1);
    }

    #[test]
    fn full_blade_to_gpu_batch_pipeline_works() {
        let views_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/livingroom/resources/views");
        let reg = TemplateRegistry::from_dir(&views_dir).unwrap();

        let mut scope = Scope::new();
        let app1 = Value::object([
            ("id", Value::from("netflix")),
            ("name", Value::from("Netflix")),
            ("icon", Value::from("netflix")),
            ("category", Value::from("STREAMING")),
            ("tagline", Value::from("4K Dolby Vision")),
            ("pill", Value::from("red-900/72")),
            ("ambient", Value::from("red-700")),
        ]);
        let app2 = Value::object([
            ("id", Value::from("youtube")),
            ("name", Value::from("YouTube")),
            ("icon", Value::from("youtube")),
            ("category", Value::from("4K60 AV1")),
            ("tagline", Value::from("Hardware decoded")),
            ("pill", Value::from("red-800/68")),
            ("ambient", Value::from("red-600")),
        ]);
        scope.set("backdrop", Value::from(""));
        scope.set("companion_url", Value::from("http://192.168.1.50:8787"));
        scope.set("paired_service", Value::from("Not paired yet"));
        scope.set("playback", playback_to_value(&PlaybackStatus::default()));
        scope.set("apps", vec![app1.clone(), app2]);
        scope.set(
            "utilities",
            vec![
                Value::object([
                    ("id", Value::from("util-sources")),
                    ("label", Value::from("Sources")),
                    ("icon", Value::from("sources")),
                    ("route", Value::from("/utility/sources")),
                ]),
                Value::object([
                    ("id", Value::from("util-settings")),
                    ("label", Value::from("Settings")),
                    ("icon", Value::from("settings")),
                    ("route", Value::from("/utility/settings")),
                ]),
            ],
        );
        scope.set("focused", app1.clone());
        scope.set("selected", app1);
        scope.set(
            "panel",
            Value::object([
                ("title", Value::from("Settings")),
                ("icon", Value::from("settings")),
                (
                    "options",
                    Value::from(vec![Value::object([
                        ("id", Value::from("set-1")),
                        ("label", Value::from("Display")),
                        ("value", Value::from("4K 120Hz")),
                        ("route", Value::from("/companion")),
                    ])]),
                ),
            ]),
        );

        for screen in [
            "screens.home",
            "screens.detail",
            "screens.player",
            "screens.utility",
            "screens.companion",
        ] {
            let mut scene = build_scene(&reg, screen, &scope, &Default::default()).unwrap();
            compute_layout(&mut scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
            let mut fm = FocusManager::new();
            fm.sync_with_scene(&scene);
            if screen == "screens.home" {
                assert_eq!(fm.focused_key(), Some("netflix"));
                fm.move_focus(&scene, Direction::Down);
                assert_eq!(fm.focused_key(), Some("youtube"));
                fm.move_focus(&scene, Direction::Right);
                assert!(
                    fm.focused_key().is_some_and(|k| k.starts_with("util-")),
                    "Expected utility rail focus, got {:?}",
                    fm.focused_key()
                );
                fm.move_focus(&scene, Direction::Left);
                assert_eq!(fm.focused_key(), Some("youtube"));
            }

            fm.update_cameras(&mut scene, VIRTUAL_TV_WIDTH, VIRTUAL_TV_HEIGHT);
            scene.step_animations(fm.focused(), 0.016);

            let inspector = InspectorStats {
                enabled: true,
                fps: 120.0,
                frame_ms: 0.4,
                node_count: scene.node_count(),
                route: "/".into(),
                focused_key: fm.focused_key().unwrap_or("").into(),
                blade_revision: reg.revision(),
                vram_used_mb: 1.5,
                vram_budget_mb: 96.0,
                cached_assets: 2,
                companion_url: "http://192.168.1.50:8787".into(),
                ..Default::default()
            };
            let batch = collect_frame(
                &scene,
                fm.focused(),
                VIRTUAL_TV_WIDTH,
                VIRTUAL_TV_HEIGHT,
                &inspector,
            );
            assert!(
                !batch.quads.is_empty(),
                "{screen} should emit quads/icons/qr"
            );
            assert!(!batch.texts.is_empty(), "{screen} should emit texts");
        }
    }
}
