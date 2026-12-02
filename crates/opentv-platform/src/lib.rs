use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use serde::{Deserialize, Serialize};

/// Unified 10-foot semantic remote key across HDMI-CEC, Linux evdev, Android TV/Fire TV,
/// Phone Companion, and desktop simulator keyboards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemoteKey {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
    Home,
    PlayPause,
    Rewind,
    FastForward,
    VolumeUp,
    VolumeDown,
    Mute,
    Inspector,
}

/// Maps Android TV / Google TV / Fire TV Stick `KeyEvent` keycodes to `RemoteKey`.
pub fn from_android_keycode(code: i32) -> Option<RemoteKey> {
    match code {
        19 => Some(RemoteKey::Up),                    // KEYCODE_DPAD_UP
        20 => Some(RemoteKey::Down),                  // KEYCODE_DPAD_DOWN
        21 => Some(RemoteKey::Left),                  // KEYCODE_DPAD_LEFT
        22 => Some(RemoteKey::Right),                 // KEYCODE_DPAD_RIGHT
        23 | 66 => Some(RemoteKey::Select),           // KEYCODE_DPAD_CENTER / KEYCODE_ENTER
        4 => Some(RemoteKey::Back),                   // KEYCODE_BACK
        3 => Some(RemoteKey::Home),                   // KEYCODE_HOME
        85 | 126 | 127 => Some(RemoteKey::PlayPause), // MEDIA_PLAY_PAUSE / PLAY / PAUSE
        89 => Some(RemoteKey::Rewind),                // KEYCODE_MEDIA_REWIND
        90 => Some(RemoteKey::FastForward),           // KEYCODE_MEDIA_FAST_FORWARD
        24 => Some(RemoteKey::VolumeUp),              // KEYCODE_VOLUME_UP
        25 => Some(RemoteKey::VolumeDown),            // KEYCODE_VOLUME_DOWN
        164 => Some(RemoteKey::Mute),                 // KEYCODE_VOLUME_MUTE
        _ => None,
    }
}

/// Maps standard Linux kernel `input-event-codes.h` (evdev IR & Bluetooth remotes) to `RemoteKey`.
pub fn from_linux_evdev(code: u16) -> Option<RemoteKey> {
    match code {
        103 => Some(RemoteKey::Up),                    // KEY_UP
        108 => Some(RemoteKey::Down),                  // KEY_DOWN
        105 => Some(RemoteKey::Left),                  // KEY_LEFT
        106 => Some(RemoteKey::Right),                 // KEY_RIGHT
        28 | 352 | 353 => Some(RemoteKey::Select),     // KEY_ENTER / KEY_OK / KEY_SELECT
        1 | 158 | 174 => Some(RemoteKey::Back),        // KEY_ESC / KEY_BACK / KEY_EXIT
        102 | 172 => Some(RemoteKey::Home),            // KEY_HOME / KEY_HOMEPAGE
        164 | 207 | 119 => Some(RemoteKey::PlayPause), // KEY_PLAYPAUSE / KEY_PLAY / KEY_PAUSE
        168 => Some(RemoteKey::Rewind),                // KEY_REWIND
        208 => Some(RemoteKey::FastForward),           // KEY_FASTFORWARD
        115 => Some(RemoteKey::VolumeUp),              // KEY_VOLUMEUP
        114 => Some(RemoteKey::VolumeDown),            // KEY_VOLUMEDOWN
        113 => Some(RemoteKey::Mute),                  // KEY_MUTE
        _ => None,
    }
}

/// Parses an HDMI-CEC `cec-client` key press log line (works with Samsung, LG, Sony, TCL remotes).
pub fn parse_cec_line(line: &str) -> Option<RemoteKey> {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("key pressed:") {
        return None;
    }
    let after = lower.split("key pressed:").nth(1)?.trim();
    if after.starts_with("up") {
        Some(RemoteKey::Up)
    } else if after.starts_with("down") {
        Some(RemoteKey::Down)
    } else if after.starts_with("left") {
        Some(RemoteKey::Left)
    } else if after.starts_with("right") {
        Some(RemoteKey::Right)
    } else if after.starts_with("select") || after.starts_with("enter") {
        Some(RemoteKey::Select)
    } else if after.starts_with("exit") || after.starts_with("return") {
        Some(RemoteKey::Back)
    } else if after.starts_with("root menu") || after.starts_with("home") {
        Some(RemoteKey::Home)
    } else if after.starts_with("play") || after.starts_with("pause") {
        Some(RemoteKey::PlayPause)
    } else if after.starts_with("rewind") || after.starts_with("backward") {
        Some(RemoteKey::Rewind)
    } else if after.starts_with("fast forward") || after.starts_with("forward") {
        Some(RemoteKey::FastForward)
    } else {
        None
    }
}

/// Non-blocking hardware remote input hub (spawns HDMI-CEC bridge if `cec-client` is installed).
pub struct InputHub {
    rx: Receiver<RemoteKey>,
    cec_active: bool,
    shutdown: Arc<AtomicBool>,
}

impl InputHub {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&shutdown);

        // Auto-detect `cec-client` on Linux TV boxes / Raspberry Pi without failing on macOS
        let cec_available = cfg!(target_os = "linux")
            && Command::new("cec-client")
                .arg("-h")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok();

        if cec_available {
            let _ = thread::Builder::new()
                .name("opentv-hdmi-cec".into())
                .spawn(move || {
                    let Ok(mut child) = Command::new("cec-client")
                        .args(["-t", "p", "-d", "8"])
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                    else {
                        return;
                    };
                    if let Some(stdout) = child.stdout.take() {
                        let reader = BufReader::new(stdout);
                        for line in reader.lines().map_while(Result::ok) {
                            if stop_flag.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Some(key) = parse_cec_line(&line) {
                                let _ = tx.send(key);
                            }
                        }
                    }
                    let _ = child.kill();
                });
        }

        Self {
            rx,
            cec_active: cec_available,
            shutdown,
        }
    }

    pub fn cec_active(&self) -> bool {
        self.cec_active
    }

    pub fn poll(&self) -> Vec<RemoteKey> {
        let mut out = Vec::new();
        while let Ok(k) = self.rx.try_recv() {
            out.push(k);
        }
        out
    }
}

