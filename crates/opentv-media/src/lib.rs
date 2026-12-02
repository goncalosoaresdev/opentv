use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Idle,
    Loading,
    Playing,
    Paused,
}

impl PlayState {
    pub fn as_str(&self) -> &'static str {
        match self {
            PlayState::Idle => "Idle",
            PlayState::Loading => "Buffering",
            PlayState::Playing => "Playing",
            PlayState::Paused => "Paused",
        }
    }
}

/// Live playback telemetry exposed directly to `.blade.tv` player HUDs as `$playback`.
#[derive(Debug, Clone)]
pub struct PlaybackStatus {
    pub title: String,
    pub url: String,
    pub state: PlayState,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: u8,
    pub backend: String,
    pub hw_decoder: String,
}

impl Default for PlaybackStatus {
    fn default() -> Self {
        Self {
            title: String::new(),
            url: String::new(),
            state: PlayState::Idle,
            position_secs: 0.0,
            duration_secs: 0.0,
            volume: 100,
            backend: "None".into(),
            hw_decoder: "Auto".into(),
        }
    }
}

impl PlaybackStatus {
    pub fn progress_pct(&self) -> f32 {
        if self.duration_secs <= 0.01 {
            0.0
        } else {
            ((self.position_secs / self.duration_secs) as f32).clamp(0.0, 1.0)
        }
    }

    pub fn formatted_position(&self) -> String {
        format_timecode(self.position_secs)
    }

    pub fn formatted_duration(&self) -> String {
        format_timecode(self.duration_secs)
    }
}