impl Drop for InputHub {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

/// Supported bare-metal OpenTV OS & Zero-Flash Stick hardware targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetHardware {
    Rpi5Arm64,
    AmlogicS905x4,
    X86_64Efi,
    AndroidTvArm64,
    AndroidTvArmv7,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub rust_triple: &'static str,
    pub mode: &'static str,
    pub video_plane: &'static str,
    pub ram_floor_mb: u32,
}

impl TargetHardware {
    pub fn all() -> &'static [TargetHardware] {
        &[
            TargetHardware::Rpi5Arm64,
            TargetHardware::AmlogicS905x4,
            TargetHardware::X86_64Efi,
            TargetHardware::AndroidTvArm64,
            TargetHardware::AndroidTvArmv7,
        ]
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "rpi5" | "rpi5-arm64" => Some(Self::Rpi5Arm64),
            "amlogic" | "amlogic-s905x4" | "s905x4" => Some(Self::AmlogicS905x4),
            "x86_64" | "x86_64-efi" | "minipc" => Some(Self::X86_64Efi),
            "android-arm64" | "android-tv-arm64" => Some(Self::AndroidTvArm64),
            "android-armv7" | "firestick" | "onn" => Some(Self::AndroidTvArmv7),
            _ => None,
        }
    }

    pub fn spec(&self) -> TargetSpec {
        match self {
            TargetHardware::Rpi5Arm64 => TargetSpec {
                id: "rpi5-arm64",
                label: "Raspberry Pi 5 / 4 (ARM64 Immutable OS)",
                rust_triple: "aarch64-unknown-linux-musl",
                mode: "bare-metal-os",
                video_plane: "V4L2 Stateless + DRM/KMS",
                ram_floor_mb: 1024,
            },
            TargetHardware::AmlogicS905x4 => TargetSpec {
                id: "amlogic-s905x4",
                label: "Amlogic S905X4 / S928X TV Box (ARM64 Immutable OS)",
                rust_triple: "aarch64-unknown-linux-musl",
                mode: "bare-metal-os",
                video_plane: "Amlogic V4L2/DRM + HDMI-CEC",
                ram_floor_mb: 1024,
            },
            TargetHardware::X86_64Efi => TargetSpec {
                id: "x86_64-efi",
                label: "x86_64 Mini-PC / Intel N100 Stick (UEFI Immutable OS)",
                rust_triple: "x86_64-unknown-linux-musl",
                mode: "bare-metal-os",
                video_plane: "VA-API + DRM/KMS",
                ram_floor_mb: 1024,
            },
            TargetHardware::AndroidTvArm64 => TargetSpec {
                id: "android-tv-arm64",
                label: "Google TV / Nvidia Shield / Onn 4K Pro (Zero-Flash Shell)",
                rust_triple: "aarch64-linux-android",
                mode: "zero-flash-shell",
                video_plane: "SurfaceView + MediaCodec (Widevine L1 intact)",
                ram_floor_mb: 1024,
            },
            TargetHardware::AndroidTvArmv7 => TargetSpec {
                id: "android-tv-armv7",
                label: "Fire TV Stick / Chromecast / Budget Sticks (Zero-Flash Shell)",
                rust_triple: "armv7-linux-androideabi",
                mode: "zero-flash-shell",
                video_plane: "SurfaceView + MediaCodec (Widevine L1 intact)",
                ram_floor_mb: 512,
            },
        }
    }
}

/// Safe, 100% reversible bloatware disable list for locked Android TV / Fire TV sticks.
/// Never touches system services or Widevine L1 DRM — only ad/recommendation/telemetry bloat!
pub const SAFE_ANDROID_TV_DEBLOAT_PACKAGES: &[&str] = &[
    "com.google.android.tvrecommendations",
    "com.google.android.videos",
    "com.google.android.music",
    "com.google.android.feedback",
    "com.amazon.device.sale.service",
    "com.amazon.tahoe",
    "com.amazon.bueller.photos",
    "com.amazon.advertisingidsettings",
    "com.amazon.tv.launcher",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_android_evdev_and_cec_remotes_consistently() {
        assert_eq!(from_android_keycode(19), Some(RemoteKey::Up));
        assert_eq!(from_android_keycode(23), Some(RemoteKey::Select));
        assert_eq!(from_android_keycode(4), Some(RemoteKey::Back));

        assert_eq!(from_linux_evdev(103), Some(RemoteKey::Up));
        assert_eq!(from_linux_evdev(352), Some(RemoteKey::Select));
        assert_eq!(from_linux_evdev(158), Some(RemoteKey::Back));

        assert_eq!(
            parse_cec_line("DEBUG: [   1234] >> 01:44:00 key pressed: select (0)"),
            Some(RemoteKey::Select)
        );
        assert_eq!(
            parse_cec_line("TRAFFIC: key pressed: fast forward (49)"),
            Some(RemoteKey::FastForward)
        );
    }

    #[test]
    fn resolves_all_hardware_targets() {
        assert_eq!(TargetHardware::all().len(), 5);
        assert_eq!(
            TargetHardware::from_id("rpi5").unwrap().spec().mode,
            "bare-metal-os"
        );
        assert_eq!(
            TargetHardware::from_id("firestick").unwrap().spec().mode,
            "zero-flash-shell"
        );
    }
}