pub fn format_timecode(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Pluggable hardware video plane backend trait (mpv/V4L2-DRM on Linux, VideoToolbox on macOS,
/// ExoPlayer/MediaCodec SurfaceView on Android TV, or Simulated plane in desktop dev).
pub trait MediaBackend: Send {
    fn name(&self) -> &str;
    fn load(&mut self, url: &str, title: &str);
    fn play(&mut self);
    fn pause(&mut self);
    fn toggle_pause(&mut self);
    fn seek_relative(&mut self, delta_secs: f64);
    fn set_volume(&mut self, vol: u8);
    fn stop(&mut self);
    fn tick(&mut self);
    fn status(&self) -> PlaybackStatus;
}

/// Real hardware-accelerated `mpv` backend using JSON IPC over Unix socket (zero C-linking friction).
/// Uses VideoToolbox on macOS, VA-API / V4L2-DRM on Linux, and automatically falls back cleanly.
pub struct MpvIpcBackend {
    socket_path: PathBuf,
    child: Option<Child>,
    status: PlaybackStatus,
    last_poll: Instant,
}

impl MpvIpcBackend {
    pub fn is_available() -> bool {
        Command::new("mpv")
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    pub fn new() -> Self {
        let pid = std::process::id();
        let socket_path = std::env::temp_dir().join(format!("opentv-mpv-{pid}.sock"));
        let hw = if cfg!(target_os = "macos") {
            "VideoToolbox (HW)"
        } else if cfg!(target_os = "linux") {
            "V4L2 / VA-API DRM Plane"
        } else {
            "Auto HWDec"
        };
        Self {
            socket_path,
            child: None,
            status: PlaybackStatus {
                backend: "mpv Hardware Plane".into(),
                hw_decoder: hw.into(),
                ..Default::default()
            },
            last_poll: Instant::now(),
        }
    }

    #[cfg(unix)]
    fn send_ipc(&self, payload: &serde_json::Value) -> Option<serde_json::Value> {
        let mut stream = UnixStream::connect(&self.socket_path).ok()?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(40)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(40)));
        let line = format!("{}\n", payload);
        stream.write_all(line.as_bytes()).ok()?;
        let mut reader = BufReader::new(stream);
        let mut resp = String::new();
        reader.read_line(&mut resp).ok()?;
        serde_json::from_str(&resp).ok()
    }

    #[cfg(not(unix))]
    fn send_ipc(&self, _payload: &serde_json::Value) -> Option<serde_json::Value> {
        None
    }

    fn kill_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Default for MpvIpcBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MpvIpcBackend {
    fn drop(&mut self) {
        self.kill_child();
    }
}

impl MediaBackend for MpvIpcBackend {
    fn name(&self) -> &str {
        "mpv Hardware Plane"
    }

    fn load(&mut self, url: &str, title: &str) {
        self.kill_child();
        self.status.title = title.to_string();
        self.status.url = url.to_string();
        self.status.position_secs = 0.0;
        self.status.duration_secs = 0.0;

        if url.is_empty() {
            self.status.state = PlayState::Playing;
            self.status.duration_secs = 166.0 * 60.0;
            return;
        }

        let ipc_arg = format!("--input-ipc-server={}", self.socket_path.display());
        let child = Command::new("mpv")
            .args([
                "--hwdec=auto-safe",
                "--osc=no",
                "--osd-level=0",
                "--keep-open=yes",
                &ipc_arg,
                url,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        match child {
            Ok(c) => {
                self.child = Some(c);
                self.status.state = PlayState::Playing;
            }
            Err(_) => {
                self.status.state = PlayState::Idle;
            }
        }
    }

    fn play(&mut self) {
        let _ = self.send_ipc(&serde_json::json!({"command": ["set_property", "pause", false]}));
        self.status.state = PlayState::Playing;
    }

    fn pause(&mut self) {
        let _ = self.send_ipc(&serde_json::json!({"command": ["set_property", "pause", true]}));
        self.status.state = PlayState::Paused;
    }

    fn toggle_pause(&mut self) {
        match self.status.state {
            PlayState::Playing => self.pause(),
            _ => self.play(),
        }
    }

    fn seek_relative(&mut self, delta_secs: f64) {
        let _ = self.send_ipc(&serde_json::json!({"command": ["seek", delta_secs, "relative"]}));
        self.status.position_secs = (self.status.position_secs + delta_secs).clamp(
            0.0,
            self.status
                .duration_secs
                .max(self.status.position_secs + delta_secs),
        );
    }

    fn set_volume(&mut self, vol: u8) {
        let v = vol.min(100);
        let _ = self.send_ipc(&serde_json::json!({"command": ["set_property", "volume", v]}));
        self.status.volume = v;
    }

    fn stop(&mut self) {
        let _ = self.send_ipc(&serde_json::json!({"command": ["quit"]}));
        self.kill_child();
        self.status.state = PlayState::Idle;
    }

    fn tick(&mut self) {
        if self.child.is_none() || self.last_poll.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_poll = Instant::now();

        if let Some(resp) =
            self.send_ipc(&serde_json::json!({"command": ["get_property", "time-pos"]}))
            && let Some(pos) = resp.get("data").and_then(|v| v.as_f64())
        {
            self.status.position_secs = pos;
        }
        if let Some(resp) =
            self.send_ipc(&serde_json::json!({"command": ["get_property", "duration"]}))
            && let Some(dur) = resp.get("data").and_then(|v| v.as_f64())
        {
            self.status.duration_secs = dur;
        }
        if let Some(resp) =
            self.send_ipc(&serde_json::json!({"command": ["get_property", "pause"]}))
            && let Some(paused) = resp.get("data").and_then(|v| v.as_bool())
        {
            self.status.state = if paused {
                PlayState::Paused
            } else {
                PlayState::Playing
            };
        }
    }

    fn status(&self) -> PlaybackStatus {
        self.status.clone()
    }
}

/// Zero-dependency simulated hardware video plane for desktop simulator development & testing.
pub struct SimulatedBackend {
    status: PlaybackStatus,
    last_tick: Instant,
}

impl SimulatedBackend {
    pub fn new() -> Self {
        Self {
            status: PlaybackStatus {
                backend: "Zero-Copy Plane (Sim)".into(),
                hw_decoder: "4K60 HDR10 • HEVC/AV1".into(),
                duration_secs: 9960.0, // 2h 46m showcase timeline
                ..Default::default()
            },
            last_tick: Instant::now(),
        }
    }
}

impl Default for SimulatedBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaBackend for SimulatedBackend {
    fn name(&self) -> &str {
        "Zero-Copy Plane (Sim)"
    }

    fn load(&mut self, url: &str, title: &str) {
        self.status.title = title.to_string();
        self.status.url = url.to_string();
        self.status.position_secs = 0.0;
        self.status.duration_secs = 9960.0;
        self.status.state = PlayState::Playing;
        self.last_tick = Instant::now();
    }

    fn play(&mut self) {
        self.status.state = PlayState::Playing;
        self.last_tick = Instant::now();
    }

    fn pause(&mut self) {
        self.status.state = PlayState::Paused;
    }

    fn toggle_pause(&mut self) {
        if self.status.state == PlayState::Playing {
            self.pause();
        } else {
            self.play();
        }
    }

    fn seek_relative(&mut self, delta_secs: f64) {
        self.status.position_secs =
            (self.status.position_secs + delta_secs).clamp(0.0, self.status.duration_secs);
    }

    fn set_volume(&mut self, vol: u8) {
        self.status.volume = vol.min(100);
    }

    fn stop(&mut self) {
        self.status.state = PlayState::Idle;
        self.status.position_secs = 0.0;
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f64();
        self.last_tick = now;
        if self.status.state == PlayState::Playing {
            self.status.position_secs =
                (self.status.position_secs + dt).min(self.status.duration_secs);
        }
    }

    fn status(&self) -> PlaybackStatus {
        self.status.clone()
    }
}

/// High-level OpenTV Media Controller: auto-selects real `mpv` hardware plane when available
/// (and a stream URL is provided), otherwise runs the silky simulated plane cleanly.
pub struct MediaController {
    mpv_available: bool,
    backend: Box<dyn MediaBackend>,
}

impl MediaController {
    pub fn auto() -> Self {
        let mpv_available = MpvIpcBackend::is_available();
        Self {
            mpv_available,
            backend: Box::new(SimulatedBackend::new()),
        }
    }

    pub fn mpv_available(&self) -> bool {
        self.mpv_available
    }

    pub fn load(&mut self, url: &str, title: &str) {
        self.backend.stop();
        if !url.is_empty() && self.mpv_available {
            self.backend = Box::new(MpvIpcBackend::new());
        } else {
            self.backend = Box::new(SimulatedBackend::new());
        }
        self.backend.load(url, title);
    }

    pub fn toggle_pause(&mut self) {
        self.backend.toggle_pause();
    }

    pub fn play(&mut self) {
        self.backend.play();
    }

    pub fn pause(&mut self) {
        self.backend.pause();
    }

    pub fn seek_relative(&mut self, delta_secs: f64) {
        self.backend.seek_relative(delta_secs);
    }

    pub fn set_volume(&mut self, vol: u8) {
        self.backend.set_volume(vol);
    }

    pub fn stop(&mut self) {
        self.backend.stop();
    }

    pub fn tick(&mut self) {
        self.backend.tick();
    }

    pub fn status(&self) -> PlaybackStatus {
        self.backend.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_media_controller_seeks_and_toggles_cleanly() {
        let mut mc = MediaController {
            mpv_available: false,
            backend: Box::new(SimulatedBackend::new()),
        };
        mc.load("", "Dune: Part Two");
        assert_eq!(mc.status().state, PlayState::Playing);
        mc.seek_relative(125.0);
        assert_eq!(mc.status().formatted_position(), "02:05");
        mc.toggle_pause();
        assert_eq!(mc.status().state, PlayState::Paused);
        mc.seek_relative(-200.0);
        assert_eq!(mc.status().formatted_position(), "00:00");
        mc.stop();
        assert_eq!(mc.status().state, PlayState::Idle);
    }
}
